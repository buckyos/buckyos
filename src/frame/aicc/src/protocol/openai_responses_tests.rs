use super::*;
use crate::protocol::{
    CodecContext, CodecInput, CodecLimits, CodecRegistry, GoldenBody, ProtocolContractHarness,
    ResolvedCredential,
};
use crate::video::test_support::{model_contract, plan_parameters};
use crate::video::VideoMaterialFacts;
use buckyos_api::{
    AiOutputOptions, AiToolSpec, ComputerEnvironment, ComputerUseRequest, EmbeddingTextRequest,
    MaskSemantics, VideoCondition, VideoEditRequest, VideoGenerateRequest, VideoOutputSpec,
    Viewport, VoiceSpec,
};
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue};
use std::time::{Duration, UNIX_EPOCH};

fn context() -> CodecContext {
    CodecContext {
        state_namespace: None,
        base_url: "https://api.openai.com/v1".to_string(),
        state_coordinate: buckyos_api::ProviderStateCoordinate {
            provider_profile_id: "openai".into(),
            adapter_type: OPENAI_RESPONSES_ADAPTER_ID.into(),
            origin_provider: "openai".into(),
            origin_model: "test-model".into(),
        },
        credential: Some(
            ResolvedCredential::bearer("secret://openai/key", "top-secret").unwrap(),
        ),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(30),
            max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
        },
    }
}

fn context_with_resource(
    source: &PublicResourceRef,
    bytes: &'static [u8],
    mime: &str,
    file_name: Option<&str>,
) -> CodecContext {
    let mut context = context();
    context.resources.insert(
        crate::resource::ResourceKey::from_ref(source).into_string(),
        MaterializedResource::new(
            Bytes::from_static(bytes),
            mime,
            file_name.map(str::to_string),
        )
        .unwrap(),
    );
    context
}

fn input(call: AiccCall) -> CodecInput {
    CodecInput {
        canonical_request: call,
        resolved_parameters: BTreeMap::from([(
            "provider_model_id".to_string(),
            json!("openai-test-model"),
        )]),
    }
}

fn registry() -> CodecRegistry {
    crate::protocol::builtin_codecs_for_test()
}

#[test]
fn registers_the_openai_platform_as_one_client_per_api() {
    let registry = registry();
    let descriptor = registry.adapter(OPENAI_RESPONSES_ADAPTER_ID).unwrap();
    assert_eq!(descriptor.protocol_family_id, "openai");
    assert_eq!(descriptor.base_adapter_id, None);
    assert_eq!(
        descriptor.operations.keys().map(String::as_str).collect::<Vec<_>>(),
        [OPENAI_RESPONSES_BACKGROUND_OPERATION_ID, OPENAI_RESPONSES_OPERATION_ID]
    );
    assert!(descriptor.operations[OPENAI_RESPONSES_BACKGROUND_OPERATION_ID]
        .bindings
        .iter()
        .all(|binding| binding.default_priority == 0));
    for (adapter, operations) in [
        (OPENAI_EMBEDDINGS_ADAPTER_ID, vec![OPENAI_EMBEDDINGS_OPERATION_ID]),
        (
            OPENAI_IMAGES_ADAPTER_ID,
            vec![OPENAI_IMAGES_EDIT_OPERATION_ID, OPENAI_IMAGES_GENERATE_OPERATION_ID],
        ),
        (
            OPENAI_AUDIO_ADAPTER_ID,
            vec![OPENAI_AUDIO_SPEECH_OPERATION_ID, OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID],
        ),
        (OPENAI_VIDEOS_ADAPTER_ID, vec![OPENAI_VIDEOS_OPERATION_ID]),
    ] {
        let descriptor = registry.adapter(adapter).unwrap();
        assert_eq!(descriptor.protocol_family_id, "openai");
        assert_eq!(
            descriptor.operations.keys().map(String::as_str).collect::<Vec<_>>(),
            operations,
            "{adapter}"
        );
    }
    assert!(registry
        .operation_descriptor(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
        )
        .is_ok());
    assert!(registry
        .native_task_codec(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
        )
        .is_ok());
}

#[test]
fn responses_accepts_typed_provider_defaults() {
    let mut body = Map::new();
    apply_responses_parameters(
        &mut body,
        &BTreeMap::from([
            ("thinking".to_string(), json!({"type": "disabled"})),
            ("max_output_tokens".to_string(), json!(2048)),
        ]),
    )
    .unwrap();
    assert_eq!(body["thinking"]["type"], "disabled");
    assert_eq!(body["max_output_tokens"], 2048);

    assert!(apply_responses_parameters(
        &mut Map::new(),
        &BTreeMap::from([("max_output_tokens".to_string(), json!(0))]),
    )
    .is_err());
}

fn response_fixture(value: Value) -> HttpResponse {
    ProtocolContractHarness::default().response(StatusCode::OK,
        &[("content-type", "application/json")], Bytes::from(serde_json::to_vec(&value).unwrap()),
        "response-test", UNIX_EPOCH).unwrap()
}

#[tokio::test]
async fn background_responses_cover_submit_poll_result_cancel_and_failure() {
    let registry = registry();
    let context = context();
    let request = input(AiccCall::ImagesGenerate(TextToImageInvokeRequest::new("test@p", "A blue square")));
    let parameters = &request.resolved_parameters;
    let wire = registry.encode_native(OPENAI_RESPONSES_ADAPTER_ID,
        OPENAI_RESPONSES_BACKGROUND_OPERATION_ID, ApiType::ImageTextToImage,
        &NativeTaskInput {operation:NativeTaskOperation::Submit,remote_task_id:None,
            codec_input:Some(&request),resolved_parameters:parameters,context:&context}).unwrap();
    let HttpBody::Json(body) = wire.body else { panic!("JSON expected") };
    assert_eq!(body["background"], true);
    assert_eq!(body["stream"], false);
    assert_eq!(body["tools"][0]["type"], "image_generation");
    let id = format!("resp_{}=", "x".repeat(512));
    let NativeTaskOutput::Submitted(handle) = registry.decode_native(OPENAI_RESPONSES_ADAPTER_ID,
        OPENAI_RESPONSES_BACKGROUND_OPERATION_ID, ApiType::ImageTextToImage, NativeTaskOperation::Submit,
        response_fixture(json!({"id":id,"status":"queued","background":true}))).await.unwrap() else {panic!("submit expected")};
    assert_eq!(handle.state, NativeTaskState::Queued);
    assert!(handle.cancel_supported);
    assert!(registry.decode_native(OPENAI_RESPONSES_ADAPTER_ID,
        OPENAI_RESPONSES_BACKGROUND_OPERATION_ID,ApiType::ImageTextToImage,NativeTaskOperation::Submit,
        response_fixture(json!({"id":id,"status":"completed","background":false}))).await.is_err());
    for (operation, method, suffix) in [(NativeTaskOperation::Status, Method::GET, ""),
        (NativeTaskOperation::Result, Method::GET, ""), (NativeTaskOperation::Cancel, Method::POST, "/cancel")] {
        let wire = registry.encode_native(OPENAI_RESPONSES_ADAPTER_ID, OPENAI_RESPONSES_BACKGROUND_OPERATION_ID,
            ApiType::ImageTextToImage, &NativeTaskInput {operation, remote_task_id:Some(&id),codec_input:None,
                resolved_parameters:parameters,context:&context}).unwrap();
        assert_eq!(wire.method, method);
        assert!(wire.url.ends_with(&format!("responses/{id}{suffix}")));
    }
    for status in ["failed", "incomplete", "unknown"] {
        assert!(registry.decode_native(OPENAI_RESPONSES_ADAPTER_ID, OPENAI_RESPONSES_BACKGROUND_OPERATION_ID,
            ApiType::ImageTextToImage, NativeTaskOperation::Status,
            response_fixture(json!({"id":id,"status":status,"error":{"code":"server_error","message":"failed"}}))).await.is_err());
    }
    let NativeTaskOutput::Result(output) = registry.decode_native(OPENAI_RESPONSES_ADAPTER_ID,
        OPENAI_RESPONSES_BACKGROUND_OPERATION_ID, ApiType::VisionOcr, NativeTaskOperation::Result,
        response_fixture(json!({"id":id,"status":"completed","output":[{"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"4827"}]}],"usage":{"input_tokens":4,"output_tokens":3,"total_tokens":7}})))
        .await.unwrap() else {panic!("result expected")};
    assert_eq!(output.value["text"], "4827");
    assert_eq!(output.usage.unwrap().total_tokens, Some(7));
    assert!(matches!(registry.decode_native(OPENAI_RESPONSES_ADAPTER_ID, OPENAI_RESPONSES_BACKGROUND_OPERATION_ID,
        ApiType::VisionOcr, NativeTaskOperation::Cancel,
        response_fixture(json!({"id":id,"status":"cancelled"}))).await.unwrap(), NativeTaskOutput::Cancelled {accepted:true}));
    assert!(validate_response_id("../other").is_err());
}

#[test]
fn computer_observation_handshake_is_correlated_and_never_executes_effects() {
    let screenshot = PublicResourceRef::base64("image/png".into(), "cG5n".into());
    let context = context_with_resource(&screenshot, b"png", "image/png", None);
    let request = input(AiccCall::ComputerUse(ComputerUseRequest::new("test@p", "Click".into(),
        ComputerEnvironment {environment_id:"browser".into(),session_id:"s".into(),screenshot,
            viewport:Viewport {width:1280,height:720}}, vec!["left_click".into()])));
    let registry = registry();
    let response = response_fixture(json!({"id":"resp_1","status":"completed","output":[
        {"type":"computer_call","call_id":"call_1","actions":[{"type":"screenshot"}]}],
        "usage":{"input_tokens":4,"output_tokens":3,"total_tokens":7}}));
    let (wire, usage) = registry.continuation_request(OPENAI_RESPONSES_ADAPTER_ID, OPENAI_RESPONSES_OPERATION_ID,
        ApiType::AgentComputerUse, &response, &request, &context).unwrap().unwrap();
    let HttpBody::Json(body) = wire.body else {panic!("JSON expected")};
    assert_eq!(body["previous_response_id"], "resp_1");
    assert_eq!(body["input"][0]["call_id"], "call_1");
    assert_eq!(body["input"][0]["output"]["type"], "computer_screenshot");
    assert_eq!(body["input"][0]["output"]["image_url"], "data:image/png;base64,cG5n");
    assert_eq!(body["input"][0]["output"]["detail"], "original");
    assert_eq!(usage.unwrap().total_tokens, Some(7));
    let action = response_fixture(json!({"output":[{"type":"computer_call","actions":[{"type":"click","button":"left","x":640,"y":360}]}]}));
    assert!(registry.continuation_request(OPENAI_RESPONSES_ADAPTER_ID, OPENAI_RESPONSES_OPERATION_ID,
        ApiType::AgentComputerUse, &action, &request, &context).unwrap().is_none());
    let invalid = response_fixture(json!({"id":"resp_1","output":[{"type":"computer_call","actions":[{"type":"screenshot"}]}]}));
    assert!(registry.continuation_request(OPENAI_RESPONSES_ADAPTER_ID, OPENAI_RESPONSES_OPERATION_ID,
        ApiType::AgentComputerUse, &invalid, &request, &context).is_err());
}

#[test]
fn responses_nests_typed_translation_options_in_the_user_input_text() {
    let mut body = Map::from_iter([(
        "input".to_owned(),
        json!([{"role":"user","content":[{"type":"input_text","text":"hello"}]}]),
    )]);
    apply_responses_parameters(
        &mut body,
        &BTreeMap::from([(
            "translation_options".to_owned(),
            json!({"source_language":"en","target_language":"zh"}),
        )]),
    )
    .unwrap();
    assert_eq!(
        body["input"][0]["content"][0]["translation_options"],
        json!({"source_language":"en","target_language":"zh"})
    );

    assert!(apply_responses_parameters(
        &mut Map::from_iter([(
            "input".to_owned(),
            json!([{"role":"user","content":[{"type":"input_text","text":"hello"}]}]),
        )]),
        &BTreeMap::from([(
            "translation_options".to_owned(),
            json!({"source_language":"en"}),
        )]),
    )
    .is_err());
}

#[tokio::test]
async fn gpt_56_computer_use_maps_observation_and_action() {
    let screenshot = PublicResourceRef::base64("image/png".to_owned(), "cG5n".to_owned());
    let context = context_with_resource(&screenshot, b"png", "image/png", None);
    let request = ComputerUseRequest::new(
        "gpt-5.6@openai-main",
        "Click the button".to_owned(),
        ComputerEnvironment {
            environment_id: "browser".to_owned(),
            session_id: "session-1".to_owned(),
            screenshot,
            viewport: Viewport {
                width: 1280,
                height: 720,
            },
        },
        vec!["left_click".to_owned()],
    );
    let registry = registry();
    let wire = registry
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::AgentComputerUse,
            &input(AiccCall::ComputerUse(request)),
            &context,
        )
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON body")
    };
    assert_eq!(body["model"], "openai-test-model");
    assert_eq!(body["tools"], json!([{"type":"computer"}]));
    assert!(body["input"][0]["content"][1]["image_url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));

    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("content-type", "application/json")],
            Bytes::from_static(br#"{"output":[{"type":"computer_call","action":{"type":"click","button":"left","x":640,"y":360}}],"usage":{"input_tokens":4,"output_tokens":3,"total_tokens":7}}"#),
            "computer-1",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = registry
        .decode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::AgentComputerUse,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected immediate computer-use output")
    };
    assert_eq!(output.value["actions"][0]["type"], "left_click");
    assert_eq!(output.value["actions"][0]["x"], 640.0);
    assert_eq!(output.value["requires_next_observation"], true);
}

#[test]
fn encodes_responses_messages_tools_structured_output_and_reasoning() {
    let mut request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![
            AiMessage::text(AiRole::Developer, "be precise"),
            AiMessage::new(
                AiRole::User,
                vec![
                    AiContent::Text {
                        text: "weather?".to_string(),
                    },
                    AiContent::Image {
                        source: PublicResourceRef::url(
                            "https://example.test/image.png".to_string(),
                            Some("image/png".to_string()),
                        ),
                    },
                ],
            ),
            AiMessage::new(
                AiRole::Assistant,
                vec![
                    AiContent::Thinking {
                        source: buckyos_api::ProviderStateCoordinate::unbound(),
                        summary: Some("ignored neutral summary".to_string()),
                        text: None,
                        provider_metadata: None,
                    },
                    AiContent::Text {
                        text: "checking weather".to_string(),
                    },
                    AiContent::ProviderState {
                        source: context().state_coordinate,
                        provider: "openai".to_string(),
                        value: json!({"type":"reasoning","id":"rs_1","encrypted_content":"opaque"}),
                    },
                    AiContent::ToolUse {
                        call_id: "call_1".to_string(),
                        name: "weather".to_string(),
                        args: HashMap::from([("city".to_string(), json!("Paris"))]),
                    },
                ],
            ),
            AiMessage::new(
                AiRole::Assistant,
                vec![
                    AiContent::Text {
                        text: "cannot answer fully".to_string(),
                    },
                    AiContent::ProviderState {
                        source: context().state_coordinate,
                        provider: "openai".to_string(),
                        value: json!({"type":"refusal","refusal":"restricted"}),
                    },
                ],
            ),
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::ToolResult {
                    call_id: "call_1".to_string(),
                    content: vec![AiToolResultContent::text("sunny")],
                    is_error: false,
                }],
            ),
        ],
    );
    request.tools.push(AiToolSpec {
        tool_type: "function".to_string(),
        name: "weather".to_string(),
        description: "Weather lookup".to_string(),
        args_json_schema: json!({"type":"object","properties":{"city":{"type":"string"}}}),
        output_schema: None,
    });
    request.response_format = Some(buckyos_api::LlmResponseFormat::json_schema(
        Some("answer".to_string()),
        json!({"type":"object"}),
        Some(true),
    ));
    request.max_output_tokens = Some(256);
    request.execution_mode = AiccExecutionMode::Stream;
    let mut input = input(AiccCall::ChatCompletionsCreate(request));
    input.resolved_parameters.insert(
        "reasoning".to_string(),
        json!({"effort":"high","summary":"auto"}),
    );
    let request = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            &input,
            &context(),
        )
        .unwrap();
    let golden = ProtocolContractHarness::default()
        .request(&request)
        .unwrap();
    assert_eq!(golden.url, "https://api.openai.com/v1/responses");
    assert_eq!(golden.headers["authorization"], "[REDACTED]");
    let GoldenBody::Json(ref body) = golden.body else {
        panic!("expected JSON request")
    };
    assert_eq!(body["model"], "openai-test-model");
    assert_eq!(body["text"]["format"]["type"], "json_schema");
    assert_eq!(body["reasoning"]["effort"], "high");
    assert_eq!(body["stream"], true);
    assert!(body.get("execution_mode").is_none());
    let inputs = body["input"].as_array().unwrap();
    assert!(inputs.iter().any(|item| {
        item["type"] == "message"
            && item["role"] == "assistant"
            && item["content"].as_array().is_some_and(|content| {
                content.iter().any(|part| {
                    part["type"] == "output_text" && part["text"] == "checking weather"
                })
            })
    }));
    assert!(inputs.iter().any(|item| item["type"] == "reasoning"));
    assert!(inputs.iter().any(|item| item["type"] == "function_call"));
    assert!(inputs.iter().any(|item| {
        item["type"] == "message"
            && item["content"]
                .as_array()
                .is_some_and(|content| content.iter().any(|part| part["type"] == "refusal"))
    }));
    assert!(inputs
        .iter()
        .any(|item| item["type"] == "function_call_output"));
    ProtocolContractHarness::default()
        .assert_no_secrets(&format!("{request:?} {golden:?}"), &["top-secret"])
        .unwrap();
}

#[test]
fn ocr_uses_the_authorized_image_bytes_and_keeps_private_file_urls_local() {
    for source in [
        PublicResourceRef::named_object(ndn_lib::ObjId::new("chunk:123456").unwrap()),
        PublicResourceRef::url("https://assets.example/private".into(), None),
    ] {
        let input = input(AiccCall::VisionOcr(VisionOcrRequest::new(
            "deepseek-flash@direct",
            source.clone(),
        )));
        let mut context = context_with_resource(&source, b"GIF89a\x01\0\x01\0", "image/gif", None);
        context.state_coordinate.provider_profile_id = "deepseek".into();
        let encode = |ctx: &CodecContext| {
            registry().encode(
                OPENAI_RESPONSES_ADAPTER_ID,
                OPENAI_RESPONSES_OPERATION_ID,
                ApiType::VisionOcr,
                &input,
                ctx,
            )
        };
        let request = encode(&context).unwrap();
        assert_eq!(request.max_request_bytes, Some(48 * 1024 * 1024));
        let HttpBody::Json(body) = request.body else {
            panic!()
        };
        assert_eq!(
            body["input"][0]["content"][1],
            json!({
                "type":"input_image", "image_url":"data:image/gif;base64,R0lGODlhAQABAA=="
            })
        );
        let mut pdf = context_with_resource(&source, b"%PDF-1", "application/pdf", None);
        let HttpBody::Json(body) = encode(&pdf).unwrap().body else {
            panic!()
        };
        let file = &body["input"][0]["content"][1];
        assert_eq!(file["type"], "input_file");
        assert!(file.get("file_url").is_none());
        assert!(file["file_data"]
            .as_str()
            .unwrap()
            .starts_with("data:application/pdf;"));
        pdf.state_coordinate.provider_profile_id = "deepseek".into();
        assert_eq!(
            encode(&pdf).unwrap_err().kind,
            ProtocolErrorKind::InvalidRequest
        );
    }
}

#[test]
fn rejects_input_media_in_assistant_responses_history() {
    let request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![AiMessage::new(
            AiRole::Assistant,
            vec![AiContent::Image {
                source: PublicResourceRef::url(
                    "https://example.test/image.png".to_string(),
                    Some("image/png".to_string()),
                ),
            }],
        )],
    );
    let error = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            &input(AiccCall::ChatCompletionsCreate(request)),
            &context(),
        )
        .unwrap_err();
    assert!(error.message.contains("assistant history"));
}

#[tokio::test]
async fn decodes_ordered_response_tools_reasoning_images_usage_and_provider_state() {
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("content-type", "application/json")],
            Bytes::from_static(
                br#"{
                      "id":"resp_1","status":"completed",
                      "output":[
                        {"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"why"}],"encrypted_content":"opaque"},
                        {"type":"message","role":"assistant","content":[{"type":"output_text","text":"answer","annotations":[]}]},
                        {"type":"function_call","call_id":"call_1","name":"weather","arguments":"{\"city\":\"Paris\"}"},
                        {"type":"image_generation_call","id":"ig_1","status":"completed","result":"aW1hZ2U=","output_format":"png"},
                        {"type":"web_search_call","id":"ws_1","status":"completed"}
                      ],
                      "usage":{"input_tokens":5,"output_tokens":7,"total_tokens":12,"cost":0.0125,"cost_currency":"USD","input_tokens_details":{"cached_tokens":2},"output_tokens_details":{"reasoning_tokens":3}}
                    }"#,
            ),
            "request-1",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(mut output) = registry()
        .decode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected immediate result")
    };
    crate::protocol::bind_provider_state_source(&mut output.value, &context().state_coordinate);
    let usage = output.usage.unwrap();
    assert_eq!(usage.total_tokens, Some(12));
    assert_eq!(usage.cache_read_input_tokens, Some(2));
    assert_eq!(usage.reasoning_tokens, Some(3));
    assert_eq!(usage.reported_cost, Some(0.0125));
    assert!(usage.cost.is_none());
    assert_eq!(usage.image_units, Some(1));
    assert_eq!(output.value["message"]["content"][0]["type"], "thinking");
    assert_eq!(
        output.value["message"]["content"][1]["type"],
        "provider_state"
    );
    let image_state = output.value["provider_states"]
        .as_array()
        .unwrap()
        .iter()
        .find(|state| state["value"]["type"] == "image_generation_call")
        .unwrap();
    assert_eq!(image_state["value"]["result"]["kind"], "base64");
    assert!(!image_state["value"]["result"].is_string());

    let assistant: AiMessage = serde_json::from_value(output.value["message"].clone()).unwrap();
    let request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![AiMessage::text(AiRole::User, "continue"), assistant],
    );
    let wire = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            &input(AiccCall::ChatCompletionsCreate(request)),
            &context(),
        )
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    let replay = body["input"].as_array().unwrap();
    assert_eq!(
        &replay[1..],
        json!([
            {"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"why"}],"encrypted_content":"opaque"},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"answer","annotations":[]}]},
            {"type":"function_call","call_id":"call_1","name":"weather","arguments":"{\"city\":\"Paris\"}"},
            {"type":"image_generation_call","id":"ig_1","status":"completed","result":"aW1hZ2U=","output_format":"png"},
            {"type":"web_search_call","id":"ws_1","status":"completed"}
        ])
        .as_array()
        .unwrap()
    );
    assert_eq!(output.value["message"]["content"][2]["text"], "answer");
    assert_eq!(output.value["tool_calls"][0]["args"]["city"], "Paris");
    assert_eq!(output.value["images"][0]["kind"], "base64");
    assert_eq!(output.artifacts[0].mime.as_deref(), Some("image/png"));
}

#[tokio::test]
async fn decodes_tool_calls_deepseek_wrote_as_dsml_text() {
    let text = "Done.\n\n<｜｜DSML｜｜ calls>\n<｜｜DSML｜｜ invoke name=\"report\">\n<｜｜DSML｜｜ parameter name=\"is_end\" string=\"false\">true</｜｜DSML｜｜ parameter>\n<｜｜DSML｜｜ parameter name=\"result\" string=\"false\">{\"decision\": \"acted\"}</｜｜DSML｜｜ parameter>\n</｜｜DSML｜｜ invoke>\n</｜｜DSML｜｜ calls>";
    let decode = |output: Value| async move {
        let ProtocolExecution::Immediate(mut decoded) = registry()
            .decode(
                OPENAI_RESPONSES_ADAPTER_ID,
                OPENAI_RESPONSES_OPERATION_ID,
                ApiType::Llm,
                response_fixture(json!({"id": "resp_9", "status": "completed", "output": output})),
            )
            .await
            .unwrap()
        else {
            panic!("expected immediate result")
        };
        crate::protocol::bind_provider_state_source(
            &mut decoded.value,
            &context().state_coordinate,
        );
        decoded
    };
    let reasoning = json!({"type":"reasoning","id":"rs_9","summary":[],"content":[{"type":"reasoning_text","text":"report now"}]});
    let message = json!({"type":"message","id":"msg_9","role":"assistant","content":[{"type":"output_text","text":text,"annotations":[]}]});

    let output = decode(json!([reasoning.clone(), message.clone()])).await;
    assert_eq!(
        output.value["tool_calls"],
        json!([{"name":"report","args":{"is_end":true,"result":{"decision":"acted"}},"call_id":"call_dsml_0_resp_9"}])
    );
    let assistant: AiMessage = serde_json::from_value(output.value["message"].clone()).unwrap();
    assert_eq!(assistant.text_content(), "Done.");
    let request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![
            AiMessage::text(AiRole::User, "continue"),
            assistant,
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::tool_result_text(
                    "call_dsml_0_resp_9",
                    "ok",
                    false,
                )],
            ),
        ],
    );
    let wire = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            &input(AiccCall::ChatCompletionsCreate(request)),
            &context(),
        )
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(
        &body["input"].as_array().unwrap()[1..],
        json!([
            reasoning,
            {"type":"message","id":"msg_9","role":"assistant","content":[{"type":"output_text","text":"Done.","annotations":[]}]},
            {"type":"function_call","call_id":"call_dsml_0_resp_9","name":"report","arguments":"{\"is_end\":true,\"result\":{\"decision\":\"acted\"}}"},
            {"type":"function_call_output","call_id":"call_dsml_0_resp_9","output":[{"type":"input_text","text":"ok"}]}
        ])
        .as_array()
        .unwrap()
    );

    let only_calls = decode(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":text.trim_start_matches("Done.")}]}])).await;
    assert_eq!(only_calls.value["tool_calls"][0]["name"], "report");
    assert_eq!(
        only_calls.value["provider_states"][0]["value"]["type"],
        "function_call"
    );
    assert_eq!(
        only_calls.value["provider_states"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let with_call = decode(json!([
        message,
        {"type":"function_call","call_id":"call_1","name":"weather","arguments":"{}"}
    ]))
    .await;
    assert_eq!(with_call.value["tool_calls"].as_array().unwrap().len(), 1);
    assert_eq!(with_call.value["message"]["content"][0]["text"], text);
}

#[tokio::test]
async fn rejects_failed_missing_and_invalid_responses_image_results() {
    for output_item in [
        json!({"type":"image_generation_call","status":"failed"}),
        json!({"type":"image_generation_call","status":"completed"}),
        json!({"type":"image_generation_call","status":"completed","result":"%%%"}),
    ] {
        let response = ProtocolContractHarness::default()
            .response(
                StatusCode::OK,
                &[],
                Bytes::from(
                    serde_json::to_vec(&json!({
                        "id": "resp_image_error",
                        "status": "completed",
                        "output": [output_item]
                    }))
                    .unwrap(),
                ),
                "request-image-error",
                UNIX_EPOCH,
            )
            .unwrap();
        let error = registry()
            .decode(
                OPENAI_RESPONSES_ADAPTER_ID,
                OPENAI_RESPONSES_OPERATION_ID,
                ApiType::ImageTextToImage,
                response,
            )
            .await
            .unwrap_err();
        assert_eq!(error.kind, ProtocolErrorKind::InvalidResponse);
        let public_error: buckyos_api::AiccError = error.into();
        assert_eq!(public_error.code, buckyos_api::AiccErrorCode::ProviderError);
    }
}

#[tokio::test]
async fn decodes_fragmented_responses_sse_and_rejects_missing_final() {
    let completed = concat!(
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"hel\",\"output_index\":0,\"content_index\":0}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"{}\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"hello\"}]}],\"usage\":{\"input_tokens\":1,\"output_tokens\":1,\"total_tokens\":2}}}\n\n"
    );
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let split = completed.len() / 2;
    let response = StreamingHttpResponse {
        status: StatusCode::OK,
        headers: headers.clone(),
        body: Box::pin(stream::iter(vec![
            Ok(Bytes::copy_from_slice(&completed.as_bytes()[..split])),
            Ok(Bytes::copy_from_slice(&completed.as_bytes()[split..])),
        ])),
        request_id: "request-stream".to_string(),
        retry_after: None,
    };
    let mut stream = registry()
        .decode_stream(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            response,
        )
        .await
        .unwrap();
    let events = stream.events.by_ref().collect::<Vec<_>>().await;
    assert!(events.iter().all(Result::is_ok));
    assert!(matches!(
        events.last().unwrap().as_ref().unwrap(),
        ProtocolEvent::Final(_)
    ));

    let trailing = format!(
        "{completed}event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"delta\":\"late\"}}\n\n"
    );
    let response = StreamingHttpResponse {
        status: StatusCode::OK,
        headers: headers.clone(),
        body: Box::pin(stream::iter(vec![Ok(Bytes::from(trailing))])),
        request_id: "request-trailing".to_string(),
        retry_after: None,
    };
    let stream = registry()
        .decode_stream(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            response,
        )
        .await
        .unwrap();
    let events = stream.events.collect::<Vec<_>>().await;
    assert!(matches!(events.first(), Some(Ok(ProtocolEvent::Delta(_)))));
    assert!(events.last().unwrap().is_err());

    let response = StreamingHttpResponse {
        status: StatusCode::OK,
        headers,
        body: Box::pin(stream::iter(vec![Ok(Bytes::from_static(
            b"event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n",
        ))])),
        request_id: "request-truncated".to_string(),
        retry_after: None,
    };
    let stream = registry()
        .decode_stream(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            response,
        )
        .await
        .unwrap();
    let events = stream.events.collect::<Vec<_>>().await;
    assert!(events.last().unwrap().is_err());
}

#[tokio::test]
async fn maps_openai_http_errors_with_request_id_and_retry_after() {
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::TOO_MANY_REQUESTS,
            &[("retry-after", "2")],
            Bytes::from_static(
                br#"{"error":{"type":"rate_limit_error","code":"rate_limit_exceeded","message":"slow down"}}"#,
            ),
            "request-rate",
            UNIX_EPOCH,
        )
        .unwrap();
    let error = registry()
        .decode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            response,
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert_eq!(error.request_id.as_deref(), Some("request-rate"));
    assert_eq!(error.retry_after, Some(Duration::from_secs(2)));
    assert!(error.message.contains("rate_limit_exceeded"));

    let stream_response = StreamingHttpResponse {
        status: StatusCode::BAD_REQUEST,
        headers: HeaderMap::new(),
        body: Box::pin(stream::iter(vec![Ok(Bytes::from_static(
            br#"{"error":{"type":"invalid_request_error","code":"context_length_exceeded","message":"context is too long"}}"#,
        ))])),
        request_id: "request-context".to_string(),
        retry_after: None,
    };
    let error = registry()
        .decode_stream(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            stream_response,
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::ContextLengthExceeded);
    assert_eq!(
        error.provider_code.as_deref(),
        Some("context_length_exceeded")
    );
    assert_eq!(error.request_id.as_deref(), Some("request-context"));
    assert!(error.message.contains("context_length_exceeded"));
    let public: buckyos_api::AiccError = error.into();
    assert_eq!(
        public.code,
        buckyos_api::AiccErrorCode::ContextLengthExceeded
    );
    assert!(!public.retriable);

    // A failed response event carries the same structured code.
    let failed = response_failure(&json!({
        "error": {"code": "context_length_exceeded", "message": "context is too long"}
    }));
    assert_eq!(failed.kind, ProtocolErrorKind::ContextLengthExceeded);
    assert_eq!(
        failed.provider_code.as_deref(),
        Some("context_length_exceeded")
    );
    let failed = response_failure(&json!({
        "error": {"code": "server_error", "message": "context is too long"}
    }));
    assert_eq!(failed.kind, ProtocolErrorKind::Transport);
    assert_eq!(failed.provider_code, None);

    let numeric_error = openai_http_error(
        StatusCode::BAD_GATEWAY,
        br#"{"error":{"code":502,"message":"Provider error"}}"#,
        "request-provider",
        None,
    );
    assert_eq!(numeric_error.provider_code.as_deref(), Some("502"));
    assert!(numeric_error.message.contains("502"));

    // SN sends the status as a string code; the type says what happened.
    let sn = openai_http_error(
        StatusCode::TOO_MANY_REQUESTS,
        br#"{"error":{"message":"Insufficient credit balance.","type":"insufficient_balance","param":null,"code":"429"}}"#,
        "request-sn",
        None,
    );
    assert_eq!(sn.provider_code.as_deref(), Some("429"));
    assert_eq!(
        sn.message,
        "OpenAI HTTP 429 Too Many Requests insufficient_balance: Insufficient credit balance."
    );
    assert!(sn.is_balance_exhausted());
}

#[test]
fn openai_http_error_keeps_status_and_bounded_redacted_plain_text() {
    let body = format!(
        "upstream timed out Bearer secret-value sk-123456789012345 {}",
        "detail ".repeat(200)
    );
    let error = openai_http_error(
        StatusCode::GATEWAY_TIMEOUT,
        body.as_bytes(),
        "request-timeout",
        None,
    );
    assert_eq!(error.kind, ProtocolErrorKind::Timeout);
    assert_eq!(error.http_status, Some(504));
    assert!(error.message.contains("HTTP 504 Gateway Timeout"));
    assert!(error.message.contains("upstream timed out"));
    assert!(!error.message.contains("secret-value"));
    assert!(!error.message.contains("sk-123456789012345"));
    assert!(error.message.len() < 600);

    let error = openai_http_error(
        StatusCode::BAD_GATEWAY,
        b"<!DOCTYPE html><html>private upstream error</html>",
        "request-html",
        None,
    );
    assert!(error.message.contains("HTTP 502 Bad Gateway"));
    assert!(error.message.contains("HTML error body (omitted)"));
    assert!(!error.message.contains("private upstream error"));
    assert!(!error.message.contains('<'));
}

#[tokio::test]
async fn embeddings_round_trip_and_reject_non_text_resources() {
    let request = EmbeddingTextRequest::new(
        "ignored@instance",
        vec![
            EmbeddingTextItem::Text {
                text: "one".to_string(),
                id: Some("a".to_string()),
            },
            EmbeddingTextItem::Text {
                text: "two".to_string(),
                id: Some("b".to_string()),
            },
        ],
    );
    let wire = registry()
        .encode(
            OPENAI_EMBEDDINGS_ADAPTER_ID,
            OPENAI_EMBEDDINGS_OPERATION_ID,
            ApiType::EmbeddingText,
            &input(AiccCall::EmbeddingText(request)),
            &context(),
        )
        .unwrap();
    let GoldenBody::Json(body) = ProtocolContractHarness::default()
        .request(&wire)
        .unwrap()
        .body
    else {
        panic!("expected JSON")
    };
    assert_eq!(body["input"], json!(["one", "two"]));

    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[],
            Bytes::from_static(
                br#"{"object":"list","model":"text-embedding-test","data":[{"object":"embedding","index":0,"embedding":[0.25,0.75]}],"usage":{"prompt_tokens":3,"total_tokens":3}}"#,
            ),
            "request-embedding",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = registry()
        .decode(
            OPENAI_EMBEDDINGS_ADAPTER_ID,
            OPENAI_EMBEDDINGS_OPERATION_ID,
            ApiType::EmbeddingText,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected immediate")
    };
    assert_eq!(output.value["data"][0]["embedding"][1], 0.75);
    assert_eq!(output.usage.unwrap().input_tokens, Some(3));
}

#[tokio::test]
async fn images_generate_and_edit_use_independent_wire_operations() {
    let mut generate = TextToImageInvokeRequest::new("ignored@instance", "a lighthouse");
    generate.size = Some("1024x1024".to_string());
    generate.output = Some(AiOutputOptions {
        media_type: Some("image/png".to_string()),
        ..AiOutputOptions::default()
    });
    let responses_wire = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::ImageTextToImage,
            &input(AiccCall::ImagesGenerate(generate.clone())),
            &context(),
        )
        .unwrap();
    let GoldenBody::Json(responses_body) = ProtocolContractHarness::default()
        .request(&responses_wire)
        .unwrap()
        .body
    else {
        panic!("expected Responses JSON")
    };
    assert_eq!(responses_body["tools"][0]["type"], "image_generation");
    assert_eq!(responses_body["tools"][0]["action"], "generate");

    let wire = registry()
        .encode(
            OPENAI_IMAGES_ADAPTER_ID,
            OPENAI_IMAGES_GENERATE_OPERATION_ID,
            ApiType::ImageTextToImage,
            &input(AiccCall::ImagesGenerate(generate)),
            &context(),
        )
        .unwrap();
    assert_eq!(wire.url, "https://api.openai.com/v1/images/generations");

    let image = PublicResourceRef::base64("image/png".to_string(), "aW1hZ2U=".to_string());
    let materialized_context =
        context_with_resource(&image, b"image", "image/png", Some("input.png"));
    let edit = ImageToImageRequest::new(
        "ignored@instance",
        vec![image.clone()],
        "add clouds".to_string(),
    );
    let responses_wire = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::ImageImageToImage,
            &input(AiccCall::ImageToImage(edit.clone())),
            &materialized_context,
        )
        .unwrap();
    let GoldenBody::Json(responses_body) = ProtocolContractHarness::default()
        .request(&responses_wire)
        .unwrap()
        .body
    else {
        panic!("expected Responses JSON")
    };
    assert_eq!(responses_body["tools"][0]["action"], "edit");
    assert_eq!(
        responses_body["input"][0]["content"][1]["type"],
        "input_image"
    );

    let wire = registry()
        .encode(
            OPENAI_IMAGES_ADAPTER_ID,
            OPENAI_IMAGES_EDIT_OPERATION_ID,
            ApiType::ImageImageToImage,
            &input(AiccCall::ImageToImage(edit)),
            &materialized_context,
        )
        .unwrap();
    let GoldenBody::Multipart(parts) = ProtocolContractHarness::default()
        .request(&wire)
        .unwrap()
        .body
    else {
        panic!("expected multipart")
    };
    assert!(parts.iter().any(|part| part.name == "image"));

    let inpaint = ImageInpaintRequest {
        exact_model: "ignored@instance".to_string(),
        trace_id: None,
        execution_mode: Default::default(),
        image: image.clone(),
        mask: image,
        prompt: "replace sky".to_string(),
        mask_semantics: Some(MaskSemantics::AlphaZeroIsEditArea),
        output: None,
        idempotency_key: None,
        task_options: None,
    };
    assert!(registry()
        .encode(
            OPENAI_IMAGES_ADAPTER_ID,
            OPENAI_IMAGES_EDIT_OPERATION_ID,
            ApiType::ImageInpaint,
            &input(AiccCall::ImageInpaint(inpaint)),
            &materialized_context,
        )
        .is_ok());

    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[],
            Bytes::from_static(br#"{"data":[{"b64_json":"aW1hZ2U=","output_format":"png"}]}"#),
            "request-image",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = registry()
        .decode(
            OPENAI_IMAGES_ADAPTER_ID,
            OPENAI_IMAGES_GENERATE_OPERATION_ID,
            ApiType::ImageTextToImage,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected immediate")
    };
    assert_eq!(output.artifacts.len(), 1);
}

/// Images edit and Responses edit send `quality` and `output.size`; the
/// options neither API has are dropped (with a warning), not refused.
#[test]
fn image_edit_sends_quality_and_size_and_drops_options_openai_lacks() {
    let image = PublicResourceRef::base64("image/png".to_string(), "aW1hZ2U=".to_string());
    let materialized_context =
        context_with_resource(&image, b"image", "image/png", Some("input.png"));
    let mut edit = ImageToImageRequest::new("ignored@instance", vec![image], "add clouds".into());
    edit.quality = Some("high".into());
    edit.aspect_ratio = Some("3:2".into());
    edit.seed = Some(7);
    edit.negative_prompt = Some("text".into());
    edit.strength = Some(0.5);
    edit.output = Some(buckyos_api::AiOutputOptions {
        size: Some("1536x1024".into()),
        ..Default::default()
    });
    let wire = registry()
        .encode(
            OPENAI_IMAGES_ADAPTER_ID,
            OPENAI_IMAGES_EDIT_OPERATION_ID,
            ApiType::ImageImageToImage,
            &input(AiccCall::ImageToImage(edit.clone())),
            &materialized_context,
        )
        .unwrap();
    let GoldenBody::Multipart(parts) = ProtocolContractHarness::default()
        .request(&wire)
        .unwrap()
        .body
    else {
        panic!("expected multipart")
    };
    let field = |name: &str| {
        parts
            .iter()
            .find(|part| part.name == name)
            .map(|part| String::from_utf8(part.bytes.clone()).unwrap())
    };
    assert_eq!(field("quality").as_deref(), Some("high"));
    assert_eq!(field("size").as_deref(), Some("1536x1024"));
    for absent in ["aspect_ratio", "seed", "negative_prompt", "strength"] {
        assert!(field(absent).is_none(), "{absent}");
    }

    let wire = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::ImageImageToImage,
            &input(AiccCall::ImageToImage(edit)),
            &materialized_context,
        )
        .unwrap();
    let GoldenBody::Json(body) = ProtocolContractHarness::default()
        .request(&wire)
        .unwrap()
        .body
    else {
        panic!("expected Responses JSON")
    };
    assert_eq!(
        body["tools"][0],
        json!({"type": "image_generation", "action": "edit", "size": "1536x1024", "quality": "high"})
    );
    for absent in ["aspect_ratio", "seed", "negative_prompt", "strength"] {
        assert!(body.get(absent).is_none(), "{absent}");
    }
}

/// OpenRouter's transcription reports a flat usage object without the
/// OpenAI `type` discriminator; decoding it keeps the tokens and the cost.
#[tokio::test]
async fn openrouter_transcription_decodes_flat_usage_and_cost() {
    let body = json!({
        "text": "今天上海天气不错",
        "usage": {
            "seconds": 3.5,
            "input_tokens": 12,
            "output_tokens": 7,
            "total_tokens": 19,
            "cost": 0.000508
        }
    });
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("content-type", "application/json")],
            Bytes::from(body.to_string()),
            "request-openrouter-asr",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = registry()
        .decode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
            ApiType::AudioSpeechRecognition,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected immediate")
    };
    let usage = output.usage.expect("flat usage must decode");
    assert_eq!(usage.input_tokens, Some(12));
    assert_eq!(usage.output_tokens, Some(7));
    assert_eq!(usage.total_tokens, Some(19));
    assert_eq!(usage.reported_cost, Some(0.000508));
    assert_eq!(usage.audio_seconds, Some(3.5));
}

async fn decode_transcription(body: Value) -> Option<AiUsage> {
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("content-type", "application/json")],
            Bytes::from(body.to_string()),
            "request-asr",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = registry()
        .decode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
            ApiType::AudioSpeechRecognition,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected immediate")
    };
    output.usage
}

#[tokio::test]
async fn transcription_duration_and_audio_tokens_follow_the_official_shapes() {
    // verbose_json: `duration` is the input length; billed seconds win.
    let usage = decode_transcription(json!({
        "task": "transcribe", "language": "english", "duration": 8.47, "text": "hi",
        "segments": [], "usage": {"type": "duration", "seconds": 9}
    }))
    .await
    .unwrap();
    assert_eq!(usage.audio_seconds, Some(9.0));
    let usage = decode_transcription(json!({"language": "english", "duration": 8.47, "text": "hi"}))
        .await
        .unwrap();
    assert_eq!(usage.audio_seconds, Some(8.47));
    assert_eq!(usage.request_units, Some(1));
    let usage = decode_transcription(json!({
        "text": "hi", "duration": 3.32,
        "usage": {"type": "tokens", "input_tokens": 14, "output_tokens": 45, "total_tokens": 59,
            "input_token_details": {"text_tokens": 0, "audio_tokens": 14}}
    }))
    .await
    .unwrap();
    assert_eq!(usage.input_tokens, Some(14));
    assert_eq!(usage.audio_input_tokens, Some(14));
    assert_eq!(usage.audio_seconds, Some(3.32));
    assert!(decode_transcription(json!({"text": "hi"})).await.is_none());
}

#[test]
fn embedding_usage_reports_zero_output_so_token_prices_apply() {
    let usage = decode_embedding_usage(Some(&json!({"prompt_tokens": 42, "total_tokens": 42})))
        .unwrap()
        .unwrap();
    assert_eq!(usage.input_tokens, Some(42));
    assert_eq!(usage.output_tokens, Some(0));
    let pricing = crate::execution::PinnedPricingSnapshot::from_pricing(
        &serde_json::from_value(json!({"currency": "USD", "input_token": 0.001})).unwrap(),
        None,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap();
    assert!((pricing.completion_cost(&usage).unwrap().amount - 0.042).abs() < 1e-12);
}

#[tokio::test]
async fn audio_speech_and_materialized_url_transcription_map_multipart_and_usage() {
    let speech = AudioTextToSpeechRequest::new(
        "ignored@instance",
        "hello".to_string(),
        VoiceSpec::default(),
    );
    let mut speech_input = input(AiccCall::AudioTextToSpeech(speech));
    speech_input
        .resolved_parameters
        .insert("voice".to_string(), json!("alloy"));
    let wire = registry()
        .encode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_SPEECH_OPERATION_ID,
            ApiType::AudioTextToSpeech,
            &speech_input,
            &context(),
        )
        .unwrap();
    assert_eq!(wire.url, "https://api.openai.com/v1/audio/speech");
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("content-type", "audio/mpeg")],
            Bytes::from_static(b"audio"),
            "request-speech",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = registry()
        .decode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_SPEECH_OPERATION_ID,
            ApiType::AudioTextToSpeech,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected speech")
    };
    assert_eq!(output.artifacts[0].mime.as_deref(), Some("audio/mpeg"));
    assert_eq!(output.usage, Some(AiUsage::request_units(1)));

    let audio = PublicResourceRef::url(
        "https://download.invalid/audio.wav?credential=must-not-leak".to_string(),
        Some("audio/wav".to_string()),
    );
    let materialized_context =
        context_with_resource(&audio, b"audio", "audio/wav", Some("audio.wav"));
    let mut transcription =
        AudioSpeechRecognitionRequest::new("ignored@instance", audio.clone());
    transcription.timestamps = Some("segment".to_string());
    let error = registry()
        .encode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
            ApiType::AudioSpeechRecognition,
            &input(AiccCall::AudioSpeechRecognition(transcription.clone())),
            &context(),
        )
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::InvalidRequest);
    let rendered_error = format!("{error:?}");
    assert!(!rendered_error.contains("must-not-leak"));
    assert!(!rendered_error.contains("audio"));
    assert!(!rendered_error.contains("top-secret"));
    let wire = registry()
        .encode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
            ApiType::AudioSpeechRecognition,
            &input(AiccCall::AudioSpeechRecognition(transcription)),
            &materialized_context,
        )
        .unwrap();
    let GoldenBody::Multipart(parts) = ProtocolContractHarness::default()
        .request(&wire)
        .unwrap()
        .body
    else {
        panic!("expected multipart")
    };
    assert!(parts.iter().any(|part| part.name == "file"));
    let file = parts.iter().find(|part| part.name == "file").unwrap();
    assert_eq!(file.bytes, b"audio");
    assert_eq!(file.mime.as_deref(), Some("audio/wav"));
    assert_eq!(file.file_name.as_deref(), Some("audio.wav"));
    assert!(parts
        .iter()
        .any(|part| part.name == "response_format" && part.bytes == b"verbose_json"));
    let rendered_request = format!("{wire:?}");
    assert!(!rendered_request.contains("must-not-leak"));
    assert!(!rendered_request.contains("top-secret"));

    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[],
            Bytes::from_static(
                br#"{"text":"hello","segments":[{"id":0,"start":0.0,"end":1.0,"text":"hello"}],"usage":{"type":"tokens","input_tokens":2,"output_tokens":1,"total_tokens":3}}"#,
            ),
            "request-asr",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = registry()
        .decode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
            ApiType::AudioSpeechRecognition,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected transcription")
    };
    assert_eq!(output.value["segments"][0]["text"], "hello");
    assert_eq!(output.usage.unwrap().total_tokens, Some(3));
}

#[test]
fn audio_transcription_derives_file_extension_from_mime() {
    let audio = PublicResourceRef::base64("audio/mpeg".to_string(), STANDARD.encode(b"audio"));
    let materialized_context = context_with_resource(&audio, b"audio", "audio/mpeg", None);
    let transcription = AudioSpeechRecognitionRequest::new("ignored@instance", audio);
    let wire = registry()
        .encode(
            OPENAI_AUDIO_ADAPTER_ID,
            OPENAI_AUDIO_TRANSCRIPTIONS_OPERATION_ID,
            ApiType::AudioSpeechRecognition,
            &input(AiccCall::AudioSpeechRecognition(transcription)),
            &materialized_context,
        )
        .unwrap();
    let GoldenBody::Multipart(parts) = ProtocolContractHarness::default()
        .request(&wire)
        .unwrap()
        .body
    else {
        panic!("expected multipart")
    };
    let file = parts.iter().find(|part| part.name == "file").unwrap();
    assert_eq!(file.mime.as_deref(), Some("audio/mpeg"));
    assert_eq!(file.file_name.as_deref(), Some("audio-input.mp3"));
}

#[tokio::test]
async fn videos_cover_submit_status_content_cancel_and_validate_task_ids() {
    let registry = registry();
    let mut context = context();
    let mut text =
        VideoGenerateRequest::new("ignored@instance", Some("a cat playing piano".to_string()));
    text.output = Some(VideoOutputSpec {
        duration_seconds: Some(8.0),
        aspect_ratio: Some("16:9".into()),
        ..Default::default()
    });
    let contract = model_contract("openai", "sora-2");
    let parameters = plan_parameters(&contract, &text, &VideoMaterialFacts::new(), "sora-test");
    let codec_input = CodecInput {
        canonical_request: AiccCall::VideoGenerate(text),
        resolved_parameters: parameters.clone(),
    };
    let submit = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&codec_input),
        resolved_parameters: &parameters,
        context: &context,
    };
    let request = registry
        .encode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
            &submit,
        )
        .unwrap();
    assert_eq!(request.url, "https://api.openai.com/v1/videos");
    let GoldenBody::Multipart(parts) = ProtocolContractHarness::default()
        .request(&request)
        .unwrap()
        .body
    else {
        panic!("expected video multipart")
    };
    let field = |name: &str| {
        parts
            .iter()
            .find(|part| part.name == name)
            .map(|part| String::from_utf8(part.bytes.clone()).unwrap())
    };
    assert_eq!(field("seconds").as_deref(), Some("8"));
    assert_eq!(field("size").as_deref(), Some("1280x720"));

    let image = PublicResourceRef::base64("image/png".to_string(), "aW1hZ2U=".to_string());
    context.resources.insert(
        crate::resource::ResourceKey::from_ref(&image).into_string(),
        MaterializedResource::new(
            Bytes::from_static(b"image"),
            "image/png",
            Some("input.png".to_string()),
        )
        .unwrap(),
    );
    let mut animate =
        VideoGenerateRequest::new("ignored@instance", Some("animate the cat".to_string()));
    animate.conditions = vec![VideoCondition::Keyframe {
        id: "cat".into(),
        resource: image,
        position: KeyframePosition::Start,
    }];
    let image_parameters =
        plan_parameters(&contract, &animate, &VideoMaterialFacts::new(), "sora-test");
    let image_codec_input = CodecInput {
        canonical_request: AiccCall::VideoGenerate(animate),
        resolved_parameters: image_parameters.clone(),
    };
    let image_submit = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&image_codec_input),
        resolved_parameters: &image_parameters,
        context: &context,
    };
    let request = registry
        .encode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
            &image_submit,
        )
        .unwrap();
    let GoldenBody::Multipart(parts) = ProtocolContractHarness::default()
        .request(&request)
        .unwrap()
        .body
    else {
        panic!("expected video multipart")
    };
    assert!(parts
        .iter()
        .any(|part| part.name == "input_reference" && part.bytes == b"image"));

    let source_video =
        PublicResourceRef::base64("video/mp4".to_string(), STANDARD.encode(b"source-video"));
    let mut video_context = context_with_resource(
        &source_video,
        b"source-video",
        "video/mp4",
        Some("source.mp4"),
    );
    video_context
        .resources
        .get_mut(crate::resource::ResourceKey::from_ref(&source_video).as_str())
        .unwrap()
        .provider_artifact_id = Some("video_source".to_string());
    let video_codec_input = input(AiccCall::VideoEdit(VideoEditRequest::new(
        "ignored@instance",
        source_video.clone(),
        "change the color palette".to_string(),
    )));
    let video_parameters =
        BTreeMap::from([("provider_model_id".to_string(), json!("sora-test"))]);
    let video_submit = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&video_codec_input),
        resolved_parameters: &video_parameters,
        context: &video_context,
    };
    let request = registry
        .encode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoEdit,
            &video_submit,
        )
        .unwrap();
    assert_eq!(request.url, "https://api.openai.com/v1/videos/edits");
    let GoldenBody::Json(body) = ProtocolContractHarness::default()
        .request(&request)
        .unwrap()
        .body
    else {
        panic!("expected video edit JSON")
    };
    assert_eq!(body["video"]["id"], "video_source");

    let mut upload_context = video_context.clone();
    upload_context
        .resources
        .get_mut(crate::resource::ResourceKey::from_ref(&source_video).as_str())
        .unwrap()
        .provider_artifact_id = None;
    let video_upload_submit = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&video_codec_input),
        resolved_parameters: &video_parameters,
        context: &upload_context,
    };
    let request = registry
        .encode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoEdit,
            &video_upload_submit,
        )
        .unwrap();
    let GoldenBody::Multipart(parts) = ProtocolContractHarness::default()
        .request(&request)
        .unwrap()
        .body
    else {
        panic!("expected uploaded video edit multipart")
    };
    assert!(parts.iter().any(|part| {
        part.name == "video"
            && part.bytes == b"source-video"
            && part.file_name.as_deref() == Some("source.mp4")
    }));
    // The official edit body is the source video and the prompt only.
    assert_eq!(
        parts.iter().map(|part| part.name.as_str()).collect::<Vec<_>>(),
        ["video", "prompt"]
    );

    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("retry-after", "1")],
            Bytes::from_static(
                br#"{"id":"video_1","status":"queued","expires_at":1712697600}"#,
            ),
            "request-video",
            UNIX_EPOCH,
        )
        .unwrap();
    let NativeTaskOutput::Submitted(handle) = registry
        .decode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
            NativeTaskOperation::Submit,
            response,
        )
        .await
        .unwrap()
    else {
        panic!("expected submitted")
    };
    assert_eq!(handle.remote_task_id, "video_1");
    assert_eq!(
        handle
            .result_artifacts
            .get("video")
            .map(|artifact| artifact.id.as_str()),
        Some("video_1")
    );
    assert_eq!(handle.state, NativeTaskState::Queued);
    assert!(handle.cancel_supported);
    assert_eq!(
        handle.result_artifacts["video"].expires_at_ms,
        Some(1_712_697_600_000)
    );

    let status = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[],
            Bytes::from_static(
                br#"{"id":"video_1","status":"completed","expires_at":1712697700}"#,
            ),
            "request-status",
            UNIX_EPOCH,
        )
        .unwrap();
    let NativeTaskOutput::Status {
        result_artifacts, ..
    } = registry
        .decode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
            NativeTaskOperation::Status,
            status,
        )
        .await
        .unwrap()
    else {
        panic!("expected status")
    };
    assert_eq!(
        result_artifacts["video"].expires_at_ms,
        Some(1_712_697_700_000)
    );
    let failed_status = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[],
            Bytes::from_static(
                br#"{"id":"video_2","status":"failed","error":{"code":"safety_violation","message":"The prompt was rejected","misalignment":"policy"}}"#,
            ),
            "request-failed-status",
            UNIX_EPOCH,
        )
        .unwrap();
    let error = registry
        .decode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
            NativeTaskOperation::Status,
            failed_status,
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::ProviderRejected);
    assert_eq!(error.provider_code.as_deref(), Some("safety_violation"));
    assert_eq!(
        error.message,
        "OpenAI safety_violation: The prompt was rejected (misalignment: policy)"
    );
    assert_eq!(
        video_expires_at_ms(&json!({
            "created_at": 1_712_697_600_i64,
            "expires_at": null
        }))
        .unwrap(),
        Some(1_712_870_400_000)
    );

    for (operation, method, suffix) in [
        (NativeTaskOperation::Status, Method::GET, ""),
        (NativeTaskOperation::Result, Method::GET, "/content"),
        (NativeTaskOperation::Cancel, Method::DELETE, ""),
    ] {
        let input = NativeTaskInput {
            operation,
            remote_task_id: Some("video_1"),
            codec_input: None,
            resolved_parameters: &parameters,
            context: &context,
        };
        let request = registry
            .encode_native(
                OPENAI_VIDEOS_ADAPTER_ID,
                OPENAI_VIDEOS_OPERATION_ID,
                ApiType::VideoGenerate,
                &input,
            )
            .unwrap();
        assert_eq!(request.method, method);
        assert_eq!(
            request.url,
            format!("https://api.openai.com/v1/videos/video_1{suffix}")
        );
    }

    let invalid = NativeTaskInput {
        operation: NativeTaskOperation::Status,
        remote_task_id: Some("../secret"),
        codec_input: None,
        resolved_parameters: &parameters,
        context: &context,
    };
    assert!(registry
        .encode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
            &invalid,
        )
        .is_err());

    let content = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("content-type", "video/mp4")],
            Bytes::from_static(b"video"),
            "request-content",
            UNIX_EPOCH,
        )
        .unwrap();
    let NativeTaskOutput::Result(output) = registry
        .decode_native(
            OPENAI_VIDEOS_ADAPTER_ID,
            OPENAI_VIDEOS_OPERATION_ID,
            ApiType::VideoGenerate,
            NativeTaskOperation::Result,
            content,
        )
        .await
        .unwrap()
    else {
        panic!("expected result")
    };
    assert_eq!(output.artifacts[0].mime.as_deref(), Some("video/mp4"));

    let cancelled = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[],
            Bytes::from_static(br#"{"id":"video_1","deleted":true}"#),
            "request-cancel",
            UNIX_EPOCH,
        )
        .unwrap();
    assert!(matches!(
        registry
            .decode_native(
                OPENAI_VIDEOS_ADAPTER_ID,
                OPENAI_VIDEOS_OPERATION_ID,
                ApiType::VideoGenerate,
                NativeTaskOperation::Cancel,
                cancelled,
            )
            .await
            .unwrap(),
        NativeTaskOutput::Cancelled { accepted: true }
    ));
}

#[test]
fn rejects_foreign_credentials_and_ignores_seed_and_stop() {
    let mut bad_context = context();
    bad_context.credential =
        Some(ResolvedCredential::named_header("secret://key", "x-api-key", "secret").unwrap());
    let request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    assert_eq!(
        registry()
            .encode(
                OPENAI_RESPONSES_ADAPTER_ID,
                OPENAI_RESPONSES_OPERATION_ID,
                ApiType::Llm,
                &input(AiccCall::ChatCompletionsCreate(request.clone())),
                &bad_context,
            )
            .unwrap_err()
            .kind,
        ProtocolErrorKind::Authentication
    );
    let mut request = request;
    request.seed = Some(7);
    request.stop = vec!["END".to_string()];
    let wire = registry()
        .encode(
            OPENAI_RESPONSES_ADAPTER_ID,
            OPENAI_RESPONSES_OPERATION_ID,
            ApiType::Llm,
            &input(AiccCall::ChatCompletionsCreate(request)),
            &context(),
        )
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert!(body.get("seed").is_none());
    assert!(body.get("stop").is_none());
}
