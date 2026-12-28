//! Cross-source replay of history whose native items decode already split
//! into canonical blocks (OpenAI Responses, Gemini Interactions): every
//! client sends the canonical blocks once and never turns reasoning into
//! visible text.

use super::*;
use buckyos_api::{
    AiContent, AiMessage, AiRole, AiToolResultContent, AiccCall, ApiType, LlmChatInvokeRequest,
    ProviderStateCoordinate,
};
use bytes::Bytes;
use reqwest::{header::HeaderMap, StatusCode};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

const RESPONSES_ANSWER: &str = "responses-answer-7f3a";
const RESPONSES_REFUSAL: &str = "responses-refusal-5d21";
const RESPONSES_SUMMARY: &str = "responses-summary-2b8d";
const RESPONSES_REASONING: &str = "responses-reasoning-9c1e";
const RESPONSES_ARGUMENTS: &str =
    r#"{"units": "C", "days": [3,1], "options": {"wind":true,"rain":false}, "city":"Paris"}"#;
const GEMINI_ANSWER: &str = "gemini-answer-41c6";
const GEMINI_SUMMARY: &str = "gemini-summary-e08b";

fn coordinate(adapter: &str, model: &str) -> ProviderStateCoordinate {
    ProviderStateCoordinate {
        provider_profile_id: format!("{adapter}-profile"),
        adapter_type: adapter.into(),
        origin_provider: format!("{adapter}-origin"),
        origin_model: model.into(),
    }
}

fn context(state_coordinate: ProviderStateCoordinate) -> CodecContext {
    let credential = match state_coordinate.adapter_type.as_str() {
        "claude-messages" => {
            ResolvedCredential::named_header("secret://test", "x-api-key", "test-key")
        }
        "gemini-interactions" | "gemini-generate-content" => {
            ResolvedCredential::named_header("secret://test", "x-goog-api-key", "test-key")
        }
        _ => ResolvedCredential::bearer("secret://test", "test-key"),
    };
    CodecContext {
        state_namespace: None,
        base_url: "https://example.com/v1".into(),
        state_coordinate,
        credential: Some(credential.unwrap()),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(10),
            max_request_bytes: 1048576,
            max_response_bytes: 1048576,
        },
    }
}

fn response(value: Value) -> HttpResponse {
    HttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Bytes::from(serde_json::to_vec(&value).unwrap()),
        request_id: "foreign-replay".into(),
        retry_after: None,
    }
}

/// The assistant message AICC stores for one upstream answer: decoded by the
/// client, then bound to the call's source like every response.
async fn decoded(
    registry: &CodecRegistry,
    (adapter, operation): (&str, &str),
    answer: Value,
    source: &ProviderStateCoordinate,
) -> AiMessage {
    let ProtocolExecution::Immediate(mut output) = registry
        .decode(adapter, operation, ApiType::Llm, response(answer))
        .await
        .unwrap()
    else {
        panic!("{adapter}: expected an immediate result");
    };
    finish_provider_state(&mut output.value, None, source);
    serde_json::from_value(output.value["message"].clone()).unwrap()
}

fn tool_result(call_id: &str) -> AiMessage {
    AiMessage::new(
        AiRole::Tool,
        vec![AiContent::ToolResult {
            call_id: call_id.into(),
            content: vec![AiToolResultContent::Text {
                text: "sunny".into(),
            }],
            is_error: false,
        }],
    )
}

const RESPONSES: (&str, &str) = ("openai-responses", "responses.create");
const GEMINI: (&str, &str) = ("gemini-interactions", "interactions.create");

/// One tool-call turn (reasoning + function call) and one answer turn
/// (output text + refusal) from OpenAI Responses.
async fn responses_history(
    registry: &CodecRegistry,
    source: &ProviderStateCoordinate,
) -> Vec<AiMessage> {
    let tool_turn = decoded(
        registry,
        RESPONSES,
        json!({"id": "resp_1", "status": "completed", "output": [
            {"type": "reasoning", "id": "rs_1",
             "summary": [{"type": "summary_text", "text": RESPONSES_SUMMARY}],
             "content": [{"type": "reasoning_text", "text": RESPONSES_REASONING}],
             "encrypted_content": "opaque"},
            {"type": "function_call", "id": "fc_1", "call_id": "call_r", "name": "weather",
             "arguments": RESPONSES_ARGUMENTS, "status": "completed"}
        ]}),
        source,
    )
    .await;
    let answer_turn = decoded(
        registry,
        RESPONSES,
        json!({"id": "resp_2", "status": "completed", "output": [
            {"type": "message", "id": "msg_1", "role": "assistant", "status": "completed", "content": [
                {"type": "output_text", "text": RESPONSES_ANSWER, "annotations": []},
                {"type": "refusal", "refusal": RESPONSES_REFUSAL}
            ]}
        ]}),
        source,
    )
    .await;
    vec![tool_turn, tool_result("call_r"), answer_turn]
}

/// One tool-call turn (thought + function call) and one answer turn
/// (model output) from Gemini Interactions.
async fn gemini_history(
    registry: &CodecRegistry,
    source: &ProviderStateCoordinate,
) -> Vec<AiMessage> {
    let tool_turn = decoded(
        registry,
        GEMINI,
        json!({"id": "int_1", "status": "requires_action", "steps": [
            {"type": "thought", "summary": [{"type": "text", "text": GEMINI_SUMMARY}], "signature": "sig-g"},
            {"type": "function_call", "id": "call_g", "name": "weather", "arguments": {"city": "Rome"}}
        ]}),
        source,
    )
    .await;
    let answer_turn = decoded(
        registry,
        GEMINI,
        json!({"id": "int_2", "status": "completed", "steps": [
            {"type": "model_output", "content": [{"type": "text", "text": GEMINI_ANSWER}]}
        ]}),
        source,
    )
    .await;
    vec![tool_turn, tool_result("call_g"), answer_turn]
}

fn request(history: Vec<AiMessage>) -> AiccCall {
    let mut messages = vec![AiMessage::text(AiRole::User, "weather?")];
    messages.extend(history);
    messages.push(AiMessage::text(AiRole::User, "and tomorrow?"));
    let mut request = LlmChatInvokeRequest::new("upstream/test-model@zone-b", messages);
    request.max_output_tokens = Some(64);
    AiccCall::ChatCompletionsCreate(request)
}

fn input(adapter: &str, canonical_request: &AiccCall) -> CodecInput {
    let resolved_parameters = if adapter == "aicc-krpc" {
        BTreeMap::from([
            (
                aicc_krpc::AICC_ATTEMPT_KEY_PARAMETER.into(),
                json!("task-1:0"),
            ),
            (
                aicc_krpc::AICC_UPSTREAM_BASE_URL_PARAMETER.into(),
                json!("https://zone-b.example/kapi/aicc"),
            ),
        ])
    } else {
        BTreeMap::from([("provider_model_id".into(), json!("target-model"))])
    };
    CodecInput {
        canonical_request: canonical_request.clone(),
        resolved_parameters,
    }
}

const TARGETS: [(&str, &str); 6] = [
    RESPONSES,
    ("openai-chat-completions", "chat.completions.create"),
    ("claude-messages", "messages.create"),
    GEMINI,
    ("gemini-generate-content", "models.generateContent"),
    ("aicc-krpc", "chat.completions.create"),
];

fn encoded(
    registry: &CodecRegistry,
    (adapter, operation): (&str, &str),
    request: &AiccCall,
    target: ProviderStateCoordinate,
) -> String {
    let wire = registry
        .encode(
            adapter,
            operation,
            ApiType::Llm,
            &input(adapter, request),
            &context(target),
        )
        .unwrap_or_else(|error| panic!("{adapter}: {error}"));
    let HttpBody::Json(body) = wire.body else {
        panic!("{adapter}: expected a JSON body");
    };
    body.to_string()
}

#[tokio::test]
async fn flash_upgrade_keeps_parallel_calls_and_images_without_replaying_foreign_reasoning() {
    let registry = builtin_codecs_for_test();
    let source = ProviderStateCoordinate {
        provider_profile_id: "deepseek".into(),
        adapter_type: RESPONSES.0.into(),
        origin_provider: "deepseek".into(),
        origin_model: "deepseek-v4.1-flash".into(),
    };
    let assistant = decoded(
        &registry,
        RESPONSES,
        json!({"id":"resp_1","status":"completed","output":[
            {"type":"reasoning","id":"old-state","encrypted_content":"private-1017"},
            {"type":"function_call","call_id":"left","name":"read_left","arguments":"{}"},
            {"type":"function_call","call_id":"right","name":"read_right","arguments":"{}"}
        ]}),
        &source,
    )
    .await;
    let image = buckyos_api::ResourceRef::base64("image/gif".into(), "R0lGODlhAQABAA==".into());
    let history = request(vec![
        AiMessage::new(
            AiRole::User,
            vec![AiContent::Image {
                source: image.clone(),
            }],
        ),
        assistant,
        AiMessage::new(
            AiRole::Tool,
            vec![AiContent::ToolResult {
                call_id: "right".into(),
                content: vec![AiToolResultContent::Image { source: image }],
                is_error: false,
            }],
        ),
        tool_result("left"),
    ]);
    let upgraded = ProviderStateCoordinate {
        origin_model: "deepseek-v4.1-flash-20261214".into(),
        ..source.clone()
    };
    let router = ProviderStateCoordinate {
        provider_profile_id: "openrouter".into(),
        adapter_type: "openrouter-responses".into(),
        ..upgraded.clone()
    };
    for target in [source.clone(), upgraded, router] {
        let body = encoded(
            &registry,
            (&target.adapter_type, RESPONSES.1),
            &history,
            target.clone(),
        );
        assert_eq!(body.contains("private-1017"), target == source);
        let body: Value = serde_json::from_str(&body).unwrap();
        let items = body["input"].as_array().unwrap();
        assert_eq!(items[1]["content"][0]["type"], "input_image");
        let calls = items
            .iter()
            .filter(|item| item["type"] == "function_call")
            .map(|item| item["call_id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(calls, ["left", "right"]);
        let results = items
            .iter()
            .filter(|item| item["type"] == "function_call_output")
            .collect::<Vec<_>>();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["call_id"], "right");
        assert_eq!(results[0]["output"][0]["type"], "input_image");
        assert_eq!(results[1]["call_id"], "left");
        assert_eq!(results[1]["output"][0]["type"], "input_text");
    }
}

#[tokio::test]
async fn another_source_gets_each_answer_once_and_no_reasoning() {
    let registry = builtin_codecs_for_test();
    let responses_source = coordinate("openai-responses", "history-model");
    let gemini_source = coordinate("gemini-interactions", "history-model");
    let mut history = responses_history(&registry, &responses_source).await;
    history.extend(gemini_history(&registry, &gemini_source).await);
    let request = request(history);

    for target in TARGETS {
        let body = encoded(
            &registry,
            target,
            &request,
            coordinate(target.0, "target-model"),
        );
        let adapter = target.0;
        for answer in [RESPONSES_ANSWER, GEMINI_ANSWER] {
            assert_eq!(
                body.matches(answer).count(),
                1,
                "{adapter}: {answer} in {body}"
            );
        }
        for reasoning in [RESPONSES_SUMMARY, RESPONSES_REASONING, GEMINI_SUMMARY] {
            assert!(
                !body.contains(reasoning),
                "{adapter}: {reasoning} in {body}"
            );
        }
        // The refusal part has no canonical block: it still degrades to text.
        assert_eq!(
            body.matches(RESPONSES_REFUSAL).count(),
            1,
            "{adapter}: {body}"
        );
        assert_eq!(
            body.matches("degraded to text").count(),
            1,
            "{adapter}: {body}"
        );
        // Tool calls survive as canonical tool use.
        assert!(
            body.contains("Paris") && body.contains("Rome"),
            "{adapter}: {body}"
        );
    }
}

#[tokio::test]
async fn replayed_tool_arguments_are_stable_across_requests() {
    let registry = builtin_codecs_for_test();
    let source = coordinate(RESPONSES.0, "history-model");
    let call = request(responses_history(&registry, &source).await);
    let params = call.to_params().unwrap();
    let expected =
        r#"{"city":"Paris","days":[3,1],"options":{"rain":false,"wind":true},"units":"C"}"#;
    for target in [
        ("legacy-openai-chat-completions", "chat.completions.create"),
        ("openai-chat-completions", "chat.completions.create"),
        RESPONSES,
    ] {
        let destination = coordinate(target.0, "target-model");
        for _ in 0..8 {
            let fresh = AiccCall::from_method_and_params(call.method(), params.clone()).unwrap();
            let body = encoded(&registry, target, &fresh, destination.clone());
            let body: Value = serde_json::from_str(&body).unwrap();
            let arguments = if target == RESPONSES {
                &body["input"][1]["arguments"]
            } else {
                &body["messages"][1]["tool_calls"][0]["function"]["arguments"]
            };
            assert_eq!(arguments, expected, "{}", target.0);
        }
    }
}

#[tokio::test]
async fn the_same_source_still_replays_the_native_items() {
    let registry = builtin_codecs_for_test();
    let source = coordinate("openai-responses", "history-model");
    let request = request(responses_history(&registry, &source).await);
    let body = encoded(&registry, RESPONSES, &request, source);
    assert!(body.contains("\"rs_1\""), "{body}");
    assert!(body.contains(RESPONSES_SUMMARY), "{body}");
    assert_eq!(body.matches(RESPONSES_ANSWER).count(), 1, "{body}");
    assert!(!body.contains("degraded to text"), "{body}");
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["input"][2]["arguments"], RESPONSES_ARGUMENTS);
}
