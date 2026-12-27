//! The live run of a drive: creating a fresh `LLMContext` for a run (§4.4),
//! resuming the live run (§8.6), the mid-run context-limit rewrite (X7),
//! suspending a process into `process_stack`, committing an input batch
//! (§8.3) and removing unreferenced runs.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use agent_tool::exec_tracking::{in_flight_call, HostRunInfo};
use agent_tool::llm_bash::RunBinding;
use agent_tool::xllm::{
    create_run_llm, hosted_waist_deps, rebuild_toolset, EffectiveConfig, LoopModel, RunRecord,
    RunStatus, XllmTask,
};
use buckyos_api::{AiContent, AiMessage, AiRole, AiToolResultContent, ResourceRef};
use llm_context::deps::{Injection, LLMContextDeps, LlmClient, ToolManager};
use llm_context::error::{LLMComputeError, ProviderFailure};
use llm_context::outcome::{LLMContextOutcome, ResumeFill};
use llm_context::state::LLMContextSnapshot;
use agent_tool::task_model::RunningTaskResolver;
use llm_context::LLMContext;
use serde_json::{json, Value};

use crate::error::{OpenDanError, Result};
use crate::protocol::*;
use crate::runtime::SessionEnv;
use crate::session::runs::RunHandle;

use super::flush::{run_history_entries, FlushMarks};
use super::history::{
    build_chat_history, build_history_for, compact_for_limit, Built, HistoryLine, HistoryShape,
    LimitLine, Summarizer,
};
use agent_tool::llm_compress::CompressReport;
use super::hook::{scope_touching, SessionCheckpointHook};
use super::inputs::confirm_inputs;
use super::receipts::{
    apply_receipt, host_meta_of, positions_of, snapshot_host_meta, with_host_meta,
};
use super::shared::{commit_and_report, counted, LiveCtx, Shared};
use super::tools::{BehaviorTool, SessionToolManager};

/// Mid-run compactions in a row (no successful inference between them)
/// before a context-limit run is paused.
const MAX_LIMIT_COMPACTIONS: u32 = 3;

/// Remove an unreferenced run: lock, then delete. Processes a run's
/// commands left behind are not the run's to stop (long-tool TODO §3.2).
pub(super) async fn remove_if_safe(sh: &Shared, run_id: &str) -> Result<bool> {
    let runs = sh.dir.runs();
    let Some(lock) = runs.try_lock(run_id)? else {
        return Ok(false); // someone executes it (xllm?)
    };
    match runs.record(run_id) {
        Err(_) if runs.dir().join(run_id).join("run.json").exists() => {
            log::warn!("keeping unreferenced run {run_id}: its record is unreadable");
            return Ok(false);
        }
        // A background task of the run may still run: its execution
        // directory (`exec/<call_id>`) is where its output and exit go.
        Ok(record)
            if record
                .host
                .as_ref()
                .and_then(|h| h.extra.get("tasks"))
                .and_then(Value::as_array)
                .is_some_and(|t| !t.is_empty()) =>
        {
            log::debug!("keeping run {run_id}: its background tasks are not settled");
            return Ok(false);
        }
        _ => {}
    }
    runs.remove_locked(run_id, &lock)?;
    Ok(true)
}

/// What a UI session's `shell` description adds: the session's PATH.
pub const UI_SHELL_NOTE: &str = "Its PATH provides `agent-session` (this session's commands) and the agent's tools.";

/// The command a UI session follows `shell` tasks with (`group:bash_core`).
pub const UI_TASK_CLI: &str = "agent-session task";

/// Opening of the runtime protocol of a session's runs.
pub const SESSION_PROTOCOL_INTRO: &str = "You are running inside an Agent Session. Work on the session's objective with the inputs you are given; the session delivers your result and decides what follows it. Use only the material provided and the results you obtain in this session; distinguish verified facts from assumptions.";

fn default_llm_context() -> Value {
    json!({ "tools": { "enabled": true } })
}

/// xllm deps of a run at call depth `depth` (sub contexts in progress above
/// it): the session's runtime and, when the session declares sub context
/// behaviors, the `call_behavior` tool and the named functions of their
/// `[tool]` declarations (offered where a tool list names
/// `behavior:<name>`).
async fn xllm_deps_for(
    sh: &Arc<Shared>,
    env: &SessionEnv,
    depth: usize,
    function_call: bool,
) -> Result<agent_tool::xllm::XllmDeps> {
    let mut x = sh.deps.xllm.clone();
    x.runtime = Some(sh.deps.runtime.clone());
    x.runtime_env = env.env.iter().cloned().collect();
    x.runtime_path_prefix = env.path_layers.clone();
    x.skip_workdir_lock = true;
    x.executor_records = Some(sh.dir.state_dir());
    // Hints shown once per session, dedup keys of this drive.
    x.hint_ledger = Some(sh.hints.clone());
    if x.host_protocol == agent_tool::xllm::HostProtocolFlavor::OneShot {
        // A session is not a one-shot task: whether the agent may wait for
        // the user is the session's rule (`session.policy.wait_user_msg`).
        x.host_protocol = agent_tool::xllm::HostProtocolFlavor::Session {
            intro: SESSION_PROTOCOL_INTRO.to_string(),
        };
    }
    let (behaviors, max_depth, kind, completion) = {
        let s = sh.session.lock().await;
        (
            s.config
                .behaviors()
                .map_err(OpenDanError::InvalidArgument)?,
            s.config.session.policy.max_process_depth as usize,
            s.config.session.kind,
            s.config.session.policy.completion,
        )
    };
    if kind == SessionKind::Ui && function_call {
        // A conversation states its constraints, commands and reply
        // contract itself: xllm's capability list, command manual and loop
        // rules stay out of its system text (they are still recorded in
        // run.json; a behavior loop keeps them: its reply shape is defined
        // there). Tasks are followed through `agent-session task`.
        x.host_prompt_sections = agent_tool::xllm::HostPromptSections::NONE;
        x.task_cli = Some(UI_TASK_CLI.to_string());
        x.shell_note = Some(UI_SHELL_NOTE.to_string());
    }
    // Sub sessions (`session:<sid>`) are answered from the registry; other
    // task ids (`t-`) go to the host's resolver. `shell` commands that
    // outlive their wait stay tasks of this process (`local:`).
    x.buckyos_tasks = Some(host_task_resolver(sh));
    let mut functions = std::collections::BTreeSet::new();
    if let Some(tool) = BehaviorTool::any(&behaviors, depth, max_depth) {
        functions.insert(TOOL_CALL_BEHAVIOR.to_string());
        x.host_tools
            .insert(TOOL_CALL_BEHAVIOR.to_string(), Arc::new(tool));
    }
    for (key, tool) in BehaviorTool::named(&behaviors, depth, max_depth) {
        functions.insert(agent_tool::AgentTool::spec(&tool).name);
        x.host_tools.insert(key, Arc::new(tool));
    }
    *sh.behavior_functions.lock().expect("behavior functions") = functions;
    x.host_tools
        .insert(TOOL_REPORT.into(), Arc::new(super::reports::ReportTool::for_kind(kind)));
    if kind == SessionKind::Ui && function_call {
        x.host_tools
            .insert(TOOL_SUBMIT_REPLY.into(), Arc::new(super::reports::SubmitReplyTool));
    }
    if super::consolidation::caps(sh).consolidation {
        x.host_tools.insert(
            super::consolidation::TOOL_BEGIN.into(),
            Arc::new(super::consolidation::BeginTool),
        );
        x.host_tools.insert(
            super::consolidation::TOOL_COMMIT.into(),
            Arc::new(super::consolidation::CommitTool),
        );
    }
    if completion == CompletionPolicy::ExplicitReport {
        if let agent_tool::xllm::HostProtocolFlavor::Session { intro } = &mut x.host_protocol {
            intro.push_str(" This session requires an explicit final report: call report with is_end=true (function call loop), or use <report end=\"true\"> (behavior loop). Plain assistant completion does not successfully finish this session.");
            if kind == SessionKind::Work && depth == 0 {
                intro.push_str(" The final Work report requires an outcome: succeeded, failed or blocked. Use the outcome argument or the XML report's outcome attribute.");
            }
        }
    }
    Ok(x)
}

/// The resolver of the tasks a host answers for: sub sessions
/// (`session:<sid>`), else the resolver the host injected (TaskMgr `t-`
/// tasks of krpc tools).
pub(super) fn host_task_resolver(sh: &Arc<Shared>) -> Arc<dyn RunningTaskResolver> {
    let inner = sh.deps.xllm.buckyos_tasks.clone();
    Arc::new(super::children::SessionTaskResolver::new(
        sh.deps.agent.clone(),
        inner,
    ))
}

/// The configuration a behavior's own context runs with: the session's,
/// with the entry's application system prompt and `llm_context` keys.
fn context_config(cfg: &SessionConfig, entry: &BehaviorEntry) -> SessionConfig {
    let mut c = cfg.clone();
    if let Some(p) = &entry.prompt.system {
        c.prompt.system = Some(p.clone());
    }
    if let Some(over) = entry.llm_context.as_object() {
        if !c.prompt.llm_context.is_object() {
            c.prompt.llm_context = default_llm_context();
        }
        for (k, v) in over {
            c.prompt.llm_context[k.as_str()] = v.clone();
        }
    }
    c
}

fn checkpoint_deps(
    sh: &Arc<Shared>,
    run: &RunHandle,
    cfg: &EffectiveConfig,
    llm: Arc<dyn LlmClient>,
    tools: SessionToolManager,
    rounds: Arc<super::rounds::RoundCounter>,
    resolver: &Arc<dyn RunningTaskResolver>,
) -> llm_context::deps::LLMContextDeps {
    let hook = Arc::new(SessionCheckpointHook::new(sh.clone(), run.clone(), rounds));
    *sh.tasks.lock().expect("tasks") = Some(resolver.clone());
    hosted_waist_deps(cfg, llm, Arc::new(tools))
        .with_checkpoint_hook(hook)
        // Only consulted for a run with a reply contract (`[reply]`).
        .with_output_validator(Arc::new(super::reports::ReplyValidator {
            sh: sh.clone(),
            run: run.clone(),
        }))
}

/// What a new run is created for.
struct NewRun {
    /// Behavior the run executes (`request.behavior_name` of a non-fork run).
    behavior: String,
    /// Entry configuration, `None` for a session without behaviors.
    entry: Option<BehaviorEntry>,
    /// Sub context: the call it answers and the caller's run.
    child: Option<(ChildCall, String)>,
    depth: usize,
}

/// A fresh llm_context for the behavior the session is entering (§4.4). How
/// it is built is decided by the target's entry mode:
///
/// - the session's first run / a `switch_context` target entered for the
///   first time: its own system, tools and model; history as configured
///   (`inherit`), never another context's snapshot;
/// - `create_sub_context` child: its own system and configuration plus the
///   selected history of the caller (`derive_child`);
/// - `fork` child: the caller's system, configuration and complete effective
///   history at the fork point (`fork_snapshot`).
///
/// A child continues the caller's step / action numbering; what it inherited
/// is never written to the worklog by it (`HostMeta.inherited_below`,
/// `base_input_len`).
///
/// `rebuild`: the conversation's prompt was frozen again after a long pause
/// and its history starts from the compression target.
pub(super) async fn new_run_context(
    sh: &Arc<Shared>,
    binding: &Binding,
    env: &SessionEnv,
    rebuild: bool,
) -> Result<LiveCtx> {
    let (cfg, new) = {
        let s = sh.session.lock().await;
        let cfg = s.config.clone();
        let behavior = s
            .state
            .current_behavior
            .clone()
            .or_else(|| cfg.prompt.behavior.clone())
            .unwrap_or_default();
        let child = s
            .state
            .process_stack
            .last()
            .filter(|f| f.role == FrameRole::Caller && s.state.live_run.is_none())
            .and_then(|f| f.call.clone().map(|c| (c, f.run_id.clone())));
        let depth = s.state.call_depth();
        (
            cfg,
            NewRun {
                behavior,
                entry: None,
                child,
                depth,
            },
        )
    };
    let mut new = new;
    if !new.behavior.is_empty() {
        new.entry = Some(sh.deps.assembler.behavior_entry(&cfg, &new.behavior)?);
    }
    match &new.child {
        Some((call, parent)) if call.mode == ContextMode::Fork => {
            let budget = cfg
                .prompt
                .frozen
                .as_ref()
                .and_then(|f| f.behaviors.get(&new.behavior))
                .map(|b| b.budget.clone());
            let reply = new.entry.as_ref().and_then(|e| e.reply.clone());
            fork_run_context(sh, env, parent, new.depth, budget, reply).await
        }
        _ => own_run_context(sh, binding, env, &cfg, &new, rebuild).await,
    }
}

fn parent_snapshot(sh: &Shared, parent: &str) -> Result<(RunRecord, LLMContextSnapshot)> {
    let (record, snap) = sh.dir.runs().load_checked(parent)?;
    let snap = snap
        .ok_or_else(|| OpenDanError::blocked("the caller's run has no snapshot", Some(parent)))?;
    Ok((record, snap))
}

/// fork child: a new run with the caller's configuration, system and
/// complete effective history up to the fork point. The target's frozen
/// `[budget]` limits the branch; nothing that is rendered into the request
/// (system, tools, model) changes, so the provider's prefix cache holds.
async fn fork_run_context(
    sh: &Arc<Shared>,
    env: &SessionEnv,
    parent: &str,
    depth: usize,
    budget: Option<BehaviorBudget>,
    reply: Option<BehaviorReply>,
) -> Result<LiveCtx> {
    let (parent_record, parent_snap) = parent_snapshot(sh, parent)?;
    let sid = sh.dir.sid().to_string();
    let runs = sh.dir.runs();
    let (run_id, lock) = runs.create_locked()?;
    let mut options = llm_context::ForkOptions {
        trace: Some(run_id.clone()),
        ..Default::default()
    };
    if let Some(b) = &budget {
        let mut tools = parent_snap.request.tool_policy.clone();
        if let Some(n) = b.max_tool_iterations {
            tools.max_tool_iterations = n;
        }
        let mut limits = parent_snap.request.budget.clone();
        if let Some(n) = b.max_total_tokens {
            limits.max_total_tokens = Some(n);
        }
        if let Some(n) = b.max_wallclock_ms {
            limits.max_wallclock_ms = Some(n);
        }
        options.tool_policy = Some(tools);
        options.budget = Some(limits);
    }
    // The branch's own reply contract (e.g. the analysis result): only what
    // the reply must look like changes, the prefix stays the caller's.
    if let Some(r) = &reply {
        if !parent_snap.request.behavior_name.is_empty() {
            return Err(OpenDanError::InvalidArgument(
                "[reply] needs the function call loop; the caller runs the behavior loop".into(),
            ));
        }
        options.output = Some(llm_context::OutputSpec::Json {
            schema: Some(r.schema.clone()),
            strict: true,
            max_repairs: Some(1),
        });
    }
    let mut derived = llm_context::fork_snapshot(&parent_snap, options)
        .map_err(|e| OpenDanError::InvalidArgument(e.to_string()))?;
    if let Some(n) = budget.and_then(|b| b.max_consecutive_errors) {
        derived.snapshot.request.error_policy.max_consecutive_errors = n;
    }
    let now = crate::now_ms();
    let mut record = RunRecord {
        run_id: run_id.clone(),
        status: RunStatus::Running,
        created_at_ms: now,
        updated_at_ms: now,
        pending_input: None,
        latest_snapshot_idx: None,
        last_error: None,
        result: None,
        artifacts: Vec::new(),
        usage: Default::default(),
        limit_reason: None,
        interrupt_reason: None,
        compactions: 0,
        pid: std::process::id(),
        host_commit_pending: None,
        handover: None,
        hints_once: Vec::new(),
        ..parent_record
    };
    if let Some(host) = record.host.as_mut() {
        if let Some(extra) = host.extra.as_object_mut() {
            extra.remove("reports");
            extra.remove("finish");
            extra.remove("tasks");
            extra.remove("task_calls");
            extra.remove("task_briefs");
            extra.remove(super::reports::EXTRA_REPLY);
        }
        if let Some(v) = reply.as_ref().and_then(reply_extra) {
            if !host.extra.is_object() {
                host.extra = json!({});
            }
            host.extra[super::reports::EXTRA_REPLY] = v;
        }
    }
    let function_call = record.config.loop_model == LoopModel::FunctionCall;
    // The branch shows the caller's whole history (prompt mechanics TODO D1).
    sh.hints.reset(&crate::session::runs::run_results(&record));
    let xdeps = xllm_deps_for(sh, env, depth, function_call).await?;
    let manager = rebuild_toolset(&record, &xdeps).await?;
    let resolver = manager.resolver();
    let llm = super::route::routed(sh, create_run_llm(&record, &xdeps).await?);
    let config = record.config.clone();
    let workdir = PathBuf::from(&record.workdir);
    let run = RunHandle::new(runs.store().clone(), record, lock);
    run.write()?;
    let tools = SessionToolManager::new(
        sh.clone(),
        Arc::new(manager),
        run.clone(),
        sh.lease.clone(),
        workdir,
        sh.touched.clone(),
        sh.current_tool.clone(),
    );
    let (ctx_llm, rounds) = counted(sh, run.run_id(), llm.clone());
    let deps = checkpoint_deps(sh, &run, &config, ctx_llm, tools, rounds.clone(), &resolver);
    let mut snap = derived.snapshot;
    let meta = HostMeta {
        session_id: sid,
        base_input_len: derived.boundary.messages as u64,
        process_entry: {
            let s = sh.session.lock().await;
            s.state.process_entry.clone()
        },
        inherited_below: derived.boundary.steps_below,
        input_receipts: Vec::new(),
        ..Default::default()
    };
    snap.state.host = Some(with_host_meta(None, &meta));
    let ctx = LLMContext::resume(snap, ResumeFill::ResumeFromMidRun, deps.clone())
        .map_err(|e| OpenDanError::Llm(format!("fork child: {e}")))?;
    *sh.interrupt.lock().expect("interrupt") = Some(ctx.interrupt_handle());
    Ok(LiveCtx {
        behavior: config.loop_model == LoopModel::Behavior,
        ctx,
        run,
        ready: false,
        filled: false,
        deps,
        rounds,
        summary_llm: llm,
        resolver,
        waited: false,
    })
}

/// What a resumed run needs to know of its reply contract (run.json
/// `host.extra.reply`).
fn reply_extra(r: &BehaviorReply) -> Option<Value> {
    (r.asks_field.is_some() || r.contract.is_some())
        .then(|| json!({ "asks_field": r.asks_field, "contract": r.contract }))
}

fn session_env_check(sh: &Shared, env: &SessionEnv) -> Result<Value> {
    let mut values = std::collections::BTreeMap::new();
    let mut refs = Vec::new();
    for (key, value) in &env.env {
        let upper = key.to_ascii_uppercase();
        if ["TOKEN", "PASSWORD", "SECRET", "PRIVATE_KEY"]
            .iter()
            .any(|word| upper.contains(word))
        {
            refs.push(key.clone());
        } else {
            values.insert(key.clone(), value.clone());
        }
    }
    let manifest_path = sh
        .dir
        .runtime_bin_dir()
        .join(crate::runtime::bin_overlay::MANIFEST);
    let manifest = agent_tool::xllm::recorded_session_bin(crate::fsutil::read_json(&manifest_path)?);
    Ok(
        json!({"runtime": sh.deps.runtime.descriptor(), "env": values, "env_refs": refs,
        "path_prefix": env.path_layers, "bin_dir": sh.dir.runtime_bin_dir(), "bin_manifest": manifest}),
    )
}

/// Model of a run whose `llm_context` names none (xllm's default for the
/// buckyos provider).
const DEFAULT_MODEL_ALIAS: &str = "llm.chat";

/// How long a new run waits for the window of its model.
const WINDOW_LOOKUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// `context_window` of a new run (work context budget TODO §3.1): an
/// explicit value (agent / session / behavior `llm_context`) stays;
/// otherwise the window of the model its alias routes to
/// (`RunnerDeps.context_windows`), else `options.default_context_window`,
/// at most `options.max_context_window` (none by default: the window
/// follows the model, compaction TODO W1). A failed lookup only warns. xllm
/// derives the compaction trigger from it.
async fn resolve_context_window(sh: &Shared, llm_ctx: &mut Value) {
    if llm_ctx.get("context_window").is_some_and(|v| !v.is_null()) {
        return;
    }
    let model = llm_ctx
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_MODEL_ALIAS)
        .to_string();
    let mut window = None;
    if let Some(source) = &sh.deps.context_windows {
        match tokio::time::timeout(WINDOW_LOOKUP_TIMEOUT, source.context_window(&model)).await {
            Ok(Ok(w)) => window = w,
            Ok(Err(error)) => log::warn!(
                "opendan.context.window.lookup_failed {}",
                json!({ "session_id": sh.dir.sid(), "model": model, "error": error })
            ),
            Err(_) => log::warn!(
                "opendan.context.window.lookup_failed {}",
                json!({ "session_id": sh.dir.sid(), "model": model, "error": "timed out" })
            ),
        }
    }
    let Some(mut window) = window.or(sh.deps.options.default_context_window) else {
        return;
    };
    if let Some(max) = sh.deps.options.max_context_window {
        window = window.min(max);
    }
    // The completion reserve must fit in the window (llm_context refuses
    // the request otherwise).
    let reserve = llm_ctx
        .get("max_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if u64::from(window) <= reserve {
        log::warn!(
            "opendan.context.window.too_small {}",
            json!({ "session_id": sh.dir.sid(), "model": model, "window": window, "max_tokens": reserve })
        );
        return;
    }
    llm_ctx["context_window"] = json!(window);
}

/// A run with its own system and configuration: the session's first run, a
/// `switch_context` target, or a `create_sub_context` child.
async fn own_run_context(
    sh: &Arc<Shared>,
    binding: &Binding,
    env: &SessionEnv,
    session_cfg: &SessionConfig,
    new: &NewRun,
    rebuild: bool,
) -> Result<LiveCtx> {
    let sid = sh.dir.sid().to_string();
    let mut cfg = match &new.entry {
        Some(e) => context_config(session_cfg, e),
        None => session_cfg.clone(),
    };
    // The model its creator chose for the session, over the behavior's.
    if let Some(model) = &session_cfg.session.model {
        if !cfg.prompt.llm_context.is_object() {
            cfg.prompt.llm_context = default_llm_context();
        }
        cfg.prompt.llm_context["model"] = json!(model);
    }
    if !new.behavior.is_empty() {
        // The run's own view: the assembler renders this behavior's system.
        cfg.prompt.behavior = Some(new.behavior.clone());
    }
    let frozen_budget = session_cfg
        .prompt
        .frozen
        .as_ref()
        .and_then(|f| f.behaviors.get(&new.behavior))
        .map(|b| (b.budget.clone(), b.model.clone()));
    // A session without behaviors keeps reading the session history.
    let inherit = new
        .entry
        .as_ref()
        .map(|e| e.inherit)
        .unwrap_or(InheritMode::RecentDialogue);
    let system = sh
        .deps
        .assembler
        .system_text(&cfg, sh.agent_root.as_deref())
        .await?;
    let mut llm_ctx = if cfg.prompt.llm_context.is_null() {
        default_llm_context()
    } else {
        cfg.prompt.llm_context.clone()
    };
    let function_call = llm_ctx
        .get("loop_model")
        .and_then(Value::as_str)
        .unwrap_or("function_call")
        == "function_call";
    let mut xdeps = xllm_deps_for(sh, env, new.depth, function_call).await?;
    // The run's call contract and what it is shown after its tool results,
    // frozen with the run (a resumed or rebuilt run keeps them).
    let call_intent = function_call && new.entry.as_ref().is_some_and(|e| e.call_intent);
    if call_intent {
        if let agent_tool::xllm::HostProtocolFlavor::Session { intro } = &mut xdeps.host_protocol {
            intro.push_str(" Every function call of this context carries `intent` in its arguments: one short sentence saying why you make the call now and what you expect from it. A call without it is not executed.");
        }
    }
    let explicit_report = cfg.session.policy.completion == CompletionPolicy::ExplicitReport;
    let enabled = llm_ctx.pointer("/tools/enabled").and_then(Value::as_bool);
    if function_call && explicit_report && enabled == Some(false) {
        return Err(OpenDanError::InvalidArgument(
            "explicit_report function_call sessions require tools.enabled=true".into(),
        ));
    }
    if function_call
        && (explicit_report || (enabled == Some(true) && llm_ctx.pointer("/tools/tools").is_none()))
    {
        if !llm_ctx.get("tools").is_some_and(Value::is_object) {
            llm_ctx["tools"] = json!({});
        }
        llm_ctx["tools"]["enabled"] = json!(true);
        if llm_ctx.pointer("/tools/tools").is_none() {
            llm_ctx["tools"]["tools"] = if enabled == Some(true) {
                json!([{"groupname":"bash"}])
            } else {
                json!([])
            };
        }
        let sources = llm_ctx["tools"]["tools"]
            .as_array_mut()
            .ok_or_else(|| OpenDanError::InvalidArgument("tools.tools must be an array".into()))?;
        if !sources
            .iter()
            .any(|t| t.get("name").and_then(Value::as_str) == Some(TOOL_REPORT))
        {
            sources.push(json!({"name":TOOL_REPORT}));
        }
        if super::consolidation::caps(sh).consolidation {
            for name in [super::consolidation::TOOL_BEGIN, super::consolidation::TOOL_COMMIT] {
                if !sources
                    .iter()
                    .any(|t| t.get("name").and_then(Value::as_str) == Some(name))
                {
                    sources.push(json!({"name": name}));
                }
            }
        }
    }
    // `[reply]`: the context's final reply is JSON of this contract.
    let reply = new.entry.as_ref().and_then(|e| e.reply.clone());
    if let Some(r) = &reply {
        llm_ctx["json_schema"] = r.schema.clone();
    }
    llm_ctx["runtime"] = serde_json::to_value(sh.deps.runtime.config()).unwrap();
    resolve_context_window(sh, &mut llm_ctx).await;
    // The assembled system is final text (the session's own templates are
    // already rendered): never an xllm template, so a literal `{{` from a
    // skill, the objective or the identity stays as written.
    let hosted = XllmTask::prepare_hosted(
        sh.dir.path(),
        &llm_ctx,
        &sh.dir
            .path()
            .join("session_config.json")
            .display()
            .to_string(),
        &system.replace("{{", "\\{{"),
        &xdeps,
    )
    .await?;
    let llm = super::route::routed(sh, hosted.create_llm(&xdeps).await?);
    // History (may compact first).
    let budget = cfg
        .prompt
        .history_budget_tokens
        .unwrap_or(sh.deps.options.history_budget_tokens);
    let summarizer = Summarizer {
        llm: sh.deps.summarizer.clone().unwrap_or_else(|| llm.clone()),
        model: hosted.config.summary_model(),
    };
    // The session history is a view selected by the target's entry
    // (`inherit: recent_dialogue`), never attached implicitly. After
    // `prompt_cache_idle` the provider's cache is gone: older results are
    // shown by position (prompt mechanics TODO C1).
    let last_run = sh.session.lock().await.state.last_run.clone();
    let cold = super::drive::idle_since(sh, last_run.as_deref())
        .is_some_and(|idle| super::drive::cache_gone(sh, idle));
    let history = if inherit == InheritMode::RecentDialogue {
        let mut s = sh.session.lock().await;
        if cfg.session.kind == SessionKind::Ui
            && function_call
            && new.child.is_none()
            && new.depth == 0
            && s.state.open_turn.is_none()
            && s.state.process_stack.is_empty()
        {
            let prefix = u64::from(super::history::tokens(&hosted.prompt.system_prompt))
                + hosted
                    .manager
                    .list_tool_specs()
                    .iter()
                    .map(|spec| {
                        u64::from(super::history::tokens(&spec.name))
                            + u64::from(super::history::tokens(&spec.description))
                            + u64::from(super::history::tokens(&spec.args_schema.to_string()))
                    })
                    .sum::<u64>();
            let line = HistoryLine::of_window(&cfg, &sh.deps.options, &hosted.config.limits, prefix)
                .unwrap_or(HistoryLine::fixed(budget));
            build_chat_history(&mut s, &sh.lease, &summarizer, line, rebuild, cold).await?
        } else {
            let shape = if function_call {
                HistoryShape::Native
            } else {
                HistoryShape::Text
            };
            build_history_for(&mut s, &sh.lease, Some(&summarizer), shape, budget, cold).await?
        }
    } else {
        Built::default()
    };
    // What the new context shows in full (prompt mechanics TODO D1, D4).
    sh.hints.reset(&history.shown);
    let history_shown = history.shown;
    let history = history.messages;
    let runs = sh.dir.runs();
    let (run_id, lock) = runs.create_locked()?;
    let record = hosted.new_record(
        &run_id,
        Some(runs.dir()),
        &cfg.session.objective,
        HostRunInfo {
            assembled_by: "libopendan".into(),
            session_id: Some(sid.clone()),
            runtime_kind: Some(binding.connector.clone()),
            runtime_id: Some(binding.runtime_id.clone()),
            env_check: session_env_check(sh, env)?,
            extra: {
                let mut extra = serde_json::Map::new();
                if let Some(workspace) = &cfg.workspace_binding {
                    extra.insert("workspace_binding".into(), json!(workspace));
                }
                if let Some(v) = reply.as_ref().and_then(reply_extra) {
                    extra.insert(super::reports::EXTRA_REPLY.into(), v);
                }
                if call_intent {
                    extra.insert(super::tools::EXTRA_CALL_INTENT.into(), json!(true));
                }
                if !history_shown.is_empty() {
                    extra.insert(
                        crate::session::runs::EXTRA_RESULTS.into(),
                        json!(history_shown),
                    );
                }
                if extra.is_empty() {
                    Value::Null
                } else {
                    Value::Object(extra)
                }
            },
        },
    );
    let system_prompt = hosted.prompt.system_prompt.clone();
    let config = hosted.config.clone();
    let mut manager = hosted.manager;
    manager.bind_run_dir(&run_id, Some(runs.dir().join(&run_id)));
    let resolver = manager.resolver();
    let run = RunHandle::new(runs.store().clone(), record, lock);
    run.write()?;
    let tools = SessionToolManager::new(
        sh.clone(),
        Arc::new(manager),
        run.clone(),
        sh.lease.clone(),
        PathBuf::from(&binding.workdir),
        sh.touched.clone(),
        sh.current_tool.clone(),
    );
    let mut input = vec![AiMessage::text(AiRole::System, system_prompt)];
    input.extend(history);
    let behavior_name = new.behavior.clone();
    let mut request = agent_tool::xllm::hosted_request(
        &config,
        json!({ "kind": "agent", "session_id": sid }),
        &run_id,
        &cfg.session.objective,
        &behavior_name,
        input.clone(),
    );
    // Out of tool iterations, the run can still end (work context budget
    // TODO §3.2): its wrap-up tools.
    request.tool_policy.wrap_up_tools = super::budget::wrap_up_tools(
        frozen_budget
            .as_ref()
            .and_then(|(b, _)| b.wrap_up_tools.as_ref()),
        explicit_report,
        function_call,
        &request.tool_policy.whitelist,
    );
    // The frozen behavior's budget for the whole run (the limits xllm reads
    // from `.llm_context` were laid over the config already).
    if let Some((budget, model)) = frozen_budget {
        if let Some(n) = budget.max_total_tokens {
            request.budget.max_total_tokens = Some(n);
        }
        if let Some(n) = budget.max_wallclock_ms {
            request.budget.max_wallclock_ms = Some(n);
        }
        if let Some(n) = budget.max_consecutive_errors {
            request.error_policy.max_consecutive_errors = n;
        }
        if !model.fallbacks.is_empty() {
            request.model_policy.fallbacks = model.fallbacks;
        }
        if model.temperature.is_some() {
            request.model_policy.temperature = model.temperature;
        }
    }
    // A Goal Activation's run gets what the Activation has left.
    if let Some(cap) = super::goal::run_token_cap(sh).await {
        let cap = cap.min(u64::from(u32::MAX)) as u32;
        request.budget.max_total_tokens = Some(
            request
                .budget
                .max_total_tokens
                .map_or(cap, |n| n.min(cap)),
        );
    }
    let (ctx_llm, rounds) = counted(sh, run.run_id(), llm.clone());
    let deps = checkpoint_deps(sh, &run, &config, ctx_llm, tools, rounds.clone(), &resolver);
    let mut inherited_below = 0;
    let mut ctx = match &new.child {
        // create-sub-context: the caller's selected history, its numbering.
        Some((_, parent)) => {
            let (_, parent_snap) = parent_snapshot(sh, parent)?;
            let derived = llm_context::derive_child(
                &parent_snap,
                request,
                if inherit == InheritMode::Steps {
                    llm_context::InheritHistory::Steps
                } else {
                    llm_context::InheritHistory::None
                },
            )
            .map_err(|e| OpenDanError::InvalidArgument(e.to_string()))?;
            inherited_below = derived.boundary.steps_below;
            LLMContext::resume(derived.snapshot, ResumeFill::ResumeFromMidRun, deps.clone())
                .map_err(|e| OpenDanError::Llm(format!("sub context: {e}")))?
        }
        None => LLMContext::new(request, deps.clone()),
    };
    let meta = HostMeta {
        session_id: sid,
        base_input_len: input.len() as u64,
        process_entry: {
            let s = sh.session.lock().await;
            s.state.process_entry.clone()
        },
        inherited_below,
        input_receipts: Vec::new(),
        ..Default::default()
    };
    ctx.set_host_meta(Some(with_host_meta(None, &meta)));
    *sh.interrupt.lock().expect("interrupt") = Some(ctx.interrupt_handle());
    Ok(LiveCtx {
        behavior: config.loop_model == LoopModel::Behavior,
        ctx,
        run,
        ready: false,
        filled: false,
        deps,
        rounds,
        summary_llm: llm,
        resolver,
        waited: false,
    })
}

/// Resume the live run (§8.6): receipts reconciled by `reconcile_runs`.
pub(super) async fn resume_live_run(
    sh: &Arc<Shared>,
    run: RunHandle,
    snapshot: LLMContextSnapshot,
    env: &SessionEnv,
) -> Result<LiveCtx> {
    let record = run.record();
    let run_id = record.run_id.clone();
    // The resumed context shows what it showed (prompt mechanics TODO D1).
    sh.hints.reset(&crate::session::runs::run_results(&record));
    let depth = sh.session.lock().await.state.call_depth();
    let xdeps = xllm_deps_for(
        sh,
        env,
        depth,
        record.config.loop_model == LoopModel::FunctionCall,
    )
    .await?;
    let blocked = |e: String| OpenDanError::blocked(e, Some(&run_id));
    let manager = rebuild_toolset(&record, &xdeps)
        .await
        .map_err(|e| blocked(format!("cannot rebuild the run's tools: {e}")))?;
    let resolver = manager.resolver();
    let llm = create_run_llm(&record, &xdeps)
        .await
        .map_err(|e| blocked(format!("cannot create the run's provider: {e}")))?;
    let llm = super::route::routed(sh, llm);
    let behavior = record.config.loop_model == LoopModel::Behavior;
    let mut snapshot = snapshot;
    // The first call without a result may have been started by the
    // previous executor: the runtime's tool manager answers it by its call
    // id when the waist dispatches it again — the task it became, or "result
    // unknown" with what the runtime can read — never a blind replay (freeze
    // TODO F12). No process is verified or stopped.
    if let Some(call) = in_flight_call(&snapshot) {
        let binding = RunBinding {
            run_id: run_id.clone(),
            run_dir: Some(sh.dir.runs().dir().join(&run_id)),
        };
        let reason = sh.deps.runtime.describe_interrupted(&binding, &call).await;
        manager.set_recovering(&call.call_id, reason);
    }
    let returned = sh.session.lock().await.state.process_result.clone();
    {
        // A multi-Turn Work Session's run reopened for its next Turn: every
        // Turn has the run's whole tool budget (simple Work Session TODO
        // Q11).
        let s = sh.session.lock().await;
        if s.state.open_turn.is_none()
            && !snapshot.state.has_continuation()
            && super::outcome::multi_turn_work(&s.config)
        {
            super::budget::refill(&mut snapshot);
        }
    }
    // The wallclock budget measures one continuous stretch of running, as
    // xllm's own resume does: time between Turns, waiting for tasks or sub
    // sessions and a host that was down are not charged (work context
    // budget TODO §3.4). A run paused at the context limit restarts its
    // clock when the rewrite resumes it (suspended time is not charged).
    snapshot.state.started_at_ms = match &snapshot.state.suspended {
        Some(suspension) => suspension.at_ms,
        None => crate::now_ms(),
    };
    if behavior {
        // Back from a sub context: continue its action / step numbering.
        if let Some(r) = &returned {
            if let Some(n) = r.get("next_action_id").and_then(Value::as_u64) {
                snapshot.state.next_action_id = snapshot.state.next_action_id.max(n as u32);
            }
            if let Some(n) = r.get("next_step_index").and_then(Value::as_u64) {
                snapshot.state.next_step_index = snapshot.state.next_step_index.max(n as u32);
            }
        }
    }
    let workdir = PathBuf::from(&record.workdir);
    let tools = SessionToolManager::new(
        sh.clone(),
        Arc::new(manager),
        run.clone(),
        sh.lease.clone(),
        workdir,
        sh.touched.clone(),
        sh.current_tool.clone(),
    );
    let (ctx_llm, rounds) = counted(sh, run.run_id(), llm.clone());
    let deps = checkpoint_deps(
        sh,
        &run,
        &record.config,
        ctx_llm,
        tools,
        rounds.clone(),
        &resolver,
    );
    let in_progress = snapshot.state.has_continuation();
    let ctx = if snapshot.state.suspended.is_some() {
        // Paused at the context limit (compactions exhausted, or the
        // rewrite did not complete): compact again before running on.
        rewrite_for_limit(sh, &run, snapshot, behavior, &deps, &llm, 1).await?
    } else {
        LLMContext::resume(snapshot, ResumeFill::ResumeFromMidRun, deps.clone())
            .map_err(|e| blocked(format!("snapshot cannot be resumed: {e}")))?
    };
    *sh.interrupt.lock().expect("interrupt") = Some(ctx.interrupt_handle());
    if let Some(report) = super::reports::final_report(&run)? {
        if let Some(call_id) = report.source.call_id() {
            if super::reports::has_result(&ctx.snapshot(), call_id) {
                ctx.interrupt_handle()
                    .finish("resume accepted final report");
            }
        }
    }
    run.set_status(RunStatus::Running, None)?;
    Ok(LiveCtx {
        behavior,
        ctx,
        run,
        ready: true,
        // A tool batch / step in progress continues before any input batch
        // can be placed.
        filled: in_progress,
        deps,
        rounds,
        summary_llm: llm,
        resolver,
        waited: false,
    })
}

/// A run kept in memory while the drive waited for its input starts a new
/// stretch of running (the wait is not charged to its wallclock budget, as
/// for a run resumed from its snapshot).
pub(super) fn restart_clock(sh: &Shared, mut lc: LiveCtx) -> Result<LiveCtx> {
    if !std::mem::take(&mut lc.waited) {
        return Ok(lc);
    }
    let mut snapshot = lc.ctx.snapshot();
    if snapshot.state.suspended.is_some() {
        return Ok(lc);
    }
    snapshot.state.started_at_ms = crate::now_ms();
    lc.ctx = LLMContext::resume(snapshot, ResumeFill::ResumeFromMidRun, lc.deps.clone())
        .map_err(|e| OpenDanError::blocked(format!("restart clock: {e}"), Some(lc.run.run_id())))?;
    *sh.interrupt.lock().expect("interrupt") = Some(lc.ctx.interrupt_handle());
    Ok(lc)
}

/// Run the live context: one run segment of the drive loop, ending in one
/// outcome. A context-limit suspension is compacted and the context runs on
/// (another `run()` call in the same segment), at most
/// [`MAX_LIMIT_COMPACTIONS`] times in a row: a successful inference after a
/// rewrite starts the count anew (compaction TODO C3); the one over the
/// limit goes to `handle_context_outcome`, which pauses the run, or ends a
/// bounded Work. A top-level run out of time / tokens, or past the lifetime of
/// its session, runs on in its wrap-up ([`super::budget::wrap_up`]).
pub(super) async fn run_compacting(
    sh: &Arc<Shared>,
    lc: &mut LiveCtx,
) -> Result<LLMContextOutcome> {
    let mut attempt = 0;
    let mut successes = lc.rounds.successes();
    loop {
        let outcome = lc.ctx.run().await;
        if let LLMContextOutcome::Error {
            error:
                LLMComputeError::Provider {
                    failure: ProviderFailure::Permanent | ProviderFailure::Unknown,
                    ..
                },
            ..
        } = &outcome
        {
            if let Some(ctx) = degrade_inline_media(sh, lc)? {
                lc.ctx = ctx;
                *sh.interrupt.lock().expect("interrupt") = Some(lc.ctx.interrupt_handle());
                continue;
            }
        }
        // Out of time / tokens: the top-level run ends its work in a
        // wrap-up before the budget fails it (once per Turn).
        // So does one whose session is past its lifetime.
        let limit = match &outcome {
            LLMContextOutcome::BudgetExhausted { which, .. } => Some(super::budget::Limit::Budget(*which)),
            LLMContextOutcome::Interrupted { reason, .. } if reason == super::outcome::LIFETIME_REASON => {
                Some(super::budget::Limit::Lifetime)
            }
            _ => None,
        };
        if let Some(limit) = limit {
            if let Some(ctx) = super::budget::wrap_up(sh, lc, limit).await? {
                lc.ctx = ctx;
                *sh.interrupt.lock().expect("interrupt") = Some(lc.ctx.interrupt_handle());
                continue;
            }
        }
        let LLMContextOutcome::ContextLimitReached {
            snapshot, which, ..
        } = &outcome
        else {
            return Ok(outcome);
        };
        if lc.rounds.successes() != successes {
            attempt = 0;
        }
        if attempt >= MAX_LIMIT_COMPACTIONS {
            log::warn!(
                "opendan.context.rewrite.paused {}",
                json!({
                    "session_id": sh.dir.sid(),
                    "run_id": lc.run.run_id(),
                    "reason": which,
                    "attempt": attempt,
                    "max_attempts": MAX_LIMIT_COMPACTIONS,
                    "pause_reason": "compaction_attempts_exhausted",
                })
            );
            return Ok(outcome);
        }
        attempt += 1;
        lc.ctx = rewrite_for_limit(
            sh,
            &lc.run,
            snapshot.clone(),
            lc.behavior,
            &lc.deps,
            &lc.summary_llm,
            attempt,
        )
        .await?;
        successes = lc.rounds.successes();
        *sh.interrupt.lock().expect("interrupt") = Some(lc.ctx.interrupt_handle());
    }
}

pub const MEDIA_DEGRADED_NOTE: &str = "[The document blocks of this message were removed because the model request was refused with them. Read the attachments listed above with tools if you need their content.]";

fn can_degrade_document(source: &ResourceRef, title: Option<&str>) -> bool {
    let hint = match source {
        ResourceRef::Base64 { mime, .. } => Some(mime.as_str()),
        ResourceRef::Url { mime_hint, .. } => mime_hint.as_deref(),
        ResourceRef::NamedObject { .. } => title,
    };
    crate::msg_parser::attachment_kind(None, hint, None) == "document"
}

fn strip_media(m: &mut AiMessage) -> bool {
    if m.role != AiRole::User {
        return false;
    }
    let before = m.content.len();
    m.content.retain(|part| {
        !matches!(part, AiContent::Document { source, title }
            if can_degrade_document(source, title.as_deref()))
    });
    if m.content.len() == before {
        return false;
    }
    match m.content.iter_mut().find_map(|c| match c {
        AiContent::Text { text } => Some(text),
        _ => None,
    }) {
        Some(text) => {
            text.push('\n');
            text.push_str(MEDIA_DEGRADED_NOTE);
        }
        None => m.content.push(AiContent::Text {
            text: MEDIA_DEGRADED_NOTE.to_string(),
        }),
    }
    true
}

fn degrade_inline_media(sh: &Arc<Shared>, lc: &LiveCtx) -> Result<Option<LLMContext>> {
    let mut snapshot = lc.ctx.snapshot();
    let mut meta = snapshot_host_meta(&snapshot);
    if meta.media_degraded || snapshot.state.suspended.is_some() {
        return Ok(None);
    }
    let mut stripped = false;
    for m in snapshot
        .request
        .input
        .iter_mut()
        .chain(snapshot.state.accumulated.iter_mut())
    {
        stripped |= strip_media(m);
    }
    for step in snapshot
        .state
        .steps
        .iter_mut()
        .chain(snapshot.state.last_step.iter_mut())
    {
        if let Some(m) = step.next_user_message.as_mut() {
            stripped |= strip_media(m);
        }
    }
    if !stripped {
        return Ok(None);
    }
    meta.media_degraded = true;
    snapshot.state.host = Some(with_host_meta(snapshot.state.host.as_ref(), &meta));
    let run_id = lc.run.run_id().to_string();
    let ctx = LLMContext::resume(snapshot, ResumeFill::ResumeFromMidRun, lc.deps.clone())
        .map_err(|e| OpenDanError::blocked(format!("media degrade: {e}"), Some(&run_id)))?;
    lc.run
        .checkpoint_with_results(&ctx.snapshot(), Some(RunStatus::Running))?;
    log::warn!(
        "session {}: provider refused run {run_id} with inline documents; retrying once with document references",
        sh.dir.sid()
    );
    Ok(Some(ctx))
}

/// Mid-run rewrite of a run suspended at the context limit (§4.4, X7):
///
/// 1. the run's history so far is flushed to the worklog, closed by a
///    `context_rewritten` outcome entry, and state commits the flush marks
///    (nothing of the run lives only in the snapshot);
/// 2. the session history is rebuilt from the worklog within
///    `history_budget >> (attempt − 1)` — `history_budget` is what
///    `context_target_ratio` of the window leaves after the system prefix,
///    never less than `history_budget_tokens` ([`LimitLine`]) — and
///    compressed by llm_compress when it does not fit (summary.json);
/// 3. the context resumes with system + history as its new input
///    (`RewrittenHistory` / `RewrittenSteps`) in a new history epoch, and the
///    rewritten snapshot is published before anything runs on.
///
/// A crash before 3 leaves the pre-inference snapshot of the old epoch
/// (already flushed, so nothing is written twice); after 3 the new epoch
/// counts its messages from zero. Receipts keep their `input_seq`; only
/// their positions are left behind in the old epoch. The open Turn is not
/// affected: the rewrite only changes how its history is carried.
async fn rewrite_for_limit(
    sh: &Arc<Shared>,
    run: &RunHandle,
    snapshot: LLMContextSnapshot,
    behavior: bool,
    deps: &LLMContextDeps,
    summary_llm: &Arc<dyn LlmClient>,
    attempt: u32,
) -> Result<LLMContext> {
    let started = Instant::now();
    let (reason, estimated_tokens) = match snapshot.state.suspended.as_ref() {
        Some(llm_context::Suspension {
            which,
            estimated_tokens,
            ..
        }) => (Some(*which), *estimated_tokens),
        _ => (None, None),
    };
    let epoch_before = snapshot_host_meta(&snapshot).history_epoch;
    log::info!(
        "opendan.context.rewrite.started {}",
        json!({
            "session_id": sh.dir.sid(),
            "run_id": run.run_id(),
            "reason": reason,
            "estimated_input_tokens": estimated_tokens,
            "attempt": attempt,
            "max_attempts": MAX_LIMIT_COMPACTIONS,
            "history_epoch_before": epoch_before,
        })
    );
    let result =
        rewrite_for_limit_inner(sh, run, snapshot, behavior, deps, summary_llm, attempt).await;
    match &result {
        Ok((ctx, history_tokens, report)) => log::info!(
            "opendan.context.rewrite.completed {}",
            json!({
                "session_id": sh.dir.sid(),
                "run_id": run.run_id(),
                "attempt": attempt,
                "history_epoch_before": epoch_before,
                "history_epoch_after": host_meta_of(ctx.host_meta()).history_epoch,
                "history_tokens_after": history_tokens,
                "summarized": report.as_ref().is_some_and(|r| r.strategy == "llm"),
                "summary_tokens": report.as_ref().map(|r| r.summary_tokens),
                "summary_calls": report.as_ref().map(|r| r.summary_calls),
                "elapsed_ms": started.elapsed().as_millis(),
            })
        ),
        Err(error) => log::warn!(
            "opendan.context.rewrite.failed {}",
            json!({
                "session_id": sh.dir.sid(),
                "run_id": run.run_id(),
                "attempt": attempt,
                "elapsed_ms": started.elapsed().as_millis(),
                "error": error.to_string(),
            })
        ),
    }
    result.map(|(ctx, _, _)| ctx)
}

/// Estimated tokens of what a rewrite keeps as it is: the system messages
/// at the head of the run's input and the tool schemas it offers (the
/// waist's own estimator).
pub(super) fn prefix_tokens(snapshot: &LLMContextSnapshot, deps: &LLMContextDeps) -> u64 {
    let system: Vec<AiMessage> = snapshot
        .request
        .input
        .iter()
        .take_while(|m| m.role == AiRole::System)
        .cloned()
        .collect();
    let tokenizer = deps.tokenizer.as_ref();
    let tools: u64 =
        llm_context::deps::resolve_tool_specs(&snapshot.request.tool_policy, deps.tools.as_ref())
            .iter()
            .map(|spec| {
                u64::from(tokenizer.count_tokens(&spec.name))
                    + u64::from(tokenizer.count_tokens(&spec.description))
                    + u64::from(tokenizer.count_tokens(&spec.args_schema.to_string()))
            })
            .sum();
    llm_context::context_window::estimate_messages(tokenizer, &system) + tools
}

async fn rewrite_for_limit_inner(
    sh: &Arc<Shared>,
    run: &RunHandle,
    snapshot: LLMContextSnapshot,
    behavior: bool,
    deps: &LLMContextDeps,
    summary_llm: &Arc<dyn LlmClient>,
    attempt: u32,
) -> Result<(LLMContext, u64, Option<CompressReport>)> {
    let run_id = run.run_id().to_string();
    let summarizer = Summarizer {
        llm: sh
            .deps
            .summarizer
            .clone()
            .unwrap_or_else(|| summary_llm.clone()),
        model: run.record().config.summary_model(),
    };
    let ((history, report), turn) = {
        let mut s = sh.session.lock().await;
        let live = s
            .state
            .live_run
            .clone()
            .filter(|l| l.run_id == run_id)
            .ok_or_else(|| OpenDanError::Other(format!("run {run_id} is not the live run")))?;
        let turn = s.state.current_turn();
        let (mut bodies, marks) =
            run_history_entries(&run_id, &snapshot, behavior, FlushMarks::of(&live), turn, &run.results());
        // The boundary is written with the history it closes: a redo after a
        // crash, or another rewrite before anything new ran, adds nothing.
        if !bodies.is_empty() {
            bodies.push(WorklogBody::Outcome {
                run_id: run_id.clone(),
                turn,
                kind: "context_rewritten".into(),
                next_behavior: None,
                report: None,
                error: None,
                call_id: None,
            });
        }
        s.append_worklog(&sh.lease, bodies)?;
        if let Some(l) = s.state.live_run.as_mut() {
            marks.apply(l);
        }
        s.commit_state(&sh.lease)?;
        crate::fault::point("context_limit:after_flush");
        let floor = s
            .config
            .prompt
            .history_budget_tokens
            .unwrap_or(sh.deps.options.history_budget_tokens);
        let ratio = s
            .config
            .prompt
            .context_target_ratio
            .unwrap_or(sh.deps.options.context_target_ratio);
        let line = LimitLine::new(
            snapshot.request.budget.context_window_tokens,
            ratio,
            prefix_tokens(&snapshot, deps),
            floor,
        );
        let mut budget = line.history_budget >> attempt.saturating_sub(1).min(8);
        // The provider refused this size, whatever the estimate says: the
        // rebuilt history is at most half of what was refused.
        if matches!(
            snapshot.state.suspended.as_ref().map(|s| s.which),
            Some(llm_context::ContextLimitKind::ProviderRefused)
        ) {
            let refused: Vec<AiMessage> = snapshot
                .state
                .accumulated
                .iter()
                .skip_while(|m| m.role == AiRole::System)
                .cloned()
                .collect();
            let half = super::history::estimate(&refused) / 2;
            budget = budget.min(half.min(u64::from(u32::MAX)) as u32);
        }
        let shape = if behavior {
            HistoryShape::Text
        } else {
            HistoryShape::Native
        };
        let built =
            compact_for_limit(&mut s, &sh.lease, &summarizer, shape, &line, budget).await?;
        crate::fault::point("context_limit:after_compact");
        // The rewritten context shows what the new history shows in full.
        sh.hints.reset(&built.shown);
        run.set_results(&built.shown);
        ((built.messages, built.report), turn)
    };
    let history_tokens = super::history::estimate(&history);
    let mut input: Vec<AiMessage> = snapshot
        .request
        .input
        .iter()
        .take_while(|m| m.role == AiRole::System)
        .cloned()
        .collect();
    input.extend(history);
    let mut meta = snapshot_host_meta(&snapshot);
    meta.history_epoch += 1;
    meta.epoch_turn = turn;
    meta.epoch_input_seq = meta
        .input_receipts
        .iter()
        .map(|r| r.input_seq)
        .max()
        .unwrap_or(0);
    meta.base_input_len = input.len() as u64;
    let fill = if behavior {
        ResumeFill::RewrittenSteps {
            input,
            history_summaries: Vec::new(),
            steps: Vec::new(),
            last_step: None,
        }
    } else {
        ResumeFill::RewrittenHistory { history: input }
    };
    let mut ctx = LLMContext::resume(snapshot, fill, deps.clone())
        .map_err(|e| OpenDanError::blocked(format!("context limit rewrite: {e}"), Some(&run_id)))?;
    let host = with_host_meta(ctx.host_meta(), &meta);
    ctx.set_host_meta(Some(host));
    run.checkpoint_with_results(&ctx.snapshot(), Some(RunStatus::Running))?;
    run.count_compaction()?;
    crate::fault::point("context_limit:after_publish");
    Ok((ctx, history_tokens, report))
}

/// Open the run `state.live_run` points to (a caller resumed after its sub
/// context returned, or a parked context re-entered).
pub(super) async fn open_state_live_run(sh: &Arc<Shared>, env: &SessionEnv) -> Result<LiveCtx> {
    let run_id = {
        let s = sh.session.lock().await;
        s.state
            .live_run
            .as_ref()
            .map(|l| l.run_id.clone())
            .ok_or_else(|| OpenDanError::Other("no live run to open".into()))?
    };
    let runs = sh.dir.runs();
    let lock = runs
        .try_lock(&run_id)?
        .ok_or_else(|| OpenDanError::RunBusy {
            run_id: run_id.clone(),
        })?;
    let (record, snapshot) = runs.load_checked(&run_id)?;
    let snapshot = snapshot
        .ok_or_else(|| OpenDanError::blocked("suspended run has no snapshot", Some(&run_id)))?;
    let run = RunHandle::new(runs.store().clone(), record, lock);
    let mut opened = resume_live_run(sh, run, snapshot, env).await?;
    // Resumed on purpose: the next input batch (a hand-over batch, a task
    // result, a message) brings the input; a batch in progress runs on.
    opened.ready = opened.filled;
    Ok(opened)
}

/// Suspend the live run into `process_stack` (§4.4) and hand over to
/// `next_behavior`: flush its history so far (worklog keeps time order),
/// keep the run directory. `call` = the sub context it calls (the run is
/// the caller and gets the result back); `None` = SWITCH_CONTEXT (the run
/// is parked, and the target's own parked run, if any, becomes live again).
/// One state commit: redone after a crash, it is driven by the run's
/// hand-over record / pending call and lands here once.
pub(super) async fn suspend_run(
    sh: &Arc<Shared>,
    run: &RunHandle,
    behavior: bool,
    snapshot: &LLMContextSnapshot,
    next_behavior: &str,
    call: Option<ChildCall>,
) -> Result<()> {
    let run_id = run.run_id().to_string();
    let mut s = sh.session.lock().await;
    let live = s
        .state
        .live_run
        .clone()
        .filter(|l| l.run_id == run_id)
        .ok_or_else(|| OpenDanError::Other(format!("run {run_id} is not the live run")))?;
    let turn = s.state.current_turn();
    let (mut bodies, marks) =
        run_history_entries(&run_id, snapshot, behavior, FlushMarks::of(&live), turn, &run.results());
    bodies.push(WorklogBody::Outcome {
        run_id: run_id.clone(),
        turn,
        kind: "suspended".into(),
        next_behavior: Some(next_behavior.to_string()),
        report: None,
        error: None,
        call_id: call.as_ref().and_then(ChildCall::tool_call_id).map(str::to_string),
    });
    s.append_worklog(&sh.lease, bodies)?;
    let entry = s
        .state
        .process_entry
        .clone()
        .or_else(|| s.state.current_behavior.clone())
        .or_else(|| s.config.prompt.behavior.clone())
        // A session without behaviors (function call loop) has no entry name.
        .unwrap_or_default();
    let switch = call.is_none();
    s.state.process_stack.push(ProcessFrame {
        entry,
        role: if switch {
            FrameRole::Parked
        } else {
            FrameRole::Caller
        },
        call,
        run_id: run_id.clone(),
        turns: live.turns,
        flushed_message_count: marks.messages,
        flushed_step_index: marks.step_index,
        flushed_input_seq: marks.input_seq,
        flushed_epoch: marks.epoch,
        applied_input_seq: live.applied_input_seq,
        handover_at_ms: run.record().handover.map(|h| h.at_ms).unwrap_or(0),
    });
    s.state.live_run = None;
    s.state.process_entry = Some(next_behavior.to_string());
    s.state.current_behavior = Some(next_behavior.to_string());
    s.state.internal_continuation = Some(next_behavior.to_string());
    s.state.run_state = RunState::Ready;
    s.state.wait_children.clear();
    s.state.last_error = None;
    s.state.retry = None;
    // SWITCH_CONTEXT: re-enter the target's own parked run when it exists.
    if switch {
        if let Some(pos) = s
            .state
            .process_stack
            .iter()
            .position(|f| f.entry == next_behavior && f.role == FrameRole::Parked)
        {
            let f = s.state.process_stack.remove(pos);
            s.state.live_run = Some(live_from_frame(f));
        }
    }
    commit_and_report(sh, &mut s).await
}

/// The return of a sub context a tool call ran, as the result of that call
/// (xAgent §3.6, T4): the caller's placeholder result becomes `text` in its
/// snapshot, and the caller goes on from it like from any other result — no
/// hand-over batch. `false`: its history cannot take it (a reply after the
/// call's batch, left by an older runner; the behavior loop): the result
/// goes back as its hand-over batch then. Redone after a crash it lands the
/// same way (the replacement is idempotent).
pub(super) fn answer_call(
    sh: &Shared,
    caller_run: &str,
    call_id: &str,
    text: &str,
    is_error: bool,
) -> Result<bool> {
    let runs = sh.dir.runs();
    let lock = runs
        .try_lock(caller_run)?
        .ok_or_else(|| OpenDanError::RunBusy {
            run_id: caller_run.to_string(),
        })?;
    let (record, snapshot) = runs.load_checked(caller_run)?;
    let Some(mut snapshot) = snapshot else {
        return Ok(false);
    };
    let content = vec![AiToolResultContent::text(text)];
    if let Err(e) = llm_context::replace_tool_result(&mut snapshot, call_id, content, is_error) {
        log::info!(
            "session {}: the result of call {call_id} goes back as a hand-over batch: {e}",
            sh.dir.sid()
        );
        return Ok(false);
    }
    let run = RunHandle::new(runs.store().clone(), record, lock);
    run.checkpoint_with_results(&snapshot, None)?;
    // The call is done (it is normally cleared at the hand-over already).
    run.set_sub_call(None)?;
    Ok(true)
}

/// The text a tool call that ran a sub context gets when the call ends with
/// its Turn without returning (#828).
pub(super) const CALL_ENDED_WITH_TURN: &str =
    "This call's sub context ended with the Turn (stopped, out of budget or failed) without returning: there is no result.";

/// The result of the call the outermost ended caller made, when a tool
/// made it (#828): the session is back in that context, and its history
/// pairs the call with this instead of the placeholder it answered with.
pub(super) fn ended_call_result(ended: &[ProcessFrame], turn: u64) -> Option<WorklogBody> {
    let outer = ended.last()?;
    let call_id = outer.call.as_ref()?.tool_call_id()?;
    Some(WorklogBody::ActionResult {
        run_id: outer.run_id.clone(),
        turn,
        call_id: call_id.to_string(),
        status: "error".into(),
        result: CALL_ENDED_WITH_TURN.into(),
        meta: ResultMeta::default(),
    })
}

/// The calls of a Turn end with it (#828): a sub context returns its result
/// within the Turn it was called in, so once that Turn is closed (stopped,
/// out of budget, failed) the callers waiting on `process_stack` are ended
/// too — nothing will return to them, and while one sits on top the
/// session takes no input. The session is back in the context that made
/// the outermost call; the next input opens a new run there, and nothing of
/// the ended calls goes on (no continuation, no result to deliver). Their
/// runs are no longer referenced: drive start removes them. Returns the
/// frames taken off, innermost first.
pub(super) fn unwind_calls(state: &mut SessionState) -> Vec<ProcessFrame> {
    let mut ended = Vec::new();
    while let Some(f) = state.process_stack.pop_if(|f| f.role == FrameRole::Caller) {
        ended.push(f);
    }
    if let Some(outer) = ended.last() {
        let entry = Some(outer.entry.clone()).filter(|e| !e.is_empty());
        state.process_entry = entry.clone();
        state.current_behavior = entry;
        state.internal_continuation = None;
        state.process_result = None;
    }
    ended
}

/// Worklog `outcome` kind of a sub context that ended with its Turn without
/// returning to its caller (#828): like a returned one's (`process_done`),
/// its transcript stays out of the history other contexts are built from.
pub(super) const PROCESS_ENDED: &str = "process_ended";

/// The callers waiting on `process_stack`, innermost first.
pub(super) fn callers(state: &SessionState) -> Vec<ProcessFrame> {
    state
        .process_stack
        .iter()
        .rev()
        .take_while(|f| f.role == FrameRole::Caller)
        .cloned()
        .collect()
}

/// `process_ended` entries of the callers an unwind ends between the run
/// that closed the Turn and the outermost caller (`ended` innermost first,
/// as [`unwind_calls`] returns them): sub contexts themselves, they never
/// returned either. The outermost caller is the context the session is back
/// in: its transcript stays.
pub(super) fn ended_call_outcomes(
    ended: &[ProcessFrame],
    turn: u64,
    error: Option<String>,
) -> Vec<WorklogBody> {
    let inner = ended.len().saturating_sub(1);
    ended[..inner]
        .iter()
        .enumerate()
        .map(|(i, f)| WorklogBody::Outcome {
            run_id: f.run_id.clone(),
            turn,
            kind: PROCESS_ENDED.into(),
            next_behavior: None,
            report: None,
            error: error.clone(),
            // Called by the next caller out.
            call_id: ended[i + 1]
                .call
                .as_ref()
                .and_then(ChildCall::tool_call_id)
                .map(str::to_string),
        })
        .collect()
}

/// A suspended process becomes the live run again.
pub(super) fn live_from_frame(f: ProcessFrame) -> LiveRun {
    LiveRun {
        run_id: f.run_id,
        turns: f.turns,
        applied_input_seq: f.applied_input_seq,
        flushed_message_count: f.flushed_message_count,
        flushed_step_index: f.flushed_step_index,
        flushed_input_seq: f.flushed_input_seq,
        flushed_epoch: f.flushed_epoch,
        process_entry: Some(f.entry).filter(|e| !e.is_empty()),
        handover_at_ms: f.handover_at_ms,
    }
}

/// One controlled input ready to be committed.
pub(super) struct InputBatch<'a> {
    /// `on_init | on_input | on_context_switch`.
    pub hook: &'a str,
    /// msg / Input events this batch consumes, in consumption order.
    pub picked: &'a [FetchedInput],
    /// `background_shown` after this batch and the semi-subscription
    /// versions its input message shows (as background lines).
    pub background: Option<(std::collections::BTreeMap<String, String>, Vec<EventReceipt>)>,
    /// The session's Memory observation after this batch.
    pub memory: Option<super::memory_batch::MemoryReceipt>,
    /// The controlled input message: template output and media blocks.
    pub text: String,
    pub media: Vec<AiContent>,
    /// Goal Sessions: the Activation this batch opens and its header
    /// (leading the input message; the receipt carries the Activation).
    pub goal: Option<super::goal::Opening>,
    /// Revision of the TodoList whose view the input message shows.
    pub todo_rev: Option<u64>,
}

/// Commit one input batch (§8.3): its input message (after a Goal
/// Activation's header) + receipt in one snapshot → run.json gate →
/// state.json → clear gate → confirm inputs. No inference before the gate
/// is clear, nothing dequeued before the commit. The batch opens a new
/// logical Turn when none is open (D1); otherwise it joins the open one
/// (hand-over, supplementary input). Committing a batch never completes a
/// Turn.
pub(super) async fn commit_input_batch(
    sh: &Arc<Shared>,
    lc: &mut LiveCtx,
    batch: InputBatch<'_>,
) -> Result<()> {
    let mut s = sh.session.lock().await;
    let run_id = lc.run.run_id().to_string();
    let applied = s
        .state
        .live_run
        .as_ref()
        .filter(|l| l.run_id == run_id)
        .map(|l| l.applied_input_seq)
        .unwrap_or(0);
    if let Some(l) = &s.state.live_run {
        if l.run_id != run_id {
            return Err(OpenDanError::Other(format!(
                "state references live run {} while starting {run_id}",
                l.run_id
            )));
        }
    }
    let opens_turn = s.state.open_turn.is_none();
    // What the Turn is about, for its task: the first message of the batch,
    // else the update of the Todo this session executes.
    let mut title = batch
        .picked
        .iter()
        .find_map(|m| m.msg().map(|msg| msg.said().to_string()))
        .or_else(|| {
            batch.picked.iter().find_map(|m| match &m.input {
                Ok(SessionInput::Event(ev)) if ev.source.kind == crate::todos::TODO_EVENT_SOURCE => {
                    Some(ev.summary.clone())
                }
                _ => None,
            })
        });
    let goal = batch.goal.filter(|_| opens_turn);
    if let Some(g) = &goal {
        let reasons: Vec<&str> = g
            .open
            .reasons
            .iter()
            .map(|r| crate::goal::event_name(r.kind))
            .collect();
        title = Some(format!(
            "goal {} · activation {} ({})",
            s.state.goal.as_ref().map(|x| x.goal_id.as_str()).unwrap_or_default(),
            g.open.seq,
            reasons.join(", ")
        ));
    }
    let turn = if opens_turn {
        s.state.turn_seq + 1
    } else {
        s.state.current_turn()
    };
    let inputs: Vec<InputRef> = batch.picked.iter().map(|m| m.input_ref()).collect();
    let mut extra = std::collections::BTreeMap::new();
    if s.state.internal_continuation.is_some() {
        extra.insert("continuation".to_string(), Value::Bool(true));
    }
    if let Some(rev) = batch.todo_rev {
        extra.insert("todo_rev".to_string(), Value::from(rev));
    }
    let mut events = Vec::new();
    if let Some((map, shown)) = batch.background {
        extra.insert(
            RECEIPT_BACKGROUND.to_string(),
            serde_json::to_value(map).unwrap_or(Value::Null),
        );
        events = shown;
    }
    if let Some(m) = batch.memory {
        extra.insert(
            RECEIPT_MEMORY.to_string(),
            serde_json::to_value(&m.state).unwrap_or(Value::Null),
        );
        if let Some(t) = m.topic {
            extra.insert(
                RECEIPT_TOPIC.to_string(),
                serde_json::to_value(t).unwrap_or(Value::Null),
            );
        }
        if let Some(e) = m.error {
            extra.insert(RECEIPT_MEMORY_ERROR.to_string(), Value::String(e));
        }
    }
    if let Some(g) = &goal {
        extra.insert(
            RECEIPT_GOAL_ACTIVATION.to_string(),
            serde_json::to_value(&g.open).unwrap_or(Value::Null),
        );
    } else if !opens_turn
        && !batch.picked.is_empty()
        && s.state.goal.as_ref().is_some_and(|g| g.activation.is_some())
    {
        // Run opportunities taken in while an Activation is open join it.
        let reasons: Vec<ActivationReason> =
            batch.picked.iter().map(crate::goal::reason_of).collect();
        extra.insert(
            RECEIPT_GOAL_REASONS.to_string(),
            serde_json::to_value(&reasons).unwrap_or(Value::Null),
        );
    }
    // Default reply path after this batch: the way its last message came
    // (by consumption order); events, controls, the snapshot and a
    // hand-over by themselves leave it as it is.
    let reply = batch
        .picked
        .iter()
        .rev()
        .find_map(|m| m.msg().map(|msg| ReplyRoute::of_msg(&m.key, msg)))
        .or_else(|| s.state.reply.clone());
    let after_step = lc.ctx.snapshot().state.next_step_index;
    let mut messages = Vec::new();
    let mut part_texts: Vec<(&str, String)> = Vec::new();
    // A Goal Activation's header leads its input message (one User message,
    // TODO B5); history keeps one line of it.
    let (text, goal_brief) = match &goal {
        Some(g) => (
            format!("{}\n{}", g.text, batch.text),
            Some(format!("{}\n{}", g.brief, batch.text)),
        ),
        None => (batch.text, None),
    };
    let mut input_msg = AiMessage::text(AiRole::User, text.clone());
    input_msg.content.extend(batch.media);
    messages.push(input_msg);
    part_texts.push((PART_INPUT, text));
    let count = messages.len();
    let pos = lc.ctx.inject(Injection {
        messages,
        host: None,
    });
    let positions = positions_of(pos, count);
    if positions.len() != count {
        return Err(OpenDanError::Other(
            "the input batch could not be placed into the context".into(),
        ));
    }
    let receipt = InputReceipt {
        run_id: run_id.clone(),
        input_seq: applied + 1,
        turn,
        opens_turn,
        hook: batch.hook.to_string(),
        inputs,
        events,
        reply,
        parts: part_texts
            .into_iter()
            .zip(positions)
            .map(|((part, text), pos)| ReceiptPart {
                brief: if part == PART_INPUT { goal_brief.clone() } else { None },
                part: part.to_string(),
                pos,
                text,
            })
            .collect(),
        bootstrap: !s.state.bootstrap_done,
        after_step,
        extra,
        at_ms: crate::now_ms(),
    };
    let mut meta = host_meta_of(lc.ctx.host_meta());
    meta.input_receipts.push(receipt.clone());
    let host = with_host_meta(lc.ctx.host_meta(), &meta);
    lc.ctx.set_host_meta(Some(host));
    let snap = lc.ctx.snapshot();
    lc.run.publish_input_checkpoint(&snap, receipt.input_seq)?; // ① ②
    crate::fault::point("input_batch:after_input_checkpoint");
    apply_receipt(&mut s.state, &receipt)?;
    if receipt.extra.contains_key("continuation") {
        s.state.internal_continuation = None;
        s.state.process_result = None;
    }
    s.state.run_state = RunState::Running;
    s.state.wait_children.clear();
    s.state.last_error = None;
    if s.state.current_behavior.is_none() {
        s.state.current_behavior = s.config.prompt.behavior.clone();
    }
    if s.state.activity.summary.is_empty() {
        s.state.activity.summary = s.config.session.objective.chars().take(160).collect();
    }
    if receipt.bootstrap {
        let me = sh.agent().sessions().lookup(s.sid()).await.ok().flatten();
        for t in scope_touching(&s.config, me.as_ref()) {
            s.state.activity.touch(t);
        }
    }
    s.state.activity.heartbeat_ms = crate::now_ms();
    super::turn_task::note_live_line(&mut s, None, None);
    // What let a group's messages through.
    let triggers: Vec<WorklogBody> = batch
        .picked
        .iter()
        .filter_map(|m| {
            let msg = m.msg()?;
            let trigger = msg.delivery.trigger.as_ref()?;
            Some(WorklogBody::ControlApplied {
                input: m.input_ref(),
                command: "group_trigger".into(),
                detail: json!({
                    "reason": trigger.reason,
                    "from": msg.msg.from.to_string(),
                    "member": trigger.member,
                }),
            })
        })
        .collect();
    if !triggers.is_empty() {
        s.append_worklog(&sh.lease, triggers)?;
    }
    commit_and_report(sh, &mut s).await?; // ③
    crate::fault::point("input_batch:after_state_commit");
    lc.run.complete_host_commit()?; // ④
    crate::fault::point("input_batch:after_gate_clear");
    confirm_inputs(&sh.sources, &s.state).await; // ⑤
    drop(s);
    *sh.current_tool.lock().expect("current tool") = None;
    *sh.current_intent.lock().expect("current intent") = None;
    super::turn_task::ensure_turn_task(sh, title).await;
    Ok(())
}
