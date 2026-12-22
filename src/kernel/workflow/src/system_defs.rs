//! System built-in definitions (TODO T1a / T3): the `media.*`
//! pipelines ship with the service, are seeded at startup, carry
//! `source: system`, are read-only, and bind every `/tool/` link to a real
//! FunctionObject before the service accepts requests.
//!
//! `media.understand` is the entry `llm_understand_media` runs (notepads/
//! llm-understand-media-upgrade-todo.md U5; contract in
//! design/workflow/media understand entry.md). It replaced `media.image`,
//! `media.pdf`, `media.video` and `media.document`, whose steps it holds.
//! `media.page` stays for `llm_read_page`. `media.shots`, `media.speech`,
//! `media.piece` and `media.montage` serve the smart video editing of AI Workspace.

use crate::analysis::{analyze_workflow, trigger_input_schema};
use crate::compiler::compile_workflow_with;
use crate::error::{WorkflowError, WorkflowResult};
use crate::function_registry::FunctionRegistry;
use crate::state::{DefinitionRecord, DefinitionSource, DefinitionStore, Owner};
use buckyos_api::WorkflowDefinition;
use serde_json::Value;
use std::sync::Arc;

pub const MEDIA_UNDERSTAND_JSON: &str = include_str!("../defs/media.understand.json");
pub const MEDIA_PAGE_JSON: &str = include_str!("../defs/media.page.json");
/// Smart video editing (notepads/smart-video-editing-todo.md): what a video shows, what is said in it, a piece of it, the film.
pub const MEDIA_SHOTS_JSON: &str = include_str!("../defs/media.shots.json");
pub const MEDIA_SPEECH_JSON: &str = include_str!("../defs/media.speech.json");
pub const MEDIA_PIECE_JSON: &str = include_str!("../defs/media.piece.json");
pub const MEDIA_MONTAGE_JSON: &str = include_str!("../defs/media.montage.json");

pub const SYSTEM_DEFINITIONS: [&str; 6] =
    [MEDIA_UNDERSTAND_JSON, MEDIA_PAGE_JSON, MEDIA_SHOTS_JSON, MEDIA_SPEECH_JSON, MEDIA_PIECE_JSON, MEDIA_MONTAGE_JSON];

/// Services a media definition may call directly: AICC, for speech
/// recognition and the route that names its model.
const SERVICE_EXECUTOR_PREFIX: &str = "service::aicc.";

/// Media definitions must satisfy the static constraints of TODO T1e before
/// they are seeded: explicit `idempotent`, `max_attempts = 1`,
/// `fallback = abort`, every executor a `/tool/media.*` link or a
/// `service::aicc.*` call, and a trigger input schema that never lets callers
/// set `content_id`.
pub fn validate_media_definition(raw: &Value) -> Result<(), String> {
    let id = raw.get("id").and_then(Value::as_str).unwrap_or_default();
    if !id.starts_with("media.") {
        return Err(format!("id `{id}` must start with `media.`"));
    }
    if raw.get("name").and_then(Value::as_str) != Some(id) {
        return Err("name must equal id".to_string());
    }
    let trigger_schema = raw
        .pointer("/trigger/input_schema")
        .ok_or("trigger.input_schema is required")?;
    if trigger_schema
        .pointer("/properties/content_id")
        .or_else(|| trigger_schema.pointer("/properties/sources/items/properties/content_id"))
        .is_some()
    {
        return Err("trigger.input_schema must not expose content_id".to_string());
    }
    if trigger_schema.get("additionalProperties") != Some(&Value::Bool(false)) {
        return Err("trigger.input_schema must set additionalProperties=false".to_string());
    }
    let steps = raw
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("steps missing")?;
    for step in steps {
        let step_id = step.get("id").and_then(Value::as_str).unwrap_or("?");
        if step.get("idempotent").and_then(Value::as_bool).is_none() {
            return Err(format!("step `{step_id}` must declare idempotent explicitly"));
        }
        let executor = step.get("executor").and_then(Value::as_str).unwrap_or("");
        if !executor.starts_with("/tool/media.") && !executor.starts_with(SERVICE_EXECUTOR_PREFIX) {
            return Err(format!(
                "step `{step_id}` executor `{executor}` must be a /tool/media.* link or a {SERVICE_EXECUTOR_PREFIX}* call"
            ));
        }
        let retry = step
            .pointer("/guards/retry")
            .ok_or_else(|| format!("step `{step_id}` must declare guards.retry"))?;
        if retry.get("max_attempts").and_then(Value::as_u64) != Some(1) {
            return Err(format!("step `{step_id}` must set guards.retry.max_attempts = 1"));
        }
        if retry.get("fallback").and_then(Value::as_str) != Some("abort") {
            return Err(format!("step `{step_id}` must set guards.retry.fallback = abort"));
        }
    }
    Ok(())
}

/// Compiles and stores every built-in definition. Any failure aborts service
/// startup: a system pipeline that does not compile is a release defect.
pub async fn seed_system_definitions(
    definitions: &DefinitionStore,
    registry: &FunctionRegistry,
) -> WorkflowResult<Vec<Arc<DefinitionRecord>>> {
    let mut out = Vec::new();
    for raw in SYSTEM_DEFINITIONS {
        out.push(seed_one(definitions, registry, raw).await?);
    }
    Ok(out)
}

pub async fn seed_one(
    definitions: &DefinitionStore,
    registry: &FunctionRegistry,
    raw: &str,
) -> WorkflowResult<Arc<DefinitionRecord>> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|err| WorkflowError::Serialization(format!("system definition json: {err}")))?;
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("<missing id>")
        .to_string();
    validate_media_definition(&value).map_err(|reason| WorkflowError::InvalidSystemDefinition {
        id: id.clone(),
        reason,
    })?;
    let definition: WorkflowDefinition = serde_json::from_value(value).map_err(|err| {
        WorkflowError::InvalidSystemDefinition {
            id: id.clone(),
            reason: err.to_string(),
        }
    })?;
    if trigger_input_schema(&definition).is_none() {
        return Err(WorkflowError::InvalidSystemDefinition {
            id,
            reason: "trigger.input_schema missing".to_string(),
        });
    }
    let (report, _) = analyze_workflow(&definition);
    if report.has_errors() {
        return Err(WorkflowError::InvalidSystemDefinition {
            id,
            reason: format!(
                "analysis errors: {}",
                report
                    .errors
                    .iter()
                    .map(|e| format!("{}: {}", e.code, e.message))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        });
    }
    let compiled = compile_workflow_with(definition.clone(), registry)?.workflow;
    for step in &definition.steps {
        let service = step
            .executor
            .as_deref()
            .is_some_and(|executor| executor.starts_with(SERVICE_EXECUTOR_PREFIX));
        if !service && !compiled.resolved_functions.contains_key(&step.id) {
            return Err(WorkflowError::InvalidSystemDefinition {
                id,
                reason: format!("step `{}` did not bind to a FunctionObject", step.id),
            });
        }
    }
    Ok(definitions
        .upsert_with_source(
            Owner::system(),
            DefinitionSource::System,
            Some(definition.id.clone()),
            definition,
            compiled,
            report,
            vec!["system".to_string(), "media".to_string()],
        )
        .await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::media::plan::PATHS;
    use crate::state::DefinitionStore;

    fn registry() -> FunctionRegistry {
        let mut registry = FunctionRegistry::new();
        crate::functions::register_builtin_functions(&mut registry).unwrap();
        registry
    }

    #[tokio::test]
    async fn every_system_definition_seeds_and_binds() {
        let registry = registry();
        let store = DefinitionStore::new();
        let seeded = seed_system_definitions(&store, &registry).await.unwrap();
        let ids: Vec<&str> = seeded.iter().map(|r| r.definition.id.as_str()).collect();
        assert_eq!(ids, vec!["media.understand", "media.page", "media.shots", "media.speech", "media.piece", "media.montage"]);
    }

    #[test]
    fn understand_branches_cover_every_path_and_end_in_results() {
        let value: Value = serde_json::from_str(MEDIA_UNDERSTAND_JSON).unwrap();
        validate_media_definition(&value).unwrap();
        let definition: WorkflowDefinition = serde_json::from_value(value).unwrap();
        let compiled = compile_workflow_with(definition, &registry()).unwrap().workflow;
        let route = &compiled.graph.branch_targets["route"];
        for path in PATHS {
            assert!(route.contains_key(path), "route misses {path}");
        }
        assert_eq!(route["transcribe"], "split_audio");
        assert_eq!(route["video_folder"], "split_audio");
        assert_eq!(route["unsupported"], "refuse");
        assert_eq!(compiled.graph.branch_targets["route_pdf"].len(), PATHS.len());
        assert_eq!(compiled.graph.for_each_steps["transcribe"], vec!["asr".to_string()]);
        // Every path ends in its own `result*` node; refusals end the run failed.
        let terminals: Vec<&str> = compiled.graph.terminal_from.iter().map(String::as_str).collect();
        for terminal in &terminals {
            assert!(terminal.starts_with("result") || terminal.starts_with("refuse"), "{terminal}");
        }
        assert_eq!(terminals.iter().filter(|t| t.starts_with("result")).count(), 10);
        let speech = &compiled.graph.branch_targets["speech"];
        assert_eq!(speech["ok"], "asr_route");
        assert_eq!(speech["absent"], "silent_transcript", "a video without sound asks no route");
        // Service steps are direct AICC calls; the route is never cached.
        assert!(!compiled.resolved_functions.contains_key("asr"));
        assert!(!compiled.nodes["asr_route"].idempotent);
        assert!(compiled.nodes["asr"].idempotent);
        for (id, node) in &compiled.nodes {
            if id.starts_with("result") {
                assert!(compiled.resolved_functions.contains_key(id), "{id} binds media.result");
                assert!(node.idempotent);
            }
        }
    }

    #[test]
    fn a_definition_calling_other_services_is_refused() {
        let mut value: Value = serde_json::from_str(MEDIA_UNDERSTAND_JSON).unwrap();
        value["steps"][1]["executor"] = Value::String("service::msg_center.send".to_string());
        assert!(validate_media_definition(&value).unwrap_err().contains("service::aicc."));
    }
}
