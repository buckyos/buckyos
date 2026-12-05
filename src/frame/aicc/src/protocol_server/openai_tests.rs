use super::*;
use buckyos_api::{
    AiToolCall, AiccErrorCode, AiccProviderViewAvailability, AiccProviderViewModel,
    AiccProviderViewOperation, ApiType, CreditPriceState, EmbeddingValue, LlmJsonSchema,
    LlmResponseFormatType, ModelCreditPrice, ProtocolExecutionMode,
};
use http::StatusCode;

const MODEL: &str = "gpt-5.1:reasoning-high@openai-main";

fn base() -> Value {
    json!({
        "model": MODEL,
        "messages": [{"role": "user", "content": "Hi"}]
    })
}

fn with(mut body: Value, key: &str, value: Value) -> Value {
    body[key] = value;
    body
}

fn chat(body: &Value) -> Result<LlmChatInvokeRequest, ServerError> {
    decode_chat_completions(&serde_json::to_vec(body).unwrap())
}

fn chat_err(body: &Value) -> ServerError {
    chat(body).expect_err("the request must be refused")
}

fn messages(list: Value) -> Result<Vec<AiMessage>, ServerError> {
    chat(&with(base(), "messages", list)).map(|request| request.messages)
}

fn message_err(list: Value) -> ServerError {
    messages(list).expect_err("the messages must be refused")
}

fn assert_400(error: &ServerError, param: &str, code: &str) {
    assert_eq!(error.status, StatusCode::BAD_REQUEST, "{error:?}");
    assert_eq!(error.param.as_deref(), Some(param), "{error:?}");
    assert_eq!(error.code.as_deref(), Some(code), "{error:?}");
}

const PNG_DATA: &str = "iVBORw0KGgo=";

// ---------------------------------------------------------------------------
// Chat Completions request.

#[test]
fn decodes_a_minimal_request_as_an_immediate_exact_model_call() {
    let request = chat(&base()).unwrap();
    assert_eq!(
        request,
        LlmChatInvokeRequest::new(MODEL, vec![AiMessage::text(AiRole::User, "Hi")])
    );
    assert_eq!(
        request.execution_mode,
        buckyos_api::AiccExecutionMode::Immediate
    );
    assert!(!request.web_search);
    assert!(request.idempotency_key.is_none());
}

#[test]
fn decodes_every_mapped_parameter() {
    let body = json!({
        "model": MODEL,
        "messages": [{"role": "user", "content": "Weather?"}],
        "tools": [{"type": "function", "function": {
            "name": "weather",
            "description": "Look up the weather",
            "parameters": {"type": "object", "properties": {"city": {"type": "string"}}},
            "strict": false
        }}],
        "response_format": {"type": "json_schema", "json_schema": {
            "name": "answer", "schema": {"type": "object"}, "strict": true
        }},
        "temperature": 0.2,
        "top_p": 0.9,
        "max_completion_tokens": 256,
        "stop": ["\n\n", "END"],
        "seed": 42,
        "web_search_options": {},
        // Default-only and ignored parameters at their accepted values.
        "stream": false,
        "stream_options": null,
        "tool_choice": "auto",
        "parallel_tool_calls": true,
        "n": 1,
        "presence_penalty": 0,
        "frequency_penalty": 0.0,
        "logit_bias": {},
        "logprobs": false,
        "top_logprobs": null,
        "modalities": ["text"],
        "service_tier": "auto",
        "store": false,
        "metadata": {},
        "user": "end-user-1",
        "safety_identifier": "hash-1",
        "reasoning_effort": null
    });
    let request = chat(&body).unwrap();
    assert_eq!(
        request.tools,
        vec![AiToolSpec {
            tool_type: "function".into(),
            name: "weather".into(),
            description: "Look up the weather".into(),
            args_json_schema: json!({"type": "object", "properties": {"city": {"type": "string"}}}),
            output_schema: None,
        }]
    );
    assert_eq!(
        request.response_format,
        Some(LlmResponseFormat {
            format_type: LlmResponseFormatType::JsonSchema,
            json_schema: Some(LlmJsonSchema {
                name: Some("answer".into()),
                schema: json!({"type": "object"}),
                strict: Some(true),
            }),
        })
    );
    assert_eq!(request.temperature, Some(0.2));
    assert_eq!(request.top_p, Some(0.9));
    assert_eq!(request.max_output_tokens, Some(256));
    assert_eq!(request.stop, vec!["\n\n".to_string(), "END".to_string()]);
    assert_eq!(request.seed, Some(42));
    assert!(request.web_search);
}

#[test]
fn max_tokens_is_an_alias_that_must_agree() {
    assert_eq!(
        chat(&with(base(), "max_tokens", json!(64)))
            .unwrap()
            .max_output_tokens,
        Some(64)
    );
    let both = with(
        with(base(), "max_tokens", json!(64)),
        "max_completion_tokens",
        json!(64),
    );
    assert_eq!(chat(&both).unwrap().max_output_tokens, Some(64));
    let differ = with(
        with(base(), "max_tokens", json!(64)),
        "max_completion_tokens",
        json!(65),
    );
    assert_400(&chat_err(&differ), "max_tokens", "invalid_value");
    assert_400(
        &chat_err(&with(base(), "max_completion_tokens", json!(0))),
        "max_completion_tokens",
        "invalid_value",
    );
    assert_400(
        &chat_err(&with(base(), "max_tokens", json!(1.5))),
        "max_tokens",
        "invalid_type",
    );
}

#[test]
fn decodes_stop_seed_ranges_and_response_formats() {
    assert_eq!(
        chat(&with(base(), "stop", json!("END"))).unwrap().stop,
        vec!["END"]
    );
    assert_400(
        &chat_err(&with(base(), "stop", json!(["a", ""]))),
        "stop[1]",
        "invalid_value",
    );
    assert_400(
        &chat_err(&with(base(), "stop", json!(3))),
        "stop",
        "invalid_type",
    );
    assert_400(
        &chat_err(&with(base(), "seed", json!(-1))),
        "seed",
        "unsupported_value",
    );
    assert_400(
        &chat_err(&with(base(), "temperature", json!(2.5))),
        "temperature",
        "invalid_value",
    );
    assert_400(
        &chat_err(&with(base(), "top_p", json!(1.5))),
        "top_p",
        "invalid_value",
    );
    assert_400(
        &chat_err(&with(base(), "temperature", json!("hot"))),
        "temperature",
        "invalid_type",
    );

    assert_eq!(
        chat(&with(base(), "response_format", json!({"type": "text"})))
            .unwrap()
            .response_format,
        Some(LlmResponseFormat::text())
    );
    assert_400(
        &chat_err(&with(
            base(),
            "response_format",
            json!({"type": "json_object"}),
        )),
        "response_format.type",
        "unsupported_value",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "response_format",
            json!({"type": "json_schema", "json_schema": {"name": "a", "description": "d", "schema": {}}}),
        )),
        "response_format.json_schema.description",
        "unsupported_parameter",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "response_format",
            json!({"type": "json_schema", "json_schema": {"schema": {}}}),
        )),
        "response_format.json_schema.name",
        "missing_required_parameter",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "response_format",
            json!({"type": "json_schema", "json_schema": {"name": "a", "schema": {}, "extra": 1}}),
        )),
        "response_format.json_schema.extra",
        "unknown_parameter",
    );
}

#[test]
fn only_exact_model_names_are_accepted() {
    for model in [
        "llm.chat",
        "llm.plan",
        "gpt-5.1",
        "a@b@c",
        "@openai-main",
        "gpt-5.1@",
        " gpt-5.1@openai-main",
        "gpt-5.1@openai-main ",
    ] {
        let error = chat_err(&with(base(), "model", json!(model)));
        assert_eq!(error, ServerError::model_not_found(model), "{model}");
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        let embeddings =
            decode_embeddings(&serde_json::to_vec(&json!({"model": model, "input": "x"})).unwrap())
                .unwrap_err();
        assert_eq!(embeddings, ServerError::model_not_found(model));
    }
    let mut missing = base();
    missing.as_object_mut().unwrap().remove("model");
    assert_400(&chat_err(&missing), "model", "missing_required_parameter");
    assert_400(
        &chat_err(&with(base(), "model", json!(1))),
        "model",
        "invalid_type",
    );
}

#[test]
fn stream_true_is_refused() {
    let error = chat_err(&with(base(), "stream", json!(true)));
    assert_400(&error, "stream", "stream_not_supported");
    assert!(error.message.contains("does not stream"));
    assert_400(
        &chat_err(&with(
            base(),
            "stream_options",
            json!({"include_usage": true}),
        )),
        "stream_options",
        "unsupported_parameter",
    );
}

#[test]
fn unknown_parameters_are_refused_by_name() {
    let error = chat_err(&with(base(), "temprature", json!(1)));
    assert_400(&error, "temprature", "unknown_parameter");
    assert_eq!(
        error.message,
        "Unrecognized request argument supplied: temprature"
    );
    assert_400(
        &chat_err(&with(base(), "extra_body", json!({}))),
        "extra_body",
        "unknown_parameter",
    );
}

#[test]
fn every_refused_parameter_is_refused_unless_null() {
    for rule in CHAT_COMPLETIONS_PARAMS
        .iter()
        .filter(|rule| rule.kind == ParamKind::Refused)
    {
        assert!(
            chat(&with(base(), rule.name, Value::Null)).is_ok(),
            "{}",
            rule.name
        );
        let error = chat_err(&with(base(), rule.name, json!("x")));
        assert_400(&error, rule.name, "unsupported_parameter");
        assert!(error.message.contains(rule.reason), "{}", rule.name);
    }
    let error = chat_err(&with(base(), "reasoning_effort", json!("high")));
    assert!(error.message.contains("reasoning variant"));
}

#[test]
fn every_default_only_parameter_takes_only_its_default() {
    let cases = [
        ("tool_choice", json!("required")),
        ("parallel_tool_calls", json!(false)),
        ("n", json!(2)),
        ("presence_penalty", json!(0.5)),
        ("frequency_penalty", json!(-1)),
        ("logit_bias", json!({"50256": -100})),
        ("logprobs", json!(true)),
        ("modalities", json!(["text", "audio"])),
        ("service_tier", json!("flex")),
        ("store", json!(true)),
        ("metadata", json!({"project": "a"})),
    ];
    let covered = cases.iter().map(|(name, _)| *name).collect::<BTreeSet<_>>();
    let default_only = CHAT_COMPLETIONS_PARAMS
        .iter()
        .filter(|rule| rule.kind == ParamKind::DefaultOnly && rule.name != "stream")
        .map(|rule| rule.name)
        .collect::<BTreeSet<_>>();
    assert_eq!(covered, default_only);
    for (name, value) in cases {
        let error = chat_err(&with(base(), name, value));
        assert_400(&error, name, "unsupported_value");
        assert!(
            error
                .message
                .contains(rule_for(CHAT_COMPLETIONS_PARAMS, name).reason),
            "{name}"
        );
    }
    assert_400(
        &chat_err(&with(base(), "n", json!(0))),
        "n",
        "invalid_value",
    );
    assert_400(
        &chat_err(&with(base(), "logit_bias", json!([]))),
        "logit_bias",
        "invalid_type",
    );
    assert_400(
        &chat_err(&with(base(), "user", json!(7))),
        "user",
        "invalid_type",
    );
}

#[test]
fn tool_choice_none_is_a_no_op_only_without_tools() {
    assert!(chat(&with(base(), "tool_choice", json!("none"))).is_ok());
    let tools = json!([{"type": "function", "function": {"name": "f"}}]);
    let with_tools = with(base(), "tools", tools);
    assert!(chat(&with(with_tools.clone(), "tool_choice", json!("auto"))).is_ok());
    assert_400(
        &chat_err(&with(with_tools.clone(), "tool_choice", json!("none"))),
        "tool_choice",
        "unsupported_value",
    );
    assert_400(
        &chat_err(&with(
            with_tools.clone(),
            "tool_choice",
            json!({"type": "function", "function": {"name": "f"}}),
        )),
        "tool_choice",
        "unsupported_value",
    );
    assert_400(
        &chat_err(&with(with_tools, "tool_choice", json!("sometimes"))),
        "tool_choice",
        "invalid_value",
    );
}

#[test]
fn tools_are_function_tools_only() {
    let request = chat(&with(
        base(),
        "tools",
        json!([{"type": "function", "function": {"name": "now"}}]),
    ))
    .unwrap();
    assert_eq!(request.tools[0].description, "");
    assert_eq!(
        request.tools[0].args_json_schema,
        json!({"type": "object", "properties": {}})
    );
    assert_400(
        &chat_err(&with(
            base(),
            "tools",
            json!([{"type": "custom", "custom": {"name": "grammar"}}]),
        )),
        "tools[0].type",
        "unsupported_value",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "tools",
            json!([{"type": "function", "function": {"name": "f", "strict": true}}]),
        )),
        "tools[0].function.strict",
        "unsupported_value",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "tools",
            json!([{"type": "function", "function": {"name": "f", "parameters": "x"}}]),
        )),
        "tools[0].function.parameters",
        "invalid_type",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "tools",
            json!([{"type": "function", "function": {"name": ""}}]),
        )),
        "tools[0].function.name",
        "invalid_value",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "tools",
            json!([{"type": "function", "function": {"name": "f", "examples": []}}]),
        )),
        "tools[0].function.examples",
        "unknown_parameter",
    );
}

#[test]
fn web_search_options_enable_web_search_at_defaults_only() {
    assert!(
        chat(&with(
            base(),
            "web_search_options",
            json!({"search_context_size": "medium"})
        ))
        .unwrap()
        .web_search
    );
    assert_400(
        &chat_err(&with(
            base(),
            "web_search_options",
            json!({"search_context_size": "high"}),
        )),
        "web_search_options.search_context_size",
        "unsupported_value",
    );
    assert_400(
        &chat_err(&with(
            base(),
            "web_search_options",
            json!({"user_location": {"type": "approximate", "approximate": {"city": "SF"}}}),
        )),
        "web_search_options.user_location",
        "unsupported_parameter",
    );
}

#[test]
fn decodes_every_message_role() {
    let decoded = messages(json!([
        {"role": "system", "content": "Be brief."},
        {"role": "developer", "content": [{"type": "text", "text": "Rule 1"}, {"type": "text", "text": "Rule 2"}]},
        {"role": "user", "content": "Weather in Paris?"},
        {"role": "assistant", "content": null, "tool_calls": [{
            "id": "call-1", "type": "function",
            "function": {"name": "weather", "arguments": "{\"city\":\"Paris\"}"}
        }]},
        {"role": "tool", "tool_call_id": "call-1", "content": "Sunny"},
        {"role": "assistant", "content": "It is sunny."}
    ]))
    .unwrap();
    assert_eq!(
        decoded,
        vec![
            AiMessage::text(AiRole::System, "Be brief."),
            AiMessage::new(
                AiRole::Developer,
                vec![AiContent::text("Rule 1"), AiContent::text("Rule 2")]
            ),
            AiMessage::text(AiRole::User, "Weather in Paris?"),
            AiMessage::new(
                AiRole::Assistant,
                vec![AiContent::tool_use(
                    "call-1",
                    "weather",
                    HashMap::from([("city".to_string(), json!("Paris"))])
                )]
            ),
            AiMessage::new(
                AiRole::Tool,
                vec![AiContent::tool_result_text("call-1", "Sunny", false)]
            ),
            AiMessage::text(AiRole::Assistant, "It is sunny."),
        ]
    );
    let tool_parts = messages(json!([
        {"role": "tool", "tool_call_id": "c", "content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]}
    ]))
    .unwrap();
    assert_eq!(
        tool_parts[0].content,
        vec![AiContent::ToolResult {
            call_id: "c".into(),
            content: vec![
                AiToolResultContent::text("a"),
                AiToolResultContent::text("b")
            ],
            is_error: false,
        }]
    );
}

#[test]
fn decodes_multimodal_user_parts() {
    let decoded = messages(json!([{"role": "user", "content": [
        {"type": "text", "text": "Compare"},
        {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG_DATA}"), "detail": "auto"}},
        {"type": "image_url", "image_url": {"url": "https://example.com/cat.jpg"}},
        {"type": "image_url", "image_url": "http://example.com/dog.webp"},
        {"type": "file", "file": {"file_data": "data:application/pdf;base64,JVBERi0=", "filename": "a.pdf"}}
    ]}]))
    .unwrap();
    assert_eq!(
        decoded[0].content,
        vec![
            AiContent::text("Compare"),
            AiContent::image(ResourceRef::base64("image/png".into(), PNG_DATA.into())),
            AiContent::image(ResourceRef::url("https://example.com/cat.jpg".into(), None)),
            AiContent::image(ResourceRef::url("http://example.com/dog.webp".into(), None)),
            AiContent::Document {
                source: ResourceRef::base64("application/pdf".into(), "JVBERi0=".into()),
                title: Some("a.pdf".into()),
            },
        ]
    );
    let uppercase = messages(json!([{"role": "user", "content": [
        {"type": "image_url", "image_url": {"url": format!("DATA:Image/PNG;charset=x;BASE64,{PNG_DATA}")}}
    ]}]))
    .unwrap();
    assert_eq!(
        uppercase[0].content,
        vec![AiContent::image(ResourceRef::base64(
            "image/png".into(),
            PNG_DATA.into()
        ))]
    );
}

#[test]
fn refuses_parts_aicc_cannot_carry() {
    let part = |part: Value| json!([{"role": "user", "content": [part]}]);
    assert_400(
        &message_err(part(
            json!({"type": "image_url", "image_url": {"url": "https://a.example/x.png", "detail": "high"}}),
        )),
        "messages[0].content[0].image_url.detail",
        "unsupported_value",
    );
    assert_400(
        &message_err(part(
            json!({"type": "image_url", "image_url": {"url": "ftp://a.example/x.png"}}),
        )),
        "messages[0].content[0].image_url.url",
        "invalid_value",
    );
    assert_400(
        &message_err(part(
            json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,***"}}),
        )),
        "messages[0].content[0].image_url.url",
        "invalid_value",
    );
    assert_400(
        &message_err(part(
            json!({"type": "image_url", "image_url": {"url": "data:image/png,rawbytes"}}),
        )),
        "messages[0].content[0].image_url.url",
        "invalid_value",
    );
    assert_400(
        &message_err(part(
            json!({"type": "image_url", "image_url": {"url": format!("data:text/plain;base64,{PNG_DATA}")}}),
        )),
        "messages[0].content[0].image_url.url",
        "invalid_value",
    );
    assert_400(
        &message_err(part(
            json!({"type": "image_url", "image_url": {"url": "https://a.example/x.png", "prompt_cache_breakpoint": {}}}),
        )),
        "messages[0].content[0].image_url.prompt_cache_breakpoint",
        "unknown_parameter",
    );
    assert_400(
        &message_err(part(
            json!({"type": "input_audio", "input_audio": {"data": "AA==", "format": "wav"}}),
        )),
        "messages[0].content[0].type",
        "unsupported_value",
    );
    assert_400(
        &message_err(part(json!({"type": "file", "file": {"file_id": "file-1"}}))),
        "messages[0].content[0].file.file_id",
        "unsupported_parameter",
    );
    assert_400(
        &message_err(part(
            json!({"type": "file", "file": {"file_data": "JVBERi0=", "filename": "a.pdf"}}),
        )),
        "messages[0].content[0].file.file_data",
        "invalid_value",
    );
    assert_400(
        &message_err(part(json!({"type": "video_url", "video_url": {}}))),
        "messages[0].content[0].type",
        "invalid_value",
    );
    assert_400(
        &message_err(
            json!([{"role": "system", "content": [{"type": "image_url", "image_url": "https://a.example/x.png"}]}]),
        ),
        "messages[0].content[0].type",
        "unsupported_value",
    );
}

#[test]
fn refuses_message_shapes_aicc_cannot_carry() {
    assert_400(
        &message_err(json!([{"role": "user", "content": "hi", "name": "alice"}])),
        "messages[0].name",
        "unsupported_parameter",
    );
    assert_400(
        &message_err(json!([{"role": "user", "content": "hi", "weight": 1}])),
        "messages[0].weight",
        "unknown_parameter",
    );
    assert_400(
        &message_err(json!([{"role": "function", "name": "f", "content": "x"}])),
        "messages[0].role",
        "unsupported_value",
    );
    assert_400(
        &message_err(json!([{"role": "critic", "content": "x"}])),
        "messages[0].role",
        "invalid_value",
    );
    assert_400(
        &message_err(json!([{"role": "user"}])),
        "messages[0].content",
        "missing_required_parameter",
    );
    assert_400(
        &message_err(json!([{"role": "user", "content": []}])),
        "messages[0].content",
        "invalid_value",
    );
    assert_400(&message_err(json!([])), "messages", "invalid_value");
    assert_400(&message_err(json!("hi")), "messages", "invalid_type");
    assert_400(
        &message_err(json!([{"role": "tool", "content": "x"}])),
        "messages[0].tool_call_id",
        "missing_required_parameter",
    );
    assert_400(
        &message_err(json!([{"role": "assistant", "content": null}])),
        "messages[0]",
        "invalid_value",
    );
    assert_400(
        &message_err(json!([{"role": "assistant", "content": "x", "audio": {"id": "a"}}])),
        "messages[0].audio",
        "unsupported_parameter",
    );
    assert_400(
        &message_err(
            json!([{"role": "assistant", "function_call": {"name": "f", "arguments": "{}"}}]),
        ),
        "messages[0].function_call",
        "unsupported_parameter",
    );
}

#[test]
fn assistant_history_round_trips_tool_calls_and_refusals() {
    let decoded = messages(json!([{"role": "assistant",
        "content": [{"type": "text", "text": "Checking."}, {"type": "refusal", "refusal": "No."}],
        "refusal": "Still no.",
        "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "now", "arguments": ""}}]
    }]))
    .unwrap();
    assert_eq!(
        decoded[0].content,
        vec![
            AiContent::text("Checking."),
            refusal_block("No."),
            refusal_block("Still no."),
            AiContent::tool_use("c1", "now", HashMap::new()),
        ]
    );
    let call = |arguments: &str| {
        json!([{"role": "assistant", "tool_calls": [{"id": "c1", "type": "function",
            "function": {"name": "f", "arguments": arguments}}]}])
    };
    for invalid in ["[1]", "{oops", "\"text\""] {
        assert_400(
            &message_err(call(invalid)),
            "messages[0].tool_calls[0].function.arguments",
            "invalid_value",
        );
    }
    assert_400(
        &message_err(
            json!([{"role": "assistant", "tool_calls": [{"id": "c1", "type": "custom",
            "custom": {"name": "g", "input": "x"}}]}]),
        ),
        "messages[0].tool_calls[0].type",
        "unsupported_value",
    );
    assert_400(
        &message_err(
            json!([{"role": "assistant", "tool_calls": [{"id": " ", "type": "function",
            "function": {"name": "f", "arguments": "{}"}}]}]),
        ),
        "messages[0].tool_calls[0].id",
        "invalid_value",
    );

    // What the server returns for a tool call decodes back to the same call.
    let args = HashMap::from([
        ("city".to_string(), json!("Paris")),
        ("days".to_string(), json!(3)),
    ]);
    let mut response = succeeded_chat(AiMessage::new(
        AiRole::Assistant,
        vec![AiContent::tool_use("call-9", "weather", args.clone())],
    ));
    response.finish_reason = Some("tool_use".into());
    let encoded = encode_chat_completions(MODEL, &response, 0).unwrap();
    let message = &encoded["choices"][0]["message"];
    assert_eq!(message["content"], Value::Null);
    assert_eq!(
        message["tool_calls"][0]["function"]["arguments"],
        "{\"city\":\"Paris\",\"days\":3}"
    );
    assert_eq!(encoded["choices"][0]["finish_reason"], "tool_calls");
    let replayed = messages(json!([{"role": "user", "content": "x"}, message.clone()])).unwrap();
    assert_eq!(
        replayed[1].content,
        vec![AiContent::tool_use("call-9", "weather", args)]
    );
}

#[test]
fn request_body_must_be_a_json_object() {
    for body in [&b"not json"[..], b"[]", b""] {
        let error = decode_chat_completions(body).unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
        assert_eq!(error.code.as_deref(), Some("invalid_json"));
    }
}

// ---------------------------------------------------------------------------
// Chat Completions response.

fn succeeded_chat(message: AiMessage) -> LlmChatInvokeResponse {
    LlmChatInvokeResponse {
        task_id: "task-1".into(),
        status: AiMethodStatus::Succeeded,
        tool_calls: message.tool_calls(),
        message: Some(message),
        usage: None,
        cost: None,
        finish_reason: Some("stop".into()),
        provider_task_ref: None,
        route_trace: None,
        event_ref: None,
        error: None,
    }
}

#[test]
fn encodes_a_chat_completion_with_usage_details() {
    let mut response = succeeded_chat(AiMessage::new(
        AiRole::Assistant,
        vec![
            AiContent::Thinking {
                source: ProviderStateCoordinate::unbound(),
                summary: Some("plan".into()),
                text: Some("secret reasoning".into()),
                provider_metadata: None,
            },
            AiContent::text("Hello, "),
            AiContent::text("world."),
            AiContent::ProviderState {
                source: ProviderStateCoordinate::unbound(),
                provider: "openai".into(),
                value: json!({"type": "reasoning", "encrypted_content": "abc"}),
            },
        ],
    ));
    response.finish_reason = Some("end_turn".into());
    response.usage = Some(AiUsage {
        input_tokens: Some(100),
        output_tokens: Some(20),
        cache_read_input_tokens: Some(80),
        reasoning_tokens: Some(12),
        ..AiUsage::default()
    });
    let encoded = encode_chat_completions(MODEL, &response, 1_700_000_000_999).unwrap();
    assert_eq!(
        encoded,
        json!({
            "id": "task-1",
            "object": "chat.completion",
            "created": 1_700_000_000u64,
            "model": MODEL,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "Hello, world.", "refusal": null},
                "logprobs": null,
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": 20,
                "total_tokens": 120,
                "prompt_tokens_details": {"cached_tokens": 80},
                "completion_tokens_details": {"reasoning_tokens": 12}
            }
        })
    );
    assert!(!encoded.to_string().contains("secret reasoning"));
}

#[test]
fn encodes_refusals_and_falls_back_to_listed_tool_calls() {
    let mut response = succeeded_chat(AiMessage::new(
        AiRole::Assistant,
        vec![refusal_block("I can't.")],
    ));
    response.finish_reason = Some("refusal".into());
    let encoded = encode_chat_completions(MODEL, &response, 0).unwrap();
    let choice = &encoded["choices"][0];
    assert_eq!(choice["message"]["content"], Value::Null);
    assert_eq!(choice["message"]["refusal"], "I can't.");
    assert_eq!(choice["finish_reason"], "content_filter");

    let mut no_message = succeeded_chat(AiMessage::text(AiRole::Assistant, ""));
    no_message.message = None;
    no_message.tool_calls = vec![AiToolCall {
        name: "f".into(),
        args: HashMap::new(),
        call_id: "c".into(),
    }];
    let encoded = encode_chat_completions(MODEL, &no_message, 0).unwrap();
    assert_eq!(encoded["choices"][0]["message"]["tool_calls"][0]["id"], "c");
    assert_eq!(
        encoded["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"],
        "{}"
    );
    assert_eq!(encoded["choices"][0]["finish_reason"], "tool_calls");
    assert!(encoded.get("usage").is_none());

    let empty = encode_chat_completions(
        MODEL,
        &succeeded_chat(AiMessage::text(AiRole::Assistant, "")),
        0,
    )
    .unwrap();
    assert_eq!(empty["choices"][0]["message"]["content"], "");
}

#[test]
fn media_output_and_unfinished_tasks_are_errors() {
    let image = succeeded_chat(AiMessage::new(
        AiRole::Assistant,
        vec![AiContent::image(ResourceRef::base64(
            "image/png".into(),
            PNG_DATA.into(),
        ))],
    ));
    let error = encode_chat_completions(MODEL, &image, 0).unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_GATEWAY);
    assert_eq!(error.code.as_deref(), Some("unsupported_output"));

    let mut running = succeeded_chat(AiMessage::text(AiRole::Assistant, ""));
    running.status = AiMethodStatus::Running;
    let error = encode_chat_completions(MODEL, &running, 0).unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_GATEWAY);
    assert_eq!(error.code.as_deref(), Some("unexpected_running"));

    let mut failed = succeeded_chat(AiMessage::text(AiRole::Assistant, ""));
    failed.status = AiMethodStatus::Failed;
    failed.error = Some(AiccError::new(
        AiccErrorCode::ContextLengthExceeded,
        "too long",
    ));
    let error = encode_chat_completions(MODEL, &failed, 0).unwrap_err();
    assert_400(&error, "messages", "context_length_exceeded");
    failed.error = Some(AiccError::new(
        AiccErrorCode::ResourceNotPermitted,
        "hidden",
    ));
    assert_eq!(
        encode_chat_completions(MODEL, &failed, 0).unwrap_err(),
        ServerError::model_not_found(MODEL)
    );
    failed.error = None;
    assert_eq!(
        encode_chat_completions(MODEL, &failed, 0)
            .unwrap_err()
            .status,
        StatusCode::BAD_GATEWAY
    );
}

#[test]
fn maps_finish_reasons() {
    for (aicc, openai) in FINISH_REASONS {
        let has_tool_calls = *openai == "tool_calls";
        assert_eq!(finish_reason(Some(aicc), has_tool_calls), *openai, "{aicc}");
    }
    assert_eq!(finish_reason(Some("STOP"), false), "stop");
    assert_eq!(finish_reason(Some("MAX_TOKENS"), false), "length");
    assert_eq!(finish_reason(Some("SAFETY"), false), "content_filter");
    assert_eq!(finish_reason(Some("pause_turn"), false), "stop");
    assert_eq!(
        finish_reason(Some("MALFORMED_FUNCTION_CALL"), false),
        "stop"
    );
    assert_eq!(finish_reason(None, false), "stop");
    assert_eq!(finish_reason(None, true), "tool_calls");
    assert_eq!(finish_reason(Some("STOP"), true), "tool_calls");
    assert_eq!(finish_reason(Some("tool_use"), false), "stop");
    assert_eq!(finish_reason(Some("max_tokens"), true), "length");
}

// ---------------------------------------------------------------------------
// Embeddings.

fn embeddings(body: Value) -> Result<(EmbeddingTextRequest, EncodingFormat), ServerError> {
    decode_embeddings(&serde_json::to_vec(&body).unwrap())
}

#[test]
fn decodes_embeddings_requests() {
    let (request, format) = embeddings(json!({"model": MODEL, "input": "hello"})).unwrap();
    assert_eq!(format, EncodingFormat::Float);
    assert_eq!(request.exact_model, MODEL);
    assert_eq!(
        request.items,
        vec![EmbeddingTextItem::Text {
            text: "hello".into(),
            id: None
        }]
    );
    assert_eq!(request.prefer_artifact, Some(Value::Bool(false)));
    assert_eq!(request.dimensions, None);

    let (request, format) = embeddings(json!({
        "model": MODEL, "input": ["a", "b"], "dimensions": 256,
        "encoding_format": "base64", "user": "u-1"
    }))
    .unwrap();
    assert_eq!(format, EncodingFormat::Base64);
    assert_eq!(request.items.len(), 2);
    assert_eq!(request.dimensions, Some(256));

    let error = |body: Value| embeddings(body).unwrap_err();
    assert_400(
        &error(json!({"model": MODEL, "input": [1, 2, 3]})),
        "input",
        "unsupported_value",
    );
    assert_400(
        &error(json!({"model": MODEL, "input": [[1, 2]]})),
        "input",
        "unsupported_value",
    );
    assert_400(
        &error(json!({"model": MODEL, "input": ""})),
        "input",
        "invalid_value",
    );
    assert_400(
        &error(json!({"model": MODEL, "input": ["a", ""]})),
        "input[1]",
        "invalid_value",
    );
    assert_400(
        &error(json!({"model": MODEL, "input": []})),
        "input",
        "invalid_value",
    );
    assert_400(
        &error(json!({"model": MODEL})),
        "input",
        "missing_required_parameter",
    );
    assert_400(
        &error(json!({"model": MODEL, "input": "a", "encoding_format": "int8"})),
        "encoding_format",
        "invalid_value",
    );
    assert_400(
        &error(json!({"model": MODEL, "input": "a", "dimensions": 0})),
        "dimensions",
        "invalid_value",
    );
    assert_400(
        &error(json!({"model": MODEL, "input": "a", "truncate": "END"})),
        "truncate",
        "unknown_parameter",
    );
}

fn embedding_response(rows: Vec<(usize, Vec<f32>)>) -> EmbeddingTextResponse {
    let mut response = EmbeddingTextResponse::new("task-3", AiMethodStatus::Succeeded);
    response.data = rows
        .into_iter()
        .map(|(index, embedding)| EmbeddingValue {
            index,
            id: None,
            embedding,
            embedding_space_id: "space-1".into(),
        })
        .collect();
    response.usage = Some(AiUsage {
        input_tokens: Some(7),
        total_tokens: Some(7),
        ..AiUsage::default()
    });
    response
}

#[test]
fn encodes_embeddings_as_floats_or_little_endian_base64() {
    let response = embedding_response(vec![(1, vec![0.25, -2.0]), (0, vec![0.1, 1.5])]);
    let floats = encode_embeddings(MODEL, &response, EncodingFormat::Float, 0).unwrap();
    assert_eq!(
        floats,
        json!({
            "object": "list",
            "data": [
                {"object": "embedding", "index": 0, "embedding": [0.1, 1.5]},
                {"object": "embedding", "index": 1, "embedding": [0.25, -2.0]}
            ],
            "model": MODEL,
            "usage": {"prompt_tokens": 7, "total_tokens": 7}
        })
    );
    let base64 = encode_embeddings(MODEL, &response, EncodingFormat::Base64, 0).unwrap();
    let bytes = STANDARD
        .decode(base64["data"][0]["embedding"].as_str().unwrap())
        .unwrap();
    let values = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(values, vec![0.1, 1.5]);
}

#[test]
fn embeddings_must_come_back_inline() {
    let mut artifact = embedding_response(Vec::new());
    artifact.data_resource = Some(ResourceRef::url("https://zone/artifact".into(), None));
    let error = encode_embeddings(MODEL, &artifact, EncodingFormat::Float, 0).unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_GATEWAY);
    assert_eq!(error.code.as_deref(), Some("unsupported_output"));
    let error = encode_embeddings(
        MODEL,
        &embedding_response(Vec::new()),
        EncodingFormat::Float,
        0,
    )
    .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("invalid_response"));
    let not_finite = embedding_response(vec![(0, vec![f32::NAN])]);
    assert!(encode_embeddings(MODEL, &not_finite, EncodingFormat::Float, 0).is_err());

    let mut failed = embedding_response(Vec::new());
    failed.status = AiMethodStatus::Failed;
    failed.error = Some(AiccError::new(
        AiccErrorCode::CreditInsufficient,
        "balance 0",
    ));
    let error = encode_embeddings(MODEL, &failed, EncodingFormat::Float, 0).unwrap_err();
    assert_eq!(error.status, StatusCode::PAYMENT_REQUIRED);
}

// ---------------------------------------------------------------------------
// Models.

fn view_model(
    exact_model: &str,
    instance: &str,
    operations: Vec<(ApiType, Vec<ProtocolExecutionMode>)>,
    availability: AiccProviderViewAvailability,
) -> AiccProviderViewModel {
    AiccProviderViewModel {
        exact_model: exact_model.into(),
        provider_instance_name: instance.into(),
        provider_model_id: exact_model.split('@').next().unwrap().into(),
        variant: None,
        model_driver_id: "openai".into(),
        origin_model_id: "m".into(),
        api_types: operations.iter().map(|(api_type, _)| *api_type).collect(),
        operations: operations
            .into_iter()
            .map(|(api_type, execution_modes)| AiccProviderViewOperation {
                api_type,
                execution_modes,
            })
            .collect(),
        capabilities: Default::default(),
        canonical_fields: Default::default(),
        video: None,
        credit_price: ModelCreditPrice {
            state: CreditPriceState::Free,
            source: None,
            entry_key: None,
            pricing: None,
            provider_cost_currency: None,
            credit_rate: None,
            provider_coefficient: 0.0,
            model_coefficient: 1.0,
        },
        availability,
    }
}

#[test]
fn lists_the_exact_models_this_server_can_run() {
    use AiccProviderViewAvailability::*;
    use ProtocolExecutionMode::*;
    let view = AiccProviderView {
        contract_version: 1,
        revision: "r1".into(),
        models: vec![
            view_model(
                "gpt-5.1@openai-main",
                "openai-main",
                vec![(ApiType::Llm, vec![Immediate, Stream])],
                Available,
            ),
            view_model(
                "text-embedding-3-small@openai-main",
                "openai-main",
                vec![(ApiType::EmbeddingText, vec![Immediate])],
                Unavailable,
            ),
            view_model(
                "gpt-image-1@openai-main",
                "openai-main",
                vec![(ApiType::ImageTextToImage, vec![Immediate])],
                Available,
            ),
            view_model(
                "sora-2@openai-main",
                "openai-main",
                vec![(ApiType::Llm, vec![NativeTask])],
                Available,
            ),
            view_model(
                "claude-opus@claude",
                "claude",
                vec![(ApiType::Llm, vec![Immediate])],
                Available,
            ),
            view_model(
                "gpt-5.1@openai-main",
                "openai-main",
                vec![(ApiType::Llm, vec![Immediate])],
                Available,
            ),
        ],
    };
    assert_eq!(
        encode_models(&view),
        json!({
            "object": "list",
            "data": [
                {"id": "gpt-5.1@openai-main", "object": "model", "created": 0, "owned_by": "openai-main"},
                {"id": "text-embedding-3-small@openai-main", "object": "model", "created": 0, "owned_by": "openai-main"},
                {"id": "gpt-image-1@openai-main", "object": "model", "created": 0, "owned_by": "openai-main"},
                {"id": "claude-opus@claude", "object": "model", "created": 0, "owned_by": "claude"}
            ]
        })
    );
}
