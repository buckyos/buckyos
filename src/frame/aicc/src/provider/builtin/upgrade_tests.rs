use super::*;
use crate::catalog::{CatalogSnapshot, ModelIdentity, ModelMatchFailure, ProviderModelMatch};
use crate::protocol::*;
use crate::provider::inventory::ModelIdentitySource;
use crate::provider::*;
use crate::settings::{load_builtin_metadata, MetadataSources};
use async_trait::async_trait;
use buckyos_api::{AiMessage, AiRole, ApiType, LlmChatInvokeRequest};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// The built-in catalog as a system holds it after pulling the price items.
fn catalog() -> Arc<CatalogSnapshot> {
    crate::catalog::pulled_catalog()
}

/// The inventory price of one model on a fresh instance of `profile_id`.
fn inventory_price(
    catalog: &CatalogSnapshot,
    profile_id: &str,
    region: Option<&str>,
    model: &str,
) -> Option<crate::provider::inventory::InventoryPricing> {
    let registry = builtin_provider_registry(catalog).unwrap();
    let profile = registry
        .profiles()
        .find(|profile| profile.provider_profile_id == profile_id)
        .unwrap();
    let mut config = instance(profile, profile_id);
    at_official_url(&mut config, region);
    InventoryBuilder::build(profile, &config, discovery(&[model]), catalog, &registry.codecs())
        .unwrap()
        .models
        .into_iter()
        .find(|item| item.provider_model_id == model)
        .unwrap_or_else(|| panic!("{profile_id} has no {model}"))
        .pricing
}

fn price(
    catalog: &CatalogSnapshot,
    profile_id: &str,
    region: Option<&str>,
    model: &str,
) -> crate::catalog::Pricing {
    let pricing = inventory_price(catalog, profile_id, region, model)
        .unwrap_or_else(|| panic!("{profile_id} {model} has no price"));
    assert_eq!(pricing.source, PricingSource::ProviderBasis, "{model}");
    pricing.value
}

fn close(actual: Option<f64>, expected: f64) -> bool {
    actual.is_some_and(|actual| (actual - expected).abs() <= expected.abs() * 1e-9)
}
/// Points `config` at the Known Provider's official URL for `region`:
/// a price belongs to the Provider URL, so tests that check prices must
/// call the URL the price item names.
fn at_official_url(config: &mut ProviderInstanceConfig, region: Option<&str>) {
    config.region = region.map(str::to_owned);
    let Ok(known) = crate::catalog::pulled_catalog()
        .resolve_provider_configuration(&config.provider_profile_id)
    else {
        return;
    };
    config.base_url = region
        .and_then(|region| known.connection.region_base_urls.get(region).cloned())
        .unwrap_or(known.default_base_url);
    config.operation_base_urls = known.connection.operation_base_urls;
}

fn instance(profile: &ProviderProfile, name: &str) -> ProviderInstanceConfig {
    let mut config = instance_at_test_url(profile, name);
    at_official_url(&mut config, None);
    config
}

fn instance_at_test_url(profile: &ProviderProfile, name: &str) -> ProviderInstanceConfig {
    ProviderInstanceConfig {
        provider_instance_name: name.into(),
        provider_profile_id: profile.provider_profile_id.clone(),
        protocol_adapter_id: profile.default_protocol_adapter_id.clone(),
        protocol_clients: Vec::new(),
        base_url: "https://example.test/v1".into(),
        operation_base_urls: BTreeMap::new(),
        credential: CredentialReference {
            reference: "secret://test".into(),
        },
        credential_kind: None,
        provider_rules_id: Some(profile.provider_profile_id.clone()),
        region: None,
        workspace: None,
        account: None,
        request_timeout: Duration::from_secs(30),
        auto_sync_models: true,
        instance_rules: None,
    }
}
fn discovery(ids: &[&str]) -> ProviderDiscoverySnapshot {
    ProviderDiscoverySnapshot {
        revision: None,
        discovered_at_ms: 10,
        health: ProviderHealthState::Healthy,
        models: ids
            .iter()
            .map(|id| DiscoveredModel {
                match_id: None,
                provider_model_id: (*id).into(),
                api_types: None,
                supported_features: None,
                unsupported_features: BTreeSet::new(),
                identity: None,
                variants: None,
                remote_methods: None,
                availability: ModelAvailability::Available,
                deprecated: false,
                pricing: None,
                video: None,
                max_context_tokens: None,
            })
            .collect(),
    }
}
struct Matcher(ProviderModelMatch);
#[async_trait]
impl ProviderDiscovery for Matcher {
    fn match_model_driver(&self, _: &str, _: &CatalogSnapshot) -> ProviderModelMatch {
        self.0.clone()
    }
    async fn discover(
        &self,
        _: &DiscoveryContext<'_>,
    ) -> ProviderResult<ProviderDiscoverySnapshot> {
        unreachable!()
    }
}
#[test]
fn overrides_provider_failures_and_aliases_are_terminal_and_isolated() {
    let catalog = catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let profile = registry
        .profiles()
        .find(|p| p.provider_profile_id == "openai")
        .unwrap();
    let mut config = instance(profile, "a");
    let codecs = registry.codecs();
    let build = |config: &ProviderInstanceConfig, matcher: Option<&dyn ProviderDiscovery>| {
        InventoryBuilder::build_with_matcher(
            profile,
            config,
            discovery(&["stable/gpt-5-6", "gpt-5.6"]),
            &catalog,
            &codecs,
            matcher,
        )
        .unwrap()
    };
    let first = build(&config, None);
    assert_eq!(first.models.len(), 1);
    assert_eq!(first.unmatched_models[0].reason, ModelMatchFailure::NoMatch);
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        model_driver_overrides: BTreeMap::from([(
            "stable/gpt-5-6".into(),
            "openai/gpt-5.6".into(),
        )]),
        ..Default::default()
    });
    let good = build(&config, None);
    assert_eq!(good.models.len(), 2);
    assert!(format!(
        "{:?}",
        good.models
            .iter()
            .find(|m| m.provider_model_id == "stable/gpt-5-6")
            .unwrap()
            .identity_source
    )
    .contains("InstanceOverride"));
    config
        .instance_rules
        .as_mut()
        .unwrap()
        .model_driver_overrides
        .insert("stable/gpt-5-6".into(), "openai/typo".into());
    assert!(matches!(
        build(&config, None).unmatched_models[0].reason,
        ModelMatchFailure::InvalidOverride { .. }
    ));
    config.instance_rules = None;
    for result in [
        ProviderModelMatch::Matched(ModelIdentity {
            model_driver_id: "openai".into(),
            model_id: "typo".into(),
        }),
        ProviderModelMatch::Failed(ModelMatchFailure::UnresolvedAlias),
    ] {
        let matcher = Matcher(result);
        let inv = build(&config, Some(&matcher));
        assert!(inv.models.is_empty());
        assert_eq!(inv.unmatched_models.len(), 2);
    }
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        exclude_models: BTreeSet::from(["stable/gpt-5-6".into()]),
        ..Default::default()
    });
    assert!(build(&config, None).unmatched_models.is_empty());
    assert_eq!(
        catalog.provider_vendor_prefixed_identity("openrouter", "anthropic/claude-sonnet-5"),
        Some(Ok(ModelIdentity {
            model_driver_id: "claude".into(),
            model_id: "claude-sonnet-5".into()
        }))
    );
    assert!(catalog
        .provider_vendor_prefixed_identity("deepseek", "anthropic/claude-sonnet-5")
        .is_none());
    assert_eq!(
        catalog
            .provider_model_identity_override("deepseek", "deepseek-v4-flash")
            .unwrap(),
        Ok(ModelIdentity {
            model_driver_id: "deepseek".into(),
            model_id: "deepseek-v4.1-flash-20261214".into()
        })
    );
    assert_eq!(
        catalog
            .match_model("deepseek-v4-flash")
            .unwrap()
            .model_driver_id,
        "deepseek"
    );
}

#[test]
fn deepseek_inventory_uses_provider_metadata_for_aliases_and_exclusions() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "deepseek")
        .unwrap();
    let inventory = InventoryBuilder::build(
        profile,
        &instance(profile, "deepseek-test"),
        discovery(&[
            "deepseek-flash",
            "deepseek-v4-flash",
            "deepseek-v4-flash-vision-exp",
            "deepseek-v4-pro",
            "deepseek-chat",
            "deepseek-reasoner",
        ]),
        &catalog,
        &providers.codecs(),
    )
    .unwrap();

    assert!(inventory.unmatched_models.is_empty());
    assert_eq!(inventory.models.len(), 4);
    for provider_model_id in [
        "deepseek-flash",
        "deepseek-v4-flash",
        "deepseek-v4-flash-vision-exp",
    ] {
        let model = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == provider_model_id)
            .unwrap();
        assert_eq!(model.origin_model_id, "deepseek-v4.1-flash-20261214");
        assert_eq!(
            model
                .variants
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            [
                "reasoning-high",
                "reasoning-low",
                "reasoning-max",
                "reasoning-none"
            ]
        );
        assert_eq!(model.capabilities["vision"], true);
        assert!(!model.capabilities.contains_key("web_search"));
        let pricing = &model.pricing.as_ref().unwrap().value;
        assert_eq!(pricing.currency, "USD");
        assert!(close(pricing.input_token, 1.5e-7));
        assert!(close(pricing.output_token, 6e-7));
        assert!(close(pricing.cache_input_token, 3e-9));
        assert!(matches!(
            model.identity_source,
            ModelIdentitySource::Provider
        ));
    }
    let pro = inventory
        .models
        .iter()
        .find(|model| model.provider_model_id == "deepseek-v4-pro")
        .unwrap();
    assert_eq!(pro.origin_model_id, "deepseek-v4-pro");
    assert!(!pro.capabilities.contains_key("vision"));
    assert!(matches!(pro.identity_source, ModelIdentitySource::Catalog));
    assert!(inventory.models.iter().all(|model| !matches!(
        model.provider_model_id.as_str(),
        "deepseek-chat" | "deepseek-reasoner"
    )));
}

#[test]
fn deepseek_1214_refresh_changes_the_uid_but_keeps_exact_bindings() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "deepseek")
        .unwrap();
    let build = |config: &ProviderInstanceConfig| {
        InventoryBuilder::build(
            profile,
            config,
            discovery(&["deepseek-flash"]),
            &catalog,
            &providers.codecs(),
        )
        .unwrap()
    };
    let mut config = instance(profile, "official");
    config.instance_rules = Some(buckyos_api::ProviderInstanceRules {
        model_driver_overrides: BTreeMap::from([(
            "deepseek-flash".into(),
            "deepseek/deepseek-v4.1-flash".into(),
        )]),
        ..Default::default()
    });
    let cached: ProviderInventorySnapshot =
        serde_json::from_slice(&serde_json::to_vec(&build(&config)).unwrap()).unwrap();
    config.instance_rules = None;
    let refreshed = build(&config);
    assert_ne!(cached.models[0].model_uid, refreshed.models[0].model_uid);
    for (inventory, origin) in [
        (cached, "deepseek-v4.1-flash"),
        (refreshed, "deepseek-v4.1-flash-20261214"),
    ] {
        let registry =
            crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()]);
        let exact = registry
            .exact_model("deepseek-flash:reasoning-high@official")
            .unwrap();
        assert_eq!(exact.identity.origin_model_id, origin);
    }
}

#[test]
fn deepseek_1214_keeps_legacy_channels_and_family_bindings_distinct() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let inventory = |provider: &str, id: &str| {
        let profile = providers
            .profiles()
            .find(|profile| profile.provider_profile_id == provider)
            .unwrap();
        InventoryBuilder::build(
            profile,
            &instance(profile, provider),
            discovery(&[id]),
            &catalog,
            &providers.codecs(),
        )
        .unwrap()
        .as_model_inventory()
    };
    let new = [
        inventory("deepseek", "deepseek-flash"),
        inventory("openrouter", "deepseek/deepseek-v4.1-flash-1214"),
    ];
    let old = [
        inventory("bailian", "deepseek-v4.1-flash-1214"),
        inventory("sn", "deepseek-v4.1-flash-1017"),
    ];
    let bailian = old[0]
        .models
        .iter()
        .find(|model| model.provider_model_id == "deepseek-v4.1-flash-1214")
        .unwrap();
    assert_eq!(bailian.origin_model_id, "deepseek-v4.1-flash");
    assert_eq!(bailian.variants.len(), 4);
    let instances = |stocks: &[crate::model::ProviderInventory], path: &str| {
        crate::service::builtin_registry_for_test(&catalog, stocks)
            .resolve_candidates(path, ApiType::Llm)
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| candidate.model.identity.provider_instance_name)
            .collect::<BTreeSet<_>>()
    };
    let both = [new.as_slice(), old.as_slice()].concat();
    let current = "llm.deepseek-v4-1-flash-20261214";
    let legacy = "llm.deepseek-v4-1-flash";
    assert_eq!(
        instances(&both, current),
        BTreeSet::from(["deepseek".into(), "openrouter".into()])
    );
    assert_eq!(
        instances(&both, legacy),
        BTreeSet::from(["bailian".into(), "sn".into()])
    );
    assert_eq!(
        instances(&new, "llm.deepseek-flash:none"),
        BTreeSet::from(["deepseek".into()])
    );
    assert!(instances(&new, legacy).is_empty());
    assert!(instances(&old, current).is_empty());
}

#[tokio::test]
async fn builtin_presets_share_inventory_registry_and_wire_contracts() {
    use crate::call::{CallResolver, ProviderCallTarget};
    use crate::routing::policy::*;
    use crate::routing::{CandidateRuntimeState, Router, RoutingRequest};
    struct Quota;
    impl QuotaSource for Quota {
        fn query(&self, _: &QuotaLookup) -> Result<QuotaSnapshot, QuotaSourceError> {
            Ok(QuotaSnapshot {
                state: Some(buckyos_api::QuotaState::Normal),
                remaining_request_units: None,
                remaining_cost: None,
                reset_at: None,
            })
        }
    }
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let codecs = providers.codecs();
    let openrouter_matcher =
        openrouter::OpenRouterDiscovery::new(HttpTransport::new(Default::default()).unwrap());
    for (provider, id, effort, pointer, expected) in [
        (
            "doubao-agent-plan",
            "kimi-k3.1-pro",
            "max",
            "/reasoning/effort",
            json!("max"),
        ),
        (
            "doubao-agent-plan",
            "deepseek-v4.1-flash-economy",
            "none",
            "/reasoning/effort",
            json!("none"),
        ),
        (
            "doubao-agent-plan",
            "deepseek-v4.1-flash-economy",
            "high",
            "/reasoning/effort",
            json!("high"),
        ),
        ("sn", "glm-5", "none", "/reasoning/enabled", json!(false)),
        ("sn", "glm-5", "thinking", "/reasoning/enabled", json!(true)),
        ("sn", "glm-5.3", "low", "/reasoning/effort", json!("low")),
        ("sn", "glm-5.3", "high", "/reasoning/effort", json!("high")),
        ("sn", "glm-5.3", "max", "/reasoning/effort", json!("max")),
        ("sn", "kimi-k3", "low", "/reasoning/effort", json!("low")),
        ("sn", "kimi-k3", "high", "/reasoning/effort", json!("high")),
        ("sn", "kimi-k3", "max", "/reasoning/effort", json!("max")),
        (
            "sn",
            "qwen3.6-plus",
            "none",
            "/reasoning/enabled",
            json!(false),
        ),
        (
            "sn",
            "qwen3.6-plus",
            "thinking",
            "/reasoning/enabled",
            json!(true),
        ),
        (
            "sn",
            "qwen3.7-plus",
            "none",
            "/reasoning/enabled",
            json!(false),
        ),
        (
            "sn",
            "qwen3.7-plus",
            "thinking",
            "/reasoning/enabled",
            json!(true),
        ),
        (
            "sn",
            "qwen3.8-max-0902",
            "low",
            "/reasoning/effort",
            json!("low"),
        ),
        (
            "sn",
            "qwen3.8-max-0902",
            "medium",
            "/reasoning/effort",
            json!("medium"),
        ),
        (
            "sn",
            "qwen3.8-max-0902",
            "xhigh",
            "/reasoning/effort",
            json!("xhigh"),
        ),
        (
            "bailian",
            "qwen3.8-max-0902",
            "none",
            "/reasoning/effort",
            json!("none"),
        ),
        (
            "openrouter",
            "qwen/qwen3.8-max-0902",
            "xhigh",
            "/reasoning/effort",
            json!("xhigh"),
        ),
        (
            "bailian",
            "qwen3.8-flash",
            "low",
            "/reasoning/effort",
            json!("low"),
        ),
        (
            "bailian",
            "qwen3.7-plus",
            "thinking",
            "/reasoning/effort",
            json!("xhigh"),
        ),
        (
            "bailian",
            "kimi/kimi-k2.8-preview",
            "max",
            "/reasoning_effort",
            json!("max"),
        ),
        ("bailian", "kimi-k3", "low", "/reasoning_effort", json!("low")),
        (
            "bailian",
            "MiniMax/MiniMax-M3",
            "none",
            "/thinking/type",
            json!("disabled"),
        ),
        (
            "kimi",
            "kimi-k2.6",
            "medium",
            "/thinking/type",
            json!("enabled"),
        ),
        (
            "kimi",
            "kimi-k2.7-code",
            "medium",
            "/thinking/keep",
            json!("all"),
        ),
        (
            "kimi",
            "kimi-k3",
            "high",
            "/reasoning_effort",
            json!("high"),
        ),
        (
            "glm",
            "glm-4.6",
            "thinking",
            "/thinking/type",
            json!("enabled"),
        ),
        (
            "claude",
            "claude-haiku-4-5-20251001",
            "thinking",
            "/thinking/type",
            json!("enabled"),
        ),
        (
            "claude",
            "claude-haiku-4-5-20251001",
            "none",
            "/thinking/type",
            json!("disabled"),
        ),
        (
            "claude",
            "claude-opus-5-5",
            "xhigh",
            "/output_config/effort",
            json!("xhigh"),
        ),
        (
            "claude",
            "claude-sonnet-4-6",
            "max",
            "/thinking/type",
            json!("adaptive"),
        ),
        (
            "claude",
            "claude-opus-4-5-20251101",
            "thinking",
            "/thinking/budget_tokens",
            json!(1024),
        ),
        (
            "gemini",
            "gemini-3.1-flash-lite",
            "medium",
            "/generation_config/thinking_level",
            json!("medium"),
        ),
        (
            "gemini",
            "gemini-3.1-flash-lite",
            "minimal",
            "/generation_config/thinking_level",
            json!("minimal"),
        ),
        (
            "openai",
            "gpt-6.3-astra",
            "max",
            "/reasoning/effort",
            json!("max"),
        ),
        (
            "openrouter",
            "openai/gpt-6.3-astra",
            "xhigh",
            "/reasoning/effort",
            json!("xhigh"),
        ),
        (
            "openai",
            "gpt-6-astra",
            "max",
            "/reasoning/effort",
            json!("max"),
        ),
        (
            "openai",
            "gpt-6.1-sol",
            "high",
            "/reasoning/effort",
            json!("high"),
        ),
        (
            "openai",
            "gpt-6.1-sol",
            "max",
            "/reasoning/effort",
            json!("max"),
        ),
        (
            "openai",
            "gpt-6.1-terra",
            "xhigh",
            "/reasoning/effort",
            json!("xhigh"),
        ),
        (
            "openai",
            "gpt-6.1-terra",
            "none",
            "/reasoning/effort",
            json!("none"),
        ),
        (
            "sn",
            "gpt-6-sol",
            "medium",
            "/reasoning/effort",
            json!("medium"),
        ),
        (
            "sn",
            "gpt-6-sol",
            "max",
            "/reasoning/effort",
            json!("max"),
        ),
        (
            "sn",
            "gpt-6-luna",
            "none",
            "/reasoning/effort",
            json!("none"),
        ),
        (
            "sn",
            "gpt-5.5",
            "high",
            "/reasoning/effort",
            json!("high"),
        ),
        ("sn", "glm-5", "thinking", "/reasoning/enabled", json!(true)),
        ("sn", "glm-5", "none", "/reasoning/enabled", json!(false)),
        ("sn", "glm-5.3", "high", "/reasoning/effort", json!("high")),
        ("sn", "glm-5.3", "max", "/reasoning/effort", json!("max")),
        ("sn", "kimi-k3", "max", "/reasoning/effort", json!("max")),
        (
            "sn",
            "qwen3.7-plus",
            "thinking",
            "/reasoning/enabled",
            json!(true),
        ),
        (
            "sn",
            "qwen3.7-plus",
            "none",
            "/reasoning/enabled",
            json!(false),
        ),
        (
            "sn",
            "qwen3.8-max-0902",
            "xhigh",
            "/reasoning/effort",
            json!("xhigh"),
        ),
        (
            "openrouter",
            "openai/gpt-6.1-sol",
            "high",
            "/reasoning/effort",
            json!("high"),
        ),
        (
            "openrouter",
            "openai/gpt-6.1-terra",
            "xhigh",
            "/reasoning/effort",
            json!("xhigh"),
        ),
        (
            "openrouter",
            "openai/gpt-6.1-terra",
            "none",
            "/reasoning/effort",
            json!("none"),
        ),
    ] {
        let profile = providers
            .profiles()
            .find(|p| p.provider_profile_id == provider)
            .unwrap();
        let config = instance(profile, "test");
        let mut discovered = discovery(&[id]);
        if matches!(provider, "openai" | "kimi") {
            let transport =
                ModelsHttp(json!({"object":"list","data":[{"object":"model","id":id}]}));
            let (models, _) = openai_responses_compatible::discover_model_ids(
                &transport,
                HttpRequest::new(reqwest::Method::GET, "https://example.test/v1/models"),
                provider,
                true,
            )
            .await
            .unwrap();
            discovered.models = models;
        }
        let inv = InventoryBuilder::build_with_matcher(
            profile,
            &config,
            discovered,
            &catalog,
            &codecs,
            (provider == "openrouter").then_some(&openrouter_matcher as &dyn ProviderDiscovery),
        )
        .unwrap();
        let model = inv
            .models
            .iter()
            .find(|m| m.provider_model_id == id)
            .unwrap();
        assert!(
            model
                .variants
                .iter()
                .any(|v| v.name == format!("reasoning-{effort}")),
            "{provider}/{id}/{effort}: {:?}",
            inv.unavailable_presets
        );
        if id == "qwen3.8-flash" {
            assert_eq!(
                model
                    .variants
                    .iter()
                    .map(|v| v.name.as_str())
                    .collect::<Vec<_>>(),
                [
                    "reasoning-low",
                    "reasoning-medium",
                    "reasoning-none",
                    "reasoning-xhigh"
                ]
            );
        }
        let models =
            crate::service::builtin_registry_for_test(&catalog, &[inv.as_model_inventory()]);
        let exact = format!("{id}:reasoning-{effort}@test");
        if provider == "sn" {
            assert!(
                models
                    .resolve_candidates("llm.chat", ApiType::Llm)
                    .unwrap()
                    .candidates
                    .iter()
                    .any(|candidate| candidate.model.identity.provider_model_id == id),
                "{exact} not admitted to chat"
            );
        }
        let caller = CallerIdentity {
            tenant_id: "tenant".into(),
            user_id: "user".into(),
            app_id: None,
        };
        let request = RoutingRequest::new("trace", "request", &exact, ApiType::Llm, caller.clone());
        let runtime = models
            .model_views()
            .into_iter()
            .map(|m| {
                (
                    m.exact_model,
                    CandidateRuntimeState {
                        enabled: true,
                        credential_available: true,
                        provider_privacy: ProviderPrivacy::PublicCloud,
                        trust: Some(ProviderTrustView {
                            provider_type: ProviderType::CloudApi,
                            provider_type_revision: "test".into(),
                            asserted_at_ms: 1,
                            trust_level: ProviderTrustLevel::Verified,
                        }),
                        credential_scope: CredentialScope::Tenant {
                            tenant_id: "tenant".into(),
                        },
                        estimated_cost: None,
                        p95_latency_ms: None,
                        cache_hit_probability: None,
                    },
                )
            })
            .collect();
        let policy = PolicyEngine::new(
            EffectiveRoutingPolicy::merge_ordered([]).unwrap(),
            Quota,
        )
        .unwrap();
        let route = Router::new(&models, &policy, &runtime)
            .route(&request)
            .unwrap();
        if provider == "sn" {
            let chat = Router::new(&models, &policy, &runtime)
                .route(&RoutingRequest::new(
                    "chat-trace",
                    "chat-request",
                    "llm.chat",
                    ApiType::Llm,
                    caller,
                ))
                .unwrap();
            assert_eq!(chat.selected.provider_model_id, id);
            assert_eq!(chat.selected.provider_instance_name, "test");
        }
        // The output cap is optional in the canonical request; protocols that
        // require one get a default, the others must not grow one.
        for max_output_tokens in [Some(2048), None] {
            let mut request =
                LlmChatInvokeRequest::new(&exact, vec![AiMessage::text(AiRole::User, "hello")]);
            request.max_output_tokens = max_output_tokens;
            let check_sampling = (provider == "openai" && id.starts_with("gpt-6.1-"))
                || matches!(id, "gpt-6.3-astra" | "openai/gpt-6.3-astra");
            if check_sampling {
                request.temperature = Some(0.4);
                request.top_p = Some(0.9);
            }
            let call = buckyos_api::AiccCall::ChatCompletionsCreate(request);
            let credential = if provider == "claude" {
                ResolvedCredential::named_header("secret://test", "x-api-key", "secret").unwrap()
            } else if provider == "gemini" {
                ResolvedCredential::named_header("secret://test", "x-goog-api-key", "secret")
                    .unwrap()
            } else {
                ResolvedCredential::bearer("secret://test", "secret").unwrap()
            };
            let target = ProviderCallTarget {
                provider_rules_id: Some(provider.into()),
                protocol_clients: profile.protocol_clients(),
                state_namespace: profile.state_namespace.clone(),
                use_server_defaults: false,
                base_url: config.base_url.clone(),
                cost_base_url: None,
                client_base_urls: profile.client_base_urls(&config.base_url).unwrap(),
                operation_base_urls: BTreeMap::new(),
                credential,
                credential_reference: "secret://test".into(),
                credential_header_name: None,
                limits: CodecLimits {
                    request_timeout: Duration::from_secs(30),
                    max_request_bytes: 1024 * 1024,
                    max_response_bytes: 1024 * 1024,
                },
                pricing: None,
                match_dimensions: Default::default(),
                upstream_model_id: None,
                video_contract: None,
                video_facts: Default::default(),
            };
            let lowered = CallResolver::new(&catalog, &codecs)
                .lower(&route, &call, target)
                .unwrap();
            let wire = codecs
                .encode(
                    &lowered.protocol_adapter_id,
                    &lowered.operation,
                    lowered.api_type,
                    &lowered.input,
                    &lowered.context,
                )
                .unwrap();
            let HttpBody::Json(body) = wire.body else {
                panic!("expected JSON")
            };
            assert_eq!(
                body.pointer(pointer),
                Some(&expected),
                "{provider}/{id}/{effort}: {body}"
            );
            if provider == "sn" {
                assert_eq!(lowered.protocol_adapter_id, "openai-responses");
                assert_eq!(lowered.operation, OPENAI_RESPONSES_OPERATION_ID);
                assert_eq!(body["model"], id);
                assert_eq!(
                    body["reasoning"],
                    if effort == "thinking" {
                        json!({"enabled": true})
                    } else if effort == "none" && (id.starts_with("glm-") || id.starts_with("qwen")) {
                        json!({"enabled": false})
                    } else {
                        json!({"effort": effort})
                    },
                    "{provider}/{id}/{effort}: {body}"
                );
            }
            if check_sampling {
                if effort == "none" {
                    assert_eq!(body["temperature"], json!(0.4));
                    assert_eq!(body["top_p"], json!(0.9));
                } else {
                    assert!(body.get("temperature").is_none(), "{id}/{effort}: {body}");
                    assert!(body.get("top_p").is_none(), "{id}/{effort}: {body}");
                }
            }
            if provider == "claude" {
                assert_eq!(
                    body["max_tokens"],
                    json!(max_output_tokens.unwrap_or(32_000)),
                    "{provider}/{id}/{effort}: {body}"
                );
            } else if max_output_tokens.is_none() {
                let buckyos_api::AiccCall::ChatCompletionsCreate(lowered_request) =
                    &lowered.input.canonical_request
                else {
                    panic!("expected chat call")
                };
                assert_eq!(lowered_request.max_output_tokens, None, "{provider}/{id}");
            }
        }
    }
}

#[test]
fn gpt_6_presets_match_provider_channels_and_reject_unsupported_efforts() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let openrouter_matcher =
        openrouter::OpenRouterDiscovery::new(HttpTransport::new(Default::default()).unwrap());
    for (provider, prefix) in [("openai", ""), ("openrouter", "openai/"), ("sn", "")] {
        let profile = providers
            .profiles()
            .find(|profile| profile.provider_profile_id == provider)
            .unwrap();
        let mut ids = vec![
            format!("{prefix}gpt-6.1-sol"),
            format!("{prefix}gpt-6.1-terra"),
        ];
        if provider != "sn" {
            ids.push(format!("{prefix}gpt-6.3-astra"));
        }
        let inventory = InventoryBuilder::build_with_matcher(
            profile,
            &instance(profile, "test"),
            discovery(&ids.iter().map(String::as_str).collect::<Vec<_>>()),
            &catalog,
            &providers.codecs(),
            (provider == "openrouter").then_some(&openrouter_matcher as &dyn ProviderDiscovery),
        )
        .unwrap();
        assert!(inventory.unmatched_models.is_empty(), "{provider}");
        assert!(inventory.unavailable_presets.is_empty(), "{provider}");
        assert_eq!(inventory.models.len(), ids.len(), "{provider}");
        let registry =
            crate::service::builtin_registry_for_test(&catalog, &[inventory.as_model_inventory()]);
        for model in &inventory.models {
            let mut expected = vec![
                "reasoning-high",
                "reasoning-low",
                "reasoning-max",
                "reasoning-medium",
                "reasoning-xhigh",
            ];
            if model.origin_model_id == "gpt-6.1-terra" {
                expected.insert(4, "reasoning-none");
            }
            assert_eq!(
                model
                    .variants
                    .iter()
                    .map(|variant| variant.name.as_str())
                    .collect::<Vec<_>>(),
                expected,
                "{provider}/{}",
                model.provider_model_id
            );
            for variant in expected {
                let exact = format!("{}:{variant}@test", model.provider_model_id);
                let resolved = registry.exact_model(&exact).unwrap();
                assert_eq!(resolved.identity.origin_model_id, model.origin_model_id);
            }
        }
        assert!(registry
            .exact_model(&format!("{}:reasoning-none@test", ids[0]))
            .is_none());
        assert!(registry
            .exact_model(&format!("{}:reasoning-minimal@test", ids[1]))
            .is_none());
    }
}

#[test]
fn sn_presets_follow_model_metadata_and_discovery_restrictions() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "sn")
        .unwrap();
    let ids = catalog
        .llm_models()
        .filter(|(driver, id, _)| {
            *driver == "openai"
                && catalog.provider_rules("sn").unwrap().models.iter()
                    .any(|rule| rule.id == *id && !rule.exclude)
        })
        .map(|(_, id, _)| id)
        .collect::<Vec<_>>();
    assert!(!ids.is_empty());
    for disable_reasoning in [false, true] {
        let mut discovered = discovery(&ids);
        if disable_reasoning {
            for model in &mut discovered.models {
                model.unsupported_features.insert("reasoning".into());
            }
        }
        let inventory = InventoryBuilder::build(
            profile,
            &instance(profile, "sn"),
            discovered,
            &catalog,
            &providers.codecs(),
        )
        .unwrap();
        assert!(inventory.unmatched_models.is_empty());
        assert_eq!(inventory.models.len(), ids.len());
        if !disable_reasoning {
            assert!(inventory.unavailable_presets.is_empty());
        }
        for model in &inventory.models {
            let expected = catalog
                .llm_model("openai", &model.origin_model_id)
                .unwrap()
                .semantics
                .supported_efforts
                .iter()
                .filter_map(|effort| effort.variant())
                .filter(|variant| !disable_reasoning || variant == "reasoning-none")
                .collect::<BTreeSet<_>>();
            assert_eq!(
                model
                    .variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect::<BTreeSet<_>>(),
                expected,
                "{} disable_reasoning={disable_reasoning}",
                model.provider_model_id
            );
        }
    }
}

#[test]
fn sn_reasoning_presets_do_not_leak_to_non_llm_models_or_unsupported_drivers() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "sn")
        .unwrap();
    let ids = ["gpt-image-2", "whisper-1", "claude-sonnet-5"];
    let inventory = InventoryBuilder::build(
        profile,
        &instance(profile, "sn"),
        discovery(&ids),
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    assert!(inventory.unmatched_models.is_empty());
    assert_eq!(inventory.models.len(), 1);
    assert_eq!(inventory.models[0].provider_model_id, "gpt-image-2");
    assert!(inventory.models[0].variants.is_empty());
    assert!(!inventory.models.iter().any(|model| {
        ["whisper-1", "claude-sonnet-5"].contains(&model.provider_model_id.as_str())
    }));
}

#[test]
fn qwen_kimi_k3_variants_follow_each_serving_channel() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "bailian")
        .unwrap();
    let inventory = InventoryBuilder::build(
        profile,
        &instance(profile, "bailian"),
        discovery(&[
            "kimi-k2.8-preview",
            "kimi-k3",
            "kimi/kimi-k2.8-preview",
            "kimi/kimi-k3",
        ]),
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    let variants = |model_id: &str| {
        inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == model_id)
            .unwrap()
            .variants
            .iter()
            .map(|variant| variant.name.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        variants("kimi-k3"),
        ["reasoning-high", "reasoning-low", "reasoning-max"]
    );
    assert_eq!(
        variants("kimi-k2.8-preview"),
        ["reasoning-high", "reasoning-low", "reasoning-max"]
    );
    assert_eq!(variants("kimi/kimi-k2.8-preview"), ["reasoning-max"]);
    assert_eq!(variants("kimi/kimi-k3"), ["reasoning-max"]);
}

#[test]
fn gemma_4_variants_match_hosted_thinking_levels() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "gemini")
        .unwrap();
    let inventory = InventoryBuilder::build(
        profile,
        &instance(profile, "gemini"),
        discovery(&["gemma-4-26b-a4b-it", "gemma-4-31b-it"]),
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    for model in inventory.models {
        assert_eq!(
            model
                .variants
                .iter()
                .map(|variant| variant.name.as_str())
                .collect::<Vec<_>>(),
            ["reasoning-high", "reasoning-minimal"],
            "{}",
            model.provider_model_id
        );
    }
}

struct ModelsHttp(Value);
#[async_trait]
impl openai_responses_compatible::OpenAiCompatibleModelsTransport for ModelsHttp {
    async fn send(&self, _: HttpRequest) -> ProtocolResultValue<HttpResponse> {
        Ok(HttpResponse {
            status: reqwest::StatusCode::OK,
            headers: Default::default(),
            body: bytes::Bytes::from(serde_json::to_vec(&self.0).unwrap()),
            request_id: "models-test".into(),
            retry_after: None,
        })
    }
}

#[tokio::test]
async fn shared_discovery_reads_model_ids_and_leaves_model_facts_to_the_catalog() {
    let request = || HttpRequest::new(reqwest::Method::GET, "https://example.test/v1/models");
    let body = json!({"object":"list","data":[{"object":"model","id":"kimi-k2.6","supports_reasoning":false,"supports_image_in":false,"supports_video_in":false},{"object":"model","id":"unknown"}]});
    let (models, _) =
        openai_responses_compatible::discover_model_ids(&ModelsHttp(body), request(), "kimi", false)
            .await
            .unwrap();
    for model in &models {
        assert!(model.api_types.is_none());
        assert!(model.unsupported_features.is_empty());
    }
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "kimi")
        .unwrap();
    let mut discovered = discovery(&[]);
    discovered.models = models;
    let inv = InventoryBuilder::build(
        profile,
        &instance(profile, "k"),
        discovered,
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    assert_eq!(inv.unmatched_models.len(), 1);
    assert!(inv.models[0].api_types.contains(&ApiType::VisionOcr));
    for body in [
        json!({"object":"list"}),
        json!({"object":"list","data":[{"object":"model","id":"same"},{"object":"model","id":"same"}]}),
        json!({"object":"list","data":[{"object":"model","id":"bad@id"}]}),
        json!({"object":"model","data":[]}),
        json!({"object":"list","data":[{"object":"file","id":"x"}]}),
    ] {
        assert!(matches!(
            openai_responses_compatible::discover_model_ids(
                &ModelsHttp(body),
                request(),
                "kimi",
                false
            )
            .await,
            Err(ProviderError::DiscoveryResponse(_))
        ));
    }
}

#[tokio::test]
async fn volcengine_ark_discovery_reads_only_the_channel_status() {
    let body = json!({"object":"list","data":[
        {"object":"model","id":"active-vlm","task_type":["text_generation","visual_question_answering"]},
        {"object":"model","id":"retiring","status":"Retiring","task_type":["text_generation"]},
        {"object":"model","id":"shutdown","status":"Shutdown"}
    ]});
    let request =
        || HttpRequest::new(reqwest::Method::GET, "https://example.test/api/v3/models");
    let (models, _) = openai_responses_compatible::discover_model_ids(
        &ModelsHttp(body.clone()),
        request(),
        "doubao",
        true,
    )
    .await
    .unwrap();
    let model = |id: &str| {
        models
            .iter()
            .find(|model| model.provider_model_id == id)
            .unwrap()
    };
    assert!(models.iter().all(|model| model.api_types.is_none()));
    assert_eq!(model("active-vlm").availability, ModelAvailability::Available);
    for id in ["retiring", "shutdown"] {
        assert_eq!(model(id).availability, ModelAvailability::Unavailable);
        assert!(model(id).deprecated);
    }
    let (models, _) =
        openai_responses_compatible::discover_model_ids(&ModelsHttp(body), request(), "doubao", false)
            .await
            .unwrap();
    assert!(models
        .iter()
        .all(|model| model.availability == ModelAvailability::Available));
}

#[tokio::test]
async fn llama_cpp_prefers_per_slot_windows_and_never_uses_the_training_limit() {
    let body = ModelsHttp(json!({"object":"list","data":[
        {"id":"a","meta":{"n_ctx":32768,"n_ctx_train":262144}},
        {"id":"b","meta":{"n_ctx":16384,"n_ctx_train":262144},"context_length":262144},
        {"id":"c","meta":{"n_ctx_train":262144}},
        {"id":"d","meta":{"n_ctx":0},"context_length":4096},
        {"id":"e","meta":{"n_ctx":-1},"max_model_len":8192},
        {"id":"f","meta":{"n_ctx":"32768"},"max_context_length":16384},
        {"id":"g","meta":{"n_ctx":0.5}},
        {"id":"h","context_length":32768}
    ]}));
    let request = || HttpRequest::new(reqwest::Method::GET, "http://localhost/v1/models");
    let windows = |models: Vec<DiscoveredModel>| {
        models
            .into_iter()
            .map(|m| m.max_context_tokens)
            .collect::<Vec<_>>()
    };
    let (models, _) = openai_responses_compatible::discover_model_ids(
        &body,
        request(),
        LLAMA_CPP_PROFILE_ID,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        windows(models),
        [
            Some(32768),
            Some(16384),
            None,
            Some(4096),
            Some(8192),
            Some(16384),
            None,
            Some(32768)
        ]
    );
    let (other, _) =
        openai_responses_compatible::discover_model_ids(&body, request(), "openai", false)
            .await
            .unwrap();
    assert_eq!(&windows(other)[..2], &[None, Some(262144)]);
}

#[tokio::test]
async fn local_models_discovery_reads_what_each_model_cannot_do() {
    let body = json!({"object":"list","data":[
        {"object":"model","id":"qwen3.5-4b","context_length":16384,
         "buckyos":{"engine":"llama.cpp","unsupported_features":["vision","web_search"]}},
        {"object":"model","id":"other"}
    ]});
    let request = HttpRequest::new(
        reqwest::Method::GET,
        "http://127.0.0.1:3180/kapi/local-models/v1/models",
    );
    let (models, _) = openai_responses_compatible::discover_model_ids(
        &ModelsHttp(body),
        request,
        "buckyos-local",
        false,
    )
    .await
    .unwrap();
    let model = |id: &str| models.iter().find(|model| model.provider_model_id == id).unwrap();
    assert_eq!(
        model("qwen3.5-4b").unsupported_features,
        BTreeSet::from(["vision".to_owned(), "web_search".to_owned()])
    );
    assert_eq!(model("qwen3.5-4b").max_context_tokens, Some(16384));
    assert!(model("other").unsupported_features.is_empty());
}

#[test]
fn claude_account_models_are_matched_with_every_declared_preset() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let codecs = providers.codecs();
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "claude")
        .unwrap();
    let ids = [
        "claude-fable-5-2",
        "claude-fable-5-1",
        "claude-fable-5",
        "claude-opus-5-5",
        "claude-opus-5",
        "claude-opus-4-8",
        "claude-opus-4-7",
        "claude-opus-4-6",
        "claude-opus-4-5-20251101",
        "claude-sonnet-5",
        "claude-sonnet-4-6",
        "claude-sonnet-4-5-20250929",
        "claude-haiku-4-5-20251001",
    ];
    let inv = InventoryBuilder::build(
        profile,
        &instance(profile, "c"),
        discovery(&ids),
        &catalog,
        &codecs,
    )
    .unwrap();
    assert!(
        inv.unmatched_models.is_empty(),
        "{:?}",
        inv.unmatched_models
    );
    assert!(
        inv.unavailable_presets.is_empty(),
        "{:?}",
        inv.unavailable_presets
    );
    assert_eq!(inv.models.len(), ids.len());
    assert!(inv
        .models
        .iter()
        .all(|m| m.pricing.is_some() && !m.variants.is_empty()));
}

#[test]
fn models_added_on_2026_11_16_close_the_discovery_to_route_loop() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let codecs = providers.codecs();
    let mut inventories = Vec::new();
    for (profile_id, instance_name, ids, presets) in [
        (
            "gemini",
            "g",
            &["gemini-4-carbon", "gemini-4-hydrogen"][..],
            &[
                ("gemini-4-carbon", &["low", "medium", "high"][..]),
                ("gemini-4-hydrogen", &["low", "medium", "high", "xhigh"][..]),
            ][..],
        ),
        (
            "claude",
            "c",
            &["claude-fable-5-2"][..],
            &[(
                "claude-fable-5-2",
                &["low", "medium", "high", "xhigh", "max"][..],
            )][..],
        ),
    ] {
        let profile = providers
            .profiles()
            .find(|p| p.provider_profile_id == profile_id)
            .unwrap();
        let inv = InventoryBuilder::build(
            profile,
            &instance(profile, instance_name),
            discovery(ids),
            &catalog,
            &codecs,
        )
        .unwrap();
        assert!(
            inv.unmatched_models.is_empty(),
            "{:?}",
            inv.unmatched_models
        );
        assert!(
            inv.unavailable_presets.is_empty(),
            "{:?}",
            inv.unavailable_presets
        );
        for (id, efforts) in presets {
            let model = inv
                .models
                .iter()
                .find(|model| model.provider_model_id == *id)
                .unwrap();
            assert!(model.pricing.is_some(), "{id}");
            assert_eq!(
                model
                    .variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect::<BTreeSet<_>>(),
                efforts
                    .iter()
                    .map(|effort| format!("reasoning-{effort}"))
                    .collect::<BTreeSet<_>>(),
                "{id}"
            );
        }
        inventories.push(inv.as_model_inventory());
    }
    let registry = crate::service::builtin_registry_for_test(&catalog, &inventories);
    for (path, expected) in [
        ("llm.plan", "claude-fable-5-2:reasoning-high@c"),
        ("llm.gemini-pro", "gemini-4-carbon:reasoning-high@g"),
        ("llm.gemini-flash", "gemini-4-hydrogen:reasoning-high@g"),
        // Media understanding takes Gemini Flash at :low (2026-11-30 table).
        ("llm.media", "gemini-4-hydrogen:reasoning-low@g"),
        ("llm.explore", "gemini-4-hydrogen:reasoning-high@g"),
        ("llm.fallback", "gemini-4-hydrogen:reasoning-high@g"),
        (
            "llm.gemini-4-hydrogen:xhigh",
            "gemini-4-hydrogen:reasoning-xhigh@g",
        ),
    ] {
        let candidates = registry
            .resolve_candidates(path, ApiType::Llm)
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| candidate.model.exact_model.to_string())
            .collect::<Vec<_>>();
        assert_eq!(candidates, [expected], "{path}");
    }
}

#[test]
fn cn_vendor_models_reviewed_on_2026_11_16_close_the_discovery_to_route_loop() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let codecs = providers.codecs();
    let mut inventories = Vec::new();
    for (profile_id, instance_name, ids, presets) in [
        (
            "bailian",
            "q",
            &["qwen4-max"][..],
            &[("qwen4-max", "qwen4-max", &["none", "low", "high", "xhigh"][..])][..],
        ),
        (
            "kimi",
            "k",
            &["kimi-k3.1-pro-highspeed"][..],
            &[(
                "kimi-k3.1-pro-highspeed",
                "kimi-k3.1-pro-highspeed",
                &["low", "high", "max"][..],
            )][..],
        ),
        (
            "minimax",
            "m",
            &["MiniMax-M3.1-Flash"][..],
            &[(
                "MiniMax-M3.1-Flash",
                "MiniMax-M3.1-Flash",
                &["low", "medium", "high", "xhigh", "max"][..],
            )][..],
        ),
        (
            "doubao",
            "d",
            &[
                "doubao-seed-2-1-pro-260915",
                "doubao-seed-evolving",
                "doubao-seed-2-0-mini-260428",
                "deepseek-v4-1-flash-261017",
                "deepseek-v4-1-flash-economy-261017",
            ][..],
            &[
                ("doubao-seed-2-1-pro-260915", "doubao-seed-2.1-pro", &["none", "low", "medium", "high"][..]),
                ("doubao-seed-evolving", "doubao-seed-evolving", &["none", "low", "medium", "high"][..]),
                ("doubao-seed-2-0-mini-260428", "doubao-seed-2.0-mini", &["none", "low", "medium", "high"][..]),
                (
                    "deepseek-v4-1-flash-261017",
                    "deepseek-v4.1-flash",
                    &["none", "low", "high", "max"][..],
                ),
                (
                    "deepseek-v4-1-flash-economy-261017",
                    "deepseek-v4.1-flash-economy",
                    &["none", "low", "high", "max"][..],
                ),
            ][..],
        ),
    ] {
        let profile = providers
            .profiles()
            .find(|p| p.provider_profile_id == profile_id)
            .unwrap();
        let mut config = instance(profile, instance_name);
        at_official_url(
            &mut config,
            matches!(profile_id, "kimi" | "minimax").then_some("china"),
        );
        let inv = InventoryBuilder::build(
            profile,
            &config,
            discovery(ids),
            &catalog,
            &codecs,
        )
        .unwrap();
        assert!(
            inv.unmatched_models.is_empty(),
            "{:?}",
            inv.unmatched_models
        );
        assert!(
            inv.unavailable_presets
                .iter()
                .all(|preset| !ids.contains(&preset.provider_model_id.as_str())),
            "{:?}",
            inv.unavailable_presets
        );
        for (id, origin, efforts) in presets {
            let model = inv
                .models
                .iter()
                .find(|model| model.provider_model_id == *id)
                .unwrap();
            assert_eq!(model.origin_model_id, *origin, "{id}");
            // DeepSeek on Ark is a third-party channel: no ratio price.
            assert_eq!(
                model.pricing.is_some(),
                model.model_driver_id != "deepseek",
                "{id}"
            );
            assert_eq!(
                model
                    .variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect::<BTreeSet<_>>(),
                efforts
                    .iter()
                    .map(|effort| format!("reasoning-{effort}"))
                    .collect::<BTreeSet<_>>(),
                "{id}"
            );
        }
        inventories.push(inv.as_model_inventory());
    }
    let registry = crate::service::builtin_registry_for_test(&catalog, &inventories);
    let resolve = |path: &str| {
        registry
            .resolve_candidates(path, ApiType::Llm)
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| candidate.model.exact_model.to_string())
            .collect::<BTreeSet<_>>()
    };
    for (path, expected) in [
        ("llm.qwen-max", &["qwen4-max:reasoning-high@q"][..]),
        ("llm.qwen4-max:xhigh", &["qwen4-max:reasoning-xhigh@q"][..]),
        (
            "llm.kimi-flagship-highspeed",
            &["kimi-k3.1-pro-highspeed:reasoning-max@k"][..],
        ),
        ("llm.kimi-flagship", &[][..]),
        (
            "llm.minimax-standard",
            &["MiniMax-M3.1-Flash:reasoning-max@m"][..],
        ),
        (
            "llm.minimax-highspeed",
            &["MiniMax-M3.1-Flash:reasoning-low@m"][..],
        ),
        ("llm.doubao-pro", &["doubao-seed-evolving:reasoning-high@d"][..]),
        (
            "llm.deepseek-flash",
            &[
                "deepseek-v4-1-flash-261017:reasoning-high@d",
                "deepseek-v4-1-flash-economy-261017:reasoning-high@d",
            ][..],
        ),
    ] {
        assert_eq!(
            resolve(path),
            expected
                .iter()
                .map(|id| id.to_string())
                .collect::<BTreeSet<_>>(),
            "{path}"
        );
    }
    for (provider, region, model, input, output, cache) in [
        ("bailian", Some("cn-beijing"), "qwen4-max", 1e-5, 3e-5, 5e-7),
        ("kimi", Some("china"), "kimi-k3.1-pro-highspeed", 2.6e-5, 1.36e-4, 1.3e-6),
        ("minimax", Some("china"), "MiniMax-M3.1-Flash", 1e-6, 4e-6, 1e-7),
        ("doubao", Some("cn-beijing"), "doubao-seed-2-1-pro-260915", 6e-6, 3e-5, 1.2e-6),
    ] {
        let pricing = price(&catalog, provider, region, model);
        assert_eq!(pricing.currency, "CNY", "{model}");
        assert!(close(pricing.input_token, input), "{model}");
        assert!(close(pricing.output_token, output), "{model}");
        assert!(close(pricing.cache_input_token, cache), "{model}");
    }
    assert!(inventory_price(
        &catalog,
        "doubao",
        Some("cn-beijing"),
        "deepseek-v4-1-flash-economy-261017"
    )
    .is_none());
    let flash = price(&catalog, "minimax", Some("global"), "MiniMax-M3.1-Flash");
    assert_eq!(flash.currency, "USD");
    assert!(close(flash.input_token, 1.5e-7) && close(flash.output_token, 6e-7));
    for retired in ["MiniMax-M2.7", "MiniMax-M2.5", "MiniMax-M2.1", "MiniMax-M2"] {
        assert!(
            catalog.relative_pricing("minimax", retired).is_none(),
            "{retired} is retired on the native channel but still carries pricing"
        );
    }
}

#[test]
fn doubao_seed_thinking_presets_follow_official_efforts_on_both_ark_channels() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let codecs = providers.codecs();
    let thinking = ["none", "low", "medium", "high"];
    let mut inventories = Vec::new();
    for (profile_id, instance_name, models) in [
        (
            "doubao",
            "d",
            &[
                ("doubao-seed-2-1-pro-260915", &thinking[..]),
                ("doubao-seed-2-1-lite-260915", &thinking[..]),
                ("doubao-seed-2-1-turbo-260628", &thinking[..]),
                ("doubao-seed-evolving", &thinking[..]),
                ("doubao-seed-2-0-lite-260428", &thinking[..]),
                ("doubao-seed-2-0-mini-260428", &thinking[..]),
                ("doubao-seed-2-0-code-preview-260215", &thinking[..]),
                ("doubao-seed-character-260628", &[][..]),
                ("doubao-seed-translation-250915", &[][..]),
            ][..],
        ),
        (
            "doubao-agent-plan",
            "p",
            &[
                ("doubao-seed-2.0-mini", &thinking[..]),
                ("doubao-seed-2.0-lite", &thinking[..]),
                ("doubao-seed-2.1-lite", &thinking[..]),
                ("doubao-seed-2.1-turbo", &thinking[..]),
                ("doubao-seed-2.1-pro", &thinking[..]),
                ("doubao-seed-evolving", &thinking[..]),
            ][..],
        ),
    ] {
        let profile = providers
            .profiles()
            .find(|p| p.provider_profile_id == profile_id)
            .unwrap();
        let ids = models.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let inv = InventoryBuilder::build(
            profile,
            &instance(profile, instance_name),
            discovery(&ids),
            &catalog,
            &codecs,
        )
        .unwrap();
        assert!(
            inv.unmatched_models.is_empty(),
            "{:?}",
            inv.unmatched_models
        );
        assert!(
            inv.unavailable_presets
                .iter()
                .all(|preset| !ids.contains(&preset.provider_model_id.as_str())),
            "{profile_id}: {:?}",
            inv.unavailable_presets
        );
        for (id, efforts) in models {
            let model = inv
                .models
                .iter()
                .find(|model| model.provider_model_id == *id)
                .unwrap();
            assert_eq!(
                model
                    .variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect::<BTreeSet<_>>(),
                efforts
                    .iter()
                    .map(|effort| format!("reasoning-{effort}"))
                    .collect::<BTreeSet<_>>(),
                "{profile_id}/{id}"
            );
        }
        inventories.push(inv.as_model_inventory());
        let rules = catalog.provider_rules(profile_id).unwrap();
        for (variant, wire) in [
            ("reasoning-none", "minimal"),
            ("reasoning-low", "low"),
            ("reasoning-medium", "medium"),
            ("reasoning-high", "high"),
        ] {
            let rule = rules
                .variants
                .iter()
                .find(|rule| rule.model_driver == "doubao" && rule.variant == variant)
                .unwrap();
            assert_eq!(rule.provider_options["reasoning"]["effort"], wire, "{profile_id}");
        }
    }
    for (driver, model, default) in [
        ("doubao", "doubao-seed-2.1-pro", "high"),
        ("doubao", "doubao-seed-evolving", "high"),
        ("doubao", "doubao-seed-2.0-mini", "medium"),
        ("doubao", "doubao-seed-2.0-code-preview", "medium"),
        ("doubao", "doubao-seed-character", "native"),
    ] {
        assert_eq!(
            catalog
                .llm_model(driver, model)
                .unwrap()
                .semantics
                .default_effort
                .as_str(),
            default,
            "{model}"
        );
    }
    let registry = crate::service::builtin_registry_for_test(&catalog, &inventories);
    for (path, expected) in [
        (
            "llm.doubao-pro",
            &[
                "doubao-seed-evolving:reasoning-high@d",
                "doubao-seed-evolving:reasoning-high@p",
            ][..],
        ),
        (
            "llm.doubao-mini",
            &[
                "doubao-seed-2-0-mini-260428:reasoning-none@d",
                "doubao-seed-2.0-mini:reasoning-none@p",
            ][..],
        ),
        (
            "llm.doubao-code",
            &["doubao-seed-2-0-code-preview-260215:reasoning-medium@d"][..],
        ),
        (
            "llm.doubao-seed-2-1-pro",
            &[
                "doubao-seed-2-1-pro-260915:reasoning-high@d",
                "doubao-seed-2.1-pro:reasoning-high@p",
            ][..],
        ),
        (
            "llm.doubao-seed-2-0-mini:low",
            &[
                "doubao-seed-2-0-mini-260428:reasoning-low@d",
                "doubao-seed-2.0-mini:reasoning-low@p",
            ][..],
        ),
    ] {
        assert_eq!(
            registry
                .resolve_candidates(path, ApiType::Llm)
                .unwrap()
                .candidates
                .into_iter()
                .map(|candidate| candidate.model.exact_model.to_string())
                .collect::<BTreeSet<_>>(),
            expected
                .iter()
                .map(|id| id.to_string())
                .collect::<BTreeSet<_>>(),
            "{path}"
        );
    }
}

#[test]
fn invalid_exact_and_cached_presets_are_rejected_and_unmapped_presets_diagnosed() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let codecs = providers.codecs();
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "bailian")
        .unwrap();
    let inv = InventoryBuilder::build(
        profile,
        &instance(profile, "q"),
        discovery(&["qwen3.8-2.4t-a95b"]),
        &catalog,
        &codecs,
    )
    .unwrap();
    let registry = crate::service::builtin_registry_for_test(&catalog, &[inv.as_model_inventory()]);
    assert!(registry
        .resolve_candidates("qwen3.8-2.4t-a95b:reasoning-high@q", ApiType::Llm)
        .is_err());
    let mut cached: ProviderInventorySnapshot =
        serde_json::from_value(serde_json::to_value(inv).unwrap()).unwrap();
    cached.models[0]
        .variants
        .push(crate::model::InventoryModelVariant {
            name: "reasoning-high".into(),
            logical_mounts: vec![],
        });
    assert!(crate::model::ModelRegistry::build(
        &catalog,
        &[cached.as_model_inventory()],
        vec![],
        Default::default()
    )
    .is_err());
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "gemini")
        .unwrap();
    let inv = InventoryBuilder::build(
        profile,
        &instance(profile, "g"),
        discovery(&["gemini-2.5-flash"]),
        &catalog,
        &codecs,
    )
    .unwrap();
    assert_eq!(
        inv.models[0]
            .variants
            .iter()
            .map(|variant| variant.name.as_str())
            .collect::<Vec<_>>(),
        vec!["reasoning-high", "reasoning-low", "reasoning-medium"]
    );
    assert!(inv.unavailable_presets.is_empty());
    assert!(inv.unmatched_models.is_empty());
}

#[test]
fn glm_supplements_use_effective_catalog_and_never_resurrect_dynamic_llms() {
    use crate::catalog::CatalogKind;
    use crate::settings::{MetadataFile, MetadataSource};
    let mut rules: Value = builtin_catalog_document(CatalogKind::ProviderRules, "glm");
    rules["static_inventory_models"] = json!(["glm-image", "glm-5.1"]);
    rules["models"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"glm-image","exclude":true}));
    // Replace the existing entry, keeping exact ids unique.
    let mut seen = BTreeSet::new();
    rules["models"].as_array_mut().unwrap().reverse();
    rules["models"]
        .as_array_mut()
        .unwrap()
        .retain(|m| seen.insert(m["id"].as_str().unwrap().to_owned()));
    let catalog = MetadataSources {
        builtin: load_builtin_metadata().unwrap(),
        system_config: vec![MetadataFile::parse(
            MetadataSource::SystemConfig,
            CatalogKind::ProviderRules,
            serde_json::to_vec(&rules).unwrap(),
        )
        .unwrap()],
        ..Default::default()
    }
    .build_snapshot(
        crate::settings::BUILTIN_CATALOG_REVISION_SEQ,
        &Default::default(),
    )
    .unwrap();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "glm")
        .unwrap();
    let inv = InventoryBuilder::build(
        profile,
        &instance(profile, "g"),
        discovery(&[]),
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    assert!(inv.models.is_empty());
    assert!(inv.unmatched_models.is_empty());
}

#[tokio::test]
async fn fal_discovers_traceable_price_quotes_without_inventing_billable_units() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "fal")
        .unwrap();
    let instance = instance(profile, "fal");
    let discovery = fal::FalPricingDiscovery {
        inventory: Arc::new(CatalogOnlyDiscovery::new(discovery(&["fal-ai/esrgan"]))),
        transport: Arc::new(ModelsHttp(
            json!({"prices":[{"endpoint_id":"fal-ai/esrgan","unit":"image","currency":"USD","unit_price":0.025}],"has_more":false,"next_cursor":null}),
        )),
    };
    let credential = ResolvedCredential::fal_key("secret://test", "secret").unwrap();
    let discovered = discovery
        .discover(&DiscoveryContext {
            profile,
            instance: &instance,
            credential: &credential,
        })
        .await
        .unwrap();
    let price = discovered.models[0].pricing.as_ref().unwrap();
    assert_eq!(price.estimated_cost, Some(0.025));
    assert!(price.source_url.is_some());
    assert!(price.verified_at.is_some());
    assert!(crate::execution::PinnedPricingSnapshot::from_pricing(
        price,
        None,
        std::time::SystemTime::now()
    )
    .unwrap()
    .is_none());
}

#[test]
fn provider_normalization_is_scoped_and_reports_collisions() {
    struct Normalizing;
    #[async_trait]
    impl ProviderDiscovery for Normalizing {
        fn match_model_driver(&self, id: &str, catalog: &CatalogSnapshot) -> ProviderModelMatch {
            let Some(id) = id.strip_prefix("stable/") else {
                return ProviderModelMatch::NotHandled;
            };
            match catalog.find_by_normalized_id(id, |id| id.to_lowercase().replace('.', "-")) {
                Ok(id) => ProviderModelMatch::Matched(id),
                Err(reason) => ProviderModelMatch::Failed(reason),
            }
        }
        async fn discover(
            &self,
            _: &DiscoveryContext<'_>,
        ) -> ProviderResult<ProviderDiscoverySnapshot> {
            unreachable!()
        }
    }
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "openai")
        .unwrap();
    let inv = InventoryBuilder::build_with_matcher(
        profile,
        &instance(profile, "o"),
        discovery(&["stable/gpt-5-6"]),
        &catalog,
        &providers.codecs(),
        Some(&Normalizing),
    )
    .unwrap();
    assert_eq!(inv.models[0].origin_model_id, "gpt-5.6");
    let collision=crate::catalog::CatalogSnapshot::build(1,crate::catalog::CatalogDocuments {model_drivers:vec![serde_json::from_value(json!({"format":"buckyos.aicc.model-driver-catalog","schema_version":2,"schema_revision":0,"model_driver_id":"collision","models":[{"id":"x-5.1","api_types":["image.txt2img"]},{"id":"x-5-1","api_types":["image.txt2img"]}],"specs":[]})).unwrap()],..Default::default()},&Default::default()).unwrap();
    assert!(
        matches!(Normalizing.match_model_driver("stable/x-5-1",&collision),ProviderModelMatch::Failed(ModelMatchFailure::Ambiguous{candidates}) if candidates.len()==2)
    );
}

#[test]
fn domestic_prices_do_not_fill_global_regions() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|p| p.provider_profile_id == "glm")
        .unwrap();
    let mut instance = instance(profile, "glm");
    for region in ["china", "global"] {
        at_official_url(&mut instance, Some(region));
        let inv = InventoryBuilder::build(
            profile,
            &instance,
            discovery(&["glm-5.3"]),
            &catalog,
            &providers.codecs(),
        )
        .unwrap();
        assert!(
            inv.models
                .iter()
                .find(|m| m.provider_model_id == "glm-5.3")
                .unwrap()
                .pricing
                .is_some()
                == (region == "china")
        );
    }
}

#[test]
fn builtin_media_models_mount_their_default_families() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    for (provider_id, discovered_id, expected_origin_id, mount, api_type, operation) in [
        (
            "doubao",
            "doubao-seedream-4-0-20260415",
            "doubao-seedream-4.0",
            "image.txt2img.seedream",
            "image.txt2img",
            "ark.images.generate",
        ),
        (
            "doubao-agent-plan",
            "doubao-seedream-5.0-flash",
            "doubao-seedream-5.0-flash",
            "image.txt2img.seedream",
            "image.txt2img",
            "ark.images.generate",
        ),
        (
            "doubao",
            "doubao-seedance-2-5-260628",
            "doubao-seedance-2-5-260628",
            "video.generate.seedance",
            "video.generate",
            "ark.contents.generate",
        ),
        (
            "doubao-agent-plan",
            "doubao-seedance-2.5",
            "doubao-seedance-2.5",
            "video.edit.doubao",
            "video.edit",
            "ark.contents.generate",
        ),
        (
            "minimax",
            "MiniMax-H3",
            "MiniMax-H3",
            "video.generate.minimax_h3",
            "video.generate",
            "video_generation.v2.create",
        ),
        (
            "glm",
            "vidu2-image",
            "vidu2-image",
            "video.generate.vidu",
            "video.generate",
            "videos.generate",
        ),
    ] {
        let profile = providers
            .profiles()
            .find(|profile| profile.provider_profile_id == provider_id)
            .unwrap();
        let inventory = InventoryBuilder::build(
            profile,
            &instance(profile, provider_id),
            discovery(&[discovered_id]),
            &catalog,
            &providers.codecs(),
        )
        .unwrap();
        let model = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == discovered_id)
            .unwrap();
        assert_eq!(model.origin_model_id, expected_origin_id);
        assert!(model.logical_mounts.contains(&mount.to_owned()));
        assert_eq!(
            model.operation_ids().get(api_type).map(String::as_str),
            Some(operation)
        );
        if provider_id == "doubao-agent-plan" {
            assert!(matches!(
                model.identity_source,
                ModelIdentitySource::Catalog
            ));
        }
    }
}

#[test]
fn agent_plan_inventory_uses_model_specific_official_capabilities() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    let profile = providers
        .profiles()
        .find(|profile| profile.provider_profile_id == "doubao-agent-plan")
        .unwrap();
    let rules = catalog.provider_rules("doubao-agent-plan").unwrap();
    let retired = [
        "doubao-seed-2.0-lite",
        "doubao-seed-2.1-turbo",
        "kimi-k2.7-code",
        "minimax-m3",
        "doubao-seedream-5.0-lite",
        "kimi-k2.6",
    ];
    let model_ids = rules
        .static_inventory_models
        .iter()
        .map(String::as_str)
        .chain(["kimi-k2.6"])
        .collect::<Vec<_>>();
    let inventory = InventoryBuilder::build(
        profile,
        &instance(profile, "doubao-agent-plan"),
        discovery(&model_ids),
        &catalog,
        &providers.codecs(),
    )
    .unwrap();
    let api_types = |model_id: &str| {
        inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == model_id)
            .unwrap()
            .api_types
            .iter()
            .copied()
            .collect::<HashSet<_>>()
    };
    assert_eq!(
        inventory
            .models
            .iter()
            .map(|model| model.provider_model_id.as_str())
            .collect::<HashSet<_>>(),
        rules
            .static_inventory_models
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>()
    );
    for retired_id in retired {
        assert!(!rules.static_inventory_models.iter().any(|id| id == retired_id));
    }
    for (model_id, context, output) in [
        ("deepseek-v4.1-flash-economy", 1048576, 393216),
        ("kimi-k3.1-pro", 1048576, 1048576),
    ] {
        let model = inventory
            .models
            .iter()
            .find(|model| model.provider_model_id == model_id)
            .unwrap();
        assert_eq!(model.capabilities["max_context_tokens"], context);
        assert_eq!(model.capabilities["max_output_tokens"], output);
    }
    let text_only = HashSet::from([ApiType::Llm]);
    let vision = HashSet::from([ApiType::Llm, ApiType::VisionOcr, ApiType::VisionCaption]);
    for model_id in ["deepseek-v4-flash", "glm-5.3"] {
        assert_eq!(api_types(model_id), text_only, "{model_id}");
    }
    for model_id in [
        "doubao-seed-2.0-mini",
        "deepseek-v4.1-flash",
        "deepseek-v4.1-flash-economy",
        "glm-5.3-flash",
        "kimi-k2.8-preview",
        "kimi-k3",
        "kimi-k3.1-pro",
    ] {
        assert_eq!(api_types(model_id), vision, "{model_id}");
    }
}

#[test]
fn reviewed_channel_limits_and_glm_variants_are_effective() {
    let catalog = catalog();
    for (provider, driver, model, channel_model, expected) in [
        (
            "sn",
            "mistral",
            "voxtral-small-24b-2507",
            "voxtral-small-24b-2507",
            26214,
        ),
        ("sn", "xai", "grok-4.7", "grok-4.7", 450000),
        ("openrouter", "xai", "grok-4.7", "x-ai/grok-4.7", 450000),
    ] {
        let facts = catalog
            .resolve_model(driver, model)
            .unwrap()
            .semantics
            .capabilities
            .unwrap();
        let rule = catalog
            .resolve_provider_rule(provider, channel_model, &Default::default())
            .unwrap()
            .unwrap();
        let narrowed = rule.action.narrow(&BTreeSet::new(), &facts);
        assert_eq!(narrowed.capabilities["max_output_tokens"], expected);
    }
    let flash = catalog.llm_model("glm", "glm-5.3-flash").unwrap();
    let flashx = catalog.llm_model("glm", "glm-5.3-flashx").unwrap();
    assert_eq!(flash.semantics.spec, "glm-flash");
    assert_eq!(flashx.semantics.spec, "glm-flashx");
    assert_eq!(flash.semantics.default_effort.as_str(), "max");
    for provider in ["doubao", "doubao-agent-plan"] {
        assert!(!catalog
            .provider_rules(provider)
            .unwrap()
            .variants
            .iter()
            .any(|variant| {
                variant.model_driver == "glm"
                    && variant.variant == "reasoning-medium"
                    && serde_json::to_string(&variant.match_rule)
                        .unwrap()
                        .contains("glm-5.3-flash")
            }));
    }
    let pricing = price(&catalog, "kimi", Some("china"), "kimi-k3.1-pro");
    let snapshot = crate::execution::PinnedPricingSnapshot::from_pricing(
        &pricing,
        None,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap();
    let cost = snapshot
        .completion_cost(&buckyos_api::AiUsage {
            input_tokens: Some(1_000_000),
            output_tokens: Some(1_000_000),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(cost.currency, "CNY");
    assert!((cost.amount - 81.0).abs() < 1e-9);
}

#[test]
fn official_direct_providers_have_price_items_and_nothing_else_does() {
    let catalog = catalog();
    for provider in [
        "bailian",
        "claude",
        "deepseek",
        "doubao",
        "doubao-speech",
        "fal",
        "gemini",
        "glm",
        "kimi",
        "minimax",
        "openai",
        "typesafe",
    ] {
        assert!(
            catalog.provider_pricing(provider).is_some(),
            "{provider} has no price item"
        );
    }
    for provider in ["doubao-agent-plan", "openrouter", "sn", "zone-aicc", "custom"] {
        assert!(catalog.provider_pricing(provider).is_none(), "{provider}");
    }
    assert!(close(
        price(&catalog, "openai", None, "gpt-5.6").input_token,
        4e-6
    ));
    let astra = price(&catalog, "openai", None, "gpt-6-astra");
    assert!(close(astra.cache_write_input_token, 1.25e-5));
    assert_eq!(
        astra.source_url.as_deref(),
        Some("https://developers.openai.com/api/docs/models/gpt-6.1-terra")
    );
}

#[test]
fn builtin_metadata_carries_no_price_and_price_items_have_provenance() {
    for file in load_builtin_metadata().unwrap() {
        assert_ne!(file.kind, crate::catalog::CatalogKind::ProviderPricing);
        let value: Value = serde_json::from_slice(&file.contents).unwrap();
        assert!(value.get("model_pricing").is_none());
    }
    let mut entries = 0;
    for file in crate::catalog::pulled_pricing_files() {
        let pricing: crate::catalog::ProviderPricingCatalog =
            serde_json::from_slice(&file.contents).unwrap();
        for entry in &pricing.pricing_basis {
            entries += 1;
            assert!(entry.source_url.starts_with("https://"), "{entry:?}");
            assert_eq!(entry.verified_at.len(), 10, "{entry:?}");
        }
    }
    assert_eq!(entries, 32);
}

/// Owner 11-29: Bailian Singapore's prices do not follow the China ratios,
/// so it has no basis for now and its models stay unpriced.
#[test]
fn bailian_singapore_has_no_ratio_price_and_other_regions_keep_theirs() {
    let catalog = catalog();
    let model = "qwen3.7-plus";
    assert!(inventory_price(&catalog, "bailian", Some("ap-southeast-1"), model).is_none());
    for region in ["cn-beijing", "us-east-1", "cn-hongkong"] {
        assert!(
            inventory_price(&catalog, "bailian", Some(region), model).is_some(),
            "{region}"
        );
    }
}

#[test]
fn corrected_provider_prices_match_official_billing_dimensions() {
    let catalog = catalog();

    for (model, input, output, cache, write) in [
        ("gpt-6.1-sol", 2e-6, 1e-5, 1e-7, 2.5e-6),
        ("gpt-6.1-terra", 1e-6, 5e-6, 5e-8, 1.25e-6),
        ("gpt-6.2-sol", 2e-6, 1e-5, 1e-7, 2.5e-6),
        ("gpt-6.2-astra", 8e-6, 4e-5, 4e-7, 1e-5),
        ("gpt-6.3-astra", 8e-6, 4e-5, 4e-7, 1e-5),
    ] {
        let pricing = price(&catalog, "openai", None, model);
        assert!(close(pricing.input_token, input), "{model}");
        assert!(close(pricing.output_token, output), "{model}");
        assert!(close(pricing.cache_input_token, cache), "{model}");
        assert!(close(pricing.cache_write_input_token, write), "{model}");
        assert_eq!(pricing.verified_at.as_deref(), Some("2026-10-26"));
        let tiers = pricing.tiers.as_ref().unwrap();
        assert_eq!(tiers.dimension, crate::catalog::TierDimension::InputTokens);
        assert_eq!(tiers.mode, crate::catalog::TierMode::Volume);
        assert_eq!(tiers.steps[0].up_to, Some(272_001));
        assert_eq!(tiers.steps[1].up_to, None);
        assert!(close(tiers.steps[1].input_token, input * 2.0), "{model}");
        assert!(close(tiers.steps[1].output_token, output * 1.5), "{model}");
        assert!(close(tiers.steps[1].cache_input_token, cache * 2.0), "{model}");
        assert!(close(tiers.steps[1].cache_write_input_token, write * 2.0), "{model}");
    }

    let astra = price(&catalog, "openai", None, "gpt-6.3-astra");
    let pinned = crate::execution::PinnedPricingSnapshot::from_pricing(
        &astra,
        None,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap();
    for (tokens, expected) in [(272_000, 2.216), (272_001, 4.412016)] {
        let cost = pinned
            .completion_cost(&buckyos_api::AiUsage {
                input_tokens: Some(tokens),
                output_tokens: Some(1_000),
                ..Default::default()
            })
            .unwrap();
        assert!((cost.amount - expected).abs() < 1e-12, "{tokens}");
    }

    let healthcare = price(&catalog, "openai", None, "gpt-6.3-astra-healthcare");
    assert!(close(healthcare.input_token, 8e-6));
    assert!(close(healthcare.output_token, 4e-5));
    assert!(close(healthcare.cache_input_token, 4e-7));
    assert!(close(healthcare.cache_write_input_token, 1e-5));
    assert!(healthcare.tiers.is_none());

    let haiku = price(&catalog, "claude", None, "claude-haiku-5-5");
    let tiers = haiku.tiers.as_ref().unwrap();
    assert_eq!(tiers.dimension, crate::catalog::TierDimension::InputTokens);
    assert_eq!(tiers.mode, crate::catalog::TierMode::Volume);
    assert_eq!(tiers.steps[0].up_to, Some(100_001));
    assert!(close(tiers.steps[0].input_token, 1e-7));
    assert!(close(tiers.steps[0].output_token, 5e-7));
    assert!(close(tiers.steps[0].cache_input_token, 1e-8));
    assert!(close(tiers.steps[0].cache_write_input_token, 1.25e-7));
    assert!(close(tiers.steps[0].cache_write_1h_input_token, 2e-7));
    assert_eq!(tiers.steps[1].up_to, None);
    assert!(close(tiers.steps[1].input_token, 5e-7));
    assert!(close(tiers.steps[1].output_token, 2.5e-6));
    assert!(close(tiers.steps[1].cache_input_token, 5e-8));
    assert!(close(tiers.steps[1].cache_write_input_token, 6.25e-7));
    assert!(close(tiers.steps[1].cache_write_1h_input_token, 1e-6));
    let pricing = crate::execution::PinnedPricingSnapshot::from_pricing(
        &haiku,
        None,
        std::time::SystemTime::now(),
    )
    .unwrap()
    .unwrap();
    let low = pricing
        .completion_cost(&buckyos_api::AiUsage {
            input_tokens: Some(100_000),
            output_tokens: Some(1_000),
            ..Default::default()
        })
        .unwrap();
    assert!((low.amount - 0.0105).abs() < 1e-12);
    let high = pricing
        .completion_cost(&buckyos_api::AiUsage {
            input_tokens: Some(200_000),
            output_tokens: Some(1_000),
            ..Default::default()
        })
        .unwrap();
    assert!((high.amount - 0.1025).abs() < 1e-12);

    assert!(catalog.provider_pricing("doubao-agent-plan").is_none());

    let seedream = price(&catalog, "doubao", None, "doubao-seedream-4-0-20260415");
    assert_eq!(seedream.unit, Some(crate::catalog::PricingUnit::Image));
    assert!(close(seedream.amount, 0.2));
    // The speech models are priced by Doubao Speech, never by the Ark card.
    assert!(inventory_price(&catalog, "doubao", None, "doubao-seed-tts-2.0").is_none());
    assert!(close(
        price(&catalog, "doubao-speech", None, "doubao-seed-tts-2.0").amount,
        3e-4
    ));

    let rembg = price(&catalog, "fal", None, "fal-ai/imageutils/rembg");
    assert_eq!(rembg.amount, Some(0.0));

    // The Veo 3.1 previews were shut down on the Gemini API on 2026-10-22; they
    // must not linger as priced entries that discovery can still advertise.
    for retired in [
        "veo-3.1-generate-preview",
        "veo-3.1-fast-generate-preview",
        "veo-3.1-lite-generate-preview",
    ] {
        assert!(
            catalog.relative_pricing("gemini", retired).is_none(),
            "{retired} is retired but still carries pricing"
        );
    }
    let omni = price(&catalog, "gemini", None, "gemini-omni-1.1-flash");
    assert!(close(omni.input_token, 1.5e-6));
    assert!(close(omni.output_token, 9e-6));

    let k3 = price(&catalog, "kimi", Some("china"), "kimi-k3");
    assert!(close(k3.cache_write_input_token, 2e-5));
    assert!(close(k3.cache_write_1h_input_token, 4e-5));

    let h3 = price(&catalog, "minimax", Some("china"), "MiniMax-H3");
    assert!(close(h3.amount, 0.5));
    assert!(h3.rules.iter().any(|rule| close(Some(rule.amount), 0.8)));
    assert_eq!(
        h3.source_url.as_deref(),
        Some("https://platform.minimaxi.com/docs/guides/pricing-paygo")
    );
    let h3_max = price(&catalog, "minimax", Some("china"), "MiniMax-H3-Max");
    assert!(h3_max.rules.iter().any(|rule| close(Some(rule.amount), 0.33)));
}

#[test]
fn domestic_currency_never_matches_global_and_minimax_vision_matches_contract() {
    let catalog = catalog();
    for (provider, model) in [
        ("glm", "glm-5.3"),
        ("minimax", "MiniMax-M3"),
        ("kimi", "kimi-k3"),
    ] {
        let pricing = inventory_price(&catalog, provider, Some("global"), model);
        assert!(
            pricing.is_none_or(|pricing| pricing.value.currency != "CNY"),
            "{provider}/{model}"
        );
    }
    let registry = builtin_provider_registry(&catalog).unwrap();
    let profile = registry
        .profiles()
        .find(|profile| profile.provider_profile_id == "minimax")
        .unwrap();
    let inventory = InventoryBuilder::build(
        profile,
        &instance(profile, "minimax"),
        discovery(&["MiniMax-M3", "MiniMax-M2.7"]),
        &catalog,
        &registry.codecs(),
    )
    .unwrap();
    for model in &inventory.models {
        assert_eq!(
            model.api_types.contains(&ApiType::VisionCaption),
            model.provider_model_id == "MiniMax-M3"
        );
    }
    assert_eq!(
        inventory
            .models
            .iter()
            .map(|model| model.provider_model_id.as_str())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "MiniMax-H3",
            "MiniMax-H3-Max",
            "MiniMax-M2.7",
            "MiniMax-M3",
            "asr-1.0",
            "image-01",
            "speech-2.8-hd",
            "speech-2.8-turbo",
        ])
    );
}

#[test]
fn custom_base_urls_override_inherited_operation_endpoints_and_policy_region_is_validated() {
    let catalog = catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    // TTS moved onto its own profile: the standard `doubao` profile now only
    // serves the Ark inference endpoints, and `doubao-agent-plan` is the Ark
    // card that still declares the openspeech TTS endpoint next to them.
    let binding = registry
        .resolve(BuiltinProviderRequest {
            provider_profile_id: "doubao-agent-plan",
            protocol_clients: &[],
            auth_mode: ProviderAuthMode::ApiKey,
            credential_kind: None,
            configured_inventory: None,
        })
        .unwrap();
    let custom = binding
        .connection
        .resolve(ProviderConnectionInput {
            base_url: Some("https://proxy.example/api/v3"),
            ..Default::default()
        })
        .unwrap();
    assert!(custom.operation_base_urls.is_empty());
    let defaults = binding.connection.resolve(Default::default()).unwrap();
    assert_eq!(
        defaults.operation_base_urls,
        BTreeMap::from([
            (
                "ark.contents.generate".into(),
                "https://ark.cn-beijing.volces.com/api/plan/v3".into(),
            ),
            (
                "ark.images.generate".into(),
                "https://ark.cn-beijing.volces.com/api/plan/v3".into(),
            ),
            (
                "tts.unidirectional".into(),
                "https://openspeech.bytedance.com/api/v3/plan/tts".into(),
            ),
        ])
    );
    let overrides = BTreeMap::from([(
        "tts.unidirectional".into(),
        "https://proxy.example/tts".into(),
    )]);
    let explicit = binding
        .connection
        .resolve(ProviderConnectionInput {
            base_url: Some("https://proxy.example/api/v3"),
            operation_base_urls: Some(&overrides),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(explicit.operation_base_urls, overrides);
    let schema = binding.connection.policy_region.as_ref().unwrap();
    assert_eq!(
        schema.resolve("policy_region", None).unwrap().as_deref(),
        Some("unknown")
    );
    assert!(schema
        .resolve("policy_region", Some("invalid-region"))
        .is_err());
    let profile = registry
        .profiles()
        .find(|profile| profile.provider_profile_id == "doubao")
        .unwrap();
    let mut plan = instance(profile, "plan");
    plan.base_url = "https://ark.cn-beijing.volces.com/api/plan/v3".into();
    let inventory = InventoryBuilder::build(
        profile,
        &plan,
        discovery(&["doubao-seed-2.1-pro", "doubao-seedream-5.0-lite"]),
        &catalog,
        &registry.codecs(),
    )
    .unwrap();
    assert!(inventory
        .models
        .iter()
        .any(|model| model.provider_model_id == "doubao-seed-2.1-pro"));
    assert!(inventory
        .models
        .iter()
        .any(|model| model.provider_model_id == "doubao-seedream-5.0-lite"));
    assert!(inventory.models.iter().all(|model| model.pricing.is_none()));
}

#[test]
fn all_builtin_prices_with_supported_units_can_complete_finance() {
    let catalog = catalog();
    let usage = buckyos_api::AiUsage {
        input_tokens: Some(100),
        output_tokens: Some(10),
        total_tokens: Some(110),
        request_units: Some(1),
        image_units: Some(1),
        audio_seconds: Some(1.0),
        video_seconds: Some(1.0),
        characters: Some(1),
        compute_seconds: Some(1.0),
        megapixels: Some(1.0),
        ..Default::default()
    };
    for driver in catalog.model_drivers() {
        for (index, relative) in driver.relative_pricing.iter().enumerate() {
            let price = &crate::catalog::pricing_from_relative(relative, 1.0, "USD");
            let mut usage = usage.clone();
            let first_tier = price.tiers.as_ref().and_then(|tiers| tiers.steps.first());
            if price.has_token_rates() {
                usage.input_tokens = Some(
                    if price
                        .input_token
                        .or_else(|| first_tier.and_then(|tier| tier.input_token))
                        .is_some()
                    {
                        100
                    } else {
                        0
                    },
                );
                usage.output_tokens = Some(
                    if price
                        .output_token
                        .or_else(|| first_tier.and_then(|tier| tier.output_token))
                        .is_some()
                    {
                        10
                    } else {
                        0
                    },
                );
                usage.total_tokens =
                    Some(usage.input_tokens.unwrap() + usage.output_tokens.unwrap());
            }
            let pinned = crate::execution::PinnedPricingSnapshot::from_pricing(
                price,
                price
                    .amount
                    .or_else(|| price.rules.first().map(|rule| rule.amount)),
                std::time::SystemTime::now(),
            )
            .unwrap()
            .unwrap();
            assert!(
                pinned.completion_cost(&usage).is_some(),
                "{} relative_pricing[{index}] cannot be billed",
                driver.model_driver_id
            );
        }
    }
}

#[test]
fn routable_builtin_unit_prices_match_operation_usage_dimensions() {
    use crate::catalog::PricingUnit;
    let catalog = catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let mut checked = 0;
    for profile in registry.profiles() {
        let Some(rules) = catalog.provider_rules(&profile.provider_profile_id) else {
            continue;
        };
        let ids = rules
            .static_inventory_models
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        for region in ["global", "china", "cn-beijing", "ap-southeast-1"] {
            let mut config = instance(profile, &profile.provider_profile_id);
            config.region = Some(region.into());
            let inventory = InventoryBuilder::build(
                profile,
                &config,
                discovery(&ids),
                &catalog,
                &registry.codecs(),
            )
            .unwrap();
            for model in inventory.models {
                let Some(unit) = model
                    .pricing
                    .as_ref()
                    .and_then(|pricing| pricing.value.unit)
                else {
                    continue;
                };
                for api in model.api_types {
                    let supported = match unit {
                        PricingUnit::Character => api == ApiType::AudioTextToSpeech,
                        PricingUnit::Image => matches!(
                            api,
                            ApiType::ImageTextToImage
                                | ApiType::ImageImageToImage
                                | ApiType::ImageInpaint
                                | ApiType::ImageUpscale
                                | ApiType::ImageBackgroundRemove
                        ),
                        PricingUnit::VideoSecond | PricingUnit::ReferenceImage => matches!(
                            api,
                            ApiType::VideoGenerate | ApiType::VideoEdit | ApiType::VideoExtend
                        ),
                        PricingUnit::AudioSecond => {
                            matches!(api, ApiType::AudioSpeechRecognition | ApiType::AudioEnhance)
                        }
                        PricingUnit::Request => true,
                        PricingUnit::Second | PricingUnit::Megapixel => continue,
                    };
                    assert!(
                        supported,
                        "{} {} {api:?} has incompatible {unit:?} pricing",
                        profile.provider_profile_id, model.provider_model_id
                    );
                    checked += 1;
                }
            }
        }
    }
    // The standard `doubao` profile discovers its inventory dynamically and the
    // `doubao-agent-plan` profile is a prepaid plan whose per-request pricing the
    // schema cannot express, so neither contributes unit-priced dimensions to
    // this sweep. The floor is what the remaining providers provide plus the three
    // active `doubao-speech` models (one character-priced TTS model and two
    // audio-second-priced ASR endpoints) across the four probed regions.
    assert!(
        checked >= 31,
        "pricing coverage unexpectedly shrank: {checked}"
    );
}

#[test]
fn qwen_media_protocol_fixtures_resolve_to_routable_inventory() {
    let catalog = catalog();
    let registry = builtin_provider_registry(&catalog).unwrap();
    let profile = registry
        .profiles()
        .find(|profile| profile.provider_profile_id == "bailian")
        .unwrap();
    let ids = ["wanx2.1-t2i-turbo", "qwen-image-edit", "wan2.6-t2v"];
    let inventory = InventoryBuilder::build(
        profile,
        &instance(profile, "bailian"),
        discovery(&[
            "qwen3.8-flash",
            "deepseek-v4-flash",
            "deepseek-v4.1-flash",
            "kimi-k3",
            "MiniMax/MiniMax-M2.7",
        ]),
        &catalog,
        &registry.codecs(),
    )
    .unwrap();
    assert!(
        inventory.unmatched_models.is_empty(),
        "{:?}",
        inventory.unmatched_models
    );
    assert!(inventory.models.len() >= 7);
    assert_eq!(
        inventory
            .models
            .iter()
            .find(|item| item.provider_model_id == "MiniMax/MiniMax-M2.7")
            .unwrap()
            .capabilities["max_output_tokens"],
        json!(131072)
    );
    assert_eq!(
        inventory
            .models
            .iter()
            .find(|item| item.provider_model_id == "qwen3.8-flash")
            .unwrap()
            .operation_ids()["llm"],
        "responses.create"
    );
    assert_eq!(
        inventory
            .models
            .iter()
            .find(|item| item.provider_model_id == "deepseek-v4-flash")
            .unwrap()
            .operation_ids()["llm"],
        "chat.completions.create"
    );
    for model in ["deepseek-v4-flash"] {
        assert_eq!(
            inventory
                .models
                .iter()
                .find(|item| item.provider_model_id == model)
                .unwrap()
                .api_types,
            vec![ApiType::Llm]
        );
    }
    for model in ["deepseek-v4.1-flash", "kimi-k3"] {
        let api_types = &inventory
            .models
            .iter()
            .find(|item| item.provider_model_id == model)
            .unwrap()
            .api_types;
        assert!(api_types.contains(&ApiType::Llm));
        assert!(api_types.contains(&ApiType::VisionOcr));
        assert!(api_types.contains(&ApiType::VisionCaption));
        assert_eq!(
            inventory
                .models
                .iter()
                .find(|item| item.provider_model_id == model)
                .unwrap()
                .operation_ids()["vision.caption"],
            "chat.completions.create"
        );
    }
    for (model, api) in ids.into_iter().zip([
        ApiType::ImageTextToImage,
        ApiType::ImageImageToImage,
        ApiType::VideoGenerate,
    ]) {
        assert!(inventory
            .models
            .iter()
            .find(|item| item.provider_model_id == model)
            .unwrap()
            .api_types
            .contains(&api));
    }
}

#[test]
fn doubao_november_inventory_resolves_official_models_and_operations() {
    let catalog = catalog();
    let providers = builtin_provider_registry(&catalog).unwrap();
    for (provider_id, channel_id, origin_id, api_type, operation) in [
        (
            "doubao",
            "doubao-seedream-5-0-flash-260915",
            "doubao-seedream-5.0-flash",
            "image.txt2img",
            "ark.images.generate",
        ),
        (
            "doubao",
            "kimi-k3-1-pro-261024",
            "kimi-k3.1-pro",
            "llm",
            "responses.create",
        ),
        (
            "doubao",
            "deepseek-v4-1-flash-261017",
            "deepseek-v4.1-flash",
            "llm",
            "responses.create",
        ),
        (
            "doubao",
            "deepseek-v4-1-flash-economy-261017",
            "deepseek-v4.1-flash-economy",
            "llm",
            "responses.create",
        ),
        (
            "doubao",
            "doubao-seedream-5-5-261028",
            "doubao-seedream-5.5",
            "image.img2img",
            "ark.images.generate",
        ),
        (
            "doubao",
            "doubao-seedance-2-5-flash-261115",
            "doubao-seedance-2.5-flash",
            "video.edit",
            "ark.contents.generate",
        ),
        (
            "doubao-speech",
            "doubao-seed-asr-2.0-idle",
            "doubao-seed-asr-2.0-idle",
            "audio.asr",
            "asr.recognize.idle.submit",
        ),
    ] {
        let profile = providers
            .profiles()
            .find(|p| p.provider_profile_id == provider_id)
            .unwrap();
        let inventory = InventoryBuilder::build(
            profile,
            &instance(profile, provider_id),
            discovery(&[channel_id]),
            &catalog,
            &providers.codecs(),
        )
        .unwrap();
        let model = inventory
            .models
            .iter()
            .find(|m| m.provider_model_id == channel_id)
            .unwrap();
        assert_eq!(model.origin_model_id, origin_id);
        assert_eq!(
            model.operation_ids().get(api_type).map(String::as_str),
            Some(operation)
        );
        if channel_id == "doubao-seedance-2-5-flash-261115" {
            let video = &model.capabilities["video_generation"];
            assert_eq!(video["references"]["image"]["max"], 10);
            assert_eq!(video["references"]["video"]["max"], 5);
            assert_eq!(video["references"]["audio"]["max"], 5);
            assert_eq!(video["output"]["durations"]["max"], 30);
            assert_eq!(video["output"]["resolutions"].as_array().unwrap().len(), 2);
        }
    }
}

/// A price belongs to a Provider URL: every URL a built-in price item names
/// is one its Known Provider declares (`{workspace}` hosts as `*`).
#[test]
fn price_items_name_only_official_provider_urls() {
    let catalog = catalog();
    for file in crate::catalog::pulled_pricing_files() {
        let item: Value = serde_json::from_slice(&file.contents).unwrap();
        let profile = item["provider_profile_id"].as_str().unwrap();
        let known = catalog.resolve_provider_configuration(profile).unwrap();
        let official = std::iter::once(known.default_base_url.clone())
            .chain(known.connection.region_base_urls.values().cloned())
            .chain(known.connection.operation_base_urls.values().cloned())
            .map(|url| url.replace("{workspace}", "*").trim_end_matches('/').to_owned())
            .collect::<BTreeSet<_>>();
        for entry in item["pricing_basis"].as_array().unwrap() {
            for url in entry["base_urls"].as_array().unwrap() {
                let url = url.as_str().unwrap().trim_end_matches('/');
                assert!(official.contains(url), "{profile}: {url} is not an official URL");
            }
        }
    }
}
