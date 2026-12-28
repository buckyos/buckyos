use super::*;
use crate::catalog::{CatalogBuildOptions, CatalogDocuments, ModelDriverCatalog};
use serde_json::json;

fn catalog() -> CatalogSnapshot {
    let driver: ModelDriverCatalog = serde_json::from_value(json!({
        "format": "buckyos.aicc.model-driver-catalog",
        "schema_version": 2,
        "schema_revision": 0,
        "model_driver_id": "openai",
        "models": [],
        "patterns": [{
            "match": {"origin_model_id": ["gpt-5.2", "a", "b", "capable", "basic", "gpt", "mini", "unrecognizable-model", "computer", "bad"]},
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

fn inventory_model(id: &str, tool_call: bool) -> InventoryModel {
    InventoryModel {
        protocol_adapter_id: "openai-responses".to_owned(),
        provider_model_id: id.to_owned(),
        model_driver_id: "openai".to_owned(),
        origin_model_id: id.to_owned(),
        api_types: vec![ApiType::ImageTextToImage],
        logical_mounts: vec!["image.gpt".to_owned()],
        variants: Vec::new(),
        capabilities: BTreeMap::from([
            ("streaming".to_owned(), json!(true)),
            ("tool_call".to_owned(), json!(tool_call)),
            ("max_context_tokens".to_owned(), json!(128_000)),
        ]),
        canonical_fields: BTreeMap::new(),
        attributes: BTreeMap::new(),
        operations: BTreeMap::from([(
            "image.txt2img".to_owned(),
            "responses.create".to_owned(),
        )]),
    }
}

fn inventory(instance: &str, models: Vec<InventoryModel>) -> ProviderInventory {
    ProviderInventory {
        provider_instance_name: instance.to_owned(),
        provider_profile_id: "openai".to_owned(),
        protocol_adapter_id: "openai-responses".to_owned(),
        inventory_revision: format!("inv-{instance}"),
        models,
    }
}

fn definition(path: &str, tool_call: bool, mode: MountMode) -> LogicalModelDefinition {
    LogicalModelDefinition {
        path: path.to_owned(),
        api_type: ApiType::ImageTextToImage,
        min_line: ModelRequirement {
            tool_call,
            ..ModelRequirement::default()
        },
        disable_line: ModelDisable::default(),
        default_options: BTreeMap::new(),
        mount_mode: mode,
        scheduler_profile: AiccSchedulerProfile::Balanced,
        route_policy: AiccPolicyConfig::default(),
        user_visible_tier: None,
        usecase: false,
        fallback_llm: false,
        essential: false,
    }
}

fn item_node(entries: &[(&str, &str, f64)]) -> AiccLogicalNodeOverlay {
    AiccLogicalNodeOverlay {
        items: Some(
            entries
                .iter()
                .map(|(name, target, weight)| LogicalItem::new(*name, *target, *weight))
                .collect(),
        ),
        ..AiccLogicalNodeOverlay::default()
    }
}

fn layer(path: &str, entries: &[(&str, &str, f64)]) -> AiccRouteOverlay {
    AiccRouteOverlay {
        logical_tree: BTreeMap::from([(path.to_owned(), item_node(entries))]),
        ..AiccRouteOverlay::default()
    }
}

#[test]
fn exact_model_and_uid_preserve_all_identity_dimensions() {
    let exact = ExactModelName::new(
        "gpt-5.2",
        Some("reasoning-high".to_owned()),
        "openai_primary",
    )
    .unwrap();
    assert_eq!(exact.as_str(), "gpt-5.2:reasoning-high@openai_primary");
    assert_eq!(exact.provider_model_id(), "gpt-5.2");
    assert_eq!(exact.variant(), Some("reasoning-high"));
    assert_eq!(exact.provider_instance_name(), "openai_primary");
    assert_eq!(ExactModelName::parse(exact.as_str()).unwrap(), exact);
    assert!(ExactModelName::parse("gpt@one@two").is_err());
    assert!(ExactModelName::new("gpt:ambiguous", None, "one").is_err());

    let uid = ModelUid::new(
        "openai",
        "gpt:5.2",
        "openai-responses",
        Some("reasoning-high".to_owned()),
    )
    .unwrap();
    assert_eq!(
        uid.to_string(),
        "openai:gpt%3A5.2:openai-responses:reasoning-high"
    );
}

#[test]
fn fixture_inventory_builds_base_variant_and_read_only_views() {
    let mut model = inventory_model("gpt-5.2", true);
    model.variants.push(InventoryModelVariant {
        name: "reasoning-high".to_owned(),
        logical_mounts: vec!["image.reason".to_owned()],
    });
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory("primary", vec![model])],
        vec![
            definition("image.gpt", false, MountMode::Manual),
            definition("image.reason", true, MountMode::Manual),
        ],
        RegistryLayers::default(),
    )
    .unwrap();

    assert_eq!(registry.model_views().len(), 2);
    let variant = registry
        .exact_model("gpt-5.2:reasoning-high@primary")
        .unwrap();
    assert_eq!(variant.identity.provider_profile_id, "openai");
    assert_eq!(variant.identity.protocol_adapter_id, "openai-responses");
    assert_eq!(variant.identity.model_driver_id, "openai");
    assert_eq!(variant.identity.origin_model_id, "gpt-5.2");
    assert_eq!(variant.identity.provider_model_id, "gpt-5.2");
    assert_eq!(
        ModelView::from(variant).provider_model_id,
        "gpt-5.2:reasoning-high"
    );
    assert_eq!(
        registry
            .resolve_candidates("image.reason", ApiType::ImageTextToImage)
            .unwrap()
            .candidates
            .len(),
        1
    );
}

#[test]
fn inventory_conflicts_and_unknown_drivers_are_rejected() {
    let duplicate_instances = vec![
        inventory("same", vec![inventory_model("a", true)]),
        inventory("same", vec![inventory_model("b", true)]),
    ];
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &duplicate_instances,
            Vec::new(),
            RegistryLayers::default()
        ),
        Err(ModelRegistryError::DuplicateProviderInstance(_))
    ));

    let mut unknown = inventory_model("a", true);
    unknown.model_driver_id = "missing".to_owned();
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &[inventory("one", vec![unknown])],
            Vec::new(),
            RegistryLayers::default()
        ),
        Err(ModelRegistryError::UnknownModelDriver(_))
    ));
}

#[test]
fn auto_mount_enforces_min_line_and_reports_rejections() {
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory(
            "primary",
            vec![
                inventory_model("capable", true),
                inventory_model("basic", false),
            ],
        )],
        vec![definition("image.plan", true, MountMode::Hybrid)],
        RegistryLayers::default(),
    )
    .unwrap();
    let result = registry
        .resolve_candidates("image.plan", ApiType::ImageTextToImage)
        .unwrap();
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(
        result.candidates[0].model.identity.provider_model_id,
        "capable"
    );
    assert_eq!(
        result.candidates[0].paths[0].sources,
        vec![LogicalItemSource::AutoAdmission]
    );
    let rejected = result
        .admissions
        .iter()
        .find(|record| record.exact_model == "basic@primary")
        .unwrap();
    assert!(!rejected.admitted);
    assert_eq!(rejected.missing_requirements, vec!["tool_call"]);
}

#[test]
fn links_deduplicate_exact_models_and_preserve_each_source_path() {
    let overlay = AiccRouteOverlay {
        logical_tree: BTreeMap::from([
            (
                "image.plan".to_owned(),
                item_node(&[("a", "image.family_a", 2.0), ("b", "image.family_b", 2.0)]),
            ),
            (
                "image.family_a".to_owned(),
                item_node(&[("model", "gpt@primary", 1.0)]),
            ),
            (
                "image.family_b".to_owned(),
                item_node(&[("model", "gpt@primary", 1.0), ("mini", "mini@primary", 1.0)]),
            ),
        ]),
        ..AiccRouteOverlay::default()
    };
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory(
            "primary",
            vec![inventory_model("gpt", true), inventory_model("mini", true)],
        )],
        vec![definition("image.plan", false, MountMode::Manual)],
        RegistryLayers {
            system: Some(&overlay),
            ..RegistryLayers::default()
        },
    )
    .unwrap();
    let result = registry
        .resolve_candidates("image.plan", ApiType::ImageTextToImage)
        .unwrap();
    let order: Vec<_> = result
        .candidates
        .iter()
        .map(|candidate| candidate.model.exact_model.as_str())
        .collect();
    assert_eq!(order, ["gpt@primary", "mini@primary"]);
    assert_eq!(result.candidates[0].paths.len(), 2);
    assert_eq!(result.candidates[0].paths[0].weights, vec![2.0, 1.0]);
    assert_eq!(result.candidates[0].paths[1].item_names, vec!["b", "model"]);
}

#[test]
fn each_directory_expands_only_its_highest_available_weight_group() {
    let overlay = AiccRouteOverlay {
        logical_tree: BTreeMap::from([
            (
                "image.plan".to_owned(),
                item_node(&[
                    ("low", "image.low", 1.8),
                    ("left", "image.left", 2.0),
                    ("right", "image.right", 2.0),
                ]),
            ),
            (
                "image.left".to_owned(),
                item_node(&[("old", "a@primary", 55.0), ("new", "b@primary", 56.0)]),
            ),
            (
                "image.right".to_owned(),
                item_node(&[
                    ("old", "capable@primary", 48.0),
                    ("new", "gpt@primary", 55.0),
                ]),
            ),
            (
                "image.low".to_owned(),
                item_node(&[("model", "mini@primary", 1.0)]),
            ),
        ]),
        ..AiccRouteOverlay::default()
    };
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory(
            "primary",
            ["a", "b", "capable", "gpt", "mini"]
                .into_iter()
                .map(|id| inventory_model(id, true))
                .collect(),
        )],
        vec![definition("image.plan", false, MountMode::Manual)],
        RegistryLayers {
            system: Some(&overlay),
            ..RegistryLayers::default()
        },
    )
    .unwrap();
    let names = |set: &CandidateSet| {
        set.candidates
            .iter()
            .map(|candidate| candidate.model.exact_model.to_string())
            .collect::<Vec<_>>()
    };
    let result = registry
        .resolve_candidates("image.plan", ApiType::ImageTextToImage)
        .unwrap();
    assert_eq!(names(&result), ["b@primary", "gpt@primary"]);
    let plan = result
        .expansions
        .iter()
        .find(|step| step.logical_path == "image.plan")
        .unwrap();
    assert_eq!(plan.max_weight, Some(2.0));
    assert_eq!(
        plan.items
            .iter()
            .map(|item| (item.name.as_str(), item.state))
            .collect::<Vec<_>>(),
        [
            ("low", ExpansionState::NotExpanded),
            ("left", ExpansionState::Expanded),
            ("right", ExpansionState::Expanded),
        ]
    );
    assert!(!result
        .expansions
        .iter()
        .any(|step| step.logical_path == "image.low"));

    let result = registry
        .resolve_available_candidates(
            "image.plan",
            ApiType::ImageTextToImage,
            &mut |_, candidate| candidate.model.exact_model.as_str() != "b@primary",
        )
        .unwrap();
    assert_eq!(names(&result), ["a@primary", "gpt@primary"]);

    let result = registry
        .resolve_available_candidates(
            "image.plan",
            ApiType::ImageTextToImage,
            &mut |_, candidate| candidate.model.exact_model.as_str() == "mini@primary",
        )
        .unwrap();
    assert_eq!(names(&result), ["mini@primary"]);
    let plan = result
        .expansions
        .iter()
        .find(|step| step.logical_path == "image.plan")
        .unwrap();
    assert_eq!(plan.max_weight, Some(1.8));
    assert_eq!(plan.items[1].state, ExpansionState::Unavailable);

    assert!(registry
        .resolve_available_candidates("image.plan", ApiType::ImageTextToImage, &mut |_, _| {
            false
        },)
        .unwrap()
        .candidates
        .is_empty());
    let reachable = registry
        .reachable_models("image.plan", ApiType::ImageTextToImage)
        .unwrap();
    assert_eq!(reachable.len(), 5);
}

#[test]
fn weight_only_overrides_keep_position_and_record_sources() {
    let factory = layer(
        "image.chat",
        &[
            ("second", "gpt@primary", 1.0),
            ("first", "mini@primary", 1.0),
        ],
    );
    let user = AiccRouteOverlay {
        logical_tree: BTreeMap::from([(
            "image.chat".to_owned(),
            AiccLogicalNodeOverlay {
                item_overrides: Some(BTreeMap::from([
                    (
                        "first".to_owned(),
                        ModelItemPatch {
                            weight: Some(3.0),
                            ..ModelItemPatch::default()
                        },
                    ),
                    (
                        "missing".to_owned(),
                        ModelItemPatch {
                            weight: Some(9.0),
                            ..ModelItemPatch::default()
                        },
                    ),
                ])),
                ..AiccLogicalNodeOverlay::default()
            },
        )]),
        ..AiccRouteOverlay::default()
    };
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory(
            "primary",
            vec![inventory_model("gpt", true), inventory_model("mini", true)],
        )],
        vec![definition("image.chat", false, MountMode::Manual)],
        RegistryLayers {
            factory: Some(&factory),
            system: Some(&user),
        },
    )
    .unwrap();
    let view = registry
        .logical_model_views()
        .into_iter()
        .find(|view| view.path == "image.chat")
        .unwrap();
    assert_eq!(
        view.items
            .iter()
            .map(|item| (
                item.name.as_str(),
                item.weight,
                item.default_weight,
                item.source,
                item.weight_source
            ))
            .collect::<Vec<_>>(),
        [
            (
                "second",
                1.0,
                1.0,
                LogicalItemSource::BuiltinDefinition,
                LogicalItemSource::BuiltinDefinition
            ),
            (
                "first",
                3.0,
                1.0,
                LogicalItemSource::BuiltinDefinition,
                LogicalItemSource::ManualOverride
            ),
        ]
    );
    let result = registry
        .resolve_candidates("image.chat", ApiType::ImageTextToImage)
        .unwrap();
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(
        result.candidates[0].model.exact_model.as_str(),
        "mini@primary"
    );
}

#[test]
fn duplicate_item_names_are_rejected() {
    let duplicate = layer(
        "image.chat",
        &[("same", "gpt@primary", 1.0), ("same", "mini@primary", 1.0)],
    );
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &[],
            Vec::new(),
            RegistryLayers {
                system: Some(&duplicate),
                ..RegistryLayers::default()
            }
        ),
        Err(ModelRegistryError::DuplicateItemName { .. })
    ));
}

#[test]
fn parent_exact_model_weight_filters_candidates_reached_through_links() {
    let overlay = AiccRouteOverlay {
        logical_tree: BTreeMap::from([
            (
                "image.plan".to_owned(),
                AiccLogicalNodeOverlay {
                    items: Some(vec![LogicalItem::new("family", "image.family", 1.0)]),
                    exact_model_weights: BTreeMap::from([("gpt@primary".to_owned(), 0.0)]),
                    ..AiccLogicalNodeOverlay::default()
                },
            ),
            (
                "image.family".to_owned(),
                item_node(&[("model", "gpt@primary", 1.0)]),
            ),
        ]),
        ..AiccRouteOverlay::default()
    };
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory("primary", vec![inventory_model("gpt", true)])],
        vec![definition("image.plan", false, MountMode::Manual)],
        RegistryLayers {
            system: Some(&overlay),
            ..RegistryLayers::default()
        },
    )
    .unwrap();

    assert!(registry
        .resolve_candidates("image.plan", ApiType::ImageTextToImage)
        .unwrap()
        .candidates
        .is_empty());
}

#[test]
fn direct_items_replacement_leaves_the_directory_empty() {
    let factory = layer("image", &[("default", "gpt@primary", 1.0)]);
    let replacement = AiccRouteOverlay {
        logical_tree: BTreeMap::from([(
            "image.manual".to_owned(),
            AiccLogicalNodeOverlay {
                items: Some(Vec::new()),
                ..AiccLogicalNodeOverlay::default()
            },
        )]),
        ..AiccRouteOverlay::default()
    };
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory("primary", vec![inventory_model("gpt", true)])],
        Vec::new(),
        RegistryLayers {
            factory: Some(&factory),
            system: Some(&replacement),
        },
    )
    .unwrap();

    let result = registry
        .resolve_candidates("image.manual", ApiType::ImageTextToImage)
        .unwrap();
    assert!(result.candidates.is_empty());
    assert_eq!(result.resolved_logical_path, "image.manual");
}

#[test]
fn factory_and_system_overlays_compose_in_order() {
    let factory = layer("image.chat", &[("primary", "gpt@primary", 1.0)]);
    let system = AiccRouteOverlay {
        provider_weights: BTreeMap::from([("backup".to_owned(), 0.25)]),
        logical_tree: BTreeMap::from([(
            "image.chat".to_owned(),
            AiccLogicalNodeOverlay {
                items: Some(vec![LogicalItem::new("only", "mini@backup", 4.0)]),
                ..AiccLogicalNodeOverlay::default()
            },
        )]),
        ..AiccRouteOverlay::default()
    };
    let registry = ModelRegistry::build(
        &catalog(),
        &[
            inventory("primary", vec![inventory_model("gpt", true)]),
            inventory("backup", vec![inventory_model("mini", true)]),
        ],
        vec![definition("image.chat", false, MountMode::Manual)],
        RegistryLayers {
            factory: Some(&factory),
            system: Some(&system),
        },
    )
    .unwrap();
    let result = registry
        .resolve_candidates("image.chat", ApiType::ImageTextToImage)
        .unwrap();
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(
        result.candidates[0].model.exact_model.as_str(),
        "mini@backup"
    );
    assert_eq!(result.candidates[0].provider_weight, 0.25);
    assert_eq!(
        result.candidates[0].paths[0].sources,
        vec![LogicalItemSource::ManualOverride]
    );
}

#[test]
fn invalid_overlay_forms_and_weights_are_rejected() {
    let conflict = AiccRouteOverlay {
        logical_tree: BTreeMap::from([(
            "image.chat".to_owned(),
            AiccLogicalNodeOverlay {
                items: Some(Vec::new()),
                item_overrides: Some(BTreeMap::new()),
                ..AiccLogicalNodeOverlay::default()
            },
        )]),
        ..AiccRouteOverlay::default()
    };
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &[],
            Vec::new(),
            RegistryLayers {
                system: Some(&conflict),
                ..RegistryLayers::default()
            }
        ),
        Err(ModelRegistryError::ItemsAndOverridesConflict(_))
    ));

    let invalid = layer("image.chat", &[("bad", "gpt@primary", -1.0)]);
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &[],
            Vec::new(),
            RegistryLayers {
                system: Some(&invalid),
                ..RegistryLayers::default()
            }
        ),
        Err(ModelRegistryError::InvalidWeight { .. })
    ));
}

#[test]
fn logical_cycles_and_cross_namespace_links_are_rejected() {
    let cycle = AiccRouteOverlay {
        logical_tree: BTreeMap::from([
            ("image.a".to_owned(), item_node(&[("b", "image.b", 1.0)])),
            ("image.b".to_owned(), item_node(&[("a", "image.a", 1.0)])),
        ]),
        ..AiccRouteOverlay::default()
    };
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &[],
            Vec::new(),
            RegistryLayers {
                system: Some(&cycle),
                ..RegistryLayers::default()
            }
        ),
        Err(ModelRegistryError::LogicalTreeLoop(_))
    ));

    let cross = layer("image.chat", &[("bad", "audio.tts", 1.0)]);
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &[],
            Vec::new(),
            RegistryLayers {
                system: Some(&cross),
                ..RegistryLayers::default()
            }
        ),
        Err(ModelRegistryError::CrossNamespaceLink { .. })
    ));
}

#[test]
fn a_directory_without_admitted_candidates_never_widens() {
    let factory = layer("image", &[("model", "gpt@primary", 1.0)]);
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory("primary", vec![inventory_model("gpt", false)])],
        vec![definition("image.code", true, MountMode::Hybrid)],
        RegistryLayers {
            factory: Some(&factory),
            ..RegistryLayers::default()
        },
    )
    .unwrap();
    let result = registry
        .resolve_candidates("image.code", ApiType::ImageTextToImage)
        .unwrap();
    assert_eq!(result.resolved_logical_path, "image.code");
    assert!(result.candidates.is_empty());
    assert!(result.admissions.iter().any(|record| {
        record.logical_path == "image.code"
            && record.exact_model == "gpt@primary"
            && !record.admitted
    }));
}

#[test]
fn exact_model_lookup_never_guesses_provider_or_capability_from_names() {
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory(
            "arbitrary_instance",
            vec![inventory_model("unrecognizable-model", true)],
        )],
        vec![definition("image.chat", true, MountMode::Hybrid)],
        RegistryLayers::default(),
    )
    .unwrap();
    let model = registry
        .exact_model("unrecognizable-model@arbitrary_instance")
        .unwrap();
    assert_eq!(model.identity.provider_profile_id, "openai");
    assert_eq!(model.identity.model_driver_id, "openai");
    assert_eq!(model.api_types, vec![ApiType::ImageTextToImage]);
}

#[test]
fn api_namespaces_include_agent_runtime_and_reject_bad_inventory_mounts() {
    let mut agent = inventory_model("computer", false);
    agent.api_types = vec![ApiType::AgentComputerUse];
    agent.logical_mounts = vec!["agent_runtime.computer_use".to_owned()];
    let registry = ModelRegistry::build(
        &catalog(),
        &[inventory("agent", vec![agent])],
        vec![LogicalModelDefinition {
            path: "agent_runtime.computer_use".to_owned(),
            api_type: ApiType::AgentComputerUse,
            min_line: ModelRequirement::default(),
            disable_line: ModelDisable::default(),
            default_options: BTreeMap::new(),
            mount_mode: MountMode::Manual,
            scheduler_profile: AiccSchedulerProfile::Balanced,
            route_policy: AiccPolicyConfig::default(),
            user_visible_tier: None,
            usecase: false,
            fallback_llm: false,
            essential: false,
        }],
        RegistryLayers::default(),
    )
    .unwrap();
    assert_eq!(
        registry
            .resolve_candidates("agent_runtime.computer_use", ApiType::AgentComputerUse)
            .unwrap()
            .candidates
            .len(),
        1
    );

    let mut invalid = inventory_model("bad", false);
    invalid.logical_mounts = vec!["audio.tts".to_owned()];
    assert!(matches!(
        ModelRegistry::build(
            &catalog(),
            &[inventory("bad", vec![invalid])],
            Vec::new(),
            RegistryLayers::default()
        ),
        Err(ModelRegistryError::MountApiMismatch { .. })
    ));
}
