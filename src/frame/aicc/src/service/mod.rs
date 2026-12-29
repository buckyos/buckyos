mod api_tokens;
mod balance_notice;
mod contract;
mod events;
mod identity;
mod inference;
mod management;
mod metadata_events;
mod model_defaults;
mod ports;
mod provider_execution;
mod policy;
mod settings_runtime;
mod video_materials;

use events::AiccEventLog;
pub(crate) use identity::{RuntimeAuthorizer, SystemConfigUserDirectory, UserDirectory};
use inference::{inference_error, next_inference_id, now_ms, AuthenticatedResourceAuthorizer};
pub(crate) use inference::{
    DriverMetadataPort, ProviderValidator, RuntimeInferencePort, UsageQueryPort,
    VOICE_REF_UNAVAILABLE_REASON,
};
use ports::{
    FeedMetadataPort, RuntimeServiceAdapter, StorageQueryPort, SystemConfigSettingsStore,
    TaskManagerExecutionPort,
};
pub(crate) use provider_execution::RuntimeProviderExecutionPort;
#[cfg(test)]
use policy::provider_quota;
pub(crate) use policy::{PolicyPort, PolicyService, ProviderQuotaTruthPort};
use settings_runtime::provider_auth_config;
pub(crate) use settings_runtime::{RuntimeProviderValidator, ServiceRuntimeFactory};

use anyhow::Context;
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use buckyos_api::{
    get_buckyos_api_runtime, init_buckyos_api_runtime, set_buckyos_api_runtime, AckControlReq,
    ActorRef, AiMethodStatus, AiccCall, AiccError, AiccErrorCode, AiccEventLevel, AiccHandler,
    AiccLogicalDirectoryKind, AiccRouteTraceEvent, AiccServerHandler, AudioEnhanceRequest,
    AudioEnhanceResponse, AudioMusicRequest, AudioMusicResponse, AudioSpeechRecognitionRequest,
    AudioSpeechRecognitionResponse, AudioTextToSpeechRequest, AudioTextToSpeechResponse,
    BuckyOSRuntimeType, CancelResponse, ComputerUseRequest, ComputerUseResponse,
    CreateDelegatedTaskReq, DecisionEvaluateRequest, DecisionEvaluateResponse,
    EmbeddingMultimodalRequest,
    EmbeddingMultimodalResponse, EmbeddingTextRequest, EmbeddingTextResponse, EventsListRequest,
    EventsListResponse, ImageBackgroundRemoveRequest, ImageBackgroundRemoveResponse,
    ImageInpaintRequest, ImageInpaintResponse, ImageToImageRequest, ImageToImageResponse,
    ImageUpscaleRequest, ImageUpscaleResponse, ListModelsRequest, LlmChatHelperRequest,
    LlmChatInvokeRequest, LlmChatInvokeResponse, MetadataFeedCheckNowResponse,
    MetadataFeedStatus, MetadataItemsListResponse, MetadataProviderStatus,
    ProtocolAdapterListRequest,
    ProtocolAdapterListResponse, ProviderAddRequest, ProviderAddResponse, ProviderAuthSettings,
    ProviderRulesPreviewRequest, ProviderRulesPreviewResponse, ProviderCatalogRequest, ProviderCatalogResponse, ProviderCredential,
    ProviderCredentialKind as ApiProviderCredentialKind, ProviderCredentials,
    ProviderDeleteRequest, ProviderDeleteResponse, ProviderDiscoverySettings,
    ProviderHealthRequest, ProviderHealthResponse, ProviderInstanceAuthMode,
    ProviderInstanceAuthView, ProviderInstanceHealthState, ProviderInstanceHealthView,
    ProviderInstanceInventoryState, ProviderInstanceInventoryView, ProviderInstanceType,
    ProviderInstanceView, ProviderListRequest, ProviderListResponse, ProviderRefreshModelsRequest,
    ProviderRefreshModelsResponse, ProviderReloadResult, ProviderUpdateRequest,
    ProviderProbeRequest, ProviderProbeResponse, ProviderUpdateResponse, ProviderValidateRequest,
    ProviderValidateResponse,
    QueryRouteTraceRequest, QueryRouteTraceResponse, QueryUsageRequest, QueryUsageResponse,
    QuotaState, RequestControlResult, RequestDelegatedControlReq, RerankRequest, RerankResponse,
    ResourceRef, RouteResolveRequest, RouteResolveResponse, RouteTrace,
    RoutingGetRequest, RoutingGetResponse, RoutingPreviewEntry, RoutingPreviewRequest,
    RoutingPreviewResponse, RoutingUpdateRequest, RoutingUpdateResponse, RunnerWriteEnvelope,
    ServiceReloadSettingsRequest, ServiceReloadSettingsResponse, SystemConfigClient,
    SystemConfigError, TaskControlAction, TaskExecutor, TaskManagerClient,
    TextToImageHelperRequest, TextToImageInvokeRequest, TextToImageInvokeResponse,
    VideoEditRequest, VideoEditResponse, VideoExtendRequest, VideoExtendResponse,
    VideoGenerateHelperRequest, VideoGenerateRequest, VideoGenerateResponse, VideoUpscaleRequest,
    VideoUpscaleResponse, VisionCaptionRequest, VisionCaptionResponse, VisionDetectRequest,
    AudioCaptionRequest, AudioCaptionResponse,
    VisionDetectResponse, VisionOcrRequest, VisionOcrResponse, VisionSegmentRequest,
    VisionSegmentResponse, AICC_COMPUTE_TASK_SCHEMA_ID,
};
use buckyos_http_server::{
    serve_http_by_rpc_handler_with_limit, server_err, HttpServer, Runner, ServerError,
    ServerErrorCode, ServerResult, StreamInfo,
};
use buckyos_kit::KVAction;
use bytes::Bytes;
use futures_util::{stream, StreamExt, TryStreamExt};
use http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use http::{Method, StatusCode, Version};
use http_body_util::{combinators::BoxBody, BodyExt};
use kRPC::{RPCContext, RPCErrors, RPCRequest};
use kRPC::{RPCHandler, RPCResponse};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, Mutex};

use crate::call::{
    CallResolver, PricingSource as CallPricingSource, ProviderCallTarget, ResolvedPricing,
    ResolvedProviderCall, ResourceRequirement,
};
use crate::catalog::CatalogSnapshot;
use crate::error::{NativeTaskResumeError, QuotaSourceError, ResourceError, RuntimeError};
use crate::execution::{
    task_result_payload, ExecutionEngine, ExecutionOutput, ExecutionState, NativeTaskPoll,
    NativeTaskResumeDescriptor, NativeTaskUrlFallback, NativeTaskUrlFallbackTarget,
    PinnedProviderTask, ProviderExecution, ProviderExecutionPort, ProviderStartFailure,
    ResumeCredential, ResumeCredentialKind, TaskBinding, TaskManagerPort, TaskRequestView,
    TaskSpec,
};
use crate::health::{HealthFailureKind, ModelHealthRegistry};
#[cfg(test)]
use crate::model::{ModelRegistry, ProviderInventory as ModelProviderInventory, RegistryLayers};
use crate::protocol::{
    AdapterStatus, CodecContext, CodecInput, CodecLimits, CodecRegistry, CredentialKind,
    ExecutionMode, HttpTransport, HttpTransportConfig,
    MaterializedResource as CodecMaterializedResource, NativeTaskHandle, NativeTaskInput,
    NativeTaskOperation, NativeTaskOutput, ProtocolError, ProtocolErrorKind, ProtocolEvent,
    ProtocolOutput, ProtocolStream,
};
use crate::provider::{
    builtin_provider_codecs, builtin_provider_registry, resolve_sn_provider_instance_with_config,
    BuiltinProviderRequest, CredentialReference, CredentialResolver, ProviderAuthConfig,
    ProviderConnectionInput, ProviderDiscoverySnapshot, ProviderDraftConfig,
    ProviderDraftValidationStage, ProviderHealthState, ProviderInstanceConfig,
    ProviderQuotaObservation, ProviderQuotaObservationState, ProviderRefreshEvent,
    ProviderRuntimeManager, SnCredentialBroker, SnProviderInstanceInput, StaticCredentialResolver,
};
use crate::resource::MaterializedResource as RawMaterializedResource;
use crate::resource::{
    ArtifactSpec, DisabledNamedObjectUrlProvider, EmbeddingArtifactMetadata, FetchedResource,
    NamedDataMgrResourceStore, NamedObjectUrlProvider, ReqwestUrlResourceFetcher,
    ResourceAccessContext, ResourceAccessOperation, ResourceAuthorizer, ResourceFailure,
    ResourceInputForm, ResourceLimits, ResourceManager, ResourceStore, ResourceTarget,
    UrlResourceFetcher, ZoneNamedObjectUrlProvider, DEFAULT_RESOURCE_MIME,
};
use crate::routing::policy::{
    CredentialScope, ProviderPrivacy, ProviderTrustLevel, ProviderTrustView, ProviderType,
};
use crate::routing::{
    policy_engine_for_route, CallerIdentity, CandidateRuntimeState,
    QuotaLookup, QuotaSnapshot, QuotaSourceFactory, QuotaTruthPort, RouteDecision, Router,
    RoutingRequest,
};
use crate::runtime::{
    ConvergenceTrigger, ModelRegistryAssembler, PreparedRuntime, ProviderRuntimeBackend,
    RuntimeBackend, RuntimeFactory,
};
use crate::runtime::{PreparedRuntimeMutation, RuntimeState};
use crate::settings::{
    feed_compat_version, preinstalled_items, AiccFeedConsumer, AiccSettings, FeedRuntimeInputs,
    LocalDirectoryLayer,
    ProviderLifecyclePolicy, ProviderSettings, RegistryCheck, SettingsDocument,
    SystemConfigFeedSettings, SystemConfigLayer, FEED_NAMESPACE,
};
use crate::storage::{
    AiccStorage, ArtifactUrlSourceRecord, ProviderArtifactKey, ProviderArtifactRecord,
    RouteTraceRecord,
};
use model_defaults::ServiceModelAssembler;
#[cfg(test)]
use model_defaults::{assemble_registry, default_logical_tree};

const RESOURCE_INFO: &str = "obj://config/services/aicc/info";
const RESOURCE_SETTINGS: &str = "obj://config/services/aicc/settings";
const ARTIFACT_OPEN_PATH: &str = "/kapi/aicc/artifact/open";
const MAX_ARTIFACT_OPEN_REQUEST_BYTES: usize = 32 * 1024;
/// kRPC request body limit of the AICC service itself. The shared default
/// (`buckyos_http_server::DEFAULT_MAX_RPC_BODY_SIZE`, 1 MiB) is too small for
/// an LLM request carrying a long tool-using context (~200k estimated tokens
/// already exceed 1 MiB) or inline media. 32 MiB matches the per-request
/// ceilings of the upstream providers and sits below the resource layer's
/// inline totals (`ResourceLimits`: 4 MiB per inline resource, 16 resources).
/// The body is buffered before the kRPC token inside it is checked, so
/// concurrency × 32 MiB bounds the memory a caller can pin; AICC is only
/// reachable inside the Zone, so no admission control is added here.
/// Results reported to TaskMgr still obey TaskMgr's 1 MiB limit, see
/// `MAX_TASK_RESULT_PAYLOAD_BYTES` in `execution`.
pub(crate) const AICC_MAX_RPC_BODY_SIZE: usize = 32 * 1024 * 1024;

/// `artifact/open`: a registered Provider artifact URL, or (`obj_id`) an
/// artifact one of the caller's own calls produced.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactOpenRequest {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    artifact_id: Option<String>,
    #[serde(default)]
    obj_id: Option<String>,
}

struct AiccHttpServer {
    handler: AiccServerHandler<AiccService>,
}

impl AiccHttpServer {
    fn new(service: AiccService) -> Self {
        Self {
            handler: AiccServerHandler::new(service),
        }
    }

    fn session_token(request: &http::Request<BoxBody<Bytes, ServerError>>) -> Option<String> {
        request
            .headers()
            .get("X-Auth")
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                request
                    .headers()
                    .get(AUTHORIZATION)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.strip_prefix("Bearer "))
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
            })
    }

    fn artifact_error_response(
        error: AiccError,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        let status = match error.code {
            AiccErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
            AiccErrorCode::ResourceInvalid => StatusCode::NOT_FOUND,
            AiccErrorCode::PolicyDenied => StatusCode::FORBIDDEN,
            AiccErrorCode::NoProviderAvailable => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::BAD_GATEWAY,
        };
        let bytes = serde_json::to_vec(&error).map_err(|error| {
            server_err!(
                ServerErrorCode::InvalidData,
                "serialize artifact error response failed: {}",
                error
            )
        })?;
        Ok(http::Response::builder()
            .status(status)
            .header(CONTENT_TYPE, "application/json")
            .body(BoxBody::new(
                http_body_util::Full::new(Bytes::from(bytes)).map_err(|never| match never {}),
            ))
            .map_err(|error| {
                server_err!(
                    ServerErrorCode::InvalidData,
                    "build artifact error response failed: {}",
                    error
                )
            })?)
    }

    async fn open_artifact(
        &self,
        request: http::Request<BoxBody<Bytes, ServerError>>,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        let token = match Self::session_token(&request) {
            Some(token) => token,
            None => {
                return Self::artifact_error_response(AiccError::new(
                    AiccErrorCode::PolicyDenied,
                    "session token is required",
                ))
            }
        };
        let body = request.into_body().collect().await.map_err(|error| {
            server_err!(
                ServerErrorCode::BadRequest,
                "read artifact open request failed: {}",
                error
            )
        })?;
        let body = body.to_bytes();
        if body.len() > MAX_ARTIFACT_OPEN_REQUEST_BYTES {
            return Self::artifact_error_response(AiccError::new(
                AiccErrorCode::InvalidRequest,
                "artifact open request is too large",
            ));
        }
        let input: ArtifactOpenRequest = match serde_json::from_slice(&body) {
            Ok(input) => input,
            Err(_) => {
                return Self::artifact_error_response(AiccError::new(
                    AiccErrorCode::InvalidRequest,
                    "artifact open request is invalid",
                ))
            }
        };
        let mut context = RPCContext::default();
        context.token = Some(token);
        let reader = match (&input.url, &input.obj_id) {
            (Some(url), None) => {
                self.handler
                    .0
                    .open_artifact_url_reader(url, input.artifact_id.as_deref(), context)
                    .await
            }
            (None, Some(obj_id)) if input.artifact_id.is_none() => {
                self.handler.0.open_artifact_object(obj_id, context).await
            }
            _ => Err(AiccError::new(
                AiccErrorCode::InvalidRequest,
                "artifact open request needs either url (with an optional artifact_id) or obj_id",
            )),
        };
        let reader = match reader {
            Ok(reader) => reader,
            Err(error) => return Self::artifact_error_response(error),
        };
        let content_type = reader
            .content_type
            .as_deref()
            .unwrap_or("application/octet-stream");
        let stream = reader.body.map_err(|error| {
            std::io::Error::other(format!(
                "Provider artifact stream failed: {}",
                error.message
            ))
        });
        let body = reqwest::Body::wrap_stream(stream);
        let mut response = http::Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, content_type)
            .header(CACHE_CONTROL, "no-store");
        if let Some(content_length) = reader.content_length {
            response = response.header(CONTENT_LENGTH, content_length);
        }
        response
            .body(
                BodyExt::map_err(body, |error| {
                    server_err!(
                        ServerErrorCode::InvalidData,
                        "Provider artifact stream failed: {}",
                        error
                    )
                })
                .boxed(),
            )
            .map_err(|error| {
                server_err!(
                    ServerErrorCode::InvalidData,
                    "build artifact stream response failed: {}",
                    error
                )
            })
    }
}

#[async_trait]
impl crate::protocol_server::ProtocolBackend for AiccService {
    async fn open_output(
        &self,
        resource: &ResourceRef,
        ctx: RPCContext,
    ) -> Result<crate::protocol::ArtifactUrlReader, RPCErrors> {
        let reader = match resource {
            ResourceRef::NamedObject { obj_id } => {
                self.open_artifact_object(&obj_id.to_string(), ctx).await
            }
            ResourceRef::Url { url, .. } => self.open_artifact_url_reader(url, None, ctx).await,
            ResourceRef::Base64 { .. } => Err(AiccError::new(
                AiccErrorCode::InvalidRequest,
                "an inline result is read without opening it",
            )),
        };
        reader.map_err(|error| error.to_krpc_error())
    }

    async fn video_task(
        &self,
        task_id: &str,
        ctx: RPCContext,
    ) -> Result<Option<crate::protocol_server::VideoTask>, RPCErrors> {
        self.video_task_record(task_id, ctx).await
    }
}

/// The video an OpenAI Videos caller sees for a task record: only the
/// caller's own video tasks (the tenant was checked when the record was read).
fn video_task_from_record(
    record: crate::execution::ExecutionRecord,
    user_id: &str,
) -> Result<Option<crate::protocol_server::VideoTask>, RPCErrors> {
    use crate::execution::ExecutionState;
    use crate::protocol_server::{VideoTask, VideoTaskState};
    let video_methods = [
        buckyos_api::ai_methods::VIDEO_GENERATE,
        buckyos_api::ai_methods::VIDEO_EDIT,
        buckyos_api::ai_methods::VIDEO_EXTEND,
    ];
    if record.user_id != user_id || !video_methods.contains(&record.scope.method.as_str()) {
        return Ok(None);
    }
    let state = match record.state {
        ExecutionState::Submitted | ExecutionState::Queued => VideoTaskState::Queued,
        ExecutionState::Running => VideoTaskState::InProgress,
        ExecutionState::Succeeded => VideoTaskState::Completed,
        ExecutionState::Failed | ExecutionState::Cancelled => VideoTaskState::Failed,
    };
    let videos = record
        .output
        .as_ref()
        .and_then(|output| output.value.get("videos"))
        .map(|videos| serde_json::from_value(videos.clone()))
        .transpose()
        .map_err(|error| {
            inference_error(
                AiccErrorCode::InternalError,
                format!("the recorded videos are unreadable: {error}"),
            )
        })?
        .unwrap_or_default();
    let error = match (record.state, record.error) {
        (ExecutionState::Cancelled, None) => Some(AiccError::new(
            AiccErrorCode::Cancelled,
            "the video job was cancelled",
        )),
        (_, error) => error,
    };
    Ok(Some(VideoTask {
        task_id: record.task_id,
        model: record.request_model,
        state,
        created_at_ms: record.created_at_ms,
        videos,
        error,
    }))
}

/// A protocol-server reply as an HTTP response.
fn protocol_server_response(
    reply: crate::protocol_server::ServerReply,
) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
    use crate::protocol_server::ReplyBody;
    let mut response = http::Response::builder()
        .status(reply.status)
        .header(CACHE_CONTROL, "no-store");
    for (name, value) in &reply.headers {
        response = response.header(name, value);
    }
    let build_error = |error: http::Error| {
        server_err!(
            ServerErrorCode::InvalidData,
            "build protocol server response failed: {}",
            error
        )
    };
    let full = |content_type: &str, bytes: Vec<u8>| {
        (
            content_type.to_string(),
            BoxBody::new(
                http_body_util::Full::new(Bytes::from(bytes)).map_err(|never| match never {}),
            ),
        )
    };
    let (content_type, body) = match reply.body {
        ReplyBody::Json(value) => full(
            "application/json",
            serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec()),
        ),
        ReplyBody::Bytes {
            content_type,
            bytes,
        } => full(&content_type, bytes),
        ReplyBody::Stream(reader) => {
            if let Some(length) = reader.content_length {
                response = response.header(CONTENT_LENGTH, length);
            }
            let stream = reader.body.map_err(|error| {
                std::io::Error::other(format!("result stream failed: {}", error.message))
            });
            let body = BodyExt::map_err(reqwest::Body::wrap_stream(stream), |error| {
                server_err!(ServerErrorCode::InvalidData, "result stream failed: {}", error)
            })
            .boxed();
            (
                reader
                    .content_type
                    .unwrap_or_else(|| "application/octet-stream".to_string()),
                body,
            )
        }
    };
    response
        .header(CONTENT_TYPE, content_type)
        .body(body)
        .map_err(build_error)
}

#[async_trait]
impl RPCHandler for AiccHttpServer {
    async fn handle_rpc_call(
        &self,
        request: RPCRequest,
        ip_from: std::net::IpAddr,
    ) -> Result<RPCResponse, RPCErrors> {
        let version = request
            .params
            .get(buckyos_api::AICC_CONTRACT_VERSION_PARAM)
            .and_then(Value::as_u64)
            .map(|version| version.min(u32::MAX as u64) as u32);
        let method = request.method.clone();
        let mut response = self.handler.handle_rpc_call(request, ip_from).await?;
        if let (Some(version), kRPC::RPCResult::Success(result)) = (version, &mut response.result) {
            contract::downgrade_response(contract::RESPONSE_FIELDS_SINCE, &method, version, result);
        }
        Ok(response)
    }
}

#[async_trait]
impl HttpServer for AiccHttpServer {
    async fn serve_request(
        &self,
        request: http::Request<BoxBody<Bytes, ServerError>>,
        info: StreamInfo,
    ) -> ServerResult<http::Response<BoxBody<Bytes, ServerError>>> {
        if let Some(route) = crate::protocol_server::route(request.method(), request.uri().path()) {
            let reply = match route {
                Err(error) => error.into_reply(),
                Ok(matched) => {
                    let (parts, body) = request.into_parts();
                    match http_body_util::Limited::new(body, AICC_MAX_RPC_BODY_SIZE)
                        .collect()
                        .await
                    {
                        Ok(body) => {
                            crate::protocol_server::serve(
                                &self.handler.0,
                                matched,
                                parts.uri.query(),
                                &parts.headers,
                                &body.to_bytes(),
                                RPCContext::default(),
                            )
                            .await
                        }
                        Err(_) => crate::protocol_server::ServerError::payload_too_large(
                            AICC_MAX_RPC_BODY_SIZE,
                        )
                        .in_family(matched.family())
                        .into_reply(),
                    }
                }
            };
            return protocol_server_response(reply);
        }
        if request.method() == Method::POST && request.uri().path() == ARTIFACT_OPEN_PATH {
            return self.open_artifact(request).await;
        }
        if request.method() == Method::POST {
            return serve_http_by_rpc_handler_with_limit(
                request,
                info,
                self,
                AICC_MAX_RPC_BODY_SIZE,
            )
            .await;
        }
        Err(server_err!(
            ServerErrorCode::BadRequest,
            "method not allowed"
        ))
    }

    fn id(&self) -> String {
        buckyos_api::AICC_SERVICE_SERVICE_NAME.to_string()
    }

    fn http_version(&self) -> Version {
        Version::HTTP_11
    }

    fn http3_port(&self) -> Option<u16> {
        None
    }
}

async fn serve_service(
    service: AiccService,
    runtime: Arc<RuntimeState>,
    feed: Arc<config_feed::ConfigFeed>,
    metadata_changes: metadata_events::MetadataChangeObserver,
    mut provider_events: broadcast::Receiver<ProviderRefreshEvent>,
) -> anyhow::Result<()> {
    let server = Arc::new(AiccHttpServer::new(service));
    let runner = Runner::new(buckyos_api::AICC_SERVICE_SERVICE_PORT);
    runner
        .add_http_server("/kapi/aicc".to_string(), server.clone())
        .context("register /kapi/aicc failed")?;
    let mut generations = feed.subscribe();
    let event_runtime = runtime.clone();
    let convergence_task = tokio::spawn(async move {
        let mut seen = metadata_changes.observe().await;
        while generations.changed().await.is_ok() {
            if let Err(error) = event_runtime.metadata_refreshed().await {
                log::warn!("AICC metadata convergence failed: {error}");
            }
            let now = metadata_changes.observe().await;
            if let (Some(before), Some(after)) = (&seen, &now) {
                metadata_changes.report(before, after);
            }
            if now.is_some() {
                seen = now;
            }
        }
    });
    let provider_runtime = runtime.clone();
    let provider_convergence_task = tokio::spawn(async move {
        loop {
            match provider_events.recv().await {
                Ok(event) => {
                    let _ = provider_runtime.provider_refreshed(&event).await;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let retry_task = tokio::spawn(runtime.clone().retry_lagging_providers());
    let settings_task = tokio::spawn(follow_stored_settings(server));
    feed.start().await;
    let result = tokio::select! {
        result = runner.run() => result.context("AICC HTTP runner failed"),
        signal = tokio::signal::ctrl_c() => signal.context("listen for shutdown signal failed"),
    };
    feed.shutdown().await;
    retry_task.abort();
    let _ = retry_task.await;
    settings_task.abort();
    let _ = settings_task.await;
    convergence_task.abort();
    let _ = convergence_task.await;
    provider_convergence_task.abort();
    let _ = provider_convergence_task.await;
    runtime.shutdown().await;
    result
}

/// How often the stored settings are compared with the ones in use.
const STORED_SETTINGS_POLL_INTERVAL: Duration = Duration::from_secs(30);

/// Settings are also written without this service: the scheduler keeps the
/// managed SN Provider pointing at the Zone's SN, and replaces the one of an
/// older Zone. They are loaded like `service.reload_settings` does, without
/// a restart.
async fn follow_stored_settings(server: Arc<AiccHttpServer>) {
    let mut interval = tokio::time::interval(STORED_SETTINGS_POLL_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    interval.tick().await;
    let mut last_error = None;
    loop {
        interval.tick().await;
        let token = match get_buckyos_api_runtime() {
            Ok(api_runtime) => api_runtime.get_session_token().await,
            Err(_) => continue,
        };
        match server.handler.0.load_stored_settings(&token, true).await {
            Ok(loaded) => {
                if let Some(revision) = loaded {
                    log::info!("AICC settings changed in system-config: loaded revision {revision}");
                }
                last_error = None;
            }
            Err(error) => {
                let error = error.to_string();
                if last_error.as_ref() != Some(&error) {
                    log::warn!("AICC settings in system-config were not loaded: {error}");
                }
                last_error = Some(error);
            }
        }
    }
}

pub(crate) async fn run_service() -> anyhow::Result<()> {
    buckyos_kit::init_logging(buckyos_api::AICC_SERVICE_SERVICE_NAME, true);
    let mut api_runtime = init_buckyos_api_runtime(
        buckyos_api::AICC_SERVICE_SERVICE_NAME,
        None,
        BuckyOSRuntimeType::KernelService,
    )
    .await
    .map_err(anyhow::Error::msg)?;
    api_runtime.login().await.map_err(anyhow::Error::msg)?;
    api_runtime
        .renew_token_from_verify_hub()
        .await
        .map_err(anyhow::Error::msg)?;
    api_runtime
        .set_main_service_port(buckyos_api::AICC_SERVICE_SERVICE_PORT)
        .await;
    // Another Zone's AICC added as a Provider without a key is signed in to
    // as this Zone's owner, by this node's device (§4.4).
    match api_runtime.load_device_private_key() {
        Ok(()) => {
            let owner = api_runtime
                .get_zone_config()
                .and_then(|config| config.zone_document().ok())
                .map(|zone| zone.owner);
            install_zone_upstream_identity(&api_runtime);
            match (buckyos_api::CrossZoneClient::from_runtime(&api_runtime), owner) {
                (Ok(client), Some(owner)) => {
                    crate::provider::install_cross_zone_login(Arc::new(client), owner)
                }
                (Err(error), _) => log::warn!("cross-Zone login to other AICCs unavailable: {error}"),
                (_, None) => log::warn!("cross-Zone login to other AICCs unavailable: no Zone owner"),
            }
        }
        Err(error) => log::warn!("device key unavailable, no cross-Zone login to other AICCs: {error}"),
    }
    let data_dir = api_runtime.get_data_folder().map_err(anyhow::Error::msg)?;
    let buckyos_root_dir = api_runtime.buckyos_root_dir.clone();
    let system_config_url = api_runtime.get_system_config_url();
    let service_token = api_runtime.get_session_token().await;
    let named_store = api_runtime
        .get_local_named_store()
        .await
        .context("open AICC named resource store")?;
    set_buckyos_api_runtime(api_runtime).map_err(anyhow::Error::msg)?;

    let system_config = SystemConfigClient::new(
        Some(system_config_url.as_str()),
        Some(service_token.as_str()),
    );
    let stored_settings = system_config
        .get(crate::settings::AICC_SETTINGS_KEY)
        .await
        .context("load AICC settings")?;
    let settings = SettingsDocument::parse(stored_settings.version, &stored_settings.value)
        .context("parse AICC settings")?;
    let codecs = builtin_provider_codecs().context("build builtin provider codecs")?;
    let storage = Arc::new(
        AiccStorage::open_from_service_spec()
            .await
            .context("open AICC storage")?,
    );
    // A fresh feed state must not reuse a generation some stored inventory
    // was already built for.
    let generation_floor = storage
        .max_metadata_applied_seq()
        .await
        .context("read applied metadata generations")?
        .saturating_add(1);
    let consumer = Arc::new(AiccFeedConsumer::default());
    let feed = config_feed::ConfigFeed::open(config_feed::FeedOptions {
        namespace: FEED_NAMESPACE.to_string(),
        compat_version: feed_compat_version().context("read the metadata compat version")?,
        data_dir: data_dir.clone(),
        preinstalled: preinstalled_items().context("load preinstalled metadata")?,
        local_layers: vec![
            Arc::new(LocalDirectoryLayer::new(&buckyos_root_dir)),
            Arc::new(SystemConfigLayer::new(system_config_url.clone())),
        ],
        consumer: consumer.clone(),
        system_settings: Arc::new(SystemConfigFeedSettings::new(system_config_url.clone())),
        local_test_file: Some(config_feed::default_local_test_file(&buckyos_root_dir)),
        fetcher: Arc::new(config_feed::HttpFetcher::new().context("build metadata fetcher")?),
        generation_floor,
        clock: config_feed::system_clock(),
    })
    .await
    .context("open AICC metadata feed")?;
    let events = Arc::new(AiccEventLog::default());
    let service_factory = Arc::new(ServiceRuntimeFactory::new(storage.clone(), events.clone()));
    let provider_events = service_factory.subscribe_provider_refreshes();
    let factory: Arc<dyn RuntimeFactory> = service_factory;
    let runtime = RuntimeState::bootstrap(settings, FeedRuntimeInputs::new(feed.clone()), factory)
        .await
        .context("bootstrap AICC runtime")?;
    consumer.install_registry_check(Arc::new(RuntimeRegistryCheck(Arc::downgrade(&runtime))));
    let resource_store: Arc<dyn ResourceStore> =
        Arc::new(NamedDataMgrResourceStore::new(named_store));
    let url_fetcher: Arc<dyn UrlResourceFetcher> =
        Arc::new(ReqwestUrlResourceFetcher::new().context("initialize AICC URL resource fetcher")?);
    let service_runtime: Arc<dyn ServiceRuntime> =
        Arc::new(RuntimeServiceAdapter::new(runtime.clone(), codecs.clone(), storage.clone()));
    let health_events = events.clone();
    let balance_notices = balance_notice::BalanceNotices::new(Arc::downgrade(&runtime));
    let model_health = Arc::new(ModelHealthRegistry::default().with_observer(Arc::new(
        move |transition| {
            balance_notices.observe(&transition);
            health_events.observe_model_health(transition);
        },
    )));
    let provider_execution = Arc::new(RuntimeProviderExecutionPort::new(
        runtime.clone(),
        codecs.clone(),
        resource_store.clone(),
        url_fetcher.clone(),
        storage.clone(),
        model_health.clone(),
    ));
    let directory: Arc<dyn UserDirectory> = Arc::new(SystemConfigUserDirectory::default());
    let policy_service = Arc::new(PolicyService::new(storage.clone(), directory.clone()));
    let execution = Arc::new(
        ExecutionEngine::new(
            storage.clone(),
            Arc::new(TaskManagerExecutionPort::new()),
            provider_execution.clone(),
            storage.clone(),
        )
        .with_admission(policy_service.clone()),
    );
    let recovery = execution.clone();
    tokio::spawn(async move {
        if let Err(error) = recovery.recover().await {
            log::error!("AICC task recovery failed: {error}");
        }
    });
    let quota_factory = Arc::new(QuotaSourceFactory::new(Arc::new(
        ProviderQuotaTruthPort::new(runtime.clone()),
    )));
    let inference = Arc::new(
        RuntimeInferencePort::new(
        runtime.clone(),
        codecs,
        quota_factory,
        execution.clone(),
        storage.clone(),
        resource_store,
        url_fetcher,
        provider_execution.clone(),
        model_health,
        policy_service.clone(),
    )
        .with_events(events.clone()),
    );
    // Finish voice removals a device could not confirm, and drop interrupted
    // registrations, now and every hour.
    let voice_sweeper = inference.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        loop {
            interval.tick().await;
            voice_sweeper.sweep_voices().await;
        }
    });
    let metadata_changes = metadata_events::MetadataChangeObserver::new(
        runtime.clone(),
        inference.clone(),
        policy_service.clone(),
        events.clone(),
    );
    let service = AiccService::new(
        Arc::new(RuntimeAuthorizer::new(directory).with_api_tokens(storage.clone())),
        Arc::new(SystemConfigSettingsStore::new(system_config_url.clone())),
        service_runtime,
        Arc::new(RuntimeProviderValidator::new(
            runtime.clone(),
            storage.clone(),
        )),
        Arc::new(StorageQueryPort::new(storage)),
        policy_service,
        Arc::new(FeedMetadataPort::new(feed.clone(), runtime.clone())),
    )
    .with_execution(execution)
    .with_inference(inference)
    .with_events(events)
    .with_artifact_url_reader(provider_execution);
    serve_service(service, runtime, feed, metadata_changes, provider_events).await
}

/// An SN added as a Provider is asked which AICC serves this Zone, as the
/// Zone's owner; the device token goes with the question to the Zone's own
/// SN only.
fn install_zone_upstream_identity(api_runtime: &buckyos_api::BuckyOSRuntime) {
    let zone = api_runtime
        .get_zone_config()
        .and_then(|config| config.zone_document().ok());
    let (Some(zone), Some(device), Some(key)) = (
        zone,
        api_runtime.device_config.clone(),
        api_runtime.device_private_key.clone(),
    ) else {
        log::warn!("no Zone document or device identity: an SN is not asked which AICC serves this Zone");
        return;
    };
    let owner = zone.owner.clone();
    let sn = zone.sn.clone();
    crate::provider::install_zone_upstream_identity(crate::provider::ZoneUpstreamIdentity::new(
        &owner,
        sn.as_deref(),
        move || {
            buckyos_api::generate_sn_device_credentials(&device, &key, &zone).map(|(_, token)| token)
        },
    ));
}

/// `validate_merged` builds the candidate registry with the inventories the
/// runtime holds now.
struct RuntimeRegistryCheck(std::sync::Weak<RuntimeState>);

#[async_trait]
impl RegistryCheck for RuntimeRegistryCheck {
    async fn check(&self, catalog: Arc<crate::catalog::CatalogSnapshot>) -> Result<(), String> {
        match self.0.upgrade() {
            Some(runtime) => runtime
                .trial_registry(catalog)
                .await
                .map_err(|error| error.to_string()),
            None => Ok(()),
        }
    }
}

/// A verified caller and whom its calls are charged to (PRD §3).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AuthorizedCaller {
    /// The quota user; usage and tenant isolation follow it.
    pub tenant_id: String,
    pub user_id: String,
    /// Trusted business App (AppId, AgentId or `system:<service>`).
    pub app_id: Option<String>,
    pub token: String,
    pub principal: CallerPrincipal,
    /// Set for a caller that came through an API Token or a cross-Zone login
    /// (another AICC, or other software): exact models only, no streaming,
    /// no routing for it (design/aicc/aicc_user_policy.md §8).
    pub external: Option<ExternalVia>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ExternalVia {
    ApiToken { token_id: String },
    /// An account session from a cross-Zone assertion login (target `aicc`).
    CrossZone,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CallerPrincipal {
    /// An account of this Zone: directly, through an App or Agent, or
    /// delegated by a system service. Visibility follows its groups.
    Account {
        user_type: buckyos_api::UserType,
        groups: Vec<String>,
        operator_id: Option<String>,
        /// Raw session target (`app:<instance>` / `system:<service>`).
        caller: String,
        mode: buckyos_api::AiccAttributionMode,
        run_ref: Option<buckyos_api::AiccRunRef>,
    },
    /// A system service or device acting for itself.
    System { caller: String },
    /// A group API Token: an independent user `token:<id>` that follows its
    /// group's policies and has its own Credit account.
    GroupToken {
        token_id: String,
        group_id: String,
        /// The administrator who issued it; its artifacts are kept in that
        /// account's AICC buckets.
        issued_by: String,
    },
}

#[async_trait]
pub(crate) trait ServiceAuthorizer: Send + Sync {
    async fn authorize(
        &self,
        context: &RPCContext,
        action: &'static str,
        resource: &'static str,
    ) -> Result<AuthorizedCaller, RPCErrors>;

    /// Like `authorize`, also for restricted sessions holding the `aicc`
    /// scope (Limited accounts): inference, model lists and own quota.
    async fn authorize_opened(
        &self,
        context: &RPCContext,
        action: &'static str,
        resource: &'static str,
    ) -> Result<AuthorizedCaller, RPCErrors> {
        self.authorize(context, action, resource).await
    }
}

#[derive(Clone, Debug)]
pub(crate) struct StoredSettings {
    pub document: SettingsDocument,
}

#[async_trait]
pub(crate) trait SettingsStore: Send + Sync {
    async fn load(&self, token: &str) -> Result<StoredSettings, RPCErrors>;

    async fn compare_and_swap(
        &self,
        token: &str,
        expected_revision: u64,
        settings: &AiccSettings,
    ) -> Result<u64, RPCErrors>;
}

#[async_trait]
pub(crate) trait PreparedSettingsRuntime: Send {
    fn expected_revision(&self) -> u64;
    fn settings_revision(&self) -> u64;
    async fn publish(self: Box<Self>) -> Result<RuntimeAdminSnapshot, RPCErrors>;
    async fn discard(self: Box<Self>);
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RuntimeAdminSnapshot {
    pub settings_revision: u64,
    pub catalog_revision: u64,
    pub provider_catalog: ProviderCatalogResponse,
    pub protocol_adapters: ProtocolAdapterListResponse,
    pub models: Value,
    pub routing: buckyos_api::AiccRouteOverlay,
    pub routing_command_status: Vec<buckyos_api::AiccRoutingCommandStatus>,
    pub providers: Vec<ProviderInstanceView>,
    pub inventory_revision: String,
    pub provider_health: BTreeMap<String, Value>,
    /// Every exact model as the Provider view lists it, before the caller's
    /// policy and price apply.
    pub provider_view: Vec<ProviderViewEntry>,
}

/// One exact model of the Provider view (`models.list {view: "provider"}`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProviderViewEntry {
    pub provider_profile_id: String,
    pub available: bool,
    pub exact_model: String,
    pub provider_instance_name: String,
    pub provider_model_id: String,
    pub variant: Option<String>,
    pub model_driver_id: String,
    pub origin_model_id: String,
    pub api_types: Vec<buckyos_api::ApiType>,
    pub operations: Vec<buckyos_api::AiccProviderViewOperation>,
    pub capabilities: BTreeMap<String, Value>,
    pub canonical_fields: BTreeMap<String, Value>,
}

/// The Provider profile of another AICC: its models are never listed to,
/// nor executed for, an external caller (no chains, §4.9).
pub(crate) use crate::provider::ZONE_AICC_PROVIDER_PROFILE_ID;

fn provider_view_entries(
    snapshot: &crate::runtime::RuntimeSnapshot,
    codecs: &CodecRegistry,
) -> Vec<ProviderViewEntry> {
    let usable = snapshot
        .settings
        .providers
        .iter()
        .filter(|provider| provider.enabled && !provider.marked_faulty)
        .map(|provider| provider.provider_instance_name.as_str())
        .collect::<BTreeSet<_>>();
    snapshot
        .models
        .model_views()
        .into_iter()
        .map(|model| {
            let mut api_types = Vec::new();
            let mut operations = Vec::new();
            for api_type_name in &model.api_types {
                let Ok(api_type) =
                    serde_json::from_value::<buckyos_api::ApiType>(Value::String(api_type_name.clone()))
                else {
                    continue;
                };
                api_types.push(api_type);
                let modes = model
                    .operations
                    .get(api_type_name)
                    .map(|operation| crate::protocol::BindingRef::parse(operation, &model.protocol_adapter_id))
                    .and_then(|binding| {
                        codecs
                            .operation_descriptor(&binding.protocol_adapter_id, &binding.operation_id, api_type)
                            .ok()?
                            .binding(api_type)
                            .ok()
                            .map(|binding| binding.execution_modes.clone())
                    })
                    .unwrap_or_default();
                operations.push(buckyos_api::AiccProviderViewOperation {
                    api_type,
                    execution_modes: modes
                        .into_iter()
                        .map(|mode| match mode {
                            ExecutionMode::Immediate => buckyos_api::ProtocolExecutionMode::Immediate,
                            ExecutionMode::Stream => buckyos_api::ProtocolExecutionMode::Stream,
                            ExecutionMode::NativeTask => buckyos_api::ProtocolExecutionMode::NativeTask,
                        })
                        .collect(),
                });
            }
            let provider_model_id = match &model.variant {
                Some(variant) => model
                    .provider_model_id
                    .strip_suffix(&format!(":{variant}"))
                    .unwrap_or(&model.provider_model_id)
                    .to_string(),
                None => model.provider_model_id.clone(),
            };
            ProviderViewEntry {
                available: usable.contains(model.provider_instance_name.as_str()),
                provider_profile_id: model.provider_profile_id,
                exact_model: model.exact_model,
                provider_instance_name: model.provider_instance_name,
                provider_model_id,
                variant: model.variant,
                model_driver_id: model.model_driver_id,
                origin_model_id: model.origin_model_id,
                api_types,
                operations,
                capabilities: model.capabilities,
                canonical_fields: model
                    .canonical_fields
                    .iter()
                    .filter_map(|(path, mapping)| {
                        serde_json::to_value(mapping).ok().map(|value| (path.clone(), value))
                    })
                    .collect(),
            }
        })
        .collect()
}

#[async_trait]
pub(crate) trait ServiceRuntime: Send + Sync {
    async fn capture(&self) -> Result<RuntimeAdminSnapshot, RPCErrors>;
    /// The revision of the settings the runtime runs.
    async fn settings_revision(&self) -> Result<u64, RPCErrors> {
        Ok(self.capture().await?.settings_revision)
    }
    async fn preview_provider_rules(&self, request: ProviderRulesPreviewRequest) -> Result<ProviderRulesPreviewResponse, RPCErrors>;
    async fn prepare_settings(
        &self,
        settings: SettingsDocument,
    ) -> Result<Box<dyn PreparedSettingsRuntime>, RPCErrors>;
    async fn refresh_provider(
        &self,
        provider_instance_name: &str,
    ) -> Result<RuntimeAdminSnapshot, RPCErrors>;
}

#[async_trait]
pub(crate) trait InferencePort: Send + Sync {
    async fn resolve_route(
        &self,
        caller: &AuthorizedCaller,
        request: RouteResolveRequest,
    ) -> Result<RouteResolveResponse, RPCErrors>;

    async fn preview_routes(
        &self,
        caller: &AuthorizedCaller,
        request: buckyos_api::RoutingPreviewRequest,
    ) -> Result<buckyos_api::RoutingPreviewResponse, RPCErrors>;

    async fn invoke(&self, caller: &AuthorizedCaller, call: AiccCall) -> Result<Value, RPCErrors>;

    async fn voice_create(
        &self,
        _caller: &AuthorizedCaller,
        _request: buckyos_api::AudioVoiceCreateRequest,
    ) -> Result<buckyos_api::AudioVoiceInfo, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            buckyos_api::ai_methods::AUDIO_VOICE_CREATE.to_string(),
        ))
    }

    async fn voice_list(
        &self,
        _caller: &AuthorizedCaller,
    ) -> Result<buckyos_api::AudioVoiceListResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            buckyos_api::ai_methods::AUDIO_VOICE_LIST.to_string(),
        ))
    }

    async fn voice_delete(
        &self,
        _caller: &AuthorizedCaller,
        _voice_ref: &str,
    ) -> Result<buckyos_api::AudioVoiceDeleteResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            buckyos_api::ai_methods::AUDIO_VOICE_DELETE.to_string(),
        ))
    }

    /// `routing.usecases`, writes of the caller's own layer and groups,
    /// `routing.groups.*` and `routing.bindings.*`.
    async fn usecase_rpc(
        &self,
        _caller: &AuthorizedCaller,
        method: &str,
        _params: Value,
    ) -> Result<Value, RPCErrors> {
        Err(RPCErrors::UnknownMethod(method.to_string()))
    }

    async fn validate_usecase_route(
        &self,
        _caller: &AuthorizedCaller,
        _zone: bool,
        _usecase: &str,
        _route: &buckyos_api::AiccUsecaseRoute,
    ) -> Result<(), RPCErrors> {
        Ok(())
    }

    /// Check a zone-layer change of a usecase's scheduler profile.
    async fn validate_usecase_profile(
        &self,
        _request: &buckyos_api::RoutingUsecaseSetRequest,
    ) -> Result<(), RPCErrors> {
        Ok(())
    }

    /// An administrator changed the Provider: forget its observed failures.
    fn provider_changed(&self, _provider_instance_name: &str) {}

    /// The usecase table before and after a Provider is added.
    async fn coverage_preview(
        &self,
        _caller: &AuthorizedCaller,
        _added: &crate::model::ProviderInventory,
    ) -> Result<Vec<buckyos_api::UsecaseCoverageChange>, RPCErrors> {
        Ok(Vec::new())
    }
}

#[derive(Clone)]
struct InferenceRouteInput {
    trace_id: Option<String>,
    request_id: Option<String>,
    model: String,
    api_type: buckyos_api::ApiType,
    requirements: buckyos_api::ModelRequirement,
    disable: buckyos_api::ModelDisable,
    policy: Option<buckyos_api::RoutePolicy>,
    route_group: Option<String>,
    estimated_input_tokens: Option<u64>,
    estimated_output_tokens: Option<u64>,
    /// Measured clip lengths; empty until materials are prepared.
    video_clips: crate::video::ClipSummary,
}

struct RoutedInference {
    snapshot: Arc<crate::runtime::RuntimeSnapshot>,
    /// The personal voice the route is pinned to.
    voice: Option<crate::storage::VoiceRecord>,
    decision: RouteDecision,
    /// What the usecase's "when unavailable" policy needs.
    context: Arc<inference::RouteContext>,
    trace_id: String,
    request_id: String,
}

pub(crate) struct AiccService {
    authorizer: Arc<dyn ServiceAuthorizer>,
    settings: Arc<dyn SettingsStore>,
    runtime: Arc<dyn ServiceRuntime>,
    validator: Arc<dyn ProviderValidator>,
    usage: Arc<dyn UsageQueryPort>,
    policy: Arc<dyn PolicyPort>,
    metadata: Arc<dyn DriverMetadataPort>,
    execution: Option<Arc<ExecutionEngine>>,
    inference: Option<Arc<dyn InferencePort>>,
    artifact_url_reader: Option<Arc<RuntimeProviderExecutionPort>>,
    events: Arc<AiccEventLog>,
    settings_mutation: Mutex<()>,
}

impl AiccService {
    pub(crate) fn new(
        authorizer: Arc<dyn ServiceAuthorizer>,
        settings: Arc<dyn SettingsStore>,
        runtime: Arc<dyn ServiceRuntime>,
        validator: Arc<dyn ProviderValidator>,
        usage: Arc<dyn UsageQueryPort>,
        policy: Arc<dyn PolicyPort>,
        metadata: Arc<dyn DriverMetadataPort>,
    ) -> Self {
        Self {
            authorizer,
            settings,
            runtime,
            validator,
            usage,
            policy,
            metadata,
            execution: None,
            inference: None,
            artifact_url_reader: None,
            events: Arc::new(AiccEventLog::default()),
            settings_mutation: Mutex::new(()),
        }
    }

    pub(crate) fn with_events(mut self, events: Arc<AiccEventLog>) -> Self {
        self.events = events;
        self
    }

    pub(crate) fn with_execution(mut self, execution: Arc<ExecutionEngine>) -> Self {
        self.execution = Some(execution);
        self
    }

    pub(crate) fn with_inference(mut self, inference: Arc<dyn InferencePort>) -> Self {
        self.inference = Some(inference);
        self
    }

    pub(crate) fn with_artifact_url_reader(
        mut self,
        artifact_url_reader: Arc<RuntimeProviderExecutionPort>,
    ) -> Self {
        self.artifact_url_reader = Some(artifact_url_reader);
        self
    }

    async fn open_artifact_url_reader(
        &self,
        url: &str,
        artifact_id: Option<&str>,
        context: RPCContext,
    ) -> Result<crate::protocol::ArtifactUrlReader, AiccError> {
        let caller = self
            .authorize_opened(&context, "read", RESOURCE_INFO)
            .await
            .map_err(|_| {
                AiccError::new(AiccErrorCode::PolicyDenied, "artifact access is denied")
            })?;
        let reader = self.artifact_url_reader.as_ref().ok_or_else(|| {
            AiccError::new(
                AiccErrorCode::InternalError,
                "artifact URL reader is unavailable",
            )
        })?;
        reader
            .open_artifact_url_reader(&caller.tenant_id, &caller.user_id, url, artifact_id)
            .await
    }

    async fn open_artifact_object(
        &self,
        obj_id: &str,
        context: RPCContext,
    ) -> Result<crate::protocol::ArtifactUrlReader, AiccError> {
        let caller = self
            .authorize_opened(&context, "read", RESOURCE_INFO)
            .await
            .map_err(|error| {
                AiccError::from_krpc_error(&error).unwrap_or_else(|| {
                    AiccError::new(AiccErrorCode::PolicyDenied, "artifact access is denied")
                })
            })?;
        let reader = self.artifact_url_reader.as_ref().ok_or_else(|| {
            AiccError::new(
                AiccErrorCode::InternalError,
                "artifact reader is unavailable",
            )
        })?;
        reader
            .open_artifact_object(&caller.tenant_id, &caller.user_id, obj_id)
            .await
    }

    async fn video_task_record(
        &self,
        task_id: &str,
        context: RPCContext,
    ) -> Result<Option<crate::protocol_server::VideoTask>, RPCErrors> {
        let caller = self.authorize_opened(&context, "read", RESOURCE_INFO).await?;
        let execution = self.execution.as_ref().ok_or_else(|| {
            inference_error(AiccErrorCode::InternalError, "the execution engine is unavailable")
        })?;
        let Some(record) = execution
            .task_record(&caller.tenant_id, task_id)
            .await
            .map_err(|error| error.to_krpc_error())?
        else {
            return Ok(None);
        };
        video_task_from_record(record, &caller.user_id)
    }

    async fn authorize(
        &self,
        context: &RPCContext,
        action: &'static str,
        resource: &'static str,
    ) -> Result<AuthorizedCaller, RPCErrors> {
        self.authorizer.authorize(context, action, resource).await
    }

    async fn authorize_opened(
        &self,
        context: &RPCContext,
        action: &'static str,
        resource: &'static str,
    ) -> Result<AuthorizedCaller, RPCErrors> {
        let caller = self
            .authorizer
            .authorize_opened(context, action, resource)
            .await?;
        self.policy.check_provider_access(&caller).await?;
        Ok(caller)
    }

    async fn access(
        &self,
        caller: &AuthorizedCaller,
        snapshot: &RuntimeAdminSnapshot,
    ) -> Result<crate::policy::Access, RPCErrors> {
        self.policy.access(caller, &admin_inventory(snapshot)).await
    }

    async fn invoke_typed<R>(
        &self,
        caller: &AuthorizedCaller,
        call: AiccCall,
    ) -> Result<R, RPCErrors>
    where
        R: DeserializeOwned,
    {
        if caller.is_external() {
            external_call_allowed(&call)?;
        }
        let inference = self.inference.as_ref().ok_or_else(|| {
            inference_error(
                AiccErrorCode::InternalError,
                "inference runtime is unavailable",
            )
        })?;
        let response = inference.invoke(caller, call).await?;
        serde_json::from_value(response).map_err(|error| {
            inference_error(
                AiccErrorCode::InternalError,
                format!("canonical inference response is invalid: {error}"),
            )
        })
    }

    /// Loads the stored settings into the runtime and answers their
    /// revision. With `only_changed`, nothing is loaded (`None`) while the
    /// runtime already runs the stored revision: what this service writes it
    /// loads itself, another writer (the scheduler keeps the managed SN
    /// Provider current) is found by asking.
    pub(crate) async fn load_stored_settings(
        &self,
        token: &str,
        only_changed: bool,
    ) -> Result<Option<u64>, RPCErrors> {
        let _guard = self.settings_mutation.lock().await;
        let current = self.settings.load(token).await?;
        if only_changed && self.runtime.settings_revision().await? == current.document.revision {
            return Ok(None);
        }
        let prepared = self
            .runtime
            .prepare_settings(current.document.clone())
            .await?;
        if prepared.settings_revision() != current.document.revision {
            prepared.discard().await;
            return Err(RPCErrors::ReasonError(
                "runtime prepared a different settings revision".to_string(),
            ));
        }
        Ok(Some(prepared.publish().await?.settings_revision))
    }

    async fn mutate_settings<F>(
        &self,
        caller: &AuthorizedCaller,
        requested_revision: Option<u64>,
        mutate: F,
    ) -> Result<RuntimeAdminSnapshot, RPCErrors>
    where
        F: FnOnce(&mut AiccSettings) -> Result<(), RPCErrors> + Send,
    {
        let _guard = self.settings_mutation.lock().await;
        let current = self.settings.load(&caller.token).await?;
        if requested_revision.is_some_and(|revision| revision != current.document.revision) {
            return Err(conflict_error(
                requested_revision.unwrap(),
                current.document.revision,
            ));
        }
        let mut next = current.document.settings.as_ref().clone();
        mutate(&mut next)?;
        let candidate_revision = current.document.revision.saturating_add(1);
        let candidate =
            SettingsDocument::new(candidate_revision, next.clone()).map_err(to_rpc_error)?;
        let prepared = self.runtime.prepare_settings(candidate).await?;
        if prepared.expected_revision() != current.document.revision
            || prepared.settings_revision() != candidate_revision
        {
            prepared.discard().await;
            return Err(RPCErrors::ReasonError(
                "runtime settings revision changed while preparing candidate".to_string(),
            ));
        }
        let persisted_revision = match self
            .settings
            .compare_and_swap(&caller.token, current.document.revision, &next)
            .await
        {
            Ok(revision) if revision == candidate_revision => revision,
            Ok(revision) => {
                prepared.discard().await;
                return Err(RPCErrors::ReasonError(format!(
                    "system-config returned unexpected settings revision {revision}"
                )));
            }
            Err(error) => {
                prepared.discard().await;
                return Err(error);
            }
        };
        let snapshot = prepared.publish().await?;
        if snapshot.settings_revision != persisted_revision {
            return Err(RPCErrors::ReasonError(
                "published runtime revision does not match persisted settings".to_string(),
            ));
        }
        Ok(snapshot)
    }
}

/// Refusal of a method an external caller may not use (§4.2).
pub(crate) fn external_refused(what: &str) -> RPCErrors {
    identity::aicc_rpc_error(
        AiccErrorCode::PolicyDenied,
        format!("{what} is not available through an API key or a cross-Zone login"),
    )
}

/// An external caller calls exact models only and never streams: a
/// Provider never routes (§4.2, Q7, Q8).
pub(crate) fn external_call_allowed(call: &AiccCall) -> Result<(), RPCErrors> {
    if matches!(
        call,
        AiccCall::RouteResolve(_)
            | AiccCall::HelperLlmChat(_)
            | AiccCall::HelperTextToImage(_)
            | AiccCall::HelperVideoGenerate(_)
    ) {
        return Err(external_refused(&format!(
            "{} (routing by usecase); call an exact model",
            call.method()
        )));
    }
    if call.execution_mode() == buckyos_api::AiccExecutionMode::Stream {
        return Err(identity::aicc_rpc_error(
            AiccErrorCode::UnsupportedExecutionMode,
            "AICC does not stream to an API key or a cross-Zone login",
        ));
    }
    Ok(())
}

fn admin_inventory(snapshot: &RuntimeAdminSnapshot) -> crate::policy::Inventory {
    crate::policy::Inventory::from_views(
        snapshot
            .providers
            .iter()
            .map(|provider| (provider.provider_instance_name.clone(), provider.enabled)),
        &snapshot.models,
    )
}

const RESTRICTED_RESOURCE: &str = "restricted";

/// Replace exact models and Provider instances the viewer may not see
/// (§3.4: Usage, Trace and errors must not disclose hidden resources) and
/// drop list items describing them.
fn redact_hidden(
    value: &mut Value,
    access: &crate::policy::Access,
    inventory: &crate::policy::Inventory,
) {
    let hidden = |text: &str| {
        (text.contains('@') && inventory.contains_model(text) && !access.allows_model(text))
            || (inventory.providers.contains_key(text) && !access.allows_provider(text))
    };
    match value {
        Value::String(text) if hidden(text) => *text = RESTRICTED_RESOURCE.to_string(),
        Value::Array(items) => {
            items.retain(|item| {
                !item
                    .get("exact_model")
                    .and_then(Value::as_str)
                    .is_some_and(|model| hidden(model))
            });
            for item in items {
                redact_hidden(item, access, inventory);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                redact_hidden(item, access, inventory);
            }
        }
        _ => {}
    }
}

fn validate_request(request: &ProviderAddRequest) -> ProviderValidateRequest {
    ProviderValidateRequest {
        provider_instance_name: Some(request.provider_instance_name.clone()),
        provider_type: request.provider_type.clone(),
        provider_profile_id: request.provider_profile_id.clone(),
        protocol_adapters: request.protocol_adapters.clone(),
        base_url: request.base_url.clone(),
        operation_base_urls: request.operation_base_urls.clone(),
        credentials: request.credentials.clone(),
        region: request.region.clone(),
        workspace: request.workspace.clone(),
        account: request.account.clone(),
        provider_rules_id: request.provider_rules_id.clone(),
        auth: request.auth.clone(),
        discovery: request.discovery.clone(),
        instance_rules: request.instance_rules.clone(),
        timeout_ms: request.timeout_ms,
        auto_sync_models: request.auto_sync_models,
    }
}

fn validate_settings_provider(provider: &ProviderSettings) -> ProviderValidateRequest {
    ProviderValidateRequest {
        provider_instance_name: Some(provider.provider_instance_name.clone()),
        provider_type: provider.provider_type.clone(),
        provider_profile_id: provider.provider_profile_id.clone(),
        protocol_adapters: provider.protocol_adapters.clone(),
        base_url: provider.base_url.clone(),
        operation_base_urls: provider.operation_base_urls.clone(),
        credentials: provider.credentials.clone(),
        region: provider.region.clone(),
        workspace: provider.workspace.clone(),
        account: provider.account.clone(),
        provider_rules_id: provider.provider_rules_id.clone(),
        auth: provider.auth.clone(),
        discovery: provider.discovery.clone(),
        instance_rules: provider.instance_rules.clone(),
        timeout_ms: provider.timeout_ms,
        auto_sync_models: provider.auto_sync_models,
    }
}

fn provider_from_add(request: ProviderAddRequest) -> Result<ProviderSettings, RPCErrors> {
    // Only the Zone's own SN login is managed by the system; another AICC
    // signed in to across Zones is an ordinary Provider the admin may delete.
    let dynamic_login = request.provider_profile_id != ZONE_AICC_PROVIDER_PROFILE_ID
        && request
            .auth
            .as_ref()
            .is_some_and(|auth| matches!(auth, ProviderAuthSettings::DynamicLogin { .. }));
    Ok(ProviderSettings {
        provider_instance_name: request.provider_instance_name,
        provider_type: request.provider_type,
        provider_profile_id: request.provider_profile_id,
        protocol_adapters: request.protocol_adapters,
        base_url: request.base_url,
        operation_base_urls: request.operation_base_urls,
        credentials: request.credentials,
        enabled: true,
        region: request.region,
        workspace: request.workspace,
        account: request.account,
        provider_rules_id: request.provider_rules_id,
        auth: request.auth,
        discovery: request.discovery,
        instance_rules: request.instance_rules,
        timeout_ms: request.timeout_ms,
        auto_sync_models: request.auto_sync_models,
        lifecycle: ProviderLifecyclePolicy {
            non_deletable: dynamic_login,
        },
        marked_faulty: false,
    })
}

fn apply_provider_update(provider: &mut ProviderSettings, request: ProviderUpdateRequest) {
    if let Some(rules) = request.provider_rules_id {
        provider.provider_rules_id = (!rules.trim().is_empty()).then_some(rules);
    }
    if let Some(enabled) = request.enabled {
        provider.enabled = enabled;
    }
    if let Some(base_url) = request.base_url {
        provider.base_url = base_url;
    }
    if let Some(operation_base_urls) = request.operation_base_urls {
        provider.operation_base_urls = operation_base_urls;
    }
    if let Some(credential) = request.credential {
        provider.credentials = credential;
    }
    if let Some(profile) = request.provider_profile_id {
        provider.provider_profile_id = profile;
    }
    if let Some(discovery) = request.discovery {
        provider.discovery = Some(discovery);
    }
    if let Some(rules) = request.instance_rules {
        provider.instance_rules = Some(rules);
    }
    if let Some(marked_faulty) = request.marked_faulty {
        provider.marked_faulty = marked_faulty;
    }
}

fn reload_result(snapshot: &RuntimeAdminSnapshot) -> ProviderReloadResult {
    ProviderReloadResult {
        ok: true,
        providers_registered: snapshot.providers.len() as u64,
    }
}

fn conflict_error(expected: u64, actual: u64) -> RPCErrors {
    AiccError::settings_revision_conflict(expected, actual).to_krpc_error()
}

fn invalid_request(message: &'static str) -> RPCErrors {
    AiccError::new(buckyos_api::AiccErrorCode::InvalidRequest, message).to_krpc_error()
}

fn is_non_deletable_dynamic_login_provider(provider: &ProviderSettings) -> bool {
    if !provider.lifecycle.non_deletable {
        return false;
    }
    provider
        .auth
        .as_ref()
        .is_some_and(|auth| matches!(auth, ProviderAuthSettings::DynamicLogin { .. }))
}

fn to_rpc_error(error: impl std::fmt::Display) -> RPCErrors {
    RPCErrors::ReasonError(error.to_string())
}

fn task_manager_error(
    operation: impl std::fmt::Display,
    error: RPCErrors,
) -> buckyos_api::AiccError {
    let diagnostic = error.to_string();
    if diagnostic.contains(buckyos_api::TASK_ERR_IDEMPOTENCY_CONFLICT) {
        return buckyos_api::AiccError::new(
            buckyos_api::AiccErrorCode::IdempotencyConflict,
            "idempotency key was already used with a different canonical request body",
        );
    }
    log::warn!(
        "TaskMgr operation failed for AICC runner: operation=\"{}\" error=\"{}\"",
        operation,
        error
    );
    if diagnostic.contains("413 Payload Too Large") {
        return buckyos_api::AiccError::new(
            buckyos_api::AiccErrorCode::InternalError,
            "TaskMgr rejected an oversized AICC result",
        );
    }
    let retriable = matches!(&error, RPCErrors::S2sTransientError(_))
        || diagnostic.contains("error sending request")
        || diagnostic.contains("timed out")
        || diagnostic.contains("connection")
        || diagnostic.contains("rpc call error: 502")
        || diagnostic.contains("rpc call error: 503")
        || diagnostic.contains("rpc call error: 504");
    let mut mapped = buckyos_api::AiccError::new(
        buckyos_api::AiccErrorCode::InternalError,
        if retriable {
            "TaskMgr is temporarily unavailable"
        } else {
            "TaskMgr operation failed"
        },
    );
    mapped.retriable = retriable;
    mapped
}

fn replace_resource_ref_value(
    value: &mut Value,
    old: &buckyos_api::ResourceRef,
    new: &buckyos_api::ResourceRef,
) -> Result<(), ProtocolError> {
    let old = serde_json::to_value(old).map_err(|_| {
        ProtocolError::invalid_configuration("inline artifact resource could not be serialized")
    })?;
    let new = serde_json::to_value(new).map_err(|_| {
        ProtocolError::invalid_configuration("inline artifact resource could not be serialized")
    })?;
    replace_json_value(value, &old, &new);
    Ok(())
}

/// `extra.materialized_artifacts[]`: each stored artifact by object id, with
/// the `obj://bucket/...` binding that retains it.
fn append_materialized_artifact_metadata(value: &mut Value, artifact: &buckyos_api::AiArtifact) {
    let buckyos_api::ResourceRef::NamedObject { obj_id } = &artifact.resource else {
        return;
    };
    let bucket_ref = artifact
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("bucket_ref"))
        .cloned()
        .unwrap_or(Value::Null);
    let Some(root) = value.as_object_mut() else {
        return;
    };
    let extra = root
        .entry("extra".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(extra) = extra.as_object_mut() else {
        return;
    };
    let materialized = extra
        .entry("materialized_artifacts".to_owned())
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(materialized) = materialized.as_array_mut() else {
        return;
    };
    materialized.push(json!({
        "obj_id": obj_id.to_string(),
        "name": artifact.name,
        "mime": artifact.mime,
        "bucket_ref": bucket_ref,
    }));
}

fn collect_inline_base64_resource_refs(value: &Value, found: &mut Vec<buckyos_api::ResourceRef>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_inline_base64_resource_refs(item, found);
            }
        }
        Value::Object(object) => {
            if object.get("kind").and_then(Value::as_str) == Some("base64") {
                if let Ok(resource @ buckyos_api::ResourceRef::Base64 { .. }) =
                    serde_json::from_value::<buckyos_api::ResourceRef>(Value::Object(
                        object.clone(),
                    ))
                {
                    if !found.contains(&resource) {
                        found.push(resource);
                    }
                    return;
                }
            }
            for item in object.values() {
                collect_inline_base64_resource_refs(item, found);
            }
        }
        _ => {}
    }
}

fn collect_inline_base64_payloads(value: &Value, found: &mut Vec<String>) {
    let mut resources = Vec::new();
    collect_inline_base64_resource_refs(value, &mut resources);
    for resource in resources {
        if let buckyos_api::ResourceRef::Base64 { data_base64, .. } = resource {
            if !found.contains(&data_base64) {
                found.push(data_base64);
            }
        }
    }
}

fn contains_materialized_payload(value: &Value, payload: &str) -> bool {
    match value {
        Value::String(text) => {
            text == payload
                || text
                    .strip_prefix("data:")
                    .and_then(|value| value.split_once(";base64,"))
                    .is_some_and(|(_, encoded)| encoded == payload)
        }
        Value::Array(items) => items
            .iter()
            .any(|item| contains_materialized_payload(item, payload)),
        Value::Object(object) => object
            .values()
            .any(|item| contains_materialized_payload(item, payload)),
        _ => false,
    }
}

fn assert_materialized_output_has_no_inline_payloads(
    output: &ProtocolOutput,
    materialized_payloads: &[String],
) -> Result<(), ProtocolError> {
    let mut remaining = Vec::new();
    collect_inline_base64_resource_refs(&output.value, &mut remaining);
    if !remaining.is_empty()
        || output
            .artifacts
            .iter()
            .any(|artifact| matches!(artifact.resource, ResourceRef::Base64 { .. }))
    {
        return Err(ProtocolError::invalid_response(
            "provider output contains an unmaterialized inline artifact",
        ));
    }
    if materialized_payloads.iter().any(|payload| {
        contains_materialized_payload(&output.value, payload)
            || output.artifacts.iter().any(|artifact| {
                serde_json::to_value(artifact)
                    .is_ok_and(|value| contains_materialized_payload(&value, payload))
            })
    }) {
        return Err(ProtocolError::invalid_response(
            "provider output retained an inline artifact payload outside ResourceRef",
        ));
    }
    Ok(())
}

fn replace_json_value(value: &mut Value, old: &Value, new: &Value) {
    if value == old {
        *value = new.clone();
        return;
    }
    match value {
        Value::Array(items) => {
            for item in items {
                replace_json_value(item, old, new);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                replace_json_value(item, old, new);
            }
        }
        _ => {}
    }
}

fn resolved_provider_model_rules(
    catalog: &CatalogSnapshot,
    settings: &ProviderSettings,
    effective_id: Option<&str>,
    inventory: Option<&crate::provider::ProviderInventorySnapshot>,
    ids: &BTreeSet<String>,
) -> BTreeMap<String, Value> {
    let models_by_id = inventory
        .into_iter()
        .flat_map(|inventory| inventory.models.iter())
        .map(|model| (model.provider_model_id.as_str(), model))
        .collect::<BTreeMap<_, _>>();
    ids.iter()
        .map(|id| {
            let model = models_by_id.get(id.as_str()).copied();
            let override_target = settings
                .instance_rules
                .as_ref()
                .and_then(|rules| rules.model_driver_overrides.get(id));
            let identity = override_target
                .and_then(|target| target.split_once('/'))
                .map(|(driver, model)| crate::catalog::ModelIdentity {
                    model_driver_id: driver.into(),
                    model_id: model.into(),
                })
                .or_else(|| {
                    model.map(|model| crate::catalog::ModelIdentity {
                        model_driver_id: model.model_driver_id.clone(),
                        model_id: model.origin_model_id.clone(),
                    })
                })
                .or_else(|| {
                    effective_id
                        .and_then(|rules| catalog.provider_model_identity_override(rules, id))
                        .and_then(Result::ok)
                })
                .or_else(|| catalog.match_model(id).ok());
            let mut context =
                crate::matching::MatchContext::from([("provider_model_id".into(), json!(id))]);
            for (name, value) in [
                ("region", &settings.region),
                ("workspace", &settings.workspace),
                ("account", &settings.account),
            ] {
                if let Some(value) = value {
                    context.insert(name.into(), json!(value));
                }
            }
            if let Some(value) = settings
                .instance_rules
                .as_ref()
                .and_then(|rules| rules.policy_region.as_ref())
            {
                context.insert("policy_region".into(), json!(value));
            }
            if let Some(identity) = &identity {
                context.insert("origin_model_id".into(), json!(identity.model_id));
                context.insert("model_driver_id".into(), json!(identity.model_driver_id));
            }
            let variants = if let Some(model) = model {
                model.variant_rules.iter().collect::<Vec<_>>()
            } else {
                identity
                    .as_ref()
                    .and_then(|identity| {
                        effective_id.and_then(|rules| {
                            catalog
                                .executable_variants(
                                    rules,
                                    &identity.model_driver_id,
                                    &identity.model_id,
                                    &context,
                                )
                                .ok()
                        })
                    })
                    .unwrap_or_default()
            };
            let rule = effective_id.and_then(|rules| {
                catalog
                    .resolve_provider_rule(rules, id, &context)
                    .ok()
                    .flatten()
            });
            let pricing = model.and_then(|model| model.pricing.as_ref().map(|pricing| &pricing.value));
            let operations = model
                .map(|model| &model.operations)
                .or_else(|| rule.as_ref().map(|rule| &rule.action.operations));
            let mut action = rule
                .as_ref()
                .and_then(|rule| serde_json::to_value(&rule.action).ok());
            let model_metadata = identity.as_ref().and_then(|identity| {
                let resolved = catalog
                    .resolve_model(&identity.model_driver_id, &identity.model_id)
                    .ok()?;
                let mut metadata = serde_json::to_value(resolved.semantics).ok()?;
                let direct_only = catalog
                    .llm_model(&identity.model_driver_id, &identity.model_id)
                    .is_some_and(|llm| {
                        llm.semantics.spec_bindings().any(|(spec, _, _)| {
                            catalog
                                .model_driver(&identity.model_driver_id)
                                .is_some_and(|driver| {
                                    driver
                                        .specs
                                        .iter()
                                        .any(|item| item.id == spec && item.direct_only)
                                })
                        })
                    });
                metadata["direct_only"] = json!(direct_only);
                Some(metadata)
            });
            if let Some(api_types) = model_metadata
                .as_ref()
                .and_then(|metadata| metadata.get("api_types"))
                .and_then(Value::as_array)
            {
                if let Some(operations) = action
                    .as_mut()
                    .and_then(|action| action.get_mut("operations"))
                    .and_then(Value::as_object_mut)
                {
                    operations.retain(|api_type, _| {
                        api_types
                            .iter()
                            .any(|supported| supported.as_str() == Some(api_type.as_str()))
                    });
                }
            }
            (
                id.clone(),
                json!({
                    "rule": action,
                    "operations": operations,
                    "variants": variants,
                    "pricing": pricing,
                    "model_driver": identity.as_ref().map(|identity| &identity.model_driver_id),
                    "origin_model_id": identity.as_ref().map(|identity| &identity.model_id),
                    "model_metadata": model_metadata,
                }),
            )
        })
        .collect()
}


fn runtime_admin_snapshot(
    snapshot: &crate::runtime::RuntimeSnapshot,
    codecs: &CodecRegistry,
) -> RuntimeAdminSnapshot {
    let provider_view = provider_view_entries(snapshot, codecs);
    let provider_costs = crate::policy::provider_costs(snapshot);
    let providers = snapshot
        .settings
        .providers
        .iter()
        .map(|settings| {
            let runtime = settings
                .enabled
                .then(|| snapshot.providers.get(&settings.provider_instance_name))
                .flatten();
            let configured_auth = settings.auth.as_ref().map(provider_auth_config);
            let default_credential_kind = runtime
                .map(|provider| provider.profile.credential.kind.as_str().to_string())
                .or_else(|| {
                    snapshot
                        .catalog
                        .resolve_provider_configuration(&settings.provider_profile_id)
                        .ok()
                        .map(|configuration| {
                            provider_credential_kind_name(configuration.credential.kind).to_string()
                        })
                });
            let auth = match configured_auth {
                Some(ProviderAuthConfig::ApiKey {
                    credential_kind, ..
                }) => ProviderInstanceAuthView {
                    mode: Some(ProviderInstanceAuthMode::ApiKey),
                    credential_kind: credential_kind
                        .map(|kind| kind.as_str().to_string())
                        .or(default_credential_kind),
                    configured: provider_credentials_configured(&settings.credentials),
                },
                Some(ProviderAuthConfig::DynamicLogin { .. }) => ProviderInstanceAuthView {
                    mode: Some(ProviderInstanceAuthMode::DynamicLogin),
                    credential_kind: None,
                    configured: provider_credentials_configured(&settings.credentials),
                },
                None => ProviderInstanceAuthView {
                    mode: Some(ProviderInstanceAuthMode::ApiKey),
                    credential_kind: default_credential_kind,
                    configured: provider_credentials_configured(&settings.credentials),
                },
            };
            let (inventory, health) = if !settings.enabled {
                (
                    ProviderInstanceInventoryView {
                        filtered_capabilities: Vec::new(),
                        unmatched_models: Vec::new(),
                        unavailable_presets: Vec::new(),
                        unpriced_models: Vec::new(),
                        state: ProviderInstanceInventoryState::Disabled,
                        revision: None,
                        model_count: 0,
                        updated_at_ms: None,
                    },
                    ProviderInstanceHealthView {
                        state: ProviderInstanceHealthState::Disabled,
                        checked_at_ms: None,
                    },
                )
            } else if let Some(runtime) = runtime {
                (
                    ProviderInstanceInventoryView {
                        filtered_capabilities: runtime.inventory.filtered_capabilities.clone(),
                        unmatched_models: runtime
                            .inventory
                            .unmatched_models
                            .iter()
                            .map(|item| serde_json::to_value(item).expect("diagnostic serializes"))
                            .collect(),
                        unavailable_presets: runtime
                            .inventory
                            .unavailable_presets
                            .iter()
                            .map(|item| serde_json::to_value(item).expect("diagnostic serializes"))
                            .collect(),
                        unpriced_models: runtime
                            .inventory
                            .models
                            .iter()
                            .filter(|model| model.pricing.is_none())
                            .map(|model| model.provider_model_id.clone())
                            .collect(),
                        state: ProviderInstanceInventoryState::Loaded,
                        revision: runtime.inventory.inventory_revision.clone(),
                        model_count: runtime.inventory.models.len() as u64,
                        updated_at_ms: Some(runtime.inventory.discovered_at_ms),
                    },
                    ProviderInstanceHealthView {
                        state: provider_health_state(runtime.inventory.health),
                        checked_at_ms: Some(runtime.inventory.discovered_at_ms),
                    },
                )
            } else {
                (
                    ProviderInstanceInventoryView {
                        filtered_capabilities: Vec::new(),
                        unmatched_models: Vec::new(),
                        unavailable_presets: snapshot.provider_metadata
                            .get(&settings.provider_instance_name)
                            .and_then(|state| state.last_error.as_ref())
                            .map(|error| vec![json!({"reason": "provider_configuration_error", "message": error})])
                            .unwrap_or_default(),
                        unpriced_models: Vec::new(),
                        state: ProviderInstanceInventoryState::NotLoaded,
                        revision: None,
                        model_count: 0,
                        updated_at_ms: None,
                    },
                    ProviderInstanceHealthView {
                        state: ProviderInstanceHealthState::NotLoaded,
                        checked_at_ms: None,
                    },
                )
            };
            let rules_catalog = (settings.provider_profile_id == "custom").then(|| {
                settings.instance_rules.as_ref().and_then(|rules| rules.catalog.clone())
                    .or_else(|| settings.provider_rules_id.as_deref()
                        .and_then(|id| snapshot.catalog.provider_rules(id))
                        .and_then(|rules| serde_json::to_value(rules).ok()))
            }).flatten();
            let resolved_model_rules = runtime.filter(|_| settings.provider_profile_id == "custom")
                .map(|provider| resolved_provider_model_rules(
                    &snapshot.catalog, settings, provider.config.provider_rules_id.as_deref(),
                    Some(&provider.inventory), &provider.inventory.discovered_model_ids,
                )).unwrap_or_default();
            ProviderInstanceView {
                resolved_model_rules,
                discovered_model_ids: runtime.map(|provider| provider.inventory.discovered_model_ids.clone()).unwrap_or_default(),
                rules_catalog,
                provider_rules_id: settings.provider_rules_id.clone(),
                instance_rules: settings.instance_rules.clone(),
                provider_instance_name: settings.provider_instance_name.clone(),
                provider_type: settings.provider_type.clone(),
                provider_profile_id: settings.provider_profile_id.clone(),
                protocol_adapter_id: settings
                    .protocol_adapters
                    .first()
                    .map(|client| client.id.clone())
                    .or_else(|| {
                        snapshot
                            .catalog
                            .known_provider(&settings.provider_profile_id)
                            .map(|provider| provider.protocol_adapter_id.clone())
                    })
                    .unwrap_or_default(),
                protocol_adapters: settings.protocol_adapters.clone(),
                base_url: settings.base_url.clone(),
                operation_base_urls: settings.operation_base_urls.clone(),
                enabled: settings.enabled,
                marked_faulty: settings.marked_faulty,
                upstream: runtime.and_then(|provider| provider.upstream_status()),
                auth,
                inventory,
                health,
            }
        })
        .collect::<Vec<_>>();
    let inventory_revision = format!("{}:{}", snapshot.generation, snapshot.metadata_target_seq);
    let provider_health = snapshot
        .models
        .model_views()
        .into_iter()
        .filter_map(|model| {
            let provider = snapshot.providers.get(&model.provider_instance_name)?;
            Some((
                model.exact_model.clone(),
                json!({
                    "state": provider.inventory.health,
                    "provider_instance_name": model.provider_instance_name,
                    "inventory_revision": provider.inventory.inventory_revision,
                    "metadata_applied_seq": provider.inventory.metadata_applied_seq,
                }),
            ))
        })
        .collect();
    RuntimeAdminSnapshot {
        settings_revision: snapshot.settings_revision,
        catalog_revision: snapshot.catalog.target_revision_seq(),
        provider_catalog: ProviderCatalogResponse {
            generation: snapshot.catalog.target_revision_seq(),
            providers: snapshot
                .catalog
                .known_providers()
                .map(|provider| buckyos_api::ProviderCatalogEntry {
                    provider_profile_id: provider.provider_profile_id.clone(),
                    display_name: provider.display_name.clone(),
                    base_url: provider.base_url.clone(),
                    region_base_urls: provider.connection.region_base_urls.clone(),
                    operation_base_urls: provider.connection.operation_base_urls.clone(),
                    protocol_adapter_id: provider.protocol_adapter_id.clone(),
                    extra_protocol_adapters: provider
                        .extra_protocol_adapters
                        .iter()
                        .map(|client| client.id.clone())
                        .collect(),
                    state_namespace: provider.state_namespace.clone(),
                    discovery_behavior_id: provider.discovery_behavior_id.clone(),
                    dynamic_login_behavior_id: provider.dynamic_login_behavior_id.clone(),
                    connection_behavior_id: provider.connection_behavior_id.clone(),
                    provider_rules_id: provider.provider_rules_id.clone(),
                    rules_catalog: provider.provider_rules_id.as_deref()
                        .and_then(|id| snapshot.catalog.provider_rules(id))
                        .and_then(|rules| serde_json::to_value(rules).ok()),
                    model_driver_overrides: provider
                        .provider_rules_id
                        .as_deref()
                        .and_then(|id| snapshot.catalog.provider_rules(id))
                        .map(|rules| rules.model_driver_overrides.clone())
                        .unwrap_or_default(),
                    ui_hints: provider.ui_hints.clone(),
                })
                .collect(),
        },
        protocol_adapters: protocol_adapter_response(codecs),
        models: json!({
            "catalog": model_catalog_json(&snapshot.catalog, &snapshot.models, &providers),
            "models": snapshot.models.model_views().into_iter().map(|model| {
                let cost = provider_costs.get(&(model.provider_instance_name.clone(), model.provider_model_id.clone()));
                json!({
                "exact_model": model.exact_model,
                "model_uid": model.model_uid,
                "provider_instance_name": model.provider_instance_name,
                "provider_profile_id": model.provider_profile_id,
                "protocol_adapter_id": model.protocol_adapter_id,
                "model_driver_id": model.model_driver_id,
                "origin_model_id": model.origin_model_id,
                "provider_model_id": model.provider_model_id,
                "variant": model.variant,
                "api_types": model.api_types,
                "logical_mounts": model.logical_mounts,
                "capabilities": model.capabilities,
                "attributes": model.attributes,
                "operations": model.operations,
                "inventory_revision": model.inventory_revision,
                "provider_cost_currency": cost.map(|cost| &cost.currency),
                "provider_cost_zero": cost.map(|cost| cost.zero),
            })}).collect::<Vec<_>>(),
            "directory": model_directory_json(&snapshot.models),
            "logical_definitions": logical_definitions_json(&snapshot.models),
            "catalog_patterns": snapshot.catalog.model_drivers().map(|driver| json!({
                "model_driver_id": driver.model_driver_id,
                "patterns": driver.patterns,
            })).collect::<Vec<_>>(),
            "generation": snapshot.generation,
        }),
        routing: snapshot.settings.routing.clone().unwrap_or_default(),
        routing_command_status: snapshot.models.routing_command_status().to_vec(),
        providers,
        inventory_revision,
        provider_health,
        provider_view,
    }
}

fn model_catalog_json(
    catalog: &CatalogSnapshot,
    registry: &crate::model::ModelRegistry,
    providers: &[ProviderInstanceView],
) -> Value {
    let instances = registry.model_views();
    let directory = model_directory_json(registry);
    let mut inventory = BTreeMap::<(&str, &str), BTreeMap<&str, (bool, Vec<&str>)>>::new();
    let enabled = providers
        .iter()
        .filter(|provider| provider.enabled)
        .map(|provider| (provider.provider_instance_name.as_str(), provider))
        .collect::<BTreeMap<_, _>>();
    for model in &instances {
        let Some(provider) = enabled.get(model.provider_instance_name.as_str()) else {
            continue;
        };
        let entry = inventory
            .entry((&model.model_driver_id, &model.origin_model_id))
            .or_default()
            .entry(&model.provider_instance_name)
            .or_insert_with(|| {
                (
                    provider.provider_type == buckyos_api::ProviderInstanceType::LocalInference,
                    Vec::new(),
                )
            });
        entry.1.push(&model.exact_model);
    }
    json!({
        "revision": catalog.target_revision_seq(),
        "vendors": catalog.model_drivers().map(|driver| {
            let models = driver.models.iter().filter_map(|model| {
                let metadata = catalog.resolve_model(&driver.model_driver_id, &model.id).ok()?.semantics;
                if metadata.exclude == Some(true) {
                    return None;
                }
                let providers = inventory.get(&(driver.model_driver_id.as_str(), model.id.as_str()))
                    .into_iter().flat_map(|providers| providers.iter())
                    .map(|(id, (local, exact_models))| json!({
                        "id": id, "local": local, "exact_models": exact_models,
                    })).collect::<Vec<_>>();
                Some(json!({"id": model.id, "metadata": metadata, "providers": providers}))
            }).collect::<Vec<_>>();
            let specs = driver.specs.iter().map(|spec| {
                let path = format!("llm.{}", spec.id);
                let members = catalog.llm_models()
                    .filter(|(owner, _, _)| *owner == driver.model_driver_id)
                    .filter_map(|(_, id, model)| {
                        let (_, effort, weight) = model.semantics.spec_bindings()
                            .find(|(bound_spec, _, _)| *bound_spec == spec.id)?;
                        let target = format!("{}:{}", model.family, effort.as_str());
                        let item = directory[&path].as_array().and_then(|items| {
                            items.iter().find(|item| item["target"].as_str() == Some(target.as_str()))
                        });
                        Some(json!({
                            "model_id": id,
                            "target": target,
                            "weight": item.map(|item| item["weight"].clone()).unwrap_or(json!(weight)),
                            "default_weight": weight,
                            "active": item.is_some(),
                        }))
                    }).collect::<Vec<_>>();
                json!({"id": spec.id, "path": path, "direct_only": spec.direct_only, "members": members})
            }).collect::<Vec<_>>();
            json!({"id": driver.model_driver_id, "iat": catalog.item_iat(crate::catalog::CatalogKind::ModelDriver, &driver.model_driver_id), "models": models, "specs": specs})
        }).collect::<Vec<_>>(),
    })
}

fn model_directory_json(models: &crate::model::ModelRegistry) -> Value {
    let visible_paths = visible_logical_paths(models);
    let exact_models = models
        .model_views()
        .into_iter()
        .map(|model| model.exact_model)
        .collect::<BTreeSet<_>>();
    let directory = models
        .logical_model_views()
        .into_iter()
        .filter(|logical| visible_paths.contains(&logical.path))
        .map(|logical| {
            let items = logical
                .items
                .into_iter()
                .filter(|item| {
                    visible_paths.contains(item.target.split(':').next().unwrap_or(&item.target))
                        || exact_models.contains(&item.target)
                })
                .map(|item| {
                    json!({
                        "name": item.name,
                        "target": item.target,
                        "weight": item.weight,
                        "default_weight": item.default_weight,
                        "source": crate::model::logical_item_source_name(item.source),
                        "weight_source": crate::model::logical_item_source_name(item.weight_source),
                    })
                })
                .collect::<Vec<_>>();
            (logical.path, Value::Array(items))
        })
        .collect::<serde_json::Map<_, _>>();
    Value::Object(directory)
}

fn logical_definitions_json(models: &crate::model::ModelRegistry) -> Value {
    let visible_paths = visible_logical_paths(models);
    Value::Array(
        models
            .logical_model_views()
            .into_iter()
            .filter(|logical| visible_paths.contains(&logical.path))
            .map(|logical| {
                let mut definition = json!({
                    "path": logical.path,
                    "kind": logical.kind,
                    "api_type": logical.api_type,
                    "min_line": logical.min_line,
                    "disable_line": logical.disable_line,
                    "default_options": logical.default_options,
                    "scheduler_profile": logical.scheduler_profile,
                });
                if let Some(members) = models.closed_members(&logical.path) {
                    definition["only_models"] = members
                        .iter()
                        .map(|(driver, origin)| {
                            json!({"model_driver_id": driver, "origin_model_id": origin})
                        })
                        .collect();
                }
                definition
            })
            .collect(),
    )
}

fn visible_logical_paths(models: &crate::model::ModelRegistry) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    for logical in models.logical_model_views() {
        insert_logical_path_with_parents(&mut paths, &logical.path);
    }
    paths
}

fn insert_logical_path_with_parents(paths: &mut BTreeSet<String>, path: &str) {
    let mut current = Some(path);
    while let Some(path) = current {
        paths.insert(path.to_string());
        current = parent_logical_path(path);
    }
}

fn parent_logical_path(path: &str) -> Option<&str> {
    path.rfind('.').map(|index| &path[..index])
}

fn provider_credentials_configured(credentials: &ProviderCredentials) -> bool {
    !credentials.is_empty()
}

fn provider_credential_kind_name(kind: crate::catalog::ProviderCredentialKind) -> &'static str {
    match kind {
        crate::catalog::ProviderCredentialKind::Bearer => "bearer",
        crate::catalog::ProviderCredentialKind::NamedHeader => "named_header",
        crate::catalog::ProviderCredentialKind::FalKey => "fal_key",
        crate::catalog::ProviderCredentialKind::GlmJwt => "glm_jwt",
    }
}

fn provider_health_state(health: ProviderHealthState) -> ProviderInstanceHealthState {
    match health {
        ProviderHealthState::Unknown => ProviderInstanceHealthState::Unknown,
        ProviderHealthState::Healthy => ProviderInstanceHealthState::Healthy,
        ProviderHealthState::Degraded => ProviderInstanceHealthState::Degraded,
        ProviderHealthState::Unavailable | ProviderHealthState::Stopped => {
            ProviderInstanceHealthState::Unavailable
        }
    }
}

fn protocol_adapter_response(codecs: &CodecRegistry) -> ProtocolAdapterListResponse {
    ProtocolAdapterListResponse {
        adapters: codecs
            .adapters()
            .map(|adapter| buckyos_api::ProtocolAdapterView {
                default_operations: adapter.operations.values().flat_map(|operation| operation.bindings.iter())
                    .filter_map(|binding| {
                        let api_type = serde_json::to_value(binding.api_type).ok()?.as_str()?.to_string();
                        let operation = crate::protocol::resolve_binding(codecs, &crate::protocol::BindingQuery {
                            clients: &crate::protocol::ProtocolClientSet::single(adapter.protocol_adapter_id.clone()),
                            rule_adapter_id: None,
                            overrides: &BTreeMap::new(),
                            remote_methods: None,
                            api_type: binding.api_type,
                            default_operation: None,
                            model_protocol_family: None,
                        }).ok()??;
                        Some((api_type, operation.operation_id))
                    }).collect(),
                protocol_family_id: adapter.protocol_family_id.clone(),
                protocol_adapter_id: adapter.protocol_adapter_id.clone(),
                custom_provider_selectable: adapter.custom_provider_selectable,
                interface_generation: adapter.interface_generation.clone(),
                status: match adapter.status {
                    AdapterStatus::Stable => buckyos_api::ProtocolAdapterStatus::Stable,
                    AdapterStatus::Preview => buckyos_api::ProtocolAdapterStatus::Preview,
                    AdapterStatus::Deprecated => buckyos_api::ProtocolAdapterStatus::Deprecated,
                },
                default_base_url: adapter.default_base_url.clone(),
                probe: adapter.probe.as_ref().map(|probe| buckyos_api::ProtocolAdapterProbe {
                    base_url: probe.base_url.clone(),
                    path: probe.path.clone(),
                }),
                base_adapter_id: adapter.base_adapter_id.clone(),
                operations: adapter
                    .operations
                    .values()
                    .map(|operation| buckyos_api::ProtocolAdapterOperation {
                        operation_id: operation.operation_id.clone(),
                        api_types: operation
                            .bindings
                            .iter()
                            .map(|binding| binding.api_type)
                            .collect(),
                        capabilities: unique_values(
                            operation
                                .bindings
                                .iter()
                                .map(|binding| binding.capability.clone()),
                        ),
                        supported_features: operation
                            .bindings
                            .iter()
                            .flat_map(|binding| binding.supported_features.iter().cloned())
                            .collect::<std::collections::BTreeSet<_>>()
                            .into_iter()
                            .collect(),
                        execution_modes: unique_values(
                            operation
                                .bindings
                                .iter()
                                .flat_map(|binding| binding.execution_modes.iter())
                                .map(|mode| match mode {
                                    ExecutionMode::Immediate => {
                                        buckyos_api::ProtocolExecutionMode::Immediate
                                    }
                                    ExecutionMode::Stream => {
                                        buckyos_api::ProtocolExecutionMode::Stream
                                    }
                                    ExecutionMode::NativeTask => {
                                        buckyos_api::ProtocolExecutionMode::NativeTask
                                    }
                                }),
                        ),
                        supports_cancel: operation.supports_cancel,
                        supports_webhook: operation.supports_webhook,
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn unique_values<T: PartialEq>(values: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut unique = Vec::new();
    for value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }
    unique
}

#[cfg(test)]
mod logical_tree_tests;
#[cfg(test)]
mod tests;

/// The registry of the catalog's default logical tree over `inventories`.
#[cfg(test)]
pub(crate) fn builtin_registry_for_test(
    catalog: &crate::catalog::CatalogSnapshot,
    inventories: &[crate::model::ProviderInventory],
) -> crate::model::ModelRegistry {
    assemble_registry(catalog, inventories, None).unwrap()
}

/// The task definitions and factory overlay of the catalog's default
/// logical tree.
#[cfg(test)]
pub(crate) fn default_logical_tree_for_test(
    catalog: &crate::catalog::CatalogSnapshot,
) -> (
    Vec<crate::model::LogicalModelDefinition>,
    buckyos_api::AiccRouteOverlay,
) {
    let tree = default_logical_tree(catalog).unwrap();
    (tree.definitions, tree.factory)
}
