use super::{
    foreign_provider_state_text, sse_frame_stream, AdapterDescriptor, AdapterStatus, CodecCall,
    CredentialKind, ExecutionMode, HttpBody, HttpRequest, HttpResponse, OperationBinding,
    OperationCodec, OperationDescriptor, ProtocolError, ProtocolErrorKind, ProtocolEvent,
    ProtocolExecution, ProtocolOutput, ProtocolResultValue, ProtocolStream, SseConfig, SseFrame,
    StreamingHttpResponse,
};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use buckyos_api::{
    features, AiContent, AiMessage, AiRole, AiToolCall, AiToolResultContent, AiUsage, AiccCall,
    AiccExecutionMode, ApiType, LlmChatInvokeRequest, LlmResponseFormat, LlmResponseFormatType,
    ResourceRef, VisionCaptionRequest, VisionOcrRequest,
};
use futures_util::{stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use reqwest::Method;
#[cfg(test)]
use reqwest::StatusCode;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

pub(crate) const CLAUDE_PROTOCOL_FAMILY_ID: &str = "claude";
pub(crate) const CLAUDE_MESSAGES_ADAPTER_ID: &str = "claude-messages";
pub(crate) const CLAUDE_MESSAGES_OPERATION_ID: &str = "messages.create";
pub(crate) const CLAUDE_MESSAGES_VERSION: &str = "2023-06-01";
pub(crate) const LEGACY_CLAUDE_MESSAGES_ADAPTER_ID: &str = "legacy-claude-messages";

/// The first-party Messages API takes requests up to 128 MB
/// (https://platform.claude.com/docs/en/build-with-claude/pdf-support).
const MAX_REQUEST_BYTES: usize = 128 * 1000 * 1000;
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
// `max_tokens` is mandatory on the wire; this ceiling (clamped to the model's
// own limit during call lowering) leaves room for thinking plus a long answer.
const DEFAULT_MAX_OUTPUT_TOKENS: u64 = 32_000;
const CLAUDE_PROVIDER_NAMESPACE: &str = "claude";

pub(crate) fn claude_messages_adapter() -> (AdapterDescriptor, super::CodecRegistration) {
    let codec = ClaudeMessagesCodec::new();
    let descriptor = codec.adapter_descriptor();
    (
        descriptor,
        super::CodecRegistration {
            operation_codecs: vec![
                Arc::new(codec),
                Arc::new(ClaudeMessagesCodec::new_for(ApiType::VisionOcr)),
                Arc::new(ClaudeMessagesCodec::new_for(ApiType::VisionCaption)),
            ],
            native_task_codecs: Vec::new(),
        },
    )
}

/// Messages as compatible vendors implement it rather than as Anthropic
/// documents it: `max_tokens` may be omitted and temperature goes up to 2.
pub(crate) fn legacy_claude_messages_adapter() -> (AdapterDescriptor, super::CodecRegistration) {
    let codecs = [ApiType::Llm, ApiType::VisionOcr, ApiType::VisionCaption]
        .map(ClaudeMessagesCodec::legacy_for);
    let mut descriptor = codecs[0].adapter_descriptor();
    descriptor.protocol_adapter_id = LEGACY_CLAUDE_MESSAGES_ADAPTER_ID.to_string();
    descriptor.base_adapter_id = Some(CLAUDE_MESSAGES_ADAPTER_ID.to_string());
    descriptor.custom_provider_selectable = true;
    (
        descriptor,
        super::CodecRegistration {
            operation_codecs: codecs
                .into_iter()
                .map(|codec| Arc::new(codec) as Arc<dyn OperationCodec>)
                .collect(),
            native_task_codecs: Vec::new(),
        },
    )
}

#[derive(Debug, Clone)]
pub(crate) struct ClaudeMessagesCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
    max_tokens_required: bool,
    max_temperature: f64,
}

impl ClaudeMessagesCodec {
    pub(crate) fn new() -> Self {
        Self::new_for(ApiType::Llm)
    }

    pub(crate) fn new_for(api_type: ApiType) -> Self {
        Self {
            descriptor: claude_messages_operation_descriptor(),
            api_type,
            max_tokens_required: true,
            max_temperature: 1.0,
        }
    }

    pub(crate) fn legacy_for(api_type: ApiType) -> Self {
        let mut descriptor = claude_messages_operation_descriptor();
        for binding in &mut descriptor.bindings {
            binding.default_max_output_tokens = None;
        }
        Self {
            descriptor,
            api_type,
            max_tokens_required: false,
            max_temperature: 2.0,
        }
    }

    pub(crate) fn adapter_descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            protocol_family_id: CLAUDE_PROTOCOL_FAMILY_ID.to_string(),
            protocol_adapter_id: CLAUDE_MESSAGES_ADAPTER_ID.to_string(),
            interface_generation: CLAUDE_MESSAGES_VERSION.to_string(),
            base_adapter_id: None,
            status: AdapterStatus::Stable,
            custom_provider_selectable: true,
            default_base_url: super::DEFAULT_CLIENT_BASE_URL.to_owned(),
            probe: Some(super::AdapterProbe::new("{origin}", "v1/messages")),
            credential: super::AdapterCredentialContract::named_header("x-api-key"),
            operations: BTreeMap::from([(
                self.descriptor.operation_id.clone(),
                self.descriptor.clone(),
            )]),
        }
    }

    fn encode_chat(
        &self,
        request: &LlmChatInvokeRequest,
        call: &CodecCall<'_>,
    ) -> ProtocolResultValue<HttpRequest> {
        if request.messages.len() > 100_000 {
            return Err(ProtocolError::invalid_request(
                "Claude Messages request exceeds the 100000-message limit",
            ));
        }
        for message in &request.messages {
            message.validate().map_err(|error| {
                ProtocolError::invalid_request(format!("invalid canonical message: {error}"))
            })?;
        }
        validate_message_sequence(&request.messages)?;
        validate_canonical_options(request)?;
        call.context
            .ignore_unsupported_options("Claude Messages", &[("seed", request.seed.is_some())]);

        let provider_model_id =
            required_string(&call.input.resolved_parameters, "provider_model_id")?;
        let max_tokens = resolved_u64(&call.input.resolved_parameters, "max_tokens")?
            .or(request.max_output_tokens);
        if self.max_tokens_required && max_tokens.is_none() {
            return Err(ProtocolError::invalid_request(
                "Claude Messages requires max_output_tokens or resolved max_tokens",
            ));
        }

        let (system, messages) = encode_messages(&request.messages, call.context)?;
        if messages.is_empty() {
            return Err(ProtocolError::invalid_request(
                "Claude Messages requires at least one conversation message",
            ));
        }
        let mut body = Map::new();
        body.insert("model".to_string(), Value::String(provider_model_id));
        body.insert("messages".to_string(), Value::Array(messages));
        if let Some(max_tokens) = max_tokens {
            body.insert("max_tokens".to_string(), Value::from(max_tokens));
        }
        if !system.is_empty() {
            body.insert("system".to_string(), Value::Array(system));
        }
        if !request.tools.is_empty() {
            body.insert("tools".to_string(), encode_tools(request)?);
        }
        // Sampling parameters are forwarded only when the caller supplied them. Models that
        // reject explicit sampling parameters (Claude 5.5 family) are handled one layer up:
        // `claude.provider.json` and `openrouter.provider.json` remove `/temperature`, `/top_p`
        // and `/top_k` for those models, so the values never reach this codec.
        if let Some(temperature) = request.temperature {
            let temperature = if self.max_temperature > 1.0 {
                if !(0.0..=self.max_temperature).contains(&temperature) {
                    return Err(ProtocolError::invalid_request(format!(
                        "Messages temperature must be between 0 and {}",
                        self.max_temperature
                    )));
                }
                serde_json::Number::from_f64(temperature)
                    .map(Value::Number)
                    .ok_or_else(|| ProtocolError::invalid_request("temperature must be finite"))?
            } else {
                finite_number("temperature", temperature)?
            };
            body.insert("temperature".to_string(), temperature);
        }
        if let Some(top_p) = request.top_p {
            body.insert("top_p".to_string(), finite_number("top_p", top_p)?);
        }
        if !request.stop.is_empty() {
            if request.stop.iter().any(|sequence| sequence.is_empty()) {
                return Err(ProtocolError::invalid_request(
                    "Claude stop sequences must not be empty",
                ));
            }
            body.insert(
                "stop_sequences".to_string(),
                serde_json::to_value(&request.stop).map_err(invalid_request_json)?,
            );
        }
        if request.execution_mode == AiccExecutionMode::Stream {
            body.insert("stream".to_string(), Value::Bool(true));
        }
        apply_resolved_parameters(
            &mut body,
            &call.input.resolved_parameters,
            self.max_temperature,
        )?;
        apply_response_format(&mut body, request.response_format.as_ref())?;

        let mut headers = HeaderMap::new();
        headers.insert(
            "anthropic-version",
            HeaderValue::from_static(CLAUDE_MESSAGES_VERSION),
        );
        let credential = call.context.credential.as_ref().ok_or_else(|| {
            ProtocolError::new(
                ProtocolErrorKind::Authentication,
                "Claude Messages requires a resolved x-api-key credential",
            )
        })?;
        if credential.audit().kind != CredentialKind::NamedHeader {
            return Err(ProtocolError::new(
                ProtocolErrorKind::Authentication,
                "Claude Messages requires a named-header credential",
            ));
        }
        credential.apply(&mut headers)?;
        let mut wire_request = HttpRequest::new(
            Method::POST,
            claude_messages_endpoint(&call.context.base_url)?,
        );
        wire_request.headers = headers;
        wire_request.body = HttpBody::Json(Value::Object(body));
        wire_request.timeout = Some(call.context.limits.request_timeout);
        wire_request.max_request_bytes = Some(
            call.context
                .limits
                .max_request_bytes
                .min(self.descriptor.max_request_bytes),
        );
        wire_request.max_response_bytes = Some(
            call.context
                .limits
                .max_response_bytes
                .min(self.descriptor.max_response_bytes),
        );
        Ok(wire_request)
    }
}

fn claude_messages_endpoint(base_url: &str) -> ProtocolResultValue<String> {
    let base_url = base_url.trim_end_matches('/');
    let endpoint = if base_url.ends_with("/v1") {
        format!("{base_url}/messages")
    } else {
        format!("{base_url}/v1/messages")
    };
    reqwest::Url::parse(&endpoint).map_err(|_| {
        ProtocolError::invalid_configuration("Claude Messages endpoint URL is invalid")
    })?;
    Ok(endpoint)
}

#[async_trait]
impl OperationCodec for ClaudeMessagesCodec {
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::UrlOrBytes
    }

    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        self.api_type
    }

    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        self.descriptor
            .binding(self.api_type)
            .expect("Claude Messages codec binding")
            .execution_modes
            .clone()
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        call.context.validate()?;
        call.input
            .validate_for(self.descriptor.binding(call.api_type)?)?;
        match &call.input.canonical_request {
            AiccCall::ChatCompletionsCreate(request) => self.encode_chat(request, call),
            AiccCall::VisionOcr(request) if self.api_type == ApiType::VisionOcr => {
                self.encode_chat(&ocr_chat_request(request, call.context)?, call)
            }
            AiccCall::VisionCaption(request) if self.api_type == ApiType::VisionCaption => {
                self.encode_chat(&caption_chat_request(request), call)
            }
            _ => Err(ProtocolError::invalid_request(
                "Claude Messages only accepts chat.completions.create",
            )),
        }
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        if !response.status.is_success() {
            return Err(decode_error_response(response));
        }
        if is_event_stream(&response.headers) {
            return Err(ProtocolError::invalid_response(
                "Claude event-stream response must use the streaming decoder",
            )
            .with_request_id(Some(response.request_id)));
        }
        let execution = decode_immediate_response(response)?;
        Ok(normalize_claude_api_output(execution, self.api_type))
    }

    async fn decode_stream(
        &self,
        response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ProtocolStream> {
        decode_incremental_stream(response, self.descriptor.max_response_bytes).await
    }
}

pub(crate) fn claude_messages_operation_descriptor() -> OperationDescriptor {
    let mut binding = OperationBinding::new(
        ApiType::Llm,
        [ExecutionMode::Immediate, ExecutionMode::Stream],
    );
    binding.supported_features = BTreeSet::from([
        features::TOOL_CALL.to_string(),
        features::JSON_SCHEMA.to_string(),
        features::VISION.to_string(),
        features::DOCUMENT.to_string(),
        features::PLAN.to_string(),
        features::WEB_SEARCH.to_string(),
    ]);
    binding.default_max_output_tokens = Some(DEFAULT_MAX_OUTPUT_TOKENS);
    OperationDescriptor {
        operation_id: CLAUDE_MESSAGES_OPERATION_ID.to_string(),
        bindings: vec![
            binding,
            OperationBinding::new(ApiType::VisionOcr, [ExecutionMode::Immediate]),
            OperationBinding::new(ApiType::VisionCaption, [ExecutionMode::Immediate]),
        ],
        supports_cancel: false,
        supports_webhook: false,
        max_request_bytes: MAX_REQUEST_BYTES,
        max_response_bytes: MAX_RESPONSE_BYTES,
    }
}

fn ocr_chat_request(
    request: &VisionOcrRequest,
    context: &super::CodecContext,
) -> ProtocolResultValue<LlmChatInvokeRequest> {
    let mime = match &request.document {
        ResourceRef::Base64 { mime, .. } => mime.as_str(),
        ResourceRef::Url { mime_hint, .. } => mime_hint.as_deref().unwrap_or_default(),
        ResourceRef::NamedObject { .. } => context
            .materialized_resource(&request.document)?
            .mime
            .as_str(),
    };
    let content = if mime.to_ascii_lowercase().starts_with("image/") {
        AiContent::Image {
            source: request.document.clone(),
        }
    } else {
        AiContent::Document {
            source: request.document.clone(),
            title: Some("document".to_string()),
        }
    };
    Ok(vision_chat_request(
        &request.exact_model,
        request.execution_mode,
        "Extract all visible text from this document.",
        content,
    ))
}

fn caption_chat_request(request: &VisionCaptionRequest) -> LlmChatInvokeRequest {
    vision_chat_request(
        &request.exact_model,
        request.execution_mode,
        "Describe this image accurately.",
        AiContent::Image {
            source: request.image.clone(),
        },
    )
}

fn vision_chat_request(
    exact_model: &str,
    execution_mode: AiccExecutionMode,
    prompt: &str,
    resource: AiContent,
) -> LlmChatInvokeRequest {
    let mut request = LlmChatInvokeRequest::new(
        exact_model,
        vec![AiMessage::new(
            AiRole::User,
            vec![
                AiContent::Text {
                    text: prompt.to_string(),
                },
                resource,
            ],
        )],
    );
    request.execution_mode = execution_mode;
    request.max_output_tokens = Some(4096);
    request
}

fn normalize_claude_api_output(
    execution: ProtocolExecution,
    api_type: ApiType,
) -> ProtocolExecution {
    let ProtocolExecution::Immediate(mut output) = execution else {
        return execution;
    };
    if !matches!(api_type, ApiType::VisionOcr | ApiType::VisionCaption) {
        return ProtocolExecution::Immediate(output);
    }
    let text = output
        .value
        .get("message")
        .and_then(|value| serde_json::from_value::<AiMessage>(value.clone()).ok())
        .map(|message| {
            message
                .content
                .into_iter()
                .filter_map(|content| match content {
                    AiContent::Text { text } => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    output.value = match api_type {
        ApiType::VisionOcr => json!({"text":text,"pages":[],"artifacts":{}}),
        ApiType::VisionCaption => json!({"captions":[{"text":text,"confidence":null}]}),
        _ => unreachable!(),
    };
    ProtocolExecution::Immediate(output)
}

fn validate_canonical_options(request: &LlmChatInvokeRequest) -> ProtocolResultValue<()> {
    if request.output.is_some() {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "Claude Messages does not support output media options",
        ));
    }
    Ok(())
}

fn apply_response_format(
    body: &mut Map<String, Value>,
    format: Option<&LlmResponseFormat>,
) -> ProtocolResultValue<()> {
    let Some(format) = format else {
        return Ok(());
    };
    if matches!(format.format_type, LlmResponseFormatType::Text) {
        return Ok(());
    }
    let schema = format.json_schema.as_ref().ok_or_else(|| {
        ProtocolError::invalid_request("Claude json_schema response format requires a schema")
    })?;
    if !schema.schema.is_object() {
        return Err(ProtocolError::invalid_request(
            "Claude json_schema response format schema must be an object",
        ));
    }
    let output_config = body
        .entry("output_config".to_string())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| ProtocolError::invalid_request("Claude output_config must be an object"))?;
    if output_config.contains_key("format") {
        return Err(ProtocolError::invalid_request(
            "Claude output_config.format conflicts with canonical response_format",
        ));
    }
    output_config.insert(
        "format".to_string(),
        json!({"type": "json_schema", "schema": schema.schema}),
    );
    Ok(())
}

fn required_string(parameters: &BTreeMap<String, Value>, key: &str) -> ProtocolResultValue<String> {
    parameters
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            ProtocolError::invalid_request(format!("resolved {key} must be a non-empty string"))
        })
}

fn resolved_u64(
    parameters: &BTreeMap<String, Value>,
    key: &str,
) -> ProtocolResultValue<Option<u64>> {
    parameters
        .get(key)
        .map(|value| {
            value.as_u64().ok_or_else(|| {
                ProtocolError::invalid_request(format!(
                    "resolved {key} must be an unsigned integer"
                ))
            })
        })
        .transpose()
}

fn finite_number(name: &str, value: f64) -> ProtocolResultValue<Value> {
    if !(0.0..=1.0).contains(&value) {
        return Err(ProtocolError::invalid_request(format!(
            "{name} must be between 0 and 1"
        )));
    }
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| ProtocolError::invalid_request(format!("{name} must be finite")))
}

fn invalid_request_json(error: serde_json::Error) -> ProtocolError {
    ProtocolError::invalid_request(format!("failed to encode Claude request: {error}"))
}

fn encode_messages(
    messages: &[AiMessage],
    context: &super::CodecContext,
) -> ProtocolResultValue<(Vec<Value>, Vec<Value>)> {
    let mut system = Vec::new();
    let mut wire_messages = Vec::new();
    for group in messages.chunk_by(|a, b| a.role == AiRole::Tool && b.role == AiRole::Tool) {
        let message = &group[0];
        match message.role {
            AiRole::System | AiRole::Developer => {
                for block in &message.content {
                    let AiContent::Text { text } = block else {
                        return Err(ProtocolError::invalid_request(
                            "Claude system instructions only accept text content",
                        ));
                    };
                    system.push(json!({"type": "text", "text": text}));
                }
            }
            AiRole::User | AiRole::Assistant => {
                let content = encode_message_content(message.role, &message.content, context)?;
                if content.is_empty() {
                    return Err(ProtocolError::invalid_request(
                        "Claude message has no representable content blocks",
                    ));
                }
                wire_messages.push(json!({
                    "role": message.role.as_str(),
                    "content": content
                }));
            }
            AiRole::Tool => wire_messages.push(json!({
                "role": "user",
                "content": group.iter().flat_map(|message| &message.content)
                    .map(|block| encode_content(block, true, context))
                    .collect::<ProtocolResultValue<Vec<_>>>()?
            })),
        }
    }
    Ok((system, wire_messages))
}

fn encode_message_content(
    role: AiRole,
    content: &[AiContent],
    context: &super::CodecContext,
) -> ProtocolResultValue<Vec<Value>> {
    let mut encoded = Vec::new();
    for block in content {
        if let AiContent::ProviderState {
            source,
            provider,
            value,
        } = block
        {
            if !super::provider_state_is_native(source, &context.state_coordinate) {
                if let Some(text) = foreign_provider_state_text(provider, value) {
                    encoded.push(encode_content(&AiContent::Text { text }, true, context)?);
                }
                continue;
            }
        }

        let allowed = match role {
            AiRole::User => matches!(
                block,
                AiContent::Text { .. } | AiContent::Image { .. } | AiContent::Document { .. }
            ),
            AiRole::Assistant => matches!(
                block,
                AiContent::Text { .. }
                    | AiContent::ToolUse { .. }
                    | AiContent::Thinking { .. }
                    | AiContent::ProviderState { .. }
            ),
            _ => false,
        };
        if !allowed {
            return Err(ProtocolError::invalid_request(format!(
                "Claude {} message contains an invalid content block",
                role.as_str()
            )));
        }
        encoded.push(encode_content(block, true, context)?);
    }
    Ok(encoded)
}

fn validate_message_sequence(messages: &[AiMessage]) -> ProtocolResultValue<()> {
    let mut saw_conversation = false;
    let mut pending_tool_uses = BTreeSet::new();
    for group in messages.chunk_by(|a, b| a.role == AiRole::Tool && b.role == AiRole::Tool) {
        let message = &group[0];
        if matches!(message.role, AiRole::System | AiRole::Developer) {
            if saw_conversation {
                return Err(ProtocolError::invalid_request(
                    "Claude system instructions must precede conversation messages",
                ));
            }
            continue;
        }
        saw_conversation = true;
        if !pending_tool_uses.is_empty() {
            if message.role != AiRole::Tool {
                return Err(ProtocolError::invalid_request(
                    "Claude tool results must immediately follow assistant tool use",
                ));
            }
            let result_ids = group
                .iter()
                .flat_map(|message| &message.content)
                .map(|content| match content {
                    AiContent::ToolResult { call_id, .. } => Ok(call_id.clone()),
                    _ => Err(ProtocolError::invalid_request(
                        "Claude tool message may contain only tool results",
                    )),
                })
                .collect::<ProtocolResultValue<BTreeSet<_>>>()?;
            if result_ids.len()
                != group
                    .iter()
                    .map(|message| message.content.len())
                    .sum::<usize>()
                || result_ids != pending_tool_uses
            {
                return Err(ProtocolError::invalid_request(
                    "Claude tool results must match every immediately preceding tool use",
                ));
            }
            pending_tool_uses.clear();
            continue;
        }
        if message.role == AiRole::Tool {
            return Err(ProtocolError::invalid_request(
                "Claude tool result has no immediately preceding tool use",
            ));
        }
        if message.role == AiRole::Assistant {
            for call_id in message.content.iter().filter_map(|content| match content {
                AiContent::ToolUse { call_id, .. } => Some(call_id),
                _ => None,
            }) {
                if !pending_tool_uses.insert(call_id.clone()) {
                    return Err(ProtocolError::invalid_request(
                        "Claude assistant tool_use IDs must be unique",
                    ));
                }
            }
        }
    }
    if !pending_tool_uses.is_empty() {
        return Err(ProtocolError::invalid_request(
            "Claude assistant tool use is missing its following tool result",
        ));
    }
    Ok(())
}

fn encode_content(
    content: &AiContent,
    allow_provider_state: bool,
    context: &super::CodecContext,
) -> ProtocolResultValue<Value> {
    match content {
        AiContent::Text { text } => Ok(json!({"type": "text", "text": text})),
        AiContent::Image { source } => Ok(json!({
            "type": "image",
            "source": encode_resource(source, context)?
        })),
        AiContent::Document { source, title } => {
            let mut block = Map::from_iter([
                ("type".to_string(), Value::String("document".to_string())),
                ("source".to_string(), encode_resource(source, context)?),
            ]);
            if let Some(title) = title {
                block.insert("title".to_string(), Value::String(title.clone()));
            }
            Ok(Value::Object(block))
        }
        AiContent::ToolUse {
            call_id,
            name,
            args,
        } => Ok(json!({
            "type": "tool_use", "id": call_id, "name": name, "input": args
        })),
        AiContent::ToolResult {
            call_id,
            content,
            is_error,
        } => Ok(json!({
            "type": "tool_result",
            "tool_use_id": call_id,
            "content": content.iter().map(|item| encode_tool_result_content(item, context))
                .collect::<ProtocolResultValue<Vec<_>>>()?,
            "is_error": is_error
        })),
        AiContent::Thinking {
            summary,
            text,
            provider_metadata,
            ..
        } => {
            if summary.is_some() {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "Claude thinking blocks do not accept canonical summaries",
                ));
            }
            let signature = provider_metadata
                .as_ref()
                .and_then(|metadata| metadata.get("signature"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    ProtocolError::invalid_request(
                        "Claude thinking input must retain provider_metadata.signature",
                    )
                })?;
            Ok(json!({
                "type": "thinking",
                "thinking": text.as_deref().unwrap_or_default(),
                "signature": signature
            }))
        }
        AiContent::ProviderState { source, value, .. } => {
            if allow_provider_state
                && super::provider_state_is_native(source, &context.state_coordinate)
                && value.is_object()
            {
                Ok(value.clone())
            } else {
                Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "content block cannot be represented by Claude Messages",
                ))
            }
        }
    }
}

fn encode_tool_result_content(
    content: &AiToolResultContent,
    context: &super::CodecContext,
) -> ProtocolResultValue<Value> {
    match content {
        AiToolResultContent::Text { text } => Ok(json!({"type": "text", "text": text})),
        AiToolResultContent::Image { source } => Ok(json!({
            "type": "image", "source": encode_resource(source, context)?
        })),
        AiToolResultContent::Document { source, title } => {
            let mut block = Map::from_iter([
                ("type".to_string(), Value::String("document".to_string())),
                ("source".to_string(), encode_resource(source, context)?),
            ]);
            if let Some(title) = title {
                block.insert("title".to_string(), Value::String(title.clone()));
            }
            Ok(Value::Object(block))
        }
    }
}

fn encode_resource(
    resource: &ResourceRef,
    context: &super::CodecContext,
) -> ProtocolResultValue<Value> {
    // Materialization may have handed this resource over as a URL because the
    // protocol takes one (`ResourceInputForm`), in which case there are no
    // bytes to inline and the URL is the only usable form.
    if let Some(url) = context.materialized_url(resource) {
        return Ok(json!({"type": "url", "url": url}));
    }
    match resource {
        ResourceRef::Base64 { mime, data_base64 } => Ok(json!({
            "type": "base64", "media_type": mime, "data": data_base64
        })),
        ResourceRef::Url { url, .. } => Ok(json!({"type": "url", "url": url})),
        ResourceRef::NamedObject { .. } => {
            let materialized = context.materialized_resource(resource)?;
            Ok(json!({
                "type": "base64",
                "media_type": materialized.mime,
                "data": STANDARD.encode(&materialized.bytes)
            }))
        }
    }
}

fn encode_tools(request: &LlmChatInvokeRequest) -> ProtocolResultValue<Value> {
    let tools = request
        .tools
        .iter()
        .map(|tool| {
            if tool.tool_type != "function" {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "Claude Messages only maps function tools",
                ));
            }
            if tool.output_schema.is_some() {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "Claude Messages does not map tool output_schema",
                ));
            }
            if tool.name.trim().is_empty() || !tool.args_json_schema.is_object() {
                return Err(ProtocolError::invalid_request(
                    "Claude tool name must be non-empty and input schema must be an object",
                ));
            }
            Ok(json!({
                "name": tool.name,
                "description": tool.description,
                "input_schema": tool.args_json_schema
            }))
        })
        .collect::<ProtocolResultValue<Vec<_>>>()?;
    Ok(Value::Array(tools))
}

fn apply_resolved_parameters(
    body: &mut Map<String, Value>,
    parameters: &BTreeMap<String, Value>,
    max_temperature: f64,
) -> ProtocolResultValue<()> {
    const ALLOWED: &[&str] = &[
        "max_tokens",
        "metadata",
        "output_config",
        "service_tier",
        "stop_sequences",
        "stream",
        "temperature",
        "thinking",
        "tool_choice",
        "top_k",
        "top_p",
    ];
    for (name, value) in parameters {
        if matches!(name.as_str(), "provider_model_id" | "stream") {
            continue;
        }
        if name == "web_search" {
            let enabled = value.as_bool().ok_or_else(|| {
                ProtocolError::invalid_request("resolved Claude web_search must be a boolean")
            })?;
            if enabled {
                body.entry("tools")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .ok_or_else(|| ProtocolError::invalid_request("Claude tools must be an array"))?
                    .push(json!({"type": "web_search_20250305", "name": "web_search"}));
            }
            continue;
        }
        if !ALLOWED.contains(&name.as_str()) {
            return Err(ProtocolError::invalid_request(format!(
                "resolved Claude parameter `{name}` is not supported"
            )));
        }
        let valid = match name.as_str() {
            "max_tokens" | "top_k" => value.as_u64().is_some(),
            "temperature" => value
                .as_f64()
                .is_some_and(|value| value.is_finite() && (0.0..=max_temperature).contains(&value)),
            "top_p" => value
                .as_f64()
                .is_some_and(|value| value.is_finite() && (0.0..=1.0).contains(&value)),
            "metadata" | "output_config" | "thinking" | "tool_choice" => value.is_object(),
            "stop_sequences" => value
                .as_array()
                .is_some_and(|values| values.iter().all(Value::is_string)),
            "service_tier" => value.is_string(),
            "stream" => value.is_boolean(),
            _ => false,
        };
        if !valid {
            return Err(ProtocolError::invalid_request(format!(
                "resolved Claude parameter `{name}` has an invalid type"
            )));
        }
        if matches!(name.as_str(), "temperature" | "top_p" | "stop_sequences")
            && body.contains_key(name)
        {
            continue;
        }
        body.insert(name.clone(), value.clone());
    }
    Ok(())
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/event-stream"))
}

fn decode_immediate_response(response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
    if let Some(content_type) = response.headers.get(CONTENT_TYPE) {
        let media_type = content_type
            .to_str()
            .ok()
            .and_then(|value| value.split(';').next())
            .map(str::trim)
            .unwrap_or_default();
        if !media_type.eq_ignore_ascii_case("application/json")
            && !media_type.to_ascii_lowercase().ends_with("+json")
        {
            return Err(ProtocolError::invalid_response(
                "Claude JSON response has an invalid content type",
            )
            .with_request_id(Some(response.request_id)));
        }
    }
    let value: Value = serde_json::from_slice(&response.body).map_err(|error| {
        ProtocolError::invalid_response(format!("Claude response is not valid JSON: {error}"))
            .with_request_id(Some(response.request_id.clone()))
    })?;
    let normalized = normalize_message(&value)
        .map_err(|error| error.with_request_id(Some(response.request_id.clone())))?;
    Ok(ProtocolExecution::Immediate(normalized))
}

fn normalize_message(message: &Value) -> ProtocolResultValue<ProtocolOutput> {
    let object = message.as_object().ok_or_else(|| {
        ProtocolError::invalid_response("Claude message response must be an object")
    })?;
    if object.get("type").and_then(Value::as_str) != Some("message")
        || object.get("role").and_then(Value::as_str) != Some("assistant")
    {
        return Err(ProtocolError::invalid_response(
            "Claude response must be an assistant message",
        ));
    }
    let content = object
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProtocolError::invalid_response("Claude response content must be an array")
        })?;
    let blocks = content
        .iter()
        .map(decode_content)
        .collect::<ProtocolResultValue<Vec<_>>>()?;
    let ai_message = AiMessage::new(AiRole::Assistant, blocks);
    ai_message.validate().map_err(|error| {
        ProtocolError::invalid_response(format!("invalid Claude response content: {error}"))
    })?;
    let usage = decode_usage(object.get("usage"))?;
    let tool_calls = ai_message.tool_calls();
    let finish_reason = object.get("stop_reason").cloned().unwrap_or(Value::Null);
    let value = normalized_value(&ai_message, &tool_calls, finish_reason)?;
    Ok(ProtocolOutput {
        value,
        usage: Some(usage),
        artifacts: Vec::new(),
    })
}

fn decode_content(value: &Value) -> ProtocolResultValue<AiContent> {
    let block_type = value
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_response("Claude content block is missing type"))?;
    match block_type {
        "text" => Ok(AiContent::Text {
            text: required_value_string(value, "text")?,
        }),
        "tool_use" => {
            let input = value
                .get("input")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    ProtocolError::invalid_response("Claude tool_use input must be an object")
                })?;
            Ok(AiContent::ToolUse {
                call_id: required_value_string(value, "id")?,
                name: required_value_string(value, "name")?,
                args: input.clone().into_iter().collect(),
            })
        }
        "thinking" => Ok(AiContent::Thinking {
            source: buckyos_api::ProviderStateCoordinate::unbound(),
            summary: None,
            text: Some(required_value_string(value, "thinking")?),
            provider_metadata: Some(
                json!({"signature": required_value_string(value, "signature")?}),
            ),
        }),
        _ => Ok(AiContent::ProviderState {
            source: buckyos_api::ProviderStateCoordinate::unbound(),
            provider: CLAUDE_PROVIDER_NAMESPACE.to_string(),
            value: value.clone(),
        }),
    }
}

fn required_value_string(value: &Value, field: &str) -> ProtocolResultValue<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            ProtocolError::invalid_response(format!(
                "Claude content field `{field}` must be a string"
            ))
        })
}

fn decode_usage(value: Option<&Value>) -> ProtocolResultValue<AiUsage> {
    let usage = value.and_then(Value::as_object).ok_or_else(|| {
        ProtocolError::invalid_response("successful Claude response is missing usage")
    })?;
    let input_tokens = usage
        .get("input_tokens")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            ProtocolError::invalid_response("Claude usage.input_tokens must be an unsigned integer")
        })?;
    let output_tokens = usage
        .get("output_tokens")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            ProtocolError::invalid_response(
                "Claude usage.output_tokens must be an unsigned integer",
            )
        })?;
    let input_tokens = input_tokens
        .checked_add(
            usage
                .get("cache_read_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        )
        .and_then(|tokens| {
            tokens.checked_add(
                usage
                    .get("cache_creation_input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            )
        })
        .ok_or_else(|| ProtocolError::invalid_response("Claude input usage overflow"))?;
    let total_tokens = input_tokens
        .checked_add(output_tokens)
        .ok_or_else(|| ProtocolError::invalid_response("Claude usage token total overflow"))?;
    Ok(AiUsage {
        input_tokens: Some(input_tokens),
        output_tokens: Some(output_tokens),
        total_tokens: Some(total_tokens),
        cache_read_input_tokens: usage.get("cache_read_input_tokens").and_then(Value::as_u64),
        cache_write_input_tokens: usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64),
        cache_write_1h_input_tokens: usage
            .get("cache_creation")
            .and_then(|v| v.get("ephemeral_1h_input_tokens"))
            .and_then(Value::as_u64),
        reasoning_tokens: None,
        image_units: None,
        audio_seconds: None,
        video_seconds: None,
        reference_images: None,
        request_units: None,
        characters: None,
        video_input_tokens: None,
        video_output_tokens: None,
        compute_seconds: None,
        megapixels: None,
        audio_input_tokens: None,
        image_input_tokens: None,
        audio_output_tokens: None,
        image_output_tokens: None,
        reported_cost: None,
        cost: None,
    })
}

#[derive(Serialize)]
struct NormalizedMessage<'a> {
    message: &'a AiMessage,
    tool_calls: &'a [AiToolCall],
    finish_reason: Value,
}

fn normalized_value(
    message: &AiMessage,
    tool_calls: &[AiToolCall],
    finish_reason: Value,
) -> ProtocolResultValue<Value> {
    serde_json::to_value(NormalizedMessage {
        message,
        tool_calls,
        finish_reason,
    })
    .map_err(|error| {
        ProtocolError::invalid_response(format!("failed to normalize Claude response: {error}"))
    })
}

fn decode_error_response(response: HttpResponse) -> ProtocolError {
    let parsed: Option<Value> = serde_json::from_slice(&response.body).ok();
    let provider_type = parsed
        .as_ref()
        .and_then(|value| value.pointer("/error/type"))
        .and_then(Value::as_str);
    let provider_message = parsed
        .as_ref()
        .and_then(|value| value.pointer("/error/message"))
        .and_then(Value::as_str)
        .unwrap_or("Claude request failed");
    let message = provider_type.map_or_else(
        || provider_message.to_string(),
        |kind| format!("Claude {kind}: {provider_message}"),
    );
    let kind = super::protocol_error_kind_from_http_status(response.status);
    ProtocolError::new(kind, message)
        .with_request_id(Some(response.request_id))
        .with_retry_after(response.retry_after)
}

#[derive(Debug)]
struct ClaudeStreamState {
    blocks: BTreeMap<usize, Value>,
    stopped_blocks: BTreeSet<usize>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    finish_reason: Value,
    started: bool,
    saw_message_stop: bool,
}

impl Default for ClaudeStreamState {
    fn default() -> Self {
        Self {
            blocks: BTreeMap::new(),
            stopped_blocks: BTreeSet::new(),
            input_tokens: None,
            output_tokens: None,
            finish_reason: Value::Null,
            started: false,
            saw_message_stop: false,
        }
    }
}

async fn decode_incremental_stream(
    response: StreamingHttpResponse,
    max_response_bytes: usize,
) -> ProtocolResultValue<ProtocolStream> {
    if !response.status.is_success() {
        let response = response
            .into_bounded_error_response(max_response_bytes)
            .await?;
        return Err(decode_error_response(response));
    }
    if !is_event_stream(&response.headers) {
        return Err(ProtocolError::invalid_response(
            "Claude streaming response must use text/event-stream",
        )
        .with_request_id(Some(response.request_id))
        .with_retry_after(response.retry_after));
    }
    let request_id = response.request_id.clone();
    let retry_after = response.retry_after;
    let frames = sse_frame_stream(
        response,
        SseConfig {
            termination_markers: Vec::new(),
            ..SseConfig::default()
        },
        max_response_bytes,
    )
    .await?;

    struct State {
        frames: super::SseFrameStream,
        claude: ClaudeStreamState,
        queued: VecDeque<ProtocolResultValue<ProtocolEvent>>,
        request_id: String,
        retry_after: Option<std::time::Duration>,
        finished: bool,
    }

    let state = State {
        frames,
        claude: ClaudeStreamState::default(),
        queued: VecDeque::new(),
        request_id,
        retry_after,
        finished: false,
    };
    let events = stream::unfold(state, |mut state| async move {
        loop {
            if let Some(event) = state.queued.pop_front() {
                return Some((event, state));
            }
            if state.finished {
                return None;
            }
            let result = match state.frames.next().await {
                Some(Ok(SseFrame::Event(event))) => {
                    decode_stream_event(event.event.as_deref(), &event.data, &mut state.claude)
                }
                Some(Ok(SseFrame::StreamEnd(_))) => {
                    state.finished = true;
                    if state.claude.saw_message_stop {
                        Ok(Vec::new())
                    } else {
                        Err(ProtocolError::invalid_response(
                            "Claude SSE ended before message_stop",
                        ))
                    }
                }
                Some(Ok(SseFrame::Terminated { .. })) => {
                    state.finished = true;
                    Err(ProtocolError::invalid_response(
                        "Claude SSE used an unexpected termination marker",
                    ))
                }
                Some(Err(error)) => {
                    state.finished = true;
                    Err(error)
                }
                None => {
                    state.finished = true;
                    if state.claude.saw_message_stop {
                        Ok(Vec::new())
                    } else {
                        Err(ProtocolError::invalid_response(
                            "Claude SSE ended before message_stop",
                        ))
                    }
                }
            };
            match result {
                Ok(events) => state.queued.extend(events.into_iter().map(Ok)),
                Err(error) => {
                    let request_id = error
                        .request_id
                        .clone()
                        .or_else(|| Some(state.request_id.clone()));
                    let retry_after = error.retry_after.or(state.retry_after);
                    state.queued.push_back(Err(error
                        .with_request_id(request_id)
                        .with_retry_after(retry_after)));
                    state.finished = true;
                }
            }
        }
    });
    Ok(ProtocolStream {
        events: Box::pin(events),
    })
}

fn decode_stream_event(
    event_name: Option<&str>,
    data: &str,
    state: &mut ClaudeStreamState,
) -> ProtocolResultValue<Vec<ProtocolEvent>> {
    if state.saw_message_stop {
        return Err(ProtocolError::invalid_response(
            "Claude SSE emitted an event after message_stop",
        ));
    }
    let value: Value = serde_json::from_str(data).map_err(|error| {
        ProtocolError::invalid_response(format!("Claude SSE data is not valid JSON: {error}"))
    })?;
    let event_type = value
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_response("Claude SSE event is missing type"))?;
    if event_name.is_some_and(|name| name != event_type) {
        return Err(ProtocolError::invalid_response(
            "Claude SSE event name does not match data type",
        ));
    }
    if !matches!(event_type, "ping" | "error" | "message_start") && !state.started {
        return Err(ProtocolError::invalid_response(
            "Claude SSE event arrived before message_start",
        ));
    }
    match event_type {
        "ping" => Ok(Vec::new()),
        "error" => Err(stream_error(&value)),
        "message_start" => {
            if state.started {
                return Err(ProtocolError::invalid_response(
                    "Claude SSE emitted message_start twice",
                ));
            }
            if value.pointer("/message/type").and_then(Value::as_str) != Some("message")
                || value.pointer("/message/role").and_then(Value::as_str) != Some("assistant")
            {
                return Err(ProtocolError::invalid_response(
                    "Claude message_start must contain an assistant message",
                ));
            }
            let usage = value
                .pointer("/message/usage")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    ProtocolError::invalid_response("Claude message_start is missing usage")
                })?;
            state.input_tokens = usage.get("input_tokens").and_then(Value::as_u64);
            state.output_tokens = usage.get("output_tokens").and_then(Value::as_u64);
            if state.input_tokens.is_none() || state.output_tokens.is_none() {
                return Err(ProtocolError::invalid_response(
                    "Claude message_start usage is invalid",
                ));
            }
            state.started = true;
            Ok(Vec::new())
        }
        "content_block_start" => {
            let index = event_index(&value)?;
            if index != state.blocks.len() {
                return Err(ProtocolError::invalid_response(
                    "Claude SSE content block indexes must be contiguous",
                ));
            }
            let block = value.get("content_block").cloned().ok_or_else(|| {
                ProtocolError::invalid_response(
                    "Claude content_block_start is missing content_block",
                )
            })?;
            if state.blocks.insert(index, block).is_some() {
                return Err(ProtocolError::invalid_response(
                    "Claude SSE started the same content block twice",
                ));
            }
            Ok(Vec::new())
        }
        "content_block_delta" => apply_content_delta(&value, state),
        "content_block_stop" => {
            let index = event_index(&value)?;
            if !state.stopped_blocks.insert(index) {
                return Err(ProtocolError::invalid_response(
                    "Claude SSE stopped the same content block twice",
                ));
            }
            let block = state.blocks.get_mut(&index).ok_or_else(|| {
                ProtocolError::invalid_response("Claude SSE stopped an unknown content block")
            })?;
            finalize_tool_input(block)?;
            let canonical = decode_content(block)?;
            if matches!(
                canonical,
                AiContent::Text { .. } | AiContent::Thinking { .. }
            ) {
                Ok(Vec::new())
            } else {
                Ok(vec![ProtocolEvent::Delta(
                    json!({"index": index, "content": canonical}),
                )])
            }
        }
        "message_delta" => {
            if let Some(reason) = value.pointer("/delta/stop_reason") {
                state.finish_reason = reason.clone();
            }
            if let Some(tokens) = value
                .pointer("/usage/output_tokens")
                .and_then(Value::as_u64)
            {
                state.output_tokens = Some(tokens);
            }
            Ok(Vec::new())
        }
        "message_stop" => {
            if state.blocks.len() != state.stopped_blocks.len() {
                return Err(ProtocolError::invalid_response(
                    "Claude SSE stopped before all content blocks completed",
                ));
            }
            state.saw_message_stop = true;
            let blocks = state
                .blocks
                .values()
                .map(decode_content)
                .collect::<ProtocolResultValue<Vec<_>>>()?;
            let message = AiMessage::new(AiRole::Assistant, blocks);
            message.validate().map_err(|error| {
                ProtocolError::invalid_response(format!("invalid Claude streamed content: {error}"))
            })?;
            let input_tokens = state.input_tokens.ok_or_else(|| {
                ProtocolError::invalid_response("Claude SSE final usage is missing input_tokens")
            })?;
            let output_tokens = state.output_tokens.ok_or_else(|| {
                ProtocolError::invalid_response("Claude SSE final usage is missing output_tokens")
            })?;
            let total_tokens = input_tokens.checked_add(output_tokens).ok_or_else(|| {
                ProtocolError::invalid_response("Claude SSE usage token total overflow")
            })?;
            let tool_calls = message.tool_calls();
            let output = ProtocolOutput {
                value: normalized_value(&message, &tool_calls, state.finish_reason.clone())?,
                usage: Some(AiUsage {
                    input_tokens: Some(input_tokens),
                    output_tokens: Some(output_tokens),
                    total_tokens: Some(total_tokens),
                    request_units: None,
                    ..AiUsage::default()
                }),
                artifacts: Vec::new(),
            };
            Ok(vec![ProtocolEvent::Final(output)])
        }
        _ => Ok(vec![ProtocolEvent::Delta(json!({
            "provider_state": {"provider": CLAUDE_PROVIDER_NAMESPACE, "value": value}
        }))]),
    }
}

fn event_index(value: &Value) -> ProtocolResultValue<usize> {
    value
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .ok_or_else(|| ProtocolError::invalid_response("Claude SSE content block index is invalid"))
}

fn apply_content_delta(
    value: &Value,
    state: &mut ClaudeStreamState,
) -> ProtocolResultValue<Vec<ProtocolEvent>> {
    let index = event_index(value)?;
    if state.stopped_blocks.contains(&index) {
        return Err(ProtocolError::invalid_response(
            "Claude SSE emitted a delta after content_block_stop",
        ));
    }
    let delta = value
        .get("delta")
        .and_then(Value::as_object)
        .ok_or_else(|| ProtocolError::invalid_response("Claude content block delta is invalid"))?;
    let delta_type = delta.get("type").and_then(Value::as_str).ok_or_else(|| {
        ProtocolError::invalid_response("Claude content block delta is missing type")
    })?;
    let block = state
        .blocks
        .get_mut(&index)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            ProtocolError::invalid_response("Claude content delta refers to an unknown block")
        })?;
    let event = match delta_type {
        "text_delta" => {
            let text = delta_string(delta, "text")?;
            append_string(block, "text", text)?;
            Some(ProtocolEvent::Delta(json!({
                "index": index,
                "content": {"type": "text", "text": text}
            })))
        }
        "thinking_delta" => {
            let thinking = delta_string(delta, "thinking")?;
            append_string(block, "thinking", thinking)?;
            Some(ProtocolEvent::Delta(json!({
                "index": index,
                "content": {
                    "type": "thinking",
                    "summary": null,
                    "text": thinking,
                    "provider_metadata": null
                }
            })))
        }
        "signature_delta" => {
            append_string(block, "signature", delta_string(delta, "signature")?)?;
            None
        }
        "input_json_delta" => {
            append_string(
                block,
                "__partial_json",
                delta_string(delta, "partial_json")?,
            )?;
            None
        }
        _ => {
            return Ok(vec![ProtocolEvent::Delta(json!({
                "provider_state": {"provider": CLAUDE_PROVIDER_NAMESPACE, "value": value}
            }))])
        }
    };
    if delta_type == "input_json_delta" {
        if let Some(partial) = block.get("__partial_json").and_then(Value::as_str) {
            if let Ok(input) = serde_json::from_str::<Value>(partial) {
                block.insert("input".to_string(), input);
            }
        }
    }
    Ok(event.into_iter().collect())
}

fn finalize_tool_input(block: &mut Value) -> ProtocolResultValue<()> {
    let Some(block) = block.as_object_mut() else {
        return Err(ProtocolError::invalid_response(
            "Claude streamed content block must be an object",
        ));
    };
    let Some(partial) = block.remove("__partial_json") else {
        return Ok(());
    };
    let partial = partial.as_str().ok_or_else(|| {
        ProtocolError::invalid_response("Claude tool input delta buffer must be a string")
    })?;
    let input: Value = serde_json::from_str(partial).map_err(|error| {
        ProtocolError::invalid_response(format!(
            "Claude streamed tool input is not valid JSON: {error}"
        ))
    })?;
    if !input.is_object() {
        return Err(ProtocolError::invalid_response(
            "Claude streamed tool input must be an object",
        ));
    }
    block.insert("input".to_string(), input);
    Ok(())
}

fn delta_string<'a>(delta: &'a Map<String, Value>, source: &str) -> ProtocolResultValue<&'a str> {
    delta.get(source).and_then(Value::as_str).ok_or_else(|| {
        ProtocolError::invalid_response(format!("Claude {source} delta must be a string"))
    })
}

fn append_string(
    block: &mut Map<String, Value>,
    target: &str,
    addition: &str,
) -> ProtocolResultValue<()> {
    let current = block
        .entry(target.to_string())
        .or_insert_with(|| Value::String(String::new()));
    let current = current.as_str().ok_or_else(|| {
        ProtocolError::invalid_response(format!(
            "Claude content block field `{target}` must be a string"
        ))
    })?;
    let mut combined = String::with_capacity(current.len() + addition.len());
    combined.push_str(current);
    combined.push_str(addition);
    block.insert(target.to_string(), Value::String(combined));
    Ok(())
}

fn stream_error(value: &Value) -> ProtocolError {
    let kind = value
        .pointer("/error/type")
        .and_then(Value::as_str)
        .unwrap_or("stream_error");
    let message = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("Claude stream failed");
    ProtocolError::new(
        ProtocolErrorKind::Transport,
        format!("Claude {kind}: {message}"),
    )
}

#[cfg(test)]
#[path = "claude_messages_tests.rs"]
mod tests;

#[cfg(test)]
mod billing_usage_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn normalized_usage_settles_with_cache_and_thinking_dimensions() {
        let wire = json!({"input_tokens":100,"cache_read_input_tokens":20,"cache_creation_input_tokens":30,"cache_creation":{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":10},"output_tokens":40});
        let usage = decode_usage(Some(&wire)).unwrap();
        assert_eq!(usage.input_tokens, Some(150));
        assert_eq!(usage.output_tokens, Some(40));
        assert_eq!(usage.total_tokens, Some(190));
        let price = serde_json::from_value(json!({"currency":"USD","input_token":1e-6,"cache_input_token":0.1e-6,"cache_write_input_token":1.25e-6,"cache_write_1h_input_token":2e-6,"output_token":5e-6})).unwrap();
        let pinned = crate::execution::PinnedPricingSnapshot::from_pricing(
            &price,
            None,
            std::time::SystemTime::now(),
        )
        .unwrap()
        .unwrap();
        assert!((pinned.completion_cost(&usage).unwrap().amount - 0.000347).abs() < 1e-12);
    }
}

#[cfg(test)]
mod review_parameter_tests {
    use super::*;
    #[test]
    fn canonical_sampling_fields_win_and_options_remain_validated() {
        let mut body = Map::from_iter([
            ("temperature".into(), json!(0.2)),
            ("top_p".into(), json!(0.3)),
            ("stop_sequences".into(), json!(["END"])),
        ]);
        let canonical = body.clone();
        apply_resolved_parameters(
            &mut body,
            &BTreeMap::from_iter([
                ("temperature".into(), json!(0.9)),
                ("top_p".into(), json!(0.8)),
                ("stop_sequences".into(), json!(["STOP"])),
            ]),
            1.0,
        )
        .unwrap();
        assert_eq!(body, canonical);
        for (field, value) in [
            ("temperature", json!(-1)),
            ("top_p", json!(2)),
            ("stop_sequences", json!([1])),
        ] {
            assert!(apply_resolved_parameters(
                &mut Map::new(),
                &BTreeMap::from([(field.into(), value)]),
                1.0,
            )
            .is_err());
        }
    }
}
