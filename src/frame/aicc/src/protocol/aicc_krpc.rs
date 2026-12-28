//! `aicc-krpc`: the public kRPC of another BuckyOS AICC as a protocol client
//! (notepads/aicc-zone-aicc-provider-todo.md §4.6, §4.8, §4.10, §4.13, §4.14).
//!
//! Each operation is one typed inference method of the upstream, called with
//! the exact model the downstream chose; the upstream never routes. Requests
//! are the canonical request itself, downgraded to the upstream's contract
//! version, with every resource inlined and the token in `sys[1]`.

use super::{
    foreign_provider_state_text, AdapterCredentialContract, AdapterDescriptor, AdapterStatus,
    ArtifactDownloadProtocol, CodecCall, CodecContext, CodecInput, CodecRegistration,
    ExecutionMode, HttpBody, HttpRequest, HttpResponse, OperationBinding, OperationCodec,
    OperationDescriptor, ProtocolError, ProtocolErrorKind, ProtocolExecution, ProtocolOutput,
    ProtocolResultValue,
};
use async_trait::async_trait;
use base64::Engine as _;
use buckyos_api::{
    AiArtifact, AiUsage, AiccCall, AiccError, AiccErrorCode, ApiType, ProviderStateCoordinate,
    ResourceRef, AICC_CONTRACT_VERSION, AICC_CONTRACT_VERSION_PARAM,
};
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::{Method, Url};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

pub(crate) const AICC_KRPC_ADAPTER_ID: &str = "aicc-krpc";
pub(crate) const AICC_KRPC_PROTOCOL_FAMILY_ID: &str = "aicc";
/// Resolved parameter the execution layer sets for this client: the
/// downstream `<task_id>:<route position>`, sent as the upstream's
/// `idempotency_key` so a resend after a dropped connection is not charged
/// twice. Without it no idempotency key is sent: the caller's own key is
/// scoped to the downstream and must not reach the upstream's scope.
pub(crate) const AICC_ATTEMPT_KEY_PARAMETER: &str = "aicc_attempt_key";
/// Resolved parameter call lowering sets for this client: the upstream base
/// URL, which artifact URLs of the decoded output are built on.
pub(crate) const AICC_UPSTREAM_BASE_URL_PARAMETER: &str = "aicc_upstream_base_url";
/// The upstream AICC reads at most this much of a kRPC body.
pub(crate) const AICC_UPSTREAM_MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
/// Key the upstream's own provider state / thinking source is kept under.
pub(crate) const UPSTREAM_STATE_KEY: &str = "aicc_upstream";
const ARTIFACT_OPEN_PATH: &str = "artifact/open";
/// What an upstream charges an external caller in (its response `cost`).
const UPSTREAM_COST_CURRENCY: &str = "CREDIT";

/// The typed methods an upstream can serve at once. `video.*` needs the
/// upstream's task observation API (second phase).
pub(crate) const IMMEDIATE_API_TYPES: &[ApiType] = &[
    ApiType::Llm,
    ApiType::EmbeddingText,
    ApiType::EmbeddingMultimodal,
    ApiType::Rerank,
    ApiType::Decision,
    ApiType::ImageTextToImage,
    ApiType::ImageImageToImage,
    ApiType::ImageInpaint,
    ApiType::ImageUpscale,
    ApiType::ImageBackgroundRemove,
    ApiType::VisionOcr,
    ApiType::VisionCaption,
    ApiType::VisionDetect,
    ApiType::VisionSegment,
    ApiType::AudioTextToSpeech,
    ApiType::AudioSpeechRecognition,
    ApiType::AudioCaption,
    ApiType::AudioMusic,
    ApiType::AudioEnhance,
    ApiType::AgentComputerUse,
];

/// Capabilities the client passes through; the upstream's Provider view
/// narrows them per model.
const PASSED_FEATURES: &[&str] = &[
    buckyos_api::features::PLAN,
    buckyos_api::features::TOOL_CALL,
    buckyos_api::features::JSON_SCHEMA,
    buckyos_api::features::WEB_SEARCH,
    buckyos_api::features::VISION,
    buckyos_api::features::DOCUMENT,
    buckyos_api::features::IMAGE_GENERATION,
    buckyos_api::features::ASR,
    buckyos_api::features::AUDIO_UNDERSTAND,
    buckyos_api::features::VIDEO_UNDERSTAND,
    "reasoning",
    "thinking_required",
    "decision.boolean",
    "decision.choice",
    "decision.probabilities",
    "decision.score",
    "decision.structured_rules",
    "decision.structured_state",
];

/// One addition to the contract after version 1: a request field (JSON
/// pointer into the params, `*` matching every array item or object member)
/// or one enum value of it, and the first contract version that has it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ContractAddition {
    /// The typed method, or `*` for every method.
    pub method: &'static str,
    pub pointer: &'static str,
    pub value: Option<&'static str>,
    pub since: u32,
}

pub(crate) const TASK_INPUT_OMISSION_SINCE: u32 = 3;

/// Request fields and enum values added since the version 1 (0.7.0) contract.
pub(crate) const CONTRACT_ADDITIONS: &[ContractAddition] = &[ContractAddition {
    method: "*",
    pointer: "/task_options/omit_input",
    value: None,
    since: TASK_INPUT_OMISSION_SINCE,
}];

pub(crate) fn method_since(method: &str) -> u32 {
    match method {
        buckyos_api::ai_methods::INFERENCE_LOOKUP => 2,
        _ => 1,
    }
}

/// The first contract version that can express an API type.
pub(crate) fn api_type_since(_api_type: ApiType) -> u32 {
    1
}

static UPSTREAM_CONTRACTS: LazyLock<RwLock<HashMap<String, u32>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn contract_key(base_url: &str) -> String {
    base_url.trim_end_matches('/').to_ascii_lowercase()
}

/// Remembers the contract version the upstream at this base URL reported in
/// its Provider view (discovery).
pub(crate) fn record_upstream_contract(base_url: &str, version: u32) {
    if let Ok(mut contracts) = UPSTREAM_CONTRACTS.write() {
        contracts.insert(contract_key(base_url), version);
    }
}

/// The upstream's contract version; 1 until its Provider view was read,
/// which every upstream that can be added at all accepts.
pub(crate) fn upstream_contract_version(base_url: &str) -> u32 {
    UPSTREAM_CONTRACTS
        .read()
        .ok()
        .and_then(|contracts| contracts.get(&contract_key(base_url)).copied())
        .unwrap_or(1)
}

/// Rejects a request that uses what the upstream's contract version cannot
/// express, instead of letting the upstream refuse (or ignore) it.
pub(crate) fn downgrade_request(
    method: &str,
    params: &Value,
    upstream_version: u32,
    additions: &[ContractAddition],
) -> ProtocolResultValue<()> {
    let version = upstream_version.min(AICC_CONTRACT_VERSION);
    let unsupported = |what: String, since: u32| {
        ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            format!(
                "{what} needs AICC contract version {since}; the upstream AICC speaks version {version}"
            ),
        )
    };
    let since = method_since(method);
    if since > version {
        return Err(unsupported(format!("method `{method}`"), since));
    }
    for addition in additions {
        if addition.since <= version || (addition.method != "*" && addition.method != method) {
            continue;
        }
        let segments = addition
            .pointer
            .trim_start_matches('/')
            .split('/')
            .collect::<Vec<_>>();
        let used = pointer_values(params, &segments)
            .into_iter()
            .any(|value| match addition.value {
                Some(expected) => value.as_str() == Some(expected),
                None => !value.is_null(),
            });
        if used {
            let what = match addition.value {
                Some(value) => format!("value `{value}` of `{}`", addition.pointer),
                None => format!("field `{}`", addition.pointer),
            };
            return Err(unsupported(what, addition.since));
        }
    }
    Ok(())
}

fn pointer_values<'a>(value: &'a Value, segments: &[&str]) -> Vec<&'a Value> {
    let Some((first, rest)) = segments.split_first() else {
        return vec![value];
    };
    match (value, *first) {
        (Value::Array(items), "*") => items
            .iter()
            .flat_map(|item| pointer_values(item, rest))
            .collect(),
        (Value::Object(object), "*") => object
            .values()
            .flat_map(|item| pointer_values(item, rest))
            .collect(),
        (Value::Array(items), index) => index
            .parse::<usize>()
            .ok()
            .and_then(|index| items.get(index))
            .map(|item| pointer_values(item, rest))
            .unwrap_or_default(),
        (Value::Object(object), key) => object
            .get(key)
            .map(|item| pointer_values(item, rest))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// `<upstream instance>/<upstream provider_model_id>[:variant]@<downstream
/// instance>` back to the upstream's own exact model.
pub(crate) fn upstream_exact_model(downstream_exact_model: &str) -> ProtocolResultValue<String> {
    let exact = crate::model::ExactModelName::parse(downstream_exact_model)
        .map_err(|_| ProtocolError::invalid_request("exact model name is invalid"))?;
    let (instance, model) = exact.provider_model_id().split_once('/').ok_or_else(|| {
        ProtocolError::invalid_request(
            "a model of another AICC is named `<upstream instance>/<upstream model>`",
        )
    })?;
    crate::model::ExactModelName::new(model, exact.variant().map(str::to_owned), instance)
        .map(|exact| exact.as_str().to_owned())
        .map_err(|_| ProtocolError::invalid_request("upstream exact model name is invalid"))
}

/// The URL a downstream reads an upstream artifact by: the upstream's
/// `artifact/open` with the object (or registered URL) in the query.
pub(crate) fn upstream_artifact_url(
    base_url: &str,
    key: &str,
    value: &str,
) -> ProtocolResultValue<String> {
    let mut url = Url::parse(base_url)
        .map_err(|_| ProtocolError::invalid_configuration("upstream AICC base URL is invalid"))?;
    let path = format!("{}/{ARTIFACT_OPEN_PATH}", url.path().trim_end_matches('/'));
    url.set_path(&path);
    url.set_fragment(None);
    url.query_pairs_mut().clear().append_pair(key, value);
    Ok(url.to_string())
}

pub(crate) fn aicc_krpc_adapter() -> (AdapterDescriptor, CodecRegistration) {
    let descriptors = IMMEDIATE_API_TYPES
        .iter()
        .map(|api_type| operation_descriptor(*api_type))
        .collect::<Vec<_>>();
    (
        AdapterDescriptor {
            protocol_family_id: AICC_KRPC_PROTOCOL_FAMILY_ID.to_owned(),
            protocol_adapter_id: AICC_KRPC_ADAPTER_ID.to_owned(),
            interface_generation: format!("contract-{AICC_CONTRACT_VERSION}"),
            base_adapter_id: None,
            status: AdapterStatus::Stable,
            custom_provider_selectable: false,
            default_base_url: super::DEFAULT_CLIENT_BASE_URL.to_owned(),
            probe: None,
            credential: AdapterCredentialContract::bearer(),
            operations: descriptors
                .iter()
                .map(|descriptor| (descriptor.operation_id.clone(), descriptor.clone()))
                .collect(),
        },
        CodecRegistration {
            operation_codecs: IMMEDIATE_API_TYPES
                .iter()
                .zip(descriptors)
                .map(|(api_type, descriptor)| {
                    Arc::new(AiccKrpcCodec {
                        api_type: *api_type,
                        descriptor,
                    }) as Arc<dyn OperationCodec>
                })
                .collect(),
            native_task_codecs: Vec::new(),
        },
    )
}

pub(crate) fn aicc_krpc_artifact_download() -> Arc<dyn ArtifactDownloadProtocol> {
    Arc::new(AiccArtifactDownload)
}

fn operation_descriptor(api_type: ApiType) -> OperationDescriptor {
    let mut binding = OperationBinding::new(api_type, [ExecutionMode::Immediate]);
    binding.supported_features = PASSED_FEATURES.iter().map(|name| name.to_string()).collect();
    OperationDescriptor {
        operation_id: api_type.typed_method().to_owned(),
        bindings: vec![binding],
        supports_cancel: false,
        supports_webhook: false,
        max_request_bytes: AICC_UPSTREAM_MAX_BODY_BYTES,
        max_response_bytes: MAX_RESPONSE_BYTES,
    }
}

struct AiccKrpcCodec {
    api_type: ApiType,
    descriptor: OperationDescriptor,
}

#[async_trait]
impl OperationCodec for AiccKrpcCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        self.api_type
    }

    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        BTreeSet::from([ExecutionMode::Immediate])
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        call.context.validate()?;
        call.input
            .validate_for(self.descriptor.binding(call.api_type)?)?;
        let token = call
            .context
            .credential
            .as_ref()
            .and_then(|credential| credential.bearer_token())
            .ok_or_else(|| {
                ProtocolError::new(
                    ProtocolErrorKind::Authentication,
                    "another AICC is called with a Bearer API Token or session",
                )
            })?;
        let method = self.api_type.typed_method();
        let params = encode_params(call.input, call.context, method)?;
        let body = json!({
            "method": method,
            "params": params,
            "sys": [0, token],
        });
        let size = serde_json::to_vec(&body)
            .map_err(|_| ProtocolError::invalid_request("request could not be serialized"))?
            .len();
        if size > AICC_UPSTREAM_MAX_BODY_BYTES {
            return Err(ProtocolError::invalid_request(format!(
                "the request is {size} bytes with its inputs inlined, above the {} MiB another AICC accepts",
                AICC_UPSTREAM_MAX_BODY_BYTES / (1024 * 1024)
            )));
        }
        let mut request = HttpRequest::new(Method::POST, call.context.base_url.clone());
        request
            .headers
            .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        request.body = HttpBody::Json(body);
        request.timeout = Some(call.context.limits.request_timeout);
        request.max_request_bytes = Some(AICC_UPSTREAM_MAX_BODY_BYTES);
        request.max_response_bytes = Some(self.descriptor.max_response_bytes);
        Ok(request)
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        decode_response(self.api_type, response, None)
    }

    async fn decode_with_input(
        &self,
        response: HttpResponse,
        input: &CodecInput,
    ) -> ProtocolResultValue<ProtocolExecution> {
        let base_url = input
            .resolved_parameters
            .get(AICC_UPSTREAM_BASE_URL_PARAMETER)
            .and_then(Value::as_str);
        let mut execution = decode_response(self.api_type, response, base_url)?;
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
}

fn encode_params(
    input: &CodecInput,
    context: &CodecContext,
    method: &str,
) -> ProtocolResultValue<Value> {
    let exact_model = input
        .canonical_request
        .exact_model()
        .ok_or_else(|| ProtocolError::invalid_request("another AICC is called by exact model"))?;
    // A personal voice exists only on the device of this Zone it was
    // registered on; its reference means nothing to another AICC.
    if let AiccCall::AudioTextToSpeech(request) = &input.canonical_request {
        if request.voice.voice_ref.is_some() {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "a personal voice is never sent to another AICC",
            ));
        }
    }
    let mut params = input
        .canonical_request
        .to_params()
        .map_err(|_| ProtocolError::invalid_request("canonical request could not be serialized"))?;
    let object = params
        .as_object_mut()
        .ok_or_else(|| ProtocolError::invalid_request("canonical request is not an object"))?;
    object.insert(
        "exact_model".to_owned(),
        Value::String(upstream_exact_model(exact_model)?),
    );
    object.insert("execution_mode".to_owned(), json!("immediate"));
    if let Some(options) = object.remove("task_options") {
        if options.get("omit_input").and_then(Value::as_bool) == Some(true) {
            object.insert("task_options".into(), json!({"omit_input": true}));
        }
    }
    object.remove("idempotency_key");
    if let Some(key) = input
        .resolved_parameters
        .get(AICC_ATTEMPT_KEY_PARAMETER)
        .and_then(Value::as_str)
        .filter(|key| !key.trim().is_empty())
    {
        object.insert("idempotency_key".to_owned(), Value::String(key.to_owned()));
    }
    match method {
        buckyos_api::ai_methods::EMBEDDING_TEXT => {
            object.insert("prefer_artifact".to_owned(), Value::Bool(false));
        }
        buckyos_api::ai_methods::RERANK => {
            object.remove("return_documents");
        }
        _ => {}
    }
    inline_resources(&mut params, context)?;
    restore_upstream_state(&mut params, &context.state_coordinate);
    downgrade_request(
        method,
        &params,
        upstream_contract_version(&context.base_url),
        CONTRACT_ADDITIONS,
    )?;
    if let Some(object) = params.as_object_mut() {
        object.insert(
            AICC_CONTRACT_VERSION_PARAM.to_owned(),
            Value::from(AICC_CONTRACT_VERSION),
        );
    }
    Ok(params)
}

fn resource_ref(value: &Value) -> Option<ResourceRef> {
    value.get("kind").and_then(Value::as_str)?;
    serde_json::from_value(value.clone()).ok()
}

/// Every URL and Named Object input becomes inline bytes: the upstream reads
/// neither the downstream's objects nor its (possibly internal) URLs.
fn inline_resources(value: &mut Value, context: &CodecContext) -> ProtocolResultValue<()> {
    if let Some(resource) = resource_ref(value) {
        if !matches!(resource, ResourceRef::Base64 { .. }) {
            let materialized = context.materialized_resource(&resource)?;
            if materialized.url().is_some() {
                return Err(ProtocolError::invalid_request(
                    "another AICC takes resources only as inline bytes",
                ));
            }
            *value = serde_json::to_value(ResourceRef::Base64 {
                mime: materialized.mime.clone(),
                data_base64: base64::engine::general_purpose::STANDARD
                    .encode(&materialized.bytes),
            })
            .map_err(|_| ProtocolError::invalid_request("inline resource could not be encoded"))?;
        }
        return Ok(());
    }
    match value {
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|item| inline_resources(item, context)),
        Value::Object(object) => object
            .values_mut()
            .try_for_each(|item| inline_resources(item, context)),
        _ => Ok(()),
    }
}

fn coordinate_of(block: &Map<String, Value>) -> Option<ProviderStateCoordinate> {
    serde_json::from_value(block.get("source")?.clone()).ok()
}

/// Puts back what the upstream returned in the blocks this client wrapped,
/// so the upstream sees its own coordinates and replays them (§4.13). The
/// provider state of any other source is degraded to its public text.
fn restore_upstream_state(value: &mut Value, target: &ProviderStateCoordinate) {
    match value {
        Value::Array(items) => {
            items.retain_mut(|item| {
                restore_upstream_state(item, target);
                !item.is_null()
            });
        }
        Value::Object(object) => {
            match object.get("type").and_then(Value::as_str) {
                Some("provider_state") => {
                    let native = coordinate_of(object).is_some_and(|source| &source == target);
                    if let Some(wrapped) = object
                        .get("value")
                        .and_then(|value| value.get(UPSTREAM_STATE_KEY))
                        .filter(|_| native)
                        .and_then(Value::as_object)
                        .cloned()
                    {
                        let mut restored = wrapped;
                        restored.insert("type".to_owned(), json!("provider_state"));
                        *value = Value::Object(restored);
                        return;
                    }
                    let provider = object
                        .get("provider")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    *value = object
                        .get("value")
                        .and_then(|state| foreign_provider_state_text(&provider, state))
                        .map(|text| json!({"type": "text", "text": text}))
                        .unwrap_or(Value::Null);
                    return;
                }
                Some("thinking") => {
                    let native = coordinate_of(object).is_some_and(|source| &source == target);
                    let wrapped = object
                        .get("provider_metadata")
                        .and_then(|metadata| metadata.get(UPSTREAM_STATE_KEY))
                        .filter(|_| native)
                        .cloned();
                    if let Some(wrapped) = wrapped {
                        if let Some(source) = wrapped.get("source") {
                            object.insert("source".to_owned(), source.clone());
                        }
                        match wrapped.get("provider_metadata").filter(|value| !value.is_null()) {
                            Some(metadata) => {
                                object.insert("provider_metadata".to_owned(), metadata.clone());
                            }
                            None => {
                                object.remove("provider_metadata");
                            }
                        }
                    }
                    return;
                }
                _ => {}
            }
            for item in object.values_mut() {
                restore_upstream_state(item, target);
            }
        }
        _ => {}
    }
}

/// Keeps the upstream's provider state and thinking source inside the
/// downstream block, which the execution layer then binds to this client.
fn wrap_upstream_state(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(wrap_upstream_state),
        Value::Object(object) => {
            match object.get("type").and_then(Value::as_str) {
                Some("provider_state") => {
                    let upstream = json!({
                        "source": object.get("source").cloned().unwrap_or(Value::Null),
                        "provider": object.get("provider").cloned().unwrap_or(Value::Null),
                        "value": object.get("value").cloned().unwrap_or(Value::Null),
                    });
                    *value = json!({
                        "type": "provider_state",
                        "source": ProviderStateCoordinate::unbound(),
                        "provider": AICC_KRPC_PROTOCOL_FAMILY_ID,
                        "value": {UPSTREAM_STATE_KEY: upstream},
                    });
                    return;
                }
                Some("thinking") => {
                    let upstream = json!({
                        "source": object.get("source").cloned().unwrap_or(Value::Null),
                        "provider_metadata": object.get("provider_metadata").cloned().unwrap_or(Value::Null),
                    });
                    object.insert(
                        "provider_metadata".to_owned(),
                        json!({UPSTREAM_STATE_KEY: upstream}),
                    );
                    object.insert(
                        "source".to_owned(),
                        serde_json::to_value(ProviderStateCoordinate::unbound())
                            .unwrap_or(Value::Null),
                    );
                    return;
                }
                _ => {}
            }
            object.values_mut().for_each(wrap_upstream_state);
        }
        _ => {}
    }
}

/// Upstream artifacts become URLs of the upstream's `artifact/open`, read
/// through this client's artifact download (registered as Provider
/// artifacts of the call).
fn rewrite_artifacts(
    value: &mut Value,
    base_url: Option<&str>,
    artifacts: &mut Vec<AiArtifact>,
) -> ProtocolResultValue<()> {
    if let Some(resource) = resource_ref(value) {
        let (key, id) = match &resource {
            ResourceRef::NamedObject { obj_id } => ("obj_id", obj_id.to_string()),
            ResourceRef::Url { url, .. } => ("url", url.clone()),
            ResourceRef::Base64 { .. } => return Ok(()),
        };
        let base_url = base_url.ok_or_else(|| {
            ProtocolError::invalid_configuration("upstream AICC base URL is missing")
        })?;
        let rewritten = ResourceRef::Url {
            url: upstream_artifact_url(base_url, key, &id)?,
            mime_hint: match &resource {
                ResourceRef::Url { mime_hint, .. } => mime_hint.clone(),
                _ => None,
            },
        };
        artifacts.push(AiArtifact {
            name: format!("upstream-artifact-{}", artifacts.len() + 1),
            resource: rewritten.clone(),
            mime: None,
            metadata: None,
        });
        *value = serde_json::to_value(rewritten)
            .map_err(|_| ProtocolError::invalid_response("artifact URL could not be encoded"))?;
        return Ok(());
    }
    match value {
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|item| rewrite_artifacts(item, base_url, artifacts)),
        Value::Object(object) => object
            .values_mut()
            .try_for_each(|item| rewrite_artifacts(item, base_url, artifacts)),
        _ => Ok(()),
    }
}

fn decode_response(
    api_type: ApiType,
    response: HttpResponse,
    base_url: Option<&str>,
) -> ProtocolResultValue<ProtocolExecution> {
    let upstream_version = base_url.map(upstream_contract_version).unwrap_or(1);
    let request_id = Some(response.request_id.clone());
    if !response.status.is_success() {
        let kind = if response.status == reqwest::StatusCode::PAYLOAD_TOO_LARGE {
            ProtocolErrorKind::InvalidRequest
        } else {
            super::protocol_error_kind_from_http_status(response.status)
        };
        return Err(ProtocolError::new(
            kind,
            format!(
                "upstream AICC answered HTTP {}: {}",
                response.status,
                String::from_utf8_lossy(&response.body[..response.body.len().min(512)])
            ),
        )
        .with_http_status(response.status.as_u16())
        .with_request_id(request_id)
        .with_retry_after(response.retry_after));
    }
    if response.body.len() > MAX_RESPONSE_BYTES {
        return Err(ProtocolError::new(
            ProtocolErrorKind::ResponseTooLarge,
            "upstream AICC response is too large",
        ));
    }
    let value: Value = serde_json::from_slice(&response.body).map_err(|_| {
        ProtocolError::invalid_response("upstream AICC answered with invalid kRPC JSON")
            .with_request_id(request_id.clone())
    })?;
    if let Some(failure) = UpstreamFailure::from_response(&value) {
        return Err(failure
            .into_protocol_error(upstream_version)
            .with_request_id(request_id));
    }
    let result = value
        .get("result")
        .and_then(Value::as_object)
        .ok_or_else(|| ProtocolError::invalid_response("upstream AICC kRPC answer has no result"))?;
    let task_id = result
        .get("task_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match result.get("status").and_then(Value::as_str) {
        Some("succeeded") => {}
        Some("running") => {
            return Err(ProtocolError::new(
                ProtocolErrorKind::ProviderRejected,
                format!(
                    "upstream AICC started long-running task {}; only immediate execution is supported",
                    task_id.as_deref().unwrap_or("<unknown>")
                ),
            )
            .with_provider_code(Some("upstream_task_running".to_owned()))
            .with_request_id(task_id.or(request_id)));
        }
        Some("failed") => {
            let error = result
                .get("error")
                .cloned()
                .and_then(|error| serde_json::from_value::<AiccError>(error).ok());
            let failure = UpstreamFailure {
                text: error
                    .as_ref()
                    .map(|error| error.message.clone())
                    .unwrap_or_else(|| "upstream AICC task failed".to_owned()),
                error,
            };
            return Err(failure
                .into_protocol_error(upstream_version)
                .with_request_id(task_id.or(request_id)));
        }
        _ => {
            return Err(ProtocolError::invalid_response(
                "upstream AICC answer has no known status",
            ))
        }
    }
    let mut output = result.clone();
    for key in [
        "task_id",
        "status",
        "usage",
        "cost",
        "route_trace",
        "event_ref",
        "provider_task_ref",
        "error",
    ] {
        output.remove(key);
    }
    if api_type == ApiType::Rerank {
        if let Some(results) = output.get_mut("results").and_then(Value::as_array_mut) {
            for item in results.iter_mut().filter_map(Value::as_object_mut) {
                item.remove("document");
            }
        }
    }
    let mut usage = result
        .get("usage")
        .cloned()
        .map(serde_json::from_value::<AiUsage>)
        .transpose()
        .map_err(|_| ProtocolError::invalid_response("upstream AICC usage is malformed"))?;
    let cost = result
        .get("cost")
        .or_else(|| result.get("usage").and_then(|usage| usage.get("cost")))
        .and_then(|cost| {
            let currency = cost.get("currency").and_then(Value::as_str)?;
            let amount = cost.get("amount").and_then(Value::as_f64)?;
            (currency.eq_ignore_ascii_case(UPSTREAM_COST_CURRENCY)
                && amount.is_finite()
                && amount >= 0.0)
                .then_some(amount)
        });
    if let Some(usage) = usage.as_mut() {
        usage.cost = None;
        usage.reported_cost = None;
    }
    if let Some(amount) = cost {
        usage.get_or_insert_with(Default::default).reported_cost = Some(amount);
    }
    let mut value = Value::Object(output);
    wrap_upstream_state(&mut value);
    let mut artifacts = Vec::new();
    rewrite_artifacts(&mut value, base_url, &mut artifacts)?;
    Ok(ProtocolExecution::Immediate(ProtocolOutput {
        value,
        usage,
        artifacts,
    }))
}

/// A failed kRPC answer of an upstream AICC.
#[derive(Clone, Debug)]
pub(crate) struct UpstreamFailure {
    pub error: Option<AiccError>,
    pub text: String,
}

impl UpstreamFailure {
    /// The failure of a kRPC answer (`error` + `code` [+ `data`]): the AICC
    /// error from `data` (every AICC error), or from the JSON the error text
    /// carries (an older upstream that sent only policy refusals with `data`).
    pub(crate) fn from_response(value: &Value) -> Option<Self> {
        let text = value.get("error")?.as_str()?.to_owned();
        let error = value
            .get("data")
            .cloned()
            .and_then(|data| serde_json::from_value::<AiccError>(data).ok())
            .or_else(|| {
                text.find('{')
                    .and_then(|start| serde_json::from_str::<AiccError>(&text[start..]).ok())
            });
        Some(Self { error, text })
    }

    /// The upstream refused the API Token or session itself.
    pub(crate) fn token_refused(&self) -> bool {
        self.error.is_none()
            && (self.text.contains("Invalid token")
                || self.text.contains("Token expired")
                || self.text.contains("No permission"))
    }

    /// The upstream did not understand the request (it is older, or the
    /// version table misses something).
    pub(crate) fn contract_mismatch(&self) -> bool {
        match &self.error {
            Some(error) => matches!(
                error.code,
                AiccErrorCode::InvalidRequest
                    | AiccErrorCode::SchemaValidationFailed
                    | AiccErrorCode::InvalidMethod
                    | AiccErrorCode::InvalidModelName
                    | AiccErrorCode::UnsupportedOperation
                    | AiccErrorCode::UnsupportedExecutionMode
            ),
            None => {
                self.text.contains("Parse Request Error") || self.text.contains("Unknown method")
            }
        }
    }

    pub(crate) fn upstream_reason(&self) -> Option<&str> {
        self.error
            .as_ref()?
            .details
            .as_ref()?
            .get("reason")?
            .as_str()
    }

    /// §4.14: an upstream quota or Credit refusal is a Provider failure of
    /// this Provider, never the downstream caller's own quota or balance.
    pub(crate) fn into_protocol_error(self, upstream_version: u32) -> ProtocolError {
        let versions = format!(
            "this AICC speaks contract version {AICC_CONTRACT_VERSION}, the upstream {upstream_version}"
        );
        if self.contract_mismatch() {
            let code = self
                .error
                .as_ref()
                .map(|error| error.code.as_str())
                .unwrap_or("invalid_request");
            return ProtocolError::new(
                ProtocolErrorKind::ProviderRejected,
                format!(
                    "contract mismatch with the upstream AICC ({versions}): {code}: {}",
                    self.error
                        .as_ref()
                        .map(|error| error.message.as_str())
                        .unwrap_or(&self.text)
                ),
            )
            .with_provider_code(Some("upstream_contract_mismatch".to_owned()))
            .with_details(Some(json!({
                "code": code,
                "downstream_contract_version": AICC_CONTRACT_VERSION,
                "upstream_contract_version": upstream_version,
            })));
        }
        let reason = self.upstream_reason().map(str::to_owned);
        let token_refused = self.token_refused();
        let Some(error) = self.error else {
            let kind = if token_refused {
                ProtocolErrorKind::Authentication
            } else {
                ProtocolErrorKind::ProviderRejected
            };
            return ProtocolError::new(kind, format!("upstream AICC: {}", self.text))
                .with_provider_code(
                    (kind == ProtocolErrorKind::Authentication)
                        .then(|| "upstream_token_refused".to_owned()),
                );
        };
        let retry_after = error
            .details
            .as_ref()
            .and_then(|details| details.get("retry_after_ms"))
            .and_then(Value::as_u64)
            .map(Duration::from_millis);
        let details = Some(json!({
            "code": error.code.as_str(),
            "details": error.details,
        }));
        let (kind, message, provider_code) = match error.code {
            AiccErrorCode::QuotaExhausted => (
                ProtocolErrorKind::ProviderRejected,
                format!("upstream AICC quota exhausted: {}", error.message),
                Some("upstream_quota_exhausted".to_owned()),
            ),
            AiccErrorCode::CreditInsufficient => (
                ProtocolErrorKind::ProviderRejected,
                format!(
                    "upstream AICC has insufficient credits for this Provider: {}",
                    error.message
                ),
                Some("upstream_credit_insufficient".to_owned()),
            ),
            AiccErrorCode::ResourceNotPermitted => (
                ProtocolErrorKind::ProviderRejected,
                format!(
                    "upstream AICC does not permit this model{}: {}",
                    reason
                        .map(|reason| format!(" ({reason})"))
                        .unwrap_or_default(),
                    error.message
                ),
                Some("upstream_resource_not_permitted".to_owned()),
            ),
            AiccErrorCode::QuotaUnavailable => (
                ProtocolErrorKind::Transport,
                format!("upstream AICC quota service is unavailable: {}", error.message),
                Some("upstream_quota_unavailable".to_owned()),
            ),
            AiccErrorCode::ContextLengthExceeded => (
                ProtocolErrorKind::ContextLengthExceeded,
                error.message.clone(),
                Some(crate::error::OPENAI_CONTEXT_LENGTH_EXCEEDED.to_owned()),
            ),
            AiccErrorCode::Timeout => (
                ProtocolErrorKind::Timeout,
                format!("upstream AICC timed out: {}", error.message),
                error.provider_code.clone(),
            ),
            AiccErrorCode::Cancelled => (
                ProtocolErrorKind::Cancelled,
                format!("upstream AICC cancelled the call: {}", error.message),
                None,
            ),
            AiccErrorCode::ProviderError
            | AiccErrorCode::ProviderStartFailed
            | AiccErrorCode::NoProviderAvailable
            | AiccErrorCode::NoCandidateModel
            | AiccErrorCode::InternalError => (
                if error.retriable {
                    ProtocolErrorKind::Transport
                } else {
                    ProtocolErrorKind::ProviderRejected
                },
                format!("upstream AICC {}: {}", error.code.as_str(), error.message),
                error.provider_code.clone(),
            ),
            _ => (
                ProtocolErrorKind::ProviderRejected,
                format!("upstream AICC refused the call ({}): {}", error.code.as_str(), error.message),
                Some(format!("upstream_{}", error.code.as_str())),
            ),
        };
        ProtocolError::new(kind, message)
            .with_provider_code(provider_code)
            .with_retry_after(retry_after)
            .with_details(details)
    }
}

/// Reads an upstream artifact through its `artifact/open`: POST with the
/// object (or registered URL) in a JSON body and the Bearer token.
struct AiccArtifactDownload;

#[async_trait]
impl ArtifactDownloadProtocol for AiccArtifactDownload {
    fn encode_download(
        &self,
        url: &str,
        context: &CodecContext,
    ) -> ProtocolResultValue<HttpRequest> {
        context.validate()?;
        let target = Url::parse(url)
            .map_err(|_| ProtocolError::invalid_request("artifact URL is invalid"))?;
        let base = Url::parse(&context.base_url)
            .map_err(|_| ProtocolError::invalid_configuration("codec base URL is invalid"))?;
        let open_path = format!("{}/{ARTIFACT_OPEN_PATH}", base.path().trim_end_matches('/'));
        let same_origin = target.scheme() == base.scheme()
            && target.host_str() == base.host_str()
            && target.port_or_known_default() == base.port_or_known_default();
        if !same_origin
            || target.path() != open_path
            || !target.username().is_empty()
            || target.password().is_some()
            || target.fragment().is_some()
        {
            return Err(ProtocolError::invalid_request(
                "artifact URL is not an artifact of this upstream AICC",
            ));
        }
        let pairs = target.query_pairs().into_owned().collect::<BTreeMap<_, _>>();
        let body = match (pairs.len(), pairs.get("obj_id"), pairs.get("url")) {
            (1, Some(obj_id), None) => json!({"obj_id": obj_id}),
            (1, None, Some(url)) => json!({"url": url}),
            _ => {
                return Err(ProtocolError::invalid_request(
                    "artifact URL names no upstream artifact",
                ))
            }
        };
        let mut open = target.clone();
        open.set_query(None);
        let mut request = HttpRequest::new(Method::POST, open.to_string());
        context
            .credential
            .as_ref()
            .ok_or_else(|| {
                ProtocolError::new(
                    ProtocolErrorKind::Authentication,
                    "artifact download credential is missing",
                )
            })?
            .apply(&mut request.headers)?;
        request
            .headers
            .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        request.body = HttpBody::Json(body);
        request.timeout = Some(context.limits.request_timeout);
        request.max_request_bytes = Some(context.limits.max_request_bytes);
        request.max_response_bytes = Some(context.limits.max_response_bytes);
        Ok(request)
    }
}

#[cfg(test)]
#[path = "aicc_krpc_tests.rs"]
mod tests;
