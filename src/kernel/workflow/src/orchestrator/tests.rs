use super::*;
use crate::compiler::compile_workflow_with;
use crate::dispatcher::InMemoryThunkDispatcher;
use crate::dsl::WorkflowDefinition;
use crate::function_registry::FunctionRegistry;
use crate::functions::test_functions::{self, Echo};
use crate::native::{ToolEnvironment, ToolInfo};
use crate::object_store::InMemoryObjectStore;
use crate::task_tracker::{NoopTaskTracker, RecordingTaskTracker};
use buckyos_api::ThunkExecutionResult;
use serde_json::json;
use std::collections::BTreeMap;

type TestOrchestrator<T> = WorkflowOrchestrator<InMemoryThunkDispatcher, InMemoryObjectStore, T>;

struct Harness<T> {
    orchestrator: TestOrchestrator<T>,
    dispatcher: Arc<InMemoryThunkDispatcher>,
    store: Arc<InMemoryObjectStore>,
    registry: Arc<FunctionRegistry>,
    echo: Arc<Echo>,
}

fn registry() -> (Arc<FunctionRegistry>, Arc<Echo>) {
    let mut registry = FunctionRegistry::new();
    let echo = Arc::new(Echo::default());
    test_functions::register_with_echo(&mut registry, echo.clone()).unwrap();
    (Arc::new(registry), echo)
}

fn harness_with<T: WorkflowTaskTracker + 'static>(tracker: Arc<T>) -> Harness<T> {
    let (registry, echo) = registry();
    let dispatcher = Arc::new(InMemoryThunkDispatcher::new());
    let store = Arc::new(InMemoryObjectStore::new());
    let orchestrator = WorkflowOrchestrator::new(dispatcher.clone(), store.clone(), tracker)
        .with_functions(registry.clone());
    Harness {
        orchestrator,
        dispatcher,
        store,
        registry,
        echo,
    }
}

fn harness() -> Harness<NoopTaskTracker> {
    harness_with(Arc::new(NoopTaskTracker))
}

fn definition(value: Value) -> WorkflowDefinition {
    serde_json::from_value(value).unwrap()
}

fn compile(registry: &FunctionRegistry, value: Value) -> CompiledWorkflow {
    compile_workflow_with(definition(value), registry)
        .unwrap()
        .workflow
}

fn step(id: &str, executor: &str, input: Value, idempotent: bool, fallback: &str) -> Value {
    json!({
        "id": id,
        "name": id,
        "executor": executor,
        "type": "autonomous",
        "idempotent": idempotent,
        "skippable": false,
        "input": input,
        "output_schema": {"type": "object", "properties": {"echo": {}, "calls": {"type": "integer"}}},
        "guards": {"retry": {"max_attempts": 1, "fallback": fallback}}
    })
}

fn echo_chain(value: Value) -> Value {
    json!({
        "schema_version": "0.2.0",
        "id": "wf-echo",
        "name": "echo",
        "trigger": {"type": "manual"},
        "steps": [
            step("a", "/tool/test.echo@1", json!({"value": value}), true, "abort"),
            step("b", "/tool/test.echo@1", json!({"value": {"from_a": "${a.output.echo}"}}), true, "abort"),
        ],
        "edges": [{"from": "a", "to": "b"}, {"from": "b"}]
    })
}

fn success(execution: &ThunkExecution, result: Value) -> ThunkExecutionResult {
    ThunkExecutionResult::success(execution, result)
}

#[tokio::test]
async fn tool_links_bind_to_real_function_objects() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!(1)));
    let fun_id = h.registry.resolve("test.echo", "1").unwrap().fun_id().to_string();
    assert!(fun_id.starts_with("func:"));
    assert_eq!(compiled.resolved_functions["a"], fun_id);
    assert_eq!(compiled.resolved_functions["b"], fun_id);
    let Expr::Apply { executor, fun_id: bound, .. } = &compiled.nodes["a"].expr else {
        panic!("apply");
    };
    assert_eq!(executor.as_str(), format!("func::{fun_id}"));
    assert_eq!(bound.as_deref(), Some(fun_id.as_str()));
    assert_eq!(compiled.revision.len(), 64);
    let again = compile(&h.registry, echo_chain(json!(1)));
    assert_eq!(again.revision, compiled.revision);
    let changed = compile(&h.registry, echo_chain(json!(2)));
    assert_ne!(changed.revision, compiled.revision);

    let err = compile_workflow_with(definition(json!({
        "schema_version": "0.2.0", "id": "wf-x", "name": "x", "trigger": {"type": "manual"},
        "steps": [step("a", "/tool/test.missing@1", json!({}), true, "abort")],
        "edges": [{"from": "a"}]
    })), &h.registry).unwrap_err();
    assert!(matches!(err, WorkflowError::UnresolvedFunction { .. }));
}

#[tokio::test]
async fn thunk_round_trip_uses_execution_ids_and_canonical_thunk_objects() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!({"k": "v"})));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    let events = h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert!(events.iter().any(|e| e.event_type == "step.started"));

    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 1);
    let execution = scheduled[0].execution.clone();
    assert_eq!(execution.execution_id, format!("{}/a/1", run.run_id));
    assert_eq!(execution.node_id, "a");
    assert!(execution.cache_key.is_some());
    assert_eq!(run.pending_thunks[&execution.execution_id].thunk_obj_id, execution.thunk_obj_id.to_string());

    // The thunk object is stored under its real id and reads back verified.
    let stored = crate::object_store::get_verified_json(h.store.as_ref(), &execution.thunk_obj_id.to_string())
        .await
        .unwrap()
        .expect("thunk stored");
    assert_eq!(stored["params"]["value"]["k"], "v");
    let thunk: ThunkObject = serde_json::from_value(stored).unwrap();
    assert_eq!(thunk.calc_obj_id().unwrap().0, execution.thunk_obj_id);

    // The function object is published and matches the bound fun_id.
    h.registry.publish(h.store.as_ref()).await.unwrap();
    let function = crate::object_store::get_verified_json(h.store.as_ref(), &thunk.fun_id.to_string())
        .await
        .unwrap()
        .expect("function published");
    assert_eq!(function["func_type"], "native");

    let events = h
        .orchestrator
        .handle_thunk_result(&compiled, &mut run, success(&execution, json!({"echo": {"k": "v"}, "calls": 1})))
        .await
        .unwrap();
    assert!(events.iter().any(|e| e.event_type == "step.completed"));
    assert_eq!(run.node_states["a"], NodeRunState::Completed);
    assert_eq!(run.node_sources["a"], "executed");
    assert!(run.pending_thunks.is_empty());

    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 2);
    assert_eq!(scheduled[1].execution.node_id, "b");
    assert_eq!(scheduled[1].thunk.params["value"], json!({"from_a": {"k": "v"}}));
    let b = scheduled[1].execution.clone();
    h.orchestrator
        .handle_thunk_result(&compiled, &mut run, success(&b, json!({"echo": {"k": "v"}, "calls": 2})))
        .await
        .unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.output["b"]["echo"]["k"], "v");
}

#[tokio::test]
async fn duplicate_late_and_mismatched_receipts_are_rejected() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!("x")));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let execution = h.dispatcher.scheduled().await[0].execution.clone();

    // Receipt for another thunk under the same execution id.
    let mut forged = success(&execution, json!({"echo": "x"}));
    forged.thunk_obj_id = ObjId::new("thunk:00").unwrap();
    assert!(matches!(
        h.orchestrator.handle_thunk_result(&compiled, &mut run, forged).await,
        Err(WorkflowError::StaleThunkResult(_))
    ));
    assert_eq!(run.node_states["a"], NodeRunState::Running);

    h.orchestrator
        .handle_thunk_result(&compiled, &mut run, success(&execution, json!({"echo": "x"})))
        .await
        .unwrap();
    let seq_after_first = run.seq;
    // Duplicate.
    assert!(matches!(
        h.orchestrator
            .handle_thunk_result(&compiled, &mut run, success(&execution, json!({"echo": "dup"})))
            .await,
        Err(WorkflowError::StaleThunkResult(_))
    ));
    assert_eq!(run.seq, seq_after_first);
    assert_eq!(run.node_outputs["a"]["echo"], "x");

    // Late receipt after the run is terminal.
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let b = h.dispatcher.scheduled().await[1].execution.clone();
    h.orchestrator
        .handle_thunk_result(&compiled, &mut run, success(&b, json!({"echo": "x"})))
        .await
        .unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.status, RunStatus::Completed);
    assert!(matches!(
        h.orchestrator
            .handle_thunk_result(&compiled, &mut run, success(&b, json!({"echo": "late"})))
            .await,
        Err(WorkflowError::StaleThunkResult(_))
    ));
    assert_eq!(run.output["b"]["echo"], "x");
}

#[tokio::test]
async fn same_computation_has_same_thunk_id_across_runs_but_distinct_executions() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!("same")));
    let (mut run1, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    let (mut run2, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run1).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run2).await.unwrap();
    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 2);
    assert_eq!(scheduled[0].execution.thunk_obj_id, scheduled[1].execution.thunk_obj_id);
    assert_ne!(scheduled[0].execution.execution_id, scheduled[1].execution.execution_id);
    // Receipts never cross runs.
    let other = scheduled[1].execution.clone();
    assert!(matches!(
        h.orchestrator.handle_thunk_result(&compiled, &mut run1, success(&other, json!({"echo": 1}))).await,
        Err(WorkflowError::StaleThunkResult(_))
    ));
}

#[tokio::test]
async fn pure_step_results_are_reused_from_the_cache_after_validation() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!("cached")));
    let (mut run1, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run1).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    let mut receipt = success(&a, json!({"echo": "cached", "calls": 1}));
    receipt.artifact_refs = vec![h.store.put_json("artifact", &json!({"page": 1})).await.unwrap()];
    receipt.fingerprint = BTreeMap::from([("cmd/x".to_string(), "1".to_string())]);
    h.orchestrator.handle_thunk_result(&compiled, &mut run1, receipt).await.unwrap();
    assert_eq!(h.orchestrator.cache.len().await.unwrap(), 1);

    let (mut run2, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    let events = h.orchestrator.tick(&compiled, &mut run2).await.unwrap();
    assert_eq!(run2.node_states["a"], NodeRunState::Completed);
    assert_eq!(run2.node_sources["a"], "cache");
    assert_eq!(run2.node_outputs["a"]["echo"], "cached");
    assert!(events.iter().any(|e| e.event_type == "step.completed" && e.payload.as_ref().unwrap()["source"] == "cache"));
    // Step b depends on a's output and is scheduled normally.
    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 2);
    assert_eq!(scheduled[1].execution.node_id, "b");

    // A missing artifact invalidates the entry: the step is recomputed.
    let key = a.cache_key.clone().unwrap();
    let mut broken = h.orchestrator.cache.get(&key).await.unwrap().unwrap();
    broken.artifact_refs.push("cyfile:deadbeef".to_string());
    h.orchestrator.cache.put(&key, &broken).await.unwrap();
    let (mut run3, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run3).await.unwrap();
    assert_eq!(run3.node_states["a"], NodeRunState::Running);
    assert!(h.orchestrator.cache.get(&key).await.unwrap().is_none());

    // Expired entries are dropped as well.
    let a3 = h.dispatcher.scheduled().await.last().unwrap().execution.clone();
    h.orchestrator.handle_thunk_result(&compiled, &mut run3, success(&a3, json!({"echo": "cached"}))).await.unwrap();
    let mut expired = h.orchestrator.cache.get(&key).await.unwrap().unwrap();
    expired.expires_at = Some(1);
    h.orchestrator.cache.put(&key, &expired).await.unwrap();
    let (mut run4, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run4).await.unwrap();
    assert_eq!(run4.node_states["a"], NodeRunState::Running);
}

#[tokio::test]
async fn non_cacheable_results_and_impure_functions_never_touch_the_cache() {
    let h = harness();
    // Partial result: cacheable=false.
    let compiled = compile(&h.registry, echo_chain(json!("partial")));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    let mut receipt = success(&a, json!({"echo": "partial"}));
    receipt.cacheable = false;
    h.orchestrator.handle_thunk_result(&compiled, &mut run, receipt).await.unwrap();
    assert_eq!(h.orchestrator.cache.len().await.unwrap(), 0);

    // Impure function (test.sleep is registered with is_pure=false): no cache key.
    let sleepy = json!({
        "schema_version": "0.2.0", "id": "wf-sleep", "name": "sleep", "trigger": {"type": "manual"},
        "steps": [step("s", "/tool/test.sleep@1", json!({"ms": 1}), true, "abort")],
        "edges": [{"from": "s"}]
    });
    let compiled = compile(&h.registry, sleepy);
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let s = h.dispatcher.scheduled().await.last().unwrap().execution.clone();
    assert!(s.cache_key.is_none());
    h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&s, json!({"slept_ms": 1}))).await.unwrap();
    assert_eq!(h.orchestrator.cache.len().await.unwrap(), 0);

    // Non-idempotent step with a pure function: not cached either.
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-ni", "name": "ni", "trigger": {"type": "manual"},
        "steps": [step("a", "/tool/test.echo@1", json!({"value": 1}), false, "abort")],
        "edges": [{"from": "a"}]
    }));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert!(h.dispatcher.scheduled().await.last().unwrap().execution.cache_key.is_none());
}

#[tokio::test]
async fn fingerprint_changes_miss_the_cache_but_unrelated_tools_do_not() {
    let (registry, _) = registry();
    let dispatcher = Arc::new(InMemoryThunkDispatcher::new());
    let store = Arc::new(InMemoryObjectStore::new());
    let compiled = compile(&registry, echo_chain(json!("fp")));
    let env = |pdftoppm: &str, ffmpeg: &str| {
        Arc::new(ToolEnvironment::with_tools(BTreeMap::from([
            ("pdftoppm".to_string(), ToolInfo { path: "/bin/pdftoppm".into(), version: pdftoppm.to_string() }),
            ("ffmpeg".to_string(), ToolInfo { path: "/bin/ffmpeg".into(), version: ffmpeg.to_string() }),
        ])))
    };
    let keys = |e: Arc<ToolEnvironment>| {
        let orchestrator = WorkflowOrchestrator::new(dispatcher.clone(), store.clone(), Arc::new(NoopTaskTracker))
            .with_functions(registry.clone())
            .with_environment(Arc::new(StaticEnvironment(e)));
        let compiled = compiled.clone();
        let dispatcher = dispatcher.clone();
        async move {
            let (mut run, _) = orchestrator.create_run(&compiled).await.unwrap();
            orchestrator.tick(&compiled, &mut run).await.unwrap();
            dispatcher.scheduled().await.last().unwrap().execution.clone()
        }
    };
    let base = keys(env("24.02", "7.1")).await;
    let other_tool = keys(env("24.02", "6.0")).await;
    // test.echo depends on no tools, so its fingerprint is empty and keys agree.
    assert_eq!(base.cache_key, other_tool.cache_key);
    assert!(base.fingerprint.is_empty());
    // Direct check of the key rule with a dependent fingerprint.
    let fp_a = BTreeMap::from([("cmd/pdftoppm".to_string(), "24.02".to_string())]);
    let fp_b = BTreeMap::from([("cmd/pdftoppm".to_string(), "22.12".to_string())]);
    let id = base.thunk_obj_id.to_string();
    assert_ne!(step_cache_key(&id, &fp_a), step_cache_key(&id, &fp_b));
    assert_eq!(step_cache_key(&id, &fp_a), step_cache_key(&id, &fp_a));
}

#[tokio::test]
async fn failure_with_abort_fallback_fails_the_run_with_structured_error() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!("fail")));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    let error = ThunkExecutionError::new(error_codes::TOOLS_MISSING, "pdftoppm missing")
        .with_details(json!({"tools_missing": ["pdftoppm"]}));
    let events = h
        .orchestrator
        .handle_thunk_result(&compiled, &mut run, ThunkExecutionResult::failed(&a, error))
        .await
        .unwrap();
    assert_eq!(run.node_states["a"], NodeRunState::Failed);
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.node_errors["a"]["code"], "tools_missing");
    assert_eq!(run.node_errors["a"]["details"]["tools_missing"][0], "pdftoppm");
    assert!(run.human_waiting_nodes.is_empty());
    assert!(events.iter().any(|e| e.event_type == "step.failed" && e.payload.as_ref().unwrap()["error"]["code"] == "tools_missing"));
    assert!(events.iter().any(|e| e.event_type == "run.failed"));
}

#[tokio::test]
async fn failure_with_human_fallback_waits_for_human_and_retry_resumes() {
    let h = harness();
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-h", "name": "h", "trigger": {"type": "manual"},
        "steps": [step("a", "/tool/test.echo@1", json!({"value": 1}), true, "human")],
        "edges": [{"from": "a"}]
    }));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    h.orchestrator
        .handle_thunk_result(&compiled, &mut run, ThunkExecutionResult::failed(&a, ThunkExecutionError::new("tool_failed", "boom")))
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::WaitingHuman);
    h.orchestrator
        .handle_human_action(&compiled, &mut run, HumanAction { node_id: "a".into(), action: HumanActionKind::Retry, payload: None, actor: "human".into() })
        .await
        .unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 2);
    assert_eq!(scheduled[1].execution.attempt, 2);
    assert_eq!(scheduled[1].execution.execution_id, format!("{}/a/2", run.run_id));
    assert_eq!(scheduled[1].execution.thunk_obj_id, a.thunk_obj_id);
}

#[tokio::test]
async fn retry_policy_retries_before_failing() {
    let h = harness();
    let mut def = echo_chain(json!("retry"));
    def["steps"][0]["guards"]["retry"]["max_attempts"] = json!(2);
    let compiled = compile(&h.registry, def);
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a1 = h.dispatcher.scheduled().await[0].execution.clone();
    h.orchestrator
        .handle_thunk_result(&compiled, &mut run, ThunkExecutionResult::failed(&a1, ThunkExecutionError::new("tool_failed", "boom").retryable()))
        .await
        .unwrap();
    assert_eq!(run.node_states["a"], NodeRunState::Pending);
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a2 = h.dispatcher.scheduled().await[1].execution.clone();
    assert_eq!(a2.attempt, 2);
    h.orchestrator
        .handle_thunk_result(&compiled, &mut run, ThunkExecutionResult::failed(&a2, ThunkExecutionError::new("tool_failed", "boom")))
        .await
        .unwrap();
    assert_eq!(run.node_states["a"], NodeRunState::Failed);
    assert_eq!(run.status, RunStatus::Failed);
}

#[tokio::test]
async fn cancel_run_cancels_pending_executions_and_aborts() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!("cancel")));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    let events = h.orchestrator.cancel_run(&compiled, &mut run, "u/app", None).await.unwrap();
    assert_eq!(run.status, RunStatus::Aborted);
    assert_eq!(h.dispatcher.cancelled().await, vec![a.execution_id.clone()]);
    assert!(run.pending_thunks.is_empty());
    assert_eq!(run.node_states["a"], NodeRunState::Aborted);
    assert_eq!(run.node_errors["a"]["code"], "cancelled");
    assert!(events.iter().any(|e| e.event_type == "run.aborted"));
    assert!(matches!(h.orchestrator.cancel_run(&compiled, &mut run, "u/app", None).await, Err(WorkflowError::RunTerminal(_))));
    assert!(matches!(
        h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&a, json!({"echo": 1}))).await,
        Err(WorkflowError::StaleThunkResult(_))
    ));
}

#[tokio::test]
async fn run_deadline_aborts_on_tick() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!("deadline")));
    let (mut run, _) = h
        .orchestrator
        .create_run_with_options(&compiled, BTreeMap::new(), RunOptions { deadline_at: Some(1), ..Default::default() })
        .await
        .unwrap();
    let events = h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.status, RunStatus::Failed);
    assert!(events.iter().any(|e| e.event_type == "run.failed"));
    assert_eq!(run.metrics["run_error"]["code"], "timeout");
    assert!(h.dispatcher.scheduled().await.is_empty());
}

#[tokio::test]
async fn execution_deadline_is_the_earliest_of_run_step_and_function_limits() {
    let h = harness();
    let mut def = echo_chain(json!("dl"));
    def["steps"][0]["guards"]["timeout"] = json!("5s");
    def["guards"] = json!({"max_duration": "10m"});
    let compiled = compile(&h.registry, def);
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    let now = Utc::now().timestamp();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    let deadline = a.deadline_at.unwrap();
    assert!(deadline >= now + 4 && deadline <= now + 6, "deadline {deadline} now {now}");
    assert!(run.deadline_at.unwrap() >= now + 599);
    assert_eq!(a.registration.as_ref().unwrap().timeout, Some(30));
    assert_eq!(parse_duration_secs("2m"), Some(120));
    assert_eq!(parse_duration_secs("90"), Some(90));
    assert_eq!(parse_duration_secs("1h"), Some(3600));
    assert_eq!(parse_duration_secs("abc"), None);
}

#[tokio::test]
async fn trigger_output_feeds_steps_and_run_meta() {
    let h = harness();
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-t", "name": "t",
        "trigger": {"type": "manual", "input_schema": {"type": "object", "properties": {"obj_id": {"type": "string"}, "content_id": {"type": "string"}}}},
        "steps": [step("a", "/tool/test.echo@1", json!({"value": "${trigger.output.content_id}"}), true, "abort")],
        "edges": [{"from": "a"}]
    }));
    let (mut run, _) = h
        .orchestrator
        .create_run_with_options(&compiled, BTreeMap::new(), RunOptions {
            requested_by: Some("alice/agent".into()),
            execution_epoch: 7,
            trigger_output: Some(json!({"obj_id": "cyfile:ab", "content_id": "sha256:cd"})),
            deadline_at: None,
        })
        .await
        .unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    assert_eq!(h.dispatcher.scheduled().await[0].thunk.params["value"], "sha256:cd");
    assert_eq!(a.requested_by.as_deref(), Some("alice/agent"));
    assert_eq!(a.source_obj_id.as_deref(), Some("cyfile:ab"));
    assert_eq!(a.execution_epoch, 7);
    assert_eq!(run.definition_revision, compiled.revision);
}

#[tokio::test]
async fn parallel_join_all_and_for_each_shards_use_execution_ids() {
    let h = harness();
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-par", "name": "par", "trigger": {"type": "manual"},
        "steps": [
            {"id": "seed", "name": "seed", "executor": "/tool/test.echo@1", "type": "autonomous", "idempotent": true, "skippable": false,
             "input": {"value": {"items": [1, 2, 3]}}, "output_mode": "finite_seekable",
             "output_schema": {"type": "object", "properties": {"echo": {"type": "object", "properties": {"items": {"type": "array", "items": {"type": "integer"}}}}, "element_schema": {"type": "object"}, "calls": {"type": "integer"}}},
             "guards": {"retry": {"max_attempts": 1, "fallback": "abort"}}},
            step("x", "/tool/test.echo@1", json!({"value": "x"}), true, "abort"),
            step("y", "/tool/test.echo@1", json!({"value": "y"}), true, "abort"),
            step("body", "/tool/test.echo@1", json!({"value": "item"}), true, "abort"),
        ],
        "nodes": [
            {"type": "parallel", "id": "par", "branches": ["x", "y"], "join": "all"},
            {"type": "for_each", "id": "loop", "items": "${seed.output.echo}", "steps": ["body"], "max_items": 10, "concurrency": 2}
        ],
        "edges": [{"from": "seed", "to": "par"}, {"from": "par", "to": "loop"}, {"from": "loop"}]
    }));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let seed = h.dispatcher.scheduled().await[0].execution.clone();
    h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&seed, json!({"echo": {"items": [1, 2, 3]}}))).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 3);
    for s in &scheduled[1..] {
        h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&s.execution, json!({"echo": s.execution.node_id.clone()}))).await.unwrap();
    }
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.node_states["par"], NodeRunState::Completed);
    assert_eq!(run.node_outputs["par"]["x"]["echo"], "x");
    // for_each: 3 items, concurrency 2.
    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 5);
    assert_eq!(scheduled[3].execution.node_id, "loop[0]");
    assert_eq!(scheduled[3].execution.execution_id, format!("{}/loop[0]/1", run.run_id));
    assert_eq!(scheduled[4].execution.node_id, "loop[1]");
    assert_ne!(scheduled[3].execution.thunk_obj_id, scheduled[4].execution.thunk_obj_id);
    let s0 = scheduled[3].execution.clone();
    h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&s0, json!({"echo": "i0"}))).await.unwrap();
    let scheduled = h.dispatcher.scheduled().await;
    assert_eq!(scheduled.len(), 6);
    assert_eq!(scheduled[5].execution.node_id, "loop[2]");
    for s in [scheduled[4].execution.clone(), scheduled[5].execution.clone()] {
        h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&s, json!({"echo": s.node_id.clone()}))).await.unwrap();
    }
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.output["loop"].as_array().unwrap().len(), 3);
}

fn echo_registry() -> Arc<crate::executor_adapter::ExecutorRegistry> {
    let adapter = crate::executor_adapter::NamespaceAdapter::new(["service", "http"], |executor, input| {
        let executor = executor.clone();
        let input = input.clone();
        Box::pin(async move {
            if executor.as_str().ends_with("fail") {
                return Err(WorkflowError::Dispatcher("adapter boom".into()));
            }
            Ok(json!({"executor": executor.as_str(), "input": input}))
        })
    });
    Arc::new(crate::executor_adapter::ExecutorRegistry::new().with(Arc::new(adapter)))
}

#[tokio::test]
async fn direct_adapters_run_inline_and_cache_by_executor() {
    let h = harness();
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(h.registry.clone())
        .with_executor_registry(echo_registry());
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-svc", "name": "svc", "trigger": {"type": "manual"},
        "steps": [
            {"id": "a", "name": "a", "executor": "service::demo.scan", "type": "autonomous", "idempotent": true, "skippable": false,
             "input": {"q": 1}, "output_schema": {"type": "object"}},
            {"id": "b", "name": "b", "executor": "http::demo.fail", "type": "autonomous", "idempotent": false, "skippable": false,
             "input": {}, "output_schema": {"type": "object"}, "guards": {"retry": {"max_attempts": 1, "fallback": "abort"}}}
        ],
        "edges": [{"from": "a", "to": "b"}, {"from": "b"}]
    }));
    let (mut run, _) = orchestrator.create_run(&compiled).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    assert_eq!(run.node_sources["a"], "direct");
    assert_eq!(run.node_outputs["a"]["input"]["q"], 1);
    assert_eq!(run.node_states["b"], NodeRunState::Failed);
    assert_eq!(run.node_errors["b"]["code"], "executor_error");
    assert_eq!(run.status, RunStatus::Failed);
    assert!(h.dispatcher.scheduled().await.is_empty());

    let (mut run2, _) = orchestrator.create_run(&compiled).await.unwrap();
    settle(&orchestrator, &compiled, &mut run2).await.unwrap();
    assert_eq!(run2.node_sources["a"], "cache");
}

#[tokio::test]
async fn a_direct_step_is_a_receipt_and_a_failed_one_is_retried() {
    let h = harness();
    let tries = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seen = tries.clone();
    let adapter = crate::executor_adapter::NamespaceAdapter::new(["service"], move |_executor, _input| {
        let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move {
            if n == 0 {
                return Err(WorkflowError::Dispatcher("provider busy".into()));
            }
            Ok(json!({"ok": true}))
        })
    });
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(h.registry.clone())
        .with_executor_registry(Arc::new(crate::executor_adapter::ExecutorRegistry::new().with(Arc::new(adapter))));
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-retry", "name": "retry", "trigger": {"type": "manual"},
        "steps": [{"id": "a", "name": "a", "executor": "service::demo.call", "type": "autonomous", "idempotent": false, "skippable": false,
                   "input": {}, "output_schema": {"type": "object"}, "guards": {"retry": {"max_attempts": 2, "fallback": "abort"}}}],
        "edges": [{"from": "a"}]
    }));
    let (mut run, _) = orchestrator.create_run(&compiled).await.unwrap();
    // A tick only records the call; nothing is called under the run.
    orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.node_states["a"], NodeRunState::Running);
    assert_eq!(tries.load(std::sync::atomic::Ordering::SeqCst), 0);
    let first = orchestrator.take_direct_calls(&mut run);
    assert_eq!(first.len(), 1);
    assert!(orchestrator.take_direct_calls(&mut run).is_empty(), "a call is handed out once");

    let failed = orchestrator.execute_direct_call(&first[0]).await;
    orchestrator.handle_direct_result(&compiled, &mut run, failed.clone()).await.unwrap();
    assert!(matches!(
        orchestrator.handle_direct_result(&compiled, &mut run, failed).await,
        Err(WorkflowError::StaleThunkResult(_))
    ));
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    assert_eq!(run.status, RunStatus::Completed, "{:?}", run.node_errors);
    assert_eq!(run.node_attempts["a"], 2);
    assert!(run.pending_calls.is_empty());
}

#[tokio::test]
async fn human_confirm_and_branch_flow_still_work() {
    let h = harness();
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-human", "name": "human", "trigger": {"type": "manual"},
        "steps": [
            {"id": "plan", "name": "plan", "executor": "/tool/test.echo@1", "type": "autonomous", "idempotent": true, "skippable": false,
             "input": {"value": "draft"}, "output_schema": {"type": "object", "properties": {"echo": {"type": "string"}}, "required": ["echo"]}},
            {"id": "review", "name": "review", "type": "human_confirm", "skippable": false, "subject_ref": "${plan.output}", "prompt": "ok?",
             "output_schema": {"type": "object", "properties": {"decision": {"type": "string", "enum": ["approved", "rejected"]}, "final_subject": {"type": "object", "properties": {"echo": {"type": "string"}}, "required": ["echo"]}}, "required": ["decision", "final_subject"]}},
            {"id": "publish", "name": "publish", "executor": "/tool/test.echo@1", "type": "autonomous", "idempotent": true, "skippable": true,
             "input": {"value": "${review.output.final_subject}"}, "output_schema": {"type": "object"}}
        ],
        "nodes": [{"type": "branch", "id": "decision", "on": "${review.output.decision}", "paths": {"approved": "publish", "rejected": "publish"}, "max_iterations": 2}],
        "edges": [{"from": "plan", "to": "review"}, {"from": "review", "to": "decision"}, {"from": "publish"}]
    }));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let plan = h.dispatcher.scheduled().await[0].execution.clone();
    h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&plan, json!({"echo": "draft"}))).await.unwrap();
    let events = h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert!(events.iter().any(|e| e.event_type == "step.waiting_human"));
    assert_eq!(run.status, RunStatus::WaitingHuman);

    h.orchestrator
        .handle_human_action(&compiled, &mut run, HumanAction { node_id: "review".into(), action: HumanActionKind::Approve, payload: None, actor: "human/test".into() })
        .await
        .unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.node_outputs["decision"]["branch"], "approved");
    assert_eq!(run.node_states["publish"], NodeRunState::Running);
    let publish = h.dispatcher.scheduled().await[1].execution.clone();
    assert_eq!(h.dispatcher.scheduled().await[1].thunk.params["value"]["echo"], "draft");
    h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&publish, json!({"echo": 1}))).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    assert_eq!(run.status, RunStatus::Completed);
}

#[tokio::test]
async fn submit_step_output_cancels_pending_execution() {
    let h = harness();
    let compiled = compile(&h.registry, echo_chain(json!("agent")));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    h.orchestrator
        .submit_step_output(&compiled, &mut run, "a", "agent", json!({"echo": "manual"}))
        .await
        .unwrap();
    assert_eq!(h.dispatcher.cancelled().await, vec![a.execution_id.clone()]);
    assert_eq!(run.node_sources["a"], "submitted");
    assert!(matches!(
        h.orchestrator.handle_thunk_result(&compiled, &mut run, success(&a, json!({"echo": "late"}))).await,
        Err(WorkflowError::StaleThunkResult(_))
    ));
    assert_eq!(run.node_outputs["a"]["echo"], "manual");
}

#[tokio::test]
async fn tracker_sees_execution_keyed_thunks_and_structured_step_errors() {
    let tracker = Arc::new(RecordingTaskTracker::new());
    let h = harness_with(tracker.clone());
    let compiled = compile(&h.registry, echo_chain(json!("track")));
    let (mut run, _) = h.orchestrator.create_run(&compiled).await.unwrap();
    h.orchestrator.tick(&compiled, &mut run).await.unwrap();
    let a = h.dispatcher.scheduled().await[0].execution.clone();
    let view = tracker.thunk(&run.run_id, &a.execution_id).await.expect("thunk task view");
    assert_eq!(view.thunk_obj_id, a.thunk_obj_id.to_string());
    assert_eq!(view.attempt, 1);
    h.orchestrator
        .handle_thunk_result(&compiled, &mut run, ThunkExecutionResult::failed(&a, ThunkExecutionError::new("timeout", "too slow")))
        .await
        .unwrap();
    let step = tracker.step(&run.run_id, "a").await.unwrap();
    assert_eq!(step.state, NodeRunState::Failed);
    assert_eq!(step.error_detail.as_ref().unwrap()["code"], "timeout");
    assert_eq!(step.error.as_deref(), Some("timeout: too slow"));
    let _ = h.echo.calls();
}

/// A service adapter that answers like AICC and counts what it is asked.
fn counting_aicc() -> (Arc<crate::executor_adapter::ExecutorRegistry>, Arc<std::sync::Mutex<Vec<(String, Value)>>>) {
    let calls: Arc<std::sync::Mutex<Vec<(String, Value)>>> = Arc::default();
    let seen = calls.clone();
    let adapter = crate::executor_adapter::NamespaceAdapter::new(["service"], move |executor, input| {
        let executor = executor.as_str().to_string();
        let input = input.clone();
        seen.lock().unwrap().push((executor.clone(), input.clone()));
        Box::pin(async move {
            if executor.ends_with("route.resolve") {
                return Ok(json!({"selected_exact_model": "asr-1@p", "selected_model_uid": "u", "provider_instance_name": "p", "route_trace": {}}));
            }
            let obj = input.pointer("/audio/obj_id").and_then(Value::as_str).unwrap_or("?").to_string();
            Ok(json!({"task_id": format!("t-{obj}"), "status": "succeeded", "text": format!("heard {obj}"),
                      "segments": [{"id": "0", "start_seconds": 1.0, "end_seconds": 2.5, "text": format!("heard {obj}")}]}))
        })
    });
    (Arc::new(crate::executor_adapter::ExecutorRegistry::new().with(Arc::new(adapter))), calls)
}

#[tokio::test]
async fn for_each_service_shards_merge_object_items_and_reuse_the_adapter_cache() {
    let h = harness();
    let (adapters, calls) = counting_aicc();
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(h.registry.clone())
        .with_executor_registry(adapters);
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-asr", "name": "asr", "trigger": {"type": "manual"},
        "steps": [
            {"id": "seed", "name": "seed", "executor": "/tool/test.echo@1", "type": "autonomous", "idempotent": true, "skippable": false,
             "input": {"value": "x"}, "output_mode": "finite_seekable",
             "output_schema": {"type": "object", "properties": {"echo": {"type": "array"}, "element_schema": {"type": "object"}}},
             "guards": {"retry": {"max_attempts": 1, "fallback": "abort"}}},
            {"id": "route", "name": "route", "executor": "service::aicc.route.resolve", "type": "autonomous", "idempotent": false, "skippable": false,
             "input": {"api_type": "audio.asr", "logical_model": "audio.asr"}, "output_schema": {"type": "object", "properties": {"selected_exact_model": {"type": "string"}}}},
            {"id": "asr", "name": "asr", "executor": "service::aicc.audio.asr", "type": "autonomous", "idempotent": true, "skippable": false,
             "input": {"exact_model": "${route.output.selected_exact_model}"}, "output_schema": {"type": "object"}}
        ],
        "nodes": [{"type": "for_each", "id": "loop", "items": "${seed.output.echo}", "steps": ["asr"], "max_items": 10, "concurrency": 2}],
        "edges": [{"from": "seed", "to": "route"}, {"from": "route", "to": "loop"}, {"from": "loop"}]
    }));
    let items = json!([
        {"audio": {"kind": "named_object", "obj_id": "cyfile:a"}},
        {"audio": {"kind": "named_object", "obj_id": "cyfile:b"}},
        {"audio": {"kind": "named_object", "obj_id": "cyfile:c"}}
    ]);
    for round in 0..2 {
        let (mut run, _) = orchestrator.create_run(&compiled).await.unwrap();
        settle(&orchestrator, &compiled, &mut run).await.unwrap();
        if round == 0 {
            let seed = h.dispatcher.scheduled().await.last().unwrap().execution.clone();
            orchestrator.handle_thunk_result(&compiled, &mut run, success(&seed, json!({"echo": items}))).await.unwrap();
            settle(&orchestrator, &compiled, &mut run).await.unwrap();
        } else {
            assert_eq!(run.node_sources["seed"], "cache");
        }
        assert_eq!(run.status, RunStatus::Completed, "round {round}: {:?}", run.node_errors);
        let out = run.output["loop"].as_array().unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[1]["text"], "heard cyfile:b", "outputs keep the item order");
    }
    let calls = calls.lock().unwrap().clone();
    let asr: Vec<&Value> = calls.iter().filter(|(e, _)| e.ends_with("audio.asr")).map(|(_, i)| i).collect();
    let routes = calls.iter().filter(|(e, _)| e.ends_with("route.resolve")).count();
    assert_eq!(routes, 2, "the route is resolved on every run");
    assert_eq!(asr.len(), 3, "the second run transcribes nothing again");
    for input in asr {
        assert_eq!(input["exact_model"], "asr-1@p");
        assert!(input.get("_item").is_none() && input.get("_index").is_none(), "{input}");
        assert_eq!(input["audio"]["kind"], "named_object");
    }
}

#[tokio::test]
async fn a_failed_service_shard_fails_the_for_each_with_its_error() {
    let h = harness();
    let adapter = crate::executor_adapter::NamespaceAdapter::new(["service"], |_executor, input| {
        let input = input.clone();
        Box::pin(async move {
            if input["n"] == 2 {
                return Err(WorkflowError::Dispatcher("aicc audio.asr failed: no provider".into()));
            }
            Ok(json!({"ok": input["n"]}))
        })
    });
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(h.registry.clone())
        .with_executor_registry(Arc::new(crate::executor_adapter::ExecutorRegistry::new().with(Arc::new(adapter))));
    let compiled = compile(&h.registry, json!({
        "schema_version": "0.2.0", "id": "wf-fail", "name": "fail", "trigger": {"type": "manual"},
        "steps": [
            {"id": "seed", "name": "seed", "executor": "/tool/test.echo@1", "type": "autonomous", "idempotent": true, "skippable": false,
             "input": {"value": "x"}, "output_mode": "finite_seekable",
             "output_schema": {"type": "object", "properties": {"echo": {"type": "array"}, "element_schema": {"type": "object"}}},
             "guards": {"retry": {"max_attempts": 1, "fallback": "abort"}}},
            {"id": "body", "name": "body", "executor": "service::demo.call", "type": "autonomous", "idempotent": true, "skippable": false,
             "input": {}, "output_schema": {"type": "object"}}
        ],
        "nodes": [{"type": "for_each", "id": "loop", "items": "${seed.output.echo}", "steps": ["body"], "max_items": 10, "concurrency": 4}],
        "edges": [{"from": "seed", "to": "loop"}, {"from": "loop"}]
    }));
    let (mut run, _) = orchestrator.create_run(&compiled).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    let seed = h.dispatcher.scheduled().await[0].execution.clone();
    orchestrator.handle_thunk_result(&compiled, &mut run, success(&seed, json!({"echo": [{"n": 1}, {"n": 2}, {"n": 3}]}))).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.node_errors["loop"]["code"], "executor_error");
    assert!(run.node_errors["loop"]["message"].as_str().unwrap().contains("no provider"));
    assert_eq!(run.node_errors["loop"]["details"]["shard"], 1);
}

fn media_registry() -> Arc<FunctionRegistry> {
    let mut registry = FunctionRegistry::new();
    crate::functions::register_builtin_functions(&mut registry).unwrap();
    Arc::new(registry)
}

fn understand() -> CompiledWorkflow {
    let definition: WorkflowDefinition = serde_json::from_str(crate::system_defs::MEDIA_UNDERSTAND_JSON).unwrap();
    compile_workflow_with(definition, &media_registry()).unwrap().workflow
}

fn understand_trigger() -> Value {
    json!({
        "obj_id": "cyfile:in", "content_id": "mix:in", "size": 4000, "name": "talk.webm",
        "model": {"exact_model": "m@p", "capabilities": ["vision"], "limits": {"max_context_tokens": 100000}},
        "page_range": [], "max_pages": 200, "ocr_lang": "auto", "segment_ms": 60000, "frames_per_segment": 4
    })
}

fn plan_output(path: &str, kind: &str, mime: &str) -> Value {
    json!({"path": path, "kind": kind, "mime": mime, "name": "talk.webm", "reason": format!("{kind}: planned {path}"),
           "facts": {"kind": kind, "mime": mime, "bytes": 4000},
           "fit": {"max_long_edge": 2048, "max_pixels": 4194304, "max_bytes": 3670016},
           "transcode": {"format": "mp3", "mime": "audio/mpeg"}, "office_format": ""})
}

/// Ticks, then makes each direct call the run waits for and applies its
/// result, as the driver does off the run's lock, until none is left.
async fn settle<T: WorkflowTaskTracker + 'static>(
    orchestrator: &TestOrchestrator<T>,
    compiled: &CompiledWorkflow,
    run: &mut WorkflowRun,
) -> WorkflowResult<Vec<EventEnvelope>> {
    let mut events = orchestrator.tick(compiled, run).await?;
    loop {
        let calls = orchestrator.take_direct_calls(run);
        if calls.is_empty() {
            return Ok(events);
        }
        for call in calls {
            let result = orchestrator.execute_direct_call(&call).await;
            match orchestrator.handle_direct_result(compiled, run, result).await {
                Ok(more) => events.extend(more),
                Err(WorkflowError::StaleThunkResult(_)) => {}
                Err(err) => return Err(err),
            }
            if !run.is_terminal() {
                events.extend(orchestrator.tick(compiled, run).await?);
            }
        }
    }
}

/// Feeds the result of the thunk scheduled for `node_id` and ticks; returns
/// that thunk's params.
async fn answer<T: WorkflowTaskTracker + 'static>(
    orchestrator: &TestOrchestrator<T>,
    dispatcher: &InMemoryThunkDispatcher,
    compiled: &CompiledWorkflow,
    run: &mut WorkflowRun,
    node_id: &str,
    result: Result<Value, ThunkExecutionError>,
) -> BTreeMap<String, Value> {
    let scheduled = dispatcher.scheduled().await;
    let thunk = scheduled
        .iter()
        .rev()
        .find(|s| s.execution.run_id == run.run_id && s.execution.node_id == node_id)
        .unwrap_or_else(|| panic!("{node_id} was not scheduled; states {:?}", run.node_states))
        .clone();
    let receipt = match result {
        Ok(value) => success(&thunk.execution, value),
        Err(error) => ThunkExecutionResult::failed(&thunk.execution, error),
    };
    orchestrator.handle_thunk_result(compiled, run, receipt).await.unwrap();
    settle(orchestrator, compiled, run).await.unwrap();
    thunk.thunk.params.clone()
}

#[tokio::test]
async fn understand_transcribes_a_recording_the_model_does_not_hear_into_one_file() {
    let h = harness();
    let (adapters, calls) = counting_aicc();
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(media_registry())
        .with_executor_registry(adapters);
    let compiled = understand();
    let options = RunOptions { trigger_output: Some(understand_trigger()), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    let d = &h.dispatcher;
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    let params = answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(plan_output("transcribe", "audio", "audio/webm"))).await;
    assert_eq!(params["content_id"], "mix:in");
    assert_eq!(params["name"], "talk.webm");
    assert_eq!(params["model"]["exact_model"], "m@p");
    let split = json!({"status": "ok", "duration_ms": 90000, "codec": "opus",
        "segments": [
            {"index": 1, "start_ms": 0, "end_ms": 60000, "audio_obj_id": "cyfile:s1"},
            {"index": 2, "start_ms": 60000, "end_ms": 90000, "audio_obj_id": "cyfile:s2"}
        ],
        "asr_items": [
            {"audio": {"kind": "named_object", "obj_id": "cyfile:s1"}},
            {"audio": {"kind": "named_object", "obj_id": "cyfile:s2"}}
        ]});
    let params = answer(&orchestrator, d, &compiled, &mut run, "split_audio", Ok(split)).await;
    assert_eq!(params["segment_ms"], 60000);
    // Route and both transcriptions ran in the orchestrator; the transcript step is next.
    assert_eq!(run.node_states["transcribe"], NodeRunState::Completed);
    assert_eq!(calls.lock().unwrap().len(), 3);
    let transcript = json!({"status": "ok", "path": "file", "reason": "audio: planned transcribe; fits",
        "transcript_obj_id": "cyfile:tx", "bytes": 60, "duration_ms": 90000, "segments": []});
    let params = answer(&orchestrator, d, &compiled, &mut run, "transcript", Ok(transcript)).await;
    assert_eq!(params["family"], "audio");
    assert_eq!(params["asr"].as_array().unwrap().len(), 2);
    assert_eq!(params["asr"][1]["text"], "heard cyfile:s2");
    let params = answer(&orchestrator, d, &compiled, &mut run, "result_transcript",
        Ok(json!({"kind": "file", "obj_id": "cyfile:tx", "mime": "text/plain", "name": "talk.txt", "reason": "r", "transcript": true}))).await;
    assert_eq!(params["output"]["obj_id"], "cyfile:tx");
    assert_eq!(params["output"]["transcript"], true);
    assert_eq!(params["output"]["reason"], "audio: planned transcribe; fits");
    assert_eq!(run.status, RunStatus::Completed, "{:?}", run.node_states);
    let results: Vec<&String> = run.output.keys().filter(|k| k.starts_with("result")).collect();
    assert_eq!(results, vec!["result_transcript"]);
    assert_eq!(run.node_states["result_original"], NodeRunState::Pending);
}

#[tokio::test]
async fn understand_builds_a_video_folder_from_speech_and_segmented_frames() {
    let h = harness();
    let (adapters, calls) = counting_aicc();
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(media_registry())
        .with_executor_registry(adapters);
    let compiled = understand();
    let d = &h.dispatcher;

    // A video with speech: one segment transcribed, then frames by segment.
    let options = RunOptions { trigger_output: Some(understand_trigger()), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(plan_output("video_folder", "video", "video/mp4"))).await;
    let split = json!({"status": "ok", "duration_ms": 30000,
        "segments": [{"index": 1, "start_ms": 0, "end_ms": 30000, "audio_obj_id": "cyfile:v1"}],
        "asr_items": [{"audio": {"kind": "named_object", "obj_id": "cyfile:v1"}}]});
    answer(&orchestrator, d, &compiled, &mut run, "split_audio", Ok(split)).await;
    assert_eq!(calls.lock().unwrap().len(), 2, "route and one segment");
    let params = answer(&orchestrator, d, &compiled, &mut run, "transcript",
        Ok(json!({"status": "ok", "path": "video", "reason": "r", "transcript_obj_id": "cyfile:tx", "bytes": 10, "duration_ms": 30000, "segments": []}))).await;
    assert_eq!(params["family"], "video");
    assert_eq!(params["asr"][0]["text"], "heard cyfile:v1");
    let params = answer(&orchestrator, d, &compiled, &mut run, "frames", Ok(json!({"frames": [], "duration_ms": 30000}))).await;
    assert_eq!(params["strategy"], "segmented");
    assert_eq!(params["frames_per_segment"], 4);
    assert_eq!(params["segment_ms"], 60000);
    let params = answer(&orchestrator, d, &compiled, &mut run, "video_catalog",
        Ok(json!({"manifest_obj_id": "mmanifest:v", "summary": {}, "complete": true}))).await;
    assert_eq!(params["family"], "video");
    assert_eq!(params["transcript"]["transcript_obj_id"], "cyfile:tx");
    answer(&orchestrator, d, &compiled, &mut run, "result_video_folder",
        Ok(json!({"kind": "folder", "manifest_obj_id": "mmanifest:v", "reason": "r"}))).await;
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.output.keys().collect::<Vec<_>>(), vec!["result_video_folder"]);

    // A video without sound never asks AICC for a speech model.
    let mut silent = understand_trigger();
    silent["content_id"] = json!("mix:silent");
    let options = RunOptions { trigger_output: Some(silent), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(plan_output("video_folder", "video", "video/mp4"))).await;
    answer(&orchestrator, d, &compiled, &mut run, "split_audio",
        Ok(json!({"status": "absent", "duration_ms": 30000, "segments": [], "asr_items": []}))).await;
    assert_eq!(calls.lock().unwrap().len(), 2, "no route, no transcription");
    assert_eq!(run.node_states["asr_route"], NodeRunState::Pending);
    let params = answer(&orchestrator, d, &compiled, &mut run, "silent_transcript",
        Ok(json!({"status": "absent", "path": "video", "reason": "r", "transcript_obj_id": "cyfile:none", "bytes": 10, "duration_ms": 30000, "segments": []}))).await;
    assert_eq!(params["asr"], json!([]));
    assert_eq!(params["split"]["status"], "absent");
    answer(&orchestrator, d, &compiled, &mut run, "silent_frames", Ok(json!({"frames": [], "duration_ms": 30000}))).await;
    let params = answer(&orchestrator, d, &compiled, &mut run, "silent_catalog",
        Ok(json!({"manifest_obj_id": "mmanifest:s", "summary": {}, "complete": true}))).await;
    assert_eq!(params["transcript"]["status"], "absent");
    answer(&orchestrator, d, &compiled, &mut run, "result_silent_video_folder",
        Ok(json!({"kind": "folder", "manifest_obj_id": "mmanifest:s", "reason": "r"}))).await;
    assert_eq!(run.status, RunStatus::Completed, "{:?}", run.node_states);
    assert_eq!(run.output.keys().collect::<Vec<_>>(), vec!["result_silent_video_folder"]);
}

#[tokio::test]
async fn understand_converts_office_and_refuses_what_it_cannot_take() {
    let h = harness();
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(media_registry());
    let compiled = understand();
    let d = &h.dispatcher;

    // Office -> PDF the model reads as it is.
    let options = RunOptions { trigger_output: Some(understand_trigger()), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    let mut office = plan_output("office", "office", "application/vnd.openxmlformats-officedocument.wordprocessingml.document");
    office["office_format"] = json!("docx");
    answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(office)).await;
    let params = answer(&orchestrator, d, &compiled, &mut run, "to_pdf",
        Ok(json!({"pdf_content_id": "mix:pdf", "pdf_obj_id": "cyfile:pdf", "pages": 3}))).await;
    assert_eq!(params["format"], "docx");
    let params = answer(&orchestrator, d, &compiled, &mut run, "plan_pdf", Ok(plan_output("original", "pdf", "application/pdf"))).await;
    assert_eq!(params["content_id"], "mix:pdf");
    let params = answer(&orchestrator, d, &compiled, &mut run, "result_office_pdf",
        Ok(json!({"kind": "file", "obj_id": "cyfile:pdf", "mime": "application/pdf", "name": "talk.pdf", "reason": "r"}))).await;
    assert_eq!(params["output"]["obj_id"], "cyfile:pdf");
    assert_eq!(params["output"]["reason"], json!(["office: planned office", "pdf: planned original"]));
    assert_eq!(run.status, RunStatus::Completed);

    // An archive: the refusal fails the run with the plan's reason.
    let mut zip = understand_trigger();
    zip["content_id"] = json!("mix:zip");
    let options = RunOptions { trigger_output: Some(zip), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(plan_output("unsupported", "archive", "application/zip"))).await;
    let params = answer(&orchestrator, d, &compiled, &mut run, "refuse",
        Err(ThunkExecutionError::new("unsupported_media", "archive: planned unsupported"))).await;
    assert_eq!(params["reason"], "archive: planned unsupported");
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.node_errors["refuse"]["code"], "unsupported_media");
}

/// U7: the example entry of an organization (examples/media.understand.enterprise.json)
/// compiles against the built-in functions, keeps every product through its own
/// storage adapter before the result, and refuses by policy before converting.
#[tokio::test]
async fn the_enterprise_example_audits_keeps_and_refuses_by_policy() {
    let raw = include_str!("../../examples/media.understand.enterprise.json");
    let definition: WorkflowDefinition = serde_json::from_str(raw).unwrap();
    let compiled = compile_workflow_with(definition, &media_registry()).unwrap().workflow;
    let tools = compiled.definition.steps.iter().filter(|s| s.executor.as_deref().is_some_and(|e| e.starts_with("/tool/"))).count();
    assert_eq!(compiled.resolved_functions.len(), tools, "every /tool/ step binds a built-in function");
    for path in crate::functions::media::plan::PATHS {
        assert!(compiled.graph.branch_targets["audit"].contains_key(path), "audit misses {path}");
    }
    // Same contract as the system entry: the trigger, and results named result*.
    let system: Value = serde_json::from_str(crate::system_defs::MEDIA_UNDERSTAND_JSON).unwrap();
    let ours: Value = serde_json::from_str(raw).unwrap();
    let keys = |v: &Value| v["trigger"]["input_schema"]["properties"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&ours), keys(&system));
    assert!(compiled.graph.terminal_from.iter().all(|t| t.starts_with("result") || t.starts_with("refuse")));

    let kept: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    let seen = kept.clone();
    let adapter = crate::executor_adapter::NamespaceAdapter::new(["service"], move |executor, input| {
        assert_eq!(executor.as_str(), "service::kb.store");
        seen.lock().unwrap().push(input.clone());
        let stored = input["objects"].clone();
        Box::pin(async move { Ok(json!({"stored": stored})) })
    });
    let h = harness();
    let orchestrator = WorkflowOrchestrator::new(h.dispatcher.clone(), h.store.clone(), Arc::new(NoopTaskTracker))
        .with_functions(media_registry())
        .with_executor_registry(Arc::new(crate::executor_adapter::ExecutorRegistry::new().with(Arc::new(adapter))));
    let d = &h.dispatcher;

    // What the model takes as it is: kept, then returned.
    let options = RunOptions { trigger_output: Some(understand_trigger()), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(plan_output("original", "text", "text/plain"))).await;
    assert_eq!(kept.lock().unwrap().clone(), vec![json!({"objects": ["cyfile:in"], "folder": "/knowledge/media"})]);
    let params = answer(&orchestrator, d, &compiled, &mut run, "result_original",
        Ok(json!({"kind": "file", "obj_id": "cyfile:in", "mime": "text/plain", "name": "talk.webm", "reason": "r"}))).await;
    assert_eq!(params["output"]["obj_id"], "cyfile:in");
    assert_eq!(run.status, RunStatus::Completed);

    // A recording: refused by policy before anything is converted or kept.
    let mut recording = understand_trigger();
    recording["content_id"] = json!("mix:recording");
    let options = RunOptions { trigger_output: Some(recording), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(plan_output("transcribe", "audio", "audio/mpeg"))).await;
    let params = answer(&orchestrator, d, &compiled, &mut run, "refuse_by_policy",
        Err(ThunkExecutionError::new("unsupported_media", "this organization does not send recordings or videos to models"))).await;
    assert!(params["reason"].as_str().unwrap().contains("recordings"));
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(kept.lock().unwrap().len(), 1);

    // One the model would hear as it is: refused all the same.
    let mut voice = understand_trigger();
    voice["content_id"] = json!("mix:voice");
    let options = RunOptions { trigger_output: Some(voice), ..Default::default() };
    let (mut run, _) = orchestrator.create_run_with_options(&compiled, BTreeMap::new(), options).await.unwrap();
    settle(&orchestrator, &compiled, &mut run).await.unwrap();
    answer(&orchestrator, d, &compiled, &mut run, "capabilities", Ok(json!({"revision": "r"}))).await;
    answer(&orchestrator, d, &compiled, &mut run, "plan", Ok(plan_output("original", "audio", "audio/webm"))).await;
    answer(&orchestrator, d, &compiled, &mut run, "refuse_by_policy",
        Err(ThunkExecutionError::new("unsupported_media", "this organization does not send recordings or videos to models"))).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(kept.lock().unwrap().len(), 1);
}
