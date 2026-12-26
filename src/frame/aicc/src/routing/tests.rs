use super::*;
use crate::canonical::{CanonicalFallback, CanonicalFieldConverter, CanonicalFieldMapping};
use crate::catalog::{
    CatalogBuildOptions, CatalogDocuments, CatalogSnapshot, ModelDriverCatalog,
};
use crate::model::{
    InventoryModel, LogicalModelDefinition, MountMode, ProviderInventory, RegistryLayers,
};
use buckyos_api::{
    AiccLogicalNodeOverlay, AiccPolicyConfig, AiccRouteOverlay, LockedValue, LogicalItem,
    QuotaState, RoutePolicy, RoutePolicyProfile,
};
use policy::{
    EffectiveRoutingPolicy, PolicyScope, ProviderTrustLevel, QuotaLookup,
    QuotaSnapshot, QuotaSourceError, RoutingPolicyPatch,
};
use serde_json::json;

#[derive(Clone)]
struct OpenQuota;

impl QuotaSource for OpenQuota {
    fn query(&self, _lookup: &QuotaLookup) -> Result<QuotaSnapshot, QuotaSourceError> {
        Ok(QuotaSnapshot {
            state: Some(QuotaState::Normal),
            remaining_request_units: Some(100),
            remaining_cost: None,
            reset_at: None,
        })
    }
}

fn catalog() -> CatalogSnapshot {
    let driver: ModelDriverCatalog = serde_json::from_value(json!({
        "format": "buckyos.aicc.model-driver-catalog",
        "schema_version": 2,
        "schema_revision": 0,
        "model_driver_id": "driver",
        "models": [],
        "patterns": [{
            "match": {"origin_model_id": ["cheap", "fast", "local"]},
            "api_types": ["image.txt2img"],
            "capabilities": {"streaming": true}
        }],
        "defaults": {},
        "specs": []
    }))
    .unwrap();
    CatalogSnapshot::build(
        1,
        CatalogDocuments {
            model_drivers: vec![driver],
            ..CatalogDocuments::default()
        },
        &CatalogBuildOptions::default(),
    )
    .unwrap()
}

fn inventory(instance: &str, id: &str, tool_call: bool) -> ProviderInventory {
    let canonical_fields = match id {
        "fast" => BTreeMap::from([(
            "/voice".into(),
            CanonicalFieldMapping::required(CanonicalFieldConverter::GeminiTtsVoiceV1),
        )]),
        "cheap" => BTreeMap::from([(
            "/voice".into(),
            CanonicalFieldMapping {
                converter: CanonicalFieldConverter::OpenaiTtsVoiceV2,
                fallback: CanonicalFallback::Default { value: json!({}) },
            },
        )]),
        _ => BTreeMap::new(),
    };
    ProviderInventory {
        provider_instance_name: instance.into(),
        provider_profile_id: "profile".into(),
        protocol_adapter_id: "adapter".into(),
        inventory_revision: format!("rev-{instance}"),
        models: vec![InventoryModel {
            protocol_adapter_id: "adapter".into(),
            provider_model_id: id.into(),
            model_driver_id: "driver".into(),
            origin_model_id: id.into(),
            api_types: vec![ApiType::ImageTextToImage],
            logical_mounts: Vec::new(),
            variants: Vec::new(),
            capabilities: BTreeMap::from([
                ("tool_call".into(), json!(tool_call)),
                ("max_context_tokens".into(), json!(128_000)),
            ]),
            canonical_fields,
            attributes: BTreeMap::new(),
            operations: BTreeMap::from([("image.txt2img".into(), "responses.create".into())]),
        }],
    }
}

fn definition(path: &str, profile: AiccSchedulerProfile) -> LogicalModelDefinition {
    LogicalModelDefinition {
        path: path.into(),
        api_type: ApiType::ImageTextToImage,
        min_line: ModelRequirement::default(),
        disable_line: ModelDisable::default(),
        default_options: BTreeMap::new(),
        mount_mode: MountMode::Manual,
        scheduler_profile: profile,
        route_policy: AiccPolicyConfig::default(),
        user_visible_tier: None,
        usecase: false,
        fallback_llm: false,
        essential: false,
    }
}

fn node(items: &[(&str, &str, f64)]) -> AiccLogicalNodeOverlay {
    AiccLogicalNodeOverlay {
        items: Some(
            items
                .iter()
                .map(|(name, target, weight)| LogicalItem::new(*name, *target, *weight))
                .collect(),
        ),
        ..AiccLogicalNodeOverlay::default()
    }
}

fn registry(profile: AiccSchedulerProfile) -> ModelRegistry {
    registry_with_directory_policy(profile, AiccPolicyConfig::default())
}

fn registry_with_directory_policy(
    profile: AiccSchedulerProfile,
    route_policy: AiccPolicyConfig,
) -> ModelRegistry {
    registry_with(profile, route_policy, None)
}

fn registry_with(
    profile: AiccSchedulerProfile,
    route_policy: AiccPolicyConfig,
    system: Option<&AiccRouteOverlay>,
) -> ModelRegistry {
    let inventories = vec![
        inventory("cloud-a", "cheap", true),
        inventory("cloud-b", "fast", false),
        inventory("local", "local", true),
    ];
    let mut weighted = node(&[("a", "cheap@cloud-a", 1.0), ("b", "fast@cloud-b", 1.0)]);
    weighted
        .exact_model_weights
        .insert("fast@cloud-b".into(), 2.0);
    let factory = AiccRouteOverlay {
        logical_tree: BTreeMap::from([
            ("image".into(), node(&[("fallback", "cheap@cloud-a", 1.0)])),
            (
                "image.plan".into(),
                node(&[
                    ("preferred", "image.family", 3.0),
                    ("backup", "local@local", 2.0),
                ]),
            ),
            (
                "image.family".into(),
                node(&[("a", "cheap@cloud-a", 1.0), ("b", "fast@cloud-b", 1.0)]),
            ),
            (
                "image.special".into(),
                node(&[("only", "fast@cloud-b", 1.0)]),
            ),
            (
                "image.all".into(),
                node(&[
                    ("cloud", "cheap@cloud-a", 1.0),
                    ("local", "local@local", 1.0),
                ]),
            ),
            ("image.weighted".into(), weighted),
            (
                "image.ordered".into(),
                node(&[
                    ("z_first", "local@local", 1.0),
                    ("a_second", "cheap@cloud-a", 1.0),
                ]),
            ),
        ]),
        ..AiccRouteOverlay::default()
    };
    let mut definitions = vec![
        definition("image", profile.clone()),
        definition("image.plan", profile.clone()),
        definition("image.family", profile.clone()),
        definition("image.special", profile.clone()),
        definition("image.all", AiccSchedulerProfile::Balanced),
        definition("image.weighted", AiccSchedulerProfile::Balanced),
        definition("image.ordered", AiccSchedulerProfile::Balanced),
    ];
    definitions
        .iter_mut()
        .find(|definition| definition.path == "image.family")
        .unwrap()
        .route_policy = route_policy;
    ModelRegistry::build(
        &catalog(),
        &inventories,
        definitions,
        RegistryLayers {
            factory: Some(&factory),
            system,
        },
    )
    .unwrap()
}

fn trust(provider_type: ProviderType) -> ProviderTrustView {
    ProviderTrustView {
        provider_type,
        provider_type_revision: "rev-1".into(),
        asserted_at_ms: 1,
        trust_level: ProviderTrustLevel::Verified,
    }
}

fn state(local: bool, cost: f64, latency: f64) -> CandidateRuntimeState {
    CandidateRuntimeState {
        enabled: true,
        credential_available: true,
        provider_privacy: if local {
            ProviderPrivacy::Local
        } else {
            ProviderPrivacy::PublicCloud
        },
        trust: Some(trust(if local {
            ProviderType::LocalInference
        } else {
            ProviderType::CloudApi
        })),
        credential_scope: CredentialScope::Tenant {
            tenant_id: "tenant".into(),
        },
        estimated_cost: Some(Money::new(cost, "USD")),
        p95_latency_ms: Some(latency),
        cache_hit_probability: None,
    }
}

fn runtime() -> BTreeMap<String, CandidateRuntimeState> {
    BTreeMap::from([
        ("cheap@cloud-a".into(), state(false, 0.1, 500.0)),
        ("fast@cloud-b".into(), state(false, 0.3, 100.0)),
        ("local@local".into(), state(true, 0.2, 300.0)),
    ])
}

fn request(model: &str) -> RoutingRequest {
    RoutingRequest::new(
        "trace-1",
        "request-1",
        model,
        ApiType::ImageTextToImage,
        CallerIdentity {
            tenant_id: "tenant".into(),
            user_id: "user".into(),
            app_id: Some("app".into()),
        },
    )
}

fn engine(patch: &RoutingPolicyPatch) -> PolicyEngine<OpenQuota> {
    let effective =
        EffectiveRoutingPolicy::merge_ordered([(PolicyScope::Directory, patch)]).unwrap();
    PolicyEngine::new(effective, OpenQuota).unwrap()
}

fn route(
    profile: AiccSchedulerProfile,
    patch: &RoutingPolicyPatch,
    request: &RoutingRequest,
    runtime: &BTreeMap<String, CandidateRuntimeState>,
) -> Result<RouteDecision, RoutingError> {
    let registry = registry(profile);
    let engine = engine(patch);
    Router::new(&registry, &engine, runtime).route(request)
}

#[test]
fn logical_route_expands_only_the_highest_available_weight_group() {
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request("image.plan"),
        &runtime(),
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "cheap@cloud-a");
    assert_eq!(
        decision
            .trace
            .ranked_candidates
            .iter()
            .map(|candidate| candidate.exact_model.as_str())
            .collect::<Vec<_>>(),
        ["cheap@cloud-a", "fast@cloud-b"]
    );
    let plan = decision
        .trace
        .logical_expansion
        .iter()
        .find(|step| step.logical_path == "image.plan")
        .unwrap();
    assert_eq!(plan.max_weight, Some(3.0));
    assert_eq!(plan.items[1].state, "not_expanded");

    let mut runtime = runtime();
    runtime.get_mut("cheap@cloud-a").unwrap().enabled = false;
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request("image.plan"),
        &runtime,
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "fast@cloud-b");
    assert_eq!(decision.trace.ranked_candidates.len(), 1);

    runtime.get_mut("fast@cloud-b").unwrap().enabled = false;
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request("image.plan"),
        &runtime,
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "local@local");
    assert_eq!(decision.trace.filtered_candidates.len(), 2);
    let plan = decision
        .trace
        .logical_expansion
        .iter()
        .find(|step| step.logical_path == "image.plan")
        .unwrap();
    assert_eq!(plan.max_weight, Some(2.0));
    assert_eq!(plan.items[0].state, "unavailable");

    runtime.get_mut("local@local").unwrap().enabled = false;
    assert!(matches!(
        route(
            AiccSchedulerProfile::Balanced,
            &RoutingPolicyPatch::default(),
            &request("image.plan"),
            &runtime,
        ),
        Err(RoutingError::NoCandidate { .. })
    ));
}

#[test]
fn equal_weight_branches_keep_document_order_whatever_the_price() {
    let selected = |runtime: &BTreeMap<String, CandidateRuntimeState>| {
        route(
            AiccSchedulerProfile::Balanced,
            &RoutingPolicyPatch::default(),
            &request("image.ordered"),
            runtime,
        )
        .unwrap()
    };
    let mut runtime = runtime();
    let decision = selected(&runtime);
    assert_eq!(decision.selected.exact_model, "local@local");
    assert_eq!(decision.trace.ranked_candidates[1].exact_model, "cheap@cloud-a");
    assert_eq!(decision.trace.ranked_candidates[0].default_order, 0);
    for cost in [Some(Money::new(0.0, "USD")), Some(Money::new(9.0, "USD")), None] {
        runtime.get_mut("cheap@cloud-a").unwrap().estimated_cost = cost.clone();
        runtime.get_mut("local@local").unwrap().estimated_cost = cost.map(|cost| Money::new(cost.amount + 1.0, "USD"));
        assert_eq!(selected(&runtime).selected.exact_model, "local@local");
    }
}

#[test]
fn zero_provider_weight_is_a_hard_filter() {
    let registry = registry_with(
        AiccSchedulerProfile::Balanced,
        AiccPolicyConfig::default(),
        Some(&AiccRouteOverlay {
            provider_weights: BTreeMap::from([
                ("cloud-a".to_owned(), 0.0),
                ("cloud-b".to_owned(), 1.0),
            ]),
            ..AiccRouteOverlay::default()
        }),
    );
    let decision = Router::new(
        &registry,
        &engine(&RoutingPolicyPatch::default()),
        &runtime(),
    )
    .route(&request("image.family"))
    .unwrap();

    assert_eq!(decision.selected.provider_instance_name, "cloud-b");
    assert!(decision.trace.filtered_candidates.iter().any(|candidate| {
        candidate.provider_instance_name == "cloud-a"
            && candidate
                .reasons
                .iter()
                .any(|reason| reason.code == "provider_weight_zero")
    }));
}

#[test]
fn exact_voice_mappings_are_ranked_by_the_selected_profile() {
    let mut request = request("image.family");
    request.requirements.canonical_fields.insert(
        "/voice".into(),
        buckyos_api::CanonicalFieldRequirement::new(json!({"style": "warm"})),
    );
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request,
        &runtime(),
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "cheap@cloud-a");
    assert_eq!(decision.trace.ranked_candidates[1].exact_model, "fast@cloud-b");
}

#[test]
fn missing_canonical_mapping_does_not_filter_non_strict_requests() {
    let mut request = request("local@local");
    request.requirements.canonical_fields.insert(
        "/voice".into(),
        buckyos_api::CanonicalFieldRequirement::new(json!({"language": "zh-CN"})),
    );

    let decision = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request,
        &runtime(),
    )
    .unwrap();

    assert_eq!(decision.selected.exact_model, "local@local");
}

#[test]
fn exact_route_never_switches_models() {
    let mut runtime = runtime();
    runtime.get_mut("fast@cloud-b").unwrap().enabled = false;
    let error = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request("fast@cloud-b"),
        &runtime,
    )
    .unwrap_err();
    assert!(matches!(error, RoutingError::ExactModelUnavailable { .. }));
}

#[test]
fn exact_model_weight_is_a_configurable_preference_not_an_override() {
    // fast@cloud-b carries exact-model weight 2.0, cheap@cloud-a 1.0;
    // price is not a ranking input.
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request("image.weighted"),
        &runtime(),
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "fast@cloud-b");
    let patch = RoutingPolicyPatch {
        route: AiccPolicyConfig {
            scheduler_profiles: Some(LockedValue::new(AiccSchedulerProfileConfig {
                balanced: Some(AiccSchedulerProfileWeights {
                    quality: 1.0,
                    ..AiccSchedulerProfileWeights::default()
                }),
                ..AiccSchedulerProfileConfig::default()
            })),
            ..AiccPolicyConfig::default()
        },
        ..RoutingPolicyPatch::default()
    };
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &patch,
        &request("image.weighted"),
        &runtime(),
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "cheap@cloud-a");
}

#[test]
fn hard_filters_feature_health_and_allow_list() {
    let mut request = request("image.family");
    request.requirements.tool_call = true;
    let patch = RoutingPolicyPatch {
        route: AiccPolicyConfig {
            allowed_provider_instances: Some(LockedValue::new(vec!["cloud-*".into()])),
            ..AiccPolicyConfig::default()
        },
        ..RoutingPolicyPatch::default()
    };
    let decision = route(AiccSchedulerProfile::Balanced, &patch, &request, &runtime()).unwrap();
    assert_eq!(decision.selected.exact_model, "cheap@cloud-a");
}

#[test]
fn budget_and_block_rules_are_applied_before_weight_and_score() {
    let patch = RoutingPolicyPatch {
        route: AiccPolicyConfig {
            blocked_provider_instances: Some(LockedValue::new(vec!["cloud-a".into()])),
            max_estimated_cost: Some(LockedValue::new(Money::new(0.25, "USD"))),
            ..AiccPolicyConfig::default()
        },
        ..RoutingPolicyPatch::default()
    };
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &patch,
        &request("image.plan"),
        &runtime(),
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "local@local");
    let codes = decision
        .trace
        .filtered_candidates
        .iter()
        .flat_map(|candidate| candidate.reasons.iter().map(|reason| reason.code.as_str()))
        .collect::<Vec<_>>();
    assert!(codes.contains(&"provider_blocked"));
    assert!(codes.contains(&"cost_ceiling_exceeded"));
}

#[test]
fn a_directory_without_candidates_never_widens_to_its_parent() {
    let mut runtime = runtime();
    runtime.get_mut("fast@cloud-b").unwrap().enabled = false;
    let error = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request("image.special"),
        &runtime,
    )
    .unwrap_err();
    assert!(matches!(error, RoutingError::NoCandidate { .. }));
}

#[test]
fn observed_failures_never_change_the_route() {
    // Health is not a routing input: a candidate is only filtered by
    // static facts, so a flaky Provider keeps being selected.
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &RoutingPolicyPatch::default(),
        &request("image.special"),
        &runtime(),
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "fast@cloud-b");
}

#[test]
fn scheduler_profiles_ignore_volatile_latency_observations() {
    for (profile, expected) in [
        (AiccSchedulerProfile::Balanced, "cheap@cloud-a"),
        (AiccSchedulerProfile::LatencyFirst, "cheap@cloud-a"),
        (AiccSchedulerProfile::QualityFirst, "cheap@cloud-a"),
    ] {
        let decision = route(
            profile,
            &RoutingPolicyPatch::default(),
            &request("image.family"),
            &runtime(),
        )
        .unwrap();
        assert_eq!(decision.selected.exact_model, expected);
    }
}

#[test]
fn volatile_runtime_metrics_do_not_change_equal_cost_selection() {
    let mut runtime = runtime();
    runtime.get_mut("fast@cloud-b").unwrap().estimated_cost = Some(Money::new(0.1, "USD"));
    let selected = |runtime: &BTreeMap<String, CandidateRuntimeState>| {
        route(
            AiccSchedulerProfile::Balanced,
            &RoutingPolicyPatch::default(),
            &request("image.family"),
            runtime,
        )
        .unwrap()
        .selected
        .exact_model
    };
    assert_eq!(selected(&runtime), "cheap@cloud-a");
    let cheap = runtime.get_mut("cheap@cloud-a").unwrap();
    cheap.p95_latency_ms = Some(9_000.0);
    assert_eq!(selected(&runtime), "cheap@cloud-a");
}

#[test]
fn local_and_strict_local_profiles_work() {
    for profile in [
        AiccSchedulerProfile::LocalFirst,
        AiccSchedulerProfile::StrictLocal,
    ] {
        let patch = RoutingPolicyPatch {
            route: AiccPolicyConfig {
                profile: Some(LockedValue::new(profile.clone())),
                ..AiccPolicyConfig::default()
            },
            ..RoutingPolicyPatch::default()
        };
        let model = if profile == AiccSchedulerProfile::LocalFirst {
            "image.all"
        } else {
            "image.plan"
        };
        let decision = route(
            AiccSchedulerProfile::Balanced,
            &patch,
            &request(model),
            &runtime(),
        )
        .unwrap();
        assert_eq!(decision.selected.exact_model, "local@local");
    }
}

#[test]
fn tie_break_is_deterministic_and_trace_persists_ranked_candidates() {
    let patch = RoutingPolicyPatch {
        route: AiccPolicyConfig {
            profile: Some(LockedValue::new(AiccSchedulerProfile::Balanced)),
            scheduler_profiles: Some(LockedValue::new(AiccSchedulerProfileConfig {
                balanced: Some(AiccSchedulerProfileWeights {
                    preference: 1.0,
                    ..AiccSchedulerProfileWeights::default()
                }),
                ..AiccSchedulerProfileConfig::default()
            })),
            ..AiccPolicyConfig::default()
        },
        ..RoutingPolicyPatch::default()
    };
    let decision = route(
        AiccSchedulerProfile::Balanced,
        &patch,
        &request("image.family"),
        &runtime(),
    )
    .unwrap();
    assert_eq!(decision.selected.exact_model, "cheap@cloud-a");
    assert_eq!(decision.trace.trace_id, "trace-1");
    assert_eq!(decision.trace.ranked_candidates.len(), 2);
    let trace = serde_json::to_string(&decision.trace).unwrap();
    assert!(trace.contains("\"trace_id\":\"trace-1\""));
    assert!(!trace.contains("provider_trace_id"));
    for forbidden in ["prompt", "credential", "secret", "options"] {
        assert!(!trace.contains(forbidden));
    }
}

#[test]
fn method_and_capability_must_match_api_type() {
    let mut bad_method = request("image.family");
    bad_method.method = "chat.completions.create".into();
    assert!(matches!(
        route(
            AiccSchedulerProfile::Balanced,
            &RoutingPolicyPatch::default(),
            &bad_method,
            &runtime()
        ),
        Err(RoutingError::InvalidRequest(_))
    ));

    let mut bad_capability = request("image.family");
    bad_capability.capability = Capability::Llm;
    assert!(matches!(
        route(
            AiccSchedulerProfile::Balanced,
            &RoutingPolicyPatch::default(),
            &bad_capability,
            &runtime()
        ),
        Err(RoutingError::InvalidRequest(_))
    ));

    let mut missing_trace_id = request("image.family");
    missing_trace_id.trace_id.clear();
    assert!(matches!(
        route(
            AiccSchedulerProfile::Balanced,
            &RoutingPolicyPatch::default(),
            &missing_trace_id,
            &runtime()
        ),
        Err(RoutingError::InvalidRequest(_))
    ));
}

#[test]
fn production_policy_resolver_merges_directory_zone_and_request() {
    let directory = AiccPolicyConfig {
        profile: Some(LockedValue::new(AiccSchedulerProfile::Balanced)),
        ..AiccPolicyConfig::default()
    };
    let registry = registry_with_directory_policy(AiccSchedulerProfile::Balanced, directory);

    let directory_only =
        resolve_effective_routing_policy(&registry, "image.family", None, None).unwrap();
    assert_eq!(directory_only.profile.value, AiccSchedulerProfile::Balanced);

    let zone = AiccRouteOverlay {
        policy: AiccPolicyConfig {
            profile: Some(LockedValue::new(AiccSchedulerProfile::LatencyFirst)),
            blocked_provider_instances: Some(LockedValue::new(vec!["cloud-a".into()])),
            ..AiccPolicyConfig::default()
        },
        ..AiccRouteOverlay::default()
    };
    let zone_effective =
        resolve_effective_routing_policy(&registry, "image.family", Some(&zone), None).unwrap();
    assert_eq!(zone_effective.profile.value, AiccSchedulerProfile::LatencyFirst);
    assert_eq!(zone_effective.profile.source, Some(policy::PolicyScope::Zone));

    // The request adds to the zone's block list instead of replacing it.
    let request = RoutePolicy {
        profile: RoutePolicyProfile::Quality,
        blocked_provider_instances: vec!["cloud-b".into()],
        max_latency_ms: Some(250),
        no_fallback: true,
        ..RoutePolicy::default()
    };
    let effective = resolve_effective_routing_policy(
        &registry,
        "image.family",
        Some(&zone),
        Some(&request),
    )
    .unwrap();
    assert_eq!(effective.profile.value, AiccSchedulerProfile::QualityFirst);
    assert_eq!(effective.profile.source, Some(policy::PolicyScope::Request));
    assert_eq!(effective.max_latency_ms.value, Some(250));
    assert_eq!(
        effective.blocked_provider_instances.value,
        vec!["cloud-a".to_string(), "cloud-b".to_string()]
    );
    assert!(effective.no_fallback);
}

#[test]
fn a_request_policy_only_tightens_and_keeps_locked_values() {
    let registry = registry_with_directory_policy(
        AiccSchedulerProfile::Balanced,
        AiccPolicyConfig {
            local_only: Some(LockedValue::locked(true)),
            profile: Some(LockedValue::locked(AiccSchedulerProfile::LocalFirst)),
            max_estimated_cost: Some(LockedValue::new(Money::new(0.5, "USD"))),
            ..AiccPolicyConfig::default()
        },
    );
    let effective = resolve_effective_routing_policy(
        &registry,
        "image.family",
        None,
        Some(&RoutePolicy {
            profile: RoutePolicyProfile::Fast,
            max_cost: Some(Money::new(2.0, "USD")),
            ..RoutePolicy::default()
        }),
    )
    .unwrap();
    assert!(effective.local_only.value);
    assert_eq!(effective.profile.value, AiccSchedulerProfile::LocalFirst);
    assert_eq!(
        effective.max_estimated_cost.value,
        Some(Money::new(0.5, "USD")),
        "a request cannot raise the cost ceiling"
    );
    let lower = resolve_effective_routing_policy(
        &registry,
        "image.family",
        None,
        Some(&RoutePolicy {
            max_cost: Some(Money::new(0.1, "USD")),
            allowed_provider_instances: vec!["cloud-*".into()],
            ..RoutePolicy::default()
        }),
    )
    .unwrap();
    assert_eq!(lower.max_estimated_cost.value, Some(Money::new(0.1, "USD")));
    assert_eq!(lower.request_allowed_provider_instances, vec!["cloud-*".to_string()]);
}

#[test]
fn public_route_profiles_have_one_scheduler_mapping() {
    for (profile, expected) in [
        (RoutePolicyProfile::Fast, AiccSchedulerProfile::LatencyFirst),
        (RoutePolicyProfile::Balanced, AiccSchedulerProfile::Balanced),
        (
            RoutePolicyProfile::Quality,
            AiccSchedulerProfile::QualityFirst,
        ),
    ] {
        assert_eq!(scheduler_profile_for_route_profile(&profile), expected);
    }
}

#[test]
fn max_latency_rejects_unknown_and_slow_candidates() {
    let registry = registry(AiccSchedulerProfile::Balanced);
    let request_policy = RoutePolicy {
        profile: RoutePolicyProfile::Fast,
        max_latency_ms: Some(250),
        ..RoutePolicy::default()
    };
    let engine = policy_engine_for_route(
        &registry,
        "image.family",
        None,
        Some(&request_policy),
        OpenQuota,
    )
    .unwrap();
    let mut runtime = runtime();
    runtime.get_mut("cheap@cloud-a").unwrap().p95_latency_ms = None;
    let decision = Router::new(&registry, &engine, &runtime)
        .route(&request("image.family"))
        .unwrap();
    assert_eq!(decision.selected.exact_model, "fast@cloud-b");
    assert_eq!(
        decision.trace.filtered_candidates[0].reasons[0].code,
        "latency_unavailable"
    );

    runtime.get_mut("fast@cloud-b").unwrap().p95_latency_ms = Some(300.0);
    let error = Router::new(&registry, &engine, &runtime)
        .route(&request("image.family"))
        .unwrap_err();
    let message = error.to_string();
    assert!(message.contains("no candidate for image.family"));
    assert!(message.contains("cheap@cloud-a@cloud-a[latency_unavailable]"));
    assert!(message.contains("fast@cloud-b@cloud-b[latency_ceiling_exceeded]"));
    let RoutingError::NoCandidate { filtered, .. } = error else {
        panic!("expected all candidates to be rejected by max latency");
    };
    let codes = filtered
        .iter()
        .flat_map(|candidate| candidate.reasons.iter().map(|reason| reason.code.as_str()))
        .collect::<Vec<_>>();
    assert!(codes.contains(&"latency_unavailable"));
    assert!(codes.contains(&"latency_ceiling_exceeded"));
}
fn llm_registry(stocks: &[ProviderInventory], experimental: bool) -> ModelRegistry {
    let mut document = crate::model::llm_tests::openai_document();
    if experimental {
        document["models"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|model| model["id"] == "gpt-5.6-sol")
            .unwrap()["llm"]["stability"] = json!("experimental");
    }
    let catalog =
        crate::model::llm_tests::compile(vec![serde_json::from_value(document).unwrap()])
            .unwrap();
    let mut overlay = crate::model::llm_tests::gpt_overlay();
    let items = overlay
        .logical_tree
        .get_mut("llm.chat")
        .unwrap()
        .items
        .as_mut()
        .unwrap();
    for item in items.iter_mut() {
        item.weight = match item.name.as_str() {
            "pro" => 10.0,
            "max" => 1.0,
            "nano" => 100.0,
            _ => 0.1,
        };
    }
    let mut task = crate::model::llm_tests::definition("llm.chat");
    task.min_line.tool_call = true;
    ModelRegistry::build(
        &catalog,
        stocks,
        vec![task],
        RegistryLayers {
            factory: Some(&overlay),
            ..Default::default()
        },
    )
    .unwrap()
}

fn llm_route(
    registry: &ModelRegistry,
    experimental: bool,
    unavailable: &[&str],
) -> Result<RouteDecision, RoutingError> {
    let mut runtime: BTreeMap<_, _> = registry
        .model_views()
        .into_iter()
        .map(|model| (model.exact_model, state(false, 0.1, 100.0)))
        .collect();
    for exact in unavailable {
        runtime.get_mut(*exact).unwrap().enabled = false;
    }
    let mut request = request("llm.chat");
    request.api_type = ApiType::Llm;
    request.method = ApiType::Llm.typed_method().into();
    request.capability = ApiType::Llm.capability();
    request.allow_experimental = experimental;
    Router::new(registry, &engine(&RoutingPolicyPatch::default()), &runtime).route(&request)
}

#[test]
fn web_search_is_optional_and_respects_request_and_directory_disables() {
    let catalog = crate::model::llm_tests::compile(vec![serde_json::from_value(
        crate::model::llm_tests::openai_document(),
    )
    .unwrap()])
    .unwrap();
    let stocks = [crate::model::llm_tests::inventory(
        "openai",
        "gpt-5.4",
        "gpt-5.4",
        "openai",
        &["medium"],
    )];
    let overlay = crate::model::llm_tests::gpt_overlay();
    let policy = engine(&RoutingPolicyPatch::default());
    // A task offers search unless its disable line says otherwise
    // (the logical tree sets it from the task's `web_search` flag).
    for path in ["llm.chat", "llm.plan", "llm.research", "llm.chat.custom"] {
        for directory_disables in [false, true] {
            let mut definition = crate::model::llm_tests::definition(path);
            definition.disable_line.web_search = directory_disables;
            let mut overlay = overlay.clone();
            if path != "llm.chat" {
                let chat = overlay.logical_tree.remove("llm.chat").unwrap();
                overlay.logical_tree.insert(path.into(), chat);
            }
            let registry = ModelRegistry::build(
                &catalog,
                &stocks,
                vec![definition],
                RegistryLayers {
                    factory: Some(&overlay),
                    ..Default::default()
                },
            )
            .unwrap();
            let runtime: BTreeMap<_, _> = registry
                .model_views()
                .into_iter()
                .map(|model| (model.exact_model, state(false, 0.1, 100.0)))
                .collect();
            let router = Router::new(&registry, &policy, &runtime);
            for request_disables in [false, true] {
                let mut request = RoutingRequest::new(
                    "trace-search",
                    "request-search",
                    path,
                    ApiType::Llm,
                    request(path).caller,
                );
                request.disable.web_search = request_disables;
                let route = router.route(&request).unwrap();
                assert_eq!(
                    route
                        .selected
                        .enabled_capabilities
                        .iter()
                        .any(|feature| feature == "web_search"),
                    !directory_disables && !request_disables,
                    "{path}"
                );
                assert_eq!(
                    route
                        .selected
                        .disabled_capabilities
                        .iter()
                        .any(|feature| feature == "web_search"),
                    directory_disables || request_disables,
                    "{path}"
                );
                assert_eq!(
                    route.trace.disabled_capabilities,
                    route.selected.disabled_capabilities
                );
                request.requirements.web_search = true;
                assert_eq!(
                    router.route(&request).is_ok(),
                    !directory_disables && !request_disables,
                    "{path}"
                );
            }
            for model in [
                "llm.gpt-standard",
                "llm.gpt-5-4:medium",
                "gpt-5.4:reasoning-medium@openai",
            ] {
                let mut request = RoutingRequest::new(
                    "trace-search",
                    "request-search",
                    model,
                    ApiType::Llm,
                    request(model).caller,
                );
                let route = router.route(&request).unwrap();
                assert!(
                    !route
                        .selected
                        .enabled_capabilities
                        .iter()
                        .any(|feature| feature == "web_search"),
                    "{model}"
                );
                assert!(
                    route
                        .selected
                        .disabled_capabilities
                        .iter()
                        .any(|feature| feature == "web_search"),
                    "{model}"
                );
                request.requirements.web_search = true;
                let explicit = router.route(&request);
                assert_eq!(explicit.is_ok(), model.contains('@'), "{model}");
                if let Ok(route) = explicit {
                    assert!(route
                        .selected
                        .enabled_capabilities
                        .iter()
                        .any(|feature| feature == "web_search"));
                    assert!(!route
                        .trace
                        .disabled_capabilities
                        .iter()
                        .any(|feature| feature == "web_search"));
                }
                request.disable.web_search = true;
                assert!(router.route(&request).is_err(), "{model}");
            }
        }
    }
}

#[test]
fn local_only_vision_uses_the_default_minimum_without_an_app_override() {
    use crate::model::llm_tests::{builtin_catalog, inventory};

    let catalog = builtin_catalog();
    let path = "llm.vision";
    let limits = RoutePolicy {
        local_only: true,
        no_fallback: true,
        allowed_provider_instances: vec!["local".into()],
        ..Default::default()
    };
    let req = RoutingRequest::new("trace", "request", path, ApiType::Llm, request(path).caller);
    let layers = usecase::UsecaseLayers::default();
    for window in [16_384_u64, 32_768] {
        let mut local = inventory("qwen", "qwen3.5-4b", "qwen3.5-4b", "local", &["thinking"]);
        local.models[0]
            .capabilities
            .insert("max_context_tokens".into(), json!(window));
        let registry = crate::service::builtin_registry_for_test(&catalog, &[local]);
        let runtime = registry
            .model_views()
            .into_iter()
            .map(|model| (model.exact_model, state(true, 0.0, 1.0)))
            .collect();
        let policy =
            policy_engine_for_route(&registry, path, None, Some(&limits), OpenQuota).unwrap();
        let router = Router::new(&registry, &policy, &runtime);
        let result = usecase::resolve(&router, &layers, &req, true);
        if window == 16_384 {
            let error = result.unwrap_err();
            assert_eq!(
                error.context_shortfall(|_| true),
                Some(ContextShortfall {
                    required_context_tokens: 32_768,
                    available_context_tokens: Some(window),
                }),
                "{error}"
            );
        } else {
            let decision = result.unwrap().decision;
            assert_eq!(decision.selected.provider_instance_name, "local");
            assert!(decision.trace.fallback.is_none());
        }
    }
}

#[test]
fn local_context_diagnostics_require_an_otherwise_usable_instance() {
    use crate::model::llm_tests::{builtin_catalog, inventory};

    let catalog = builtin_catalog();
    let stock = |name: &str, vision: bool| {
        let mut stock = inventory("qwen", "qwen3.5-4b", "qwen3.5-4b", name, &["thinking"]);
        let caps = &mut stock.models[0].capabilities;
        caps.insert("max_context_tokens".into(), json!(16_384));
        caps.insert("vision".into(), json!(vision));
        stock
    };
    let stocks = [
        stock("remote", true),
        stock("blocked", true),
        stock("offline", true),
        stock("blind", false),
    ];
    let registry = crate::service::builtin_registry_for_test(&catalog, &stocks);
    let runtime = registry
        .model_views()
        .into_iter()
        .map(|model| {
            let mut runtime = state(model.provider_instance_name != "remote", 0.0, 1.0);
            runtime.enabled = model.provider_instance_name != "offline";
            (model.exact_model, runtime)
        })
        .collect();
    let path = "llm.vision";
    let limits = RoutePolicy {
        local_only: true,
        no_fallback: true,
        blocked_provider_instances: vec!["blocked".into()],
        ..Default::default()
    };
    let policy = policy_engine_for_route(&registry, path, None, Some(&limits), OpenQuota).unwrap();
    let router = Router::new(&registry, &policy, &runtime);
    let req = RoutingRequest::new("trace", "request", path, ApiType::Llm, request(path).caller);
    let error = usecase::resolve(&router, &Default::default(), &req, true).unwrap_err();
    assert!(!error.is_context_length_insufficient(), "{error}");
}

#[test]
fn qwen_context_limits_use_the_served_window_of_permitted_instances() {
    use crate::model::llm_tests::{builtin_catalog, inventory};

    let catalog = builtin_catalog();
    let stock = |instance: &str, window: u64| {
        let mut stock = inventory("qwen", "qwen3.5-4b", "qwen3.5-4b", instance, &["thinking"]);
        stock.models[0]
            .capabilities
            .insert("max_context_tokens".into(), json!(window));
        stock
    };
    let limits = RoutePolicy {
        local_only: true,
        no_fallback: true,
        allowed_provider_instances: vec!["local".into(), "remote".into()],
        ..Default::default()
    };
    for (path, window) in [("llm.vision", 32_768), ("llm.qwen-dense-4b", 16_384)] {
        let stocks = [
            stock("local", window),
            stock("other", window + 16),
            stock("remote", window + 32),
        ];
        let registry = crate::service::builtin_registry_for_test(&catalog, &stocks);
        let runtime = registry
            .model_views()
            .into_iter()
            .map(|model| {
                let local = model.provider_instance_name != "remote";
                (model.exact_model, state(local, 0.0, 1.0))
            })
            .collect();
        let policy =
            policy_engine_for_route(&registry, path, None, Some(&limits), OpenQuota).unwrap();
        let router = Router::new(&registry, &policy, &runtime);
        let layers = usecase::UsecaseLayers::default();
        let mut req =
            RoutingRequest::new("trace", "request", path, ApiType::Llm, request(path).caller);
        req.requirements.vision = true;
        req.requirements.json_schema = true;
        req.disable.web_search = true;
        req.disable.tool_call = true;
        req.requirements.min_context_tokens = Some(window);
        req.estimated_output_tokens = Some(64);
        for input in [128, window - 64] {
            req.estimated_input_tokens = Some(input);
            let route = usecase::resolve(&router, &layers, &req, true).unwrap();
            assert_eq!(route.decision.selected.provider_instance_name, "local");
            assert!(route.decision.trace.fallback.is_none());
        }
        for (min, input, required) in [
            (window + 1, None, window + 1),
            (window, Some(window), window + 64),
            (window + 2, Some(window), window + 64),
            (window, Some(u64::MAX), u64::MAX),
        ] {
            req.requirements.min_context_tokens = Some(min);
            req.estimated_input_tokens = input;
            req.estimated_output_tokens = input.map(|_| 64);
            let error = usecase::resolve(&router, &layers, &req, true).unwrap_err();
            assert_eq!(
                error.context_shortfall(|_| true),
                Some(ContextShortfall {
                    required_context_tokens: required,
                    available_context_tokens: Some(window),
                }),
                "{error}"
            );
        }
    }
}

#[test]
fn builtin_gpt_token_limits_preserve_priority_and_enforce_boundaries() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let policy = engine(&RoutingPolicyPatch::default());
    for (model, context) in [
        ("gpt-5.4", 1_050_000),
        ("gpt-5.5", 1_050_000),
        ("gpt-5.4-pro", 1_050_000),
        ("gpt-5.5-pro", 1_050_000),
        ("gpt-5.4-mini", 400_000),
        ("gpt-5.4-nano", 400_000),
        ("gpt-5.3-codex", 400_000),
    ] {
        let llm = catalog.llm_model("openai", model).unwrap();
        let effort = llm.semantics.effort.as_str();
        let stocks = [
            crate::model::llm_tests::inventory("openai", model, model, "openai", &[effort]),
            crate::model::llm_tests::inventory(
                "openai",
                model,
                &format!("openai/{model}"),
                "openrouter",
                &[effort],
            ),
            crate::model::llm_tests::inventory(
                "claude",
                "claude-sonnet-5",
                "claude-sonnet-5",
                "claude",
                &["high"],
            ),
        ];
        let overlay = AiccRouteOverlay {
            logical_tree: BTreeMap::from([(
                "llm.chat".into(),
                AiccLogicalNodeOverlay {
                    items: Some(
                        catalog
                            .model_drivers()
                            .flat_map(|driver| &driver.specs)
                            .filter(|spec| !spec.direct_only)
                            .map(|spec| {
                                LogicalItem::new(
                                    spec.id.clone(),
                                    format!("llm.{}", spec.id),
                                    if spec.id == llm.semantics.spec {
                                        2.2
                                    } else if spec.id == "claude-sonnet" {
                                        2.1
                                    } else {
                                        0.1
                                    },
                                )
                            })
                            .collect(),
                    ),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let registry = ModelRegistry::build(
            &catalog,
            &stocks,
            vec![crate::model::llm_tests::definition("llm.chat")],
            RegistryLayers {
                factory: Some(&overlay),
                ..Default::default()
            },
        )
        .unwrap();
        let runtime: BTreeMap<_, _> = registry
            .model_views()
            .into_iter()
            .map(|model| (model.exact_model, state(false, 0.1, 100.0)))
            .collect();
        let router = Router::new(&registry, &policy, &runtime);
        let mut request = RoutingRequest::new(
            "trace-token-limits",
            "request-token-limits",
            "llm.chat",
            ApiType::Llm,
            request("llm.chat").caller,
        );
        request.requirements.tool_call = true;
        request.estimated_input_tokens = Some(1_000);
        for output in [8_192, 128_000] {
            request.estimated_output_tokens = Some(output);
            let decision = router.route(&request).unwrap();
            assert_eq!(decision.selected.origin_model_id, model);
            assert!(decision.trace.ranked_candidates.iter().all(|candidate| {
                registry
                    .exact_model(&candidate.exact_model)
                    .is_some_and(|ranked| ranked.identity.origin_model_id == model)
            }));
        }
        // No window holds the request: the caller is told to shrink it.
        request.estimated_input_tokens = Some(u64::from(u32::MAX));
        let error = router.route(&request).unwrap_err();
        assert!(
            matches!(error, RoutingError::NoCandidate { .. })
                && error.is_context_length_insufficient(),
            "{error}"
        );
        request.estimated_input_tokens = Some(1_000);
        for instance in registry
            .model_views()
            .into_iter()
            .filter(|m| m.model_driver_id == "openai")
        {
            request.model = instance.exact_model;
            request.estimated_output_tokens = Some(128_000);
            assert!(router.route(&request).is_ok(), "{}", request.model);
            request.estimated_output_tokens = Some(128_001);
            // A shorter input does not fix an output budget over the limit.
            let error = router.route(&request).unwrap_err();
            assert!(!error.is_context_length_insufficient(), "{error}");
            request.estimated_output_tokens = Some(8_192);
            request.estimated_input_tokens = Some(context - 8_192);
            assert!(router.route(&request).is_ok(), "{}", request.model);
            request.estimated_input_tokens = Some(context - 8_192 + 1);
            let error = router.route(&request).unwrap_err();
            assert!(
                matches!(error, RoutingError::ExactModelUnavailable { .. })
                    && error.is_context_length_insufficient(),
                "{error}"
            );
            request.estimated_input_tokens = Some(1_000);
        }
    }
}

#[test]
fn llm_lower_weights_are_tried_only_when_higher_groups_are_disabled() {
    let old =
        crate::model::llm_tests::inventory("openai", "gpt-5.5-pro", "old", "old", &["high"]);
    let new =
        crate::model::llm_tests::inventory("openai", "gpt-5.6-sol", "new", "new", &["high"]);
    let duplicate = crate::model::llm_tests::inventory(
        "openai",
        "gpt-5.6-sol",
        "other",
        "other",
        &["high"],
    );
    let lower =
        crate::model::llm_tests::inventory("openai", "gpt-6-astra", "six", "six", &["high"]);
    let registry = llm_registry(&[old.clone(), new.clone(), duplicate, lower.clone()], false);
    let decision = llm_route(&registry, false, &[]).unwrap();
    assert_eq!(decision.selected.origin_model_id, "gpt-5.6-sol");
    assert_eq!(
        decision
            .trace
            .ranked_candidates
            .iter()
            .skip(1)
            .map(|candidate| registry
                .exact_model(&candidate.exact_model)
                .unwrap()
                .identity
                .origin_model_id
                .as_str())
            .collect::<Vec<_>>(),
        ["gpt-5.6-sol"]
    );
    let decision = llm_route(
        &registry,
        false,
        &["new:reasoning-high@new", "other:reasoning-high@other"],
    )
    .unwrap();
    assert_eq!(decision.selected.origin_model_id, "gpt-5.5-pro");
    let decision = llm_route(
        &registry,
        false,
        &[
            "new:reasoning-high@new",
            "other:reasoning-high@other",
            "old:reasoning-high@old",
        ],
    )
    .unwrap();
    assert_eq!(decision.selected.origin_model_id, "gpt-6-astra");
    let mut incapable = new;
    incapable.models[0].capabilities.remove("tool_call");
    let registry = llm_registry(&[old, incapable, lower], false);
    assert_eq!(
        llm_route(&registry, false, &[])
            .unwrap()
            .selected
            .origin_model_id,
        "gpt-5.5-pro"
    );
}

#[test]
fn llm_stability_is_admission_only() {
    let old =
        crate::model::llm_tests::inventory("openai", "gpt-5.5-pro", "old", "old", &["high"]);
    let new =
        crate::model::llm_tests::inventory("openai", "gpt-5.6-sol", "new", "new", &["high"]);
    let registry = llm_registry(&[old, new.clone()], true);
    assert_eq!(
        llm_route(&registry, true, &[])
            .unwrap()
            .selected
            .origin_model_id,
        "gpt-5.6-sol"
    );
    assert_eq!(
        llm_route(&registry, false, &[])
            .unwrap()
            .selected
            .origin_model_id,
        "gpt-5.5-pro"
    );
    let registry = llm_registry(&[new], true);
    assert!(matches!(
        llm_route(&registry, false, &[]),
        Err(RoutingError::NoCandidate { .. })
    ));
    assert_eq!(
        llm_route(&registry, true, &[])
            .unwrap()
            .selected
            .exact_model,
        "new:reasoning-high@new"
    );
}
#[test]
fn fallback_llm_serves_uncovered_llm_usecases_only_when_enabled() {
    let stock = |driver: &str, origin: &str, name: &str, effort: &str| {
        crate::model::llm_tests::inventory(driver, origin, name, name, &[effort])
    };
    let cheap = [
        stock("openai", "gpt-6-luna", "luna", "none"),
        stock("claude", "claude-haiku-5-5", "haiku", "medium"),
        stock("gemini", "gemini-3.5-flash-lite", "lite", "high"),
    ];
    let build = |stocks: &[ProviderInventory]| {
        crate::service::builtin_registry_for_test(
            &crate::model::llm_tests::builtin_catalog(),
            stocks,
        )
    };
    let runtime_for = |registry: &ModelRegistry, disabled: &[&str]| {
        registry
            .model_views()
            .into_iter()
            .map(|model| {
                let mut runtime = state(false, 0.0, 100.0);
                runtime.estimated_cost = match model.provider_instance_name.as_str() {
                    "luna" => Some(Money::new(0.2, "USD")),
                    "haiku" => Some(Money::new(0.1, "USD")),
                    "standard" => Some(Money::new(0.01, "USD")),
                    _ => None,
                };
                runtime.enabled = !disabled.contains(&model.provider_instance_name.as_str());
                (model.exact_model, runtime)
            })
            .collect::<BTreeMap<_, _>>()
    };
    let policy = engine(&RoutingPolicyPatch::default());
    let llm_request = |path: &str| {
        let mut request = request(path);
        request.api_type = ApiType::Llm;
        request.method = ApiType::Llm.typed_method().into();
        request.capability = ApiType::Llm.capability();
        request
    };
    let names = |decision: &RouteDecision| {
        decision
            .trace
            .ranked_candidates
            .iter()
            .map(|candidate| candidate.provider_instance_name.clone())
            .collect::<Vec<_>>()
    };

    let mut stocks = cheap.to_vec();
    stocks.push(stock("openai", "gpt-5.5", "standard", "medium"));
    let registry = build(&stocks);
    let runtime = runtime_for(&registry, &[]);
    let direct = Router::new(&registry, &policy, &runtime)
        .route(&llm_request("llm.fallback"))
        .unwrap();
    assert_eq!(names(&direct), ["luna", "haiku", "lite"]);
    assert_eq!(direct.trace.scheduler_profile, "balanced");
    assert!(direct.trace.fallback.is_none());
    let cheap_down = runtime_for(&registry, &["luna", "haiku", "lite"]);
    assert_eq!(
        names(
            &Router::new(&registry, &policy, &cheap_down)
                .route(&llm_request("llm.fallback"))
                .unwrap()
        ),
        ["standard"]
    );

    // Small models only: llm.plan has no model of its own.
    let registry = build(&cheap);
    let runtime = runtime_for(&registry, &[]);
    let router = Router::new(&registry, &policy, &runtime);
    assert!(matches!(
        router.route(&llm_request("llm.plan")),
        Err(RoutingError::NoCandidate { .. })
    ));
    let off = usecase::UsecaseLayers::default();
    assert!(usecase::resolve(&router, &off, &llm_request("llm.plan"), true).is_err());
    let on = usecase::UsecaseLayers {
        layers: vec![(
            usecase::LayerId::Zone,
            BTreeMap::from([(
                "llm.fallback".to_string(),
                buckyos_api::AiccUsecaseRoute {
                    enabled: Some(true),
                    ..Default::default()
                },
            )]),
        )],
        ..Default::default()
    };
    let plan = usecase::resolve(&router, &on, &llm_request("llm.plan"), true).unwrap();
    assert!(plan.coverage);
    assert_eq!(names(&plan.decision), ["luna", "haiku", "lite"]);
    let fallback = plan.decision.trace.fallback.clone().unwrap();
    assert_eq!(fallback.kind, buckyos_api::RouteFallbackKind::Coverage);
    assert_eq!(fallback.from, "llm.plan");
    assert_eq!(fallback.to, "llm.fallback");
    assert_eq!(plan.decision.trace.requested_model, "llm.plan");
    // Not for a non-LLM usecase, and not when every small model is down:
    // a Provider failure never reaches the fallback LLM.
    let all_down = runtime_for(&registry, &["luna", "haiku", "lite"]);
    let router = Router::new(&registry, &policy, &all_down);
    assert!(usecase::resolve(&router, &on, &llm_request("llm.plan"), true).is_err());
    let unknown_only = runtime_for(&registry, &["luna", "haiku"]);
    let router = Router::new(&registry, &policy, &unknown_only);
    let unknown = router.route(&llm_request("llm.fallback")).unwrap();
    assert_eq!(names(&unknown), ["lite"]);
    assert!(unknown.selected.estimated_cost.is_none());
    assert!(unknown
        .trace
        .warnings
        .iter()
        .any(|warning| warning.contains("no verified cost estimate")));
}

#[test]
fn same_family_instances_are_ranked_without_price_or_latency() {
    let inventories = [
        crate::model::llm_tests::inventory("openai", "gpt-5.6-sol", "cn", "cn", &["high"]),
        crate::model::llm_tests::inventory("openai", "gpt-5.6-sol", "us", "us", &["high"]),
    ];
    let registry = llm_registry(&inventories, false);
    let mut runtime: BTreeMap<_, _> = registry
        .model_views()
        .into_iter()
        .map(|m| {
            let cn = m.provider_instance_name == "cn";
            let mut state = state(false, 0.1, if cn { 1000.0 } else { 1.0 });
            state.estimated_cost = Some(if cn {
                Money::new(0.5, "CNY")
            } else {
                Money::new(0.1, "USD")
            });
            (m.exact_model, state)
        })
        .collect();
    let mut request = request("llm.chat");
    request.api_type = ApiType::Llm;
    request.method = ApiType::Llm.typed_method().into();
    request.capability = ApiType::Llm.capability();
    let policy = engine(&RoutingPolicyPatch::default());
    let route = Router::new(&registry, &policy, &runtime)
        .route(&request)
        .unwrap();
    assert_eq!(route.selected.provider_instance_name, "cn");
    runtime
        .get_mut("cn:reasoning-high@cn")
        .unwrap()
        .estimated_cost = None;
    // Neither a price in another currency, an unknown price nor the
    // lower latency of `us` moves the route: the instances keep their
    // default order.
    assert_eq!(
        Router::new(&registry, &policy, &runtime)
            .route(&request)
            .unwrap()
            .selected
            .provider_instance_name,
        "cn"
    );
}
include!("decision_tests.rs");
