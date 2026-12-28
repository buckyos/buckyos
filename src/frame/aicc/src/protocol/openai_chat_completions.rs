use super::openai_responses::serialize_tool_arguments;
use super::{
    foreign_provider_state_text, sse_frame_stream, AdapterDescriptor, AdapterStatus, CodecCall,
    CodecContext, CodecRegistration, ExecutionMode, HttpBody, HttpRequest, HttpResponse,
    OperationBinding, OperationCodec, OperationDescriptor, ProtocolError, ProtocolErrorKind,
    ProtocolEvent, ProtocolExecution, ProtocolOutput, ProtocolResultValue, ProtocolStream,
    SseConfig, SseFrame, StreamingHttpResponse,
};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use buckyos_api::{
    features, AiContent, AiMessage, AiRole, AiToolResultContent, AiUsage, AiccCall,
    AiccExecutionMode, ApiType, LlmChatInvokeRequest, LlmResponseFormat, LlmResponseFormatType,
    ResourceRef, VisionCaptionRequest, VisionOcrRequest,
};
use futures_util::{stream, StreamExt};
use reqwest::header::{HeaderMap, CONTENT_TYPE};
use reqwest::Method;
#[cfg(test)]
use reqwest::StatusCode;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

pub(crate) const OPENAI_PROTOCOL_FAMILY_ID: &str = "openai";
pub(crate) const OPENAI_CHAT_COMPLETIONS_ADAPTER_ID: &str = "openai-chat-completions";
pub(crate) const OPENAI_CHAT_COMPLETIONS_OPERATION_ID: &str = "chat.completions.create";

const OPENAI_CHAT_COMPLETIONS_GENERATION: &str = "v1";
const OPENAI_PROVIDER_NAMESPACE: &str = "openai";
const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChatCompletionsTokenLimitParameter {
    MaxCompletionTokens,
    MaxTokens,
}

impl ChatCompletionsTokenLimitParameter {
    fn wire_name(self) -> &'static str {
        match self {
            Self::MaxCompletionTokens => "max_completion_tokens",
            Self::MaxTokens => "max_tokens",
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ChatCompletionsImmediateExtensions {
    pub(crate) content: Vec<AiContent>,
    pub(crate) usage: Option<AiUsage>,
}

#[derive(Debug, Default)]
pub(crate) struct ChatCompletionsStreamExtensions {
    pub(crate) thinking_delta: Option<String>,
    pub(crate) content: Vec<AiContent>,
    pub(crate) usage: Option<AiUsage>,
}

pub(crate) trait OpenAiChatCompletionsDialect: std::fmt::Debug + Send + Sync {
    fn token_limit_parameter(&self) -> ChatCompletionsTokenLimitParameter {
        ChatCompletionsTokenLimitParameter::MaxCompletionTokens
    }

    fn allows_unmapped_message_content(&self, _role: AiRole, _content: &AiContent) -> bool {
        false
    }

    fn transform_resolved_parameter(
        &self,
        _name: &str,
        _value: &Value,
    ) -> ProtocolResultValue<Option<(String, Value)>> {
        Ok(None)
    }

    fn transform_request(
        &self,
        _request: &LlmChatInvokeRequest,
        _body: &mut Map<String, Value>,
        _headers: &mut HeaderMap,
        _context: &super::CodecContext,
    ) -> ProtocolResultValue<()> {
        Ok(())
    }

    fn transform_immediate_response(
        &self,
        _response: &mut Map<String, Value>,
    ) -> ProtocolResultValue<ChatCompletionsImmediateExtensions> {
        Ok(ChatCompletionsImmediateExtensions::default())
    }

    fn transform_stream_chunk(
        &self,
        _chunk: &mut Map<String, Value>,
    ) -> ProtocolResultValue<ChatCompletionsStreamExtensions> {
        Ok(ChatCompletionsStreamExtensions::default())
    }

    /// Whether a resolved `stream_options: false` means "send no
    /// `stream_options`" instead of requesting stream usage.
    fn allows_stream_options_opt_out(&self) -> bool {
        false
    }
}

#[derive(Debug, Default)]
struct StandardChatCompletionsDialect;

impl OpenAiChatCompletionsDialect for StandardChatCompletionsDialect {}

/// Chat Completions as OpenAI documents it. Besides chat, it takes audio in an
/// `input_audio` message part: it transcribes (a binding only selected
/// explicitly, `audio/transcriptions` being the usual one) and describes music
/// (`audio.caption`, see `audio_caption.rs`).
pub(crate) fn openai_chat_completions_adapter() -> (AdapterDescriptor, CodecRegistration) {
    let dialect: Arc<dyn OpenAiChatCompletionsDialect> = Arc::new(StandardChatCompletionsDialect);
    let mut descriptor = openai_chat_completions_operation_descriptor();
    descriptor.bindings.push(
        OperationBinding::new(ApiType::AudioSpeechRecognition, [ExecutionMode::Immediate])
            .explicit_only(),
    );
    descriptor.bindings.push(OperationBinding::new(
        ApiType::AudioCaption,
        [ExecutionMode::Immediate],
    ));
    let codec = |api_type| {
        OpenAiChatCompletionsCodec::with_dialect_api_type_and_descriptor(
            Arc::clone(&dialect),
            api_type,
            descriptor.clone(),
        )
    };
    let llm_codec = codec(ApiType::Llm);
    let (_, audio_codecs) = super::openai_audio_adapter();
    let error_codec = audio_codecs
        .operation_codecs
        .into_iter()
        .find(|codec| codec.api_type() == ApiType::AudioSpeechRecognition)
        .expect("OpenAI transcription codec must exist");
    (
        llm_codec.adapter_descriptor(),
        CodecRegistration {
            operation_codecs: vec![
                Arc::new(ChatAudioTranscriptionCodec {
                    inner: Arc::new(llm_codec.clone()),
                    error_codec,
                    descriptor: descriptor.clone(),
                }),
                Arc::new(super::audio_caption::ChatAudioCaptionCodec {
                    inner: Arc::new(llm_codec.clone()),
                    descriptor: descriptor.clone(),
                }),
                Arc::new(llm_codec),
                Arc::new(codec(ApiType::VisionOcr)),
                Arc::new(codec(ApiType::VisionCaption)),
            ],
            native_task_codecs: Vec::new(),
        },
    )
}

#[derive(Debug, Clone)]
pub(crate) struct OpenAiChatCompletionsCodec {
    descriptor: OperationDescriptor,
    dialect: Arc<dyn OpenAiChatCompletionsDialect>,
    api_type: ApiType,
}

impl OpenAiChatCompletionsCodec {
    pub(crate) fn new() -> Self {
        Self::with_dialect(Arc::new(StandardChatCompletionsDialect))
    }

    pub(crate) fn with_dialect(dialect: Arc<dyn OpenAiChatCompletionsDialect>) -> Self {
        Self::with_dialect_and_api_type(dialect, ApiType::Llm)
    }

    pub(crate) fn with_dialect_and_api_type(
        dialect: Arc<dyn OpenAiChatCompletionsDialect>,
        api_type: ApiType,
    ) -> Self {
        Self::with_dialect_api_type_and_descriptor(
            dialect,
            api_type,
            openai_chat_completions_operation_descriptor(),
        )
    }

    pub(crate) fn with_dialect_api_type_and_descriptor(
        dialect: Arc<dyn OpenAiChatCompletionsDialect>,
        api_type: ApiType,
        descriptor: OperationDescriptor,
    ) -> Self {
        Self {
            descriptor,
            dialect,
            api_type,
        }
    }

    pub(crate) fn adapter_descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            protocol_family_id: OPENAI_PROTOCOL_FAMILY_ID.to_string(),
            protocol_adapter_id: OPENAI_CHAT_COMPLETIONS_ADAPTER_ID.to_string(),
            interface_generation: OPENAI_CHAT_COMPLETIONS_GENERATION.to_string(),
            base_adapter_id: None,
            status: AdapterStatus::Stable,
            custom_provider_selectable: true,
            default_base_url: super::DEFAULT_CLIENT_BASE_URL.to_owned(),
            probe: Some(super::AdapterProbe::new(super::DEFAULT_CLIENT_BASE_URL, "chat/completions")),
            credential: super::AdapterCredentialContract::bearer(),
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
        validate_request(request)?;
        let provider_model_id =
            required_string(&call.input.resolved_parameters, "provider_model_id")?;
        let mut body = Map::from_iter([
            ("model".to_string(), Value::String(provider_model_id)),
            (
                "messages".to_string(),
                Value::Array(encode_messages(
                    &request.messages,
                    self.dialect.as_ref(),
                    call.context,
                )?),
            ),
        ]);
        if !request.tools.is_empty() {
            body.insert("tools".to_string(), encode_tools(request)?);
        }
        if let Some(response_format) = &request.response_format {
            body.insert(
                "response_format".to_string(),
                encode_response_format(response_format)?,
            );
        }
        if let Some(temperature) = request.temperature {
            body.insert(
                "temperature".to_string(),
                bounded_number("temperature", temperature, 0.0, 2.0)?,
            );
        }
        if let Some(top_p) = request.top_p {
            body.insert(
                "top_p".to_string(),
                bounded_number("top_p", top_p, 0.0, 1.0)?,
            );
        }
        if let Some(max_output_tokens) = request.max_output_tokens {
            if max_output_tokens == 0 {
                return Err(ProtocolError::invalid_request(
                    "max_output_tokens must be greater than zero",
                ));
            }
            body.insert(
                self.dialect.token_limit_parameter().wire_name().to_string(),
                Value::from(max_output_tokens),
            );
        }
        if let Some(seed) = request.seed {
            body.insert("seed".to_string(), Value::from(seed));
        }
        if !request.stop.is_empty() {
            body.insert(
                "stop".to_string(),
                serde_json::to_value(&request.stop).map_err(invalid_request_json)?,
            );
        }
        if request.execution_mode == AiccExecutionMode::Stream {
            body.insert("stream".to_string(), Value::Bool(true));
        }
        apply_resolved_parameters(
            &mut body,
            &call.input.resolved_parameters,
            self.dialect.as_ref(),
        )?;

        let mut headers = HeaderMap::new();
        let credential = call.context.credential.as_ref().ok_or_else(|| {
            ProtocolError::new(
                ProtocolErrorKind::Authentication,
                "OpenAI Chat Completions requires a resolved credential",
            )
        })?;
        credential.apply(&mut headers)?;
        self.dialect
            .transform_request(request, &mut body, &mut headers, call.context)?;

        let mut wire_request = HttpRequest::new(
            Method::POST,
            chat_completions_endpoint(&call.context.base_url)?,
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

impl Default for OpenAiChatCompletionsCodec {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl OperationCodec for OpenAiChatCompletionsCodec {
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
            .expect("Chat Completions codec binding")
            .execution_modes
            .clone()
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        call.context.validate()?;
        call.input
            .validate_for(self.descriptor.binding(call.api_type)?)?;
        match (&call.input.canonical_request, self.api_type) {
            (AiccCall::ChatCompletionsCreate(request), ApiType::Llm) => {
                self.encode_chat(request, call)
            }
            (AiccCall::VisionOcr(request), ApiType::VisionOcr) => {
                self.encode_chat(&vision_ocr_as_chat(request), call)
            }
            (AiccCall::VisionCaption(request), ApiType::VisionCaption) => {
                self.encode_chat(&vision_caption_as_chat(request), call)
            }
            _ => Err(ProtocolError::invalid_request(
                "OpenAI Chat Completions only accepts chat.completions.create",
            )),
        }
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        if !response.status.is_success() {
            return Err(decode_error_response(response));
        }
        let request_id = response.request_id.clone();
        let mut value: Value = response.json(self.descriptor.max_response_bytes)?;
        let object = value.as_object_mut().ok_or_else(|| {
            ProtocolError::invalid_response("Chat Completions response must be an object")
        })?;
        let extensions = self.dialect.transform_immediate_response(object)?;
        let mut output = normalize_completion(&value, extensions)
            .map_err(|error| error.with_request_id(Some(request_id)))?;
        normalize_vision_output(&mut output, self.api_type);
        Ok(ProtocolExecution::Immediate(output))
    }

    async fn decode_stream(
        &self,
        response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ProtocolStream> {
        decode_incremental_stream(
            response,
            self.descriptor.max_response_bytes,
            Arc::clone(&self.dialect),
        )
        .await
    }
}

pub(crate) fn openai_chat_completions_operation_descriptor() -> OperationDescriptor {
    let mut binding = OperationBinding::new(
        ApiType::Llm,
        [ExecutionMode::Immediate, ExecutionMode::Stream],
    );
    binding.supported_features = BTreeSet::from([
        features::TOOL_CALL.to_string(),
        features::JSON_SCHEMA.to_string(),
        features::VISION.to_string(),
    ]);
    let mut vision_ocr = OperationBinding::new(ApiType::VisionOcr, [ExecutionMode::Immediate]);
    vision_ocr.supported_features = BTreeSet::from([features::VISION.to_string()]);
    let mut vision_caption =
        OperationBinding::new(ApiType::VisionCaption, [ExecutionMode::Immediate]);
    vision_caption.supported_features = BTreeSet::from([features::VISION.to_string()]);
    OperationDescriptor {
        operation_id: OPENAI_CHAT_COMPLETIONS_OPERATION_ID.to_string(),
        bindings: vec![binding, vision_ocr, vision_caption],
        supports_cancel: false,
        supports_webhook: false,
        max_request_bytes: MAX_REQUEST_BYTES,
        max_response_bytes: MAX_RESPONSE_BYTES,
    }
}

pub(super) fn vision_ocr_as_chat(request: &VisionOcrRequest) -> LlmChatInvokeRequest {
    LlmChatInvokeRequest::new(
        request.exact_model.clone(),
        vec![AiMessage::new(
            AiRole::User,
            vec![
                AiContent::text("Extract all visible text from this image."),
                AiContent::image(request.document.clone()),
            ],
        )],
    )
}

pub(super) fn vision_caption_as_chat(request: &VisionCaptionRequest) -> LlmChatInvokeRequest {
    LlmChatInvokeRequest::new(
        request.exact_model.clone(),
        vec![AiMessage::new(
            AiRole::User,
            vec![
                AiContent::text("Describe this image accurately."),
                AiContent::image(request.image.clone()),
            ],
        )],
    )
}

fn chat_completions_endpoint(base_url: &str) -> ProtocolResultValue<String> {
    let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    reqwest::Url::parse(&endpoint).map_err(|_| {
        ProtocolError::invalid_configuration("Chat Completions endpoint URL is invalid")
    })?;
    Ok(endpoint)
}

fn validate_request(request: &LlmChatInvokeRequest) -> ProtocolResultValue<()> {
    for message in &request.messages {
        message.validate().map_err(|error| {
            ProtocolError::invalid_request(format!("invalid canonical message: {error}"))
        })?;
    }
    if request.messages.is_empty() {
        return Err(ProtocolError::invalid_request(
            "Chat Completions requires at least one message",
        ));
    }
    if request.stop.len() > 4 || request.stop.iter().any(|stop| stop.is_empty()) {
        return Err(ProtocolError::invalid_request(
            "stop must contain between zero and four non-empty strings",
        ));
    }
    if request.output.is_some() {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "Chat Completions does not map canonical output media options",
        ));
    }
    Ok(())
}

fn encode_messages(
    messages: &[AiMessage],
    dialect: &dyn OpenAiChatCompletionsDialect,
    context: &CodecContext,
) -> ProtocolResultValue<Vec<Value>> {
    messages
        .iter()
        .map(|message| encode_message(message, dialect, context))
        .collect()
}

fn encode_message(
    message: &AiMessage,
    dialect: &dyn OpenAiChatCompletionsDialect,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    match message.role {
        AiRole::System | AiRole::Developer => Ok(json!({
            "role": message.role.as_str(),
            "content": text_only_content(&message.content)?
        })),
        AiRole::User => Ok(json!({
            "role": "user",
            "content": encode_user_content(&message.content, dialect, context)?
        })),
        AiRole::Assistant => encode_assistant_message(&message.content, dialect, context),
        AiRole::Tool => encode_tool_message(&message.content),
    }
}

fn text_only_content(content: &[AiContent]) -> ProtocolResultValue<String> {
    let mut text = String::new();
    for block in content {
        let AiContent::Text { text: part } = block else {
            return Err(ProtocolError::invalid_request(
                "Chat Completions message role only accepts text content",
            ));
        };
        text.push_str(part);
    }
    Ok(text)
}

fn encode_user_content(
    content: &[AiContent],
    dialect: &dyn OpenAiChatCompletionsDialect,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    if content
        .iter()
        .all(|block| matches!(block, AiContent::Text { .. }))
    {
        return Ok(Value::String(text_only_content(content)?));
    }
    let parts = content
        .iter()
        .map(|block| match block {
            AiContent::Text { text } => Ok(json!({"type": "text", "text": text})),
            AiContent::Image { source } => Ok(json!({
                "type": "image_url",
                "image_url": {"url": encode_image_url(source, context)?}
            })),
            AiContent::Document { .. }
                if dialect.allows_unmapped_message_content(AiRole::User, block) =>
            {
                Ok(Value::Null)
            }
            AiContent::Document { .. } => Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "base Chat Completions does not map document content",
            )),
            _ if dialect.allows_unmapped_message_content(AiRole::User, block) => Ok(Value::Null),
            _ => Err(ProtocolError::invalid_request(
                "Chat Completions user message contains an invalid content block",
            )),
        })
        .filter_map(|part| match part {
            Ok(Value::Null) => None,
            other => Some(other),
        })
        .collect::<ProtocolResultValue<Vec<_>>>()?;
    Ok(Value::Array(parts))
}

fn encode_image_url(source: &ResourceRef, context: &CodecContext) -> ProtocolResultValue<String> {
    // Materialization may have handed this resource over as a URL because the
    // protocol takes one (`ResourceInputForm`), in which case there are no
    // bytes to inline and the URL is the only usable form.
    if let Some(url) = context.materialized_url(source) {
        return Ok(url.to_string());
    }
    match source {
        ResourceRef::Url { url, .. } => match context.materialized_resource(source) {
            Ok(resource) => Ok(format!(
                "data:{};base64,{}",
                resource.mime,
                STANDARD.encode(&resource.bytes)
            )),
            Err(_) => Ok(url.clone()),
        },
        ResourceRef::Base64 { mime, data_base64 } => {
            Ok(format!("data:{mime};base64,{data_base64}"))
        }
        ResourceRef::NamedObject { .. } => {
            let resource = context.materialized_resource(source)?;
            Ok(format!(
                "data:{};base64,{}",
                resource.mime,
                STANDARD.encode(&resource.bytes)
            ))
        }
    }
}

fn encode_assistant_message(
    content: &[AiContent],
    dialect: &dyn OpenAiChatCompletionsDialect,
    context: &super::CodecContext,
) -> ProtocolResultValue<Value> {
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut refusal = None;
    for block in content {
        match block {
            AiContent::Text { text: part } => text.push_str(part),
            AiContent::ToolUse {
                call_id,
                name,
                args,
            } => tool_calls.push(json!({
                "id": call_id,
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": serialize_tool_arguments(args).map_err(invalid_request_json)?
                }
            })),
            AiContent::Thinking { .. }
                if dialect.allows_unmapped_message_content(AiRole::Assistant, block) => {}
            AiContent::Thinking { .. } => {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "base Chat Completions does not map thinking content",
                ));
            }
            AiContent::ProviderState { source, value, .. }
                if super::provider_state_is_native(source, &context.state_coordinate)
                    && value.get("type").and_then(Value::as_str)
                        == Some("chat_completion_refusal") =>
            {
                refusal = Some(required_value_string(value, "refusal")?);
            }
            AiContent::ProviderState {
                provider, value, ..
            } => {
                if let Some(part) = foreign_provider_state_text(provider, value) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&part);
                }
            }
            _ if dialect.allows_unmapped_message_content(AiRole::Assistant, block) => {}
            _ => {
                return Err(ProtocolError::invalid_request(
                    "Chat Completions assistant history contains an unsupported content block",
                ));
            }
        }
    }
    let mut message = Map::from_iter([
        ("role".to_string(), Value::String("assistant".to_string())),
        (
            "content".to_string(),
            if text.is_empty() {
                Value::Null
            } else {
                Value::String(text)
            },
        ),
    ]);
    if !tool_calls.is_empty() {
        message.insert("tool_calls".to_string(), Value::Array(tool_calls));
    }
    if let Some(refusal) = refusal {
        message.insert("refusal".to_string(), Value::String(refusal));
    }
    Ok(Value::Object(message))
}

fn encode_tool_message(content: &[AiContent]) -> ProtocolResultValue<Value> {
    let [AiContent::ToolResult {
        call_id,
        content,
        is_error: _,
    }] = content
    else {
        return Err(ProtocolError::invalid_request(
            "Chat Completions tool message must contain one tool_result",
        ));
    };
    let mut text = String::new();
    for block in content {
        match block {
            AiToolResultContent::Text { text: part } => text.push_str(part),
            AiToolResultContent::Image { .. } | AiToolResultContent::Document { .. } => {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "base Chat Completions only maps text tool results",
                ));
            }
        }
    }
    Ok(json!({
        "role": "tool",
        "tool_call_id": call_id,
        "content": text
    }))
}

fn encode_tools(request: &LlmChatInvokeRequest) -> ProtocolResultValue<Value> {
    let tools = request
        .tools
        .iter()
        .map(|tool| {
            if tool.tool_type != "function" {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "base Chat Completions only maps function tools",
                ));
            }
            if tool.output_schema.is_some() {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "Chat Completions function tools do not map output_schema",
                ));
            }
            if tool.name.trim().is_empty() || !tool.args_json_schema.is_object() {
                return Err(ProtocolError::invalid_request(
                    "function tool name must be non-empty and parameters must be an object",
                ));
            }
            Ok(json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.args_json_schema
                }
            }))
        })
        .collect::<ProtocolResultValue<Vec<_>>>()?;
    Ok(Value::Array(tools))
}

fn encode_response_format(format: &LlmResponseFormat) -> ProtocolResultValue<Value> {
    match format.format_type {
        LlmResponseFormatType::Text => Ok(json!({"type": "text"})),
        LlmResponseFormatType::JsonSchema => {
            let schema = format.json_schema.as_ref().ok_or_else(|| {
                ProtocolError::invalid_request("json_schema response format requires a schema")
            })?;
            if !schema.schema.is_object() {
                return Err(ProtocolError::invalid_request(
                    "response json_schema must be an object",
                ));
            }
            let name = schema
                .name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| {
                    ProtocolError::invalid_request(
                        "Chat Completions json_schema requires a non-empty name",
                    )
                })?;
            let mut wire = Map::from_iter([
                ("name".to_string(), Value::String(name.to_string())),
                ("schema".to_string(), schema.schema.clone()),
            ]);
            if let Some(strict) = schema.strict {
                wire.insert("strict".to_string(), Value::Bool(strict));
            }
            Ok(json!({"type": "json_schema", "json_schema": wire}))
        }
    }
}

fn apply_resolved_parameters(
    body: &mut Map<String, Value>,
    parameters: &BTreeMap<String, Value>,
    dialect: &dyn OpenAiChatCompletionsDialect,
) -> ProtocolResultValue<()> {
    let stream_options_opt_out = dialect.allows_stream_options_opt_out()
        && parameters.get("stream_options") == Some(&Value::Bool(false));
    for (name, value) in parameters {
        if matches!(name.as_str(), "provider_model_id" | "stream")
            || (stream_options_opt_out && name == "stream_options")
        {
            continue;
        }
        let (mapped, from_dialect) = match transform_base_resolved_parameter(name, value, dialect)?
        {
            Some(mapped) => (Some(mapped), false),
            None => (dialect.transform_resolved_parameter(name, value)?, true),
        };
        let Some((wire_name, wire_value)) = mapped else {
            return Err(unsupported_resolved_parameter(name));
        };
        if wire_name.trim().is_empty() {
            return Err(ProtocolError::invalid_configuration(
                "Chat Completions dialect returned an empty parameter name",
            ));
        }
        if from_dialect
            && (is_base_resolved_parameter_name(&wire_name)
                || matches!(
                    wire_name.as_str(),
                    "model"
                        | "messages"
                        | "tools"
                        | "response_format"
                        | "temperature"
                        | "top_p"
                        | "seed"
                        | "stop"
                        | "provider_model_id"
                ))
        {
            return Err(ProtocolError::invalid_configuration(format!(
                "Chat Completions dialect parameter `{wire_name}` conflicts with a base field"
            )));
        }
        if from_dialect && body.contains_key(&wire_name) {
            return Err(ProtocolError::invalid_configuration(format!(
                "Chat Completions dialect parameter `{wire_name}` is duplicated"
            )));
        }
        body.insert(wire_name, wire_value);
    }
    if !stream_options_opt_out
        && body.get("stream").and_then(Value::as_bool) == Some(true)
        && !body.contains_key("stream_options")
    {
        body.insert("stream_options".to_string(), json!({"include_usage": true}));
    }
    if body.contains_key("stream_options")
        && body.get("stream").and_then(Value::as_bool) != Some(true)
    {
        return Err(ProtocolError::invalid_request(
            "stream_options requires stream=true",
        ));
    }
    Ok(())
}

fn transform_base_resolved_parameter(
    name: &str,
    value: &Value,
    dialect: &dyn OpenAiChatCompletionsDialect,
) -> ProtocolResultValue<Option<(String, Value)>> {
    let valid = match name {
        "stream" | "parallel_tool_calls" | "logprobs" => value.is_boolean(),
        "max_completion_tokens" => value.as_u64().is_some_and(|value| value > 0),
        "top_logprobs" => value.as_u64().is_some_and(|value| value <= 20),
        "frequency_penalty" | "presence_penalty" => value
            .as_f64()
            .is_some_and(|value| (-2.0..=2.0).contains(&value)),
        "service_tier" | "reasoning_effort" => value.is_string(),
        "tool_choice" => value.is_string() || value.is_object(),
        "stream_options" => {
            validate_stream_options(value)?;
            true
        }
        _ => return Ok(None),
    };
    if !valid {
        return Err(unsupported_resolved_parameter(name));
    }
    let wire_name = if name == "max_completion_tokens" {
        dialect.token_limit_parameter().wire_name()
    } else {
        name
    };
    Ok(Some((wire_name.to_string(), value.clone())))
}

fn is_base_resolved_parameter_name(name: &str) -> bool {
    matches!(
        name,
        "stream"
            | "parallel_tool_calls"
            | "logprobs"
            | "max_completion_tokens"
            | "max_tokens"
            | "top_logprobs"
            | "frequency_penalty"
            | "presence_penalty"
            | "service_tier"
            | "reasoning_effort"
            | "tool_choice"
            | "stream_options"
    )
}

fn unsupported_resolved_parameter(name: &str) -> ProtocolError {
    ProtocolError::invalid_request(format!(
        "resolved Chat Completions parameter `{name}` is not supported or has an invalid value"
    ))
}

fn validate_stream_options(value: &Value) -> ProtocolResultValue<()> {
    let options = value
        .as_object()
        .ok_or_else(|| ProtocolError::invalid_request("stream_options must be an object"))?;
    if options.iter().any(|(name, value)| {
        !matches!(name.as_str(), "include_usage" | "include_obfuscation") || !value.is_boolean()
    }) {
        return Err(ProtocolError::invalid_request(
            "stream_options only accepts boolean include_usage/include_obfuscation",
        ));
    }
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

fn bounded_number(
    name: &str,
    value: f64,
    minimum: f64,
    maximum: f64,
) -> ProtocolResultValue<Value> {
    if !value.is_finite() || !(minimum..=maximum).contains(&value) {
        return Err(ProtocolError::invalid_request(format!(
            "{name} must be between {minimum} and {maximum}"
        )));
    }
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| ProtocolError::invalid_request(format!("{name} must be finite")))
}

fn invalid_request_json(error: serde_json::Error) -> ProtocolError {
    ProtocolError::invalid_request(format!(
        "failed to encode Chat Completions request: {error}"
    ))
}

fn normalize_completion(
    value: &Value,
    extensions: ChatCompletionsImmediateExtensions,
) -> ProtocolResultValue<ProtocolOutput> {
    let object = value.as_object().ok_or_else(|| {
        ProtocolError::invalid_response("Chat Completions response must be an object")
    })?;
    if object.get("object").and_then(Value::as_str) != Some("chat.completion") {
        return Err(ProtocolError::invalid_response(
            "Chat Completions response has an invalid object type",
        ));
    }
    let choices = object
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(|| ProtocolError::invalid_response("response choices must be an array"))?;
    if choices.len() != 1 {
        return Err(ProtocolError::invalid_response(
            "Chat Completions response must contain exactly one choice",
        ));
    }
    let choice = choices[0]
        .as_object()
        .ok_or_else(|| ProtocolError::invalid_response("response choice must be an object"))?;
    if choice.get("index").and_then(Value::as_u64) != Some(0) {
        return Err(ProtocolError::invalid_response(
            "Chat Completions response choice index must be zero",
        ));
    }
    let message = decode_assistant_message(choice.get("message"), extensions.content)?;
    let finish_reason = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ProtocolError::invalid_response("response finish_reason is missing"))?;
    let usage = match extensions.usage {
        Some(usage) => Some(usage),
        None => decode_usage(object.get("usage"))?,
    };
    normalized_output(message, finish_reason, usage)
}

fn decode_assistant_message(
    value: Option<&Value>,
    extensions: Vec<AiContent>,
) -> ProtocolResultValue<AiMessage> {
    let message = value.and_then(Value::as_object).ok_or_else(|| {
        ProtocolError::invalid_response("response assistant message must be an object")
    })?;
    if message.get("role").and_then(Value::as_str) != Some("assistant") {
        return Err(ProtocolError::invalid_response(
            "response message role must be assistant",
        ));
    }
    let mut content = Vec::new();
    match message.get("content") {
        Some(Value::String(text)) if !text.is_empty() => {
            content.push(AiContent::Text { text: text.clone() });
        }
        Some(Value::String(_) | Value::Null) | None => {}
        _ => {
            return Err(ProtocolError::invalid_response(
                "response message content must be a string or null",
            ));
        }
    }
    if let Some(refusal) = message.get("refusal") {
        match refusal {
            Value::String(refusal) if !refusal.is_empty() => {
                content.push(AiContent::ProviderState {
                    source: buckyos_api::ProviderStateCoordinate::unbound(),
                    provider: OPENAI_PROVIDER_NAMESPACE.to_string(),
                    value: json!({
                        "type": "chat_completion_refusal",
                        "refusal": refusal
                    }),
                });
            }
            Value::Null => {}
            _ => {
                return Err(ProtocolError::invalid_response(
                    "response refusal must be a string or null",
                ));
            }
        }
    }
    if let Some(tool_calls) = message.get("tool_calls") {
        let tool_calls = tool_calls.as_array().ok_or_else(|| {
            ProtocolError::invalid_response("response tool_calls must be an array")
        })?;
        content.extend(
            tool_calls
                .iter()
                .map(decode_tool_call)
                .collect::<ProtocolResultValue<Vec<_>>>()?,
        );
    }
    content.extend(extensions);
    let message = AiMessage::new(AiRole::Assistant, content);
    message.validate().map_err(|error| {
        ProtocolError::invalid_response(format!("invalid normalized assistant message: {error}"))
    })?;
    Ok(message)
}

fn decode_tool_call(value: &Value) -> ProtocolResultValue<AiContent> {
    let object = value
        .as_object()
        .ok_or_else(|| ProtocolError::invalid_response("tool call must be an object"))?;
    if object.get("type").and_then(Value::as_str) != Some("function") {
        return Err(ProtocolError::invalid_response(
            "base Chat Completions only accepts function tool calls",
        ));
    }
    let function = object
        .get("function")
        .and_then(Value::as_object)
        .ok_or_else(|| ProtocolError::invalid_response("tool call function is missing"))?;
    let arguments = required_value_string_from_map(function, "arguments")?;
    let arguments: Value = serde_json::from_str(&arguments)
        .map_err(|_| ProtocolError::invalid_response("tool call arguments are not valid JSON"))?;
    let arguments = arguments.as_object().ok_or_else(|| {
        ProtocolError::invalid_response("tool call arguments must decode to an object")
    })?;
    Ok(AiContent::ToolUse {
        call_id: required_value_string_from_map(object, "id")?,
        name: required_value_string_from_map(function, "name")?,
        args: arguments.clone().into_iter().collect(),
    })
}

pub(super) fn decode_usage(value: Option<&Value>) -> ProtocolResultValue<Option<AiUsage>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let usage = value
        .as_object()
        .ok_or_else(|| ProtocolError::invalid_response("usage must be an object"))?;
    Ok(Some(AiUsage {
        input_tokens: Some(required_u64(usage, "prompt_tokens")?),
        output_tokens: Some(required_u64(usage, "completion_tokens")?),
        total_tokens: Some(required_u64(usage, "total_tokens")?),
        cache_read_input_tokens: usage
            .get("prompt_tokens_details")
            .and_then(Value::as_object)
            .and_then(|details| details.get("cached_tokens"))
            .and_then(Value::as_u64),
        cache_write_1h_input_tokens: None,
        cache_write_input_tokens: usage
            .get("prompt_tokens_details")
            .and_then(Value::as_object)
            .and_then(|details| details.get("cache_write_tokens"))
            .and_then(Value::as_u64),
        reasoning_tokens: usage
            .get("completion_tokens_details")
            .and_then(Value::as_object)
            .and_then(|details| details.get("reasoning_tokens"))
            .and_then(Value::as_u64),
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
        audio_input_tokens: value
            .pointer("/prompt_tokens_details/audio_tokens")
            .and_then(Value::as_u64),
        image_input_tokens: value
            .pointer("/prompt_tokens_details/image_tokens")
            .and_then(Value::as_u64),
        audio_output_tokens: value
            .pointer("/completion_tokens_details/audio_tokens")
            .and_then(Value::as_u64),
        image_output_tokens: value
            .pointer("/completion_tokens_details/image_tokens")
            .and_then(Value::as_u64),
        reported_cost: value
            .get("cost")
            .and_then(Value::as_f64)
            .filter(|amount| amount.is_finite() && *amount >= 0.0),
        cost: None,
    }))
}

fn normalized_output(
    message: AiMessage,
    finish_reason: &str,
    usage: Option<AiUsage>,
) -> ProtocolResultValue<ProtocolOutput> {
    let tool_calls = message.tool_calls();
    let value = json!({
        "message": message,
        "tool_calls": tool_calls,
        "finish_reason": finish_reason
    });
    Ok(ProtocolOutput {
        value,
        usage,
        artifacts: Vec::new(),
    })
}

pub(super) fn normalize_vision_output(output: &mut ProtocolOutput, api_type: ApiType) {
    if !matches!(api_type, ApiType::VisionOcr | ApiType::VisionCaption) {
        return;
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
}

fn decode_error_response(response: HttpResponse) -> ProtocolError {
    super::openai_responses::openai_http_error(
        response.status,
        &response.body,
        &response.request_id,
        response.retry_after,
    )
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/event-stream"))
}

#[derive(Debug, Default)]
struct PartialToolCall {
    id: Option<String>,
    name: String,
    arguments: String,
}

#[derive(Debug, Default)]
struct ChatCompletionStreamState {
    thinking: String,
    text: String,
    refusal: String,
    tool_calls: BTreeMap<usize, PartialToolCall>,
    dialect_content: Vec<AiContent>,
    finish_reason: Option<String>,
    usage: Option<AiUsage>,
    saw_chunk: bool,
}

async fn decode_incremental_stream(
    response: StreamingHttpResponse,
    max_response_bytes: usize,
    dialect: Arc<dyn OpenAiChatCompletionsDialect>,
) -> ProtocolResultValue<ProtocolStream> {
    if !response.status.is_success() {
        let response = response
            .into_bounded_error_response(max_response_bytes)
            .await?;
        return Err(decode_error_response(response));
    }
    if !is_event_stream(&response.headers) {
        return Err(ProtocolError::invalid_response(
            "Chat Completions streaming response must use text/event-stream",
        )
        .with_request_id(Some(response.request_id))
        .with_retry_after(response.retry_after));
    }
    let request_id = response.request_id.clone();
    let retry_after = response.retry_after;
    let frames = sse_frame_stream(response, SseConfig::default(), max_response_bytes).await?;

    struct State {
        frames: super::SseFrameStream,
        chat: ChatCompletionStreamState,
        queued: VecDeque<ProtocolResultValue<ProtocolEvent>>,
        request_id: String,
        retry_after: Option<std::time::Duration>,
        dialect: Arc<dyn OpenAiChatCompletionsDialect>,
        finished: bool,
    }

    let state = State {
        frames,
        chat: ChatCompletionStreamState::default(),
        queued: VecDeque::new(),
        request_id,
        retry_after,
        dialect,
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
            let next = state.frames.next().await;
            let result = match next {
                Some(Ok(SseFrame::Event(event))) => {
                    apply_stream_chunk(&event.data, &mut state.chat, state.dialect.as_ref())
                }
                Some(Ok(SseFrame::Terminated { marker })) if marker == "[DONE]" => {
                    state.finished = true;
                    finalize_stream(&mut state.chat)
                        .map(|output| vec![ProtocolEvent::Final(output)])
                }
                Some(Ok(SseFrame::Terminated { .. })) => {
                    state.finished = true;
                    Err(ProtocolError::invalid_response(
                        "Chat Completions stream used an unknown termination marker",
                    ))
                }
                Some(Ok(SseFrame::StreamEnd(_))) | None => {
                    state.finished = true;
                    Err(ProtocolError::invalid_response(
                        "Chat Completions stream ended before [DONE]",
                    ))
                }
                Some(Err(error)) => {
                    state.finished = true;
                    Err(error)
                }
            };
            match result {
                Ok(events) => state.queued.extend(events.into_iter().map(Ok)),
                Err(error) => {
                    state.finished = true;
                    let error = error
                        .with_request_id(Some(state.request_id.clone()))
                        .with_retry_after(state.retry_after);
                    state.queued.push_back(Err(error));
                }
            }
        }
    });
    Ok(ProtocolStream {
        events: Box::pin(events),
    })
}

fn apply_stream_chunk(
    data: &str,
    state: &mut ChatCompletionStreamState,
    dialect: &dyn OpenAiChatCompletionsDialect,
) -> ProtocolResultValue<Vec<ProtocolEvent>> {
    let mut value: Value = serde_json::from_str(data).map_err(|_| {
        ProtocolError::invalid_response("Chat Completions SSE data is not valid JSON")
    })?;
    let object = value.as_object_mut().ok_or_else(|| {
        ProtocolError::invalid_response("Chat Completions SSE chunk must be an object")
    })?;
    if let Some(error) = object.get("error").and_then(Value::as_object) {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Chat Completions stream failed");
        let code = error.get("code").and_then(Value::as_str);
        let numeric_code = error.get("code").filter(|code| code.is_number());
        let label = code
            .or_else(|| error.get("type").and_then(Value::as_str))
            .map(str::to_owned)
            .or_else(|| numeric_code.map(Value::to_string));
        let message = label.map_or_else(
            || message.to_string(),
            |label| format!("OpenAI {label}: {message}"),
        );
        let kind = super::openai_error_kind(code, ProtocolErrorKind::Transport);
        // Only the context code changes how AICC treats the failure.
        return Err(ProtocolError::new(kind, message).with_provider_code(
            code.filter(|_| kind == ProtocolErrorKind::ContextLengthExceeded)
                .map(str::to_string),
        ));
    }
    let extensions = dialect.transform_stream_chunk(object)?;
    if object.get("object").and_then(Value::as_str) != Some("chat.completion.chunk") {
        return Err(ProtocolError::invalid_response(
            "Chat Completions SSE chunk has an invalid object type",
        ));
    }
    state.saw_chunk = true;
    let usage = match extensions.usage {
        Some(usage) => Some(usage),
        None => decode_usage(object.get("usage"))?,
    };
    if let Some(usage) = usage {
        state.usage = Some(usage);
    }
    state.dialect_content.extend(extensions.content);
    let mut events = Vec::new();
    if let Some(thinking_delta) = extensions.thinking_delta {
        if !thinking_delta.is_empty() {
            state.thinking.push_str(&thinking_delta);
            events.push(ProtocolEvent::Delta(json!({
                "type": "thinking_delta",
                "text": thinking_delta
            })));
        }
    }
    let choices = object
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(|| ProtocolError::invalid_response("SSE choices must be an array"))?;
    if choices.len() > 1 {
        return Err(ProtocolError::invalid_response(
            "Chat Completions SSE must not contain multiple choices",
        ));
    }
    let Some(choice) = choices.first() else {
        return Ok(events);
    };
    let choice = choice
        .as_object()
        .ok_or_else(|| ProtocolError::invalid_response("SSE choice must be an object"))?;
    if choice.get("index").and_then(Value::as_u64) != Some(0) {
        return Err(ProtocolError::invalid_response(
            "Chat Completions SSE choice index must be zero",
        ));
    }
    if state.finish_reason.is_some()
        && choice
            .get("delta")
            .and_then(Value::as_object)
            .is_some_and(|delta| !delta.is_empty())
    {
        return Err(ProtocolError::invalid_response(
            "Chat Completions SSE emitted a delta after finish_reason",
        ));
    }
    if let Some(delta) = choice.get("delta").and_then(Value::as_object) {
        if let Some(role) = delta.get("role") {
            if role.as_str() != Some("assistant") {
                return Err(ProtocolError::invalid_response(
                    "Chat Completions role delta must be assistant",
                ));
            }
        }
        if let Some(content) = delta.get("content") {
            match content {
                Value::String(content) => {
                    state.text.push_str(content);
                    events.push(ProtocolEvent::Delta(json!({
                        "type": "text_delta",
                        "text": content
                    })));
                }
                Value::Null => {}
                _ => {
                    return Err(ProtocolError::invalid_response(
                        "Chat Completions content delta must be a string or null",
                    ));
                }
            }
        }
        if let Some(refusal) = delta.get("refusal") {
            match refusal {
                Value::String(refusal) => {
                    state.refusal.push_str(refusal);
                    events.push(ProtocolEvent::Delta(json!({
                        "type": "refusal_delta",
                        "refusal": refusal
                    })));
                }
                Value::Null => {}
                _ => {
                    return Err(ProtocolError::invalid_response(
                        "Chat Completions refusal delta must be a string or null",
                    ));
                }
            }
        }
        if let Some(tool_calls) = delta.get("tool_calls") {
            let tool_calls = tool_calls.as_array().ok_or_else(|| {
                ProtocolError::invalid_response("SSE tool_calls delta must be an array")
            })?;
            for tool_call in tool_calls {
                events.push(apply_tool_call_delta(tool_call, state)?);
            }
        }
    }
    if let Some(finish_reason) = choice.get("finish_reason") {
        match finish_reason {
            Value::String(reason) if !reason.is_empty() => {
                state.finish_reason = Some(reason.clone());
            }
            Value::Null => {}
            _ => {
                return Err(ProtocolError::invalid_response(
                    "SSE finish_reason must be a string or null",
                ));
            }
        }
    }
    Ok(events)
}

fn apply_tool_call_delta(
    value: &Value,
    state: &mut ChatCompletionStreamState,
) -> ProtocolResultValue<ProtocolEvent> {
    let object = value
        .as_object()
        .ok_or_else(|| ProtocolError::invalid_response("SSE tool call delta must be an object"))?;
    let index = object
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .ok_or_else(|| ProtocolError::invalid_response("SSE tool call index is invalid"))?;
    if let Some(tool_type) = object.get("type").and_then(Value::as_str) {
        if tool_type != "function" {
            return Err(ProtocolError::invalid_response(
                "base Chat Completions only accepts function tool deltas",
            ));
        }
    }
    let partial = state.tool_calls.entry(index).or_default();
    if let Some(id) = object.get("id").and_then(Value::as_str) {
        if id.is_empty() || partial.id.as_ref().is_some_and(|current| current != id) {
            return Err(ProtocolError::invalid_response(
                "SSE tool call ID is empty or changed during streaming",
            ));
        }
        partial.id = Some(id.to_string());
    }
    let mut name_delta = "";
    let mut arguments_delta = "";
    if let Some(function) = object.get("function") {
        let function = function.as_object().ok_or_else(|| {
            ProtocolError::invalid_response("SSE tool call function must be an object")
        })?;
        if let Some(name) = function.get("name") {
            name_delta = name.as_str().ok_or_else(|| {
                ProtocolError::invalid_response("SSE tool call name delta must be a string")
            })?;
            partial.name.push_str(name_delta);
        }
        if let Some(arguments) = function.get("arguments") {
            arguments_delta = arguments.as_str().ok_or_else(|| {
                ProtocolError::invalid_response("SSE tool arguments delta must be a string")
            })?;
            partial.arguments.push_str(arguments_delta);
        }
    }
    Ok(ProtocolEvent::Delta(json!({
        "type": "tool_call_delta",
        "index": index,
        "call_id": object.get("id").cloned().unwrap_or(Value::Null),
        "name": name_delta,
        "arguments": arguments_delta
    })))
}

fn finalize_stream(state: &mut ChatCompletionStreamState) -> ProtocolResultValue<ProtocolOutput> {
    if !state.saw_chunk {
        return Err(ProtocolError::invalid_response(
            "Chat Completions stream terminated without chunks",
        ));
    }
    let finish_reason = state.finish_reason.take().ok_or_else(|| {
        ProtocolError::invalid_response("Chat Completions stream is missing finish_reason")
    })?;
    let mut content = Vec::new();
    if !state.thinking.is_empty() {
        content.push(AiContent::Thinking {
            source: buckyos_api::ProviderStateCoordinate::unbound(),
            summary: None,
            text: Some(std::mem::take(&mut state.thinking)),
            provider_metadata: None,
        });
    }
    if !state.text.is_empty() {
        content.push(AiContent::Text {
            text: std::mem::take(&mut state.text),
        });
    }
    if !state.refusal.is_empty() {
        content.push(AiContent::ProviderState {
            source: buckyos_api::ProviderStateCoordinate::unbound(),
            provider: OPENAI_PROVIDER_NAMESPACE.to_string(),
            value: json!({
                "type": "chat_completion_refusal",
                "refusal": std::mem::take(&mut state.refusal)
            }),
        });
    }
    let tool_calls = std::mem::take(&mut state.tool_calls);
    for (expected, (index, partial)) in tool_calls.into_iter().enumerate() {
        if index != expected {
            return Err(ProtocolError::invalid_response(
                "Chat Completions streamed tool call indexes are not contiguous",
            ));
        }
        let call_id = partial.id.ok_or_else(|| {
            ProtocolError::invalid_response("streamed tool call is missing an ID")
        })?;
        if partial.name.is_empty() {
            return Err(ProtocolError::invalid_response(
                "streamed tool call is missing a function name",
            ));
        }
        let arguments: Value = serde_json::from_str(&partial.arguments).map_err(|_| {
            ProtocolError::invalid_response("streamed tool arguments are not valid JSON")
        })?;
        let arguments = arguments.as_object().ok_or_else(|| {
            ProtocolError::invalid_response("streamed tool arguments must decode to an object")
        })?;
        content.push(AiContent::ToolUse {
            call_id,
            name: partial.name,
            args: arguments.clone().into_iter().collect(),
        });
    }
    content.append(&mut state.dialect_content);
    let message = AiMessage::new(AiRole::Assistant, content);
    message.validate().map_err(|error| {
        ProtocolError::invalid_response(format!("invalid streamed assistant message: {error}"))
    })?;
    normalized_output(message, &finish_reason, state.usage.take())
}

fn required_value_string(value: &Value, key: &str) -> ProtocolResultValue<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            ProtocolError::invalid_request(format!("provider state `{key}` must be a string"))
        })
}

fn required_value_string_from_map(
    value: &Map<String, Value>,
    key: &str,
) -> ProtocolResultValue<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            ProtocolError::invalid_response(format!("response field `{key}` is missing"))
        })
}

fn required_u64(value: &Map<String, Value>, key: &str) -> ProtocolResultValue<u64> {
    value.get(key).and_then(Value::as_u64).ok_or_else(|| {
        ProtocolError::invalid_response(format!("usage field `{key}` is missing or invalid"))
    })
}

struct ChatAudioTranscriptionCodec {
    inner: Arc<dyn OperationCodec>,
    error_codec: Arc<dyn OperationCodec>,
    descriptor: OperationDescriptor,
}

#[async_trait]
impl OperationCodec for ChatAudioTranscriptionCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }
    fn api_type(&self) -> ApiType {
        ApiType::AudioSpeechRecognition
    }
    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        BTreeSet::from([ExecutionMode::Immediate])
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        let AiccCall::AudioSpeechRecognition(request) = &call.input.canonical_request else {
            return Err(ProtocolError::invalid_request(
                "Chat Completions transcription requires a transcription request",
            ));
        };
        if request
            .timestamps
            .as_deref()
            .is_some_and(|timestamps| timestamps != "none")
            || request.diarization == Some(true)
            || request
                .output_formats
                .as_ref()
                .is_some_and(|formats| formats.iter().any(|format| format != "json"))
        {
            return Err(ProtocolError::invalid_request(
                "Chat Completions transcription returns plain transcripts without timestamp or speaker annotations",
            ));
        }
        if call
            .input
            .resolved_parameters
            .keys()
            .any(|key| !matches!(key.as_str(), "provider_model_id" | "reasoning"))
        {
            return Err(ProtocolError::invalid_request(
                "Chat Completions transcription has unsupported provider parameters",
            ));
        }
        let model = call
            .input
            .resolved_parameters
            .get("provider_model_id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                ProtocolError::invalid_request(
                    "Chat Completions transcription requires a provider model ID",
                )
            })?;
        let audio = call.context.materialized_resource(&request.audio)?;
        let format = match audio.mime.as_str() {
            "audio/wav" | "audio/x-wav" => "wav",
            "audio/mpeg" | "audio/mp3" => "mp3",
            "audio/flac" => "flac",
            "audio/ogg" => "ogg",
            "audio/aac" => "aac",
            "audio/mp4" | "audio/x-m4a" => "m4a",
            "audio/webm" => "webm",
            _ => {
                return Err(ProtocolError::invalid_request(
                    "Chat Completions transcription does not support this audio format",
                ))
            }
        };
        let prompt = format!(
            "Transcribe the speech verbatim. Return only the transcript, without commentary.{}",
            request
                .language
                .as_ref()
                .map(|language| format!(" Language hint: {language}."))
                .unwrap_or_default()
        );
        let mut wire = HttpRequest::new(
            reqwest::Method::POST,
            format!(
                "{}/chat/completions",
                call.context.base_url.trim_end_matches('/')
            ),
        );
        wire.body = HttpBody::Json(
            serde_json::json!({"model": model, "messages": [{"role": "user", "content": [
                {"type": "input_audio", "input_audio": {"data": STANDARD.encode(&audio.bytes), "format": format}},
                {"type": "text", "text": prompt}
            ]}]}),
        );
        if let Some(reasoning) = call.input.resolved_parameters.get("reasoning") {
            if !reasoning.is_object() {
                return Err(ProtocolError::invalid_request(
                    "Chat Completions transcription reasoning must be an object",
                ));
            }
            if let HttpBody::Json(body) = &mut wire.body {
                body["reasoning"] = reasoning.clone();
            }
        }
        call.context.finalize_request(
            &mut wire,
            super::CredentialKind::Bearer,
            "Chat Completions transcription requires credentials",
            "Chat Completions transcription requires bearer credentials",
        )
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        if !response.status.is_success() {
            return self.error_codec.decode(response).await;
        }
        let mut execution = self.inner.decode(response).await?;
        let ProtocolExecution::Immediate(output) = &mut execution else {
            return Err(ProtocolError::invalid_response(
                "Chat Completions transcription returned an unexpected stream",
            ));
        };
        let text = output
            .value
            .pointer("/message/content")
            .and_then(serde_json::Value::as_array)
            .map(|content| {
                content
                    .iter()
                    .filter(|part| {
                        part.get("type").and_then(serde_json::Value::as_str) == Some("text")
                    })
                    .filter_map(|part| part.get("text").and_then(serde_json::Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| {
                ProtocolError::invalid_response(
                    "Chat Completions transcription returned no transcript",
                )
            })?;
        output.value = serde_json::json!({"text": text, "segments": [], "artifacts": {}});
        Ok(execution)
    }
}

#[cfg(test)]
#[path = "openai_chat_completions_tests.rs"]
mod tests;

#[cfg(test)]
mod billing_usage_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn normalized_usage_settles_with_cache_and_thinking_dimensions() {
        let wire = json!({"prompt_tokens":150,"completion_tokens":40,"total_tokens":190,"prompt_tokens_details":{"cached_tokens":20,"cache_write_tokens":30},"completion_tokens_details":{"reasoning_tokens":10}});
        let usage = decode_usage(Some(&wire)).unwrap().unwrap();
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
        assert!((pinned.completion_cost(&usage).unwrap().amount - 0.0003395).abs() < 1e-12);
    }
}

#[cfg(test)]
#[path = "openai_chat_completions_review_cost_tests.rs"]
mod review_cost_tests;
