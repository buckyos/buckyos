//! Protocol servers: standard AI APIs served by AICC itself
//! (notepads/aicc-zone-aicc-provider-todo.md §4.5, src/frame/aicc/protocol_clients.md
//! "协议服务端").
//!
//! A protocol server is a protocol client turned around: it decodes an
//! external wire into AICC's typed exact-model request, runs it through the
//! same inference entry as kRPC (admission, pinning the price, charging; no
//! routing), and encodes the result back. First batch: OpenAI Chat
//! Completions, Models and Embeddings under [`OPENAI_BASE_PATH`].
//!
//! Wiring into `AiccHttpServer::serve_request`:
//!
//! ```ignore
//! if let Some(route) = protocol_server::route(request.method(), request.uri().path()) {
//!     let reply = match route {
//!         Err(error) => error.into_reply(),
//!         Ok(route) => {
//!             let (parts, body) = request.into_parts();
//!             // read at most AICC_MAX_RPC_BODY_SIZE bytes, else
//!             // ServerError::payload_too_large(AICC_MAX_RPC_BODY_SIZE).into_reply()
//!             let mut ctx = RPCContext::default();
//!             ctx.from_ip = ...; // what kRPC fills from StreamInfo
//!             protocol_server::serve(&self.handler.0, route, &parts.headers, &body, ctx).await
//!         }
//!     };
//!     return reply_to_http(reply); // status, reply.headers, JSON body
//! }
//! ```
//!
//! [`serve`] reads the API Token from `Authorization: Bearer bkai_…` (nothing
//! else is accepted) into `ctx.token`, takes an optional `Idempotency-Key`
//! header as the request's `idempotency_key`, and calls
//! `AiccHandler::handle_chat_completions_create`, `handle_embedding_text`
//! or `handle_list_models { view: provider }`. The caller is an external
//! caller; enforcing the external-caller rules (§4.2) stays with the handler.

mod openai;

#[cfg(test)]
mod catalog_tests;

use std::time::{SystemTime, UNIX_EPOCH};

use buckyos_api::{
    ai_methods, parse_api_token, AiccError, AiccErrorCode, AiccHandler, AiccListView,
    AiccProviderView, ApiType, ListModelsRequest, AICC_API_TOKEN_PREFIX,
};
use http::header::{ALLOW, RETRY_AFTER};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use kRPC::{RPCContext, RPCErrors};
use serde_json::{json, Value};

/// Base URL path of the OpenAI family (`https://<zone>/kapi/aicc/openai/v1`).
pub(crate) const OPENAI_BASE_PATH: &str = "/kapi/aicc/openai/v1";
/// Every path under this prefix belongs to the OpenAI protocol server; an
/// unknown one is answered there (404), never handed to kRPC.
const OPENAI_FAMILY_PREFIX: &str = "/kapi/aicc/openai";
/// Header an external caller may send to make a retry safe.
const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";
/// Same bound as AICC's idempotency scope.
const MAX_IDEMPOTENCY_KEY_LEN: usize = 256;

/// An endpoint of a protocol server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ServerRoute {
    OpenAiChatCompletions,
    OpenAiModels,
    OpenAiEmbeddings,
}

/// One registered endpoint; [`ENDPOINTS`] is the server catalog the
/// document table is generated from.
pub(crate) struct Endpoint {
    pub route: ServerRoute,
    /// Protocol family, as in the client catalog.
    pub family: &'static str,
    pub base_path: &'static str,
    pub method: Method,
    /// Path below `base_path`.
    pub path: &'static str,
    /// The AICC method the endpoint calls (read by the catalog test).
    #[cfg_attr(not(test), allow(dead_code))]
    pub aicc_method: &'static str,
    /// The API type the endpoint serves (`None` for listings).
    pub api_type: Option<ApiType>,
}

impl Endpoint {
    fn full_path(&self) -> String {
        format!("{}{}", self.base_path, self.path)
    }
}

pub(crate) const ENDPOINTS: &[Endpoint] = &[
    Endpoint {
        route: ServerRoute::OpenAiChatCompletions,
        family: "openai",
        base_path: OPENAI_BASE_PATH,
        method: Method::POST,
        path: "/chat/completions",
        aicc_method: ai_methods::CHAT_COMPLETIONS_CREATE,
        api_type: Some(ApiType::Llm),
    },
    Endpoint {
        route: ServerRoute::OpenAiModels,
        family: "openai",
        base_path: OPENAI_BASE_PATH,
        method: Method::GET,
        path: "/models",
        aicc_method: ai_methods::MODELS_LIST,
        api_type: None,
    },
    Endpoint {
        route: ServerRoute::OpenAiEmbeddings,
        family: "openai",
        base_path: OPENAI_BASE_PATH,
        method: Method::POST,
        path: "/embeddings",
        aicc_method: ai_methods::EMBEDDING_TEXT,
        api_type: Some(ApiType::EmbeddingText),
    },
];

/// The API types the OpenAI server can run; `/models` lists only exact
/// models with one of them.
fn served_api_types(family: &str) -> Vec<ApiType> {
    ENDPOINTS
        .iter()
        .filter(|endpoint| endpoint.family == family)
        .filter_map(|endpoint| endpoint.api_type)
        .collect()
}

/// `None` when `path` is not a protocol-server path (kRPC and the other
/// HTTP entries keep it). A protocol-server path that is unknown is a 404,
/// a known one with another method a 405 (with `Allow`).
pub(crate) fn route(method: &Method, path: &str) -> Option<Result<ServerRoute, ServerError>> {
    if path != OPENAI_FAMILY_PREFIX && !path.starts_with(&format!("{OPENAI_FAMILY_PREFIX}/")) {
        return None;
    }
    let normalized = path.trim_end_matches('/');
    let matching = ENDPOINTS
        .iter()
        .filter(|endpoint| endpoint.full_path() == normalized)
        .collect::<Vec<_>>();
    if matching.is_empty() {
        return Some(Err(ServerError::unknown_url(method, path)));
    }
    if let Some(endpoint) = matching.iter().find(|endpoint| endpoint.method == *method) {
        return Some(Ok(endpoint.route));
    }
    let allow = matching
        .iter()
        .map(|endpoint| endpoint.method.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Some(Err(ServerError::method_not_allowed(method, path, allow)))
}

/// What a protocol-server endpoint answers: an HTTP status, extra headers
/// (`allow`, `retry-after`) and a JSON body.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ServerReply {
    pub status: StatusCode,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    pub body: Value,
}

impl ServerReply {
    pub(crate) fn ok(body: Value) -> Self {
        Self {
            status: StatusCode::OK,
            headers: Vec::new(),
            body,
        }
    }

    pub(crate) fn body_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self.body).unwrap_or_else(|_| b"{}".to_vec())
    }
}

/// An error in the protocol's own error format. For the OpenAI family:
/// `{"error": {"message", "type", "param", "code"}}`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ServerError {
    pub status: StatusCode,
    pub error_type: &'static str,
    pub message: String,
    pub param: Option<String>,
    pub code: Option<String>,
    /// Seconds for `Retry-After`.
    pub retry_after_s: Option<u64>,
    /// `Allow` of a 405.
    pub allow: Option<String>,
}

const INVALID_REQUEST_ERROR: &str = "invalid_request_error";
const AUTHENTICATION_ERROR: &str = "authentication_error";
const PERMISSION_ERROR: &str = "permission_error";
const RATE_LIMIT_ERROR: &str = "rate_limit_error";
const INSUFFICIENT_QUOTA: &str = "insufficient_quota";
const SERVER_ERROR: &str = "server_error";

impl ServerError {
    fn new(
        status: StatusCode,
        error_type: &'static str,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            error_type,
            message: message.into(),
            param: None,
            code: Some(code.into()),
            retry_after_s: None,
            allow: None,
        }
    }

    fn with_param(mut self, param: impl Into<String>) -> Self {
        self.param = Some(param.into());
        self
    }

    pub(crate) fn body(&self) -> Value {
        json!({
            "error": {
                "message": self.message,
                "type": self.error_type,
                "param": self.param,
                "code": self.code,
            }
        })
    }

    pub(crate) fn into_reply(self) -> ServerReply {
        let mut headers = Vec::new();
        if let Some(seconds) = self.retry_after_s {
            if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
                headers.push((RETRY_AFTER, value));
            }
        }
        if let Some(allow) = &self.allow {
            if let Ok(value) = HeaderValue::from_str(allow) {
                headers.push((ALLOW, value));
            }
        }
        ServerReply {
            status: self.status,
            headers,
            body: self.body(),
        }
    }

    // Request shape: 400, `param` names the offending field.

    pub(crate) fn invalid_body(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "invalid_json",
            message,
        )
    }

    pub(crate) fn unknown_parameter(param: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "unknown_parameter",
            format!("Unrecognized request argument supplied: {param}"),
        )
        .with_param(param)
    }

    pub(crate) fn unsupported_parameter(param: &str, reason: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "unsupported_parameter",
            format!("Unsupported parameter: '{param}' is not supported by AICC: {reason}"),
        )
        .with_param(param)
    }

    pub(crate) fn unsupported_value(param: &str, message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "unsupported_value",
            format!("Unsupported value for '{param}': {}", message.into()),
        )
        .with_param(param)
    }

    pub(crate) fn invalid_value(param: &str, message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "invalid_value",
            format!("Invalid value for '{param}': {}", message.into()),
        )
        .with_param(param)
    }

    pub(crate) fn invalid_type(param: &str, expected: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "invalid_type",
            format!("Invalid type for '{param}': expected {expected}."),
        )
        .with_param(param)
    }

    pub(crate) fn missing_parameter(param: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "missing_required_parameter",
            format!("Missing required parameter: '{param}'."),
        )
        .with_param(param)
    }

    pub(crate) fn stream_not_supported() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "stream_not_supported",
            "AICC does not stream: send the request with 'stream' false or absent.",
        )
        .with_param("stream")
    }

    /// The one answer for a model that is unknown, not an exact model name
    /// (a usecase included), or not permitted: existence is never revealed.
    pub(crate) fn model_not_found(model: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            INVALID_REQUEST_ERROR,
            "model_not_found",
            format!("The model `{model}` does not exist or you do not have access to it."),
        )
        .with_param("model")
    }

    // Authentication: 401.

    pub(crate) fn missing_api_key() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            AUTHENTICATION_ERROR,
            "missing_api_key",
            format!(
                "You didn't provide an API key. Send your AICC API key in an Authorization \
                 header using Bearer auth (Authorization: Bearer {AICC_API_TOKEN_PREFIX}...)."
            ),
        )
    }

    pub(crate) fn invalid_api_key(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            AUTHENTICATION_ERROR,
            "invalid_api_key",
            message,
        )
    }

    // Transport level.

    pub(crate) fn unknown_url(method: &Method, path: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            INVALID_REQUEST_ERROR,
            "unknown_url",
            format!("Invalid URL ({method} {path})"),
        )
    }

    pub(crate) fn method_not_allowed(method: &Method, path: &str, allow: String) -> Self {
        let mut error = Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            INVALID_REQUEST_ERROR,
            "method_not_allowed",
            format!("Method {method} is not allowed for {path}; use {allow}."),
        );
        error.allow = Some(allow);
        error
    }

    pub(crate) fn payload_too_large(limit: usize) -> Self {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            INVALID_REQUEST_ERROR,
            "request_too_large",
            format!("The request body exceeds the limit of {limit} bytes."),
        )
    }

    /// AICC answered in a way the protocol cannot express.
    pub(crate) fn bad_gateway(code: &str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, SERVER_ERROR, code, message)
    }
}

/// How an AICC error code is answered (`src/frame/aicc/protocol_clients.md`, the
/// error table is generated from [`ALL_ERROR_CODES`] and this function).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ErrorClass {
    pub status: StatusCode,
    pub error_type: &'static str,
    /// `code` of the error body.
    pub code: &'static str,
    /// Answered as [`ServerError::model_not_found`] when the request named a model.
    pub as_model_not_found: bool,
    /// Extra rules for the document.
    pub note: &'static str,
}

const fn class(
    status: StatusCode,
    error_type: &'static str,
    code: &'static str,
    note: &'static str,
) -> ErrorClass {
    ErrorClass {
        status,
        error_type,
        code,
        as_model_not_found: false,
        note,
    }
}

/// Every [`AiccErrorCode`] variant (the macro fails to compile when one is
/// missing, so the document table stays complete).
macro_rules! all_error_codes {
    ($($variant:ident),+ $(,)?) => {
        #[cfg_attr(not(test), allow(dead_code))]
        pub(crate) const ALL_ERROR_CODES: &[AiccErrorCode] = &[$(AiccErrorCode::$variant),+];
        #[allow(dead_code)]
        fn every_error_code_is_listed(code: AiccErrorCode) {
            match code {
                $(AiccErrorCode::$variant => {})+
            }
        }
    };
}

all_error_codes!(
    InvalidRequest,
    InvalidMethod,
    SchemaValidationFailed,
    InvalidModelName,
    ResourceInvalid,
    NoProviderAvailable,
    NoCandidateModel,
    ProviderStartFailed,
    ProviderError,
    UnsupportedOperation,
    UnsupportedExecutionMode,
    Timeout,
    BudgetExceeded,
    PolicyDenied,
    IdempotencyConflict,
    SettingsRevisionConflict,
    Cancelled,
    InternalError,
    QuotaExhausted,
    CreditInsufficient,
    QuotaUnavailable,
    ResourceNotPermitted,
    AttributionUnavailable,
    ContextLengthExceeded,
);

/// 499: the gRPC `CANCELLED` mapping (Google APIs); clients do not retry it.
fn status_cancelled() -> StatusCode {
    StatusCode::from_u16(499).expect("499 is a valid status code")
}

pub(crate) fn error_class(code: AiccErrorCode) -> ErrorClass {
    use AiccErrorCode::*;
    match code {
        InvalidRequest => class(StatusCode::BAD_REQUEST, INVALID_REQUEST_ERROR, "invalid_request", ""),
        InvalidMethod => class(StatusCode::BAD_REQUEST, INVALID_REQUEST_ERROR, "invalid_method", ""),
        SchemaValidationFailed => class(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "schema_validation_failed",
            "",
        ),
        InvalidModelName => ErrorClass {
            as_model_not_found: true,
            ..class(
                StatusCode::NOT_FOUND,
                INVALID_REQUEST_ERROR,
                "model_not_found",
                "与不存在的模型同一说法",
            )
        },
        ResourceInvalid => class(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "resource_invalid",
            "输入资源（图片、文件）读不到或不合法",
        ),
        NoProviderAvailable => class(
            StatusCode::SERVICE_UNAVAILABLE,
            SERVER_ERROR,
            "no_provider_available",
            "精确模型的 Provider 停用、被标记故障或暂时不可用",
        ),
        NoCandidateModel => class(
            StatusCode::SERVICE_UNAVAILABLE,
            SERVER_ERROR,
            "no_candidate_model",
            "精确模型此刻不能执行这个请求",
        ),
        ProviderStartFailed => class(
            StatusCode::BAD_GATEWAY,
            SERVER_ERROR,
            "provider_start_failed",
            "",
        ),
        ProviderError => class(StatusCode::BAD_GATEWAY, SERVER_ERROR, "provider_error", ""),
        UnsupportedOperation => class(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "unsupported_operation",
            "",
        ),
        UnsupportedExecutionMode => class(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "unsupported_execution_mode",
            "",
        ),
        Timeout => class(StatusCode::GATEWAY_TIMEOUT, SERVER_ERROR, "timeout", ""),
        BudgetExceeded => class(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "budget_exceeded",
            "",
        ),
        PolicyDenied => class(
            StatusCode::FORBIDDEN,
            PERMISSION_ERROR,
            "policy_denied",
            "例如 token 所属的用户组已删除、父账号已停用",
        ),
        IdempotencyConflict => class(
            StatusCode::UNPROCESSABLE_ENTITY,
            INVALID_REQUEST_ERROR,
            "idempotency_conflict",
            "同一 `Idempotency-Key` 用于不同的请求",
        ),
        SettingsRevisionConflict => class(
            StatusCode::CONFLICT,
            INVALID_REQUEST_ERROR,
            "settings_revision_conflict",
            "只出现在管理方法",
        ),
        Cancelled => class(
            status_cancelled(),
            INVALID_REQUEST_ERROR,
            "cancelled",
            "任务被 `cancel` 取消；499 是 gRPC CANCELLED 的 HTTP 映射",
        ),
        InternalError => class(StatusCode::INTERNAL_SERVER_ERROR, SERVER_ERROR, "internal_error", ""),
        QuotaExhausted => class(
            StatusCode::TOO_MANY_REQUESTS,
            RATE_LIMIT_ERROR,
            "quota_exhausted",
            "`Retry-After` 取 `details.reset_at_ms`",
        ),
        CreditInsufficient => class(
            StatusCode::PAYMENT_REQUIRED,
            INSUFFICIENT_QUOTA,
            "credit_insufficient",
            "402 不在 OpenAI SDK 的重试范围内",
        ),
        QuotaUnavailable => class(
            StatusCode::SERVICE_UNAVAILABLE,
            SERVER_ERROR,
            "quota_unavailable",
            "",
        ),
        ResourceNotPermitted => ErrorClass {
            as_model_not_found: true,
            ..class(
                StatusCode::NOT_FOUND,
                INVALID_REQUEST_ERROR,
                "model_not_found",
                "与不存在的模型同一说法（含 `unpriced`）；`details.reason = provider_access_disabled` 和 `/models` 返回 403 `permission_error`",
            )
        },
        AttributionUnavailable => class(
            StatusCode::FORBIDDEN,
            PERMISSION_ERROR,
            "attribution_unavailable",
            "",
        ),
        ContextLengthExceeded => class(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "context_length_exceeded",
            "`param` 为 `messages`（Embeddings 为 `input`）",
        ),
    }
}

/// What an error answer needs to know about the request.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RequestFacts<'a> {
    /// The model the request named; it turns "not permitted" into the
    /// uniform "does not exist" answer. `None` for listings.
    pub model: Option<&'a str>,
    /// The request field that carries the input (`messages`, `input`).
    pub input_param: Option<&'static str>,
}

/// Answer for an AICC error.
pub(crate) fn aicc_error(error: &AiccError, request: RequestFacts<'_>, now_ms: u64) -> ServerError {
    let model = request.model;
    let class = error_class(error.code);
    if error.code == AiccErrorCode::ResourceNotPermitted {
        let reason = error
            .details
            .as_ref()
            .and_then(|details| details.get("reason"))
            .and_then(Value::as_str);
        let disabled = reason == Some(buckyos_api::PROVIDER_ACCESS_DISABLED_REASON);
        if disabled || model.is_none() {
            return ServerError::new(
                StatusCode::FORBIDDEN,
                PERMISSION_ERROR,
                if disabled {
                    buckyos_api::PROVIDER_ACCESS_DISABLED_REASON
                } else {
                    error.code.as_str()
                },
                error.message.clone(),
            );
        }
    }
    if class.as_model_not_found {
        if let Some(model) = model {
            return ServerError::model_not_found(model);
        }
    }
    let mut server = ServerError::new(
        class.status,
        class.error_type,
        class.code,
        error.message.clone(),
    );
    if error.code == AiccErrorCode::ContextLengthExceeded {
        server.param = request.input_param.map(str::to_string);
    }
    server.retry_after_s = retry_after_s(error, now_ms);
    server
}

/// `Retry-After` seconds: the Provider's `retry_after_ms`, or when a
/// quota window recovers.
fn retry_after_s(error: &AiccError, now_ms: u64) -> Option<u64> {
    let details = error.details.as_ref()?;
    let wait_ms = if let Some(ms) = details.get("retry_after_ms").and_then(Value::as_u64) {
        ms
    } else if error.code == AiccErrorCode::QuotaExhausted {
        let reset = details.get("reset_at_ms").and_then(Value::as_i64)?;
        u64::try_from(reset).ok()?.checked_sub(now_ms)?
    } else {
        return None;
    };
    Some(wait_ms.div_ceil(1000).max(1))
}

/// Answer for an error of the AICC handler.
pub(crate) fn rpc_error(error: &RPCErrors, request: RequestFacts<'_>, now_ms: u64) -> ServerError {
    if let Some(aicc) = AiccError::from_krpc_error(error) {
        return aicc_error(&aicc, request, now_ms);
    }
    match error {
        RPCErrors::InvalidToken(message)
        | RPCErrors::TokenExpired(message)
        | RPCErrors::UserNotFound(message) => ServerError::invalid_api_key(message.clone()),
        RPCErrors::InvalidPassword => ServerError::invalid_api_key("the API key is invalid"),
        RPCErrors::NoPermission(message) => ServerError::new(
            StatusCode::FORBIDDEN,
            PERMISSION_ERROR,
            "policy_denied",
            message.clone(),
        ),
        RPCErrors::ParseRequestError(message) => ServerError::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "invalid_request",
            message.clone(),
        ),
        RPCErrors::ServiceNotValid(message) => ServerError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            SERVER_ERROR,
            "service_unavailable",
            message.clone(),
        ),
        RPCErrors::HttpTransportError(_)
        | RPCErrors::ParserResponseError(_)
        | RPCErrors::S2sPermanentError(_)
        | RPCErrors::S2sTransientError(_) => {
            ServerError::bad_gateway("provider_error", error.to_string())
        }
        RPCErrors::Detailed(detail) => ServerError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            SERVER_ERROR,
            detail.code.clone(),
            detail.message.clone(),
        ),
        RPCErrors::ReasonError(_) | RPCErrors::UnknownMethod(_) | RPCErrors::KeyNotExist(_) => {
            ServerError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                SERVER_ERROR,
                "internal_error",
                error.to_string(),
            )
        }
    }
}

/// The API Token of the request: `Authorization: Bearer bkai_…` only.
/// Session tokens and cookies are not accepted (§4.5); whether the token is
/// valid, revoked or expired is the handler's check.
pub(crate) fn api_token(headers: &HeaderMap) -> Result<String, ServerError> {
    let Some(value) = headers.get(http::header::AUTHORIZATION) else {
        return Err(ServerError::missing_api_key());
    };
    let value = value
        .to_str()
        .map_err(|_| ServerError::invalid_api_key("the Authorization header is not valid text"))?
        .trim();
    let (scheme, token) = value.split_once(' ').unwrap_or((value, ""));
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Err(ServerError::invalid_api_key(
            "use Bearer auth: Authorization: Bearer <API key>",
        ));
    }
    let token = token.trim();
    if token.is_empty() {
        return Err(ServerError::missing_api_key());
    }
    if parse_api_token(token).is_none() {
        return Err(ServerError::invalid_api_key(format!(
            "only an AICC API key ({AICC_API_TOKEN_PREFIX}...) is accepted here"
        )));
    }
    Ok(token.to_string())
}

/// The optional `Idempotency-Key` header, used as the call's
/// `idempotency_key`: a retry with the same key and body gets the first
/// result instead of being charged again.
pub(crate) fn idempotency_key(headers: &HeaderMap) -> Result<Option<String>, ServerError> {
    let mut values = headers.get_all(IDEMPOTENCY_KEY_HEADER).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    let invalid = || {
        ServerError::new(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST_ERROR,
            "invalid_value",
            format!(
                "Idempotency-Key must be one header of 1 to {MAX_IDEMPOTENCY_KEY_LEN} visible ASCII characters."
            ),
        )
    };
    if values.next().is_some() {
        return Err(invalid());
    }
    let key = value.to_str().map_err(|_| invalid())?.trim();
    if key.is_empty()
        || key.len() > MAX_IDEMPOTENCY_KEY_LEN
        || !key.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(invalid());
    }
    Ok(Some(key.to_string()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

/// Serve one protocol-server request. `body` is the whole request body
/// (already bounded by the caller); `ctx` is the context kRPC would build
/// (its token is replaced by the request's API Token).
pub(crate) async fn serve<H: AiccHandler + ?Sized>(
    handler: &H,
    route: ServerRoute,
    headers: &HeaderMap,
    body: &[u8],
    ctx: RPCContext,
) -> ServerReply {
    serve_at(handler, route, headers, body, ctx, now_ms()).await
}

async fn serve_at<H: AiccHandler + ?Sized>(
    handler: &H,
    route: ServerRoute,
    headers: &HeaderMap,
    body: &[u8],
    mut ctx: RPCContext,
    now_ms: u64,
) -> ServerReply {
    let result = async {
        ctx.token = Some(api_token(headers)?);
        match route {
            ServerRoute::OpenAiChatCompletions => {
                let mut request = openai::decode_chat_completions(body)?;
                request.idempotency_key = idempotency_key(headers)?;
                let model = request.exact_model.clone();
                let facts = RequestFacts {
                    model: Some(&model),
                    input_param: Some("messages"),
                };
                let response = handler
                    .handle_chat_completions_create(request, ctx)
                    .await
                    .map_err(|error| rpc_error(&error, facts, now_ms))?;
                openai::encode_chat_completions(&model, &response, now_ms)
            }
            ServerRoute::OpenAiEmbeddings => {
                let (mut request, format) = openai::decode_embeddings(body)?;
                request.idempotency_key = idempotency_key(headers)?;
                let model = request.exact_model.clone();
                let facts = RequestFacts {
                    model: Some(&model),
                    input_param: Some("input"),
                };
                let response = handler
                    .handle_embedding_text(request, ctx)
                    .await
                    .map_err(|error| rpc_error(&error, facts, now_ms))?;
                openai::encode_embeddings(&model, &response, format, now_ms)
            }
            ServerRoute::OpenAiModels => {
                let value = handler
                    .handle_list_models(
                        ListModelsRequest {
                            view: Some(AiccListView::Provider),
                        },
                        ctx,
                    )
                    .await
                    .map_err(|error| rpc_error(&error, RequestFacts::default(), now_ms))?;
                let view: AiccProviderView = serde_json::from_value(value).map_err(|error| {
                    ServerError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        SERVER_ERROR,
                        "internal_error",
                        format!("the Provider view could not be read: {error}"),
                    )
                })?;
                Ok(openai::encode_models(&view))
            }
        }
    }
    .await;
    match result {
        Ok(body) => ServerReply::ok(body),
        Err(error) => error.into_reply(),
    }
}

#[cfg(test)]
mod tests;
