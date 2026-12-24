use super::*;
use crate::catalog::{
    CatalogBuildOptions, CatalogDocuments, CatalogSnapshot, ModelDriverCatalog, Pricing,
    PricingTierStep, PricingTiers, TierDimension, TierMode,
};
use crate::model::{
    InventoryModel, LogicalModelDefinition, ModelRegistry, MountMode, ProviderInventory,
    RegistryLayers,
};
use crate::routing::policy::{
    CallerIdentity, CredentialScope, EffectiveRoutingPolicy, PolicyEngine, ProviderPrivacy,
    ProviderTrustLevel, ProviderTrustView, ProviderType, QuotaLookup, QuotaSnapshot,
    QuotaSourceError,
};
use crate::routing::CandidateRuntimeState;
use buckyos_api::{
    AiccLogicalNodeOverlay, AiccPolicyConfig, AiccRouteOverlay, AiccSchedulerProfile,
    AiccUsecaseRoute, ApiType, LockedValue, LogicalItem, ModelDisable, ModelRequirement, Money,
    QuotaState,
};
use serde_json::json;
use std::collections::BTreeMap;

const USECASE: &str = "image.txt2img";

#[derive(Clone)]
struct OpenQuota;

impl QuotaSource for OpenQuota {
    fn query(&self, _lookup: &QuotaLookup) -> Result<QuotaSnapshot, QuotaSourceError> {
        Ok(QuotaSnapshot {
            state: Some(QuotaState::Normal),
            remaining_request_units: None,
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
            "match": {"origin_model_id": ["flux", "sd", "mj"]},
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

/// `models` are `(origin_model_id)` on one Provider instance.
fn inventory(instance: &str, models: &[&str]) -> ProviderInventory {
    ProviderInventory {
        provider_instance_name: instance.into(),
        provider_profile_id: "profile".into(),
        protocol_adapter_id: "adapter".into(),
        inventory_revision: format!("rev-{instance}"),
        models: models
            .iter()
            .map(|id| InventoryModel {
                protocol_adapter_id: "adapter".into(),
                provider_model_id: (*id).into(),
                model_driver_id: "driver".into(),
                origin_model_id: (*id).into(),
                api_types: vec![ApiType::ImageTextToImage],
                logical_mounts: Vec::new(),
                variants: Vec::new(),
                capabilities: BTreeMap::new(),
                canonical_fields: BTreeMap::new(),
                attributes: BTreeMap::new(),
                operations: BTreeMap::from([("image.txt2img".into(), "images.generate".into())]),
            })
            .collect(),
    }
}

/// `image.txt2img` lists `items` (name, exact model, weight).
fn registry(inventories: &[ProviderInventory], items: &[(&str, &str, f64)]) -> ModelRegistry {
    let factory = AiccRouteOverlay {
        logical_tree: BTreeMap::from([(
            USECASE.to_string(),
            AiccLogicalNodeOverlay {
                items: Some(
                    items
                        .iter()
                        .map(|(name, target, weight)| LogicalItem::new(*name, *target, *weight))
                        .collect(),
                ),
                ..AiccLogicalNodeOverlay::default()
            },
        )]),
        ..AiccRouteOverlay::default()
    };
    ModelRegistry::build(
        &catalog(),
        inventories,
        vec![LogicalModelDefinition {
            path: USECASE.into(),
            api_type: ApiType::ImageTextToImage,
            min_line: ModelRequirement::default(),
            disable_line: ModelDisable::default(),
            default_options: BTreeMap::new(),
            mount_mode: MountMode::Manual,
            scheduler_profile: AiccSchedulerProfile::Balanced,
            route_policy: AiccPolicyConfig::default(),
            user_visible_tier: None,
            usecase: true,
            fallback_llm: false,
            essential: false,
        }],
        RegistryLayers {
            factory: Some(&factory),
            system: None,
        },
    )
    .unwrap()
}

fn state(enabled: bool) -> CandidateRuntimeState {
    CandidateRuntimeState {
        enabled,
        credential_available: true,
        provider_privacy: ProviderPrivacy::PublicCloud,
        trust: Some(ProviderTrustView {
            provider_type: ProviderType::CloudApi,
            provider_type_revision: "rev".into(),
            asserted_at_ms: 1,
            trust_level: ProviderTrustLevel::Verified,
        }),
        credential_scope: CredentialScope::Tenant {
            tenant_id: "tenant".into(),
        },
        estimated_cost: None,
        p95_latency_ms: None,
        cache_hit_probability: None,
    }
}

fn runtime(registry: &ModelRegistry, disabled: &[&str]) -> BTreeMap<String, CandidateRuntimeState> {
    registry
        .model_views()
        .into_iter()
        .map(|model| {
            let enabled = !disabled.contains(&model.exact_model.as_str());
            (model.exact_model, state(enabled))
        })
        .collect()
}

fn engine() -> PolicyEngine<OpenQuota> {
    PolicyEngine::new(EffectiveRoutingPolicy::default(), OpenQuota).unwrap()
}

fn request() -> RoutingRequest {
    RoutingRequest::new(
        "trace",
        "request",
        USECASE,
        ApiType::ImageTextToImage,
        CallerIdentity {
            tenant_id: "tenant".into(),
            user_id: "user".into(),
            app_id: None,
        },
    )
}

fn route(
    model: Option<LockedValue<String>>,
    policy: Option<LockedValue<OnUnavailable>>,
) -> AiccUsecaseRoute {
    AiccUsecaseRoute {
        model,
        on_unavailable: policy,
        enabled: None,
    }
}

fn layers(entries: Vec<(LayerId, AiccUsecaseRoute)>) -> UsecaseLayers {
    UsecaseLayers {
        layers: entries
            .into_iter()
            .map(|(layer, route)| (layer, BTreeMap::from([(USECASE.to_string(), route)])))
            .collect(),
        ..UsecaseLayers::default()
    }
}

fn per_unit(amount: f64, currency: &str) -> Pricing {
    serde_json::from_value(json!({"currency": currency, "unit": "image", "amount": amount}))
        .unwrap()
}

#[test]
fn higher_layers_win_cell_by_cell_and_zone_locks_hold() {
    let layers = layers(vec![
        (
            LayerId::Zone,
            route(
                Some(LockedValue::new("flux@a".into())),
                Some(LockedValue::locked(OnUnavailable::SameModel)),
            ),
        ),
        (
            LayerId::User,
            route(
                Some(LockedValue::new("sd@b".into())),
                Some(LockedValue::new(OnUnavailable::NextModel)),
            ),
        ),
        (
            LayerId::Group("g1".into()),
            route(None, Some(LockedValue::new(OnUnavailable::NotPricier))),
        ),
    ]);
    let cells = layers.cells(USECASE);
    assert_eq!(
        cells.models,
        vec![
            ModelChoice {
                layer: "user".into(),
                model: "sd@b".into()
            },
            ModelChoice {
                layer: "zone".into(),
                model: "flux@a".into()
            },
        ]
    );
    assert!(!cells.model_locked);
    assert_eq!(cells.on_unavailable, OnUnavailable::SameModel);
    assert_eq!(cells.on_unavailable_source, "zone");
    assert!(cells.on_unavailable_locked);

    let locked = self::layers(vec![
        (
            LayerId::Zone,
            route(Some(LockedValue::locked("flux@a".into())), None),
        ),
        (
            LayerId::User,
            route(Some(LockedValue::new("sd@b".into())), None),
        ),
    ]);
    let cells = locked.cells(USECASE);
    assert!(cells.model_locked);
    assert_eq!(cells.models.len(), 1);
    assert_eq!(cells.models[0].model, "flux@a");

    // A `locked` written in a user layer means nothing.
    let user_lock = self::layers(vec![
        (
            LayerId::User,
            route(Some(LockedValue::locked("sd@b".into())), None),
        ),
        (
            LayerId::Group("g".into()),
            route(Some(LockedValue::new("mj@c".into())), None),
        ),
    ]);
    assert_eq!(user_lock.cells(USECASE).models[0].model, "mj@c");
    assert_eq!(user_lock.cells(USECASE).on_unavailable, OnUnavailable::None);
    assert_eq!(user_lock.cells(USECASE).on_unavailable_source, "default");
}

#[test]
fn a_chosen_model_routes_and_an_unusable_one_follows_the_next_layer() {
    let registry = registry(
        &[inventory("a", &["flux"]), inventory("b", &["sd"])],
        &[("flux", "flux@a", 2.0), ("sd", "sd@b", 1.0)],
    );
    let policy = engine();
    let all = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &all);
    let default = resolve(&router, &UsecaseLayers::default(), &request(), true).unwrap();
    assert_eq!(default.decision.selected.exact_model, "flux@a");
    assert_eq!(
        default
            .decision
            .trace
            .usecase
            .as_ref()
            .unwrap()
            .usecase_source,
        "default"
    );

    let table = layers(vec![
        (
            LayerId::Zone,
            route(Some(LockedValue::new("sd@b".into())), None),
        ),
        (
            LayerId::User,
            route(Some(LockedValue::new("missing@nowhere".into())), None),
        ),
    ]);
    let chosen = resolve(&router, &table, &request(), true).unwrap();
    assert_eq!(chosen.decision.selected.exact_model, "sd@b");
    let trace = chosen.decision.trace.usecase.as_ref().unwrap();
    assert_eq!(trace.usecase_source, "zone");
    assert_eq!(trace.skipped_models[0].from, "missing@nowhere");
    assert_eq!(trace.skipped_models[0].reason, "model_missing");
    assert_eq!(chosen.decision.trace.requested_model, USECASE);

    // Not usable by this caller (hidden or disabled): the default decides.
    let hidden = runtime(&registry, &["sd@b"]);
    let router = Router::new(&registry, &policy, &hidden);
    let fallback = resolve(&router, &table, &request(), true).unwrap();
    assert_eq!(fallback.decision.selected.exact_model, "flux@a");
    assert_eq!(
        fallback
            .decision
            .trace
            .usecase
            .as_ref()
            .unwrap()
            .usecase_source,
        "default"
    );
}

#[test]
fn the_trace_names_the_layer_kind_that_chose_the_model() {
    let registry = registry(
        &[
            inventory("a", &["flux"]),
            inventory("b", &["sd"]),
            inventory("c", &["mj"]),
        ],
        &[("flux", "flux@a", 3.0), ("sd", "sd@b", 2.0), ("mj", "mj@c", 1.0)],
    );
    let policy = engine();
    let all = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &all);
    let chosen = |model: Option<&str>| route(model.map(|model| LockedValue::new(model.into())), None);
    // zone < assigned user group < user < App group < the request's group.
    let table = |session: Option<&str>, app: bool| {
        let mut entries = vec![
            (LayerId::Zone, chosen(Some("flux@a"))),
            (LayerId::Group("assigned".into()), chosen(Some("sd@b"))),
            (LayerId::User, chosen(None)),
        ];
        if app {
            entries.push((LayerId::Group("app".into()), chosen(Some("mj@c"))));
        }
        if let Some(model) = session {
            entries.push((LayerId::Group("session".into()), chosen(Some(model))));
        }
        let mut table = layers(entries);
        table.app_group = app.then(|| "app".into());
        table.session_group = session.map(|_| "session".into());
        table
    };
    let hit = |layers: &UsecaseLayers| {
        let route = resolve(&router, layers, &request(), true).unwrap();
        let trace = route.decision.trace.usecase.unwrap();
        (
            route.decision.selected.exact_model,
            trace.layer(),
            trace.route_group_ignored,
        )
    };

    assert_eq!(
        hit(&table(Some("flux@a"), true)),
        ("flux@a".into(), RouteUsecaseLayer::RouteGroup, false)
    );
    // The request's group sets nothing for this usecase, or its model cannot
    // be used: the layers below decide, and the trace says which.
    let mut silent = table(Some("flux@a"), true);
    silent.layers.last_mut().unwrap().1 = BTreeMap::new();
    assert_eq!(
        hit(&silent),
        ("mj@c".into(), RouteUsecaseLayer::AppGroup, false)
    );
    assert_eq!(
        hit(&table(Some("missing@nowhere"), true)),
        ("mj@c".into(), RouteUsecaseLayer::AppGroup, false)
    );
    assert_eq!(
        hit(&table(None, false)),
        ("sd@b".into(), RouteUsecaseLayer::UserGroup, false)
    );
    // A group that is not the caller's routes as if none was named.
    let mut ignored = table(None, true);
    ignored.route_group_ignored = true;
    assert_eq!(
        hit(&ignored),
        ("mj@c".into(), RouteUsecaseLayer::AppGroup, true)
    );
    // The App's own group named again by the request: the request's group.
    let mut same = layers(vec![(LayerId::Group("g".into()), chosen(Some("sd@b")))]);
    same.app_group = Some("g".into());
    same.session_group = Some("g".into());
    assert_eq!(hit(&same).1, RouteUsecaseLayer::RouteGroup);

    let user = layers(vec![(LayerId::User, chosen(Some("sd@b")))]);
    assert_eq!(hit(&user).1, RouteUsecaseLayer::User);
    let zone = layers(vec![(LayerId::Zone, chosen(Some("sd@b")))]);
    assert_eq!(hit(&zone).1, RouteUsecaseLayer::Zone);
    assert_eq!(
        hit(&UsecaseLayers::default()),
        ("flux@a".into(), RouteUsecaseLayer::Default, false)
    );
}

#[test]
fn the_default_route_ignores_observed_failures_and_is_stable() {
    let registry = registry(
        &[inventory("a", &["flux"]), inventory("b", &["flux"])],
        &[("a", "flux@a", 1.0), ("b", "flux@b", 1.0)],
    );
    let policy = engine();
    let mut states = runtime(&registry, &[]);
    // Latency observations are not a routing input without `max_latency_ms`.
    states.get_mut("flux@a").unwrap().p95_latency_ms = Some(120_000.0);
    let router = Router::new(&registry, &policy, &states);
    let first = resolve(&router, &UsecaseLayers::default(), &request(), true).unwrap();
    for _ in 0..10 {
        let again = resolve(&router, &UsecaseLayers::default(), &request(), true).unwrap();
        assert_eq!(
            again.decision.selected.exact_model,
            first.decision.selected.exact_model
        );
    }
}

fn search<'a>(
    price_of: &'a dyn Fn(&str) -> Option<Pricing>,
    order: &'a [String],
    faulty: &'a BTreeSet<String>,
) -> FallbackSearch<'a> {
    FallbackSearch {
        price_of,
        provider_order: order,
        faulty,
    }
}

#[test]
fn same_model_moves_to_another_provider_by_configuration_order() {
    let registry = registry(
        &[
            inventory("a", &["flux"]),
            inventory("b", &["flux", "sd"]),
            inventory("c", &["flux"]),
        ],
        &[("flux", "flux@a", 2.0), ("sd", "sd@b", 1.0)],
    );
    let policy = engine();
    let states = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &states);
    let table = layers(vec![(
        LayerId::User,
        route(None, Some(LockedValue::new(OnUnavailable::SameModel))),
    )]);
    let primary = resolve(&router, &table, &request(), true).unwrap();
    assert_eq!(primary.on_unavailable, OnUnavailable::SameModel);
    let none = |_: &str| None;
    let order = vec!["c".to_string(), "a".to_string(), "b".to_string()];
    let faulty = BTreeSet::new();
    let backup = unavailable_fallback(
        &router,
        &table,
        &request(),
        false,
        &primary.decision.selected,
        OnUnavailable::SameModel,
        &search(&none, &order, &faulty),
    )
    .unwrap()
    .unwrap();
    assert_eq!(backup.selected.exact_model, "flux@c");
    let switch = backup.trace.fallback.unwrap();
    assert_eq!(switch.kind, buckyos_api::RouteFallbackKind::Unavailable);
    assert_eq!(switch.from, "flux@a");
    assert_eq!(switch.to, "flux@c");
    // A Provider marked faulty is never a backup.
    let faulty = BTreeSet::from(["c".to_string()]);
    let backup = unavailable_fallback(
        &router,
        &table,
        &request(),
        false,
        &primary.decision.selected,
        OnUnavailable::SameModel,
        &search(&none, &order, &faulty),
    )
    .unwrap()
    .unwrap();
    assert_eq!(backup.selected.exact_model, "flux@b");
}

#[test]
fn a_single_provider_has_no_backup_under_any_policy() {
    let registry = registry(
        &[inventory("only", &["flux", "sd"])],
        &[("flux", "flux@only", 2.0), ("sd", "sd@only", 1.0)],
    );
    let policy = engine();
    let states = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &states);
    let primary = resolve(&router, &UsecaseLayers::default(), &request(), true).unwrap();
    let price = |_: &str| Some(per_unit(0.01, "USD"));
    let order = vec!["only".to_string()];
    let faulty = BTreeSet::new();
    for policy in [
        OnUnavailable::None,
        OnUnavailable::SameModel,
        OnUnavailable::NotPricier,
        OnUnavailable::NextModel,
    ] {
        assert!(unavailable_fallback(
            &router,
            &UsecaseLayers::default(),
            &request(),
            false,
            &primary.decision.selected,
            policy,
            &search(&price, &order, &faulty),
        )
        .unwrap()
        .is_none());
    }
}

#[test]
fn next_model_and_not_pricier_route_again_without_the_failed_provider() {
    let registry = registry(
        &[
            inventory("a", &["flux"]),
            inventory("b", &["sd"]),
            inventory("c", &["mj"]),
        ],
        &[
            ("flux", "flux@a", 3.0),
            ("sd", "sd@b", 2.0),
            ("mj", "mj@c", 1.0),
        ],
    );
    let policy = engine();
    let states = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &states);
    let primary = resolve(&router, &UsecaseLayers::default(), &request(), true).unwrap();
    assert_eq!(primary.decision.selected.exact_model, "flux@a");
    let order = vec!["a".to_string(), "b".to_string(), "c".to_string()];
    let faulty = BTreeSet::new();
    let run = |prices: &dyn Fn(&str) -> Option<Pricing>, policy| {
        unavailable_fallback(
            &router,
            &UsecaseLayers::default(),
            &request(),
            false,
            &primary.decision.selected,
            policy,
            &search(prices, &order, &faulty),
        )
        .unwrap()
        .map(|decision| decision.selected.exact_model)
    };
    let prices = |exact: &str| match exact {
        "flux@a" => Some(per_unit(0.04, "USD")),
        "sd@b" => Some(per_unit(0.05, "USD")),
        "mj@c" => Some(per_unit(0.03, "USD")),
        _ => None,
    };
    assert_eq!(
        run(&prices, OnUnavailable::NextModel).as_deref(),
        Some("sd@b")
    );
    // sd costs more, so not_pricier keeps looking and finds mj.
    assert_eq!(
        run(&prices, OnUnavailable::NotPricier).as_deref(),
        Some("mj@c")
    );
    // An unknown price is never "not pricier".
    let unknown = |exact: &str| match exact {
        "flux@a" => Some(per_unit(0.04, "USD")),
        "sd@b" => None,
        "mj@c" => None,
        _ => None,
    };
    assert_eq!(run(&unknown, OnUnavailable::NotPricier), None);
    // Never converted between currencies: a cheaper-looking CNY price is not
    // proof against a USD one.
    let converted = |exact: &str| match exact {
        "flux@a" => Some(per_unit(0.04, "USD")),
        "sd@b" => Some(per_unit(0.01, "CNY")),
        _ => None,
    };
    assert_eq!(run(&converted, OnUnavailable::NotPricier), None);
    // Another currency: not proof.
    let foreign = |exact: &str| match exact {
        "flux@a" => Some(per_unit(0.04, "USD")),
        "sd@b" => Some(per_unit(0.01, "EUR")),
        "mj@c" => Some(per_unit(0.01, "EUR")),
        _ => None,
    };
    assert_eq!(run(&foreign, OnUnavailable::NotPricier), None);
    // The original has no known price: nothing can be shown not pricier.
    let original_unknown = |exact: &str| match exact {
        "flux@a" => None,
        _ => Some(per_unit(0.0, "USD")),
    };
    assert_eq!(run(&original_unknown, OnUnavailable::NotPricier), None);
}

#[test]
fn price_comparison_uses_every_dimension_and_the_worst_tier() {
    let tokens = |input: f64, output: f64| -> Pricing {
        serde_json::from_value(
            json!({"currency": "USD", "input_token": input, "output_token": output}),
        )
        .unwrap()
    };
    let original = tokens(2e-6, 8e-6);
    assert!(crate::policy::pricing::not_pricier(
        &tokens(1e-6, 8e-6),
        &original));
    assert!(!crate::policy::pricing::not_pricier(
        &tokens(1e-6, 9e-6),
        &original));
    // A dimension the original does not bill: not comparable.
    let mut cached = tokens(1e-6, 1e-6);
    cached.cache_input_token = Some(1e-7);
    assert!(!crate::policy::pricing::not_pricier(
        &cached, &original));
    // Tiered prices compare the candidate's highest step with the original's lowest.
    let mut tiered = tokens(1e-6, 4e-6);
    tiered.tiers = Some(PricingTiers {
        dimension: TierDimension::InputTokens,
        mode: TierMode::Volume,
        steps: vec![
            PricingTierStep {
                up_to: Some(200_000),
                input_token: Some(1e-6),
                output_token: Some(4e-6),
                ..serde_json::from_value(json!({})).unwrap()
            },
            PricingTierStep {
                up_to: None,
                input_token: Some(3e-6),
                output_token: Some(12e-6),
                ..serde_json::from_value(json!({})).unwrap()
            },
        ],
    });
    assert!(!crate::policy::pricing::not_pricier(
        &tiered, &original));
    assert!(!crate::policy::pricing::not_pricier(
        &original, &tiered));
    assert!(crate::policy::pricing::not_pricier(
        &tokens(1e-6, 4e-6),
        &tiered
    ));
    // Prices in different currencies are never compared.
    let mut cny = tokens(1e-7, 1e-7);
    cny.currency = "CNY".into();
    assert!(!crate::policy::pricing::not_pricier(&cny, &original));
    let _ = Money::new(0.0, "USD");
}

#[test]
fn vision_survives_exact_selection_coverage_and_provider_failover() {
    use crate::model::llm_tests::{builtin_catalog, inventory};
    use crate::service::builtin_registry_for_test;

    let catalog = builtin_catalog();
    let pro = inventory(
        "deepseek",
        "deepseek-v4-pro",
        "deepseek-v4-pro",
        "a",
        &["high"],
    );
    let flash = inventory(
        "deepseek",
        "deepseek-v4.1-flash-20261214",
        "deepseek-flash",
        "b",
        &["high"],
    );
    let pro_exact = "deepseek-v4-pro:reasoning-high@a";
    let flash_exact = "deepseek-flash:reasoning-high@b";
    let mut table = UsecaseLayers::default();
    table.layers.push((
        LayerId::Zone,
        BTreeMap::from([
            (
                AICC_FALLBACK_LLM.into(),
                AiccUsecaseRoute {
                    enabled: Some(true),
                    ..Default::default()
                },
            ),
            (
                "llm.plan".into(),
                route(Some(LockedValue::new(pro_exact.into())), None),
            ),
        ]),
    ));
    let policy = engine();
    let only_pro = builtin_registry_for_test(&catalog, std::slice::from_ref(&pro));
    let states = runtime(&only_pro, &[]);
    let router = Router::new(&only_pro, &policy, &states);
    let mut req = RoutingRequest::new("trace", "req", "llm.chat", ApiType::Llm, request().caller);
    assert!(resolve(&router, &table, &req, true).unwrap().coverage);
    req.requirements.vision = true;
    assert!(resolve(&router, &table, &req, true).is_err());
    req.model = pro_exact.into();
    assert!(matches!(
        router.route(&req),
        Err(RoutingError::ExactModelUnavailable { .. })
    ));

    let registry = builtin_registry_for_test(&catalog, &[pro, flash]);
    let states = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &states);
    req.model = "llm.plan".into();
    let primary = resolve(&router, &table, &req, true).unwrap();
    assert_eq!(primary.decision.selected.exact_model, flash_exact);
    assert_eq!(
        primary.decision.trace.usecase.unwrap().skipped_models[0].reason,
        "required_feature_missing"
    );
    let backup = unavailable_fallback(
        &router,
        &table,
        &req,
        false,
        &primary.decision.selected,
        OnUnavailable::NextModel,
        &search(&|_| None, &[], &BTreeSet::new()),
    )
    .unwrap();
    assert!(backup.is_none());
    req.model = "llm.swift".into();
    let coverage = resolve(&router, &table, &req, true).unwrap();
    assert!(coverage.coverage);
    assert_eq!(coverage.decision.selected.exact_model, flash_exact);
    req.disable.vision = true;
    assert!(resolve(&router, &table, &req, true).is_err());
}

#[test]
fn the_fallback_llm_only_covers_llm_usecases_and_follows_its_own_row() {
    let layers = UsecaseLayers {
        layers: vec![(
            LayerId::Zone,
            BTreeMap::from([(
                AICC_FALLBACK_LLM.to_string(),
                AiccUsecaseRoute {
                    enabled: Some(true),
                    on_unavailable: Some(LockedValue::new(OnUnavailable::NextModel)),
                    ..Default::default()
                },
            )]),
        )],
        ..UsecaseLayers::default()
    };
    assert!(layers.fallback_llm_enabled());
    assert_eq!(
        layers.cells(AICC_FALLBACK_LLM).on_unavailable,
        OnUnavailable::NextModel
    );
    // image.txt2img is not an LLM usecase: no model means no route.
    let registry = registry(&[inventory("a", &["flux"])], &[]);
    let policy = engine();
    let states = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &states);
    assert!(resolve(&router, &layers, &request(), true).is_err());
    assert!(!UsecaseLayers::default().fallback_llm_enabled());
    // The logical tree says which paths are usecases and which of them
    // the fallback LLM serves.
    assert!(registry.is_usecase(USECASE) && !registry.fallback_llm_serves(USECASE));
    assert!(!registry.is_usecase("image.txt2img.flux") && !registry.is_usecase(AICC_FALLBACK_LLM));
}

/// A Provider running on a node of the Zone.
fn local_state() -> CandidateRuntimeState {
    let mut state = state(true);
    state.provider_privacy = ProviderPrivacy::Local;
    if let Some(trust) = &mut state.trust {
        trust.provider_type = ProviderType::LocalInference;
    }
    state
}

/// The administrator's Zone layer giving `image.txt2img` its own profile,
/// where `routing.usecase.set` keeps it.
fn zone_profile(profile: AiccSchedulerProfile, locked: bool) -> AiccRouteOverlay {
    let usecase = AiccLogicalNodeOverlay {
        policy: Some(AiccPolicyConfig {
            profile: Some(LockedValue {
                value: profile,
                locked,
            }),
            ..AiccPolicyConfig::default()
        }),
        ..AiccLogicalNodeOverlay::default()
    };
    AiccRouteOverlay {
        logical_tree: BTreeMap::from([(
            "image".to_string(),
            AiccLogicalNodeOverlay {
                children: BTreeMap::from([("txt2img".to_string(), usecase)]),
                ..AiccLogicalNodeOverlay::default()
            },
        )]),
        ..AiccRouteOverlay::default()
    }
}

#[test]
fn a_usecase_profile_decides_only_the_default_route_and_strict_local_drops_a_cloud_choice() {
    let registry = registry(
        &[inventory("a", &["flux"]), inventory("local", &["sd"])],
        &[("flux", "flux@a", 1.0), ("sd", "sd@local", 1.0)],
    );
    let mut states = runtime(&registry, &[]);
    states.insert("sd@local".into(), local_state());
    let engine = |zone: Option<&AiccRouteOverlay>, request: Option<&buckyos_api::RoutePolicy>| {
        crate::routing::policy::policy_engine_for_route(
            &registry, USECASE, zone, request, OpenQuota,
        )
        .unwrap()
    };
    let pick = |policy: &PolicyEngine<OpenQuota>, layers: &UsecaseLayers| {
        resolve(
            &Router::new(&registry, policy, &states),
            layers,
            &request(),
            true,
        )
        .unwrap()
    };
    let cloud_choice = layers(vec![(
        LayerId::Zone,
        route(Some(LockedValue::new("flux@a".into())), None),
    )]);

    // The tree's profile (balanced): a tie, kept in default order.
    let default = pick(&engine(None, None), &UsecaseLayers::default());
    assert_eq!(default.decision.selected.exact_model, "flux@a");
    assert_eq!(default.decision.trace.scheduler_profile, "balanced");

    let local_first = zone_profile(AiccSchedulerProfile::LocalFirst, false);
    let policy = engine(Some(&local_first), None);
    let default = pick(&policy, &UsecaseLayers::default());
    assert_eq!(default.decision.selected.exact_model, "sd@local");
    assert_eq!(default.decision.trace.scheduler_profile, "local_first");
    // A model a layer chose is not scored: the profile does not matter.
    let chosen = pick(&policy, &cloud_choice);
    assert_eq!(chosen.decision.selected.exact_model, "flux@a");

    // strict_local rejects every Provider that is not local, a chosen one too:
    // the cell follows the layers below, down to the default route.
    let strict = zone_profile(AiccSchedulerProfile::StrictLocal, false);
    let dropped = pick(&engine(Some(&strict), None), &cloud_choice);
    assert_eq!(dropped.decision.selected.exact_model, "sd@local");
    let trace = dropped.decision.trace.usecase.as_ref().unwrap();
    assert_eq!(trace.usecase_source, "default");
    assert_eq!(trace.skipped_models[0].from, "flux@a");
    assert_eq!(trace.skipped_models[0].reason, "local_provider_required");

    // A request may pick another profile unless the administrator locked it.
    let quality = buckyos_api::RoutePolicy {
        profile: buckyos_api::RoutePolicyProfile::Quality,
        ..buckyos_api::RoutePolicy::default()
    };
    let asked = pick(
        &engine(Some(&local_first), Some(&quality)),
        &UsecaseLayers::default(),
    );
    assert_eq!(asked.decision.trace.scheduler_profile, "quality_first");
    let locked = zone_profile(AiccSchedulerProfile::LocalFirst, true);
    let kept = pick(
        &engine(Some(&locked), Some(&quality)),
        &UsecaseLayers::default(),
    );
    assert_eq!(kept.decision.trace.scheduler_profile, "local_first");
    assert_eq!(kept.decision.selected.exact_model, "sd@local");
}

/// `llm.compose` is served by the standard GPT-6.3 Astra alone, whichever
/// layer, policy or administrator directory names another model.
#[test]
fn composing_is_served_only_by_the_model_metadata_lists_for_it() {
    use crate::model::llm_tests::{builtin_catalog, inventory};
    use crate::service::{builtin_registry_for_test, default_logical_tree_for_test};

    const COMPOSE: &str = "llm.compose";
    let catalog = builtin_catalog();
    // The channel's name, the instance and the presets say nothing about the model.
    let astra = |channel: &str, instance: &str| {
        inventory(
            "openai",
            "gpt-6.3-astra",
            channel,
            instance,
            &["medium", "high"],
        )
    };
    let others = [
        inventory("openai", "gpt-6-astra", "gpt-6.3-astra", "old", &["high"]),
        inventory(
            "openai",
            "gpt-6.3-astra-healthcare",
            "astra-healthcare",
            "care",
            &[],
        ),
        inventory("openai", "gpt-6.1-sol", "sol", "sol", &["high"]),
        inventory("claude", "claude-opus-5-5", "opus", "claude", &["high"]),
    ];
    let wrong = [
        "gpt-6.3-astra:reasoning-high@old",
        "astra-healthcare@care",
        "sol:reasoning-high@sol",
        "opus:reasoning-high@claude",
    ];
    let policy = engine();
    let ask = RoutingRequest::new("trace", "req", COMPOSE, ApiType::Llm, request().caller);
    let table = |entries: Vec<(LayerId, &str)>| UsecaseLayers {
        layers: std::iter::once((
            LayerId::Zone,
            BTreeMap::from([(
                AICC_FALLBACK_LLM.to_string(),
                AiccUsecaseRoute {
                    enabled: Some(true),
                    ..Default::default()
                },
            )]),
        ))
        .chain(entries.into_iter().map(|(layer, model)| {
            let chosen = route(Some(LockedValue::new(model.into())), None);
            (layer, BTreeMap::from([(COMPOSE.to_string(), chosen)]))
        }))
        .collect(),
        ..UsecaseLayers::default()
    };
    let layers_of = |model: &str| {
        [LayerId::Zone, LayerId::User, LayerId::Group("app".into())]
            .map(|layer| table(vec![(layer, model)]))
    };

    // Other LLMs that write JSON, the fallback LLM on: uncovered.
    let without = builtin_registry_for_test(&catalog, &others);
    let states = runtime(&without, &[]);
    let router = Router::new(&without, &policy, &states);
    assert!(matches!(
        resolve(&router, &table(vec![]), &ask, true),
        Err(RoutingError::NoCandidate { .. })
    ));
    for model in wrong {
        assert!(without.exact_model(model).is_some(), "{model}");
        for layers in layers_of(model) {
            assert!(resolve(&router, &layers, &ask, true).is_err(), "{model}");
        }
    }

    // With Astra under another channel name: only it, a wrong choice is skipped.
    let mut stocks = others.to_vec();
    stocks.push(astra("deploy-7", "a"));
    let with = builtin_registry_for_test(&catalog, &stocks);
    let states = runtime(&with, &[]);
    let router = Router::new(&with, &policy, &states);
    let picked = resolve(&router, &table(vec![]), &ask, true).unwrap();
    assert_eq!(
        picked.decision.selected.exact_model,
        "deploy-7:reasoning-high@a"
    );
    assert!(!picked.coverage);
    for model in wrong {
        for layers in layers_of(model) {
            let decision = resolve(&router, &layers, &ask, true).unwrap().decision;
            assert_eq!(decision.selected.exact_model, "deploy-7:reasoning-high@a");
            let trace = decision.trace.usecase.unwrap();
            assert_eq!(trace.skipped_models[0].reason, "not_a_usecase_model");
        }
    }
    // Another preset of the same model may be chosen.
    let medium = resolve(
        &router,
        &layers_of("deploy-7:reasoning-medium@a")[1],
        &ask,
        true,
    );
    assert_eq!(
        medium.unwrap().decision.selected.exact_model,
        "deploy-7:reasoning-medium@a"
    );

    // The Provider fails: no other model takes over, another Provider of Astra does.
    let search_none = |_: &str| None;
    let faulty = BTreeSet::new();
    for policy in [
        OnUnavailable::NextModel,
        OnUnavailable::SameModel,
        OnUnavailable::NotPricier,
    ] {
        let backup = unavailable_fallback(
            &router,
            &table(vec![]),
            &ask,
            false,
            &picked.decision.selected,
            policy,
            &search(&search_none, &[], &faulty),
        );
        assert!(backup.unwrap().is_none(), "{policy:?}");
    }
    stocks.push(astra("astra", "b"));
    let twice = builtin_registry_for_test(&catalog, &stocks);
    let states = runtime(&twice, &["deploy-7:reasoning-high@a"]);
    let router = Router::new(&twice, &policy, &states);
    let decision = resolve(&router, &table(vec![]), &ask, true)
        .unwrap()
        .decision;
    assert_eq!(decision.selected.exact_model, "astra:reasoning-high@b");

    // An administrator directory cannot add a model either.
    let widened: AiccRouteOverlay =
        serde_json::from_value(json!({"logical_tree": {"llm": {"children": {
            "compose": {"items": [
                {"name": "gpt_compose", "target": "llm.gpt-compose", "weight": 5.0},
                {"name": "max", "target": "llm.gpt-max", "weight": 9.0}
            ]}
        }}}}))
        .unwrap();
    let (tasks, factory) = default_logical_tree_for_test(&catalog);
    let registry = ModelRegistry::build(
        &catalog,
        &others,
        tasks,
        RegistryLayers {
            factory: Some(&factory),
            system: Some(&widened),
        },
    )
    .unwrap();
    let states = runtime(&registry, &[]);
    let router = Router::new(&registry, &policy, &states);
    let Err(RoutingError::NoCandidate { filtered, .. }) =
        resolve(&router, &table(vec![]), &ask, true)
    else {
        panic!("another model composes");
    };
    assert!(filtered.iter().all(|candidate| candidate
        .reasons
        .iter()
        .any(|r| r.code == "not_a_usecase_model")));

    // A project that stays in the Zone gets the local reason, not another model.
    let local = buckyos_api::RoutePolicy {
        local_only: true,
        ..buckyos_api::RoutePolicy::default()
    };
    let policy = crate::routing::policy::policy_engine_for_route(
        &with,
        COMPOSE,
        None,
        Some(&local),
        OpenQuota,
    )
    .unwrap();
    let states = runtime(&with, &[]);
    let router = Router::new(&with, &policy, &states);
    let Err(RoutingError::NoCandidate { filtered, .. }) =
        resolve(&router, &table(vec![]), &ask, true)
    else {
        panic!("a cloud model composes for a local project");
    };
    assert_eq!(filtered[0].reasons[0].code, "local_provider_required");
}
