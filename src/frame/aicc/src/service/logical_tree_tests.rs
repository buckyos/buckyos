//! The default logical tree (`driver_metadata/logical-tree/default.logical-tree.json`):
//! the registry it builds (golden), catalog validation, references to
//! specifications the Model Drivers do not declare, and removed usecases.
//!
//! The golden holds one digest per registry entry for two inventories (no
//! Provider; every built-in model on one synthetic Provider per Model
//! Driver). It was written on 2026-11-29 from the Rust constants the JSON
//! file was exported from, after a field-by-field comparison of both
//! registries; it keeps that equality after the constants were deleted.
//! `AICC_LOGICAL_TREE_SNAPSHOT_DUMP=<file>` writes the full entries,
//! `AICC_LOGICAL_TREE_SNAPSHOT_UPDATE=1` rewrites the golden (after the
//! tree or the built-in Model Drivers change on purpose).

use super::model_defaults::{assemble_registry, default_logical_tree, ServiceModelAssembler};
use crate::catalog::{CatalogBuildOptions, CatalogDocuments, CatalogSnapshot, LogicalTreeCatalog};
use crate::model::{InventoryModel, InventoryModelVariant, ProviderInventory};
use crate::runtime::ModelRegistryAssembler;
use buckyos_api::{AiccRouteOverlay, ApiType, AICC_FALLBACK_LLM};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;

const GOLDEN_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/service/logical_tree_registry.golden"
);

fn tree_value() -> Value {
    serde_json::to_value(crate::model::llm_tests::builtin_logical_tree()).unwrap()
}

fn catalog_with(
    drivers: Vec<crate::catalog::ModelDriverCatalog>,
    tree: Value,
) -> Result<CatalogSnapshot, crate::error::CatalogBuildError> {
    let tree: LogicalTreeCatalog = serde_json::from_value(tree).map_err(|source| {
        crate::error::CatalogBuildError::InvalidJson {
            kind: crate::catalog::CatalogKind::LogicalTree,
            position: 0,
            source,
        }
    })?;
    CatalogSnapshot::build(
        100,
        CatalogDocuments {
            model_drivers: drivers,
            logical_trees: vec![tree],
            ..Default::default()
        },
        &CatalogBuildOptions::default(),
    )
}

fn mount_segment(value: &str) -> String {
    value
        .trim()
        .trim_start_matches('/')
        .split(|ch: char| matches!(ch, '/' | '_' | '.' | '-'))
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-")
}

/// One synthetic Provider per built-in Model Driver offering every exact
/// model with every preset, plus a second OpenAI instance: families,
/// presets, media families, mounts and auto-admission all show up.
fn full_inventories(catalog: &CatalogSnapshot) -> Vec<ProviderInventory> {
    let mut inventories = Vec::new();
    for driver in catalog.model_drivers() {
        let driver_id = &driver.model_driver_id;
        let mut models = Vec::new();
        for rule in &driver.models {
            let semantics = catalog
                .resolve_model(driver_id, &rule.id)
                .unwrap()
                .semantics;
            if semantics.exclude == Some(true) {
                continue;
            }
            let api_types = semantics
                .api_types
                .iter()
                .flatten()
                .filter_map(|name| serde_json::from_value::<ApiType>(json!(name)).ok())
                .collect::<Vec<_>>();
            if api_types.is_empty() {
                continue;
            }
            let logical_mounts = semantics
                .logical_mounts
                .iter()
                .flatten()
                .map(|mount| {
                    mount
                        .replace("{driver}", &mount_segment(driver_id))
                        .replace("{model}", &mount_segment(&rule.id))
                })
                .filter(|mount| {
                    api_types.iter().any(|api_type| {
                        mount.split('.').next() == Some(crate::model::api_namespace(*api_type))
                    })
                })
                .collect();
            let variants = catalog
                .llm_model(driver_id, &rule.id)
                .map(|llm| {
                    llm.semantics
                        .supported_efforts
                        .iter()
                        .filter_map(|effort| effort.variant())
                        .map(|name| InventoryModelVariant {
                            name,
                            logical_mounts: Vec::new(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            models.push(InventoryModel {
                provider_model_id: rule.id.clone(),
                protocol_adapter_id: "synthetic".into(),
                model_driver_id: driver_id.clone(),
                origin_model_id: rule.id.clone(),
                api_types,
                logical_mounts,
                variants,
                capabilities: semantics.capabilities.unwrap_or_default(),
                canonical_fields: semantics.canonical_fields.unwrap_or_default(),
                attributes: BTreeMap::new(),
                operations: BTreeMap::new(),
            });
        }
        inventories.push(ProviderInventory {
            provider_instance_name: driver_id.clone(),
            provider_profile_id: "synthetic".into(),
            protocol_adapter_id: "synthetic".into(),
            inventory_revision: "1".into(),
            models,
        });
    }
    let openai = inventories
        .iter()
        .find(|inventory| inventory.provider_instance_name == "openai")
        .cloned()
        .unwrap();
    inventories.push(ProviderInventory {
        provider_instance_name: "openai-mirror".into(),
        ..openai
    });
    inventories
}

fn registry_entries(
    build: impl Fn(&[ProviderInventory]) -> crate::model::ModelRegistry,
    catalog: &CatalogSnapshot,
) -> BTreeMap<String, Value> {
    let mut entries = BTreeMap::new();
    for (label, inventories) in [("empty", Vec::new()), ("full", full_inventories(catalog))] {
        for (key, value) in build(&inventories).tree_snapshot() {
            entries.insert(format!("{label}|{key}"), value);
        }
    }
    entries
}

fn digests(entries: &BTreeMap<String, Value>) -> String {
    entries
        .iter()
        .map(|(key, value)| {
            format!(
                "{key}\t{:x}\n",
                Sha256::digest(serde_json::to_vec(value).unwrap())
            )
        })
        .collect()
}

#[test]
fn default_tree_registry_matches_golden() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let entries = registry_entries(
        |inventories| assemble_registry(&catalog, inventories, None).unwrap(),
        &catalog,
    );
    if let Ok(path) = std::env::var("AICC_LOGICAL_TREE_SNAPSHOT_DUMP") {
        let mut dump = String::new();
        for (key, value) in &entries {
            dump.push_str(key);
            dump.push('\n');
            dump.push_str(&serde_json::to_string_pretty(value).unwrap());
            dump.push_str("\n\n");
        }
        std::fs::write(path, dump).unwrap();
    }
    let actual = digests(&entries);
    if std::env::var("AICC_LOGICAL_TREE_SNAPSHOT_UPDATE").is_ok_and(|value| value == "1") {
        std::fs::write(GOLDEN_FILE, &actual).unwrap();
        return;
    }
    let golden = std::fs::read_to_string(GOLDEN_FILE).unwrap_or_default();
    let expected = golden
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect::<BTreeMap<_, _>>();
    let actual = actual
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect::<BTreeMap<_, _>>();
    let changed = actual
        .iter()
        .filter(|(key, digest)| expected.get(*key) != Some(*digest))
        .map(|(key, _)| format!("changed or added: {key}"))
        .chain(
            expected
                .keys()
                .filter(|key| !actual.contains_key(*key))
                .map(|key| format!("removed: {key}")),
        )
        .collect::<Vec<_>>();
    assert!(
        changed.is_empty(),
        "{} logical tree registry entries differ (dump with AICC_LOGICAL_TREE_SNAPSHOT_DUMP=<file>):\n{}",
        changed.len(),
        changed.iter().take(80).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn the_default_tree_lists_the_usecases_and_the_fallback_llm_edge() {
    let registry =
        assemble_registry(&crate::model::llm_tests::builtin_catalog(), &[], None).unwrap();
    let usecases = registry.usecases();
    assert_eq!(usecases.len(), 37);
    assert_eq!(usecases[0], "decision");
    assert!(registry.is_usecase(AICC_FALLBACK_LLM));
    assert!(!registry.is_usecase("llm") && !registry.is_usecase("image.txt2img.flux"));
    assert!(!registry.is_usecase("llm.gpt-pro"));
    let edge = usecases
        .iter()
        .filter(|usecase| registry.fallback_llm_serves(usecase))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        edge,
        [
            "llm.chat",
            "llm.plan",
            "llm.code",
            "llm.write",
            "llm.find",
            "llm.research",
            "llm.explore",
            "llm.translate",
            "llm.summarize",
            "llm.swift",
            "llm.vision",
            "llm.media",
        ]
    );
    // The essential usecases of the 2026-11-30 table; only they raise a
    // warning in AI Center while they have no model.
    let essential = usecases
        .iter()
        .filter(|usecase| registry.is_essential(usecase))
        .cloned()
        .collect::<Vec<_>>();
    let mut expected = edge.clone();
    expected.extend(
        [
            "image.txt2img",
            "image.img2img",
            "vision.ocr",
            "vision.caption",
            "audio.tts",
            "audio.asr",
            "video.generate",
        ]
        .map(String::from),
    );
    assert_eq!(essential, expected);
    assert!(!registry.is_essential(AICC_FALLBACK_LLM));
    for optional in [
        "image.inpaint",
        "audio.music",
        "audio.caption",
        "llm.compose",
    ] {
        assert!(!registry.is_essential(optional), "{optional}");
    }
    // Web search is offered only where the tree says so.
    let searching = usecases
        .iter()
        .filter(|usecase| usecase.starts_with("llm.") && !registry.disable_line(usecase).web_search)
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        searching,
        ["llm.chat", "llm.research", "llm.explore", "llm.vision"]
    );
    // Composing admits the models of the specification metadata binds to it.
    let composers = registry.closed_members("llm.compose").unwrap();
    assert_eq!(
        composers.iter().collect::<Vec<_>>(),
        [&("openai".to_owned(), "gpt-6.3-astra".to_owned())]
    );
    assert!(registry.logical_requirement("llm.compose").json_schema);
    for usecase in usecases {
        assert_eq!(
            registry.closed_members(usecase).is_some(),
            usecase == "llm.compose",
            "{usecase}"
        );
    }
}

fn assert_rejected(tree: Value, needle: &str) {
    let error = match catalog_with(crate::model::llm_tests::documents(), tree) {
        Ok(_) => panic!("accepted a tree that should fail with `{needle}`"),
        Err(error) => error.to_string(),
    };
    assert!(
        error.contains(needle),
        "`{error}` does not mention `{needle}`"
    );
}

fn task_index(tree: &Value, path: &str) -> usize {
    tree["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .position(|task| task["path"] == path)
        .unwrap()
}

fn task(path: &str) -> Value {
    json!({"path": path, "api_type": "llm", "mount_mode": "manual", "scheduler_profile": "balanced"})
}

#[test]
fn catalog_validation_rejects_malformed_trees() {
    catalog_with(crate::model::llm_tests::documents(), tree_value()).unwrap();
    let edit = |change: &dyn Fn(&mut Value)| {
        let mut tree = tree_value();
        change(&mut tree);
        tree
    };
    let chat = task_index(&tree_value(), "llm.chat");
    let fallback = task_index(&tree_value(), AICC_FALLBACK_LLM);
    let cases: Vec<(Value, &str)> = vec![
        (edit(&|tree| tree["format"] = json!("other")), "format"),
        (edit(&|tree| tree["schema_version"] = json!(2)), "schema"),
        (edit(&|tree| tree["catalog_id"] = json!("mine")), "one item"),
        (
            edit(&|tree| tree["revision_seq"] = json!(1)),
            "revision_seq",
        ),
        (
            edit(&|tree| tree["tasks"][chat]["path"] = json!("llm.Chat")),
            "invalid path",
        ),
        (
            edit(&|tree| tree["tasks"][chat]["path"] = json!("llm.chat:high")),
            "invalid path",
        ),
        (
            edit(&|tree| tree["tasks"][chat]["api_type"] = json!("rerank")),
            "namespace",
        ),
        (
            edit(&|tree| tree["tasks"][chat]["mount_mode"] = json!("hybrid")),
            "specifications",
        ),
        (
            edit(&|tree| tree["tasks"][chat]["min_line"] = json!({"tool_calls": true})),
            "min_line",
        ),
        (
            edit(&|tree| tree["tasks"][chat]["min_line"] = json!({"streaming": false})),
            "min_line",
        ),
        (
            edit(&|tree| tree["tasks"][chat]["fallback"] = json!("llm.fallback")),
            "fallback",
        ),
        (
            edit(&|tree| {
                let task = tree["tasks"][chat].clone();
                tree["tasks"].as_array_mut().unwrap().push(task);
            }),
            "duplicate task",
        ),
        (
            edit(&|tree| tree["tasks"][fallback]["usecase"] = json!(false)),
            "fallback LLM edge",
        ),
        (
            edit(&|tree| {
                let rerank = task_index(tree, "rerank");
                tree["tasks"][rerank]["fallback_llm"] = json!(true);
            }),
            "fall back",
        ),
        (
            edit(&|tree| tree["overlay"]["logical_tree"]["llm"]["items"] = json!([])),
            "namespace",
        ),
        (
            edit(&|tree| tree["overlay"]["logical_tree"]["image"]["items"] = json!([])),
            "only tasks have items",
        ),
        (
            edit(&|tree| tree["overlay"]["logical_tree"]["llm"]["children"]["empty"] = json!({})),
            "sets nothing",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["policy"] = json!({})
            }),
            "policy",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["weight"] =
                    json!(-1.0)
            }),
            "not negative",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][1]["name"] =
                    tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["name"]
                        .clone()
            }),
            "unique",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["target"] =
                    json!("gpt-5.1@openai")
            }),
            "neither a specification",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["target"] =
                    json!("llm.gpt-5-6-sol:high")
            }),
            "is a model family",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["target"] =
                    json!("llm.gpt-5-6-sol")
            }),
            "is a model family",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["target"] =
                    json!("llm.gpt-mini:turbo")
            }),
            "preset selector",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["target"] =
                    json!("llm.plan:high")
            }),
            "preset selector",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["vision"]["children"]["ocr"]["items"][0]["target"] =
                    json!("llm.gpt-mini:high:low")
            }),
            "preset selector",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["llm"]["children"]["chat"]["items"][0]["target"] =
                    json!("llm.plan")
            }),
            "neither a specification",
        ),
        (
            edit(&|tree| {
                let flux = task_index(tree, "image.txt2img.flux");
                tree["tasks"][flux]["essential"] = json!(true);
            }),
            "essential",
        ),
        (
            edit(&|tree| tree["tasks"][fallback]["essential"] = json!(true)),
            "essential",
        ),
        (
            edit(&|tree| {
                let rerank = task_index(tree, "rerank");
                tree["tasks"][rerank]["web_search"] = json!(true);
            }),
            "web search",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["vision"]["children"]["ocr"]["items"][0]["target"] =
                    json!("image.txt2img.flux")
            }),
            "neither a specification",
        ),
        (
            edit(&|tree| {
                tree["overlay"]["logical_tree"]["image"]["children"]["txt2img"]["children"] = json!({"flux": {"items": [{"name": "back", "target": "image.txt2img", "weight": 1.0}]}})
            }),
            "loop",
        ),
        // §8.3 #4: a task named like a specification or a model family.
        (
            edit(&|tree| {
                tree["tasks"]
                    .as_array_mut()
                    .unwrap()
                    .push(task("llm.glm-x"))
            }),
            "conflicts with glm spec glm-x",
        ),
        (
            edit(&|tree| {
                tree["tasks"]
                    .as_array_mut()
                    .unwrap()
                    .push(task("llm.gpt-5-6-sol"))
            }),
            "conflicts with the family of openai model",
        ),
    ];
    for (tree, needle) in cases {
        assert_rejected(tree, needle);
    }
}

#[tokio::test]
async fn references_to_undeclared_specifications_are_ignored_and_reported() {
    // Only the OpenAI Model Driver: every other vendor's specification the
    // tree names is missing.
    let openai = crate::model::llm_tests::documents()
        .into_iter()
        .filter(|driver| driver.model_driver_id == "openai")
        .collect::<Vec<_>>();
    let catalog = catalog_with(openai, tree_value()).unwrap();
    let tree = default_logical_tree(&catalog).unwrap();
    assert!(tree
        .dangling
        .iter()
        .any(|reference| reference.path == "llm.chat"
            && reference.item == "claude_sonnet"
            && reference.target == "llm.claude-sonnet"));
    assert!(tree
        .dangling
        .iter()
        .all(|reference| !reference.target.starts_with("llm.gpt-")));
    let events = Arc::new(super::events::AiccEventLog::default());
    let registry = ServiceModelAssembler {
        system: None,
        events: Some(events.clone()),
    }
    .build(Arc::new(catalog), Vec::new())
    .await
    .unwrap();
    let chat = registry
        .logical_model_views()
        .into_iter()
        .find(|view| view.path == "llm.chat")
        .unwrap();
    assert!(chat
        .items
        .iter()
        .all(|item| item.target.starts_with("llm.gpt-")));
    assert!(chat
        .items
        .iter()
        .any(|item| item.target == "llm.gpt-standard"));
    let (logged, _) = events.list(500);
    // One event per dangling item, as many as the event log keeps.
    assert_eq!(
        logged
            .iter()
            .filter(|event| event.kind == super::events::EVENT_LOGICAL_REFERENCE_DANGLING)
            .count(),
        tree.dangling.len().min(super::events::MAX_EVENTS)
    );
}

/// The Model Driver and the logical tree of a composing usecase take effect
/// together: a merged set with only one of them is refused or leaves the
/// usecase uncovered, and the other usecases route as before.
#[test]
fn composing_needs_the_model_driver_and_the_tree_of_the_same_release() {
    let mut old_tree = tree_value();
    let compose = task_index(&old_tree, "llm.compose");
    old_tree["tasks"].as_array_mut().unwrap().remove(compose);
    old_tree["overlay"]["logical_tree"]["llm"]["children"]
        .as_object_mut()
        .unwrap()
        .remove("compose");
    let mut old_drivers = crate::model::llm_tests::documents();
    for driver in &mut old_drivers {
        driver.specs.retain(|spec| spec.id != "gpt-compose");
        for model in &mut driver.models {
            if let Some(llm) = &mut model.llm {
                llm.additional_specs
                    .retain(|binding| binding.spec != "gpt-compose");
            }
        }
    }
    let astra = [crate::model::llm_tests::inventory(
        "openai",
        "gpt-6.3-astra",
        "astra",
        "a",
        &["medium", "high"],
    )];
    let build = |drivers: &[_], tree: &Value| {
        assemble_registry(
            &catalog_with(drivers.to_vec(), tree.clone()).unwrap(),
            &astra,
            None,
        )
    };
    let new_drivers = crate::model::llm_tests::documents();
    let both = build(&new_drivers, &tree_value()).unwrap();
    assert_eq!(table_pool(&both, "llm.compose"), ["gpt-6.3-astra:high"]);
    let before = build(&old_drivers, &old_tree).unwrap();
    assert!(!before.is_usecase("llm.compose"));
    let refused = build(&new_drivers, &old_tree).unwrap_err().to_string();
    assert!(
        refused.contains("llm.gpt-compose is neither referenced"),
        "{refused}"
    );
    let uncovered = build(&old_drivers, &tree_value()).unwrap();
    assert!(uncovered.is_usecase("llm.compose"));
    assert!(table_pool(&uncovered, "llm.compose").is_empty());
    assert!(uncovered.closed_members("llm.compose").unwrap().is_empty());
    for usecase in before
        .usecases()
        .iter()
        .filter(|usecase| before.fallback_llm_serves(usecase))
    {
        for registry in [&both, &uncovered] {
            assert_eq!(
                table_pool(registry, usecase),
                table_pool(&before, usecase),
                "{usecase}"
            );
        }
    }
}

#[tokio::test]
async fn a_removed_usecase_keeps_its_zone_settings_and_is_reported() {
    let mut tree = tree_value();
    let code = task_index(&tree, "llm.code");
    tree["tasks"].as_array_mut().unwrap().remove(code);
    tree["overlay"]["logical_tree"]["llm"]["children"]
        .as_object_mut()
        .unwrap()
        .remove("code");
    let catalog = catalog_with(crate::model::llm_tests::documents(), tree).unwrap();
    let system: AiccRouteOverlay = serde_json::from_value(json!({
        "usecases": {
            "llm.code": {"model": {"value": "gpt-5.1@openai"}, "on_unavailable": {"value": "next_model"}},
            "llm.chat": {"on_unavailable": {"value": "same_model"}}
        }
    }))
    .unwrap();
    let events = Arc::new(super::events::AiccEventLog::default());
    let registry = ServiceModelAssembler {
        system: Some(system),
        events: Some(events.clone()),
    }
    .build(Arc::new(catalog), Vec::new())
    .await
    .unwrap();
    assert!(!registry.is_usecase("llm.code") && registry.is_usecase("llm.chat"));
    assert!(!registry.fallback_llm_serves("llm.code"));
    let (logged, _) = events.list(500);
    let removed = logged
        .iter()
        .filter(|event| event.kind == super::events::EVENT_USECASE_REMOVED)
        .collect::<Vec<_>>();
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].details["usecase"], "llm.code");
}

/// Every built-in LLM model of the drivers `keep` accepts, each on its own
/// synthetic Provider with all its thinking presets.
fn table_registry(keep: impl Fn(&str) -> bool) -> crate::model::ModelRegistry {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let inventories = catalog
        .llm_models()
        .filter(|(driver, _, _)| keep(driver))
        .enumerate()
        .map(|(index, (driver, origin, model))| {
            let efforts = model
                .semantics
                .supported_efforts
                .iter()
                .filter(|effort| **effort != crate::catalog::Effort::Native)
                .map(|effort| effort.as_str())
                .collect::<Vec<_>>();
            crate::model::llm_tests::inventory(
                driver,
                origin,
                origin,
                &format!("p{index}"),
                &efforts,
            )
        })
        .collect::<Vec<_>>();
    assemble_registry(&catalog, &inventories, None).unwrap()
}

/// The models (`origin:effort`) the usecase expands to before scheduling.
fn table_pool(registry: &crate::model::ModelRegistry, usecase: &str) -> Vec<String> {
    let mut pool = registry
        .resolve_candidates(usecase, ApiType::Llm)
        .unwrap()
        .candidates
        .iter()
        .map(|candidate| {
            format!(
                "{}:{}",
                candidate.model.identity.origin_model_id,
                candidate
                    .model
                    .exact_model
                    .variant()
                    .unwrap_or("native")
                    .trim_start_matches("reasoning-")
            )
        })
        .collect::<Vec<_>>();
    pool.sort();
    pool.dedup();
    pool
}

#[test]
fn astra_6_3_binds_each_gpt_spec_and_keeps_healthcare_direct_only() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let astra = "gpt-6.3-astra";
    let healthcare = "gpt-6.3-astra-healthcare";
    let stocks = [
        crate::model::llm_tests::inventory(
            "openai", astra, astra, "normal", &["low", "medium", "high", "xhigh", "max"],
        ),
        crate::model::llm_tests::inventory("openai", healthcare, healthcare, "special", &[]),
    ];
    let registry = assemble_registry(&catalog, &stocks, None).unwrap();
    let full = table_registry(|_| true);
    for (path, effort) in [
        ("llm.gpt-nano", "low"),
        ("llm.gpt-mini", "low"),
        ("llm.gpt-standard", "medium"),
        ("llm.gpt-pro", "high"),
        ("llm.gpt-codex", "xhigh"),
        ("llm.gpt-max", "max"),
        ("llm.gpt-compose", "high"),
        ("llm.gpt-6-3-astra", "medium"),
        ("llm.swift", "low"),
        ("llm.summarize", "low"),
        ("llm.chat", "medium"),
        ("llm.code", "high"),
        ("llm.plan", "xhigh"),
        ("llm.research", "xhigh"),
    ] {
        assert_eq!(table_pool(&registry, path), [format!("{astra}:{effort}")], "{path}");
        assert_eq!(table_pool(&full, path), [format!("{astra}:{effort}")], "full {path}");
    }
    assert!(table_pool(&registry, "llm.gpt-nano:none").is_empty());
    assert_eq!(table_pool(&registry, "llm.gpt-healthcare"), [format!("{healthcare}:native")]);
    let special = assemble_registry(&catalog, &stocks[1..], None).unwrap();
    for path in ["llm.chat", "llm.plan", "llm.compose", "llm.fallback"] {
        assert!(table_pool(&special, path).is_empty(), "{path}");
    }
}

/// The essential-model table with the GPT-6.3 defaults: the US column is the default
/// with every vendor reachable, the global column the default when OpenAI,
/// Anthropic, Google and xAI cannot be used (KYC).
#[test]
fn the_default_tree_follows_the_essential_model_table() {
    let us = table_registry(|_| true);
    let global = table_registry(|driver| !["openai", "claude", "gemini", "xai"].contains(&driver));
    let deepseek = |effort: &str| {
        vec![
            format!("deepseek-v4.1-flash-20261214:{effort}"),
            format!("deepseek-v4.1-flash-economy:{effort}"),
            format!("deepseek-v4.1-flash:{effort}"),
        ]
    };
    let one = |model: &str| vec![model.to_owned()];
    for (usecase, us_pool, global_pool) in [
        ("llm.chat", one("gpt-6.3-astra:medium"), deepseek("high")),
        (
            "llm.plan",
            one("gpt-6.3-astra:xhigh"),
            vec!["kimi-k3.1-pro:max".to_owned(), "qwen4-max:high".to_owned()],
        ),
        ("llm.code", one("gpt-6.3-astra:high"), deepseek("high")),
        ("llm.write", one("gpt-6.3-astra:high"), deepseek("high")),
        ("llm.find", one("gpt-6.3-astra:low"), one("qwen3.5-4b:thinking")),
        ("llm.research", one("gpt-6.3-astra:xhigh"), one("qwen4-max:high")),
        ("llm.explore", one("gpt-6.3-astra:medium"), deepseek("high")),
        ("llm.translate", one("gpt-6.3-astra:low"), one("qwen3.8-flash:low")),
        ("llm.summarize", one("gpt-6.3-astra:low"), one("qwen3.5-4b:thinking")),
        ("llm.swift", one("gpt-6.3-astra:low"), deepseek("none")),
        ("llm.vision", one("gpt-6.3-astra:low"), one("qwen3.8-flash:low")),
        ("llm.media", one("gemini-4-hydrogen:low"), one("qwen3.8-omni-flash:low")),
        ("llm.compose", one("gpt-6.3-astra:high"), Vec::new()),
    ] {
        assert_eq!(table_pool(&us, usecase), us_pool, "US {usecase}");
        assert_eq!(table_pool(&global, usecase), global_pool, "global {usecase}");
    }
}

/// Every LLM vendor with a usable specification serves every LLM usecase
/// the fallback LLM serves on its own (unless the usecase's requirements rule
/// its models out).
#[test]
fn every_llm_vendor_is_mounted_in_every_llm_usecase() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let vendors = ["openai", "claude", "gemini", "xai", "deepseek", "kimi", "qwen", "glm", "doubao", "minimax"];
    let registry = assemble_registry(&catalog, &[], None).unwrap();
    let specs = |driver: &str| {
        catalog
            .model_driver(driver)
            .unwrap()
            .specs
            .iter()
            .map(|spec| format!("llm.{}", spec.id))
            .collect::<Vec<_>>()
    };
    let mut gaps = Vec::new();
    for usecase in registry.usecases() {
        if !registry.fallback_llm_serves(usecase) {
            continue;
        }
        let view = registry
            .logical_model_views()
            .into_iter()
            .find(|view| &view.path == usecase)
            .unwrap();
        for vendor in vendors {
            let own = specs(vendor);
            if !view
                .items
                .iter()
                .any(|item| own.contains(&item.target.split(':').next().unwrap().to_owned()))
            {
                gaps.push(format!("{vendor} in {usecase}"));
            }
        }
    }
    assert!(gaps.is_empty(), "{gaps:#?}");
}

/// `llm.<spec>:<effort>` picks that preset of the specification's families;
/// a family without it is skipped, never served at another effort.
#[test]
fn a_specification_preset_never_falls_back_to_another_effort() {
    let catalog = crate::model::llm_tests::builtin_catalog();
    let astra = |efforts: &[&str]| {
        assemble_registry(
            &catalog,
            &[crate::model::llm_tests::inventory("openai", "gpt-6-astra", "astra", "astra", efforts)],
            None,
        )
        .unwrap()
    };
    let exact = |registry: &crate::model::ModelRegistry, path: &str| {
        registry
            .resolve_candidates(path, ApiType::Llm)
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| candidate.model.exact_model.to_string())
            .collect::<Vec<_>>()
    };
    let high = astra(&["high"]);
    assert_eq!(exact(&high, "llm.gpt-max"), ["astra:reasoning-high@astra"]);
    assert!(exact(&high, "llm.gpt-max:xhigh").is_empty());
    let both = astra(&["high", "xhigh"]);
    assert_eq!(exact(&both, "llm.gpt-max:xhigh"), ["astra:reasoning-xhigh@astra"]);
    // A selector is a thinking effort after a specification only.
    assert!(both.resolve_candidates("llm.gpt-max:turbo", ApiType::Llm).is_err());
    assert!(both.resolve_candidates("llm.plan:high", ApiType::Llm).is_err());
}
