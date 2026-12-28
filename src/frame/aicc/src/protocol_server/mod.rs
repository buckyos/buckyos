//! Protocol servers: standard AI APIs served by AICC itself
//! (notepads/aicc-zone-aicc-provider-todo.md §4.5, src/frame/aicc/protocol_clients.md
//! "协议服务端").
//!
//! A protocol server is a protocol client turned around: it decodes an
//! external wire into AICC's typed exact-model request, runs it through the
//! same inference entry as kRPC (admission, pinning the price, charging; no
//! routing), and encodes the result back. Two families:
//!
//! - OpenAI under [`OPENAI_BASE_PATH`]: Chat Completions, Models, Embeddings,
//!   Images (generations, edits), Audio (speech, transcriptions) and Videos.
//! - Anthropic under [`ANTHROPIC_BASE_PATH`]: Messages (JSON only) and Models.
//!
//! AICC has no streaming for these callers: `stream: true` is a 400. A video
//! is an AICC task: its id is the task id, and `GET /videos/{id}` reads the
//! caller's own task ([`ProtocolBackend::video_task`]).
//!
//! Wiring into `AiccHttpServer::serve_request`:
//!
//! ```ignore
//! if let Some(route) = protocol_server::route(request.method(), request.uri().path()) {
//!     let reply = match route {
//!         Err(error) => error.into_reply(),
//!         Ok(matched) => {
//!             // read at most AICC_MAX_RPC_BODY_SIZE bytes, else
//!             // ServerError::payload_too_large(..).in_family(matched.family()).into_reply()
//!             protocol_server::serve(&service, matched, query, &headers, &body, ctx).await
//!         }
//!     };
//!     return reply_to_http(reply); // status, headers, JSON / bytes / stream body
//! }
//! ```
//!
//! [`serve`] reads the API Token (`Authorization: Bearer bkai_…`; the
//! Anthropic family also `x-api-key`) into `ctx.token`, takes an optional
//! `Idempotency-Key` header as the request's `idempotency_key`, and calls the
//! AICC handler. The caller is an external caller; enforcing the
//! external-caller rules (§4.2) stays with the handler.

mod anthropic;
mod form;
mod openai;
mod openai_media;
mod openai_video;

#[cfg(test)]
mod catalog_tests;

use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use buckyos_api::{
    ai_methods, parse_api_token, AiccError, AiccErrorCode, AiccHandler, AiccListView,
    AiccProviderView, AiccProviderViewOperation, ApiType, GeneratedVideo, ListModelsRequest,
    ProtocolExecutionMode, ResourceRef, AICC_API_TOKEN_PREFIX,
};
use bytes::Bytes;
use futures_util::StreamExt;
use http::header::{ALLOW, CONTENT_TYPE, RETRY_AFTER};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use kRPC::{RPCContext, RPCErrors};
use serde_json::{json, Map, Value};

pub(crate) use form::RequestBody;

/// Base URL path of the OpenAI family (`https://<zone>/kapi/aicc/openai/v1`).
pub(crate) const OPENAI_BASE_PATH: &str = "/kapi/aicc/openai/v1";
/// Every path under this prefix belongs to the OpenAI protocol server; an
/// unknown one is answered there (404), never handed to kRPC.
const OPENAI_FAMILY_PREFIX: &str = "/kapi/aicc/openai";
/// Base URL of the Anthropic family as the Anthropic SDKs take it
/// (`https://<zone>/kapi/aicc/anthropic`; the SDK adds `/v1/...`).
pub(crate) const ANTHROPIC_BASE_PATH: &str = "/kapi/aicc/anthropic";
/// Header an external caller may send to make a retry safe.
const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";
/// The Anthropic SDKs send the key here.
const ANTHROPIC_API_KEY_HEADER: &str = "x-api-key";
/// Same bound as AICC's idempotency scope.
const MAX_IDEMPOTENCY_KEY_LEN: usize = 256;
/// Largest result (an image, a speech clip) read back into a reply body.
const MAX_OUTPUT_BYTES: usize = 32 * 1024 * 1024;

/// A protocol family; it decides the base path, the error body and how the
/// API key is sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    #[default]
    OpenAi,
    Anthropic,
}

impl Family {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
        }
    }

    pub(crate) fn base_path(self) -> &'static str {
        match self {
            Self::OpenAi => OPENAI_BASE_PATH,
            Self::Anthropic => ANTHROPIC_BASE_PATH,
        }
    }

    /// Paths under this prefix are the family's (404 when unknown).
    fn prefix(self) -> &'static str {
        match self {
            Self::OpenAi => OPENAI_FAMILY_PREFIX,
            Self::Anthropic => ANTHROPIC_BASE_PATH,
        }
    }

    fn of_path(path: &str) -> Option<Self> {
        [Self::OpenAi, Self::Anthropic].into_iter().find(|family| {
            path == family.prefix() || path.starts_with(&format!("{}/", family.prefix()))
        })
    }
}

/// An endpoint of a protocol server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ServerRoute {
    OpenAiChatCompletions,
    OpenAiModels,
    OpenAiModel,
    OpenAiEmbeddings,
    OpenAiImagesGenerations,
    OpenAiImagesEdits,
    OpenAiAudioSpeech,
    OpenAiAudioTranscriptions,
    OpenAiVideos,
    OpenAiVideosEdits,
    OpenAiVideosExtensions,
    OpenAiVideo,
    OpenAiVideoContent,
    AnthropicMessages,
    AnthropicModels,
    AnthropicModel,
}

/// One registered endpoint; [`ENDPOINTS`] is the server catalog the
/// document table is generated from.
pub(crate) struct Endpoint {
    pub route: ServerRoute,
    pub family: Family,
    pub method: Method,
    /// Path below the family's base path; `{name}` is one path segment.
    pub path: &'static str,
    /// The AICC methods the endpoint calls (read by the catalog test); empty
    /// for an endpoint that reads the caller's own task.
    #[cfg_attr(not(test), allow(dead_code))]
    pub aicc_methods: &'static [&'static str],
    /// The API types the endpoint serves (empty for listings).
    pub api_types: &'static [ApiType],
    /// The execution modes of those API types it can answer.
    pub execution_modes: &'static [ProtocolExecutionMode],
    /// Query parameters it takes; any other is a 400.
    pub query: &'static [&'static str],
}

impl Endpoint {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn full_path(&self) -> String {
        format!("{}{}", self.family.base_path(), self.path)
    }

    /// The path parameters when `path` is this endpoint's.
    fn matches(&self, path: &str) -> Option<Vec<String>> {
        let rest = path.strip_prefix(self.family.base_path())?;
        let pattern = self.path.split('/').collect::<Vec<_>>();
        let segments = rest.split('/').collect::<Vec<_>>();
        if pattern.len() != segments.len() {
            return None;
        }
        let mut params = Vec::new();
        for (expected, segment) in pattern.iter().zip(&segments) {
            if expected.starts_with('{') {
                if segment.is_empty() {
                    return None;
                }
                params.push(form::percent_decode(segment, false)?);
            } else if expected != segment {
                return None;
            }
        }
        Some(params)
    }
}

const IMMEDIATE: &[ProtocolExecutionMode] = &[ProtocolExecutionMode::Immediate];
/// Video jobs: the call returns while the Provider works (`native_task`),
/// or with the finished video.
const VIDEO_MODES: &[ProtocolExecutionMode] = &[
    ProtocolExecutionMode::NativeTask,
    ProtocolExecutionMode::Immediate,
];
const VIDEO_API_TYPES: &[ApiType] = &[
    ApiType::VideoGenerate,
    ApiType::VideoEdit,
    ApiType::VideoExtend,
];
/// The Anthropic SDKs' beta namespace (and Claude Code) add `?beta=true`.
const ANTHROPIC_QUERY: &[&str] = &["beta"];

const fn endpoint(
    route: ServerRoute,
    family: Family,
    method: Method,
    path: &'static str,
    aicc_methods: &'static [&'static str],
    api_types: &'static [ApiType],
    execution_modes: &'static [ProtocolExecutionMode],
    query: &'static [&'static str],
) -> Endpoint {
    Endpoint {
        route,
        family,
        method,
        path,
        aicc_methods,
        api_types,
        execution_modes,
        query,
    }
}

pub(crate) const ENDPOINTS: &[Endpoint] = &[
    endpoint(
        ServerRoute::OpenAiChatCompletions,
        Family::OpenAi,
        Method::POST,
        "/chat/completions",
        &[ai_methods::CHAT_COMPLETIONS_CREATE],
        &[ApiType::Llm],
        IMMEDIATE,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiModels,
        Family::OpenAi,
        Method::GET,
        "/models",
        &[ai_methods::MODELS_LIST],
        &[],
        &[],
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiModel,
        Family::OpenAi,
        Method::GET,
        "/models/{model}",
        &[ai_methods::MODELS_LIST],
        &[],
        &[],
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiEmbeddings,
        Family::OpenAi,
        Method::POST,
        "/embeddings",
        &[ai_methods::EMBEDDING_TEXT],
        &[ApiType::EmbeddingText],
        IMMEDIATE,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiImagesGenerations,
        Family::OpenAi,
        Method::POST,
        "/images/generations",
        &[ai_methods::IMAGES_GENERATE],
        &[ApiType::ImageTextToImage],
        IMMEDIATE,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiImagesEdits,
        Family::OpenAi,
        Method::POST,
        "/images/edits",
        &[ai_methods::IMAGE_IMG2IMG, ai_methods::IMAGE_INPAINT],
        &[ApiType::ImageImageToImage, ApiType::ImageInpaint],
        IMMEDIATE,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiAudioSpeech,
        Family::OpenAi,
        Method::POST,
        "/audio/speech",
        &[ai_methods::AUDIO_TTS],
        &[ApiType::AudioTextToSpeech],
        IMMEDIATE,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiAudioTranscriptions,
        Family::OpenAi,
        Method::POST,
        "/audio/transcriptions",
        &[ai_methods::AUDIO_ASR],
        &[ApiType::AudioSpeechRecognition],
        IMMEDIATE,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiVideos,
        Family::OpenAi,
        Method::POST,
        "/videos",
        &[ai_methods::VIDEO_GENERATE],
        &[ApiType::VideoGenerate],
        VIDEO_MODES,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiVideosEdits,
        Family::OpenAi,
        Method::POST,
        "/videos/edits",
        &[ai_methods::VIDEO_EDIT],
        &[ApiType::VideoEdit],
        VIDEO_MODES,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiVideosExtensions,
        Family::OpenAi,
        Method::POST,
        "/videos/extensions",
        &[ai_methods::VIDEO_EXTEND],
        &[ApiType::VideoExtend],
        VIDEO_MODES,
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiVideo,
        Family::OpenAi,
        Method::GET,
        "/videos/{video_id}",
        &[],
        VIDEO_API_TYPES,
        &[],
        &[],
    ),
    endpoint(
        ServerRoute::OpenAiVideoContent,
        Family::OpenAi,
        Method::GET,
        "/videos/{video_id}/content",
        &[],
        VIDEO_API_TYPES,
        &[],
        &["variant"],
    ),
    endpoint(
        ServerRoute::AnthropicMessages,
        Family::Anthropic,
        Method::POST,
        "/v1/messages",
        &[ai_methods::CHAT_COMPLETIONS_CREATE],
        &[ApiType::Llm],
        IMMEDIATE,
        ANTHROPIC_QUERY,
    ),
    endpoint(
        ServerRoute::AnthropicModels,
        Family::Anthropic,
        Method::GET,
        "/v1/models",
        &[ai_methods::MODELS_LIST],
        &[],
        &[],
        &["beta", "limit", "after_id", "before_id"],
    ),
    endpoint(
        ServerRoute::AnthropicModel,
        Family::Anthropic,
        Method::GET,
        "/v1/models/{model_id}",
        &[ai_methods::MODELS_LIST],
        &[],
        &[],
        ANTHROPIC_QUERY,
    ),
];

/// Whether `family` has an endpoint that runs `operation`: one of its API
/// types in one of its execution modes. `/models` lists only exact models
/// with such an operation.
pub(crate) fn serves(family: Family, operation: &AiccProviderViewOperation) -> bool {
    ENDPOINTS.iter().any(|endpoint| {
        endpoint.family == family
            && endpoint.api_types.contains(&operation.api_type)
            && endpoint
                .execution_modes
                .iter()
                .any(|mode| operation.execution_modes.contains(mode))
    })
}

/// A request path matched to an endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RouteMatch {
    pub route: ServerRoute,
    /// Percent-decoded values of the path's `{…}` segments, in order.
    pub params: Vec<String>,
}

impl RouteMatch {
    fn endpoint(&self) -> &'static Endpoint {
        ENDPOINTS
            .iter()
            .find(|endpoint| endpoint.route == self.route)
            .expect("every route is registered")
    }

    pub(crate) fn family(&self) -> Family {
        self.endpoint().family
    }
}

/// `None` when `path` is not a protocol-server path (kRPC and the other
/// HTTP entries keep it). A protocol-server path that is unknown is a 404,
/// a known one with another method a 405 (with `Allow`).
pub(crate) fn route(method: &Method, path: &str) -> Option<Result<RouteMatch, ServerError>> {
    let family = Family::of_path(path)?;
    let normalized = path.trim_end_matches('/');
    let matching = ENDPOINTS
        .iter()
        .filter(|endpoint| endpoint.family == family)
        .filter_map(|endpoint| {
            endpoint
                .matches(normalized)
                .map(|params| (endpoint, params))
        })
        .collect::<Vec<_>>();
    if matching.is_empty() {
        return Some(Err(ServerError::unknown_url(method, path).in_family(family)));
    }
    if let Some((endpoint, params)) = matching
        .iter()
        .find(|(endpoint, _)| endpoint.method == *method)
    {
        return Some(Ok(RouteMatch {
            route: endpoint.route,
            params: params.clone(),
        }));
    }
    let allow = matching
        .iter()
        .map(|(endpoint, _)| endpoint.method.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Some(Err(
        ServerError::method_not_allowed(method, path, allow).in_family(family)
    ))
}

/// The body of a reply.
pub(crate) enum ReplyBody {
    Json(Value),
    /// A whole result (speech audio, a transcript as text).
    Bytes {
        content_type: String,
        bytes: Vec<u8>,
    },
    /// A result read as it arrives (video content).
    Stream(crate::protocol::ArtifactUrlReader),
}

impl std::fmt::Debug for ReplyBody {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(value) => write!(formatter, "Json({value})"),
            Self::Bytes {
                content_type,
                bytes,
            } => write!(formatter, "Bytes({content_type}, {} bytes)", bytes.len()),
            Self::Stream(reader) => write!(formatter, "Stream({:?})", reader.content_type),
        }
    }
}

/// What a protocol-server endpoint answers: an HTTP status, extra headers
/// (`allow`, `retry-after`) and the body.
#[derive(Debug)]
pub(crate) struct ServerReply {
    pub status: StatusCode,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    pub body: ReplyBody,
}

impl ServerReply {
    pub(crate) fn ok(body: Value) -> Self {
        Self {
            status: StatusCode::OK,
            headers: Vec::new(),
            body: ReplyBody::Json(body),
        }
    }

    pub(crate) fn bytes(content_type: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            status: StatusCode::OK,
            headers: Vec::new(),
            body: ReplyBody::Bytes {
                content_type: content_type.into(),
                bytes,
            },
        }
    }

    /// The JSON body (`Value::Null` for another body).
    #[cfg(test)]
    pub(crate) fn json(&self) -> &Value {
        static NULL: Value = Value::Null;
        match &self.body {
            ReplyBody::Json(value) => value,
            _ => &NULL,
        }
    }
}

/// A video job of the caller, as `GET /videos/{id}` reports it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VideoTask {
    pub task_id: String,
    /// The exact model the caller named.
    pub model: String,
    pub state: VideoTaskState,
    pub created_at_ms: u64,
    pub videos: Vec<GeneratedVideo>,
    pub error: Option<AiccError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoTaskState {
    Queued,
    InProgress,
    Completed,
    Failed,
}

/// What the protocol servers need beyond the kRPC handler: reading back a
/// result of the caller's own call, and the caller's own video tasks.
#[async_trait]
pub(crate) trait ProtocolBackend: AiccHandler {
    /// The bytes of a `NamedObject` or registered Provider URL one of the
    /// caller's calls produced (what `artifact/open` serves).
    async fn open_output(
        &self,
        resource: &ResourceRef,
        ctx: RPCContext,
    ) -> Result<crate::protocol::ArtifactUrlReader, RPCErrors>;

    /// A video task (`video.generate`, `video.edit`, `video.extend`) of the
    /// caller; `None` for anything else, another caller's included.
    async fn video_task(
        &self,
        task_id: &str,
        ctx: RPCContext,
    ) -> Result<Option<VideoTask>, RPCErrors>;
}

/// A result's bytes and media type, read whole.
pub(crate) async fn read_output<H: ProtocolBackend + ?Sized>(
    handler: &H,
    resource: &ResourceRef,
    ctx: &RPCContext,
) -> Result<(Option<String>, Vec<u8>), ServerError> {
    let unavailable = |message: String| ServerError::bad_gateway("output_unavailable", message);
    if let ResourceRef::Base64 { mime, data_base64 } = resource {
        let bytes = STANDARD
            .decode(data_base64)
            .map_err(|error| unavailable(format!("AICC returned invalid base64: {error}")))?;
        return Ok((Some(mime.clone()), bytes));
    }
    let reader = handler
        .open_output(resource, ctx.clone())
        .await
        .map_err(|error| unavailable(format!("The result could not be read: {error}")))?;
    let mut body = reader.body;
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|error| {
            unavailable(format!("The result could not be read: {}", error.message))
        })?;
        if bytes.len() + chunk.len() > MAX_OUTPUT_BYTES {
            return Err(unavailable(format!(
                "The result is larger than {MAX_OUTPUT_BYTES} bytes."
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((reader.content_type, bytes))
}

/// A result streamed to the caller.
pub(crate) async fn stream_output<H: ProtocolBackend + ?Sized>(
    handler: &H,
    resource: &ResourceRef,
    ctx: &RPCContext,
) -> Result<crate::protocol::ArtifactUrlReader, ServerError> {
    if let ResourceRef::Base64 { .. } = resource {
        let (content_type, bytes) = read_output(handler, resource, ctx).await?;
        return Ok(crate::protocol::ArtifactUrlReader {
            content_type,
            content_length: Some(bytes.len() as u64),
            body: Box::pin(futures_util::stream::once(
                async move { Ok(Bytes::from(bytes)) },
            )),
        });
    }
    handler
        .open_output(resource, ctx.clone())
        .await
        .map_err(|error| {
            ServerError::bad_gateway(
                "output_unavailable",
                format!("The result could not be read: {error}"),
            )
        })
}

/// An error in the protocol's own error format. OpenAI family:
/// `{"error": {"message", "type", "param", "code"}}`; Anthropic family:
/// `{"type": "error", "error": {"type", "message"}}` with the type taken
/// from the HTTP status (the status is the same in both families).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ServerError {
    pub family: Family,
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
    pub(crate) fn new(
        status: StatusCode,
        error_type: &'static str,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            family: Family::OpenAi,
            status,
            error_type,
            message: message.into(),
            param: None,
            code: Some(code.into()),
            retry_after_s: None,
            allow: None,
        }
    }

    pub(crate) fn with_param(mut self, param: impl Into<String>) -> Self {
        self.param = Some(param.into());
        self
    }

    pub(crate) fn in_family(mut self, family: Family) -> Self {
        self.family = family;
        self
    }

    pub(crate) fn body(&self) -> Value {
        match self.family {
            Family::OpenAi => json!({
                "error": {
                    "message": self.message,
                    "type": self.error_type,
                    "param": self.param,
                    "code": self.code,
                }
            }),
            Family::Anthropic => json!({
                "type": "error",
                "error": {
                    "type": anthropic_error_type(self.status),
                    "message": self.message,
                }
            }),
        }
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
            body: ReplyBody::Json(self.body()),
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

/// Anthropic's error `type` for an HTTP status.
pub(crate) fn anthropic_error_type(status: StatusCode) -> &'static str {
    match status.as_u16() {
        401 => "authentication_error",
        402 => "billing_error",
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        504 => "timeout_error",
        529 => "overloaded_error",
        status if status >= 500 => "api_error",
        _ => "invalid_request_error",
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
    ProviderBalanceExhausted,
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
        ProviderBalanceExhausted => class(
            StatusCode::SERVICE_UNAVAILABLE,
            SERVER_ERROR,
            "provider_balance_exhausted",
            "这个 AICC 的 Provider 账户余额用完，不是调用方的 Credit；充值前一直失败",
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
        if reason == Some(crate::service::VOICE_REF_UNAVAILABLE_REASON) {
            // A personal voice, not the model, is what the caller cannot use.
            return ServerError::new(
                StatusCode::BAD_REQUEST,
                INVALID_REQUEST_ERROR,
                "voice_unavailable",
                error.message.clone(),
            )
            .with_param("voice");
        }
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

/// The API Token of the request: `Authorization: Bearer bkai_…`; the
/// Anthropic family also takes `x-api-key: bkai_…` (what its SDKs send).
/// Session tokens and cookies are not accepted (§4.5); whether the token is
/// valid, revoked or expired is the handler's check.
pub(crate) fn api_token(headers: &HeaderMap, family: Family) -> Result<String, ServerError> {
    let missing = || match family {
        Family::OpenAi => ServerError::missing_api_key(),
        Family::Anthropic => ServerError::new(
            StatusCode::UNAUTHORIZED,
            AUTHENTICATION_ERROR,
            "missing_api_key",
            format!(
                "You didn't provide an API key. Send your AICC API key in the x-api-key header \
                 (x-api-key: {AICC_API_TOKEN_PREFIX}...)."
            ),
        ),
    };
    let token = match (family, headers.get(ANTHROPIC_API_KEY_HEADER)) {
        (Family::Anthropic, Some(value)) => value
            .to_str()
            .map_err(|_| ServerError::invalid_api_key("the x-api-key header is not valid text"))?
            .trim()
            .to_string(),
        _ => {
            let Some(value) = headers.get(http::header::AUTHORIZATION) else {
                return Err(missing());
            };
            let value = value
                .to_str()
                .map_err(|_| {
                    ServerError::invalid_api_key("the Authorization header is not valid text")
                })?
                .trim();
            let (scheme, token) = value.split_once(' ').unwrap_or((value, ""));
            if !scheme.eq_ignore_ascii_case("bearer") {
                return Err(ServerError::invalid_api_key(
                    "use Bearer auth: Authorization: Bearer <API key>",
                ));
            }
            token.trim().to_string()
        }
    };
    if token.is_empty() {
        return Err(missing());
    }
    if parse_api_token(&token).is_none() {
        return Err(ServerError::invalid_api_key(format!(
            "only an AICC API key ({AICC_API_TOKEN_PREFIX}...) is accepted here"
        )));
    }
    Ok(token)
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

/// What every endpoint handler gets besides the AICC handler.
pub(crate) struct Call<'a> {
    pub params: &'a [String],
    pub query: Map<String, Value>,
    pub headers: &'a HeaderMap,
    pub body: &'a [u8],
    pub idempotency_key: Option<String>,
    pub ctx: RPCContext,
    pub now_ms: u64,
}

impl Call<'_> {
    fn content_type(&self) -> Option<&str> {
        self.headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
    }

    /// The body as a JSON object, or also as `multipart/form-data`.
    pub(crate) fn read_body(
        &self,
        multipart: bool,
        json: bool,
    ) -> Result<RequestBody, ServerError> {
        form::read_body(self.content_type(), self.body, multipart, json)
    }

    pub(crate) fn param(&self) -> &str {
        self.params.first().map(String::as_str).unwrap_or_default()
    }
}

/// Serve one protocol-server request. `body` is the whole request body
/// (already bounded by the caller); `ctx` is the context kRPC would build
/// (its token is replaced by the request's API Token).
pub(crate) async fn serve<H: ProtocolBackend + ?Sized>(
    handler: &H,
    matched: RouteMatch,
    query: Option<&str>,
    headers: &HeaderMap,
    body: &[u8],
    ctx: RPCContext,
) -> ServerReply {
    serve_at(handler, matched, query, headers, body, ctx, now_ms()).await
}

async fn serve_at<H: ProtocolBackend + ?Sized>(
    handler: &H,
    matched: RouteMatch,
    query: Option<&str>,
    headers: &HeaderMap,
    body: &[u8],
    mut ctx: RPCContext,
    now_ms: u64,
) -> ServerReply {
    let endpoint = matched.endpoint();
    let family = endpoint.family;
    let result = async {
        ctx.token = Some(api_token(headers, family)?);
        let query = form::parse_query(query)?;
        if let Some(name) = query
            .keys()
            .find(|name| !endpoint.query.contains(&name.as_str()))
        {
            return Err(ServerError::unknown_parameter(name));
        }
        let idempotency_key = if endpoint.method == Method::POST {
            idempotency_key(headers)?
        } else {
            None
        };
        let call = Call {
            params: &matched.params,
            query,
            headers,
            body,
            idempotency_key,
            ctx,
            now_ms,
        };
        dispatch(handler, matched.route, call).await
    }
    .await;
    match result {
        Ok(reply) => reply,
        Err(error) => error.in_family(family).into_reply(),
    }
}

async fn dispatch<H: ProtocolBackend + ?Sized>(
    handler: &H,
    route: ServerRoute,
    call: Call<'_>,
) -> Result<ServerReply, ServerError> {
    match route {
        ServerRoute::OpenAiChatCompletions => {
            let mut request = openai::decode_chat_completions(call.body)?;
            request.idempotency_key = call.idempotency_key.clone();
            let model = request.exact_model.clone();
            let facts = RequestFacts {
                model: Some(&model),
                input_param: Some("messages"),
            };
            let response = handler
                .handle_chat_completions_create(request, call.ctx)
                .await
                .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
            openai::encode_chat_completions(&model, &response, call.now_ms).map(ServerReply::ok)
        }
        ServerRoute::OpenAiEmbeddings => {
            let (mut request, format) = openai::decode_embeddings(call.body)?;
            request.idempotency_key = call.idempotency_key.clone();
            let model = request.exact_model.clone();
            let facts = RequestFacts {
                model: Some(&model),
                input_param: Some("input"),
            };
            let response = handler
                .handle_embedding_text(request, call.ctx)
                .await
                .map_err(|error| rpc_error(&error, facts, call.now_ms))?;
            openai::encode_embeddings(&model, &response, format, call.now_ms).map(ServerReply::ok)
        }
        ServerRoute::OpenAiModels => {
            let view = provider_view(handler, call.ctx.clone(), call.now_ms).await?;
            Ok(ServerReply::ok(openai::encode_models(&view)))
        }
        ServerRoute::OpenAiModel => {
            let view = provider_view(handler, call.ctx.clone(), call.now_ms).await?;
            openai::encode_model(&view, call.param()).map(ServerReply::ok)
        }
        ServerRoute::OpenAiImagesGenerations => {
            openai_media::images_generations(handler, call).await
        }
        ServerRoute::OpenAiImagesEdits => openai_media::images_edits(handler, call).await,
        ServerRoute::OpenAiAudioSpeech => openai_media::audio_speech(handler, call).await,
        ServerRoute::OpenAiAudioTranscriptions => {
            openai_media::audio_transcriptions(handler, call).await
        }
        ServerRoute::OpenAiVideos => openai_video::create(handler, call).await,
        ServerRoute::OpenAiVideosEdits => openai_video::edit(handler, call).await,
        ServerRoute::OpenAiVideosExtensions => openai_video::extend(handler, call).await,
        ServerRoute::OpenAiVideo => openai_video::retrieve(handler, call).await,
        ServerRoute::OpenAiVideoContent => openai_video::content(handler, call).await,
        ServerRoute::AnthropicMessages => anthropic::messages(handler, call).await,
        ServerRoute::AnthropicModels => {
            let query = anthropic::decode_models_query(&call.query)?;
            let view = provider_view(handler, call.ctx.clone(), call.now_ms).await?;
            anthropic::encode_models(&view, &query).map(ServerReply::ok)
        }
        ServerRoute::AnthropicModel => {
            let view = provider_view(handler, call.ctx.clone(), call.now_ms).await?;
            anthropic::encode_model(&view, call.param()).map(ServerReply::ok)
        }
    }
}

/// The request as kRPC takes it: typed handler calls skip the parse step,
/// so the built request goes through the same `from_json` (normalized
/// spellings, the same checks).
pub(crate) fn normalized<T: serde::Serialize>(
    request: T,
    from_json: fn(Value) -> Result<T, RPCErrors>,
    facts: RequestFacts<'_>,
    now_ms: u64,
) -> Result<T, ServerError> {
    let value = serde_json::to_value(&request).map_err(|error| {
        ServerError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            SERVER_ERROR,
            "internal_error",
            format!("the AICC request could not be built: {error}"),
        )
    })?;
    from_json(value).map_err(|error| rpc_error(&error, facts, now_ms))
}

/// The caller's Provider view (`models.list` with `view: provider`).
pub(crate) async fn provider_view<H: ProtocolBackend + ?Sized>(
    handler: &H,
    ctx: RPCContext,
    now_ms: u64,
) -> Result<AiccProviderView, ServerError> {
    let value = handler
        .handle_list_models(
            ListModelsRequest {
                view: Some(AiccListView::Provider),
            },
            ctx,
        )
        .await
        .map_err(|error| rpc_error(&error, RequestFacts::default(), now_ms))?;
    serde_json::from_value(value).map_err(|error| {
        ServerError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            SERVER_ERROR,
            "internal_error",
            format!("the Provider view could not be read: {error}"),
        )
    })
}

#[cfg(test)]
mod tests;
