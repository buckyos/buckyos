use super::*;
use buckyos_api::{
    format_api_token, AiContent, AiMessage, AiMethodStatus, AiRole, AiUsage, CancelResponse,
    EmbeddingTextRequest, EmbeddingTextResponse, EmbeddingValue, LlmChatInvokeRequest,
    LlmChatInvokeResponse,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Mutex;

pub(super) fn api_key() -> String {
    format_api_token("0123456789abcdef", &"ab".repeat(32))
}

pub(super) fn headers(authorization: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(value) = authorization {
        headers.insert(
            http::header::AUTHORIZATION,
            HeaderValue::from_str(value).unwrap(),
        );
    }
    headers
}

pub(super) fn bearer() -> HeaderMap {
    headers(Some(&format!("Bearer {}", api_key())))
}

fn routed(method: Method, path: &str) -> RouteMatch {
    route(&method, path).unwrap().unwrap()
}

#[test]
fn routes_known_paths_and_claims_the_whole_family_prefixes() {
    let plain = |route| RouteMatch {
        route,
        params: Vec::new(),
    };
    for (method, path, expected) in [
        (
            Method::POST,
            "/kapi/aicc/openai/v1/chat/completions",
            ServerRoute::OpenAiChatCompletions,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/chat/completions/",
            ServerRoute::OpenAiChatCompletions,
        ),
        (
            Method::GET,
            "/kapi/aicc/openai/v1/models",
            ServerRoute::OpenAiModels,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/embeddings",
            ServerRoute::OpenAiEmbeddings,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/images/generations",
            ServerRoute::OpenAiImagesGenerations,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/images/edits",
            ServerRoute::OpenAiImagesEdits,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/audio/speech",
            ServerRoute::OpenAiAudioSpeech,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/audio/transcriptions",
            ServerRoute::OpenAiAudioTranscriptions,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/videos",
            ServerRoute::OpenAiVideos,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/videos/edits",
            ServerRoute::OpenAiVideosEdits,
        ),
        (
            Method::POST,
            "/kapi/aicc/openai/v1/videos/extensions",
            ServerRoute::OpenAiVideosExtensions,
        ),
        (
            Method::POST,
            "/kapi/aicc/anthropic/v1/messages",
            ServerRoute::AnthropicMessages,
        ),
        (
            Method::GET,
            "/kapi/aicc/anthropic/v1/models",
            ServerRoute::AnthropicModels,
        ),
    ] {
        assert_eq!(routed(method, path), plain(expected), "{path}");
    }
    // Path parameters are percent-decoded (the SDKs encode `@` and `:`).
    assert_eq!(
        routed(
            Method::GET,
            "/kapi/aicc/openai/v1/models/gpt-5.1%3Areasoning-high%40openai-main"
        ),
        RouteMatch {
            route: ServerRoute::OpenAiModel,
            params: vec!["gpt-5.1:reasoning-high@openai-main".into()],
        }
    );
    assert_eq!(
        routed(Method::GET, "/kapi/aicc/openai/v1/videos/task-9/content"),
        RouteMatch {
            route: ServerRoute::OpenAiVideoContent,
            params: vec!["task-9".into()],
        }
    );
    assert_eq!(
        routed(
            Method::GET,
            "/kapi/aicc/anthropic/v1/models/claude@anthropic-main"
        )
        .route,
        ServerRoute::AnthropicModel
    );
    // `POST /videos/edits` is its own endpoint; a GET there reads a video
    // with the id `edits` (OpenAI's path shape, answered 404 by the lookup).
    assert_eq!(
        routed(Method::GET, "/kapi/aicc/openai/v1/videos/edits"),
        RouteMatch {
            route: ServerRoute::OpenAiVideo,
            params: vec!["edits".into()],
        }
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
    let wrong_method = route(&Method::DELETE, "/kapi/aicc/anthropic/v1/messages")
        .unwrap()
        .unwrap_err();
    assert_eq!(wrong_method.family, Family::Anthropic);
    assert_eq!(
        wrong_method.into_reply().json()["error"]["type"],
        "invalid_request_error"
    );

    for unknown in [
        "/kapi/aicc/openai",
        "/kapi/aicc/openai/v1",
        "/kapi/aicc/openai/v1/responses",
        "/kapi/aicc/openai/v1/models/a/b",
        "/kapi/aicc/openai/v1/realtime",
        "/kapi/aicc/openai/v2/chat/completions",
        "/kapi/aicc/anthropic",
        "/kapi/aicc/anthropic/v1/messages/count_tokens",
        "/kapi/aicc/anthropic/v1/chat/completions",
    ] {
        let error = route(&Method::POST, unknown).unwrap().unwrap_err();
        assert_eq!(error.status, StatusCode::NOT_FOUND, "{unknown}");
        assert_eq!(error.code.as_deref(), Some("unknown_url"));
    }
    let anthropic_unknown = route(&Method::POST, "/kapi/aicc/anthropic/v1/x")
        .unwrap()
        .unwrap_err()
        .into_reply();
    assert_eq!(
        anthropic_unknown.json(),
        &json!({"type": "error", "error": {"type": "not_found_error", "message": "Invalid URL (POST /kapi/aicc/anthropic/v1/x)"}})
    );
    for other in [
        "/kapi/aicc",
        "/kapi/aicc/",
        "/kapi/aicc/artifact/open",
        "/kapi/aicc/openaiv1/chat/completions",
        "/kapi/aicc/anthropicv1/messages",
    ] {
        assert!(route(&Method::POST, other).is_none(), "{other}");
    }
}

#[test]
fn every_endpoint_is_reachable_by_its_own_path() {
    for endpoint in ENDPOINTS {
        let path = endpoint
            .full_path()
            .replace("{model}", "m@p")
            .replace("{model_id}", "m@p")
            .replace("{video_id}", "v1");
        assert_eq!(
            routed(endpoint.method.clone(), &path).route,
            endpoint.route,
            "{path}"
        );
    }
}

#[test]
fn api_token_only_accepts_an_aicc_api_key() {
    let openai = Family::OpenAi;
    assert_eq!(api_token(&bearer(), openai).unwrap(), api_key());
    assert_eq!(
        api_token(&headers(Some(&format!("bearer   {}  ", api_key()))), openai).unwrap(),
        api_key()
    );
    let missing = api_token(&headers(None), openai).unwrap_err();
    assert_eq!(missing.status, StatusCode::UNAUTHORIZED);
    assert_eq!(missing.code.as_deref(), Some("missing_api_key"));
    assert_eq!(
        api_token(&headers(Some("Bearer ")), openai)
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
        let error = api_token(&headers(Some(&invalid)), openai).unwrap_err();
        assert_eq!(error.status, StatusCode::UNAUTHORIZED, "{invalid}");
        assert_eq!(error.code.as_deref(), Some("invalid_api_key"), "{invalid}");
        assert!(!error.message.contains("abab"), "never echo the key");
    }

    // The Anthropic family also takes `x-api-key` (what its SDKs send);
    // the OpenAI family does not.
    let mut x_api_key = HeaderMap::new();
    x_api_key.insert(
        ANTHROPIC_API_KEY_HEADER,
        HeaderValue::from_str(&api_key()).unwrap(),
    );
    assert_eq!(api_token(&x_api_key, Family::Anthropic).unwrap(), api_key());
    assert_eq!(api_token(&bearer(), Family::Anthropic).unwrap(), api_key());
    assert_eq!(
        api_token(&x_api_key, openai).unwrap_err().code.as_deref(),
        Some("missing_api_key")
    );
    let mut session = HeaderMap::new();
    session.insert(
        ANTHROPIC_API_KEY_HEADER,
        HeaderValue::from_static("sk-ant-api03-x"),
    );
    assert_eq!(
        api_token(&session, Family::Anthropic)
            .unwrap_err()
            .code
            .as_deref(),
        Some("invalid_api_key")
    );
    let missing = api_token(&HeaderMap::new(), Family::Anthropic)
        .unwrap_err()
        .in_family(Family::Anthropic);
    assert!(missing.message.contains("x-api-key"));
    assert_eq!(missing.body()["error"]["type"], "authentication_error");
}

#[test]
fn anthropic_error_types_follow_the_status() {
    for (status, expected) in [
        (400, "invalid_request_error"),
        (401, "authentication_error"),
        (402, "billing_error"),
        (403, "permission_error"),
        (404, "not_found_error"),
        (405, "invalid_request_error"),
        (413, "request_too_large"),
        (422, "invalid_request_error"),
        (429, "rate_limit_error"),
        (499, "invalid_request_error"),
        (500, "api_error"),
        (502, "api_error"),
        (503, "api_error"),
        (504, "timeout_error"),
    ] {
        assert_eq!(
            anthropic_error_type(StatusCode::from_u16(status).unwrap()),
            expected,
            "{status}"
        );
    }
    let error = ServerError::model_not_found("m@p").in_family(Family::Anthropic);
    assert_eq!(
        error.body(),
        json!({"type": "error", "error": {"type": "not_found_error",
            "message": "The model `m@p` does not exist or you do not have access to it."}})
    );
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
        (
            ProviderBalanceExhausted,
            503,
            "server_error",
            "provider_balance_exhausted",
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
    assert!(matches!(denied, RPCErrors::Detailed(_)));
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

/// An AICC handler that records every call (method, request as JSON, API
/// key) and answers with canned responses; shared by the protocol-server
/// test files.
#[derive(Default)]
pub(super) struct FakeAicc {
    calls: Mutex<Vec<(String, Value, Option<String>)>>,
    responses: Mutex<HashMap<String, Value>>,
    pub(super) listings: Mutex<Vec<(Option<AiccListView>, Option<String>)>>,
    view: Mutex<Option<Value>>,
    /// Results `open_output` serves, by object id or URL.
    outputs: Mutex<HashMap<String, (String, Vec<u8>)>>,
    pub(super) videos: Mutex<HashMap<String, VideoTask>>,
    fail: Mutex<Option<RPCErrors>>,
}

impl FakeAicc {
    pub(super) fn fail_next(&self, error: RPCErrors) {
        *self.fail.lock().unwrap() = Some(error);
    }

    pub(super) fn respond(&self, method: &str, response: Value) {
        self.responses
            .lock()
            .unwrap()
            .insert(method.to_string(), response);
    }

    pub(super) fn set_view(&self, view: Value) {
        *self.view.lock().unwrap() = Some(view);
    }

    pub(super) fn add_output(&self, key: &str, mime: &str, bytes: &[u8]) {
        self.outputs
            .lock()
            .unwrap()
            .insert(key.to_string(), (mime.to_string(), bytes.to_vec()));
    }

    /// The requests of `method`, in order.
    pub(super) fn requests<T: DeserializeOwned>(&self, method: &str) -> Vec<(T, Option<String>)> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(called, _, _)| called == method)
            .map(|(_, request, token)| {
                (
                    serde_json::from_value(request.clone()).unwrap(),
                    token.clone(),
                )
            })
            .collect()
    }

    pub(super) fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn answer<T: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        request: &T,
        ctx: &RPCContext,
        default: impl FnOnce() -> Option<Value>,
    ) -> Result<R, RPCErrors> {
        self.calls.lock().unwrap().push((
            method.to_string(),
            serde_json::to_value(request).unwrap(),
            ctx.token.clone(),
        ));
        if let Some(error) = self.fail.lock().unwrap().take() {
            return Err(error);
        }
        let response = self
            .responses
            .lock()
            .unwrap()
            .get(method)
            .cloned()
            .or_else(default)
            .unwrap_or_else(|| panic!("no canned response for {method}"));
        Ok(serde_json::from_value(response).unwrap())
    }
}

/// A handler method answered by [`FakeAicc::answer`]; written out because
/// `async_trait` does not rewrite methods a macro produces.
macro_rules! fake_handler {
    ($name:ident, $request:ty, $response:ty, $method:expr) => {
        fn $name<'life0, 'async_trait>(
            &'life0 self,
            request: $request,
            ctx: RPCContext,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<$response, RPCErrors>>
                    + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move { self.answer($method, &request, &ctx, || None) })
        }
    };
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
        self.answer(ai_methods::CHAT_COMPLETIONS_CREATE, &request, &ctx, || {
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
            Some(serde_json::to_value(response).unwrap())
        })
    }

    async fn handle_embedding_text(
        &self,
        request: EmbeddingTextRequest,
        ctx: RPCContext,
    ) -> Result<EmbeddingTextResponse, RPCErrors> {
        self.answer(ai_methods::EMBEDDING_TEXT, &request, &ctx, || {
            let mut response = EmbeddingTextResponse::new("task-2", AiMethodStatus::Succeeded);
            response.data = vec![EmbeddingValue {
                index: 0,
                id: None,
                embedding: vec![0.5, -1.0],
                embedding_space_id: "space".into(),
            }];
            Some(serde_json::to_value(response).unwrap())
        })
    }

    async fn handle_list_models(
        &self,
        request: ListModelsRequest,
        ctx: RPCContext,
    ) -> Result<Value, RPCErrors> {
        self.listings
            .lock()
            .unwrap()
            .push((request.view, ctx.token.clone()));
        if let Some(error) = self.fail.lock().unwrap().take() {
            return Err(error);
        }
        Ok(self
            .view
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| json!({"contract_version": 1, "revision": "r1", "models": []})))
    }

    fake_handler!(
        handle_images_generate,
        buckyos_api::TextToImageInvokeRequest,
        buckyos_api::TextToImageInvokeResponse,
        ai_methods::IMAGES_GENERATE
    );
    fake_handler!(
        handle_image_to_image,
        buckyos_api::ImageToImageRequest,
        buckyos_api::ImageToImageResponse,
        ai_methods::IMAGE_IMG2IMG
    );
    fake_handler!(
        handle_image_inpaint,
        buckyos_api::ImageInpaintRequest,
        buckyos_api::ImageInpaintResponse,
        ai_methods::IMAGE_INPAINT
    );
    fake_handler!(
        handle_audio_text_to_speech,
        buckyos_api::AudioTextToSpeechRequest,
        buckyos_api::AudioTextToSpeechResponse,
        ai_methods::AUDIO_TTS
    );
    fake_handler!(
        handle_audio_speech_recognition,
        buckyos_api::AudioSpeechRecognitionRequest,
        buckyos_api::AudioSpeechRecognitionResponse,
        ai_methods::AUDIO_ASR
    );
    fake_handler!(
        handle_video_generate,
        buckyos_api::VideoGenerateRequest,
        buckyos_api::VideoGenerateResponse,
        ai_methods::VIDEO_GENERATE
    );
    fake_handler!(
        handle_video_edit,
        buckyos_api::VideoEditRequest,
        buckyos_api::VideoEditResponse,
        ai_methods::VIDEO_EDIT
    );
    fake_handler!(
        handle_video_extend,
        buckyos_api::VideoExtendRequest,
        buckyos_api::VideoExtendResponse,
        ai_methods::VIDEO_EXTEND
    );
}

#[async_trait]
impl ProtocolBackend for FakeAicc {
    async fn open_output(
        &self,
        resource: &ResourceRef,
        ctx: RPCContext,
    ) -> Result<crate::protocol::ArtifactUrlReader, RPCErrors> {
        assert_eq!(
            ctx.token,
            Some(api_key()),
            "results are opened as the caller"
        );
        let key = match resource {
            ResourceRef::NamedObject { obj_id } => obj_id.to_string(),
            ResourceRef::Url { url, .. } => url.clone(),
            ResourceRef::Base64 { .. } => panic!("inline results are not opened"),
        };
        let (mime, bytes) = self
            .outputs
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or_else(|| {
                AiccError::new(AiccErrorCode::ResourceInvalid, "not found").to_krpc_error()
            })?;
        Ok(crate::protocol::ArtifactUrlReader {
            content_type: Some(mime),
            content_length: Some(bytes.len() as u64),
            body: Box::pin(futures_util::stream::once(
                async move { Ok(Bytes::from(bytes)) },
            )),
        })
    }

    async fn video_task(
        &self,
        task_id: &str,
        ctx: RPCContext,
    ) -> Result<Option<VideoTask>, RPCErrors> {
        assert_eq!(ctx.token, Some(api_key()));
        Ok(self.videos.lock().unwrap().get(task_id).cloned())
    }
}

pub(super) const NOW_MS: u64 = 1_700_000_000_123;

/// One HTTP request through routing and [`serve_at`]; `path` may carry a
/// query string.
pub(super) async fn send(
    fake: &FakeAicc,
    method: Method,
    path: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> ServerReply {
    let (path, query) = match path.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path, None),
    };
    let matched = match route(&method, path).expect("a protocol-server path") {
        Ok(matched) => matched,
        Err(error) => return error.into_reply(),
    };
    serve_at(
        fake,
        matched,
        query,
        headers,
        body,
        RPCContext::default(),
        NOW_MS,
    )
    .await
}

/// The body bytes of a reply that is not JSON.
pub(super) async fn body_bytes(reply: ServerReply) -> (String, Vec<u8>) {
    match reply.body {
        ReplyBody::Bytes {
            content_type,
            bytes,
        } => (content_type, bytes),
        ReplyBody::Stream(reader) => {
            let mut bytes = Vec::new();
            let mut body = reader.body;
            while let Some(chunk) = body.next().await {
                bytes.extend_from_slice(&chunk.unwrap());
            }
            (reader.content_type.unwrap_or_default(), bytes)
        }
        ReplyBody::Json(value) => panic!("expected bytes, got {value}"),
    }
}

/// A `multipart/form-data` body: `(name, Some((file name, content type)), bytes)`.
pub(super) fn multipart(parts: &[(&str, Option<(&str, &str)>, &[u8])]) -> (HeaderMap, Vec<u8>) {
    let boundary = "----aicc-test-boundary";
    let mut body = Vec::new();
    for (name, file, data) in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match file {
            Some((filename, content_type)) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            ),
        }
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    let mut headers = bearer();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}")).unwrap(),
    );
    (headers, body)
}

pub(super) fn json_headers() -> HeaderMap {
    let mut headers = bearer();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers
}

pub(super) fn json_body(value: Value) -> Vec<u8> {
    serde_json::to_vec(&value).unwrap()
}

/// A Provider view model with one operation.
pub(super) fn view_model(exact_model: &str, api_type: &str, modes: &[&str]) -> Value {
    json!({
        "exact_model": exact_model,
        "provider_instance_name": exact_model.split('@').nth(1).unwrap(),
        "provider_model_id": exact_model.split('@').next().unwrap(),
        "model_driver_id": "driver",
        "origin_model_id": "origin",
        "api_types": [api_type],
        "operations": [{"api_type": api_type, "execution_modes": modes}],
        "credit_price": {"state": "free", "provider_coefficient": 0.0, "model_coefficient": 1.0},
        "availability": "available"
    })
}

fn chat_body() -> Vec<u8> {
    json_body(json!({
        "model": MODEL,
        "messages": [{"role": "user", "content": "Hi"}]
    }))
}

const CHAT_PATH: &str = "/kapi/aicc/openai/v1/chat/completions";
const EMBEDDINGS_PATH: &str = "/kapi/aicc/openai/v1/embeddings";
const MODELS_PATH: &str = "/kapi/aicc/openai/v1/models";

#[tokio::test]
async fn serve_runs_chat_with_the_api_key_and_idempotency_key() {
    let fake = FakeAicc::default();
    let mut request_headers = bearer();
    request_headers.insert(IDEMPOTENCY_KEY_HEADER, HeaderValue::from_static("retry-7"));
    let reply = send(
        &fake,
        Method::POST,
        CHAT_PATH,
        &request_headers,
        &chat_body(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json(),
        &json!({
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
    let calls = fake.requests::<LlmChatInvokeRequest>(ai_methods::CHAT_COMPLETIONS_CREATE);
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
        let reply = send(&fake, Method::POST, CHAT_PATH, &headers, &chat_body()).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert_eq!(reply.json()["error"]["code"], code);
    }
    assert_eq!(fake.call_count(), 0);

    // A malformed request is refused before AICC is called as well.
    let reply = send(
        &fake,
        Method::POST,
        CHAT_PATH,
        &bearer(),
        br#"{"model":"llm.chat","messages":[]}"#,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    // So is a query parameter the endpoint does not take.
    let reply = send(
        &fake,
        Method::POST,
        &format!("{CHAT_PATH}?beta=true"),
        &bearer(),
        &chat_body(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"]["param"], "beta");
    assert_eq!(fake.call_count(), 0);
}

#[tokio::test]
async fn serve_maps_handler_errors_to_the_protocol() {
    let fake = FakeAicc::default();
    fake.fail_next(RPCErrors::InvalidToken("the API key was revoked".into()));
    let reply = send(&fake, Method::POST, CHAT_PATH, &bearer(), &chat_body()).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.json()["error"]["message"], "the API key was revoked");

    fake.fail_next(
        AiccError::new(AiccErrorCode::ResourceNotPermitted, "instance hidden").to_krpc_error(),
    );
    let reply = send(&fake, Method::POST, CHAT_PATH, &bearer(), &chat_body()).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json(), &ServerError::model_not_found(MODEL).body());

    fake.fail_next(AiccError::new(AiccErrorCode::ContextLengthExceeded, "long").to_krpc_error());
    let reply = send(
        &fake,
        Method::POST,
        EMBEDDINGS_PATH,
        &bearer(),
        &json_body(json!({"model": MODEL, "input": "x"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"]["param"], "input");
}

#[tokio::test]
async fn serve_runs_embeddings_and_lists_the_provider_view() {
    let fake = FakeAicc::default();
    let reply = send(
        &fake,
        Method::POST,
        EMBEDDINGS_PATH,
        &bearer(),
        &json_body(json!({"model": MODEL, "input": ["a"], "encoding_format": "float"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.json()["data"][0]["embedding"], json!([0.5, -1.0]));
    let calls = fake.requests::<EmbeddingTextRequest>(ai_methods::EMBEDDING_TEXT);
    assert_eq!(calls[0].1.as_deref(), Some(api_key().as_str()));
    assert_eq!(calls[0].0.prefer_artifact, Some(Value::Bool(false)));

    let reply = send(&fake, Method::GET, MODELS_PATH, &bearer(), b"").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), &json!({"object": "list", "data": []}));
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
    let reply = send(&fake, Method::GET, MODELS_PATH, &bearer(), b"").await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn models_list_every_model_an_endpoint_of_the_family_runs() {
    let fake = FakeAicc::default();
    fake.set_view(json!({"contract_version": 1, "revision": "r1", "models": [
        view_model("gpt-5.1@openai-main", "llm", &["immediate", "stream"]),
        view_model("gpt-image-1@openai-main", "image.txt2img", &["immediate"]),
        view_model("bg-image@openai-main", "image.txt2img", &["native_task"]),
        view_model("tts-1@openai-main", "audio.tts", &["immediate"]),
        view_model("whisper-1@openai-main", "audio.asr", &["immediate"]),
        view_model("sora-2@openai-main", "video.generate", &["native_task"]),
        view_model("rerank@openai-main", "rerank", &["immediate"]),
        view_model("claude@anthropic-main", "llm", &["immediate"]),
    ]}));
    let reply = send(&fake, Method::GET, MODELS_PATH, &bearer(), b"").await;
    let ids = reply.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "gpt-5.1@openai-main",
            "gpt-image-1@openai-main",
            "tts-1@openai-main",
            "whisper-1@openai-main",
            "sora-2@openai-main",
            "claude@anthropic-main"
        ]
    );
    let reply = send(
        &fake,
        Method::GET,
        &format!("{MODELS_PATH}/sora-2%40openai-main"),
        &bearer(),
        b"",
    )
    .await;
    assert_eq!(
        reply.json(),
        &json!({"id": "sora-2@openai-main", "object": "model", "created": 0, "owned_by": "openai-main"})
    );
    for hidden in ["bg-image%40openai-main", "rerank%40openai-main", "llm.chat"] {
        let reply = send(
            &fake,
            Method::GET,
            &format!("{MODELS_PATH}/{hidden}"),
            &bearer(),
            b"",
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{hidden}");
        assert_eq!(reply.json()["error"]["code"], "model_not_found");
    }
}
