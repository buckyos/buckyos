use super::video::{
    planned_resource, require_video_parameters, unsupported as video_unsupported,
    video_generate_input, whole_seconds as video_whole_seconds,
};
use super::{
    foreign_provider_state_text, sse_frame_stream, AdapterDescriptor, AdapterStatus, CodecCall,
    CodecContext, CodecRegistration, CredentialKind, ExecutionMode, HttpBody, HttpRequest,
    HttpResponse, MaterializedResource, MultipartBody, MultipartPart, NativeTaskCodec,
    NativeTaskHandle, NativeTaskInput, NativeTaskOperation, NativeTaskOutput, NativeTaskState,
    OperationBinding, OperationCodec, OperationDescriptor, ProtocolError, ProtocolErrorKind,
    ProtocolEvent, ProtocolExecution, ProtocolOutput, ProtocolResultValue, ProtocolStream,
    ProviderArtifactRef, SseConfig, SseFrame, SseFramer, SseStreamEnd, StreamingHttpResponse,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use buckyos_api::{
    AiArtifact, AiContent, AiMessage, AiRole, AiToolResultContent, AiUsage, AiccCall,
    AiccExecutionMode, ApiType, AudioSpeechRecognitionRequest, AudioTextToSpeechRequest,
    ComputerAction, ComputerUseRequest, EmbeddingTextItem, ImageInpaintRequest,
    ImageToImageRequest, KeyframePosition, LlmChatInvokeRequest, LlmResponseFormatType,
    ResourceRef as PublicResourceRef, TextToImageInvokeRequest, VideoConditionKind,
    VisionCaptionRequest, VisionOcrRequest,
};
use futures_util::{stream, StreamExt};
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) const OPENAI_RESPONSES_ADAPTER_ID: &str = "openai-responses";
pub(crate) const OPENAI_RESPONSES_OPERATION_ID: &str = "responses.create";
pub(crate) const OPENAI_RESPONSES_BACKGROUND_OPERATION_ID: &str = "responses.background";
pub(crate) const OPENAI_EMBEDDINGS_OPERATION_ID: &str = "embeddings.create";
pub(crate) const OPENAI_IMAGES_GENERATE_OPERATION_ID: &str = "images.generate";
pub(crate) const OPENAI_IMAGES_EDIT_OPERATION_ID: &str = "images.edit";
pub(crate) const OPENAI_AUDIO_SPEECH_OPERATION_ID: &str = "audio.speech";
pub(crate) const OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID: &str = "audio.transcriptions";
pub(crate) const OPENAI_VIDEOS_OPERATION_ID: &str = "videos.create";

const OPENAI_PROVIDER_NAMESPACE: &str = "openai";
/// OpenAI takes 50 MB of files and up to 512 MB of images in one request
/// (https://developers.openai.com/api/docs/guides/file-inputs,
/// https://developers.openai.com/api/docs/guides/images-vision); AICC sends
/// up to 100 MiB, which holds a 50 MB file inlined as base64.
const DEFAULT_MAX_REQUEST_BYTES: usize = 100 * 1024 * 1024;
const DEFAULT_MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

pub(crate) const OPENAI_EMBEDDINGS_ADAPTER_ID: &str = "openai-embeddings";
pub(crate) const OPENAI_IMAGES_ADAPTER_ID: &str = "openai-images";
pub(crate) const OPENAI_AUDIO_ADAPTER_ID: &str = "openai-audio";
pub(crate) const OPENAI_VIDEOS_ADAPTER_ID: &str = "openai-videos";

/// OpenAI Responses: `responses.create` and, selected only explicitly, the
/// background form of the same endpoint.
pub(crate) fn openai_responses_adapter() -> (AdapterDescriptor, CodecRegistration) {
    let (mut descriptor, mut registration) = openai_platform_client(
        OPENAI_RESPONSES_ADAPTER_ID,
        Some("responses"),
        &[OPENAI_RESPONSES_OPERATION_ID],
    );
    let (background, background_codecs) = background_responses_registration();
    descriptor
        .operations
        .insert(background.operation_id.clone(), background);
    registration.native_task_codecs.extend(background_codecs);
    (descriptor, registration)
}

pub(crate) fn openai_embeddings_adapter() -> (AdapterDescriptor, CodecRegistration) {
    openai_platform_client(
        OPENAI_EMBEDDINGS_ADAPTER_ID,
        Some("embeddings"),
        &[OPENAI_EMBEDDINGS_OPERATION_ID],
    )
}

pub(crate) fn openai_images_adapter() -> (AdapterDescriptor, CodecRegistration) {
    openai_platform_client(
        OPENAI_IMAGES_ADAPTER_ID,
        Some("images/generations"),
        &[OPENAI_IMAGES_GENERATE_OPERATION_ID, OPENAI_IMAGES_EDIT_OPERATION_ID],
    )
}

pub(crate) fn openai_audio_adapter() -> (AdapterDescriptor, CodecRegistration) {
    openai_platform_client(
        OPENAI_AUDIO_ADAPTER_ID,
        Some("audio/speech"),
        &[
            OPENAI_AUDIO_SPEECH_OPERATION_ID,
            OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
        ],
    )
}

pub(crate) fn openai_videos_adapter() -> (AdapterDescriptor, CodecRegistration) {
    openai_platform_client(
        OPENAI_VIDEOS_ADAPTER_ID,
        Some("videos"),
        &[OPENAI_VIDEOS_OPERATION_ID],
    )
}

/// One client of the OpenAI platform: the named operations and their codecs.
pub(super) fn openai_platform_client(
    protocol_adapter_id: &str,
    probe_path: Option<&str>,
    operation_ids: &[&str],
) -> (AdapterDescriptor, CodecRegistration) {
    let (operations, registration) = openai_platform_registration();
    let keep = |operation_id: &str| operation_ids.contains(&operation_id);
    (
        AdapterDescriptor {
            protocol_family_id: "openai".to_string(),
            protocol_adapter_id: protocol_adapter_id.to_string(),
            interface_generation: "v1".to_string(),
            base_adapter_id: None,
            status: AdapterStatus::Stable,
            custom_provider_selectable: true,
            default_base_url: super::DEFAULT_CLIENT_BASE_URL.to_owned(),
            probe: probe_path.map(|path| super::AdapterProbe::new(super::DEFAULT_CLIENT_BASE_URL, path)),
            credential: super::AdapterCredentialContract::bearer(),
            operations: operations
                .into_iter()
                .filter(|(operation_id, _)| keep(operation_id))
                .collect(),
        },
        CodecRegistration {
            operation_codecs: registration
                .operation_codecs
                .into_iter()
                .filter(|codec| keep(&codec.descriptor().operation_id))
                .collect(),
            native_task_codecs: registration
                .native_task_codecs
                .into_iter()
                .filter(|codec| keep(&codec.descriptor().operation_id))
                .collect(),
        },
    )
}

/// Every OpenAI platform operation with its codecs, before they are grouped
/// into clients.
pub(super) fn openai_platform_registration() -> (BTreeMap<String, OperationDescriptor>, CodecRegistration) {
    let responses = operation(
        OPENAI_RESPONSES_OPERATION_ID,
        vec![
            binding(
                ApiType::Llm,
                [ExecutionMode::Immediate, ExecutionMode::Stream],
                [
                    buckyos_api::features::TOOL_CALL,
                    buckyos_api::features::JSON_SCHEMA,
                    buckyos_api::features::WEB_SEARCH,
                    "reasoning",
                    buckyos_api::features::VISION,
                    buckyos_api::features::DOCUMENT,
                ],
            ),
            binding(
                ApiType::VisionOcr,
                [ExecutionMode::Immediate],
                [buckyos_api::features::VISION],
            ),
            binding(
                ApiType::VisionCaption,
                [ExecutionMode::Immediate],
                [buckyos_api::features::VISION],
            ),
            binding(
                ApiType::ImageTextToImage,
                [ExecutionMode::Immediate, ExecutionMode::Stream],
                ["image_generation"],
            ),
            binding(
                ApiType::ImageImageToImage,
                [ExecutionMode::Immediate, ExecutionMode::Stream],
                ["image_generation"],
            ),
            binding(
                ApiType::AgentComputerUse,
                [ExecutionMode::Immediate],
                std::iter::empty::<&str>(),
            ),
        ],
        false,
    );
    let embeddings = operation(
        OPENAI_EMBEDDINGS_OPERATION_ID,
        vec![binding(
            ApiType::EmbeddingText,
            [ExecutionMode::Immediate],
            std::iter::empty::<&str>(),
        )],
        false,
    );
    let mut images_generate = operation(
        OPENAI_IMAGES_GENERATE_OPERATION_ID,
        vec![binding(
            ApiType::ImageTextToImage,
            [ExecutionMode::Immediate],
            std::iter::empty::<&str>(),
        )],
        false,
    );
    let mut images_edit = operation(
        OPENAI_IMAGES_EDIT_OPERATION_ID,
        vec![
            binding(
                ApiType::ImageImageToImage,
                [ExecutionMode::Immediate],
                std::iter::empty::<&str>(),
            ),
            binding(
                ApiType::ImageInpaint,
                [ExecutionMode::Immediate],
                std::iter::empty::<&str>(),
            ),
        ],
        false,
    );
    // The Images API wins over image generation through Responses.
    for operation in [&mut images_generate, &mut images_edit] {
        for binding in &mut operation.bindings {
            binding.default_priority = 100;
        }
    }
    let audio_speech = operation(
        OPENAI_AUDIO_SPEECH_OPERATION_ID,
        vec![binding(
            ApiType::AudioTextToSpeech,
            [ExecutionMode::Immediate],
            std::iter::empty::<&str>(),
        )],
        false,
    );
    let audio_transcriptions = operation(
        OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
        vec![binding(
            ApiType::AudioSpeechRecognition,
            [ExecutionMode::Immediate],
            std::iter::empty::<&str>(),
        )],
        false,
    );
    let videos = operation(
        OPENAI_VIDEOS_OPERATION_ID,
        vec![
            binding(
                ApiType::VideoGenerate,
                [ExecutionMode::NativeTask],
                std::iter::empty::<&str>(),
            ),
            binding(
                ApiType::VideoEdit,
                [ExecutionMode::NativeTask],
                std::iter::empty::<&str>(),
            ),
            binding(
                ApiType::VideoExtend,
                [ExecutionMode::NativeTask],
                std::iter::empty::<&str>(),
            )
            .explicit_only(),
        ],
        true,
    );
    let operations = BTreeMap::from([
        (responses.operation_id.clone(), responses.clone()),
        (embeddings.operation_id.clone(), embeddings.clone()),
        (
            images_generate.operation_id.clone(),
            images_generate.clone(),
        ),
        (images_edit.operation_id.clone(), images_edit.clone()),
        (audio_speech.operation_id.clone(), audio_speech.clone()),
        (
            audio_transcriptions.operation_id.clone(),
            audio_transcriptions.clone(),
        ),
        (videos.operation_id.clone(), videos.clone()),
    ]);
    let operation_codecs: Vec<Arc<dyn OperationCodec>> = vec![
        Arc::new(OpenAiResponsesCodec::new(
            responses.clone(),
            ApiType::Llm,
        )),
        Arc::new(OpenAiResponsesCodec::new(
            responses.clone(),
            ApiType::VisionOcr,
        )),
        Arc::new(OpenAiResponsesCodec::new(
            responses.clone(),
            ApiType::VisionCaption,
        )),
        Arc::new(OpenAiResponsesCodec::new(
            responses.clone(),
            ApiType::ImageTextToImage,
        )),
        Arc::new(OpenAiResponsesCodec::new(
            responses.clone(),
            ApiType::ImageImageToImage,
        )),
        Arc::new(OpenAiResponsesCodec::new(
            responses,
            ApiType::AgentComputerUse,
        )),
        Arc::new(OpenAiEmbeddingCodec::new(embeddings)),
        Arc::new(OpenAiImageCodec::new(
            images_generate,
            ApiType::ImageTextToImage,
        )),
        Arc::new(OpenAiImageCodec::new(
            images_edit.clone(),
            ApiType::ImageImageToImage,
        )),
        Arc::new(OpenAiImageCodec::new(images_edit, ApiType::ImageInpaint)),
        Arc::new(OpenAiAudioCodec::new(
            audio_speech,
            ApiType::AudioTextToSpeech,
        )),
        Arc::new(OpenAiAudioCodec::new(
            audio_transcriptions,
            ApiType::AudioSpeechRecognition,
        )),
    ];
    let native_task_codecs: Vec<Arc<dyn NativeTaskCodec>> = vec![
        Arc::new(OpenAiVideoCodec::new(
            videos.clone(),
            ApiType::VideoGenerate,
        )),
        Arc::new(OpenAiVideoCodec::new(videos.clone(), ApiType::VideoEdit)),
        Arc::new(OpenAiVideoCodec::new(videos, ApiType::VideoExtend)),
    ];
    (
        operations,
        CodecRegistration {
            operation_codecs,
            native_task_codecs,
        },
    )
}

fn operation(
    id: &str,
    bindings: Vec<OperationBinding>,
    supports_cancel: bool,
) -> OperationDescriptor {
    OperationDescriptor {
        operation_id: id.to_string(),
        bindings,
        supports_cancel,
        supports_webhook: false,
        max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
        max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
    }
}

fn binding(
    api_type: ApiType,
    modes: impl IntoIterator<Item = ExecutionMode>,
    features: impl IntoIterator<Item = &'static str>,
) -> OperationBinding {
    let mut binding = OperationBinding::new(api_type, modes);
    binding.supported_features = features.into_iter().map(str::to_string).collect();
    binding
}

#[derive(Clone)]
struct OpenAiResponsesCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl OpenAiResponsesCodec {
    fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl OperationCodec for OpenAiResponsesCodec {
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::UrlOrBytes
    }

    fn resource_input_form_for(
        &self,
        resource_pointers: &[&str],
    ) -> crate::resource::ResourceInputForm {
        if resource_pointers
            .iter()
            .any(|pointer| pointer.contains("/content/") && pointer.ends_with("/value/result"))
        {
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
            .expect("OpenAI Responses codec binding")
            .execution_modes
            .clone()
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        let body = match (&call.input.canonical_request, self.api_type) {
            (AiccCall::ChatCompletionsCreate(request), ApiType::Llm) => {
                encode_responses_llm(request, call)?
            }
            (AiccCall::VisionOcr(request), ApiType::VisionOcr) => {
                encode_responses_ocr(request, call)?
            }
            (AiccCall::VisionCaption(request), ApiType::VisionCaption) => {
                encode_responses_caption(request, call)?
            }
            (AiccCall::ImagesGenerate(request), ApiType::ImageTextToImage) => {
                encode_responses_image_generate(request, call)?
            }
            (AiccCall::ImageToImage(request), ApiType::ImageImageToImage) => {
                encode_responses_image_edit(request, call)?
            }
            (AiccCall::ComputerUse(request), ApiType::AgentComputerUse) => {
                encode_responses_computer_use(request, call)?
            }
            _ => {
                return Err(ProtocolError::invalid_request(
                    "OpenAI Responses codec received the wrong canonical request",
                ));
            }
        };
        json_request(call, Method::POST, "responses", body)
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        ensure_success(&response)?;
        if is_sse(response.headers.get(CONTENT_TYPE)) {
            return decode_buffered_responses_stream(response);
        }
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        let output = if self.api_type == ApiType::AgentComputerUse {
            decode_computer_use_response(&value)?
        } else {
            decode_response_object(&value)?
        };
        Ok(ProtocolExecution::Immediate(
            normalize_responses_api_output(output, self.api_type),
        ))
    }

    fn continuation_request(
        &self,
        response: &HttpResponse,
        call: &CodecCall<'_>,
    ) -> ProtocolResultValue<Option<(HttpRequest, Option<AiUsage>)>> {
        if self.api_type != ApiType::AgentComputerUse || !response.status.is_success() {
            return Ok(None);
        }
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        let Some(items) = value.get("output").and_then(Value::as_array) else { return Ok(None) };
        let calls: Vec<_> = items.iter().filter(|item| item["type"] == "computer_call").collect();
        if calls.is_empty() { return Ok(None) }
        let mut outputs = Vec::new();
        let AiccCall::ComputerUse(request) = &call.input.canonical_request else { return Ok(None) };
        let image = encode_input_image(&request.environment.screenshot, call)?;
        for item in calls {
            let actions = item.get("actions").and_then(Value::as_array).cloned()
                .or_else(|| item.get("action").cloned().map(|action| vec![action])).unwrap_or_default();
            if actions.is_empty() || actions.iter().any(|action| action["type"] != "screenshot") {
                return Ok(None);
            }
            if item.get("pending_safety_checks").and_then(Value::as_array).is_some_and(|checks| !checks.is_empty()) {
                return Err(ProtocolError::invalid_response("computer screenshot requires caller safety approval"));
            }
            outputs.push(json!({"type":"computer_call_output",
                "call_id": required_string(item, "call_id", "computer call")?,
                "output":{"type":"computer_screenshot", "image_url":image["image_url"], "detail":"original"}}));
        }
        let mut body = encode_responses_computer_use(request, call)?;
        body["previous_response_id"] = Value::String(required_string(&value, "id", "computer response")?);
        body["input"] = Value::Array(outputs);
        Ok(Some((json_request(call, Method::POST, "responses", body)?, decode_computer_usage(&value)?)))
    }

    async fn decode_stream(
        &self,
        response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ProtocolStream> {
        if !response.status.is_success() {
            let response = response
                .into_bounded_error_response(self.descriptor.max_response_bytes)
                .await?;
            return Err(openai_http_error(
                response.status,
                &response.body,
                &response.request_id,
                response.retry_after,
            ));
        }
        if !is_sse(response.headers.get(CONTENT_TYPE)) {
            return Err(ProtocolError::invalid_response(
                "OpenAI Responses stream must use text/event-stream",
            )
            .with_request_id(Some(response.request_id)));
        }
        responses_protocol_stream(
            response,
            self.descriptor.max_response_bytes,
        )
        .await
    }
}

fn encode_responses_llm(
    request: &LlmChatInvokeRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    for message in &request.messages {
        message.validate().map_err(|error| {
            ProtocolError::invalid_request(format!("invalid canonical message: {error}"))
        })?;
    }
    call.context.ignore_unsupported_options(
        "OpenAI Responses",
        &[
            ("seed", request.seed.is_some()),
            ("stop", !request.stop.is_empty()),
        ],
    );
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(provider_model_id(call)?));
    body.insert(
        "input".to_string(),
        Value::Array(encode_response_input(&request.messages, call)?),
    );
    if !request.tools.is_empty() {
        if request
            .tools
            .iter()
            .any(|tool| tool.tool_type != "function")
        {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "OpenAI Responses canonical tools must use the function type",
            ));
        }
        body.insert(
            "tools".to_string(),
            Value::Array(
                request
                    .tools
                    .iter()
                    .map(|tool| {
                        json!({
                            "type": tool.tool_type,
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.args_json_schema
                        })
                    })
                    .collect(),
            ),
        );
    }
    if let Some(format) = &request.response_format {
        let format = match format.format_type {
            LlmResponseFormatType::Text => json!({"type": "text"}),
            LlmResponseFormatType::JsonSchema => {
                let schema = format.json_schema.as_ref().ok_or_else(|| {
                    ProtocolError::invalid_request(
                        "json_schema response format is missing its schema",
                    )
                })?;
                json!({
                    "type": "json_schema",
                    "name": schema.name.clone().unwrap_or_else(|| "response".to_string()),
                    "schema": schema.schema,
                    "strict": schema.strict.unwrap_or(true)
                })
            }
        };
        body.insert("text".to_string(), json!({"format": format}));
    }
    insert_optional(
        &mut body,
        "temperature",
        request.temperature.map(Value::from),
    );
    insert_optional(&mut body, "top_p", request.top_p.map(Value::from));
    insert_optional(
        &mut body,
        "max_output_tokens",
        request.max_output_tokens.map(Value::from),
    );
    apply_responses_parameters(&mut body, &call.input.resolved_parameters)?;
    if request.execution_mode == AiccExecutionMode::Stream {
        body.insert("stream".to_string(), Value::Bool(true));
    }
    Ok(Value::Object(body))
}

fn encode_responses_ocr(
    request: &VisionOcrRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    let resource = match &request.document {
        PublicResourceRef::Base64 { mime, .. } if mime.starts_with("image/") => {
            encode_input_image(&request.document, call)?
        }
        PublicResourceRef::Url {
            mime_hint: Some(mime),
            ..
        } if mime.starts_with("image/") => encode_input_image(&request.document, call)?,
        _ => encode_input_file(&request.document, Some("document"), call)?,
    };
    encode_responses_vision(
        call,
        request.execution_mode,
        "Extract all visible text from this document.",
        resource,
    )
}

fn encode_responses_caption(
    request: &VisionCaptionRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    encode_responses_vision(
        call,
        request.execution_mode,
        "Describe this image accurately.",
        encode_input_image(&request.image, call)?,
    )
}

fn encode_responses_vision(
    call: &CodecCall<'_>,
    execution_mode: AiccExecutionMode,
    prompt: &str,
    resource: Value,
) -> ProtocolResultValue<Value> {
    let mut body = Map::from_iter([
        ("model".to_string(), Value::String(provider_model_id(call)?)),
        (
            "input".to_string(),
            json!([{"role":"user","content":[{"type":"input_text","text":prompt},resource]}]),
        ),
    ]);
    apply_responses_parameters(&mut body, &call.input.resolved_parameters)?;
    if execution_mode == AiccExecutionMode::Stream {
        body.insert("stream".to_string(), Value::Bool(true));
    }
    Ok(Value::Object(body))
}

fn encode_responses_computer_use(
    request: &ComputerUseRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    if request.task.trim().is_empty() || request.allowed_actions.is_empty() {
        return Err(ProtocolError::invalid_request(
            "computer-use requires a task and at least one allowed action",
        ));
    }
    const SUPPORTED_ACTIONS: [&str; 7] = [
        "screenshot",
        "left_click",
        "right_click",
        "type",
        "key",
        "scroll",
        "wait",
    ];
    if request
        .allowed_actions
        .iter()
        .any(|action| !SUPPORTED_ACTIONS.contains(&action.as_str()))
    {
        return Err(ProtocolError::invalid_request(
            "computer-use allowed_actions contains an unsupported action",
        ));
    }
    let instruction = format!(
        "{}\nOnly return one of these allowed actions: {}.",
        request.task,
        request.allowed_actions.join(", ")
    );
    let mut screenshot = encode_input_image(&request.environment.screenshot, call)?;
    screenshot["detail"] = json!("original");
    let mut body = Map::from_iter([
        ("model".to_string(), Value::String(provider_model_id(call)?)),
        (
            "input".to_string(),
            json!([{"role":"user","content":[
                {"type":"input_text","text":instruction},
                screenshot
            ]}]),
        ),
        ("tools".to_string(), json!([{"type":"computer"}])),
        ("tool_choice".to_string(), json!("required")),
    ]);
    apply_responses_parameters(&mut body, &call.input.resolved_parameters)?;
    Ok(Value::Object(body))
}

fn decode_computer_usage(response: &Value) -> ProtocolResultValue<Option<AiUsage>> {
    let mut usage = decode_usage(response.get("usage")).unwrap_or_default();
    usage.request_units = Some(1);
    Ok(Some(usage))
}

fn decode_computer_use_response(response: &Value) -> ProtocolResultValue<ProtocolOutput> {
    if response.get("status").and_then(Value::as_str) == Some("failed") {
        return Err(response_failure(response));
    }
    let output = response
        .get("output")
        .and_then(Value::as_array)
        .ok_or_else(|| ProtocolError::invalid_response("OpenAI response output is missing"))?;
    let mut actions = Vec::new();
    for item in output {
        if item.get("type").and_then(Value::as_str) != Some("computer_call") {
            continue;
        }
        if item.get("pending_safety_checks").and_then(Value::as_array).is_some_and(|checks| !checks.is_empty()) {
            return Err(ProtocolError::invalid_response("computer action requires caller safety approval"));
        }
        let values = item
            .get("actions")
            .and_then(Value::as_array)
            .cloned()
            .or_else(|| item.get("action").cloned().map(|action| vec![action]))
            .ok_or_else(|| ProtocolError::invalid_response("OpenAI computer call has no action"))?;
        for action in values {
            actions.push(decode_computer_action(&action)?);
        }
    }
    if actions.is_empty() {
        return Err(ProtocolError::invalid_response(
            "OpenAI response has no computer action",
        ));
    }
    Ok(ProtocolOutput {
        value: json!({
            "actions": actions,
            "requires_next_observation": true
        }),
        usage: decode_computer_usage(response)?,
        artifacts: Vec::new(),
    })
}

fn decode_computer_action(value: &Value) -> ProtocolResultValue<ComputerAction> {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_response("OpenAI computer action is missing type"))?;
    let number = |name: &str| {
        value.get(name).and_then(Value::as_f64).ok_or_else(|| {
            ProtocolError::invalid_response(format!(
                "OpenAI computer action is missing numeric `{name}`"
            ))
        })
    };
    match kind {
        "screenshot" => Ok(ComputerAction::Screenshot),
        "click" => {
            let action = match value
                .get("button")
                .and_then(Value::as_str)
                .unwrap_or("left")
            {
                "left" => ComputerAction::LeftClick {
                    x: number("x")?,
                    y: number("y")?,
                },
                "right" => ComputerAction::RightClick {
                    x: number("x")?,
                    y: number("y")?,
                },
                _ => {
                    return Err(ProtocolError::invalid_response(
                        "OpenAI computer click uses an unsupported button",
                    ));
                }
            };
            Ok(action)
        }
        "type" => Ok(ComputerAction::Type {
            text: required_string(value, "text", "OpenAI computer type action")?,
        }),
        "keypress" => Ok(ComputerAction::Key {
            key: value
                .get("keys")
                .and_then(Value::as_array)
                .map(|keys| {
                    keys.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("+")
                })
                .filter(|keys| !keys.is_empty())
                .ok_or_else(|| {
                    ProtocolError::invalid_response("OpenAI computer keypress action has no keys")
                })?,
        }),
        "scroll" => Ok(ComputerAction::Scroll {
            delta_x: number("scroll_x")?,
            delta_y: number("scroll_y")?,
        }),
        "wait" => Ok(ComputerAction::Wait { duration_ms: 1_000 }),
        _ => Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            format!("OpenAI computer action `{kind}` is not canonicalized"),
        )),
    }
}

fn normalize_responses_api_output(mut output: ProtocolOutput, api_type: ApiType) -> ProtocolOutput {
    if !matches!(api_type, ApiType::VisionOcr | ApiType::VisionCaption) {
        return output;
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
    output
}

fn encode_response_input(
    messages: &[AiMessage],
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Vec<Value>> {
    let mut items = Vec::new();
    for message in messages {
        if message.role == AiRole::Tool {
            let AiContent::ToolResult {
                call_id,
                content,
                is_error,
            } = &message.content[0]
            else {
                return Err(ProtocolError::invalid_request(
                    "tool message must contain one tool result",
                ));
            };
            items.push(json!({
                "type": "function_call_output",
                "call_id": call_id,
                "output": encode_tool_result(content, *is_error, call)?
            }));
            continue;
        }
        if message.role == AiRole::Assistant {
            let native_items = message
                .content
                .iter()
                .filter_map(|block| match block {
                    AiContent::ProviderState { source, value, .. }
                        if super::provider_state_is_native(
                            source,
                            &call.context.state_coordinate,
                        ) && value.get("type").and_then(Value::as_str) != Some("refusal") =>
                    {
                        Some(value.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let canonical_item_count = usize::from(
                message
                    .content
                    .iter()
                    .any(|block| matches!(block, AiContent::Text { .. })),
            ) + message
                .content
                .iter()
                .filter(|block| {
                    matches!(
                        block,
                        AiContent::ToolUse { .. }
                            | AiContent::Thinking { .. }
                            | AiContent::Image { .. }
                            | AiContent::Document { .. }
                    )
                })
                .count();
            let has_native_message = native_items
                .iter()
                .any(|item| item.get("type").and_then(Value::as_str) == Some("message"));
            if has_native_message
                || (canonical_item_count > 0 && native_items.len() >= canonical_item_count)
            {
                for item in native_items {
                    let item = encode_provider_state_resources(item, call.context)?;
                    validate_provider_state(&item)?;
                    items.push(item);
                }
                continue;
            }
        }
        let replays_output_message = message.role == AiRole::Assistant;
        let mut content = Vec::new();
        let flush = |content: &mut Vec<Value>, items: &mut Vec<Value>| {
            if !content.is_empty() {
                items.push(json!({
                    "type": "message",
                    "role": message.role.as_str(),
                    "content": std::mem::take(content)
                }));
            }
        };
        for block in &message.content {
            match block {
                AiContent::Text { text } => content.push(json!({
                    "type": if replays_output_message { "output_text" } else { "input_text" },
                    "text": text
                })),
                AiContent::Image { source } if !replays_output_message => {
                    content.push(encode_input_image(source, call)?)
                }
                AiContent::Image { .. } => {
                    return Err(ProtocolError::invalid_request(
                        "OpenAI Responses assistant history cannot contain input_image content",
                    ));
                }
                AiContent::Document { source, title } => {
                    if replays_output_message {
                        return Err(ProtocolError::invalid_request(
                            "OpenAI Responses assistant history cannot contain input_file content",
                        ));
                    }
                    content.push(encode_input_file(source, title.as_deref(), call)?)
                }
                AiContent::ToolUse {
                    call_id,
                    name,
                    args,
                } => {
                    flush(&mut content, &mut items);
                    items.push(json!({
                        "type": "function_call",
                        "call_id": call_id,
                        "name": name,
                        "arguments": serde_json::to_string(args).map_err(|_| {
                            ProtocolError::invalid_request("tool arguments are not serializable")
                        })?
                    }));
                }
                AiContent::Thinking { .. } => {}
                AiContent::ProviderState { source, value, .. }
                    if super::provider_state_is_native(source, &call.context.state_coordinate) =>
                {
                    let value = encode_provider_state_resources(value.clone(), call.context)?;
                    validate_provider_state(&value)?;
                    if replays_output_message
                        && value.get("type").and_then(Value::as_str) == Some("refusal")
                    {
                        content.push(value);
                    } else {
                        flush(&mut content, &mut items);
                        items.push(value);
                    }
                }
                AiContent::ProviderState {
                    provider, value, ..
                } => {
                    if let Some(text) = foreign_provider_state_text(provider, value) {
                        content.push(json!({
                            "type": if replays_output_message { "output_text" } else { "input_text" },
                            "text": text
                        }));
                    }
                }
                AiContent::ToolResult { .. } => {
                    return Err(ProtocolError::invalid_request(
                        "tool result block must use the canonical tool role",
                    ));
                }
            }
        }
        flush(&mut content, &mut items);
    }
    Ok(items)
}

fn encode_tool_result(
    content: &[AiToolResultContent],
    is_error: bool,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    let mut output = Vec::new();
    for block in content {
        match block {
            AiToolResultContent::Text { text } => {
                output.push(json!({"type": "input_text", "text": text}))
            }
            AiToolResultContent::Image { source } => output.push(encode_input_image(source, call)?),
            AiToolResultContent::Document { source, title } => {
                output.push(encode_input_file(source, title.as_deref(), call)?)
            }
        }
    }
    if is_error {
        output.insert(
            0,
            json!({"type": "input_text", "text": "The tool returned an error."}),
        );
        Ok(Value::Array(output))
    } else {
        Ok(Value::Array(output))
    }
}

fn validate_provider_state(value: &Value) -> ProtocolResultValue<()> {
    if value.get("type").and_then(Value::as_str).is_none() {
        return Err(ProtocolError::invalid_request(
            "OpenAI ProviderState must contain a string type",
        ));
    }
    Ok(())
}

fn encode_provider_state_resources(
    mut value: Value,
    context: &CodecContext,
) -> ProtocolResultValue<Value> {
    if value.get("type").and_then(Value::as_str) != Some("image_generation_call") {
        return Ok(value);
    }
    let Some(result) = value.get("result").cloned() else {
        return Ok(value);
    };
    let Ok(resource) = serde_json::from_value::<PublicResourceRef>(result) else {
        return Ok(value);
    };
    let bytes = match &resource {
        PublicResourceRef::Base64 { data_base64, .. } => STANDARD
            .decode(data_base64)
            .map_err(|_| ProtocolError::invalid_request("resource contains invalid base64"))?,
        PublicResourceRef::Url { .. } | PublicResourceRef::NamedObject { .. } => {
            context.materialized_resource(&resource)?.bytes.to_vec()
        }
    };
    value
        .as_object_mut()
        .expect("OpenAI provider state was validated as an object")
        .insert("result".to_string(), Value::String(STANDARD.encode(bytes)));
    Ok(value)
}

fn apply_responses_parameters(
    body: &mut Map<String, Value>,
    parameters: &BTreeMap<String, Value>,
) -> ProtocolResultValue<()> {
    for (name, value) in parameters {
        if matches!(name.as_str(), "provider_model_id" | "stream") {
            continue;
        }
        if name == buckyos_api::features::WEB_SEARCH {
            let enabled = value.as_bool().ok_or_else(|| {
                ProtocolError::invalid_request("resolved web_search must be a boolean")
            })?;
            if enabled {
                body.entry("tools")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .ok_or_else(|| ProtocolError::invalid_request("tools must be an array"))?
                    .push(json!({"type": "web_search"}));
            }
            continue;
        }
        if name == "translation_options" {
            apply_translation_options(body, value)?;
            continue;
        }
        let valid = match name.as_str() {
            "background" | "parallel_tool_calls" | "store" | "stream" => value.is_boolean(),
            "include" => value
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_string)),
            "metadata" | "reasoning" | "thinking" => value.is_object(),
            "max_output_tokens" => value.as_u64().is_some_and(|tokens| tokens > 0),
            "service_tier" | "truncation" => value.is_string(),
            "tool_choice" => value.is_string() || value.is_object(),
            _ => false,
        };
        if !valid {
            return Err(ProtocolError::invalid_request(format!(
                "resolved OpenAI Responses parameter `{name}` is not supported or has an invalid type"
            )));
        }
        body.insert(name.clone(), value.clone());
    }
    Ok(())
}

fn apply_translation_options(
    body: &mut Map<String, Value>,
    value: &Value,
) -> ProtocolResultValue<()> {
    let options = value.as_object().ok_or_else(|| {
        ProtocolError::invalid_request(
            "resolved OpenAI Responses translation_options must be an object",
        )
    })?;
    if options
        .keys()
        .any(|name| !matches!(name.as_str(), "source_language" | "target_language"))
    {
        return Err(ProtocolError::invalid_request(
            "resolved OpenAI Responses translation_options contains an unsupported field",
        ));
    }
    let target_language = options
        .get("target_language")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            ProtocolError::invalid_request(
                "resolved OpenAI Responses translation_options requires target_language",
            )
        })?;
    if options
        .get("source_language")
        .is_some_and(|value| value.as_str().is_none_or(|value| value.trim().is_empty()))
    {
        return Err(ProtocolError::invalid_request(
            "resolved OpenAI Responses translation_options source_language must be a non-empty string",
        ));
    }
    let input = body
        .get_mut("input")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            ProtocolError::invalid_request(
                "OpenAI Responses translation_options requires array input",
            )
        })?;
    let mut input_text = None;
    for item in input {
        let Some(item) = item.as_object_mut() else {
            continue;
        };
        if item.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let Some(content) = item.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        for block in content {
            if block.get("type").and_then(Value::as_str) == Some("input_text") {
                if input_text.is_some() {
                    return Err(ProtocolError::invalid_request(
                        "OpenAI Responses translation_options requires exactly one user input_text block",
                    ));
                }
                input_text = block.as_object_mut();
            }
        }
    }
    let input_text = input_text.ok_or_else(|| {
        ProtocolError::invalid_request(
            "OpenAI Responses translation_options requires exactly one user input_text block",
        )
    })?;
    let mut normalized = Map::new();
    if let Some(source_language) = options.get("source_language") {
        normalized.insert("source_language".to_owned(), source_language.clone());
    }
    normalized.insert(
        "target_language".to_owned(),
        Value::String(target_language.to_owned()),
    );
    input_text.insert("translation_options".to_owned(), Value::Object(normalized));
    Ok(())
}

pub(super) fn require_parameter_subset(
    parameters: &BTreeMap<String, Value>,
    allowed: &[&str],
    operation: &str,
) -> ProtocolResultValue<()> {
    if let Some(name) = parameters
        .keys()
        .find(|name| name.as_str() != "provider_model_id" && !allowed.contains(&name.as_str()))
    {
        return Err(ProtocolError::invalid_request(format!(
            "resolved OpenAI {operation} parameter `{name}` is not supported"
        )));
    }
    Ok(())
}

fn encode_responses_image_generate(
    request: &TextToImageInvokeRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    call.context.ignore_unsupported_options(
        "OpenAI Responses image generation",
        &[
            ("negative_prompt", request.negative_prompt.is_some()),
            ("seed", request.seed.is_some()),
            ("style", request.style.is_some()),
            ("aspect_ratio", request.aspect_ratio.is_some()),
            ("n", request.n.is_some_and(|count| count != 1)),
        ],
    );
    let tool = image_generation_tool(
        request.size.as_deref(),
        request.quality.as_deref(),
        request
            .output
            .as_ref()
            .and_then(|output| output.media_type.as_deref()),
        "generate",
    )?;
    let mut body = json!({
        "model": provider_model_id(call)?,
        "input": request.prompt,
        "tools": [tool],
        "tool_choice": {"type": "image_generation"}
    });
    if let Value::Object(body) = &mut body {
        apply_responses_parameters(body, &call.input.resolved_parameters)?;
    }
    Ok(body)
}

fn encode_responses_image_edit(
    request: &ImageToImageRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    if request.images.is_empty() {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "OpenAI Responses image edit requires images",
        ));
    }
    call.context.ignore_unsupported_options(
        "OpenAI Responses image edit",
        &[
            ("negative_prompt", request.negative_prompt.is_some()),
            ("aspect_ratio", request.aspect_ratio.is_some()),
            ("seed", request.seed.is_some()),
            ("strength", request.strength.is_some()),
        ],
    );
    let mut content = vec![json!({"type": "input_text", "text": request.prompt})];
    for image in &request.images {
        content.push(encode_input_image(image, call)?);
    }
    let tool = image_generation_tool(
        request
            .output
            .as_ref()
            .and_then(|output| output.size.as_deref()),
        request.quality.as_deref(),
        request
            .output
            .as_ref()
            .and_then(|output| output.media_type.as_deref()),
        "edit",
    )?;
    let mut body = json!({
        "model": provider_model_id(call)?,
        "input": [{"role": "user", "content": content}],
        "tools": [tool],
        "tool_choice": {"type": "image_generation"}
    });
    if let Value::Object(body) = &mut body {
        apply_responses_parameters(body, &call.input.resolved_parameters)?;
    }
    Ok(body)
}

fn image_generation_tool(
    size: Option<&str>,
    quality: Option<&str>,
    media_type: Option<&str>,
    action: &str,
) -> ProtocolResultValue<Value> {
    let mut tool = Map::from_iter([
        ("type".to_string(), json!("image_generation")),
        ("action".to_string(), json!(action)),
    ]);
    insert_optional(&mut tool, "size", size.map(|value| json!(value)));
    insert_optional(&mut tool, "quality", quality.map(|value| json!(value)));
    if let Some(media_type) = media_type {
        tool.insert(
            "output_format".to_string(),
            json!(image_format(media_type)?),
        );
    }
    Ok(Value::Object(tool))
}

fn decode_response_object(response: &Value) -> ProtocolResultValue<ProtocolOutput> {
    let status = response
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("completed");
    if status == "failed" {
        return Err(response_failure(response));
    }
    let output = response
        .get("output")
        .and_then(Value::as_array)
        .ok_or_else(|| ProtocolError::invalid_response("OpenAI response output is missing"))?;
    let recovered = recover_dsml_tool_calls(output, response.get("id").and_then(Value::as_str));
    let output = recovered.as_ref().unwrap_or(output);
    let mut blocks = Vec::new();
    let mut artifacts = Vec::new();
    let mut images = Vec::new();
    for item in output {
        let provider_value = decode_response_item(item, &mut blocks, &mut artifacts, &mut images)?;
        blocks.push(provider_state(provider_value));
    }
    let message = AiMessage::new(AiRole::Assistant, blocks);
    message.validate().map_err(|error| {
        ProtocolError::invalid_response(format!("invalid OpenAI response content: {error}"))
    })?;
    let tool_calls = message.tool_calls();
    let finish_reason = match status {
        "completed" => Some("stop".to_string()),
        "incomplete" => response
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| Some("incomplete".to_string())),
        other => Some(other.to_string()),
    };
    let provider_states = message
        .content
        .iter()
        .filter(|block| matches!(block, AiContent::ProviderState { .. }))
        .cloned()
        .collect::<Vec<_>>();
    let mut usage = decode_usage(response.get("usage"));
    if !images.is_empty() {
        usage.get_or_insert_with(AiUsage::default).image_units = Some(images.len() as u64);
    }
    let value = json!({
        "message": message,
        "tool_calls": tool_calls,
        "finish_reason": finish_reason,
        "provider_task_ref": response.get("id").cloned().unwrap_or(Value::Null),
        "images": images,
        "provider_states": provider_states
    });
    Ok(ProtocolOutput {
        value,
        usage,
        artifacts,
    })
}

fn recover_dsml_tool_calls(output: &[Value], response_id: Option<&str>) -> Option<Vec<Value>> {
    if output.iter().any(|item| item["type"] == "function_call") {
        return None;
    }
    let (message_index, message) = output
        .iter()
        .enumerate()
        .rev()
        .find(|(_, item)| item["type"] == "message")?;
    let parts = message.get("content").and_then(Value::as_array)?;
    let (part_index, part) = parts
        .iter()
        .enumerate()
        .rev()
        .find(|(_, part)| part["type"] == "output_text")?;
    let (prefix, calls) =
        super::dsml::split_trailing_calls(part.get("text").and_then(Value::as_str)?)?;
    let mut parts = parts.clone();
    if prefix.trim().is_empty() {
        parts.remove(part_index);
    } else {
        parts[part_index]["text"] = Value::String(prefix.trim_end().to_string());
    }
    let names = calls
        .iter()
        .map(|call| call.name.clone())
        .collect::<Vec<_>>();
    let function_calls = calls
        .into_iter()
        .enumerate()
        .map(|(index, call)| {
            json!({
                "type": "function_call",
                "call_id": format!("call_dsml_{index}_{}", response_id.unwrap_or_default()),
                "name": call.name,
                "arguments": Value::Object(call.arguments).to_string()
            })
        })
        .collect::<Vec<_>>();
    let mut items = output.to_vec();
    if parts.is_empty() {
        items.splice(message_index..=message_index, function_calls);
    } else {
        items[message_index]["content"] = Value::Array(parts);
        items.splice(message_index + 1..message_index + 1, function_calls);
    }
    log::warn!(
        "OpenAI Responses reply {} wrote tool calls {names:?} as DSML text; decoded them as function calls",
        response_id.unwrap_or("-"),
    );
    Some(items)
}

fn decode_response_item(
    item: &Value,
    blocks: &mut Vec<AiContent>,
    artifacts: &mut Vec<AiArtifact>,
    images: &mut Vec<PublicResourceRef>,
) -> ProtocolResultValue<Value> {
    let item_type = item.get("type").and_then(Value::as_str).ok_or_else(|| {
        ProtocolError::invalid_response("OpenAI response output item is missing type")
    })?;
    let mut provider_value = item.clone();
    match item_type {
        "message" => {
            let content = item
                .get("content")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ProtocolError::invalid_response("OpenAI message content is invalid")
                })?;
            for part in content {
                match part.get("type").and_then(Value::as_str) {
                    Some("output_text") => blocks.push(AiContent::Text {
                        text: required_string(part, "text", "OpenAI output text")?,
                    }),
                    Some("refusal") => blocks.push(provider_state(part.clone())),
                    _ => blocks.push(provider_state(part.clone())),
                }
            }
        }
        "function_call" => {
            let arguments = required_string(item, "arguments", "OpenAI function arguments")?;
            let args: Value = serde_json::from_str(&arguments).map_err(|error| {
                ProtocolError::invalid_response(format!(
                    "OpenAI function arguments are invalid JSON: {error}"
                ))
            })?;
            let args = args.as_object().ok_or_else(|| {
                ProtocolError::invalid_response("OpenAI function arguments must be an object")
            })?;
            blocks.push(AiContent::ToolUse {
                call_id: required_string(item, "call_id", "OpenAI function call")?,
                name: required_string(item, "name", "OpenAI function call")?,
                args: args.clone().into_iter().collect::<HashMap<_, _>>(),
            });
        }
        "reasoning" => {
            let summary = item
                .get("summary")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|summary| !summary.is_empty());
            let text = item
                .get("content")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|text| !text.is_empty());
            blocks.push(AiContent::Thinking {
                source: buckyos_api::ProviderStateCoordinate::unbound(),
                summary,
                text,
                provider_metadata: Some(json!({
                    "id": item.get("id").cloned().unwrap_or(Value::Null),
                    "encrypted_content": item.get("encrypted_content").cloned().unwrap_or(Value::Null)
                })),
            });
        }
        "image_generation_call" => {
            if matches!(
                item.get("status").and_then(Value::as_str),
                Some("failed" | "rejected")
            ) {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::InvalidResponse,
                    "OpenAI image generation failed",
                ));
            }
            let result = item
                .get("result")
                .and_then(Value::as_str)
                .filter(|result| !result.is_empty())
                .ok_or_else(|| {
                    ProtocolError::new(
                        ProtocolErrorKind::InvalidResponse,
                        "OpenAI image generation result is missing",
                    )
                })?
                .to_string();
            let bytes = STANDARD.decode(&result).map_err(|_| {
                ProtocolError::new(
                    ProtocolErrorKind::InvalidResponse,
                    "OpenAI image generation result is not valid base64",
                )
            })?;
            if bytes.is_empty() {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::InvalidResponse,
                    "OpenAI image generation result is empty",
                ));
            }
            let mime = item
                .get("output_format")
                .and_then(Value::as_str)
                .map(image_mime)
                .transpose()?
                .unwrap_or("image/png");
            let resource = PublicResourceRef::base64(mime.to_string(), result);
            provider_value
                .as_object_mut()
                .expect("OpenAI response item was validated as an object")
                .insert(
                    "result".to_string(),
                    serde_json::to_value(&resource).map_err(|_| {
                        ProtocolError::invalid_response(
                            "OpenAI image generation resource could not be normalized",
                        )
                    })?,
                );
            let index = images.len();
            images.push(resource.clone());
            artifacts.push(AiArtifact {
                name: format!("image-{index}"),
                resource,
                mime: Some(mime.to_string()),
                metadata: item.get("id").cloned().map(|id| json!({"provider_id": id})),
            });
        }
        _ => {}
    }
    Ok(provider_value)
}

fn provider_state(value: Value) -> AiContent {
    AiContent::ProviderState {
        source: buckyos_api::ProviderStateCoordinate::unbound(),
        provider: OPENAI_PROVIDER_NAMESPACE.to_string(),
        value,
    }
}

fn decode_usage(value: Option<&Value>) -> Option<AiUsage> {
    let value = value?;
    let input_tokens = value.get("input_tokens").and_then(Value::as_u64);
    let output_tokens = value.get("output_tokens").and_then(Value::as_u64);
    let total_tokens = value
        .get("total_tokens")
        .and_then(Value::as_u64)
        .or_else(|| match (input_tokens, output_tokens) {
            (Some(input), Some(output)) => input.checked_add(output),
            _ => None,
        });
    Some(AiUsage {
        cache_write_1h_input_tokens: None,
        input_tokens,
        output_tokens,
        total_tokens,
        cache_read_input_tokens: value
            .pointer("/input_tokens_details/cached_tokens")
            .and_then(Value::as_u64),
        cache_write_input_tokens: value
            .pointer("/input_tokens_details/cache_write_tokens")
            .and_then(Value::as_u64),
        reasoning_tokens: value
            .pointer("/output_tokens_details/reasoning_tokens")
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
            .pointer("/input_tokens_details/audio_tokens")
            .and_then(Value::as_u64),
        image_input_tokens: value
            .pointer("/input_tokens_details/image_tokens")
            .and_then(Value::as_u64),
        audio_output_tokens: value
            .pointer("/output_tokens_details/audio_tokens")
            .and_then(Value::as_u64),
        image_output_tokens: value
            .pointer("/output_tokens_details/image_tokens")
            .and_then(Value::as_u64),
        reported_cost: value
            .get("cost")
            .and_then(Value::as_f64)
            .filter(|amount| amount.is_finite() && *amount >= 0.0),
        cost: None,
    })
}

fn decode_buffered_responses_stream(response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
    let mut framer = SseFramer::new(SseConfig {
        termination_markers: Vec::new(),
        ..SseConfig::default()
    })?;
    let mut events = Vec::new();
    for frame in framer.push(&response.body)? {
        events.extend(decode_response_frame(frame)?);
    }
    for frame in framer.finish(SseStreamEnd::EndOfStream)? {
        events.extend(decode_response_frame(frame)?);
    }
    require_final_event(&events)?;
    Ok(ProtocolExecution::Stream(ProtocolStream {
        events: Box::pin(stream::iter(events.into_iter().map(Ok))),
    }))
}

async fn responses_protocol_stream(
    response: StreamingHttpResponse,
    max_response_bytes: usize,
) -> ProtocolResultValue<ProtocolStream> {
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
        pending: VecDeque<ProtocolResultValue<ProtocolEvent>>,
        finished: bool,
        final_seen: bool,
        request_id: String,
        retry_after: Option<Duration>,
    }
    let state = State {
        frames,
        pending: VecDeque::new(),
        finished: false,
        final_seen: false,
        request_id,
        retry_after,
    };
    let events = stream::unfold(state, move |mut state| async move {
        loop {
            if let Some(event) = state.pending.pop_front() {
                if state.final_seen {
                    state.finished = true;
                    return Some((
                        Err(ProtocolError::invalid_response(
                            "OpenAI Responses stream emitted data after its final event",
                        )
                        .with_request_id(Some(state.request_id.clone()))
                        .with_retry_after(state.retry_after)),
                        state,
                    ));
                }
                if matches!(event, Ok(ProtocolEvent::Final(_))) {
                    state.final_seen = true;
                }
                return Some((event, state));
            }
            if state.finished {
                return None;
            }
            match state.frames.next().await {
                Some(Ok(SseFrame::Event(event))) => {
                    match decode_response_frame(SseFrame::Event(event)) {
                        Ok(events) => state.pending.extend(events.into_iter().map(Ok)),
                        Err(error) => {
                            state.finished = true;
                            state.pending.push_back(Err(error
                                .with_request_id(Some(state.request_id.clone()))
                                .with_retry_after(state.retry_after)));
                        }
                    }
                }
                Some(Ok(SseFrame::StreamEnd(_))) | None => {
                    state.finished = true;
                    if !state.final_seen {
                        state.pending.push_back(Err(ProtocolError::invalid_response(
                            "OpenAI Responses stream ended before a final event",
                        )
                        .with_request_id(Some(state.request_id.clone()))
                        .with_retry_after(state.retry_after)));
                    }
                }
                Some(Ok(SseFrame::Terminated { .. })) => {
                    state.finished = true;
                    state.pending.push_back(Err(ProtocolError::invalid_response(
                        "OpenAI Responses stream used an unexpected termination marker",
                    )
                    .with_request_id(Some(state.request_id.clone()))
                    .with_retry_after(state.retry_after)));
                }
                Some(Err(error)) => {
                    state.finished = true;
                    state.pending.push_back(Err(error));
                }
            }
        }
    });
    Ok(ProtocolStream {
        events: Box::pin(events),
    })
}

fn decode_response_frame(
    frame: SseFrame,
) -> ProtocolResultValue<Vec<ProtocolEvent>> {
    let SseFrame::Event(event) = frame else {
        return match frame {
            SseFrame::StreamEnd(_) => Ok(Vec::new()),
            SseFrame::Terminated { .. } => Err(ProtocolError::invalid_response(
                "OpenAI Responses stream used an unexpected termination marker",
            )),
            SseFrame::Event(_) => unreachable!(),
        };
    };
    let value: Value = serde_json::from_str(&event.data).map_err(|error| {
        ProtocolError::invalid_response(format!("OpenAI SSE event is invalid JSON: {error}"))
    })?;
    let event_type = value
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_response("OpenAI SSE event is missing its type"))?;
    if event
        .event
        .as_deref()
        .is_some_and(|wire| wire != event_type)
    {
        return Err(ProtocolError::invalid_response(
            "OpenAI SSE event name and data type disagree",
        ));
    }
    match event_type {
        "response.output_text.delta" => Ok(vec![ProtocolEvent::Delta(json!({
            "type": "text",
            "text": required_string(&value, "delta", "OpenAI text delta")?,
            "output_index": value.get("output_index"),
            "content_index": value.get("content_index")
        }))]),
        "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
            Ok(vec![ProtocolEvent::Delta(json!({
                "type": "thinking",
                "text": required_string(&value, "delta", "OpenAI reasoning delta")?,
                "provider_state": {"provider": OPENAI_PROVIDER_NAMESPACE, "value": value}
            }))])
        }
        "response.function_call_arguments.delta" => Ok(vec![ProtocolEvent::Delta(json!({
            "type": "tool_arguments",
            "call_id": value.get("call_id"),
            "item_id": value.get("item_id"),
            "delta": required_string(&value, "delta", "OpenAI tool arguments delta")?
        }))]),
        "response.image_generation_call.partial_image" => {
            Ok(vec![ProtocolEvent::Progress(json!({
                "type": "image_partial",
                "item_id": value.get("item_id"),
                "partial_image_index": value.get("partial_image_index"),
                "provider_state": {"provider": OPENAI_PROVIDER_NAMESPACE, "value": value}
            }))])
        }
        "response.completed" => {
            let response = value.get("response").ok_or_else(|| {
                ProtocolError::invalid_response("OpenAI completed event is missing response")
            })?;
            Ok(vec![ProtocolEvent::Final(decode_response_object(response)?)])
        }
        "response.incomplete" => {
            let response = value.get("response").ok_or_else(|| {
                ProtocolError::invalid_response("OpenAI incomplete event is missing response")
            })?;
            Ok(vec![ProtocolEvent::Final(decode_response_object(response)?)])
        }
        "response.failed" | "error" => {
            Err(response_failure(value.get("response").unwrap_or(&value)))
        }
        _ => Ok(vec![ProtocolEvent::Delta(json!({
            "provider_state": {"provider": OPENAI_PROVIDER_NAMESPACE, "value": value}
        }))]),
    }
}

fn require_final_event(events: &[ProtocolEvent]) -> ProtocolResultValue<()> {
    if events
        .iter()
        .filter(|event| matches!(event, ProtocolEvent::Final(_)))
        .count()
        != 1
    {
        return Err(ProtocolError::invalid_response(
            "OpenAI Responses stream must contain exactly one final event",
        ));
    }
    if !matches!(events.last(), Some(ProtocolEvent::Final(_))) {
        return Err(ProtocolError::invalid_response(
            "OpenAI Responses stream emitted data after its final event",
        ));
    }
    Ok(())
}

fn response_failure(value: &Value) -> ProtocolError {
    let message = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .pointer("/incomplete_details/reason")
                .and_then(Value::as_str)
        })
        .unwrap_or("OpenAI response failed");
    let code = value.pointer("/error/code").and_then(Value::as_str);
    let kind = super::openai_error_kind(code, ProtocolErrorKind::Transport);
    // Only the context code changes how AICC treats the failure.
    ProtocolError::new(kind, message).with_provider_code(
        code.filter(|_| kind == ProtocolErrorKind::ContextLengthExceeded)
            .map(str::to_string),
    )
}

pub(super) fn provider_model_id(call: &CodecCall<'_>) -> ProtocolResultValue<String> {
    required_parameter(&call.input.resolved_parameters, "provider_model_id")
}

fn required_parameter(
    parameters: &BTreeMap<String, Value>,
    name: &str,
) -> ProtocolResultValue<String> {
    parameters
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| ProtocolError::invalid_request(format!("missing resolved `{name}`")))
}

fn required_string(value: &Value, name: &str, label: &str) -> ProtocolResultValue<String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| ProtocolError::invalid_response(format!("{label} is missing `{name}`")))
}

pub(super) fn insert_optional(body: &mut Map<String, Value>, name: &str, value: Option<Value>) {
    if let Some(value) = value {
        body.insert(name.to_string(), value);
    }
}

/// `{base}/{path}`: a Provider's base carries its full path prefix, such as
/// `https://api.openai.com/v1` or `https://api.deepseek.com`.
pub(super) fn endpoint(base_url: &str, path: &str) -> ProtocolResultValue<String> {
    let mut url = Url::parse(base_url)
        .map_err(|_| ProtocolError::invalid_configuration("OpenAI base URL is invalid"))?;
    let base_path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&format!("{base_path}/{}", path.trim_start_matches('/')));
    Ok(url.to_string())
}

fn json_request(
    call: &CodecCall<'_>,
    method: Method,
    path: &str,
    body: Value,
) -> ProtocolResultValue<HttpRequest> {
    call.context.validate()?;
    let mut request = HttpRequest::new(method, endpoint(&call.context.base_url, path)?);
    request.body = HttpBody::Json(body);
    finish_request(&mut request, call.context)
}

pub(super) fn finish_request(
    request: &mut HttpRequest,
    context: &CodecContext,
) -> ProtocolResultValue<HttpRequest> {
    context.finalize_request(
        request,
        CredentialKind::Bearer,
        "OpenAI operation requires a resolved Bearer credential",
        "OpenAI operation requires a Bearer credential",
    )
}

pub(super) fn ensure_success(response: &HttpResponse) -> ProtocolResultValue<()> {
    if response.status.is_success() {
        return Ok(());
    }
    Err(openai_http_error(
        response.status,
        &response.body,
        &response.request_id,
        response.retry_after,
    ))
}

pub(super) fn openai_http_error(
    status: StatusCode,
    body: &[u8],
    request_id: &str,
    retry_after: Option<Duration>,
) -> ProtocolError {
    let value: Option<Value> = serde_json::from_slice(body).ok();
    let provider_type = value
        .as_ref()
        .and_then(|value| value.pointer("/error/type"))
        .and_then(Value::as_str);
    let provider_code = value
        .as_ref()
        .and_then(|value| value.pointer("/error/code"))
        .or_else(|| value.as_ref().and_then(|value| value.get("code")))
        .and_then(|value| match value {
            Value::String(value) => Some(value.clone()),
            Value::Number(value) => Some(value.to_string()),
            _ => None,
        });
    let message = value
        .as_ref()
        .and_then(|value| value.pointer("/error/message"))
        .or_else(|| value.as_ref().and_then(|value| value.get("message")))
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .is_none()
                .then(|| std::str::from_utf8(body).ok())
                .flatten()
        })
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .unwrap_or("OpenAI request failed");
    let prefix = message
        .chars()
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    let message = if prefix.starts_with("<!doctype html") || prefix.starts_with("<html") {
        "upstream returned an HTML error body (omitted)"
    } else {
        message
    };
    let redacted = crate::observability::redact(&Value::String(message.to_string()));
    let message: String = redacted
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(512)
        .collect();
    // A numeric code (llama.cpp sends the HTTP status), or the status as a
    // string (SN), says less than the type.
    let numeric_code = value
        .as_ref()
        .and_then(|value| value.pointer("/error/code").or_else(|| value.get("code")))
        .is_some_and(Value::is_number)
        || provider_code.as_deref() == Some(status.as_str());
    let label = provider_code
        .as_deref()
        .filter(|_| !numeric_code)
        .or(provider_type)
        .or(provider_code.as_deref())
        .unwrap_or("http_error");
    ProtocolError::new(
        super::openai_error_kind(
            provider_code.as_deref(),
            super::protocol_error_kind_from_http_status(status),
        ),
        format!("OpenAI HTTP {status} {label}: {message}"),
    )
    .with_provider_code(provider_code)
    .with_http_status(status.as_u16())
    .with_request_id(Some(request_id.to_string()))
    .with_retry_after(retry_after)
}

fn is_sse(value: Option<&HeaderValue>) -> bool {
    value
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/event-stream"))
}

fn encode_input_image(
    source: &PublicResourceRef,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    Ok(json!({
        "type": "input_image",
        "image_url": resource_data_or_url(source, call)?
    }))
}

fn encode_input_file(
    source: &PublicResourceRef,
    title: Option<&str>,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<Value> {
    // Materialization may have handed this resource over as a URL because the
    // protocol takes one (`ResourceInputForm`), in which case there are no
    // bytes to inline and the URL is the only usable form.
    if let Some(url) = call.context.materialized_url(source) {
        return Ok(json!({
            "type": "input_file",
            "file_url": url,
            "filename": title
        }));
    }
    match source {
        PublicResourceRef::Url { url, .. } => Ok(json!({
            "type": "input_file",
            "file_url": url,
            "filename": title
        })),
        _ => Ok(json!({
            "type": "input_file",
            "file_data": resource_data_or_url(source, call)?,
            "filename": title.unwrap_or("document")
        })),
    }
}

fn resource_data_or_url(
    source: &PublicResourceRef,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<String> {
    // Materialization may have handed this resource over as a URL because the
    // protocol takes one (`ResourceInputForm`), in which case there are no
    // bytes to inline and the URL is the only usable form.
    if let Some(url) = call.context.materialized_url(source) {
        return Ok(url.to_string());
    }
    match source {
        PublicResourceRef::Url { url, .. } => match call.context.materialized_resource(source) {
            Ok(resource) => Ok(format!(
                "data:{};base64,{}",
                resource.mime,
                STANDARD.encode(&resource.bytes)
            )),
            Err(_) => Ok(url.clone()),
        },
        PublicResourceRef::Base64 { mime, data_base64 } => {
            STANDARD
                .decode(data_base64)
                .map_err(|_| ProtocolError::invalid_request("resource contains invalid base64"))?;
            Ok(format!("data:{mime};base64,{data_base64}"))
        }
        PublicResourceRef::NamedObject { .. } => {
            let resource = call.context.materialized_resource(source)?;
            Ok(format!(
                "data:{};base64,{}",
                resource.mime,
                STANDARD.encode(&resource.bytes)
            ))
        }
    }
}

fn multipart_resource(
    source: &PublicResourceRef,
    context: &super::CodecContext,
    default_name: &str,
) -> ProtocolResultValue<MaterializedResource> {
    let mut resource = context.materialized_resource(source)?.clone();
    if resource.file_name.is_none() {
        resource.file_name = Some(default_name.to_string());
    }
    Ok(resource)
}

fn image_format(media_type: &str) -> ProtocolResultValue<&'static str> {
    match media_type {
        "image/png" => Ok("png"),
        "image/jpeg" => Ok("jpeg"),
        "image/webp" => Ok("webp"),
        _ => Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "OpenAI image operation does not support the requested media type",
        )),
    }
}

fn image_mime(format: &str) -> ProtocolResultValue<&'static str> {
    match format {
        "png" => Ok("image/png"),
        "jpg" | "jpeg" => Ok("image/jpeg"),
        "webp" => Ok("image/webp"),
        _ => Err(ProtocolError::invalid_response(
            "OpenAI image result contains an unknown output format",
        )),
    }
}

#[derive(Clone)]
struct OpenAiEmbeddingCodec {
    descriptor: OperationDescriptor,
}

impl OpenAiEmbeddingCodec {
    fn new(descriptor: OperationDescriptor) -> Self {
        Self { descriptor }
    }
}

#[async_trait]
impl OperationCodec for OpenAiEmbeddingCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        ApiType::EmbeddingText
    }

    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        BTreeSet::from([ExecutionMode::Immediate])
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        let AiccCall::EmbeddingText(request) = &call.input.canonical_request else {
            return Err(ProtocolError::invalid_request(
                "OpenAI embeddings codec received the wrong canonical request",
            ));
        };
        require_parameter_subset(&call.input.resolved_parameters, &[], "embeddings")?;
        if request.items.is_empty() {
            return Err(ProtocolError::invalid_request(
                "OpenAI embeddings input must not be empty",
            ));
        }
        if request.chunking.is_some() || request.embedding_space_id.is_some() {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "OpenAI embeddings received an unsupported canonical transform",
            ));
        }
        call.context.ignore_unsupported_options(
            "OpenAI embeddings",
            &[("normalize", request.normalize == Some(false))],
        );
        if request
            .prefer_artifact
            .as_ref()
            .is_some_and(|value| match value {
                Value::Bool(_) => false,
                Value::String(mode) if mode == "auto" => false,
                _ => true,
            })
        {
            return Err(ProtocolError::invalid_request(
                "prefer_artifact must be true, false, or auto",
            ));
        }
        let input = request
            .items
            .iter()
            .map(|item| embedding_input(item, call))
            .collect::<ProtocolResultValue<Vec<_>>>()?;
        let mut body = Map::from_iter([
            ("model".to_string(), json!(provider_model_id(call)?)),
            ("input".to_string(), Value::Array(input)),
            ("encoding_format".to_string(), json!("float")),
        ]);
        insert_optional(&mut body, "dimensions", request.dimensions.map(Value::from));
        json_request(call, Method::POST, "embeddings", Value::Object(body))
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        ensure_success(&response)?;
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        let data = value.get("data").and_then(Value::as_array).ok_or_else(|| {
            ProtocolError::invalid_response("OpenAI embeddings response is missing data")
        })?;
        let model = required_string(&value, "model", "OpenAI embeddings response")?;
        let mut normalized = Vec::with_capacity(data.len());
        for item in data {
            let index = item.get("index").and_then(Value::as_u64).ok_or_else(|| {
                ProtocolError::invalid_response("OpenAI embedding index is invalid")
            })?;
            let embedding = item
                .get("embedding")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ProtocolError::invalid_response("OpenAI embedding vector is invalid")
                })?;
            if embedding.is_empty() || embedding.iter().any(|value| value.as_f64().is_none()) {
                return Err(ProtocolError::invalid_response(
                    "OpenAI embedding vector must contain finite numbers",
                ));
            }
            normalized.push(json!({
                "index": index,
                "id": null,
                "embedding": embedding,
                "embedding_space_id": format!(
                    "{model}:{}:cosine:normalized:v1",
                    embedding.len()
                )
            }));
        }
        Ok(ProtocolExecution::Immediate(ProtocolOutput {
            value: json!({"data": normalized}),
            usage: decode_embedding_usage(value.get("usage"))?,
            artifacts: Vec::new(),
        }))
    }
}

fn embedding_input(item: &EmbeddingTextItem, call: &CodecCall<'_>) -> ProtocolResultValue<Value> {
    match item {
        EmbeddingTextItem::Text { text, .. } => Ok(json!(text)),
        EmbeddingTextItem::Resource { resource, .. } => {
            let materialized = multipart_resource(resource, call.context, "embedding-input.txt")?;
            if !materialized.mime.starts_with("text/") && materialized.mime != "application/json" {
                return Err(ProtocolError::new(
                    ProtocolErrorKind::UnsupportedOperation,
                    "OpenAI text embeddings require a textual resource",
                ));
            }
            let text = std::str::from_utf8(&materialized.bytes).map_err(|_| {
                ProtocolError::invalid_request("embedding resource is not valid UTF-8")
            })?;
            Ok(json!(text))
        }
    }
}

fn decode_embedding_usage(value: Option<&Value>) -> ProtocolResultValue<Option<AiUsage>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let input_tokens = value
        .get("prompt_tokens")
        .or_else(|| value.get("input_tokens"))
        .and_then(Value::as_u64);
    let total_tokens = value.get("total_tokens").and_then(Value::as_u64);
    // An embedding generates no tokens; zero keeps token prices applicable.
    Ok(Some(AiUsage {
        input_tokens,
        output_tokens: Some(0),
        total_tokens,
        ..AiUsage::default()
    }))
}

#[derive(Clone)]
struct OpenAiImageCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl OpenAiImageCodec {
    fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl OperationCodec for OpenAiImageCodec {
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
        match (&call.input.canonical_request, self.api_type) {
            (AiccCall::ImagesGenerate(request), ApiType::ImageTextToImage) => {
                encode_image_generation(request, call)
            }
            (AiccCall::ImageToImage(request), ApiType::ImageImageToImage) => {
                encode_image_edit(request, None, call)
            }
            (AiccCall::ImageInpaint(request), ApiType::ImageInpaint) => {
                encode_image_inpaint(request, call)
            }
            _ => Err(ProtocolError::invalid_request(
                "OpenAI Images codec received the wrong canonical request",
            )),
        }
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        ensure_success(&response)?;
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        let images = decode_images(&value)?;
        let artifacts = images
            .iter()
            .enumerate()
            .map(|(index, image)| AiArtifact {
                name: format!("image-{index}"),
                resource: image.clone(),
                mime: resource_mime(image).map(str::to_string),
                metadata: None,
            })
            .collect();
        Ok(ProtocolExecution::Immediate(ProtocolOutput {
            value: json!({"images": images, "provider_states": []}),
            usage: Some(AiUsage {
                image_units: Some(images.len() as u64),
                request_units: Some(1),
                ..decode_usage(value.get("usage")).unwrap_or_default()
            }),
            artifacts,
        }))
    }
}

fn encode_image_generation(
    request: &TextToImageInvokeRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<HttpRequest> {
    require_parameter_subset(&call.input.resolved_parameters, &[], "Images generation")?;
    call.context.ignore_unsupported_options(
        "OpenAI Images generation",
        &[
            ("negative_prompt", request.negative_prompt.is_some()),
            ("aspect_ratio", request.aspect_ratio.is_some()),
            ("seed", request.seed.is_some()),
        ],
    );
    let mut body = Map::from_iter([
        ("model".to_string(), json!(provider_model_id(call)?)),
        ("prompt".to_string(), json!(request.prompt)),
    ]);
    insert_optional(&mut body, "n", request.n.map(Value::from));
    insert_optional(&mut body, "size", request.size.as_ref().map(|v| json!(v)));
    insert_optional(
        &mut body,
        "quality",
        request.quality.as_ref().map(|v| json!(v)),
    );
    insert_optional(&mut body, "style", request.style.as_ref().map(|v| json!(v)));
    if let Some(media_type) = request
        .output
        .as_ref()
        .and_then(|output| output.media_type.as_deref())
    {
        body.insert(
            "output_format".to_string(),
            json!(image_format(media_type)?),
        );
    }
    json_request(
        call,
        Method::POST,
        "images/generations",
        Value::Object(body),
    )
}

fn encode_image_edit(
    request: &ImageToImageRequest,
    mask: Option<&PublicResourceRef>,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<HttpRequest> {
    require_parameter_subset(&call.input.resolved_parameters, &[], "Images edit")?;
    if request.images.is_empty() {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "OpenAI Images edit requires images",
        ));
    }
    call.context.ignore_unsupported_options(
        "OpenAI Images edit",
        &[
            ("negative_prompt", request.negative_prompt.is_some()),
            ("aspect_ratio", request.aspect_ratio.is_some()),
            ("seed", request.seed.is_some()),
            ("strength", request.strength.is_some()),
        ],
    );
    let mut body = MultipartBody::new(32, call.context.limits.max_request_bytes)?;
    body.push(MultipartPart::bytes("model", provider_model_id(call)?))?;
    body.push(MultipartPart::bytes("prompt", request.prompt.clone()))?;
    if let Some(quality) = &request.quality {
        body.push(MultipartPart::bytes("quality", quality.clone()))?;
    }
    for (index, source) in request.images.iter().enumerate() {
        push_multipart_resource(
            &mut body,
            if request.images.len() == 1 {
                "image"
            } else {
                "image[]"
            },
            source,
            call.context,
            &format!("image-{index}.bin"),
        )?;
    }
    if let Some(mask) = mask {
        push_multipart_resource(&mut body, "mask", mask, call.context, "mask.png")?;
    }
    if let Some(output) = &request.output {
        if let Some(size) = &output.size {
            body.push(MultipartPart::bytes("size", size.clone()))?;
        }
        if let Some(media_type) = &output.media_type {
            body.push(MultipartPart::bytes(
                "output_format",
                image_format(media_type)?.as_bytes().to_vec(),
            ))?;
        }
    }
    multipart_request(call, Method::POST, "images/edits", body)
}

fn encode_image_inpaint(
    request: &ImageInpaintRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<HttpRequest> {
    use buckyos_api::MaskSemantics;
    if !matches!(
        request.mask_semantics,
        None | Some(MaskSemantics::AlphaZeroIsEditArea)
    ) {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "OpenAI Images mask requires alpha-zero edit semantics",
        ));
    }
    let synthetic = ImageToImageRequest {
        exact_model: request.exact_model.clone(),
        trace_id: request.trace_id.clone(),
        execution_mode: request.execution_mode,
        images: vec![request.image.clone()],
        prompt: request.prompt.clone(),
        negative_prompt: None,
        aspect_ratio: None,
        quality: None,
        seed: None,
        strength: None,
        output: request.output.clone(),
        idempotency_key: request.idempotency_key.clone(),
        task_options: request.task_options.clone(),
    };
    encode_image_edit(&synthetic, Some(&request.mask), call)
}

fn push_multipart_resource(
    body: &mut MultipartBody,
    name: &str,
    source: &PublicResourceRef,
    context: &super::CodecContext,
    default_name: &str,
) -> ProtocolResultValue<()> {
    let resource = multipart_resource(source, context, default_name)?;
    body.push(MultipartPart::file(
        name,
        resource.bytes,
        resource
            .file_name
            .unwrap_or_else(|| default_name.to_string()),
        resource.mime,
    ))
}

fn multipart_request(
    call: &CodecCall<'_>,
    method: Method,
    path: &str,
    body: MultipartBody,
) -> ProtocolResultValue<HttpRequest> {
    call.context.validate()?;
    let mut request = HttpRequest::new(method, endpoint(&call.context.base_url, path)?);
    request.body = HttpBody::Multipart(body);
    finish_request(&mut request, call.context)
}

fn multipart_request_context(
    context: &super::CodecContext,
    method: Method,
    path: &str,
    body: MultipartBody,
) -> ProtocolResultValue<HttpRequest> {
    context.validate()?;
    let mut request = HttpRequest::new(method, endpoint(&context.base_url, path)?);
    request.body = HttpBody::Multipart(body);
    finish_request(&mut request, context)
}

fn decode_images(value: &Value) -> ProtocolResultValue<Vec<PublicResourceRef>> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| ProtocolError::invalid_response("OpenAI Images response is missing data"))?;
    if data.is_empty() {
        return Err(ProtocolError::invalid_response(
            "OpenAI Images response contains no images",
        ));
    }
    data.iter()
        .map(|item| {
            if let Some(encoded) = item.get("b64_json").and_then(Value::as_str) {
                STANDARD.decode(encoded).map_err(|_| {
                    ProtocolError::invalid_response("OpenAI image contains invalid base64")
                })?;
                let mime = item
                    .get("output_format")
                    .and_then(Value::as_str)
                    .map(image_mime)
                    .transpose()?
                    .unwrap_or("image/png");
                Ok(PublicResourceRef::base64(
                    mime.to_string(),
                    encoded.to_string(),
                ))
            } else if let Some(url) = item.get("url").and_then(Value::as_str) {
                Ok(PublicResourceRef::url(url.to_string(), None))
            } else {
                Err(ProtocolError::invalid_response(
                    "OpenAI image result has neither b64_json nor url",
                ))
            }
        })
        .collect()
}

fn resource_mime(resource: &PublicResourceRef) -> Option<&str> {
    match resource {
        PublicResourceRef::Base64 { mime, .. } => Some(mime),
        PublicResourceRef::Url { mime_hint, .. } => mime_hint.as_deref(),
        PublicResourceRef::NamedObject { .. } => None,
    }
}

#[derive(Clone)]
struct OpenAiAudioCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl OpenAiAudioCodec {
    fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl OperationCodec for OpenAiAudioCodec {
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
        match (&call.input.canonical_request, self.api_type) {
            (AiccCall::AudioTextToSpeech(request), ApiType::AudioTextToSpeech) => {
                encode_audio_speech(request, call)
            }
            (AiccCall::AudioSpeechRecognition(request), ApiType::AudioSpeechRecognition) => {
                encode_audio_transcription(request, call)
            }
            _ => Err(ProtocolError::invalid_request(
                "OpenAI Audio codec received the wrong canonical request",
            )),
        }
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        ensure_success(&response)?;
        match self.api_type {
            ApiType::AudioTextToSpeech => decode_audio_speech(response),
            ApiType::AudioSpeechRecognition => decode_audio_transcription(response),
            _ => Err(ProtocolError::invalid_response(
                "OpenAI Audio codec has an invalid API type",
            )),
        }
    }
}

fn encode_audio_speech(
    request: &AudioTextToSpeechRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<HttpRequest> {
    require_parameter_subset(
        &call.input.resolved_parameters,
        &["voice", "instructions"],
        "speech",
    )?;
    let voice = call
        .input
        .resolved_parameters
        .get("voice")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "OpenAI speech requires a resolved provider voice",
            )
        })?;
    let mut body = Map::from_iter([
        ("model".to_string(), json!(provider_model_id(call)?)),
        ("input".to_string(), json!(request.text)),
        ("voice".to_string(), json!(voice)),
    ]);
    insert_optional(&mut body, "speed", request.speed.map(Value::from));
    if let Some(instructions) = call.input.resolved_parameters.get("instructions") {
        if !instructions.is_string() {
            return Err(ProtocolError::invalid_request(
                "resolved OpenAI speech instructions must be a string",
            ));
        }
        body.insert("instructions".to_string(), instructions.clone());
    }
    if let Some(output) = &request.output {
        if output.sample_rate.is_some() {
            return Err(ProtocolError::new(
                ProtocolErrorKind::UnsupportedOperation,
                "OpenAI speech does not accept an arbitrary sample rate",
            ));
        }
        if let Some(media_type) = &output.media_type {
            body.insert(
                "response_format".to_string(),
                json!(audio_format(media_type)?),
            );
        }
    }
    json_request(call, Method::POST, "audio/speech", Value::Object(body))
}

pub(super) fn decode_audio_speech(response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
    if response.body.is_empty() {
        return Err(ProtocolError::invalid_response(
            "OpenAI speech response is empty",
        ));
    }
    let mime = response
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or("audio/mpeg")
        .to_string();
    if !mime.to_ascii_lowercase().starts_with("audio/") {
        return Err(ProtocolError::invalid_response(
            "OpenAI speech response has an invalid content type",
        )
        .with_request_id(Some(response.request_id)));
    }
    let resource = PublicResourceRef::base64(mime.clone(), STANDARD.encode(&response.body));
    Ok(ProtocolExecution::Immediate(ProtocolOutput {
        value: json!({"audio": resource}),
        usage: Some(AiUsage::request_units(1)),
        artifacts: vec![AiArtifact {
            name: "speech".to_string(),
            resource,
            mime: Some(mime),
            metadata: None,
        }],
    }))
}

fn encode_audio_transcription(
    request: &AudioSpeechRecognitionRequest,
    call: &CodecCall<'_>,
) -> ProtocolResultValue<HttpRequest> {
    require_parameter_subset(&call.input.resolved_parameters, &[], "transcription")?;
    if request.diarization == Some(true) && request.timestamps.is_some() {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "OpenAI diarized transcription does not support timestamp granularities",
        ));
    }
    if request
        .output_formats
        .as_ref()
        .is_some_and(|formats| formats.iter().any(|format| format != "json"))
    {
        return Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "OpenAI transcription codec only exposes its canonical JSON result",
        ));
    }
    let mut resource = call.context.materialized_resource(&request.audio)?.clone();
    if resource.file_name.is_none() {
        resource.file_name = Some(default_audio_input_file_name(&resource.mime).to_string());
    }
    let mut body = MultipartBody::new(16, call.context.limits.max_request_bytes)?;
    body.push(MultipartPart::file(
        "file",
        resource.bytes,
        resource
            .file_name
            .unwrap_or_else(|| "audio-input.bin".to_string()),
        resource.mime,
    ))?;
    body.push(MultipartPart::bytes("model", provider_model_id(call)?))?;
    if let Some(language) = &request.language {
        body.push(MultipartPart::bytes("language", language.clone()))?;
    }
    let response_format = if request.diarization == Some(true) {
        "diarized_json"
    } else if request.timestamps.is_some() {
        "verbose_json"
    } else {
        "json"
    };
    body.push(MultipartPart::bytes("response_format", response_format))?;
    if request.diarization == Some(true) {
        body.push(MultipartPart::bytes("chunking_strategy", "auto"))?;
    }
    if let Some(timestamps) = &request.timestamps {
        let granularities = match timestamps.as_str() {
            "segment" => vec!["segment"],
            "word" => vec!["word"],
            "both" => vec!["segment", "word"],
            _ => {
                return Err(ProtocolError::invalid_request(
                    "OpenAI transcription timestamps must be segment, word, or both",
                ));
            }
        };
        for granularity in granularities {
            body.push(MultipartPart::bytes(
                "timestamp_granularities[]",
                granularity,
            ))?;
        }
    }
    multipart_request(call, Method::POST, "audio/transcriptions", body)
}

pub(super) fn default_audio_input_file_name(mime: &str) -> &'static str {
    match mime.split(';').next().unwrap_or(mime).trim() {
        "audio/mpeg" | "audio/mp3" => "audio-input.mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "audio-input.wav",
        "audio/mp4" | "audio/x-m4a" => "audio-input.m4a",
        "audio/ogg" => "audio-input.ogg",
        "audio/flac" | "audio/x-flac" => "audio-input.flac",
        "audio/webm" => "audio-input.webm",
        _ => "audio-input.bin",
    }
}

fn decode_audio_transcription(response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
    let value: Value = response.json(DEFAULT_MAX_RESPONSE_BYTES)?;
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::invalid_response("OpenAI transcription is missing text"))?;
    let segments = value
        .get("segments")
        .and_then(Value::as_array)
        .map(|segments| {
            segments
                .iter()
                .enumerate()
                .map(|(index, segment)| {
                    Ok(json!({
                        "id": segment.get("id").map(value_string).unwrap_or_else(|| index.to_string()),
                        "start_seconds": segment.get("start").and_then(Value::as_f64).unwrap_or(0.0),
                        "end_seconds": segment.get("end").and_then(Value::as_f64).unwrap_or(0.0),
                        "text": segment.get("text").and_then(Value::as_str).unwrap_or(""),
                        "speaker": segment.get("speaker").cloned().unwrap_or(Value::Null),
                        "confidence": segment.get("confidence").cloned().unwrap_or(Value::Null)
                    }))
                })
                .collect::<ProtocolResultValue<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();
    let mut usage = match value
        .get("usage")
        .and_then(|usage| usage.get("type"))
        .and_then(Value::as_str)
    {
        Some("tokens") => decode_usage(value.get("usage")).map(|mut usage| {
            usage.audio_input_tokens = usage.audio_input_tokens.or_else(|| {
                value
                    .pointer("/usage/input_token_details/audio_tokens")
                    .and_then(Value::as_u64)
            });
            usage
        }),
        Some("duration") => Some(AiUsage {
            audio_seconds: value
                .pointer("/usage/seconds")
                .and_then(Value::as_f64)
                .filter(|seconds| seconds.is_finite() && *seconds >= 0.0),
            ..AiUsage::request_units(1)
        }),
        Some(_) => None,
        // OpenRouter answers with a flat usage object — `seconds`,
        // `input_tokens`, `output_tokens`, `total_tokens`, `cost` — and no
        // `type` discriminator. Decoding by field presence keeps the OpenAI
        // shapes working and stops the flat shape settling as `unknown`.
        None => flat_transcription_usage(&value),
    };
    // `duration` of the verbose and diarized forms is the input audio length;
    // seconds the usage reports are what was billed and win.
    if let Some(duration) = value
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
    {
        let usage = usage.get_or_insert_with(|| AiUsage::request_units(1));
        usage.audio_seconds = usage.audio_seconds.or(Some(duration));
    }
    Ok(ProtocolExecution::Immediate(ProtocolOutput {
        value: json!({
            "text": text,
            "segments": segments,
            "artifacts": {},
            "diagnostic": {
                "language": value.get("language"),
                "duration": value.get("duration")
            }
        }),
        usage,
        artifacts: Vec::new(),
    }))
}

fn flat_transcription_usage(value: &Value) -> Option<AiUsage> {
    const FIELDS: &[&str] = &[
        "seconds",
        "input_tokens",
        "output_tokens",
        "total_tokens",
        "cost",
    ];
    let raw = value.get("usage").filter(|raw| raw.is_object())?;
    if !FIELDS.iter().any(|field| raw.get(*field).is_some()) {
        return None;
    }
    let mut usage = decode_usage(Some(raw))?;
    usage.audio_seconds = raw
        .get("seconds")
        .and_then(Value::as_f64)
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .or(usage.audio_seconds);
    Some(usage)
}

fn value_string(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        other => other.to_string(),
    }
}

pub(super) fn audio_format(media_type: &str) -> ProtocolResultValue<&'static str> {
    match media_type {
        "audio/mpeg" => Ok("mp3"),
        "audio/opus" => Ok("opus"),
        "audio/aac" => Ok("aac"),
        "audio/flac" => Ok("flac"),
        "audio/wav" | "audio/x-wav" => Ok("wav"),
        "audio/pcm" | "audio/L16" => Ok("pcm"),
        _ => Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "OpenAI speech does not support the requested media type",
        )),
    }
}

pub(super) fn background_responses_registration() -> (OperationDescriptor, Vec<Arc<dyn NativeTaskCodec>>) {
    let api_types = [ApiType::VisionOcr, ApiType::ImageTextToImage, ApiType::ImageImageToImage];
    let descriptor = operation(OPENAI_RESPONSES_BACKGROUND_OPERATION_ID,
        api_types.into_iter().map(|api_type| binding(api_type, [ExecutionMode::NativeTask],
            [if api_type == ApiType::VisionOcr { buckyos_api::features::VISION } else { "image_generation" }]).explicit_only()).collect(), true);
    let codecs = api_types.into_iter().map(|api_type| Arc::new(OpenAiBackgroundResponsesCodec {
        descriptor:descriptor.clone(),api_type,
    }) as Arc<dyn NativeTaskCodec>).collect();
    (descriptor, codecs)
}

fn validate_response_id(id: &str) -> ProtocolResultValue<()> {
    if id.is_empty() || id.len() > 8192 || !id.bytes().all(|byte|
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'=')) {
        return Err(ProtocolError::invalid_response("invalid background response ID"));
    }
    Ok(())
}

#[derive(Clone)]
struct OpenAiBackgroundResponsesCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

#[async_trait]
impl NativeTaskCodec for OpenAiBackgroundResponsesCodec {
    fn descriptor(&self) -> &OperationDescriptor { &self.descriptor }
    fn api_type(&self) -> ApiType { self.api_type }
    fn operations(&self) -> BTreeSet<NativeTaskOperation> {
        BTreeSet::from([NativeTaskOperation::Submit, NativeTaskOperation::Status,
            NativeTaskOperation::Result, NativeTaskOperation::Cancel])
    }
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::UrlOrBytes
    }
    fn encode_native(&self, input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest> {
        if input.operation == NativeTaskOperation::Submit {
            let codec_input = input.codec_input.ok_or_else(|| ProtocolError::invalid_request("background response requires input"))?;
            let call = CodecCall { api_type: self.api_type, input: codec_input, context: input.context };
            let mut body = match &codec_input.canonical_request {
                AiccCall::VisionOcr(request) => encode_responses_ocr(request, &call)?,
                AiccCall::ImagesGenerate(request) => encode_responses_image_generate(request, &call)?,
                AiccCall::ImageToImage(request) => encode_responses_image_edit(request, &call)?,
                _ => return Err(ProtocolError::invalid_request("unsupported background response input")),
            };
            body["background"] = json!(true);
            body["stream"] = json!(false);
            return json_request(&call, Method::POST, "responses", body);
        }
        let id = input.remote_task_id.ok_or_else(|| ProtocolError::invalid_request("background response ID is missing"))?;
        validate_response_id(id)?;
        let (method, suffix) = if input.operation == NativeTaskOperation::Cancel {
            (Method::POST, "/cancel")
        } else { (Method::GET, "") };
        let mut request = HttpRequest::new(method, endpoint(&input.context.base_url, &format!("responses/{id}{suffix}"))?);
        finish_request(&mut request, input.context)
    }
    async fn decode_native(&self, operation: NativeTaskOperation, response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
        ensure_success(&response)?;
        let value: Value = response.json(self.descriptor.max_response_bytes)?;
        let state = match value.get("status").and_then(Value::as_str) {
            Some("queued") => NativeTaskState::Queued,
            Some("in_progress") => NativeTaskState::Running,
            Some("completed") => NativeTaskState::Succeeded,
            Some("cancelled") => NativeTaskState::Cancelled,
            Some("failed" | "incomplete") => return Err(response_failure(&value)),
            _ => return Err(ProtocolError::invalid_response("unknown background response status")),
        };
        match operation {
            NativeTaskOperation::Submit => {
                if value.get("background").and_then(Value::as_bool) != Some(true) {
                    return Err(ProtocolError::new(ProtocolErrorKind::UnsupportedOperation,
                        "Provider did not accept Responses background execution"));
                }
                let id = required_string(&value, "id", "background response")?;
                validate_response_id(&id)?;
                let mut handle = NativeTaskHandle::new(id)?;
                handle.state = if state == NativeTaskState::Succeeded { NativeTaskState::Running } else { state };
                handle.cancel_supported = true;
                handle.poll_after = response.retry_after.or(Some(Duration::from_secs(1)));
                Ok(NativeTaskOutput::Submitted(handle))
            }
            NativeTaskOperation::Status => Ok(NativeTaskOutput::Status {
                state, retry_after: response.retry_after.or(Some(Duration::from_secs(1))),
                result_ref: None, result_usage: None, result_artifacts: BTreeMap::new(),
            }),
            NativeTaskOperation::Result if state == NativeTaskState::Succeeded => Ok(NativeTaskOutput::Result(
                normalize_responses_api_output(decode_response_object(&value)?, self.api_type))),
            NativeTaskOperation::Result => Err(ProtocolError::invalid_response("background response is not completed")),
            NativeTaskOperation::Cancel => Ok(NativeTaskOutput::Cancelled { accepted: state == NativeTaskState::Cancelled }),
        }
    }
}

#[derive(Clone)]
struct OpenAiVideoCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

impl OpenAiVideoCodec {
    fn new(descriptor: OperationDescriptor, api_type: ApiType) -> Self {
        Self {
            descriptor,
            api_type,
        }
    }
}

#[async_trait]
impl NativeTaskCodec for OpenAiVideoCodec {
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

    fn encode_native(&self, input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest> {
        match input.operation {
            NativeTaskOperation::Submit => encode_video_submit(input, self.api_type),
            NativeTaskOperation::Status => native_request(input, Method::GET, ""),
            NativeTaskOperation::Result => native_request(input, Method::GET, "/content"),
            NativeTaskOperation::Cancel => native_request(input, Method::DELETE, ""),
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
            NativeTaskOperation::Cancel => decode_video_cancel(response),
        }
    }
}

/// `POST /videos/extensions`: continues a completed video, identified by the
/// Provider's video ID, for `seconds` more; the source keeps its resolution.
fn encode_video_extension(
    request: &buckyos_api::VideoExtendRequest,
    input: &NativeTaskInput<'_>,
) -> ProtocolResultValue<HttpRequest> {
    let resource = input.context.materialized_resource(&request.video)?;
    let id = resource
        .provider_artifact_id
        .as_deref()
        .or(request.continuation_handle.as_deref())
        .filter(|id| !id.is_empty() && id.len() <= 2048 && !id.chars().any(char::is_control))
        .ok_or_else(|| {
            ProtocolError::invalid_request(
                "OpenAI video extension requires a source video ID or explicit continuation handle",
            )
        })?;
    if resource.provider_artifact_id.is_some()
        && request
            .continuation_handle
            .as_deref()
            .is_some_and(|handle| handle != id)
    {
        return Err(ProtocolError::invalid_request(
            "OpenAI video continuation handle must match the source artifact",
        ));
    }
    if request.resolution.is_some() {
        return Err(video_unsupported(
            "OpenAI video extension inherits the source resolution",
        ));
    }
    let mut body = json!({"video": {"id": id}, "prompt": request.prompt});
    if let Some(seconds) = request.duration_seconds {
        if !seconds.is_finite() || seconds <= 0.0 || seconds.fract() != 0.0 {
            return Err(ProtocolError::invalid_request(
                "OpenAI video extension duration must be a positive whole number of seconds",
            ));
        }
        body["seconds"] = json!(format!("{seconds:.0}"));
    }
    let mut http_request = HttpRequest::new(
        Method::POST,
        endpoint(&input.context.base_url, "videos/extensions")?,
    );
    http_request.body = HttpBody::Json(body);
    finish_request(&mut http_request, input.context)
}

fn encode_video_submit(
    input: &NativeTaskInput<'_>,
    api_type: ApiType,
) -> ProtocolResultValue<HttpRequest> {
    let codec_input = input.codec_input.ok_or_else(|| {
        ProtocolError::invalid_request("OpenAI video submit requires a canonical request")
    })?;
    require_video_parameters(input.resolved_parameters, "OpenAI", &[])?;
    if let (AiccCall::VideoEdit(request), ApiType::VideoEdit) =
        (&codec_input.canonical_request, api_type)
    {
        if request
            .output
            .as_ref()
            .is_some_and(|output| !output.is_empty())
        {
            return Err(video_unsupported(
                "OpenAI video editing keeps the source format; output options are not accepted",
            ));
        }
        let resource = input.context.materialized_resource(&request.video)?;
        if let Some(artifact_id) = &resource.provider_artifact_id {
            let mut http_request = HttpRequest::new(
                Method::POST,
                endpoint(&input.context.base_url, "videos/edits")?,
            );
            http_request.body = HttpBody::Json(json!({
                "video": {"id": artifact_id},
                "prompt": request.prompt,
            }));
            return finish_request(&mut http_request, input.context);
        }
        let mut body = MultipartBody::new(16, input.context.limits.max_request_bytes)?;
        body.push(MultipartPart::file(
            "video",
            resource.bytes.clone(),
            resource
                .file_name
                .clone()
                .unwrap_or_else(|| "source-video.mp4".to_string()),
            resource.mime.clone(),
        ))?;
        // The edit body is the source video and the prompt only; the job
        // keeps the source video's model.
        body.push(MultipartPart::bytes("prompt", request.prompt.clone()))?;
        return multipart_request_context(input.context, Method::POST, "videos/edits", body);
    }
    if let (AiccCall::VideoExtend(request), ApiType::VideoExtend) =
        (&codec_input.canonical_request, api_type)
    {
        return encode_video_extension(request, input);
    }
    if api_type != ApiType::VideoGenerate {
        return Err(ProtocolError::invalid_request(
            "OpenAI video codec received the wrong canonical request",
        ));
    }
    let (request, plan) = video_generate_input(codec_input)?;
    if plan.negative_prompt.is_some()
        || plan.seed.is_some()
        || plan.fps.is_some()
        || plan.generate_audio.is_some()
        || plan.resolution.is_some()
    {
        return Err(video_unsupported(
            "OpenAI video generation only takes a prompt, a start frame, seconds and an exact size",
        ));
    }
    let prompt = plan
        .submitted_prompt
        .clone()
        .filter(|prompt| !prompt.trim().is_empty())
        .ok_or_else(|| ProtocolError::invalid_request("OpenAI video generation needs a prompt"))?;
    let model = required_parameter(input.resolved_parameters, "provider_model_id")?;
    let mut body = MultipartBody::new(16, input.context.limits.max_request_bytes)?;
    body.push(MultipartPart::bytes("model", model))?;
    body.push(MultipartPart::bytes("prompt", prompt))?;
    if let Some(seconds) = video_whole_seconds(&plan)? {
        body.push(MultipartPart::bytes("seconds", seconds.to_string()))?;
    }
    if let Some(size) = plan.size {
        body.push(MultipartPart::bytes(
            "size",
            format!("{}x{}", size.width, size.height),
        ))?;
    }
    for planned in &plan.inputs {
        if (planned.kind, planned.position)
            != (VideoConditionKind::Keyframe, Some(KeyframePosition::Start))
        {
            return Err(video_unsupported(
                "OpenAI video generation only takes a start keyframe",
            ));
        }
        let resource = multipart_resource(
            planned_resource(request, planned)?,
            input.context,
            "input-reference.bin",
        )?;
        body.push(MultipartPart::file(
            "input_reference",
            resource.bytes,
            resource
                .file_name
                .unwrap_or_else(|| "input-reference.bin".to_string()),
            resource.mime,
        ))?;
    }
    multipart_request_context(input.context, Method::POST, "videos", body)
}

fn native_request(
    input: &NativeTaskInput<'_>,
    method: Method,
    suffix: &str,
) -> ProtocolResultValue<HttpRequest> {
    let remote_task_id = input.remote_task_id.ok_or_else(|| {
        ProtocolError::invalid_request("OpenAI video lifecycle requires a task ID")
    })?;
    validate_path_id(remote_task_id)?;
    let mut request = HttpRequest::new(
        method,
        endpoint(
            &input.context.base_url,
            &format!("videos/{remote_task_id}{suffix}"),
        )?,
    );
    finish_request(&mut request, input.context)
}

fn validate_path_id(value: &str) -> ProtocolResultValue<()> {
    if value.is_empty()
        || value.len() > 256
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(ProtocolError::invalid_request(
            "OpenAI video task ID contains invalid path characters",
        ));
    }
    Ok(())
}

fn decode_video_submit(response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
    let value: Value = response.json(DEFAULT_MAX_RESPONSE_BYTES)?;
    let id = required_string(&value, "id", "OpenAI video job")?;
    let mut handle = NativeTaskHandle::new(id)?;
    handle.state = decode_video_state(&value)?;
    handle.poll_after = response.retry_after.or(Some(Duration::from_secs(1)));
    handle.cancel_supported = true;
    handle.result_artifacts.insert(
        "video".to_string(),
        ProviderArtifactRef::new(handle.remote_task_id.clone(), video_expires_at_ms(&value)?),
    );
    Ok(NativeTaskOutput::Submitted(handle))
}

fn decode_video_status(response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
    let value: Value = response.json(DEFAULT_MAX_RESPONSE_BYTES)?;
    let state = decode_video_state(&value)?;
    if state == NativeTaskState::Failed {
        return Err(openai_video_job_error(&value));
    }
    let artifact_id = required_string(&value, "id", "OpenAI video job")?;
    Ok(NativeTaskOutput::Status {
        result_usage: Some(AiUsage {
            video_seconds: value
                .get("seconds")
                .and_then(|value| value.as_f64().or_else(|| value.as_str()?.parse().ok())),
            ..AiUsage::request_units(1)
        }),
        state,
        retry_after: response.retry_after.or(Some(Duration::from_secs(1))),
        result_ref: None,
        result_artifacts: BTreeMap::from([(
            "video".to_string(),
            ProviderArtifactRef::new(artifact_id, video_expires_at_ms(&value)?),
        )]),
    })
}

fn openai_video_job_error(value: &Value) -> ProtocolError {
    let error = value.get("error").filter(|value| !value.is_null());
    let provider_code = error
        .and_then(|error| error.get("code"))
        .and_then(|value| match value {
            Value::String(value) => Some(value.clone()),
            Value::Number(value) => Some(value.to_string()),
            _ => None,
        });
    let message = error
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .filter(|message| !message.trim().is_empty())
        .unwrap_or("OpenAI video job failed");
    let label = provider_code.as_deref().unwrap_or("video_job_failed");
    let misalignment = error
        .and_then(|error| error.get("misalignment"))
        .filter(|misalignment| !misalignment.is_null())
        .map(|misalignment| match misalignment {
            Value::String(misalignment) => misalignment.clone(),
            misalignment => misalignment.to_string(),
        })
        .filter(|misalignment| !misalignment.trim().is_empty());
    let message = match misalignment {
        Some(misalignment) => format!("OpenAI {label}: {message} (misalignment: {misalignment})"),
        None => format!("OpenAI {label}: {message}"),
    };
    ProtocolError::new(ProtocolErrorKind::ProviderRejected, message)
        .with_provider_code(provider_code)
}

fn video_expires_at_ms(value: &Value) -> ProtocolResultValue<Option<i64>> {
    if let Some(expires_at) = value.get("expires_at").filter(|value| !value.is_null()) {
        let seconds = expires_at.as_i64().ok_or_else(|| {
            ProtocolError::invalid_response("OpenAI video expires_at must be Unix seconds")
        })?;
        return unix_seconds_to_millis(seconds).map(Some);
    }
    let created_at = value
        .get("created_at")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64
        });
    let expires_at = created_at.checked_add(48 * 60 * 60).ok_or_else(|| {
        ProtocolError::invalid_response("OpenAI video fallback expiry is out of range")
    })?;
    unix_seconds_to_millis(expires_at).map(Some)
}

fn unix_seconds_to_millis(seconds: i64) -> ProtocolResultValue<i64> {
    if seconds < 0 {
        return Err(ProtocolError::invalid_response(
            "OpenAI video timestamp must not be negative",
        ));
    }
    seconds
        .checked_mul(1_000)
        .ok_or_else(|| ProtocolError::invalid_response("OpenAI video timestamp is out of range"))
}

fn decode_video_state(value: &Value) -> ProtocolResultValue<NativeTaskState> {
    match value.get("status").and_then(Value::as_str) {
        Some("queued") => Ok(NativeTaskState::Queued),
        Some("in_progress") | Some("processing") | Some("running") => Ok(NativeTaskState::Running),
        Some("completed") | Some("succeeded") => Ok(NativeTaskState::Succeeded),
        Some("failed") => Ok(NativeTaskState::Failed),
        Some("cancelled") | Some("canceled") | Some("deleted") => Ok(NativeTaskState::Cancelled),
        _ => Err(ProtocolError::invalid_response(
            "OpenAI video job contains an unknown status",
        )),
    }
}

fn decode_video_result(response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
    if response.body.is_empty() {
        return Err(ProtocolError::invalid_response(
            "OpenAI video content is empty",
        ));
    }
    let mime = response
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or("video/mp4")
        .to_string();
    let resource = PublicResourceRef::base64(mime.clone(), STANDARD.encode(response.body));
    Ok(NativeTaskOutput::Result(super::video::video_output(
        vec![super::video::generated_video(
            resource,
            Some(mime),
            Default::default(),
        )],
        AiUsage::request_units(1),
    )?))
}

fn decode_video_cancel(response: HttpResponse) -> ProtocolResultValue<NativeTaskOutput> {
    let value: Value = response.json(DEFAULT_MAX_RESPONSE_BYTES)?;
    let accepted = value
        .get("deleted")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            value
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|status| matches!(status, "cancelled" | "canceled" | "deleted"))
        });
    Ok(NativeTaskOutput::Cancelled { accepted })
}

#[cfg(test)]
#[path = "openai_responses_tests.rs"]
mod tests;

#[cfg(test)]
mod billing_usage_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn normalized_usage_settles_with_cache_and_thinking_dimensions() {
        let wire = json!({"input_tokens":150,"output_tokens":40,"total_tokens":190,"input_tokens_details":{"cached_tokens":20,"cache_write_tokens":30},"output_tokens_details":{"reasoning_tokens":10}});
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
        assert!((pinned.completion_cost(&usage).unwrap().amount - 0.0003395).abs() < 1e-12);
    }
}

#[cfg(test)]
mod review_cost_tests {
    use super::*;
    #[test]
    fn a_reported_cost_is_only_a_non_negative_number_and_never_a_settled_cost() {
        let usage = decode_usage(Some(&serde_json::json!({"cost":0.5}))).unwrap();
        assert_eq!(usage.reported_cost, Some(0.5));
        assert!(usage.cost.is_none());
        for value in [
            serde_json::json!({"cost":-1}),
            serde_json::json!({"cost":{"amount":1,"currency":"USD"}}),
        ] {
            let usage = decode_usage(Some(&value)).unwrap();
            assert!(usage.reported_cost.is_none() && usage.cost.is_none());
        }
    }
}
