use super::*;

fn named_object() -> ResourceRef {
    ResourceRef::named_object(ObjId::new("chunk:123456").unwrap())
}

#[test]
fn provider_rule_preview_request_is_strict() {
    let value = json!({"provider_instance_name":"custom-test", "rules_catalog":{}, "model_ids":["openai/gpt-6-sol"]});
    let request: ProviderRulesPreviewRequest = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), value);
    let mut invalid = value;
    invalid["credential"] = json!("must-not-be-sent");
    assert!(serde_json::from_value::<ProviderRulesPreviewRequest>(invalid).is_err());
    assert!(ai_methods::is_management_method(ai_methods::PROVIDER_PREVIEW_RULES));
}

#[test]
fn aicc_buckets_are_valid_service_declarations() {
    let decls = aicc_bucket_decls();
    assert_eq!(
        crate::validate_app_buckets(&decls, Some(AICC_STORAGE_QUOTA_MIB)),
        Vec::<String>::new()
    );
    assert_eq!(crate::validate_app_buckets(&decls, None).len(), 1);
    assert_eq!(decls[AICC_BUCKET_OUTPUTS].default_ttl_days, Some(7));
    assert_eq!(decls[AICC_BUCKET_INPUTS].default_ttl_days, Some(1));
}

#[test]
fn method_api_type_and_capability_are_distinct_contracts() {
    assert_eq!(
        serde_json::to_value(ApiType::ImageTextToImage).unwrap(),
        json!("image.txt2img")
    );
    assert_eq!(
        ApiType::ImageTextToImage.typed_method(),
        ai_methods::IMAGES_GENERATE
    );
    assert_eq!(ApiType::ImageTextToImage.capability(), Capability::Image);
    assert_ne!(
        ApiType::ImageTextToImage.typed_method(),
        serde_json::to_value(ApiType::ImageTextToImage)
            .unwrap()
            .as_str()
            .unwrap()
    );

    let route = AiccCall::RouteResolve(RouteResolveRequest::new(ApiType::Llm, "llm.chat"));
    assert_eq!(route.api_type(), None);
    let image = AiccCall::ImagesGenerate(TextToImageInvokeRequest::new(
        "image-model@provider",
        "draw a fox",
    ));
    assert_eq!(image.api_type(), Some(ApiType::ImageTextToImage));
    assert_eq!(image.to_params().unwrap()["prompt"], "draw a fox");
}

#[test]
fn model_requirement_uses_canonical_capability_names() {
    assert_eq!(features::TOOL_CALL, "tool_call");
    assert_eq!(features::JSON_SCHEMA, "json_schema");

    let requirement = ModelRequirement {
        tool_call: true,
        json_schema: true,
        ..ModelRequirement::default()
    };
    assert_eq!(
        requirement.feature_names(),
        vec!["tool_call".to_string(), "json_schema".to_string()]
    );
    assert!(requirement.requires_feature("tool_call"));
    assert!(requirement.requires_feature("json_schema"));
    assert!(!requirement.requires_feature("tool_calling"));
    assert!(!requirement.requires_feature("json_output"));

    let mut fields = ModelRequirement::default();
    fields.canonical_fields.insert(
        "/voice".to_string(),
        CanonicalFieldRequirement::strict(json!({"style": "warm"})),
    );
    let value = serde_json::to_value(&fields).unwrap();
    assert_eq!(
        value["canonical_fields"]["/voice"]["value"]["style"],
        "warm"
    );
    assert_eq!(value["canonical_fields"]["/voice"]["strict"], true);
    assert_eq!(value["canonical_fields"]["/voice"]["allow_fuzzy"], false);
    let defaulted: CanonicalFieldRequirement =
        serde_json::from_value(json!({"value": {"style": "warm"}})).unwrap();
    assert!(!defaulted.strict);
    assert!(defaulted.allow_fuzzy);
}

#[test]
fn canonical_ir_round_trips_without_losing_opaque_state() {
    let message = AiMessage::new(
        AiRole::Assistant,
        vec![
            AiContent::text("answer"),
            AiContent::Thinking {
                source: ProviderStateCoordinate::unbound(),
                summary: Some("summary".to_string()),
                text: None,
                provider_metadata: Some(json!({"signature": "opaque"})),
            },
            AiContent::ProviderState {
                source: ProviderStateCoordinate {
                    provider_profile_id: "openai".to_string(),
                    adapter_type: "openai-responses".to_string(),
                    origin_provider: "openai".to_string(),
                    origin_model: "gpt-test".to_string(),
                },
                provider: "openai".to_string(),
                value: json!({"type": "reasoning", "id": "rs_1"}),
            },
        ],
    );
    let value = serde_json::to_value(&message).unwrap();
    assert_eq!(
        value["content"][2]["source"]["provider_profile_id"],
        "openai"
    );
    assert_eq!(serde_json::from_value::<AiMessage>(value).unwrap(), message);

    let resource = named_object();
    let value = serde_json::to_value(&resource).unwrap();
    assert_eq!(value["kind"], "named_object");
    assert_eq!(
        serde_json::from_value::<ResourceRef>(value).unwrap(),
        resource
    );
}

#[test]
fn typed_requests_round_trip_and_reject_unknown_fields() {
    let request = EmbeddingTextRequest::new(
        "text-embedding-3-large@openai_primary",
        vec![EmbeddingTextItem::Text {
            text: "hello".to_string(),
            id: Some("item-1".to_string()),
        }],
    );
    let mut request = request;
    request.trace_id = Some("trace-embedding-1".to_string());
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(value["trace_id"], "trace-embedding-1");
    assert_eq!(EmbeddingTextRequest::from_json(value).unwrap(), request);
    assert!(EmbeddingTextRequest::from_json(json!({
        "exact_model": "m@p",
        "items": [],
        "payload": {}
    }))
    .is_err());
    assert!(AudioTextToSpeechRequest::from_json(json!({
        "exact_model": "audio.tts@provider",
        "text": "hello",
        "voice": {"style": "provider_specific_style"}
    }))
    .is_err());
    assert!(VideoGenerateRequest::from_json(json!({
        "exact_model": "m@p",
        "prompt": "fox",
        "image": {"kind": "named_object", "obj_id": "chunk:123456"}
    }))
    .is_err());
    assert!(EmbeddingTextRequest::from_json(json!({
        "exact_model": "embedding.text",
        "items": []
    }))
    .is_err());
    let tts = AudioTextToSpeechRequest::from_json(json!({
        "exact_model": "audio.tts@provider",
        "text": "hello",
        "voice": {
            "language": "en-US",
            "style": "warm",
            "instructions": "Speak calmly"
        }
    }))
    .unwrap();
    assert_eq!(tts.voice.style, Some(VoiceStyle::Warm));
    assert!(AudioTextToSpeechRequest::from_json(json!({
        "exact_model": "audio.tts@provider",
        "text": "hello",
        "voice": {"voice_id": "alloy"}
    }))
    .is_err());
}

#[test]
fn voice_ref_is_an_issued_reference_and_fixes_the_speaker() {
    let voice_ref = "vref_0123456789abcdef0123456789abcdef";
    let tts = AudioTextToSpeechRequest::from_json(json!({
        "exact_model": "qwen3-tts@local",
        "text": "ろうそくを吹き消すと、みんなが拍手しました。",
        "voice": {"voice_ref": voice_ref, "language": "ja-JP"}
    }))
    .unwrap();
    assert_eq!(tts.voice.voice_ref.as_deref(), Some(voice_ref));
    // A native voice ID is not a reference, and a gender contradicts it.
    for voice in [
        json!({"voice_ref": "alloy"}),
        json!({"voice_ref": "vref_0123456789ABCDEF0123456789ABCDEF"}),
        json!({"voice_ref": voice_ref, "gender": "male"}),
    ] {
        assert!(AudioTextToSpeechRequest::from_json(json!({
            "exact_model": "qwen3-tts@local",
            "text": "hello",
            "voice": voice
        }))
        .is_err());
    }
    assert!(AudioVoiceDeleteRequest::from_json(json!({"voice_ref": "voice_123"})).is_err());
    assert!(AudioVoiceDeleteRequest::from_json(json!({"voice_ref": voice_ref})).is_ok());
}

#[test]
fn audio_caption_request_checks_range_candidates_and_language() {
    let audio = json!({"kind": "url", "url": "https://example.com/track.wav"});
    let request = AudioCaptionRequest::from_json(json!({
        "exact_model": "futga-7b@local",
        "audio": audio,
        "time_range": {"start_seconds": 30, "end_seconds": 50},
        "style": "dense",
        "language": "zh-CN",
        "n": 2,
        "return_segments": true
    }))
    .unwrap();
    assert_eq!(request.style, Some(AudioCaptionStyle::Dense));
    assert!(request.wants_segments());
    assert_eq!(request.candidate_count(), 2);
    let minimal =
        AudioCaptionRequest::from_json(json!({"exact_model": "futga-7b@local", "audio": audio}))
            .unwrap();
    assert!(!minimal.wants_segments());
    assert_eq!(minimal.candidate_count(), 1);
    assert_eq!(ApiType::AudioCaption.typed_method(), ai_methods::AUDIO_CAPTION);
    assert_eq!(ApiType::AudioCaption.capability(), Capability::Audio);
    assert!(ai_methods::is_ai_method(ai_methods::AUDIO_CAPTION));
    for (field, value) in [
        ("time_range", json!({"start_seconds": -1, "end_seconds": 5})),
        ("time_range", json!({"start_seconds": 5, "end_seconds": 5})),
        ("time_range", json!({"start_seconds": 8, "end_seconds": 5})),
        ("n", json!(0)),
        ("style", json!("verbose")),
        ("language", json!("Chinese")),
        ("language", json!("zh_CN")),
        ("prompt", json!("describe the drums")),
    ] {
        let mut params = json!({"exact_model": "futga-7b@local", "audio": audio});
        params[field] = value;
        assert!(
            AudioCaptionRequest::from_json(params.clone()).is_err(),
            "{params}"
        );
    }
    let response: AudioCaptionResponse = serde_json::from_value(json!({
        "task_id": "task-001",
        "status": "succeeded",
        "captions": [{"text": "Strings, then brass.", "segments": [
            {"start_seconds": 30, "end_seconds": 42, "text": "Strings repeat."},
            {"start_seconds": 42, "end_seconds": 50, "text": "Brass enters."}
        ]}]
    }))
    .unwrap();
    assert_eq!(response.captions[0].segments.as_ref().unwrap().len(), 2);
    let plain = json!({"task_id": "t", "status": "succeeded", "captions": [{"text": "Calm piano."}]});
    let decoded: AudioCaptionResponse = serde_json::from_value(plain.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), plain);
}

#[test]
fn voice_create_takes_a_zone_object_and_its_transcript() {
    let audio = json!({"kind": "base64", "mime": "audio/wav", "data_base64": "UklGRg=="});
    let request = AudioVoiceCreateRequest::from_json(json!({
        "exact_model": "qwen3-tts@local",
        "reference_audio": audio,
        "reference_text": "I recorded this at home.",
        "name": "My voice"
    }))
    .unwrap();
    assert_eq!(request.name.as_deref(), Some("My voice"));
    for invalid in [
        json!({"exact_model": "qwen3-tts", "reference_audio": audio, "reference_text": "x"}),
        json!({"exact_model": "qwen3-tts@local", "reference_audio": audio, "reference_text": "  "}),
        json!({"exact_model": "qwen3-tts@local", "reference_text": "x",
            "reference_audio": {"kind": "url", "url": "https://example.com/a.wav"}}),
        json!({"exact_model": "qwen3-tts@local", "reference_audio": audio,
            "reference_text": "x", "voice_id": "alloy"}),
    ] {
        assert!(AudioVoiceCreateRequest::from_json(invalid).is_err());
    }
}

#[test]
fn helpers_reject_exact_model_and_legacy_envelopes() {
    assert!(LlmChatHelperRequest::from_json(json!({
        "logical_model": "llm.chat",
        "exact_model": "gpt@provider",
        "messages": []
    }))
    .is_err());
    assert!(TextToImageHelperRequest::from_json(json!({
        "capability": "image",
        "model": {"alias": "image.txt2img"},
        "payload": {"text": "fox"}
    }))
    .is_err());
    assert!(RouteResolveRequest::from_json(json!({
        "api_type": "llm",
        "logical_model": "gpt@provider"
    }))
    .is_err());
}

#[test]
fn trace_id_round_trips_on_route_inference_and_helpers() {
    let mut route = RouteResolveRequest::new(ApiType::Llm, "llm.chat");
    route.trace_id = Some("trace-route".to_string());
    let route = RouteResolveRequest::from_json(serde_json::to_value(route).unwrap()).unwrap();
    assert_eq!(route.trace_id.as_deref(), Some("trace-route"));

    let mut chat = LlmChatInvokeRequest::new("gpt@provider", Vec::new());
    chat.trace_id = Some("trace-chat".to_string());
    let call = AiccCall::from_method_and_params(
        ai_methods::CHAT_COMPLETIONS_CREATE,
        serde_json::to_value(chat).unwrap(),
    )
    .unwrap();
    assert_eq!(call.trace_id(), Some("trace-chat"));

    let mut image = TextToImageInvokeRequest::new("image@provider", "fox");
    image.trace_id = Some("trace-image".to_string());
    assert_eq!(
        TextToImageInvokeRequest::from_json(serde_json::to_value(image).unwrap())
            .unwrap()
            .trace_id
            .as_deref(),
        Some("trace-image")
    );

    let mut chat_helper = LlmChatHelperRequest::new("llm.chat", Vec::new());
    chat_helper.trace_id = Some("trace-chat-helper".to_string());
    assert_eq!(
        LlmChatHelperRequest::from_json(serde_json::to_value(chat_helper).unwrap())
            .unwrap()
            .trace_id
            .as_deref(),
        Some("trace-chat-helper")
    );

    let mut image_helper = TextToImageHelperRequest::new("image.generate", "fox");
    image_helper.trace_id = Some("trace-image-helper".to_string());
    assert_eq!(
        TextToImageHelperRequest::from_json(serde_json::to_value(image_helper).unwrap())
            .unwrap()
            .trace_id
            .as_deref(),
        Some("trace-image-helper")
    );
}

#[test]
fn execution_mode_defaults_is_strict_and_round_trips_on_canonical_requests() {
    let route = RouteResolveRequest::from_json(json!({
        "api_type": "llm",
        "logical_model": "llm.chat"
    }))
    .unwrap();
    assert_eq!(route.execution_mode, AiccExecutionMode::Immediate);
    assert_eq!(
        serde_json::to_value(&route).unwrap()["execution_mode"],
        "immediate"
    );

    let mut chat = LlmChatInvokeRequest::new("gpt@provider", Vec::new());
    chat.execution_mode = AiccExecutionMode::Stream;
    let chat = LlmChatInvokeRequest::from_json(serde_json::to_value(chat).unwrap()).unwrap();
    assert_eq!(chat.execution_mode, AiccExecutionMode::Stream);
    assert_eq!(
        AiccCall::ChatCompletionsCreate(chat).execution_mode(),
        AiccExecutionMode::Stream
    );

    let embedding = EmbeddingTextRequest::from_json(json!({
        "exact_model": "embedding@provider",
        "items": []
    }))
    .unwrap();
    assert_eq!(embedding.execution_mode, AiccExecutionMode::Immediate);

    let mut chat_helper = LlmChatHelperRequest::new("llm.chat", Vec::new());
    chat_helper.execution_mode = AiccExecutionMode::Stream;
    assert_eq!(
        LlmChatHelperRequest::from_json(serde_json::to_value(chat_helper).unwrap())
            .unwrap()
            .execution_mode,
        AiccExecutionMode::Stream
    );

    let mut image_helper = TextToImageHelperRequest::new("image.generate", "fox");
    image_helper.execution_mode = AiccExecutionMode::Stream;
    assert_eq!(
        TextToImageHelperRequest::from_json(serde_json::to_value(image_helper).unwrap())
            .unwrap()
            .execution_mode,
        AiccExecutionMode::Stream
    );

    assert!(LlmChatInvokeRequest::from_json(json!({
        "exact_model": "gpt@provider",
        "messages": [],
        "execution_mode": "native_task"
    }))
    .is_err());
    assert!(RouteResolveRequest::from_json(json!({
        "api_type": "llm",
        "logical_model": "llm.chat",
        "execution_mode": "streaming"
    }))
    .is_err());

    assert_eq!(
        AiccErrorCode::UnsupportedExecutionMode.as_str(),
        "unsupported_execution_mode"
    );
    assert_eq!(
        serde_json::to_value(AiccErrorCode::UnsupportedExecutionMode).unwrap(),
        json!("unsupported_execution_mode")
    );
    let error = AiccError::new(
        AiccErrorCode::UnsupportedExecutionMode,
        "requested execution mode is unsupported",
    );
    assert_eq!(
        AiccError::from_krpc_error(&error.to_krpc_error()),
        Some(error)
    );
}

#[test]
fn stable_error_round_trips_through_krpc() {
    let error = AiccError {
        code: AiccErrorCode::ProviderError,
        message: "rate limited".to_string(),
        provider_code: Some("openai/rate_limit".to_string()),
        retriable: true,
        details: Some(json!({"request_id": "req-1"})),
    };
    assert_eq!(error.to_task_event_data()["code"], "provider_error");
    let krpc_error = error.to_krpc_error();
    assert_eq!(AiccError::from_krpc_error(&krpc_error), Some(error));
}

#[test]
fn context_length_exceeded_has_its_own_wire_code() {
    let error = AiccError::new(AiccErrorCode::ContextLengthExceeded, "context is too long");
    assert_eq!(
        error.to_task_event_data()["code"],
        "context_length_exceeded"
    );
    assert_eq!(
        serde_json::to_value(AiccErrorCode::ContextLengthExceeded).unwrap(),
        AiccErrorCode::ContextLengthExceeded.as_str()
    );
    assert_eq!(
        AiccError::from_krpc_error(&error.to_krpc_error()),
        Some(error)
    );
}

#[test]
fn canonical_reload_is_the_only_reload_method() {
    assert_eq!(
        ai_methods::SERVICE_RELOAD_SETTINGS,
        "service.reload_settings"
    );
    assert!(!ai_methods::is_aicc_core_method("reload_settings"));
    assert!(!ai_methods::is_aicc_core_method("service.reaload_settings"));
}

struct TypedHandler;

#[async_trait]
impl AiccHandler for TypedHandler {
    async fn handle_lookup_inference(
        &self,
        request: InferenceLookupRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<InferenceLookupResponse, RPCErrors> {
        assert_eq!(request.method, ai_methods::HELPER_LLM_CHAT);
        assert_eq!(request.idempotency_key, "turn-1");
        Ok(InferenceLookupResponse {
            task_id: Some("task-1".into()),
            state: InferenceState::Cancelled,
            upstream_cancel: UpstreamCancelStatus::Unknown,
            usage_status: InferenceUsageStatus::Reported,
            usage: Some(AiUsage {
                total_tokens: Some(12),
                ..Default::default()
            }),
        })
    }

    async fn handle_cancel(
        &self,
        task_id: &str,
        _ctx: RPCContext,
    ) -> std::result::Result<CancelResponse, RPCErrors> {
        Ok(CancelResponse::new(task_id.to_string(), true))
    }

    async fn handle_embedding_text(
        &self,
        request: EmbeddingTextRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<EmbeddingTextResponse, RPCErrors> {
        let mut response = EmbeddingTextResponse::new("task-1", AiMethodStatus::Succeeded);
        response.data.push(EmbeddingValue {
            index: 0,
            id: request
                .trace_id
                .or_else(|| Some(request.items.len().to_string())),
            embedding: vec![0.25, 0.75],
            embedding_space_id: "test:2:cosine:v1".to_string(),
        });
        Ok(response)
    }
}

#[tokio::test]
async fn lookup_is_a_strict_non_inference_method() {
    assert!(ai_methods::is_aicc_core_method(
        ai_methods::INFERENCE_LOOKUP
    ));
    assert!(!ai_methods::is_ai_method(ai_methods::INFERENCE_LOOKUP));
    let params = json!({"method": "helper.llm_chat", "idempotency_key": "turn-1"});
    let mut invalid = params.clone();
    invalid["messages"] = json!([]);
    assert!(InferenceLookupRequest::from_json(invalid).is_err());
    let request = InferenceLookupRequest::from_json(params).unwrap();
    let client = AiccClient::new_in_process(Box::new(TypedHandler));
    let response = client.lookup_inference(request).await.unwrap();
    assert_eq!(
        serde_json::to_value(response).unwrap(),
        json!({
            "task_id": "task-1", "state": "cancelled", "upstream_cancel": "unknown",
            "usage_status": "reported", "usage": {"total_tokens":12}
        })
    );
}

#[tokio::test]
async fn typed_client_and_server_dispatch_without_generic_envelope() {
    let request = EmbeddingTextRequest::new(
        "embed@test",
        vec![EmbeddingTextItem::Text {
            text: "hello".to_string(),
            id: None,
        }],
    );
    let mut request = request;
    request.trace_id = Some("trace-body".to_string());
    let client = AiccClient::new_in_process(Box::new(TypedHandler));
    let response = client.embedding_text(request.clone()).await.unwrap();
    assert_eq!(response.data[0].embedding, vec![0.25, 0.75]);
    assert_eq!(response.data[0].id.as_deref(), Some("trace-body"));

    let server = AiccServerHandler::new(TypedHandler);
    let response = server
        .handle_rpc_call(
            RPCRequest {
                method: ai_methods::EMBEDDING_TEXT.to_string(),
                params: serde_json::to_value(request).unwrap(),
                seq: 7,
                token: None,
                trace_id: Some("trace-1".to_string()),
            },
            "127.0.0.1".parse().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.seq, 7);

    let legacy_reload = server
        .handle_rpc_call(
            RPCRequest {
                method: "reload_settings".to_string(),
                params: json!({}),
                seq: 8,
                token: None,
                trace_id: None,
            },
            "127.0.0.1".parse().unwrap(),
        )
        .await;
    assert!(matches!(legacy_reload, Err(RPCErrors::UnknownMethod(_))));
}

#[test]
fn management_requests_are_strict_and_methods_are_canonical() {
    for method in [
        ai_methods::PROVIDER_PREVIEW_RULES,
        ai_methods::PROVIDER_CATALOG,
        ai_methods::PROTOCOL_ADAPTER_LIST,
        ai_methods::PROVIDER_PROBE,
        ai_methods::PROVIDER_VALIDATE,
        ai_methods::PROVIDER_ADD,
        ai_methods::PROVIDER_DELETE,
        ai_methods::PROVIDER_REFRESH_MODELS,
        ai_methods::USAGE_QUERY,
        ai_methods::TRACE_QUERY,
        ai_methods::ROUTING_GET,
        ai_methods::ROUTING_UPDATE,
        ai_methods::ROUTING_PREVIEW,
        ai_methods::EVENTS_LIST,
    ] {
        assert!(ai_methods::is_management_method(method));
    }

    let commands: Vec<AiccRoutingCommand> = serde_json::from_value(json!([
        {"kind": "vendor_factor", "vendor": "claude", "factor": 1.5},
        {"kind": "spec_factor", "spec": "llm.gpt-pro", "factor": 0.5},
        {"kind": "model_factor", "vendor": "openai", "model": "gpt-5.6", "factor": 2.0},
        {"kind": "item_weight", "path": "llm.chat", "item": "gpt-pro", "weight": 3.0}
    ]))
    .unwrap();
    assert!(commands.iter().all(|command| command.validate().is_ok()));
    assert!(!commands[0].same_subject(&commands[1]));
    assert!(serde_json::from_value::<AiccRoutingCommand>(
        json!({"kind": "vendor_factor", "vendor": "claude", "factor": 1.5, "extra": 1})
    )
    .is_err());
    assert!(AiccRoutingCommand::VendorFactor {
        vendor: "claude".into(),
        factor: -1.0
    }
    .validate()
    .is_err());
    let update = RoutingUpdateRequest::with_routing_commands(3, commands);
    let value = serde_json::to_value(&update).unwrap();
    assert!(value.get("provider_weights").is_none());
    assert_eq!(RoutingUpdateRequest::from_json(value).unwrap(), update);
    assert!(
        RoutingPreviewRequest::from_json(json!({"paths": ["llm.chat"], "explain": true}))
            .is_ok()
    );
    assert_eq!(
        RoutingPreviewRequest::from_json(json!({"view": "group:code"}))
            .unwrap()
            .view
            .as_deref(),
        Some("group:code")
    );
    assert!(RoutingPreviewRequest::from_json(json!({"unknown": true})).is_err());
    assert!(EventsListRequest::from_json(json!({"limit": 10})).is_ok());

    let request = ProviderAddRequest::new(
        "openai-main",
        ProviderInstanceType::CloudApi,
        "openai",
        "https://api.openai.com/v1",
        serde_json::from_value(json!({"api_token": {"inline_secret": "redacted"}})).unwrap(),
    );
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(ProviderAddRequest::from_json(value).unwrap(), request);
    assert!(ProviderAddRequest::from_json(json!({
        "provider_instance_name": "openai-main",
        "provider_type": "cloud_api",
        "provider_profile_id": "openai",
        "base_url": "https://api.openai.com/v1",
        "credentials": {},
        "endpoint": "https://legacy.invalid"
    }))
    .is_err());
    assert!(QueryUsageRequest::from_json(json!({
        "time_range": {"kind": "last30d"},
        "filters": {"unknown_filter": "value"}
    }))
    .is_err());
    assert!(QueryRouteTraceRequest::from_json(json!({"unknown": true})).is_err());
    assert!(QueryRouteTraceRequest::from_json(json!({
        "api_type": "llm",
        "limit": 5
    }))
    .is_err());
    let trace_query = QueryRouteTraceRequest::from_json(json!({
        "api_types": ["llm"],
        "limit": 5
    }))
    .unwrap();
    assert_eq!(trace_query.api_types, vec!["llm"]);

    let provider_weights = BTreeMap::from([("openai-main".to_string(), 1.5)]);
    let request = RoutingUpdateRequest::new(12, provider_weights.clone());
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(RoutingUpdateRequest::from_json(value).unwrap(), request);
    assert!(RoutingGetRequest::from_json(json!({"unknown": true})).is_err());
    assert!(RoutingUpdateRequest::from_json(json!({
        "settings_revision": 12,
        "provider_weights": provider_weights,
        "merge": true
    }))
    .is_err());

    let clear_request = RoutingUpdateRequest::new(12, BTreeMap::new());
    assert!(
        RoutingUpdateRequest::from_json(serde_json::to_value(clear_request).unwrap())
            .unwrap()
            .provider_weights
            .is_some_and(|weights| weights.is_empty())
    );

    let response = RoutingGetResponse {
        settings_revision: 12,
        routing: AiccRouteOverlay::default(),
        command_status: Vec::new(),
    };
    let value = serde_json::to_value(&response).unwrap();
    assert_eq!(
        serde_json::from_value::<RoutingGetResponse>(value).unwrap(),
        response
    );
    assert!(serde_json::from_value::<RoutingGetResponse>(json!({
        "settings_revision": 12,
        "routing": {},
        "unknown": true
    }))
    .is_err());

    let response = RoutingUpdateResponse {
        ok: true,
        settings_revision: 13,
        routing: AiccRouteOverlay {
            provider_weights: BTreeMap::from([("openai-main".to_string(), 1.5)]),
            ..Default::default()
        },
    };
    let value = serde_json::to_value(&response).unwrap();
    assert_eq!(
        serde_json::from_value::<RoutingUpdateResponse>(value).unwrap(),
        response
    );
    assert!(serde_json::from_value::<ProviderDeleteResponse>(json!({
        "ok": false,
        "reason": "provider_not_found"
    }))
    .is_ok());
}

#[test]
fn metadata_feed_status_rejects_unknown_fields() {
    let status = MetadataFeedStatus {
        generation: 42,
        feed: json!({"namespace": "aicc"}),
        providers: vec![MetadataProviderStatus {
            provider_instance_name: "openai-main".to_string(),
            metadata_applied_seq: 41,
            routable: true,
            last_error: None,
        }],
    };
    let value = serde_json::to_value(&status).unwrap();
    assert_eq!(value["providers"][0]["metadata_applied_seq"], 41);
    assert_eq!(
        serde_json::from_value::<MetadataFeedStatus>(value).unwrap(),
        status
    );
    assert!(serde_json::from_value::<MetadataFeedStatus>(json!({
        "generation": 1, "feed": {}, "providers": [], "metadata_target_seq": 1
    }))
    .is_err());
}

#[test]
fn every_aicc_error_travels_as_a_detailed_error_with_its_code() {
    let mut error = AiccError::new(AiccErrorCode::QuotaExhausted, "a usage limit is used up");
    error.details = Some(json!({"blocking": []}));
    let wire = error.to_krpc_error();
    let RPCErrors::Detailed(detail) = &wire else {
        panic!("quota refusals are detailed errors");
    };
    assert_eq!(detail.code, "quota_exhausted");
    assert_eq!(AiccError::from_krpc_error(&wire), Some(error));

    // Not only policy refusals: every code, including the ones that used
    // to travel as ReasonError / ParseRequestError / NoPermission text.
    for code in [
        AiccErrorCode::InvalidRequest,
        AiccErrorCode::InvalidModelName,
        AiccErrorCode::NoCandidateModel,
        AiccErrorCode::UnsupportedOperation,
        AiccErrorCode::ProviderError,
        AiccErrorCode::PolicyDenied,
        AiccErrorCode::SettingsRevisionConflict,
        AiccErrorCode::InternalError,
    ] {
        let mut other = AiccError::new(code, "failed");
        other.retriable = code == AiccErrorCode::ProviderError;
        let wire = other.to_krpc_error();
        let RPCErrors::Detailed(detail) = &wire else {
            panic!("{} is not a detailed error", code.as_str());
        };
        assert_eq!(detail.code, code.as_str());
        assert_eq!(detail.message, "failed");
        assert_eq!(detail.data.as_ref().unwrap()["code"], code.as_str());
        assert_eq!(AiccError::from_krpc_error(&wire), Some(other));
    }

    // Text errors never carry an AICC error, even when the text is JSON.
    let text = serde_json::to_string(&AiccError::new(AiccErrorCode::Timeout, "slow")).unwrap();
    assert_eq!(
        AiccError::from_krpc_error(&RPCErrors::ReasonError(text)),
        None
    );
}

#[test]
fn policy_money_is_currency_explicit_and_strict() {
    let money = Money::new(12.5, "USD");
    let policy = AiccPolicyConfig {
        max_estimated_cost: Some(LockedValue::locked(money.clone())),
        ..Default::default()
    };
    let value = serde_json::to_value(&policy).unwrap();
    assert_eq!(value["max_estimated_cost"]["value"], json!(money));
    assert!(value.get("max_estimated_cost_usd").is_none());
    assert!(serde_json::from_value::<AiccPolicyConfig>(json!({
        "max_estimated_cost_usd": 0.25
    }))
    .is_err());

    let route_policy = RoutePolicy {
        max_cost: Some(Money::new(0.25, "USD")),
        ..Default::default()
    };
    let value = serde_json::to_value(route_policy).unwrap();
    assert_eq!(
        value["max_cost"],
        json!({"amount": 0.25, "currency": "USD"})
    );
    assert!(value.get("max_cost_usd").is_none());
    assert!(serde_json::from_value::<RoutePolicy>(json!({
        "max_cost_usd": 0.25
    }))
    .is_err());

    assert!(serde_json::from_value::<Money>(json!({
        "amount": 1.0,
        "currency": "USD",
        "unit": "dollar"
    }))
    .is_err());
}

fn provider_instance_view(enabled: bool) -> ProviderInstanceView {
    ProviderInstanceView {
        resolved_model_rules: BTreeMap::new(),
        discovered_model_ids: BTreeSet::new(),
        rules_catalog: None,
        provider_rules_id: None,
        instance_rules: None,
        provider_instance_name: "openai-main".to_string(),
        provider_type: ProviderInstanceType::CloudApi,
        provider_profile_id: "openai".to_string(),
        protocol_adapter_id: "openai-responses".to_string(),
        protocol_adapters: Vec::new(),
        base_url: "https://api.openai.com/v1".to_string(),
        operation_base_urls: BTreeMap::new(),
        enabled,
        marked_faulty: false,
        upstream: None,
        auth: ProviderInstanceAuthView {
            mode: Some(ProviderInstanceAuthMode::ApiKey),
            credential_kind: Some("bearer".to_string()),
            configured: true,
        },
        inventory: ProviderInstanceInventoryView {
            filtered_capabilities: Vec::new(),
            unmatched_models: Vec::new(),
            unavailable_presets: Vec::new(),
            unpriced_models: Vec::new(),
            state: if enabled {
                ProviderInstanceInventoryState::Loaded
            } else {
                ProviderInstanceInventoryState::Disabled
            },
            revision: enabled.then(|| "inventory-1".to_string()),
            model_count: u64::from(enabled),
            updated_at_ms: enabled.then_some(1_750_000_000_000),
        },
        health: ProviderInstanceHealthView {
            state: if enabled {
                ProviderInstanceHealthState::Healthy
            } else {
                ProviderInstanceHealthState::Disabled
            },
            checked_at_ms: enabled.then_some(1_750_000_000_000),
        },
    }
}

#[test]
fn provider_list_view_is_typed_revisioned_and_secret_free() {
    let response = ProviderListResponse {
        providers: vec![provider_instance_view(false)],
        settings_revision: 12,
        inventory_revision: "inventory-1".to_string(),
    };
    let value = serde_json::to_value(&response).unwrap();
    assert_eq!(value["settings_revision"], 12);
    assert_eq!(value["providers"][0]["inventory"]["state"], "disabled");
    assert_eq!(value["providers"][0]["health"]["state"], "disabled");
    let wire = serde_json::to_string(&value).unwrap();
    assert!(!wire.contains("credential_ref"));
    assert!(!wire.contains("secret"));
    assert_eq!(
        serde_json::from_value::<ProviderListResponse>(value).unwrap(),
        response
    );
    assert!(serde_json::from_value::<ProviderListResponse>(json!({
        "providers": [],
        "inventory_revision": "inventory-1"
    }))
    .is_err());
}

#[test]
fn provider_list_view_carries_what_the_sn_answered() {
    let plain = serde_json::to_value(provider_instance_view(true)).unwrap();
    assert!(plain.get("upstream").is_none());
    assert_eq!(
        serde_json::from_value::<ProviderInstanceView>(plain)
            .unwrap()
            .upstream,
        None
    );

    let mut assigned = provider_instance_view(true);
    assigned.upstream = Some(crate::SnProviderProfileResp {
        state: crate::SnProviderState::Ready,
        base_url: Some("https://aicc-2.example.com/kapi/aicc".to_string()),
        recharge_url: Some("https://sn.example.com/recharge".to_string()),
        manage_url: None,
        message: None,
    });
    let value = serde_json::to_value(&assigned).unwrap();
    assert_eq!(
        value["upstream"],
        json!({
            "state": "ready",
            "base_url": "https://aicc-2.example.com/kapi/aicc",
            "recharge_url": "https://sn.example.com/recharge"
        })
    );
    assert_eq!(
        serde_json::from_value::<ProviderInstanceView>(value).unwrap(),
        assigned
    );

    let mut waiting = serde_json::to_value(provider_instance_view(true)).unwrap();
    waiting["upstream"] = json!({ "state": "pending", "message": "Opening AI access" });
    let waiting = serde_json::from_value::<ProviderInstanceView>(waiting).unwrap();
    let upstream = waiting.upstream.unwrap();
    assert_eq!(upstream.state, crate::SnProviderState::Pending);
    assert_eq!(upstream.base_url, None);
    assert_eq!(upstream.message.as_deref(), Some("Opening AI access"));
}

#[test]
fn settings_revision_conflict_has_stable_code_and_details() {
    let error = AiccError::settings_revision_conflict(12, 13);
    assert_eq!(
        serde_json::to_value(error.code).unwrap(),
        "settings_revision_conflict"
    );
    assert_eq!(error.code.as_str(), "settings_revision_conflict");
    assert_eq!(
        error.details,
        Some(json!({
            "expected_revision": 12,
            "actual_revision": 13
        }))
    );
    assert_eq!(
        AiccError::from_krpc_error(&error.to_krpc_error()),
        Some(error)
    );
}

struct ManagementHandler;

#[async_trait]
impl AiccHandler for ManagementHandler {
    async fn handle_cancel(
        &self,
        task_id: &str,
        _ctx: RPCContext,
    ) -> std::result::Result<CancelResponse, RPCErrors> {
        Ok(CancelResponse::new(task_id.to_string(), true))
    }

    async fn handle_get_routing(
        &self,
        _request: RoutingGetRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<RoutingGetResponse, RPCErrors> {
        Ok(RoutingGetResponse {
            settings_revision: 12,
            routing: AiccRouteOverlay::default(),
            command_status: Vec::new(),
        })
    }

    async fn handle_update_routing(
        &self,
        request: RoutingUpdateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<RoutingUpdateResponse, RPCErrors> {
        Ok(RoutingUpdateResponse {
            ok: true,
            settings_revision: request.settings_revision + 1,
            routing: AiccRouteOverlay {
                provider_weights: request.provider_weights.unwrap_or_default(),
                ..Default::default()
            },
        })
    }

    async fn handle_provider_catalog(
        &self,
        _request: ProviderCatalogRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderCatalogResponse, RPCErrors> {
        Ok(ProviderCatalogResponse::default())
    }

    async fn handle_list_protocol_adapters(
        &self,
        _request: ProtocolAdapterListRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProtocolAdapterListResponse, RPCErrors> {
        Ok(ProtocolAdapterListResponse::default())
    }

    async fn handle_probe_provider(
        &self,
        request: ProviderProbeRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderProbeResponse, RPCErrors> {
        Ok(ProviderProbeResponse {
            base_url: request.base_url,
            ..Default::default()
        })
    }

    async fn handle_validate_provider(
        &self,
        _request: ProviderValidateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderValidateResponse, RPCErrors> {
        Ok(ProviderValidateResponse::default())
    }

    async fn handle_add_provider(
        &self,
        request: ProviderAddRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderAddResponse, RPCErrors> {
        Ok(ProviderAddResponse {
            ok: true,
            provider_instance_name: request.provider_instance_name,
            settings_revision: 1,
            reload: ProviderReloadResult {
                ok: true,
                providers_registered: 1,
            },
        })
    }

    async fn handle_list_providers(
        &self,
        _request: ProviderListRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderListResponse, RPCErrors> {
        Ok(ProviderListResponse {
            providers: vec![provider_instance_view(true)],
            settings_revision: 12,
            inventory_revision: "inventory-1".to_string(),
        })
    }

    async fn handle_delete_provider(
        &self,
        request: ProviderDeleteRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderDeleteResponse, RPCErrors> {
        Ok(ProviderDeleteResponse {
            ok: true,
            provider_instance_name: Some(request.provider_instance_name),
            settings_revision: Some(2),
            reload: None,
            reason: None,
        })
    }

    async fn handle_refresh_provider_models(
        &self,
        request: ProviderRefreshModelsRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderRefreshModelsResponse, RPCErrors> {
        Ok(ProviderRefreshModelsResponse {
            unmatched_count: 0,
            ok: true,
            provider_instance_name: request.provider_instance_name,
            inventory_revision: "inventory-1".to_string(),
        })
    }

    async fn handle_query_usage(
        &self,
        _request: QueryUsageRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<QueryUsageResponse, RPCErrors> {
        Ok(QueryUsageResponse::default())
    }

    async fn handle_query_trace(
        &self,
        _request: QueryRouteTraceRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<QueryRouteTraceResponse, RPCErrors> {
        Ok(QueryRouteTraceResponse::default())
    }
}

fn provider_validate_request() -> ProviderValidateRequest {
    ProviderValidateRequest::new(
        ProviderInstanceType::CloudApi,
        "openai",
        "https://api.openai.com/v1",
        serde_json::from_value(json!({"api_token": {"inline_secret": "redacted"}})).unwrap(),
    )
}

fn provider_add_request() -> ProviderAddRequest {
    ProviderAddRequest::new(
        "openai-main",
        ProviderInstanceType::CloudApi,
        "openai",
        "https://api.openai.com/v1",
        serde_json::from_value(json!({"api_token": {"inline_secret": "redacted"}})).unwrap(),
    )
}

#[tokio::test]
async fn management_client_and_server_dispatch_all_canonical_methods() {
    let client = AiccClient::new_in_process(Box::new(ManagementHandler));
    let routing = client.get_routing(RoutingGetRequest::new()).await.unwrap();
    assert_eq!(routing.settings_revision, 12);
    let routing = client
        .update_routing(RoutingUpdateRequest::new(12, BTreeMap::new()))
        .await
        .unwrap();
    assert_eq!(routing.settings_revision, 13);
    assert!(routing.routing.provider_weights.is_empty());
    client
        .provider_catalog(ProviderCatalogRequest::new())
        .await
        .unwrap();
    client
        .list_protocol_adapters(ProtocolAdapterListRequest::new())
        .await
        .unwrap();
    let probe = client
        .probe_provider(ProviderProbeRequest::new("http://127.0.0.1:4000"))
        .await
        .unwrap();
    assert_eq!(probe.base_url, "http://127.0.0.1:4000");
    client
        .validate_provider(provider_validate_request())
        .await
        .unwrap();
    client.add_provider(provider_add_request()).await.unwrap();
    let providers = client
        .list_providers(ProviderListRequest::new(None))
        .await
        .unwrap();
    assert_eq!(providers.settings_revision, 12);
    assert_eq!(providers.providers[0].provider_instance_name, "openai-main");
    client
        .delete_provider(ProviderDeleteRequest::new("openai-main"))
        .await
        .unwrap();
    client
        .refresh_provider_models(ProviderRefreshModelsRequest::new("openai-main"))
        .await
        .unwrap();
    client
        .query_usage(QueryUsageRequest::new(crate::UsageQueryTimeRange::Last30d))
        .await
        .unwrap();
    client
        .query_trace(QueryRouteTraceRequest::new())
        .await
        .unwrap();

    let calls = [
        (
            ai_methods::ROUTING_GET,
            serde_json::to_value(RoutingGetRequest::new()).unwrap(),
        ),
        (
            ai_methods::ROUTING_UPDATE,
            serde_json::to_value(RoutingUpdateRequest::new(12, BTreeMap::new())).unwrap(),
        ),
        (
            ai_methods::PROVIDER_CATALOG,
            serde_json::to_value(ProviderCatalogRequest::new()).unwrap(),
        ),
        (
            ai_methods::PROTOCOL_ADAPTER_LIST,
            serde_json::to_value(ProtocolAdapterListRequest::new()).unwrap(),
        ),
        (
            ai_methods::PROVIDER_PROBE,
            serde_json::to_value(ProviderProbeRequest::new("http://127.0.0.1:4000")).unwrap(),
        ),
        (
            ai_methods::PROVIDER_VALIDATE,
            serde_json::to_value(provider_validate_request()).unwrap(),
        ),
        (
            ai_methods::PROVIDER_ADD,
            serde_json::to_value(provider_add_request()).unwrap(),
        ),
        (
            ai_methods::PROVIDER_LIST,
            serde_json::to_value(ProviderListRequest::new(None)).unwrap(),
        ),
        (
            ai_methods::PROVIDER_DELETE,
            serde_json::to_value(ProviderDeleteRequest::new("openai-main")).unwrap(),
        ),
        (
            ai_methods::PROVIDER_REFRESH_MODELS,
            serde_json::to_value(ProviderRefreshModelsRequest::new("openai-main")).unwrap(),
        ),
        (
            ai_methods::USAGE_QUERY,
            serde_json::to_value(QueryUsageRequest::new(crate::UsageQueryTimeRange::Last30d))
                .unwrap(),
        ),
        (
            ai_methods::TRACE_QUERY,
            serde_json::to_value(QueryRouteTraceRequest::new()).unwrap(),
        ),
    ];
    let server = AiccServerHandler::new(ManagementHandler);
    for (seq, (method, params)) in calls.into_iter().enumerate() {
        let response = server
            .handle_rpc_call(
                RPCRequest {
                    method: method.to_string(),
                    params,
                    seq: seq as u64,
                    token: None,
                    trace_id: Some(format!("management-{seq}")),
                },
                "127.0.0.1".parse().unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.seq, seq as u64);
    }
}

#[test]
fn a_route_trace_reads_fields_it_does_not_know_and_omits_unset_ones() {
    use crate::{RouteFallbackKind, RouteUsecaseLayer};
    let plain = RouteTrace {
        final_model: Some("sd@b".into()),
        ..RouteTrace::default()
    };
    assert_eq!(
        serde_json::to_value(&plain).unwrap(),
        json!({"attempts": [], "final_model": "sd@b"})
    );
    let routed: RouteTrace = serde_json::from_value(json!({
        "attempts": [],
        "final_model": "sd@b",
        "usecase_layer": "app_group",
        "route_group_ignored": true,
        "fallback": {"kind": "coverage", "from": "llm.chat", "to": "llm.fallback", "later": 1},
        "a_later_field": {"any": "shape"}
    }))
    .unwrap();
    assert_eq!(routed.usecase_layer, Some(RouteUsecaseLayer::AppGroup));
    assert!(routed.route_group_ignored);
    assert_eq!(routed.fallback.unwrap().kind, RouteFallbackKind::Coverage);
    for (layer, name) in [
        (RouteUsecaseLayer::Default, "default"),
        (RouteUsecaseLayer::Zone, "zone"),
        (RouteUsecaseLayer::UserGroup, "user_group"),
        (RouteUsecaseLayer::User, "user"),
        (RouteUsecaseLayer::AppGroup, "app_group"),
        (RouteUsecaseLayer::RouteGroup, "route_group"),
    ] {
        assert_eq!(serde_json::to_value(layer).unwrap(), json!(name));
    }
}
