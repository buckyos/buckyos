use super::*;
use crate::protocol::{
    CodecContext, CodecInput, CodecLimits, CodecRegistry, GoldenBody, ProtocolContractHarness,
    ResolvedCredential,
};
use buckyos_api::{AiToolSpec, LlmChatInvokeRequest};
use bytes::Bytes;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

fn codec() -> ClaudeMessagesCodec {
    ClaudeMessagesCodec::new()
}

fn context() -> CodecContext {
    CodecContext {
        state_namespace: None,
        base_url: "https://api.anthropic.com/v1".to_string(),
        state_coordinate: buckyos_api::ProviderStateCoordinate {
            provider_profile_id: "claude".into(),
            adapter_type: "claude-messages".into(),
            origin_provider: "anthropic".into(),
            origin_model: "test-model".into(),
        },
        credential: Some(
            ResolvedCredential::named_header("ref:claude", "x-api-key", "secret-key").unwrap(),
        ),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(30),
            max_request_bytes: MAX_REQUEST_BYTES,
            max_response_bytes: MAX_RESPONSE_BYTES,
        },
    }
}

fn input(request: LlmChatInvokeRequest, extra: &[(&str, Value)]) -> CodecInput {
    let mut resolved_parameters = BTreeMap::from([(
        "provider_model_id".to_string(),
        Value::String("claude-test".to_string()),
    )]);
    for (name, value) in extra {
        resolved_parameters.insert((*name).to_string(), value.clone());
    }
    CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(request),
        resolved_parameters,
    }
}

#[test]
fn registers_a_single_reusable_messages_operation() {
    let codec = codec();
    let descriptor = codec.adapter_descriptor();
    descriptor.validate().unwrap();
    assert_eq!(descriptor.protocol_family_id, "claude");
    assert_eq!(descriptor.protocol_adapter_id, "claude-messages");
    assert_eq!(descriptor.operations.len(), 1);
    assert!(descriptor.operations[CLAUDE_MESSAGES_OPERATION_ID]
        .binding(ApiType::Llm)
        .unwrap()
        .execution_modes
        .contains(&ExecutionMode::Stream));

    let mut registry = CodecRegistry::default();
    registry
        .register(
            descriptor,
            vec![
                Arc::new(codec),
                Arc::new(ClaudeMessagesCodec::new_for(ApiType::VisionOcr)),
                Arc::new(ClaudeMessagesCodec::new_for(ApiType::VisionCaption)),
            ],
        )
        .unwrap();
    assert!(registry
        .operation_descriptor(
            CLAUDE_MESSAGES_ADAPTER_ID,
            CLAUDE_MESSAGES_OPERATION_ID,
            ApiType::Llm,
        )
        .is_ok());
}

#[test]
fn rejects_omitted_max_tokens_for_anthropic_messages() {
    let request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    let input = input(request, &[]);
    let context = context();
    let error = codec()
        .encode(&CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context,
        })
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::InvalidRequest);
    assert!(error.message.contains("requires max_output_tokens"));
}

#[test]
fn maps_ocr_images_to_image_blocks_and_pdfs_to_document_blocks() {
    let context = context();
    let image = VisionOcrRequest::new(
        "claude-test@instance",
        ResourceRef::base64("image/png".to_string(), "aW1hZ2U=".to_string()),
    );
    let image_request = ocr_chat_request(&image, &context).unwrap();
    assert!(matches!(
        image_request.messages[0].content[1],
        AiContent::Image { .. }
    ));

    let pdf = VisionOcrRequest::new(
        "claude-test@instance",
        ResourceRef::base64("application/pdf".to_string(), "cGRm".to_string()),
    );
    let pdf_request = ocr_chat_request(&pdf, &context).unwrap();
    assert!(matches!(
        pdf_request.messages[0].content[1],
        AiContent::Document { .. }
    ));
}

#[test]
fn encodes_messages_tools_thinking_usage_options_and_version_header() {
    let mut request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![
            AiMessage::text(AiRole::System, "system"),
            AiMessage::text(AiRole::Developer, "developer"),
            AiMessage::new(
                AiRole::User,
                vec![
                    AiContent::text("hello"),
                    AiContent::Image {
                        source: ResourceRef::base64(
                            "image/png".to_string(),
                            "aW1hZ2U=".to_string(),
                        ),
                    },
                    AiContent::Document {
                        source: ResourceRef::url(
                            "https://example.invalid/doc.pdf".to_string(),
                            Some("application/pdf".to_string()),
                        ),
                        title: Some("spec".to_string()),
                    },
                ],
            ),
            AiMessage::new(
                AiRole::Assistant,
                vec![
                    AiContent::Thinking {
                        source: buckyos_api::ProviderStateCoordinate::unbound(),
                        summary: None,
                        text: Some("reason".to_string()),
                        provider_metadata: Some(json!({"signature": "sig"})),
                    },
                    AiContent::ToolUse {
                        call_id: "tool-1".to_string(),
                        name: "weather".to_string(),
                        args: HashMap::from([("city".to_string(), json!("Paris"))]),
                    },
                    AiContent::ProviderState {
                        source: buckyos_api::ProviderStateCoordinate::unbound(),
                        provider: "openai".to_string(),
                        value: json!({"type": "foreign_state"}),
                    },
                ],
            ),
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::ToolResult {
                    call_id: "tool-1".to_string(),
                    content: vec![AiToolResultContent::text("sunny")],
                    is_error: false,
                }],
            ),
        ],
    );
    request.max_output_tokens = Some(512);
    request.temperature = Some(0.25);
    request.top_p = Some(0.9);
    request.stop = vec!["STOP".to_string()];
    request.execution_mode = AiccExecutionMode::Stream;
    request.tools = vec![AiToolSpec {
        tool_type: "function".to_string(),
        name: "weather".to_string(),
        description: "Weather lookup".to_string(),
        args_json_schema: json!({"type": "object"}),
        output_schema: None,
    }];
    let input = input(
        request,
        &[
            ("thinking", json!({"type": "enabled", "budget_tokens": 256})),
            ("tool_choice", json!({"type": "auto"})),
        ],
    );
    let context = context();
    let wire = codec()
        .encode(&CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context,
        })
        .unwrap();
    let golden = ProtocolContractHarness::default()
        .redact_header(reqwest::header::HeaderName::from_static("x-api-key"))
        .request(&wire)
        .unwrap();
    assert_eq!(golden.method, "POST");
    assert_eq!(golden.url, "https://api.anthropic.com/v1/messages");
    assert_eq!(golden.headers["anthropic-version"], CLAUDE_MESSAGES_VERSION);
    assert_eq!(golden.headers["x-api-key"], "[REDACTED]");
    let GoldenBody::Json(body) = golden.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["model"], "claude-test");
    assert_eq!(body["max_tokens"], 512);
    assert_eq!(body["system"][0]["text"], "system");
    assert_eq!(body["system"][1]["text"], "developer");
    assert_eq!(body["messages"][2]["role"], "user");
    assert_eq!(body["messages"][2]["content"][0]["type"], "tool_result");
    assert_eq!(body["messages"][1]["content"][0]["signature"], "sig");
    assert_eq!(
        body["messages"][0]["content"][1]["source"]["type"],
        "base64"
    );
    assert_eq!(body["messages"][0]["content"][2]["type"], "document");
    assert_eq!(body["messages"][1]["content"].as_array().unwrap().len(), 2);
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
    assert_eq!(body["thinking"]["budget_tokens"], 256);
    assert_eq!(body["stream"], true);
    assert!(body.get("execution_mode").is_none());
}

#[test]
fn encodes_parallel_tool_results_in_one_user_message() {
    let tool_use = |id: &str| AiContent::ToolUse {
        call_id: id.to_string(),
        name: "exec".to_string(),
        args: HashMap::new(),
    };
    let tool_result = |id: &str, is_error| AiContent::ToolResult {
        call_id: id.to_string(),
        content: vec![AiToolResultContent::text(format!("result {id}"))],
        is_error,
    };
    let results = vec![tool_result("tool-2", true), tool_result("tool-1", false)];
    let mut messages = vec![
        AiMessage::text(AiRole::User, "run both tools"),
        AiMessage::new(
            AiRole::Assistant,
            vec![tool_use("tool-1"), tool_use("tool-2")],
        ),
    ];
    messages.extend(
        results
            .into_iter()
            .map(|result| AiMessage::new(AiRole::Tool, vec![result])),
    );
    messages.extend([
        AiMessage::new(AiRole::Assistant, vec![tool_use("tool-3")]),
        AiMessage::new(AiRole::Tool, vec![tool_result("tool-3", false)]),
        AiMessage::text(AiRole::Assistant, "finished"),
    ]);
    let mut request = LlmChatInvokeRequest::new("ignored@instance", messages);
    request.max_output_tokens = Some(8192);
    let input = input(request, &[]);
    let wire = codec()
        .encode(&CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        })
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["messages"].as_array().unwrap().len(), 6);
    assert_eq!(
        body["messages"][2],
        json!({
            "role": "user",
            "content": [
                {"type": "tool_result", "tool_use_id": "tool-2", "content": [
                    {"type": "text", "text": "result tool-2"}
                ], "is_error": true},
                {"type": "tool_result", "tool_use_id": "tool-1", "content": [
                    {"type": "text", "text": "result tool-1"}
                ], "is_error": false}
            ]
        }),
    );
    assert_eq!(body["messages"][3]["role"], "assistant");
    assert_eq!(body["messages"][3]["content"][0]["id"], "tool-3");
    assert_eq!(body["messages"][4]["role"], "user");
    assert_eq!(body["messages"][4]["content"].as_array().unwrap().len(), 1);
    assert_eq!(body["messages"][4]["content"][0]["tool_use_id"], "tool-3");
    assert_eq!(body["messages"][5]["content"][0]["text"], "finished");
}

#[test]
fn rejects_missing_duplicate_unknown_or_interrupted_parallel_tool_results() {
    let tool_result = |id: &str| {
        AiMessage::new(
            AiRole::Tool,
            vec![AiContent::ToolResult {
                call_id: id.to_string(),
                content: vec![AiToolResultContent::text("result")],
                is_error: false,
            }],
        )
    };
    for results in [
        vec![tool_result("tool-1")],
        vec![tool_result("tool-1"), tool_result("tool-1")],
        vec![tool_result("tool-1"), tool_result("unknown")],
        vec![
            tool_result("tool-1"),
            AiMessage::text(AiRole::User, "interrupt"),
            tool_result("tool-2"),
        ],
        vec![
            tool_result("tool-1"),
            AiMessage::text(AiRole::Assistant, "interrupt"),
            tool_result("tool-2"),
        ],
        vec![
            tool_result("tool-1"),
            tool_result("tool-2"),
            tool_result("tool-2"),
        ],
    ] {
        let mut messages = vec![AiMessage::new(
            AiRole::Assistant,
            ["tool-1", "tool-2"]
                .into_iter()
                .map(|id| AiContent::ToolUse {
                    call_id: id.to_string(),
                    name: "exec".to_string(),
                    args: HashMap::new(),
                })
                .collect(),
        )];
        messages.extend(results);
        let mut request = LlmChatInvokeRequest::new("ignored@instance", messages);
        request.max_output_tokens = Some(8192);
        let input = input(request, &[]);
        let error = codec()
            .encode(&CodecCall {
                api_type: ApiType::Llm,
                input: &input,
                context: &context(),
            })
            .unwrap_err();
        assert_eq!(error.kind, ProtocolErrorKind::InvalidRequest);
    }
}

#[test]
fn rejects_nonadjacent_or_unmatched_tool_results() {
    let mut request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![
            AiMessage::new(
                AiRole::Assistant,
                vec![AiContent::ToolUse {
                    call_id: "tool-1".to_string(),
                    name: "weather".to_string(),
                    args: HashMap::new(),
                }],
            ),
            AiMessage::text(AiRole::User, "skip the result"),
        ],
    );
    request.max_output_tokens = Some(32);
    let input = input(request, &[]);
    let error = codec()
        .encode(&CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        })
        .unwrap_err();
    assert!(error.message.contains("immediately follow"));
}

#[tokio::test]
async fn decodes_message_blocks_tools_thinking_provider_state_and_usage() {
    let response = ProtocolContractHarness::default()
        .response(
            StatusCode::OK,
            &[("content-type", "application/json")],
            Bytes::from_static(
                br#"{
                "id":"msg_1","type":"message","role":"assistant","model":"claude-test",
                "content":[
                    {"type":"thinking","thinking":"reason","signature":"sig"},
                    {"type":"text","text":"answer"},
                    {"type":"tool_use","id":"tool-1","name":"weather","input":{"city":"Paris"}},
                    {"type":"redacted_thinking","data":"opaque"}
                ],
                "stop_reason":"tool_use","stop_sequence":null,
                "usage":{"input_tokens":4,"output_tokens":3}
            }"#,
            ),
            "request-1",
            UNIX_EPOCH,
        )
        .unwrap();
    let ProtocolExecution::Immediate(output) = codec().decode(response).await.unwrap() else {
        panic!("expected immediate output")
    };
    assert_eq!(output.usage.unwrap().total_tokens, Some(7));
    assert_eq!(output.value["finish_reason"], "tool_use");
    assert_eq!(output.value["tool_calls"][0]["call_id"], "tool-1");
    assert_eq!(
        output.value["message"]["content"][0]["provider_metadata"]["signature"],
        "sig"
    );
    assert_eq!(output.value["message"]["content"][3]["provider"], "claude");
}

#[test]
fn web_search_requests_and_results_remain_provider_state() {
    let search = json!({
        "type": "server_tool_use", "id": "srvtoolu-search", "name": "web_search",
        "input": {"query": "巴克云 BuckyOS"}
    });
    for result in [
        json!([{"type": "web_search_result", "url": "https://buckyos.org", "title": "BuckyOS", "encrypted_content": "opaque"}]),
        json!({"type": "web_search_tool_result_error", "error_code": "unavailable"}),
    ] {
        let search_result = json!({"type": "web_search_tool_result", "tool_use_id": "srvtoolu-search", "content": result});
        let output = normalize_message(&json!({
            "type": "message", "role": "assistant", "content": [search, search_result, {"type": "text", "text": "搜索结果"}],
            "stop_reason": "end_turn", "usage": {"input_tokens": 5, "output_tokens": 8}
        }))
        .unwrap();
        assert_eq!(
            output.value["message"]["content"][0]["type"],
            "provider_state"
        );
        assert_eq!(output.value["message"]["content"][0]["value"], search);
        assert_eq!(
            output.value["message"]["content"][1]["value"],
            search_result
        );
        assert_eq!(output.value["message"]["content"][2]["text"], "搜索结果");
        assert!(output.value["tool_calls"].as_array().unwrap().is_empty());
        let mut state = ClaudeStreamState::default();
        let mut final_output = None;
        for event in [
            json!({"type": "message_start", "message": {"type": "message", "role": "assistant", "usage": {"input_tokens": 5, "output_tokens": 0}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "server_tool_use", "id": "srvtoolu-search", "name": "web_search", "input": {}}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": search["input"].to_string()}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": search_result}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "content_block_start", "index": 2, "content_block": {"type": "text", "text": "搜索结果"}}),
            json!({"type": "content_block_stop", "index": 2}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 8}}),
            json!({"type": "message_stop"}),
        ] {
            for decoded in decode_stream_event(None, &event.to_string(), &mut state).unwrap() {
                if let ProtocolEvent::Final(output) = decoded {
                    final_output = Some(output);
                }
            }
        }
        assert_eq!(final_output.unwrap().value, output.value);
    }
}

#[tokio::test]
async fn decodes_sse_text_tool_thinking_and_cumulative_usage() {
    let body = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"type\":\"message\",\"role\":\"assistant\",\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"why\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tool-1\",\"name\":\"weather\",\"input\":{}}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\":\\\"Paris\\\"}\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"text_delta\",\"text\":\"answer\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":9}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    let split = body.len() / 2;
    let response = StreamingHttpResponse {
        status: StatusCode::OK,
        headers,
        body: Box::pin(stream::iter(vec![
            Ok(Bytes::copy_from_slice(&body.as_bytes()[..split])),
            Ok(Bytes::copy_from_slice(&body.as_bytes()[split..])),
        ])),
        request_id: "request-stream".to_string(),
        retry_after: None,
    };
    let codec = codec();
    let descriptor = codec.adapter_descriptor();
    let mut registry = CodecRegistry::default();
    registry
        .register(
            descriptor,
            vec![
                Arc::new(codec),
                Arc::new(ClaudeMessagesCodec::new_for(ApiType::VisionOcr)),
                Arc::new(ClaudeMessagesCodec::new_for(ApiType::VisionCaption)),
            ],
        )
        .unwrap();
    let mut output = registry
        .decode_stream(
            CLAUDE_MESSAGES_ADAPTER_ID,
            CLAUDE_MESSAGES_OPERATION_ID,
            ApiType::Llm,
            response,
        )
        .await
        .unwrap();
    let events = output.events.by_ref().collect::<Vec<_>>().await;
    assert!(events.iter().all(Result::is_ok));
    assert!(events.iter().any(|event| matches!(
        event,
        Ok(ProtocolEvent::Delta(value))
            if value.pointer("/content/type").and_then(Value::as_str) == Some("text")
                && value.pointer("/content/text").and_then(Value::as_str) == Some("answer")
    )));
    let ProtocolEvent::Final(final_output) = events.last().unwrap().as_ref().unwrap() else {
        panic!("expected final event")
    };
    assert_eq!(final_output.usage.as_ref().unwrap().total_tokens, Some(14));
    assert_eq!(final_output.value["tool_calls"][0]["args"]["city"], "Paris");
    assert_eq!(
        final_output.value["message"]["content"][0]["provider_metadata"]["signature"],
        "sig"
    );
}

#[tokio::test]
async fn maps_provider_errors_and_rejects_missing_usage() {
    let error = ProtocolContractHarness::default().response(
        StatusCode::TOO_MANY_REQUESTS,
        &[("retry-after", "2")],
        Bytes::from_static(br#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#),
        "request-rate",
        UNIX_EPOCH,
    ).unwrap();
    let error = codec().decode(error).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert_eq!(error.request_id.as_deref(), Some("request-rate"));
    assert_eq!(error.retry_after, Some(Duration::from_secs(2)));

    let missing_usage = ProtocolContractHarness::default().response(
        StatusCode::OK,
        &[],
        Bytes::from_static(br#"{"type":"message","role":"assistant","content":[],"stop_reason":"end_turn"}"#),
        "request-invalid",
        UNIX_EPOCH,
    ).unwrap();
    assert_eq!(
        codec().decode(missing_usage).await.unwrap_err().kind,
        ProtocolErrorKind::InvalidResponse
    );
}

#[tokio::test]
async fn streaming_maps_provider_error_and_disconnect_with_metadata() {
    let provider_error = StreamingHttpResponse {
        status: StatusCode::TOO_MANY_REQUESTS,
        headers: HeaderMap::new(),
        body: Box::pin(stream::iter(vec![
            Ok(Bytes::from_static(br#"{"type":"error","error":{"#)),
            Ok(Bytes::from_static(
                br#""type":"rate_limit_error","message":"slow down"}}"#,
            )),
        ])),
        request_id: "request-rate-stream".to_string(),
        retry_after: Some(Duration::from_secs(3)),
    };
    let error = codec().decode_stream(provider_error).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert!(error.message.contains("rate_limit_error"));
    assert_eq!(error.request_id.as_deref(), Some("request-rate-stream"));
    assert_eq!(error.retry_after, Some(Duration::from_secs(3)));

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let disconnected = StreamingHttpResponse {
        status: StatusCode::OK,
        headers,
        body: Box::pin(stream::iter(vec![
            Ok(Bytes::from_static(
                b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"type\":\"message\",\"role\":\"assistant\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n\n",
            )),
            Err(ProtocolError::new(
                ProtocolErrorKind::Transport,
                "connection lost",
            )),
        ])),
        request_id: "request-disconnect".to_string(),
        retry_after: Some(Duration::from_secs(1)),
    };
    let mut output = codec().decode_stream(disconnected).await.unwrap();
    let error = output.events.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert_eq!(error.request_id.as_deref(), Some("request-disconnect"));
    assert_eq!(error.retry_after, Some(Duration::from_secs(1)));
    assert!(output.events.next().await.is_none());
}

#[tokio::test]
async fn streaming_maps_in_band_error_event() {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    let response = StreamingHttpResponse {
        status: StatusCode::OK,
        headers,
        body: Box::pin(stream::once(async {
            Ok(Bytes::from_static(
                b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"busy\"}}\n\n",
            ))
        })),
        request_id: "request-overloaded".to_string(),
        retry_after: Some(Duration::from_secs(2)),
    };
    let mut output = codec().decode_stream(response).await.unwrap();
    let error = output.events.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert!(error.message.contains("overloaded_error"));
    assert_eq!(error.request_id.as_deref(), Some("request-overloaded"));
    assert_eq!(error.retry_after, Some(Duration::from_secs(2)));
    assert!(output.events.next().await.is_none());
}

#[test]
fn ignores_seed_but_rejects_output_media_before_http() {
    let mut request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    request.max_output_tokens = Some(16);
    request.seed = Some(7);
    let context = context();
    let encode = |request: LlmChatInvokeRequest| {
        codec().encode(&CodecCall {
            api_type: ApiType::Llm,
            input: &input(request, &[]),
            context: &context,
        })
    };
    let wire = encode(request.clone()).unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert!(body.get("seed").is_none());

    request.output = Some(buckyos_api::AiOutputOptions::default());
    let error = encode(request).unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::UnsupportedOperation);
}

#[test]
fn maps_structured_output_and_configured_adaptive_thinking() {
    let mut request = LlmChatInvokeRequest::new(
        "ignored@instance",
        vec![AiMessage::text(AiRole::User, "return JSON")],
    );
    request.max_output_tokens = Some(2048);
    request.response_format = Some(LlmResponseFormat::json_schema(
        Some("answer".to_string()),
        json!({"type":"object","properties":{"answer":{"type":"string"}}}),
        Some(true),
    ));
    let input = input(
        request,
        &[
            ("provider_model_id", json!("claude-sonnet-5")),
            ("thinking", json!({"type":"adaptive"})),
            ("output_config", json!({"effort":"high"})),
        ],
    );
    let wire = codec()
        .encode(&CodecCall {
            api_type: ApiType::Llm,
            input: &input,
            context: &context(),
        })
        .unwrap();
    let HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["thinking"], json!({"type":"adaptive"}));
    assert_eq!(body["output_config"]["effort"], "high");
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert_eq!(body["output_config"]["format"]["schema"]["type"], "object");
}

#[test]
fn registry_replays_native_thinking_and_drops_foreign_thinking() {
    let (descriptor, registration) = claude_messages_adapter();
    let mut registry = super::super::CodecRegistry::default();
    registry.register_codecs(descriptor, registration).unwrap();
    let native = context().state_coordinate;
    // Same model served by another provider instance: still foreign.
    let mut backup = native.clone();
    backup.provider_profile_id = "openrouter".into();
    backup.adapter_type = "openai-responses".into();
    let turn = |source: buckyos_api::ProviderStateCoordinate, text: &str, metadata: Value| {
        AiMessage::new(
            AiRole::Assistant,
            vec![
                AiContent::Thinking {
                    source,
                    summary: None,
                    text: Some(format!("{text} reasoning")),
                    provider_metadata: Some(metadata),
                },
                AiContent::text(text),
            ],
        )
    };
    let mut request = LlmChatInvokeRequest::new(
        "test-model@claude",
        vec![
            AiMessage::text(AiRole::User, "one"),
            turn(native, "primary", json!({"signature": "sig-primary"})),
            AiMessage::text(AiRole::User, "two"),
            turn(
                backup,
                "backup",
                json!({"id": "rs_1", "encrypted_content": "x"}),
            ),
            AiMessage::text(AiRole::User, "three"),
            // Kimi / GLM style: plaintext only, never bound to a source.
            AiMessage::new(
                AiRole::Assistant,
                vec![AiContent::Thinking {
                    source: buckyos_api::ProviderStateCoordinate::unbound(),
                    summary: None,
                    text: Some("unbound".into()),
                    provider_metadata: None,
                }],
            ),
            AiMessage::text(AiRole::User, "four"),
        ],
    );
    request.max_output_tokens = Some(64);
    let input = input(request, &[]);
    let encode = || {
        let wire = registry
            .encode(
                CLAUDE_MESSAGES_ADAPTER_ID,
                CLAUDE_MESSAGES_OPERATION_ID,
                ApiType::Llm,
                &input,
                &context(),
            )
            .unwrap();
        let HttpBody::Json(body) = wire.body else {
            panic!("expected a JSON body");
        };
        body
    };
    let body = encode();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[1]["content"],
        json!([
            {"type": "thinking", "thinking": "primary reasoning", "signature": "sig-primary"},
            {"type": "text", "text": "primary"}
        ])
    );
    assert_eq!(
        messages[3]["content"],
        json!([{"type": "text", "text": "backup"}])
    );
    assert!(!body.to_string().contains("unbound"));
    assert!(!body.to_string().contains("backup reasoning"));
    // Deterministic: the same blocks are dropped on every request.
    assert_eq!(body, encode());
}
