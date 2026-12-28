//! `aicc-krpc` contract tests: what it sends for each method, what it reads
//! back, the §4.14 error mapping and the version table. The golden samples
//! under `testdata/aicc_contract/v1/` are contract version 1: the upstream
//! side must keep accepting the requests (`requests/`) and this client must
//! keep decoding the answers (`responses/`).
//! `AICC_CONTRACT_GOLDEN_UPDATE=1` rewrites them.

use super::*;
use crate::protocol::{CodecLimits, CodecRegistry, MaterializedResource, ResolvedCredential};
use bytes::Bytes;
use reqwest::header::{HeaderMap, AUTHORIZATION};
use reqwest::StatusCode;

const BASE_URL: &str = "https://upstream.example/kapi/aicc";
const TOKEN: &str =
    "bkai_0123456789abcdef_00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const EXACT: &str = "openai-main/gpt-test@zone-b";
const GOLDEN_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/protocol/testdata/aicc_contract/v1"
);

fn registry() -> CodecRegistry {
    let mut registry = CodecRegistry::default();
    let (descriptor, codecs) = aicc_krpc_adapter();
    registry.register_codecs(descriptor, codecs).unwrap();
    registry
        .register_artifact_download(AICC_KRPC_ADAPTER_ID, aicc_krpc_artifact_download())
        .unwrap();
    registry
}

fn coordinate() -> ProviderStateCoordinate {
    ProviderStateCoordinate {
        provider_profile_id: "zone-aicc".into(),
        adapter_type: AICC_KRPC_ADAPTER_ID.into(),
        origin_provider: "openai".into(),
        origin_model: "gpt-test".into(),
    }
}

fn context() -> CodecContext {
    CodecContext {
        base_url: BASE_URL.into(),
        state_coordinate: coordinate(),
        state_namespace: None,
        credential: Some(ResolvedCredential::bearer("secret://upstream", TOKEN).unwrap()),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(600),
            max_request_bytes: AICC_UPSTREAM_MAX_BODY_BYTES,
            max_response_bytes: MAX_RESPONSE_BYTES,
        },
    }
}

fn image() -> Value {
    json!({"kind": "base64", "mime": "image/png", "data_base64": "cG5n"})
}

fn named_image() -> Value {
    json!({"kind": "named_object", "obj_id": "chunk:123456"})
}

fn audio_url() -> Value {
    json!({"kind": "url", "url": "https://media.internal/input.mp3", "mime_hint": "audio/mpeg"})
}

/// One canonical request per method, with inputs of every resource form.
fn sample_request(api_type: ApiType) -> AiccCall {
    let params = match api_type {
        ApiType::Llm => json!({
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": "hello"},
                {"type": "image", "source": named_image()}
            ]}],
            "max_output_tokens": 256,
            "idempotency_key": "caller-key",
            "task_options": {"parent_id": "downstream-parent"}
        }),
        ApiType::EmbeddingText => {
            json!({"items": [{"type": "text", "id": "a", "text": "hello"}], "prefer_artifact": "auto"})
        }
        ApiType::EmbeddingMultimodal => {
            json!({"items": [{"id": "a", "text": "hello", "image": image()}]})
        }
        ApiType::Decision => json!({
            "state": {"text": "hello"},
            "questions": [{"type": "boolean", "id": "q1", "instructions": "Is it a greeting?"}]
        }),
        ApiType::Rerank => json!({
            "query": "hello",
            "documents": [{"id": "d1", "text": "hello world"}, {"id": "d2", "text": "bye"}],
            "n": 1,
            "return_documents": true
        }),
        ApiType::ImageTextToImage => json!({"prompt": "A blue square"}),
        ApiType::ImageImageToImage => json!({"images": [named_image()], "prompt": "Make it red"}),
        ApiType::ImageInpaint => {
            json!({"image": image(), "mask": image(), "prompt": "Fill it"})
        }
        ApiType::ImageUpscale => json!({"image": image(), "scale": 2}),
        ApiType::ImageBackgroundRemove => json!({"image": image()}),
        ApiType::VisionOcr => json!({"document": image()}),
        ApiType::VisionCaption => json!({"image": image()}),
        ApiType::VisionDetect => json!({"image": image(), "classes": ["cat"]}),
        ApiType::VisionSegment => {
            json!({"image": image(), "prompt": {"type": "text", "text": "cat"}})
        }
        ApiType::AudioTextToSpeech => json!({"text": "hello", "voice": {"language": "en"}}),
        ApiType::AudioSpeechRecognition => json!({"audio": audio_url()}),
        ApiType::AudioCaption => json!({
            "audio": audio_url(),
            "time_range": {"start_seconds": 30, "end_seconds": 50},
            "language": "zh-CN",
            "return_segments": true
        }),
        ApiType::AudioMusic => json!({"prompt": "calm piano"}),
        ApiType::AudioEnhance => json!({"audio": audio_url(), "task": "denoise"}),
        ApiType::AgentComputerUse => json!({
            "task": "open the menu",
            "environment": {
                "environment_id": "env-1",
                "session_id": "session-1",
                "screenshot": image(),
                "viewport": {"width": 1280, "height": 720}
            },
            "allowed_actions": ["left_click"]
        }),
        other => panic!("{other:?} is not an immediate method"),
    };
    let mut params = params;
    params["exact_model"] = json!(EXACT);
    AiccCall::from_method_and_params(api_type.typed_method(), params)
        .unwrap_or_else(|error| panic!("{api_type:?} sample is invalid: {error}"))
}

/// The materialization the execution layer does before encoding.
fn materialized_context(request: &AiccCall) -> CodecContext {
    let mut context = context();
    let params = request.to_params().unwrap();
    for requirement in crate::call::collect_resource_requirements(&params) {
        let resource = match &requirement.resource {
            ResourceRef::Base64 { mime, data_base64 } => MaterializedResource::new(
                base64::engine::general_purpose::STANDARD
                    .decode(data_base64)
                    .unwrap(),
                mime.clone(),
                None,
            ),
            ResourceRef::Url { mime_hint, .. } => MaterializedResource::new(
                Bytes::from_static(b"downloaded"),
                mime_hint.clone().unwrap(),
                None,
            ),
            ResourceRef::NamedObject { .. } => {
                MaterializedResource::new(Bytes::from_static(b"object"), "image/png", None)
            }
        }
        .unwrap();
        context.resources.insert(
            crate::resource::ResourceKey::from_ref(&requirement.resource).into_string(),
            resource,
        );
    }
    context
}

fn input(request: AiccCall) -> CodecInput {
    CodecInput {
        canonical_request: request,
        resolved_parameters: BTreeMap::from([
            (
                AICC_ATTEMPT_KEY_PARAMETER.to_owned(),
                json!("aicc-task-1:0"),
            ),
            (AICC_UPSTREAM_BASE_URL_PARAMETER.to_owned(), json!(BASE_URL)),
        ]),
    }
}

fn encode(registry: &CodecRegistry, api_type: ApiType, input: &CodecInput) -> HttpRequest {
    let context = materialized_context(&input.canonical_request);
    registry
        .encode(
            AICC_KRPC_ADAPTER_ID,
            api_type.typed_method(),
            api_type,
            input,
            &context,
        )
        .unwrap_or_else(|error| panic!("{api_type:?} encode: {error}"))
}

fn body(request: &HttpRequest) -> &Value {
    match &request.body {
        HttpBody::Json(value) => value,
        _ => panic!("aicc-krpc sends JSON"),
    }
}

fn answer(value: Value) -> HttpResponse {
    HttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Bytes::from(serde_json::to_vec(&value).unwrap()),
        request_id: "req-1".into(),
        retry_after: None,
    }
}

async fn decode(api_type: ApiType, response: HttpResponse) -> ProtocolResultValue<ProtocolOutput> {
    let registry = registry();
    let input = input(sample_request(api_type));
    match registry
        .decode_with_input(
            AICC_KRPC_ADAPTER_ID,
            api_type.typed_method(),
            api_type,
            response,
            &input,
        )
        .await?
    {
        ProtocolExecution::Immediate(output) => Ok(output),
        ProtocolExecution::Stream(_) => panic!("aicc-krpc never streams"),
    }
}

/// One upstream answer per method, as an upstream of contract version 1
/// gives an external caller (cost in CREDIT, artifacts as Named Objects).
fn sample_result(api_type: ApiType) -> Value {
    let mut result = match api_type {
        ApiType::Llm => json!({
            "message": {"role": "assistant", "content": [
                {"type": "thinking", "source": {"provider_profile_id": "openai", "adapter_type": "openai-responses", "origin_provider": "openai", "origin_model": "gpt-test"}, "text": "plan", "provider_metadata": {"signature": "sig-1"}},
                {"type": "provider_state", "source": {"provider_profile_id": "openai", "adapter_type": "openai-responses", "origin_provider": "openai", "origin_model": "gpt-test"}, "provider": "openai", "value": {"type": "reasoning", "id": "rs_1"}},
                {"type": "text", "text": "hi"}
            ]},
            "finish_reason": "stop"
        }),
        ApiType::EmbeddingText | ApiType::EmbeddingMultimodal => json!({
            "data": [{"index": 0, "id": "a", "embedding": [0.25, 0.5], "embedding_space_id": "openai:text-embedding"}]
        }),
        ApiType::Rerank => json!({
            "results": [{"index": 0, "id": "d1", "score": 0.9, "document": {"id": "d1", "text": "hello world"}}]
        }),
        ApiType::Decision => json!({"answers": [], "model": "gpt-test"}),
        ApiType::ImageTextToImage | ApiType::ImageImageToImage | ApiType::ImageInpaint => {
            json!({"images": [named_image()]})
        }
        ApiType::ImageUpscale | ApiType::ImageBackgroundRemove => json!({"image": named_image()}),
        ApiType::VisionOcr => json!({"text": "invoice 42"}),
        ApiType::VisionCaption => json!({}),
        ApiType::VisionDetect => json!({}),
        ApiType::VisionSegment => json!({}),
        ApiType::AudioTextToSpeech | ApiType::AudioMusic => json!({"audio": named_image()}),
        ApiType::AudioSpeechRecognition => json!({"text": "hello"}),
        ApiType::AudioCaption => json!({"captions": [{"text": "Strings, then brass.", "segments": [
            {"start_seconds": 30, "end_seconds": 42, "text": "Strings repeat."},
            {"start_seconds": 42, "end_seconds": 50, "text": "Brass enters."}
        ]}]}),
        ApiType::AudioEnhance => json!({"audio": named_image()}),
        ApiType::AgentComputerUse => json!({"actions": []}),
        other => panic!("{other:?} is not an immediate method"),
    };
    let object = result.as_object_mut().unwrap();
    object.insert("task_id".into(), json!("upstream-task-1"));
    object.insert("status".into(), json!("succeeded"));
    object.insert(
        "usage".into(),
        json!({"input_tokens": 10, "output_tokens": 5, "cost": {"amount": 0.5, "currency": "CREDIT"}}),
    );
    object.insert("cost".into(), json!({"amount": 0.5, "currency": "CREDIT"}));
    json!({"result": result, "sys": [0]})
}

fn golden(path: &str, actual: &Value) -> Value {
    let file = format!("{GOLDEN_DIR}/{path}");
    if std::env::var("AICC_CONTRACT_GOLDEN_UPDATE").is_ok_and(|value| value == "1") {
        std::fs::create_dir_all(std::path::Path::new(&file).parent().unwrap()).unwrap();
        std::fs::write(&file, serde_json::to_string_pretty(actual).unwrap() + "\n").unwrap();
    }
    serde_json::from_str(
        &std::fs::read_to_string(&file)
            .unwrap_or_else(|_| panic!("missing golden {file}; run with AICC_CONTRACT_GOLDEN_UPDATE=1")),
    )
    .unwrap()
}

#[tokio::test]
async fn contract_v1_golden_requests_and_answers() {
    let registry = registry();
    for api_type in IMMEDIATE_API_TYPES {
        let method = api_type.typed_method();
        let request = encode(&registry, *api_type, &input(sample_request(*api_type)));
        let mut sent = body(&request).clone();
        sent["sys"][1] = json!("<api token>");
        assert_eq!(
            sent["params"][AICC_CONTRACT_VERSION_PARAM],
            AICC_CONTRACT_VERSION
        );
        sent["params"][AICC_CONTRACT_VERSION_PARAM] = json!(1);
        assert_eq!(
            golden(&format!("requests/{method}.json"), &sent),
            sent,
            "request of {method} changed; contract version 1 requests must stay accepted"
        );
        let answer_value = golden(&format!("responses/{method}.json"), &sample_result(*api_type));
        let output = decode(*api_type, answer(answer_value)).await.unwrap();
        output
            .validate_canonical_type(*api_type)
            .unwrap_or_else(|error| panic!("{method}: {error}"));
    }
}

#[test]
fn inference_lookup_requires_a_v2_upstream() {
    let request: Value = serde_json::from_str(include_str!(
        "testdata/aicc_contract/v2/requests/inference.lookup.json"
    ))
    .unwrap();
    let method = request["method"].as_str().unwrap();
    assert_eq!(method, buckyos_api::ai_methods::INFERENCE_LOOKUP);
    assert_eq!(method_since(method), 2);
    let params = &request["params"];
    let error = downgrade_request(method, params, 1, CONTRACT_ADDITIONS).unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::UnsupportedOperation);
    downgrade_request(method, params, 2, CONTRACT_ADDITIONS).unwrap();
}

#[test]
fn task_input_omission_requires_a_v3_upstream_and_does_not_forward_the_parent() {
    let expected: Value = serde_json::from_str(include_str!(
        "testdata/aicc_contract/v3/requests/chat.completions.create.json"
    ))
    .unwrap();
    let method = buckyos_api::ai_methods::CHAT_COMPLETIONS_CREATE;
    let input = input(
        AiccCall::from_method_and_params(
            method,
            json!({
                "exact_model": EXACT,
                "messages": [{"role": "user", "content": [{"type": "text", "text": "hello"}]}],
                "task_options": {"parent_id": "downstream-parent", "omit_input": true}
            }),
        )
        .unwrap(),
    );
    let mut context = materialized_context(&input.canonical_request);
    context.base_url = "https://omit-input.example/kapi/aicc".into();
    for version in [1, 2] {
        record_upstream_contract(&context.base_url, version);
        let error = encode_params(&input, &context, method).unwrap_err();
        assert_eq!(error.kind, ProtocolErrorKind::UnsupportedOperation);
    }
    record_upstream_contract(&context.base_url, 3);
    let request = registry()
        .encode(AICC_KRPC_ADAPTER_ID, method, ApiType::Llm, &input, &context)
        .unwrap();
    let mut sent = body(&request).clone();
    sent["sys"][1] = json!("<api token>");
    assert_eq!(
        sent["params"][AICC_CONTRACT_VERSION_PARAM],
        AICC_CONTRACT_VERSION
    );
    sent["params"][AICC_CONTRACT_VERSION_PARAM] = json!(3);
    assert_eq!(sent, expected);
}

#[test]
fn requests_carry_the_token_contract_and_upstream_identity() {
    let registry = registry();
    let request = encode(&registry, ApiType::Llm, &input(sample_request(ApiType::Llm)));
    assert_eq!(request.method, Method::POST);
    assert_eq!(request.url, BASE_URL);
    assert!(request.headers.get(AUTHORIZATION).is_none());
    let sent = body(&request);
    assert_eq!(sent["method"], "chat.completions.create");
    assert_eq!(sent["sys"], json!([0, TOKEN]));
    let params = &sent["params"];
    assert_eq!(params["exact_model"], "gpt-test@openai-main");
    assert_eq!(params[AICC_CONTRACT_VERSION_PARAM], json!(AICC_CONTRACT_VERSION));
    assert_eq!(params["idempotency_key"], "aicc-task-1:0");
    assert_eq!(params["execution_mode"], "immediate");
    assert!(params.get("task_options").is_none());
    let image = &params["messages"][0]["content"][1]["source"];
    assert_eq!(image["kind"], "base64");
    assert_eq!(
        image["data_base64"],
        base64::engine::general_purpose::STANDARD.encode(b"object")
    );

    let mut without_attempt = input(sample_request(ApiType::Llm));
    without_attempt
        .resolved_parameters
        .remove(AICC_ATTEMPT_KEY_PARAMETER);
    let request = encode(&registry, ApiType::Llm, &without_attempt);
    assert!(
        body(&request)["params"].get("idempotency_key").is_none(),
        "the caller's own key is never sent upstream"
    );

    let variant = AiccCall::from_method_and_params(
        "chat.completions.create",
        json!({"exact_model": "openai-main/org/gpt-test:reasoning-high@zone-b", "messages": []}),
    )
    .unwrap();
    let request = encode(&registry, ApiType::Llm, &input(variant));
    assert_eq!(
        body(&request)["params"]["exact_model"],
        "org/gpt-test:reasoning-high@openai-main"
    );

    let embedding = encode(
        &registry,
        ApiType::EmbeddingText,
        &input(sample_request(ApiType::EmbeddingText)),
    );
    assert_eq!(body(&embedding)["params"]["prefer_artifact"], false);
    let asr = encode(
        &registry,
        ApiType::AudioSpeechRecognition,
        &input(sample_request(ApiType::AudioSpeechRecognition)),
    );
    assert_eq!(body(&asr)["params"]["audio"]["kind"], "base64");
}

#[test]
fn a_bare_model_name_and_a_foreign_credential_are_refused() {
    assert!(upstream_exact_model("gpt-test@zone-b").is_err());
    assert_eq!(
        upstream_exact_model("main/gpt@zone-b").unwrap(),
        "gpt@main"
    );
    let registry = registry();
    let input = input(sample_request(ApiType::Rerank));
    let mut context = materialized_context(&input.canonical_request);
    context.credential = Some(ResolvedCredential::fal_key("secret://x", "key").unwrap());
    let error = registry
        .encode(
            AICC_KRPC_ADAPTER_ID,
            "rerank",
            ApiType::Rerank,
            &input,
            &context,
        )
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Authentication);
}

#[test]
fn inputs_above_the_upstream_body_limit_fail_locally() {
    let registry = registry();
    let large = AiccCall::from_method_and_params(
        "chat.completions.create",
        json!({
            "exact_model": EXACT,
            "messages": [{"role": "user", "content": [{"type": "text", "text": "x".repeat(AICC_UPSTREAM_MAX_BODY_BYTES)}]}]
        }),
    )
    .unwrap();
    let input = input(large);
    let error = registry
        .encode(
            AICC_KRPC_ADAPTER_ID,
            "chat.completions.create",
            ApiType::Llm,
            &input,
            &materialized_context(&input.canonical_request),
        )
        .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::InvalidRequest);
    assert!(error.message.contains("32 MiB"), "{}", error.message);
}

#[test]
fn a_newer_field_is_refused_for_an_older_upstream() {
    let additions = [
        ContractAddition {
            method: "*",
            pointer: "/messages/*/content/*/cache_hint",
            value: None,
            since: 2,
        },
        ContractAddition {
            method: "chat.completions.create",
            pointer: "/response_format/type",
            value: Some("grammar"),
            since: 2,
        },
    ];
    let plain = json!({"messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}]});
    downgrade_request("chat.completions.create", &plain, 1, &additions).unwrap();
    let newer = json!({"messages": [{"role": "user", "content": [{"type": "text", "text": "hi", "cache_hint": "long"}]}]});
    let error = downgrade_request("chat.completions.create", &newer, 1, &additions).unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::UnsupportedOperation);
    assert!(error.message.contains("version 2"), "{}", error.message);
    let new_value = json!({"messages": [], "response_format": {"type": "grammar"}});
    assert!(downgrade_request("chat.completions.create", &new_value, 1, &additions).is_err());
    assert!(downgrade_request("rerank", &new_value, 1, &additions).is_ok());
    let old_value = json!({"messages": [], "response_format": {"type": "json_schema"}});
    assert!(downgrade_request("chat.completions.create", &old_value, 1, &additions).is_ok());
    // An upstream that speaks version 2 takes both; this client never sends
    // past its own version anyway.
    if AICC_CONTRACT_VERSION >= 2 {
        assert!(downgrade_request("chat.completions.create", &newer, 2, &additions).is_ok());
    }
    assert_eq!(
        upstream_contract_version("https://unknown.example/kapi/aicc"),
        1
    );
    record_upstream_contract("https://Known.example/kapi/aicc/", 3);
    assert_eq!(upstream_contract_version("https://known.example/kapi/aicc"), 3);
}

#[tokio::test]
async fn answers_become_canonical_outputs_with_the_upstream_charge() {
    let output = decode(ApiType::ImageTextToImage, answer(sample_result(ApiType::ImageTextToImage)))
        .await
        .unwrap();
    for key in ["task_id", "status", "usage", "cost"] {
        assert!(output.value.get(key).is_none(), "{key}");
    }
    let usage = output.usage.as_ref().unwrap();
    assert_eq!(usage.reported_cost, Some(0.5));
    assert_eq!(usage.input_tokens, Some(10));
    assert!(usage.cost.is_none());
    let url = format!("{BASE_URL}/artifact/open?obj_id=chunk%3A123456");
    assert_eq!(output.value["images"][0], json!({"kind": "url", "url": url}));
    assert_eq!(output.artifacts.len(), 1);
    assert_eq!(output.artifacts[0].resource, ResourceRef::Url { url, mime_hint: None });

    let upstream_url = json!({"result": {"task_id": "t", "status": "succeeded", "audio": {"kind": "url", "url": "https://provider.example/a.mp3?sig=1"}}});
    let output = decode(ApiType::AudioTextToSpeech, answer(upstream_url))
        .await
        .unwrap();
    assert_eq!(
        output.value["audio"]["url"],
        format!(
            "{BASE_URL}/artifact/open?url=https%3A%2F%2Fprovider.example%2Fa.mp3%3Fsig%3D1"
        )
    );
    assert_eq!(output.usage.unwrap().characters, Some(5));

    let rerank = decode(ApiType::Rerank, answer(sample_result(ApiType::Rerank)))
        .await
        .unwrap();
    assert!(rerank.value["results"][0].get("document").is_none());
}

#[tokio::test]
async fn upstream_state_round_trips_through_the_downstream_block() {
    let output = decode(ApiType::Llm, answer(sample_result(ApiType::Llm)))
        .await
        .unwrap();
    let mut value = output.value;
    crate::protocol::finish_provider_state(&mut value, None, &coordinate());
    let content = value["message"]["content"].as_array().unwrap();
    assert_eq!(content[0]["type"], "thinking");
    assert_eq!(content[0]["source"], json!(coordinate()));
    assert_eq!(
        content[0]["provider_metadata"][UPSTREAM_STATE_KEY]["provider_metadata"]["signature"],
        "sig-1"
    );
    assert_eq!(content[1]["provider"], AICC_KRPC_PROTOCOL_FAMILY_ID);
    assert_eq!(content[1]["source"], json!(coordinate()));
    assert_eq!(
        content[1]["value"][UPSTREAM_STATE_KEY]["value"]["id"],
        "rs_1"
    );

    let mut messages = vec![json!({"role": "user", "content": [{"type": "text", "text": "hello"}]})];
    messages.push(value["message"].clone());
    messages.push(json!({"role": "assistant", "content": [
        {"type": "provider_state", "source": {"provider_profile_id": "openai", "adapter_type": "openai-responses", "origin_provider": "openai", "origin_model": "gpt-test"}, "provider": "openai", "value": {"type": "refusal", "refusal": "declined"}}
    ]}));
    // Reasoning of another source is dropped like its thinking; a message
    // left empty goes away.
    messages.push(json!({"role": "assistant", "content": [
        {"type": "provider_state", "source": {"provider_profile_id": "openai", "adapter_type": "openai-responses", "origin_provider": "openai", "origin_model": "gpt-test"}, "provider": "openai", "value": {"type": "reasoning", "summary": [{"type": "summary_text", "text": "older"}]}}
    ]}));
    messages.push(json!({"role": "user", "content": [{"type": "text", "text": "again"}]}));
    let replay = AiccCall::from_method_and_params(
        "chat.completions.create",
        json!({"exact_model": EXACT, "messages": messages}),
    )
    .unwrap();
    let registry = registry();
    let request = encode(&registry, ApiType::Llm, &input(replay));
    let sent = &body(&request)["params"]["messages"];
    let upstream = json!({"provider_profile_id": "openai", "adapter_type": "openai-responses", "origin_provider": "openai", "origin_model": "gpt-test"});
    assert_eq!(sent[1]["content"][0]["source"], upstream);
    assert_eq!(sent[1]["content"][0]["provider_metadata"], json!({"signature": "sig-1"}));
    assert_eq!(
        sent[1]["content"][1],
        json!({"type": "provider_state", "source": upstream, "provider": "openai", "value": {"type": "reasoning", "id": "rs_1"}})
    );
    assert_eq!(
        sent[2]["content"][0]["type"],
        "text",
        "provider state of another source is degraded to text"
    );
    assert!(sent[2]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("declined"));
    assert_eq!(sent.as_array().unwrap().len(), 4);
    assert_eq!(sent[3]["content"][0]["text"], "again");
    assert!(!sent.to_string().contains("older"));
}

/// A failed kRPC answer of an upstream AICC: every AICC error is a detailed
/// error (`error` text + `code` + the error as `data`).
fn failure(error: AiccError) -> HttpResponse {
    let wire = error.to_krpc_error();
    let kRPC::RPCErrors::Detailed(detail) = &wire else {
        panic!("AICC errors are detailed");
    };
    let mut value = json!({"error": wire.to_string(), "sys": [0], "code": detail.code});
    value["data"] = detail.data.clone().unwrap();
    answer(value)
}

/// What an AICC older than detailed errors answers with for a non-policy
/// error: only the text, with the error's JSON after the kRPC prefix.
fn text_failure(error: &AiccError) -> HttpResponse {
    let text = format!(
        "Failed due to reason: {}",
        serde_json::to_string(error).unwrap()
    );
    answer(json!({"error": text, "sys": [0]}))
}

#[tokio::test]
async fn upstream_errors_map_to_provider_failures_of_this_provider() {
    let mut quota = AiccError::new(AiccErrorCode::QuotaExhausted, "daily limit reached");
    quota.details = Some(json!({"reset_at_ms": 1_700_000_000_000_i64}));
    let error = decode(ApiType::Llm, failure(quota)).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::ProviderRejected);
    assert_eq!(error.provider_code.as_deref(), Some("upstream_quota_exhausted"));
    assert_eq!(
        error.details.as_ref().unwrap()["details"]["reset_at_ms"],
        1_700_000_000_000_i64
    );
    let public: AiccError = error.clone().into();
    assert_eq!(public.code, AiccErrorCode::ProviderError);
    assert_eq!(
        public.details.unwrap()["upstream"]["details"]["reset_at_ms"],
        1_700_000_000_000_i64
    );
    assert!(error.allows_model_failover() && !error.retry_same_model());

    let error = decode(
        ApiType::Llm,
        failure(AiccError::new(AiccErrorCode::CreditInsufficient, "balance 0")),
    )
    .await
    .unwrap_err();
    assert_eq!(error.provider_code.as_deref(), Some("upstream_credit_insufficient"));
    // This Zone's Credit at the upstream is this Provider's balance.
    assert!(error.is_balance_exhausted());
    assert_eq!(
        AiccError::from(error).code,
        AiccErrorCode::ProviderBalanceExhausted
    );

    // The upstream's own Provider has no balance: not this Zone's to top up.
    let error = decode(
        ApiType::Llm,
        failure(AiccError::new(
            AiccErrorCode::ProviderBalanceExhausted,
            "provider sn: Insufficient credit balance.",
        )),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.provider_code.as_deref(),
        Some("upstream_provider_balance_exhausted")
    );
    assert!(!error.is_balance_exhausted(), "{}", error.message);
    // Nor when an upstream without the code quotes its Provider's text.
    let mut quoted = AiccError::new(
        AiccErrorCode::ProviderError,
        "provider sn: OpenAI HTTP 429 Too Many Requests insufficient_balance: Insufficient credit balance.",
    );
    quoted.provider_code = Some("429".to_owned());
    let error = decode(ApiType::Llm, failure(quoted)).await.unwrap_err();
    assert!(!error.is_balance_exhausted(), "{}", error.message);
    assert_eq!(AiccError::from(error).code, AiccErrorCode::ProviderError);

    let mut revoked = AiccError::new(AiccErrorCode::ResourceNotPermitted, "not permitted");
    revoked.details = Some(json!({"reason": "provider_access_disabled"}));
    let error = decode(ApiType::Llm, failure(revoked)).await.unwrap_err();
    assert_eq!(
        error.provider_code.as_deref(),
        Some("upstream_resource_not_permitted")
    );
    assert!(error.message.contains("provider_access_disabled"));

    let error = decode(
        ApiType::Llm,
        failure(AiccError::new(AiccErrorCode::QuotaUnavailable, "db busy")),
    )
    .await
    .unwrap_err();
    assert!(error.retry_same_model());

    let error = decode(
        ApiType::Llm,
        failure(AiccError::new(
            AiccErrorCode::ContextLengthExceeded,
            "too long",
        )),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::ContextLengthExceeded);
    assert_eq!(AiccError::from(error).code, AiccErrorCode::ContextLengthExceeded);
    // An older upstream (§4.14: versions add each other both ways) still
    // carries the error in its text.
    let error = decode(
        ApiType::Llm,
        text_failure(&AiccError::new(
            AiccErrorCode::ContextLengthExceeded,
            "too long",
        )),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::ContextLengthExceeded);

    for code in [
        AiccErrorCode::InvalidRequest,
        AiccErrorCode::SchemaValidationFailed,
        AiccErrorCode::InvalidMethod,
        AiccErrorCode::UnsupportedOperation,
    ] {
        let error = decode(ApiType::Llm, failure(AiccError::new(code, "unknown field")))
            .await
            .unwrap_err();
        assert_eq!(error.kind, ProtocolErrorKind::ProviderRejected, "{code:?}");
        assert_eq!(error.provider_code.as_deref(), Some("upstream_contract_mismatch"));
        assert!(error.message.contains("contract version"), "{}", error.message);
        assert_eq!(AiccError::from(error).code, AiccErrorCode::ProviderError);
    }

    let mut busy = AiccError::new(AiccErrorCode::ProviderError, "OpenAI 503");
    busy.retriable = true;
    busy.provider_code = Some("server_error".into());
    busy.details = Some(json!({"retry_after_ms": 2000}));
    let error = decode(ApiType::Llm, failure(busy)).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Transport);
    assert_eq!(error.retry_after, Some(Duration::from_secs(2)));
    assert_eq!(error.provider_code.as_deref(), Some("server_error"));
    assert!(error.retry_same_model());

    let error = decode(
        ApiType::Llm,
        failure(AiccError::new(AiccErrorCode::Timeout, "upstream timed out")),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Timeout);

    let token = answer(json!({"error": "Invalid token: unknown API token", "sys": [0]}));
    let error = decode(ApiType::Llm, token).await.unwrap_err();
    assert_eq!(error.kind, ProtocolErrorKind::Authentication);
    assert_eq!(error.provider_code.as_deref(), Some("upstream_token_refused"));

    let mut http = answer(json!({}));
    http.status = StatusCode::UNAUTHORIZED;
    assert_eq!(
        decode(ApiType::Llm, http).await.unwrap_err().kind,
        ProtocolErrorKind::Authentication
    );

    let running = answer(json!({"result": {"task_id": "upstream-task-9", "status": "running"}}));
    let error = decode(ApiType::Llm, running).await.unwrap_err();
    assert_eq!(error.request_id.as_deref(), Some("upstream-task-9"));
    assert_eq!(error.provider_code.as_deref(), Some("upstream_task_running"));
    assert!(!error.retry_same_model());

    let failed = answer(json!({"result": {"task_id": "t", "status": "failed", "error": {"code": "credit_insufficient", "message": "balance 0"}}}));
    let error = decode(ApiType::Llm, failed).await.unwrap_err();
    assert_eq!(error.provider_code.as_deref(), Some("upstream_credit_insufficient"));
}

#[test]
fn artifacts_are_read_back_through_the_upstream_artifact_open() {
    let registry = registry();
    let url = upstream_artifact_url(BASE_URL, "obj_id", "chunk:123456").unwrap();
    let request = registry
        .artifact_download_request(AICC_KRPC_ADAPTER_ID, &url, &context())
        .unwrap();
    assert_eq!(request.method, Method::POST);
    assert_eq!(request.url, format!("{BASE_URL}/artifact/open"));
    assert_eq!(
        request.headers.get(AUTHORIZATION).unwrap(),
        &format!("Bearer {TOKEN}")
    );
    assert_eq!(body(&request), &json!({"obj_id": "chunk:123456"}));

    let url = upstream_artifact_url(BASE_URL, "url", "https://provider.example/a.mp3").unwrap();
    let request = registry
        .artifact_download_request(AICC_KRPC_ADAPTER_ID, &url, &context())
        .unwrap();
    assert_eq!(body(&request), &json!({"url": "https://provider.example/a.mp3"}));

    for foreign in [
        "https://other.example/kapi/aicc/artifact/open?obj_id=chunk:1",
        "https://upstream.example/kapi/aicc/other?obj_id=chunk:1",
        "https://upstream.example/kapi/aicc/artifact/open",
    ] {
        assert!(
            registry
                .artifact_download_request(AICC_KRPC_ADAPTER_ID, foreign, &context())
                .is_err(),
            "{foreign}"
        );
    }
}
