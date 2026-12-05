use super::super::tests::{api_key, json_body, send, view_model, FakeAicc};
use super::*;
use buckyos_api::{ai_methods, AiccError, AiccErrorCode};
use http::{HeaderMap, HeaderValue, Method, StatusCode};

const MODEL: &str = "claude-sonnet-4-5@anthropic-main";
const MESSAGES: &str = "/kapi/aicc/anthropic/v1/messages";

fn base() -> Value {
    json!({
        "model": MODEL,
        "max_tokens": 256,
        "messages": [{"role": "user", "content": "Hi"}]
    })
}

fn with(mut body: Value, key: &str, value: Value) -> Value {
    body[key] = value;
    body
}

fn decode(body: &Value) -> Result<LlmChatInvokeRequest, ServerError> {
    decode_messages_request(&serde_json::to_vec(body).unwrap())
}

fn refused(body: &Value) -> ServerError {
    decode(body).expect_err("the request must be refused")
}

fn anthropic_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("x-api-key", HeaderValue::from_str(&api_key()).unwrap());
    headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    headers
}

#[test]
fn decodes_system_tools_and_tool_results() {
    let request = decode(&json!({
        "model": MODEL,
        "max_tokens": 1024,
        "system": [{"type": "text", "text": "Be brief."}],
        "temperature": 0.5,
        "top_p": 0.9,
        "stop_sequences": ["END"],
        "metadata": {"user_id": "u-1"},
        "tool_choice": {"type": "auto"},
        "service_tier": "auto",
        "stream": false,
        "tools": [{"name": "weather", "description": "Weather", "input_schema": {"type": "object"}}],
        "output_config": {"format": {"type": "json_schema", "schema": {"type": "object"}}},
        "messages": [
            {"role": "user", "content": [
                {"type": "text", "text": "Look"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo="}},
                {"type": "document", "source": {"type": "text", "media_type": "text/plain", "data": "notes"}, "title": "Notes"}
            ]},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "plan", "signature": "sig"},
                {"type": "text", "text": "Checking."},
                {"type": "tool_use", "id": "call_1", "name": "weather", "input": {"city": "Paris"}}
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "call_1", "content": "Sunny"},
                {"type": "text", "text": "And tomorrow?"}
            ]}
        ]
    }))
    .unwrap();
    assert_eq!(request.exact_model, MODEL);
    assert_eq!(request.max_output_tokens, Some(1024));
    assert_eq!(request.temperature, Some(0.5));
    assert_eq!(request.top_p, Some(0.9));
    assert_eq!(request.stop, vec!["END".to_string()]);
    assert_eq!(request.tools.len(), 1);
    assert_eq!(request.tools[0].args_json_schema, json!({"type": "object"}));
    assert_eq!(
        request.response_format,
        Some(LlmResponseFormat::json_schema(
            None,
            json!({"type": "object"}),
            None
        ))
    );
    let roles = request
        .messages
        .iter()
        .map(|message| message.role)
        .collect::<Vec<_>>();
    assert_eq!(
        roles,
        [
            AiRole::System,
            AiRole::User,
            AiRole::Assistant,
            AiRole::Tool,
            AiRole::User
        ]
    );
    assert_eq!(
        request.messages[1].content[2],
        AiContent::Document {
            source: ResourceRef::base64("text/plain".into(), "bm90ZXM=".into()),
            title: Some("Notes".into()),
        }
    );
    // Thinking a caller hands back is unbound: AICC drops it before a Provider.
    assert!(matches!(
        &request.messages[2].content[0],
        AiContent::Thinking { source, provider_metadata: Some(metadata), .. }
            if *source == ProviderStateCoordinate::unbound() && metadata["signature"] == "sig"
    ));
    assert_eq!(
        request.messages[3].content[0],
        AiContent::ToolResult {
            call_id: "call_1".into(),
            content: vec![AiToolResultContent::text("Sunny")],
            is_error: false,
        }
    );
}

#[test]
fn refuses_what_aicc_cannot_carry() {
    for (body, param, code) in [
        (
            with(base(), "stream", json!(true)),
            "stream",
            "stream_not_supported",
        ),
        (
            with(
                base(),
                "thinking",
                json!({"type": "enabled", "budget_tokens": 1024}),
            ),
            "thinking",
            "unsupported_parameter",
        ),
        (
            with(base(), "top_k", json!(5)),
            "top_k",
            "unsupported_parameter",
        ),
        (
            with(base(), "cache_control", json!({"type": "ephemeral"})),
            "cache_control",
            "unsupported_parameter",
        ),
        (
            with(base(), "frequency_penalty", json!(0)),
            "frequency_penalty",
            "unknown_parameter",
        ),
        (
            with(base(), "tool_choice", json!({"type": "any"})),
            "tool_choice",
            "unsupported_value",
        ),
        (
            with(base(), "service_tier", json!("standard_only")),
            "service_tier",
            "unsupported_value",
        ),
        (
            with(base(), "temperature", json!(1.5)),
            "temperature",
            "invalid_value",
        ),
        (
            with(base(), "metadata", json!({"user_id": "u", "x": 1})),
            "metadata.x",
            "unknown_parameter",
        ),
        (
            with(base(), "output_config", json!({"effort": "high"})),
            "output_config.effort",
            "unsupported_parameter",
        ),
        (
            with(
                base(),
                "tools",
                json!([{"type": "web_search_20250305", "name": "web_search"}]),
            ),
            "tools[0].type",
            "unsupported_value",
        ),
        (
            with(base(), "max_tokens", Value::Null),
            "max_tokens",
            "missing_required_parameter",
        ),
        (
            with(
                base(),
                "messages",
                json!([{"role": "system", "content": "x"}]),
            ),
            "messages[0].role",
            "invalid_value",
        ),
        (
            with(
                base(),
                "messages",
                json!([{"role": "user", "content": [{"type": "text", "text": "x", "cache_control": {"type": "ephemeral"}}]}]),
            ),
            "messages[0].content[0].cache_control",
            "unsupported_parameter",
        ),
        (
            with(
                base(),
                "messages",
                json!([{"role": "user", "content": [{"type": "text", "text": "x"}, {"type": "tool_result", "tool_use_id": "c"}]}]),
            ),
            "messages[0].content[1]",
            "invalid_value",
        ),
    ] {
        let error = refused(&body);
        assert_eq!(error.status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(error.param.as_deref(), Some(param), "{body}");
        assert_eq!(error.code.as_deref(), Some(code), "{body}");
    }
    assert_eq!(
        refused(&with(base(), "model", json!("llm.chat"))).status,
        StatusCode::NOT_FOUND
    );
}

#[test]
fn encodes_a_message_with_thinking_tool_use_and_cached_usage() {
    let response = LlmChatInvokeResponse {
        task_id: "task-1".into(),
        status: buckyos_api::AiMethodStatus::Succeeded,
        message: Some(AiMessage::new(
            AiRole::Assistant,
            vec![
                AiContent::Thinking {
                    source: ProviderStateCoordinate::unbound(),
                    summary: None,
                    text: Some("plan".into()),
                    provider_metadata: Some(json!({"signature": "sig"})),
                },
                AiContent::ProviderState {
                    source: ProviderStateCoordinate::unbound(),
                    provider: "claude".into(),
                    value: json!({"type": "redacted_thinking", "data": "opaque"}),
                },
                AiContent::text("Checking."),
                AiContent::ToolUse {
                    call_id: "call_1".into(),
                    name: "weather".into(),
                    args: HashMap::from([("city".to_string(), json!("Paris"))]),
                },
            ],
        )),
        tool_calls: Vec::new(),
        usage: Some(AiUsage {
            input_tokens: Some(100),
            output_tokens: Some(20),
            cache_read_input_tokens: Some(60),
            cache_write_input_tokens: Some(10),
            ..AiUsage::default()
        }),
        cost: None,
        finish_reason: Some("stop".into()),
        provider_task_ref: None,
        route_trace: None,
        event_ref: None,
        error: None,
    };
    assert_eq!(
        encode_message(MODEL, &response, 0).unwrap(),
        json!({
            "id": "task-1", "type": "message", "role": "assistant", "model": MODEL,
            "content": [
                {"type": "thinking", "thinking": "plan", "signature": "sig"},
                {"type": "redacted_thinking", "data": "opaque"},
                {"type": "text", "text": "Checking."},
                {"type": "tool_use", "id": "call_1", "name": "weather", "input": {"city": "Paris"}}
            ],
            "stop_reason": "tool_use",
            "stop_sequence": null,
            "usage": {"input_tokens": 30, "output_tokens": 20,
                "cache_read_input_tokens": 60, "cache_creation_input_tokens": 10}
        })
    );
    assert_eq!(stop_reason(Some("LENGTH"), false), "max_tokens");
    assert_eq!(stop_reason(Some("tool_calls"), false), "end_turn");
    assert_eq!(stop_reason(Some("content_filter"), false), "refusal");
    assert_eq!(stop_reason(Some("odd"), false), "end_turn");
}

#[tokio::test]
async fn messages_are_served_with_x_api_key_and_anthropic_errors() {
    let fake = FakeAicc::default();
    let reply = send(
        &fake,
        Method::POST,
        &format!("{MESSAGES}?beta=true"),
        &anthropic_headers(),
        &json_body(base()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json()["content"],
        json!([{"type": "text", "text": "Hello"}])
    );
    assert_eq!(reply.json()["stop_reason"], "end_turn");
    let calls = fake.requests::<LlmChatInvokeRequest>(ai_methods::CHAT_COMPLETIONS_CREATE);
    assert_eq!(calls[0].1, Some(api_key()));

    let reply = send(
        &fake,
        Method::POST,
        MESSAGES,
        &anthropic_headers(),
        &json_body(with(base(), "stream", json!(true))),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["type"], "error");
    assert_eq!(reply.json()["error"]["type"], "invalid_request_error");

    fake.fail_next(
        AiccError::new(AiccErrorCode::QuotaExhausted, "5h limit used up").to_krpc_error(),
    );
    let reply = send(
        &fake,
        Method::POST,
        MESSAGES,
        &anthropic_headers(),
        &json_body(base()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.json()["error"]["type"], "rate_limit_error");

    let reply = send(
        &fake,
        Method::POST,
        MESSAGES,
        &HeaderMap::new(),
        &json_body(base()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.json()["error"]["type"], "authentication_error");
}

#[tokio::test]
async fn models_are_listed_in_pages() {
    let fake = FakeAicc::default();
    fake.set_view(json!({"contract_version": 1, "revision": "r1", "models": [
        view_model("a@p", "llm", &["immediate"]),
        view_model("b@p", "llm", &["immediate"]),
        view_model("image@p", "image.txt2img", &["immediate"]),
        view_model("c@p", "llm", &["immediate"]),
    ]}));
    let list = |query: &'static str| {
        let fake = &fake;
        async move {
            send(
                fake,
                Method::GET,
                &format!("/kapi/aicc/anthropic/v1/models{query}"),
                &anthropic_headers(),
                b"",
            )
            .await
        }
    };
    let reply = list("?beta=true&limit=2").await;
    assert_eq!(
        reply.json(),
        &json!({
            "data": [
                {"type": "model", "id": "a@p", "display_name": "a@p", "created_at": "1970-01-01T00:00:00Z"},
                {"type": "model", "id": "b@p", "display_name": "b@p", "created_at": "1970-01-01T00:00:00Z"}
            ],
            "has_more": true, "first_id": "a@p", "last_id": "b@p"
        })
    );
    let reply = list("?after_id=b%40p").await;
    assert_eq!(reply.json()["data"][0]["id"], "c@p");
    assert_eq!(reply.json()["has_more"], false);
    let reply = list("?before_id=c%40p&limit=1").await;
    assert_eq!(reply.json()["data"][0]["id"], "b@p");
    assert_eq!(reply.json()["has_more"], true);
    assert_eq!(list("?limit=0").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        list("?after_id=a&before_id=b").await.status,
        StatusCode::BAD_REQUEST
    );

    let reply = send(
        &fake,
        Method::GET,
        "/kapi/aicc/anthropic/v1/models/b@p",
        &anthropic_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.json()["id"], "b@p");
    let reply = send(
        &fake,
        Method::GET,
        "/kapi/aicc/anthropic/v1/models/image@p",
        &anthropic_headers(),
        b"",
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"]["type"], "not_found_error");
}
