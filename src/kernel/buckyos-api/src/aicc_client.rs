use crate::aicc_usage_log::{
    QueryRouteTraceRequest, QueryRouteTraceResponse, QueryUsageRequest, QueryUsageResponse,
};
use crate::{
    policy_methods, video_error, AiccListView, AiccOnBehalfOf, AppDoc, AppType, DecisionAnswer,
    DecisionQuestion, DecisionRequirements, GeneratedVideo, PolicyStatusRequest,
    PolicyStatusResponse, SelectorType, VideoGenerateHelperRequest, VideoGenerateRequest, VideoGenerationRequirement,
    VideoOutputSpec, AICC_ON_BEHALF_OF_PARAM,
};
use ::kRPC::*;
use async_trait::async_trait;
use name_lib::DID;
use ndn_lib::ObjId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;

/// Persisted envelope at `services/aicc/settings`. Provider-management RPCs exchange the payload.
#[derive(Serialize, Deserialize)]
#[serde(tag = "schema")]
pub enum StoredAiccSettings<T> {
    #[serde(rename = "buckyos.aicc.settings.v1")]
    V1(T),
}

pub const AICC_SERVICE_UNIQUE_ID: &str = "aicc";
pub const AICC_SERVICE_SERVICE_NAME: &str = "aicc";
pub const AICC_SERVICE_SERVICE_PORT: u16 = 4040;

/// `user/aicc/<user>/outputs`: what a call produced for its user, kept
/// [`AICC_OUTPUTS_TTL_DAYS`]; whoever keeps a result longer copies it into its own bucket.
pub const AICC_BUCKET_OUTPUTS: &str = "outputs";
/// `user/aicc/<user>/inputs`: files uploaded for a call or derived from its inputs.
pub const AICC_BUCKET_INPUTS: &str = "inputs";
pub const AICC_OUTPUTS_TTL_DAYS: u32 = 7;
pub const AICC_INPUTS_TTL_DAYS: u32 = 1;
/// Per-user app pool over `outputs` + `inputs`.
pub const AICC_STORAGE_QUOTA_MIB: u64 = 8192;

pub fn aicc_bucket_decls() -> HashMap<String, crate::bucket_client::BucketDecl> {
    use crate::bucket_client::{BucketDecl, BucketKind, BucketScope, DataPolicy};
    let temp = |days| BucketDecl {
        kind: BucketKind::Data,
        data_policy: DataPolicy::Temp,
        scope: BucketScope::User,
        versioning: None,
        quota_mib: None,
        max_objects: None,
        default_ttl_days: Some(days),
        lifecycle: Vec::new(),
    };
    HashMap::from([
        (AICC_BUCKET_OUTPUTS.to_string(), temp(AICC_OUTPUTS_TTL_DAYS)),
        (AICC_BUCKET_INPUTS.to_string(), temp(AICC_INPUTS_TTL_DAYS)),
    ])
}

pub mod ai_methods {
    pub const ROUTE_RESOLVE: &str = "route.resolve";
    pub const CHAT_COMPLETIONS_CREATE: &str = "chat.completions.create";
    pub const IMAGES_GENERATE: &str = "images.generate";
    pub const HELPER_LLM_CHAT: &str = "helper.llm_chat";
    pub const HELPER_TEXT_TO_IMAGE: &str = "helper.text_to_image";
    pub const HELPER_VIDEO_GENERATE: &str = "helper.video_generate";

    pub const EMBEDDING_TEXT: &str = "embedding.text";
    pub const EMBEDDING_MULTIMODAL: &str = "embedding.multimodal";
    pub const RERANK: &str = "rerank";
    pub const DECISION_EVALUATE: &str = "decision.evaluate";
    pub const IMAGE_IMG2IMG: &str = "image.img2img";
    pub const IMAGE_INPAINT: &str = "image.inpaint";
    pub const IMAGE_UPSCALE: &str = "image.upscale";
    pub const IMAGE_BG_REMOVE: &str = "image.bg_remove";
    pub const VISION_OCR: &str = "vision.ocr";
    pub const VISION_CAPTION: &str = "vision.caption";
    pub const VISION_DETECT: &str = "vision.detect";
    pub const VISION_SEGMENT: &str = "vision.segment";
    pub const AUDIO_TTS: &str = "audio.tts";
    pub const AUDIO_ASR: &str = "audio.asr";
    pub const AUDIO_CAPTION: &str = "audio.caption";
    pub const AUDIO_MUSIC: &str = "audio.music";
    pub const AUDIO_ENHANCE: &str = "audio.enhance";
    /// Personal voices (not inference methods: no task, no usage event).
    pub const AUDIO_VOICE_CREATE: &str = "audio.voice.create";
    pub const AUDIO_VOICE_LIST: &str = "audio.voice.list";
    pub const AUDIO_VOICE_DELETE: &str = "audio.voice.delete";
    pub const VIDEO_GENERATE: &str = "video.generate";
    pub const VIDEO_EDIT: &str = "video.edit";
    pub const VIDEO_EXTEND: &str = "video.extend";
    pub const VIDEO_UPSCALE: &str = "video.upscale";
    pub const AGENT_COMPUTER_USE: &str = "agent.computer_use";

    pub const CANCEL: &str = "cancel";
    pub const SERVICE_RELOAD_SETTINGS: &str = "service.reload_settings";
    pub const USAGE_QUERY: &str = "usage.query";
    pub const TRACE_QUERY: &str = "trace.query";
    pub const ROUTING_GET: &str = "routing.get";
    pub const ROUTING_UPDATE: &str = "routing.update";
    pub const ROUTING_PREVIEW: &str = "routing.preview";
    pub const EVENTS_LIST: &str = "events.list";
    pub const PROVIDER_PREVIEW_RULES: &str = "provider.preview_rules";
    pub const PROVIDER_CATALOG: &str = "provider.catalog";
    pub const PROTOCOL_ADAPTER_LIST: &str = "protocol_adapter.list";
    pub const PROVIDER_PROBE: &str = "provider.probe";
    pub const PROVIDER_VALIDATE: &str = "provider.validate";
    pub const PROVIDER_ADD: &str = "provider.add";
    pub const PROVIDER_LIST: &str = "provider.list";
    pub const PROVIDER_HEALTH: &str = "provider.health";
    pub const PROVIDER_UPDATE: &str = "provider.update";
    pub const PROVIDER_DELETE: &str = "provider.delete";
    pub const PROVIDER_REFRESH_MODELS: &str = "provider.refresh_models";
    pub const MODELS_LIST: &str = "models.list";
    pub const METADATA_FEED_STATUS: &str = "metadata_feed.status";
    pub const METADATA_FEED_CHECK_NOW: &str = "metadata_feed.check_now";
    pub const METADATA_ITEMS_LIST: &str = "metadata_items.list";

    pub fn is_ai_method(method: &str) -> bool {
        matches!(
            method,
            CHAT_COMPLETIONS_CREATE
                | IMAGES_GENERATE
                | EMBEDDING_TEXT
                | EMBEDDING_MULTIMODAL
                | DECISION_EVALUATE
                | RERANK
                | IMAGE_IMG2IMG
                | IMAGE_INPAINT
                | IMAGE_UPSCALE
                | IMAGE_BG_REMOVE
                | VISION_OCR
                | VISION_CAPTION
                | VISION_DETECT
                | VISION_SEGMENT
                | AUDIO_TTS
                | AUDIO_ASR
                | AUDIO_CAPTION
                | AUDIO_MUSIC
                | AUDIO_ENHANCE
                | VIDEO_GENERATE
                | VIDEO_EDIT
                | VIDEO_EXTEND
                | VIDEO_UPSCALE
                | AGENT_COMPUTER_USE
        )
    }

    pub fn is_aicc_core_method(method: &str) -> bool {
        matches!(
            method,
            ROUTE_RESOLVE | HELPER_LLM_CHAT | HELPER_TEXT_TO_IMAGE | HELPER_VIDEO_GENERATE
        ) || is_ai_method(method)
    }

    pub fn is_management_method(method: &str) -> bool {
        matches!(
            method,
            SERVICE_RELOAD_SETTINGS
                | USAGE_QUERY
                | TRACE_QUERY
                | ROUTING_GET
                | ROUTING_UPDATE
                | ROUTING_PREVIEW
                | EVENTS_LIST
                | PROVIDER_PREVIEW_RULES
                | PROVIDER_CATALOG
                | PROTOCOL_ADAPTER_LIST
                | PROVIDER_PROBE
                | PROVIDER_VALIDATE
                | PROVIDER_ADD
                | PROVIDER_LIST
                | PROVIDER_HEALTH
                | PROVIDER_UPDATE
                | PROVIDER_DELETE
                | PROVIDER_REFRESH_MODELS
                | MODELS_LIST
                | METADATA_FEED_STATUS
                | METADATA_FEED_CHECK_NOW
                | METADATA_ITEMS_LIST
        ) || crate::policy_methods::is_policy_method(method)
            || crate::routing_methods::is_usecase_method(method)
            || crate::api_token_methods::is_api_token_method(method)
    }
}

#[cfg(test)]
mod canonical_contract_tests {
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
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq, Hash)]
pub enum ApiType {
    #[serde(rename = "llm")]
    Llm,
    #[serde(rename = "embedding.text")]
    EmbeddingText,
    #[serde(rename = "embedding.multimodal")]
    EmbeddingMultimodal,
    #[serde(rename = "decision")]
    Decision,
    #[serde(rename = "rerank")]
    Rerank,
    #[serde(rename = "image.txt2img")]
    ImageTextToImage,
    #[serde(rename = "image.img2img")]
    ImageImageToImage,
    #[serde(rename = "image.inpaint")]
    ImageInpaint,
    #[serde(rename = "image.upscale")]
    ImageUpscale,
    #[serde(rename = "image.bg_remove")]
    ImageBackgroundRemove,
    #[serde(rename = "vision.ocr")]
    VisionOcr,
    #[serde(rename = "vision.caption")]
    VisionCaption,
    #[serde(rename = "vision.detect")]
    VisionDetect,
    #[serde(rename = "vision.segment")]
    VisionSegment,
    #[serde(rename = "audio.tts")]
    AudioTextToSpeech,
    #[serde(rename = "audio.asr")]
    AudioSpeechRecognition,
    #[serde(rename = "audio.caption")]
    AudioCaption,
    #[serde(rename = "audio.music")]
    AudioMusic,
    #[serde(rename = "audio.enhance")]
    AudioEnhance,
    #[serde(rename = "video.generate")]
    VideoGenerate,
    #[serde(rename = "video.edit")]
    VideoEdit,
    #[serde(rename = "video.extend")]
    VideoExtend,
    #[serde(rename = "video.upscale")]
    VideoUpscale,
    #[serde(rename = "agent.computer_use")]
    AgentComputerUse,
}

impl ApiType {
    pub fn capability(self) -> Capability {
        match self {
            Self::Llm => Capability::Llm,
            Self::EmbeddingText | Self::EmbeddingMultimodal => Capability::Embedding,
            Self::Rerank => Capability::Rerank,
            Self::Decision => Capability::Decision,
            Self::ImageTextToImage
            | Self::ImageImageToImage
            | Self::ImageInpaint
            | Self::ImageUpscale
            | Self::ImageBackgroundRemove => Capability::Image,
            Self::VisionOcr | Self::VisionCaption | Self::VisionDetect | Self::VisionSegment => {
                Capability::Vision
            }
            Self::AudioTextToSpeech
            | Self::AudioSpeechRecognition
            | Self::AudioCaption
            | Self::AudioMusic
            | Self::AudioEnhance => Capability::Audio,
            Self::VideoGenerate | Self::VideoEdit | Self::VideoExtend | Self::VideoUpscale => {
                Capability::Video
            }
            Self::AgentComputerUse => Capability::Agent,
        }
    }

    pub fn typed_method(self) -> &'static str {
        match self {
            Self::Llm => ai_methods::CHAT_COMPLETIONS_CREATE,
            Self::EmbeddingText => ai_methods::EMBEDDING_TEXT,
            Self::EmbeddingMultimodal => ai_methods::EMBEDDING_MULTIMODAL,
            Self::Rerank => ai_methods::RERANK,
            Self::Decision => ai_methods::DECISION_EVALUATE,
            Self::ImageTextToImage => ai_methods::IMAGES_GENERATE,
            Self::ImageImageToImage => ai_methods::IMAGE_IMG2IMG,
            Self::ImageInpaint => ai_methods::IMAGE_INPAINT,
            Self::ImageUpscale => ai_methods::IMAGE_UPSCALE,
            Self::ImageBackgroundRemove => ai_methods::IMAGE_BG_REMOVE,
            Self::VisionOcr => ai_methods::VISION_OCR,
            Self::VisionCaption => ai_methods::VISION_CAPTION,
            Self::VisionDetect => ai_methods::VISION_DETECT,
            Self::VisionSegment => ai_methods::VISION_SEGMENT,
            Self::AudioTextToSpeech => ai_methods::AUDIO_TTS,
            Self::AudioSpeechRecognition => ai_methods::AUDIO_ASR,
            Self::AudioCaption => ai_methods::AUDIO_CAPTION,
            Self::AudioMusic => ai_methods::AUDIO_MUSIC,
            Self::AudioEnhance => ai_methods::AUDIO_ENHANCE,
            Self::VideoGenerate => ai_methods::VIDEO_GENERATE,
            Self::VideoEdit => ai_methods::VIDEO_EDIT,
            Self::VideoExtend => ai_methods::VIDEO_EXTEND,
            Self::VideoUpscale => ai_methods::VIDEO_UPSCALE,
            Self::AgentComputerUse => ai_methods::AGENT_COMPUTER_USE,
        }
    }
}

pub fn validate_exact_model_name(value: &str) -> std::result::Result<(), AiccError> {
    let mut parts = value.split('@');
    let provider_model_id = parts.next().unwrap_or_default();
    let provider_instance_name = parts.next().unwrap_or_default();
    if provider_model_id.is_empty() || provider_instance_name.is_empty() || parts.next().is_some() {
        return Err(AiccError::new(
            AiccErrorCode::InvalidModelName,
            "exact_model must be `<provider_model_id>[:<variant>]@<provider_instance_name>`",
        ));
    }
    Ok(())
}

pub fn validate_logical_model_name(value: &str) -> std::result::Result<(), AiccError> {
    if value.trim().is_empty() || value.contains('@') {
        return Err(AiccError::new(
            AiccErrorCode::InvalidModelName,
            "logical_model must be a non-empty logical path without `@`",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Decision,
    Llm,
    Embedding,
    Rerank,
    Image,
    Vision,
    Audio,
    Video,
    Agent,
}

pub type Feature = String;

pub mod features {
    pub const PLAN: &str = "plan";
    pub const TOOL_CALL: &str = "tool_call";
    pub const JSON_SCHEMA: &str = "json_schema";
    pub const WEB_SEARCH: &str = "web_search";
    pub const VISION: &str = "vision";
    /// The model reads document parts (PDF and other files) sent directly.
    pub const DOCUMENT: &str = "document";
    pub const IMAGE_GENERATION: &str = "image_generation";
    pub const ASR: &str = "asr";
    /// The model listens to audio parts (an `AiContent::Document` whose MIME
    /// is `audio/*`) sent directly.
    pub const AUDIO_UNDERSTAND: &str = "audio_understand";
    /// The model watches video parts (an `AiContent::Document` whose MIME is
    /// `video/*`) sent directly.
    pub const VIDEO_UNDERSTAND: &str = "video_understand";
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LlmResponseFormatType {
    Text,
    JsonSchema,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LlmJsonSchema {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub schema: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LlmResponseFormat {
    #[serde(rename = "type")]
    pub format_type: LlmResponseFormatType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<LlmJsonSchema>,
}

impl LlmResponseFormat {
    pub fn text() -> Self {
        Self {
            format_type: LlmResponseFormatType::Text,
            json_schema: None,
        }
    }

    pub fn json_schema(name: Option<String>, schema: Value, strict: Option<bool>) -> Self {
        Self {
            format_type: LlmResponseFormatType::JsonSchema,
            json_schema: Some(LlmJsonSchema {
                name,
                schema,
                strict,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResourceRef {
    Url {
        url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        mime_hint: Option<String>,
    },
    Base64 {
        mime: String,
        data_base64: String,
    },
    NamedObject {
        obj_id: ObjId,
    },
}

impl ResourceRef {
    pub fn url(url: String, mime_hint: Option<String>) -> Self {
        Self::Url { url, mime_hint }
    }

    pub fn base64(mime: String, data_base64: String) -> Self {
        Self::Base64 { mime, data_base64 }
    }

    pub fn named_object(obj_id: ObjId) -> Self {
        Self::NamedObject { obj_id }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AiccErrorCode {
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
    /// A time window limit that applies to the call is used up.
    QuotaExhausted,
    /// The model is priced for the caller and the caller's Credit balance is
    /// not above zero. Unrelated to a Provider account running out of credits.
    CreditInsufficient,
    /// Policies, the balance or a limit counter could not be read; never
    /// treated as unlimited.
    QuotaUnavailable,
    /// The Provider / Model is outside the caller's visibility, has no price
    /// for a caller who pays (`details.reason = "unpriced"`), or no permitted
    /// candidate is left; hidden identities are not disclosed.
    ResourceNotPermitted,
    /// The AICC user of a delegated run cannot be determined.
    AttributionUnavailable,
    /// The request does not fit the model's context window: the Provider
    /// refused it with a structured code, or no candidate's window holds the
    /// estimated request. Shrinking the input is the remedy; never retriable as is.
    ContextLengthExceeded,
}

impl AiccErrorCode {
    /// User policy refusals (design/aicc/aicc_user_policy.md).
    pub fn is_policy_refusal(self) -> bool {
        matches!(
            self,
            Self::QuotaExhausted
                | Self::CreditInsufficient
                | Self::QuotaUnavailable
                | Self::ResourceNotPermitted
                | Self::AttributionUnavailable
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::InvalidMethod => "invalid_method",
            Self::SchemaValidationFailed => "schema_validation_failed",
            Self::InvalidModelName => "invalid_model_name",
            Self::ResourceInvalid => "resource_invalid",
            Self::NoProviderAvailable => "no_provider_available",
            Self::NoCandidateModel => "no_candidate_model",
            Self::ProviderStartFailed => "provider_start_failed",
            Self::ProviderError => "provider_error",
            Self::UnsupportedOperation => "unsupported_operation",
            Self::UnsupportedExecutionMode => "unsupported_execution_mode",
            Self::Timeout => "timeout",
            Self::BudgetExceeded => "budget_exceeded",
            Self::PolicyDenied => "policy_denied",
            Self::IdempotencyConflict => "idempotency_conflict",
            Self::SettingsRevisionConflict => "settings_revision_conflict",
            Self::Cancelled => "cancelled",
            Self::InternalError => "internal_error",
            Self::QuotaExhausted => "quota_exhausted",
            Self::CreditInsufficient => "credit_insufficient",
            Self::QuotaUnavailable => "quota_unavailable",
            Self::ResourceNotPermitted => "resource_not_permitted",
            Self::AttributionUnavailable => "attribution_unavailable",
            Self::ContextLengthExceeded => "context_length_exceeded",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiccError {
    pub code: AiccErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_code: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub retriable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SettingsRevisionConflictDetails {
    pub expected_revision: u64,
    pub actual_revision: u64,
}

impl AiccError {
    pub fn new(code: AiccErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            provider_code: None,
            retriable: false,
            details: None,
        }
    }

    pub fn settings_revision_conflict(expected_revision: u64, actual_revision: u64) -> Self {
        Self {
            code: AiccErrorCode::SettingsRevisionConflict,
            message: "settings revision conflict".to_string(),
            provider_code: None,
            retriable: false,
            details: Some(
                serde_json::to_value(SettingsRevisionConflictDetails {
                    expected_revision,
                    actual_revision,
                })
                .expect("settings revision conflict details are serializable"),
            ),
        }
    }

    /// Every AICC error travels as a detailed kRPC error: the wire carries
    /// `code` beside the text and the whole error as `data`, so every client
    /// branches on `code` (design/aicc/frozen_user_api.md) instead of parsing text.
    pub fn to_krpc_error(&self) -> RPCErrors {
        RPCErrors::Detailed(RPCErrorDetail {
            code: self.code.as_str().to_string(),
            message: self.message.clone(),
            data: Some(serde_json::to_value(self).unwrap_or_else(|_| {
                json!({"code": self.code.as_str(), "message": self.message})
            })),
        })
    }

    pub fn to_task_event_data(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| {
            json!({
                "code": "internal_error",
                "message": self.message,
                "retriable": false
            })
        })
    }

    /// The AICC error a kRPC error carries; only a detailed error carries one.
    pub fn from_krpc_error(error: &RPCErrors) -> Option<Self> {
        let RPCErrors::Detailed(detail) = error else {
            return None;
        };
        detail
            .data
            .clone()
            .and_then(|data| serde_json::from_value(data).ok())
    }
}

impl std::fmt::Display for AiccError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for AiccError {}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModelRequirement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<DecisionRequirements>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tool_call: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub json_schema: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub web_search: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vision: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub image_generation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_context_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub canonical_fields: BTreeMap<String, CanonicalFieldRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoGenerationRequirement>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CanonicalFieldRequirement {
    pub value: Value,
    #[serde(default, skip_serializing_if = "is_false")]
    pub strict: bool,
    #[serde(default = "default_allow_fuzzy")]
    pub allow_fuzzy: bool,
}

fn default_allow_fuzzy() -> bool {
    true
}

impl CanonicalFieldRequirement {
    pub fn new(value: Value) -> Self {
        Self {
            value,
            strict: false,
            allow_fuzzy: true,
        }
    }

    pub fn strict(value: Value) -> Self {
        Self {
            value,
            strict: true,
            allow_fuzzy: false,
        }
    }
}

impl ModelRequirement {
    pub fn set_feature_required(&mut self, feature: &str) {
        match feature {
            features::TOOL_CALL => self.tool_call = true,
            features::JSON_SCHEMA => self.json_schema = true,
            features::WEB_SEARCH => self.web_search = true,
            features::VISION => self.vision = true,
            features::IMAGE_GENERATION => self.image_generation = true,
            "streaming" => self.streaming = true,
            "decision.choice" | "decision.score" | "decision.boolean" => {
                let kind = match feature {
                    "decision.choice" => crate::DecisionQuestionType::Choice,
                    "decision.score" => crate::DecisionQuestionType::Score,
                    _ => crate::DecisionQuestionType::Boolean,
                };
                self.decision
                    .get_or_insert_with(Default::default)
                    .question_types
                    .insert(kind);
            }
            "decision.structured_state" => {
                self.decision
                    .get_or_insert_with(Default::default)
                    .structured_state = true
            }
            "decision.structured_rules" => {
                self.decision
                    .get_or_insert_with(Default::default)
                    .structured_rules = true
            }
            "decision.probabilities" => {
                self.decision.get_or_insert_with(Default::default);
            }

            _ => {}
        }
    }

    pub fn requires_feature(&self, feature: &str) -> bool {
        match feature {
            features::TOOL_CALL => self.tool_call,
            features::JSON_SCHEMA => self.json_schema,
            features::WEB_SEARCH => self.web_search,
            features::VISION => self.vision,
            features::IMAGE_GENERATION => self.image_generation,
            "streaming" => self.streaming,
            _ => self
                .decision
                .as_ref()
                .is_some_and(|decision| decision.features().iter().any(|name| name == feature)),
        }
    }

    pub fn feature_names(&self) -> Vec<Feature> {
        let mut features = Vec::new();
        if let Some(decision) = &self.decision {
            features.extend(decision.features());
        }
        if self.streaming {
            features.push("streaming".to_string());
        }
        if self.tool_call {
            features.push(features::TOOL_CALL.to_string());
        }
        if self.json_schema {
            features.push(features::JSON_SCHEMA.to_string());
        }
        if self.web_search {
            features.push(features::WEB_SEARCH.to_string());
        }
        if self.vision {
            features.push(features::VISION.to_string());
        }
        if self.image_generation {
            features.push(features::IMAGE_GENERATION.to_string());
        }
        features
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModelDisable {
    #[serde(default, skip_serializing_if = "is_false")]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tool_call: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub json_schema: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub web_search: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vision: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub image_generation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_context_tokens: Option<u64>,
}

impl ModelDisable {
    pub fn set_feature_disabled(&mut self, feature: &str) {
        match feature {
            features::TOOL_CALL => self.tool_call = true,
            features::JSON_SCHEMA => self.json_schema = true,
            features::WEB_SEARCH => self.web_search = true,
            features::VISION => self.vision = true,
            features::IMAGE_GENERATION => self.image_generation = true,
            "streaming" => self.streaming = true,
            _ => {}
        }
    }

    pub fn disables_feature(&self, feature: &str) -> bool {
        match feature {
            features::TOOL_CALL => self.tool_call,
            features::JSON_SCHEMA => self.json_schema,
            features::WEB_SEARCH => self.web_search,
            features::VISION => self.vision,
            features::IMAGE_GENERATION => self.image_generation,
            "streaming" => self.streaming,
            _ => false,
        }
    }

    pub fn feature_names(&self) -> Vec<Feature> {
        let mut features = Vec::new();
        if self.streaming {
            features.push("streaming".to_string());
        }
        if self.tool_call {
            features.push(features::TOOL_CALL.to_string());
        }
        if self.json_schema {
            features.push(features::JSON_SCHEMA.to_string());
        }
        if self.web_search {
            features.push(features::WEB_SEARCH.to_string());
        }
        if self.vision {
            features.push(features::VISION.to_string());
        }
        if self.image_generation {
            features.push(features::IMAGE_GENERATION.to_string());
        }
        if let Some(tokens) = self.min_context_tokens {
            features.push(format!("min_context_tokens:{}", tokens));
        }
        features
    }
}

fn is_default_model_disable(disable: &ModelDisable) -> bool {
    disable == &ModelDisable::default()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LogicalItem {
    pub name: String,
    pub target: String,
    #[serde(default = "default_model_item_weight")]
    pub weight: f64,
}

impl LogicalItem {
    pub fn new(name: impl Into<String>, target: impl Into<String>, weight: f64) -> Self {
        Self {
            name: name.into(),
            target: target.into(),
            weight,
        }
    }
}

fn default_model_item_weight() -> f64 {
    1.0
}

pub type LogicalItems = Vec<LogicalItem>;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModelItemPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
}

#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiccSchedulerProfile {
    LatencyFirst,
    QualityFirst,
    #[default]
    Balanced,
    LocalFirst,
    StrictLocal,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LockedValue<T> {
    pub value: T,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

impl<'de, T> Deserialize<'de> for LockedValue<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum LockedValueSerde<T> {
            Raw(T),
            Object {
                value: T,
                #[serde(default)]
                locked: bool,
            },
        }

        match LockedValueSerde::deserialize(deserializer)? {
            LockedValueSerde::Raw(value) => Ok(Self {
                value,
                locked: false,
            }),
            LockedValueSerde::Object { value, locked } => Ok(Self { value, locked }),
        }
    }
}

impl<T> LockedValue<T> {
    pub fn new(value: T) -> Self {
        Self {
            value,
            locked: false,
        }
    }

    pub fn locked(value: T) -> Self {
        Self {
            value,
            locked: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiCost {
    pub amount: f64,
    pub currency: String,
}

impl AiCost {
    pub fn new(amount: f64, currency: impl Into<String>) -> Self {
        Self {
            amount,
            currency: currency.into(),
        }
    }
}

pub type Money = AiCost;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiccPolicyConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<LockedValue<AiccSchedulerProfile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduler_profiles: Option<LockedValue<AiccSchedulerProfileConfig>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_only: Option<LockedValue<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explain: Option<LockedValue<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_provider_instances: Option<LockedValue<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_provider_instances: Option<LockedValue<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_estimated_cost: Option<LockedValue<Money>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiccSchedulerProfileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_first: Option<AiccSchedulerProfileWeights>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_first: Option<AiccSchedulerProfileWeights>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balanced: Option<AiccSchedulerProfileWeights>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_first: Option<AiccSchedulerProfileWeights>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict_local: Option<AiccSchedulerProfileWeights>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiccSchedulerProfileWeights {
    #[serde(default)]
    pub quality: f64,
    #[serde(default)]
    pub preference: f64,
    #[serde(default)]
    pub cache: f64,
    #[serde(default)]
    pub local: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiccLogicalNodeOverlay {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub children: BTreeMap<String, AiccLogicalNodeOverlay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<LogicalItems>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_overrides: Option<BTreeMap<String, ModelItemPatch>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub exact_model_weights: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_line: Option<ModelDisable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<AiccPolicyConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_policy_override: Option<AiccPolicyConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiccRouteOverlay {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub logical_tree: BTreeMap<String, AiccLogicalNodeOverlay>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub global_exact_model_weights: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_weights: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routing_commands: Vec<AiccRoutingCommand>,
    #[serde(default, skip_serializing_if = "is_default_aicc_policy_config")]
    pub policy: AiccPolicyConfig,
    /// The administrator layer of the usecase table
    /// (design/aicc/aicc_router.md §11).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub usecases: BTreeMap<String, crate::AiccUsecaseRoute>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AiccRoutingCommand {
    VendorFactor {
        vendor: String,
        factor: f64,
    },
    SpecFactor {
        spec: String,
        factor: f64,
    },
    ModelFactor {
        vendor: String,
        model: String,
        factor: f64,
    },
    ItemWeight {
        path: String,
        item: String,
        weight: f64,
    },
}

impl AiccRoutingCommand {
    pub fn same_subject(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::VendorFactor { vendor: a, .. }, Self::VendorFactor { vendor: b, .. }) => a == b,
            (Self::SpecFactor { spec: a, .. }, Self::SpecFactor { spec: b, .. }) => a == b,
            (
                Self::ModelFactor {
                    vendor: av,
                    model: am,
                    ..
                },
                Self::ModelFactor {
                    vendor: bv,
                    model: bm,
                    ..
                },
            ) => av == bv && am == bm,
            (
                Self::ItemWeight {
                    path: ap, item: ai, ..
                },
                Self::ItemWeight {
                    path: bp, item: bi, ..
                },
            ) => ap == bp && ai == bi,
            _ => false,
        }
    }

    pub fn value(&self) -> f64 {
        match self {
            Self::VendorFactor { factor, .. }
            | Self::SpecFactor { factor, .. }
            | Self::ModelFactor { factor, .. } => *factor,
            Self::ItemWeight { weight, .. } => *weight,
        }
    }

    pub fn validate(&self) -> std::result::Result<(), String> {
        let names: &[&str] = match self {
            Self::VendorFactor { vendor, .. } => &[vendor],
            Self::SpecFactor { spec, .. } => &[spec],
            Self::ModelFactor { vendor, model, .. } => &[vendor, model],
            Self::ItemWeight { path, item, .. } => &[path, item],
        };
        if names.iter().any(|name| name.trim().is_empty()) {
            return Err("routing command subject must not be empty".to_string());
        }
        let value = self.value();
        if !value.is_finite() || value < 0.0 {
            return Err("routing command value must be finite and non-negative".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiccRoutingCommandStatus {
    pub command: AiccRoutingCommand,
    pub matched_items: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<String>,
}

fn is_default_aicc_policy_config(policy: &AiccPolicyConfig) -> bool {
    policy == &AiccPolicyConfig::default()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RoutePolicyProfile {
    Fast,
    #[default]
    Balanced,
    Quality,
}

fn is_default_route_policy_profile(profile: &RoutePolicyProfile) -> bool {
    matches!(profile, RoutePolicyProfile::Balanced)
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoutePolicy {
    #[serde(default, skip_serializing_if = "is_default_route_policy_profile")]
    pub profile: RoutePolicyProfile,
    #[serde(default, skip_serializing_if = "is_false")]
    pub local_only: bool,
    /// Turn off the usecase's "when unavailable" policy for this request.
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_fallback: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub explain: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_provider_instances: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_provider_instances: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost: Option<Money>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_latency_ms: Option<u64>,
}

impl Default for RoutePolicy {
    fn default() -> Self {
        Self {
            profile: RoutePolicyProfile::Balanced,
            local_only: false,
            no_fallback: false,
            explain: false,
            allowed_provider_instances: Vec::new(),
            blocked_provider_instances: Vec::new(),
            max_cost: None,
            max_latency_ms: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiToolSpec {
    #[serde(rename = "type", default = "default_tool_type")]
    pub tool_type: String,
    pub name: String,
    pub description: String,
    pub args_json_schema: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
}

fn default_tool_type() -> String {
    "function".to_string()
}

pub fn value_to_object_map(value: Value) -> HashMap<String, Value> {
    match value {
        Value::Object(map) => map.into_iter().collect(),
        _ => HashMap::new(),
    }
}

/// IR-level role for a message in `AiMessage`. Provider lowering rewrites
/// `Tool` and `Developer` per §1.4 of the AiMessage 重构 design doc.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AiRole {
    System,
    User,
    Assistant,
    /// IR-internal carrier role for tool results. Each adapter MUST rewrite
    /// into the provider's native form (function_call_output / tool message
    /// / nested user+tool_result block / etc.).
    Tool,
    /// OpenAI Responses native; other providers fold into nearest `System`
    /// or downgrade to `System` role.
    Developer,
}

impl AiRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
            Self::Developer => "developer",
        }
    }
}

/// Strict content subset allowed inside `AiContent::ToolResult.content` —
/// excludes ToolUse / ToolResult / Thinking, which have no meaning nested
/// inside a tool result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AiToolResultContent {
    Text {
        text: String,
    },
    Image {
        source: ResourceRef,
    },
    Document {
        source: ResourceRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
}

impl AiToolResultContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn text_str(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text.as_str()),
            _ => None,
        }
    }
}

/// Content block. Mirrors the Anthropic content-block model, generalized
/// enough to round-trip OpenAI Responses items and Gemini parts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AiContent {
    /// Plain text segment.
    Text { text: String },

    /// Image block; reuses `ResourceRef` (URL / base64 / named object).
    Image { source: ResourceRef },

    /// Long-document attachment (PDF / large text), mirrors Claude document API.
    Document {
        source: ResourceRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },

    /// Assistant requesting a tool call.
    ToolUse {
        call_id: String,
        name: String,
        #[serde(default)]
        args: HashMap<String, Value>,
    },

    /// Tool result echoed back to the LLM, keyed by `call_id` of the
    /// originating `ToolUse`.
    ToolResult {
        call_id: String,
        content: Vec<AiToolResultContent>,
        #[serde(default, skip_serializing_if = "is_false")]
        is_error: bool,
    },

    /// Extended thinking / reasoning block. `summary` is OpenAI Responses
    /// reasoning summary; `text` is Claude thinking plaintext;
    /// `provider_metadata` holds per-provider signature/state bits that
    /// aren't worth a dedicated field.
    Thinking {
        /// Provider instance + model that produced the block. AICC binds it
        /// on every response and only replays the block to that same source;
        /// an unbound or foreign block is dropped from the request.
        #[serde(default = "ProviderStateCoordinate::unbound")]
        source: ProviderStateCoordinate,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_metadata: Option<Value>,
    },

    /// Provider-specific native item that needs to round-trip but cannot be
    /// abstracted across providers (OpenAI reasoning item id/encrypted_content,
    /// Claude server_tool_use / web_search_tool_result, etc.).
    ///
    ProviderState {
        source: ProviderStateCoordinate,
        provider: String,
        value: Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub struct ProviderStateCoordinate {
    pub provider_profile_id: String,
    pub adapter_type: String,
    pub origin_provider: String,
    pub origin_model: String,
}

impl ProviderStateCoordinate {
    pub fn unbound() -> Self {
        Self {
            provider_profile_id: String::new(),
            adapter_type: String::new(),
            origin_provider: String::new(),
            origin_model: String::new(),
        }
    }

    pub fn is_bound(&self) -> bool {
        !self.provider_profile_id.is_empty()
            && !self.adapter_type.is_empty()
            && !self.origin_provider.is_empty()
            && !self.origin_model.is_empty()
    }
}

#[derive(Debug, thiserror::Error, Clone, PartialEq)]
pub enum AiMessageError {
    #[error("block type `{block_type}` is not allowed for role `{role:?}`")]
    InvalidBlockForRole {
        role: AiRole,
        block_type: &'static str,
    },
    #[error("tool_use / tool_result missing call_id")]
    MissingCallId,
    #[error("tool_result content must not be empty")]
    EmptyToolResult,
    #[error("role `Tool` requires exactly one ToolResult block")]
    ToolRoleShape,
}

impl AiContent {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn image(source: ResourceRef) -> Self {
        Self::Image { source }
    }

    pub fn tool_use(
        call_id: impl Into<String>,
        name: impl Into<String>,
        args: HashMap<String, Value>,
    ) -> Self {
        Self::ToolUse {
            call_id: call_id.into(),
            name: name.into(),
            args,
        }
    }

    pub fn tool_result_text(
        call_id: impl Into<String>,
        text: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self::ToolResult {
            call_id: call_id.into(),
            content: vec![AiToolResultContent::text(text)],
            is_error,
        }
    }

    fn type_tag(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Image { .. } => "image",
            Self::Document { .. } => "document",
            Self::ToolUse { .. } => "tool_use",
            Self::ToolResult { .. } => "tool_result",
            Self::Thinking { .. } => "thinking",
            Self::ProviderState { .. } => "provider_state",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AiMessage {
    pub role: AiRole,
    pub content: Vec<AiContent>,
}

impl AiMessage {
    /// Single text block constructor — covers ~90% of call sites
    /// (system prompts, plain user/assistant messages).
    pub fn text(role: AiRole, text: impl Into<String>) -> Self {
        Self {
            role,
            content: vec![AiContent::text(text)],
        }
    }

    /// Construct from explicit blocks. Caller is responsible for `validate()`.
    pub fn new(role: AiRole, content: Vec<AiContent>) -> Self {
        Self { role, content }
    }

    /// Concatenate all `Text` blocks' `text`, joined by `\n`. Non-text
    /// blocks are skipped. Use this when you need a string-shaped view of
    /// the message (transcript rendering, logging).
    pub fn text_content(&self) -> String {
        let mut out = String::new();
        for block in &self.content {
            if let AiContent::Text { text } = block {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(text);
            }
        }
        out
    }

    /// Extract assistant tool-use blocks as normalized tool calls, preserving
    /// their order within the message.
    pub fn tool_calls(&self) -> Vec<AiToolCall> {
        self.content
            .iter()
            .filter_map(|block| match block {
                AiContent::ToolUse {
                    call_id,
                    name,
                    args,
                } => Some(AiToolCall {
                    name: name.clone(),
                    args: args.clone(),
                    call_id: call_id.clone(),
                }),
                _ => None,
            })
            .collect()
    }

    /// First `Text` block's content, if any. Use this for "I used to read
    /// `&msg.content`" replacement sites.
    pub fn first_text(&self) -> Option<&str> {
        self.content.iter().find_map(|block| match block {
            AiContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
    }

    /// Human-readable debug rendering of every block. Used by transcript
    /// dumps and worklog text. Stable enough for snapshot tests.
    pub fn render_for_debug(&self) -> String {
        let mut out = String::new();
        for (idx, block) in self.content.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            match block {
                AiContent::Text { text } => out.push_str(text),
                AiContent::Image { source: _ } => out.push_str("[image]"),
                AiContent::Document { title, .. } => {
                    out.push_str("[document");
                    if let Some(t) = title {
                        out.push_str(": ");
                        out.push_str(t);
                    }
                    out.push(']');
                }
                AiContent::ToolUse { call_id, name, .. } => {
                    out.push_str(&format!("[tool_use name={name} call_id={call_id}]"));
                }
                AiContent::ToolResult {
                    call_id,
                    content,
                    is_error,
                } => {
                    out.push_str(&format!(
                        "[tool_result call_id={call_id}{}]",
                        if *is_error { " error" } else { "" }
                    ));
                    for c in content {
                        if let AiToolResultContent::Text { text } = c {
                            out.push('\n');
                            out.push_str(text);
                        }
                    }
                }
                AiContent::Thinking { summary, text, .. } => {
                    out.push_str("[thinking");
                    if let Some(s) = summary {
                        out.push_str(" summary=");
                        out.push_str(s);
                    }
                    if let Some(t) = text {
                        out.push('\n');
                        out.push_str(t);
                    }
                    out.push(']');
                }
                AiContent::ProviderState { provider, .. } => {
                    out.push_str(&format!("[provider_state provider={provider}]"));
                }
            }
        }
        out
    }

    /// Rough byte-length estimate used by `llm_compress` to budget context.
    /// Non-text blocks contribute a conservative constant (~256 bytes for
    /// Image/Document, ToolUse args measured via JSON).
    pub fn estimate_text_len(&self) -> usize {
        let mut total = 0;
        for block in &self.content {
            match block {
                AiContent::Text { text } => total += text.len(),
                AiContent::Image { .. } | AiContent::Document { .. } => total += 256,
                AiContent::ToolUse {
                    name,
                    call_id,
                    args,
                } => {
                    total += name.len() + call_id.len();
                    if let Ok(s) = serde_json::to_string(args) {
                        total += s.len();
                    }
                }
                AiContent::ToolResult {
                    content, call_id, ..
                } => {
                    total += call_id.len();
                    for c in content {
                        match c {
                            AiToolResultContent::Text { text } => total += text.len(),
                            AiToolResultContent::Image { .. }
                            | AiToolResultContent::Document { .. } => total += 256,
                        }
                    }
                }
                AiContent::Thinking { summary, text, .. } => {
                    if let Some(s) = summary {
                        total += s.len();
                    }
                    if let Some(t) = text {
                        total += t.len();
                    }
                }
                AiContent::ProviderState { value, .. } => {
                    if let Ok(s) = serde_json::to_string(value) {
                        total += s.len();
                    }
                }
            }
        }
        total
    }

    /// Validate role × content combinations per §1.1 of the design doc.
    /// Typed chat clients call this before the request leaves the AICC client.
    pub fn validate(&self) -> std::result::Result<(), AiMessageError> {
        match self.role {
            AiRole::System | AiRole::Developer => {
                for block in &self.content {
                    if !matches!(block, AiContent::Text { .. }) {
                        return Err(AiMessageError::InvalidBlockForRole {
                            role: self.role,
                            block_type: block.type_tag(),
                        });
                    }
                }
            }
            AiRole::User => {
                for block in &self.content {
                    match block {
                        AiContent::Text { .. }
                        | AiContent::Image { .. }
                        | AiContent::Document { .. } => {}
                        _ => {
                            return Err(AiMessageError::InvalidBlockForRole {
                                role: self.role,
                                block_type: block.type_tag(),
                            });
                        }
                    }
                }
            }
            AiRole::Assistant => {
                for block in &self.content {
                    match block {
                        AiContent::Text { .. }
                        | AiContent::Image { .. }
                        | AiContent::Document { .. }
                        | AiContent::ToolUse { .. }
                        | AiContent::Thinking { .. }
                        | AiContent::ProviderState { .. } => {}
                        _ => {
                            return Err(AiMessageError::InvalidBlockForRole {
                                role: self.role,
                                block_type: block.type_tag(),
                            });
                        }
                    }
                    if let AiContent::ToolUse { call_id, .. } = block {
                        if call_id.trim().is_empty() {
                            return Err(AiMessageError::MissingCallId);
                        }
                    }
                }
            }
            AiRole::Tool => {
                if self.content.len() != 1 {
                    return Err(AiMessageError::ToolRoleShape);
                }
                let AiContent::ToolResult {
                    call_id, content, ..
                } = &self.content[0]
                else {
                    return Err(AiMessageError::InvalidBlockForRole {
                        role: self.role,
                        block_type: self.content[0].type_tag(),
                    });
                };
                if call_id.trim().is_empty() {
                    return Err(AiMessageError::MissingCallId);
                }
                if content.is_empty() {
                    return Err(AiMessageError::EmptyToolResult);
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AiUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_units: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_seconds: Option<f64>,
    /// Reference images a video request submitted, for per-image prices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_images: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_units: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub megapixels: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<AiCost>,
}

impl AiUsage {
    pub fn request_units(request_units: u64) -> Self {
        Self {
            request_units: Some(request_units),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiArtifact {
    pub name: String,
    pub resource: ResourceRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RouteAttemptOutcome {
    Succeeded,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RouteTraceAttempt {
    pub step: u32,
    pub exact_model: String,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    pub outcome: RouteAttemptOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<AiccErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RouteTrace {
    #[serde(default)]
    pub attempts: Vec<RouteTraceAttempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_model: Option<String>,
    /// Set when the answer did not come from the usecase's own model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<crate::RouteFallback>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiToolCall {
    pub name: String,
    pub args: HashMap<String, Value>,
    pub call_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiResponse {
    pub message: AiMessage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<AiUsage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<AiCost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_task_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
}

impl Default for AiResponse {
    fn default() -> Self {
        Self {
            message: AiMessage::text(AiRole::Assistant, String::new()),
            usage: None,
            cost: None,
            finish_reason: None,
            provider_task_ref: None,
            extra: None,
        }
    }
}

impl AiResponse {
    pub fn new(message: AiMessage) -> Self {
        Self {
            message,
            ..Self::default()
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::new(AiMessage::text(AiRole::Assistant, text))
    }

    pub fn from_parts(
        text: Option<String>,
        tool_calls: Vec<AiToolCall>,
        artifacts: Vec<AiArtifact>,
    ) -> Self {
        Self::new(Self::message_from_parts(text, tool_calls, artifacts))
    }

    pub fn message_from_parts(
        text: Option<String>,
        tool_calls: Vec<AiToolCall>,
        artifacts: Vec<AiArtifact>,
    ) -> AiMessage {
        let mut content = Vec::new();
        if let Some(text) = text {
            content.push(AiContent::Text { text });
        }
        for call in tool_calls {
            content.push(AiContent::ToolUse {
                call_id: call.call_id,
                name: call.name,
                args: call.args,
            });
        }
        for artifact in artifacts {
            content.push(artifact.into_content());
        }
        if content.is_empty() {
            content.push(AiContent::Text {
                text: String::new(),
            });
        }
        AiMessage::new(AiRole::Assistant, content)
    }

    pub fn text_content(&self) -> String {
        self.message.text_content()
    }

    pub fn tool_calls(&self) -> Vec<AiToolCall> {
        self.message.tool_calls()
    }

    pub fn artifacts(&self) -> Vec<AiArtifact> {
        self.message
            .content
            .iter()
            .enumerate()
            .filter_map(|(idx, block)| match block {
                AiContent::Image { source } => Some(AiArtifact {
                    name: format!("image_{}", idx + 1),
                    resource: source.clone(),
                    mime: resource_ref_mime(source),
                    metadata: None,
                }),
                AiContent::Document { source, title } => Some(AiArtifact {
                    name: title
                        .clone()
                        .unwrap_or_else(|| format!("document_{}", idx + 1)),
                    resource: source.clone(),
                    mime: resource_ref_mime(source),
                    metadata: None,
                }),
                _ => None,
            })
            .collect()
    }

    pub fn validate(&self) -> std::result::Result<(), AiMessageError> {
        if self.message.role != AiRole::Assistant {
            return Err(AiMessageError::InvalidBlockForRole {
                role: self.message.role,
                block_type: "response_message",
            });
        }
        self.message.validate()
    }
}

impl AiArtifact {
    pub fn into_content(self) -> AiContent {
        let is_image = self
            .mime
            .as_deref()
            .map(|mime| mime.starts_with("image/"))
            .unwrap_or(false);
        if is_image {
            AiContent::Image {
                source: self.resource,
            }
        } else {
            AiContent::Document {
                source: self.resource,
                title: Some(self.name),
            }
        }
    }
}

fn resource_ref_mime(source: &ResourceRef) -> Option<String> {
    match source {
        ResourceRef::Url { mime_hint, .. } => mime_hint.clone(),
        ResourceRef::Base64 { mime, .. } => Some(mime.clone()),
        ResourceRef::NamedObject { .. } => None,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AiTaskOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiMethodStatus {
    Succeeded,
    Running,
    Failed,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AiccExecutionMode {
    #[default]
    Immediate,
    Stream,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RouteResolveRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub execution_mode: AiccExecutionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub api_type: ApiType,
    pub logical_model: String,
    #[serde(default)]
    pub requirements: ModelRequirement,
    #[serde(default, skip_serializing_if = "is_default_model_disable")]
    pub disable: ModelDisable,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<RoutePolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_output_tokens: Option<u64>,
    /// A routing group of the caller's quota user (design/aicc/aicc_router.md §12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_group: Option<String>,
}

impl RouteResolveRequest {
    pub fn new(api_type: ApiType, logical_model: impl Into<String>) -> Self {
        Self {
            trace_id: None,
            execution_mode: AiccExecutionMode::Immediate,
            request_id: None,
            api_type,
            logical_model: logical_model.into(),
            requirements: ModelRequirement::default(),
            disable: ModelDisable::default(),
            policy: None,
            estimated_input_tokens: None,
            estimated_output_tokens: None,
            route_group: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Failed to parse RouteResolveRequest: {}", error))
        })?;
        validate_logical_model_name(&request.logical_model)
            .map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouteResolveResponse {
    pub selected_exact_model: String,
    pub selected_model_uid: String,
    pub provider_instance_name: String,
    pub provider_profile_id: String,
    pub protocol_adapter_id: String,
    pub model_driver_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_driver: Option<String>,
    pub origin_model_id: String,
    pub provider_model_id: String,
    pub operation: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled_capabilities: Vec<Feature>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_capabilities: Vec<Feature>,
    /// What the selected model takes in one request, by the keys of
    /// [`crate::media_fit::limit_keys`]: the numeric capabilities of its
    /// metadata, after the Provider's own ceilings.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input_limits: BTreeMap<String, u64>,
    /// MIME types the selected model takes for a kind of input (`image`,
    /// `audio`, `video`, `document`); a kind not listed takes any of its kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input_mime_types: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub route_trace: RouteTrace,
    pub inventory_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LlmChatInvokeRequest {
    pub exact_model: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub web_search: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub execution_mode: AiccExecutionMode,
    #[serde(default)]
    pub messages: Vec<AiMessage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<AiToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<LlmResponseFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<AiOutputOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_options: Option<AiTaskOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LlmChatHelperRequest {
    pub logical_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub execution_mode: AiccExecutionMode,
    #[serde(default)]
    pub requirements: HelperModelRequirement,
    #[serde(default, skip_serializing_if = "is_default_model_disable")]
    pub disable: ModelDisable,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<RoutePolicy>,
    #[serde(default)]
    pub messages: Vec<AiMessage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<AiToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<LlmResponseFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<AiOutputOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_options: Option<AiTaskOptions>,
    /// A routing group of the caller's quota user (design/aicc/aicc_router.md §12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct HelperModelRequirement {
    #[serde(default, skip_serializing_if = "is_false")]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tool_call: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub json_schema: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub web_search: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vision: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub image_generation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_context_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub canonical_fields: BTreeMap<String, CanonicalFieldRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoGenerationRequirement>,
}

impl From<HelperModelRequirement> for ModelRequirement {
    fn from(value: HelperModelRequirement) -> Self {
        Self {
            decision: None,
            streaming: value.streaming,
            tool_call: value.tool_call,
            json_schema: value.json_schema,
            web_search: value.web_search,
            vision: value.vision,
            image_generation: value.image_generation,
            min_context_tokens: value.min_context_tokens,
            canonical_fields: value.canonical_fields,
            video: value.video,
        }
    }
}

impl LlmChatHelperRequest {
    pub fn new(logical_model: impl Into<String>, messages: Vec<AiMessage>) -> Self {
        Self {
            logical_model: logical_model.into(),
            trace_id: None,
            execution_mode: AiccExecutionMode::Immediate,
            requirements: HelperModelRequirement::default(),
            disable: ModelDisable::default(),
            policy: None,
            messages,
            tools: Vec::new(),
            response_format: None,
            temperature: None,
            top_p: None,
            max_output_tokens: None,
            seed: None,
            stop: Vec::new(),
            output: None,
            idempotency_key: None,
            task_options: None,
            route_group: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Failed to parse LlmChatHelperRequest: {}", error))
        })?;
        validate_logical_model_name(&request.logical_model)
            .map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }
}

impl LlmChatInvokeRequest {
    pub fn new(exact_model: impl Into<String>, messages: Vec<AiMessage>) -> Self {
        Self {
            exact_model: exact_model.into(),
            web_search: false,
            trace_id: None,
            execution_mode: AiccExecutionMode::Immediate,
            messages,
            tools: Vec::new(),
            response_format: None,
            temperature: None,
            top_p: None,
            max_output_tokens: None,
            seed: None,
            stop: Vec::new(),
            output: None,
            idempotency_key: None,
            task_options: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Failed to parse LlmChatInvokeRequest: {}", error))
        })?;
        validate_exact_model_name(&request.exact_model).map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LlmChatInvokeResponse {
    pub task_id: String,
    pub status: AiMethodStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<AiMessage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<AiToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<AiUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<AiCost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_task_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_trace: Option<RouteTrace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<AiccError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TextToImageInvokeRequest {
    pub exact_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub execution_mode: AiccExecutionMode,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negative_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<AiOutputOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_options: Option<AiTaskOptions>,
}

impl TextToImageInvokeRequest {
    pub fn new(exact_model: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            exact_model: exact_model.into(),
            trace_id: None,
            execution_mode: AiccExecutionMode::Immediate,
            prompt: prompt.into(),
            negative_prompt: None,
            n: None,
            aspect_ratio: None,
            size: None,
            quality: None,
            style: None,
            seed: None,
            output: None,
            idempotency_key: None,
            task_options: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let mut request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!(
                "Failed to parse TextToImageInvokeRequest: {}",
                error
            ))
        })?;
        validate_exact_model_name(&request.exact_model).map_err(|error| error.to_krpc_error())?;
        normalize_image_dimensions(
            request.aspect_ratio.as_deref(),
            std::iter::once((&mut request.size, "/size")).chain(
                request
                    .output
                    .as_mut()
                    .map(|output| (&mut output.size, "/output/size")),
            ),
        )
        .map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TextToImageHelperRequest {
    pub logical_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub execution_mode: AiccExecutionMode,
    #[serde(default)]
    pub requirements: HelperModelRequirement,
    #[serde(default, skip_serializing_if = "is_default_model_disable")]
    pub disable: ModelDisable,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<RoutePolicy>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negative_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<AiOutputOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_options: Option<AiTaskOptions>,
    /// A routing group of the caller's quota user (design/aicc/aicc_router.md §12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_group: Option<String>,
}

impl TextToImageHelperRequest {
    pub fn new(logical_model: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            logical_model: logical_model.into(),
            trace_id: None,
            execution_mode: AiccExecutionMode::Immediate,
            requirements: HelperModelRequirement::default(),
            disable: ModelDisable::default(),
            policy: None,
            prompt: prompt.into(),
            negative_prompt: None,
            n: None,
            aspect_ratio: None,
            size: None,
            quality: None,
            style: None,
            seed: None,
            output: None,
            idempotency_key: None,
            task_options: None,
            route_group: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let mut request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!(
                "Failed to parse TextToImageHelperRequest: {}",
                error
            ))
        })?;
        validate_logical_model_name(&request.logical_model)
            .map_err(|error| error.to_krpc_error())?;
        normalize_image_dimensions(
            request.aspect_ratio.as_deref(),
            std::iter::once((&mut request.size, "/size")).chain(
                request
                    .output
                    .as_mut()
                    .map(|output| (&mut output.size, "/output/size")),
            ),
        )
        .map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TextToImageInvokeResponse {
    pub task_id: String,
    pub status: AiMethodStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ResourceRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_states: Vec<AiContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<AiUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<AiCost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_task_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_trace: Option<RouteTrace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<AiccError>,
}

macro_rules! impl_request_json {
    ($request:ty) => {
        impl $request {
            pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
                serde_json::from_value(value).map_err(|error| {
                    RPCErrors::ParseRequestError(format!(
                        "Failed to parse {}: {}",
                        stringify!($request),
                        error
                    ))
                })
            }
        }
    };
}

macro_rules! typed_request {
    (
        $name:ident,
        required { $( $required:ident : $required_ty:ty ),* $(,)? },
        optional { $( $optional:ident : $optional_ty:ty ),* $(,)? }
        $(normalize $normalize:ident)?
        $(validate $validate:ident)?
    ) => {
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            pub exact_model: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub trace_id: Option<String>,
            #[serde(default)]
            pub execution_mode: AiccExecutionMode,
            $(pub $required: $required_ty,)*
            $(
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $optional: Option<$optional_ty>,
            )*
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub idempotency_key: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub task_options: Option<AiTaskOptions>,
        }

        impl $name {
            pub fn new(exact_model: impl Into<String>, $($required: $required_ty),*) -> Self {
                Self {
                    exact_model: exact_model.into(),
                    trace_id: None,
                    execution_mode: AiccExecutionMode::Immediate,
                    $($required,)*
                    $($optional: None,)*
                    idempotency_key: None,
                    task_options: None,
                }
            }
        }

        impl $name {
            pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
                #[allow(unused_mut)]
                let mut request: Self = serde_json::from_value(value).map_err(|error| {
                    RPCErrors::ParseRequestError(format!(
                        "Failed to parse {}: {}",
                        stringify!($name),
                        error
                    ))
                })?;
                validate_exact_model_name(&request.exact_model)
                    .map_err(|error| error.to_krpc_error())?;
                // Rewrites accepted spellings into the canonical one, so
                // protocol clients never see the variants.
                $(request.$normalize().map_err(|error| error.to_krpc_error())?;)?
                $(request.$validate().map_err(|error| error.to_krpc_error())?;)?
                Ok(request)
            }
        }
    };
}

macro_rules! typed_response {
    ($name:ident { $( $field:ident : $field_ty:ty ),* $(,)? }) => {
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
        pub struct $name {
            pub task_id: String,
            pub status: AiMethodStatus,
            $(
                #[serde(default, skip_serializing_if = "is_default")]
                pub $field: $field_ty,
            )*
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub usage: Option<AiUsage>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub cost: Option<AiCost>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub finish_reason: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub provider_task_ref: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub route_trace: Option<RouteTrace>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub event_ref: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub error: Option<AiccError>,
        }

        impl $name {
            pub fn new(task_id: impl Into<String>, status: AiMethodStatus) -> Self {
                Self {
                    task_id: task_id.into(),
                    status,
                    $($field: Default::default(),)*
                    usage: None,
                    cost: None,
                    finish_reason: None,
                    provider_task_ref: None,
                    route_trace: None,
                    event_ref: None,
                    error: None,
                }
            }
        }
    };
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    value == &T::default()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AiOutputOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EmbeddingTextItem {
    Text {
        text: String,
        id: Option<String>,
    },
    Resource {
        resource: ResourceRef,
        id: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingMultimodalItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ResourceRef>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingChunking {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingValue {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub embedding: Vec<f32>,
    pub embedding_space_id: String,
}

typed_request!(EmbeddingTextRequest,
    required { items: Vec<EmbeddingTextItem> },
    optional {
        chunking: EmbeddingChunking,
        embedding_space_id: String,
        dimensions: u32,
        normalize: bool,
        prefer_artifact: Value
    }
);
typed_request!(EmbeddingMultimodalRequest,
    required { items: Vec<EmbeddingMultimodalItem> },
    optional { dimensions: u32, normalize: bool }
);
typed_response!(EmbeddingTextResponse {
    data: Vec<EmbeddingValue>,
    data_resource: Option<ResourceRef>
});
typed_response!(EmbeddingMultimodalResponse {
    data: Vec<EmbeddingValue>,
    data_resource: Option<ResourceRef>
});

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RerankDocument {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RerankResult {
    pub index: usize,
    pub id: String,
    pub score: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<RerankDocument>,
}

typed_request!(RerankRequest,
    required { query: String, documents: Vec<RerankDocument> },
    optional { n: u32, return_documents: bool }
);
typed_response!(RerankResponse { results: Vec<RerankResult> });

typed_request!(DecisionEvaluateRequest,
    required { state: Value, questions: Vec<DecisionQuestion> },
    optional {}
    validate validate
);
typed_response!(DecisionEvaluateResponse { answers: Vec<DecisionAnswer>, model: Option<String> });

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MaskSemantics {
    WhiteAreaIsEditArea,
    BlackAreaIsEditArea,
    AlphaZeroIsEditArea,
}

/// Largest relative difference, in percent, between the ratio a pixel `size`
/// implies and the requested `aspect_ratio` that still counts as one shape.
pub const IMAGE_ASPECT_RATIO_TOLERANCE_PERCENT: u64 = 5;

/// The canonical spelling of an image `size`, and its pixels when it names
/// them: `WxH` with a lower-case `x` (`WXH` and `W*H` are accepted), an
/// upper-case K tier such as `2K` or `0.5K`, or `auto`.
pub fn canonical_image_size(value: &str) -> Option<(String, Option<(u32, u32)>)> {
    if value == "auto" {
        return Some((value.to_owned(), None));
    }
    if let Some((width, height)) = value.split_once(['x', 'X', '*']) {
        let edge = |part: &str| {
            (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse::<u32>().ok())
                .flatten()
                .filter(|edge| *edge > 0)
        };
        let (width, height) = (edge(width)?, edge(height)?);
        return Some((format!("{width}x{height}"), Some((width, height))));
    }
    let tier = value.strip_suffix(['k', 'K'])?;
    let mut parts = tier.split('.');
    let whole = parts.next()?;
    let fraction = parts.next();
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let well_formed = parts.next().is_none() && digits(whole) && fraction.is_none_or(digits);
    (well_formed && tier.parse::<f64>().is_ok_and(|tier| tier > 0.0))
        .then(|| (format!("{tier}K"), None))
}

/// Whether `width`x`height` has the shape of `ratio` within
/// [`IMAGE_ASPECT_RATIO_TOLERANCE_PERCENT`]: |W/H - w/h| / (w/h) for the
/// ratio `w:h`.
pub fn image_size_matches_aspect_ratio(width: u32, height: u32, ratio: (u32, u32)) -> bool {
    let actual = u64::from(width) * u64::from(ratio.1);
    let expected = u64::from(height) * u64::from(ratio.0);
    expected > 0 && actual.abs_diff(expected) * 100 <= expected * IMAGE_ASPECT_RATIO_TOLERANCE_PERCENT
}

fn image_field_error(message: String, field: &str, expected: Option<Value>, actual: &str) -> AiccError {
    video_error(
        AiccErrorCode::InvalidRequest,
        message,
        field,
        None,
        expected,
        Some(json!(actual)),
    )
}

/// Settles image size spellings once at the contract entry (see
/// design/aicc/aicc_api设计.md): every `size` becomes its canonical spelling,
/// `aspect_ratio` must be `W:H` and is kept as written, and a pixel size whose
/// shape differs from `aspect_ratio` by more than 5% is rejected. K tiers and
/// `auto` name no shape, so they never conflict.
fn normalize_image_dimensions<'a>(
    aspect_ratio: Option<&str>,
    sizes: impl IntoIterator<Item = (&'a mut Option<String>, &'static str)>,
) -> std::result::Result<(), AiccError> {
    let ratio = aspect_ratio
        .map(|value| {
            crate::parse_aspect_ratio(value).ok_or_else(|| {
                image_field_error(
                    "aspect_ratio must be `W:H` with integers in 1..=100".into(),
                    "/aspect_ratio",
                    None,
                    value,
                )
            })
        })
        .transpose()?;
    for (size, field) in sizes {
        let Some(value) = size.as_deref() else {
            continue;
        };
        let name = field.trim_start_matches('/').replace('/', ".");
        let (canonical, pixels) = canonical_image_size(value).ok_or_else(|| {
            image_field_error(
                format!("{name} must be `WxH` with positive integers, a K tier such as `2K`, or `auto`"),
                field,
                None,
                value,
            )
        })?;
        if let (Some((width, height)), Some(ratio), Some(aspect_ratio)) = (pixels, ratio, aspect_ratio) {
            if !image_size_matches_aspect_ratio(width, height, ratio) {
                return Err(image_field_error(
                    format!("{name} {canonical} conflicts with aspect_ratio {aspect_ratio} (shapes differ by more than 5%)"),
                    field,
                    Some(json!({"aspect_ratio": aspect_ratio})),
                    &canonical,
                ));
            }
        }
        *size = Some(canonical);
    }
    Ok(())
}

impl ImageToImageRequest {
    fn normalize_image_dimensions(&mut self) -> std::result::Result<(), AiccError> {
        normalize_image_dimensions(
            self.aspect_ratio.as_deref(),
            self.output
                .as_mut()
                .map(|output| (&mut output.size, "/output/size")),
        )
    }
}

typed_request!(ImageToImageRequest,
    required { images: Vec<ResourceRef>, prompt: String },
    optional {
        negative_prompt: String,
        aspect_ratio: String,
        quality: String,
        seed: u64,
        strength: f64,
        output: AiOutputOptions
    }
    normalize normalize_image_dimensions
);

#[cfg(test)]
mod image_dimension_tests {
    use super::*;

    fn failure_field(error: RPCErrors) -> String {
        let error = AiccError::from_krpc_error(&error).expect("detailed AICC error");
        assert_eq!(error.code, AiccErrorCode::InvalidRequest);
        error.details.unwrap()["field"].as_str().unwrap().to_owned()
    }

    fn text_to_image(fields: Value) -> std::result::Result<TextToImageInvokeRequest, RPCErrors> {
        let mut value = json!({"exact_model": "image@provider", "prompt": "fox"});
        value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        TextToImageInvokeRequest::from_json(value)
    }

    fn helper(fields: Value) -> std::result::Result<TextToImageHelperRequest, RPCErrors> {
        let mut value = json!({"logical_model": "image.txt2img", "prompt": "fox"});
        value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        TextToImageHelperRequest::from_json(value)
    }

    fn image_to_image(fields: Value) -> std::result::Result<ImageToImageRequest, RPCErrors> {
        let mut value = json!({"exact_model": "image@provider", "images": [], "prompt": "edit"});
        value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        ImageToImageRequest::from_json(value)
    }

    #[test]
    fn every_accepted_size_spelling_becomes_its_canonical_form() {
        for (input, canonical) in [
            ("1024x768", "1024x768"),
            ("1024X768", "1024x768"),
            ("1024*768", "1024x768"),
            ("01024x0768", "1024x768"),
            ("2k", "2K"),
            ("2K", "2K"),
            ("4k", "4K"),
            ("0.5k", "0.5K"),
            ("auto", "auto"),
        ] {
            let request = text_to_image(json!({"size": input})).unwrap();
            assert_eq!(request.size.as_deref(), Some(canonical), "size {input}");
            let request = text_to_image(json!({"output": {"size": input}})).unwrap();
            assert_eq!(request.output.unwrap().size.as_deref(), Some(canonical), "output.size {input}");
            let request = helper(json!({"size": input})).unwrap();
            assert_eq!(request.size.as_deref(), Some(canonical), "helper size {input}");
            let request = image_to_image(json!({"output": {"size": input}})).unwrap();
            assert_eq!(request.output.unwrap().size.as_deref(), Some(canonical), "img2img {input}");
        }
    }

    #[test]
    fn aspect_ratio_is_kept_as_written_reduced_or_not() {
        for ratio in ["16:9", "32:18", "04:03", "21:9", "1:1"] {
            assert_eq!(
                text_to_image(json!({"aspect_ratio": ratio})).unwrap().aspect_ratio.as_deref(),
                Some(ratio)
            );
            assert_eq!(
                image_to_image(json!({"aspect_ratio": ratio})).unwrap().aspect_ratio.as_deref(),
                Some(ratio)
            );
        }
    }

    #[test]
    fn other_spellings_are_invalid_requests_naming_the_field() {
        for size in ["", "512", "1024", "0x1024", "1024x", "x768", "1024x768x2", "-1x5", "1.5x2", "4294967296x1",
            "2KB", "K", "0K", ".5K", "1.K", "1.2.3K", "AUTO", "large"] {
            assert_eq!(failure_field(text_to_image(json!({"size": size})).unwrap_err()), "/size", "{size}");
            assert_eq!(
                failure_field(text_to_image(json!({"output": {"size": size}})).unwrap_err()),
                "/output/size",
                "{size}"
            );
            assert_eq!(failure_field(helper(json!({"size": size})).unwrap_err()), "/size", "{size}");
            assert_eq!(
                failure_field(image_to_image(json!({"output": {"size": size}})).unwrap_err()),
                "/output/size",
                "{size}"
            );
        }
        for ratio in ["16x9", "16:0", "0:1", "16:", "1.5:1", "101:1", "landscape", "16:9:1"] {
            assert_eq!(failure_field(text_to_image(json!({"aspect_ratio": ratio})).unwrap_err()), "/aspect_ratio");
            assert_eq!(failure_field(image_to_image(json!({"aspect_ratio": ratio})).unwrap_err()), "/aspect_ratio");
        }
    }

    #[test]
    fn size_and_aspect_ratio_must_agree_within_five_percent() {
        // 1792x1024 is 1.75 against 16:9 = 1.778 (1.6% off); 1050x1000 is 5% off.
        for (ratio, size) in [("16:9", "1792x1024"), ("16:9", "1600X900"), ("32:18", "1600*900"),
            ("1:1", "1050x1000"), ("1:1", "1000x1050"), ("16:9", "2K"), ("9:16", "auto")] {
            assert!(text_to_image(json!({"aspect_ratio": ratio, "size": size})).is_ok(), "{ratio} {size}");
            assert!(helper(json!({"aspect_ratio": ratio, "size": size})).is_ok(), "{ratio} {size}");
            assert!(image_to_image(json!({"aspect_ratio": ratio, "output": {"size": size}})).is_ok(), "{ratio} {size}");
        }
        for (ratio, size) in [("1:1", "1051x1000"), ("16:9", "1024x1024"), ("16:9", "900x1600")] {
            let error = AiccError::from_krpc_error(
                &text_to_image(json!({"aspect_ratio": ratio, "size": size})).unwrap_err(),
            )
            .unwrap();
            let details = error.details.unwrap();
            assert_eq!(details["field"], "/size");
            assert_eq!(details["expected"]["aspect_ratio"], ratio);
            assert_eq!(details["actual"], size);
            assert_eq!(
                failure_field(text_to_image(json!({"aspect_ratio": ratio, "output": {"size": size}})).unwrap_err()),
                "/output/size"
            );
            assert_eq!(failure_field(helper(json!({"aspect_ratio": ratio, "size": size})).unwrap_err()), "/size");
            assert_eq!(
                failure_field(image_to_image(json!({"aspect_ratio": ratio, "output": {"size": size}})).unwrap_err()),
                "/output/size"
            );
        }
    }

    #[test]
    fn server_entry_normalizes_before_protocol_clients_see_the_request() {
        let call = AiccCall::from_method_and_params(
            ai_methods::IMAGE_IMG2IMG,
            json!({"exact_model": "image@provider", "images": [], "prompt": "edit",
                "aspect_ratio": "16:9", "seed": 7, "negative_prompt": "blur", "quality": "high",
                "output": {"size": "1600*900"}}),
        )
        .unwrap();
        let AiccCall::ImageToImage(request) = call else { panic!("img2img") };
        assert_eq!(request.output.unwrap().size.as_deref(), Some("1600x900"));
        assert_eq!(request.seed, Some(7));
        let call = AiccCall::from_method_and_params(
            ai_methods::IMAGES_GENERATE,
            json!({"exact_model": "image@provider", "prompt": "fox", "size": "2k"}),
        )
        .unwrap();
        let AiccCall::ImagesGenerate(request) = call else { panic!("txt2img") };
        assert_eq!(request.size.as_deref(), Some("2K"));
        assert!(AiccCall::from_method_and_params(
            ai_methods::IMAGE_IMG2IMG,
            json!({"exact_model": "image@provider", "images": [], "prompt": "edit", "size": "2K"}),
        )
        .is_err());
    }
}
typed_request!(
    ImageInpaintRequest,
    required {
        image: ResourceRef,
        mask: ResourceRef,
        prompt: String
    },
    optional {
        mask_semantics: MaskSemantics,
        output: AiOutputOptions
    }
);
typed_request!(
    ImageUpscaleRequest,
    required { image: ResourceRef },
    optional {
        scale: u32,
        target_width: u32,
        target_height: u32,
        preserve_faces: bool,
        output: AiOutputOptions
    }
);
typed_request!(
    ImageBackgroundRemoveRequest,
    required { image: ResourceRef },
    optional {
        mode: String,
        output: AiOutputOptions
    }
);
typed_response!(ImageToImageResponse {
    images: Vec<ResourceRef>,
    provider_states: Vec<AiContent>
});
typed_response!(ImageInpaintResponse {
    images: Vec<ResourceRef>,
    provider_states: Vec<AiContent>
});
typed_response!(ImageUpscaleResponse { image: Option<ResourceRef> });
typed_response!(ImageBackgroundRemoveResponse { image: Option<ResourceRef> });

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BoundingBoxFormat {
    Xywh,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BoundingBoxUnit {
    Px,
    Relative,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BoundingBox {
    pub format: BoundingBoxFormat,
    pub unit: BoundingBoxUnit,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OcrLine {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OcrBlock {
    #[serde(rename = "type")]
    pub block_type: String,
    pub bbox: BoundingBox,
    #[serde(default)]
    pub lines: Vec<OcrLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OcrPage {
    pub page_index: u32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub blocks: Vec<OcrBlock>,
}

typed_request!(VisionOcrRequest,
    required { document: ResourceRef },
    optional {
        level: String,
        language_hints: Vec<String>,
        return_layout: bool,
        return_artifacts: Vec<String>
    }
);
typed_response!(VisionOcrResponse {
    text: Option<String>,
    pages: Vec<OcrPage>,
    artifacts: BTreeMap<String, ResourceRef>
});

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Caption {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

typed_request!(
    VisionCaptionRequest,
    required { image: ResourceRef },
    optional {
        style: String,
        language: String,
        n: u32
    }
);
typed_response!(VisionCaptionResponse { captions: Vec<Caption> });

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Detection {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_id: Option<String>,
    pub score: f64,
    pub bbox: BoundingBox,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BoundingBoxSpec {
    pub format: BoundingBoxFormat,
    pub unit: BoundingBoxUnit,
}

typed_request!(VisionDetectRequest,
    required { image: ResourceRef },
    optional { classes: Vec<String>, score_threshold: f64, bbox_spec: BoundingBoxSpec }
);
typed_response!(VisionDetectResponse { detections: Vec<Detection> });

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SegmentationPrompt {
    Box {
        bbox: BoundingBox,
    },
    Point {
        x: f64,
        y: f64,
        label: Option<String>,
    },
    Text {
        text: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "format", rename_all = "snake_case", deny_unknown_fields)]
pub enum AiMask {
    Rle { size: [u32; 2], counts: String },
    Polygon { points: Vec<[f64; 2]> },
    BitmapResource { resource: ResourceRef },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SegmentationMask {
    pub id: String,
    pub score: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BoundingBox>,
    pub mask: AiMask,
}

typed_request!(
    VisionSegmentRequest,
    required {
        image: ResourceRef,
        prompt: SegmentationPrompt
    },
    optional {
        mask_format: String,
        return_bitmap_mask: bool
    }
);
typed_response!(VisionSegmentResponse { masks: Vec<SegmentationMask> });

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VoiceSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<VoiceGender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<VoiceStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// A personal voice registered with `audio.voice.create`. The speaker is
    /// then a hard requirement: only the model and device the voice was
    /// registered on may serve the request, never a preset or another Provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_ref: Option<String>,
}

/// Prefix of the opaque references `audio.voice.create` issues.
pub const VOICE_REF_PREFIX: &str = "vref_";

/// A voice reference has the shape AICC issues: `vref_` and 32 lowercase hex
/// digits. Anything else, such as a Provider's native voice ID, is refused.
pub fn validate_voice_ref(value: &str) -> std::result::Result<(), AiccError> {
    let valid = value
        .strip_prefix(VOICE_REF_PREFIX)
        .is_some_and(|rest| {
            rest.len() == 32 && rest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
    if valid {
        Ok(())
    } else {
        Err(AiccError::new(
            AiccErrorCode::InvalidRequest,
            "voice_ref must be a reference issued by audio.voice.create",
        ))
    }
}

impl VoiceSpec {
    pub fn validate(&self) -> std::result::Result<(), AiccError> {
        let Some(voice_ref) = &self.voice_ref else {
            return Ok(());
        };
        validate_voice_ref(voice_ref)?;
        if self.gender.is_some() {
            return Err(AiccError::new(
                AiccErrorCode::InvalidRequest,
                "voice.gender cannot be combined with voice.voice_ref: the registered voice is the speaker",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VoiceGender {
    Female,
    Male,
    Neutral,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VoiceStyle {
    Bright,
    Upbeat,
    Informative,
    Firm,
    Excitable,
    Youthful,
    Breezy,
    EasyGoing,
    Breathy,
    Clear,
    Smooth,
    Gravelly,
    Soft,
    Even,
    Mature,
    Forward,
    Friendly,
    Casual,
    Gentle,
    Lively,
    Knowledgeable,
    Warm,
}

typed_request!(
    AudioTextToSpeechRequest,
    required {
        text: String,
        voice: VoiceSpec
    },
    optional {
        speed: f64,
        output: AiOutputOptions
    }
    validate validate
);
typed_response!(AudioTextToSpeechResponse { audio: Option<ResourceRef> });

impl AudioTextToSpeechRequest {
    pub fn validate(&self) -> std::result::Result<(), AiccError> {
        self.voice.validate()
    }
}

/// Longest transcript `audio.voice.create` takes, in characters.
pub const VOICE_REFERENCE_TEXT_MAX_CHARS: usize = 2000;
/// Longest display name of a personal voice, in characters.
pub const VOICE_NAME_MAX_CHARS: usize = 128;

/// `audio.voice.create`: registers the caller's own voice on the device that
/// serves `exact_model`. The recording and its transcript are read only to
/// extract the voice on that device; the returned `voice_ref` is what later
/// `audio.tts` requests name in `voice.voice_ref`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AudioVoiceCreateRequest {
    /// A local voice-cloning TTS model, `<model>@<provider instance>`.
    pub exact_model: String,
    /// The recording: an object the caller may read, or inline bytes.
    pub reference_audio: ResourceRef,
    /// Word-for-word transcript of `reference_audio`.
    pub reference_text: String,
    /// The owner's label for the voice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

impl AudioVoiceCreateRequest {
    pub fn new(
        exact_model: impl Into<String>,
        reference_audio: ResourceRef,
        reference_text: impl Into<String>,
    ) -> Self {
        Self {
            exact_model: exact_model.into(),
            reference_audio,
            reference_text: reference_text.into(),
            name: None,
            trace_id: None,
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Failed to parse AudioVoiceCreateRequest: {error}"))
        })?;
        request.validate().map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }

    pub fn validate(&self) -> std::result::Result<(), AiccError> {
        validate_exact_model_name(&self.exact_model)?;
        let invalid = |message: &str| AiccError::new(AiccErrorCode::InvalidRequest, message);
        if self.reference_text.trim().is_empty() {
            return Err(invalid("reference_text must be the transcript of reference_audio"));
        }
        if self.reference_text.chars().count() > VOICE_REFERENCE_TEXT_MAX_CHARS {
            return Err(invalid("reference_text is longer than 2000 characters"));
        }
        if self
            .name
            .as_deref()
            .is_some_and(|name| name.trim().is_empty() || name.chars().count() > VOICE_NAME_MAX_CHARS)
        {
            return Err(invalid("name must be 1 to 128 characters"));
        }
        if matches!(self.reference_audio, ResourceRef::Url { .. }) {
            return Err(AiccError::new(
                AiccErrorCode::ResourceInvalid,
                "reference_audio must be an object in the Zone or inline bytes, not a URL",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AudioVoiceInfo {
    pub voice_ref: String,
    /// The only model, on the only device, that can speak with this voice.
    pub exact_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub created_at_ms: u64,
}

pub type AudioVoiceCreateResponse = AudioVoiceInfo;

/// `audio.voice.list`: the caller's own registered voices.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AudioVoiceListRequest {}

impl_request_json!(AudioVoiceListRequest);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AudioVoiceListResponse {
    #[serde(default)]
    pub voices: Vec<AudioVoiceInfo>,
}

/// `audio.voice.delete`: the owner revokes a voice. The reference stops
/// working at once and is never issued again; the voice features and any
/// copy of the recording made for the registration are removed from the
/// device. Files the owner keeps elsewhere are not touched.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AudioVoiceDeleteRequest {
    pub voice_ref: String,
}

impl AudioVoiceDeleteRequest {
    pub fn new(voice_ref: impl Into<String>) -> Self {
        Self {
            voice_ref: voice_ref.into(),
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Failed to parse AudioVoiceDeleteRequest: {error}"))
        })?;
        validate_voice_ref(&request.voice_ref).map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AudioVoiceDeleteResponse {
    pub voice_ref: String,
    pub deleted: bool,
    /// The device confirmed it removed the voice. `false` while the device
    /// cannot be reached; AICC keeps retrying, and the reference is already
    /// unusable.
    pub device_cleared: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AsrSegment {
    pub id: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

typed_request!(AudioSpeechRecognitionRequest,
    required { audio: ResourceRef },
    optional {
        language: String,
        timestamps: String,
        diarization: bool,
        output_formats: Vec<String>
    }
);
typed_response!(AudioSpeechRecognitionResponse {
    text: Option<String>,
    segments: Vec<AsrSegment>,
    artifacts: BTreeMap<String, ResourceRef>,
    diagnostic: Option<Value>
});

/// How much an `audio.caption` describes: `short` is one or two sentences on
/// the most noticeable sound; `dense` also covers instrumentation, timbre,
/// rhythm, dynamics and changes within the range.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioCaptionStyle {
    #[default]
    Short,
    Dense,
}

/// One stretch of music with a stable sound. Times are seconds on the source
/// audio (zero is the start of the input resource, not of `time_range`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AudioCaptionSegment {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub text: String,
}

/// One candidate description. `text` always describes the whole requested
/// range; `segments` is present only when `return_segments` was true, and then
/// holds at least one segment covering the range end to end in time order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AudioCaption {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<Vec<AudioCaptionSegment>>,
}

typed_request!(
    AudioCaptionRequest,
    required { audio: ResourceRef },
    optional {
        time_range: TimeRange,
        style: AudioCaptionStyle,
        language: String,
        n: u32,
        return_segments: bool
    }
    validate validate
);
typed_response!(AudioCaptionResponse { captions: Vec<AudioCaption> });

impl AudioCaptionRequest {
    pub fn validate(&self) -> std::result::Result<(), AiccError> {
        let invalid = |message: String| AiccError::new(AiccErrorCode::InvalidRequest, message);
        if let Some(range) = &self.time_range {
            if !range.start_seconds.is_finite() || !range.end_seconds.is_finite() {
                return Err(invalid("time_range bounds must be finite seconds".into()));
            }
            if range.start_seconds < 0.0 {
                return Err(invalid("time_range.start_seconds must not be negative".into()));
            }
            if range.start_seconds >= range.end_seconds {
                return Err(invalid(format!(
                    "time_range is empty: start_seconds {} is not before end_seconds {}",
                    range.start_seconds, range.end_seconds
                )));
            }
        }
        if self.n == Some(0) {
            return Err(invalid("n must be a positive number of candidates".into()));
        }
        if let Some(language) = &self.language {
            if !is_language_tag(language) {
                return Err(invalid(format!(
                    "language must be a BCP 47 tag such as zh-CN, got {language:?}"
                )));
            }
        }
        Ok(())
    }

    /// Whether each candidate carries `segments`.
    pub fn wants_segments(&self) -> bool {
        self.return_segments == Some(true)
    }

    pub fn candidate_count(&self) -> u32 {
        self.n.unwrap_or(1)
    }
}

/// The shape of a BCP 47 tag (`zh`, `zh-CN`, `zh-Hans-CN`, `en-US`) with an
/// ISO 639 primary subtag, so a language name like `Chinese` is refused; the
/// registry itself is not checked.
fn is_language_tag(value: &str) -> bool {
    let mut parts = value.split('-');
    let primary = parts.next().unwrap_or_default();
    (2..=3).contains(&primary.len())
        && primary.chars().all(|c| c.is_ascii_alphabetic())
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MusicSection {
    pub name: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MusicStructure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lyrics: Option<String>,
    #[serde(default)]
    pub sections: Vec<MusicSection>,
}

typed_request!(
    AudioMusicRequest,
    required { prompt: String },
    optional {
        duration_seconds: f64,
        instrumental: bool,
        lyrics: String,
        seed: u64,
        output: AiOutputOptions
    }
);
typed_response!(AudioMusicResponse {
    audio: Option<ResourceRef>,
    structure: Option<MusicStructure>
});

typed_request!(
    AudioEnhanceRequest,
    required {
        audio: ResourceRef,
        task: String
    },
    optional {
        strength: f64,
        return_stems: bool
    }
);
typed_response!(AudioEnhanceResponse {
    audio: Option<ResourceRef>,
    stems: Vec<ResourceRef>
});

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TimeRange {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

typed_request!(
    VideoEditRequest,
    required {
        video: ResourceRef,
        prompt: String
    },
    optional { output: VideoOutputSpec }
    validate validate
);

impl VideoEditRequest {
    pub fn validate(&self) -> std::result::Result<(), AiccError> {
        if self.prompt.trim().is_empty() {
            return Err(video_error(
                AiccErrorCode::InvalidRequest,
                "video edit requires a non-blank prompt",
                "/prompt",
                None,
                None,
                None,
            ));
        }
        if let Some(output) = &self.output {
            output.validate("/output")?;
        }
        Ok(())
    }
}
typed_request!(
    VideoExtendRequest,
    required {
        video: ResourceRef,
        prompt: String
    },
    optional {
        continuation_handle: String,
        duration_seconds: f64,
        resolution: String
    }
);
typed_request!(
    VideoUpscaleRequest,
    required {
        video: ResourceRef,
        target_resolution: String
    },
    optional {
        denoise: bool,
        sharpen: f64,
        output: AiOutputOptions
    }
);
typed_response!(VideoGenerateResponse { videos: Vec<GeneratedVideo> });
typed_response!(VideoEditResponse { videos: Vec<GeneratedVideo> });
typed_response!(VideoExtendResponse { videos: Vec<GeneratedVideo> });
typed_response!(VideoUpscaleResponse { videos: Vec<GeneratedVideo> });

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ComputerEnvironment {
    pub environment_id: String,
    pub session_id: String,
    pub screenshot: ResourceRef,
    pub viewport: Viewport,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComputerAction {
    Screenshot,
    LeftClick { x: f64, y: f64 },
    RightClick { x: f64, y: f64 },
    Type { text: String },
    Key { key: String },
    Scroll { delta_x: f64, delta_y: f64 },
    Wait { duration_ms: u64 },
}

typed_request!(ComputerUseRequest,
    required {
        task: String,
        environment: ComputerEnvironment,
        allowed_actions: Vec<String>
    },
    optional {}
);
typed_response!(ComputerUseResponse {
    actions: Vec<ComputerAction>,
    requires_next_observation: bool
});

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ServiceReloadSettingsRequest {}

impl_request_json!(ServiceReloadSettingsRequest);

impl ServiceReloadSettingsRequest {
    pub fn new() -> Self {
        Self {}
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceReloadSettingsResponse {
    pub ok: bool,
    pub settings_revision: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RoutingGetRequest {}

impl_request_json!(RoutingGetRequest);

impl RoutingGetRequest {
    pub fn new() -> Self {
        Self {}
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoutingGetResponse {
    pub settings_revision: u64,
    pub routing: AiccRouteOverlay,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_status: Vec<AiccRoutingCommandStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoutingUpdateRequest {
    pub settings_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_weights: Option<BTreeMap<String, f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_commands: Option<Vec<AiccRoutingCommand>>,
}

impl_request_json!(RoutingUpdateRequest);

impl RoutingUpdateRequest {
    pub fn new(settings_revision: u64, provider_weights: BTreeMap<String, f64>) -> Self {
        Self {
            settings_revision,
            provider_weights: Some(provider_weights),
            routing_commands: None,
        }
    }

    pub fn with_routing_commands(
        settings_revision: u64,
        routing_commands: Vec<AiccRoutingCommand>,
    ) -> Self {
        Self {
            settings_revision,
            provider_weights: None,
            routing_commands: Some(routing_commands),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoutingPreviewRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements: Option<ModelRequirement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub explain: bool,
}

impl_request_json!(RoutingPreviewRequest);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiccLogicalDirectoryKind {
    Task,
    Spec,
    Family,
    Directory,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoutingPreviewEntry {
    pub path: String,
    pub api_type: String,
    pub kind: AiccLogicalDirectoryKind,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_exact_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoutingPreviewResponse {
    pub settings_revision: u64,
    pub entries: Vec<RoutingPreviewEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EventsListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

impl_request_json!(EventsListRequest);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiccEventLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AiccSystemEvent {
    pub event_id: u64,
    pub created_at_ms: u64,
    pub level: AiccEventLevel,
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EventsListResponse {
    pub events: Vec<AiccSystemEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_warnings: Vec<AiccSystemEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoutingUpdateResponse {
    pub ok: bool,
    pub settings_revision: u64,
    pub routing: AiccRouteOverlay,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ListModelsRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<AiccListView>,
}

impl_request_json!(ListModelsRequest);

impl ListModelsRequest {
    pub fn new() -> Self {
        Self { view: None }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderCatalogRequest {}

impl_request_json!(ProviderCatalogRequest);

impl ProviderCatalogRequest {
    pub fn new() -> Self {
        Self {}
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderCatalogEntry {
    pub provider_profile_id: String,
    pub display_name: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub region_base_urls: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operation_base_urls: BTreeMap<String, String>,
    /// The default protocol client.
    pub protocol_adapter_id: String,
    /// The other protocol clients the Provider's rules bind, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_protocol_adapters: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_namespace: Option<String>,
    pub discovery_behavior_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_login_behavior_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_behavior_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_rules_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_catalog: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_driver_overrides: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ui_hints: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderCatalogResponse {
    /// The metadata generation the catalog belongs to.
    pub generation: u64,
    #[serde(default)]
    pub providers: Vec<ProviderCatalogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderRulesPreviewRequest {
    pub provider_instance_name: String,
    pub rules_catalog: Value,
    pub model_ids: BTreeSet<String>,
}
impl_request_json!(ProviderRulesPreviewRequest);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderRulesPreviewResponse {
    pub resolved_model_rules: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProtocolAdapterListRequest {}

impl_request_json!(ProtocolAdapterListRequest);

impl ProtocolAdapterListRequest {
    pub fn new() -> Self {
        Self {}
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolAdapterStatus {
    Stable,
    Preview,
    Deprecated,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolExecutionMode {
    Immediate,
    Stream,
    NativeTask,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProtocolAdapterOperation {
    pub operation_id: String,
    #[serde(default)]
    pub api_types: Vec<ApiType>,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    #[serde(default)]
    pub supported_features: Vec<String>,
    #[serde(default)]
    pub execution_modes: Vec<ProtocolExecutionMode>,
    pub supports_cancel: bool,
    pub supports_webhook: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProtocolAdapterView {
    #[serde(default)]
    pub default_operations: BTreeMap<String, String>,
    pub protocol_family_id: String,
    pub protocol_adapter_id: String,
    #[serde(default)]
    pub custom_provider_selectable: bool,
    pub interface_generation: String,
    pub status: ProtocolAdapterStatus,
    /// The client's base URL template when an instance names none.
    pub default_base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<ProtocolAdapterProbe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_adapter_id: Option<String>,
    #[serde(default)]
    pub operations: Vec<ProtocolAdapterOperation>,
}

/// How `provider.probe` tells whether an endpoint serves a client: an empty
/// JSON POST to `path` under the rendered `base_url` template.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProtocolAdapterProbe {
    pub base_url: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProtocolAdapterListResponse {
    #[serde(default)]
    pub adapters: Vec<ProtocolAdapterView>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCredentialKind {
    Bearer,
    NamedHeader,
    FalKey,
    GlmJwt,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProviderAuthSettings {
    ApiKey {
        credential_ref: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        credential_kind: Option<ProviderCredentialKind>,
    },
    DynamicLogin {
        login_profile: String,
        login_endpoint: String,
    },
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCredential {
    InlineSecret(String),
    SecretRef(String),
    RuntimeRef(String),
}

impl std::fmt::Debug for ProviderCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let variant = match self {
            Self::InlineSecret(_) => "InlineSecret",
            Self::SecretRef(_) => "SecretRef",
            Self::RuntimeRef(_) => "RuntimeRef",
        };
        formatter.debug_tuple(variant).field(&"<redacted>").finish()
    }
}

impl ProviderCredential {
    pub fn value(&self) -> &str {
        match self {
            Self::InlineSecret(value) | Self::SecretRef(value) | Self::RuntimeRef(value) => value,
        }
    }
}

pub type ProviderCredentials = BTreeMap<String, ProviderCredential>;

/// How the instance secret is presented to one protocol client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderClientCredential {
    pub kind: ProviderCredentialKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_name: Option<String>,
}

/// One protocol client of a custom Provider instance. The list is ordered and
/// its first item is the default client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderProtocolAdapter {
    pub id: String,
    /// `{base}` is the instance base URL, `{origin}` its scheme and host, or
    /// an absolute URL for another host; the client's own default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// The client's own credential contract when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<ProviderClientCredential>,
}

impl ProviderProtocolAdapter {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            base_url: None,
            credential: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderDiscoveryHealth {
    Unknown,
    Healthy,
    Degraded,
    Unavailable,
    Stopped,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderModelAvailability {
    Available,
    Unavailable,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderDiscoveredModel {
    pub provider_model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_types: Option<Vec<ApiType>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_features: Option<BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_methods: Option<BTreeSet<String>>,
    pub availability: ProviderModelAvailability,
    #[serde(default)]
    pub deprecated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderDiscoverySettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub discovered_at_ms: i64,
    pub health: ProviderDiscoveryHealth,
    #[serde(default)]
    pub models: Vec<ProviderDiscoveredModel>,
}

/// What `provider.probe` asks of an endpoint: its base URL and the secret
/// the instance would carry, if any. The probe writes no settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderProbeRequest {
    pub base_url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub credentials: ProviderCredentials,
}

impl_request_json!(ProviderProbeRequest);

impl ProviderProbeRequest {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            credentials: BTreeMap::new(),
        }
    }
}

/// What one probe request says about an interface: `present` (it answered
/// 2xx, 400, 415 or 422), `unauthorized` (401 or 403: it exists but refused
/// the credential), `absent` (404 or 405), `unknown` (a timeout, 5xx, or
/// any other answer).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderProbeStatus {
    Present,
    Unauthorized,
    Absent,
    #[default]
    Unknown,
}

/// The request a probe result rests on and how the endpoint answered.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderProbeEvidence {
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A Known Provider whose software signature the endpoint answers.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderProbeSoftware {
    pub provider_profile_id: String,
    pub display_name: String,
    pub evidence: ProviderProbeEvidence,
}

/// One protocol family's model list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderProbeFamily {
    pub protocol_family_id: String,
    pub status: ProviderProbeStatus,
    pub evidence: ProviderProbeEvidence,
    /// How the list accepted the secret, when that differs from the family's
    /// own credential header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<ProviderClientCredential>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

/// One client a custom instance may list, as the endpoint answered its probe.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderProbeClient {
    pub protocol_adapter_id: String,
    pub protocol_family_id: String,
    pub status: ProviderProbeStatus,
    pub evidence: ProviderProbeEvidence,
    /// In `protocol_adapters`: the client is present and no ecosystem-style
    /// client derived from it is.
    pub selected: bool,
    /// The status is `unknown` or `unauthorized`: the user decides whether to
    /// list the client.
    pub needs_confirmation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<ProviderClientCredential>,
}

/// A draft for a custom instance: `protocol_adapters` and `base_url` go
/// unchanged into `provider.validate` and `provider.add`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderProbeResponse {
    pub base_url: String,
    #[serde(default)]
    pub recognized: Vec<ProviderProbeSoftware>,
    #[serde(default)]
    pub families: Vec<ProviderProbeFamily>,
    #[serde(default)]
    pub clients: Vec<ProviderProbeClient>,
    #[serde(default)]
    pub protocol_adapters: Vec<ProviderProtocolAdapter>,
    /// Some client needs the user's decision before the draft is saved.
    pub needs_confirmation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderValidateRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_name: Option<String>,
    pub provider_type: ProviderInstanceType,
    pub provider_profile_id: String,
    /// A custom instance's protocol clients; empty for a Known Provider.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocol_adapters: Vec<ProviderProtocolAdapter>,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operation_base_urls: BTreeMap<String, String>,
    pub credentials: ProviderCredentials,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_rules_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<ProviderAuthSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ProviderDiscoverySettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_rules: Option<ProviderInstanceRules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_sync_models: Option<bool>,
}

impl_request_json!(ProviderValidateRequest);

impl ProviderValidateRequest {
    pub fn new(
        provider_type: ProviderInstanceType,
        provider_profile_id: impl Into<String>,
        base_url: impl Into<String>,
        credentials: ProviderCredentials,
    ) -> Self {
        Self {
            provider_instance_name: None,
            provider_type,
            provider_profile_id: provider_profile_id.into(),
            protocol_adapters: Vec::new(),
            base_url: base_url.into(),
            operation_base_urls: BTreeMap::new(),
            credentials,
            region: None,
            workspace: None,
            account: None,
            provider_rules_id: None,
            auth: None,
            discovery: None,
            instance_rules: None,
            timeout_ms: None,
            auto_sync_models: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderValidationErrorKind {
    Configuration,
    BaseUrl,
    Authentication,
    Protocol,
    Models,
    Balance,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderValidationErrorDetail {
    pub kind: ProviderValidationErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FilteredProviderCapability {
    pub provider_model_id: String,
    pub protocol_adapter_id: String,
    pub api_type: String,
    pub operation_id: Option<String>,
    /// `unsupported_api_type`, `unregistered_binding`, or `ambiguous_binding`
    /// (several clients tie for the API type; `candidates` lists them).
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderValidateResponse {
    pub filtered_capabilities: Vec<FilteredProviderCapability>,
    #[serde(default)]
    pub models_recognized: Vec<String>,
    #[serde(default)]
    pub unmatched_models: Vec<Value>,
    #[serde(default)]
    pub unavailable_presets: Vec<Value>,
    /// Every usecase of the Zone before and after this Provider is added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub usecase_coverage: Vec<crate::UsecaseCoverageChange>,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub base_url_reachable: bool,
    pub auth_valid: bool,
    #[serde(default)]
    pub models_discovered: Vec<String>,
    pub balance_available: bool,
    #[serde(default)]
    pub errors: Vec<String>,
    #[serde(default)]
    pub error_details: Vec<ProviderValidationErrorDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_protocol_adapter_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderAddRequest {
    pub provider_instance_name: String,
    pub provider_type: ProviderInstanceType,
    pub provider_profile_id: String,
    /// A custom instance's protocol clients; empty for a Known Provider.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocol_adapters: Vec<ProviderProtocolAdapter>,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operation_base_urls: BTreeMap<String, String>,
    pub credentials: ProviderCredentials,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_rules_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<ProviderAuthSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ProviderDiscoverySettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_rules: Option<ProviderInstanceRules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_sync_models: Option<bool>,
}

impl_request_json!(ProviderAddRequest);

impl ProviderAddRequest {
    pub fn new(
        provider_instance_name: impl Into<String>,
        provider_type: ProviderInstanceType,
        provider_profile_id: impl Into<String>,
        base_url: impl Into<String>,
        credentials: ProviderCredentials,
    ) -> Self {
        Self {
            provider_instance_name: provider_instance_name.into(),
            provider_type,
            provider_profile_id: provider_profile_id.into(),
            protocol_adapters: Vec::new(),
            base_url: base_url.into(),
            operation_base_urls: BTreeMap::new(),
            credentials,
            region: None,
            workspace: None,
            account: None,
            provider_rules_id: None,
            auth: None,
            discovery: None,
            instance_rules: None,
            timeout_ms: None,
            auto_sync_models: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderReloadResult {
    pub ok: bool,
    pub providers_registered: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderAddResponse {
    pub ok: bool,
    pub provider_instance_name: String,
    pub settings_revision: u64,
    pub reload: ProviderReloadResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderDeleteRequest {
    pub provider_instance_name: String,
}

impl_request_json!(ProviderDeleteRequest);

impl ProviderDeleteRequest {
    pub fn new(provider_instance_name: impl Into<String>) -> Self {
        Self {
            provider_instance_name: provider_instance_name.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderDeleteResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reload: Option<ProviderReloadResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderRefreshModelsRequest {
    pub provider_instance_name: String,
}

impl_request_json!(ProviderRefreshModelsRequest);

impl ProviderRefreshModelsRequest {
    pub fn new(provider_instance_name: impl Into<String>) -> Self {
        Self {
            provider_instance_name: provider_instance_name.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderRefreshModelsResponse {
    pub unmatched_count: u64,
    pub ok: bool,
    pub provider_instance_name: String,
    pub inventory_revision: String,
}

impl_request_json!(QueryUsageRequest);

impl_request_json!(QueryRouteTraceRequest);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuotaState {
    Normal,
    NearLimit,
    Exhausted,
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<AiccListView>,
}

impl_request_json!(ProviderListRequest);

impl ProviderListRequest {
    pub fn new(method: Option<String>) -> Self {
        Self { method, view: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderListResponse {
    #[serde(default)]
    pub providers: Vec<ProviderInstanceView>,
    pub settings_revision: u64,
    pub inventory_revision: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderInstanceAuthMode {
    ApiKey,
    DynamicLogin,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderInstanceAuthView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ProviderInstanceAuthMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_kind: Option<String>,
    pub configured: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderInstanceInventoryState {
    Disabled,
    NotLoaded,
    Loaded,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderInstanceType {
    LocalInference,
    CloudApi,
    ProxyUnknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderInstanceRules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<Value>,
    /// Per provider model: the LLM tasks it serves with endpoint defaults. An
    /// empty set keeps that model out of the tasks it would join on its own.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub server_default_routes: BTreeMap<String, BTreeSet<String>>,
    /// Whether recognized LLMs join the tasks their specifications mount in
    /// with endpoint defaults; `None` follows the Provider Rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_server_defaults: Option<bool>,
    /// Legal/account residency used by Provider metadata policy matching.
    /// `unknown` deliberately remains routable unless a rule explicitly denies it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_region: Option<String>,
    #[serde(default)]
    pub exclude_models: BTreeSet<String>,
    #[serde(default)]
    pub model_driver_overrides: BTreeMap<String, String>,
    /// Operator-facing allowlist over the provider's `static_inventory_models`.
    /// `None` publishes every declared static model (backward compatible);
    /// `Some(set)` publishes only the selected subset. Models that arrive from a
    /// live discovery response are never filtered by this list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_inventory_models: Option<BTreeSet<String>>,
    /// The currency this instance is billed in, required when the Provider's
    /// price basis gives it several; without it such ratio prices are unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement_currency: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderInstanceInventoryView {
    pub filtered_capabilities: Vec<FilteredProviderCapability>,
    pub unmatched_models: Vec<Value>,
    pub unavailable_presets: Vec<Value>,
    pub unpriced_models: Vec<String>,
    pub state: ProviderInstanceInventoryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub model_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderInstanceHealthState {
    Disabled,
    NotLoaded,
    Unknown,
    Healthy,
    Degraded,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderInstanceHealthView {
    pub state: ProviderInstanceHealthState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderInstanceView {
    #[serde(default)]
    pub resolved_model_rules: BTreeMap<String, Value>,
    #[serde(default)]
    pub discovered_model_ids: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_catalog: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_rules_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_rules: Option<ProviderInstanceRules>,
    pub provider_instance_name: String,
    pub provider_type: ProviderInstanceType,
    pub provider_profile_id: String,
    pub protocol_adapter_id: String,
    /// A custom instance's protocol clients, in order; read-only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocol_adapters: Vec<ProviderProtocolAdapter>,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operation_base_urls: BTreeMap<String, String>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marked_faulty: bool,
    pub auth: ProviderInstanceAuthView,
    pub inventory: ProviderInstanceInventoryView,
    pub health: ProviderInstanceHealthView,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderHealthRequest {
    pub exact_model: String,
}

impl ProviderHealthRequest {
    pub fn new(exact_model: impl Into<String>) -> Self {
        Self {
            exact_model: exact_model.into(),
        }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        let request: Self = serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!(
                "Failed to parse ProviderHealthRequest: {}",
                error
            ))
        })?;
        validate_exact_model_name(&request.exact_model).map_err(|error| error.to_krpc_error())?;
        Ok(request)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderHealthResponse {
    pub health: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProviderUpdateRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_rules_id: Option<String>,
    pub provider_instance_name: String,
    pub settings_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_base_urls: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<ProviderCredentials>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ProviderDiscoverySettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_rules: Option<ProviderInstanceRules>,
    /// Manually marked faulty: routing is unchanged, calls are not sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marked_faulty: Option<bool>,
}

impl_request_json!(ProviderUpdateRequest);

impl ProviderUpdateRequest {
    pub fn new(provider_instance_name: impl Into<String>, settings_revision: u64) -> Self {
        Self {
            provider_rules_id: None,
            provider_instance_name: provider_instance_name.into(),
            settings_revision,
            enabled: None,
            base_url: None,
            operation_base_urls: None,
            credential: None,
            provider_profile_id: None,
            discovery: None,
            instance_rules: None,
            marked_faulty: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderUpdateResponse {
    pub ok: bool,
    pub settings_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Value>,
}

macro_rules! define_aicc_calls {
    ($( $variant:ident($request:ty) => $method:path, $api_type:expr, $model:ident; )+) => {
        #[derive(Debug, Clone, PartialEq)]
        pub enum AiccCall {
            $( $variant($request), )+
        }

        impl AiccCall {
            pub fn method(&self) -> &'static str {
                match self {
                    $( Self::$variant(_) => $method, )+
                }
            }

            pub fn trace_id(&self) -> Option<&str> {
                match self {
                    $( Self::$variant(request) => request.trace_id.as_deref(), )+
                }
            }

            pub fn execution_mode(&self) -> AiccExecutionMode {
                match self {
                    $( Self::$variant(request) => request.execution_mode, )+
                }
            }

            pub fn api_type(&self) -> Option<ApiType> {
                match self {
                    $( Self::$variant(_) => $api_type, )+
                }
            }

            pub fn exact_model(&self) -> Option<&str> {
                match self {
                    $( Self::$variant(request) => aicc_call_exact_model!(request, $model), )+
                }
            }

            pub fn to_params(&self) -> std::result::Result<Value, serde_json::Error> {
                match self {
                    $( Self::$variant(request) => serde_json::to_value(request), )+
                }
            }

            pub fn from_method_and_params(
                method: &str,
                params: Value,
            ) -> std::result::Result<Self, RPCErrors> {
                match method {
                    $( $method => <$request>::from_json(params).map(Self::$variant), )+
                    _ => Err(RPCErrors::UnknownMethod(method.to_string())),
                }
            }
        }
    };
}

macro_rules! aicc_call_exact_model {
    ($request:ident, exact) => {
        Some($request.exact_model.as_str())
    };
    ($request:ident, none) => {{
        let _ = $request;
        None
    }};
}

define_aicc_calls! {
    RouteResolve(RouteResolveRequest) => ai_methods::ROUTE_RESOLVE, None, none;
    ChatCompletionsCreate(LlmChatInvokeRequest) => ai_methods::CHAT_COMPLETIONS_CREATE, Some(ApiType::Llm), exact;
    ImagesGenerate(TextToImageInvokeRequest) => ai_methods::IMAGES_GENERATE, Some(ApiType::ImageTextToImage), exact;
    HelperLlmChat(LlmChatHelperRequest) => ai_methods::HELPER_LLM_CHAT, Some(ApiType::Llm), none;
    HelperTextToImage(TextToImageHelperRequest) => ai_methods::HELPER_TEXT_TO_IMAGE, Some(ApiType::ImageTextToImage), none;
    HelperVideoGenerate(VideoGenerateHelperRequest) => ai_methods::HELPER_VIDEO_GENERATE, Some(ApiType::VideoGenerate), none;
    EmbeddingText(EmbeddingTextRequest) => ai_methods::EMBEDDING_TEXT, Some(ApiType::EmbeddingText), exact;
    EmbeddingMultimodal(EmbeddingMultimodalRequest) => ai_methods::EMBEDDING_MULTIMODAL, Some(ApiType::EmbeddingMultimodal), exact;
    DecisionEvaluate(DecisionEvaluateRequest) => ai_methods::DECISION_EVALUATE, Some(ApiType::Decision), exact;
    Rerank(RerankRequest) => ai_methods::RERANK, Some(ApiType::Rerank), exact;
    ImageToImage(ImageToImageRequest) => ai_methods::IMAGE_IMG2IMG, Some(ApiType::ImageImageToImage), exact;
    ImageInpaint(ImageInpaintRequest) => ai_methods::IMAGE_INPAINT, Some(ApiType::ImageInpaint), exact;
    ImageUpscale(ImageUpscaleRequest) => ai_methods::IMAGE_UPSCALE, Some(ApiType::ImageUpscale), exact;
    ImageBackgroundRemove(ImageBackgroundRemoveRequest) => ai_methods::IMAGE_BG_REMOVE, Some(ApiType::ImageBackgroundRemove), exact;
    VisionOcr(VisionOcrRequest) => ai_methods::VISION_OCR, Some(ApiType::VisionOcr), exact;
    VisionCaption(VisionCaptionRequest) => ai_methods::VISION_CAPTION, Some(ApiType::VisionCaption), exact;
    VisionDetect(VisionDetectRequest) => ai_methods::VISION_DETECT, Some(ApiType::VisionDetect), exact;
    VisionSegment(VisionSegmentRequest) => ai_methods::VISION_SEGMENT, Some(ApiType::VisionSegment), exact;
    AudioTextToSpeech(AudioTextToSpeechRequest) => ai_methods::AUDIO_TTS, Some(ApiType::AudioTextToSpeech), exact;
    AudioSpeechRecognition(AudioSpeechRecognitionRequest) => ai_methods::AUDIO_ASR, Some(ApiType::AudioSpeechRecognition), exact;
    AudioCaption(AudioCaptionRequest) => ai_methods::AUDIO_CAPTION, Some(ApiType::AudioCaption), exact;
    AudioMusic(AudioMusicRequest) => ai_methods::AUDIO_MUSIC, Some(ApiType::AudioMusic), exact;
    AudioEnhance(AudioEnhanceRequest) => ai_methods::AUDIO_ENHANCE, Some(ApiType::AudioEnhance), exact;
    VideoGenerate(VideoGenerateRequest) => ai_methods::VIDEO_GENERATE, Some(ApiType::VideoGenerate), exact;
    VideoEdit(VideoEditRequest) => ai_methods::VIDEO_EDIT, Some(ApiType::VideoEdit), exact;
    VideoExtend(VideoExtendRequest) => ai_methods::VIDEO_EXTEND, Some(ApiType::VideoExtend), exact;
    VideoUpscale(VideoUpscaleRequest) => ai_methods::VIDEO_UPSCALE, Some(ApiType::VideoUpscale), exact;
    ComputerUse(ComputerUseRequest) => ai_methods::AGENT_COMPUTER_USE, Some(ApiType::AgentComputerUse), exact;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CancelRequest {
    pub task_id: String,
}

impl CancelRequest {
    pub fn new(task_id: String) -> Self {
        Self { task_id }
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Failed to parse CancelRequest: {}", error))
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CancelResponse {
    pub task_id: String,
    pub accepted: bool,
}

/// Requests without parameters: `metadata_feed.status`,
/// `metadata_feed.check_now`, `metadata_items.list`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MetadataFeedReq {}

impl MetadataFeedReq {
    pub fn new() -> Self {
        Self {}
    }

    pub fn from_json(value: Value) -> std::result::Result<Self, RPCErrors> {
        serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParseRequestError(format!("Failed to parse MetadataFeedReq: {}", error))
        })
    }
}

/// How far one Provider's inventory has caught up with the effective
/// metadata (`generation`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MetadataProviderStatus {
    pub provider_instance_name: String,
    pub metadata_applied_seq: u64,
    pub routable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// `metadata_feed.status`: the AICC namespace of the configuration
/// subscription (design/arch/config_feed.md) and the Providers' convergence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MetadataFeedStatus {
    pub generation: u64,
    /// `config_feed::FeedStatus`: sources, publishers, conflicts, errors.
    pub feed: Value,
    pub providers: Vec<MetadataProviderStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MetadataFeedCheckNowResponse {
    /// `config_feed::CheckReport`.
    pub report: Value,
    pub status: MetadataFeedStatus,
}

/// `metadata_items.list`: every item of the effective configuration with
/// its origin (`config_feed::ItemSummary`: kind, id, obj_id, iat, origin,
/// trust, shadowed candidates).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MetadataItemsListResponse {
    pub generation: u64,
    pub items: Vec<Value>,
}

impl CancelResponse {
    pub fn new(task_id: String, accepted: bool) -> Self {
        Self { task_id, accepted }
    }
}

/// kRPC transport of [`AiccClient`]; a delegated client adds the
/// `on_behalf_of` parameter to every call.
pub struct AiccKrpcClient {
    client: Box<kRPC>,
    on_behalf_of: Option<Value>,
}

impl AiccKrpcClient {
    pub async fn call(
        &self,
        method: &str,
        mut params: Value,
    ) -> std::result::Result<Value, RPCErrors> {
        if let (Some(on_behalf_of), Value::Object(map)) = (&self.on_behalf_of, &mut params) {
            map.insert(AICC_ON_BEHALF_OF_PARAM.to_string(), on_behalf_of.clone());
        }
        self.client.call(method, params).await
    }

    pub async fn set_context(&self, context: RPCContext) {
        self.client.set_context(context).await;
    }
}

pub enum AiccClient {
    InProcess(Box<dyn AiccHandler>),
    KRPC(Box<AiccKrpcClient>),
}

macro_rules! client_typed_method {
    ($method_fn:ident, $handler_fn:ident, $method:expr, $request:ty, $response:ty) => {
        pub async fn $method_fn(
            &self,
            request: $request,
        ) -> std::result::Result<$response, RPCErrors> {
            match self {
                Self::InProcess(handler) => {
                    let ctx = RPCContext::default();
                    handler.$handler_fn(request, ctx).await
                }
                Self::KRPC(client) => {
                    let request = serde_json::to_value(request).map_err(|error| {
                        RPCErrors::ReasonError(format!(
                            "Failed to serialize {}: {}",
                            stringify!($request),
                            error
                        ))
                    })?;
                    let result = client.call($method, request).await?;
                    serde_json::from_value(result).map_err(|error| {
                        RPCErrors::ParserResponseError(format!(
                            "Failed to parse {}: {}",
                            stringify!($response),
                            error
                        ))
                    })
                }
            }
        }
    };
}

macro_rules! client_inference_method {
    ($method_fn:ident, $handler_fn:ident, $method:expr, $request:ty, $response:ty) => {
        pub async fn $method_fn(
            &self,
            request: $request,
        ) -> std::result::Result<$response, RPCErrors> {
            validate_exact_model_name(&request.exact_model)
                .map_err(|error| error.to_krpc_error())?;
            match self {
                Self::InProcess(handler) => {
                    let ctx = RPCContext::default();
                    handler.$handler_fn(request, ctx).await
                }
                Self::KRPC(client) => {
                    let request = serde_json::to_value(request).map_err(|error| {
                        RPCErrors::ReasonError(format!(
                            "Failed to serialize {}: {}",
                            stringify!($request),
                            error
                        ))
                    })?;
                    let result = client.call($method, request).await?;
                    serde_json::from_value(result).map_err(|error| {
                        RPCErrors::ParserResponseError(format!(
                            "Failed to parse {}: {}",
                            stringify!($response),
                            error
                        ))
                    })
                }
            }
        }
    };
}

impl AiccClient {
    pub fn new(krpc_client: kRPC) -> Self {
        Self::new_krpc(Box::new(krpc_client))
    }

    pub fn new_in_process(handler: Box<dyn AiccHandler>) -> Self {
        Self::InProcess(handler)
    }

    pub fn new_krpc(krpc_client: Box<kRPC>) -> Self {
        Self::KRPC(Box::new(AiccKrpcClient {
            client: krpc_client,
            on_behalf_of: None,
        }))
    }

    /// Calls made through this client are charged to `on_behalf_of.user_id`.
    /// AICC accepts it only from a system service granted
    /// [`AICC_ON_BEHALF_OF_RESOURCE`]; the business App is that service.
    pub fn with_on_behalf_of(self, on_behalf_of: &AiccOnBehalfOf) -> Self {
        match self {
            Self::KRPC(mut client) => {
                client.on_behalf_of = serde_json::to_value(on_behalf_of).ok();
                Self::KRPC(client)
            }
            in_process => in_process,
        }
    }

    /// One usecase-table method (see [`routing_methods`]).
    pub async fn routing_call<Req, Resp>(
        &self,
        method: &str,
        request: &Req,
    ) -> std::result::Result<Resp, RPCErrors>
    where
        Req: Serialize,
        Resp: serde::de::DeserializeOwned,
    {
        let params = serde_json::to_value(request).map_err(|error| {
            RPCErrors::ReasonError(format!("Failed to serialize {method} request: {error}"))
        })?;
        let result = match self {
            Self::InProcess(handler) => {
                handler
                    .handle_usecase_rpc(method, params, RPCContext::default())
                    .await?
            }
            Self::KRPC(client) => client.call(method, params).await?,
        };
        serde_json::from_value(result).map_err(|error| {
            RPCErrors::ParserResponseError(format!("Failed to parse {method} response: {error}"))
        })
    }

    /// One `policy.*` / `price.*` / `credit.*` method (see [`policy_methods`]).
    pub async fn policy_call<Req, Resp>(
        &self,
        method: &str,
        request: &Req,
    ) -> std::result::Result<Resp, RPCErrors>
    where
        Req: Serialize,
        Resp: serde::de::DeserializeOwned,
    {
        let params = serde_json::to_value(request).map_err(|error| {
            RPCErrors::ReasonError(format!("Failed to serialize {method} request: {error}"))
        })?;
        let result = match self {
            Self::InProcess(handler) => {
                handler
                    .handle_policy_rpc(method, params, RPCContext::default())
                    .await?
            }
            Self::KRPC(client) => client.call(method, params).await?,
        };
        serde_json::from_value(result).map_err(|error| {
            RPCErrors::ParserResponseError(format!("Failed to parse {method} response: {error}"))
        })
    }

    pub async fn policy_status(
        &self,
        request: PolicyStatusRequest,
    ) -> std::result::Result<PolicyStatusResponse, RPCErrors> {
        self.policy_call(policy_methods::POLICY_STATUS, &request).await
    }

    /// One page of a user's Credit data, found by DID; with a `transfer_id`
    /// the balance also moves out (design/aicc/aicc_user_policy.md §5.1).
    pub async fn credit_export(
        &self,
        request: crate::CreditExportRequest,
    ) -> std::result::Result<crate::CreditExport, RPCErrors> {
        self.policy_call(policy_methods::CREDIT_EXPORT, &request).await
    }

    /// Import a page `credit_export` returned by another Zone's AICC.
    pub async fn credit_import(
        &self,
        request: &crate::CreditImportRequest,
    ) -> std::result::Result<crate::CreditImportResponse, RPCErrors> {
        self.policy_call(policy_methods::CREDIT_IMPORT, request).await
    }

    /// One `api_token.*` method (see [`crate::api_token_methods`]).
    pub async fn api_token_call<Req, Resp>(
        &self,
        method: &str,
        request: &Req,
    ) -> std::result::Result<Resp, RPCErrors>
    where
        Req: Serialize,
        Resp: serde::de::DeserializeOwned,
    {
        let params = serde_json::to_value(request).map_err(|error| {
            RPCErrors::ReasonError(format!("Failed to serialize {method} request: {error}"))
        })?;
        let result = match self {
            Self::InProcess(handler) => {
                handler
                    .handle_api_token_rpc(method, params, RPCContext::default())
                    .await?
            }
            Self::KRPC(client) => client.call(method, params).await?,
        };
        serde_json::from_value(result).map_err(|error| {
            RPCErrors::ParserResponseError(format!("Failed to parse {method} response: {error}"))
        })
    }

    pub async fn set_context(&self, context: RPCContext) {
        match self {
            Self::InProcess(_) => {}
            Self::KRPC(client) => {
                client.set_context(context).await;
            }
        }
    }

    pub async fn invoke(&self, call: AiccCall) -> std::result::Result<Value, RPCErrors> {
        let result = match call {
            AiccCall::RouteResolve(request) => {
                serde_json::to_value(self.route_resolve(request).await?)
            }
            AiccCall::ChatCompletionsCreate(request) => {
                serde_json::to_value(self.chat_completions_create(request).await?)
            }
            AiccCall::ImagesGenerate(request) => {
                serde_json::to_value(self.images_generate(request).await?)
            }
            AiccCall::HelperLlmChat(request) => {
                serde_json::to_value(self.helper_llm_chat(request).await?)
            }
            AiccCall::HelperTextToImage(request) => {
                serde_json::to_value(self.helper_text_to_image(request).await?)
            }
            AiccCall::HelperVideoGenerate(request) => {
                serde_json::to_value(self.helper_video_generate(request).await?)
            }
            AiccCall::EmbeddingText(request) => {
                serde_json::to_value(self.embedding_text(request).await?)
            }
            AiccCall::EmbeddingMultimodal(request) => {
                serde_json::to_value(self.embedding_multimodal(request).await?)
            }
            AiccCall::DecisionEvaluate(request) => {
                serde_json::to_value(self.decision_evaluate(request).await?)
            }
            AiccCall::Rerank(request) => serde_json::to_value(self.rerank(request).await?),
            AiccCall::ImageToImage(request) => {
                serde_json::to_value(self.image_to_image(request).await?)
            }
            AiccCall::ImageInpaint(request) => {
                serde_json::to_value(self.image_inpaint(request).await?)
            }
            AiccCall::ImageUpscale(request) => {
                serde_json::to_value(self.image_upscale(request).await?)
            }
            AiccCall::ImageBackgroundRemove(request) => {
                serde_json::to_value(self.image_background_remove(request).await?)
            }
            AiccCall::VisionOcr(request) => serde_json::to_value(self.vision_ocr(request).await?),
            AiccCall::VisionCaption(request) => {
                serde_json::to_value(self.vision_caption(request).await?)
            }
            AiccCall::VisionDetect(request) => {
                serde_json::to_value(self.vision_detect(request).await?)
            }
            AiccCall::VisionSegment(request) => {
                serde_json::to_value(self.vision_segment(request).await?)
            }
            AiccCall::AudioTextToSpeech(request) => {
                serde_json::to_value(self.audio_text_to_speech(request).await?)
            }
            AiccCall::AudioSpeechRecognition(request) => {
                serde_json::to_value(self.audio_speech_recognition(request).await?)
            }
            AiccCall::AudioCaption(request) => {
                serde_json::to_value(self.audio_caption(request).await?)
            }
            AiccCall::AudioMusic(request) => serde_json::to_value(self.audio_music(request).await?),
            AiccCall::AudioEnhance(request) => {
                serde_json::to_value(self.audio_enhance(request).await?)
            }
            AiccCall::VideoGenerate(request) => {
                serde_json::to_value(self.video_generate(request).await?)
            }
            AiccCall::VideoEdit(request) => serde_json::to_value(self.video_edit(request).await?),
            AiccCall::VideoExtend(request) => {
                serde_json::to_value(self.video_extend(request).await?)
            }
            AiccCall::VideoUpscale(request) => {
                serde_json::to_value(self.video_upscale(request).await?)
            }
            AiccCall::ComputerUse(request) => {
                serde_json::to_value(self.computer_use(request).await?)
            }
        };
        result.map_err(|error| {
            RPCErrors::ReasonError(format!("Failed to serialize AICC response: {error}"))
        })
    }

    pub async fn decision_evaluate(
        &self,
        request: DecisionEvaluateRequest,
    ) -> std::result::Result<DecisionEvaluateResponse, RPCErrors> {
        request.validate().map_err(|error| error.to_krpc_error())?;
        let response: DecisionEvaluateResponse = match self {
            Self::InProcess(handler) => {
                handler
                    .handle_decision_evaluate(request.clone(), RPCContext::default())
                    .await?
            }
            Self::KRPC(client) => {
                let params = serde_json::to_value(&request)
                    .map_err(|e| RPCErrors::ReasonError(e.to_string()))?;
                let result = client.call(ai_methods::DECISION_EVALUATE, params).await?;
                serde_json::from_value(result)
                    .map_err(|e| RPCErrors::ParserResponseError(e.to_string()))?
            }
        };
        if response.status == AiMethodStatus::Succeeded {
            request
                .validate_answers(&response.answers)
                .map_err(|e| e.to_krpc_error())?;
        }
        Ok(response)
    }

    pub async fn route_resolve(
        &self,
        request: RouteResolveRequest,
    ) -> std::result::Result<RouteResolveResponse, RPCErrors> {
        validate_logical_model_name(&request.logical_model)
            .map_err(|error| error.to_krpc_error())?;
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_route_resolve(request, ctx).await
            }
            Self::KRPC(client) => {
                let req_json = serde_json::to_value(&request).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize RouteResolveRequest: {}",
                        error
                    ))
                })?;
                let result = client.call(ai_methods::ROUTE_RESOLVE, req_json).await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse route.resolve response: {}",
                        error
                    ))
                })
            }
        }
    }

    pub async fn chat_completions_create(
        &self,
        request: LlmChatInvokeRequest,
    ) -> std::result::Result<LlmChatInvokeResponse, RPCErrors> {
        validate_exact_model_name(&request.exact_model).map_err(|error| error.to_krpc_error())?;
        request
            .messages
            .iter()
            .try_for_each(AiMessage::validate)
            .map_err(|err| RPCErrors::ParseRequestError(format!("invalid AiMessage: {err}")))?;
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_chat_completions_create(request, ctx).await
            }
            Self::KRPC(client) => {
                let req_json = serde_json::to_value(&request).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize LlmChatInvokeRequest: {}",
                        error
                    ))
                })?;
                let result = client
                    .call(ai_methods::CHAT_COMPLETIONS_CREATE, req_json)
                    .await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse chat.completions.create response: {}",
                        error
                    ))
                })
            }
        }
    }

    pub async fn images_generate(
        &self,
        request: TextToImageInvokeRequest,
    ) -> std::result::Result<TextToImageInvokeResponse, RPCErrors> {
        validate_exact_model_name(&request.exact_model).map_err(|error| error.to_krpc_error())?;
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_images_generate(request, ctx).await
            }
            Self::KRPC(client) => {
                let req_json = serde_json::to_value(&request).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize TextToImageInvokeRequest: {}",
                        error
                    ))
                })?;
                let result = client.call(ai_methods::IMAGES_GENERATE, req_json).await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse images.generate response: {}",
                        error
                    ))
                })
            }
        }
    }

    pub async fn helper_llm_chat(
        &self,
        request: LlmChatHelperRequest,
    ) -> std::result::Result<LlmChatInvokeResponse, RPCErrors> {
        validate_logical_model_name(&request.logical_model)
            .map_err(|error| error.to_krpc_error())?;
        request
            .messages
            .iter()
            .try_for_each(AiMessage::validate)
            .map_err(|err| RPCErrors::ParseRequestError(format!("invalid AiMessage: {err}")))?;

        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_helper_llm_chat(request, ctx).await
            }
            Self::KRPC(client) => {
                let req_json = serde_json::to_value(&request).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize LlmChatHelperRequest: {}",
                        error
                    ))
                })?;
                let result = client.call(ai_methods::HELPER_LLM_CHAT, req_json).await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse helper.llm_chat response: {}",
                        error
                    ))
                })
            }
        }
    }

    pub async fn helper_text_to_image(
        &self,
        request: TextToImageHelperRequest,
    ) -> std::result::Result<TextToImageInvokeResponse, RPCErrors> {
        validate_logical_model_name(&request.logical_model)
            .map_err(|error| error.to_krpc_error())?;
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_helper_text_to_image(request, ctx).await
            }
            Self::KRPC(client) => {
                let req_json = serde_json::to_value(&request).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize TextToImageHelperRequest: {}",
                        error
                    ))
                })?;
                let result = client
                    .call(ai_methods::HELPER_TEXT_TO_IMAGE, req_json)
                    .await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse helper.text_to_image response: {}",
                        error
                    ))
                })
            }
        }
    }

    client_inference_method!(
        embedding_text,
        handle_embedding_text,
        ai_methods::EMBEDDING_TEXT,
        EmbeddingTextRequest,
        EmbeddingTextResponse
    );
    client_inference_method!(
        embedding_multimodal,
        handle_embedding_multimodal,
        ai_methods::EMBEDDING_MULTIMODAL,
        EmbeddingMultimodalRequest,
        EmbeddingMultimodalResponse
    );
    client_inference_method!(
        rerank,
        handle_rerank,
        ai_methods::RERANK,
        RerankRequest,
        RerankResponse
    );
    client_inference_method!(
        image_to_image,
        handle_image_to_image,
        ai_methods::IMAGE_IMG2IMG,
        ImageToImageRequest,
        ImageToImageResponse
    );
    client_inference_method!(
        image_inpaint,
        handle_image_inpaint,
        ai_methods::IMAGE_INPAINT,
        ImageInpaintRequest,
        ImageInpaintResponse
    );
    client_inference_method!(
        image_upscale,
        handle_image_upscale,
        ai_methods::IMAGE_UPSCALE,
        ImageUpscaleRequest,
        ImageUpscaleResponse
    );
    client_inference_method!(
        image_background_remove,
        handle_image_background_remove,
        ai_methods::IMAGE_BG_REMOVE,
        ImageBackgroundRemoveRequest,
        ImageBackgroundRemoveResponse
    );
    client_inference_method!(
        vision_ocr,
        handle_vision_ocr,
        ai_methods::VISION_OCR,
        VisionOcrRequest,
        VisionOcrResponse
    );
    client_inference_method!(
        vision_caption,
        handle_vision_caption,
        ai_methods::VISION_CAPTION,
        VisionCaptionRequest,
        VisionCaptionResponse
    );
    client_inference_method!(
        vision_detect,
        handle_vision_detect,
        ai_methods::VISION_DETECT,
        VisionDetectRequest,
        VisionDetectResponse
    );
    client_inference_method!(
        vision_segment,
        handle_vision_segment,
        ai_methods::VISION_SEGMENT,
        VisionSegmentRequest,
        VisionSegmentResponse
    );
    client_inference_method!(
        audio_text_to_speech,
        handle_audio_text_to_speech,
        ai_methods::AUDIO_TTS,
        AudioTextToSpeechRequest,
        AudioTextToSpeechResponse
    );
    client_inference_method!(
        audio_speech_recognition,
        handle_audio_speech_recognition,
        ai_methods::AUDIO_ASR,
        AudioSpeechRecognitionRequest,
        AudioSpeechRecognitionResponse
    );
    client_inference_method!(
        audio_caption,
        handle_audio_caption,
        ai_methods::AUDIO_CAPTION,
        AudioCaptionRequest,
        AudioCaptionResponse
    );
    client_inference_method!(
        audio_music,
        handle_audio_music,
        ai_methods::AUDIO_MUSIC,
        AudioMusicRequest,
        AudioMusicResponse
    );
    client_inference_method!(
        audio_enhance,
        handle_audio_enhance,
        ai_methods::AUDIO_ENHANCE,
        AudioEnhanceRequest,
        AudioEnhanceResponse
    );
    pub async fn video_generate(
        &self,
        request: VideoGenerateRequest,
    ) -> std::result::Result<VideoGenerateResponse, RPCErrors> {
        request.validate().map_err(|error| error.to_krpc_error())?;
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_video_generate(request, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let params = serde_json::to_value(&request).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize VideoGenerateRequest: {error}"
                    ))
                })?;
                let result = client.call(ai_methods::VIDEO_GENERATE, params).await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse video.generate response: {error}"
                    ))
                })
            }
        }
    }

    pub async fn helper_video_generate(
        &self,
        request: VideoGenerateHelperRequest,
    ) -> std::result::Result<VideoGenerateResponse, RPCErrors> {
        request.validate().map_err(|error| error.to_krpc_error())?;
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_helper_video_generate(request, RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let params = serde_json::to_value(&request).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize VideoGenerateHelperRequest: {error}"
                    ))
                })?;
                let result = client
                    .call(ai_methods::HELPER_VIDEO_GENERATE, params)
                    .await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse helper.video_generate response: {error}"
                    ))
                })
            }
        }
    }

    client_inference_method!(
        video_edit,
        handle_video_edit,
        ai_methods::VIDEO_EDIT,
        VideoEditRequest,
        VideoEditResponse
    );
    client_inference_method!(
        video_extend,
        handle_video_extend,
        ai_methods::VIDEO_EXTEND,
        VideoExtendRequest,
        VideoExtendResponse
    );
    client_inference_method!(
        video_upscale,
        handle_video_upscale,
        ai_methods::VIDEO_UPSCALE,
        VideoUpscaleRequest,
        VideoUpscaleResponse
    );
    client_inference_method!(
        computer_use,
        handle_computer_use,
        ai_methods::AGENT_COMPUTER_USE,
        ComputerUseRequest,
        ComputerUseResponse
    );
    client_typed_method!(
        reload_settings,
        handle_reload_settings,
        ai_methods::SERVICE_RELOAD_SETTINGS,
        ServiceReloadSettingsRequest,
        ServiceReloadSettingsResponse
    );
    client_typed_method!(
        get_routing,
        handle_get_routing,
        ai_methods::ROUTING_GET,
        RoutingGetRequest,
        RoutingGetResponse
    );
    client_typed_method!(
        update_routing,
        handle_update_routing,
        ai_methods::ROUTING_UPDATE,
        RoutingUpdateRequest,
        RoutingUpdateResponse
    );
    client_typed_method!(
        preview_routing,
        handle_preview_routing,
        ai_methods::ROUTING_PREVIEW,
        RoutingPreviewRequest,
        RoutingPreviewResponse
    );
    client_typed_method!(
        list_events,
        handle_list_events,
        ai_methods::EVENTS_LIST,
        EventsListRequest,
        EventsListResponse
    );
    client_typed_method!(
        query_usage,
        handle_query_usage,
        ai_methods::USAGE_QUERY,
        QueryUsageRequest,
        QueryUsageResponse
    );
    client_typed_method!(
        query_trace,
        handle_query_trace,
        ai_methods::TRACE_QUERY,
        QueryRouteTraceRequest,
        QueryRouteTraceResponse
    );
    client_typed_method!(
        preview_provider_rules,
        handle_preview_provider_rules,
        ai_methods::PROVIDER_PREVIEW_RULES,
        ProviderRulesPreviewRequest,
        ProviderRulesPreviewResponse
    );
    client_typed_method!(
        provider_catalog,
        handle_provider_catalog,
        ai_methods::PROVIDER_CATALOG,
        ProviderCatalogRequest,
        ProviderCatalogResponse
    );
    client_typed_method!(
        list_protocol_adapters,
        handle_list_protocol_adapters,
        ai_methods::PROTOCOL_ADAPTER_LIST,
        ProtocolAdapterListRequest,
        ProtocolAdapterListResponse
    );
    client_typed_method!(
        probe_provider,
        handle_probe_provider,
        ai_methods::PROVIDER_PROBE,
        ProviderProbeRequest,
        ProviderProbeResponse
    );
    client_typed_method!(
        validate_provider,
        handle_validate_provider,
        ai_methods::PROVIDER_VALIDATE,
        ProviderValidateRequest,
        ProviderValidateResponse
    );
    client_typed_method!(
        add_provider,
        handle_add_provider,
        ai_methods::PROVIDER_ADD,
        ProviderAddRequest,
        ProviderAddResponse
    );
    client_typed_method!(
        list_providers,
        handle_list_providers,
        ai_methods::PROVIDER_LIST,
        ProviderListRequest,
        ProviderListResponse
    );
    client_inference_method!(
        provider_health,
        handle_provider_health,
        ai_methods::PROVIDER_HEALTH,
        ProviderHealthRequest,
        ProviderHealthResponse
    );
    client_typed_method!(
        update_provider,
        handle_update_provider,
        ai_methods::PROVIDER_UPDATE,
        ProviderUpdateRequest,
        ProviderUpdateResponse
    );
    client_typed_method!(
        delete_provider,
        handle_delete_provider,
        ai_methods::PROVIDER_DELETE,
        ProviderDeleteRequest,
        ProviderDeleteResponse
    );
    client_typed_method!(
        refresh_provider_models,
        handle_refresh_provider_models,
        ai_methods::PROVIDER_REFRESH_MODELS,
        ProviderRefreshModelsRequest,
        ProviderRefreshModelsResponse
    );

    pub async fn cancel(&self, task_id: &str) -> std::result::Result<CancelResponse, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                handler.handle_cancel(task_id, ctx).await
            }
            Self::KRPC(client) => {
                let req = CancelRequest::new(task_id.to_string());
                let req_json = serde_json::to_value(&req).map_err(|error| {
                    RPCErrors::ReasonError(format!("Failed to serialize CancelRequest: {}", error))
                })?;
                let result = client.call(ai_methods::CANCEL, req_json).await?;
                serde_json::from_value(result).map_err(|error| {
                    RPCErrors::ParserResponseError(format!(
                        "Failed to parse cancel response: {}",
                        error
                    ))
                })
            }
        }
    }

    async fn call_voice<Req: Serialize, Resp: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        request: &Req,
    ) -> std::result::Result<Resp, RPCErrors> {
        let Self::KRPC(client) = self else {
            unreachable!("in-process voice calls are dispatched by the caller");
        };
        let request = serde_json::to_value(request).map_err(|error| {
            RPCErrors::ReasonError(format!("Failed to serialize {method} request: {error}"))
        })?;
        let result = client.call(method, request).await?;
        serde_json::from_value(result).map_err(|error| {
            RPCErrors::ParserResponseError(format!("Failed to parse {method} response: {error}"))
        })
    }

    /// Registers the caller's voice on the device that serves `exact_model`.
    pub async fn audio_voice_create(
        &self,
        request: AudioVoiceCreateRequest,
    ) -> std::result::Result<AudioVoiceCreateResponse, RPCErrors> {
        request.validate().map_err(|error| error.to_krpc_error())?;
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_audio_voice_create(request, RPCContext::default())
                    .await
            }
            Self::KRPC(_) => {
                self.call_voice(ai_methods::AUDIO_VOICE_CREATE, &request)
                    .await
            }
        }
    }

    pub async fn audio_voice_list(&self) -> std::result::Result<AudioVoiceListResponse, RPCErrors> {
        let request = AudioVoiceListRequest::default();
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_audio_voice_list(request, RPCContext::default())
                    .await
            }
            Self::KRPC(_) => self.call_voice(ai_methods::AUDIO_VOICE_LIST, &request).await,
        }
    }

    pub async fn audio_voice_delete(
        &self,
        voice_ref: &str,
    ) -> std::result::Result<AudioVoiceDeleteResponse, RPCErrors> {
        validate_voice_ref(voice_ref).map_err(|error| error.to_krpc_error())?;
        let request = AudioVoiceDeleteRequest::new(voice_ref);
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_audio_voice_delete(request, RPCContext::default())
                    .await
            }
            Self::KRPC(_) => {
                self.call_voice(ai_methods::AUDIO_VOICE_DELETE, &request)
                    .await
            }
        }
    }

    pub async fn list_models(&self) -> std::result::Result<Value, RPCErrors> {
        match self {
            Self::InProcess(handler) => {
                handler
                    .handle_list_models(ListModelsRequest::new(), RPCContext::default())
                    .await
            }
            Self::KRPC(client) => {
                let request = serde_json::to_value(ListModelsRequest::new()).map_err(|error| {
                    RPCErrors::ReasonError(format!(
                        "Failed to serialize ListModelsRequest: {}",
                        error
                    ))
                })?;
                client.call(ai_methods::MODELS_LIST, request).await
            }
        }
    }

    /// `models.list` with `view: "provider"`.
    pub async fn provider_view(&self) -> std::result::Result<crate::AiccProviderView, RPCErrors> {
        let request = ListModelsRequest {
            view: Some(AiccListView::Provider),
        };
        let value = match self {
            Self::InProcess(handler) => {
                handler
                    .handle_list_models(request, RPCContext::default())
                    .await?
            }
            Self::KRPC(client) => {
                let request = serde_json::to_value(request).map_err(|error| {
                    RPCErrors::ReasonError(format!("Failed to serialize ListModelsRequest: {error}"))
                })?;
                client.call(ai_methods::MODELS_LIST, request).await?
            }
        };
        serde_json::from_value(value).map_err(|error| {
            RPCErrors::ParserResponseError(format!("Failed to parse AiccProviderView: {error}"))
        })
    }

    async fn call_metadata_feed<R: serde::de::DeserializeOwned>(
        &self,
        method: &str,
    ) -> std::result::Result<R, RPCErrors> {
        let result = match self {
            Self::InProcess(handler) => {
                let ctx = RPCContext::default();
                match method {
                    ai_methods::METADATA_FEED_STATUS => {
                        json!(handler.handle_metadata_feed_status(ctx).await?)
                    }
                    ai_methods::METADATA_FEED_CHECK_NOW => {
                        json!(handler.handle_metadata_feed_check_now(ctx).await?)
                    }
                    _ => json!(handler.handle_metadata_items_list(ctx).await?),
                }
            }
            Self::KRPC(client) => client.call(method, json!(MetadataFeedReq::new())).await?,
        };
        serde_json::from_value(result).map_err(|error| {
            RPCErrors::ParserResponseError(format!("Failed to parse {method} response: {error}"))
        })
    }

    pub async fn metadata_feed_status(&self) -> std::result::Result<MetadataFeedStatus, RPCErrors> {
        self.call_metadata_feed(ai_methods::METADATA_FEED_STATUS)
            .await
    }

    pub async fn metadata_feed_check_now(
        &self,
    ) -> std::result::Result<MetadataFeedCheckNowResponse, RPCErrors> {
        self.call_metadata_feed(ai_methods::METADATA_FEED_CHECK_NOW)
            .await
    }

    pub async fn metadata_items_list(
        &self,
    ) -> std::result::Result<MetadataItemsListResponse, RPCErrors> {
        self.call_metadata_feed(ai_methods::METADATA_ITEMS_LIST)
            .await
    }
}

#[async_trait]
pub trait AiccHandler: Send + Sync {
    async fn handle_cancel(
        &self,
        task_id: &str,
        ctx: RPCContext,
    ) -> std::result::Result<CancelResponse, RPCErrors>;

    async fn handle_route_resolve(
        &self,
        _request: RouteResolveRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<RouteResolveResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::ROUTE_RESOLVE.to_string(),
        ))
    }

    async fn handle_chat_completions_create(
        &self,
        _request: LlmChatInvokeRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<LlmChatInvokeResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::CHAT_COMPLETIONS_CREATE.to_string(),
        ))
    }

    async fn handle_images_generate(
        &self,
        _request: TextToImageInvokeRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<TextToImageInvokeResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::IMAGES_GENERATE.to_string(),
        ))
    }

    async fn handle_helper_llm_chat(
        &self,
        _request: LlmChatHelperRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<LlmChatInvokeResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::HELPER_LLM_CHAT.to_string(),
        ))
    }

    async fn handle_helper_text_to_image(
        &self,
        _request: TextToImageHelperRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<TextToImageInvokeResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::HELPER_TEXT_TO_IMAGE.to_string(),
        ))
    }

    async fn handle_embedding_text(
        &self,
        _request: EmbeddingTextRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<EmbeddingTextResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::EMBEDDING_TEXT.to_string(),
        ))
    }

    async fn handle_embedding_multimodal(
        &self,
        _request: EmbeddingMultimodalRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<EmbeddingMultimodalResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::EMBEDDING_MULTIMODAL.to_string(),
        ))
    }

    async fn handle_decision_evaluate(
        &self,
        _request: DecisionEvaluateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<DecisionEvaluateResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::DECISION_EVALUATE.to_owned(),
        ))
    }

    async fn handle_rerank(
        &self,
        _request: RerankRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<RerankResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(ai_methods::RERANK.to_string()))
    }

    async fn handle_image_to_image(
        &self,
        _request: ImageToImageRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ImageToImageResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::IMAGE_IMG2IMG.to_string(),
        ))
    }

    async fn handle_image_inpaint(
        &self,
        _request: ImageInpaintRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ImageInpaintResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::IMAGE_INPAINT.to_string(),
        ))
    }

    async fn handle_image_upscale(
        &self,
        _request: ImageUpscaleRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ImageUpscaleResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::IMAGE_UPSCALE.to_string(),
        ))
    }

    async fn handle_image_background_remove(
        &self,
        _request: ImageBackgroundRemoveRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ImageBackgroundRemoveResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::IMAGE_BG_REMOVE.to_string(),
        ))
    }

    async fn handle_vision_ocr(
        &self,
        _request: VisionOcrRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VisionOcrResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(ai_methods::VISION_OCR.to_string()))
    }

    async fn handle_vision_caption(
        &self,
        _request: VisionCaptionRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VisionCaptionResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::VISION_CAPTION.to_string(),
        ))
    }

    async fn handle_vision_detect(
        &self,
        _request: VisionDetectRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VisionDetectResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::VISION_DETECT.to_string(),
        ))
    }

    async fn handle_vision_segment(
        &self,
        _request: VisionSegmentRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VisionSegmentResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::VISION_SEGMENT.to_string(),
        ))
    }

    async fn handle_audio_text_to_speech(
        &self,
        _request: AudioTextToSpeechRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioTextToSpeechResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(ai_methods::AUDIO_TTS.to_string()))
    }

    async fn handle_audio_speech_recognition(
        &self,
        _request: AudioSpeechRecognitionRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioSpeechRecognitionResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(ai_methods::AUDIO_ASR.to_string()))
    }

    async fn handle_audio_caption(
        &self,
        _request: AudioCaptionRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioCaptionResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::AUDIO_CAPTION.to_string(),
        ))
    }

    async fn handle_audio_music(
        &self,
        _request: AudioMusicRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioMusicResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::AUDIO_MUSIC.to_string(),
        ))
    }

    async fn handle_audio_enhance(
        &self,
        _request: AudioEnhanceRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioEnhanceResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::AUDIO_ENHANCE.to_string(),
        ))
    }

    async fn handle_audio_voice_create(
        &self,
        _request: AudioVoiceCreateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioVoiceCreateResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::AUDIO_VOICE_CREATE.to_string(),
        ))
    }

    async fn handle_audio_voice_list(
        &self,
        _request: AudioVoiceListRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioVoiceListResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::AUDIO_VOICE_LIST.to_string(),
        ))
    }

    async fn handle_audio_voice_delete(
        &self,
        _request: AudioVoiceDeleteRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<AudioVoiceDeleteResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::AUDIO_VOICE_DELETE.to_string(),
        ))
    }

    async fn handle_video_generate(
        &self,
        _request: VideoGenerateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VideoGenerateResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::VIDEO_GENERATE.to_string(),
        ))
    }

    async fn handle_helper_video_generate(
        &self,
        _request: VideoGenerateHelperRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VideoGenerateResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::HELPER_VIDEO_GENERATE.to_string(),
        ))
    }

    async fn handle_video_edit(
        &self,
        _request: VideoEditRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VideoEditResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(ai_methods::VIDEO_EDIT.to_string()))
    }

    async fn handle_video_extend(
        &self,
        _request: VideoExtendRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VideoExtendResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::VIDEO_EXTEND.to_string(),
        ))
    }

    async fn handle_video_upscale(
        &self,
        _request: VideoUpscaleRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<VideoUpscaleResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::VIDEO_UPSCALE.to_string(),
        ))
    }

    async fn handle_computer_use(
        &self,
        _request: ComputerUseRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ComputerUseResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::AGENT_COMPUTER_USE.to_string(),
        ))
    }

    async fn handle_reload_settings(
        &self,
        _request: ServiceReloadSettingsRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ServiceReloadSettingsResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::SERVICE_RELOAD_SETTINGS.to_string(),
        ))
    }

    async fn handle_get_routing(
        &self,
        _request: RoutingGetRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<RoutingGetResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::ROUTING_GET.to_string(),
        ))
    }

    async fn handle_update_routing(
        &self,
        _request: RoutingUpdateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<RoutingUpdateResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::ROUTING_UPDATE.to_string(),
        ))
    }

    async fn handle_preview_routing(
        &self,
        _request: RoutingPreviewRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<RoutingPreviewResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::ROUTING_PREVIEW.to_string(),
        ))
    }

    async fn handle_list_events(
        &self,
        _request: EventsListRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<EventsListResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::EVENTS_LIST.to_string(),
        ))
    }

    /// The usecase table, routing groups and App bindings; the typed
    /// requests and responses are in `aicc_routing`.
    async fn handle_usecase_rpc(
        &self,
        method: &str,
        _params: Value,
        _ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        Err(RPCErrors::UnknownMethod(method.to_string()))
    }

    /// Every `policy.*`, `price.*` and `credit.*` method; the typed requests
    /// and responses are in `aicc_quota`.
    async fn handle_policy_rpc(
        &self,
        method: &str,
        _params: Value,
        _ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        Err(RPCErrors::UnknownMethod(method.to_string()))
    }

    /// Every `api_token.*` method; the typed requests and responses are in
    /// `aicc_api_token`.
    async fn handle_api_token_rpc(
        &self,
        method: &str,
        _params: Value,
        _ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        Err(RPCErrors::UnknownMethod(method.to_string()))
    }

    async fn handle_query_usage(
        &self,
        _request: QueryUsageRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<QueryUsageResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::USAGE_QUERY.to_string(),
        ))
    }

    async fn handle_query_trace(
        &self,
        _request: QueryRouteTraceRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<QueryRouteTraceResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::TRACE_QUERY.to_string(),
        ))
    }

    async fn handle_preview_provider_rules(&self, _request: ProviderRulesPreviewRequest, _ctx: RPCContext) -> std::result::Result<ProviderRulesPreviewResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(ai_methods::PROVIDER_PREVIEW_RULES.to_string()))
    }

    async fn handle_provider_catalog(
        &self,
        _request: ProviderCatalogRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderCatalogResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_CATALOG.to_string(),
        ))
    }

    async fn handle_list_protocol_adapters(
        &self,
        _request: ProtocolAdapterListRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProtocolAdapterListResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROTOCOL_ADAPTER_LIST.to_string(),
        ))
    }

    async fn handle_probe_provider(
        &self,
        _request: ProviderProbeRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderProbeResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_PROBE.to_string(),
        ))
    }

    async fn handle_validate_provider(
        &self,
        _request: ProviderValidateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderValidateResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_VALIDATE.to_string(),
        ))
    }

    async fn handle_add_provider(
        &self,
        _request: ProviderAddRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderAddResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_ADD.to_string(),
        ))
    }

    async fn handle_list_providers(
        &self,
        _request: ProviderListRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderListResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_LIST.to_string(),
        ))
    }

    async fn handle_provider_health(
        &self,
        _request: ProviderHealthRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderHealthResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_HEALTH.to_string(),
        ))
    }

    async fn handle_update_provider(
        &self,
        _request: ProviderUpdateRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderUpdateResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_UPDATE.to_string(),
        ))
    }

    async fn handle_delete_provider(
        &self,
        _request: ProviderDeleteRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderDeleteResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_DELETE.to_string(),
        ))
    }

    async fn handle_refresh_provider_models(
        &self,
        _request: ProviderRefreshModelsRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<ProviderRefreshModelsResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::PROVIDER_REFRESH_MODELS.to_string(),
        ))
    }

    async fn handle_list_models(
        &self,
        _request: ListModelsRequest,
        _ctx: RPCContext,
    ) -> std::result::Result<Value, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::MODELS_LIST.to_string(),
        ))
    }

    async fn handle_metadata_feed_status(
        &self,
        _ctx: RPCContext,
    ) -> std::result::Result<MetadataFeedStatus, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::METADATA_FEED_STATUS.to_string(),
        ))
    }

    async fn handle_metadata_feed_check_now(
        &self,
        _ctx: RPCContext,
    ) -> std::result::Result<MetadataFeedCheckNowResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::METADATA_FEED_CHECK_NOW.to_string(),
        ))
    }

    async fn handle_metadata_items_list(
        &self,
        _ctx: RPCContext,
    ) -> std::result::Result<MetadataItemsListResponse, RPCErrors> {
        Err(RPCErrors::UnknownMethod(
            ai_methods::METADATA_ITEMS_LIST.to_string(),
        ))
    }
}

pub struct AiccServerHandler<T: AiccHandler>(pub T);

impl<T: AiccHandler> AiccServerHandler<T> {
    pub fn new(handler: T) -> Self {
        Self(handler)
    }
}

#[async_trait]
impl<T: AiccHandler> RPCHandler for AiccServerHandler<T> {
    async fn handle_rpc_call(
        &self,
        mut req: RPCRequest,
        ip_from: IpAddr,
    ) -> std::result::Result<RPCResponse, RPCErrors> {
        let on_behalf_of = take_on_behalf_of(&mut req.params)?;
        let contract_version = take_contract_version(&mut req.params)?;
        AICC_REQUEST_CONTRACT_VERSION
            .scope(
                contract_version,
                AICC_REQUEST_ON_BEHALF_OF.scope(on_behalf_of, self.dispatch(req, ip_from)),
            )
            .await
    }
}

tokio::task_local! {
    static AICC_REQUEST_ON_BEHALF_OF: Option<AiccOnBehalfOf>;
    static AICC_REQUEST_CONTRACT_VERSION: Option<u32>;
}

/// The contract version the calling AICC sent ([`AICC_CONTRACT_VERSION_PARAM`]);
/// `None` when it sent none (version 1).
pub fn current_aicc_contract_version() -> Option<u32> {
    AICC_REQUEST_CONTRACT_VERSION
        .try_with(Clone::clone)
        .ok()
        .flatten()
}

/// Run `future` as a request that declared `contract_version` (tests).
pub async fn with_aicc_contract_version<F: std::future::Future>(
    contract_version: Option<u32>,
    future: F,
) -> F::Output {
    AICC_REQUEST_CONTRACT_VERSION.scope(contract_version, future).await
}

fn take_contract_version(params: &mut Value) -> std::result::Result<Option<u32>, RPCErrors> {
    let Some(value) = params
        .as_object_mut()
        .and_then(|params| params.remove(crate::AICC_CONTRACT_VERSION_PARAM))
    else {
        return Ok(None);
    };
    value
        .as_u64()
        .filter(|version| *version >= 1 && *version <= u32::MAX as u64)
        .map(|version| Some(version as u32))
        .ok_or_else(|| {
            RPCErrors::ParseRequestError(format!(
                "invalid {}: a positive integer is required",
                crate::AICC_CONTRACT_VERSION_PARAM
            ))
        })
}

/// The `on_behalf_of` parameter of the AICC request being served; AICC
/// decides whether the caller may send it.
pub fn current_aicc_on_behalf_of() -> Option<AiccOnBehalfOf> {
    AICC_REQUEST_ON_BEHALF_OF
        .try_with(Clone::clone)
        .ok()
        .flatten()
}

/// Run `future` as a request carrying `on_behalf_of` (in-process callers, tests).
pub async fn with_aicc_on_behalf_of<F: std::future::Future>(
    on_behalf_of: Option<AiccOnBehalfOf>,
    future: F,
) -> F::Output {
    AICC_REQUEST_ON_BEHALF_OF.scope(on_behalf_of, future).await
}

fn take_on_behalf_of(params: &mut Value) -> std::result::Result<Option<AiccOnBehalfOf>, RPCErrors> {
    let Some(value) = params
        .as_object_mut()
        .and_then(|params| params.remove(AICC_ON_BEHALF_OF_PARAM))
    else {
        return Ok(None);
    };
    serde_json::from_value(value)
        .map(Some)
        .map_err(|error| RPCErrors::ParseRequestError(format!("invalid on_behalf_of: {error}")))
}

impl<T: AiccHandler> AiccServerHandler<T> {
    async fn dispatch(
        &self,
        req: RPCRequest,
        ip_from: IpAddr,
    ) -> std::result::Result<RPCResponse, RPCErrors> {
        let seq = req.seq;
        let trace_id = req.trace_id.clone();
        let ctx = RPCContext::from_request(&req, ip_from);

        let method = req.method.clone();
        let result = match method.as_str() {
            ai_methods::CANCEL => {
                let cancel_req = CancelRequest::from_json(req.params)?;
                let result = self.0.handle_cancel(&cancel_req.task_id, ctx).await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::ROUTE_RESOLVE => {
                let route_req = RouteResolveRequest::from_json(req.params)?;
                let result = self.0.handle_route_resolve(route_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::CHAT_COMPLETIONS_CREATE => {
                let invoke_req = LlmChatInvokeRequest::from_json(req.params)?;
                invoke_req
                    .messages
                    .iter()
                    .try_for_each(AiMessage::validate)
                    .map_err(|err| {
                        RPCErrors::ParseRequestError(format!("invalid AiMessage: {err}"))
                    })?;
                let result = self
                    .0
                    .handle_chat_completions_create(invoke_req, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::IMAGES_GENERATE => {
                let invoke_req = TextToImageInvokeRequest::from_json(req.params)?;
                let result = self.0.handle_images_generate(invoke_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::HELPER_LLM_CHAT => {
                let method_req = LlmChatHelperRequest::from_json(req.params)?;
                let result = self.0.handle_helper_llm_chat(method_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::HELPER_TEXT_TO_IMAGE => {
                let method_req = TextToImageHelperRequest::from_json(req.params)?;
                let result = self.0.handle_helper_text_to_image(method_req, ctx).await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::METADATA_FEED_STATUS => {
                MetadataFeedReq::from_json(req.params)?;
                RPCResult::Success(json!(self.0.handle_metadata_feed_status(ctx).await?))
            }
            ai_methods::METADATA_FEED_CHECK_NOW => {
                MetadataFeedReq::from_json(req.params)?;
                RPCResult::Success(json!(self.0.handle_metadata_feed_check_now(ctx).await?))
            }
            ai_methods::METADATA_ITEMS_LIST => {
                MetadataFeedReq::from_json(req.params)?;
                RPCResult::Success(json!(self.0.handle_metadata_items_list(ctx).await?))
            }
            ai_methods::EMBEDDING_TEXT => RPCResult::Success(json!(
                self.0
                    .handle_embedding_text(EmbeddingTextRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::EMBEDDING_MULTIMODAL => RPCResult::Success(json!(
                self.0
                    .handle_embedding_multimodal(
                        EmbeddingMultimodalRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::DECISION_EVALUATE => {
                let result = self
                    .0
                    .handle_decision_evaluate(DecisionEvaluateRequest::from_json(req.params)?, ctx)
                    .await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::RERANK => RPCResult::Success(json!(
                self.0
                    .handle_rerank(RerankRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::IMAGE_IMG2IMG => RPCResult::Success(json!(
                self.0
                    .handle_image_to_image(ImageToImageRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::IMAGE_INPAINT => RPCResult::Success(json!(
                self.0
                    .handle_image_inpaint(ImageInpaintRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::IMAGE_UPSCALE => RPCResult::Success(json!(
                self.0
                    .handle_image_upscale(ImageUpscaleRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::IMAGE_BG_REMOVE => RPCResult::Success(json!(
                self.0
                    .handle_image_background_remove(
                        ImageBackgroundRemoveRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::VISION_OCR => RPCResult::Success(json!(
                self.0
                    .handle_vision_ocr(VisionOcrRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::VISION_CAPTION => RPCResult::Success(json!(
                self.0
                    .handle_vision_caption(VisionCaptionRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::VISION_DETECT => RPCResult::Success(json!(
                self.0
                    .handle_vision_detect(VisionDetectRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::VISION_SEGMENT => RPCResult::Success(json!(
                self.0
                    .handle_vision_segment(VisionSegmentRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::AUDIO_TTS => RPCResult::Success(json!(
                self.0
                    .handle_audio_text_to_speech(
                        AudioTextToSpeechRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::AUDIO_VOICE_CREATE => RPCResult::Success(json!(
                self.0
                    .handle_audio_voice_create(
                        AudioVoiceCreateRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::AUDIO_VOICE_LIST => RPCResult::Success(json!(
                self.0
                    .handle_audio_voice_list(AudioVoiceListRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::AUDIO_VOICE_DELETE => RPCResult::Success(json!(
                self.0
                    .handle_audio_voice_delete(
                        AudioVoiceDeleteRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::AUDIO_ASR => RPCResult::Success(json!(
                self.0
                    .handle_audio_speech_recognition(
                        AudioSpeechRecognitionRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::AUDIO_CAPTION => RPCResult::Success(json!(
                self.0
                    .handle_audio_caption(AudioCaptionRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::AUDIO_MUSIC => RPCResult::Success(json!(
                self.0
                    .handle_audio_music(AudioMusicRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::AUDIO_ENHANCE => RPCResult::Success(json!(
                self.0
                    .handle_audio_enhance(AudioEnhanceRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::VIDEO_GENERATE => RPCResult::Success(json!(
                self.0
                    .handle_video_generate(VideoGenerateRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::HELPER_VIDEO_GENERATE => RPCResult::Success(json!(
                self.0
                    .handle_helper_video_generate(
                        VideoGenerateHelperRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::VIDEO_EDIT => RPCResult::Success(json!(
                self.0
                    .handle_video_edit(VideoEditRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::VIDEO_EXTEND => RPCResult::Success(json!(
                self.0
                    .handle_video_extend(VideoExtendRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::VIDEO_UPSCALE => RPCResult::Success(json!(
                self.0
                    .handle_video_upscale(VideoUpscaleRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::AGENT_COMPUTER_USE => RPCResult::Success(json!(
                self.0
                    .handle_computer_use(ComputerUseRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::SERVICE_RELOAD_SETTINGS => RPCResult::Success(json!(
                self.0
                    .handle_reload_settings(
                        ServiceReloadSettingsRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::ROUTING_GET => RPCResult::Success(json!(
                self.0
                    .handle_get_routing(RoutingGetRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::ROUTING_UPDATE => RPCResult::Success(json!(
                self.0
                    .handle_update_routing(RoutingUpdateRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::ROUTING_PREVIEW => RPCResult::Success(json!(
                self.0
                    .handle_preview_routing(RoutingPreviewRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::EVENTS_LIST => RPCResult::Success(json!(
                self.0
                    .handle_list_events(EventsListRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            method if crate::routing_methods::is_usecase_method(method) => {
                RPCResult::Success(self.0.handle_usecase_rpc(method, req.params, ctx).await?)
            }
            method if policy_methods::is_policy_method(method) => {
                RPCResult::Success(self.0.handle_policy_rpc(method, req.params, ctx).await?)
            }
            method if crate::api_token_methods::is_api_token_method(method) => {
                RPCResult::Success(self.0.handle_api_token_rpc(method, req.params, ctx).await?)
            }
            ai_methods::USAGE_QUERY => RPCResult::Success(json!(
                self.0
                    .handle_query_usage(QueryUsageRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::TRACE_QUERY => RPCResult::Success(json!(
                self.0
                    .handle_query_trace(QueryRouteTraceRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_PREVIEW_RULES => {
                let request = ProviderRulesPreviewRequest::from_json(req.params)?;
                let result = self.0.handle_preview_provider_rules(request, ctx).await?;
                RPCResult::Success(json!(result))
            }
            ai_methods::PROVIDER_CATALOG => RPCResult::Success(json!(
                self.0
                    .handle_provider_catalog(ProviderCatalogRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROTOCOL_ADAPTER_LIST => RPCResult::Success(json!(
                self.0
                    .handle_list_protocol_adapters(
                        ProtocolAdapterListRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::PROVIDER_PROBE => RPCResult::Success(json!(
                self.0
                    .handle_probe_provider(ProviderProbeRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_VALIDATE => RPCResult::Success(json!(
                self.0
                    .handle_validate_provider(ProviderValidateRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_ADD => RPCResult::Success(json!(
                self.0
                    .handle_add_provider(ProviderAddRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_LIST => RPCResult::Success(json!(
                self.0
                    .handle_list_providers(ProviderListRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_HEALTH => RPCResult::Success(json!(
                self.0
                    .handle_provider_health(ProviderHealthRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_UPDATE => RPCResult::Success(json!(
                self.0
                    .handle_update_provider(ProviderUpdateRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_DELETE => RPCResult::Success(json!(
                self.0
                    .handle_delete_provider(ProviderDeleteRequest::from_json(req.params)?, ctx)
                    .await?
            )),
            ai_methods::PROVIDER_REFRESH_MODELS => RPCResult::Success(json!(
                self.0
                    .handle_refresh_provider_models(
                        ProviderRefreshModelsRequest::from_json(req.params)?,
                        ctx
                    )
                    .await?
            )),
            ai_methods::MODELS_LIST => RPCResult::Success(
                self.0
                    .handle_list_models(ListModelsRequest::from_json(req.params)?, ctx)
                    .await?,
            ),
            _ => return Err(RPCErrors::UnknownMethod(req.method.clone())),
        };

        Ok(RPCResponse {
            result,
            seq,
            trace_id,
        })
    }
}

pub fn generate_aicc_service_doc() -> AppDoc {
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    let owner_did = DID::from_str("did:bns:buckyos").unwrap();
    AppDoc::builder(
        AppType::Service,
        AICC_SERVICE_UNIQUE_ID,
        VERSION,
        "did:bns:buckyos",
        &owner_did,
    )
    .show_name("AI Compute Center")
    .selector_type(SelectorType::Random)
    .build()
    .unwrap()
}
