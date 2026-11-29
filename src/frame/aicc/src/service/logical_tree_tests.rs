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
    assert_eq!(usecases.len(), 30);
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
            "llm.swift",
            "llm.summarize",
            "llm.translate",
            "llm.vision"
        ]
    );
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
            "neither a specification",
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
    assert_eq!(
        logged
            .iter()
            .filter(|event| event.kind == super::events::EVENT_LOGICAL_REFERENCE_DANGLING)
            .count(),
        tree.dangling.len()
    );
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
