//! `drive`: advance one session (§8.2) — lease, recovery, inputs, runtime
//! binding, input batches, outcomes, logical Turns, commit order.
//!
//! Terms: an *input batch* is one receipt `(run_id, input_seq)` committed
//! into the context; a *Turn* is the session's logical Input → result,
//! opened by the first batch committed while none is open and closed only
//! here, when an outcome is interpreted as its result or failure
//! (`Next.turn_end`); an *outcome* ends one run segment of the drive loop.
//!
//! The pieces live next to this loop: [`super::shared`] (state of a drive),
//! [`super::inputs`] (fetch / controls / decide), [`super::reconcile`]
//! (recovery), [`super::live`] (the live `LLMContext`: create, resume,
//! rewrite, suspend, input batch) and [`super::outcome`] (interpreting an
//! outcome, `finish_run`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agent_tool::xllm::RunStatus;
use agent_tool::task_model::{RunningTaskResolver, TaskState};
use llm_context::{LLMContext, ResumeFill};
use serde_json::Value;

use crate::error::{OpenDanError, Result};
use crate::lock::{Acquire, Lease};
use crate::protocol::*;
use crate::runtime::{bind_or_verify, SessionEnv, SessionEnvCtx};
use crate::session::runs::RunHandle;
use crate::session::{Session, SessionDir};

use super::assembler::InputMaterial;
use super::children::poll_children;
use super::input_view::{
    event_view, media_blocks, message_view, pending_event_view, unlocated_attachments, EventView,
    InputItem, InputView,
};
use super::inputs::{
    confirm_inputs, release_sources, restore_sources, route_inputs, select_batch, stop_queued,
};
use super::live::{
    commit_input_batch, new_run_context, open_state_live_run, restart_clock, resume_live_run,
    run_compacting, InputBatch,
};
use super::goal::Gate;
use super::outcome::{finish_run, handle_context_outcome, FinishKind, Next};
use super::receipts::internal_task_key;
use super::reconcile::{reconcile_runs, Reconciled};
use super::shared::{commit_and_report, report, ClosedTurn, LiveCtx, Shared};
use super::{DriveResult, RunnerDeps, StopWhen};

/// Advance a session until `until` (§8.2).
pub async fn drive(sd: &SessionDir, deps: &RunnerDeps, until: StopWhen) -> DriveResult {
    let lease = match sd.acquire(deps.holder()) {
        Ok(Acquire::Acquired(l)) => Arc::new(l),
        Ok(Acquire::Busy(info)) => {
            return DriveResult::Busy {
                holder: info.and_then(|i| serde_json::to_value(i).ok()),
            }
        }
        Err(OpenDanError::NotDriver { driver, .. }) => return DriveResult::NotDriver { driver },
        Err(OpenDanError::RecoveryBlocked(b)) => return DriveResult::RecoveryBlocked(b),
        Err(e) => {
            return DriveResult::Error {
                rev: 0,
                error: e.to_json(),
            }
        }
    };
    // The drive futures are large: keep them off the caller's stack.
    let result = Box::pin(drive_locked(sd, deps, until, lease.clone())).await;
    match Arc::try_unwrap(lease) {
        Ok(l) => l.release(),
        Err(arc) => drop(arc),
    }
    result
}

async fn drive_locked(
    sd: &SessionDir,
    deps: &RunnerDeps,
    until: StopWhen,
    lease: Arc<Lease>,
) -> DriveResult {
    let mut session = match sd.load(&lease) {
        Ok(s) => s,
        Err(OpenDanError::RecoveryBlocked(b)) => return DriveResult::RecoveryBlocked(b),
        Err(e) => {
            return DriveResult::Error {
                rev: 0,
                error: e.to_json(),
            }
        }
    };
    session.set_writer(WriterInfo {
        runner_id: deps.runner_id.clone(),
        principal: deps.who.clone(),
        host: Some(crate::runtime::native_host_id()),
        pid: std::process::id(),
        lock_epoch: lease.epoch(),
    });
    // Only registered sessions are advanced.
    match deps.agent.sessions().lookup(sd.sid()).await {
        Ok(Some(e)) => {
            let a = std::path::Path::new(&e.location)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(&e.location));
            let b = sd
                .path()
                .canonicalize()
                .unwrap_or_else(|_| sd.path().to_path_buf());
            if a != b {
                return DriveResult::Unregistered;
            }
        }
        _ => return DriveResult::Unregistered,
    }
    if session.state.is_finished()
        && session
            .state
            .last_error
            .as_ref()
            .is_some_and(|e| e["kind"] == "workspace_binding_invalid")
    {
        return finished_result(&session);
    }
    let mut deps = deps.clone();
    let mut workspace_error = None;
    if !session.state.is_finished() {
        match crate::runtime::verify_workspace(deps.agent.as_ref(), &session.config).await {
            Ok(()) => {}
            Err(error @ OpenDanError::WorkspaceBindingInvalid(_)) => workspace_error = Some(error),
            Err(OpenDanError::Busy { holder, .. }) => return DriveResult::Busy { holder },
            Err(error) => {
                return DriveResult::Error {
                    rev: session.state.rev,
                    error: error.to_json(),
                }
            }
        }
    }
    if workspace_error.is_none() {
        match crate::runtime::session_runtime(sd, &session.config, &deps.runtime) {
            Ok(r) => deps.runtime = r,
            Err(e) => return DriveResult::BindFailed { error: e.to_json() },
        }
    }
    // A finished session that takes no more input gave its queue back.
    let takes_input = workspace_error.is_none() && session.state.takes_input();
    let mut sources = if takes_input {
        match deps.inputs.open(&session.config).await {
            Ok(s) => s,
            Err(e) => {
                return DriveResult::Error {
                    rev: session.state.rev,
                    error: e.to_json(),
                }
            }
        }
    } else {
        Vec::new()
    };
    if takes_input && !session.config.prompt.initial_inputs.is_empty() {
        // Bootstrap material of a session without a queue: a read-only
        // source consumed through the same routing and receipts.
        sources.insert(
            0,
            Arc::new(crate::channel::BootstrapSource::new(
                &session.config.prompt.initial_inputs,
            )),
        );
    }
    let hints = Arc::new(super::hints::SessionHintLedger::of(&session.state));
    let route_notes = Arc::new(super::route::RouteNotes::of(&session.state));
    let sh = Arc::new(Shared {
        deps: deps.clone(),
        lease: lease.clone(),
        session: tokio::sync::Mutex::new(session),
        sources,
        touched: Arc::new(Mutex::new(Vec::new())),
        interrupt: Mutex::new(None),
        agent_root: deps.agent.agent_root().map(|p| p.to_path_buf()),
        dir: sd.clone(),
        kind_lease: Mutex::new(None),
        goal_caps: Mutex::new(None),
        memory: Mutex::new(None),
        workspace_lease: Mutex::new(None),
        workspace_failure: Mutex::new(None),
        tasks: Mutex::new(None),
        turn_closed: Mutex::new(None),
        current_tool: Arc::new(Mutex::new(None)),
        current_intent: Mutex::new(None),
        line_pending: std::sync::atomic::AtomicBool::new(false),
        hints,
        route_notes,
        task_status: Mutex::new(None),
        flush: tokio::sync::Mutex::new(()),
        external_stop_applied: AtomicBool::new(false),
        behavior_functions: Default::default(),
        post_lock: Mutex::new(None),
        usage_exempt: Default::default(),
    });
    if let Some(error) = workspace_error {
        if let Err(e) = super::goal::load(&sh).await {
            log::warn!("session {}: goal state not loaded: {e}", sd.sid());
        }
        let mut session = sh.session.lock().await;
        let result = fail_workspace(&sh, &mut session, &error).await;
        drop(session);
        Box::pin(super::goal::flush(&sh)).await;
        return result;
    }
    super::live_tasks::register(sh.agent().agent_did(), sd.sid(), &sh);
    let r = Box::pin(drive_inner(&sh, until)).await;
    let failure = sh
        .workspace_failure
        .lock()
        .expect("workspace failure")
        .clone();
    if let Some(message) = failure {
        let mut session = sh.session.lock().await;
        let error = OpenDanError::WorkspaceBindingInvalid(message);
        let result = fail_workspace(&sh, &mut session, &error).await;
        drop(session);
        Box::pin(super::goal::flush(&sh)).await;
        release_sources(&sh).await;
        return result;
    }
    if matches!(r, Ok(DriveResult::Finished { .. })) && !sh.sources.is_empty() {
        release_sources(&sh).await;
    }
    let rev = sh.session.lock().await.state.rev;
    match r {
        Ok(res) => res,
        Err(OpenDanError::RecoveryBlocked(b)) => {
            record_error(&sh, &OpenDanError::RecoveryBlocked(b.clone())).await;
            DriveResult::RecoveryBlocked(b)
        }
        Err(error @ OpenDanError::WorkspaceBindingInvalid(_)) => {
            let mut session = sh.session.lock().await;
            let result = fail_workspace(&sh, &mut session, &error).await;
            drop(session);
            Box::pin(super::goal::flush(&sh)).await;
            result
        }
        Err(OpenDanError::Busy { holder, .. }) => DriveResult::Busy { holder },
        Err(OpenDanError::RunBusy { run_id }) => DriveResult::RunBusy { run_id },
        Err(OpenDanError::LeaseLost(_)) => DriveResult::LeaseLost,
        Err(e @ OpenDanError::Bind(_)) => {
            record_error(&sh, &e).await;
            DriveResult::BindFailed { error: binding_error(&e).await }
        }
        Err(e) => {
            record_error(&sh, &e).await;
            DriveResult::Error {
                rev,
                error: e.to_json(),
            }
        }
    }
}

async fn binding_error(error: &OpenDanError) -> Value {
    let mut detail = error.to_json();
    if matches!(error, OpenDanError::Bind(_)) {
        if let Ok(runtime) = buckyos_api::get_buckyos_api_runtime() {
            if runtime.get_authentication_status().await.state == buckyos_api::RuntimeAuthState::RetryPending {
                detail["recoverable"] = Value::Bool(true);
            }
        }
    }
    detail
}

async fn fail_workspace(sh: &Shared, session: &mut Session, error: &OpenDanError) -> DriveResult {
    let lease = &sh.lease;
    let agent = sh.agent();
    let persist: Result<()> = async {
        session.reset_to_committed(lease)?;
        let mut unresolved_tasks: std::collections::BTreeSet<String> =
            session.state.watched_tasks.iter().cloned().collect();
        let mut unresolved_calls = Vec::new();
        let mut unverified_runs = Vec::new();
        for id in session.dir.runs().list()? {
            match session.dir.runs().record(&id) {
                Ok(record) => {
                    if let Some(tasks) = record.host.as_ref().and_then(|h| h.extra.get("tasks"))
                        .and_then(Value::as_array)
                    {
                        unresolved_tasks.extend(tasks.iter().filter_map(Value::as_str).map(str::to_string));
                    }
                    if let Ok(Some(call)) = session.dir.runs().in_flight(&id) {
                        unresolved_calls.push(serde_json::json!({
                            "run_id": id, "call_id": call.call_id,
                        }));
                    }
                }
                Err(_) => unverified_runs.push(id),
            }
        }
        let mut detail = error.to_json();
        detail["workspace_binding"] = serde_json::to_value(&session.config.workspace_binding)
            .map_err(|e| OpenDanError::Other(e.to_string()))?;
        detail["unresolved_tasks"] = serde_json::json!(unresolved_tasks);
        detail["unresolved_calls"] = serde_json::json!(unresolved_calls);
        detail["unverified_runs"] = serde_json::json!(unverified_runs);
        detail["live_run"] = serde_json::json!(session.state.live_run.as_ref().map(|r| &r.run_id));
        detail["file_change_audit"] = serde_json::json!("incomplete");
        detail["rollback"] = serde_json::json!("unsupported");
        let binding = session.config.workspace_binding.as_ref().map(|binding| format!(
            "{} at {}:{} (location revision {})", binding.workspace_id,
            binding.runtime_host, binding.location.directory.display(), binding.location_revision,
        )).unwrap_or_else(|| "SessionDir".into());
        let failure_report = format!(
            "{error}\nOriginal workspace binding: {binding}.\nUnverified tasks: {}. Unverified calls: {}.\nFile change audit is incomplete; tool records do not capture every filesystem change. Side effects have not been rolled back; automatic rollback is unsupported.",
            detail["unresolved_tasks"], detail["unresolved_calls"],
        );
        session.write_report(lease, &failure_report)?;
        session.state.run_state = RunState::Finished;
        session.state.finished_at_ms = Some(crate::now_ms());
        session.state.paused = None;
        session.state.outcome = Some(Outcome::Failed);
        session.state.last_error = Some(detail.clone());
        session.state.retry = None;
        session.state.one_line_status =
            "workspace binding invalid; create a new session after resolving the workspace".into();
        session.state.wait_children.clear();
        session.state.activity = Activity::default();
        let mut bodies = vec![WorklogBody::Outcome {
            run_id: session
                .state
                .live_run
                .as_ref()
                .map(|r| r.run_id.clone())
                .unwrap_or_default(),
            turn: session.state.current_turn(),
            kind: "workspace_binding_invalid".into(),
            next_behavior: None,
            report: Some(failure_report),
            error: None,
            call_id: None,
        }];
        if let Some(turn) = session.state.open_turn.take() {
            super::turn_task::close_turn_task(
                session,
                turn.index,
                TurnStatus::Failed,
                None,
                Some(&detail),
            );
            bodies.push(WorklogBody::TurnEnded {
                run_id: session
                    .state
                    .live_run
                    .as_ref()
                    .map(|r| r.run_id.clone())
                    .unwrap_or_default(),
                turn: turn.index,
                status: TurnStatus::Failed,
                at_ms: crate::now_ms(),
            });
        }
        Box::pin(super::goal::fail_session(sh, session, &detail)).await?;
        session.append_worklog(lease, bodies)?;
        session.commit_state(lease)?;
        agent
            .sessions()
            .report_state(lease, session.sid(), session.status(lease.epoch()))
            .await?;
        Ok(())
    }
    .await;
    match persist {
        Ok(()) => finished_result(session),
        Err(e) => DriveResult::Error {
            rev: session.state.rev,
            error: e.to_json(),
        },
    }
}

pub(super) async fn verify_workspace_admission(sh: &Arc<Shared>) -> Result<()> {
    let cfg = sh.session.lock().await.config.clone();
    let checked = async {
        let disk = sh.dir.config()?;
        if disk.workspace != cfg.workspace
            || disk.workspace_binding != cfg.workspace_binding
            || disk.runtime != cfg.runtime
            || disk.prompt.llm_context.get("runtime") != cfg.prompt.llm_context.get("runtime")
        {
            return Err(OpenDanError::WorkspaceBindingInvalid(
                "session workspace configuration changed".into(),
            ));
        }
        // Inside a run nothing waits: a runtime lost in the middle ends the
        // session as a moved workspace does (a Goal's host restarts it once
        // the workspace is usable again).
        crate::runtime::verify_workspace(sh.agent(), &cfg).await.map_err(|e| match e {
            OpenDanError::WorkspaceUnavailable(m) => OpenDanError::WorkspaceBindingInvalid(m),
            e => e,
        })?;
        if let Some(binding) = sh.dir.binding_opt()? {
            if binding.workspace != cfg.workspace_binding
                || Some(binding.workdir.as_str()) != sh.deps.runtime.config().workdir.as_deref()
            {
                return Err(OpenDanError::WorkspaceBindingInvalid(
                    "runtime execution no longer matches the session binding".into(),
                ));
            }
        }
        if let Some(lease) = sh.workspace_lease.lock().expect("workspace lease").as_ref() {
            lease
                .check()
                .map_err(|e| OpenDanError::WorkspaceBindingInvalid(e.to_string()))?;
        }
        Ok(())
    }
    .await;
    if let Err(error @ OpenDanError::WorkspaceBindingInvalid(_)) = &checked {
        *sh.workspace_failure.lock().expect("workspace failure") = Some(error.to_string());
        if let Some(handle) = sh.interrupt.lock().expect("interrupt").as_ref() {
            handle.interrupt("workspace binding invalid");
        }
    }
    checked
}

async fn acquire_workspace_writer(sh: &Arc<Shared>) -> Result<()> {
    let cfg = sh.session.lock().await.config.clone();
    let Some(binding) = cfg.workspace_binding else {
        return Ok(());
    };
    if binding.access == WorkspaceAccess::ReadOnly {
        // Its behavior narrowed a writable grant (a plan reads what the
        // sessions it hands the work to write): it holds nothing.
        if cfg.workspace.as_ref().is_some_and(|w| w.access == WorkspaceAccess::ReadWrite) {
            return Ok(());
        }
        return Err(OpenDanError::WorkspaceBindingInvalid(
            "read-only workspace execution needs runtime isolation; the local shell cannot enforce it".into(),
        ));
    }
    let resource = format!("workspace:{}", binding.workspace_id);
    let lease = sh
        .agent()
        .locks()
        .acquire(&resource, sh.deps.holder())?
        .into_result(&resource)?;
    let entries = sh
        .agent()
        .sessions()
        .query(&RegistryQuery::default())
        .await?;
    let mut delegation_path = std::collections::BTreeMap::new();
    let mut child = sh.dir.sid().to_string();
    let mut parent = cfg
        .session
        .origin
        .as_ref()
        .and_then(|origin| origin.parent_session.clone());
    while let Some(sid) = parent {
        if delegation_path.contains_key(&sid) || delegation_path.len() >= 32 {
            break;
        }
        delegation_path.insert(sid.clone(), child);
        let Some(entry) = entries.iter().find(|entry| entry.session_id == sid) else {
            break;
        };
        child = sid;
        parent = entry
            .origin
            .as_ref()
            .and_then(|origin| origin.parent_session.clone());
    }
    for entry in &entries {
        if entry.session_id == sh.dir.sid()
            || !entry.workspace.as_ref().is_some_and(|w| {
                w.workspace_id == binding.workspace_id && w.access == WorkspaceAccess::ReadWrite
            })
        {
            continue;
        }
        let uncertain = (|| -> Result<bool> {
            let dir = SessionDir::open(&entry.location)?;
            let delegated_child = delegation_path.get(&entry.session_id);
            let is_parent = delegated_child.is_some();
            let _parent_lock = if is_parent {
                match crate::lock::FileLock::try_acquire(&dir.lease_path())? {
                    Some(lock) => Some(lock),
                    None => return Ok(true),
                }
            } else {
                None
            };
            let state = dir.state()?;
            // A parent that only waits for the sub sessions it delegated
            // this workspace to (the one asking among them) hands it over.
            let delegated = |tasks: &[String]| {
                !tasks.is_empty()
                    && delegated_child.is_some_and(|child| {
                        tasks
                            .iter()
                            .any(|t| *t == format!("{}{child}", super::children::SESSION_TASK_PREFIX))
                    })
                    && tasks.iter().all(|t| {
                        t.strip_prefix(super::children::SESSION_TASK_PREFIX)
                            .is_some_and(|sid| {
                                entries.iter().any(|child| {
                                    child.session_id == sid
                                        && child
                                            .origin
                                            .as_ref()
                                            .and_then(|origin| origin.parent_session.as_deref())
                                            == Some(entry.session_id.as_str())
                                        && child.workspace.as_ref().is_some_and(|workspace| {
                                            workspace.workspace_id == binding.workspace_id
                                        })
                                })
                            })
                    })
            };
            // A finished sub session holds nothing any more.
            let open = |tasks: Vec<String>| -> Vec<String> {
                tasks
                    .into_iter()
                    .filter(|t| {
                        !t.strip_prefix(super::children::SESSION_TASK_PREFIX).is_some_and(|sid| {
                            entries
                                .iter()
                                .any(|e| e.session_id == sid && e.status.run_state == RunState::Finished)
                        })
                    })
                    .collect()
            };
            let watched = open(state.watched_tasks.clone());
            if !watched.is_empty() && !delegated(&watched) {
                return Ok(true);
            }
            for id in dir.runs().list()? {
                let record = dir.runs().record(&id)?;
                let background = open(dir.runs().unsettled_tasks(&record));
                if (!background.is_empty() && !delegated(&background))
                    || record.status == RunStatus::Running
                    || dir.runs().in_flight(&id)?.is_some()
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })()
        .unwrap_or(true);
        if uncertain {
            return Err(OpenDanError::Busy {
                resource,
                holder: Some(serde_json::json!({
                    "session_id": entry.session_id,
                    "reason": "another session has unresolved execution or background tasks; recover and settle it before handing over the workspace",
                    "scope": "this AgentState on a filesystem providing flock",
                })),
            });
        }
    }
    *sh.workspace_lease.lock().expect("workspace lease") = Some(Arc::new(lease));
    Ok(())
}

/// Record `last_error` (keeps live_run, runs and consumption untouched).
async fn record_error(sh: &Arc<Shared>, e: &OpenDanError) {
    if !sh.lease.held() {
        return;
    }
    let mut s = sh.session.lock().await;
    // Only the error is recorded: drop half-applied in-memory changes.
    if let Err(err) = s.reset_to_committed(&sh.lease) {
        log::warn!("cannot reload {} to record an error: {err}", sh.dir.sid());
        return;
    }
    s.state.last_error = Some(e.to_json());
    if let Err(err) = commit_and_report(sh, &mut s).await {
        log::warn!("cannot record error of {}: {err}", sh.dir.sid());
    }
}

/// Freeze what the session still needs from the agent's behavior catalog
/// (the whole closure at the first drive, one behavior on its first use
/// later) and commit the changed configuration (`config_rev + 1`,
/// `control_applied{behavior_frozen}`).
pub(super) async fn ensure_frozen(sh: &Arc<Shared>, behavior: Option<&str>) -> Result<()> {
    let cfg = sh.session.lock().await.config.clone();
    let Some(next) = sh
        .deps
        .assembler
        .ensure_frozen(&cfg, behavior, sh.agent(), &sh.deps.who)
        .await?
    else {
        return Ok(());
    };
    let added: Vec<String> = next
        .prompt
        .frozen
        .iter()
        .flat_map(|f| f.behaviors.keys())
        .filter(|k| {
            !cfg.prompt
                .frozen
                .as_ref()
                .is_some_and(|f| f.behaviors.contains_key(*k))
        })
        .cloned()
        .collect();
    let mut s = sh.session.lock().await;
    s.config = next;
    s.write_config(&sh.lease)?;
    let rev = s.config.config_rev;
    s.append_worklog(
        &sh.lease,
        vec![WorklogBody::ControlApplied {
            input: InputRef {
                src: "_runner".into(),
                index: 0,
                key: format!("behavior_frozen@{rev}"),
                kind: INPUT_TYPE_CONTROL.into(),
            },
            command: "behavior_frozen".into(),
            detail: serde_json::json!({ "behaviors": added, "config_rev": rev }),
        }],
    )?;
    commit_and_report(sh, &mut s).await
}

/// How long ago the session's last run was written (`None`: no run, or its
/// record is unreadable).
pub(super) fn idle_since(sh: &Shared, last_run: Option<&str>) -> Option<u64> {
    last_run
        .and_then(|run| sh.dir.runs().record(run).ok())
        .map(|r| crate::now_ms().saturating_sub(r.updated_at_ms))
}

/// The provider's prompt cache is most likely gone after `idle_ms`
/// (`RunnerOptions.prompt_cache_idle`).
pub(super) fn cache_gone(sh: &Shared, idle_ms: u64) -> bool {
    idle_ms >= sh.deps.options.prompt_cache_idle.as_millis() as u64
}

/// A conversation takes the agent's current prompt for the runs that follow
/// when its context starts over anyway: its history was compacted since the
/// prompt was frozen, or it comes back after the provider's cache is gone
/// (`prompt_cache_idle`) and the prompt changed meanwhile. Identity,
/// behaviors and manuals are frozen again (`control_applied{prompt_refrozen}`).
/// Work sessions keep what they were created with. `true`: the context is
/// rebuilt for the new prompt, its history brought to the target.
async fn refresh_frozen(sh: &Arc<Shared>) -> Result<bool> {
    let (cfg, compacted_at, last_run) = {
        let s = sh.session.lock().await;
        (
            s.config.clone(),
            s.dir.summary_opt().ok().flatten().map(|m| m.updated_at_ms),
            s.state.last_run.clone(),
        )
    };
    let Some(frozen) = &cfg.prompt.frozen else {
        return Ok(false);
    };
    if cfg.session.kind != SessionKind::Ui {
        return Ok(false);
    }
    let compacted = compacted_at.is_some_and(|at| at > frozen.frozen_at_ms);
    let idle_ms = idle_since(sh, last_run.as_deref()).unwrap_or(0);
    let idle = cache_gone(sh, idle_ms);
    if !compacted && !idle {
        return Ok(false);
    }
    let mut next = match crate::state::refrozen(&cfg, sh.agent().behaviors(), sh.agent_root.as_deref(), &sh.deps.who).await {
        Ok(next) => next,
        Err(e) => {
            log::warn!("session {}: prompt not refreshed: {e}", sh.dir.sid());
            return Ok(false);
        }
    };
    let changed = next
        .prompt
        .frozen
        .as_ref()
        .map(|new| crate::state::frozen_changes(frozen, new))
        .unwrap_or_default();
    if !compacted && changed.is_empty() {
        return Ok(false);
    }
    let rebuild = !compacted;
    let quiet = changed.is_empty();
    next.config_rev = cfg.config_rev;
    let mut s = sh.session.lock().await;
    s.config = next;
    s.write_config(&sh.lease)?;
    if quiet {
        // The same prompt, frozen after the compaction now.
        return Ok(false);
    }
    let rev = s.config.config_rev;
    s.append_worklog(
        &sh.lease,
        vec![WorklogBody::ControlApplied {
            input: InputRef {
                src: "_runner".into(),
                index: 0,
                key: format!("prompt_refrozen@{rev}"),
                kind: INPUT_TYPE_CONTROL.into(),
            },
            command: "prompt_refrozen".into(),
            detail: serde_json::json!({
                "changed": changed,
                "config_rev": rev,
                "reason": if rebuild { "idle" } else { "compacted" },
                "idle_ms": idle_ms,
            }),
        }],
    )?;
    commit_and_report(sh, &mut s).await?;
    Ok(rebuild)
}

async fn catch_up(sh: &Arc<Shared>) -> Result<()> {
    let (status, reported) = {
        let s = sh.session.lock().await;
        (s.status(sh.lease.epoch()), s.state.reported_rev)
    };
    if reported < status.rev {
        report(sh, status).await;
    }
    // No perception is backfilled: the Runtime writes no run digest any
    // more, and `ctl perceive` updates `perception_seq` after its write, so
    // a gap in the seq (a crash between a reservation and its append) is
    // harmless and left alone.
    Ok(())
}

fn finished_result(s: &Session) -> DriveResult {
    DriveResult::Finished {
        rev: s.state.rev,
        outcome: s.state.outcome,
        acceptance: s.state.acceptance,
    }
}

/// Stop the session (`control(stop)`): the live run ends through the
/// normal finish path with a `Stopped` Turn; cancellable tasks of the Turn
/// are cancelled.
async fn stop_session(
    sh: &Arc<Shared>,
    live: Option<LiveCtx>,
    env: &SessionEnv,
) -> Result<()> {
    // A Goal Session ends with its Goal: the outcome (stopped, or
    // succeeded when achieved) and whether its Work stops too come from it.
    let ending = super::goal::ending(&sh.session.lock().await.state).cloned();
    let next = Next {
        run_ended: true,
        finished: true,
        outcome: Some(ending.as_ref().map(|e| e.outcome).unwrap_or(Outcome::Stopped)),
        kind: FinishKind::Stopped,
        turn_end: Some(TurnStatus::Stopped),
        error: ending.as_ref().map(|e| {
            serde_json::json!({ "kind": "goal_ended", "message": e.reason, "recoverable": false })
        }),
        ..Default::default()
    };
    Box::pin(end_open_work(sh, live, env, next, ending.is_none_or(|e| e.cascade))).await
}

/// End the open Turn only (`control(stop, scope = turn)`, any stop of a Goal
/// Session, an Activation out of budget): the run ends through the normal
/// finish path, the session goes on waiting.
async fn end_turn(
    sh: &Arc<Shared>,
    live: Option<LiveCtx>,
    env: &SessionEnv,
    status: TurnStatus,
    reason: &str,
) -> Result<()> {
    let error = serde_json::json!({
        "kind": if status == TurnStatus::BudgetExhausted { "budget_exhausted" } else { "stopped" },
        "message": reason,
        "recoverable": false,
    });
    let mut next = Next {
        run_ended: true,
        waiting: true,
        kind: if status == TurnStatus::BudgetExhausted {
            FinishKind::Budget
        } else {
            FinishKind::Stopped
        },
        turn_end: Some(status),
        error: Some(error.clone()),
        ..Default::default()
    };
    if super::goal::is_goal(&sh.session.lock().await.config) {
        next.goal_error = next.error.take();
    }
    Box::pin(end_open_work(sh, live, env, next, false)).await
}

/// The common end of the work in progress: an accepted final report still
/// completes, then the live run (its cancellable tasks cancelled) ends with
/// `next` — or, without one, the open Turn is closed directly.
/// `next.finished`: the session ends too.
async fn end_open_work(
    sh: &Arc<Shared>,
    live: Option<LiveCtx>,
    env: &SessionEnv,
    next: Next,
    stop_sub_sessions: bool,
) -> Result<()> {
    let whole = next.finished;
    let open_turn = sh.session.lock().await.state.open_turn.as_ref().map(|t| t.index);
    let mut live = live;
    // A run state still references (a run kept for the work it started, a
    // caller just resumed after its sub context) ends through the normal
    // finish path.
    if live.is_none() && sh.session.lock().await.state.live_run.is_some() {
        live = match open_state_live_run(sh, env).await {
            Ok(lc) => Some(lc),
            Err(OpenDanError::RecoveryBlocked(b)) => {
                return Box::pin(end_blocked_run(sh, next, stop_sub_sessions, &b)).await;
            }
            Err(e) => return Err(e),
        };
    }
    while let Some(mut lc) = live.take() {
        let Some(report) = super::reports::final_report(&lc.run)? else {
            live = Some(lc);
            break;
        };
        lc.ctx = LLMContext::resume(
            lc.ctx.snapshot(),
            ResumeFill::ResumeFromMidRun,
            lc.deps.clone(),
        )
        .map_err(|e| {
            OpenDanError::blocked(
                format!("accepted final report cannot resume: {e}"),
                Some(lc.run.run_id()),
            )
        })?;
        let handle = lc.ctx.interrupt_handle();
        if let Some(call_id) = report.source.call_id() {
            if super::reports::has_result(&lc.ctx.snapshot(), call_id) {
                handle.finish("complete accepted report before stop");
            }
        }
        *sh.interrupt.lock().expect("interrupt") = Some(handle);
        let outcome = lc.ctx.run().await;
        let settled = Box::pin(handle_context_outcome(sh, &mut lc, outcome)).await?;
        if let Some(error) = settled.error {
            return Err(OpenDanError::Other(format!("accepted final report could not settle before stop: {error}")));
        }
        {
            let s = sh.session.lock().await;
            if s.state.is_finished() {
                return Ok(());
            }
            // Ending only the Turn: the report closed it.
            if !whole && s.state.open_turn.as_ref().map(|t| t.index) != open_turn {
                drop(s);
                return clear_turn_stop(sh).await;
            }
        }
        drop(lc);
        if sh.session.lock().await.state.live_run.is_some() {
            live = Some(Box::pin(open_state_live_run(sh, env)).await?);
        }
    }
    if whole && stop_sub_sessions {
        stop_children(sh, Some(Outcome::Stopped)).await;
    }
    match live {
        Some(mut lc) => {
            // Background tasks of the Turn being stopped: those the resolver
            // lists, and those the run is kept for.
            let mut cancelled = Vec::new();
            for t in lc.resolver.active().await {
                if t.status == "running" && t.cancellable {
                    let _ = lc.resolver.cancel(&t.task_id).await;
                    cancelled.push(t.task_id);
                }
            }
            for task_id in lc.run.noted_tasks() {
                if task_id.starts_with(super::children::SESSION_TASK_PREFIX)
                    || cancelled.contains(&task_id)
                {
                    continue;
                }
                if matches!(
                    lc.resolver.peek(&task_id).await,
                    TaskState::Running { cancellable: true, .. }
                ) {
                    let _ = lc.resolver.cancel(&task_id).await;
                }
            }
            lc.ctx = LLMContext::resume(
                lc.ctx.snapshot(),
                ResumeFill::ResumeFromMidRun,
                lc.deps.clone(),
            )
            .map_err(|e| {
                OpenDanError::blocked(
                    format!("stopping context cannot resume: {e}"),
                    Some(lc.run.run_id()),
                )
            })?;
            lc.ctx.interrupt_handle().finish(if whole {
                "session stop requested"
            } else {
                "turn stop requested"
            });
            let _ = lc.ctx.run().await;
            let snap = lc.ctx.snapshot();
            lc.run
                .checkpoint_with_results(&snap, Some(RunStatus::Interrupted))?;
            Box::pin(finish_run(sh, &lc.run, &snap, lc.behavior, next)).await?;
            clear_turn_stop(sh).await
        }
        None if !whole => {
            // No run: the open Turn (if any) is closed as it is.
            let mut s = sh.session.lock().await;
            let turn = s.state.current_turn();
            let status = next.turn_end.unwrap_or(TurnStatus::Stopped);
            let error = next.goal_error.clone().or(next.error.clone());
            let mut bodies = Vec::new();
            if let Some(open) = s.state.open_turn.take() {
                super::outbound::queue_reply(
                    sh,
                    &mut s,
                    "",
                    super::outbound::TurnReply {
                        turn,
                        status,
                        answer: None,
                        artifacts: Vec::new(),
                        workdir: None,
                        inputs: open.inputs,
                        has_msg: open.has_msg,
                        error: error.clone(),
                        has_placeholder: false,
                    },
                )
                .await;
                super::turn_task::close_turn_task(&mut s, turn, status, None, error.as_ref());
                Box::pin(super::goal::close_activation(
                    sh,
                    &mut s,
                    super::goal::TurnEnd {
                        status,
                        needs_input: false,
                        answer: None,
                        report: None,
                        error: error.as_ref(),
                    },
                ))
                .await?;
                // Handed over to a sub context that has not started: the
                // call ends with the Turn and the sub context never starts.
                let ended = super::live::unwind_calls(&mut s.state);
                bodies.extend(super::live::ended_call_outcomes(
                    &ended,
                    turn,
                    error.as_ref().and_then(super::outcome::error_line),
                ));
                bodies.push(WorklogBody::TurnEnded {
                    run_id: String::new(),
                    turn,
                    status,
                    at_ms: crate::now_ms(),
                });
                *sh.turn_closed.lock().expect("turn closed") = Some(ClosedTurn {
                    turn,
                    status,
                    answer: None,
                });
                s.state.run_state = RunState::Waiting;
                s.state.wait_children.clear();
                s.state.one_line_status = format!(
                    "turn {turn} {}",
                    if status == TurnStatus::BudgetExhausted {
                        "out of budget"
                    } else {
                        "stopped"
                    }
                );
            }
            s.state.turn_stop_requested = false;
            s.state.retry = None;
            s.append_worklog(&sh.lease, bodies)?;
            commit_and_report(sh, &mut s).await?;
            drop(s);
            super::outbound::flush_outbox(sh).await;
            super::turn_task::flush_turn_tasks(sh).await;
            Ok(())
        }
        None => {
            let mut s = sh.session.lock().await;
            s.state.run_state = RunState::Finished;
            s.state.finished_at_ms = Some(crate::now_ms());
            s.state.paused = None;
            s.state.outcome = next.outcome.or(Some(Outcome::Stopped));
            s.state.stop_requested = false;
            s.state.turn_stop_requested = false;
            s.state.process_stack.clear();
            s.state.internal_continuation = None;
            s.state.watched_tasks.clear();
            s.state.activity = Activity::default();
            s.state.retry = None;
            if s.config.session.kind == SessionKind::Work {
                s.state.acceptance = Acceptance::Pending;
            }
            s.state.one_line_status = match super::goal::ending(&s.state) {
                Some(e) => format!("ended with its goal: {}", e.reason),
                None => "stopped".into(),
            };
            let turn = s.state.current_turn();
            let mut bodies = vec![WorklogBody::Outcome {
                run_id: String::new(),
                turn,
                kind: "stopped".into(),
                next_behavior: None,
                report: None,
                error: None,
                call_id: None,
            }];
            if let Some(open) = s.state.open_turn.take() {
                super::outbound::queue_reply(
                    sh,
                    &mut s,
                    "",
                    super::outbound::TurnReply {
                        turn,
                        status: TurnStatus::Stopped,
                        answer: None,
                        artifacts: Vec::new(),
                        workdir: None,
                        inputs: open.inputs,
                        has_msg: open.has_msg,
                        error: None,
                        has_placeholder: false,
                    },
                )
                .await;
                super::turn_task::close_turn_task(&mut s, turn, TurnStatus::Stopped, None, None);
                Box::pin(super::goal::close_activation(
                    sh,
                    &mut s,
                    super::goal::TurnEnd {
                        status: TurnStatus::Stopped,
                        needs_input: false,
                        answer: None,
                        report: None,
                        error: next.error.as_ref(),
                    },
                ))
                .await?;
                bodies.push(WorklogBody::TurnEnded {
                    run_id: String::new(),
                    turn,
                    status: TurnStatus::Stopped,
                    at_ms: crate::now_ms(),
                });
                *sh.turn_closed.lock().expect("turn closed") = Some(ClosedTurn {
                    turn,
                    status: TurnStatus::Stopped,
                    answer: None,
                });
            }
            s.append_worklog(&sh.lease, bodies)?;
            commit_and_report(sh, &mut s).await?;
            drop(s);
            super::outbound::flush_outbox(sh).await;
            super::turn_task::flush_turn_tasks(sh).await;
            Ok(())
        }
    }
}

/// Whether this drive ends the open Turn or the session before anything is
/// inferred: a stop was asked for, or the Goal ended this session.
async fn is_ending(sh: &Arc<Shared>) -> Result<bool> {
    {
        let s = sh.session.lock().await;
        if s.state.stop_requested || s.state.turn_stop_requested {
            return Ok(true);
        }
    }
    Ok(matches!(Box::pin(super::goal::gate(sh)).await?, Some(Gate::End(_))))
}

/// End a live run whose tools cannot be rebuilt (`recovery_blocked`): nothing
/// of it is executed any more, so ending it needs no context — without this a
/// session that cannot go on could not be stopped or superseded either. What
/// the run did up to its last snapshot is kept.
async fn end_blocked_run(
    sh: &Arc<Shared>,
    next: Next,
    stop_sub_sessions: bool,
    blocked: &crate::error::RecoveryBlocked,
) -> Result<()> {
    let run_id = {
        let s = sh.session.lock().await;
        s.state.live_run.as_ref().map(|l| l.run_id.clone())
    }
    .ok_or_else(|| OpenDanError::Other("no live run to end".into()))?;
    let runs = sh.dir.runs();
    let lock = runs
        .try_lock(&run_id)?
        .ok_or_else(|| OpenDanError::RunBusy { run_id: run_id.clone() })?;
    let (record, snapshot) = runs.load_checked(&run_id)?;
    let snapshot =
        snapshot.ok_or_else(|| OpenDanError::blocked("the run has no snapshot", Some(&run_id)))?;
    log::warn!("session {}: ends without resuming its run: {blocked}", sh.dir.sid());
    let behavior = record.config.loop_model == agent_tool::xllm::LoopModel::Behavior;
    let run = RunHandle::new(runs.store().clone(), record, lock);
    if next.finished && stop_sub_sessions {
        stop_children(sh, Some(Outcome::Stopped)).await;
    }
    let resolver = task_resolver(sh);
    for task_id in run.noted_tasks() {
        if !task_id.starts_with(super::children::SESSION_TASK_PREFIX)
            && matches!(resolver.peek(&task_id).await, TaskState::Running { cancellable: true, .. })
        {
            let _ = resolver.cancel(&task_id).await;
        }
    }
    run.checkpoint_with_results(&snapshot, Some(RunStatus::Interrupted))?;
    Box::pin(finish_run(sh, &run, &snapshot, behavior, next)).await?;
    clear_turn_stop(sh).await
}

/// The Turn stop was carried out (or there was no Turn to stop).
async fn clear_turn_stop(sh: &Arc<Shared>) -> Result<()> {
    let mut s = sh.session.lock().await;
    if s.state.turn_stop_requested {
        s.state.turn_stop_requested = false;
        commit_and_report(sh, &mut s).await?;
    }
    Ok(())
}

/// A parent that was stopped stops its sub sessions that are not finished;
/// one that ended stops those that report to it (nobody hears them any
/// more). Those with a queue get a `stop`; one without a queue is stopped
/// by whoever drives it (`host::stopped_from_above`).
pub(super) async fn stop_children(sh: &Shared, outcome: Option<Outcome>) {
    let me = sh.dir.sid().to_string();
    let Ok(children) = sh.agent().sessions().children_of(&[me.clone()]).await else {
        return;
    };
    let why = match outcome {
        Some(Outcome::Stopped) => format!("parent session {me} was stopped"),
        _ => format!("parent session {me} ended"),
    };
    let stopped = outcome == Some(Outcome::Stopped);
    for e in children {
        if e.status.run_state == RunState::Finished || e.input_queue.is_none() {
            continue;
        }
        // An ended parent leaves the sub sessions nobody waits for running.
        let reports = e.origin.as_ref().and_then(|o| o.report).is_some_and(|r| r != ReportMode::None);
        if !stopped && !reports {
            continue;
        }
        let input = PostedInput::control(
            &sh.deps.who,
            format!("stop:parent:{me}"),
            ControlCommand::stop(Some(why.clone())),
        );
        if let Err(err) = sh.agent().sessions().post_input(&e.session_id, &input).await {
            log::warn!("cannot stop sub session {}: {err}", e.session_id);
        }
    }
}

fn task_summary(task_id: &str, state: &TaskState) -> (String, String) {
    let cut = |text: &str| {
        let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        one.chars().take(240).collect::<String>()
    };
    match state {
        TaskState::Finished(r) => (
            if r.success { "finished" } else { "failed" }.into(),
            format!(
                "task {task_id} {}: {}",
                if r.success { "finished" } else { "failed" },
                cut(&r.output)
            ),
        ),
        TaskState::Unknown { reason } => (
            "unknown".into(),
            format!(
                "task {task_id}: state unknown ({}); check its actual result before relying on it",
                cut(reason)
            ),
        ),
        TaskState::Running { brief, .. } => (
            "updated".into(),
            format!("task {task_id} is running: {}", cut(brief)),
        ),
    }
}

/// Longest task result text an input carries (the rest stays with the task).
const TASK_RESULT_MAX_CHARS: usize = 16 * 1024;

/// The text a task's end is given to the model as: the result as the call
/// would have returned it (`task_state_observation`), at most
/// [`TASK_RESULT_MAX_CHARS`].
fn task_result_text(task_id: &str, state: &TaskState) -> String {
    let text = match agent_tool::task_state_observation("", task_id, state) {
        llm_context::observation::Observation::Success { content, .. } => content
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| content.to_string()),
        llm_context::observation::Observation::Error { message, .. } => message,
        other => format!("{other:?}"),
    };
    if text.chars().count() <= TASK_RESULT_MAX_CHARS {
        return text;
    }
    let mut cut: String = text.chars().take(TASK_RESULT_MAX_CHARS).collect();
    cut.push_str(&format!("\n[truncated; read the whole result with the task id {task_id}]"));
    cut
}

/// The call of the live (or last) run whose result handed `task_id` over,
/// and what that call was (`{tool, what, intent}`).
fn task_call_of(sh: &Shared, state: &SessionState, task_id: &str) -> Option<(String, Value)> {
    state
        .live_run
        .as_ref()
        .map(|l| l.run_id.clone())
        .into_iter()
        .chain(state.last_run.clone())
        .find_map(|run_id| {
            let extra = sh.dir.runs().record(&run_id).ok()?.host?.extra;
            let call = extra.get("task_calls")?.get(task_id)?.as_str()?.to_string();
            let brief = extra
                .get("task_briefs")
                .and_then(|b| b.get(task_id))
                .cloned()
                .unwrap_or(Value::Null);
            Some((call, brief))
        })
}

/// One line naming the call a task's end answers: its tool, what it ran
/// and why (simple Work Session TODO §3.5).
fn call_line(call_id: &str, brief: &Value) -> Option<String> {
    let tool = brief.get("tool").and_then(Value::as_str)?;
    let mut line = format!("Call {call_id}: {tool}");
    if let Some(what) = brief.get("what").and_then(Value::as_str) {
        line.push_str(&format!(" `{what}`"));
    }
    if let Some(intent) = brief.get("intent").and_then(Value::as_str) {
        line.push_str(&format!(" — intent: {intent}"));
    }
    Some(line)
}

/// Tasks the session follows (§6.2) — of a run kept for its work, or of
/// runs that ended: a task that ended is handled like a subscribed event of
/// `task:<id>` — by
/// its explicit subscription when there is one, else as an Input event (the
/// runner's implicit active subscription). No input queue is involved: the
/// state is always queried by the saved task id, so a lost notification, a
/// restart or an empty inbox change nothing; a task nobody can answer for
/// is reported as unknown, never re-created.
/// The resolver of the tasks the session follows. Between runs (a new
/// drive) no run holds one: the tasks of this process (`local:`) and of the
/// host are still answered for.
pub(super) fn task_resolver(sh: &Arc<Shared>) -> Arc<dyn RunningTaskResolver> {
    match sh.tasks.lock().expect("tasks").clone() {
        Some(r) => r,
        None => Arc::new(
            agent_tool::CompositeTaskResolver::new(
                sh.deps.xllm.local_tasks.clone(),
                agent_tool::llm_bash::new_run_binding_slot(),
            )
            .with_buckyos(super::live::host_task_resolver(sh)),
        ),
    }
}

async fn poll_watched_tasks(sh: &Arc<Shared>) -> Result<Vec<FetchedInput>> {
    let (watched, cfg, session_state) = {
        let s = sh.session.lock().await;
        (s.state.watched_tasks.clone(), s.config.clone(), s.state.clone())
    };
    if watched.is_empty() {
        return Ok(Vec::new());
    }
    let resolver = task_resolver(sh);
    let mut inputs = Vec::new();
    let mut observed = Vec::new();
    for task_id in watched {
        let state = if resolver.can_resolve(&task_id) {
            resolver.state(&task_id).await
        } else {
            TaskState::Unknown {
                reason: "no task manager of this runner knows the task".into(),
            }
        };
        if matches!(state, TaskState::Running { .. }) {
            continue;
        }
        if matches!(state, TaskState::Finished(_)) {
            sh.dir.runs().settle_background_task(&sh.lease, &task_id)?;
        }
        let (event, summary) = task_summary(&task_id, &state);
        let mut ev = AgentEvent {
            subscription_id: None,
            source: EventSource::task(task_id.clone()),
            event,
            seq: None,
            summary,
            data_ref: None,
            terminal: true,
            call_id: None,
        };
        let key = internal_task_key(&task_id);
        match cfg.subscription_for(None, "task", &task_id, &ev.event) {
            Some(sub) if sub.mode == SubscriptionMode::Semi => {
                observed.push((task_id, sub.id, ev, key))
            }
            _ => inputs.push(FetchedInput {
                // A task result: the whole result, named by its call.
                input: Ok(SessionInput::Event({
                    let text = task_result_text(&task_id, &state);
                    let call = task_call_of(sh, &session_state, &task_id);
                    ev.summary = match call.as_ref().and_then(|(id, b)| call_line(id, b)) {
                        Some(line) => format!("{line}\n{text}"),
                        None => text,
                    };
                    ev.call_id = call.map(|(id, _)| id);
                    ev
                })),
                src: INTERNAL_TASK_SRC.to_string(),
                index: 0,
                kind: INPUT_TYPE_EVENT.to_string(),
                key,
                from: "runner".to_string(),
                at_ms: crate::now_ms(),
            }),
        }
    }
    if !observed.is_empty() {
        let mut s = sh.session.lock().await;
        for (task_id, sub_id, ev, key) in observed {
            merge_pending_event(
                &mut s.state.pending_events,
                Some(&sub_id),
                &ev,
                &key,
                None,
                crate::now_ms(),
            );
            s.state.watched_tasks.retain(|t| t != &task_id);
        }
        commit_and_report(sh, &mut s).await?;
    }
    Ok(inputs)
}

/// Semi-subscription state versions to show before a controlled input:
/// terminal versions first, at most `budget`; what does not fit stays
/// pending. Selecting has no side effect — only the receipt of a committed
/// batch clears what it injected.
fn select_snapshot(state: &SessionState, budget: usize) -> (Vec<EventView>, Vec<EventReceipt>) {
    let mut picked: Vec<(bool, &PendingEvent, &PendingEventVersion)> = Vec::new();
    for p in &state.pending_events {
        if let Some(v) = &p.terminal {
            picked.push((true, p, v));
        }
        if let Some(v) = &p.latest {
            picked.push((false, p, v));
        }
    }
    picked.sort_by_key(|(terminal, _, _)| !*terminal);
    picked.truncate(budget);
    let views = picked
        .iter()
        .map(|(terminal, p, v)| pending_event_view(p, v, *terminal))
        .collect();
    let receipts = picked
        .iter()
        .map(|(_, p, v)| EventReceipt {
            subscription_id: p.subscription_id.clone(),
            source: p.source.clone(),
            seq: v.seq,
            key: v.key.clone(),
        })
        .collect();
    (views, receipts)
}

/// Watches the control inputs while the context runs (tool calls included):
/// a queued `stop` interrupts the run. It only looks — consuming and
/// committing the control stays with the driver (single writer).
struct StopMonitor {
    seen: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl StopMonitor {
    fn spawn(sh: &Arc<Shared>, wake_event: Option<String>) -> Self {
        let seen = Arc::new(AtomicBool::new(false));
        let flag = seen.clone();
        let sh = sh.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = sh.deps.waker.wait(wake_event.as_deref(), sh.deps.options.poll_interval) => {}
                    _ = sh.deps.stop.wait() => {}
                }
                if sh.deps.stop.requested() || stop_queued(&sh).await {
                    flag.store(true, Ordering::SeqCst);
                    if let Some(h) = sh.interrupt.lock().expect("interrupt lock").as_ref() {
                        h.interrupt("session stop requested");
                    }
                    return;
                }
            }
        });
        Self { seen, task }
    }

    /// Stop watching; the task (and its hold on the drive's shared state,
    /// the lease included) is gone when this returns.
    async fn finish(mut self) -> bool {
        self.task.abort();
        let _ = (&mut self.task).await;
        self.seen.load(Ordering::SeqCst)
    }
}

impl Drop for StopMonitor {
    /// A drive that is dropped (its host shutting down) takes its monitor
    /// along: nothing keeps the lease after it.
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `StopWhen::TurnClosed`: the Turn a commit of this drive closed.
async fn turn_closed_result(sh: &Arc<Shared>, until: StopWhen) -> Option<DriveResult> {
    if until != StopWhen::TurnClosed {
        return None;
    }
    let closed = sh.turn_closed.lock().expect("turn closed").clone()?;
    let rev = sh.session.lock().await.state.rev;
    Some(DriveResult::TurnClosed {
        rev,
        turn: closed.turn,
        status: closed.status,
        answer: closed.answer,
    })
}

/// `StopWhen::TurnClosed` without a Turn closed by this drive: the open
/// Turn as it is, or `Idle` when there is none (never a made-up Turn).
async fn turn_open_result(sh: &Arc<Shared>) -> DriveResult {
    let s = sh.session.lock().await;
    match &s.state.open_turn {
        Some(t) => DriveResult::TurnOpen {
            rev: s.state.rev,
            turn: t.index,
            needs_input: s.state.needs_input(super::goal::is_goal(&s.config)),
        },
        None if s.state.is_finished() => finished_result(&s),
        None => DriveResult::Idle {
            rev: s.state.rev,
            run_state: s.state.run_state,
        },
    }
}

/// A stop requested by the driving process (`RunnerDeps.stop`): recorded
/// like a consumed `stop` control, then handled by the same path.
async fn external_stop(sh: &Arc<Shared>) -> Result<()> {
    if !sh.deps.stop.requested() {
        return Ok(());
    }
    let mut s = sh.session.lock().await;
    if s.state.stop_requested || s.state.is_finished() {
        return Ok(());
    }
    if super::goal::is_goal(&s.config) {
        // A Goal Session ends with its Goal: the driving process only
        // stops the Activation in progress, once per drive.
        if s.state.open_turn.is_none()
            || s.state.turn_stop_requested
            || sh.external_stop_applied.swap(true, Ordering::SeqCst)
        {
            return Ok(());
        }
        s.state.turn_stop_requested = true;
    } else {
        s.state.stop_requested = true;
    }
    let rev = s.state.rev;
    s.append_worklog(
        &sh.lease,
        vec![WorklogBody::ControlApplied {
            input: InputRef {
                src: "_runner".into(),
                index: 0,
                key: format!("stop@{rev}"),
                kind: INPUT_TYPE_CONTROL.into(),
            },
            command: "stop".into(),
            detail: serde_json::json!({ "reason": "the driving process was asked to stop", "from": sh.deps.who }),
        }],
    )?;
    commit_and_report(sh, &mut s).await
}

/// Reason of the pause a host restart leaves on the sessions it interrupted.
pub const INTERRUPTED_REASON: &str = "interrupted by a restart of the host";

/// The host restarted: a session that was working is not advanced by
/// itself. It is paused as interrupted — judged from its committed state,
/// under its lease, before anything of it is recovered or inferred — and
/// goes on with a `resume`.
///
/// Working: a Work that is not finished and does not wait for its user
/// (one that waits for the work it started would tick and infer by
/// itself); any other session in the middle of a Turn that does not wait
/// for an answer.
async fn mark_interrupted(sh: &Arc<Shared>, since_ms: u64) -> Result<Option<DriveResult>> {
    let mut s = sh.session.lock().await;
    let st = &s.state;
    if st.is_finished() || st.paused.is_some() || st.stop_requested || s.config.session.created_at_ms > since_ms {
        return Ok(None);
    }
    // A run kept after a retryable error infers again by itself.
    let waits_for_user = st.run_state == RunState::Waiting && !st.follows_work() && st.retry.is_none();
    let working = match s.config.session.kind {
        SessionKind::Work => !waits_for_user,
        _ => st.open_turn.is_some() && !waits_for_user,
    };
    if !working {
        return Ok(None);
    }
    let in_run = st.live_run.is_some() && st.run_state != RunState::Waiting;
    s.state.paused = Some(Paused {
        source: PauseSource::Interrupted,
        at_ms: crate::now_ms(),
        reason: Some(INTERRUPTED_REASON.to_string()),
        by: sh.deps.who.clone(),
        in_run,
    });
    s.state.resume_run = false;
    let rev = s.state.rev;
    s.append_worklog(
        &sh.lease,
        vec![WorklogBody::ControlApplied {
            input: InputRef {
                src: "_runner".into(),
                index: 0,
                key: format!("pause@{rev}"),
                kind: INPUT_TYPE_CONTROL.into(),
            },
            command: "pause".into(),
            detail: serde_json::json!({
                "reason": INTERRUPTED_REASON,
                "from": sh.deps.who,
                "source": "interrupted",
                "applied": true,
            }),
        }],
    )?;
    commit_and_report(sh, &mut s).await?;
    log::info!("session {}: was working when the host stopped; interrupted until resumed", sh.dir.sid());
    Ok(Some(DriveResult::Idle {
        rev: s.state.rev,
        run_state: s.state.run_state,
    }))
}

async fn drive_inner(sh: &Arc<Shared>, until: StopWhen) -> Result<DriveResult> {
    {
        let session = sh.session.lock().await;
        if session.state.is_finished()
            && session
                .state
                .last_error
                .as_ref()
                .is_some_and(|e| e["kind"] == "workspace_binding_invalid")
        {
            return Ok(finished_result(&session));
        }
    }
    if let Some(since_ms) = sh.deps.recovering.as_ref().filter(|r| r.take()).map(|r| r.since_ms) {
        if let Some(r) = mark_interrupted(sh, since_ms).await? {
            return Ok(r);
        }
    }
    verify_workspace_admission(sh).await?;
    // A Work stopped before it ever ran writes nothing to the workspace: its
    // stop does not wait for the writer.
    let stops_unstarted = sh.deps.stop.requested() && {
        let s = sh.session.lock().await;
        !super::goal::is_goal(&s.config)
            && s.state.turn_seq == 0
            && s.state.live_run.is_none()
            && s.state.last_run.is_none()
    } && sh.dir.runs().list()?.is_empty();
    if !stops_unstarted {
        acquire_workspace_writer(sh).await?;
    }
    // Behavior entry modes are checked before anything runs: an invalid
    // table never degrades into some default way of switching.
    sh.session
        .lock()
        .await
        .config
        .behaviors()
        .map_err(OpenDanError::InvalidArgument)?;
    // The consolidation lease: one consolidation at a time for the whole
    // agent, held by the drive of the Goal Session whose Goal has the
    // `memory_consolidation` capability (released with the drive, so it is
    // never held while the session waits).
    let caps = super::consolidation::load_caps(sh).await?;
    let _kind_lease = if caps.consolidation {
        match sh
            .agent()
            .locks()
            .acquire(crate::memory::CONSOLIDATION_LEASE, sh.deps.holder())?
        {
            Acquire::Acquired(l) => Some(Arc::new(l)),
            Acquire::Busy(info) => {
                return Ok(DriveResult::Busy {
                    holder: info.and_then(|i| serde_json::to_value(i).ok()),
                })
            }
        }
    } else {
        None
    };
    *sh.kind_lease.lock().expect("kind lease") = _kind_lease.clone();
    // Runtime binding happens before any inference (Q3).
    let (binding, env) = {
        let cfg = sh.session.lock().await.config.clone();
        let plan = crate::runtime::bin_plan_with(
            &cfg,
            sh.agent_root.as_deref(),
            sh.deps.session_cli.clone(),
            &sh.deps.session_helpers,
            &[],
        )?;
        let bound = bind_or_verify(
            &sh.dir,
            &sh.lease,
            sh.deps.runtime.as_ref(),
            &cfg,
            sh.agent(),
            &sh.deps.app_tools,
            &plan,
            &sh.deps.runner_id,
        )
        .await;
        let binding = match bound {
            Ok(b) => b,
            Err(e @ (OpenDanError::Bind(_) | OpenDanError::RuntimeMismatch { .. })) => {
                let error = binding_error(&e).await;
                let mut s = sh.session.lock().await;
                s.state.last_error = Some(error.clone());
                commit_and_report(sh, &mut s).await?;
                return Ok(DriveResult::BindFailed { error });
            }
            Err(e) => return Err(e),
        };
        let ctx = {
            let s = sh.session.lock().await;
            SessionEnvCtx {
                session_id: s.sid().to_string(),
                session_dir: sh.dir.path().to_path_buf(),
                agent_did: s.config.session.agent_did.clone(),
                agent_root: sh.agent_root.clone(),
                input_queue: s.config.channels.kmsg().map(|(_, q, _)| q.to_string()),
                trace_id: s.sid().to_string(),
                workspace: s.config.workspace_binding.clone(),
                goal_id: s.config.session.goal.as_ref().map(|g| g.goal_id.clone()),
                extra_env: s
                    .config
                    .runtime
                    .env
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            }
        };
        let env = crate::runtime::open_session_env(&binding, &ctx).await?;
        (binding, env)
    };
    // Behaviors come from the agent's catalog: frozen before any inference
    // (the creator may not have been able to read the catalog).
    ensure_frozen(sh, None).await?;
    sh.session
        .lock()
        .await
        .config
        .behaviors()
        .map_err(OpenDanError::InvalidArgument)?;
    // Recovery: runs, receipts, executions — before reading any new input.
    // The snapshot, the committed state and what the run waits for are
    // aligned first; a task that already ended is collected, only a task
    // still running is waited for. None of it depends on the inbox.
    let mut live: Option<LiveCtx> = None;
    let reconciled = Box::pin(reconcile_runs(sh)).await?;
    // A queue lost by its service is created again before it is read.
    restore_sources(sh).await?;
    {
        let s = sh.session.lock().await;
        confirm_inputs(&sh.sources, &s.state).await;
    }
    if let Err(e) = catch_up(sh).await {
        log::warn!("catch-up of {}: {e}", sh.dir.sid());
    }
    // The TodoList follows what recovery left: explorations' committed
    // state, interrupted dispatches, serial calls that are gone.
    if let Err(e) = super::todos::sync(sh).await {
        log::warn!("todo sync of {}: {e}", sh.dir.sid());
    }
    // A Goal Session holds its Goal State; what it committed and did not
    // publish yet is published first.
    Box::pin(super::goal::load(sh)).await?;
    Box::pin(super::goal::flush(sh)).await;
    // The consolidation Goal's mechanical work: unfinished receipts, the
    // sweep and the cleanup, before any input and without a model.
    if caps.consolidation {
        if let Err(e) = Box::pin(super::consolidation::maintain(sh)).await {
            log::warn!("memory maintenance of {}: {e}", sh.dir.sid());
        }
    }
    // Replies committed and not handed over yet (a crash after the commit,
    // a sink that was not reachable).
    super::outbound::flush_outbox(sh).await;
    // The open Turn's task (a crash between opening the Turn and binding
    // it), results not reported yet, a placeholder that became due while
    // nobody drove the session.
    super::turn_task::ensure_turn_task(sh, None).await;
    super::turn_task::flush_turn_tasks(sh).await;
    super::outbound::maybe_placeholder(sh, false).await;
    // A Turn closed by the recovery itself is this drive's result.
    if let Some(r) = turn_closed_result(sh, until).await {
        return Ok(r);
    }
    let mut routed = route_inputs(sh, false).await?;
    if sh.session.lock().await.state.is_finished() {
        return Ok(finished_result(&*sh.session.lock().await));
    }
    if let Reconciled::Resume(run, snapshot) = reconciled {
        match Box::pin(resume_live_run(sh, run, snapshot, &env)).await {
            Ok(mut l) => {
                // A run kept for the work it started goes on with that work's
                // result (or another input), not by itself.
                if sh.session.lock().await.state.run_state == RunState::Waiting {
                    l.ready = l.filled;
                }
                live = Some(l);
            }
            // Only a run that goes on has to be rebuilt: the stop path below
            // ends this one as it is.
            Err(OpenDanError::RecoveryBlocked(_)) if is_ending(sh).await? => {}
            Err(e) => return Err(e),
        }
    }
    let started = Instant::now();
    let mut outcomes_handled = 0u64;
    loop {
        sh.lease.check()?;
        verify_workspace_admission(sh).await?;
        super::turn_task::sync_turn_task(sh).await;
        external_stop(sh).await?;
        if sh.session.lock().await.state.stop_requested {
            Box::pin(stop_session(sh, live.take(), &env)).await?;
            Box::pin(super::goal::flush(sh)).await;
            if let Some(r) = turn_closed_result(sh, until).await {
                return Ok(r);
            }
            return Ok(finished_result(&*sh.session.lock().await));
        }
        // Goal Sessions: the Goal decides whether an Activation may open and
        // when the session ends (at this commit point, never mid-run).
        let goal_gate = Box::pin(super::goal::gate(sh)).await?;
        if let Some(Gate::End(ending)) = &goal_gate {
            super::goal::begin_ending(sh, ending.clone()).await?;
            continue;
        }
        let (goal_def, goal_paused) = match &goal_gate {
            Some(Gate::Open(g)) => (Some(g.clone()), false),
            Some(Gate::Paused(g)) => (Some(g.clone()), true),
            _ => (None, false),
        };
        if goal_paused {
            Box::pin(super::goal::stop_if_dormant(sh, false)).await?;
        }
        if sh.session.lock().await.state.turn_stop_requested {
            let reason = "the activation was stopped".to_string();
            Box::pin(end_turn(sh, live.take(), &env, TurnStatus::Stopped, &reason))
                .await?;
            Box::pin(super::goal::flush(sh)).await;
            if let Some(r) = turn_closed_result(sh, until).await {
                return Ok(r);
            }
            if sh.deps.stop.requested() {
                let s = sh.session.lock().await;
                return Ok(DriveResult::Idle {
                    rev: s.state.rev,
                    run_state: s.state.run_state,
                });
            }
            routed = route_inputs(sh, false).await?;
            continue;
        }
        if let StopWhen::MaxOutcomes { n } = until {
            if outcomes_handled >= n {
                let s = sh.session.lock().await;
                return Ok(DriveResult::OutcomesHandled {
                    rev: s.state.rev,
                    run_state: s.state.run_state,
                });
            }
        }
        let (cfg, state) = {
            let s = sh.session.lock().await;
            (s.config.clone(), s.state.clone())
        };
        // A sub context never consumes its caller's input queue: while one is
        // in progress, msg / event stay queued for the caller — except the
        // results of tasks it started itself.
        // Neither does a run resumed in the middle of a tool batch / step:
        // that batch continues first.
        let sub_context = state.child_call().is_some();
        // A paused session infers no more: its inputs wait for `resume`.
        let paused = state.paused.is_some();
        // A run kept after a retryable error infers again once its backoff
        // passed; meanwhile its inputs wait — unless a user message is among
        // them: then it is retried at once.
        let backing_off = super::retry::backing_off(&state, crate::now_ms())
            && !super::retry::has_user_msg(&routed.candidates);
        let hold_inputs = live.as_ref().is_some_and(|l| l.filled)
            || paused
            || backing_off
            // A paused Goal opens no Activation; its inputs wait.
            || (goal_paused && state.open_turn.is_none());
        let is_goal = super::goal::is_goal(&cfg);
        // The context that receives the batch: its frozen entry decides the
        // consumption policy and the templates (a hand-over reads the
        // target's, after its entry was validated).
        let behavior = state
            .current_behavior
            .clone()
            .or_else(|| cfg.prompt.behavior.clone())
            .unwrap_or_default();
        let entry = if behavior.is_empty() {
            None
        } else {
            // First use of a behavior the freeze did not cover.
            ensure_frozen(sh, Some(&behavior)).await?;
            let cfg = sh.session.lock().await.config.clone();
            Some(sh.deps.assembler.behavior_entry(&cfg, &behavior)?)
        };
        let cfg = sh.session.lock().await.config.clone();
        let (templates, input_cfg) = cfg.input_config(entry.as_ref());
        // Candidates: msg and accepted Input events of the bus, then the
        // completions of watched background tasks.
        let mut picked: Vec<FetchedInput> = Vec::new();
        if !hold_inputs {
            // Batch boundary: the explorations' committed state is written
            // back to the TodoList before their ends are delivered.
            if let Err(e) = super::todos::sync(sh).await {
                log::warn!("todo sync of {}: {e}", sh.dir.sid());
            }
            let mut candidates = if sub_context {
                Vec::new()
            } else {
                std::mem::take(&mut routed.candidates)
            };
            let mut tasks = poll_watched_tasks(sh).await?;
            if sub_context {
                // Only the results of the tasks the sub context started.
                let own: Vec<String> = state
                    .live_run
                    .as_ref()
                    .and_then(|l| sh.dir.runs().record(&l.run_id).ok())
                    .and_then(|r| r.host)
                    .and_then(|h| serde_json::from_value(h.extra["tasks"].clone()).ok())
                    .unwrap_or_default();
                tasks.retain(|t| matches!(&t.input, Ok(SessionInput::Event(ev)) if own.contains(&ev.source.id)));
            }
            candidates.extend(tasks);
            if !sub_context {
                // A multi-Turn Work Session's own inputs: the correction of
                // its open Turn, the ticks while it waits for its work.
                candidates.extend(super::ticks::poll_nudge(sh).await);
                candidates.extend(super::ticks::poll_ticks(sh).await?);
            }
            // What the session's sub sessions need from it (xAgent §4.14).
            let children = if sub_context {
                Vec::new()
            } else {
                poll_children(sh, &[]).await?
            };
            // An end delivered in this batch is in the TodoList of this
            // batch too (it may have finished after the sync above).
            if !children.is_empty() {
                if let Err(e) = super::todos::sync(sh).await {
                    log::warn!("todo sync of {}: {e}", sh.dir.sid());
                }
            }
            candidates.extend(children);
            let take = match input_cfg.mode {
                InputMode::Single => 1,
                InputMode::Batch => sh.deps.options.input_batch_max.max(1),
            };
            picked = select_batch(candidates, take);
            // A Goal's events wait at its gate (the hard interval, the
            // budgets) before they open an Activation.
            if is_goal && state.open_turn.is_none() && !picked.is_empty() {
                if let Some(g) = &goal_def {
                    if Box::pin(super::goal::hold_events(sh, g, &picked)).await? {
                        picked.clear();
                    }
                }
            }
        }
        let state = sh.session.lock().await.state.clone();
        // One controlled input per batch: `on_init` → `on_context_switch` →
        // `on_input`; external inputs that may be consumed join that batch.
        let hook = if !state.bootstrap_done {
            HOOK_ON_INIT
        } else if state.internal_continuation.is_some() {
            HOOK_ON_CONTEXT_SWITCH
        } else {
            HOOK_ON_INPUT
        };
        // A Goal Session only runs on a run opportunity (an input), never
        // by itself: its bootstrap waits for one. So does a session bound to
        // a conversation (`channels.outbound`): it speaks when spoken to — a
        // notification it only observes is no reason to say anything.
        let waits_for_input = is_goal || cfg.channels.outbound.is_some();
        let triggered = !paused
            && !backing_off
            && (!picked.is_empty()
                || (!state.bootstrap_done && !waits_for_input)
                || state.internal_continuation.is_some());
        let mut msg = None;
        let mut media = Vec::new();
        let mut todo_rev = None;
        // The background map after this batch and the semi-subscription
        // versions the input shows.
        let mut background: Option<(std::collections::BTreeMap<String, String>, Vec<EventReceipt>)> =
            None;
        // The Memory observation after this batch (recall wiring TODO §3).
        let mut memory_receipt = None;
        if triggered {
            let me = sh.agent().sessions().lookup(sh.dir.sid()).await?;
            let policy = &cfg.session.policy;
            let now_ms = crate::now_ms();
            // Forget, recall and observe before anything is decided on this
            // batch (its first batch included).
            let memory = if super::memory_batch::wanted(sh, &cfg, &state, !picked.is_empty()) {
                Some(super::memory_batch::prepare(sh, &cfg, &state, &picked, now_ms).await)
            } else {
                None
            };
            let hints = memory.as_ref().map(|m| m.texts()).unwrap_or_default();
            let active = if policy.observe == ObserveScope::EventsAndActive {
                sh.agent()
                    .activity()
                    .active(me.as_ref(), sh.deps.options.active_sessions_limit)
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let items: Vec<InputItem> = picked
                .iter()
                .filter_map(|m| match &m.input {
                    Ok(SessionInput::Msg(sm)) => {
                        let mut v = message_view(&m.key, m.at_ms, sm, &cfg.session.agent_did);
                        for a in &mut v.attachments {
                            a.path = sh.deps.assembler.attachment_path(&cfg, &a.obj_id);
                        }
                        Some(InputItem::Msg(v))
                    }
                    Ok(SessionInput::Event(ev)) => Some(InputItem::Event(event_view(&m.key, ev))),
                    _ => None,
                })
                .collect();
            // A Todo update comes with the Todo's whole task as it is now.
            let mut items = items;
            for item in items.iter_mut() {
                if let InputItem::Event(v) = item {
                    if v.source.kind == crate::todos::TODO_EVENT_SOURCE {
                        if let Some(Ok(SessionInput::Event(ev))) =
                            picked.iter().find(|m| m.key == v.key).map(|m| &m.input)
                        {
                            v.summary = crate::todos::expand_update(sh.agent(), ev).await.summary;
                        }
                    }
                }
            }
            let material = InputMaterial {
                hook: hook.to_string(),
                input: InputView::new(hook, now_ms, items),
                hints,
                active,
                runtime_status: {
                    let mut status = serde_json::to_value(sh.deps.runtime.info().await?)
                        .unwrap_or_default();
                    let runtimes = crate::runtime::runtimes_view(sh.agent(), &cfg).await;
                    if let Some(o) = status.as_object_mut() {
                        if let Some(w) = crate::runtime::workspace_view(&cfg) {
                            o.insert("workspace".into(), w);
                        }
                        o.insert("runtimes".into(), runtimes);
                    }
                    status
                },
                now_ms,
                todos: None,
                background: Vec::new(),
            };
            let mut material = material;
            if let Some((view, rev)) = super::todos::view_for_batch(sh, &state) {
                material.todos = Some(view);
                todo_rev = Some(rev);
            } else if hook == HOOK_ON_INIT {
                // The work session of a Todo sees the list it is part of.
                material.todos = crate::todos::list_for_worker(sh.agent(), &cfg).await;
            }
            // The background: material of this input only, seen where its
            // template places it.
            let budget = match cfg.session.policy.observe {
                ObserveScope::Off => 0,
                _ => sh.deps.options.change_budget,
            };
            let (views, mut shown) = select_snapshot(&state, budget);
            let mut candidates = if cfg.session.kind == SessionKind::Ui {
                let tunnel = picked.iter().rev().find_map(|m| match &m.input {
                    Ok(SessionInput::Msg(sm)) => sm.delivery.tunnel.clone(),
                    _ => None,
                });
                super::background::lines(&super::background::BackgroundInput {
                    sid: sh.dir.sid(),
                    now_ms,
                    timezone: cfg.session.timezone.as_deref(),
                    runtime_status: &material.runtime_status,
                    active: &material.active,
                    events: &views,
                    tunnel: tunnel.as_deref(),
                    reply_mode: state.reply_mode,
                    compacted_at_ms: sh
                        .dir
                        .summary_opt()
                        .ok()
                        .flatten()
                        .map_or(0, |m| m.updated_at_ms),
                })
            } else {
                super::background::event_lines(&views)
            };
            candidates.extend(super::observe::task_lines(sh, &state).await);
            // A Memory failure is said once while it lasts; the clues are
            // deduplicated by the session's observation, not by this map.
            candidates.extend(memory.as_ref().and_then(|m| m.error_line()));
            // A fresh Activation sees nothing of what was shown before it.
            let fresh = goal_def.as_ref().is_some_and(|g| {
                is_goal && state.open_turn.is_none() && super::goal::opens_fresh(sh, g, &cfg.session.class)
            });
            let background_shown = if fresh { Default::default() } else { state.background_shown.clone() };
            let (mut lines, mut map) =
                super::background::select(candidates, &background_shown, now_ms);
            if let Some(m) = &memory {
                lines.extend(m.lines.iter().cloned());
            }
            material.background = lines;
            msg = sh
                .deps
                .assembler
                .render_input(&cfg, &state, &templates, &material)
                .await?
                .filter(|t| !t.trim().is_empty());
            if let Some(text) = &msg {
                let placed = super::background::settle(
                    &mut map,
                    &background_shown,
                    &material.background,
                    text,
                );
                shown.retain(|e| placed.contains(&format!("event:{}", e.key)));
                background = Some((map, shown));
                memory_receipt = memory.map(|m| super::memory_batch::settle(m, text, now_ms));
            }
            match &msg {
                Some(text) => {
                    // Text stays self-contained without the media blocks.
                    for a in unlocated_attachments(text, &material.input.messages) {
                        log::warn!(
                            "session {}: the `{hook}` template does not locate attachment {} ({}); a display name is not a readable source",
                            sh.dir.sid(),
                            a.index,
                            a.obj_id
                        );
                    }
                    media = media_blocks(&material.input.messages, input_cfg.media);
                }
                // Selected inputs must never vanish into an empty message:
                // nothing is consumed, the scene is kept.
                None if !picked.is_empty() => {
                    return Err(OpenDanError::InvalidArgument(format!(
                        "the `{hook}` template rendered an empty message for {} selected input(s)",
                        picked.len()
                    )));
                }
                None => {}
            }
        }
        if msg.is_none() && state.internal_continuation.is_some() && !paused && !backing_off {
            msg = Some(format!(
                "<session_input hook=\"{HOOK_ON_CONTEXT_SWITCH}\">Continue with behavior `{}`.</session_input>",
                state.internal_continuation.clone().unwrap_or_default()
            ));
        }
        // A run a pause stopped inside its Turn goes on once resumed.
        let resumable = !paused
            && !backing_off
            && (live.as_ref().map(|l| l.ready).unwrap_or(false) || state.resume_run);
        if msg.is_none() && !resumable {
            // Still the retryable error, until its retry.
            if backing_off {
                return Ok(DriveResult::Error {
                    rev: state.rev,
                    error: super::retry::backoff_error(&state),
                });
            }
            if !crate::runtime::workspace_waiting_children(sh.agent(), &cfg, &state)
                .await?
                .is_empty()
            {
                if until == StopWhen::TurnClosed {
                    return Ok(turn_open_result(sh).await);
                }
                return Ok(DriveResult::Idle {
                    rev: state.rev,
                    run_state: state.run_state,
                });
            }
            // Nothing to infer on. Saved semi-subscription state stays where
            // it is until a controlled input uses it.
            {
                let mut s = sh.session.lock().await;
                if s.state.bootstrap_done
                    && !s.state.is_finished()
                    && s.state.run_state != RunState::Waiting
                    && s.state.last_error.is_none()
                {
                    // Waiting for input (a Goal Session: for its next run
                    // opportunity), derived at the commit.
                    s.state.run_state = RunState::Waiting;
                    super::turn_task::note_live_line(&mut s, None, None);
                    commit_and_report(sh, &mut s).await?;
                }
            }
            Box::pin(super::goal::flush(sh)).await;
            let (rev, rs) = {
                let s = sh.session.lock().await;
                (s.state.rev, s.state.run_state)
            };
            // Sub sessions and followed tasks advance without this
            // session's queue: waiting for them is polling, with or without
            // an input channel.
            let advancing = {
                let s = sh.session.lock().await;
                !s.state.watched_tasks.is_empty()
                    || s.state.nudge.pending
                    || !s.state.wait_children.is_empty()
            };
            match until {
                StopWhen::Idle => return Ok(DriveResult::Idle { rev, run_state: rs }),
                StopWhen::MaxOutcomes { .. } => {
                    return Ok(DriveResult::OutcomesHandled { rev, run_state: rs })
                }
                StopWhen::TurnClosed
                    if !advancing || started.elapsed() >= sh.deps.options.max_wait =>
                {
                    return Ok(turn_open_result(sh).await);
                }
                StopWhen::TurnClosed => {
                    if let Some(l) = live.as_mut() {
                        l.waited = true;
                    }
                    let wake = cfg.channels.wake_event.clone();
                    tokio::select! {
                        _ = sh.deps.waker.wait(wake.as_deref(), sh.deps.options.poll_interval) => {}
                        _ = sh.deps.stop.wait() => {}
                    }
                    routed = route_inputs(sh, false).await?;
                    continue;
                }
                StopWhen::Finished => {
                    if sh.session.lock().await.state.last_error.is_some() {
                        let err = sh.session.lock().await.state.last_error.clone();
                        return Ok(DriveResult::Error {
                            rev,
                            error: err.unwrap_or(Value::Null),
                        });
                    }
                    if started.elapsed() >= sh.deps.options.max_wait {
                        return Ok(DriveResult::Idle { rev, run_state: rs });
                    }
                    if let Some(l) = live.as_mut() {
                        l.waited = true;
                    }
                    // The queue notification only says "look again": losing
                    // or repeating it changes nothing, persisted inputs are
                    // found by the poll.
                    let wake = cfg.channels.wake_event.clone();
                    tokio::select! {
                        _ = sh.deps.waker.wait(wake.as_deref(), sh.deps.options.poll_interval) => {}
                        _ = sh.deps.stop.wait() => {}
                    }
                    routed = route_inputs(sh, false).await?;
                    if sh.session.lock().await.state.is_finished() {
                        return Ok(finished_result(&*sh.session.lock().await));
                    }
                    continue;
                }
            }
        }
        // The Activation in progress stays within its budget: checked
        // before every run segment (the run's own token cap is what is left).
        if is_goal && state.open_turn.is_some() {
            let creating = live.is_none() && state.live_run.is_none();
            if let Some(why) = super::goal::activation_exhausted(sh, creating).await {
                Box::pin(end_turn(
                    sh,
                    live.take(),
                    &env,
                    TurnStatus::BudgetExhausted,
                    &why,
                ))
                .await?;
                Box::pin(super::goal::flush(sh)).await;
                if let Some(r) = turn_closed_result(sh, until).await {
                    return Ok(r);
                }
                routed = route_inputs(sh, false).await?;
                continue;
            }
        }
        // The first batch of an Activation carries its Goal header; every
        // read it needs happens now, before the batch commit.
        let goal_opening = match (&goal_def, &msg) {
            (Some(g), Some(_)) if is_goal && state.open_turn.is_none() && !picked.is_empty() => Some(
                Box::pin(super::goal::opening(sh, g, &picked, templates.goal_activation.as_deref()))
                    .await?,
            ),
            _ => None,
        };
        let mut lc = match live.take() {
            // Kept in memory while the drive waited: a new stretch of
            // running.
            Some(l) => restart_clock(sh, l)?,
            None if state.live_run.is_some() => Box::pin(open_state_live_run(sh, &env)).await?,
            None => {
                let rebuild = refresh_frozen(sh).await?;
                Box::pin(new_run_context(sh, &binding, &env, rebuild)).await?
            }
        };
        if state.resume_run {
            let mut s = sh.session.lock().await;
            s.state.resume_run = false;
            commit_and_report(sh, &mut s).await?;
        }
        if let Some(text) = msg {
            Box::pin(commit_input_batch(
                sh,
                &mut lc,
                InputBatch {
                    hook,
                    picked: &picked,
                    background: background.take(),
                    memory: memory_receipt.take(),
                    text,
                    media,
                    goal: goal_opening,
                    todo_rev,
                },
            ))
            .await?;
        }
        lc.ready = false;
        lc.filled = false;
        // The Activation this segment runs in is open now (its batch was
        // committed): whether its Rounds count against the period.
        sh.sync_usage_exempt().await;
        let monitor = StopMonitor::spawn(sh, cfg.channels.wake_event.clone());
        let outcome = Box::pin(run_compacting(sh, &mut lc)).await;
        if monitor.finish().await {
            // The stop is consumed and committed by the driver before the
            // interrupted outcome is interpreted.
            route_inputs(sh, true).await?;
            external_stop(sh).await?;
        }
        let next = Box::pin(handle_context_outcome(sh, &mut lc, outcome?)).await?;
        Box::pin(super::goal::flush(sh)).await;
        outcomes_handled += 1;
        // A kept run whose Turn closed is opened again for the next Turn
        // (from its checkpoint, with its tool budget refilled); so is one a
        // pause stopped, once resumed.
        if !next.run_ended
            && !next.suspended
            && next.turn_end.is_none()
            && !matches!(next.kind, FinishKind::Paused | FinishKind::Message)
        {
            live = Some(lc);
        }
        let (rev, rs) = {
            let s = sh.session.lock().await;
            (s.state.rev, s.state.run_state)
        };
        // The Turn this outcome closed is the result asked for, also when
        // the session finished with it.
        if let Some(r) = turn_closed_result(sh, until).await {
            return Ok(r);
        }
        if next.finished {
            return Ok(finished_result(&*sh.session.lock().await));
        }
        if let Some(err) = next.error.clone() {
            return Ok(DriveResult::Error { rev, error: err });
        }
        routed = route_inputs(sh, false).await?;
        // Idle = nothing to do: a Turn that ended (or a run kept) waiting for
        // input returns, unless inputs are already queued for the next one.
        if next.waiting
            && until == StopWhen::Idle
            && routed.candidates.is_empty()
            && next.nudge == 0
            && poll_children(sh, &[]).await?.is_empty()
        {
            return Ok(DriveResult::Idle { rev, run_state: rs });
        }
    }
}
