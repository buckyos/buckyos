use super::*;
use crate::protocol::{CodecInput, CodecLimits, ProtocolContractHarness};
use crate::video::test_support::{channel_contract, model_contract, plan_parameters};
use crate::video::VideoMaterialFacts;
use buckyos_api::{
    AiMessage, EmbeddingMultimodalItem, VideoCondition, VideoGenerateRequest, VideoOutputSpec,
    VideoSize,
};
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderName};

#[test]
fn gemini_mp3_audio_is_audio_mpeg_after_the_adapter() {
    let mp3 = decode_resource(&json!({
        "mime_type": "audio/mp3; rate=44100; channels=1", "data": "SUQz"
    }))
    .unwrap();
    assert_eq!(
        mp3,
        ResourceRef::base64("audio/mpeg".to_string(), "SUQz".to_string())
    );
    let wav = decode_resource(&json!({"mime_type": "audio/wav", "data": "UklGRg=="})).unwrap();
    assert_eq!(
        wav,
        ResourceRef::base64("audio/wav".to_string(), "UklGRg==".to_string())
    );
}

fn context() -> CodecContext {
    CodecContext {
        state_namespace: None,
        base_url: "https://generativelanguage.googleapis.com".to_string(),
        state_coordinate: buckyos_api::ProviderStateCoordinate {
            provider_profile_id: "gemini".into(),
            adapter_type: "gemini-interactions".into(),
            origin_provider: "gemini".into(),
            origin_model: "test-model".into(),
        },
        credential: Some(gemini_api_key("secret://gemini", "top-secret").unwrap()),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(30),
            max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        },
    }
}

fn response(status: StatusCode, content_type: &str, value: Value) -> HttpResponse {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_str(content_type).unwrap());
    HttpResponse {
        status,
        headers,
        body: Bytes::from(serde_json::to_vec(&value).unwrap()),
        request_id: "request-1".to_string(),
        retry_after: None,
    }
}

fn completed_text() -> Value {
    json!({
        "id":"interaction-1",
        "object":"interaction",
        "status":"completed",
        "model":"gemini-test",
        "outputs":[{"type":"text","text":"hello"}],
        "usage":{"total_input_tokens":4,"total_output_tokens":3,"total_tokens":7}
    })
}

#[test]
fn descriptor_registers_frozen_operations_without_generate_content() {
    let (descriptor, registration) = gemini_interactions_adapter();
    assert_eq!(descriptor.protocol_adapter_id, GEMINI_ADAPTER_ID);
    assert_eq!(descriptor.operations.len(), 2);
    assert!(descriptor
        .operations
        .contains_key(GEMINI_INTERACTIONS_OPERATION_ID));
    assert!(descriptor
        .operations
        .contains_key(GEMINI_BACKGROUND_INTERACTIONS_OPERATION_ID));
    assert!(!format!("{descriptor:?}").contains("models."));
    let mut registry = super::super::CodecRegistry::default();
    registry.register_codecs(descriptor, registration).unwrap();
    registry
        .operation_descriptor(
            GEMINI_ADAPTER_ID,
            GEMINI_INTERACTIONS_OPERATION_ID,
            ApiType::AudioMusic,
        )
        .unwrap();
    registry
        .operation_descriptor(
            GEMINI_ADAPTER_ID,
            GEMINI_INTERACTIONS_OPERATION_ID,
            ApiType::VideoEdit,
        )
        .unwrap();
}

#[tokio::test]
async fn background_interaction_maps_submit_status_result_and_cancel() {
    let descriptor = gemini_interactions_adapter().0.operations
        [GEMINI_BACKGROUND_INTERACTIONS_OPERATION_ID]
        .clone();
    let codec = GeminiBackgroundInteractionCodec::new(descriptor, ApiType::Llm);
    let request = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "gemini-test@google",
            vec![AiMessage::text(AiRole::User, "hello")],
        )),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-4-argon"),
        )]),
    };
    let empty = BTreeMap::new();
    let ctx = context();
    let submit = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&request),
        resolved_parameters: &empty,
        context: &ctx,
    };
    let wire = codec.encode_native(&submit).unwrap();
    assert!(wire.url.ends_with("/v1beta/interactions"));
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON body")
    };
    assert_eq!(body["background"], true);
    assert_eq!(body["store"], true);
    assert!(body.get("stream").is_none());
    assert_eq!(codec.max_poll_duration(), Duration::from_secs(24 * 60 * 60));

    let NativeTaskOutput::Submitted(handle) = codec
        .decode_native(
            NativeTaskOperation::Submit,
            response(
                StatusCode::OK,
                "application/json",
                json!({"id":"interaction-1","status":"queued"}),
            ),
        )
        .await
        .unwrap()
    else {
        panic!("expected handle")
    };
    assert_eq!(handle.remote_task_id, "interaction-1");
    assert!(handle.cancel_supported);

    let lifecycle = NativeTaskInput {
        operation: NativeTaskOperation::Status,
        remote_task_id: Some("interaction-1"),
        codec_input: None,
        resolved_parameters: &empty,
        context: &ctx,
    };
    assert!(codec
        .encode_native(&lifecycle)
        .unwrap()
        .url
        .ends_with("/v1beta/interactions/interaction-1"));
    let NativeTaskOutput::Status { state, .. } = codec
        .decode_native(
            NativeTaskOperation::Status,
            response(
                StatusCode::OK,
                "application/json",
                json!({"id":"interaction-1","status":"completed","usage":{"total_tokens":7}}),
            ),
        )
        .await
        .unwrap()
    else {
        panic!("expected status")
    };
    assert_eq!(state, NativeTaskState::Succeeded);

    let NativeTaskOutput::Result(output) = codec
        .decode_native(
            NativeTaskOperation::Result,
            response(StatusCode::OK, "application/json", completed_text()),
        )
        .await
        .unwrap()
    else {
        panic!("expected result")
    };
    assert_eq!(output.value["message"]["content"][0]["text"], "hello");

    let cancel = NativeTaskInput {
        operation: NativeTaskOperation::Cancel,
        ..lifecycle
    };
    assert!(codec
        .encode_native(&cancel)
        .unwrap()
        .url
        .ends_with("/v1beta/interactions/interaction-1/cancel"));
}

#[test]
fn interaction_request_maps_messages_tools_and_redacts_auth() {
    let (descriptor, registration) = gemini_interactions_adapter();
    let mut registry = super::super::CodecRegistry::default();
    registry.register_codecs(descriptor, registration).unwrap();
    let mut request = LlmChatInvokeRequest::new(
        "gemini-test@google",
        vec![
            AiMessage::text(AiRole::System, "be concise"),
            AiMessage::text(AiRole::User, "hello"),
            AiMessage::new(
                AiRole::Assistant,
                vec![
                    AiContent::Text {
                        text: "checking".to_string(),
                    },
                    AiContent::ToolUse {
                        call_id: "call-1".to_string(),
                        name: "weather".to_string(),
                        args: std::collections::HashMap::from([(
                            "city".to_string(),
                            json!("Paris"),
                        )]),
                    },
                ],
            ),
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::ToolResult {
                    call_id: "call-1".to_string(),
                    content: vec![AiToolResultContent::text("sunny")],
                    is_error: false,
                }],
            ),
        ],
    );
    request.max_output_tokens = Some(64);
    request.execution_mode = AiccExecutionMode::Stream;
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let wire = registry
        .encode(
            GEMINI_ADAPTER_ID,
            GEMINI_INTERACTIONS_OPERATION_ID,
            ApiType::Llm,
            &input,
            &context(),
        )
        .unwrap();
    assert_eq!(
        wire.url,
        "https://generativelanguage.googleapis.com/v1beta/interactions"
    );
    let HttpBody::Json(body) = &wire.body else {
        panic!("expected JSON body")
    };
    assert_eq!(body["model"], "gemini-test");
    assert_eq!(body["system_instruction"], "be concise");
    assert_eq!(body["generation_config"]["max_output_tokens"], 64);
    assert_eq!(body["stream"], true);
    assert_eq!(body["input"][1]["type"], "model_output");
    // History AICC did not record has no signature: the stand-in goes first.
    assert_eq!(
        body["input"][2],
        json!({"type":"thought","signature":"skip_thought_signature_validator"})
    );
    assert_eq!(body["input"][3]["type"], "function_call");
    assert_eq!(body["input"][4]["call_id"], "call-1");
    assert_eq!(body["input"][4]["name"], "weather");
    assert!(body["input"][4].get("id").is_none());
    assert!(body.get("execution_mode").is_none());
    let golden = ProtocolContractHarness::default()
        .redact_header(HeaderName::from_static("x-goog-api-key"))
        .request(&wire)
        .unwrap();
    assert_eq!(golden.headers["x-goog-api-key"], "[REDACTED]");
    assert!(!format!("{wire:?}").contains("top-secret"));
}

#[test]
fn interaction_keeps_a_real_signature_and_adds_no_stand_in() {
    let tool_use = |id: &str| AiContent::ToolUse {
        call_id: id.to_string(),
        name: "weather".to_string(),
        args: std::collections::HashMap::from([("city".to_string(), json!("Paris"))]),
    };
    let tool_result = |id: &str| {
        AiMessage::new(
            AiRole::Tool,
            vec![AiContent::ToolResult {
                call_id: id.to_string(),
                content: vec![AiToolResultContent::text("sunny")],
                is_error: false,
            }],
        )
    };
    let request = LlmChatInvokeRequest::new(
        "gemini-test@google",
        vec![
            AiMessage::text(AiRole::User, "hello"),
            AiMessage::new(
                AiRole::Assistant,
                vec![
                    AiContent::Thinking {
                        source: buckyos_api::ProviderStateCoordinate::unbound(),
                        summary: None,
                        text: None,
                        provider_metadata: Some(json!({"signature":"real-sig"})),
                    },
                    tool_use("call-1"),
                    tool_use("call-2"),
                ],
            ),
            tool_result("call-1"),
            tool_result("call-2"),
        ],
    );
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let value = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap();
    let types = value["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["type"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        types,
        [
            "user_input",
            "thought",
            "function_call",
            "function_call",
            "function_result",
            "function_result"
        ]
    );
    assert_eq!(value["input"][1]["signature"], "real-sig");
}

#[test]
fn interaction_uses_official_structured_output_and_image_fields() {
    let mut request = LlmChatInvokeRequest::new(
        "ignored@google",
        vec![AiMessage::text(AiRole::User, "return JSON")],
    );
    request.response_format = Some(buckyos_api::LlmResponseFormat::json_schema(
        Some("answer".to_string()),
        json!({"type":"object"}),
        Some(true),
    ));
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let value = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap();
    assert_eq!(value["response_format"]["type"], "text");
    assert_eq!(value["response_format"]["mime_type"], "application/json");
    assert_eq!(value["response_format"]["schema"]["type"], "object");

    let mut image = TextToImageInvokeRequest::new("ignored@google", "draw a square");
    image.aspect_ratio = Some("1:1".to_string());
    image.seed = Some(7);
    let input = CodecInput {
        canonical_request: AiccCall::ImagesGenerate(image),
        resolved_parameters: BTreeMap::from([
            (
                "provider_model_id".to_string(),
                json!("gemini-3.1-flash-image"),
            ),
            ("web_search".to_string(), json!(true)),
            (
                "generation_config".to_string(),
                json!({"seed": 7, "thinking_level": "high"}),
            ),
        ]),
    };
    let value = encode_interaction(
        &CodecCall {
            api_type: ApiType::ImageTextToImage,
            input: &input,
            context: &context(),
        },
        ApiType::ImageTextToImage,
    )
    .unwrap();
    assert_eq!(value["response_format"]["aspect_ratio"], "1:1");
    assert_eq!(value["generation_config"]["seed"], 7);
    assert_eq!(value["generation_config"]["thinking_level"], "high");
    assert_eq!(value["tools"][0]["type"], "google_search");
    assert!(value["generation_config"].get("aspect_ratio").is_none());
}

#[test]
fn vision_detection_uses_official_schema_and_normalizes_boxes() {
    let request = VisionDetectRequest::new(
        "gemini-test@google",
        ResourceRef::base64("image/png".to_string(), STANDARD.encode(b"image")),
    );
    let input = CodecInput {
        canonical_request: AiccCall::VisionDetect(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let body = encode_interaction(
        &CodecCall {
            api_type: ApiType::VisionDetect,
            input: &input,
            context: &context(),
        },
        ApiType::VisionDetect,
    )
    .unwrap();
    assert_eq!(body["response_format"]["schema"]["required"][0], "boxes");
    assert_eq!(
        body["response_format"]["schema"]["properties"]["boxes"]["items"]["properties"]
            ["box_2d"]["items"]["type"],
        "integer"
    );
    let item = &body["response_format"]["schema"]["properties"]["boxes"]["items"];
    assert!(item["properties"].get("mask").is_none());
    assert_eq!(item["required"], json!(["box_2d", "label"]));

    let interaction = json!({
        "status": "completed",
        "steps": [{
            "type": "model_output",
            "content": [{"type": "text", "text": r#"{"boxes":[{"box_2d":[100,200,800,900],"mask":[[200,100],[900,100],[900,800]],"label":"marker"}]}"#}]
        }]
    });
    let output = normalize_interaction(&interaction, ApiType::VisionDetect).unwrap();
    assert_eq!(output.value["detections"][0]["label"], "marker");
    assert_eq!(output.value["detections"][0]["bbox"]["x"], 0.2);
    assert_eq!(output.value["detections"][0]["bbox"]["y"], 0.1);
    assert!(
        (output.value["detections"][0]["bbox"]["width"]
            .as_f64()
            .unwrap()
            - 0.7)
            .abs()
            < f64::EPSILON
    );
    assert!(
        (output.value["detections"][0]["bbox"]["height"]
            .as_f64()
            .unwrap()
            - 0.7)
            .abs()
            < f64::EPSILON
    );
}

#[test]
fn vision_segmentation_normalizes_official_polygon() {
    let request = VisionSegmentRequest::new(
        "gemini-test@google",
        ResourceRef::base64("image/png".to_string(), STANDARD.encode(b"image")),
        buckyos_api::SegmentationPrompt::Text {
            text: "marker".to_string(),
        },
    );
    let input = CodecInput {
        canonical_request: AiccCall::VisionSegment(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let body = encode_interaction(
        &CodecCall {
            api_type: ApiType::VisionSegment,
            input: &input,
            context: &context(),
        },
        ApiType::VisionSegment,
    )
    .unwrap();
    let item = &body["response_format"]["schema"]["properties"]["boxes"]["items"];
    assert!(item["properties"].get("mask").is_some());
    assert_eq!(item["required"], json!(["box_2d", "mask", "label"]));

    let interaction = json!({
        "status": "completed",
        "steps": [{
            "type": "model_output",
            "content": [{"type": "text", "text": r#"{"boxes":[{"box_2d":[100,200,800,900],"mask":[[200,100],[900,100],[900,800]],"label":"marker"}]}"#}]
        }]
    });
    let output = normalize_interaction(&interaction, ApiType::VisionSegment).unwrap();
    assert_eq!(output.value["masks"][0]["id"], "gemini-mask-1");
    assert_eq!(output.value["masks"][0]["mask"]["format"], "polygon");
    assert_eq!(output.value["masks"][0]["mask"]["points"][0][0], 0.2);
    assert_eq!(output.value["masks"][0]["mask"]["points"][0][1], 0.1);
}

#[test]
fn vision_normalization_accepts_legacy_fenced_and_unwrapped_json() {
    let detection = json!({
        "status": "completed",
        "steps": [{
            "type": "model_output",
            "content": [{"type": "text", "text": "```json\n{\"boxes\":[{\"box_2d\":[100,200,800,900],\"mask\":[],\"label\":\"marker\"}]}\n```"}]
        }]
    });
    let output = normalize_interaction(&detection, ApiType::VisionDetect).unwrap();
    assert_eq!(output.value["detections"][0]["label"], "marker");

    let segmentation = json!({
        "status": "completed",
        "steps": [{
            "type": "model_output",
            "content": [{"type": "text", "text": r#"{"box_2d":[100,200,800,900],"mask":[[200,100,900,100,900,800]]}"#}]
        }]
    });
    let output = normalize_interaction(&segmentation, ApiType::VisionSegment).unwrap();
    assert_eq!(output.value["masks"][0]["mask"]["points"][2][1], 0.8);
}

#[test]
fn a_transcription_that_heard_no_speech_is_an_empty_transcript() {
    let silent = json!({"status": "completed", "steps": []});
    let output = normalize_interaction(&silent, ApiType::AudioSpeechRecognition).unwrap();
    assert_eq!(output.value["text"], "");
    assert!(normalize_interaction(&silent, ApiType::VisionCaption).is_err());
}

#[test]
fn interaction_ignores_sampling_fields_missing_from_v1beta_schema() {
    let mut request = LlmChatInvokeRequest::new(
        "ignored@google",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    request.temperature = Some(0.7);
    request.top_p = Some(0.9);
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let value = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap();
    assert!(!value.to_string().contains("temperature"));
    assert!(!value.to_string().contains("top_p"));
}

#[test]
fn interaction_accepts_native_thinking_level() {
    let request = LlmChatInvokeRequest::new(
        "ignored@google",
        vec![AiMessage::text(AiRole::User, "think")],
    );
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([
            (
                "provider_model_id".to_string(),
                json!("gemini-2.5-flash-lite"),
            ),
            (
                "generation_config".to_string(),
                json!({"thinking_level": "high"}),
            ),
        ]),
    };
    let value = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap();
    assert_eq!(value["generation_config"]["thinking_level"], "high");
}

#[test]
fn interaction_media_provider_state_uses_resource_refs_and_replays_bytes() {
    let interaction = json!({
        "status": "completed",
        "steps": [{
            "type": "model_output",
            "content": [{
                "type": "image",
                "mime_type": "image/png",
                "data": STANDARD.encode(b"image")
            }]
        }]
    });
    let mut output = normalize_interaction(&interaction, ApiType::Llm).unwrap();
    crate::protocol::bind_provider_state_source(&mut output.value, &context().state_coordinate);
    let message: AiMessage = serde_json::from_value(output.value["message"].clone()).unwrap();
    let provider_state = message
        .content
        .iter()
        .find_map(|content| match content {
            AiContent::ProviderState { value, .. } => Some(value),
            _ => None,
        })
        .unwrap();
    assert_eq!(provider_state["content"][0]["data"]["kind"], "base64");
    assert!(!provider_state["content"][0]["data"].is_string());

    let request = LlmChatInvokeRequest::new("ignored@google", vec![message]);
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let body = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap();
    assert_eq!(
        body["input"][0]["content"][0]["data"],
        STANDARD.encode(b"image")
    );
}

#[test]
fn interaction_rejects_thinking_budget_provider_options() {
    let request = LlmChatInvokeRequest::new(
        "ignored@google",
        vec![AiMessage::text(AiRole::User, "think")],
    );
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([
            ("provider_model_id".to_string(), json!("gemini-3.8-flash")),
            (
                "generation_config".to_string(),
                json!({"thinking_budget": 400}),
            ),
        ]),
    };
    let error = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::InvalidRequest);
}

#[test]
fn tts_stream_mode_is_lowered_without_internal_field() {
    let (descriptor, registration) = gemini_interactions_adapter();
    let mut registry = super::super::CodecRegistry::default();
    registry.register_codecs(descriptor, registration).unwrap();
    let mut request = AudioTextToSpeechRequest::new(
        "gemini-tts@google",
        "hello".to_string(),
        buckyos_api::VoiceSpec::default(),
    );
    request.execution_mode = AiccExecutionMode::Stream;
    let input = CodecInput {
        canonical_request: AiccCall::AudioTextToSpeech(request),
        resolved_parameters: BTreeMap::from([
            ("provider_model_id".to_string(), json!("gemini-tts")),
            (
                "generation_config".to_string(),
                json!({"speech_config": [{"voice": "Sulafat", "language": "zh-CN"}]}),
            ),
        ]),
    };
    let wire = registry
        .encode(
            GEMINI_ADAPTER_ID,
            GEMINI_INTERACTIONS_OPERATION_ID,
            ApiType::AudioTextToSpeech,
            &input,
            &context(),
        )
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON body")
    };
    assert_eq!(body["stream"], true);
    assert_eq!(
        body["generation_config"]["speech_config"][0]["voice"],
        "Sulafat"
    );
    assert_eq!(body["input"], "hello");
    assert!(body.get("execution_mode").is_none());
}

#[tokio::test]
async fn immediate_interaction_normalizes_text_tool_and_usage() {
    let descriptor =
        gemini_interactions_adapter().0.operations[GEMINI_INTERACTIONS_OPERATION_ID].clone();
    let codec = GeminiInteractionCodec::new(descriptor, ApiType::Llm);
    let value = json!({
        "id":"interaction-1","status":"requires_action",
        "steps":[
            {"type":"thought","signature":"thought-sig","summary":[{"type":"text","text":"considering"}]},
            {"type":"model_output","content":[{"type":"text","text":"checking"}]},
            {"type":"function_call","id":"call-1","name":"weather","arguments":{"city":"Paris"}}
        ],
        "usage":{"total_input_tokens":4,"total_output_tokens":3,"total_tokens":7}
    });
    let ProtocolExecution::Immediate(mut output) = codec
        .decode(response(StatusCode::OK, "application/json", value.clone()))
        .await
        .unwrap()
    else {
        panic!("expected immediate")
    };
    crate::protocol::bind_provider_state_source(&mut output.value, &context().state_coordinate);
    assert_eq!(output.usage.unwrap().total_tokens, Some(7));
    assert_eq!(
        output.value["message"]["content"][0]["summary"],
        "considering"
    );
    assert_eq!(
        output.value["message"]["content"][0]["provider_metadata"]["signature"],
        "thought-sig"
    );
    assert!(output.value["message"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block["text"] == "checking"));
    assert_eq!(output.value["tool_calls"][0]["call_id"], "call-1");

    let assistant: AiMessage = serde_json::from_value(output.value["message"].clone()).unwrap();
    let request = LlmChatInvokeRequest::new(
        "ignored@google",
        vec![
            AiMessage::text(AiRole::User, "weather?"),
            assistant,
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::ToolResult {
                    call_id: "call-1".to_string(),
                    content: vec![AiToolResultContent::text("sunny")],
                    is_error: false,
                }],
            ),
        ],
    );
    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-test"),
        )]),
    };
    let wire = codec
        .encode(&CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        })
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["input"][1], value["steps"][0]);
    assert_eq!(body["input"][2], value["steps"][1]);
    assert_eq!(body["input"][3], value["steps"][2]);
    assert_eq!(body["input"][4]["name"], "weather");
    assert_eq!(body["input"][4]["call_id"], "call-1");
}

#[tokio::test]
async fn interaction_sse_is_incremental_and_requires_completed_event() {
    let descriptor =
        gemini_interactions_adapter().0.operations[GEMINI_INTERACTIONS_OPERATION_ID].clone();
    let codec = GeminiInteractionCodec::new(descriptor, ApiType::Llm);
    let completed =
        json!({"event_type":"interaction.completed","interaction":completed_text()});
    let chunks = vec![
        Ok(Bytes::from_static(b"event: step.delta\ndata: {\"event_type\":\"step.delta\",\"delta\":{\"type\":\"text\",\"text\":\"hel\"}}\n\n")),
        Ok(Bytes::from(format!("event: interaction.completed\ndata: {completed}\n\ndata: [DONE]\n\n"))),
    ];
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let wire = StreamingHttpResponse {
        status: StatusCode::OK,
        headers,
        body: Box::pin(stream::iter(chunks)),
        request_id: "stream-1".to_string(),
        retry_after: None,
    };
    let mut events = codec.decode_stream(wire).await.unwrap().events;
    assert!(matches!(
        events.next().await.unwrap().unwrap(),
        ProtocolEvent::Delta(_)
    ));
    assert!(matches!(
        events.next().await.unwrap().unwrap(),
        ProtocolEvent::Final(_)
    ));
    assert!(events.next().await.is_none());
}

#[test]
fn embeddings_encode_text_and_multimodal_content() {
    let descriptor = crate::protocol::gemini_generate_content_adapter()
        .0
        .operations[GEMINI_EMBED_CONTENT_OPERATION_ID]
        .clone();
    let text_codec = GeminiEmbeddingCodec::new(descriptor.clone(), ApiType::EmbeddingText);
    let text = CodecInput {
        canonical_request: AiccCall::EmbeddingText(EmbeddingTextRequest::new(
            "embedding@google",
            vec![EmbeddingTextItem::Text {
                text: "hello".to_string(),
                id: Some("a".to_string()),
            }],
        )),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-embedding-001"),
        )]),
    };
    let wire = text_codec
        .encode(&CodecCall {
            api_type: ApiType::EmbeddingText,
            input: &text,
            context: &context(),
        })
        .unwrap();
    assert!(wire
        .url
        .ends_with("/v1beta/models/gemini-embedding-001:batchEmbedContents"));
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["requests"][0]["content"]["parts"][0]["text"], "hello");

    let batch = CodecInput {
        canonical_request: AiccCall::EmbeddingText(EmbeddingTextRequest::new(
            "embedding@google",
            vec![
                EmbeddingTextItem::Text {
                    text: "first".to_string(),
                    id: Some("a".to_string()),
                },
                EmbeddingTextItem::Text {
                    text: "second".to_string(),
                    id: Some("b".to_string()),
                },
            ],
        )),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-embedding-001"),
        )]),
    };
    let batch_wire = text_codec
        .encode(&CodecCall {
            api_type: ApiType::EmbeddingText,
            input: &batch,
            context: &context(),
        })
        .unwrap();
    assert!(batch_wire
        .url
        .ends_with("/v1beta/models/gemini-embedding-001:batchEmbedContents"));
    let HttpBody::Json(batch_body) = batch_wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(batch_body["requests"].as_array().unwrap().len(), 2);
    assert_eq!(
        batch_body["requests"][0]["model"],
        "models/gemini-embedding-001"
    );

    let multimodal_codec = GeminiEmbeddingCodec::new(descriptor, ApiType::EmbeddingMultimodal);
    let multimodal = CodecInput {
        canonical_request: AiccCall::EmbeddingMultimodal(EmbeddingMultimodalRequest::new(
            "embedding@google",
            vec![EmbeddingMultimodalItem {
                id: "m".to_string(),
                text: Some("caption".to_string()),
                image: Some(ResourceRef::base64(
                    "image/png".to_string(),
                    STANDARD.encode(b"png"),
                )),
            }],
        )),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-embedding-2"),
        )]),
    };
    let wire = multimodal_codec
        .encode(&CodecCall {
            api_type: ApiType::EmbeddingMultimodal,
            input: &multimodal,
            context: &context(),
        })
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["content"]["parts"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn embedding_response_and_http_error_are_mapped() {
    let descriptor = crate::protocol::gemini_generate_content_adapter()
        .0
        .operations[GEMINI_EMBED_CONTENT_OPERATION_ID]
        .clone();
    let codec = GeminiEmbeddingCodec::new(descriptor, ApiType::EmbeddingText);
    let ProtocolExecution::Immediate(output) = codec.decode(response(StatusCode::OK, "application/json", json!({"embedding":{"values":[0.1,0.2]},"usageMetadata":{"promptTokenCount":2,"totalTokenCount":2}}))).await.unwrap() else { panic!("expected immediate") };
    assert_eq!(
        output.value["data"][0]["embedding"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let ProtocolExecution::Immediate(batch_output) = codec
        .decode(response(
            StatusCode::OK,
            "application/json",
            json!({"embeddings":[{"values":[0.1,0.2]},{"values":[0.3,0.4]}]}),
        ))
        .await
        .unwrap()
    else {
        panic!("expected immediate")
    };
    assert_eq!(batch_output.value["data"].as_array().unwrap().len(), 2);
    let error = codec
        .decode(response(
            StatusCode::UNAUTHORIZED,
            "application/json",
            json!({"error":{"status":"UNAUTHENTICATED","message":"bad key"}}),
        ))
        .await
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Authentication);
    assert!(!format!("{error:?}").contains("top-secret"));
}

#[tokio::test]
async fn interaction_video_edit_encodes_and_normalizes_video_output() {
    let descriptor =
        gemini_interactions_adapter().0.operations[GEMINI_INTERACTIONS_OPERATION_ID].clone();
    let codec = GeminiInteractionCodec::new(descriptor, ApiType::VideoEdit);
    let input = CodecInput {
        canonical_request: AiccCall::VideoEdit(VideoEditRequest::new(
            "omni@google",
            ResourceRef::base64("video/mp4".to_string(), STANDARD.encode(b"video")),
            "make the character blue".to_string(),
        )),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-omni-1.1-flash"),
        )]),
    };
    let wire = codec
        .encode(&CodecCall {
            api_type: ApiType::VideoEdit,
            input: &input,
            context: &context(),
        })
        .unwrap();
    assert!(wire.url.ends_with("/v1beta/interactions"));
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["model"], "gemini-omni-1.1-flash");
    assert_eq!(body["input"][0]["type"], "video");
    assert_eq!(body["input"][1]["text"], "make the character blue");
    assert_eq!(body["response_format"]["type"], "video");

    let ProtocolExecution::Immediate(output) = codec
        .decode(response(
            StatusCode::OK,
            "application/json",
            json!({
                "id":"interaction-video",
                "status":"completed",
                "outputs":[{"type":"video","id":"gemini-video-1","expires_at":1712697600,"data":STANDARD.encode(b"out"),"mime_type":"video/mp4"}],
                "usage":{"total_input_tokens":4,"total_output_tokens":3,"total_tokens":7}
            }),
        ))
        .await
        .unwrap()
    else {
        panic!("expected immediate")
    };
    assert_eq!(output.value["videos"][0]["resource"]["kind"], "base64");
    assert_eq!(output.artifacts[0].mime.as_deref(), Some("video/mp4"));
    assert_eq!(
        output.artifacts[0]
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("aicc_provider_artifact_id"))
            .and_then(Value::as_str),
        Some("gemini-video-1")
    );
    assert_eq!(
        output.artifacts[0]
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("aicc_provider_artifact_expires_at_ms"))
            .and_then(Value::as_i64),
        Some(1_712_697_600_000)
    );
}

#[test]
fn interaction_video_duration_uses_official_string_format() {
    let format = video_response_format(Some(7.0), None, None).unwrap();
    assert_eq!(format["duration"], "7s");
}

#[test]
fn interaction_video_input_reuses_provider_artifact_id() {
    let descriptor =
        gemini_interactions_adapter().0.operations[GEMINI_INTERACTIONS_OPERATION_ID].clone();
    let codec = GeminiInteractionCodec::new(descriptor, ApiType::VideoEdit);
    let source = ResourceRef::named_object(ndn_lib::ObjId::new("chunk:123456").unwrap());
    let mut context = context();
    context.resources.insert(
        crate::resource::ResourceKey::from_ref(&source).into_string(),
        crate::protocol::MaterializedResource::new(b"video".as_slice(), "video/mp4", None)
            .unwrap()
            .with_provider_artifact_id(Some("gemini-video-1".to_string())),
    );
    let input = CodecInput {
        canonical_request: AiccCall::VideoEdit(VideoEditRequest::new(
            "omni@google",
            source,
            "continue".to_string(),
        )),
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("gemini-omni-1.1-flash"),
        )]),
    };
    let wire = codec
        .encode(&CodecCall {
            api_type: ApiType::VideoEdit,
            input: &input,
            context: &context,
        })
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["input"][0]["id"], "gemini-video-1");
    assert!(body["input"][0].get("data").is_none());
}

#[test]
fn provider_artifact_id_takes_priority_over_materialized_url() {
    let source = ResourceRef::named_object(ndn_lib::ObjId::new("chunk:123456").unwrap());
    let mut context = context();
    context.resources.insert(
        crate::resource::ResourceKey::from_ref(&source).into_string(),
        crate::protocol::MaterializedResource::from_url(
            "http://test.buckyos.io/ndn/chunk:123456",
            "image/png",
            None,
        )
        .unwrap()
        .with_provider_artifact_id(Some("gemini-image-1".to_string())),
    );
    assert_eq!(
        encode_resource(&source, "image", &context).unwrap(),
        json!({"type":"image","id":"gemini-image-1"})
    );
    assert_eq!(
        video_resource(&source, &context).unwrap(),
        json!({"id":"gemini-image-1"})
    );
}

#[tokio::test]
async fn video_native_task_maps_submit_status_and_result() {
    let descriptor = crate::protocol::gemini_generate_content_adapter()
        .0
        .operations[GEMINI_PREDICT_LONG_RUNNING_OPERATION_ID]
        .clone();
    let codec = GeminiVideoCodec::new(descriptor, ApiType::VideoGenerate);
    let generate = VideoGenerateRequest::new("veo@google", Some("ocean".to_string()));
    let request = CodecInput {
        resolved_parameters: plan_parameters(
            &channel_contract(Some(3)),
            &generate,
            &VideoMaterialFacts::new(),
            "veo-test",
        ),
        canonical_request: AiccCall::VideoGenerate(generate),
    };
    let empty = BTreeMap::new();
    let ctx = context();
    let submit = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&request),
        resolved_parameters: &empty,
        context: &ctx,
    };
    let wire = codec.encode_native(&submit).unwrap();
    assert_eq!(codec.output_video_seconds(&wire), Some(8));
    let mut explicit = wire.clone();
    if let HttpBody::Json(body) = &mut explicit.body {
        body["parameters"]["durationSeconds"] = json!(6);
    }
    assert_eq!(codec.output_video_seconds(&explicit), Some(6));
    if let HttpBody::Json(body) = &mut explicit.body {
        body["parameters"]["durationSeconds"] = json!(6.5);
    }
    assert_eq!(codec.output_video_seconds(&explicit), None);
    let extension = GeminiVideoCodec::new(codec.descriptor.clone(), ApiType::VideoExtend);
    let mut implicit = wire.clone();
    if let HttpBody::Json(body) = &mut implicit.body {
        body["parameters"]
            .as_object_mut()
            .unwrap()
            .remove("durationSeconds");
    }
    assert_eq!(extension.output_video_seconds(&implicit), Some(7));
    assert!(wire
        .url
        .ends_with("/v1beta/models/veo-test:predictLongRunning"));
    let NativeTaskOutput::Submitted(handle) = codec
        .decode_native(
            NativeTaskOperation::Submit,
            response(
                StatusCode::OK,
                "application/json",
                json!({"name":"operations/video-1","done":false,"expires_at_ms":1712697600000_i64}),
            ),
        )
        .await
        .unwrap()
    else {
        panic!("expected handle")
    };
    assert_eq!(handle.remote_task_id, "operations/video-1");
    assert_eq!(
        handle
            .result_artifacts
            .get("video")
            .map(|artifact| artifact.id.as_str()),
        Some("operations/video-1")
    );
    assert_eq!(
        handle.result_artifacts["video"].expires_at_ms,
        Some(1_712_697_600_000)
    );
    let lifecycle = NativeTaskInput {
        operation: NativeTaskOperation::Status,
        remote_task_id: Some("operations/video-1"),
        codec_input: None,
        resolved_parameters: &empty,
        context: &ctx,
    };
    assert!(codec
        .encode_native(&lifecycle)
        .unwrap()
        .url
        .ends_with("/v1beta/operations/video-1"));
    let scoped_lifecycle = NativeTaskInput {
        operation: NativeTaskOperation::Status,
        remote_task_id: Some("models/veo-test/operations/video-1"),
        codec_input: None,
        resolved_parameters: &empty,
        context: &ctx,
    };
    assert!(codec
        .encode_native(&scoped_lifecycle)
        .unwrap()
        .url
        .ends_with("/v1beta/models/veo-test/operations/video-1"));
    let NativeTaskOutput::Status {
        result_artifacts, ..
    } = codec
        .decode_native(
            NativeTaskOperation::Status,
            response(
                StatusCode::OK,
                "application/json",
                json!({"name":"operations/video-1","done":true,"expires_at":1712697700}),
            ),
        )
        .await
        .unwrap()
    else {
        panic!("expected status")
    };
    assert_eq!(
        result_artifacts["video"],
        ProviderArtifactRef::new("operations/video-1", Some(1_712_697_700_000))
    );
    let NativeTaskOutput::Result(output) = codec.decode_native(NativeTaskOperation::Result, response(StatusCode::OK, "application/json", json!({"done":true,"response":{"outputs":[{"type":"video","mime_type":"video/mp4","data":STANDARD.encode(b"mp4")}]}}))).await.unwrap() else { panic!("expected result") };
    assert_eq!(output.artifacts.len(), 1);
    let NativeTaskOutput::Result(output) = codec.decode_native(NativeTaskOperation::Result, response(StatusCode::OK, "application/json", json!({"done":true,"response":{"generateVideoResponse":{"generatedSamples":[{"video":{"uri":"https://example.com/video"}}]}}}))).await.unwrap() else { panic!("expected result") };
    assert_eq!(output.artifacts[0].mime.as_deref(), Some("video/mp4"));
    assert!(matches!(
        &output.artifacts[0].resource,
        ResourceRef::Url { mime_hint: Some(mime), .. } if mime == "video/mp4"
    ));
    assert!(output.artifacts[0].metadata.is_none());
    assert_eq!(
        output.value["videos"][0]["resource"]["url"],
        "https://example.com/video"
    );
}

fn veo_body(
    contract: &crate::video::VideoGenerationContract,
    request: VideoGenerateRequest,
) -> ProtocolResultValue<Value> {
    let descriptor = crate::protocol::gemini_generate_content_adapter()
        .0
        .operations[GEMINI_PREDICT_LONG_RUNNING_OPERATION_ID]
        .clone();
    let codec = GeminiVideoCodec::new(descriptor, ApiType::VideoGenerate);
    let plan = crate::video::plan_video(contract, &request, &VideoMaterialFacts::new())
        .map_err(|error| {
            ProtocolError::new(ProtocolErrorKind::UnsupportedOperation, error.message)
        })?;
    let parameters = BTreeMap::from([
        ("provider_model_id".to_string(), json!("veo-test")),
        (
            crate::video::VIDEO_PLAN_PARAMETER.to_string(),
            serde_json::to_value(plan).unwrap(),
        ),
    ]);
    let input = CodecInput {
        canonical_request: AiccCall::VideoGenerate(request),
        resolved_parameters: parameters.clone(),
    };
    let ctx = context();
    let wire = codec.encode_native(&NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&input),
        resolved_parameters: &parameters,
        context: &ctx,
    })?;
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    Ok(body)
}

#[test]
fn veo_maps_frames_references_and_combination_limits() {
    let image = |name: &str| {
        ResourceRef::url(
            format!("https://media.example/{name}"),
            Some("image/png".into()),
        )
    };
    let mut frames =
        VideoGenerateRequest::new("veo@google", Some("bloom from @{a} to @{b}".into()));
    frames.conditions = vec![
        VideoCondition::Keyframe {
            id: "a".into(),
            resource: image("a.png"),
            position: KeyframePosition::Start,
        },
        VideoCondition::Keyframe {
            id: "b".into(),
            resource: image("b.png"),
            position: KeyframePosition::End,
        },
    ];
    frames.negative_prompt = Some("blur".into());
    let body = veo_body(&channel_contract(Some(3)), frames).unwrap();
    let instance = &body["instances"][0];
    assert_eq!(
        instance["prompt"],
        "bloom from the first frame to the last frame"
    );
    assert_eq!(instance["image"]["uri"], "https://media.example/a.png");
    assert_eq!(instance["lastFrame"]["uri"], "https://media.example/b.png");
    assert_eq!(body["parameters"]["negativePrompt"], "blur");
    assert_eq!(body["parameters"]["personGeneration"], "allow_adult");
    assert_eq!(body["parameters"]["durationSeconds"], 8);

    let mut references = VideoGenerateRequest::new("veo@google", Some("@{a} walks".into()));
    references.conditions = vec![VideoCondition::ReferenceImage {
        id: "a".into(),
        resource: image("a.png"),
    }];
    references.output = Some(VideoOutputSpec {
        duration_seconds: Some(4.0),
        ..Default::default()
    });
    assert!(veo_body(&channel_contract(Some(3)), references.clone()).is_err());
    references.output = None;
    let body = veo_body(&channel_contract(Some(3)), references.clone()).unwrap();
    assert_eq!(
        body["instances"][0]["referenceImages"][0]["referenceType"],
        "asset"
    );
    assert!(veo_body(&channel_contract(None), references).is_err());

    let mut four_k = VideoGenerateRequest::new("veo@google", Some("ocean".into()));
    four_k.output = Some(VideoOutputSpec {
        size: Some(VideoSize::short_edge(2160)),
        duration_seconds: Some(6.0),
        ..Default::default()
    });
    // 1080p and 4k only come in 8 seconds: a 6-second 4k request gets 720p.
    let body = veo_body(&channel_contract(Some(3)), four_k).unwrap();
    assert_eq!(body["parameters"]["resolution"], "720p");
    assert_eq!(body["parameters"]["durationSeconds"], 6);

    let mut end_only = VideoGenerateRequest::new("veo@google", Some("ocean".into()));
    end_only.conditions = vec![VideoCondition::Keyframe {
        id: "b".into(),
        resource: image("b.png"),
        position: KeyframePosition::End,
    }];
    assert!(veo_body(&channel_contract(Some(3)), end_only).is_err());
}

#[test]
fn omni_generation_takes_reference_images_only() {
    let descriptor =
        gemini_interactions_adapter().0.operations[GEMINI_INTERACTIONS_OPERATION_ID].clone();
    let codec = GeminiInteractionCodec::new(descriptor, ApiType::VideoGenerate);
    let mut request = VideoGenerateRequest::new("omni@google", Some("@{cat} dances".into()));
    request.conditions = vec![VideoCondition::ReferenceImage {
        id: "cat".into(),
        resource: ResourceRef::url(
            "https://media.example/cat.png".into(),
            Some("image/png".into()),
        ),
    }];
    let parameters = plan_parameters(
        &model_contract("gemini", "gemini-omni-1.1-flash"),
        &request,
        &VideoMaterialFacts::new(),
        "gemini-omni-1.1-flash",
    );
    let input = CodecInput {
        canonical_request: AiccCall::VideoGenerate(request),
        resolved_parameters: parameters,
    };
    let wire = codec
        .encode(&CodecCall {
            api_type: ApiType::VideoGenerate,
            input: &input,
            context: &context(),
        })
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["input"][0]["type"], "image");
    assert_eq!(body["input"][1]["text"], "image 1 dances");
    assert_eq!(body["response_format"]["type"], "video");
}

#[test]
fn normalized_usage_settles_with_cache_and_thinking_dimensions() {
    let wire = json!({"total_input_tokens":150,"total_output_tokens":30,"total_thought_tokens":10,"total_cached_tokens":20,"total_tokens":190});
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
    assert!((pinned.completion_cost(&usage).unwrap().amount - 0.000332).abs() < 1e-12);
}

fn encoded_body(
    canonical_request: AiccCall,
    api_type: ApiType,
    model: &str,
    context: &CodecContext,
) -> Value {
    encode_interaction(
        &CodecCall {
            api_type,
            input: &CodecInput {
                canonical_request,
                resolved_parameters: BTreeMap::from([(
                    "provider_model_id".to_string(),
                    json!(model),
                )]),
            },
            context,
        },
        api_type,
    )
    .unwrap()
}

fn text_to_image(params: Value) -> AiccCall {
    let mut params = params;
    params["exact_model"] = json!("image@google");
    params["prompt"] = json!("draw");
    AiccCall::ImagesGenerate(TextToImageInvokeRequest::from_json(params).unwrap())
}

fn image_to_image(params: Value) -> AiccCall {
    let mut params = params;
    params["exact_model"] = json!("image@google");
    params["prompt"] = json!("edit");
    params["images"] =
        json!([{"kind":"base64","mime":"image/png","data_base64":STANDARD.encode(b"png")}]);
    AiccCall::ImageToImage(ImageToImageRequest::from_json(params).unwrap())
}

#[test]
fn text_to_image_reads_the_top_level_size_as_an_image_tier() {
    let ctx = context();
    for (size, tier) in [
        ("2k", Some("2K")),
        ("4K", Some("4K")),
        ("1K", Some("1K")),
        ("0.5K", Some("512")),
        ("auto", None),
        ("1024x1024", None),
    ] {
        let body = encoded_body(
            text_to_image(json!({"size": size})),
            ApiType::ImageTextToImage,
            "gemini-3.1-flash-image",
            &ctx,
        );
        assert_eq!(
            body["response_format"]
                .get("image_size")
                .and_then(Value::as_str),
            tier,
            "size {size}"
        );
        assert!(body["response_format"].get("size").is_none());
    }
    let body = encoded_body(
        text_to_image(json!({
            "output": {"size": "4K"},
            "aspect_ratio": "32:18",
            "seed": 9,
            "negative_prompt": "blur",
            "quality": "high",
            "style": "flat",
            "n": 2
        })),
        ApiType::ImageTextToImage,
        "gemini-3.1-flash-image",
        &ctx,
    );
    assert_eq!(
        body["response_format"],
        json!({"type":"image","aspect_ratio":"16:9"}),
        "output.size is not a text-to-image field; the ratio is sent reduced"
    );
    assert_eq!(body["generation_config"], json!({"seed": 9}));
    for ignored in ["negative_prompt", "quality", "style", "n"] {
        assert!(body.get(ignored).is_none());
    }
}

#[test]
fn image_to_image_maps_ratio_seed_and_tier_and_drops_the_rest() {
    let ctx = context();
    let body = encoded_body(
        image_to_image(json!({
            "aspect_ratio": "16:9",
            "seed": 42,
            "output": {"size": "2K", "media_type": "image/jpeg"},
            "negative_prompt": "blur",
            "quality": "high",
            "strength": 0.6
        })),
        ApiType::ImageImageToImage,
        "gemini-3.1-flash-image",
        &ctx,
    );
    assert_eq!(
        body["response_format"],
        json!({"type":"image","aspect_ratio":"16:9","image_size":"2K","mime_type":"image/jpeg"})
    );
    assert_eq!(body["generation_config"], json!({"seed": 42}));
    assert_eq!(body["input"].as_array().unwrap().len(), 2);
    let body = encoded_body(
        image_to_image(json!({"output": {"size": "1600x900"}})),
        ApiType::ImageImageToImage,
        "gemini-3.1-flash-image",
        &ctx,
    );
    assert_eq!(body["response_format"], json!({"type":"image"}));
    assert!(body.get("generation_config").is_none());
}

#[test]
fn rule_generation_config_fills_the_request_without_dropping_its_fields() {
    let mut request =
        LlmChatInvokeRequest::new("m@google", vec![AiMessage::text(AiRole::User, "hello")]);
    request.max_output_tokens = Some(256);
    request.seed = Some(3);
    let body = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &CodecInput {
                canonical_request: AiccCall::ChatCompletionsCreate(request.clone()),
                resolved_parameters: BTreeMap::from([
                    ("provider_model_id".to_string(), json!("gemini-4-hydrogen")),
                    (
                        "generation_config".to_string(),
                        json!({"thinking_level": "low", "seed": 5}),
                    ),
                ]),
            },
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap();
    assert_eq!(
        body["generation_config"],
        json!({"max_output_tokens": 256, "seed": 3, "thinking_level": "low"})
    );
    request.max_output_tokens = None;
    request.seed = None;
    let body = encode_interaction(
        &CodecCall {
            api_type: ApiType::Llm,
            input: &CodecInput {
                canonical_request: AiccCall::ChatCompletionsCreate(request),
                resolved_parameters: BTreeMap::from([
                    ("provider_model_id".to_string(), json!("gemini-4-hydrogen")),
                    (
                        "generation_config".to_string(),
                        json!({"thinking_level": "low"}),
                    ),
                ]),
            },
            context: &context(),
        },
        ApiType::Llm,
    )
    .unwrap();
    assert_eq!(body["generation_config"], json!({"thinking_level": "low"}));
}

#[test]
fn audio_and_video_documents_are_interaction_media_blocks_of_an_llm_binding_that_declares_them() {
    let (adapter, _) = gemini_interactions_adapter();
    for operation in [
        GEMINI_INTERACTIONS_OPERATION_ID,
        GEMINI_BACKGROUND_INTERACTIONS_OPERATION_ID,
    ] {
        let declared = &adapter.operations[operation]
            .binding(ApiType::Llm)
            .unwrap()
            .supported_features;
        assert!(declared.contains(features::AUDIO_UNDERSTAND), "{operation}");
        assert!(declared.contains(features::VIDEO_UNDERSTAND), "{operation}");
    }

    let ctx = context();
    let call_input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "m@google",
            vec![AiMessage::text(AiRole::User, "inspect")],
        )),
        resolved_parameters: BTreeMap::new(),
    };
    let call = CodecCall {
        api_type: ApiType::Llm,
        input: &call_input,
        context: &ctx,
    };
    let content = encode_interaction_content(
        &[
            AiContent::Document {
                source: ResourceRef::base64("audio/ogg".to_string(), STANDARD.encode(b"ogg")),
                title: Some("voice.ogg".to_string()),
            },
            AiContent::Document {
                source: ResourceRef::base64("video/mp4".to_string(), STANDARD.encode(b"mp4")),
                title: Some("clip.mp4".to_string()),
            },
        ],
        &call,
    )
    .unwrap();
    assert_eq!(
        Value::Array(content),
        json!([
            {"type": "audio", "data": STANDARD.encode(b"ogg"), "mime_type": "audio/ogg"},
            {"type": "video", "data": STANDARD.encode(b"mp4"), "mime_type": "video/mp4"}
        ])
    );
}

#[test]
fn documents_use_the_content_type_their_mime_names() {
    for (mime, kind) in [
        ("audio/wav", "audio"),
        ("video/mp4", "video"),
        ("image/png", "image"),
        ("application/pdf", "document"),
    ] {
        for form in 0..4 {
            let mut ctx = context();
            let source = match form {
                0 => ResourceRef::base64(mime.to_string(), STANDARD.encode(b"media")),
                1 => ResourceRef::url(
                    "https://media.example/asset".to_string(),
                    Some(mime.to_string()),
                ),
                _ => ResourceRef::named_object(ndn_lib::ObjId::new("chunk:123456").unwrap()),
            };
            if form >= 2 {
                let resource = if form == 3 {
                    crate::protocol::MaterializedResource::from_url(
                        "https://media.example/materialized",
                        mime,
                        None,
                    )
                } else {
                    crate::protocol::MaterializedResource::new(b"media".as_slice(), mime, None)
                };
                ctx.resources.insert(
                    crate::resource::ResourceKey::from_ref(&source).into_string(),
                    resource.unwrap(),
                );
            }
            let document = || AiContent::Document {
                source: source.clone(),
                title: Some("attachment".to_string()),
            };
            let call_input = CodecInput {
                canonical_request: AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
                    "m@google",
                    vec![AiMessage::text(AiRole::User, "inspect")],
                )),
                resolved_parameters: BTreeMap::new(),
            };
            let call = CodecCall {
                api_type: ApiType::Llm,
                input: &call_input,
                context: &ctx,
            };
            let user = encode_interaction_content(&[document()], &call).unwrap();
            let tool = encode_tool_result(
                &[AiToolResultContent::Document {
                    source: source.clone(),
                    title: Some("attachment".to_string()),
                }],
                &call,
            )
            .unwrap();
            let mut history = Vec::new();
            encode_assistant_steps(&[document()], &call, &mut history).unwrap();
            for block in [&user[0], &tool[0], &history[0]["content"][0]] {
                assert_eq!(block["type"], kind, "MIME {mime}, form {form}");
                assert_eq!(block["mime_type"], mime, "MIME {mime}, form {form}");
                assert!(block.get("display_name").is_none());
            }
        }
    }
}

#[test]
fn raw_audio_format_survives_output_and_returns_with_a_stored_object() {
    for inline in [true, false] {
        let mut content =
            json!({"type":"audio","mime_type":"audio/l16","sample_rate":24000,"channels":1});
        if inline {
            content["data"] = json!(STANDARD.encode([0u8; 4]));
        } else {
            content["uri"] = json!("https://media.example/out.pcm");
        }
        let output = normalize_media(&[content], None, "audio", "audio").unwrap();
        let metadata = output.artifacts[0].metadata.clone().unwrap();
        assert_eq!(metadata["sample_rate"], 24000);
        assert_eq!(metadata["channels"], 1);
        assert_eq!(
            crate::resource::audio_format_attributes(Some(&metadata)),
            Map::from_iter([
                ("channels".to_string(), json!(1)),
                ("sample_rate".to_string(), json!(24000)),
            ])
        );
    }
    let unstated = normalize_media(
        &[json!({"type":"audio","mime_type":"audio/l16","data":STANDARD.encode([0u8; 4])})],
        None,
        "audio",
        "audio",
    )
    .unwrap();
    assert!(unstated.artifacts[0].metadata.is_none());

    let source = ResourceRef::named_object(ndn_lib::ObjId::new("chunk:123456").unwrap());
    for url in [false, true] {
        let mut ctx = context();
        let resource = if url {
            crate::protocol::MaterializedResource::from_url(
                "https://media.example/out.pcm",
                "audio/l16",
                None,
            )
        } else {
            crate::protocol::MaterializedResource::new([0u8; 4].as_slice(), "audio/l16", None)
        }
        .unwrap();
        ctx.resources.insert(
            crate::resource::ResourceKey::from_ref(&source).into_string(),
            resource.clone().with_audio_format(Some(16000), Some(2)),
        );
        let encoded = encode_resource(&source, "audio", &ctx).unwrap();
        assert_eq!(encoded["sample_rate"], 16000);
        assert_eq!(encoded["channels"], 2);
        assert_eq!(encoded["mime_type"], "audio/l16");
        assert_eq!(encoded.get("uri").is_some(), url);
        ctx.resources.insert(
            crate::resource::ResourceKey::from_ref(&source).into_string(),
            resource,
        );
        let encoded = encode_resource(&source, "audio", &ctx).unwrap();
        assert!(encoded.get("sample_rate").is_none());
        assert!(encoded.get("channels").is_none());
    }
}

#[test]
fn usage_counts_video_modalities_images_and_embedding_modalities() {
    let usage = decode_usage(Some(&json!({
        "total_input_tokens": 300,
        "total_output_tokens": 5792,
        "total_tokens": 6092,
        "input_tokens_by_modality": [
            {"modality":"text","tokens":10},
            {"modality":"image","tokens":40},
            {"modality":"video","tokens":250}
        ],
        "output_tokens_by_modality": [{"modality":"video","tokens":5792}]
    })))
    .unwrap()
    .unwrap();
    assert_eq!(usage.video_input_tokens, Some(250));
    assert_eq!(usage.video_output_tokens, Some(5792));
    assert_eq!(usage.image_input_tokens, Some(40));

    let images = normalize_media(
        &[
            json!({"type":"image","mime_type":"image/jpeg","data":STANDARD.encode(b"a")}),
            json!({"type":"text","text":"here"}),
            json!({"type":"image","mime_type":"image/jpeg","data":STANDARD.encode(b"b")}),
        ],
        None,
        "image",
        "images",
    )
    .unwrap();
    assert_eq!(images.usage.unwrap().image_units, Some(2));

    let usage = decode_embedding_usage(&json!({"usageMetadata":{
        "promptTokenCount": 14,
        "promptTokenDetails": [
            {"modality":"TEXT","tokenCount":2},
            {"modality":"IMAGE","tokenCount":3},
            {"modality":"IMAGE","tokenCount":4},
            {"modality":"AUDIO","tokenCount":2},
            {"modality":"VIDEO","tokenCount":3}
        ]
    }}))
    .unwrap()
    .unwrap();
    assert_eq!(usage.input_tokens, Some(14));
    assert_eq!(usage.image_input_tokens, Some(7));
    assert_eq!(usage.audio_input_tokens, Some(2));
    assert_eq!(usage.video_input_tokens, Some(3));
    assert_eq!(usage.output_tokens, Some(0));
}

#[test]
fn truncated_text_turns_keep_their_output_and_other_types_still_fail() {
    for status in ["incomplete", "requires_continuation"] {
        let interaction = json!({
            "id":"interaction-1","status":status,
            "steps":[{"type":"model_output","content":[{"type":"text","text":"partial"}]}],
            "usage":{"total_input_tokens":4,"total_output_tokens":32768,"total_tokens":32772}
        });
        let output = normalize_interaction(&interaction, ApiType::Llm).unwrap();
        assert_eq!(output.value["finish_reason"], status);
        assert_eq!(output.value["message"]["content"][0]["text"], "partial");
        assert_eq!(output.usage.unwrap().output_tokens, Some(32768));
        let thinking_only =
            json!({"id":"interaction-2","status":status,"usage":{"total_input_tokens":4}});
        let output = normalize_interaction(&thinking_only, ApiType::Llm).unwrap();
        assert_eq!(output.value["finish_reason"], status);
    }
    let incomplete = json!({"id":"interaction-3","status":"incomplete","outputs":[{"type":"text","text":"x"}]});
    assert!(normalize_interaction(&incomplete, ApiType::ImageTextToImage).is_err());
    assert!(normalize_interaction(&incomplete, ApiType::AudioSpeechRecognition).is_err());
}

#[test]
fn http_errors_read_both_gemini_envelopes() {
    let interactions = gemini_http_error(
        StatusCode::BAD_REQUEST,
        br#"{"error":{"code":"parameter_unknown","message":"Unknown field"}}"#,
        "request-1",
        None,
    );
    assert!(interactions.message.contains("parameter_unknown"));
    assert!(interactions.message.contains("Unknown field"));
    let rpc = gemini_http_error(
        StatusCode::TOO_MANY_REQUESTS,
        br#"{"error":{"code":429,"message":"Quota exceeded","status":"RESOURCE_EXHAUSTED"}}"#,
        "request-1",
        None,
    );
    assert!(rpc.message.contains("RESOURCE_EXHAUSTED"));
    assert_eq!(rpc.provider_code.as_deref(), Some("429"));
}
