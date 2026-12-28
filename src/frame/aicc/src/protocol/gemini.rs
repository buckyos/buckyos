use super::video::{
    generated_video, planned_resource, unsupported as video_unsupported, video_generate_input,
    video_output, whole_seconds,
};
use super::{
    foreign_provider_state_text, sse_frame_stream, AdapterDescriptor, AdapterStatus, CodecCall,
    CodecContext, CodecRegistration, CredentialKind, ExecutionMode, HttpBody, HttpRequest,
    HttpResponse, NativeTaskCodec, NativeTaskHandle, NativeTaskInput, NativeTaskOperation,
    NativeTaskOutput, NativeTaskState, OperationBinding, OperationCodec, OperationDescriptor,
    ProtocolError, ProtocolErrorKind, ProtocolEvent, ProtocolExecution, ProtocolOutput,
    ProtocolResultValue, ProtocolStream, ProviderArtifactRef, SseConfig, SseFrame,
    StreamingHttpResponse,
};
use crate::video::VideoScenario;
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use buckyos_api::{
    features, AiArtifact, AiContent, AiMessage, AiRole, AiToolResultContent, AiUsage, AiccCall,
    AiccExecutionMode, ApiType, AudioMusicRequest, AudioSpeechRecognitionRequest,
    AudioTextToSpeechRequest, EmbeddingMultimodalRequest, EmbeddingTextItem, EmbeddingTextRequest,
    ImageToImageRequest, KeyframePosition, LlmChatInvokeRequest, LlmResponseFormat,
    LlmResponseFormatType, ResourceRef, TextToImageInvokeRequest, VideoConditionKind,
    VideoEditRequest, VideoExtendRequest, VisionCaptionRequest, VisionDetectRequest,
    VisionOcrRequest, VisionSegmentRequest,
};
use futures_util::{stream, StreamExt};
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const GEMINI_ADAPTER_ID: &str = "gemini-interactions";
pub(crate) const GEMINI_INTERACTIONS_OPERATION_ID: &str = "interactions.create";
pub(crate) const GEMINI_BACKGROUND_INTERACTIONS_OPERATION_ID: &str = "interactions.background";
pub(crate) const GEMINI_EMBED_CONTENT_OPERATION_ID: &str = "models.embedContent";
pub(crate) const GEMINI_PREDICT_LONG_RUNNING_OPERATION_ID: &str = "models.predictLongRunning";

/// Preference of each operation when a provider instance binds one API type
/// through several of them and declares no `operations` override of its own —
/// a custom Gemini channel, for instance, which must still refresh its catalog
/// without hand-written rules. Highest wins:
/// `interactions.background` > `models.predictLongRunning` > `interactions.create`.
const BACKGROUND_INTERACTIONS_PRIORITY: u8 = 30;
pub(super) const PREDICT_LONG_RUNNING_PRIORITY: u8 = 20;
const INTERACTIONS_PRIORITY: u8 = 10;

pub(super) const GEMINI_PROVIDER_NAMESPACE: &str = "gemini";
const DEFAULT_MAX_REQUEST_BYTES: usize = 100 * 1024 * 1024;
const DEFAULT_MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

#[cfg(test)]
pub(crate) fn gemini_api_key(
    reference: &str,
    secret: impl Into<String>,
) -> ProtocolResultValue<super::ResolvedCredential> {
    super::ResolvedCredential::named_header(reference, "x-goog-api-key", secret)
}

pub(crate) fn gemini_interactions_adapter() -> (AdapterDescriptor, CodecRegistration) {
    let mut interactions = operation(
        GEMINI_INTERACTIONS_OPERATION_ID,
        vec![
            binding(
                ApiType::Llm,
                [ExecutionMode::Immediate, ExecutionMode::Stream],
                [
                    features::TOOL_CALL,
                    features::JSON_SCHEMA,
                    features::VISION,
                    features::DOCUMENT,
                    features::AUDIO_UNDERSTAND,
                    features::VIDEO_UNDERSTAND,
                    features::WEB_SEARCH,
                ],
            ),
            binding(ApiType::VisionOcr, [ExecutionMode::Immediate], []),
            binding(ApiType::VisionCaption, [ExecutionMode::Immediate], []),
            binding(ApiType::VisionDetect, [ExecutionMode::Immediate], []),
            binding(ApiType::VisionSegment, [ExecutionMode::Immediate], []),
            binding(
                ApiType::AudioSpeechRecognition,
                [ExecutionMode::Immediate],
                [],
            ),
            binding(
                ApiType::ImageTextToImage,
                [ExecutionMode::Immediate],
                [
                    features::IMAGE_GENERATION,
                    features::WEB_SEARCH,
                    "reasoning",
                ],
            ),
            binding(
                ApiType::ImageImageToImage,
                [ExecutionMode::Immediate],
                [
                    features::IMAGE_GENERATION,
                    features::WEB_SEARCH,
                    "reasoning",
                ],
            ),
            binding(
                ApiType::AudioTextToSpeech,
                [ExecutionMode::Immediate, ExecutionMode::Stream],
                [],
            ),
            binding(ApiType::AudioMusic, [ExecutionMode::Immediate], []),
            binding(ApiType::VideoGenerate, [ExecutionMode::Immediate], []),
            binding(ApiType::VideoEdit, [ExecutionMode::Immediate], []),
            binding(ApiType::VideoExtend, [ExecutionMode::Immediate], []),
        ],
        false,
    );
    let mut background_interactions = operation(
        GEMINI_BACKGROUND_INTERACTIONS_OPERATION_ID,
        vec![
            binding(
                ApiType::Llm,
                [ExecutionMode::NativeTask],
                [
                    features::TOOL_CALL,
                    features::JSON_SCHEMA,
                    features::VISION,
                    features::DOCUMENT,
                    features::AUDIO_UNDERSTAND,
                    features::VIDEO_UNDERSTAND,
                    features::WEB_SEARCH,
                ],
            ),
            binding(ApiType::VisionOcr, [ExecutionMode::NativeTask], []),
            binding(ApiType::VisionCaption, [ExecutionMode::NativeTask], []),
            binding(ApiType::VisionDetect, [ExecutionMode::NativeTask], []),
            binding(ApiType::VisionSegment, [ExecutionMode::NativeTask], []),
            binding(
                ApiType::AudioSpeechRecognition,
                [ExecutionMode::NativeTask],
                [],
            ),
        ],
        true,
    );
    set_default_priority(&mut interactions, INTERACTIONS_PRIORITY);
    set_default_priority(
        &mut background_interactions,
        BACKGROUND_INTERACTIONS_PRIORITY,
    );
    let descriptor = AdapterDescriptor {
        protocol_family_id: "gemini".to_string(),
        protocol_adapter_id: GEMINI_ADAPTER_ID.to_string(),
        interface_generation: "interactions-v1beta".to_string(),
        base_adapter_id: None,
        status: AdapterStatus::Preview,
        custom_provider_selectable: false,
        default_base_url: super::DEFAULT_CLIENT_BASE_URL.to_owned(),
        probe: None,
        credential: super::AdapterCredentialContract::named_header("x-goog-api-key"),
        operations: BTreeMap::from([
            (interactions.operation_id.clone(), interactions.clone()),
            (
                background_interactions.operation_id.clone(),
                background_interactions.clone(),
            ),
        ]),
    };
    let direct_types = [
        ApiType::Llm,
        ApiType::VisionOcr,
        ApiType::VisionCaption,
        ApiType::VisionDetect,
        ApiType::VisionSegment,
        ApiType::AudioSpeechRecognition,
        ApiType::ImageTextToImage,
        ApiType::ImageImageToImage,
        ApiType::AudioTextToSpeech,
        ApiType::AudioMusic,
        ApiType::VideoGenerate,
        ApiType::VideoEdit,
        ApiType::VideoExtend,
    ];
    let operation_codecs = direct_types
        .into_iter()
        .map(|api_type| {
            Arc::new(GeminiInteractionCodec::new(interactions.clone(), api_type))
                as Arc<dyn OperationCodec>
        })
        .collect();
    let native_task_codecs = [
        ApiType::Llm,
        ApiType::VisionOcr,
        ApiType::VisionCaption,
        ApiType::VisionDetect,
        ApiType::VisionSegment,
        ApiType::AudioSpeechRecognition,
    ]
    .into_iter()
    .map(|api_type| {
        Arc::new(GeminiBackgroundInteractionCodec::new(
            background_interactions.clone(),
            api_type,
        )) as Arc<dyn NativeTaskCodec>
    })
    .collect();
    (
        descriptor,
        CodecRegistration {
            operation_codecs,
            native_task_codecs,
        },
    )
}

pub(super) fn operation(
    operation_id: &str,
    bindings: Vec<OperationBinding>,
    supports_cancel: bool,
) -> OperationDescriptor {
    OperationDescriptor {
        operation_id: operation_id.to_string(),
        bindings,
        supports_cancel,
        supports_webhook: false,
        max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
        max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
    }
}

pub(super) fn set_default_priority(operation: &mut OperationDescriptor, priority: u8) {
    for binding in &mut operation.bindings {
        binding.default_priority = priority;
    }
}

pub(super) fn binding<const N: usize>(
    api_type: ApiType,
    modes: impl IntoIterator<Item = ExecutionMode>,
    features: [&str; N],
) -> OperationBinding {
    let mut binding = OperationBinding::new(api_type, modes);
    binding.supported_features = features.into_iter().map(str::to_string).collect();
    binding
}

#[derive(Clone)]
struct GeminiInteractionCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl GeminiInteractionCodec {
    fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl OperationCodec for GeminiInteractionCodec {
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::UrlOrBytes
    }

    fn resource_input_form_for(
        &self,
        resource_pointers: &[&str],
    ) -> crate::resource::ResourceInputForm {
        if resource_pointers.iter().any(|pointer| {
            pointer.contains("/content/")
                && pointer.contains("/value/")
                && ["/data", "/videoBytes", "/bytesBase64Encoded"]
                    .iter()
                    .any(|suffix| pointer.ends_with(suffix))
        }) {
            crate::resource::ResourceInputForm::BytesOnly
        } else {
            self.resource_input_form()
        }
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
            .expect("Gemini codec binding")
            .execution_modes
            .clone()
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        let body = encode_interaction(call, self.api_type)?;
        json_request(call.context, Method::POST, "interactions", body)
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        ensure_success(&response)?;
        if is_sse(response.headers.get(CONTENT_TYPE)) {
            return decode_buffered_interaction_stream(response, self.api_type);
        }
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        Ok(ProtocolExecution::Immediate(normalize_interaction(
            &value,
            self.api_type,
        )?))
    }

    async fn decode_stream(
        &self,
        response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ProtocolStream> {
        ensure_stream_success(&response)?;
        if !is_sse(response.headers.get(CONTENT_TYPE)) {
            return Err(ProtocolError::invalid_response(
                "Gemini Interactions stream must use text/event-stream",
            )
            .with_request_id(Some(response.request_id)));
        }
        interaction_protocol_stream(response, self.api_type).await
    }
}

#[derive(Clone)]
struct GeminiBackgroundInteractionCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl GeminiBackgroundInteractionCodec {
    fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl NativeTaskCodec for GeminiBackgroundInteractionCodec {
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::UrlOrBytes
    }

    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        self.api_type
    }

    fn operations(&self) -> BTreeSet<NativeTaskOperation> {
        BTreeSet::from([
            NativeTaskOperation::Submit,
            NativeTaskOperation::Status,
            NativeTaskOperation::Result,
            NativeTaskOperation::Cancel,
        ])
    }

    fn max_poll_duration(&self) -> Duration {
        Duration::from_secs(24 * 60 * 60)
    }

    fn encode_native(&self, input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest> {
        match input.operation {
            NativeTaskOperation::Submit => {
                let codec_input = input.codec_input.ok_or_else(|| {
                    ProtocolError::invalid_request(
                        "Gemini background interaction submit requires canonical input",
                    )
                })?;
                let mut body = encode_interaction(
                    &CodecCall {
                        api_type: self.api_type,
                        input: codec_input,
                        context: input.context,
                    },
                    self.api_type,
                )?;
                let body = body.as_object_mut().ok_or_else(|| {
                    ProtocolError::invalid_request("Gemini interaction body must be an object")
                })?;
                body.insert("background".to_string(), Value::Bool(true));
                body.insert("store".to_string(), Value::Bool(true));
                body.remove("stream");
                json_request(
                    input.context,
                    Method::POST,
                    "interactions",
                    Value::Object(body.clone()),
                )
            }
            NativeTaskOperation::Status | NativeTaskOperation::Result => {
                let id = interaction_task_id(input)?;
                json_request(
                    input.context,
                    Method::GET,
                    &format!("interactions/{id}"),
                    Value::Null,
                )
            }
            NativeTaskOperation::Cancel => {
                let id = interaction_task_id(input)?;
                json_request(
                    input.context,
                    Method::POST,
                    &format!("interactions/{id}/cancel"),
                    json!({}),
                )
            }
        }
    }

    async fn decode_native(
        &self,
        operation: NativeTaskOperation,
        response: HttpResponse,
    ) -> ProtocolResultValue<NativeTaskOutput> {
        ensure_success(&response)?;
        if operation == NativeTaskOperation::Cancel {
            return Ok(NativeTaskOutput::Cancelled { accepted: true });
        }
        let retry_after = response.retry_after;
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        match operation {
            NativeTaskOperation::Submit => {
                let id = required_output_string(&value, "id")?;
                let mut handle = NativeTaskHandle::new(id)?;
                handle.state = interaction_task_state(&value)?;
                handle.poll_after = retry_after.or(Some(Duration::from_secs(2)));
                handle.cancel_supported = true;
                Ok(NativeTaskOutput::Submitted(handle))
            }
            NativeTaskOperation::Status => {
                let state = interaction_task_state(&value)?;
                if state == NativeTaskState::Failed {
                    return Err(interaction_failure(&value));
                }
                Ok(NativeTaskOutput::Status {
                    state,
                    retry_after: retry_after.or(Some(Duration::from_secs(2))),
                    result_ref: None,
                    result_usage: decode_usage(value.get("usage"))?,
                    result_artifacts: BTreeMap::new(),
                })
            }
            NativeTaskOperation::Result => Ok(NativeTaskOutput::Result(normalize_interaction(
                &value,
                self.api_type,
            )?)),
            NativeTaskOperation::Cancel => unreachable!(),
        }
    }
}

fn interaction_task_id(input: &NativeTaskInput<'_>) -> ProtocolResultValue<String> {
    let id = input.remote_task_id.ok_or_else(|| {
        ProtocolError::invalid_request("Gemini interaction lifecycle requires an interaction ID")
    })?;
    if id.is_empty()
        || id.len() > 512
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(ProtocolError::invalid_request(
            "Gemini interaction ID contains invalid path characters",
        ));
    }
    Ok(id.to_string())
}

fn interaction_task_state(value: &Value) -> ProtocolResultValue<NativeTaskState> {
    match value.get("status").and_then(Value::as_str) {
        Some("queued") => Ok(NativeTaskState::Queued),
        Some("in_progress") => Ok(NativeTaskState::Running),
        Some("completed" | "requires_action") => Ok(NativeTaskState::Succeeded),
        Some("failed" | "incomplete") => Ok(NativeTaskState::Failed),
        Some("cancelled" | "canceled") => Ok(NativeTaskState::Cancelled),
        _ => Err(ProtocolError::invalid_response(
            "Gemini background interaction contains an unknown status",
        )),
    }
}

fn encode_interaction(call: &CodecCall<'_>, api_type: ApiType) -> ProtocolResultValue<Value> {
    let mut body = Map::new();
    body.insert(
        "model".to_string(),
        Value::String(provider_model_id(&call.input.resolved_parameters)?),
    );
    match (&call.input.canonical_request, api_type) {
        (AiccCall::ChatCompletionsCreate(request), ApiType::Llm) => {
            encode_llm(request, call, &mut body)?
        }
        (AiccCall::VisionOcr(request), ApiType::VisionOcr) => {
            encode_vision_ocr(request, call, &mut body)?
        }
        (AiccCall::VisionCaption(request), ApiType::VisionCaption) => {
            encode_vision_caption(request, call, &mut body)?
        }
        (AiccCall::VisionDetect(request), ApiType::VisionDetect) => {
            encode_vision_detect(request, call, &mut body)?
        }
        (AiccCall::VisionSegment(request), ApiType::VisionSegment) => {
            encode_vision_segment(request, call, &mut body)?
        }
        (AiccCall::AudioSpeechRecognition(request), ApiType::AudioSpeechRecognition) => {
            encode_asr(request, call, &mut body)?
        }
        (AiccCall::ImagesGenerate(request), ApiType::ImageTextToImage) => {
            encode_text_to_image(request, call.context, &mut body)?
        }
        (AiccCall::ImageToImage(request), ApiType::ImageImageToImage) => {
            encode_image_to_image(request, call, &mut body)?
        }
        (AiccCall::AudioTextToSpeech(request), ApiType::AudioTextToSpeech) => {
            encode_tts(request, call.context, &mut body)?
        }
        (AiccCall::AudioMusic(request), ApiType::AudioMusic) => encode_music(request, &mut body)?,
        (AiccCall::VideoGenerate(_), ApiType::VideoGenerate) => {
            encode_interaction_generate(call, &mut body)?
        }
        (AiccCall::VideoEdit(request), ApiType::VideoEdit) => {
            encode_interaction_video_edit(request, call, &mut body)?
        }
        (AiccCall::VideoExtend(request), ApiType::VideoExtend) => {
            encode_interaction_video_extend(request, call, &mut body)?
        }
        _ => {
            return Err(ProtocolError::invalid_request(
                "Gemini Interactions codec received the wrong canonical request",
            ));
        }
    }
    apply_interaction_parameters(&mut body, &call.input.resolved_parameters)?;
    validate_interaction_body(&body)?;
    Ok(Value::Object(body))
}

fn encode_llm(
    request: &LlmChatInvokeRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    let mut input = Vec::new();
    let mut system = Vec::new();
    let mut tool_names = BTreeMap::new();
    for message in &request.messages {
        message.validate().map_err(|error| {
            ProtocolError::invalid_request(format!("invalid canonical message: {error}"))
        })?;
        match message.role {
            AiRole::System | AiRole::Developer => {
                for content in &message.content {
                    let AiContent::Text { text } = content else {
                        return Err(ProtocolError::invalid_request(
                            "Gemini system instructions only accept text content",
                        ));
                    };
                    system.push(text.clone());
                }
            }
            AiRole::User => input.push(json!({
                "type": "user_input",
                "content": encode_interaction_content(&message.content, call)?
            })),
            AiRole::Assistant => {
                for block in &message.content {
                    if let AiContent::ToolUse { call_id, name, .. } = block {
                        if tool_names.insert(call_id.clone(), name.clone()).is_some() {
                            return Err(ProtocolError::invalid_request(
                                "Gemini function call IDs must be unique",
                            ));
                        }
                    }
                }
                encode_assistant_steps(&message.content, call, &mut input)?;
            }
            AiRole::Tool => {
                let [AiContent::ToolResult {
                    call_id,
                    content,
                    is_error,
                }] = message.content.as_slice()
                else {
                    return Err(ProtocolError::invalid_request(
                        "Gemini tool message must contain one tool result",
                    ));
                };
                let name = tool_names.remove(call_id).ok_or_else(|| {
                    ProtocolError::invalid_request(
                        "Gemini function result has no matching function call",
                    )
                })?;
                input.push(json!({
                    "type": "function_result",
                    "call_id": call_id,
                    "name": name,
                    "result": encode_tool_result(content, call)?,
                    "is_error": is_error
                }));
            }
        }
    }
    body.insert("input".to_string(), Value::Array(input));
    if !system.is_empty() {
        body.insert(
            "system_instruction".to_string(),
            Value::String(system.join("\n")),
        );
    }
    if !request.tools.is_empty() {
        body.insert(
            "tools".to_string(),
            Value::Array(
                request
                    .tools
                    .iter()
                    .map(|tool| {
                        if tool.tool_type != "function" || tool.name.trim().is_empty() {
                            return Err(ProtocolError::invalid_request(
                                "Gemini only maps named function tools",
                            ));
                        }
                        Ok(json!({
                            "type": "function",
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.args_json_schema
                        }))
                    })
                    .collect::<ProtocolResultValue<Vec<_>>>()?,
            ),
        );
    }
    let mut generation = Map::new();
    call.context.ignore_unsupported_options(
        "Gemini Interactions",
        &[
            ("temperature", request.temperature.is_some()),
            ("top_p", request.top_p.is_some()),
        ],
    );
    if let Some(tokens) = request.max_output_tokens {
        generation.insert("max_output_tokens".to_string(), tokens.into());
    }
    if let Some(seed) = request.seed {
        generation.insert("seed".to_string(), seed.into());
    }
    if !request.stop.is_empty() {
        generation.insert("stop_sequences".to_string(), json!(request.stop));
    }
    if !generation.is_empty() {
        body.insert("generation_config".to_string(), Value::Object(generation));
    }
    if let Some(format) = &request.response_format {
        body.insert(
            "response_format".to_string(),
            encode_text_response_format(format)?,
        );
    }
    if request.execution_mode == AiccExecutionMode::Stream {
        body.insert("stream".to_string(), Value::Bool(true));
    }
    Ok(())
}

fn encode_text_response_format(format: &LlmResponseFormat) -> ProtocolResultValue<Value> {
    match format.format_type {
        LlmResponseFormatType::Text => Ok(json!({"type":"text", "mime_type":"text/plain"})),
        LlmResponseFormatType::JsonSchema => {
            let schema = format.json_schema.as_ref().ok_or_else(|| {
                ProtocolError::invalid_request(
                    "Gemini json_schema response format requires a schema",
                )
            })?;
            if !schema.schema.is_object() {
                return Err(ProtocolError::invalid_request(
                    "Gemini response json_schema must be an object",
                ));
            }
            Ok(json!({"type":"text", "mime_type":"application/json", "schema":schema.schema}))
        }
    }
}

fn encode_interaction_content(
    content: &[AiContent],
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Vec<Value>> {
    content
        .iter()
        .map(|block| match block {
            AiContent::Text { text } => Ok(json!({"type":"text", "text":text})),
            AiContent::Image { source } => encode_resource(source, "image", call.context),
            AiContent::Document { source, title } => {
                encode_document(source, title.as_deref(), call.context)
            }
            AiContent::ToolUse { .. } | AiContent::Thinking { .. } => {
                Err(ProtocolError::invalid_request(
                    "Gemini user input cannot contain model-generated steps",
                ))
            }
            AiContent::ProviderState { source, .. }
                if super::provider_state_is_native(source, &call.context.state_coordinate) =>
            {
                Err(ProtocolError::invalid_request(
                    "Gemini provider state must be replayed in assistant history",
                ))
            }
            AiContent::ProviderState {
                provider, value, ..
            } => Ok(foreign_provider_state_text(provider, value)
                .map(|text| json!({"type":"text", "text":text}))
                .unwrap_or(Value::Null)),
            AiContent::ToolResult { .. } => Err(ProtocolError::invalid_request(
                "Gemini tool results must use the canonical tool role",
            )),
        })
        .filter_map(|part| match part {
            Ok(Value::Null) => None,
            other => Some(other),
        })
        .collect()
}

fn encode_assistant_steps(
    content: &[AiContent],
    call: &CodecCall<'_>,
    input: &mut Vec<Value>,
) -> ProtocolResultValue<()> {
    let initial_len = input.len();
    let native_steps = content
        .iter()
        .filter_map(|block| match block {
            AiContent::ProviderState { source, value, .. }
                if super::provider_state_is_native(source, &call.context.state_coordinate)
                    && value.get("type").and_then(Value::as_str).is_some() =>
            {
                Some(value.clone())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if !native_steps.is_empty() {
        for step in native_steps {
            input.push(encode_provider_state_resources(step, call.context)?);
        }
        return Ok(());
    }
    let mut model_content = Vec::new();
    // Gemini refuses a turn whose first function call has no thought
    // signature before it. History AICC did not record (a caller's own) has
    // none, so that turn gets the documented stand-in, as GenerateContent does.
    let mut signed = false;
    let flush_model_output = |model_content: &mut Vec<Value>, input: &mut Vec<Value>| {
        if !model_content.is_empty() {
            input.push(json!({
                "type": "model_output",
                "content": std::mem::take(model_content)
            }));
        }
    };
    for block in content {
        match block {
            AiContent::Text { text } => model_content.push(json!({"type":"text", "text":text})),
            AiContent::Image { source } => {
                model_content.push(encode_resource(source, "image", call.context)?);
            }
            AiContent::Document { source, title } => {
                model_content.push(encode_document(source, title.as_deref(), call.context)?);
            }
            AiContent::ToolUse {
                call_id,
                name,
                args,
            } => {
                flush_model_output(&mut model_content, input);
                if !signed {
                    input.push(json!({
                        "type":"thought",
                        "signature":super::gemini_generate_content::SKIP_THOUGHT_SIGNATURE
                    }));
                    signed = true;
                }
                input.push(json!({
                    "type":"function_call", "id":call_id, "name":name, "arguments":args
                }));
            }
            AiContent::Thinking {
                summary,
                text,
                provider_metadata,
                ..
            } => {
                flush_model_output(&mut model_content, input);
                let mut thought =
                    Map::from_iter([("type".to_string(), Value::String("thought".to_string()))]);
                if let Some(summary) = summary.as_deref().or(text.as_deref()) {
                    thought.insert(
                        "summary".to_string(),
                        json!([{"type":"text", "text":summary}]),
                    );
                }
                if let Some(signature) = provider_metadata
                    .as_ref()
                    .and_then(|metadata| metadata.get("signature"))
                    .and_then(Value::as_str)
                {
                    thought.insert(
                        "signature".to_string(),
                        Value::String(signature.to_string()),
                    );
                    signed = true;
                }
                input.push(Value::Object(thought));
            }
            AiContent::ProviderState { source, value, .. }
                if super::provider_state_is_native(source, &call.context.state_coordinate)
                    && value.is_object() =>
            {
                flush_model_output(&mut model_content, input);
                input.push(encode_provider_state_resources(
                    value.clone(),
                    call.context,
                )?);
            }
            AiContent::ProviderState {
                provider, value, ..
            } => {
                if let Some(text) = foreign_provider_state_text(provider, value) {
                    model_content.push(json!({"type":"text", "text":text}));
                }
            }
            AiContent::ToolResult { .. } => {
                return Err(ProtocolError::invalid_request(
                    "Gemini tool results must use the canonical tool role",
                ));
            }
        }
    }
    flush_model_output(&mut model_content, input);
    if input.len() == initial_len {
        return Err(ProtocolError::invalid_request(
            "Gemini assistant history has no representable steps",
        ));
    }
    Ok(())
}

fn encode_tool_result(
    content: &[AiToolResultContent],
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Vec<Value>> {
    content
        .iter()
        .map(|part| match part {
            AiToolResultContent::Text { text } => Ok(json!({"type":"text", "text":text})),
            AiToolResultContent::Image { source } => encode_resource(source, "image", call.context),
            AiToolResultContent::Document { source, title } => {
                encode_document(source, title.as_deref(), call.context)
            }
        })
        .collect()
}

fn encode_provider_state_resources(
    mut value: Value,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    fn restore(value: &mut Value, context: &CodecContext) -> ProtocolResultValue<()> {
        match value {
            Value::Array(items) => {
                for item in items {
                    restore(item, context)?;
                }
            }
            Value::Object(object) => {
                for field in ["data", "videoBytes", "bytesBase64Encoded"] {
                    let Some(encoded) = object.get(field).cloned() else {
                        continue;
                    };
                    let Ok(resource) = serde_json::from_value::<ResourceRef>(encoded) else {
                        continue;
                    };
                    let bytes = match &resource {
                        ResourceRef::Base64 { data_base64, .. } => {
                            STANDARD.decode(data_base64).map_err(|_| {
                                ProtocolError::invalid_request("resource contains invalid base64")
                            })?
                        }
                        ResourceRef::Url { .. } | ResourceRef::NamedObject { .. } => {
                            context.materialized_resource(&resource)?.bytes.to_vec()
                        }
                    };
                    object.insert(field.to_string(), Value::String(STANDARD.encode(bytes)));
                }
                for item in object.values_mut() {
                    restore(item, context)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    restore(&mut value, context)?;
    Ok(value)
}

fn encode_vision_ocr(
    request: &VisionOcrRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert("input".to_string(), Value::Array(vec![
        json!({"type":"text", "text":"Extract all text from this document and return structured OCR JSON."}),
        encode_resource(&request.document, resource_kind(&request.document, "document", call.context), call.context)?,
    ]));
    body.insert(
        "response_format".to_string(),
        json!({"type":"text", "mime_type":"application/json"}),
    );
    Ok(())
}

fn encode_vision_caption(
    request: &VisionCaptionRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert("input".to_string(), Value::Array(vec![
        json!({"type":"text", "text":format!("Caption this image{}{}.", request.style.as_ref().map(|v| format!(" in {v} style")).unwrap_or_default(), request.language.as_ref().map(|v| format!(" using {v}")).unwrap_or_default())}),
        encode_resource(&request.image, "image", call.context)?,
    ]));
    Ok(())
}

fn encode_vision_detect(
    request: &VisionDetectRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert("input".to_string(), Value::Array(vec![
        json!({"type":"text", "text":format!("Detect all prominent items in the image{}. Return only raw JSON matching the response schema; do not use markdown code fences. The top-level object must contain a boxes array, and every item must contain box_2d and label. The box_2d must be [ymin, xmin, ymax, xmax] normalized to 0-1000.", request.classes.as_ref().filter(|classes| !classes.is_empty()).map(|classes| format!(" matching these classes: {}", classes.join(", "))).unwrap_or_default())}),
        encode_resource(&request.image, "image", call.context)?,
    ]));
    body.insert(
        "response_format".to_string(),
        gemini_detection_response_format(),
    );
    Ok(())
}

fn encode_vision_segment(
    request: &VisionSegmentRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert("input".to_string(), Value::Array(vec![
        json!({"type":"text", "text":format!("Give segmentation masks for the requested subjects. Return only raw JSON matching the response schema; do not use markdown code fences. The top-level object must contain a boxes array, and every item must contain box_2d, mask, and label. Each box_2d must be [ymin, xmin, ymax, xmax]. Each mask must be an array of separate two-number [x, y] arrays, never a flattened coordinate list. Normalize every coordinate to 0-1000. Prompt: {:?}", request.prompt)}),
        encode_resource(&request.image, "image", call.context)?,
    ]));
    body.insert(
        "response_format".to_string(),
        gemini_segmentation_response_format(),
    );
    Ok(())
}

fn gemini_detection_response_format() -> Value {
    json!({
        "type": "text",
        "mime_type": "application/json",
        "schema": {
            "type": "object",
            "properties": {
                "boxes": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "box_2d": {"type": "array", "items": {"type": "integer"}},
                            "label": {"type": "string"}
                        },
                        "required": ["box_2d", "label"]
                    }
                }
            },
            "required": ["boxes"]
        }
    })
}

fn gemini_segmentation_response_format() -> Value {
    json!({
        "type": "text",
        "mime_type": "application/json",
        "schema": {
            "type": "object",
            "properties": {
                "boxes": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "box_2d": {"type": "array", "items": {"type": "integer"}},
                            "mask": {
                                "type": "array",
                                "items": {"type": "array", "items": {"type": "integer"}}
                            },
                            "label": {"type": "string"}
                        },
                        "required": ["box_2d", "mask", "label"]
                    }
                }
            },
            "required": ["boxes"]
        }
    })
}

fn encode_asr(
    request: &AudioSpeechRecognitionRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert(
        "input".to_string(),
        Value::Array(vec![encode_resource(
            &request.audio,
            "audio",
            call.context,
        )?]),
    );
    if request
        .output_formats
        .as_ref()
        .is_some_and(|formats| !formats.is_empty())
    {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "Gemini Interactions transcription does not define output_formats",
        ));
    }
    let mut transcription = Map::new();
    if let Some(language) = &request.language {
        transcription.insert("language_codes".to_string(), json!([language]));
    }
    if request.diarization == Some(true) || request.timestamps.is_some() {
        let mut mode = Map::from_iter([("type".to_string(), json!("verbatim"))]);
        if request.diarization == Some(true) {
            mode.insert("diarization_mode".to_string(), json!("speaker"));
        }
        if let Some(timestamps) = &request.timestamps {
            if timestamps != "word" {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "Gemini Interactions transcription only supports word timestamps",
                ));
            }
            mode.insert("timestamp_granularities".to_string(), json!(["word"]));
        }
        transcription.insert("mode".to_string(), Value::Object(mode));
    }
    body.insert(
        "generation_config".to_string(),
        json!({"transcription_config": transcription}),
    );
    Ok(())
}

fn encode_text_to_image(
    request: &TextToImageInvokeRequest,
    context: &CodecContext,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert("input".to_string(), Value::String(request.prompt.clone()));
    context.ignore_unsupported_options(
        "Gemini Interactions image",
        &[
            ("n", request.n.is_some_and(|n| n != 1)),
            ("negative_prompt", request.negative_prompt.is_some()),
            ("quality", request.quality.is_some()),
            ("style", request.style.is_some()),
            (
                "output.size",
                request
                    .output
                    .as_ref()
                    .is_some_and(|output| output.size.is_some()),
            ),
        ],
    );
    apply_image_options(
        body,
        request.output.as_ref(),
        request.size.as_deref(),
        request.aspect_ratio.as_deref(),
        request.seed,
        context,
    )
}

fn encode_image_to_image(
    request: &ImageToImageRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    if request.images.is_empty() {
        return Err(ProtocolError::invalid_request(
            "Gemini image edit requires at least one image",
        ));
    }
    let mut input = vec![json!({"type":"text", "text":request.prompt})];
    for image in &request.images {
        input.push(encode_resource(image, "image", call.context)?);
    }
    body.insert("input".to_string(), Value::Array(input));
    call.context.ignore_unsupported_options(
        "Gemini Interactions image edit",
        &[
            ("negative_prompt", request.negative_prompt.is_some()),
            ("quality", request.quality.is_some()),
            ("strength", request.strength.is_some()),
        ],
    );
    apply_image_options(
        body,
        request.output.as_ref(),
        request
            .output
            .as_ref()
            .and_then(|output| output.size.as_deref()),
        request.aspect_ratio.as_deref(),
        request.seed,
        call.context,
    )
}

/// Image output options of both image API types. `size` is the contract's
/// canonical spelling (lowercase `WxH`, an uppercase `K` tier or `auto`);
/// Interactions only takes tiers (`512` for half a K), so an exact pixel size
/// is dropped with a warning and `auto` leaves the choice to the model.
fn apply_image_options(
    body: &mut Map<String, Value>,
    output: Option<&buckyos_api::AiOutputOptions>,
    size: Option<&str>,
    aspect_ratio: Option<&str>,
    seed: Option<u64>,
    context: &CodecContext,
) -> ProtocolResultValue<()> {
    let mut format = Map::from_iter([("type".to_string(), json!("image"))]);
    if let Some(mime) = output.and_then(|output| output.media_type.as_ref()) {
        if mime != "image/jpeg" {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "Gemini Interactions image response format only supports image/jpeg",
            ));
        }
        format.insert("mime_type".to_string(), json!(mime));
    }
    let tier = size.filter(|size| *size != "auto" && size.ends_with('K'));
    context.ignore_unsupported_options(
        "Gemini Interactions image",
        &[(
            "size",
            size.is_some_and(|size| size != "auto") && tier.is_none(),
        )],
    );
    if let Some(tier) = tier {
        let tier = if tier == "0.5K" { "512" } else { tier };
        format.insert("image_size".to_string(), json!(tier));
    }
    if let Some(ratio) = aspect_ratio {
        let ratio = buckyos_api::parse_aspect_ratio(ratio)
            .map(|(width, height)| {
                let (width, height) = buckyos_api::reduce_ratio(width, height);
                format!("{width}:{height}")
            })
            .unwrap_or_else(|| ratio.to_string());
        format.insert("aspect_ratio".to_string(), json!(ratio));
    }
    body.insert("response_format".to_string(), Value::Object(format));
    if let Some(seed) = seed {
        body.insert("generation_config".to_string(), json!({"seed": seed}));
    }
    Ok(())
}

fn encode_tts(
    request: &AudioTextToSpeechRequest,
    context: &CodecContext,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert("input".to_string(), Value::String(request.text.clone()));
    context.ignore_unsupported_options(
        "Gemini Interactions speech",
        &[("speed", request.speed.is_some())],
    );
    body.insert(
        "response_format".to_string(),
        Value::Object(audio_response_format(request.output.as_ref())?),
    );
    if request.execution_mode == AiccExecutionMode::Stream {
        body.insert("stream".to_string(), Value::Bool(true));
    }
    Ok(())
}

fn encode_music(
    request: &AudioMusicRequest,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    let mut prompt = request.prompt.clone();
    if let Some(duration) = request.duration_seconds {
        let duration = finite_number("duration_seconds", duration)?;
        prompt.push_str(&format!("\nTarget duration: {duration} seconds."));
    }
    if let Some(instrumental) = request.instrumental {
        prompt.push_str(if instrumental {
            "\nInstrumental only, no vocals."
        } else {
            "\nInclude vocals."
        });
    }
    if let Some(lyrics) = &request.lyrics {
        prompt.push_str("\nUse the following lyrics:\n");
        prompt.push_str(lyrics);
    }
    body.insert("input".to_string(), Value::String(prompt));
    body.insert(
        "response_format".to_string(),
        Value::Object(audio_response_format(request.output.as_ref())?),
    );
    let mut config = Map::new();
    if let Some(seed) = request.seed {
        config.insert("seed".to_string(), seed.into());
    }
    if !config.is_empty() {
        body.insert("generation_config".to_string(), Value::Object(config));
    }
    Ok(())
}

fn audio_response_format(
    output: Option<&buckyos_api::AiOutputOptions>,
) -> ProtocolResultValue<Map<String, Value>> {
    const MIMES: &[&str] = &[
        "audio/mp3",
        "audio/ogg_opus",
        "audio/l16",
        "audio/wav",
        "audio/alaw",
        "audio/mulaw",
    ];
    let mut format = Map::from_iter([("type".to_string(), json!("audio"))]);
    if let Some(output) = output {
        if let Some(mime) = &output.media_type {
            let mime = if mime == "audio/mpeg" {
                "audio/mp3"
            } else {
                mime
            };
            if !MIMES.contains(&mime) {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    format!("Gemini Interactions does not support audio response MIME `{mime}`"),
                ));
            }
            format.insert("mime_type".to_string(), json!(mime));
        }
        if let Some(sample_rate) = output.sample_rate {
            format.insert("sample_rate".to_string(), sample_rate.into());
        }
    }
    Ok(format)
}

fn encode_interaction_generate(
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    let (request, plan) = video_generate_input(call.input)?;
    if plan.negative_prompt.is_some()
        || plan.fps.is_some()
        || plan.size.is_some()
        || plan.generate_audio.is_some()
    {
        return Err(video_unsupported(
            "Gemini Interactions video has no negative prompt, fps, exact size or audio switch",
        ));
    }
    let prompt = plan.submitted_prompt.clone().unwrap_or_default();
    let mut input = Vec::new();
    for planned in &plan.inputs {
        if planned.kind != VideoConditionKind::ReferenceImage {
            return Err(video_unsupported(
                "Gemini Interactions video only takes reference images",
            ));
        }
        input.push(encode_resource(
            planned_resource(request, planned)?,
            "image",
            call.context,
        )?);
    }
    if input.is_empty() {
        body.insert("input".to_string(), Value::String(prompt));
    } else {
        input.push(json!({"type":"text", "text":prompt}));
        body.insert("input".to_string(), Value::Array(input));
    }
    body.insert(
        "response_format".to_string(),
        Value::Object(video_response_format(
            plan.duration_seconds,
            plan.aspect_ratio.as_ref(),
            plan.resolution.as_ref(),
        )?),
    );
    if let Some(seed) = plan.seed {
        body.insert("generation_config".to_string(), json!({"seed": seed}));
    }
    Ok(())
}

fn encode_interaction_video_edit(
    request: &VideoEditRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    if request
        .output
        .as_ref()
        .is_some_and(|output| !output.is_empty())
    {
        return Err(video_unsupported(
            "Gemini Interactions video editing keeps the source format; output options are not accepted",
        ));
    }
    body.insert(
        "input".to_string(),
        Value::Array(vec![
            encode_resource(&request.video, "video", call.context)?,
            json!({"type":"text", "text":request.prompt}),
        ]),
    );
    body.insert(
        "response_format".to_string(),
        Value::Object(video_response_format(None, None, None)?),
    );
    Ok(())
}

fn encode_interaction_video_extend(
    request: &VideoExtendRequest,
    call: &CodecCall<'_>,
    body: &mut Map<String, Value>,
) -> ProtocolResultValue<()> {
    body.insert(
        "input".to_string(),
        Value::Array(vec![
            encode_resource(&request.video, "video", call.context)?,
            json!({"type":"text", "text":request.prompt}),
        ]),
    );
    body.insert(
        "response_format".to_string(),
        Value::Object(video_response_format(
            request.duration_seconds,
            None,
            request.resolution.as_ref(),
        )?),
    );
    if let Some(handle) = &request.continuation_handle {
        body.insert("previous_interaction_id".to_string(), json!(handle));
    }
    Ok(())
}

fn video_response_format(
    duration_seconds: Option<f64>,
    aspect_ratio: Option<&String>,
    resolution: Option<&String>,
) -> ProtocolResultValue<Map<String, Value>> {
    let mut format = Map::from_iter([("type".to_string(), json!("video"))]);
    if let Some(duration) = duration_seconds {
        finite_number("duration_seconds", duration)?;
        let duration = if duration.fract() == 0.0 {
            format!("{duration:.0}s")
        } else {
            format!("{duration}s")
        };
        format.insert("duration".to_string(), json!(duration));
    }
    if let Some(value) = aspect_ratio {
        format.insert("aspect_ratio".to_string(), json!(value));
    }
    if let Some(value) = resolution {
        format.insert("resolution".to_string(), json!(value));
    }
    Ok(format)
}

fn apply_interaction_parameters(
    body: &mut Map<String, Value>,
    parameters: &BTreeMap<String, Value>,
) -> ProtocolResultValue<()> {
    const ALLOWED: &[&str] = &[
        "background",
        "generation_config",
        "previous_interaction_id",
        "response_format",
        "store",
        "stream",
        "system_instruction",
        "tools",
        "safety_settings",
    ];
    for (name, value) in parameters {
        if matches!(
            name.as_str(),
            "provider_model_id" | "stream" | "web_search" | crate::video::VIDEO_PLAN_PARAMETER
        ) {
            continue;
        }
        if !ALLOWED.contains(&name.as_str()) {
            return Err(ProtocolError::invalid_request(format!(
                "resolved Gemini parameter `{name}` is not supported"
            )));
        }
        // Rule options (thinking level, speech config) fill the request's own
        // generation_config; they must not drop its max tokens, seed or stops.
        if name == "generation_config" {
            if let (Some(Value::Object(request)), Value::Object(options)) =
                (body.get_mut(name), value)
            {
                for (key, option) in options {
                    request.entry(key.clone()).or_insert_with(|| option.clone());
                }
                continue;
            }
        }
        body.insert(name.clone(), value.clone());
    }
    if let Some(value) = parameters.get(features::WEB_SEARCH) {
        let enabled = value.as_bool().ok_or_else(|| {
            ProtocolError::invalid_request("resolved web_search must be a boolean")
        })?;
        if enabled || body.contains_key("tools") {
            let tools = body
                .entry("tools")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or_else(|| ProtocolError::invalid_request("tools must be an array"))?;
            tools.retain(|tool| tool.get("type").and_then(Value::as_str) != Some("google_search"));
            if enabled {
                tools.push(json!({"type": "google_search"}));
            }
        }
    }
    Ok(())
}

fn validate_interaction_body(body: &Map<String, Value>) -> ProtocolResultValue<()> {
    if let Some(generation) = body.get("generation_config") {
        let generation = generation.as_object().ok_or_else(|| {
            ProtocolError::invalid_request("Gemini generation_config must be an object")
        })?;
        const KEYS: &[&str] = &[
            "image_config",
            "max_output_tokens",
            "seed",
            "speech_config",
            "stop_sequences",
            "thinking_level",
            "thinking_summaries",
            "tool_choice",
            "transcription_config",
            "video_config",
        ];
        if let Some(key) = generation.keys().find(|key| !KEYS.contains(&key.as_str())) {
            return Err(ProtocolError::invalid_request(format!(
                "Gemini generation_config field `{key}` is not defined by the v1beta protocol"
            )));
        }
    }
    if let Some(format) = body.get("response_format") {
        match format {
            Value::Object(format) => validate_response_format(format)?,
            Value::Array(formats) => {
                for format in formats {
                    validate_response_format(format.as_object().ok_or_else(|| {
                        ProtocolError::invalid_request(
                            "Gemini response_format array entries must be objects",
                        )
                    })?)?;
                }
            }
            _ => {
                return Err(ProtocolError::invalid_request(
                    "Gemini response_format must be an object or array",
                ));
            }
        }
    }
    Ok(())
}

fn validate_response_format(format: &Map<String, Value>) -> ProtocolResultValue<()> {
    let (kind, keys): (&str, &[&str]) = match format.get("type").and_then(Value::as_str) {
        Some("text") => ("text", &["type", "mime_type", "schema"]),
        Some("image") => (
            "image",
            &[
                "type",
                "aspect_ratio",
                "delivery",
                "image_size",
                "mime_type",
            ],
        ),
        Some("audio") => (
            "audio",
            &["type", "bit_rate", "delivery", "mime_type", "sample_rate"],
        ),
        Some("video") => (
            "video",
            &["type", "aspect_ratio", "delivery", "duration", "resolution"],
        ),
        _ => {
            return Err(ProtocolError::invalid_request(
                "Gemini response_format has an invalid type",
            ));
        }
    };
    if let Some(key) = format.keys().find(|key| !keys.contains(&key.as_str())) {
        return Err(ProtocolError::invalid_request(format!(
            "Gemini {kind} response_format field `{key}` is not defined by the v1beta protocol"
        )));
    }
    Ok(())
}

/// A canonical document block in the content type its MIME names. Content
/// blocks carry no title field in the Interactions schema, so a title is
/// dropped with a warning.
fn encode_document(
    source: &ResourceRef,
    title: Option<&str>,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    context
        .ignore_unsupported_options("Gemini Interactions content", &[("title", title.is_some())]);
    encode_resource(source, resource_kind(source, "document", context), context)
}

fn encode_resource(
    source: &ResourceRef,
    kind: &str,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    if matches!(source, ResourceRef::NamedObject { .. }) {
        let resource = context.materialized_resource(source)?;
        if let Some(artifact_id) = resource.provider_artifact_id.as_deref() {
            return Ok(provider_artifact_resource(kind, artifact_id));
        }
    }
    let mut value = encode_resource_payload(source, kind, context)?;
    // Raw audio is only decodable with its sampling format, which travels with
    // a stored object when the Provider that produced it stated one.
    if kind == "audio" {
        if let Ok(resource) = context.materialized_resource(source) {
            if let Some(sample_rate) = resource.audio_sample_rate {
                value["sample_rate"] = json!(sample_rate);
            }
            if let Some(channels) = resource.audio_channels {
                value["channels"] = json!(channels);
            }
        }
    }
    Ok(value)
}

fn encode_resource_payload(
    source: &ResourceRef,
    kind: &str,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    // Materialization may have handed this resource over as a URL because the
    // protocol takes one (`ResourceInputForm`). The object's own MIME is used
    // as the label, since the request carries no payload to sniff.
    if let Some(url) = context.materialized_url(source) {
        let mime = context.materialized_resource(source)?.mime.clone();
        return Ok(json!({"type":kind, "uri":url, "mime_type":mime}));
    }
    match source {
        ResourceRef::Url { url, mime_hint } => {
            Ok(json!({"type":kind, "uri":url, "mime_type":mime_hint}))
        }
        ResourceRef::Base64 { mime, data_base64 } => {
            STANDARD
                .decode(data_base64)
                .map_err(|_| ProtocolError::invalid_request("resource contains invalid base64"))?;
            Ok(json!({"type":kind, "data":data_base64, "mime_type":mime}))
        }
        ResourceRef::NamedObject { .. } => {
            let resource = context.materialized_resource(source)?;
            Ok(
                json!({"type":kind, "data":STANDARD.encode(&resource.bytes), "mime_type":resource.mime}),
            )
        }
    }
}

fn provider_artifact_resource(kind: &str, artifact_id: &str) -> Value {
    let mut resource = Map::from_iter([("type".to_string(), json!(kind))]);
    if artifact_id.starts_with("http://")
        || artifact_id.starts_with("https://")
        || artifact_id.starts_with("gs://")
    {
        resource.insert("uri".to_string(), json!(artifact_id));
    } else {
        resource.insert("id".to_string(), json!(artifact_id));
    }
    Value::Object(resource)
}

/// The Interactions content type for a resource, by its MIME: a Named Object
/// (or a URL without a hint) is labelled with the MIME materialization found.
fn resource_kind<'a>(source: &ResourceRef, fallback: &'a str, context: &CodecContext) -> &'a str {
    let mime = match source {
        ResourceRef::Url { mime_hint, .. } => mime_hint.as_deref(),
        ResourceRef::Base64 { mime, .. } => Some(mime.as_str()),
        ResourceRef::NamedObject { .. } => None,
    }
    .or_else(|| {
        context
            .materialized_resource(source)
            .ok()
            .map(|resource| resource.mime.as_str())
    });
    match mime.and_then(|mime| mime.split('/').next()) {
        Some("image") => "image",
        Some("audio") => "audio",
        Some("video") => "video",
        _ => fallback,
    }
}

pub(super) fn finite_number(name: &str, value: f64) -> ProtocolResultValue<Value> {
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| ProtocolError::invalid_request(format!("{name} must be finite")))
}

#[derive(Clone)]
pub(super) struct GeminiEmbeddingCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl GeminiEmbeddingCodec {
    pub(super) fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl OperationCodec for GeminiEmbeddingCodec {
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
        BTreeSet::from([ExecutionMode::Immediate])
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        let model = provider_model_id(&call.input.resolved_parameters)?;
        if let AiccCall::EmbeddingText(request) = &call.input.canonical_request {
            if !request.items.is_empty() {
                let mut request_template = Map::new();
                if let Some(dimensions) = request.dimensions {
                    request_template.insert("outputDimensionality".to_string(), dimensions.into());
                }
                apply_embedding_parameters(&mut request_template, &call.input.resolved_parameters)?;
                let requests = request
                    .items
                    .iter()
                    .map(|item| {
                        let mut entry = request_template.clone();
                        entry.insert("model".to_string(), json!(format!("models/{model}")));
                        entry.insert(
                            "content".to_string(),
                            json!({"parts":[encode_text_embedding_item(item, call.context)?]}),
                        );
                        Ok(Value::Object(entry))
                    })
                    .collect::<ProtocolResultValue<Vec<_>>>()?;
                return json_request(
                    call.context,
                    Method::POST,
                    &format!("models/{model}:batchEmbedContents"),
                    json!({"requests":requests}),
                );
            }
        }
        let content = match (&call.input.canonical_request, self.api_type) {
            (AiccCall::EmbeddingText(request), ApiType::EmbeddingText) => {
                encode_text_embedding(request, call.context)?
            }
            (AiccCall::EmbeddingMultimodal(request), ApiType::EmbeddingMultimodal) => {
                encode_multimodal_embedding(request, call.context)?
            }
            _ => {
                return Err(ProtocolError::invalid_request(
                    "Gemini embedding codec received the wrong canonical request",
                ));
            }
        };
        let dimensions = match &call.input.canonical_request {
            AiccCall::EmbeddingText(request) => request.dimensions,
            AiccCall::EmbeddingMultimodal(request) => request.dimensions,
            _ => None,
        };
        let mut body = Map::from_iter([("content".to_string(), content)]);
        if let Some(dimensions) = dimensions {
            body.insert("outputDimensionality".to_string(), dimensions.into());
        }
        apply_embedding_parameters(&mut body, &call.input.resolved_parameters)?;
        json_request(
            call.context,
            Method::POST,
            &format!("models/{model}:embedContent"),
            Value::Object(body),
        )
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        ensure_success(&response)?;
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        let embeddings = if let Some(items) = value.get("embeddings").and_then(Value::as_array) {
            items.iter().collect::<Vec<_>>()
        } else if let Some(item) = value.get("embedding") {
            vec![item]
        } else {
            return Err(ProtocolError::invalid_response(
                "Gemini embedding response is missing embedding or embeddings",
            ));
        };
        let data = embeddings
            .into_iter()
            .enumerate()
            .map(|(index, embedding)| {
                let values = embedding
                    .get("values")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        ProtocolError::invalid_response(
                            "Gemini embedding response is missing values",
                        )
                    })?
                    .iter()
                    .map(|value| {
                        value.as_f64().map(|number| number as f32).ok_or_else(|| {
                            ProtocolError::invalid_response(
                                "Gemini embedding value must be numeric",
                            )
                        })
                    })
                    .collect::<ProtocolResultValue<Vec<_>>>()?;
                Ok(json!({"index":index,"id":null,"embedding":values,"embedding_space_id":"gemini"}))
            })
            .collect::<ProtocolResultValue<Vec<_>>>()?;
        let usage = decode_embedding_usage(&value)?.or_else(|| Some(AiUsage::request_units(1)));
        Ok(ProtocolExecution::Immediate(ProtocolOutput {
            value: json!({"data":data,"data_resource":null}),
            usage,
            artifacts: Vec::new(),
        }))
    }
}

fn encode_text_embedding(
    request: &EmbeddingTextRequest,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    if request.items.len() != 1 {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "Gemini models.embedContent requires exactly one canonical embedding item",
        ));
    }
    let part = encode_text_embedding_item(&request.items[0], context)?;
    Ok(json!({"parts":[part]}))
}

fn encode_text_embedding_item(
    item: &EmbeddingTextItem,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    match item {
        EmbeddingTextItem::Text { text, .. } => Ok(json!({"text":text})),
        EmbeddingTextItem::Resource { resource, .. } => resource_part(resource, context),
    }
}

fn encode_multimodal_embedding(
    request: &EmbeddingMultimodalRequest,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    if request.items.len() != 1 {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "Gemini models.embedContent requires exactly one canonical multimodal item",
        ));
    }
    let item = &request.items[0];
    if item.text.is_none() && item.image.is_none() {
        return Err(ProtocolError::invalid_request(
            "Gemini multimodal embedding item must contain text or image",
        ));
    }
    let mut parts = Vec::new();
    if let Some(text) = &item.text {
        parts.push(json!({"text":text}));
    }
    if let Some(image) = &item.image {
        parts.push(resource_part(image, context)?);
    }
    Ok(json!({"parts":parts}))
}

pub(super) fn resource_part(
    resource: &ResourceRef,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    // Materialization may have handed this resource over as a URL because the
    // protocol takes one (`ResourceInputForm`). The object's own MIME is used
    // as the label, since the request carries no payload to sniff.
    if let Some(url) = context.materialized_url(resource) {
        let mime = context.materialized_resource(resource)?.mime.clone();
        return Ok(json!({"fileData":{"fileUri":url,"mimeType":mime}}));
    }
    match resource {
        ResourceRef::Url { url, mime_hint } => {
            Ok(json!({"fileData":{"fileUri":url,"mimeType":mime_hint}}))
        }
        ResourceRef::Base64 { mime, data_base64 } => {
            STANDARD.decode(data_base64).map_err(|_| {
                ProtocolError::invalid_request("Gemini resource contains invalid base64")
            })?;
            Ok(json!({"inlineData":{"mimeType":mime,"data":data_base64}}))
        }
        ResourceRef::NamedObject { .. } => {
            let resource = context.materialized_resource(resource)?;
            Ok(
                json!({"inlineData":{"mimeType":resource.mime,"data":STANDARD.encode(&resource.bytes)}}),
            )
        }
    }
}

fn apply_embedding_parameters(
    body: &mut Map<String, Value>,
    parameters: &BTreeMap<String, Value>,
) -> ProtocolResultValue<()> {
    for (name, value) in parameters {
        if name == "provider_model_id" || name == "outputDimensionality" {
            continue;
        }
        if !matches!(name.as_str(), "taskType" | "title" | "embedContentConfig") {
            return Err(ProtocolError::invalid_request(format!(
                "resolved Gemini embedding parameter `{name}` is not supported"
            )));
        }
        body.insert(name.clone(), value.clone());
    }
    Ok(())
}

/// `EmbeddingUsageMetadata.promptTokenDetails` entries of one modality.
fn embedding_modality_tokens(usage: &Value, modality: &str) -> Option<u64> {
    usage
        .get("promptTokenDetails")?
        .as_array()?
        .iter()
        .filter(|entry| entry.get("modality").and_then(Value::as_str) == Some(modality))
        .try_fold(0u64, |total, entry| {
            total.checked_add(entry.get("tokenCount")?.as_u64()?)
        })
}

fn decode_embedding_usage(value: &Value) -> ProtocolResultValue<Option<AiUsage>> {
    let Some(usage) = value.get("usageMetadata") else {
        return Ok(None);
    };
    let input = usage
        .get("promptTokenCount")
        .or_else(|| usage.get("inputTokenCount"))
        .and_then(Value::as_u64);
    let total = usage
        .get("totalTokenCount")
        .and_then(Value::as_u64)
        .or(input);
    Ok(Some(AiUsage {
        input_tokens: input,
        output_tokens: Some(0),
        total_tokens: total,
        cache_read_input_tokens: usage.get("cachedContentTokenCount").and_then(Value::as_u64),
        cache_write_input_tokens: None,
        cache_write_1h_input_tokens: None,
        reasoning_tokens: usage.get("thoughtsTokenCount").and_then(Value::as_u64),
        image_units: None,
        audio_seconds: None,
        video_seconds: None,
        reference_images: None,
        request_units: None,
        characters: None,
        video_input_tokens: embedding_modality_tokens(usage, "VIDEO"),
        video_output_tokens: None,
        compute_seconds: None,
        megapixels: None,
        audio_input_tokens: embedding_modality_tokens(usage, "AUDIO"),
        image_input_tokens: embedding_modality_tokens(usage, "IMAGE"),
        audio_output_tokens: None,
        image_output_tokens: None,
        reported_cost: None,
        cost: None,
    }))
}

fn normalize_interaction(value: &Value, api_type: ApiType) -> ProtocolResultValue<ProtocolOutput> {
    let object = value.as_object().ok_or_else(|| {
        ProtocolError::invalid_response("Gemini interaction response must be an object")
    })?;
    let status = object
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProtocolError::invalid_response("Gemini interaction response is missing status")
        })?;
    // A text turn cut short by `max_output_tokens` (`incomplete`) or by the
    // single-request output cap (`requires_continuation`) keeps what the model
    // produced and was billed for; the status is its finish reason.
    let truncated =
        api_type == ApiType::Llm && matches!(status, "incomplete" | "requires_continuation");
    if !truncated {
        if matches!(status, "failed" | "cancelled" | "canceled" | "incomplete") {
            return Err(interaction_failure(value));
        }
        if !matches!(status, "completed" | "requires_action") {
            return Err(ProtocolError::invalid_response(
                "Gemini immediate interaction has not reached a terminal status",
            ));
        }
    }
    // A finished transcription of a recording with no speech in it has no
    // outputs: that is an empty transcript, not a failure.
    let outputs = match interaction_outputs(value) {
        Err(_) if truncated || api_type == ApiType::AudioSpeechRecognition => Vec::new(),
        outputs => outputs?,
    };
    let usage = decode_usage(value.get("usage"))?;
    match api_type {
        ApiType::Llm => normalize_llm(value, &outputs, usage),
        ApiType::ImageTextToImage | ApiType::ImageImageToImage => {
            normalize_media(&outputs, usage, "image", "images")
        }
        ApiType::AudioTextToSpeech | ApiType::AudioMusic => {
            normalize_media(&outputs, usage, "audio", "audio")
        }
        ApiType::VideoGenerate | ApiType::VideoEdit | ApiType::VideoExtend => {
            normalize_video(&outputs, usage)
        }
        ApiType::AudioSpeechRecognition => Ok(ProtocolOutput {
            value: json!({"text":output_text(&outputs),"segments":[],"artifacts":{},"diagnostic":null}),
            usage,
            artifacts: Vec::new(),
        }),
        ApiType::VisionCaption => {
            let text = output_text(&outputs);
            let parsed = parse_json_text(&text);
            let captions = parsed
                .get("captions")
                .cloned()
                .unwrap_or_else(|| json!([{"text":text,"confidence":null}]));
            Ok(ProtocolOutput {
                value: json!({"captions":captions}),
                usage,
                artifacts: Vec::new(),
            })
        }
        ApiType::VisionOcr => normalize_structured(
            &outputs,
            usage,
            "text",
            json!({"text":output_text(&outputs),"pages":[],"artifacts":{}}),
        ),
        ApiType::VisionDetect => normalize_vision_detect(&outputs, usage),
        ApiType::VisionSegment => normalize_vision_segment(&outputs, usage),
        _ => Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "Gemini interaction response API type is unsupported",
        )),
    }
}

fn interaction_outputs(value: &Value) -> ProtocolResultValue<Vec<Value>> {
    if let Some(outputs) = value.get("outputs").and_then(Value::as_array) {
        return Ok(outputs.clone());
    }
    let mut outputs = Vec::new();
    if let Some(steps) = value.get("steps").and_then(Value::as_array) {
        for step in steps {
            if step.get("type").and_then(Value::as_str) == Some("model_output") {
                if let Some(content) = step.get("content").and_then(Value::as_array) {
                    outputs.extend(content.iter().cloned());
                }
            } else if matches!(
                step.get("type").and_then(Value::as_str),
                Some("function_call" | "thought")
            ) {
                outputs.push(step.clone());
            }
        }
    }
    if outputs.is_empty() {
        return Err(ProtocolError::invalid_response(
            "Gemini interaction response has no outputs",
        ));
    }
    Ok(outputs)
}

fn normalize_llm(
    interaction: &Value,
    outputs: &[Value],
    usage: Option<AiUsage>,
) -> ProtocolResultValue<ProtocolOutput> {
    let mut content = Vec::new();
    let replay_steps = interaction
        .get("steps")
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty());
    if let Some(steps) = replay_steps {
        for step in steps {
            match step.get("type").and_then(Value::as_str) {
                Some("model_output") => {
                    let parts = step
                        .get("content")
                        .and_then(Value::as_array)
                        .ok_or_else(|| {
                            ProtocolError::invalid_response(
                                "Gemini model_output content must be an array",
                            )
                        })?;
                    for part in parts {
                        normalize_llm_output(part, &mut content)?;
                    }
                    content.push(AiContent::ProviderState {
                        source: buckyos_api::ProviderStateCoordinate::unbound(),
                        provider: GEMINI_PROVIDER_NAMESPACE.to_string(),
                        value: normalize_provider_state_resources(step.clone())?,
                    });
                }
                Some("function_call" | "thought") => {
                    normalize_llm_output(step, &mut content)?;
                    content.push(AiContent::ProviderState {
                        source: buckyos_api::ProviderStateCoordinate::unbound(),
                        provider: GEMINI_PROVIDER_NAMESPACE.to_string(),
                        value: normalize_provider_state_resources(step.clone())?,
                    });
                }
                _ => content.push(AiContent::ProviderState {
                    source: buckyos_api::ProviderStateCoordinate::unbound(),
                    provider: GEMINI_PROVIDER_NAMESPACE.to_string(),
                    value: normalize_provider_state_resources(step.clone())?,
                }),
            }
        }
    } else {
        for output in outputs {
            normalize_llm_output(output, &mut content)?;
        }
    }
    if let Some(safety) = interaction
        .get("safety_ratings")
        .or_else(|| interaction.get("safety"))
    {
        content.push(AiContent::ProviderState {
            source: buckyos_api::ProviderStateCoordinate::unbound(),
            provider: GEMINI_PROVIDER_NAMESPACE.to_string(),
            value: json!({"safety":safety}),
        });
    }
    let message = AiMessage::new(AiRole::Assistant, content);
    message.validate().map_err(|error| {
        ProtocolError::invalid_response(format!("invalid Gemini output: {error}"))
    })?;
    let tool_calls = message.tool_calls();
    Ok(ProtocolOutput {
        value: json!({"message":message,"tool_calls":tool_calls,"finish_reason":interaction.get("status").cloned().unwrap_or(Value::Null)}),
        usage,
        artifacts: Vec::new(),
    })
}

fn normalize_provider_state_resources(mut value: Value) -> ProtocolResultValue<Value> {
    fn normalize(value: &mut Value) -> ProtocolResultValue<()> {
        match value {
            Value::Array(items) => {
                for item in items {
                    normalize(item)?;
                }
            }
            Value::Object(object) => {
                if matches!(
                    object.get("type").and_then(Value::as_str),
                    Some("image" | "document" | "audio" | "video")
                ) {
                    for field in ["data", "videoBytes", "bytesBase64Encoded"] {
                        if !object.get(field).is_some_and(Value::is_string) {
                            continue;
                        }
                        let resource = decode_resource_with_default(
                            &Value::Object(object.clone()),
                            "application/octet-stream",
                        )?;
                        object.insert(
                            field.to_string(),
                            serde_json::to_value(resource).map_err(|_| {
                                ProtocolError::invalid_response(
                                    "Gemini media resource could not be normalized",
                                )
                            })?,
                        );
                        break;
                    }
                }
                for item in object.values_mut() {
                    normalize(item)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    normalize(&mut value)?;
    Ok(value)
}

fn normalize_llm_output(output: &Value, content: &mut Vec<AiContent>) -> ProtocolResultValue<()> {
    match output.get("type").and_then(Value::as_str) {
        Some("text") => content.push(AiContent::Text {
            text: required_output_string(output, "text")?,
        }),
        Some("function_call") => {
            let arguments = output
                .get("arguments")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    ProtocolError::invalid_response(
                        "Gemini function_call arguments must be an object",
                    )
                })?;
            content.push(AiContent::ToolUse {
                call_id: required_output_string(output, "id")?,
                name: required_output_string(output, "name")?,
                args: arguments.clone().into_iter().collect(),
            });
        }
        Some("thought") => {
            let summary = output
                .get("summary")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("")
                })
                .filter(|summary| !summary.is_empty());
            let provider_metadata = output
                .get("signature")
                .and_then(Value::as_str)
                .map(|signature| json!({"signature": signature}));
            content.push(AiContent::Thinking {
                source: buckyos_api::ProviderStateCoordinate::unbound(),
                summary,
                text: None,
                provider_metadata,
            });
        }
        Some("image") => content.push(AiContent::Image {
            source: decode_resource(output)?,
        }),
        Some("document") => content.push(AiContent::Document {
            source: decode_resource(output)?,
            title: output
                .get("display_name")
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        _ => content.push(AiContent::ProviderState {
            source: buckyos_api::ProviderStateCoordinate::unbound(),
            provider: GEMINI_PROVIDER_NAMESPACE.to_string(),
            value: output.clone(),
        }),
    }
    Ok(())
}

fn normalize_media(
    outputs: &[Value],
    usage: Option<AiUsage>,
    kind: &str,
    field: &str,
) -> ProtocolResultValue<ProtocolOutput> {
    let mut resources = Vec::new();
    let mut artifacts = Vec::new();
    for (index, output) in outputs
        .iter()
        .filter(|output| output.get("type").and_then(Value::as_str) == Some(kind))
        .enumerate()
    {
        let resource = decode_resource(output)?;
        let mime = output
            .get("mime_type")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut metadata = provider_artifact_metadata(output);
        if kind == "audio" {
            let format = audio_format_metadata(output);
            if !format.is_empty() {
                metadata
                    .get_or_insert_with(|| Value::Object(Map::new()))
                    .as_object_mut()
                    .expect("artifact metadata is an object")
                    .extend(format);
            }
        }
        artifacts.push(AiArtifact {
            name: format!("{kind}-{index}"),
            resource: resource.clone(),
            mime,
            metadata,
        });
        resources.push(resource);
    }
    if resources.is_empty() {
        return Err(ProtocolError::invalid_response(format!(
            "Gemini response has no {kind} output"
        )));
    }
    let usage = if kind == "image" {
        let mut usage = usage.unwrap_or_default();
        usage.image_units = Some(resources.len() as u64);
        Some(usage)
    } else {
        usage
    };
    let value = if field == "images" {
        json!({"images":resources,"provider_states":[]})
    } else {
        Value::Object(Map::from_iter([(
            field.to_string(),
            json!(resources.into_iter().next()),
        )]))
    };
    Ok(ProtocolOutput {
        value,
        usage,
        artifacts,
    })
}

fn normalize_video(
    outputs: &[Value],
    usage: Option<AiUsage>,
) -> ProtocolResultValue<ProtocolOutput> {
    let mut output = normalize_media(outputs, usage, "video", "video")?;
    if output.artifacts.len() != 1 {
        return Err(ProtocolError::invalid_response(format!(
            "Gemini returned {} videos but one was requested",
            output.artifacts.len()
        )));
    }
    let artifact = &output.artifacts[0];
    let video = generated_video(
        artifact.resource.clone(),
        artifact.mime.clone(),
        Default::default(),
    );
    output.value = json!({ "videos": [video] });
    Ok(output)
}

fn normalize_structured(
    outputs: &[Value],
    usage: Option<AiUsage>,
    required_field: &str,
    fallback: Value,
) -> ProtocolResultValue<ProtocolOutput> {
    let parsed = parse_json_text(&output_text(outputs));
    let value = if parsed.get(required_field).is_some() {
        parsed
    } else {
        fallback
    };
    Ok(ProtocolOutput {
        value,
        usage,
        artifacts: Vec::new(),
    })
}

fn normalize_vision_detect(
    outputs: &[Value],
    usage: Option<AiUsage>,
) -> ProtocolResultValue<ProtocolOutput> {
    let boxes = gemini_vision_boxes(outputs)?;
    let detections = boxes
        .iter()
        .map(|item| {
            Ok(json!({
                "label": gemini_vision_label(item)?,
                "score": 1.0,
                "bbox": gemini_vision_bbox(item)?
            }))
        })
        .collect::<ProtocolResultValue<Vec<_>>>()?;
    Ok(ProtocolOutput {
        value: json!({"detections": detections}),
        usage,
        artifacts: Vec::new(),
    })
}

fn normalize_vision_segment(
    outputs: &[Value],
    usage: Option<AiUsage>,
) -> ProtocolResultValue<ProtocolOutput> {
    let boxes = gemini_vision_boxes(outputs)?;
    let masks = boxes
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mask = item.get("mask").and_then(Value::as_array).ok_or_else(|| {
                ProtocolError::invalid_response("Gemini segmentation item is missing mask")
            })?;
            let point_values = if mask.len() == 1 {
                let flattened = mask[0].as_array().filter(|values| {
                    values.len() >= 6
                        && values.len() % 2 == 0
                        && values.iter().all(Value::is_number)
                });
                flattened
                    .map(|values| values.chunks(2).map(|pair| json!(pair)).collect())
                    .unwrap_or_else(|| mask.clone())
            } else {
                mask.clone()
            };
            let points = point_values
                .iter()
                .map(|point| {
                    let point = point
                        .as_array()
                        .filter(|point| point.len() == 2)
                        .ok_or_else(|| {
                            ProtocolError::invalid_response(
                                "Gemini segmentation mask point must contain [x, y]",
                            )
                        })?;
                    Ok([
                        normalized_coordinate(&point[0])?,
                        normalized_coordinate(&point[1])?,
                    ])
                })
                .collect::<ProtocolResultValue<Vec<_>>>()?;
            if points.len() < 3 {
                return Err(ProtocolError::invalid_response(
                    "Gemini segmentation mask must contain at least three points",
                ));
            }
            Ok(json!({
                "id": format!("gemini-mask-{}", index + 1),
                "score": 1.0,
                "bbox": gemini_vision_bbox(item)?,
                "mask": {"format": "polygon", "points": points}
            }))
        })
        .collect::<ProtocolResultValue<Vec<_>>>()?;
    Ok(ProtocolOutput {
        value: json!({"masks": masks}),
        usage,
        artifacts: Vec::new(),
    })
}

fn gemini_vision_boxes(outputs: &[Value]) -> ProtocolResultValue<Vec<Value>> {
    let parsed = parse_json_text(&output_text(outputs));
    if let Some(boxes) = parsed.get("boxes").and_then(Value::as_array) {
        return Ok(boxes.clone());
    }
    if parsed.get("box_2d").is_some() {
        return Ok(vec![parsed]);
    }
    Err(ProtocolError::invalid_response(
        "Gemini vision response is missing boxes",
    ))
}

fn gemini_vision_label(item: &Value) -> ProtocolResultValue<&str> {
    item.get("label")
        .and_then(Value::as_str)
        .filter(|label| !label.is_empty())
        .ok_or_else(|| ProtocolError::invalid_response("Gemini vision item is missing label"))
}

fn gemini_vision_bbox(item: &Value) -> ProtocolResultValue<Value> {
    let coordinates = item
        .get("box_2d")
        .and_then(Value::as_array)
        .filter(|coordinates| coordinates.len() == 4)
        .ok_or_else(|| {
            ProtocolError::invalid_response(
                "Gemini vision box_2d must contain [ymin, xmin, ymax, xmax]",
            )
        })?;
    let ymin = normalized_coordinate(&coordinates[0])?;
    let xmin = normalized_coordinate(&coordinates[1])?;
    let ymax = normalized_coordinate(&coordinates[2])?;
    let xmax = normalized_coordinate(&coordinates[3])?;
    if xmax < xmin || ymax < ymin {
        return Err(ProtocolError::invalid_response(
            "Gemini vision box_2d bounds are reversed",
        ));
    }
    Ok(json!({
        "format": "xywh",
        "unit": "relative",
        "x": xmin,
        "y": ymin,
        "width": xmax - xmin,
        "height": ymax - ymin
    }))
}

fn normalized_coordinate(value: &Value) -> ProtocolResultValue<f64> {
    let coordinate = value.as_f64().ok_or_else(|| {
        ProtocolError::invalid_response("Gemini vision coordinate must be numeric")
    })?;
    if !(0.0..=1000.0).contains(&coordinate) {
        return Err(ProtocolError::invalid_response(
            "Gemini vision coordinate must be between 0 and 1000",
        ));
    }
    Ok(coordinate / 1000.0)
}

fn output_text(outputs: &[Value]) -> String {
    outputs
        .iter()
        .filter(|output| output.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|output| output.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("")
}

fn parse_json_text(text: &str) -> Value {
    if let Ok(value) = serde_json::from_str(text) {
        return value;
    }
    let trimmed = text.trim();
    if let Some(fenced) = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```JSON"))
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|value| value.strip_suffix("```"))
    {
        return serde_json::from_str(fenced.trim()).unwrap_or(Value::Null);
    }
    Value::Null
}

fn decode_resource(value: &Value) -> ProtocolResultValue<ResourceRef> {
    decode_resource_with_default(value, "application/octet-stream")
}

pub(super) fn decode_resource_with_default(
    value: &Value,
    default_mime: &str,
) -> ProtocolResultValue<ResourceRef> {
    let mime = value
        .get("mime_type")
        .or_else(|| value.get("mimeType"))
        .and_then(Value::as_str)
        .unwrap_or(default_mime);
    // Gemini names MP3 `audio/mp3` (`audio_response_format` asks for it so),
    // with parameters (`audio/mp3; rate=44100; channels=1`); everything after
    // the adapter knows it as `audio/mpeg`. Rate and channels stay in the
    // artifact's audio metadata.
    let essence = mime.split(';').next().unwrap_or_default().trim();
    let mime = if essence.eq_ignore_ascii_case("audio/mp3") {
        "audio/mpeg".to_string()
    } else {
        mime.to_string()
    };
    if let Some(data) = value
        .get("data")
        .or_else(|| value.get("videoBytes"))
        .or_else(|| value.get("bytesBase64Encoded"))
        .and_then(Value::as_str)
    {
        STANDARD.decode(data).map_err(|_| {
            ProtocolError::invalid_response("Gemini media output contains invalid base64")
        })?;
        return Ok(ResourceRef::base64(mime, data.to_string()));
    }
    value
        .get("uri")
        .and_then(Value::as_str)
        .map(|uri| ResourceRef::url(uri.to_string(), Some(mime)))
        .ok_or_else(|| {
            ProtocolError::invalid_response("Gemini media output is missing data or uri")
        })
}

fn required_output_string(value: &Value, field: &str) -> ProtocolResultValue<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            ProtocolError::invalid_response(format!("Gemini output is missing `{field}`"))
        })
}

fn modality_tokens(
    usage: &serde_json::Map<String, Value>,
    dimension: &str,
    modality: &str,
) -> Option<u64> {
    usage
        .get(dimension)?
        .as_array()?
        .iter()
        .filter(|entry| entry.get("modality").and_then(Value::as_str) == Some(modality))
        .try_fold(0u64, |total, entry| {
            total.checked_add(entry.get("tokens")?.as_u64()?)
        })
}

fn decode_usage(value: Option<&Value>) -> ProtocolResultValue<Option<AiUsage>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let object = value
        .as_object()
        .ok_or_else(|| ProtocolError::invalid_response("Gemini usage must be an object"))?;
    let input = object.get("total_input_tokens").and_then(Value::as_u64);
    let reasoning = object
        .get("total_thought_tokens")
        .or_else(|| object.get("thoughts_token_count"))
        .and_then(Value::as_u64);
    let output = object
        .get("total_output_tokens")
        .and_then(Value::as_u64)
        .map(|output| {
            output
                .checked_add(reasoning.unwrap_or(0))
                .ok_or_else(|| ProtocolError::invalid_response("Gemini output usage overflow"))
        })
        .transpose()?;
    let total = object
        .get("total_tokens")
        .and_then(Value::as_u64)
        .or_else(|| {
            input
                .zip(output)
                .and_then(|(input, output)| input.checked_add(output))
        });
    Ok(Some(AiUsage {
        input_tokens: input,
        output_tokens: output,
        total_tokens: total,
        cache_read_input_tokens: object.get("total_cached_tokens").and_then(Value::as_u64),
        audio_input_tokens: modality_tokens(object, "input_tokens_by_modality", "audio"),
        image_input_tokens: modality_tokens(object, "input_tokens_by_modality", "image"),
        audio_output_tokens: modality_tokens(object, "output_tokens_by_modality", "audio"),
        image_output_tokens: modality_tokens(object, "output_tokens_by_modality", "image"),
        video_input_tokens: modality_tokens(object, "input_tokens_by_modality", "video"),
        video_output_tokens: modality_tokens(object, "output_tokens_by_modality", "video"),
        reasoning_tokens: reasoning,
        request_units: None,
        ..AiUsage::default()
    }))
}

fn provider_artifact_metadata(output: &Value) -> Option<Value> {
    let artifact_ref = provider_artifact_ref(output)?;
    let mut metadata = Map::from_iter([(
        "aicc_provider_artifact_id".to_string(),
        json!(artifact_ref.id),
    )]);
    if let Some(expires_at_ms) = artifact_ref.expires_at_ms {
        metadata.insert(
            "aicc_provider_artifact_expires_at_ms".to_string(),
            json!(expires_at_ms),
        );
    }
    Some(Value::Object(metadata))
}

/// The sampling format an audio content block states (`sample_rate`,
/// `channels`), kept so a stored raw-audio result can be sent back as input.
fn audio_format_metadata(output: &Value) -> Map<String, Value> {
    [
        crate::resource::AUDIO_SAMPLE_RATE_ATTRIBUTE,
        crate::resource::AUDIO_CHANNELS_ATTRIBUTE,
    ]
    .into_iter()
    .filter_map(|field| {
        output
            .get(field)
            .and_then(Value::as_u64)
            .filter(|value| *value > 0 && u32::try_from(*value).is_ok())
            .map(|value| (field.to_string(), json!(value)))
    })
    .collect()
}

fn provider_artifact_ref(output: &Value) -> Option<ProviderArtifactRef> {
    let artifact_id = output
        .get("id")
        .or_else(|| output.get("file_id"))
        .or_else(|| output.get("fileId"))
        .or_else(|| output.get("name"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())?;
    Some(ProviderArtifactRef::new(
        artifact_id,
        provider_artifact_expires_at_ms(output),
    ))
}

fn provider_artifact_expires_at_ms(output: &Value) -> Option<i64> {
    output
        .get("expires_at_ms")
        .or_else(|| output.get("expiresAtMs"))
        .and_then(Value::as_i64)
        .or_else(|| {
            output
                .get("expires_at")
                .or_else(|| output.get("expiresAt"))
                .and_then(Value::as_i64)
                .and_then(|value| {
                    if value >= 10_000_000_000 {
                        Some(value)
                    } else {
                        value.checked_mul(1_000)
                    }
                })
        })
        .filter(|value| *value >= 0)
}

fn interaction_failure(value: &Value) -> ProtocolError {
    let message = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.get("status").and_then(Value::as_str))
        .unwrap_or("Gemini interaction failed");
    ProtocolError::new(ProtocolErrorKind::Transport, message)
}

fn decode_buffered_interaction_stream(
    response: HttpResponse,
    api_type: ApiType,
) -> ProtocolResultValue<ProtocolExecution> {
    let mut framer = super::SseFramer::new(SseConfig::default())?;
    let mut frames = framer.push(&response.body)?;
    frames.extend(framer.finish(super::SseStreamEnd::EndOfStream)?);
    let mut events = Vec::new();
    let mut saw_final = false;
    for frame in frames {
        for event in decode_interaction_frame(frame, api_type)? {
            saw_final |= matches!(event, ProtocolEvent::Final(_));
            events.push(Ok(event));
        }
    }
    if !saw_final {
        return Err(ProtocolError::invalid_response(
            "Gemini stream ended before interaction.completed",
        ));
    }
    Ok(ProtocolExecution::Stream(ProtocolStream {
        events: Box::pin(stream::iter(events)),
    }))
}

async fn interaction_protocol_stream(
    response: StreamingHttpResponse,
    api_type: ApiType,
) -> ProtocolResultValue<ProtocolStream> {
    let request_id = response.request_id.clone();
    let frames =
        sse_frame_stream(response, SseConfig::default(), DEFAULT_MAX_RESPONSE_BYTES).await?;
    let events = frames
        .scan(false, move |final_seen, frame| {
            let request_id = request_id.clone();
            let is_end = matches!(frame, Ok(SseFrame::StreamEnd(_)));
            let result = frame.and_then(|frame| decode_interaction_frame(frame, api_type));
            let items = match result {
                Ok(decoded) => {
                    if decoded
                        .iter()
                        .any(|event| matches!(event, ProtocolEvent::Final(_)))
                    {
                        *final_seen = true;
                    }
                    if is_end && !*final_seen {
                        vec![Err(ProtocolError::invalid_response(
                            "Gemini stream ended before interaction.completed",
                        )
                        .with_request_id(Some(request_id)))]
                    } else {
                        decoded.into_iter().map(Ok).collect()
                    }
                }
                Err(error) => vec![Err(error.with_request_id(Some(request_id)))],
            };
            futures_util::future::ready(Some(items))
        })
        .flat_map(stream::iter);
    Ok(ProtocolStream {
        events: Box::pin(events),
    })
}

fn decode_interaction_frame(
    frame: SseFrame,
    api_type: ApiType,
) -> ProtocolResultValue<Vec<ProtocolEvent>> {
    let event = match frame {
        SseFrame::Event(event) => event,
        SseFrame::Terminated { marker } if marker == "[DONE]" => return Ok(Vec::new()),
        SseFrame::Terminated { .. } => {
            return Err(ProtocolError::invalid_response(
                "Gemini stream used an unknown termination marker",
            ));
        }
        SseFrame::StreamEnd(_) => return Ok(Vec::new()),
    };
    let value: Value = serde_json::from_str(&event.data).map_err(|error| {
        ProtocolError::invalid_response(format!("Gemini SSE data is not valid JSON: {error}"))
    })?;
    let event_type = value
        .get("event_type")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_response("Gemini SSE event is missing event_type"))?;
    if event
        .event
        .as_deref()
        .is_some_and(|name| name != event_type)
    {
        return Err(ProtocolError::invalid_response(
            "Gemini SSE event name does not match event_type",
        ));
    }
    match event_type {
        "step.delta" | "content.delta" => Ok(vec![ProtocolEvent::Delta(
            value.get("delta").cloned().ok_or_else(|| {
                ProtocolError::invalid_response("Gemini delta event is missing delta")
            })?,
        )]),
        "interaction.status_update" | "step.start" | "step.stop" | "interaction.created" => {
            Ok(vec![ProtocolEvent::Progress(value)])
        }
        "interaction.completed" => {
            let interaction = value.get("interaction").ok_or_else(|| {
                ProtocolError::invalid_response("Gemini completed event is missing interaction")
            })?;
            Ok(vec![ProtocolEvent::Final(normalize_interaction(
                interaction,
                api_type,
            )?)])
        }
        "interaction.failed" | "error" => Err(interaction_failure(&value)),
        _ => Ok(vec![ProtocolEvent::Delta(
            json!({"provider_state":{"provider":GEMINI_PROVIDER_NAMESPACE,"value":value}}),
        )]),
    }
}

#[derive(Clone)]
pub(super) struct GeminiVideoCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl GeminiVideoCodec {
    pub(super) fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl NativeTaskCodec for GeminiVideoCodec {
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        // The long-running predict API takes media as `{"uri":…,"mimeType":…}`,
        // which `video_resource` fills with the URL when materialization
        // supplied one.
        crate::resource::ResourceInputForm::UrlOrBytes
    }

    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }
    fn api_type(&self) -> ApiType {
        self.api_type
    }
    fn operations(&self) -> BTreeSet<NativeTaskOperation> {
        BTreeSet::from([
            NativeTaskOperation::Submit,
            NativeTaskOperation::Status,
            NativeTaskOperation::Result,
        ])
    }

    fn output_video_seconds(&self, request: &HttpRequest) -> Option<u64> {
        let HttpBody::Json(body) = &request.body else {
            return None;
        };
        match body.pointer("/parameters/durationSeconds") {
            Some(value) => value
                .as_f64()
                .and_then(|duration| super::adapter::integer_seconds(duration).ok()),
            None => Some(if self.api_type == ApiType::VideoExtend {
                7
            } else {
                8
            }),
        }
    }

    fn encode_native(&self, input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest> {
        match input.operation {
            NativeTaskOperation::Submit => encode_video_submit(input, self.api_type),
            NativeTaskOperation::Status | NativeTaskOperation::Result => {
                encode_operation_get(input)
            }
            NativeTaskOperation::Cancel => Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "Gemini video cancellation is not declared",
            )),
        }
    }

    async fn decode_native(
        &self,
        operation: NativeTaskOperation,
        response: HttpResponse,
    ) -> ProtocolResultValue<NativeTaskOutput> {
        ensure_success(&response)?;
        match operation {
            NativeTaskOperation::Submit => decode_video_submit(response),
            NativeTaskOperation::Status => decode_video_status(response),
            NativeTaskOperation::Result => decode_video_result(response),
            NativeTaskOperation::Cancel => Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "Gemini video cancellation is not declared",
            )),
        }
    }
}

fn encode_video_submit(
    input: &NativeTaskInput<'_>,
    api_type: ApiType,
) -> ProtocolResultValue<HttpRequest> {
    let codec_input = input.codec_input.ok_or_else(|| {
        ProtocolError::invalid_request("Gemini video submit requires canonical input")
    })?;
    let model = provider_model_id(&codec_input.resolved_parameters)?;
    let (instance, mut parameters) = match (&codec_input.canonical_request, api_type) {
        (AiccCall::VideoGenerate(_), ApiType::VideoGenerate) => {
            veo_generate_instance(codec_input, input.context)?
        }
        (AiccCall::VideoExtend(request), ApiType::VideoExtend) => {
            video_extend_instance(request, input.context)?
        }
        _ => {
            return Err(ProtocolError::invalid_request(
                "Gemini video codec received the wrong canonical request",
            ));
        }
    };
    apply_video_parameters(
        &mut parameters,
        input.resolved_parameters,
        api_type == ApiType::VideoGenerate,
    )?;
    json_request(
        input.context,
        Method::POST,
        &format!("models/{model}:predictLongRunning"),
        json!({"instances":[instance],"parameters":parameters}),
    )
}

fn veo_generate_instance(
    input: &super::CodecInput,
    context: &CodecContext,
) -> ProtocolResultValue<(Value, Map<String, Value>)> {
    let (request, plan) = video_generate_input(input)?;
    if plan.fps.is_some_and(|fps| fps != 24.0)
        || plan.size.is_some()
        || plan.generate_audio.is_some()
    {
        return Err(video_unsupported(
            "Veo renders 24 fps with audio and takes no exact size",
        ));
    }
    let mut instance = Map::new();
    if let Some(prompt) = plan
        .submitted_prompt
        .as_ref()
        .filter(|prompt| !prompt.trim().is_empty())
    {
        instance.insert("prompt".to_string(), json!(prompt));
    }
    let mut references = Vec::new();
    for planned in &plan.inputs {
        let resource = video_resource(planned_resource(request, planned)?, context)?;
        match (planned.kind, planned.position) {
            (VideoConditionKind::Keyframe, Some(KeyframePosition::Start)) => {
                instance.insert("image".to_string(), resource);
            }
            (VideoConditionKind::Keyframe, _) => {
                instance.insert("lastFrame".to_string(), resource);
            }
            (VideoConditionKind::ReferenceImage, _) => {
                references.push(json!({"image": resource, "referenceType": "asset"}));
            }
            _ => {
                return Err(video_unsupported(
                    "Veo takes keyframes and reference images, not reference video or audio",
                ));
            }
        }
    }
    if !references.is_empty() {
        instance.insert("referenceImages".to_string(), Value::Array(references));
    }
    let mut parameters = Map::new();
    if let Some(seconds) = whole_seconds(&plan)? {
        parameters.insert("durationSeconds".to_string(), json!(seconds));
    }
    if let Some(ratio) = &plan.aspect_ratio {
        parameters.insert("aspectRatio".to_string(), json!(ratio));
    }
    if let Some(resolution) = &plan.resolution {
        parameters.insert("resolution".to_string(), json!(resolution));
    }
    if let Some(negative) = &plan.negative_prompt {
        parameters.insert("negativePrompt".to_string(), json!(negative));
    }
    if let Some(seed) = plan.seed {
        parameters.insert("seed".to_string(), json!(seed));
    }
    // Image-conditioned Veo generation only accepts adult person generation.
    if plan.scenario != VideoScenario::Text {
        parameters.insert("personGeneration".to_string(), json!("allow_adult"));
    }
    Ok((Value::Object(instance), parameters))
}

fn video_extend_instance(
    request: &VideoExtendRequest,
    context: &CodecContext,
) -> ProtocolResultValue<(Value, Map<String, Value>)> {
    let mut instance = Map::from_iter([
        ("prompt".to_string(), json!(request.prompt)),
        (
            "video".to_string(),
            video_resource(&request.video, context)?,
        ),
    ]);
    if let Some(value) = &request.continuation_handle {
        instance.insert("continuationHandle".to_string(), json!(value));
    }
    let mut parameters = Map::new();
    if let Some(value) = request.duration_seconds {
        parameters.insert("durationSeconds".to_string(), json!(value));
    }
    if let Some(value) = &request.resolution {
        parameters.insert("resolution".to_string(), json!(value));
    }
    Ok((Value::Object(instance), parameters))
}

fn video_resource(resource: &ResourceRef, context: &CodecContext) -> ProtocolResultValue<Value> {
    if matches!(resource, ResourceRef::NamedObject { .. }) {
        let materialized = context.materialized_resource(resource)?;
        if let Some(artifact_id) = materialized.provider_artifact_id.as_deref() {
            return Ok(provider_video_artifact_resource(artifact_id));
        }
    }
    // Materialization may have handed this resource over as a URL because the
    // protocol takes one (`ResourceInputForm`). The object's own MIME is used
    // as the label, since the request carries no payload to sniff.
    if let Some(url) = context.materialized_url(resource) {
        let mime = context.materialized_resource(resource)?.mime.clone();
        return Ok(json!({"uri":url,"mimeType":mime}));
    }
    match resource {
        ResourceRef::Url { url, mime_hint } => Ok(json!({"uri":url,"mimeType":mime_hint})),
        ResourceRef::Base64 { mime, data_base64 } => {
            STANDARD.decode(data_base64).map_err(|_| {
                ProtocolError::invalid_request("video resource contains invalid base64")
            })?;
            Ok(json!({"bytesBase64Encoded":data_base64,"mimeType":mime}))
        }
        ResourceRef::NamedObject { .. } => {
            let resource = context.materialized_resource(resource)?;
            Ok(
                json!({"bytesBase64Encoded":STANDARD.encode(&resource.bytes),"mimeType":resource.mime}),
            )
        }
    }
}

fn provider_video_artifact_resource(artifact_id: &str) -> Value {
    if artifact_id.starts_with("http://")
        || artifact_id.starts_with("https://")
        || artifact_id.starts_with("gs://")
    {
        json!({"uri": artifact_id})
    } else {
        json!({"id": artifact_id})
    }
}

fn apply_video_parameters(
    parameters: &mut Map<String, Value>,
    resolved: &BTreeMap<String, Value>,
    planned: bool,
) -> ProtocolResultValue<()> {
    for (name, value) in resolved {
        if matches!(
            name.as_str(),
            "provider_model_id" | crate::video::VIDEO_PLAN_PARAMETER
        ) {
            continue;
        }
        // A planned generation fixes every output option; provider rules may
        // only add person-generation policy.
        let allowed = if planned {
            name == "personGeneration"
        } else {
            matches!(
                name.as_str(),
                "aspectRatio"
                    | "durationSeconds"
                    | "generateAudio"
                    | "negativePrompt"
                    | "personGeneration"
                    | "resolution"
                    | "seed"
            )
        };
        if !allowed {
            return Err(ProtocolError::invalid_request(format!(
                "resolved Gemini video parameter `{name}` is not supported"
            )));
        }
        parameters.insert(name.clone(), value.clone());
    }
    Ok(())
}

fn encode_operation_get(input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest> {
    let name = input.remote_task_id.ok_or_else(|| {
        ProtocolError::invalid_request("Gemini operation lifecycle requires an operation name")
    })?;
    let normalized = validate_operation_name(name)?;
    json_request(input.context, Method::GET, &normalized, Value::Null)
}

fn validate_operation_name(value: &str) -> ProtocolResultValue<String> {
    let value = value.trim_start_matches('/');
    let has_valid_scope = value.starts_with("operations/")
        || (value.starts_with("models/") && value.contains("/operations/"))
        || (value.starts_with("publishers/google/models/") && value.contains("/operations/"));
    if !has_valid_scope
        || value.len() > 512
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'_' | b'-' | b'.'))
    {
        return Err(ProtocolError::invalid_request(
            "Gemini operation name is invalid",
        ));
    }
    Ok(value.to_string())
}

fn decode_video_submit(response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
    let retry_after = response.retry_after;
    let value: Value = response.json(DEFAULT_MAX_RESPONSE_BYTES)?;
    let name = required_output_string(&value, "name")?;
    let mut handle = NativeTaskHandle::new(name)?;
    handle.state = if value.get("done").and_then(Value::as_bool) == Some(true) {
        NativeTaskState::Succeeded
    } else {
        NativeTaskState::Submitted
    };
    handle.poll_after = retry_after.or(Some(Duration::from_secs(2)));
    handle.result_artifacts.insert(
        "video".to_string(),
        ProviderArtifactRef::new(
            handle.remote_task_id.clone(),
            provider_artifact_expires_at_ms(&value),
        ),
    );
    Ok(NativeTaskOutput::Submitted(handle))
}

fn decode_video_status(response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
    let retry_after = response.retry_after;
    let value: Value = response.json(DEFAULT_MAX_RESPONSE_BYTES)?;
    let state = if value.get("done").and_then(Value::as_bool) != Some(true) {
        NativeTaskState::Running
    } else if value.get("error").is_some() {
        NativeTaskState::Failed
    } else {
        NativeTaskState::Succeeded
    };
    Ok(NativeTaskOutput::Status {
        result_usage: None,
        state,
        retry_after,
        result_ref: None,
        result_artifacts: video_operation_artifact_refs(&value),
    })
}

fn decode_video_result(response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
    let value: Value = response.json(DEFAULT_MAX_RESPONSE_BYTES)?;
    if value.get("done").and_then(Value::as_bool) != Some(true) {
        return Err(ProtocolError::invalid_response(
            "Gemini operation result is not ready",
        ));
    }
    if value.get("error").is_some() {
        return Err(interaction_failure(&value));
    }
    let media =
        find_media_value(value.get("response").unwrap_or(&value), "video").ok_or_else(|| {
            ProtocolError::invalid_response("Gemini video operation has no video result")
        })?;
    let resource = decode_resource_with_default(media, "video/mp4")?;
    let mime = media
        .get("mime_type")
        .or_else(|| media.get("mimeType"))
        .and_then(Value::as_str)
        .unwrap_or("video/mp4")
        .to_string();
    let mut output = video_output(
        vec![generated_video(resource, Some(mime), Default::default())],
        decode_usage(value.pointer("/response/usage"))?
            .unwrap_or_else(|| AiUsage::request_units(1)),
    )?;
    output.artifacts[0].metadata = provider_artifact_metadata(media);
    Ok(NativeTaskOutput::Result(output))
}

fn video_operation_artifact_refs(value: &Value) -> BTreeMap<String, ProviderArtifactRef> {
    let Some(name) = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    else {
        return BTreeMap::new();
    };
    BTreeMap::from([(
        "video".to_string(),
        ProviderArtifactRef::new(name, provider_artifact_expires_at_ms(value)),
    )])
}

fn find_media_value<'a>(value: &'a Value, kind: &str) -> Option<&'a Value> {
    if value.get("type").and_then(Value::as_str) == Some(kind) {
        return Some(value);
    }
    if kind == "video"
        && value.is_object()
        && (value.get("uri").and_then(Value::as_str).is_some()
            || value.get("url").and_then(Value::as_str).is_some()
            || value
                .get("bytesBase64Encoded")
                .and_then(Value::as_str)
                .is_some())
    {
        return Some(value);
    }
    match value {
        Value::Array(values) => values
            .iter()
            .find_map(|value| find_media_value(value, kind)),
        Value::Object(values) => values
            .values()
            .find_map(|value| find_media_value(value, kind)),
        _ => None,
    }
}

pub(super) fn provider_model_id(
    parameters: &BTreeMap<String, Value>,
) -> ProtocolResultValue<String> {
    parameters
        .get("provider_model_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| ProtocolError::invalid_request("missing resolved `provider_model_id`"))
}

pub(super) fn api_endpoint(base_url: &str, path: &str) -> ProtocolResultValue<String> {
    let mut url = Url::parse(base_url)
        .map_err(|_| ProtocolError::invalid_configuration("Gemini base URL is invalid"))?;
    let base_path = url.path().trim_end_matches('/');
    let prefix = if base_path.is_empty() {
        "/v1beta"
    } else {
        base_path
    };
    url.set_path(&format!("{prefix}/{}", path.trim_start_matches('/')));
    Ok(url.to_string())
}

fn json_request(
    context: &CodecContext,
    method: Method,
    path: &str,
    body: Value,
) -> ProtocolResultValue<HttpRequest> {
    context.validate()?;
    let mut request = HttpRequest::new(method.clone(), api_endpoint(&context.base_url, path)?);
    if method != Method::GET && method != Method::DELETE {
        request.body = HttpBody::Json(body);
    }
    finish_request(&mut request, context)
}

pub(super) fn finish_request(
    request: &mut HttpRequest,
    context: &CodecContext,
) -> ProtocolResultValue<HttpRequest> {
    context.finalize_request(
        request,
        CredentialKind::NamedHeader,
        "Gemini operation requires a resolved x-goog-api-key credential",
        "Gemini operation requires a named-header credential",
    )
}

pub(super) fn ensure_success(response: &HttpResponse) -> ProtocolResultValue<()> {
    if response.status.is_success() {
        return Ok(());
    }
    Err(gemini_http_error(
        response.status,
        &response.body,
        &response.request_id,
        response.retry_after,
    ))
}

fn ensure_stream_success(response: &StreamingHttpResponse) -> ProtocolResultValue<()> {
    if response.status.is_success() {
        return Ok(());
    }
    Err(ProtocolError::new(
        super::protocol_error_kind_from_http_status(response.status),
        format!("Gemini HTTP {}", response.status.as_u16()),
    )
    .with_provider_code(Some(response.status.as_u16().to_string()))
    .with_request_id(Some(response.request_id.clone()))
    .with_retry_after(response.retry_after))
}

/// Both Gemini error envelopes: the Google RPC one of `generateContent`,
/// `embedContent` and `predictLongRunning` (`code` is the HTTP status,
/// `status` the gRPC name) and the Interactions one (`code` is a snake_case
/// name, no `status`).
pub(super) fn gemini_http_error(
    status: StatusCode,
    body: &[u8],
    request_id: &str,
    retry_after: Option<Duration>,
) -> ProtocolError {
    let value: Option<Value> = serde_json::from_slice(body).ok();
    let code = value
        .as_ref()
        .and_then(|value| {
            value
                .pointer("/error/status")
                .or_else(|| value.pointer("/error/code"))
        })
        .and_then(Value::as_str)
        .unwrap_or("http_error");
    let message = value
        .as_ref()
        .and_then(|value| value.pointer("/error/message"))
        .and_then(Value::as_str)
        .unwrap_or("Gemini request failed");
    ProtocolError::new(
        super::protocol_error_kind_from_http_status(status),
        format!("Gemini {code}: {message}"),
    )
    .with_provider_code(Some(status.as_u16().to_string()))
    .with_http_status(status.as_u16())
    .with_request_id(Some(request_id.to_string()))
    .with_retry_after(retry_after)
}

pub(super) fn is_sse(value: Option<&HeaderValue>) -> bool {
    value
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/event-stream"))
}

#[cfg(test)]
#[path = "gemini_tests.rs"]
mod tests;
