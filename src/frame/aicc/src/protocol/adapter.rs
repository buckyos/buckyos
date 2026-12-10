use super::{
    CredentialKind, HttpRequest, HttpResponse, NativeTaskHandle, NativeTaskState, ProtocolError,
    ProtocolErrorKind, ProtocolExecution, ProtocolOutput, ProtocolResultValue, ProtocolStream,
    ResolvedCredential, StreamingHttpResponse,
};
use async_trait::async_trait;
use buckyos_api::{AiccCall, ApiType, Capability, ProviderStateCoordinate, ResourceRef};
use bytes::Bytes;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::Method;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ExecutionMode {
    Immediate,
    Stream,
    NativeTask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdapterStatus {
    Stable,
    Preview,
    #[expect(
        dead_code,
        reason = "registry schema accepts adapters deprecated by future metadata"
    )]
    Deprecated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationBinding {
    pub api_type: ApiType,
    pub capability: Capability,
    pub supported_features: BTreeSet<String>,
    pub execution_modes: BTreeSet<ExecutionMode>,
    /// Set when the wire protocol requires an output cap that the canonical
    /// request treats as optional. Call lowering fills an omitted
    /// `max_output_tokens` with this value, clamped to the model's capability.
    pub default_max_output_tokens: Option<u64>,
    /// Preference among the operations, across an instance's protocol
    /// clients, that bind this API type when the model's rule names none. The
    /// highest value wins and the primary client wins a tie; `1` is the
    /// ordinary value, and `0` marks an alternate that is only ever selected
    /// explicitly, by a rule or by provider discovery narrowing the candidates.
    pub default_priority: u8,
}

impl OperationBinding {
    pub(crate) fn new(
        api_type: ApiType,
        execution_modes: impl IntoIterator<Item = ExecutionMode>,
    ) -> Self {
        Self {
            api_type,
            capability: api_type.capability(),
            supported_features: BTreeSet::new(),
            execution_modes: execution_modes.into_iter().collect(),
            default_max_output_tokens: None,
            default_priority: 1,
        }
    }

    /// An alternate binding that only an explicit rule selects.
    pub(crate) fn explicit_only(mut self) -> Self {
        self.default_priority = 0;
        self
    }

    fn validate(&self) -> ProtocolResultValue<()> {
        if self.capability != self.api_type.capability() {
            return Err(ProtocolError::invalid_configuration(
                "operation binding capability does not match its API type",
            ));
        }
        if self.default_max_output_tokens == Some(0) {
            return Err(ProtocolError::invalid_configuration(
                "operation default max output tokens must be greater than zero",
            ));
        }
        if self.execution_modes.is_empty() {
            return Err(ProtocolError::invalid_configuration(
                "operation binding must support at least one execution mode",
            ));
        }
        if self
            .supported_features
            .iter()
            .any(|feature| feature.trim().is_empty())
        {
            return Err(ProtocolError::invalid_configuration(
                "operation feature names must not be empty",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationDescriptor {
    pub operation_id: String,
    pub bindings: Vec<OperationBinding>,
    pub supports_cancel: bool,
    pub supports_webhook: bool,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
}

impl OperationDescriptor {
    pub(crate) fn validate(&self) -> ProtocolResultValue<()> {
        validate_operation_id(&self.operation_id)?;
        if self.bindings.is_empty() {
            return Err(ProtocolError::invalid_configuration(
                "operation must declare at least one API type binding",
            ));
        }
        let mut api_types = BTreeSet::new();
        for binding in &self.bindings {
            binding.validate()?;
            if !api_types.insert(binding.api_type.typed_method()) {
                return Err(ProtocolError::invalid_configuration(
                    "operation contains a duplicate API type binding",
                ));
            }
        }
        if self.max_request_bytes == 0 || self.max_response_bytes == 0 {
            return Err(ProtocolError::invalid_configuration(
                "operation body limits must be greater than zero",
            ));
        }
        let has_native_task = self
            .bindings
            .iter()
            .any(|binding| binding.execution_modes.contains(&ExecutionMode::NativeTask));
        if (self.supports_cancel || self.supports_webhook) && !has_native_task {
            return Err(ProtocolError::invalid_configuration(
                "cancel and webhook support require native task execution",
            ));
        }
        Ok(())
    }

    pub(crate) fn binding(&self, api_type: ApiType) -> ProtocolResultValue<&OperationBinding> {
        self.bindings
            .iter()
            .find(|binding| binding.api_type == api_type)
            .ok_or_else(|| {
                ProtocolError::new(
                    super::ProtocolErrorKind::UnsupportedOperation,
                    "operation does not support the selected API type",
                )
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdapterDescriptor {
    pub protocol_family_id: String,
    pub protocol_adapter_id: String,
    pub interface_generation: String,
    pub base_adapter_id: Option<String>,
    pub status: AdapterStatus,
    /// Custom Provider instances may list this client.
    pub custom_provider_selectable: bool,
    /// The client's base URL when a Provider names no template for it:
    /// `{base}` is the instance base URL, `{origin}` its scheme and host.
    pub default_base_url: String,
    /// How `provider.probe` checks that an endpoint serves this client.
    pub probe: Option<AdapterProbe>,
    pub credential: AdapterCredentialContract,
    pub operations: BTreeMap<String, OperationDescriptor>,
}

/// The base URL every client uses unless it declares another.
pub(crate) const DEFAULT_CLIENT_BASE_URL: &str = "{base}";

/// The probe of one client: a POST with an empty JSON object to `path`
/// below `base_url` (a client base template). The empty body never reaches
/// inference, so it costs nothing; the status tells whether the route exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdapterProbe {
    pub base_url: String,
    pub path: String,
}

impl AdapterProbe {
    pub(crate) fn new(base_url: &str, path: &str) -> Self {
        Self {
            base_url: base_url.to_owned(),
            path: path.to_owned(),
        }
    }
}

/// Renders a client base URL template against an instance base URL.
pub(crate) fn render_client_base_url(template: &str, base_url: &str) -> ProtocolResultValue<String> {
    let base = reqwest::Url::parse(base_url)
        .map_err(|_| ProtocolError::invalid_configuration("provider base URL is invalid"))?;
    let origin = base.origin().ascii_serialization();
    let rendered = template
        .replace("{base}", base_url.trim_end_matches('/'))
        .replace("{origin}", &origin);
    validate_client_base_url_template(template)?;
    let url = reqwest::Url::parse(&rendered).map_err(|_| {
        ProtocolError::invalid_configuration("client base URL template renders an invalid URL")
    })?;
    if !matches!(url.scheme(), "http" | "https")
        || url.cannot_be_a_base()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ProtocolError::invalid_configuration(
            "client base URL must be an http(s) URL without credentials, query, or fragment",
        ));
    }
    Ok(rendered.trim_end_matches('/').to_owned())
}

/// A client base URL template starts with `{base}`, `{origin}`, or an
/// absolute http(s) URL, and has no other placeholder.
pub(crate) fn validate_client_base_url_template(template: &str) -> ProtocolResultValue<()> {
    let rest = if let Some(rest) = template.strip_prefix("{base}") {
        rest
    } else if let Some(rest) = template.strip_prefix("{origin}") {
        rest
    } else if template.starts_with("http://") || template.starts_with("https://") {
        template
    } else {
        return Err(ProtocolError::invalid_configuration(
            "client base URL template must start with `{base}`, `{origin}`, or http(s)://",
        ));
    };
    if rest.contains(['{', '}', '?', '#']) || (!rest.is_empty() && !rest.starts_with('/') && rest != template)
    {
        return Err(ProtocolError::invalid_configuration(
            "client base URL template may only append a path to `{base}` or `{origin}`",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AdapterCredentialContract {
    pub kind: CredentialKind,
    pub header_name: Option<String>,
}

impl AdapterCredentialContract {
    pub(crate) fn bearer() -> Self {
        Self {
            kind: CredentialKind::Bearer,
            header_name: None,
        }
    }

    pub(crate) fn named_header(name: &str) -> Self {
        Self {
            kind: CredentialKind::NamedHeader,
            header_name: Some(name.to_string()),
        }
    }
}

impl AdapterDescriptor {
    pub(crate) fn validate(&self) -> ProtocolResultValue<()> {
        validate_id("protocol family", &self.protocol_family_id)?;
        validate_id("protocol adapter", &self.protocol_adapter_id)?;
        validate_id("interface generation", &self.interface_generation)?;
        if let Some(base_adapter_id) = &self.base_adapter_id {
            validate_id("base adapter", base_adapter_id)?;
            if base_adapter_id == &self.protocol_adapter_id {
                return Err(ProtocolError::invalid_configuration(
                    "adapter cannot use itself as its base",
                ));
            }
        }
        validate_client_base_url_template(&self.default_base_url)?;
        if let Some(probe) = &self.probe {
            validate_client_base_url_template(&probe.base_url)?;
            if probe.path.is_empty()
                || probe.path.starts_with('/')
                || probe.path.contains('?')
                || probe.path.contains('#')
                || probe
                    .path
                    .split('/')
                    .any(|segment| segment.is_empty() || segment == "..")
            {
                return Err(ProtocolError::invalid_configuration(
                    "adapter probe path must be a safe relative path",
                ));
            }
        }
        if self.operations.is_empty() {
            return Err(ProtocolError::invalid_configuration(
                "adapter must declare at least one operation",
            ));
        }
        if self.credential.kind == CredentialKind::NamedHeader
            && self
                .credential
                .header_name
                .as_deref()
                .is_none_or(str::is_empty)
        {
            return Err(ProtocolError::invalid_configuration(
                "named-header adapter credential requires a header name",
            ));
        }
        for (operation_id, descriptor) in &self.operations {
            descriptor.validate()?;
            if operation_id != &descriptor.operation_id {
                return Err(ProtocolError::invalid_configuration(
                    "adapter operation key does not match descriptor ID",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct CodecInput {
    pub canonical_request: AiccCall,
    pub resolved_parameters: BTreeMap<String, Value>,
}

impl CodecInput {
    fn without_foreign_replay_blocks(&self, context: &CodecContext) -> Option<Self> {
        super::drop_foreign_replay_blocks(&self.canonical_request, &context.state_coordinate).map(
            |canonical_request| Self {
                canonical_request,
                resolved_parameters: self.resolved_parameters.clone(),
            },
        )
    }
}

impl std::fmt::Debug for CodecInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CodecInput")
            .field("method", &self.canonical_request.method())
            .field(
                "resolved_parameter_names",
                &self.resolved_parameters.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl CodecInput {
    pub(crate) fn validate_for(&self, binding: &OperationBinding) -> ProtocolResultValue<()> {
        if self.canonical_request.method() != binding.api_type.typed_method() {
            return Err(ProtocolError::invalid_request(
                "canonical request method does not match selected API type",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MaterializedResource {
    pub bytes: Bytes,
    /// Set when the protocol consumes this resource as a URL, in which case
    /// `bytes` is empty: the payload never entered this process. The URL is
    /// either a caller-supplied public URL or the object's own public zone URL
    /// for an unscoped `ResourceRef::NamedObject`.
    pub url: Option<String>,
    pub mime: String,
    pub file_name: Option<String>,
    pub provider_artifact_id: Option<String>,
    /// Sampling format a stored raw-audio object was saved with, when the
    /// Provider that produced it stated one.
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
}

impl std::fmt::Debug for MaterializedResource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MaterializedResource")
            .field("byte_len", &self.bytes.len())
            .field("has_url", &self.url.is_some())
            .field("mime", &self.mime)
            .field("file_name", &self.file_name)
            .field(
                "has_provider_artifact_id",
                &self.provider_artifact_id.is_some(),
            )
            .finish()
    }
}

impl MaterializedResource {
    pub(crate) fn new(
        bytes: impl Into<Bytes>,
        mime: impl Into<String>,
        file_name: Option<String>,
    ) -> ProtocolResultValue<Self> {
        let mime = mime.into();
        if mime.trim().is_empty() {
            return Err(ProtocolError::invalid_request(
                "materialized resource MIME type must not be empty",
            ));
        }
        Ok(Self {
            bytes: bytes.into(),
            url: None,
            mime,
            file_name,
            provider_artifact_id: None,
            audio_sample_rate: None,
            audio_channels: None,
        })
    }

    /// A resource the codec is handed as a URL rather than as an inlined
    /// payload: the materialization stage decided the protocol takes a URL, so
    /// the bytes were neither downloaded nor read.
    pub(crate) fn from_url(
        url: impl Into<String>,
        mime: impl Into<String>,
        file_name: Option<String>,
    ) -> ProtocolResultValue<Self> {
        let url = url.into();
        if url.trim().is_empty() {
            return Err(ProtocolError::invalid_request(
                "materialized resource URL must not be empty",
            ));
        }
        let mime = mime.into();
        if mime.trim().is_empty() {
            return Err(ProtocolError::invalid_request(
                "materialized resource MIME type must not be empty",
            ));
        }
        Ok(Self {
            bytes: Bytes::new(),
            url: Some(url),
            mime,
            file_name,
            provider_artifact_id: None,
            audio_sample_rate: None,
            audio_channels: None,
        })
    }

    pub(crate) fn with_provider_artifact_id(mut self, artifact_id: Option<String>) -> Self {
        self.provider_artifact_id = artifact_id;
        self
    }

    pub(crate) fn with_audio_format(
        mut self,
        sample_rate: Option<u32>,
        channels: Option<u32>,
    ) -> Self {
        self.audio_sample_rate = sample_rate;
        self.audio_channels = channels;
        self
    }

    /// The URL this resource must be referenced by, when the protocol takes one.
    pub(crate) fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CodecLimits {
    pub request_timeout: Duration,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
}

impl CodecLimits {
    fn validate(&self) -> ProtocolResultValue<()> {
        if self.request_timeout.is_zero()
            || self.max_request_bytes == 0
            || self.max_response_bytes == 0
        {
            return Err(ProtocolError::invalid_configuration(
                "codec call timeout and body limits must be greater than zero",
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct CodecContext {
    pub base_url: String,
    pub state_coordinate: ProviderStateCoordinate,
    /// The provider state namespace the Provider declares. A standard client
    /// writes provider state under its protocol family's namespace; the
    /// execution layer renames that to this one.
    pub state_namespace: Option<String>,
    pub credential: Option<ResolvedCredential>,
    pub resources: BTreeMap<String, MaterializedResource>,
    pub limits: CodecLimits,
}

pub(crate) struct ArtifactUrlReader {
    pub content_type: Option<String>,
    pub content_length: Option<u64>,
    pub body: super::HttpByteStream,
}

impl std::fmt::Debug for ArtifactUrlReader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ArtifactUrlReader")
            .field("content_type", &self.content_type)
            .field("content_length", &self.content_length)
            .field("body", &"<stream>")
            .finish()
    }
}

#[async_trait]
pub(crate) trait ArtifactDownloadProtocol: Send + Sync {
    fn encode_download(
        &self,
        url: &str,
        context: &CodecContext,
    ) -> ProtocolResultValue<HttpRequest> {
        let target = reqwest::Url::parse(url)
            .map_err(|_| ProtocolError::invalid_request("artifact URL is invalid"))?;
        let base = reqwest::Url::parse(&context.base_url)
            .map_err(|_| ProtocolError::invalid_configuration("codec base URL is invalid"))?;
        let same_origin = target.scheme() == base.scheme()
            && target.host_str() == base.host_str()
            && target.port_or_known_default() == base.port_or_known_default();
        let local_mock = base.scheme() == "http"
            && target.scheme() == "http"
            && target.host_str() == base.host_str();
        if !matches!(target.scheme(), "http" | "https")
            || !target.username().is_empty()
            || target.password().is_some()
            || target.fragment().is_some()
            || (!same_origin && !local_mock && !is_public_https_url(&target))
        {
            return Err(ProtocolError::invalid_request(
                "artifact URL is not a permitted Provider artifact URL",
            ));
        }
        let mut request = HttpRequest::new(Method::GET, target.to_string());
        context.validate()?;
        if same_origin {
            let credential = context.credential.as_ref().ok_or_else(|| {
                ProtocolError::new(
                    ProtocolErrorKind::Authentication,
                    "artifact download credential is missing",
                )
            })?;
            credential.apply(&mut request.headers)?;
        }
        request.timeout = Some(context.limits.request_timeout);
        request.max_request_bytes = Some(context.limits.max_request_bytes);
        request.max_response_bytes = Some(context.limits.max_response_bytes);
        Ok(request)
    }

    async fn decode_download(
        &self,
        response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ArtifactUrlReader> {
        if !response.status.is_success() {
            return Err(ProtocolError::new(
                super::protocol_error_kind_from_http_status(response.status),
                "Provider artifact download failed",
            )
            .with_request_id(Some(response.request_id))
            .with_retry_after(response.retry_after));
        }
        let content_type = response
            .headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let content_length = response
            .headers
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok());
        Ok(ArtifactUrlReader {
            content_type,
            content_length,
            body: response.body,
        })
    }
}

fn is_public_https_url(url: &reqwest::Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
        return false;
    }
    let ip_literal = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    ip_literal.parse::<IpAddr>().map_or(true, ip_is_public)
}

fn ip_is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_unspecified()
                || ip.is_multicast())
        }
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|ip| ip_is_public(IpAddr::V4(ip)))
            .unwrap_or_else(|| {
                !(ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_multicast()
                    || ip.is_unique_local()
                    || ip.is_unicast_link_local())
            }),
    }
}

struct DefaultArtifactDownloadProtocol;

#[async_trait]
impl ArtifactDownloadProtocol for DefaultArtifactDownloadProtocol {}

impl std::fmt::Debug for CodecContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CodecContext")
            .field("base_url", &self.base_url)
            .field("state_coordinate", &self.state_coordinate)
            .field(
                "credential",
                &self.credential.as_ref().map(|_| "[REDACTED]"),
            )
            .field("resource_names", &self.resources.keys().collect::<Vec<_>>())
            .field("limits", &self.limits)
            .finish()
    }
}

impl CodecContext {
    /// Tuning options the protocol cannot express are dropped instead of
    /// failing the call; this warning is their only trace. Output format,
    /// input and edit-scope requirements must still be rejected.
    pub(crate) fn ignore_unsupported_options(&self, protocol: &str, options: &[(&str, bool)]) {
        let ignored = options
            .iter()
            .filter(|(_, present)| *present)
            .map(|(name, _)| *name)
            .collect::<Vec<_>>();
        if ignored.is_empty() {
            return;
        }
        log::warn!(
            "{protocol} ignores unsupported canonical option(s) {} for {}/{}",
            ignored.join(", "),
            self.state_coordinate.provider_profile_id,
            self.state_coordinate.origin_model,
        );
    }

    pub(crate) fn materialized_resource(
        &self,
        source: &ResourceRef,
    ) -> ProtocolResultValue<&MaterializedResource> {
        let key = crate::resource::ResourceKey::from_ref(source);
        self.resources.get(key.as_str()).ok_or_else(|| {
            ProtocolError::invalid_request("resource was not materialized before protocol encoding")
        })
    }

    /// The URL this resource must be referenced by, if the protocol takes one.
    ///
    /// `Some` means the payload deliberately never entered this process — the
    /// materialization stage handed the resource over in URL form because the
    /// codec declared a URL-accepting [`ResourceInputForm`]. Such a codec must
    /// use this URL rather than inlining bytes: the byte form is not available.
    ///
    /// [`ResourceInputForm`]: crate::resource::ResourceInputForm
    pub(crate) fn materialized_url(&self, source: &ResourceRef) -> Option<&str> {
        let key = crate::resource::ResourceKey::from_ref(source);
        self.resources.get(key.as_str())?.url()
    }

    pub(crate) fn validate(&self) -> ProtocolResultValue<()> {
        let parsed = reqwest::Url::parse(&self.base_url)
            .map_err(|_| ProtocolError::invalid_configuration("codec base URL is invalid"))?;
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(ProtocolError::invalid_configuration(
                "codec base URL must be an absolute HTTP URL without credentials, query, or fragment",
            ));
        }
        self.limits.validate()
    }

    pub(crate) fn finalize_request(
        &self,
        request: &mut HttpRequest,
        expected_kind: CredentialKind,
        missing_credential: &'static str,
        wrong_credential: &'static str,
    ) -> ProtocolResultValue<HttpRequest> {
        self.validate()?;
        let credential = self.credential.as_ref().ok_or_else(|| {
            ProtocolError::new(ProtocolErrorKind::Authentication, missing_credential)
        })?;
        if credential.audit().kind != expected_kind {
            return Err(ProtocolError::new(
                ProtocolErrorKind::Authentication,
                wrong_credential,
            ));
        }
        credential.apply(&mut request.headers)?;
        request.timeout = Some(self.limits.request_timeout);
        request.max_request_bytes = Some(self.limits.max_request_bytes);
        request.max_response_bytes = Some(self.limits.max_response_bytes);
        Ok(request.clone())
    }
}

pub(crate) struct CodecCall<'a> {
    pub api_type: ApiType,
    pub input: &'a CodecInput,
    pub context: &'a CodecContext,
}

impl std::fmt::Debug for CodecCall<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CodecCall")
            .field("api_type", &self.api_type)
            .field("input", &self.input)
            .field("context", &self.context)
            .finish()
    }
}

#[async_trait]
pub(crate) trait OperationCodec: Send + Sync {
    fn descriptor(&self) -> &OperationDescriptor;
    fn api_type(&self) -> ApiType;
    fn execution_modes(&self) -> BTreeSet<ExecutionMode>;

    /// What this codec accepts as the *form* of a resource input.
    ///
    /// Materialization runs before encoding and cannot be deferred (encoding is
    /// synchronous), so the codec has to declare up front whether it needs
    /// payload bytes. The default `BytesOnly` keeps every unaudited codec on the
    /// historical path of materializing all bytes. A codec whose wire grammar
    /// takes a URL — either exclusively or alongside an inlined payload — should
    /// declare `UrlOnly` / `UrlOrBytes` so that URL resources are not downloaded
    /// and objects can be handed over by URL instead of being inlined.
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::BytesOnly
    }

    fn resource_input_form_for(
        &self,
        _resource_pointers: &[&str],
    ) -> crate::resource::ResourceInputForm {
        self.resource_input_form()
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest>;
    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution>;

    fn continuation_request(
        &self,
        _response: &HttpResponse,
        _call: &CodecCall<'_>,
    ) -> ProtocolResultValue<Option<(HttpRequest, Option<buckyos_api::AiUsage>)>> {
        Ok(None)
    }

    async fn decode_with_input(
        &self,
        response: HttpResponse,
        input: &CodecInput,
    ) -> ProtocolResultValue<ProtocolExecution> {
        let mut execution = self.decode(response).await?;
        if let (AiccCall::AudioTextToSpeech(request), ProtocolExecution::Immediate(output)) =
            (&input.canonical_request, &mut execution)
        {
            let usage = output.usage.get_or_insert_with(Default::default);
            usage.characters = usage
                .characters
                .or(Some(request.text.chars().count() as u64));
        }
        Ok(execution)
    }

    async fn decode_stream(
        &self,
        _response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ProtocolStream> {
        Err(ProtocolError::new(
            super::ProtocolErrorKind::UnsupportedOperation,
            "streaming decoder is not implemented for this codec",
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NativeTaskOperation {
    Submit,
    Status,
    Result,
    Cancel,
}

#[derive(Clone)]
pub(crate) struct NativeTaskInput<'a> {
    pub operation: NativeTaskOperation,
    pub remote_task_id: Option<&'a str>,
    pub codec_input: Option<&'a CodecInput>,
    pub resolved_parameters: &'a BTreeMap<String, Value>,
    pub context: &'a CodecContext,
}

impl std::fmt::Debug for NativeTaskInput<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NativeTaskInput")
            .field("operation", &self.operation)
            .field("remote_task_id", &self.remote_task_id)
            .field(
                "codec_method",
                &self
                    .codec_input
                    .map(|input| input.canonical_request.method()),
            )
            .field(
                "resolved_parameter_names",
                &self.resolved_parameters.keys().collect::<Vec<_>>(),
            )
            .field("context", &self.context)
            .finish()
    }
}

#[derive(Debug)]
pub(crate) enum NativeTaskOutput {
    Submitted(NativeTaskHandle),
    Status {
        state: NativeTaskState,
        retry_after: Option<Duration>,
        result_ref: Option<String>,
        result_usage: Option<buckyos_api::AiUsage>,
        result_artifacts: BTreeMap<String, super::ProviderArtifactRef>,
    },
    Result(ProtocolOutput),
    Cancelled {
        accepted: bool,
    },
}

#[async_trait]
pub(crate) trait NativeTaskCodec: Send + Sync {
    fn descriptor(&self) -> &OperationDescriptor;
    fn api_type(&self) -> ApiType;
    fn operations(&self) -> BTreeSet<NativeTaskOperation>;
    fn output_video_seconds(&self, _request: &HttpRequest) -> Option<u64> {
        None
    }

    fn max_poll_duration(&self) -> Duration {
        Duration::from_secs(30 * 60)
    }

    /// What this codec accepts as the *form* of a resource input.
    ///
    /// Mirrors [`OperationCodec::resource_input_form`]: materialization runs
    /// before encoding and cannot be deferred (encoding is synchronous), so a
    /// native task codec has to declare up front whether its `encode_native`
    /// needs payload bytes. The default `BytesOnly` keeps every unaudited codec
    /// on the historical path of materializing all bytes, and a codec whose wire
    /// grammar takes a URL should declare `UrlOrBytes` so the payload is not
    /// downloaded for nothing.
    ///
    /// Declaring `UrlOrBytes` is only half of it: the resource encoding function
    /// must also return the URL when materialization handed one over, i.e.
    /// `context.materialized_url(resource)`. A codec that declares URL support
    /// but never checks it receives an empty byte payload and encodes a
    /// silently empty file.
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::BytesOnly
    }

    fn encode_native(&self, input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest>;
    async fn decode_native(
        &self,
        operation: NativeTaskOperation,
        response: HttpResponse,
    ) -> ProtocolResultValue<NativeTaskOutput>;
}

#[derive(Default)]
pub(crate) struct CodecRegistration {
    pub operation_codecs: Vec<Arc<dyn OperationCodec>>,
    pub native_task_codecs: Vec<Arc<dyn NativeTaskCodec>>,
}

#[derive(Clone)]
struct RegisteredOperation {
    descriptor: OperationDescriptor,
    binding: OperationBinding,
    codec: Option<Arc<dyn OperationCodec>>,
    native_task_codec: Option<Arc<dyn NativeTaskCodec>>,
}

#[derive(Default)]
pub(crate) struct CodecRegistry {
    adapters: BTreeMap<String, AdapterDescriptor>,
    operations: HashMap<(String, String, ApiType), RegisteredOperation>,
    /// How a client reads back the artifacts its Provider returned, when not
    /// the default authenticated GET.
    artifact_downloads: BTreeMap<String, Arc<dyn ArtifactDownloadProtocol>>,
}

pub(crate) trait ProtocolAdapterPlugin: Send + Sync {
    fn register(&self, registry: &mut CodecRegistry) -> ProtocolResultValue<()>;
}

impl std::fmt::Debug for CodecRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CodecRegistry")
            .field("adapters", &self.adapters.keys().collect::<Vec<_>>())
            .field("binding_count", &self.operations.len())
            .finish()
    }
}

impl CodecRegistry {
    #[cfg(test)]
    pub(crate) fn register(
        &mut self,
        descriptor: AdapterDescriptor,
        codecs: Vec<Arc<dyn OperationCodec>>,
    ) -> ProtocolResultValue<()> {
        self.register_codecs(
            descriptor,
            CodecRegistration {
                operation_codecs: codecs,
                native_task_codecs: Vec::new(),
            },
        )
    }

    pub(crate) fn register_codecs(
        &mut self,
        descriptor: AdapterDescriptor,
        codecs: CodecRegistration,
    ) -> ProtocolResultValue<()> {
        descriptor.validate()?;
        self.validate_adapter_identity(&descriptor)?;

        let mut operation_codecs = HashMap::new();
        for codec in codecs.operation_codecs {
            let operation = codec.descriptor();
            operation.validate()?;
            let key = (operation.operation_id.clone(), codec.api_type());
            let declared_modes = operation
                .binding(codec.api_type())
                .map_err(|_| {
                    ProtocolError::invalid_configuration(
                        "operation codec API type is not declared by its descriptor",
                    )
                })?
                .execution_modes
                .iter()
                .copied()
                .filter(|mode| matches!(mode, ExecutionMode::Immediate | ExecutionMode::Stream))
                .collect::<BTreeSet<_>>();
            if declared_modes != codec.execution_modes()
                || operation_codecs.insert(key, codec).is_some()
            {
                return Err(ProtocolError::invalid_configuration(
                    "operation codec has undeclared modes or a duplicate API type binding",
                ));
            }
        }
        let mut native_task_codecs = HashMap::new();
        for codec in codecs.native_task_codecs {
            let operation = codec.descriptor();
            operation.validate()?;
            let key = (operation.operation_id.clone(), codec.api_type());
            let mut required_lifecycle = BTreeSet::from([
                NativeTaskOperation::Submit,
                NativeTaskOperation::Status,
                NativeTaskOperation::Result,
            ]);
            if operation.supports_cancel {
                required_lifecycle.insert(NativeTaskOperation::Cancel);
            }
            if operation.binding(codec.api_type()).is_err()
                || codec.operations() != required_lifecycle
                || native_task_codecs.insert(key, codec).is_some()
            {
                return Err(ProtocolError::invalid_configuration(
                    "native task codec must implement one declared binding and all lifecycle operations",
                ));
            }
        }

        let mut pending = HashMap::new();
        for operation in descriptor.operations.values() {
            for binding in &operation.bindings {
                let key = (operation.operation_id.clone(), binding.api_type);
                let inherited = descriptor
                    .base_adapter_id
                    .as_ref()
                    .and_then(|base_adapter_id| {
                        self.operations.get(&(
                            base_adapter_id.clone(),
                            operation.operation_id.clone(),
                            binding.api_type,
                        ))
                    });
                let compatible_inherited = inherited.filter(|registered| {
                    registered.descriptor == *operation && registered.binding == *binding
                });
                let operation_codec = operation_codecs.remove(&key).or_else(|| {
                    compatible_inherited
                        .and_then(|registered| registered.codec.as_ref().map(Arc::clone))
                });
                let native_task_codec = native_task_codecs.remove(&key).or_else(|| {
                    compatible_inherited.and_then(|registered| {
                        registered.native_task_codec.as_ref().map(Arc::clone)
                    })
                });
                let needs_operation_codec = binding
                    .execution_modes
                    .iter()
                    .any(|mode| matches!(mode, ExecutionMode::Immediate | ExecutionMode::Stream));
                let needs_native_task_codec =
                    binding.execution_modes.contains(&ExecutionMode::NativeTask);
                if needs_operation_codec != operation_codec.is_some()
                    || needs_native_task_codec != native_task_codec.is_some()
                {
                    return Err(ProtocolError::invalid_configuration(
                        "codec set does not exactly cover declared execution modes",
                    ));
                }
                if operation_codec
                    .as_ref()
                    .is_some_and(|codec| codec.descriptor() != operation)
                    || native_task_codec
                        .as_ref()
                        .is_some_and(|codec| codec.descriptor() != operation)
                {
                    return Err(ProtocolError::invalid_configuration(
                        "codec descriptor differs from adapter operation descriptor",
                    ));
                }
                pending.insert(
                    (
                        descriptor.protocol_adapter_id.clone(),
                        operation.operation_id.clone(),
                        binding.api_type,
                    ),
                    RegisteredOperation {
                        descriptor: operation.clone(),
                        binding: binding.clone(),
                        codec: operation_codec,
                        native_task_codec,
                    },
                );
            }
        }
        if !operation_codecs.is_empty() || !native_task_codecs.is_empty() {
            return Err(ProtocolError::invalid_configuration(
                "codec set contains bindings not declared by the adapter",
            ));
        }
        self.operations.extend(pending);
        self.adapters
            .insert(descriptor.protocol_adapter_id.clone(), descriptor);
        Ok(())
    }

    pub(crate) fn register_derived(
        &mut self,
        descriptor: AdapterDescriptor,
        overrides: CodecRegistration,
    ) -> ProtocolResultValue<()> {
        if descriptor.base_adapter_id.is_none() {
            return Err(ProtocolError::invalid_configuration(
                "derived adapter registration requires a base adapter ID",
            ));
        }
        self.register_codecs(descriptor, overrides)
    }

    pub(crate) async fn open_artifact_url_reader(
        &self,
        adapter_id: &str,
        url: &str,
        context: &CodecContext,
        transport: &super::HttpTransport,
    ) -> ProtocolResultValue<ArtifactUrlReader> {
        if self.adapter(adapter_id).is_none() {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnknownAdapter,
                "protocol adapter is not registered",
            ));
        }
        let protocol = self
            .artifact_downloads
            .get(adapter_id)
            .cloned()
            .unwrap_or_else(|| Arc::new(DefaultArtifactDownloadProtocol));
        let request = protocol.encode_download(url, context)?;
        let response = transport.send_streaming(request).await?;
        protocol.decode_download(response).await
    }

    pub(crate) fn register_artifact_download(
        &mut self,
        adapter_id: &str,
        protocol: Arc<dyn ArtifactDownloadProtocol>,
    ) -> ProtocolResultValue<()> {
        if self.adapter(adapter_id).is_none() {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnknownAdapter,
                "artifact download protocol names an unregistered adapter",
            ));
        }
        if self
            .artifact_downloads
            .insert(adapter_id.to_owned(), protocol)
            .is_some()
        {
            return Err(ProtocolError::invalid_configuration(
                "adapter already has an artifact download protocol",
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn artifact_download_request(
        &self,
        adapter_id: &str,
        url: &str,
        context: &CodecContext,
    ) -> ProtocolResultValue<super::HttpRequest> {
        match self.artifact_downloads.get(adapter_id) {
            Some(protocol) => protocol.encode_download(url, context),
            None => DefaultArtifactDownloadProtocol.encode_download(url, context),
        }
    }

    fn validate_adapter_identity(&self, descriptor: &AdapterDescriptor) -> ProtocolResultValue<()> {
        if self.adapters.contains_key(&descriptor.protocol_adapter_id) {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::DuplicateAdapter,
                "protocol adapter is already registered",
            ));
        }
        if let Some(base_adapter_id) = &descriptor.base_adapter_id {
            let base = self.adapters.get(base_adapter_id).ok_or_else(|| {
                ProtocolError::new(
                    super::ProtocolErrorKind::UnknownAdapter,
                    "base protocol adapter is not registered",
                )
            })?;
            if base.protocol_family_id != descriptor.protocol_family_id {
                return Err(ProtocolError::invalid_configuration(
                    "derived and base adapters must belong to the same protocol family",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn adapter(&self, adapter_id: &str) -> Option<&AdapterDescriptor> {
        self.adapters.get(adapter_id)
    }

    /// Whether `adapter_id` is `ancestor_id` or a dialect built on it.
    pub(crate) fn derives_from(&self, adapter_id: &str, ancestor_id: &str) -> bool {
        let mut current = Some(adapter_id);
        while let Some(id) = current {
            if id == ancestor_id {
                return true;
            }
            current = self
                .adapter(id)
                .and_then(|adapter| adapter.base_adapter_id.as_deref());
        }
        false
    }

    pub(crate) fn adapters(
        &self,
    ) -> impl DoubleEndedIterator<Item = &AdapterDescriptor> + ExactSizeIterator {
        self.adapters.values()
    }

    fn registered(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
    ) -> ProtocolResultValue<&RegisteredOperation> {
        self.operations
            .get(&(adapter_id.to_string(), operation_id.to_string(), api_type))
            .ok_or_else(|| {
                let kind = if self.adapters.contains_key(adapter_id) {
                    super::ProtocolErrorKind::UnsupportedOperation
                } else {
                    super::ProtocolErrorKind::UnknownAdapter
                };
                ProtocolError::new(kind, "protocol codec binding is not registered")
            })
    }

    pub(crate) fn operation_descriptor(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
    ) -> ProtocolResultValue<&OperationDescriptor> {
        Ok(&self
            .registered(adapter_id, operation_id, api_type)?
            .descriptor)
    }

    #[cfg(test)]
    pub(crate) fn codec(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
    ) -> ProtocolResultValue<Arc<dyn OperationCodec>> {
        self.registered(adapter_id, operation_id, api_type)?
            .codec
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| {
                ProtocolError::new(
                    super::ProtocolErrorKind::UnsupportedOperation,
                    "buffered/streaming codec is not registered for this binding",
                )
            })
    }

    pub(crate) fn native_task_codec(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
    ) -> ProtocolResultValue<Arc<dyn NativeTaskCodec>> {
        self.registered(adapter_id, operation_id, api_type)?
            .native_task_codec
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| {
                ProtocolError::new(
                    super::ProtocolErrorKind::UnsupportedOperation,
                    "native task codec is not registered for this binding",
                )
            })
    }

    /// The resource input form accepted by the codec that will actually encode
    /// this call.
    ///
    /// `execution_mode` is the *resolved* mode carried by
    /// `ResolvedProviderCall` — the same value `ProviderExecutor::start_once`
    /// matches on — so the form is read from the same codec family that encodes
    /// the request. Picking a codec without regard to the mode would answer for
    /// the wrong one on a binding that registers both a buffered codec and a
    /// native task codec.
    ///
    /// Anything unresolved falls back to `BytesOnly`, which is the historical
    /// behaviour: materialize the bytes.
    pub(crate) fn resource_input_form(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        execution_mode: ExecutionMode,
        resource_pointers: &[&str],
    ) -> crate::resource::ResourceInputForm {
        let Ok(registered) = self.registered(adapter_id, operation_id, api_type) else {
            return crate::resource::ResourceInputForm::BytesOnly;
        };
        let form = if matches!(execution_mode, ExecutionMode::NativeTask) {
            registered
                .native_task_codec
                .as_ref()
                .map(|codec| codec.resource_input_form())
        } else {
            registered
                .codec
                .as_ref()
                .map(|codec| codec.resource_input_form_for(resource_pointers))
        };
        form.unwrap_or(crate::resource::ResourceInputForm::BytesOnly)
    }

    pub(crate) fn encode(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        input: &CodecInput,
        context: &CodecContext,
    ) -> ProtocolResultValue<HttpRequest> {
        let registered = self.registered(adapter_id, operation_id, api_type)?;
        if !registered
            .binding
            .execution_modes
            .iter()
            .any(|mode| matches!(mode, ExecutionMode::Immediate | ExecutionMode::Stream))
        {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::UnsupportedOperation,
                "selected binding does not support direct execution",
            ));
        }
        input.validate_for(&registered.binding)?;
        context.validate()?;
        let filtered = input.without_foreign_replay_blocks(context);
        registered
            .codec
            .as_ref()
            .expect("registry validated operation codec")
            .encode(&CodecCall {
                api_type,
                input: filtered.as_ref().unwrap_or(input),
                context,
            })
    }

    #[cfg(test)]
    pub(crate) async fn decode(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        response: HttpResponse,
    ) -> ProtocolResultValue<ProtocolExecution> {
        let registered = self.registered(adapter_id, operation_id, api_type)?;
        if !registered
            .binding
            .execution_modes
            .contains(&ExecutionMode::Immediate)
        {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::UnsupportedOperation,
                "selected binding does not declare buffered execution",
            ));
        }
        registered
            .codec
            .as_ref()
            .expect("registry validated operation codec")
            .decode(response)
            .await
    }

    pub(crate) fn continuation_request(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        response: &HttpResponse,
        input: &CodecInput,
        context: &CodecContext,
    ) -> ProtocolResultValue<Option<(HttpRequest, Option<buckyos_api::AiUsage>)>> {
        let registered = self.registered(adapter_id, operation_id, api_type)?;
        input.validate_for(&registered.binding)?;
        context.validate()?;
        registered.codec.as_ref().ok_or_else(|| {
            ProtocolError::invalid_configuration("buffered operation codec is missing")
        })?.continuation_request(response, &CodecCall { api_type, input, context })
    }

    pub(crate) async fn decode_with_input(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        response: HttpResponse,
        input: &CodecInput,
    ) -> ProtocolResultValue<ProtocolExecution> {
        let registered = self.registered(adapter_id, operation_id, api_type)?;
        if !registered
            .binding
            .execution_modes
            .contains(&ExecutionMode::Immediate)
        {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::UnsupportedOperation,
                "selected binding does not declare buffered execution",
            ));
        }
        input.validate_for(&registered.binding)?;
        let codec = registered.codec.as_ref().ok_or_else(|| {
            ProtocolError::invalid_configuration("buffered operation codec is missing")
        })?;
        codec.decode_with_input(response, input).await
    }

    pub(crate) async fn decode_stream(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ProtocolStream> {
        let registered = self.registered(adapter_id, operation_id, api_type)?;
        if !registered
            .binding
            .execution_modes
            .contains(&ExecutionMode::Stream)
        {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::UnsupportedOperation,
                "selected binding does not declare streaming execution",
            ));
        }
        registered
            .codec
            .as_ref()
            .expect("registry validated operation codec")
            .decode_stream(response)
            .await
    }

    pub(crate) fn encode_native(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        input: &NativeTaskInput<'_>,
    ) -> ProtocolResultValue<HttpRequest> {
        let registered = self.registered(adapter_id, operation_id, api_type)?;
        if !registered
            .binding
            .execution_modes
            .contains(&ExecutionMode::NativeTask)
        {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::UnsupportedOperation,
                "selected binding does not declare native task execution",
            ));
        }
        input.context.validate()?;
        match input.operation {
            NativeTaskOperation::Submit => input
                .codec_input
                .ok_or_else(|| {
                    ProtocolError::invalid_request(
                        "native task submit requires a canonical codec input",
                    )
                })?
                .validate_for(&registered.binding)?,
            NativeTaskOperation::Status
            | NativeTaskOperation::Result
            | NativeTaskOperation::Cancel => {
                if input.remote_task_id.is_none_or(|id| id.trim().is_empty()) {
                    return Err(ProtocolError::invalid_request(
                        "native lifecycle operation requires a remote task ID",
                    ));
                }
            }
        }
        let codec = self.native_task_codec(adapter_id, operation_id, api_type)?;
        if !codec.operations().contains(&input.operation) {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::UnsupportedOperation,
                "native lifecycle operation is not supported",
            ));
        }
        let filtered = input
            .codec_input
            .and_then(|codec_input| codec_input.without_foreign_replay_blocks(input.context));
        match &filtered {
            Some(codec_input) => codec.encode_native(&NativeTaskInput {
                operation: input.operation,
                remote_task_id: input.remote_task_id,
                codec_input: Some(codec_input),
                resolved_parameters: input.resolved_parameters,
                context: input.context,
            }),
            None => codec.encode_native(input),
        }
    }

    pub(crate) fn output_video_seconds(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        request: &HttpRequest,
    ) -> ProtocolResultValue<Option<u64>> {
        let registered = self.registered(adapter_id, operation_id, api_type)?;
        Ok(registered
            .native_task_codec
            .as_ref()
            .and_then(|codec| codec.output_video_seconds(request)))
    }

    pub(crate) fn native_task_max_poll_duration(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
    ) -> ProtocolResultValue<Duration> {
        Ok(self
            .native_task_codec(adapter_id, operation_id, api_type)?
            .max_poll_duration())
    }

    pub(crate) async fn decode_native(
        &self,
        adapter_id: &str,
        operation_id: &str,
        api_type: ApiType,
        lifecycle_operation: NativeTaskOperation,
        response: HttpResponse,
    ) -> ProtocolResultValue<NativeTaskOutput> {
        let codec = self.native_task_codec(adapter_id, operation_id, api_type)?;
        if !codec.operations().contains(&lifecycle_operation) {
            return Err(ProtocolError::new(
                super::ProtocolErrorKind::UnsupportedOperation,
                "native lifecycle operation is not supported",
            ));
        }
        codec.decode_native(lifecycle_operation, response).await
    }
}

fn validate_id(label: &str, value: &str) -> ProtocolResultValue<()> {
    if value.is_empty()
        || value.len() > 128
        || !value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_' | b'.')
        })
    {
        return Err(ProtocolError::invalid_configuration(format!(
            "{label} ID is invalid"
        )));
    }
    Ok(())
}

fn validate_operation_id(value: &str) -> ProtocolResultValue<()> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(ProtocolError::invalid_configuration(
            "operation ID is invalid",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "adapter_tests.rs"]
mod tests;

pub(super) fn integer_seconds(value: f64) -> ProtocolResultValue<u64> {
    if !value.is_finite() || value <= 0.0 || value.fract() != 0.0 || value >= u64::MAX as f64 {
        return Err(ProtocolError::invalid_request(
            "video duration must be a positive integer number of seconds",
        ));
    }
    Ok(value as u64)
}
