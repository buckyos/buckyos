fn openai_clients() -> crate::protocol::ProtocolClientSet {
    crate::protocol::ProtocolClientSet {
        default: "openai-responses".into(),
        extras: vec![
            "openai-embeddings".into(),
            "openai-images".into(),
            "openai-audio".into(),
            "openai-videos".into(),
        ],
    }
}

fn select_in(
    codecs: &CodecRegistry,
    clients: &crate::protocol::ProtocolClientSet,
    mappings: &BTreeMap<String, String>,
    api_type: ApiType,
) -> String {
    select_operation(codecs, clients, None, mappings, api_type, None)
        .unwrap()
        .qualified()
}

fn select_operation_in(
    codecs: &CodecRegistry,
    adapter_id: &str,
    mappings: &BTreeMap<String, String>,
    api_type: ApiType,
    _method: &str,
) -> Result<String, CallLoweringError> {
    let clients = if adapter_id == "openai-responses" {
        openai_clients()
    } else {
        crate::protocol::ProtocolClientSet::single(adapter_id)
    };
    select_operation(codecs, &clients, None, mappings, api_type, None).map(|binding| {
        if binding.protocol_adapter_id == adapter_id {
            binding.operation_id
        } else {
            binding.qualified()
        }
    })
}

use super::*;
use crate::canonical::{CanonicalFallback, CanonicalFieldConverter};
use crate::catalog::{
    CatalogBuildOptions, CatalogDocuments, CatalogKind, CurrentCatalogFile, ModelDriverCatalog,
    ProviderRulesCatalog, ResolvedProviderConfiguration,
};
use crate::protocol::CodecRegistry;
use crate::routing::{RouteModelKind, RoutingTrace, ScoreBreakdown, UserFacingRouteSummary};
use buckyos_api::{
    AiMessage, AiRole, EmbeddingTextRequest, LlmChatInvokeRequest, VideoGenerateRequest,
    VideoOutputSpec,
};
use serde_json::json;
use std::time::Duration;

fn catalog() -> CatalogSnapshot {
    catalog_with_provider_variant(true)
}

fn catalog_with_provider_variant(include_provider_variant: bool) -> CatalogSnapshot {
    let model: ModelDriverCatalog = serde_json::from_value(json!({
        "format": "buckyos.aicc.model-driver-catalog",
        "schema_version": 2,
        "schema_revision": 0,
        "model_driver_id": "openai",
        "specs": [{"id":"gpt-test","direct_only":true}],
        "models": [{
            "id": "gpt-5.2", "api_types": ["llm", "embedding.text"],
            "llm": {"spec":"gpt-test","effort":"high","default_effort":"high","supported_efforts":["high"],"stability":"stable","weight":1.0},
            "canonical_fields": {"/temperature": {"converter": "openai_tts_voice_v1", "fallback": {"action": "reject"}}}
        }]
    })).unwrap();
    let mut rules_json = json!({
        "format": "buckyos.aicc.provider-rules-catalog",
        "schema_version": 1,
        "schema_revision": 2,
        "provider_profile_id": "openai",
        "models": [{
            "id": "gpt-5.2",
            "operations": {
                "llm": "responses.create",
                "chat.completions.create": "responses.create",
                "embedding.text": "openai-embeddings/embeddings.create"
            },
            "provider_options": {
                "reasoning": {"effort": "minimal"},
                "service_tier": "auto",
                "stream": false
            },
            "canonical_fields": {
                "/temperature": {
                    "converter": "passthrough",
                    "fallback": {"action": "omit"}
                }
            },
            "request_rules": [
                {"defaults": {"temperature": 0.2, "top_p": 0.8, "max_output_tokens": 100}},
                {
                    "when": {"/reasoning/effort": {"not": "none"}},
                    "set": {"service_tier": "priority"},
                    "remove": ["/temperature", "/top_p"]
                }
            ]
        }],
        "patterns": [],
        "variants": [{
            "model_driver": "openai",
            "variant": "reasoning-high",
            "match": {"provider_model_id": "gpt-*", "variant": "reasoning-high"},
            "provider_options": {"reasoning": {"effort": "high"}}
        }]
    });
    if !include_provider_variant {
        rules_json["variants"] = json!([]);
    }
    let rules: ProviderRulesCatalog = serde_json::from_value(rules_json).unwrap();
    CatalogSnapshot::build(
        11,
        CatalogDocuments {
            model_drivers: vec![model],
            provider_rules: vec![rules],
            known_providers: Vec::new(),
            ..Default::default()
        },
        &CatalogBuildOptions::default(),
    )
    .unwrap()
}

fn codecs() -> CodecRegistry {
    crate::protocol::builtin_codecs_for_test()
}

fn all_codecs() -> CodecRegistry {
    crate::protocol::builtin_codecs_for_test()
}

fn metadata_snapshot() -> CatalogSnapshot {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("driver_metadata");
    let mut files = Vec::new();
    for (directory, kind) in [
        ("models", CatalogKind::ModelDriver),
        ("providers", CatalogKind::ProviderRules),
        ("known-providers", CatalogKind::KnownProvider),
        ("logical-tree", CatalogKind::LogicalTree),
    ] {
        let mut paths = std::fs::read_dir(root.join(directory))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect::<Vec<_>>();
        paths.sort();
        files.extend(paths.into_iter().map(|path| CurrentCatalogFile {
            kind,
            contents: std::fs::read(path).unwrap(),
        }));
    }
    CatalogSnapshot::from_current_files(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        files,
        &CatalogBuildOptions::default(),
    )
    .unwrap()
}

fn built_in_rules() -> Vec<(ResolvedProviderConfiguration, ProviderRulesCatalog)> {
    let catalog = metadata_snapshot();
    catalog
        .known_providers()
        .map(|known_provider| {
            let configuration = catalog
                .resolve_provider_configuration(&known_provider.provider_profile_id)
                .unwrap();
            let rules = catalog
                .provider_rules(&configuration.provider_rules_id)
                .unwrap()
                .clone();
            (configuration, rules)
        })
        .collect()
}

#[test]
fn vendor_models_that_reject_sampling_parameters_declare_remove_rules() {
    // Claude 5.5 rejects `temperature`, `top_p` and `top_k` with a 400
    // ("`temperature` is deprecated for this model"). Only the provider rules can express
    // that: the values have to be removed from the normalized options so the lowering step
    // drops them from the canonical request. Every channel that exposes the model has to
    // declare it, so both the direct and the aggregate profile are asserted here.
    let catalog = metadata_snapshot();
    let context = MatchContext::from([
        ("api_type".into(), Value::String("llm".into())),
        ("operation".into(), Value::String("messages.create".into())),
    ]);
    for (profile, model) in [
        ("claude", "claude-sonnet-5-5"),
        ("claude", "claude-haiku-5-5"),
        ("claude", "claude-opus-5-5"),
        ("openrouter", "anthropic/claude-sonnet-5.5"),
        ("openrouter", "anthropic/claude-haiku-5.5"),
        ("openrouter", "anthropic/claude-opus-5.5"),
    ] {
        let rule = catalog
            .resolve_provider_rule(profile, model, &context)
            .unwrap()
            .unwrap_or_else(|| panic!("{profile}/{model} must resolve a provider rule"));
        let removed = rule
            .matching_request_rules(&context)
            .iter()
            .flat_map(|rule| rule.remove.iter().map(String::as_str))
            .collect::<Vec<_>>();
        for pointer in ["/temperature", "/top_p", "/top_k"] {
            assert!(
                removed.contains(&pointer),
                "{profile}/{model} must remove {pointer}, got {removed:?}"
            );
        }
    }
}

#[test]
fn models_without_the_constraint_keep_their_sampling_parameters() {
    let catalog = metadata_snapshot();
    let context = MatchContext::from([
        ("api_type".into(), Value::String("llm".into())),
        ("operation".into(), Value::String("messages.create".into())),
    ]);
    for (profile, model) in [
        ("claude", "claude-opus-4-6"),
        ("openrouter", "anthropic/claude-opus-4.6"),
    ] {
        let rule = catalog
            .resolve_provider_rule(profile, model, &context)
            .unwrap()
            .unwrap_or_else(|| panic!("{profile}/{model} must resolve a provider rule"));
        let removed = rule
            .matching_request_rules(&context)
            .iter()
            .flat_map(|rule| rule.remove.iter())
            .collect::<Vec<_>>();
        assert!(
            !removed
                .iter()
                .any(|pointer| pointer.starts_with("/temperature")
                    || pointer.starts_with("/top_p")
                    || pointer.starts_with("/top_k")),
            "{profile}/{model} must keep sampling parameters, got {removed:?}"
        );
    }
}

#[test]
fn removed_normalized_keys_are_dropped_from_the_canonical_request() {
    // A remove rule edits the normalized options only. The lowering step has to carry that
    // deletion over to the canonical request, otherwise the typed request keeps the value
    // and the codec sends a parameter the provider refuses.
    let canonical = json!({"temperature": 0.4, "top_p": 0.9, "max_output_tokens": 64});
    let normalized = json!({"max_output_tokens": 64});
    let rewritten =
        rewrite_canonical_options(&canonical, &normalized, &["temperature", "top_p"]).unwrap();
    assert!(rewritten.get("temperature").is_none());
    assert!(rewritten.get("top_p").is_none());
    assert_eq!(rewritten["max_output_tokens"], json!(64));
}

fn api_type_from_mapping_key(key: &str) -> ApiType {
    match key {
        "chat.completions.create" => ApiType::Llm,
        "images.generate" => ApiType::ImageTextToImage,
        key => serde_json::from_value(Value::String(key.into())).unwrap(),
    }
}

fn decision(exact_model: &str) -> RouteDecision {
    let selected = SelectedRoute {
        exact_model: exact_model.into(),
        model_uid: "openai:gpt-5.2:openai-responses:reasoning-high".into(),
        provider_instance_name: "openai-primary".into(),
        provider_profile_id: "openai".into(),
        protocol_adapter_id: "openai-responses".into(),
        model_driver_id: "openai".into(),
        origin_model_id: "gpt-5.2".into(),
        provider_model_id: "gpt-5.2".into(),
        operation: "responses.create".into(),
        inventory_revision: "inventory-3".into(),
        enabled_capabilities: vec!["reasoning".into()],
        disabled_capabilities: Vec::new(),
        input_limits: BTreeMap::new(),
        input_mime_types: BTreeMap::new(),
        estimated_cost: Some(Money::new(0.01, "USD")),
        final_score: 1.0,
    };
    RouteDecision {
        selected,
        trace: RoutingTrace {
            trace_id: "trace-1".into(),
            request_id: "request-1".into(),
            api_type: "llm".into(),
            requested_model: exact_model.into(),
            requested_model_type: RouteModelKind::Exact,
            resolved_logical_path: None,
            selected_exact_model: exact_model.into(),
            selected_provider_instance_name: "openai-primary".into(),
            candidate_count_before_filter: 1,
            candidate_count_after_filter: 1,
            filtered_candidates: Vec::new(),
            ranked_candidates: Vec::new(),
            usecase: None,
            fallback: None,
            scheduler_profile: "balanced".into(),
            score_breakdown: ScoreBreakdown {
                quality: 0.0,
                preference: 0.0,
                cache: 0.0,
                local: 0.0,
                final_score: 1.0,
            },
            estimated_cost: Some(Money::new(0.01, "USD")),
            warnings: Vec::new(),
            logical_item_sources: Vec::new(),
            logical_admission: Vec::new(),
            logical_expansion: Vec::new(),
            disabled_capabilities: Vec::new(),
            user_summary: UserFacingRouteSummary {
                display_name: "gpt-5.2".into(),
                model_family: "openai".into(),
                provider_origin: "openai".into(),
                reason_short: "selected".into(),
                was_fallback: false,
                was_failover: false,
            },
        },
    }
}

fn video_decision() -> RouteDecision {
    let mut route = decision("sora-2-pro@openai-main");
    route.selected.exact_model = "sora-2-pro@openai-main".into();
    route.selected.model_uid = "openai:sora-2-pro:openai-responses".into();
    route.selected.provider_instance_name = "openai-main".into();
    route.selected.provider_model_id = "sora-2-pro".into();
    route.selected.origin_model_id = "sora-2-pro".into();
    route.selected.protocol_adapter_id = "openai-videos".into();
    route.selected.operation = "videos.create".into();
    route.selected.enabled_capabilities = Vec::new();
    route.trace.api_type = "video.generate".into();
    route.trace.requested_model = "sora-2-pro@openai-main".into();
    route.trace.selected_exact_model = "sora-2-pro@openai-main".into();
    route.trace.selected_provider_instance_name = "openai-main".into();
    route.trace.user_summary.display_name = "sora-2-pro@openai-main".into();
    route
}

fn target(secret: &str) -> ProviderCallTarget {
    ProviderCallTarget {
        provider_rules_id: Some("openai".into()),
        protocol_clients: openai_clients(),
        state_namespace: None,
        use_server_defaults: false,
        base_url: "https://api.openai.test/v1".into(),
        cost_base_url: None,
        client_base_urls: BTreeMap::new(),
        operation_base_urls: BTreeMap::new(),
        credential: ResolvedCredential::bearer("secret://openai/main", secret).unwrap(),
        credential_reference: "secret://openai/main".into(),
        credential_header_name: None,
        limits: CodecLimits {
            request_timeout: Duration::from_secs(30),
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 1024 * 1024,
        },
        pricing: None,
        match_dimensions: MatchContext::new(),
        upstream_model_id: None,
        video_contract: None,
        video_facts: VideoMaterialFacts::new(),
    }
}

fn call() -> AiccCall {
    let mut request = LlmChatInvokeRequest::new(
        "gpt-5.2:reasoning-high@openai-primary",
        vec![AiMessage::text(AiRole::User, "hello")],
    );
    request.temperature = Some(0.7);
    request.top_p = Some(0.9);
    request.max_output_tokens = Some(200);
    AiccCall::ChatCompletionsCreate(request)
}

#[test]
fn issue666_server_default_base_call_does_not_inject_reasoning() {
    let catalog = catalog();
    let codecs = codecs();
    let mut call = call();
    let AiccCall::ChatCompletionsCreate(request) = &mut call else {
        unreachable!()
    };
    request.exact_model = "gpt-5.2@openai-primary".into();
    let mut route = decision("gpt-5.2@openai-primary");
    route.selected.model_uid = "openai:gpt-5.2:openai-responses".into();
    let mut destination = target("test-secret");
    destination.use_server_defaults = true;
    let lowered = CallResolver::new(&catalog, &codecs)
        .lower(&route, &call, destination)
        .unwrap();
    assert!(lowered.variant.is_none());
    assert!(!lowered.input.resolved_parameters.contains_key("reasoning"));
    assert!(!lowered.input.resolved_parameters.contains_key("thinking"));
    assert!(!lowered
        .input
        .resolved_parameters
        .contains_key("reasoning_effort"));
    let wire = codecs
        .encode(
            "openai-responses",
            &lowered.operation,
            lowered.api_type,
            &lowered.input,
            &lowered.context,
        )
        .unwrap();
    let crate::protocol::HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    for key in ["reasoning", "thinking", "reasoning_effort"] {
        assert!(body.get(key).is_none(), "{body}");
    }
}

#[test]
fn a_call_sends_the_endpoint_its_own_model_id() {
    let catalog = catalog();
    let codecs = codecs();
    let call = call();
    let route = decision(call_exact_model(&call).unwrap());
    let mut destination = target("test-secret");
    destination.upstream_model_id = Some("gpt-5.2:latest".into());
    let lowered = CallResolver::new(&catalog, &codecs)
        .lower(&route, &call, destination)
        .unwrap();
    assert_eq!(lowered.provider_model_id, route.selected.provider_model_id);
    let wire = codecs
        .encode(
            "openai-responses",
            &lowered.operation,
            lowered.api_type,
            &lowered.input,
            &lowered.context,
        )
        .unwrap();
    let crate::protocol::HttpBody::Json(body) = wire.body else {
        panic!("expected JSON")
    };
    assert_eq!(body["model"], "gpt-5.2:latest");
}

#[test]
fn channel_output_limit_rejects_oversized_calls_without_vendor_limit() {
    let base = catalog();
    let mut rules = base.provider_rules("openai").unwrap().clone();
    rules.models[0]
        .capability_limits
        .insert("max_output_tokens".into(), 150);
    let catalog = CatalogSnapshot::build(
        11,
        CatalogDocuments {
            model_drivers: vec![base.model_driver("openai").unwrap().clone()],
            provider_rules: vec![rules],
            ..Default::default()
        },
        &Default::default(),
    )
    .unwrap();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let mut call = call();
    let route = decision(call_exact_model(&call).unwrap());
    assert!(matches!(
        resolver.lower(&route, &call, target("secret")),
        Err(CallLoweringError::InvalidCanonicalRequest(_))
    ));
    let AiccCall::ChatCompletionsCreate(request) = &mut call else {
        unreachable!()
    };
    request.max_output_tokens = Some(150);
    resolver.lower(&route, &call, target("secret")).unwrap();
    let AiccCall::ChatCompletionsCreate(request) = &mut call else {
        unreachable!()
    };
    request.max_output_tokens = None;
    let lowered = resolver.lower(&route, &call, target("secret")).unwrap();
    let AiccCall::ChatCompletionsCreate(request) = lowered.input.canonical_request else {
        unreachable!()
    };
    assert_eq!(request.max_output_tokens, Some(100));
}

#[test]
fn golden_variant_lowering_obeys_operation_and_parameter_precedence() {
    let catalog = catalog();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let call = call();
    let lowered = resolver
        .lower(
            &decision(call_exact_model(&call).unwrap()),
            &call,
            target("credential-secret"),
        )
        .unwrap();

    assert_eq!(lowered.operation, "responses.create");
    assert_eq!(lowered.execution_mode, ExecutionMode::Immediate);
    assert_eq!(lowered.variant.as_deref(), Some("reasoning-high"));
    assert_eq!(lowered.credential_reference, "secret://openai/main");
    assert_eq!(lowered.credential_header_name, None);
    assert_eq!(
        lowered.input.resolved_parameters,
        BTreeMap::from([
            ("provider_model_id".into(), json!("gpt-5.2")),
            ("reasoning".into(), json!({"effort": "high"})),
            ("service_tier".into(), json!("priority")),
            ("web_search".into(), json!(false)),
        ])
    );
    let AiccCall::ChatCompletionsCreate(rewritten) = &lowered.input.canonical_request else {
        panic!("expected chat request")
    };
    assert_eq!(rewritten.temperature, None);
    assert_eq!(rewritten.top_p, None);
    assert_eq!(rewritten.max_output_tokens, Some(200));
    // Provider Rules carry no price: without an inventory price only the
    // route's estimate is left.
    assert_eq!(lowered.pricing.source, PricingSource::RouteEstimate);
    assert_eq!(lowered.pricing.pricing, None);
    assert_eq!(lowered.revisions.catalog_target_seq, 11);
    assert_eq!(
        lowered.context.limits.request_timeout,
        Duration::from_secs(30)
    );
    assert_eq!(
        lowered.context.state_coordinate,
        buckyos_api::ProviderStateCoordinate {
            provider_profile_id: "openai".to_string(),
            adapter_type: "openai-responses".to_string(),
            origin_provider: "openai".to_string(),
            origin_model: "gpt-5.2".to_string(),
        }
    );
    let golden = serde_json::to_value(lowered.deterministic_view()).unwrap();
    assert_eq!(golden["operation"], "responses.create");
    assert_eq!(golden["execution_mode"], "immediate");
    assert_eq!(golden["credential_kind"], "bearer");
    assert!(!golden.to_string().contains("credential-secret"));
}

#[test]
fn custom_provider_reasoning_variants_lower_to_protocol_options() {
    let catalog = metadata_snapshot();
    let codecs = all_codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    for (model_id, origin, effort) in [
        ("gpt-6.1-sol", "gpt-6.1-sol", "medium"),
        ("ep-custom", "gpt-6-sol", "medium"),
        ("gpt-6-luna", "gpt-6-luna", "none"),
    ] {
        let exact = format!("{model_id}:reasoning-{effort}@custom-provider");
        let mut route = decision(&exact);
        route.selected.provider_instance_name = "custom-provider".into();
        route.selected.provider_profile_id = "custom".into();
        route.selected.provider_model_id = model_id.into();
        route.selected.origin_model_id = origin.into();
        let mut target = target("test-secret");
        target.protocol_clients =
            crate::protocol::ProtocolClientSet::single(route.selected.protocol_adapter_id.clone());
        assert!(matches!(
            resolver.resolve_variant(None, &route.selected.protocol_adapter_id, &route.selected, Some(&format!("reasoning-{effort}")), &MatchContext::new()),
            Err(CallLoweringError::MissingProviderVariant { .. })
        ));
        target.provider_rules_id = Some("openai".into());
        let mut request =
            LlmChatInvokeRequest::new(exact, vec![AiMessage::text(AiRole::User, "hello")]);
        request.temperature = Some(0.7);
        let lowered = resolver
            .lower(&route, &AiccCall::ChatCompletionsCreate(request), target)
            .unwrap();
        assert_eq!(lowered.provider_model_id, model_id);
        assert_eq!(
            lowered.input.resolved_parameters["reasoning"],
            json!({"effort": effort})
        );
        let AiccCall::ChatCompletionsCreate(request) = &lowered.input.canonical_request else {
            panic!("expected chat request");
        };
        assert_eq!(request.temperature, if effort == "none" { Some(0.7) } else { None });
        let encoded = codecs
            .encode(
                "openai-responses",
                "responses.create",
                ApiType::Llm,
                &lowered.input,
                &lowered.context,
            )
            .unwrap();
        let crate::protocol::HttpBody::Json(body) = encoded.body else {
            panic!("expected JSON body");
        };
        assert_eq!(body["model"], model_id);
        assert_eq!(body["reasoning"]["effort"], effort);
    }
}

#[test]
fn provider_canonical_mapping_overrides_model_default_during_lowering() {
    let catalog = catalog();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let mut call = call();
    let AiccCall::ChatCompletionsCreate(request) = &mut call else {
        unreachable!()
    };
    request.temperature = Some(0.5);
    let lowered = resolver
        .lower(
            &decision(call_exact_model(&call).unwrap()),
            &call,
            target("credential-secret"),
        )
        .unwrap();
    assert_eq!(
        lowered.input.resolved_parameters.get("provider_model_id"),
        Some(&json!("gpt-5.2"))
    );
}

#[test]
fn default_output_cap_is_clamped_to_model_and_never_overrides() {
    let keys = &["max_output_tokens"];
    let mut normalized = json!({});
    fill_default_max_output_tokens(&mut normalized, keys, 32_000, Some(8_192));
    assert_eq!(normalized["max_output_tokens"], 8_192);

    let mut normalized = json!({});
    fill_default_max_output_tokens(&mut normalized, keys, 32_000, None);
    assert_eq!(normalized["max_output_tokens"], 32_000);

    let mut normalized = json!({"max_output_tokens": 100});
    fill_default_max_output_tokens(&mut normalized, keys, 32_000, Some(8_192));
    assert_eq!(normalized["max_output_tokens"], 100);

    let mut normalized = json!({});
    fill_default_max_output_tokens(&mut normalized, &["temperature"], 32_000, None);
    assert_eq!(normalized, json!({}));
}

#[test]
fn video_lowering_plans_exact_sora_size_and_rejects_unsupported_fps() {
    let catalog = metadata_snapshot();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let mut request = VideoGenerateRequest::new(
        "sora-2-pro@openai-main",
        Some("stick figure exercise".to_string()),
    );
    request.output = Some(VideoOutputSpec {
        duration_seconds: Some(8.0),
        aspect_ratio: Some("16:9".to_string()),
        ..Default::default()
    });
    let mut video_target = target("credential-secret");
    video_target.video_contract = Some(crate::video::test_support::model_contract(
        "openai",
        "sora-2-pro",
    ));
    let lowered = resolver
        .lower(
            &video_decision(),
            &AiccCall::VideoGenerate(request.clone()),
            video_target.clone(),
        )
        .unwrap();
    assert_eq!(lowered.operation, "videos.create");
    assert_eq!(lowered.execution_mode, ExecutionMode::NativeTask);
    let plan =
        crate::video::VideoPlan::from_parameters(&lowered.input.resolved_parameters).unwrap();
    assert_eq!(plan.duration_seconds, Some(8.0));
    assert_eq!(
        plan.size,
        Some(buckyos_api::VideoExactSize {
            width: 1280,
            height: 720
        })
    );
    assert!(lowered.input.resolved_parameters.get("seconds").is_none());

    // The old converter rounded 1s up to 4s and dropped fps; both are now refused.
    request.output = Some(VideoOutputSpec {
        duration_seconds: Some(1.0),
        ..Default::default()
    });
    let error = resolver
        .lower(
            &video_decision(),
            &AiccCall::VideoGenerate(request.clone()),
            video_target.clone(),
        )
        .unwrap_err();
    assert!(
        matches!(&error, CallLoweringError::Video(error) if error.code == AiccErrorCode::UnsupportedOperation)
    );
    request.output = Some(VideoOutputSpec {
        fps: Some(24.0),
        ..Default::default()
    });
    assert!(resolver
        .lower(
            &video_decision(),
            &AiccCall::VideoGenerate(request.clone()),
            video_target,
        )
        .is_err());
    assert!(resolver
        .lower(
            &video_decision(),
            &AiccCall::VideoGenerate(request),
            target("credential-secret"),
        )
        .is_err());
}

fn openrouter_video_call(model: &str, origin: &str) -> (RouteDecision, ProviderCallTarget) {
    let exact = format!("{model}@openrouter-main");
    let mut route = decision(&exact);
    route.selected.model_uid = format!("minimax:{origin}:openrouter-responses");
    route.selected.provider_instance_name = "openrouter-main".into();
    route.selected.provider_profile_id = "openrouter".into();
    route.selected.protocol_adapter_id = "openrouter-native".into();
    route.selected.model_driver_id = "minimax".into();
    route.selected.origin_model_id = origin.into();
    route.selected.provider_model_id = model.into();
    route.selected.operation = "videos.create".into();
    route.selected.enabled_capabilities = Vec::new();
    route.trace.api_type = "video.generate".into();
    route.trace.selected_provider_instance_name = "openrouter-main".into();
    let mut target = target("sk-or");
    target.protocol_clients =
        crate::protocol::ProtocolClientSet::single(route.selected.protocol_adapter_id.clone());
    target.provider_rules_id = Some("openrouter".into());
    target.base_url = "https://openrouter.ai/api/v1".into();
    target.video_contract = Some(crate::video::test_support::openrouter_contract(model));
    (route, target)
}

/// OpenRouter's `pricing_skus` as discovery turns them into a price.
fn openrouter_video_pricing(
    base: f64,
    resolutions: &[(&str, f64)],
    reference_image: Option<f64>,
) -> ResolvedPricing {
    let rule = |resolution: &str, amount: f64| {
        serde_json::from_value::<crate::catalog::PricingRule>(json!({
            "when": {"/video/resolution": resolution},
            "amount": amount,
            "unit": "video_second"
        }))
        .unwrap()
    };
    let mut pricing = serde_json::from_value::<Pricing>(json!({
        "currency": "USD",
        "unit": "video_second",
        "amount": base
    }))
    .unwrap();
    pricing.rules = resolutions
        .iter()
        .map(|(resolution, amount)| rule(resolution, *amount))
        .collect();
    pricing.addons = reference_image
        .map(|amount| crate::catalog::PricingAddon {
            unit: crate::catalog::PricingUnit::ReferenceImage,
            amount,
        })
        .into_iter()
        .collect();
    ResolvedPricing {
        source: PricingSource::Discovery,
        pricing: Some(pricing),
        matched_amount: None,
        estimated_cost: None,
        basis: None,
    }
}

#[test]
fn openrouter_h3_lowering_plans_the_channel_contract_and_prices_by_resolution() {
    let catalog = metadata_snapshot();
    let codecs = all_codecs();
    let resolver = CallResolver::new(&catalog, &codecs);

    // H3-Max at 480p: the per-resolution SKU wins over the base price.
    let (route, mut target) = openrouter_video_call("minimax/hailuo-3-max", "MiniMax-H3-Max");
    target.pricing = Some(openrouter_video_pricing(
        0.08,
        &[("480p", 0.05), ("768p", 0.08)],
        None,
    ));
    let mut request = VideoGenerateRequest::new(
        "minimax/hailuo-3-max@openrouter-main",
        Some("a paper boat drifting down a gutter".to_string()),
    );
    request.output = Some(VideoOutputSpec {
        duration_seconds: Some(5.0),
        size: Some(buckyos_api::VideoSize::short_edge(480)),
        ..Default::default()
    });
    let lowered = resolver
        .lower(
            &route,
            &AiccCall::VideoGenerate(request.clone()),
            target.clone(),
        )
        .unwrap();
    assert_eq!(lowered.operation, "videos.create");
    assert_eq!(lowered.execution_mode, ExecutionMode::NativeTask);
    let plan =
        crate::video::VideoPlan::from_parameters(&lowered.input.resolved_parameters).unwrap();
    assert_eq!(plan.resolution.as_deref(), Some("480p"));
    assert_eq!(plan.duration_seconds, Some(5.0));
    assert_eq!(lowered.pricing.matched_amount, Some(0.05));
    let pinned = crate::execution::PinnedPricingSnapshot::from_pricing(
        lowered.pricing.pricing.as_ref().unwrap(),
        lowered.pricing.matched_amount,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap();
    let usage = buckyos_api::AiUsage {
        video_seconds: Some(5.0),
        reference_images: Some(0),
        ..Default::default()
    };
    assert!((pinned.completion_cost(&usage).unwrap().amount - 0.25).abs() < 1e-9);

    // H3-Max cannot generate sound; it has no 1080p tier, so 1080 lands on 768p.
    request.output = Some(VideoOutputSpec {
        audio: Some(buckyos_api::VideoAudioMode::Generate),
        ..Default::default()
    });
    assert!(resolver
        .lower(
            &route,
            &AiccCall::VideoGenerate(request.clone()),
            target.clone()
        )
        .is_err());
    request.output = Some(VideoOutputSpec {
        size: Some(buckyos_api::VideoSize::short_edge(1080)),
        ..Default::default()
    });
    let lowered = resolver
        .lower(&route, &AiccCall::VideoGenerate(request), target)
        .unwrap();
    let plan =
        crate::video::VideoPlan::from_parameters(&lowered.input.resolved_parameters).unwrap();
    assert_eq!(plan.resolution.as_deref(), Some("768p"));

    // H3 at 2K with one reference image: 0.13/s for 6s plus 0.04 per image.
    let (route, mut target) = openrouter_video_call("minimax/hailuo-3", "MiniMax-H3");
    target.pricing = Some(openrouter_video_pricing(0.13, &[], Some(0.04)));
    let mut request = VideoGenerateRequest::new(
        "minimax/hailuo-3@openrouter-main",
        Some("the cat from @{cat} jumps onto the sofa".to_string()),
    );
    request.conditions = vec![buckyos_api::VideoCondition::ReferenceImage {
        id: "cat".into(),
        resource: ResourceRef::url("https://example.test/cat.png".to_string(), None),
    }];
    request.output = Some(VideoOutputSpec {
        duration_seconds: Some(6.0),
        ..Default::default()
    });
    let mut target_with_facts = target.clone();
    target_with_facts.video_facts = VideoMaterialFacts::from([(
        "cat".to_string(),
        crate::video::test_support::image_facts(1024, 1024),
    )]);
    let lowered = resolver
        .lower(&route, &AiccCall::VideoGenerate(request), target_with_facts)
        .unwrap();
    let plan =
        crate::video::VideoPlan::from_parameters(&lowered.input.resolved_parameters).unwrap();
    assert_eq!(plan.resolution.as_deref(), Some("2K"));
    assert_eq!(
        plan.submitted_prompt.as_deref(),
        Some("the cat from reference image 1 jumps onto the sofa")
    );
    assert_eq!(lowered.pricing.matched_amount, None);
    let pinned = crate::execution::PinnedPricingSnapshot::from_pricing(
        lowered.pricing.pricing.as_ref().unwrap(),
        lowered.pricing.matched_amount,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap();
    let usage = buckyos_api::AiUsage {
        video_seconds: Some(6.0),
        reference_images: Some(1),
        ..Default::default()
    };
    assert!((pinned.completion_cost(&usage).unwrap().amount - 0.82).abs() < 1e-9);
}

#[test]
fn canonical_provider_options_survive_canonical_key_filtering() {
    let mut canonical = json!({
        "text": "hello",
        "voice": {"language": "zh-CN"}
    });
    let mut normalized = json!({});
    let mappings = BTreeMap::from([(
        "/voice".to_owned(),
        CanonicalFieldMapping {
            converter: CanonicalFieldConverter::GlmTtsVoiceV1,
            fallback: CanonicalFallback::Default { value: json!({}) },
        },
    )]);
    let provider_options =
        apply_canonical_mappings(&mut canonical, &mut normalized, &mappings).unwrap();
    merge_user_options(&mut normalized, &canonical, &["voice", "speed", "output"]);

    let parameters = provider_parameters(
        &normalized,
        &["voice", "speed", "output"],
        &provider_options,
    );

    assert_eq!(parameters.get("voice"), Some(&json!("tongtong")));
}

#[test]
fn minimax_voice_hint_it_cannot_honor_falls_back_to_default_voice() {
    let mut canonical = json!({"text": "hello", "voice": {"gender": "female"}});
    let mut normalized = json!({});
    let mappings = BTreeMap::from([(
        "/voice".to_owned(),
        CanonicalFieldMapping {
            converter: CanonicalFieldConverter::MinimaxTtsVoiceV1,
            fallback: CanonicalFallback::Default { value: json!({}) },
        },
    )]);
    let provider_options =
        apply_canonical_mappings(&mut canonical, &mut normalized, &mappings).unwrap();
    assert_eq!(
        provider_options.get("voice_setting"),
        Some(&json!({"voice_id": "male-qn-qingse"}))
    );
}

#[test]
fn stream_mode_is_lowered_to_internal_wire_parameter() {
    let catalog = catalog();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let mut call = call();
    let AiccCall::ChatCompletionsCreate(request) = &mut call else {
        unreachable!()
    };
    request.execution_mode = AiccExecutionMode::Stream;

    let lowered = resolver
        .lower(
            &decision(call_exact_model(&call).unwrap()),
            &call,
            target("secret"),
        )
        .unwrap();

    assert_eq!(lowered.execution_mode, ExecutionMode::Stream);
    assert_eq!(
        lowered.input.resolved_parameters.get("stream"),
        Some(&Value::Bool(true))
    );
    let canonical = serialize_call(&lowered.input.canonical_request).unwrap();
    assert_eq!(canonical["execution_mode"], "stream");
    assert!(canonical.get("stream").is_none());
    assert_eq!(
        serde_json::to_value(lowered.deterministic_view()).unwrap()["execution_mode"],
        "stream"
    );
}

#[test]
fn provider_wire_stream_parameter_is_not_a_canonical_input() {
    let mut canonical = serialize_call(&call()).unwrap();
    canonical["stream"] = Value::Bool(true);
    let error =
        AiccCall::from_method_and_params("chat.completions.create", canonical).unwrap_err();
    assert!(error.to_string().contains("unknown field `stream`"));
}

#[test]
fn unsupported_execution_mode_fails_during_lowering() {
    let catalog = catalog();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let mut request =
        EmbeddingTextRequest::new("gpt-5.2:reasoning-high@openai-primary", Vec::new());
    request.execution_mode = AiccExecutionMode::Stream;
    let call = AiccCall::EmbeddingText(request);
    let mut route = decision(call_exact_model(&call).unwrap());
    route.selected.protocol_adapter_id = "openai-embeddings".into();
    route.selected.operation = "embeddings.create".into();

    let error = resolver.lower(&route, &call, target("secret")).unwrap_err();
    assert_eq!(error.code(), AiccErrorCode::UnsupportedExecutionMode, "{error:?}");
    assert!(matches!(
        error,
        CallLoweringError::UnsupportedExecutionMode {
            ref adapter_id,
            ref operation,
            ref api_type,
            ref execution_mode,
        } if adapter_id == "openai-embeddings"
            && operation == "embeddings.create"
            && api_type == "embedding.text"
            && execution_mode == "stream"
    ));
}

#[test]
fn public_immediate_mode_uses_an_internal_native_task_for_native_only_operations() {
    assert_eq!(
        internal_execution_mode(
            ExecutionMode::Immediate,
            &BTreeSet::from([ExecutionMode::NativeTask]),
        ),
        Some(ExecutionMode::NativeTask)
    );
    assert_eq!(
        internal_execution_mode(
            ExecutionMode::Stream,
            &BTreeSet::from([ExecutionMode::NativeTask]),
        ),
        None
    );
}

#[test]
fn identical_inputs_produce_identical_safe_golden_output() {
    let catalog = catalog();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let call = call();
    let route = decision(call_exact_model(&call).unwrap());
    let first = resolver
        .lower(&route, &call, target("same-secret"))
        .unwrap();
    let second = resolver
        .lower(&route, &call, target("same-secret"))
        .unwrap();
    assert_eq!(
        serde_json::to_value(first.deterministic_view()).unwrap(),
        serde_json::to_value(second.deterministic_view()).unwrap()
    );
}

#[test]
fn missing_provider_variant_fails_before_protocol_execution() {
    let catalog = catalog();
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let call = AiccCall::ChatCompletionsCreate(LlmChatInvokeRequest::new(
        "gpt-5.2:unknown@openai-primary",
        Vec::new(),
    ));
    let error = resolver
        .lower(
            &decision(call_exact_model(&call).unwrap()),
            &call,
            target("secret"),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        CallLoweringError::MissingProviderVariant { .. }
    ));
}

#[test]
fn missing_provider_variant_cannot_fall_back_to_model_parameters() {
    let catalog = catalog_with_provider_variant(false);
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let call = call();
    let error = resolver
        .lower(
            &decision(call_exact_model(&call).unwrap()),
            &call,
            target("secret"),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        CallLoweringError::MissingProviderVariant { .. }
    ));
}

#[test]
fn provider_variant_is_used_without_a_model_metadata_variant() {
    let catalog = catalog_with_provider_variant(true);
    let codecs = codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    let call = call();
    let lowered = resolver
        .lower(
            &decision(call_exact_model(&call).unwrap()),
            &call,
            target("secret"),
        )
        .unwrap();
    assert_eq!(lowered.variant.as_deref(), Some("reasoning-high"));
    assert_eq!(
        lowered.input.resolved_parameters.get("reasoning"),
        Some(&json!({"effort": "high"}))
    );
}

#[test]
fn resource_discovery_is_pointer_stable_and_debug_is_redacted() {
    let value = json!({
        "images": [
            {"kind": "url", "url": "https://example.test/input.png"},
            {"kind": "base64", "mime": "image/png", "data_base64": "sensitive-bytes"}
        ]
    });
    let requirements = collect_resource_requirements(&value);
    assert_eq!(
        requirements
            .iter()
            .map(|requirement| requirement.request_pointer.as_str())
            .collect::<Vec<_>>(),
        vec!["/images/0", "/images/1"]
    );
    let rendered = format!("{:?}", target("credential-secret"));
    assert!(!rendered.contains("credential-secret"));
}

#[test]
fn operation_precedence_is_method_then_api_type_then_preferred_adapter_default() {
    let codecs = codecs();
    let clients = openai_clients();
    let mappings = BTreeMap::from([
        ("images.generate".into(), "openai-images/images.generate".into()),
        ("image.txt2img".into(), "responses.create".into()),
    ]);
    assert_eq!(
        select_in(&codecs, &clients, &mappings, ApiType::ImageTextToImage),
        "openai-images/images.generate"
    );
    let api_only = BTreeMap::from([("image.txt2img".into(), "responses.create".into())]);
    assert_eq!(
        select_in(&codecs, &clients, &api_only, ApiType::ImageTextToImage),
        "openai-responses/responses.create"
    );
    for (api_type, expected) in [
        (ApiType::ImageTextToImage, "openai-images/images.generate"),
        (ApiType::ImageImageToImage, "openai-images/images.edit"),
        (ApiType::Llm, "openai-responses/responses.create"),
        (ApiType::EmbeddingText, "openai-embeddings/embeddings.create"),
        (ApiType::AudioTextToSpeech, "openai-audio/audio.speech"),
        (ApiType::AudioSpeechRecognition, "openai-audio/audio.transcriptions"),
        (ApiType::VideoGenerate, "openai-videos/videos.create"),
    ] {
        assert_eq!(
            select_in(&codecs, &clients, &BTreeMap::new(), api_type),
            expected
        );
    }
}

#[test]
fn custom_provider_lowering_has_a_default_for_every_selectable_binding() {
    let catalog = metadata_snapshot();
    let registry = crate::provider::builtin_provider_registry(&catalog).unwrap();
    let codecs = registry.codecs();
    for adapter_id in &registry.custom_provider_adapter_ids() {
        let adapter = codecs.adapter(adapter_id).unwrap();
        for binding in adapter
            .operations
            .values()
            .flat_map(|operation| &operation.bindings)
        {
            select_operation_in(
                &codecs,
                adapter_id,
                &BTreeMap::new(),
                binding.api_type,
                binding.api_type.typed_method(),
            )
            .unwrap_or_else(|error| panic!("{adapter_id}/{:?}: {error}", binding.api_type));
        }
    }
}

#[test]
fn custom_multi_operation_lowering_preserves_defaults_and_overrides() {
    let codecs = all_codecs();
    for (adapter, api_type, expected, alternate) in [
        (
            "gemini-interactions",
            ApiType::Llm,
            "interactions.background",
            "interactions.create",
        ),
        (
            "gemini-interactions",
            ApiType::VisionOcr,
            "interactions.background",
            "interactions.create",
        ),
        (
            "gemini-interactions",
            ApiType::VisionCaption,
            "interactions.background",
            "interactions.create",
        ),
        (
            "gemini-interactions",
            ApiType::VisionDetect,
            "interactions.background",
            "interactions.create",
        ),
        (
            "gemini-interactions",
            ApiType::VisionSegment,
            "interactions.background",
            "interactions.create",
        ),
        (
            "gemini-interactions",
            ApiType::AudioSpeechRecognition,
            "interactions.background",
            "interactions.create",
        ),
        (
            "openai-responses",
            ApiType::ImageTextToImage,
            "openai-images/images.generate",
            "responses.create",
        ),
        (
            "openai-responses",
            ApiType::ImageImageToImage,
            "openai-images/images.edit",
            "responses.create",
        ),
    ] {
        let method = api_type.typed_method();
        assert_eq!(
            select_operation_in(&codecs, adapter, &BTreeMap::new(), api_type, method).unwrap(),
            expected
        );
        let mappings = BTreeMap::from([(api_type_name(api_type).into(), alternate.into())]);
        assert_eq!(
            select_operation_in(&codecs, adapter, &mappings, api_type, method).unwrap(),
            alternate
        );
    }
}

#[test]
fn web_search_lowering_preserves_function_tools_and_route_disables() {
    let catalog = metadata_snapshot();
    let codecs = all_codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    for (profile, adapter, model, operation, tool_type) in [
        (
            "openai",
            "openai-responses",
            "gpt-5.4",
            "responses.create",
            "web_search",
        ),
        (
            "sn",
            "openai-responses",
            "gpt-5.4",
            "responses.create",
            "web_search",
        ),
        (
            "openrouter",
            "openrouter-responses",
            "openai/gpt-5.4",
            "responses.create",
            "openrouter:web_search",
        ),
        (
            "gemini",
            "gemini-interactions",
            "gemini-3.6-flash",
            "interactions.create",
            "google_search",
        ),
        (
            "claude",
            "claude-messages",
            "claude-sonnet-5",
            "messages.create",
            "web_search_20250305",
        ),
    ] {
        for (supported, disabled) in [(true, false), (true, true), (false, false)] {
            for stream in [false, true] {
                let exact = format!("{model}@primary");
                let mut route = decision(&exact);
                route.trace.requested_model = "llm.chat".into();
                route.trace.requested_model_type = RouteModelKind::Logical;
                route.trace.resolved_logical_path = Some("llm.chat".into());
                route.selected.provider_instance_name = "primary".into();
                route.selected.provider_profile_id = profile.into();
                route.selected.protocol_adapter_id = adapter.into();
                route.selected.model_driver_id = match profile {
                    "gemini" => "gemini",
                    "claude" => "claude",
                    _ => "openai",
                }
                .into();
                route.selected.origin_model_id = model.trim_start_matches("openai/").into();
                route.selected.provider_model_id = model.into();
                route.selected.operation = operation.into();
                route.selected.enabled_capabilities = if supported {
                    vec!["web_search".into()]
                } else {
                    vec![]
                };
                route.selected.disabled_capabilities = if disabled {
                    vec!["web_search".into()]
                } else {
                    vec![]
                };
                let mut request = LlmChatInvokeRequest::new(
                    exact,
                    vec![AiMessage::text(AiRole::User, "San Jose今天的天气如何？")],
                );
                request.max_output_tokens = Some(128);
                request.web_search = supported && !disabled;
                request.execution_mode = if stream {
                    AiccExecutionMode::Stream
                } else {
                    AiccExecutionMode::Immediate
                };
                request.tools.push(buckyos_api::AiToolSpec {
                    tool_type: "function".into(),
                    name: "shell".into(),
                    description: "Execute a command".into(),
                    args_json_schema: json!({"type": "object", "properties": {"command": {"type": "string"}}}),
                    output_schema: None,
                });
                let mut target = target("test-secret");
            target.protocol_clients =
                crate::protocol::ProtocolClientSet::single(route.selected.protocol_adapter_id.clone());
                target.provider_rules_id = Some(profile.into());
                if profile == "gemini" {
                    target.credential =
                        crate::protocol::gemini_api_key("secret://gemini", "test-secret")
                            .unwrap();
                } else if profile == "claude" {
                    target.credential = crate::protocol::ResolvedCredential::named_header(
                        "secret://claude",
                        "x-api-key",
                        "test-secret",
                    )
                    .unwrap();
                }
                let lowered = resolver
                    .lower(&route, &AiccCall::ChatCompletionsCreate(request), target)
                    .unwrap();
                let wire = codecs
                    .encode(
                        adapter,
                        operation,
                        ApiType::Llm,
                        &lowered.input,
                        &lowered.context,
                    )
                    .unwrap();
                let crate::protocol::HttpBody::Json(body) = wire.body else {
                    panic!("expected JSON")
                };
                let tools = body["tools"].as_array().unwrap();
                if profile != "claude" {
                    assert_eq!(tools[0]["type"], "function", "{adapter}");
                }
                assert_eq!(tools[0]["name"], "shell", "{adapter}");
                assert_eq!(
                    tools.len(),
                    if supported && !disabled { 2 } else { 1 },
                    "{adapter}"
                );
                if supported && !disabled {
                    assert_eq!(tools[1]["type"], tool_type, "{adapter}");
                }
                assert!(body.get("web_search").is_none());
                assert_eq!(
                    body.get("stream").and_then(Value::as_bool).unwrap_or(false),
                    stream
                );
            }
        }
    }
}

/// Gemini grounds image generation through the same `google_search` tool it
/// uses for chat, but lowering only injected the resolved parameter for
/// `llm`, so `enabled_capabilities = ["web_search"]` never reached the codec.
#[test]
fn image_generation_lowering_honours_the_web_search_capability() {
    let catalog = metadata_snapshot();
    let codecs = all_codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    for (enabled, expected_tools) in [(true, 1), (false, 0)] {
        let exact = "gemini-3.1-flash-image@primary".to_string();
        let mut route = decision(&exact);
        route.trace.requested_model = "images.generate".into();
        route.trace.requested_model_type = RouteModelKind::Logical;
        route.trace.resolved_logical_path = None;
        route.selected.provider_instance_name = "primary".into();
        route.selected.provider_profile_id = "gemini".into();
        route.selected.protocol_adapter_id = "gemini-interactions".into();
        route.selected.model_driver_id = "gemini".into();
        route.selected.origin_model_id = "gemini-3.1-flash-image".into();
        route.selected.provider_model_id = "gemini-3.1-flash-image".into();
        route.selected.operation = "interactions.create".into();
        route.selected.enabled_capabilities = if enabled {
            vec!["web_search".into()]
        } else {
            Vec::new()
        };
        route.selected.disabled_capabilities = Vec::new();
        let request = buckyos_api::TextToImageInvokeRequest::new(exact, "上海外滩今天的日出");
        let mut target = target("test-secret");
        target.protocol_clients =
            crate::protocol::ProtocolClientSet::single(route.selected.protocol_adapter_id.clone());
        target.provider_rules_id = Some("gemini".into());
        target.credential =
            crate::protocol::gemini_api_key("secret://gemini", "test-secret").unwrap();
        let lowered = resolver
            .lower(&route, &AiccCall::ImagesGenerate(request), target)
            .unwrap();
        let wire = codecs
            .encode(
                "gemini-interactions",
                "interactions.create",
                ApiType::ImageTextToImage,
                &lowered.input,
                &lowered.context,
            )
            .unwrap();
        let crate::protocol::HttpBody::Json(body) = wire.body else {
            panic!("expected JSON")
        };
        let google = body
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter(|tool| {
                        tool.get("type").and_then(Value::as_str) == Some("google_search")
                    })
                    .count()
            })
            .unwrap_or_default();
        assert_eq!(google, expected_tools, "web_search={enabled}");
    }
}

#[test]
fn seedream_flash_single_image_omits_unsupported_sequential_parameters() {
    let catalog = metadata_snapshot();
    let codecs = all_codecs();
    let resolver = CallResolver::new(&catalog, &codecs);
    for (profile, model, origin) in [
        (
            "doubao-agent-plan",
            "doubao-seedream-5.0-flash",
            "doubao-seedream-5.0-flash",
        ),
        (
            "doubao",
            "doubao-seedream-5-0-flash-260915",
            "doubao-seedream-5.0-flash",
        ),
        (
            "doubao",
            "doubao-seedream-5-5-261028",
            "doubao-seedream-5.5",
        ),
        (
            "doubao-agent-plan",
            "doubao-seedream-5-0-pro",
            "doubao-seedream-5-0-pro",
        ),
        (
            "doubao",
            "doubao-seedream-5-0-pro-260628",
            "doubao-seedream-5-0-pro",
        ),
    ] {
        for n in [None, Some(1), Some(4)] {
            let exact = format!("{model}@primary");
            let mut route = decision(&exact);
            route.trace.requested_model = "images.generate".into();
            route.trace.requested_model_type = RouteModelKind::Exact;
            route.selected.provider_instance_name = "primary".into();
            route.selected.model_driver_id = "doubao".into();
            route.selected.origin_model_id = origin.into();
            route.selected.provider_model_id = model.into();
            route.selected.provider_profile_id = profile.into();
            route.selected.protocol_adapter_id = "doubao-media".into();
            route.selected.operation = "ark.images.generate".into();
            route.selected.enabled_capabilities = vec!["image_generation".into()];
            let mut request = buckyos_api::TextToImageInvokeRequest::new(exact, "A blue square");
            request.n = n;
            let mut target = target("test-secret");
            target.protocol_clients =
                crate::protocol::ProtocolClientSet::single(route.selected.protocol_adapter_id.clone());
            target.provider_rules_id = Some(profile.into());
            let lowered = resolver.lower(&route, &AiccCall::ImagesGenerate(request), target);
            if n == Some(4) {
                assert!(
                    matches!(lowered, Err(CallLoweringError::InvalidCanonicalRequest(ref message)) if message.contains("max_images"))
                );
                continue;
            }
            let lowered = lowered.unwrap();
            let wire = codecs
                .encode(
                    "doubao-media",
                    "ark.images.generate",
                    ApiType::ImageTextToImage,
                    &lowered.input,
                    &lowered.context,
                )
                .unwrap();
            let crate::protocol::HttpBody::Json(body) = wire.body else {
                panic!("expected JSON")
            };
            assert_eq!(body["model"], model);
            assert!(body.get("sequential_image_generation").is_none());
            assert!(body.get("sequential_image_generation_options").is_none());
        }
    }
}

#[test]
fn every_builtin_provider_operation_has_a_golden_lowering_binding() {
    let codecs = all_codecs();
    let providers = built_in_rules();
    let actual_profiles = providers
        .iter()
        .map(|(profile, _)| profile.provider_profile_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        actual_profiles,
        std::collections::BTreeSet::from([
            "buckyos-local",
            "claude",
            "deepseek",
            "doubao",
            "doubao-agent-plan",
            "doubao-speech",
            "fal",
            "gemini",
            "glm",
            "kimi",
            "minimax",
            "openai",
            "openrouter",
            "bailian",
            "sn",
            "typesafe",
            "vllm-omni",
            "zone-aicc",
            "cliproxyapi",
            "litellm",
            "llama-cpp",
            "lmstudio",
            "localai",
            "ollama",
            "sglang",
            "vllm",
            "xinference",
        ])
    );

    let mut golden = Vec::new();
    for (profile, rules) in providers {
        let clients = crate::protocol::ProtocolClientSet {
            default: profile.protocol_adapter_id.clone(),
            extras: profile
                .extra_protocol_adapters
                .iter()
                .map(|client| client.id.clone())
                .collect(),
        };
        let mappings = rules
            .models
            .iter()
            .map(|rule| (rule.protocol_adapter_id.as_deref(), &rule.operations))
            .chain(
                rules
                    .patterns
                    .iter()
                    .map(|rule| (rule.protocol_adapter_id.as_deref(), &rule.operations)),
            );
        for (rule_adapter, mappings) in mappings {
            for (key, expected_operation) in mappings {
                let api_type = api_type_from_mapping_key(key);
                let actual =
                    select_operation(&codecs, &clients, rule_adapter, mappings, api_type, None)
                        .unwrap();
                assert_eq!(
                    actual,
                    crate::protocol::BindingRef::parse(
                        expected_operation,
                        rule_adapter.unwrap_or(&clients.default)
                    )
                );
                golden.push(format!(
                    "{}|{}|{}|{}",
                    profile.provider_profile_id,
                    actual.protocol_adapter_id,
                    api_type_name(api_type),
                    actual.operation_id
                ));
            }
        }
    }
    golden.sort();
    golden.dedup();
    let document_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/provider_operation_bindings.md"
    );
    let document = std::fs::read_to_string(document_path).unwrap();
    if std::env::var("AICC_UPDATE_BINDINGS_DOC").is_ok_and(|value| value == "1") {
        let (head, rest) = document
            .split_once("<!-- BEGIN GENERATED BINDINGS -->")
            .unwrap();
        let (_, tail) = rest.split_once("<!-- END GENERATED BINDINGS -->").unwrap();
        std::fs::write(
            document_path,
            format!(
                "{head}<!-- BEGIN GENERATED BINDINGS -->\n{}\n<!-- END GENERATED BINDINGS -->{tail}",
                golden.join("\n")
            ),
        )
        .unwrap();
        return;
    }
    let documented = document
        .split("<!-- BEGIN GENERATED BINDINGS -->")
        .nth(1)
        .and_then(|section| section.split("<!-- END GENERATED BINDINGS -->").next())
        .unwrap()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(golden, documented);
}
#[test]
fn request_rewrites_cannot_override_a_selected_effort() {
    let original = catalog();
    let mut rules = original.provider_rules("openai").unwrap().clone();
    rules.models[0].request_rules[1]
        .set
        .insert("reasoning".into(), json!({"effort":"medium"}));
    rules.models[0].request_rules[1]
        .set
        .insert("enable_thinking".into(), json!(false));
    let catalog = CatalogSnapshot::build(
        12,
        CatalogDocuments {
            model_drivers: original.model_drivers().cloned().collect(),
            provider_rules: vec![rules],
            known_providers: vec![],
            ..Default::default()
        },
        &Default::default(),
    )
    .unwrap();
    let codecs = codecs();
    let call = call();
    let lowered = CallResolver::new(&catalog, &codecs)
        .lower(
            &decision(call_exact_model(&call).unwrap()),
            &call,
            target("secret"),
        )
        .unwrap();
    assert_eq!(
        lowered.input.resolved_parameters["reasoning"],
        json!({"effort":"high"})
    );
    assert!(!lowered
        .input
        .resolved_parameters
        .contains_key("enable_thinking"));
}
