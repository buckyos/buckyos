use super::*;
use crate::protocol::{HttpBody, ProtocolEvent, SseConfig, SseFrame};
use buckyos_api::{
    EmbeddingTextItem, EmbeddingTextRequest, LlmChatInvokeRequest, ResourceRef,
    VideoEditRequest, VideoExtendRequest, VideoGenerateRequest,
};
use futures_util::{stream, StreamExt};
use reqwest::{header::HeaderMap, Method, StatusCode};
use serde_json::json;

struct FakeCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

#[async_trait]
impl OperationCodec for FakeCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        self.api_type
    }

    fn execution_modes(&self) -> BTreeSet<ExecutionMode> {
        self.descriptor
            .binding(self.api_type)
            .unwrap()
            .execution_modes
            .iter()
            .copied()
            .filter(|mode| matches!(mode, ExecutionMode::Immediate | ExecutionMode::Stream))
            .collect()
    }

    fn encode(&self, call: &CodecCall<'_>) -> ProtocolResultValue<HttpRequest> {
        Ok(HttpRequest::new(
            Method::POST,
            format!("{}/{}", call.context.base_url, call.api_type.typed_method()),
        ))
    }

    async fn decode(&self, response: HttpResponse) -> ProtocolResultValue<ProtocolExecution> {
        Ok(ProtocolExecution::Immediate(ProtocolOutput::new(
            serde_json::from_slice(&response.body).unwrap(),
        )))
    }

    async fn decode_stream(
        &self,
        response: StreamingHttpResponse,
    ) -> ProtocolResultValue<ProtocolStream> {
        let frames =
            crate::protocol::sse_frame_stream(response, SseConfig::default(), 1024).await?;
        let events = frames.filter_map(|frame| async move {
            match frame {
                Ok(SseFrame::Event(event)) => {
                    Some(Ok(ProtocolEvent::Delta(json!({"data": event.data}))))
                }
                Ok(SseFrame::Terminated { .. } | SseFrame::StreamEnd(_)) => None,
                Err(error) => Some(Err(error)),
            }
        });
        Ok(ProtocolStream {
            events: Box::pin(events),
        })
    }
}

struct FakeNativeCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

#[async_trait]
impl NativeTaskCodec for FakeNativeCodec {
    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        self.api_type
    }

    fn operations(&self) -> BTreeSet<NativeTaskOperation> {
        BTreeSet::from([
            NativeTaskOperation::Submit,
            NativeTaskOperation::Status,
            NativeTaskOperation::Result,
            NativeTaskOperation::Cancel,
        ])
    }

    fn encode_native(&self, input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest> {
        let method = input
            .codec_input
            .map(|input| input.canonical_request.method())
            .unwrap_or("lifecycle");
        Ok(HttpRequest::new(
            Method::POST,
            format!(
                "{}/native/{:?}/{method}",
                input.context.base_url, input.operation
            ),
        ))
    }

    async fn decode_native(
        &self,
        operation: NativeTaskOperation,
        response: HttpResponse,
    ) -> ProtocolResultValue<NativeTaskOutput> {
        let retry_after = response.retry_after;
        let value: Value = response.json(1024)?;
        match operation {
            NativeTaskOperation::Submit => Ok(NativeTaskOutput::Submitted(
                NativeTaskHandle::new(value["id"].as_str().unwrap())?,
            )),
            NativeTaskOperation::Status => {
                let state = match value["state"].as_str().unwrap() {
                    "queued" => NativeTaskState::Queued,
                    "running" => NativeTaskState::Running,
                    "succeeded" => NativeTaskState::Succeeded,
                    "failed" => NativeTaskState::Failed,
                    "cancelled" => NativeTaskState::Cancelled,
                    _ => return Err(ProtocolError::invalid_response("unknown task state")),
                };
                Ok(NativeTaskOutput::Status {
                    result_usage: None,
                    state,
                    retry_after,
                    result_ref: None,
                    result_artifacts: BTreeMap::new(),
                })
            }
            NativeTaskOperation::Result => Ok(NativeTaskOutput::Result(ProtocolOutput::new(
                value["result"].clone(),
            ))),
            NativeTaskOperation::Cancel => Ok(NativeTaskOutput::Cancelled {
                accepted: value["cancelled"].as_bool().unwrap_or(false),
            }),
        }
    }
}

/// A native codec that declares a URL-accepting input form, so the
/// registry's mode-aware dispatch is observable: the same binding has to
/// answer differently depending on which codec family encodes it.
struct UrlNativeCodec {
    descriptor: OperationDescriptor,
    api_type: ApiType,
}

#[async_trait]
impl NativeTaskCodec for UrlNativeCodec {
    fn resource_input_form(&self) -> crate::resource::ResourceInputForm {
        crate::resource::ResourceInputForm::UrlOrBytes
    }

    fn descriptor(&self) -> &OperationDescriptor {
        &self.descriptor
    }

    fn api_type(&self) -> ApiType {
        self.api_type
    }

    fn operations(&self) -> BTreeSet<NativeTaskOperation> {
        BTreeSet::from([
            NativeTaskOperation::Submit,
            NativeTaskOperation::Status,
            NativeTaskOperation::Result,
        ])
    }

    fn encode_native(&self, _input: &NativeTaskInput<'_>) -> ProtocolResultValue<HttpRequest> {
        Ok(HttpRequest::new(Method::POST, "/native"))
    }

    async fn decode_native(
        &self,
        _operation: NativeTaskOperation,
        _response: HttpResponse,
    ) -> ProtocolResultValue<NativeTaskOutput> {
        Err(ProtocolError::new(
            ProtocolErrorKind::UnsupportedOperation,
            "the mode dispatch test never decodes",
        ))
    }
}

#[test]
fn resource_input_form_follows_the_resolved_execution_mode() {
    // One binding, both codec families. The form must come from whichever
    // family actually encodes the request — a binding that registers both a
    // buffered codec and a native task codec would otherwise be answered by
    // the wrong one.
    let descriptor = operation(
        "media.create",
        vec![OperationBinding::new(
            ApiType::VideoGenerate,
            [ExecutionMode::Immediate, ExecutionMode::NativeTask],
        )],
    );
    let mut registry = CodecRegistry::default();
    registry
        .register_codecs(
            adapter("mode-dispatch", descriptor.clone()),
            CodecRegistration {
                operation_codecs: vec![Arc::new(FakeCodec {
                    descriptor: descriptor.clone(),
                    api_type: ApiType::VideoGenerate,
                }) as Arc<dyn OperationCodec>],
                native_task_codecs: vec![Arc::new(UrlNativeCodec {
                    descriptor,
                    api_type: ApiType::VideoGenerate,
                }) as Arc<dyn NativeTaskCodec>],
            },
        )
        .unwrap();
    assert_eq!(
        registry.resource_input_form(
            "mode-dispatch",
            "media.create",
            ApiType::VideoGenerate,
            ExecutionMode::Immediate,
            &[],
        ),
        crate::resource::ResourceInputForm::BytesOnly,
        "the buffered codec keeps the default"
    );
    assert_eq!(
        registry.resource_input_form(
            "mode-dispatch",
            "media.create",
            ApiType::VideoGenerate,
            ExecutionMode::NativeTask,
            &[],
        ),
        crate::resource::ResourceInputForm::UrlOrBytes,
        "the native task codec declares URL support"
    );
}

fn operation(id: &str, bindings: Vec<OperationBinding>) -> OperationDescriptor {
    OperationDescriptor {
        operation_id: id.to_string(),
        bindings,
        supports_cancel: false,
        supports_webhook: false,
        max_request_bytes: 1024,
        max_response_bytes: 1024,
    }
}

fn adapter(id: &str, operation: OperationDescriptor) -> AdapterDescriptor {
    AdapterDescriptor {
        protocol_family_id: "test".to_string(),
        protocol_adapter_id: id.to_string(),
        interface_generation: "v1".to_string(),
        base_adapter_id: None,
        status: AdapterStatus::Stable,
        custom_provider_selectable: false,
        default_base_url: DEFAULT_CLIENT_BASE_URL.to_owned(),
        probe: Some(AdapterProbe::new(DEFAULT_CLIENT_BASE_URL, "probe")),
        credential: AdapterCredentialContract::bearer(),
        operations: BTreeMap::from([(operation.operation_id.clone(), operation)]),
    }
}

fn context(base_url: &str, secret: &str) -> CodecContext {
    CodecContext {
        state_namespace: None,
        base_url: base_url.to_string(),
        state_coordinate: ProviderStateCoordinate {
            provider_profile_id: "test".into(),
            adapter_type: "test".into(),
            origin_provider: "test".into(),
            origin_model: "test-model".into(),
        },
        credential: Some(ResolvedCredential::bearer("ref:test", secret).unwrap()),
        resources: BTreeMap::new(),
        limits: CodecLimits {
            request_timeout: Duration::from_secs(10),
            max_request_bytes: 1024,
            max_response_bytes: 1024,
        },
    }
}

fn response(body: Value) -> HttpResponse {
    HttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Bytes::from(serde_json::to_vec(&body).unwrap()),
        request_id: "req-1".to_string(),
        retry_after: None,
    }
}

#[test]
fn one_official_operation_binds_and_invokes_multiple_api_types() {
    let descriptor = operation(
        "interactions.create",
        vec![
            OperationBinding::new(ApiType::Llm, [ExecutionMode::Immediate]),
            OperationBinding::new(ApiType::EmbeddingText, [ExecutionMode::Immediate]),
        ],
    );
    let mut registry = CodecRegistry::default();
    registry
        .register(
            adapter("gemini", descriptor.clone()),
            vec![
                Arc::new(FakeCodec {
                    descriptor: descriptor.clone(),
                    api_type: ApiType::Llm,
                }),
                Arc::new(FakeCodec {
                    descriptor,
                    api_type: ApiType::EmbeddingText,
                }),
            ],
        )
        .unwrap();
    let llm = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "model@instance",
            Vec::new(),
        )),
        resolved_parameters: BTreeMap::new(),
    };
    let embedding = CodecInput {
        canonical_request: AiccCall::EmbeddingText(EmbeddingTextRequest::new(
            "model@instance",
            vec![EmbeddingTextItem::Text {
                text: "hello".to_string(),
                id: None,
            }],
        )),
        resolved_parameters: BTreeMap::new(),
    };
    let call_context = context("https://one.example", "first-secret");
    assert!(registry
        .encode(
            "gemini",
            "interactions.create",
            ApiType::Llm,
            &llm,
            &call_context,
        )
        .unwrap()
        .url
        .ends_with("chat.completions.create"));
    assert!(registry
        .encode(
            "gemini",
            "interactions.create",
            ApiType::EmbeddingText,
            &embedding,
            &call_context,
        )
        .is_ok());
    let unsupported = registry
        .codec("gemini", "interactions.create", ApiType::VisionOcr)
        .err()
        .unwrap();
    assert_eq!(
        unsupported.kind,
        super::super::ProtocolErrorKind::UnsupportedOperation
    );
}

#[test]
fn registration_is_transactional_and_rejects_duplicate_bindings() {
    let descriptor = operation(
        "interactions.create",
        vec![
            OperationBinding::new(ApiType::Llm, [ExecutionMode::Immediate]),
            OperationBinding::new(ApiType::VisionOcr, [ExecutionMode::Stream]),
        ],
    );
    let mut registry = CodecRegistry::default();
    assert!(registry
        .register(
            adapter("broken", descriptor.clone()),
            vec![Arc::new(FakeCodec {
                descriptor,
                api_type: ApiType::Llm,
            })],
        )
        .is_err());
    assert!(registry.adapter("broken").is_none());
    assert!(registry
        .codec("broken", "interactions.create", ApiType::Llm)
        .is_err());

    let duplicate = operation(
        "official.operation",
        vec![
            OperationBinding::new(ApiType::Llm, [ExecutionMode::Immediate]),
            OperationBinding::new(ApiType::Llm, [ExecutionMode::Stream]),
        ],
    );
    assert!(duplicate.validate().is_err());
}

#[test]
fn adapter_enumeration_is_read_only_and_sorted_by_id() {
    let mut registry = CodecRegistry::default();
    for adapter_id in ["zeta", "alpha", "middle"] {
        let descriptor = operation(
            "responses.create",
            vec![OperationBinding::new(
                ApiType::Llm,
                [ExecutionMode::Immediate],
            )],
        );
        registry
            .register(
                adapter(adapter_id, descriptor.clone()),
                vec![Arc::new(FakeCodec {
                    descriptor,
                    api_type: ApiType::Llm,
                })],
            )
            .unwrap();
    }

    assert_eq!(
        registry
            .adapters()
            .map(|descriptor| descriptor.protocol_adapter_id.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "middle", "zeta"]
    );
    assert_eq!(registry.adapters().len(), 3);
    assert_eq!(CodecRegistry::default().adapters().len(), 0);
}

#[tokio::test]
async fn derived_adapter_delegates_unchanged_bindings_to_registered_base() {
    let operation = operation(
        "responses.create",
        vec![OperationBinding::new(
            ApiType::Llm,
            [ExecutionMode::Immediate, ExecutionMode::Stream],
        )],
    );
    let mut registry = CodecRegistry::default();
    registry
        .register(
            adapter("openai-responses", operation.clone()),
            vec![Arc::new(FakeCodec {
                descriptor: operation.clone(),
                api_type: ApiType::Llm,
            })],
        )
        .unwrap();
    let base_codec = registry
        .codec("openai-responses", "responses.create", ApiType::Llm)
        .unwrap();

    let mut derived = adapter("sn-openai", operation);
    derived.base_adapter_id = Some("openai-responses".to_string());
    registry
        .register_derived(derived, CodecRegistration::default())
        .unwrap();
    let delegated = registry
        .codec("sn-openai", "responses.create", ApiType::Llm)
        .unwrap();
    assert!(Arc::ptr_eq(&base_codec, &delegated));

    let input = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "model@instance",
            Vec::new(),
        )),
        resolved_parameters: BTreeMap::new(),
    };
    assert!(registry
        .encode(
            "sn-openai",
            "responses.create",
            ApiType::Llm,
            &input,
            &context("https://sn.example", "secret"),
        )
        .is_ok());
    assert!(matches!(
        registry
            .decode(
                "sn-openai",
                "responses.create",
                ApiType::Llm,
                response(json!({"ok":true})),
            )
            .await
            .unwrap(),
        ProtocolExecution::Immediate(_)
    ));

    let wire = StreamingHttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Box::pin(stream::iter(vec![Ok(Bytes::from_static(
            b"data: delegated\n\ndata: [DONE]\n\n",
        ))])),
        request_id: "req-derived".to_string(),
        retry_after: None,
    };
    let mut stream = registry
        .decode_stream("sn-openai", "responses.create", ApiType::Llm, wire)
        .await
        .unwrap();
    assert_eq!(
        stream.events.next().await.unwrap().unwrap(),
        ProtocolEvent::Delta(json!({"data":"delegated"}))
    );
}

#[test]
fn incompatible_derived_descriptor_requires_override_and_is_transactional() {
    let operation = operation(
        "responses.create",
        vec![OperationBinding::new(
            ApiType::Llm,
            [ExecutionMode::Immediate],
        )],
    );
    let mut registry = CodecRegistry::default();
    registry
        .register(
            adapter("openai-responses", operation.clone()),
            vec![Arc::new(FakeCodec {
                descriptor: operation.clone(),
                api_type: ApiType::Llm,
            })],
        )
        .unwrap();

    let mut changed_operation = operation;
    changed_operation.max_response_bytes += 1;
    let mut derived = adapter("sn-openai", changed_operation);
    derived.base_adapter_id = Some("openai-responses".to_string());
    assert!(registry
        .register_derived(derived, CodecRegistration::default())
        .is_err());
    assert!(registry.adapter("sn-openai").is_none());
    assert!(registry
        .codec("openai-responses", "responses.create", ApiType::Llm)
        .is_ok());
}

#[test]
fn selected_api_type_rejects_mismatched_canonical_request() {
    let descriptor = operation(
        "models.embedContent",
        vec![OperationBinding::new(
            ApiType::EmbeddingText,
            [ExecutionMode::Immediate],
        )],
    );
    let mut registry = CodecRegistry::default();
    registry
        .register(
            adapter("gemini", descriptor.clone()),
            vec![Arc::new(FakeCodec {
                descriptor,
                api_type: ApiType::EmbeddingText,
            })],
        )
        .unwrap();
    let wrong = CodecInput {
        canonical_request: AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
            "model@instance",
            Vec::new(),
        )),
        resolved_parameters: BTreeMap::new(),
    };
    assert_eq!(
        registry
            .encode(
                "gemini",
                "models.embedContent",
                ApiType::EmbeddingText,
                &wrong,
                &context("https://one.example", "secret"),
            )
            .unwrap_err()
            .kind,
        super::super::ProtocolErrorKind::InvalidRequest
    );
}

#[test]
fn context_is_reusable_and_never_debugs_credentials() {
    let first = context("https://one.example", "first-secret");
    let second = context("https://two.example", "second-secret");
    assert_ne!(first.base_url, second.base_url);
    for rendered in [format!("{first:?}"), format!("{second:?}")] {
        assert!(!rendered.contains("first-secret"));
        assert!(!rendered.contains("second-secret"));
    }
}

#[test]
fn default_artifact_download_uses_returned_url_and_scopes_provider_credential() {
    let mut provider_context =
        context("https://generativelanguage.googleapis.com/v1beta", "unused");
    provider_context.credential = Some(
        ResolvedCredential::named_header("test", "x-goog-api-key", "gemini-secret").unwrap(),
    );
    let request = DefaultArtifactDownloadProtocol
        .encode_download(
            "https://generativelanguage.googleapis.com/v1beta/files/file-1:download?alt=media",
            &provider_context,
        )
        .unwrap();
    assert_eq!(request.method, Method::GET);
    assert_eq!(request.headers["x-goog-api-key"], "gemini-secret");
    assert_eq!(
        request.max_response_bytes,
        Some(provider_context.limits.max_response_bytes)
    );

    let signed_url =
        "https://cdn.example/artifacts/video.mp4?signature=opaque&expires=1770000000";
    let request = DefaultArtifactDownloadProtocol
        .encode_download(signed_url, &provider_context)
        .unwrap();
    assert_eq!(request.url, signed_url);
    assert!(request
        .headers
        .get(reqwest::header::AUTHORIZATION)
        .is_none());
    assert!(request.headers.get("x-goog-api-key").is_none());

    let mut mock_context = context("http://127.0.0.1:18081/v1", "mock-secret");
    mock_context.credential = Some(ResolvedCredential::bearer("test", "mock-secret").unwrap());
    let request = DefaultArtifactDownloadProtocol
        .encode_download("http://127.0.0.1:18082/artifacts/result.png", &mock_context)
        .unwrap();
    assert!(request
        .headers
        .get(reqwest::header::AUTHORIZATION)
        .is_none());

    assert!(DefaultArtifactDownloadProtocol
        .encode_download("http://cdn.example/private", &provider_context)
        .is_err());
    assert!(DefaultArtifactDownloadProtocol
        .encode_download("https://127.0.0.1/private", &provider_context)
        .is_err());
    for private_url in [
        "https://[::1]/private",
        "https://[fc00::1]/private",
        "https://[fe80::1]/private",
        "https://[::ffff:127.0.0.1]/private",
        "https://[::ffff:10.0.0.1]/private",
    ] {
        assert!(
            DefaultArtifactDownloadProtocol
                .encode_download(private_url, &provider_context)
                .is_err(),
            "{private_url}"
        );
    }
    assert!(DefaultArtifactDownloadProtocol
        .encode_download("https://[2606:4700:4700::1111]/artifact", &provider_context)
        .is_ok());
}

#[test]
fn builtin_doubao_responses_uses_generic_artifact_download_protocol() {
    let request = DefaultArtifactDownloadProtocol
        .encode_download(
            "https://ark-content-generation-v2-cn-beijing.tos-cn-beijing.volces.com/generated/image.jpeg?X-Tos-Signature=opaque",
            &context("https://ark.cn-beijing.volces.com/api/v3", "provider-secret"),
        )
        .unwrap();
    assert!(request
        .headers
        .get(reqwest::header::AUTHORIZATION)
        .is_none());
}

#[test]
fn materialized_resource_round_trips_through_multipart() {
    let mut call_context = context("https://upload.example", "secret");
    let source = ResourceRef::base64(
        "image/png".to_string(),
        "c2Vuc2l0aXZlLWJhc2U2NC1jb250ZW50".to_string(),
    );
    let key = crate::resource::ResourceKey::from_ref(&source).into_string();
    call_context.resources.insert(
        key,
        MaterializedResource::new(
            Bytes::from_static(b"image-bytes"),
            "image/png",
            Some("input.png".to_string()),
        )
        .unwrap(),
    );
    let resource = call_context.materialized_resource(&source).unwrap();
    let rendered = format!("{call_context:?} {resource:?}");
    assert!(!rendered.contains("c2Vuc2l0aXZlLWJhc2U2NC1jb250ZW50"));
    assert!(!rendered.contains("image-bytes"));
    assert!(!rendered.contains("secret"));
    let mut multipart = crate::protocol::MultipartBody::new(2, 1024).unwrap();
    multipart
        .push(crate::protocol::MultipartPart::file(
            "file",
            resource.bytes.clone(),
            resource.file_name.clone().unwrap(),
            resource.mime.clone(),
        ))
        .unwrap();
    let HttpBody::Multipart(round_trip) = HttpBody::Multipart(multipart) else {
        unreachable!()
    };
    assert_eq!(
        round_trip.parts()[0].bytes,
        Bytes::from_static(b"image-bytes")
    );
    assert_eq!(round_trip.parts()[0].mime.as_deref(), Some("image/png"));
    assert_eq!(
        round_trip.parts()[0].file_name.as_deref(),
        Some("input.png")
    );
}

#[tokio::test]
async fn registry_dispatches_streaming_and_buffered_codecs() {
    let descriptor = operation(
        "responses.create",
        vec![OperationBinding::new(
            ApiType::Llm,
            [ExecutionMode::Immediate, ExecutionMode::Stream],
        )],
    );
    let mut registry = CodecRegistry::default();
    registry
        .register(
            adapter("responses", descriptor.clone()),
            vec![Arc::new(FakeCodec {
                descriptor,
                api_type: ApiType::Llm,
            })],
        )
        .unwrap();
    let decoded = registry
        .decode(
            "responses",
            "responses.create",
            ApiType::Llm,
            response(json!({"ok":true})),
        )
        .await
        .unwrap();
    assert!(matches!(decoded, ProtocolExecution::Immediate(_)));

    let wire = StreamingHttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Box::pin(stream::iter(vec![
            Ok(Bytes::from_static(b"data: {\"n\":")),
            Ok(Bytes::from_static(b"1}\n\ndata: [DONE]\n\n")),
        ])),
        request_id: "req-stream".to_string(),
        retry_after: None,
    };
    let mut decoded = registry
        .decode_stream("responses", "responses.create", ApiType::Llm, wire)
        .await
        .unwrap();
    assert_eq!(
        decoded.events.next().await.unwrap().unwrap(),
        ProtocolEvent::Delta(json!({"data":"{\"n\":1}"}))
    );
    assert!(decoded.events.next().await.is_none());
}

#[tokio::test]
async fn registry_rejects_streaming_when_mode_is_not_declared() {
    let descriptor = operation(
        "chat.completions",
        vec![OperationBinding::new(
            ApiType::Llm,
            [ExecutionMode::Immediate],
        )],
    );
    let mut registry = CodecRegistry::default();
    registry
        .register(
            adapter("chat", descriptor.clone()),
            vec![Arc::new(FakeCodec {
                descriptor,
                api_type: ApiType::Llm,
            })],
        )
        .unwrap();
    let wire = StreamingHttpResponse {
        status: StatusCode::OK,
        headers: HeaderMap::new(),
        body: Box::pin(stream::empty()),
        request_id: "req-stream".to_string(),
        retry_after: None,
    };
    assert_eq!(
        registry
            .decode_stream("chat", "chat.completions", ApiType::Llm, wire)
            .await
            .unwrap_err()
            .kind,
        super::super::ProtocolErrorKind::UnsupportedOperation
    );
}

#[tokio::test]
async fn native_lifecycle_has_no_aicc_call() {
    let mut descriptor = operation(
        "videos",
        vec![OperationBinding::new(
            ApiType::VideoGenerate,
            [ExecutionMode::NativeTask],
        )],
    );
    descriptor.supports_cancel = true;
    let mut registry = CodecRegistry::default();
    registry
        .register_codecs(
            adapter("videos", descriptor.clone()),
            CodecRegistration {
                operation_codecs: Vec::new(),
                native_task_codecs: vec![Arc::new(FakeNativeCodec {
                    descriptor,
                    api_type: ApiType::VideoGenerate,
                })],
            },
        )
        .unwrap();
    let parameters = BTreeMap::from([("prompt".to_string(), json!("ocean"))]);
    let call_context = context("https://video.example", "secret");
    let codec_input = CodecInput {
        canonical_request: AiccCall::VideoGenerate(VideoGenerateRequest::new(
            "model@instance",
            Some("ocean".to_string()),
        )),
        resolved_parameters: BTreeMap::new(),
    };
    let submit = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&codec_input),
        resolved_parameters: &parameters,
        context: &call_context,
    };
    registry
        .encode_native("videos", "videos", ApiType::VideoGenerate, &submit)
        .unwrap();
    let NativeTaskOutput::Submitted(handle) = registry
        .decode_native(
            "videos",
            "videos",
            ApiType::VideoGenerate,
            NativeTaskOperation::Submit,
            response(json!({"id":"video-1"})),
        )
        .await
        .unwrap()
    else {
        panic!("expected submitted task")
    };
    assert_eq!(handle.remote_task_id, "video-1");

    for (wire_state, expected) in [
        ("failed", NativeTaskState::Failed),
        ("cancelled", NativeTaskState::Cancelled),
    ] {
        let NativeTaskOutput::Status { state, .. } = registry
            .decode_native(
                "videos",
                "videos",
                ApiType::VideoGenerate,
                NativeTaskOperation::Status,
                response(json!({"state":wire_state})),
            )
            .await
            .unwrap()
        else {
            panic!("expected task status")
        };
        assert_eq!(state, expected);
    }

    let mut retry_response = response(json!({"state":"running"}));
    retry_response.retry_after = Some(Duration::from_secs(4));
    let NativeTaskOutput::Status { retry_after, .. } = registry
        .decode_native(
            "videos",
            "videos",
            ApiType::VideoGenerate,
            NativeTaskOperation::Status,
            retry_response,
        )
        .await
        .unwrap()
    else {
        panic!("expected task status")
    };
    assert_eq!(retry_after, Some(Duration::from_secs(4)));

    let NativeTaskOutput::Result(output) = registry
        .decode_native(
            "videos",
            "videos",
            ApiType::VideoGenerate,
            NativeTaskOperation::Result,
            response(json!({"result":{"url":"artifact"}})),
        )
        .await
        .unwrap()
    else {
        panic!("expected task result")
    };
    assert_eq!(output.value, json!({"url":"artifact"}));

    let NativeTaskOutput::Cancelled { accepted } = registry
        .decode_native(
            "videos",
            "videos",
            ApiType::VideoGenerate,
            NativeTaskOperation::Cancel,
            response(json!({"cancelled":true})),
        )
        .await
        .unwrap()
    else {
        panic!("expected cancellation result")
    };
    assert!(accepted);
}

#[test]
fn native_submit_dispatches_video_api_types_with_typed_requests() {
    let mut descriptor = operation(
        "models.predictLongRunning",
        vec![
            OperationBinding::new(ApiType::VideoGenerate, [ExecutionMode::NativeTask]),
            OperationBinding::new(ApiType::VideoEdit, [ExecutionMode::NativeTask]),
            OperationBinding::new(ApiType::VideoExtend, [ExecutionMode::NativeTask]),
        ],
    );
    descriptor.supports_cancel = true;
    let codecs = [
        ApiType::VideoGenerate,
        ApiType::VideoEdit,
        ApiType::VideoExtend,
    ]
    .into_iter()
    .map(|api_type| {
        Arc::new(FakeNativeCodec {
            descriptor: descriptor.clone(),
            api_type,
        }) as Arc<dyn NativeTaskCodec>
    })
    .collect();
    let mut registry = CodecRegistry::default();
    registry
        .register_codecs(
            adapter("gemini-video", descriptor),
            CodecRegistration {
                operation_codecs: Vec::new(),
                native_task_codecs: codecs,
            },
        )
        .unwrap();

    let video = ResourceRef::url("https://resource.example/video.mp4".to_string(), None);
    let generate = CodecInput {
        canonical_request: AiccCall::VideoGenerate(VideoGenerateRequest::new(
            "model@instance",
            Some("text prompt".to_string()),
        )),
        resolved_parameters: BTreeMap::new(),
    };
    let edit = CodecInput {
        canonical_request: AiccCall::VideoEdit(VideoEditRequest::new(
            "model@instance",
            video.clone(),
            "video prompt".to_string(),
        )),
        resolved_parameters: BTreeMap::new(),
    };
    let mut extend_request =
        VideoExtendRequest::new("model@instance", video, "extend prompt".to_string());
    extend_request.continuation_handle = Some("continuation-1".to_string());
    let extend = CodecInput {
        canonical_request: AiccCall::VideoExtend(extend_request),
        resolved_parameters: BTreeMap::new(),
    };
    let call_context = context("https://video.example", "secret");
    let parameters = BTreeMap::new();

    for (api_type, codec_input) in [
        (ApiType::VideoGenerate, &generate),
        (ApiType::VideoEdit, &edit),
        (ApiType::VideoExtend, &extend),
    ] {
        let submit = NativeTaskInput {
            operation: NativeTaskOperation::Submit,
            remote_task_id: None,
            codec_input: Some(codec_input),
            resolved_parameters: &parameters,
            context: &call_context,
        };
        let request = registry
            .encode_native(
                "gemini-video",
                "models.predictLongRunning",
                api_type,
                &submit,
            )
            .unwrap();
        assert!(request
            .url
            .ends_with(codec_input.canonical_request.method()));
    }

    let missing = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: None,
        resolved_parameters: &parameters,
        context: &call_context,
    };
    assert_eq!(
        registry
            .encode_native(
                "gemini-video",
                "models.predictLongRunning",
                ApiType::VideoGenerate,
                &missing,
            )
            .unwrap_err()
            .kind,
        super::super::ProtocolErrorKind::InvalidRequest
    );

    let mismatch = NativeTaskInput {
        operation: NativeTaskOperation::Submit,
        remote_task_id: None,
        codec_input: Some(&generate),
        resolved_parameters: &parameters,
        context: &call_context,
    };
    assert_eq!(
        registry
            .encode_native(
                "gemini-video",
                "models.predictLongRunning",
                ApiType::VideoExtend,
                &mismatch,
            )
            .unwrap_err()
            .kind,
        super::super::ProtocolErrorKind::InvalidRequest
    );
}
