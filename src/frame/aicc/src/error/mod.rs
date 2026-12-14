use crate::catalog::CatalogKind;
use crate::provider::{ProviderDraftValidationStage, ProviderRefreshFailure};
use crate::routing::policy::PolicyScope;
use crate::routing::{FilterReasonTrace, FilteredCandidateTrace};
use crate::settings::MetadataSource;
use buckyos_api::{AiUsage, AiccError, AiccErrorCode};
use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug)]
pub(crate) enum CallLoweringError {
    UnsupportedCanonicalCall(String),
    InvalidCanonicalRequest(String),
    InvalidExactModel(ModelRegistryError),
    RouteMismatch(String),
    Catalog(CatalogResolveError),
    MissingProviderVariant {
        provider_rules_id: String,
        variant: String,
    },
    AmbiguousProviderVariant {
        provider_rules_id: String,
        variant: String,
    },
    UnknownAdapter(String),
    MissingDefaultOperation {
        adapter_id: String,
        api_type: String,
    },
    AmbiguousDefaultOperation {
        adapter_id: String,
        api_type: String,
    },
    RouteOperationMismatch {
        routed: String,
        lowered: String,
    },
    UnsupportedOperation(String),
    UnsupportedExecutionMode {
        adapter_id: String,
        operation: String,
        api_type: String,
        execution_mode: String,
    },
    InvalidRule(String),
    /// The request cannot be planned for the selected video model.
    Video(buckyos_api::AiccError),
}

#[derive(Debug)]
pub(crate) enum CatalogBuildError {
    InvalidJson {
        kind: CatalogKind,
        position: usize,
        source: serde_json::Error,
    },
    InvalidFormat {
        kind: CatalogKind,
        id: String,
        expected: &'static str,
        actual: String,
    },
    UnsupportedSchema {
        kind: CatalogKind,
        id: String,
        schema_version: u32,
        schema_revision: u32,
    },
    UnsupportedFeature {
        owner: String,
        feature: String,
    },
    DuplicateCatalog {
        kind: CatalogKind,
        id: String,
    },
    DuplicateExactRule {
        kind: CatalogKind,
        catalog_id: String,
        model_id: String,
    },
    DuplicateKnownProvider {
        provider_profile_id: String,
    },
    UnknownReference {
        owner: String,
        field: &'static str,
        target: String,
    },
    ReferenceMismatch {
        owner: String,
        field: &'static str,
        target: String,
        expected: String,
    },
    InvalidValue {
        owner: String,
        field: &'static str,
        reason: String,
    },
    StaticDynamicBoundary {
        owner: String,
        field: String,
    },
    Match(MatchCompileError),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CatalogResolveError {
    UnknownKnownProvider {
        provider_profile_id: String,
    },
    MissingProviderRulesReference {
        provider_profile_id: String,
    },
    ProviderRulesIdentityMismatch {
        provider_profile_id: String,
        provider_rules_id: String,
        rules_provider_profile_id: String,
    },
    UnknownModelDriver {
        model_driver_id: String,
    },
    UnknownProviderRules {
        provider_profile_id: String,
    },
    UnknownModel {
        model_driver_id: String,
        model_id: String,
    },
}

#[derive(Clone, Debug)]
pub(crate) enum NativeTaskResumeError {
    ResumeContextUnavailable,
    ProviderInstanceMissing,
    CredentialChanged,
    CredentialUnresolved,
    Protocol(crate::protocol::ProtocolError),
    ResultMaterialization(crate::protocol::ProtocolError),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MatchCompileError {
    pub schema: &'static str,
    pub dimension: Option<String>,
    pub kind: MatchCompileErrorKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MatchCompileErrorKind {
    ShorthandNotAllowed,
    EmptyObject,
    UnknownDimension,
    InvalidValueType,
    InvalidOperator,
    InvalidNotOperand,
    InvalidExistsOperand,
    RangeNotAllowed,
    EmptyRange,
    RangeFlagWithoutBound,
    InvalidRangeFlag,
    InvalidRangeBound,
    ReversedRange,
    InvalidEscape,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ModelRegistryError {
    InvalidIdentity {
        field: &'static str,
        value: String,
    },
    InvalidExactModelName(String),
    InvalidVariant(String),
    InvalidLogicalPath(String),
    InvalidLogicalTree(String),
    ApiNamespaceMismatch {
        path: String,
        api_type: String,
    },
    MountApiMismatch {
        path: String,
        provider_model_id: String,
    },
    CrossNamespaceLink {
        from: String,
        to: String,
    },
    DuplicateProviderInstance(String),
    DuplicateExactModel(String),
    DuplicateVariant {
        provider_model_id: String,
        variant: String,
    },
    UnknownModelDriver(String),
    MissingApiTypes(String),
    DuplicateLogicalDefinition(String),
    DuplicateOverlayPath(String),
    InvalidItemName(String),
    InvalidWeight {
        field: String,
        weight: f64,
    },
    ItemsAndOverridesConflict(String),
    DuplicateItemName {
        path: String,
        item: String,
    },
    LogicalTreeLoop(String),
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum PolicyError {
    LockedOverride {
        field: &'static str,
        locked_by: PolicyScope,
        attempted_by: PolicyScope,
    },
    InvalidPolicy(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProtocolErrorKind {
    InvalidConfiguration,
    InvalidRequest,
    Authentication,
    Transport,
    Timeout,
    ResponseTooLarge,
    InvalidResponse,
    ProviderRejected,
    DuplicateAdapter,
    UnknownAdapter,
    UnsupportedOperation,
    Cancelled,
    /// The Provider refused the request because it does not fit the model's
    /// context window, reported by a structured provider code.
    ContextLengthExceeded,
}

/// The structured `error.code` OpenAI-compatible APIs answer a request with
/// when it does not fit the model's context window.
pub(crate) const OPENAI_CONTEXT_LENGTH_EXCEEDED: &str = "context_length_exceeded";

/// Longest wait before the one retry on the same model.
pub(crate) const MAX_SAME_MODEL_RETRY_DELAY: Duration = Duration::from_secs(2);

/// Kind of an OpenAI-compatible error: the structured context-window code
/// decides before the HTTP status (the status of that refusal is a plain 400).
pub(crate) fn openai_error_kind(
    provider_code: Option<&str>,
    otherwise: ProtocolErrorKind,
) -> ProtocolErrorKind {
    if provider_code == Some(OPENAI_CONTEXT_LENGTH_EXCEEDED) {
        ProtocolErrorKind::ContextLengthExceeded
    } else {
        otherwise
    }
}

pub(crate) fn protocol_error_kind_from_http_status(
    status: reqwest::StatusCode,
) -> ProtocolErrorKind {
    use reqwest::StatusCode;
    match status {
        StatusCode::BAD_REQUEST
        | StatusCode::NOT_FOUND
        | StatusCode::METHOD_NOT_ALLOWED
        | StatusCode::UNPROCESSABLE_ENTITY => ProtocolErrorKind::InvalidRequest,
        StatusCode::PAYMENT_REQUIRED => ProtocolErrorKind::ProviderRejected,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ProtocolErrorKind::Authentication,
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => ProtocolErrorKind::Timeout,
        _ => ProtocolErrorKind::Transport,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProtocolError {
    pub kind: ProtocolErrorKind,
    pub message: String,
    pub provider_code: Option<String>,
    pub http_status: Option<u16>,
    pub request_id: Option<String>,
    pub retry_after: Option<Duration>,
    /// Usage the Provider reported before the attempt failed. A failed attempt
    /// that already consumed tokens, seconds, or money must still be settled
    /// and billed, so the error carries whatever the Provider told us.
    pub usage: Option<AiUsage>,
    /// Structured facts the Provider reported with the failure (an upstream
    /// AICC's error details); the public error carries them as
    /// `details.upstream`.
    pub details: Option<serde_json::Value>,
}

pub(crate) type ProtocolResultValue<T> = Result<T, ProtocolError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct QuotaSourceError;

#[derive(Debug, Error)]
pub(crate) enum ProviderError {
    #[error("invalid provider configuration: {0}")]
    InvalidConfiguration(String),
    #[error("provider profile `{0}` is not registered")]
    UnknownProfile(String),
    #[error("protocol adapter `{0}` is not registered")]
    UnknownAdapter(String),
    #[error("provider instance `{0}` is already registered")]
    DuplicateInstance(String),
    #[error("provider instance `{0}` is not registered")]
    UnknownInstance(String),
    #[error("credential resolution failed: {0}")]
    Credential(String),
    #[error("provider discovery failed: {0}")]
    Discovery(String),
    #[error("invalid discovery response: {0}")]
    DiscoveryResponse(String),
    /// The Provider answers in a protocol (version) this client cannot use,
    /// such as an upstream AICC without a Provider view.
    #[error("incompatible provider protocol: {0}")]
    IncompatibleProtocol(String),
    #[error("inventory build failed: {0}")]
    Inventory(String),
    #[error("inventory storage failed: {0}")]
    Storage(String),
    #[error("provider instance stopped before refresh could commit")]
    Stopped,
    #[error("provider inventory candidate is stale")]
    StaleCandidate,
}

pub(crate) type ProviderResult<T> = Result<T, ProviderError>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProviderDraftValidationError {
    pub stage: ProviderDraftValidationStage,
    pub kind: ProviderRefreshFailure,
    pub message: String,
}

#[derive(Clone, Error, PartialEq, Eq)]
#[error("resource_invalid: {message}")]
pub(crate) struct ResourceError {
    pub failure: crate::resource::ResourceFailure,
    pub(crate) message: String,
}

#[derive(Debug)]
pub(crate) enum RoutingError {
    InvalidRequest(String),
    InvalidExactModel(String),
    ExactModelUnavailable {
        exact_model: String,
        reasons: Vec<FilterReasonTrace>,
    },
    NoCandidate {
        model: String,
        filtered: Vec<FilteredCandidateTrace>,
    },
    Registry(ModelRegistryError),
}

#[derive(Debug, Error)]
pub(crate) enum RuntimeError {
    #[error("AICC runtime has stopped")]
    Stopped,
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error("runtime backend failed: {0}")]
    Backend(String),
    #[error("metadata target sequence moved backwards from {current} to {observed}")]
    MetadataRollback { current: u64, observed: u64 },
    #[error("candidate catalog sequence is {actual}, expected {expected}")]
    CandidateCatalogMismatch { expected: u64, actual: u64 },
    #[error("reload candidate reused the currently published runtime backend")]
    CandidateReusesBackend,
    #[error("candidate provider set differs from enabled settings")]
    CandidateProviderSetMismatch {
        expected: BTreeSet<String>,
        actual: BTreeSet<String>,
    },
    #[error("candidate provider `{0}` still has metadata_updating_seq")]
    CandidateStillUpdating(String),
    #[error("model `{exact_model}` references non-routable provider `{provider_instance_name}`")]
    UnconvergedModel {
        exact_model: String,
        provider_instance_name: String,
    },
}

#[derive(Debug, Error)]
pub(crate) enum SettingsError {
    #[error("invalid AICC settings JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("invalid settings field `{field}`: {reason}")]
    InvalidField { field: &'static str, reason: String },
    #[error("provider instance `{0}` appears more than once")]
    DuplicateProvider(String),
    #[error("duplicate {kind} catalog `{catalog_id}` in {metadata_source:?} metadata source")]
    DuplicateMetadataFile {
        metadata_source: MetadataSource,
        kind: CatalogKind,
        catalog_id: String,
    },
    #[error("effective catalog is invalid: {0}")]
    InvalidCatalog(#[from] CatalogBuildError),
    #[error("metadata filesystem I/O failed: {0}")]
    MetadataIo(#[source] std::io::Error),
    #[error("invalid metadata path `{path}`: {reason}")]
    InvalidMetadataPath { path: PathBuf, reason: String },
    #[error("{0:?} metadata changed while a reload snapshot was being captured")]
    MetadataSourceChanged(MetadataSource),
    #[error("unsupported system-config metadata schema version {0}")]
    UnsupportedMetadataSchema(u32),
    #[error("metadata feed failed: {0}")]
    Feed(String),
}

#[derive(Debug, Error)]
pub(crate) enum StorageError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("invalid storage record: {0}")]
    InvalidRecord(String),
    #[error("{0}")]
    UnsupportedSchema(String),
    #[error("invalid cursor")]
    InvalidCursor,
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

pub(crate) type StorageResult<T> = Result<T, StorageError>;

impl StorageError {
    pub(crate) fn is_retryable(&self) -> bool {
        match self {
            Self::Database(sqlx::Error::PoolTimedOut) => true,
            Self::Database(sqlx::Error::Database(error)) => error
                .code()
                .and_then(|code| code.parse::<u32>().ok())
                .is_some_and(|code| matches!(code & 0xff, 5 | 6)),
            _ => false,
        }
    }
}

impl NativeTaskResumeError {
    pub(crate) fn into_aicc_error(self) -> AiccError {
        let message = match self {
            Self::ResumeContextUnavailable => "native task binding has no usable resume context",
            Self::ProviderInstanceMissing => {
                "Provider instance that accepted the native task no longer exists"
            }
            Self::CredentialChanged => {
                "Provider credential differs from the one the native task was accepted with"
            }
            Self::CredentialUnresolved => {
                "Provider credential of the native task can no longer be resolved"
            }
            Self::Protocol(error) | Self::ResultMaterialization(error) => return error.into(),
        };
        AiccError {
            code: AiccErrorCode::ProviderError,
            message: message.to_string(),
            provider_code: None,
            retriable: false,
            details: None,
        }
    }
}

impl ProtocolError {
    pub(crate) fn new(kind: ProtocolErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            provider_code: None,
            http_status: None,
            request_id: None,
            retry_after: None,
            usage: None,
            details: None,
        }
    }

    pub(crate) fn with_details(mut self, details: Option<serde_json::Value>) -> Self {
        self.details = details;
        self
    }

    pub(crate) fn with_usage(mut self, usage: Option<AiUsage>) -> Self {
        self.usage = usage;
        self
    }

    pub(crate) fn with_request_id(mut self, request_id: Option<String>) -> Self {
        self.request_id = request_id;
        self
    }

    pub(crate) fn with_provider_code(mut self, provider_code: Option<String>) -> Self {
        self.provider_code = provider_code;
        self
    }

    pub(crate) fn with_http_status(mut self, http_status: u16) -> Self {
        self.http_status = Some(http_status);
        self
    }

    pub(crate) fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }

    pub(crate) fn invalid_configuration(message: impl Into<String>) -> Self {
        Self::new(ProtocolErrorKind::InvalidConfiguration, message)
    }

    pub(crate) fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(ProtocolErrorKind::InvalidRequest, message)
    }

    pub(crate) fn invalid_response(message: impl Into<String>) -> Self {
        Self::new(ProtocolErrorKind::InvalidResponse, message)
    }

    pub(crate) fn is_model_unavailable(&self) -> bool {
        matches!(
            self.provider_code.as_deref(),
            Some("1211" | "1212" | "model_not_found")
        ) || contains_any(
            &self.message,
            &[
                "model does not exist",
                "model not found",
                "unknown model",
                "当前模型不支持",
                "始终思考",
                "不支持关闭思考",
            ],
        )
    }

    /// The Provider's own account has no balance left: topping it up is the
    /// only remedy. Narrower than [`Self::is_account_exhausted`]: a quota of
    /// a time window ("quota exceeded") is not a balance, so the owner is
    /// not sent to a top-up page for it.
    pub(crate) fn is_balance_exhausted(&self) -> bool {
        if self.kind == ProtocolErrorKind::Cancelled {
            return false;
        }
        // An upstream AICC's error says by its code what it was; its text may
        // quote the upstream's own Provider, whose balance is not ours.
        let upstream_coded = self
            .details
            .as_ref()
            .is_some_and(|details| details.get("code").is_some());
        self.http_status == Some(402)
            || self
                .provider_code
                .as_deref()
                .is_some_and(|code| BALANCE_EXHAUSTED_CODES.contains(&code))
            || (!upstream_coded && contains_any(&self.message, BALANCE_EXHAUSTED_PHRASES))
    }

    pub(crate) fn is_account_exhausted(&self) -> bool {
        self.is_balance_exhausted()
            || contains_any(
                &self.message,
                &["insufficient quota", "quota exhausted", "quota exceeded"],
            )
    }

    pub(crate) fn retry_same_model(&self) -> bool {
        self.is_transient() && !self.outlasts_same_model_retry()
    }

    pub(crate) fn allows_model_failover(&self) -> bool {
        self.requires_candidate_change() || self.is_transient()
    }

    fn is_transient(&self) -> bool {
        !self.requires_candidate_change()
            && (matches!(
                self.kind,
                ProtocolErrorKind::Transport
                    | ProtocolErrorKind::Timeout
                    | ProtocolErrorKind::InvalidResponse
            ) || self.retry_after.is_some())
    }

    /// A transient failure that one prompt retry does not get past: the
    /// Provider asks for a longer wait than `MAX_SAME_MODEL_RETRY_DELAY`, or
    /// the model does not fit in memory or did not load in time.
    fn outlasts_same_model_retry(&self) -> bool {
        self.retry_after
            .is_some_and(|delay| delay > MAX_SAME_MODEL_RETRY_DELAY)
            || matches!(
                self.provider_code.as_deref(),
                Some("insufficient_memory" | "model_load_timeout")
            )
    }

    fn requires_candidate_change(&self) -> bool {
        self.http_status == Some(402)
            || self.is_model_unavailable()
            || self.is_account_exhausted()
            || contains_any(&self.message, &["model temporarily unavailable"])
    }
}

/// Provider codes (`error.code`, or the type when the code only echoes the
/// HTTP status) of an account without balance.
const BALANCE_EXHAUSTED_CODES: &[&str] = &[
    // OpenAI: the prepaid credits are used up ("check your plan and billing details").
    "insufficient_quota",
    // GLM: 余额不足或无可用资源包。
    "1113",
    // Another AICC: this Zone's Credit there is used up (aicc_krpc).
    "upstream_credit_insufficient",
];

/// Texts that only ever mean an account without balance (lowercase).
const BALANCE_EXHAUSTED_PHRASES: &[&str] = &[
    "余额不足",
    "请充值",
    // SN: `type: insufficient_balance`, "Insufficient credit balance."
    "insufficient_balance",
    "insufficient balance",
    // OpenRouter "Insufficient credits", SN "Insufficient credit balance".
    "insufficient credit",
    "requires more credits",
    // Anthropic: "Your credit balance is too low to access the Anthropic API".
    "credit balance is too low",
    // fal: "User is locked. Reason: Exhausted balance".
    "exhausted balance",
];

fn contains_any(value: &str, needles: &[&str]) -> bool {
    let value = value.to_ascii_lowercase();
    needles.iter().any(|needle| value.contains(needle))
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ProtocolError {}

impl From<ProtocolError> for AiccError {
    fn from(error: ProtocolError) -> Self {
        // Whatever the status (SN answers 429, Anthropic 400), an account
        // without balance stays so until it is topped up.
        let balance_exhausted = error.is_balance_exhausted();
        let retriable = !balance_exhausted
            && matches!(
                error.kind,
                ProtocolErrorKind::Transport | ProtocolErrorKind::Timeout
            );
        let code = if balance_exhausted {
            AiccErrorCode::ProviderBalanceExhausted
        } else {
            match error.kind {
                ProtocolErrorKind::InvalidConfiguration
                | ProtocolErrorKind::DuplicateAdapter
                | ProtocolErrorKind::UnknownAdapter => AiccErrorCode::InternalError,
                ProtocolErrorKind::InvalidRequest => AiccErrorCode::InvalidRequest,
                ProtocolErrorKind::ContextLengthExceeded => AiccErrorCode::ContextLengthExceeded,
                ProtocolErrorKind::UnsupportedOperation => AiccErrorCode::UnsupportedOperation,
                ProtocolErrorKind::Authentication | ProtocolErrorKind::ProviderRejected => {
                    AiccErrorCode::ProviderError
                }
                ProtocolErrorKind::Timeout => AiccErrorCode::Timeout,
                ProtocolErrorKind::Cancelled => AiccErrorCode::Cancelled,
                ProtocolErrorKind::Transport
                | ProtocolErrorKind::ResponseTooLarge
                | ProtocolErrorKind::InvalidResponse => AiccErrorCode::ProviderError,
            }
        };
        let mut mapped = AiccError::new(code, error.message);
        mapped.provider_code = error.provider_code;
        mapped.retriable = retriable;
        mapped.details = (error.request_id.is_some()
            || error.retry_after.is_some()
            || error.http_status.is_some()
            || error.details.is_some())
        .then(|| {
            let mut details = serde_json::json!({
                "request_id": error.request_id,
                "retry_after_ms": error.retry_after.map(|duration| duration.as_millis() as u64),
                "http_status": error.http_status,
            });
            if let Some(upstream) = error.details {
                details["upstream"] = upstream;
            }
            details
        });
        mapped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_protocol_failures_to_stable_public_errors() {
        let timeout: AiccError = ProtocolError::new(ProtocolErrorKind::Timeout, "timed out").into();
        assert_eq!(timeout.code, AiccErrorCode::Timeout);

        let malformed: AiccError = ProtocolError::invalid_response("bad response").into();
        assert_eq!(malformed.code, AiccErrorCode::ProviderError);

        let configuration: AiccError = ProtocolError::invalid_configuration("bad adapter").into();
        assert_eq!(configuration.code, AiccErrorCode::InternalError);

        let context: AiccError = ProtocolError::new(
            ProtocolErrorKind::ContextLengthExceeded,
            "context is too long",
        )
        .with_provider_code(Some(OPENAI_CONTEXT_LENGTH_EXCEEDED.to_owned()))
        .with_http_status(400)
        .into();
        assert_eq!(context.code, AiccErrorCode::ContextLengthExceeded);
        assert!(!context.retriable);
        assert_eq!(
            context.provider_code.as_deref(),
            Some("context_length_exceeded")
        );
        let context = ProtocolError::new(ProtocolErrorKind::ContextLengthExceeded, "too long");
        assert!(!context.retry_same_model());
        assert!(!context.allows_model_failover());
    }

    #[test]
    fn protocol_http_status_survives_public_error_conversion() {
        let error: AiccError = ProtocolError::new(
            ProtocolErrorKind::Timeout,
            "OpenAI HTTP 504 Gateway Timeout: upstream timed out",
        )
        .with_http_status(504)
        .into();
        assert_eq!(error.code, AiccErrorCode::Timeout);
        assert!(error.retriable);
        assert_eq!(error.details.as_ref().unwrap()["http_status"], 504);
        assert!(error.message.contains("HTTP 504 Gateway Timeout"));
        assert_eq!(
            AiccError::from_krpc_error(&error.to_krpc_error()),
            Some(error)
        );
    }

    #[test]
    fn payment_required_is_a_non_retriable_provider_balance_exhaustion() {
        let kind = protocol_error_kind_from_http_status(reqwest::StatusCode::PAYMENT_REQUIRED);
        assert_eq!(kind, ProtocolErrorKind::ProviderRejected);
        let error: AiccError = ProtocolError::new(kind, "Payment required")
            .with_http_status(402)
            .into();
        assert_eq!(error.code, AiccErrorCode::ProviderBalanceExhausted);
        assert!(!error.retriable);
    }

    #[test]
    fn an_account_without_balance_is_told_apart_from_a_quota_of_a_window() {
        // SN answers a user without AI Token balance with 429 (decoded in
        // openai_responses_tests).
        let sn = ProtocolError::new(
            ProtocolErrorKind::Transport,
            "OpenAI HTTP 429 Too Many Requests insufficient_balance: Insufficient credit balance.",
        )
        .with_http_status(429)
        .with_provider_code(Some("429".to_owned()));
        assert!(sn.is_balance_exhausted());
        assert!(!sn.retry_same_model());
        let public: AiccError = sn.into();
        assert_eq!(public.code, AiccErrorCode::ProviderBalanceExhausted);
        assert!(
            !public.retriable,
            "a Transport kind does not make it retriable"
        );

        for error in [
            ProtocolError::new(ProtocolErrorKind::ProviderRejected, "You exceeded your current quota, please check your plan and billing details.")
                .with_http_status(429)
                .with_provider_code(Some("insufficient_quota".to_owned())),
            ProtocolError::new(ProtocolErrorKind::InvalidRequest, "Claude HTTP 400 invalid_request_error: Your credit balance is too low to access the Anthropic API.")
                .with_http_status(400),
            ProtocolError::new(ProtocolErrorKind::ProviderRejected, "OpenAI 1113: 余额不足或无可用资源包,请充值。")
                .with_provider_code(Some("1113".to_owned())),
            ProtocolError::new(ProtocolErrorKind::ProviderRejected, "upstream AICC has insufficient credits for this Provider: balance 0")
                .with_provider_code(Some("upstream_credit_insufficient".to_owned())),
        ] {
            assert!(error.is_balance_exhausted(), "{error:?}");
            assert!(error.is_account_exhausted(), "{error:?}");
            assert_eq!(AiccError::from(error).code, AiccErrorCode::ProviderBalanceExhausted);
        }

        // A quota of a time window is not a balance: no top-up link for it.
        for error in [
            ProtocolError::new(
                ProtocolErrorKind::Transport,
                "Gemini HTTP 429: Quota exceeded for metric requests per minute",
            )
            .with_http_status(429),
            ProtocolError::new(ProtocolErrorKind::Transport, "rate limited").with_http_status(429),
            ProtocolError::new(
                ProtocolErrorKind::ProviderRejected,
                "upstream AICC quota exhausted: window",
            )
            .with_provider_code(Some("upstream_quota_exhausted".to_owned())),
            ProtocolError::new(ProtocolErrorKind::Cancelled, "insufficient balance"),
        ] {
            assert!(!error.is_balance_exhausted(), "{error:?}");
            assert_ne!(
                AiccError::from(error).code,
                AiccErrorCode::ProviderBalanceExhausted
            );
        }
    }

    #[test]
    fn retry_classification_separates_jitter_from_candidate_change() {
        let timeout = ProtocolError::new(ProtocolErrorKind::Timeout, "timed out");
        assert!(timeout.retry_same_model());
        assert!(timeout.allows_model_failover());

        for error in [
            ProtocolError::new(ProtocolErrorKind::InvalidRequest, "model does not exist")
                .with_provider_code(Some("1211".to_owned())),
            ProtocolError::new(ProtocolErrorKind::ProviderRejected, "quota exhausted"),
        ] {
            assert!(!error.retry_same_model());
            assert!(error.allows_model_failover());
        }

        let authentication =
            ProtocolError::new(ProtocolErrorKind::Authentication, "invalid API key");
        assert!(!authentication.retry_same_model());
        assert!(!authentication.allows_model_failover());
    }

    #[test]
    fn a_long_retry_after_or_a_lasting_condition_changes_candidate_without_retrying() {
        let unavailable = || {
            ProtocolError::new(ProtocolErrorKind::Transport, "service unavailable")
                .with_http_status(503)
        };
        let soon = unavailable().with_retry_after(Some(MAX_SAME_MODEL_RETRY_DELAY));
        assert!(soon.retry_same_model());

        for error in [
            unavailable().with_retry_after(Some(Duration::from_secs(60))),
            ProtocolError::new(ProtocolErrorKind::ProviderRejected, "rate limited")
                .with_retry_after(Some(Duration::from_secs(60))),
            unavailable().with_provider_code(Some("insufficient_memory".to_owned())),
            unavailable().with_provider_code(Some("model_load_timeout".to_owned())),
        ] {
            assert!(!error.retry_same_model(), "{error:?}");
            assert!(error.allows_model_failover(), "{error:?}");
        }
    }

    #[test]
    fn payment_required_always_changes_candidate_without_retrying() {
        for message in [
            "Insufficient credits",
            "requires more credits",
            "Payment required",
        ] {
            let error = ProtocolError::new(ProtocolErrorKind::ProviderRejected, message)
                .with_http_status(402)
                .with_retry_after(Some(Duration::from_secs(1)));
            assert!(!error.retry_same_model());
            assert!(error.allows_model_failover());
        }
    }

    #[test]
    fn glm_thinking_capability_errors_are_model_unavailable() {
        for message in [
            "OpenAI 1210: 该模型始终思考，不支持关闭思考；请使用 low、high 或 max。",
            "OpenAI 1210: 该模型不支持关闭思考",
            "OpenAI 1212: 当前模型不支持 embeddings 调用方式",
        ] {
            let error = ProtocolError::new(ProtocolErrorKind::ProviderRejected, message);
            assert!(error.is_model_unavailable(), "{message}");
            assert!(!error.retry_same_model());
            assert!(error.allows_model_failover());
        }

        let generic_param_error = ProtocolError::new(
            ProtocolErrorKind::ProviderRejected,
            "OpenAI 1210: API 调用参数有误，请检查文档",
        );
        assert!(!generic_param_error.is_model_unavailable());

        let model_missing = ProtocolError::new(
            ProtocolErrorKind::ProviderRejected,
            "OpenAI 1211: 模型不存在，请检查模型代码",
        )
        .with_provider_code(Some("1211".to_owned()));
        assert!(model_missing.is_model_unavailable());

        let openai_model_missing = ProtocolError::new(
            ProtocolErrorKind::ProviderRejected,
            "The requested model is unavailable.",
        )
        .with_provider_code(Some("model_not_found".to_owned()));
        assert!(openai_model_missing.is_model_unavailable());
    }

    #[test]
    fn account_exhaustion_is_recognized_and_not_retried_same_model() {
        let error = ProtocolError::new(
            ProtocolErrorKind::Transport,
            "OpenAI 1113: 余额不足或无可用资源包,请充值。",
        );
        assert!(error.is_account_exhausted());
        assert!(error.is_balance_exhausted());
        assert!(!error.is_model_unavailable());
        assert!(!error.retry_same_model());
        assert!(error.allows_model_failover());
    }
}
