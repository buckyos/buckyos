use super::*;
use crate::protocol::{
    CodecContext, CodecInput, CodecLimits, CodecRegistry, GoldenBody, MaterializedResource,
    ProtocolContractHarness, ResolvedCredential,
};
use buckyos_api::{AiToolSpec, LlmChatInvokeRequest, LlmResponseFormat};
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use reqwest::header::{HeaderValue, AUTHORIZATION};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

const FAKE_DERIVED_ADAPTER_ID: &str = "fake-chat-completions-dialect";

#[derive(Debug)]
struct FakeDerivedDialect;

impl OpenAiChatCompletionsDialect for FakeDerivedDialect {
    fn token_limit_parameter(&self) -> ChatCompletionsTokenLimitParameter {
        ChatCompletionsTokenLimitParameter::MaxTokens
    }

    fn allows_unmapped_message_content(&self, role: AiRole, content: &AiContent) -> bool {
        role == AiRole::Assistant && matches!(content, AiContent::Thinking { .. })
    }

    fn transform_resolved_parameter(
        &self,
        name: &str,
        value: &Value,
    ) -> ProtocolResultValue<Option<(String, Value)>> {
        if name != "fake_routing" {
            return Ok(None);
        }
        if !value.is_object() {
            return Err(ProtocolError::invalid_request(
                "fake_routing must be an object",
            ));
        }
        Ok(Some(("fake_route".to_string(), value.clone())))
    }

    fn transform_request(
        &self,
        request: &LlmChatInvokeRequest,
        body: &mut Map<String, Value>,
        headers: &mut HeaderMap,
        _context: &super::CodecContext,
    ) -> ProtocolResultValue<()> {
        headers.insert("x-fake-dialect", HeaderValue::from_static("enabled"));
        let thinking = request
            .messages
            .iter()
            .flat_map(|message| &message.content)
            .find_map(|content| match content {
                AiContent::Thinking { text, .. } => text.clone(),
                _ => None,
            });
        if let Some(thinking) = thinking {
            let message = body
                .get_mut("messages")
                .and_then(Value::as_array_mut)
                .and_then(|messages| messages.last_mut())
                .and_then(Value::as_object_mut)
                .ok_or_else(|| {
                    ProtocolError::invalid_request(
                        "fake dialect expected an encoded assistant message",
                    )
                })?;
            message.insert("reasoning_content".to_string(), Value::String(thinking));
        }
        Ok(())
    }

    fn transform_immediate_response(
        &self,
        response: &mut Map<String, Value>,
    ) -> ProtocolResultValue<ChatCompletionsImmediateExtensions> {
        let message = response
            .get_mut("choices")
            .and_then(Value::as_array_mut)
            .and_then(|choices| choices.first_mut())
            .and_then(Value::as_object_mut)
            .and_then(|choice| choice.get_mut("message"))
            .and_then(Value::as_object_mut)
            .ok_or_else(|| ProtocolError::invalid_response("fake message is missing"))?;
        let thinking = message
            .remove("reasoning_content")
            .and_then(|value| value.as_str().map(str::to_string))
            .ok_or_else(|| ProtocolError::invalid_response("fake thinking is missing"))?;
        let metadata = response
            .remove("fake_metadata")
            .ok_or_else(|| ProtocolError::invalid_response("fake metadata is missing"))?;
        Ok(ChatCompletionsImmediateExtensions {
            content: vec![
                AiContent::Thinking {
                    source: buckyos_api::ProviderStateCoordinate::unbound(),
                    summary: None,
                    text: Some(thinking),
                    provider_metadata: None,
                },
                AiContent::ProviderState {
                    source: buckyos_api::ProviderStateCoordinate::unbound(),
                    provider: "fake".to_string(),
                    value: metadata,
                },
            ],
            usage: Some(AiUsage {
                input_tokens: Some(11),
                output_tokens: Some(7),
                total_tokens: Some(18),
                request_units: None,
                ..AiUsage::default()
            }),
        })
    }

    fn transform_stream_chunk(
        &self,
        chunk: &mut Map<String, Value>,
    ) -> ProtocolResultValue<ChatCompletionsStreamExtensions> {
        let mut extensions = ChatCompletionsStreamExtensions::default();
        if let Some(metadata) = chunk.remove("fake_metadata") {
            extensions.content.push(AiContent::ProviderState {
                source: buckyos_api::ProviderStateCoordinate::unbound(),
                provider: "fake".to_string(),
                value: metadata,
            });
        }
        let Some(delta) = chunk
            .get_mut("choices")
            .and_then(Value::as_array_mut)
            .and_then(|choices| choices.first_mut())
            .and_then(Value::as_object_mut)
            .and_then(|choice| choice.get_mut("delta"))
            .and_then(Value::as_object_mut)
        else {
            return Ok(extensions);
        };
        extensions.thinking_delta = delta
            .remove("reasoning_content")
            .and_then(|value| value.as_str().map(str::to_string));
        if let Some(tool_calls) = delta.remove("fake_tool_stream") {
            delta.insert("tool_calls".to_string(), tool_calls);
        }
        Ok(extensions)
    }
}

fn fake_derived_registration() -> (AdapterDescriptor, CodecRegistration) {
    let operation = openai_chat_completions_adapter().0.operations
        [OPENAI_CHAT_COMPLETIONS_OPERATION_ID]
        .clone();
    let codec = OpenAiChatCompletionsCodec::with_dialect_api_type_and_descriptor(
        Arc::new(FakeDerivedDialect),
        ApiType::Llm,
        operation.clone(),
    );
    (
        AdapterDescriptor {
            protocol_family_id: OPENAI_PROTOCOL_FAMILY_ID.to_string(),
            protocol_adapter_id: FAKE_DERIVED_ADAPTER_ID.to_string(),
            interface_generation: "fake-v1".to_string(),
            base_adapter_id: Some(OPENAI_CHAT_COMPLETIONS_ADAPTER_ID.to_string()),
            status: AdapterStatus::Stable,
            custom_provider_selectable: false,
            default_base_url: crate::protocol::DEFAULT_CLIENT_BASE_URL.to_owned(),
            probe: None,
            credential: crate::protocol::AdapterCredentialContract::bearer(),
            operations: BTreeMap::from([(operation.operation_id.clone(), operation)]),
        },
        CodecRegistration {
            operation_codecs: vec![Arc::new(codec)],
            native_task_codecs: Vec::new(),
        },
    )
}

fn codec() -> OpenAiChatCompletionsCodec {
    OpenAiChatCompletionsCodec::new()
}

fn context(base_url: &str) -> CodecContext {
    CodecContext {
        state_namespace: None,
        base_url: base_url.to_string(),
        state_coordinate: buckyos_api::ProviderStateCoordinate {
            provider_profile_id: "openai".into(),
            adapter_type: OPENAI_CHAT_COMPLETIONS_ADAPTER_ID.into(),
            origin_provider: "openai".into(),
            origin_model: "test-model".into(),
        },
        credential: Some(ResolvedCredential::bearer("secret://chat", "test-secret").unwrap()),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(30),
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 1024 * 1024,
        },
    }
}

fn input(request: LlmChatInvokeRequest, extra: &[(&str, Value)]) -> CodecInput {
    let mut resolved_parameters = BTreeMap::from([(
        "provider_model_id".to_string(),
        Value::String("provider-model".to_string()),
    )]);
    for (name, value) in extra {
        resolved_parameters.insert((*name).to_string(), value.clone());
    }
    CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters,
    }
}

fn encode(
    codec: &OpenAiChatCompletionsCodec,
    input: &CodecInput,
    context: &CodecContext,
) -> ProtocolResultValue<HttpRequest> {
    codec.encode(&CodecCall {
        api_type: ApiType::Llm,
        input,
        context,
    })
}

fn success_response(body: Value) -> HttpResponse {
    HttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Bytes::from(serde_json::to_vec(&body).unwrap()),
        request_id: "request-1".to_string(),
        retry_after: None,
    }
}

#[test]
fn registers_chat_completion_bindings_without_responses_fallback() {
    let (descriptor, codecs) = openai_chat_completions_adapter();
    descriptor.validate().unwrap();
    assert_eq!(descriptor.protocol_family_id, "openai");
    assert_eq!(
        descriptor.protocol_adapter_id,
        OPENAI_CHAT_COMPLETIONS_ADAPTER_ID
    );
    assert_eq!(descriptor.base_adapter_id, None);
    assert_eq!(descriptor.operations.len(), 1);
    let operation = &descriptor.operations[OPENAI_CHAT_COMPLETIONS_OPERATION_ID];
    assert_eq!(operation.bindings.len(), 5);
    assert_eq!(
        operation.bindings[3].api_type,
        ApiType::AudioSpeechRecognition
    );
    assert_eq!(operation.bindings[3].default_priority, 0);
    // The only Chat Completions binding of audio.caption: the default.
    assert_eq!(operation.bindings[4].api_type, ApiType::AudioCaption);
    assert_eq!(operation.bindings[4].default_priority, 1);
    assert_eq!(operation.bindings[0].api_type, ApiType::Llm);
    assert_eq!(
        operation.bindings[0].execution_modes,
        BTreeSet::from([ExecutionMode::Immediate, ExecutionMode::Stream])
    );
    assert_eq!(operation.bindings[1].api_type, ApiType::VisionOcr);
    assert_eq!(
        operation.bindings[1].execution_modes,
        BTreeSet::from([ExecutionMode::Immediate])
    );
    assert_eq!(operation.bindings[2].api_type, ApiType::VisionCaption);
    assert_eq!(
        operation.bindings[2].execution_modes,
        BTreeSet::from([ExecutionMode::Immediate])
    );

    let mut registry = CodecRegistry::default();
    registry.register_codecs(descriptor, codecs).unwrap();
    assert!(registry
        .operation_descriptor(
            OPENAI_CHAT_COMPLETIONS_ADAPTER_ID,
            OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
            ApiType::Llm,
        )
        .is_ok());
    assert!(registry.adapter("openai-responses").is_none());
}

#[tokio::test]
async fn fake_derived_adapter_reuses_request_immediate_and_stream_hooks() {
    let mut registry = CodecRegistry::default();
    let (base_descriptor, base_codecs) = openai_chat_completions_adapter();
    registry
        .register_codecs(base_descriptor, base_codecs)
        .unwrap();
    let (derived_descriptor, derived_codecs) = fake_derived_registration();
    assert_eq!(
        derived_descriptor.base_adapter_id.as_deref(),
        Some(OPENAI_CHAT_COMPLETIONS_ADAPTER_ID)
    );
    registry
        .register_codecs(derived_descriptor, derived_codecs)
        .unwrap();

    let mut request = LlmChatInvokeRequest::new(
        "model@provider",
        vec![
            AiMessage::text(AiRole::User, "hello"),
            AiMessage::new(
                AiRole::Assistant,
                vec![AiContent::Thinking {
                    source: context("https://fake.example/v1").state_coordinate,
                    summary: None,
                    text: Some("prior thought".to_string()),
                    provider_metadata: None,
                }],
            ),
        ],
    );
    request.max_output_tokens = Some(42);
    request.execution_mode = AiccExecutionMode::Stream;
    let derived_input = input(request, &[("fake_routing", json!({"order": ["primary"]}))]);
    let wire = registry
        .encode(
            FAKE_DERIVED_ADAPTER_ID,
            OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
            ApiType::Llm,
            &derived_input,
            &context("https://fake.example/v1"),
        )
        .unwrap();
    assert_eq!(wire.headers["x-fake-dialect"], "enabled");
    let HttpBody::Json(body) = wire.body else {
        panic!("expected fake derived JSON body")
    };
    assert_eq!(body["max_tokens"], 42);
    assert!(body.get("max_completion_tokens").is_none());
    assert_eq!(body["fake_route"]["order"][0], "primary");
    assert_eq!(body["messages"][1]["reasoning_content"], "prior thought");

    let standard_input = input(
        LlmChatInvokeRequest::new(
            "model@provider",
            vec![AiMessage::text(AiRole::User, "hello")],
        ),
        &[("fake_routing", json!({"order": ["primary"]}))],
    );
    assert_eq!(
        registry
            .encode(
                OPENAI_CHAT_COMPLETIONS_ADAPTER_ID,
                OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
                ApiType::Llm,
                &standard_input,
                &context("https://standard.example/v1"),
            )
            .unwrap_err()
            .kind,
        ProtocolErrorKind::InvalidRequest
    );

    let ProtocolExecution::Immediate(output) = registry
        .decode(
            FAKE_DERIVED_ADAPTER_ID,
            OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
            ApiType::Llm,
            success_response(json!({
                "object": "chat.completion",
                "choices": [{
                    "index": 0,
                    "message": {
                        "role": "assistant",
                        "content": "answer",
                        "reasoning_content": "derived thought"
                    },
                    "finish_reason": "stop"
                }],
                "usage": {"vendor_shape": true},
                "fake_metadata": {"route": "primary"}
            })),
        )
        .await
        .unwrap()
    else {
        panic!("expected fake derived immediate output")
    };
    assert_eq!(output.value["message"]["content"][0]["text"], "answer");
    assert_eq!(
        output.value["message"]["content"][1]["text"],
        "derived thought"
    );
    assert_eq!(
        output.value["message"]["content"][2]["value"]["route"],
        "primary"
    );
    assert_eq!(output.usage.unwrap().total_tokens, Some(18));

    let chunks = vec![
        Ok(Bytes::from_static(
            b"data: {\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"plan-\",\"content\":\"Hi\"},\"finish_reason\":null}]}\n\n",
        )),
        Ok(Bytes::from_static(
            b"data: {\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"done\",\"fake_tool_stream\":[{\"index\":0,\"id\":\"call-1\",\"type\":\"function\",\"function\":{\"name\":\"tool\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        )),
        Ok(Bytes::from_static(
            b"data: {\"object\":\"chat.completion.chunk\",\"choices\":[],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":3,\"total_tokens\":5},\"fake_metadata\":{\"route\":\"stream-primary\"}}\n\n",
        )),
        Ok(Bytes::from_static(b"data: [DONE]\n\n")),
    ];
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let mut stream = registry
        .decode_stream(
            FAKE_DERIVED_ADAPTER_ID,
            OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
            ApiType::Llm,
            StreamingHttpResponse {
                status: StatusCode::OK,
                headers,
                body: Box::pin(stream::iter(chunks)),
                request_id: "fake-stream".to_string(),
                retry_after: None,
            },
        )
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Some(event) = stream.events.next().await {
        events.push(event.unwrap());
    }
    assert!(events.iter().any(|event| matches!(
        event,
        ProtocolEvent::Delta(value)
            if value == &json!({"type": "thinking_delta", "text": "plan-"})
    )));
    let ProtocolEvent::Final(output) = events.last().unwrap() else {
        panic!("expected fake derived final output")
    };
    assert_eq!(output.value["message"]["content"][0]["text"], "plan-done");
    assert_eq!(output.value["message"]["content"][1]["text"], "Hi");
    assert_eq!(output.value["tool_calls"][0]["call_id"], "call-1");
    assert_eq!(
        output.value["message"]["content"][3]["value"]["route"],
        "stream-primary"
    );
    assert_eq!(output.usage.as_ref().unwrap().total_tokens, Some(5));
}

#[test]
fn encodes_canonical_messages_tools_structured_output_and_stream_options() {
    let mut request = LlmChatInvokeRequest::new(
        "must-not-be-used@provider",
        vec![
            AiMessage::text(AiRole::System, "system"),
            AiMessage::text(AiRole::Developer, "developer"),
            AiMessage::new(
                AiRole::User,
                vec![
                    AiContent::Text {
                        text: "inspect".to_string(),
                    },
                    AiContent::Image {
                        source: ResourceRef::Base64 {
                            mime: "image/png".to_string(),
                            data_base64: "aW1hZ2U=".to_string(),
                        },
                    },
                ],
            ),
            AiMessage::new(
                AiRole::Assistant,
                vec![AiContent::ToolUse {
                    call_id: "call-1".to_string(),
                    name: "weather".to_string(),
                    args: HashMap::from([("city".to_string(), json!("Paris"))]),
                }],
            ),
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::ToolResult {
                    call_id: "call-1".to_string(),
                    content: vec![AiToolResultContent::Text {
                        text: "sunny".to_string(),
                    }],
                    is_error: false,
                }],
            ),
        ],
    );
    request.tools = vec![AiToolSpec {
        tool_type: "function".to_string(),
        name: "weather".to_string(),
        description: "Weather lookup".to_string(),
        args_json_schema: json!({"type": "object"}),
        output_schema: None,
    }];
    request.response_format = Some(LlmResponseFormat::json_schema(
        Some("weather_result".to_string()),
        json!({"type": "object"}),
        Some(true),
    ));
    request.temperature = Some(0.5);
    request.top_p = Some(0.9);
    request.max_output_tokens = Some(256);
    request.seed = Some(7);
    request.stop = vec!["STOP".to_string()];
    request.execution_mode = AiccExecutionMode::Stream;
    let input = input(
        request,
        &[
            ("tool_choice", json!("auto")),
            ("parallel_tool_calls", json!(true)),
        ],
    );
    let wire = encode(&codec(), &input, &context("https://gateway.example/api/v1")).unwrap();
    let golden = ProtocolContractHarness::default().request(&wire).unwrap();
    assert_eq!(golden.method, "POST");
    assert_eq!(
        golden.url,
        "https://gateway.example/api/v1/chat/completions"
    );
    assert_eq!(golden.headers["authorization"], "[REDACTED]");
    let GoldenBody::Json(body) = golden.body else {
        panic!("expected JSON request")
    };
    assert_eq!(body["model"], "provider-model");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["role"], "developer");
    assert_eq!(
        body["messages"][2]["content"][1]["image_url"]["url"],
        "data:image/png;base64,aW1hZ2U="
    );
    assert_eq!(
        body["messages"][3]["tool_calls"][0]["function"]["arguments"],
        r#"{"city":"Paris"}"#
    );
    assert_eq!(body["messages"][4]["tool_call_id"], "call-1");
    assert_eq!(body["tools"][0]["function"]["parameters"]["type"], "object");
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert_eq!(body["max_completion_tokens"], 256);
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert!(body.get("execution_mode").is_none());
}

#[test]
fn rejects_unlowered_resources_unknown_parameters_and_missing_credentials() {
    let request = LlmChatInvokeRequest::new(
        "model@provider",
        vec![AiMessage::new(
            AiRole::User,
            vec![AiContent::Image {
                source: ResourceRef::named_object(ndn_lib::ObjId::new("chunk:123456").unwrap()),
            }],
        )],
    );
    let resource_input = input(request, &[]);
    assert_eq!(
        encode(
            &codec(),
            &resource_input,
            &context("https://example.test/v1"),
        )
        .unwrap_err()
        .kind,
        ProtocolErrorKind::InvalidRequest
    );

    let request = LlmChatInvokeRequest::new(
        "model@provider",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    let unknown_parameter_input = input(request.clone(), &[("extra_body", json!({"x": 1}))]);
    assert_eq!(
        encode(
            &codec(),
            &unknown_parameter_input,
            &context("https://example.test/v1"),
        )
        .unwrap_err()
        .kind,
        ProtocolErrorKind::InvalidRequest
    );

    let mut missing_credential_context = context("https://example.test/v1");
    missing_credential_context.credential = None;
    assert_eq!(
        encode(&codec(), &input(request, &[]), &missing_credential_context)
            .unwrap_err()
            .kind,
        ProtocolErrorKind::Authentication
    );
}

#[test]
fn rejects_base_unsupported_thinking_and_non_stream_options() {
    let thinking_request = LlmChatInvokeRequest::new(
        "model@provider",
        vec![AiMessage::new(
            AiRole::Assistant,
            vec![AiContent::Thinking {
                source: buckyos_api::ProviderStateCoordinate::unbound(),
                summary: Some("private reasoning".to_string()),
                text: None,
                provider_metadata: None,
            }],
        )],
    );
    assert_eq!(
        encode(
            &codec(),
            &input(thinking_request, &[]),
            &context("https://example.test/v1"),
        )
        .unwrap_err()
        .kind,
        ProtocolErrorKind::UnsupportedOperation
    );

    let request = LlmChatInvokeRequest::new(
        "model@provider",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    assert_eq!(
        encode(
            &codec(),
            &input(
                request,
                &[("stream_options", json!({"include_usage": true}))]
            ),
            &context("https://example.test/v1"),
        )
        .unwrap_err()
        .kind,
        ProtocolErrorKind::InvalidRequest
    );
}

#[tokio::test]
async fn decodes_text_refusal_tool_calls_finish_reason_and_usage() {
    let response = success_response(json!({
        "id": "chatcmpl-1",
        "object": "chat.completion",
        "created": 1,
        "model": "provider-model",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "answer",
                "refusal": "restricted",
                "tool_calls": [{
                    "id": "call-1",
                    "type": "function",
                    "function": {
                        "name": "weather",
                        "arguments": "{\"city\":\"Paris\"}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": {
            "prompt_tokens": 5,
            "completion_tokens": 4,
            "total_tokens": 9
        }
    }));
    let ProtocolExecution::Immediate(output) = codec().decode(response).await.unwrap() else {
        panic!("expected immediate output")
    };
    assert_eq!(output.value["finish_reason"], "tool_calls");
    assert_eq!(output.value["message"]["content"][0]["text"], "answer");
    assert_eq!(
        output.value["message"]["content"][1]["provider"],
        OPENAI_PROVIDER_NAMESPACE
    );
    assert_eq!(output.value["tool_calls"][0]["call_id"], "call-1");
    assert_eq!(output.value["tool_calls"][0]["args"]["city"], "Paris");
    assert_eq!(output.usage.unwrap().total_tokens, Some(9));
}

#[tokio::test]
async fn maps_official_error_shape_status_request_id_and_retry_after() {
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::TOO_MANY_REQUESTS,
            &[("retry-after", "3")],
            Bytes::from_static(
                br#"{"error":{"message":"slow down","type":"rate_limit_error","code":"rate_limit"}}"#,
            ),
            "request-rate",
            UNIX_EPOCH,
        )
        .unwrap();
    let error = codec().decode(response).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert!(error.message.contains("rate_limit"));
    assert_eq!(error.request_id.as_deref(), Some("request-rate"));
    assert_eq!(error.retry_after, Some(Duration::from_secs(3)));

    // A null code is no code: the error type labels the message.
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::BAD_REQUEST,
            &[],
            Bytes::from_static(
                br#"{"error":{"message":"audio is too long","type":"invalid_request_error","param":null,"code":null}}"#,
            ),
            "request-null-code",
            UNIX_EPOCH,
        )
        .unwrap();
    let error = codec().decode(response).await.unwrap_err();
    assert_eq!(error.provider_code, None);
    assert_eq!(error.http_status, Some(400));
    assert_eq!(
        error.message,
        "OpenAI HTTP 400 Bad Request invalid_request_error: audio is too long"
    );

    // llama.cpp's server sends the HTTP status as a numeric code.
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::UNAUTHORIZED,
            &[],
            Bytes::from_static(
                br#"{"error":{"message":"Invalid API Key","type":"authentication_error","code":401}}"#,
            ),
            "request-numeric-code",
            UNIX_EPOCH,
        )
        .unwrap();
    let error = codec().decode(response).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Authentication);
    assert_eq!(error.provider_code.as_deref(), Some("401"));
    assert_eq!(error.http_status, Some(401));
    assert_eq!(
        error.message,
        "OpenAI HTTP 401 Unauthorized authentication_error: Invalid API Key"
    );
}

#[tokio::test]
async fn a_long_retry_after_or_a_lasting_condition_is_not_retried_on_the_same_model() {
    for (headers, code) in [
        (&[("retry-after", "60")][..], "resource_busy"),
        (&[][..], "insufficient_memory"),
        (&[][..], "model_load_timeout"),
    ] {
        let response = ProtocolContractHarness::default()
            .response(
                StatusCode::SERVICE_UNAVAILABLE,
                headers,
                format!(
                    r#"{{"error":{{"message":"m","type":"server_error","code":"{code}"}}}}"#
                ),
                "request-unavailable",
                UNIX_EPOCH,
            )
            .unwrap();
        let error = codec().decode(response).await.unwrap_err();
        assert_eq!(error.provider_code.as_deref(), Some(code));
        assert!(!error.retry_same_model(), "{code}");
        assert!(error.allows_model_failover(), "{code}");
    }
}

#[tokio::test]
async fn context_length_code_maps_to_its_own_kind_in_responses_and_streams() {
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::BAD_REQUEST,
            &[],
            Bytes::from_static(
                br#"{"error":{"message":"maximum context length is 128000 tokens","type":"invalid_request_error","code":"context_length_exceeded"}}"#,
            ),
            "request-context",
            UNIX_EPOCH,
        )
        .unwrap();
    let error = codec().decode(response).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::ContextLengthExceeded);
    assert_eq!(
        error.provider_code.as_deref(),
        Some("context_length_exceeded")
    );
    let public: buckyos_api::AiccError = error.into();
    assert_eq!(
        public.code,
        buckyos_api::AiccErrorCode::ContextLengthExceeded
    );
    assert!(!public.retriable);

    let mut state = ChatCompletionStreamState::default();
    let error = apply_stream_chunk(
        r#"{"error":{"message":"too long","code":"context_length_exceeded"}}"#,
        &mut state,
        &StandardChatCompletionsDialect,
    )
    .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::ContextLengthExceeded);
    assert_eq!(
        error.provider_code.as_deref(),
        Some("context_length_exceeded")
    );
    // Other in-stream errors keep the transport kind; a message that
    // merely mentions the context is not guessed.
    let error = apply_stream_chunk(
        r#"{"error":{"message":"maximum context length exceeded","code":"server_error"}}"#,
        &mut state,
        &StandardChatCompletionsDialect,
    )
    .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert_eq!(error.provider_code, None);
}

#[tokio::test]
async fn incrementally_decodes_fragmented_text_tool_arguments_usage_and_done() {
    let chunks = vec![
        Ok(Bytes::from_static(
            b"data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
        )),
        Ok(Bytes::from_static(
            b"data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\",\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"type\":\"function\",\"function\":{\"name\":\"weather\",\"arguments\":\"{\\\"city\\\":\"}}]},\"finish_reason\":null}]}\n\n",
        )),
        Ok(Bytes::from_static(
            b"data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Paris\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        )),
        Ok(Bytes::from_static(
            b"data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":4,\"total_tokens\":9}}\n\n",
        )),
        Ok(Bytes::from_static(b"data: [DO")),
        Ok(Bytes::from_static(b"NE]\n\n")),
    ];
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let response = StreamingHttpResponse {
        status: StatusCode::OK,
        headers,
        body: Box::pin(stream::iter(chunks)),
        request_id: "request-stream".to_string(),
        retry_after: None,
    };
    let mut stream = codec().decode_stream(response).await.unwrap();
    let mut deltas = Vec::new();
    let mut final_output = None;
    while let Some(event) = stream.events.next().await {
        match event.unwrap() {
            ProtocolEvent::Delta(delta) => deltas.push(delta),
            ProtocolEvent::Final(output) => final_output = Some(output),
            ProtocolEvent::Progress(_) => {}
        }
    }
    assert_eq!(deltas[0], json!({"type": "text_delta", "text": "Hel"}));
    assert!(deltas
        .iter()
        .any(|delta| delta["type"] == "tool_call_delta"));
    let final_output = final_output.expect("final output");
    assert_eq!(final_output.value["message"]["content"][0]["text"], "Hello");
    assert_eq!(final_output.value["tool_calls"][0]["call_id"], "call-1");
    assert_eq!(final_output.value["tool_calls"][0]["args"]["city"], "Paris");
    assert_eq!(final_output.value["finish_reason"], "tool_calls");
    assert_eq!(final_output.usage.unwrap().total_tokens, Some(9));
}

#[tokio::test]
async fn rejects_stream_without_done_and_invalid_tool_arguments() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let response = StreamingHttpResponse {
        status: StatusCode::OK,
        headers,
        body: Box::pin(stream::once(async {
            Ok(Bytes::from_static(
                b"data: {\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n",
            ))
        })),
        request_id: "request-disconnect".to_string(),
        retry_after: None,
    };
    let mut stream = codec().decode_stream(response).await.unwrap();
    assert!(stream.events.next().await.unwrap().is_ok());
    let error = stream.events.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::InvalidResponse);
    assert_eq!(error.request_id.as_deref(), Some("request-disconnect"));

    let response = success_response(json!({
        "object": "chat.completion",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call-1",
                    "type": "function",
                    "function": {"name": "tool", "arguments": "not-json"}
                }]
            },
            "finish_reason": "tool_calls"
        }]
    }));
    assert_eq!(
        codec().decode(response).await.unwrap_err().kind,
        ProtocolErrorKind::InvalidResponse
    );
}

#[tokio::test]
async fn kimi_and_glm_share_the_identical_base_contract() {
    let consumers = [
        ("vendor-chat", "https://provider.example/api/v1"),
        ("kimi-chat", "https://kimi.example/v1"),
        ("glm-chat", "https://glm.example/api/paas/v4"),
    ];
    for (consumer, base_url) in consumers {
        let request = LlmChatInvokeRequest::new(
            "model@provider",
            vec![AiMessage::text(AiRole::User, "hello")],
        );
        let wire = encode(&codec(), &input(request, &[]), &context(base_url))
            .unwrap_or_else(|error| panic!("{consumer} base encode failed: {error}"));
        assert_eq!(wire.url, format!("{base_url}/chat/completions"));
        let ProtocolExecution::Immediate(output) = codec()
            .decode(success_response(json!({
                "object": "chat.completion",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": "ok"},
                    "finish_reason": "stop"
                }],
                "usage": {
                    "prompt_tokens": 1,
                    "completion_tokens": 1,
                    "total_tokens": 2
                }
            })))
            .await
            .unwrap_or_else(|error| panic!("{consumer} base decode failed: {error}"))
        else {
            panic!("{consumer} did not use immediate base contract")
        };
        assert_eq!(output.value["message"]["content"][0]["text"], "ok");
    }
}

#[test]
fn named_object_uses_the_resource_manager_key_and_fails_closed() {
    let source = ResourceRef::named_object(ndn_lib::ObjId::new("chunk:123456").unwrap());
    let missing = encode_image_url(&source, &context("https://example.test/v1")).unwrap_err();
    assert_eq!(missing.kind, ProtocolErrorKind::InvalidRequest);
    assert!(!format!("{missing:?}").contains("chunk:123456"));

    let mut context = context("https://example.test/v1");
    context.resources.insert(
        crate::resource::ResourceKey::from_ref(&source).into_string(),
        MaterializedResource::new(Bytes::from_static(b"image"), "image/png", None).unwrap(),
    );
    assert_eq!(
        encode_image_url(&source, &context).unwrap(),
        "data:image/png;base64,aW1hZ2U="
    );
}

#[test]
fn debug_and_golden_contract_do_not_expose_credentials() {
    let request = LlmChatInvokeRequest::new(
        "model@provider",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    let input = input(request, &[]);
    let context = context("https://example.test/v1");
    let wire = encode(&codec(), &input, &context).unwrap();
    let rendered = format!("{context:?} {wire:?}");
    assert!(!rendered.contains("test-secret"));
    let golden = ProtocolContractHarness::default().request(&wire).unwrap();
    assert_eq!(golden.headers[AUTHORIZATION.as_str()], "[REDACTED]");
}

#[test]
fn error_response_keeps_provider_code_for_model_unavailable_classification() {
    let response = success_response(json!({
        "error": {
            "code": "1210",
            "message": "该模型始终思考，不支持关闭思考；请使用 low、high 或 max。"
        }
    }));
    let error = decode_error_response(response);
    assert_eq!(error.provider_code.as_deref(), Some("1210"));
    assert!(error.is_model_unavailable());
}
