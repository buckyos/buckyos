use super::*;

#[test]
fn local_context_diagnostics_only_prepare_visible_priced_models() {
    use crate::model::llm_tests::{builtin_catalog, inventory};
    use crate::policy::{Access, RestrictedAccess};
    use buckyos_api::ApiType;

    let mut local = inventory("qwen", "qwen3.5-4b", "qwen3.5-4b", "local", &["thinking"]);
    local.models[0]
        .capabilities
        .insert("max_context_tokens".into(), json!(16_384));
    let models = crate::service::builtin_registry_for_test(&builtin_catalog(), &[local]);
    let layers = UsecaseLayers::default();
    let check = |access| {
        models_for_route_checks(&models, &layers, "llm.vision", ApiType::Llm, access).unwrap()
    };
    assert!(check(None).is_empty());
    let names: BTreeSet<_> = models
        .model_views()
        .into_iter()
        .map(|m| m.exact_model)
        .collect();
    let visible = BTreeMap::from([("local".into(), names.clone())]);
    let hidden = Access::Restricted(RestrictedAccess::default());
    let unpriced = Access::Restricted(RestrictedAccess {
        visible: visible.clone(),
        unpriced: names,
    });
    let priced = Access::Restricted(RestrictedAccess {
        visible,
        unpriced: BTreeSet::new(),
    });
    assert!(check(Some(&hidden)).is_empty());
    assert!(check(Some(&unpriced)).is_empty());
    assert!(!check(Some(&priced)).is_empty());
}

#[test]
fn context_errors_report_only_the_largest_usable_window() {
    use crate::policy::{Access, RestrictedAccess};
    use crate::routing::{
        ContextShortfall, FilterReasonTrace, FilteredCandidateTrace, CONTEXT_LENGTH_INSUFFICIENT,
    };

    let candidate = |name: &str, available| FilteredCandidateTrace {
        exact_model: format!("model@{name}"),
        provider_instance_name: name.into(),
        reasons: vec![FilterReasonTrace {
            code: CONTEXT_LENGTH_INSUFFICIENT.into(),
            summary: String::new(),
            context: Some(ContextShortfall {
                required_context_tokens: 32_832,
                available_context_tokens: available,
            }),
        }],
    };
    let access = Access::Restricted(RestrictedAccess {
        visible: ["small", "large", "unknown", "unpriced"]
            .into_iter()
            .map(|name| (name.into(), BTreeSet::from([format!("model@{name}")])))
            .collect(),
        unpriced: BTreeSet::from(["model@unpriced".into()]),
    });
    let resolve = |filtered, usecase| {
        let error = RoutingError::NoCandidate {
            model: "llm.vision".into(),
            filtered,
        };
        AiccError::from_krpc_error(&routing_error(error, &access, usecase, true)).unwrap()
    };
    let hidden = candidate("hidden", Some(32_800));
    let unpriced = candidate("unpriced", Some(32_801));
    let unknown = candidate("unknown", None);
    let error = resolve(
        vec![
            hidden.clone(),
            unpriced.clone(),
            candidate("large", Some(32_768)),
            candidate("small", Some(16_384)),
            unknown.clone(),
        ],
        Some("llm.vision"),
    );
    assert_eq!(error.code, AiccErrorCode::ContextLengthExceeded);
    assert!(!error.message.contains("model@"));
    assert_eq!(
        error.details,
        Some(json!({
            "usecase": "llm.vision",
            "required_context_tokens": 32_832,
            "available_context_tokens": 32_768
        }))
    );
    let error = resolve(vec![unknown], None);
    assert_eq!(error.code, AiccErrorCode::ContextLengthExceeded);
    assert_eq!(
        error.details,
        Some(json!({"required_context_tokens": 32_832}))
    );
    let error = resolve(vec![hidden, unpriced], None);
    assert_eq!(error.code, AiccErrorCode::NoCandidateModel);
    assert!(error.details.is_none());
}

fn llm_request(documents: &[(&str, bool)]) -> AiccCall {
    let content = documents
        .iter()
        .map(|(mime, in_tool_result)| {
            let source = ResourceRef::base64(mime.to_string(), "AAAA".to_string());
            if *in_tool_result {
                buckyos_api::AiContent::ToolResult {
                    call_id: "call-1".to_string(),
                    content: vec![buckyos_api::AiToolResultContent::Document {
                        source,
                        title: None,
                    }],
                    is_error: false,
                }
            } else {
                buckyos_api::AiContent::Document {
                    source,
                    title: None,
                }
            }
        })
        .collect();
    AiccCall::ChatCompletionsCreate(buckyos_api::LlmChatInvokeRequest::new(
        "m@p",
        vec![buckyos_api::AiMessage::new(buckyos_api::AiRole::User, content)],
    ))
}

fn mime_of(source: &ResourceRef) -> Option<String> {
    match source {
        ResourceRef::Base64 { mime, .. } => Some(mime.clone()),
        _ => None,
    }
}

#[test]
fn vision_is_required_for_chat_images_including_history_and_tool_results() {
    use buckyos_api::{AiContent, AiMessage, AiRole, AiToolResultContent};

    let text = AiMessage::text(AiRole::User, "see attachment photo.png (obj_id:...)");
    let image = AiMessage::new(
        AiRole::User,
        vec![AiContent::Image {
            source: ResourceRef::url("https://example.com/screenshot".into(), None),
        }],
    );
    let tool = AiMessage::new(
        AiRole::Tool,
        vec![AiContent::ToolResult {
            call_id: "read-1".into(),
            content: vec![AiToolResultContent::Image {
                source: ResourceRef::named_object(ndn_lib::ObjId::new_by_raw(
                    "cyfile".into(),
                    vec![1; 32],
                )),
            }],
            is_error: false,
        }],
    );
    for (messages, has_image) in [
        (vec![text.clone()], false),
        (vec![image.clone()], true),
        (vec![image, text.clone()], true),
        (vec![tool, text], true),
    ] {
        let mut request = LlmChatHelperRequest::new("llm.plan", messages);
        request.requirements.tool_call = true;
        for explicit in [false, true] {
            request.requirements.vision = explicit;
            let input = route_input_for_call(&AiccCall::HelperLlmChat(request.clone())).unwrap();
            assert_eq!(input.requirements.vision, explicit || has_image);
            assert!(input.requirements.tool_call);
        }
        let exact =
            AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new("m@p", request.messages));
        assert_eq!(
            route_input_for_call(&exact).unwrap().requirements.vision,
            has_image
        );
    }
}

#[test]
fn vision_is_checked_against_materialized_documents_including_tool_results() {
    for in_tool in [false, true] {
        let typed = llm_request(&[("image/webp", in_tool)]);
        assert!(route_input_for_call(&typed).unwrap().requirements.vision);
        let untyped = llm_request(&[(DEFAULT_RESOURCE_MIME, in_tool)]);
        assert!(has_untyped_documents(&untyped));
        assert!(!route_input_for_call(&untyped).unwrap().requirements.vision);
        assert_eq!(
            media_the_model_cannot_take(&untyped, &[], |_| Some("image/png".into())),
            Some(("image/png".into(), buckyos_api::features::VISION))
        );
    }
    for (hint, untyped) in [
        (None, true),
        (Some(DEFAULT_RESOURCE_MIME), true),
        (Some("image/png"), false),
    ] {
        let url = ResourceRef::url("https://example.com/doc".into(), hint.map(str::to_owned));
        let call = AiccCall::VisionOcr(VisionOcrRequest::new("m@p", url));
        assert_eq!(has_untyped_documents(&call), untyped);
    }
}

/// The capabilities a model claiming every input kind keeps behind one
/// protocol client's LLM binding (`retain_supported_features`).
fn route_capabilities(adapter_id: &str, operation_id: &str) -> Vec<String> {
    let codecs = crate::protocol::builtin_codecs_for_test();
    let declared = &codecs
        .operation_descriptor(adapter_id, operation_id, buckyos_api::ApiType::Llm)
        .unwrap()
        .binding(buckyos_api::ApiType::Llm)
        .unwrap()
        .supported_features;
    [
        buckyos_api::features::VISION,
        buckyos_api::features::DOCUMENT,
        buckyos_api::features::AUDIO_UNDERSTAND,
        buckyos_api::features::VIDEO_UNDERSTAND,
    ]
    .into_iter()
    .filter(|feature| declared.contains(*feature))
    .map(str::to_string)
    .collect()
}

#[test]
fn audio_and_video_documents_fail_locally_on_a_route_that_cannot_take_them() {
    for (adapter, operation) in [
        (
            crate::protocol::CLAUDE_MESSAGES_ADAPTER_ID,
            crate::protocol::CLAUDE_MESSAGES_OPERATION_ID,
        ),
        (
            crate::protocol::OPENAI_CHAT_COMPLETIONS_ADAPTER_ID,
            crate::protocol::OPENAI_CHAT_COMPLETIONS_OPERATION_ID,
        ),
    ] {
        let capabilities = route_capabilities(adapter, operation);
        assert_eq!(
            media_the_model_cannot_take(&llm_request(&[("audio/webm", false)]), &capabilities, mime_of),
            Some(("audio/webm".to_string(), buckyos_api::features::AUDIO_UNDERSTAND)),
            "{adapter}"
        );
        assert_eq!(
            media_the_model_cannot_take(&llm_request(&[("video/mp4", true)]), &capabilities, mime_of),
            Some(("video/mp4".to_string(), buckyos_api::features::VIDEO_UNDERSTAND)),
            "{adapter}: a tool result's document"
        );
        assert_eq!(
            media_the_model_cannot_take(&llm_request(&[("application/pdf", false)]), &capabilities, mime_of),
            None,
            "{adapter}"
        );
    }
    let gemini = route_capabilities(
        crate::protocol::GEMINI_GENERATE_CONTENT_ADAPTER_ID,
        crate::protocol::GEMINI_GENERATE_CONTENT_OPERATION_ID,
    );
    assert_eq!(
        media_the_model_cannot_take(
            &llm_request(&[("audio/ogg", false), ("video/webm", true)]),
            &gemini,
            mime_of
        ),
        None
    );
    // The model's own metadata decides too: a route without the
    // capability fails whatever its protocol client could encode.
    assert_eq!(
        media_the_model_cannot_take(
            &llm_request(&[("audio/ogg", false)]),
            &[buckyos_api::features::VIDEO_UNDERSTAND.to_string()],
            mime_of
        ),
        Some(("audio/ogg".to_string(), buckyos_api::features::AUDIO_UNDERSTAND))
    );
}

#[test]
fn resource_checks_follow_the_model_under_the_guard() {
    let limits = BTreeMap::from([
        ("request.max_input_bytes".to_string(), 70_000_000),
        ("audio.max_input_bytes".to_string(), 20_000_000),
        ("document.max_input_bytes".to_string(), 90_000_000),
        ("max_images".to_string(), 600),
    ]);
    let checked = call_resource_limits(&limits, 1 << 30);
    assert_eq!(checked.max_total_bytes, 70_000_000);
    assert_eq!(checked.max_single_bytes, 70_000_000);
    assert_eq!(checked.max_resources, 600);
    assert_eq!(
        checked.max_kind_bytes,
        BTreeMap::from([
            ("audio".to_string(), 20_000_000),
            ("document".to_string(), 70_000_000),
        ])
    );
    assert_eq!(checked.max_inline_bytes, ResourceLimits::default().max_inline_bytes);

    // AICC's own guard (settings `max_call_resource_bytes`) caps what the
    // model states, and alone bounds a model that states nothing.
    let guarded = call_resource_limits(&limits, 50_000_000);
    assert_eq!(guarded.max_total_bytes, 50_000_000);
    assert_eq!(guarded.max_kind_bytes["document"], 50_000_000);
    let unstated = call_resource_limits(&BTreeMap::new(), 800 << 20);
    assert_eq!(unstated.max_single_bytes, 800 << 20);
    assert_eq!(unstated.max_total_bytes, 800 << 20);
    assert!(unstated.max_kind_bytes.is_empty());
    assert_eq!(unstated.max_resources, ResourceLimits::default().max_resources);
}

#[test]
fn llm_inputs_are_clamped_to_what_the_protocol_client_sends() {
    let mut limits = BTreeMap::from([
        ("request.max_input_bytes".to_string(), 90_000_000),
        ("image.max_input_bytes".to_string(), 7_500_000),
        ("audio.max_input_bytes".to_string(), 80_000_000),
        ("max_images".to_string(), 600),
    ]);
    clamp_inputs_to_request(&mut limits, 100 * 1024 * 1024);
    assert_eq!(limits["request.max_input_bytes"], 70_778_880);
    assert_eq!(limits["audio.max_input_bytes"], 70_778_880);
    assert_eq!(limits["image.max_input_bytes"], 7_500_000);
    assert_eq!(limits["max_images"], 600);
    let mut unstated = BTreeMap::new();
    clamp_inputs_to_request(&mut unstated, 32 * 1024 * 1024);
    assert_eq!(
        unstated,
        BTreeMap::from([("request.max_input_bytes".to_string(), 22_649_241)])
    );
}

#[test]
fn route_resolve_reports_the_request_under_the_guard() {
    // gemma: no image limit; the request is what AICC lets through.
    let mut limits = BTreeMap::from([("max_context_tokens".to_string(), 131_072)]);
    llm_route_input_limits(&mut limits, Some(100 * 1024 * 1024), 1 << 30);
    assert_eq!(limits["request.max_input_bytes"], 70_778_880);
    assert!(!limits.contains_key("image.max_input_bytes"));
    // A guard set below the protocol's request size bounds it, and every kind.
    let mut guarded = BTreeMap::from([("image.max_input_bytes".to_string(), 90_000_000)]);
    llm_route_input_limits(&mut guarded, Some(200 * 1024 * 1024), 50_000_000);
    assert_eq!(guarded["request.max_input_bytes"], 50_000_000);
    assert_eq!(guarded["image.max_input_bytes"], 50_000_000);
    // No protocol size: the guard alone.
    let mut alone = BTreeMap::new();
    llm_route_input_limits(&mut alone, None, 800 << 20);
    assert_eq!(alone["request.max_input_bytes"], 800 << 20);
}

#[test]
fn the_settings_guard_defaults_to_ten_times_the_largest_stated_input() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let sendable = llm_inputs_sendable(&crate::protocol::builtin_codecs_for_test());
    assert!(sendable >= 67_500_000, "the Gemini client carries what Gemini takes");
    let largest = catalog
        .model_drivers()
        .flat_map(|driver| driver.models.iter())
        .filter_map(|model| model.capabilities.as_ref())
        .flat_map(|capabilities| {
            capabilities
                .iter()
                .filter(|(key, _)| key.ends_with(".max_input_bytes"))
                .filter_map(|(_, value)| value.as_u64())
        })
        .map(|limit| limit.min(sendable))
        .max()
        .unwrap();
    assert_eq!(
        catalog.default_resource_guard_bytes(sendable),
        (largest * 10).max(640 << 20)
    );
    assert!(catalog.default_resource_guard_bytes(sendable) >= 10 * 67_500_000);
    assert!(catalog.default_resource_guard_bytes(sendable) <= 10 * sendable.max(64 << 20));
    assert_eq!(catalog.default_resource_guard_bytes(1), 640 << 20);
    let settings: AiccSettings =
        serde_json::from_value(json!({"max_call_resource_bytes": 123_456_789})).unwrap();
    assert_eq!(settings.max_call_resource_bytes, Some(123_456_789));
    assert!(serde_json::from_value::<AiccSettings>(json!({"max_call_resource_bytes": 0}))
        .unwrap()
        .validate()
        .is_err());
}

#[test]
fn a_recording_in_a_video_container_is_handed_over_as_audio() {
    for (stored, sent) in [
        ("video/webm", "audio/webm"),
        ("video/mp4", "audio/mp4"),
        ("audio/ogg", "audio/ogg"),
        ("video/quicktime", "video/quicktime"),
    ] {
        assert_eq!(recording_mime(stored.to_string()), sent);
    }
}

/// A ratio price in CNY gives a CNY estimate: no currency is converted
/// (a USD cost ceiling then rejects it, `routing::policy` tests).
#[test]
fn cost_estimates_stay_in_the_provider_currency() {
    let pricing: crate::catalog::Pricing = serde_json::from_value(
        json!({"currency": "cny", "input_token": 1e-6, "output_token": 4e-6}),
    )
    .unwrap();
    let estimate = estimate_model_cost(&pricing, Some(1000), Some(1000), None).unwrap();
    assert_eq!(estimate.currency, "CNY");
    assert!((estimate.amount - 0.005).abs() < 1e-12);
}

#[test]
fn provider_url_input_policy_uses_instance_and_protocol_form() {
    let base = Some("https://provider.example/v1");
    for (url, source_base) in [
        ("https://provider.example/result.png", base),
        ("https://cdn.example/result.png?signature=x", base),
        ("https://provider.example/result.png", None),
    ] {
        for target in ["source", "other"] {
            assert!(provider_url_requires_bytes(
                ResourceInputForm::BytesOnly, url, "source", target, source_base
            ));
            assert!(!provider_url_requires_bytes(
                ResourceInputForm::UrlOnly, url, "source", target, source_base
            ));
        }
        assert!(!provider_url_requires_bytes(
            ResourceInputForm::UrlOrBytes, url, "source", "source", source_base
        ));
    }
    assert!(provider_url_requires_bytes(
        ResourceInputForm::UrlOrBytes,
        "https://provider.example/result.png", "source", "other", base
    ));
    assert!(!provider_url_requires_bytes(
        ResourceInputForm::UrlOrBytes,
        "https://cdn.example/result.png?signature=x", "source", "other", base
    ));
    for missing_base in [None, Some("")] {
        assert!(provider_url_requires_bytes(
            ResourceInputForm::UrlOrBytes,
            "https://provider.example/result.png", "source", "other", missing_base
        ));
    }
}

#[test]
fn resource_materialization_cache_is_scoped_by_codec_input_form() {
    let resources = vec![ResourceRef::url(
        "https://cdn.example.com/audio.mp3".to_owned(),
        None,
    )];
    let cache: Vec<(
        ResourceInputForm,
        Vec<ResourceRef>,
        Vec<RawMaterializedResource>,
    )> = vec![(ResourceInputForm::UrlOrBytes, resources.clone(), Vec::new())];

    assert!(
        cached_materialization(&cache, ResourceInputForm::UrlOrBytes, &resources).is_some()
    );
    assert!(cached_materialization(&cache, ResourceInputForm::BytesOnly, &resources).is_none());
}
