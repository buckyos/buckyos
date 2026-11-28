use super::*;
use async_trait::async_trait;
use buckyos_api::{
    format_api_token, AiContent, AiMessage, AiMethodStatus, AiRole, AiUsage, CancelResponse,
    EmbeddingTextRequest, EmbeddingTextResponse, EmbeddingValue, LlmChatInvokeRequest,
    LlmChatInvokeResponse,
};
use serde_json::json;
use std::sync::Mutex;

fn api_key() -> String {
    format_api_token("0123456789abcdef", &"ab".repeat(32))
}

fn headers(authorization: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(value) = authorization {
        headers.insert(
            http::header::AUTHORIZATION,
            HeaderValue::from_str(value).unwrap(),
        );
    }
    headers
}

fn bearer() -> HeaderMap {
    headers(Some(&format!("Bearer {}", api_key())))
}

#[test]
fn routes_known_paths_and_claims_the_whole_openai_prefix() {
    assert_eq!(
        route(&Method::POST, "/kapi/aicc/openai/v1/chat/completions").unwrap(),
        Ok(ServerRoute::OpenAiChatCompletions)
    );
    assert_eq!(
        route(&Method::POST, "/kapi/aicc/openai/v1/chat/completions/").unwrap(),
        Ok(ServerRoute::OpenAiChatCompletions)
    );
    assert_eq!(
        route(&Method::GET, "/kapi/aicc/openai/v1/models").unwrap(),
        Ok(ServerRoute::OpenAiModels)
    );
    assert_eq!(
        route(&Method::POST, "/kapi/aicc/openai/v1/embeddings").unwrap(),
        Ok(ServerRoute::OpenAiEmbeddings)
    );

    let wrong_method = route(&Method::GET, "/kapi/aicc/openai/v1/chat/completions")
        .unwrap()
        .unwrap_err();
    assert_eq!(wrong_method.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(wrong_method.allow.as_deref(), Some("POST"));
    let reply = wrong_method.into_reply();
    assert!(reply
        .headers
        .iter()
        .any(|(name, value)| *name == ALLOW && value == "POST"));
    let wrong_method = route(&Method::POST, "/kapi/aicc/openai/v1/models")
        .unwrap()
        .unwrap_err();
    assert_eq!(wrong_method.allow.as_deref(), Some("GET"));

    for unknown in [
        "/kapi/aicc/openai",
        "/kapi/aicc/openai/v1",
        "/kapi/aicc/openai/v1/responses",
        "/kapi/aicc/openai/v1/models/gpt-5.1@openai-main",
        "/kapi/aicc/openai/v2/chat/completions",
    ] {
        let error = route(&Method::POST, unknown).unwrap().unwrap_err();
        assert_eq!(error.status, StatusCode::NOT_FOUND, "{unknown}");
        assert_eq!(error.code.as_deref(), Some("unknown_url"));
    }
    for other in [
        "/kapi/aicc",
        "/kapi/aicc/",
        "/kapi/aicc/artifact/open",
        "/kapi/aicc/openaiv1/chat/completions",
        "/kapi/aicc/anthropic/v1/messages",
    ] {
        assert!(route(&Method::POST, other).is_none(), "{other}");
    }
}

#[test]
fn api_token_only_accepts_a_bearer_aicc_api_key() {
    assert_eq!(api_token(&bearer()).unwrap(), api_key());
    assert_eq!(
        api_token(&headers(Some(&format!("bearer   {}  ", api_key())))).unwrap(),
        api_key()
    );
    let missing = api_token(&headers(None)).unwrap_err();
    assert_eq!(missing.status, StatusCode::UNAUTHORIZED);
    assert_eq!(missing.code.as_deref(), Some("missing_api_key"));
    assert_eq!(
        api_token(&headers(Some("Bearer ")))
            .unwrap_err()
            .code
            .as_deref(),
        Some("missing_api_key")
    );
    for invalid in [
        format!("Basic {}", api_key()),
        api_key(),
        "Bearer eyJhbGciOiJFZERTQSJ9.e30.sig".to_string(),
        "Bearer sk-proj-abc".to_string(),
        format!("Bearer {}x", api_key()),
    ] {
        let error = api_token(&headers(Some(&invalid))).unwrap_err();
        assert_eq!(error.status, StatusCode::UNAUTHORIZED, "{invalid}");
        assert_eq!(error.code.as_deref(), Some("invalid_api_key"), "{invalid}");
        assert!(!error.message.contains("abab"), "never echo the key");
    }
}

#[test]
fn idempotency_key_header_is_optional_and_bounded() {
    assert_eq!(idempotency_key(&HeaderMap::new()).unwrap(), None);
    let mut map = HeaderMap::new();
    map.insert(IDEMPOTENCY_KEY_HEADER, HeaderValue::from_static("retry-1"));
    assert_eq!(idempotency_key(&map).unwrap().as_deref(), Some("retry-1"));
    for invalid in ["", "   ", "has space", &"k".repeat(257)] {
        let mut map = HeaderMap::new();
        map.insert(
            IDEMPOTENCY_KEY_HEADER,
            HeaderValue::from_str(invalid).unwrap(),
        );
        assert_eq!(
            idempotency_key(&map).unwrap_err().status,
            StatusCode::BAD_REQUEST,
            "{invalid:?}"
        );
    }
    let mut twice = HeaderMap::new();
    twice.append(IDEMPOTENCY_KEY_HEADER, HeaderValue::from_static("a"));
    twice.append(IDEMPOTENCY_KEY_HEADER, HeaderValue::from_static("b"));
    assert!(idempotency_key(&twice).is_err());
}

const MODEL: &str = "gpt-5.1@openai-main";

fn chat_facts() -> RequestFacts<'static> {
    RequestFacts {
        model: Some(MODEL),
        input_param: Some("messages"),
    }
}

#[test]
fn every_aicc_error_code_maps_explicitly() {
    use AiccErrorCode::*;
    let expected: &[(AiccErrorCode, u16, &str, &str)] = &[
        (
            InvalidRequest,
            400,
            "invalid_request_error",
            "invalid_request",
        ),
        (
            InvalidMethod,
            400,
            "invalid_request_error",
            "invalid_method",
        ),
        (
            SchemaValidationFailed,
            400,
            "invalid_request_error",
            "schema_validation_failed",
        ),
        (
            InvalidModelName,
            404,
            "invalid_request_error",
            "model_not_found",
        ),
        (
            ResourceInvalid,
            400,
            "invalid_request_error",
            "resource_invalid",
        ),
        (
            NoProviderAvailable,
            503,
            "server_error",
            "no_provider_available",
        ),
        (NoCandidateModel, 503, "server_error", "no_candidate_model"),
        (
            ProviderStartFailed,
            502,
            "server_error",
            "provider_start_failed",
        ),
        (ProviderError, 502, "server_error", "provider_error"),
        (
            UnsupportedOperation,
            400,
            "invalid_request_error",
            "unsupported_operation",
        ),
        (
            UnsupportedExecutionMode,
            400,
            "invalid_request_error",
            "unsupported_execution_mode",
        ),
        (Timeout, 504, "server_error", "timeout"),
        (
            BudgetExceeded,
            400,
            "invalid_request_error",
            "budget_exceeded",
        ),
        (PolicyDenied, 403, "permission_error", "policy_denied"),
        (
            IdempotencyConflict,
            422,
            "invalid_request_error",
            "idempotency_conflict",
        ),
        (
            SettingsRevisionConflict,
            409,
            "invalid_request_error",
            "settings_revision_conflict",
        ),
        (Cancelled, 499, "invalid_request_error", "cancelled"),
        (InternalError, 500, "server_error", "internal_error"),
        (QuotaExhausted, 429, "rate_limit_error", "quota_exhausted"),
        (
            CreditInsufficient,
            402,
            "insufficient_quota",
            "credit_insufficient",
        ),
        (QuotaUnavailable, 503, "server_error", "quota_unavailable"),
        (
            ResourceNotPermitted,
            404,
            "invalid_request_error",
            "model_not_found",
        ),
        (
            AttributionUnavailable,
            403,
            "permission_error",
            "attribution_unavailable",
        ),
        (
            ContextLengthExceeded,
            400,
            "invalid_request_error",
            "context_length_exceeded",
        ),
    ];
    assert_eq!(expected.len(), ALL_ERROR_CODES.len());
    for (code, status, error_type, wire_code) in expected {
        assert!(ALL_ERROR_CODES.contains(code));
        let error = aicc_error(&AiccError::new(*code, "upstream says no"), chat_facts(), 0);
        assert_eq!(error.status.as_u16(), *status, "{code:?}");
        assert_eq!(error.error_type, *error_type, "{code:?}");
        assert_eq!(error.code.as_deref(), Some(*wire_code), "{code:?}");
        let body = error.body();
        assert_eq!(body["error"]["type"], *error_type);
        assert!(body["error"].as_object().unwrap().contains_key("param"));
        assert_eq!(error_class(*code).status.as_u16(), *status);
    }
}

#[test]
fn not_permitted_answers_like_an_unknown_model() {
    let unknown = ServerError::model_not_found(MODEL);
    for error in [
        AiccError::new(
            AiccErrorCode::ResourceNotPermitted,
            "hidden instance openai-main",
        ),
        AiccError {
            details: Some(json!({"reason": "unpriced"})),
            ..AiccError::new(AiccErrorCode::ResourceNotPermitted, "no price")
        },
        AiccError::new(AiccErrorCode::InvalidModelName, "bad"),
    ] {
        let mapped = aicc_error(&error, chat_facts(), 0);
        assert_eq!(mapped, unknown);
        assert!(!mapped.message.contains("hidden"));
    }
    assert_eq!(
        unknown.message,
        "The model `gpt-5.1@openai-main` does not exist or you do not have access to it."
    );

    let disabled = AiccError {
        details: Some(json!({"reason": buckyos_api::PROVIDER_ACCESS_DISABLED_REASON})),
        ..AiccError::new(
            AiccErrorCode::ResourceNotPermitted,
            "external use is turned off for this account",
        )
    };
    let mapped = aicc_error(&disabled, chat_facts(), 0);
    assert_eq!(mapped.status, StatusCode::FORBIDDEN);
    assert_eq!(mapped.code.as_deref(), Some("provider_access_disabled"));
    let listing = aicc_error(
        &AiccError::new(AiccErrorCode::ResourceNotPermitted, "no AI resources"),
        RequestFacts::default(),
        0,
    );
    assert_eq!(listing.status, StatusCode::FORBIDDEN);
    assert_eq!(listing.message, "no AI resources");
}

#[test]
fn context_length_names_the_input_and_waits_are_retry_after() {
    let error = AiccError::new(AiccErrorCode::ContextLengthExceeded, "too long");
    assert_eq!(
        aicc_error(&error, chat_facts(), 0).param.as_deref(),
        Some("messages")
    );
    let embeddings = RequestFacts {
        model: Some(MODEL),
        input_param: Some("input"),
    };
    assert_eq!(
        aicc_error(&error, embeddings, 0).param.as_deref(),
        Some("input")
    );

    let quota = AiccError {
        details: Some(json!({"reset_at_ms": 10_500, "blocking": []})),
        ..AiccError::new(AiccErrorCode::QuotaExhausted, "5h limit used up")
    };
    let mapped = aicc_error(&quota, chat_facts(), 1_000);
    assert_eq!(mapped.retry_after_s, Some(10));
    let reply = mapped.into_reply();
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(reply
        .headers
        .iter()
        .any(|(name, value)| *name == RETRY_AFTER && value == "10"));
    let past = aicc_error(&quota, chat_facts(), 20_000);
    assert_eq!(past.retry_after_s, None);

    let provider = AiccError {
        details: Some(json!({"retry_after_ms": 1, "http_status": 429})),
        retriable: true,
        ..AiccError::new(AiccErrorCode::ProviderError, "slow down")
    };
    assert_eq!(
        aicc_error(&provider, chat_facts(), 0).retry_after_s,
        Some(1)
    );
}

#[test]
fn rpc_errors_map_through_the_aicc_error_they_carry() {
    let detailed = AiccError::new(AiccErrorCode::CreditInsufficient, "balance 0").to_krpc_error();
    assert!(matches!(detailed, RPCErrors::Detailed(_)));
    assert_eq!(
        rpc_error(&detailed, chat_facts(), 0).status,
        StatusCode::PAYMENT_REQUIRED
    );
    let body = AiccError::new(AiccErrorCode::Timeout, "slow").to_krpc_error();
    assert_eq!(
        rpc_error(&body, chat_facts(), 0).status,
        StatusCode::GATEWAY_TIMEOUT
    );
    let denied = AiccError::new(AiccErrorCode::PolicyDenied, "group gone").to_krpc_error();
    assert!(matches!(denied, RPCErrors::NoPermission(_)));
    assert_eq!(
        rpc_error(&denied, chat_facts(), 0).status,
        StatusCode::FORBIDDEN
    );

    for auth in [
        RPCErrors::InvalidToken("the API key was revoked".into()),
        RPCErrors::TokenExpired("expired".into()),
    ] {
        let mapped = rpc_error(&auth, chat_facts(), 0);
        assert_eq!(mapped.status, StatusCode::UNAUTHORIZED);
        assert_eq!(mapped.code.as_deref(), Some("invalid_api_key"));
    }
    let cases = [
        (RPCErrors::NoPermission("rbac".into()), 403),
        (RPCErrors::ParseRequestError("bad".into()), 400),
        (RPCErrors::ServiceNotValid("down".into()), 503),
        (RPCErrors::ParserResponseError("odd".into()), 502),
        (RPCErrors::ReasonError("boom".into()), 500),
        (RPCErrors::UnknownMethod("x".into()), 500),
    ];
    for (error, status) in cases {
        assert_eq!(
            rpc_error(&error, chat_facts(), 0).status.as_u16(),
            status,
            "{error}"
        );
    }
}

#[derive(Default)]
struct FakeAicc {
    chat: Mutex<Vec<(LlmChatInvokeRequest, Option<String>)>>,
    embedding: Mutex<Vec<(EmbeddingTextRequest, Option<String>)>>,
    listings: Mutex<Vec<(Option<AiccListView>, Option<String>)>>,
    fail: Mutex<Option<RPCErrors>>,
}

impl FakeAicc {
    fn fail_next(&self, error: RPCErrors) {
        *self.fail.lock().unwrap() = Some(error);
    }

    fn take_failure(&self) -> Result<(), RPCErrors> {
        match self.fail.lock().unwrap().take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl AiccHandler for FakeAicc {
    async fn handle_cancel(
        &self,
        _task_id: &str,
        _ctx: RPCContext,
    ) -> Result<CancelResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod("cancel".into()))
    }

    async fn handle_chat_completions_create(
        &self,
        request: LlmChatInvokeRequest,
        ctx: RPCContext,
    ) -> Result<LlmChatInvokeResponse, RPCErrors> {
        self.chat.lock().unwrap().push((request, ctx.token));
        self.take_failure()?;
        let mut response = LlmChatInvokeResponse {
            task_id: "task-1".into(),
            status: AiMethodStatus::Succeeded,
            message: Some(AiMessage::text(AiRole::Assistant, "Hello")),
            tool_calls: Vec::new(),
            usage: None,
            cost: None,
            finish_reason: Some("stop".into()),
            provider_task_ref: None,
            route_trace: None,
            event_ref: None,
            error: None,
        };
        response.usage = Some(AiUsage {
            input_tokens: Some(3),
            output_tokens: Some(1),
            total_tokens: Some(4),
            ..AiUsage::default()
        });
        Ok(response)
    }

    async fn handle_embedding_text(
        &self,
        request: EmbeddingTextRequest,
        ctx: RPCContext,
    ) -> Result<EmbeddingTextResponse, RPCErrors> {
        self.embedding.lock().unwrap().push((request, ctx.token));
        self.take_failure()?;
        let mut response = EmbeddingTextResponse::new("task-2", AiMethodStatus::Succeeded);
        response.data = vec![EmbeddingValue {
            index: 0,
            id: None,
            embedding: vec![0.5, -1.0],
            embedding_space_id: "space".into(),
        }];
        Ok(response)
    }

    async fn handle_list_models(
        &self,
        request: ListModelsRequest,
        ctx: RPCContext,
    ) -> Result<Value, RPCErrors> {
        self.listings
            .lock()
            .unwrap()
            .push((request.view, ctx.token));
        self.take_failure()?;
        Ok(json!({"contract_version": 1, "revision": "r1", "models": []}))
    }
}

fn chat_body() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "model": MODEL,
        "messages": [{"role": "user", "content": "Hi"}]
    }))
    .unwrap()
}

#[tokio::test]
async fn serve_runs_chat_with_the_api_key_and_idempotency_key() {
    let fake = FakeAicc::default();
    let mut request_headers = bearer();
    request_headers.insert(IDEMPOTENCY_KEY_HEADER, HeaderValue::from_static("retry-7"));
    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiChatCompletions,
        &request_headers,
        &chat_body(),
        RPCContext::default(),
        1_700_000_000_123,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body,
        json!({
            "id": "task-1",
            "object": "chat.completion",
            "created": 1_700_000_000u64,
            "model": MODEL,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "Hello", "refusal": null},
                "logprobs": null,
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 3, "completion_tokens": 1, "total_tokens": 4}
        })
    );
    let calls = fake.chat.lock().unwrap();
    let (request, token) = &calls[0];
    assert_eq!(token.as_deref(), Some(api_key().as_str()));
    assert_eq!(request.idempotency_key.as_deref(), Some("retry-7"));
    assert_eq!(request.exact_model, MODEL);
    assert_eq!(
        request.messages,
        vec![AiMessage::new(AiRole::User, vec![AiContent::text("Hi")])]
    );
}

#[tokio::test]
async fn serve_refuses_without_an_api_key_before_calling_aicc() {
    let fake = FakeAicc::default();
    for (headers, code) in [
        (headers(None), "missing_api_key"),
        (headers(Some("Bearer session.jwt.token")), "invalid_api_key"),
    ] {
        let reply = serve_at(
            &fake,
            ServerRoute::OpenAiChatCompletions,
            &headers,
            &chat_body(),
            RPCContext::default(),
            0,
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert_eq!(reply.body["error"]["code"], code);
    }
    assert!(fake.chat.lock().unwrap().is_empty());

    // A malformed request is refused before AICC is called as well.
    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiChatCompletions,
        &bearer(),
        br#"{"model":"llm.chat","messages":[]}"#,
        RPCContext::default(),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(fake.chat.lock().unwrap().is_empty());
}

#[tokio::test]
async fn serve_maps_handler_errors_to_the_protocol() {
    let fake = FakeAicc::default();
    fake.fail_next(RPCErrors::InvalidToken("the API key was revoked".into()));
    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiChatCompletions,
        &bearer(),
        &chat_body(),
        RPCContext::default(),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.body["error"]["message"], "the API key was revoked");

    fake.fail_next(
        AiccError::new(AiccErrorCode::ResourceNotPermitted, "instance hidden").to_krpc_error(),
    );
    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiChatCompletions,
        &bearer(),
        &chat_body(),
        RPCContext::default(),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.body, ServerError::model_not_found(MODEL).body());

    fake.fail_next(AiccError::new(AiccErrorCode::ContextLengthExceeded, "long").to_krpc_error());
    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiEmbeddings,
        &bearer(),
        &serde_json::to_vec(&json!({"model": MODEL, "input": "x"})).unwrap(),
        RPCContext::default(),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.body["error"]["param"], "input");
}

#[tokio::test]
async fn serve_runs_embeddings_and_lists_the_provider_view() {
    let fake = FakeAicc::default();
    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiEmbeddings,
        &bearer(),
        &serde_json::to_vec(&json!({"model": MODEL, "input": ["a"], "encoding_format": "float"}))
            .unwrap(),
        RPCContext::default(),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["data"][0]["embedding"], json!([0.5, -1.0]));
    let calls = fake.embedding.lock().unwrap();
    assert_eq!(calls[0].1.as_deref(), Some(api_key().as_str()));
    assert_eq!(calls[0].0.prefer_artifact, Some(Value::Bool(false)));
    drop(calls);

    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiModels,
        &bearer(),
        b"",
        RPCContext::default(),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, json!({"object": "list", "data": []}));
    assert_eq!(
        fake.listings.lock().unwrap()[0],
        (Some(AiccListView::Provider), Some(api_key()))
    );

    fake.fail_next(
        AiccError::new(
            AiccErrorCode::ResourceNotPermitted,
            "no AI resources in this Zone",
        )
        .to_krpc_error(),
    );
    let reply = serve_at(
        &fake,
        ServerRoute::OpenAiModels,
        &bearer(),
        b"",
        RPCContext::default(),
        0,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}
