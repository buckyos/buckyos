//! Outcomes of a run segment (§8.3): interpreting one `LLMContext` outcome
//! for the session, the end-of-run commit (`finish_run`) and what follows
//! it, the report and the artifact version.

use std::sync::Arc;

use agent_tool::xllm::{is_user_policy_refusal, RunStatus, REFUSED_PROVIDER_BALANCE_EXHAUSTED};
use buckyos_api::AiUsage;
use llm_context::error::{ErrorSource, LLMComputeError, ProviderFailure};
use llm_context::outcome::{ContextOutput, LLMContextOutcome};
use llm_context::state::LLMContextSnapshot;
use serde_json::{json, Value};

use crate::error::Result;
use crate::protocol::*;
use crate::session::runs::RunHandle;
use crate::session::Session;

use super::flush::{run_history_entries, FlushMarks};
use super::history::{maybe_compact, HistoryLine};
use super::inputs::side_effects_from_worklog;
use super::live::{
    answer_call, callers, ended_call_outcomes, ended_call_result, live_from_frame, remove_if_safe,
    suspend_run, unwind_calls, CALL_ENDED_WITH_TURN, PROCESS_ENDED,
};
use super::shared::{commit_and_report, report, ClosedTurn, LiveCtx, Shared};

const WAIT_USER_MSG: &str = "WAIT_USER_MSG";

/// Interrupt reason of a run stopped by `control(pause)`.
pub(super) const PAUSE_REASON: &str = "session paused";
/// An input to read before the next inference: a message
/// (`reads_messages`), an update of the Todo the session executes.
pub(super) const MESSAGE_REASON: &str = "a message arrived";
/// A Work past its lifetime wraps up (`policy.max_life_secs`).
pub(super) const LIFETIME_REASON: &str = "session lifetime reached";
/// A call of the last batch asked for a sub context: the run stops at the
/// inference boundary after that batch and the session hands over to it
/// (xAgent §3.6).
pub(super) const SUB_CALL_REASON: &str = "a sub context was called";

/// Hand over to the sub context a call of the run asked for.
fn call_sub_context(call: ChildCall, usage: Option<AiUsage>) -> Next {
    Next {
        kind: FinishKind::Switch,
        next_behavior: Some(call.behavior.clone()),
        call: Some(call),
        usage,
        ..Default::default()
    }
}

/// A yield waits for the sub sessions the session must hear from; with
/// none, a progress report alone does not finish the session.
async fn settle_yield(sh: &Shared, next: &mut Next, site: &CallSite<'_>, yielded: bool) -> Result<()> {
    if site.child || !yielded {
        return Ok(());
    }
    let children = super::children::unsettled_children(sh).await?;
    if !children.is_empty() {
        next.kind = FinishKind::Wait;
        next.run_ended = true;
        next.suspended = false;
        next.finished = false;
        next.outcome = None;
        next.waiting = true;
        next.turn_end = None;
        next.next_behavior = None;
        next.call = None;
        next.error = None;
        next.wait_children = children;
    } else if next.finished && next.outcome == Some(Outcome::Succeeded) {
        next.kind = FinishKind::Error;
        next.outcome = Some(Outcome::Failed);
        next.turn_end = Some(TurnStatus::Failed);
        next.error = Some(json!({
            "kind": "missing_end_report",
            "message": "a progress report alone does not finish the session; nothing it started is running",
            "recoverable": false,
        }));
    }
    Ok(())
}

/// How a run segment ended: the `kind` of a [`Next`], persisted in
/// run.json (`host.extra.finish`) and written as the worklog `outcome`
/// entry's kind. Serialized in snake_case (`process_done`, `wait`,
/// `context_limit`, ...).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FinishKind {
    /// The run delivered its result (`Done`, terminal).
    #[default]
    Done,
    /// A sub context (create-sub-context / fork child) returned to its
    /// caller.
    ProcessDone,
    /// `WAIT_USER_MSG`: the run ended waiting for input; or the run is kept
    /// waiting for the work it started (`run_ended = false`).
    Wait,
    /// Hand-over to another behavior: the run is suspended into
    /// `process_stack` (parked, or as the caller of a sub context).
    Switch,
    Budget,
    Error,
    Stopped,
    Interrupted,
    /// Paused at the context limit (compactions exhausted).
    ContextLimit,
    /// `control(pause)` stopped the run at an inference boundary: kept at
    /// its checkpoint, the Turn stays open, `resume` runs it on.
    Paused,
    /// A message (or an update of its Todo) stopped the run at an inference
    /// boundary: kept at its checkpoint, the input joins its open Turn.
    Message,
}

impl FinishKind {
    /// The snake_case name used in run.json and the worklog.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            FinishKind::Done => "done",
            FinishKind::ProcessDone => "process_done",
            FinishKind::Wait => "wait",
            FinishKind::Switch => "switch",
            FinishKind::Budget => "budget",
            FinishKind::Error => "error",
            FinishKind::Stopped => "stopped",
            FinishKind::Interrupted => "interrupted",
            FinishKind::ContextLimit => "context_limit",
            FinishKind::Paused => "paused",
            FinishKind::Message => "message",
        }
    }
}

/// What `handle_context_outcome` decided. Persisted in run.json
/// (`host.extra.finish`) together with a terminal run status, so a finish
/// redone after a crash reaches the same result.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Next {
    pub(super) run_ended: bool,
    pub(super) finished: bool,
    pub(super) outcome: Option<Outcome>,
    pub(super) waiting: bool,
    /// Stop the drive with this error (state carries it).
    pub(super) error: Option<Value>,
    pub(super) kind: FinishKind,
    pub(super) next_behavior: Option<String>,
    pub(super) answer: Option<String>,
    pub(super) report: Option<ReportSubmission>,
    pub(super) usage: Option<AiUsage>,
    /// The run was suspended into `process_stack` (not ended, not kept open).
    pub(super) suspended: bool,
    /// The open Turn ends with this run end (`None`: it continues — a
    /// hand-over, a sub context returning, a resumable suspension).
    pub(super) turn_end: Option<TurnStatus>,
    /// `Switch`: the sub context being called (`None`: SWITCH_CONTEXT).
    pub(super) call: Option<ChildCall>,
    /// `ProcessDone`: `ok | failed | needs_user_input`, handed to the caller
    /// with the result.
    pub(super) child_status: Option<String>,
    /// The session would finish, but sub sessions it must hear from are not
    /// settled: the run is kept, the Turn stays open waiting for them.
    pub(super) wait_children: Vec<String>,
    /// Tasks this run started that are still running: the run is kept and
    /// their ends come back as its input.
    pub(super) wait_tasks: Vec<String>,
    /// A multi-Turn Work Session's reply that neither ended it nor waits
    /// for anything: the run is kept and gets this correction count's
    /// nudge as its next input (once per Turn).
    pub(super) nudge: u8,
    /// The reply that keeps the run waits for something outside, with
    /// nothing of the session running (`policy.waits_idle`).
    pub(super) idle: bool,
    /// The Turn ended on a question nobody answers now
    /// (`wait_user_msg = end_turn`).
    pub(super) needs_input: bool,
    /// Goal Sessions: why the Activation ended badly. The session itself
    /// carries no error: it goes on waiting for its next Activation.
    pub(super) goal_error: Option<Value>,
    /// Structured reply (UI sessions): the artifacts delivered with the
    /// reply text (`answer`).
    pub(super) reply_artifacts: Vec<ReportArtifact>,
    /// Structured reply: what the conversation is about now.
    pub(super) topic: Option<Topic>,
    pub(super) reply_error: Option<String>,
    /// A retryable error kept the run: when it infers again
    /// (`state.retry`; every other outcome clears it).
    pub(super) retry: Option<RetryState>,
    /// `ProcessDone` under a reply contract with `asks_field`: the questions
    /// the sub context asked and their answers, handed to the caller beside
    /// the result (`(element name, questions)`).
    pub(super) asks: Option<(String, Vec<Value>)>,
}

/// A UI session's structured reply `{reply, topic, artifacts}` (`topic` may be
/// null, `artifacts` empty).
struct StructuredReply {
    reply: String,
    topic: Option<Topic>,
    artifacts: Vec<String>,
}

/// What a returning sub context hands back to its caller (`process_result`).
fn returned_result(
    next: &Next,
    snapshot: &LLMContextSnapshot,
    child_behavior: Option<String>,
    call: Option<&ChildCall>,
) -> Value {
    let mut result = json!({
        "behavior": child_behavior.unwrap_or_default(),
        "result": next.answer.clone().unwrap_or_default(),
        "status": next.child_status.clone().unwrap_or_else(|| "ok".into()),
        // Keep action / step ids unique after the return.
        "next_action_id": snapshot.state.next_action_id,
        "next_step_index": snapshot.state.next_step_index,
    });
    if let Some(report) = &next.report {
        result["submission"] = serde_json::to_value(report).unwrap_or(Value::Null);
    }
    if let Some((field, asked)) = next.asks.as_ref().filter(|(_, a)| !a.is_empty()) {
        result["asks"] = json!({ "element": field, "items": asked });
    }
    // A tool trigger names its call.
    if let Some(call_id) = call.and_then(ChildCall::tool_call_id) {
        result["call_id"] = json!(call_id);
    }
    result
}

/// Most tags a topic keeps (MEM §1120: a title and a few tags).
const MAX_TOPIC_TAGS: usize = 8;

/// `topic` of a structured reply.
fn topic_of(v: &Value) -> Option<Topic> {
    let t = v.get("topic").filter(|t| t.is_object())?;
    let topic = Topic {
        title: t
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        tags: t
            .get("tags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .take(MAX_TOPIC_TAGS)
            .collect(),
    };
    Some(topic).filter(|t| !t.title.is_empty() || !t.tags.is_empty())
}

impl StructuredReply {
    fn parse(v: &Value) -> Self {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_string();
        Self {
            reply: text("reply"),
            topic: topic_of(v),
            artifacts: v
                .get("artifacts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        }
    }
}

pub(super) fn is_ui_reply(
    cfg: &SessionConfig,
    snapshot: &LLMContextSnapshot,
    child: bool,
) -> bool {
    !child
        && cfg.session.kind == SessionKind::Ui
        && matches!(
            snapshot.request.output,
            llm_context::OutputSpec::Json { max_repairs: Some(_), .. }
        )
}

pub(super) async fn apply_ui_reply(
    sh: &Arc<Shared>,
    run: &RunHandle,
    cfg: &SessionConfig,
    next: &mut Next,
    output: &ContextOutput,
) {
    if next.report.is_some() {
        return;
    }
    match output {
        ContextOutput::Json { content } => {
            let r = StructuredReply::parse(content);
            next.answer = Some(r.reply);
            next.topic = r.topic;
            if !r.artifacts.is_empty() {
                let id = crate::ids::h(&[run.run_id(), "structured_reply"]);
                match super::reports::store_artifacts(sh, &id, &r.artifacts, crate::deliveries::DeliverySource::Reply).await {
                    Ok(a) => next.reply_artifacts = a,
                    Err(e) => {
                        log::warn!("session {}: reply artifacts not delivered: {e}", sh.dir.sid());
                        next.reply_error = Some(format!("artifacts not delivered: {e}"));
                    }
                }
            }
        }
        ContextOutput::Invalid { error, .. } => {
            *next = Next {
                kind: FinishKind::Error,
                run_ended: true,
                turn_end: Some(TurnStatus::Failed),
                usage: next.usage.take(),
                reply_error: Some(error.clone()),
                error: Some(json!({
                    "kind": "output_format",
                    "message": error,
                    "recoverable": false,
                })),
                ..Default::default()
            };
            fail_unattended(cfg, next);
        }
        ContextOutput::Text { .. } => {}
    }
}

/// `error.kind` of a Work whose context does not fit after its compactions.
pub const CONTEXT_LIMIT_ERROR_KIND: &str = "context_limit";

/// `error.kind` of a Turn the AI service refused under the AI policy of the
/// Agent's owner (a limit, the Credit balance, visibility or price).
pub const AI_QUOTA_ERROR_KIND: &str = "ai_quota";

/// `error.kind` of a Turn whose AI Provider has no balance left (AICC
/// `provider_balance_exhausted`): it fails at once instead of being retried.
pub const PROVIDER_BALANCE_EXHAUSTED_ERROR_KIND: &str =
    agent_tool::xllm::REFUSED_PROVIDER_BALANCE_EXHAUSTED;

fn is_retryable_error(e: &LLMComputeError) -> bool {
    match e {
        LLMComputeError::Timeout | LLMComputeError::Cancelled => true,
        LLMComputeError::Provider { failure, .. } => *failure == ProviderFailure::Transient,
        other => other.source() == ErrorSource::Runtime,
    }
}

/// Session end condition after a `Done` that delivers the Turn's result;
/// `completed` counts the completed Turns including this one.
pub(super) fn decide_end(cfg: &SessionConfig, next: &mut Next, completed: u64) {
    next.turn_end = Some(TurnStatus::Completed);
    match cfg.session.end_condition.kind {
        EndConditionType::LlmDeclaresDone | EndConditionType::OutputSchema => {
            next.finished = true;
            next.outcome = Some(Outcome::Succeeded);
        }
        EndConditionType::MaxTurns => {
            let n = cfg
                .session
                .end_condition
                .detail
                .get("n")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            if completed >= n {
                next.finished = true;
                next.outcome = Some(Outcome::Succeeded);
            } else {
                next.waiting = true;
            }
        }
    }
}

/// Nobody answers the session: its queue takes no msg (or it has none), or
/// only brings it events, never an answer it waits for (a plan's forwarded
/// user messages, a Todo's updates).
fn nobody_answers(cfg: &SessionConfig) -> bool {
    cfg.channels.inputs.is_empty()
        || cfg.session.input_policy == InputPolicy::None
        || cfg.session.policy.wait_user_msg != WaitPolicy::Allowed
}

/// A multi-Turn Work Session (simple Work Session TODO §3.3): every reply
/// closes a Turn, the work it started opens the next ones, and only an
/// explicit final report ends it.
pub(super) fn multi_turn_work(cfg: &SessionConfig) -> bool {
    cfg.session.kind == SessionKind::Work
        && cfg.session.policy.completion == CompletionPolicy::ExplicitReport
        && cfg.session.end_condition.kind == EndConditionType::MaxTurns
        && nobody_answers(cfg)
}

/// The run produced a Self Report (`<report>`).
pub(super) fn has_report(snapshot: &LLMContextSnapshot) -> bool {
    snapshot
        .state
        .last_report
        .as_deref()
        .is_some_and(|r| !r.trim().is_empty())
}

/// Where the run being interpreted stands in the session's call structure.
pub(super) struct CallSite<'a> {
    /// The run is a sub context: whatever it ends with returns to its caller.
    pub(super) child: bool,
    /// Sub contexts in progress, this run included.
    pub(super) depth: usize,
    /// Entry configuration of a hand-over target.
    pub(super) entry: &'a (dyn Fn(&str) -> Result<BehaviorEntry> + Send + Sync),
}

/// A sub context returns `result` to its caller.
fn returns(next: &mut Next, status: &str, result: Option<String>) {
    next.kind = FinishKind::ProcessDone;
    next.run_ended = true;
    next.waiting = false;
    next.finished = false;
    next.turn_end = None;
    next.error = None;
    next.next_behavior = None;
    next.child_status = Some(status.to_string());
    if result.is_some() {
        next.answer = result;
    }
}

/// A hand-over that cannot be carried out (target without an entry mode,
/// nesting limit). There is no fallback: a sub context reports it to its
/// caller, any other run ends the Turn as failed.
pub(super) fn refuse_handover(next: &mut Next, site: &CallSite, message: String) {
    if site.child {
        returns(next, "failed", Some(message));
        return;
    }
    next.kind = FinishKind::Error;
    next.run_ended = true;
    next.turn_end = Some(TurnStatus::Failed);
    next.error = Some(json!({ "kind": "behavior_config", "message": message, "recoverable": false }));
}

/// A Goal Session ends only with its Goal: whatever closes the Turn of an
/// Activation (result, question, budget, error, a stop of the Turn) leaves
/// the session waiting for its next run opportunity. Only the Goal's end
/// (`state.goal.ending`, carried out as a session stop) finishes it.
pub(super) fn goal_turn_end(state: &SessionState, next: &mut Next) {
    if next.turn_end.is_none() || next.kind == FinishKind::ProcessDone {
        return;
    }
    if next.kind == FinishKind::Stopped && super::goal::ending(state).is_some() {
        if let Some(e) = super::goal::ending(state) {
            next.outcome = Some(e.outcome);
        }
        return;
    }
    next.finished = false;
    next.outcome = None;
    next.waiting = true;
    next.wait_children.clear();
    if next.error.is_some() {
        next.goal_error = next.error.take();
    }
}

/// A Turn that failed for good in a session nobody answers
/// (`wait_user_msg = finish_failed`) has no next input to recover with: the
/// session ends as failed, which is what its parent or creator is told.
fn fail_unattended(cfg: &SessionConfig, next: &mut Next) {
    if cfg.session.policy.wait_user_msg == WaitPolicy::FinishFailed {
        next.finished = true;
        next.outcome = Some(Outcome::Failed);
    }
}

/// Session-level meaning of a `Done` outcome (also used to rebuild the
/// decision of a run another executor finished or left at a hand-over).
/// `completed` = Turns completed before this outcome.
///
/// - `next_behavior = B`: decided by B's entry mode — `switch_context`
///   parks this run and enters B's own context; `create_sub_context` /
///   `fork` call B as a sub context. Both keep the Turn open.
/// - a sub context returns to its caller when it ends with a final report,
///   a hand-over to a `switch_context` target (a sub context does not leave
///   its call), or `WAIT_USER_MSG` (returned as `needs_user_input`: it never
///   consumes the caller's inputs).
/// - otherwise waiting for input completes the Turn only when a reply was
///   delivered (`replied`: a report or a sent message, D2). Completion follows
///   the session policy and end condition.
pub(super) fn classify_done(
    cfg: &SessionConfig,
    behavior: bool,
    next_behavior: Option<String>,
    answer: Option<String>,
    replied: bool,
    site: &CallSite,
    completed: u64,
    final_report: Option<ReportSubmission>,
) -> Next {
    let mut next = Next {
        run_ended: true,
        kind: FinishKind::Done,
        answer: final_report.as_ref().map(ReportSubmission::delivery_text).or(answer),
        report: final_report,
        ..Default::default()
    };
    match next_behavior.as_deref() {
        Some(WAIT_USER_MSG) if site.child => returns(&mut next, "needs_user_input", None),
        Some(WAIT_USER_MSG) => match cfg.session.policy.wait_user_msg {
            WaitPolicy::Allowed => {
                next.kind = FinishKind::Wait;
                next.waiting = true;
                if replied {
                    next.turn_end = Some(TurnStatus::Completed);
                }
            }
            // Nobody answers in this session: the question is the report of
            // a failed Turn, and the session ends.
            WaitPolicy::FinishFailed => {
                next.kind = FinishKind::Wait;
                next.finished = true;
                next.outcome = Some(Outcome::Failed);
                next.turn_end = Some(TurnStatus::Failed);
                next.error = Some(json!({
                    "kind": "needs_user_input",
                    "message": "the session cannot wait for user input (session.policy.wait_user_msg = finish_failed); the question is in the report",
                    "recoverable": false,
                }));
            }
            WaitPolicy::FinishCompleted
                if cfg.session.policy.completion == CompletionPolicy::ExplicitReport =>
            {
                next.finished = true;
                next.outcome = Some(Outcome::Failed);
                next.turn_end = Some(TurnStatus::Failed);
                next.error = Some(
                    json!({"kind":"missing_end_report", "message":"WAIT_USER_MSG is not an explicit final report"}),
                );
            }
            WaitPolicy::FinishCompleted => decide_end(cfg, &mut next, completed + 1),
            // Nobody answers now: the Turn ends with its question, the
            // session waits for its next input.
            WaitPolicy::EndTurn => {
                next.kind = FinishKind::Wait;
                next.waiting = true;
                next.needs_input = true;
                next.turn_end = Some(TurnStatus::Completed);
            }
        },
        Some(b) if behavior && agent_tool::xllm::is_handover_target(b) => match (site.entry)(b) {
            Err(e) => refuse_handover(&mut next, site, e.to_string()),
            Ok(entry) if entry.mode.is_sub_context() => {
                let max_depth = cfg.session.policy.max_process_depth as usize;
                if site.depth >= max_depth {
                    refuse_handover(
                        &mut next,
                        site,
                        format!("sub contexts are nested {max_depth} deep; `{b}` cannot be called"),
                    );
                } else {
                    next.kind = FinishKind::Switch;
                    next.next_behavior = Some(b.to_string());
                    next.run_ended = false;
                    next.call = Some(ChildCall {
                        mode: entry.mode,
                        behavior: b.to_string(),
                        trigger: CallTrigger::Behavior,
                        task: None,
                    });
                }
            }
            Ok(_) if site.child => returns(&mut next, "ok", None),
            Ok(_) => {
                next.kind = FinishKind::Switch;
                next.next_behavior = Some(b.to_string());
                next.run_ended = false;
            }
        },
        _ if site.child => returns(&mut next, "ok", None),
        _ if next.report.is_some() && cfg.session.policy.completion == CompletionPolicy::ExplicitReport => {
            next.finished = true;
            next.outcome = Some(Outcome::Succeeded);
            next.turn_end = Some(TurnStatus::Completed);
        }
        _ if next.report.is_some() => decide_end(cfg, &mut next, completed + 1),
        _ if cfg.session.policy.completion == CompletionPolicy::ExplicitReport => {
            if nobody_answers(cfg) {
                missing_end_report(&mut next);
            } else {
                next.waiting = true;
                next.turn_end = Some(TurnStatus::Completed);
            }
        }
        _ => decide_end(cfg, &mut next, completed + 1),
    }
    if let Some(report) = next.report.as_ref().filter(|report| {
        !site.child && cfg.session.kind == SessionKind::Work
            && matches!(report.outcome, Some(ReportOutcome::Failed | ReportOutcome::Blocked))
    }) {
        if next.finished {
            next.outcome = Some(Outcome::Failed);
        }
        next.turn_end = Some(TurnStatus::Failed);
        next.error = Some(json!({
            "kind": "reported_failure",
            "outcome": report.outcome,
            "message": crate::todos::one_line(&report.report),
        }));
    }
    next
}

/// Whether `run_id` is a sub context, and the call depth of the session.
pub(super) async fn call_site_of(sh: &Shared, run_id: &str) -> (bool, usize) {
    let s = sh.session.lock().await;
    let child = s
        .state
        .process_stack
        .last()
        .map(|f| f.role == FrameRole::Caller && f.run_id != run_id)
        .unwrap_or(false);
    (child, s.state.call_depth())
}

/// Carry out a decided hand-over: suspend the run and enter the target.
pub(super) async fn hand_over(
    sh: &Arc<Shared>,
    run: &RunHandle,
    behavior: bool,
    snapshot: &LLMContextSnapshot,
    next: &mut Next,
) -> Result<()> {
    let target = next.next_behavior.clone().unwrap_or_default();
    suspend_run(sh, run, behavior, snapshot, &target, next.call.clone()).await?;
    if run.sub_call().is_some() {
        // Handed over: the call is with the caller's frame now.
        run.set_sub_call(None)?;
    }
    next.suspended = true;
    Ok(())
}

/// A session that would finish successfully while sub sessions it must hear
/// from are not settled does not finish: the run ends, the Turn stays open
/// (`wait_children`); their end arrives as input of the same Turn
/// and the agent concludes then (xAgent §4.15).
pub(super) async fn hold_for_children(sh: &Shared, next: &mut Next) -> Result<()> {
    if next.report.is_some()
        || !(next.finished && next.run_ended && next.outcome == Some(Outcome::Succeeded))
    {
        return Ok(());
    }
    let pending = super::children::unsettled_children(sh).await?;
    if pending.is_empty() {
        return Ok(());
    }
    next.finished = false;
    next.outcome = None;
    next.turn_end = None;
    next.waiting = true;
    next.wait_children = pending;
    Ok(())
}

/// A hand-over target used for the first time: frozen from the agent's
/// catalog before the transfer is decided. A target that cannot be frozen
/// is left to the decision (no entry mode → refused, never a fallback).
pub(super) async fn freeze_target(sh: &Arc<Shared>, target: Option<&str>) {
    let Some(b) = target.filter(|b| agent_tool::xllm::is_handover_target(b) && *b != WAIT_USER_MSG)
    else {
        return;
    };
    if let Err(e) = super::drive::ensure_frozen(sh, Some(b)).await {
        log::warn!("session {}: behavior `{b}` cannot be frozen: {e}", sh.dir.sid());
    }
}

/// Interpret one `LLMContext` outcome for the session (run status, Turn
/// end, behavior switch, run end) and commit it. Returning an outcome does
/// not by itself complete the logical Turn: `Next.turn_end` says whether it
/// does.
pub(super) async fn handle_context_outcome(
    sh: &Arc<Shared>,
    lc: &mut LiveCtx,
    outcome: LLMContextOutcome,
) -> Result<Next> {
    let next = Box::pin(interpret_outcome(sh, lc, outcome)).await;
    sh.post_lock.lock().expect("post lock").take();
    next
}

async fn interpret_outcome(
    sh: &Arc<Shared>,
    lc: &mut LiveCtx,
    outcome: LLMContextOutcome,
) -> Result<Next> {
    if let LLMContextOutcome::Done { behavior_result, .. } = &outcome {
        freeze_target(
            sh,
            behavior_result.as_ref().and_then(|b| b.next_behavior.as_deref()),
        )
        .await;
    }
    let (cfg, completed, stop, turn_stop) = {
        let s = sh.session.lock().await;
        (
            s.config.clone(),
            s.state.turns_completed,
            s.state.stop_requested,
            s.state.turn_stop_requested,
        )
    };
    let mut next = Next::default();
    let mut snapshot = lc.ctx.snapshot();
    // An inference of this segment succeeded: a retryable error now starts
    // a new series of retries.
    let progressed = lc.rounds.take_progress();
    let (child, depth) = call_site_of(sh, lc.run.run_id()).await;
    let entry_cfg = cfg.clone();
    let assembler = sh.deps.assembler.clone();
    let entry = move |b: &str| assembler.behavior_entry(&entry_cfg, b);
    let site = CallSite {
        child,
        depth,
        entry: &entry,
    };
    let status;
    match outcome {
        LLMContextOutcome::Done {
            output,
            usage,
            behavior_result,
            response,
            ..
        } => {
            let contract = matches!(
                snapshot.request.output,
                llm_context::OutputSpec::Json {
                    max_repairs: Some(_),
                    ..
                }
            );
            let mut reply_error = None;
            let asks = match site.child {
                true => super::reports::asks_of(sh, &lc.run).await,
                false => None,
            };
            let text = match &output {
                ContextOutput::Invalid { content, error } if contract => {
                    log::warn!(
                        "session {}: the reply of run {} does not meet its contract: {error}",
                        sh.dir.sid(),
                        lc.run.run_id()
                    );
                    reply_error = Some(error.clone());
                    if site.child {
                        format!("The result is not in the required format ({error}); its text as given:\n{content}")
                    } else {
                        content.clone()
                    }
                }
                other => other.text(),
            };
            let nb = behavior_result.as_ref().and_then(|b| b.next_behavior.clone());
            let report = behavior_result.as_ref().and_then(|b| b.self_report.clone());
            let answer = Some(report.unwrap_or_else(|| {
                if text.is_empty() {
                    response.message.text_content()
                } else {
                    text
                }
            }));
            let replied = has_report(&snapshot);
            lc.run.checkpoint_with_results(&snapshot, None)?;
            super::rounds::flush_counts(sh, &lc.run, &lc.rounds).await?;
            super::reports::sync_xml(sh, &lc.run, &snapshot).await?;
            let final_report = super::reports::final_report(&lc.run)?;
            next = classify_done(
                &cfg,
                lc.behavior,
                nb,
                answer,
                replied,
                &site,
                completed,
                final_report,
            );
            next.usage = Some(usage);
            next.reply_error = reply_error;
            next.asks = asks;
            if let Some(call) = lc.run.sub_call() {
                // A sub context a call of this run asked for, reached by a
                // reply (an executor without the checkpoint hook, which
                // stops the run right after the call's batch): the session
                // hands over to it now. The reply is never delivered, and
                // nothing of it (artifacts, topic) is kept.
                next = call_sub_context(call, next.usage.take());
            } else {
                if is_ui_reply(&cfg, &snapshot, site.child) {
                    apply_ui_reply(sh, &lc.run, &cfg, &mut next, &output).await;
                }
                let yielded = behavior_result.as_ref().and_then(|b| b.decision())
                    == Some(llm_context::StepDecision::Yield);
                settle_yield(sh, &mut next, &site, yielded).await?;
                hold_for_children(sh, &mut next).await?;
                keep_while_running(sh, lc, &cfg, site.child, &mut next, yielded).await;
            }
            status = match next.kind {
                // Suspended into process_stack, or kept for the work it
                // started: never terminal.
                FinishKind::Switch => RunStatus::Paused,
                _ if !next.run_ended => RunStatus::Paused,
                FinishKind::Error => RunStatus::Failed,
                _ => RunStatus::Completed,
            };
        }
        LLMContextOutcome::BudgetExhausted { which, usage, .. } => {
            next.usage = Some(usage);
            next.run_ended = true;
            status = RunStatus::LimitReached;
            if site.child {
                // A sub context's failure is a result for its caller.
                returns(
                    &mut next,
                    "failed",
                    Some(format!("the sub context ran out of budget ({which:?})")),
                );
            } else {
                next.kind = FinishKind::Budget;
                next.turn_end = Some(TurnStatus::BudgetExhausted);
                next.error =
                    Some(json!({ "kind": "budget_exhausted", "message": format!("{which:?}") }));
                fail_unattended(&cfg, &mut next);
            }
        }
        LLMContextOutcome::Error { error, usage, .. } => {
            next.usage = Some(usage);
            next.kind = FinishKind::Error;
            let mut retry = is_retryable_error(&error);
            let model_unreachable = matches!(&error,
                LLMComputeError::Timeout | LLMComputeError::Provider { failure: ProviderFailure::Transient, .. });
            let cause = if model_unreachable {
                "AI service temporarily unavailable".to_string()
            } else {
                error.to_string()
            };
            next.error = Some(match &error {
                // design/aicc/aicc_user_policy.md §6: the session learns only
                // that the Agent is limited; limits and balances stay with its owner.
                // Other refusals (no model can serve the request, unsupported
                // parameters, a denied caller, credentials) are ordinary errors.
                LLMComputeError::Provider {
                    failure: ProviderFailure::Refused { code },
                    ..
                } if is_user_policy_refusal(code) => json!({
                    "kind": AI_QUOTA_ERROR_KIND,
                    "refusal": code,
                    "message": "the AI service refused the call under the AI policy of the Agent's owner",
                    "recoverable": false,
                }),
                // The AI Provider's own account ran dry: failing at once, not
                // retried; AICC tells the Zone owner where to top it up.
                LLMComputeError::Provider {
                    failure: ProviderFailure::Refused { code },
                    ..
                } if code == REFUSED_PROVIDER_BALANCE_EXHAUSTED => json!({
                    "kind": PROVIDER_BALANCE_EXHAUSTED_ERROR_KIND,
                    "message": "AI service interrupted",
                    "recoverable": false,
                }),
                _ => json!({
                    "kind": format!("{:?}", error.source()).to_lowercase(),
                    "message": cause,
                    "recoverable": retry,
                }),
            });
            if retry {
                let (prev, applied) = {
                    let s = sh.session.lock().await;
                    let applied = s
                        .state
                        .live_run
                        .as_ref()
                        .filter(|l| l.run_id == lc.run.run_id())
                        .map(|l| l.applied_input_seq)
                        .unwrap_or(0);
                    (s.state.retry.clone().filter(|_| !progressed), applied)
                };
                let mut event = json!({
                    "session_id": sh.dir.sid(),
                    "run_id": lc.run.run_id(),
                    "error_kind": format!("{:?}", error.source()).to_lowercase(),
                });
                match super::retry::on_retryable(
                    prev.as_ref(),
                    &sh.deps.options,
                    crate::now_ms(),
                    applied,
                    &cause,
                ) {
                    super::retry::Retry::Scheduled(r) => {
                        event["attempts"] = json!(r.attempts);
                        event["not_before_ms"] = json!(r.not_before_ms);
                        log::warn!("opendan.run.retry_scheduled {event}");
                        next.retry = Some(r);
                    }
                    super::retry::Retry::Exhausted(mut e) => {
                        e["model_unreachable"] = json!(model_unreachable);
                        event["attempts"] = e["attempts"].clone();
                        event["since_ms"] = e["since_ms"].clone();
                        log::error!("opendan.run.retries_exhausted {event}");
                        next.error = Some(e);
                        retry = false;
                    }
                }
            }
            if retry {
                // Retryable: the run is kept and the Turn stays open.
                status = RunStatus::Paused;
            } else if site.child {
                status = RunStatus::Failed;
                let detail = next.error.as_ref().and_then(error_line);
                returns(&mut next, "failed", detail);
            } else {
                status = RunStatus::Failed;
                next.run_ended = true;
                next.turn_end = Some(TurnStatus::Failed);
                fail_unattended(&cfg, &mut next);
            }
        }
        LLMContextOutcome::Interrupted {
            reason,
            usage,
            snapshot: s,
            ..
        }
        | LLMContextOutcome::Settled {
            reason,
            usage,
            snapshot: s,
            ..
        } => {
            next.usage = Some(usage.clone());
            snapshot = s;
            let accepted = super::reports::final_report(&lc.run)?;
            // An input that came with the final report: not the end then.
            let reopened = accepted.is_some() && super::reports::reopen_for_input(sh, &lc.run).await?;
            if let Some(report) = accepted.filter(|_| !reopened) {
                next = classify_done(
                    &cfg,
                    lc.behavior,
                    None,
                    None,
                    true,
                    &site,
                    completed,
                    Some(report),
                );
                next.usage = Some(usage.clone());
                status = RunStatus::Completed;
            } else if stop {
                next.kind = FinishKind::Stopped;
                next.run_ended = true;
                next.finished = true;
                next.outcome = Some(Outcome::Stopped);
                next.turn_end = Some(TurnStatus::Stopped);
                status = RunStatus::Interrupted;
            } else if turn_stop {
                // Only the open Turn is stopped; the session goes on. In a
                // sub context the call ends with the Turn (#828): nothing
                // returns to its caller.
                next.kind = FinishKind::Stopped;
                next.run_ended = true;
                next.waiting = true;
                next.turn_end = Some(TurnStatus::Stopped);
                next.error = Some(json!({ "kind": "stopped", "message": reason, "recoverable": false }));
                status = RunStatus::Interrupted;
            } else if let Some(call) = lc.run.sub_call().filter(|_| reason == SUB_CALL_REASON) {
                // Stopped right after the batch whose call asked for a sub
                // context: hand over to it, without another inference.
                next = call_sub_context(call, Some(usage.clone()));
                status = RunStatus::Paused;
            } else if reason == MESSAGE_REASON || reopened {
                next.kind = FinishKind::Message;
                status = RunStatus::Paused;
            } else if reason == PAUSE_REASON {
                // Kept at its checkpoint, the Turn open: `resume` runs it on.
                next.kind = FinishKind::Paused;
                status = RunStatus::Paused;
            } else {
                next.kind = FinishKind::Interrupted;
                next.error = Some(json!({ "kind": "interrupted", "message": reason }));
                status = RunStatus::Interrupted;
            }
        }
        LLMContextOutcome::ContextLimitReached {
            usage, snapshot: s, ..
        } => {
            next.usage = Some(usage);
            snapshot = s;
            next.kind = FinishKind::ContextLimit;
            next.error = Some(json!({ "kind": CONTEXT_LIMIT_ERROR_KIND, "message": "context limit reached" }));
            if !site.child && multi_turn_work(&cfg) && !cfg.session.policy.waits_idle {
                // Bounded work: compacted as often as it may be, it still
                // does not fit. It ends here; what it found stays readable
                // and goes to a new attempt.
                let progress = last_progress(&*sh.session.lock().await);
                next.error = Some(json!({
                    "kind": CONTEXT_LIMIT_ERROR_KIND,
                    "message": "context_limit: the context does not fit the model's window after its compactions",
                    "recoverable": false,
                }));
                next.answer = Some(match progress {
                    Some(p) => format!("Stopped at the context limit. Last progress:\n{p}"),
                    None => "Stopped at the context limit; it reported no progress.".to_string(),
                });
                next.run_ended = true;
                next.finished = true;
                next.outcome = Some(Outcome::Failed);
                next.turn_end = Some(TurnStatus::Failed);
                status = RunStatus::LimitReached;
            } else {
                status = RunStatus::Paused;
            }
        }
    }
    // A sub context only closes the Turn when the Turn is stopped.
    if super::goal::is_goal(&cfg) && (!site.child || next.turn_end.is_some()) {
        let s = sh.session.lock().await;
        goal_turn_end(&s.state, &mut next);
    }
    if next.report.is_some() {
        lc.run.checkpoint_with_results(&snapshot, None)?;
        super::rounds::flush_counts(sh, &lc.run, &lc.rounds).await?;
        crate::fault::point("report:after_paired_checkpoint");
    }
    // A call whose sub context never started ends with the run (stopped or
    // out of budget at the boundary after its batch): its placeholder says
    // there is no result.
    if next.run_ended {
        if let Some(call_id) = lc.run.sub_call().as_ref().and_then(ChildCall::tool_call_id) {
            let content = vec![buckyos_api::AiToolResultContent::text(CALL_ENDED_WITH_TURN)];
            let _ = llm_context::replace_tool_result(&mut snapshot, call_id, content, true);
        }
    }
    // 1. results and snapshot first. A run that ends records the decision in
    //    the same run.json write.
    if next.run_ended {
        let finish = serde_json::to_value(&next).unwrap_or(Value::Null);
        lc.run.checkpoint_finish(&snapshot, status, finish)?;
    } else if next.kind == FinishKind::Switch && snapshot.state.suspended.is_none() {
        // `next_behavior` hand-over: recorded with the snapshot, so recovery
        // commits the transfer instead of inferring again.
        let target = next.next_behavior.clone().unwrap_or_default();
        lc.run.checkpoint_handover(&snapshot, &target)?;
    } else if next.waiting && next.kind == FinishKind::Wait {
        let kept = serde_json::to_value(&next).unwrap_or(Value::Null);
        lc.run.checkpoint_kept(&snapshot, kept)?;
    } else {
        lc.run.checkpoint_with_results(&snapshot, Some(status))?;
    }
    // Rounds of this segment: added to run.json (all executors) and to the
    // session statistics (this runner's attempts).
    let rounds = lc.rounds.take();
    if next.usage.is_some() || rounds.attempts > 0 {
        let _ = lc.run.record_usage(next.usage.as_ref(), rounds.attempts);
    }
    if rounds.attempts > 0 {
        let s = sh.session.lock().await;
        let _ = s.update_static(&sh.lease, |st| {
            st.rounds += rounds.attempts;
            st.rounds_failed += rounds.failed;
            st.rounds_interrupted += rounds.interrupted;
        });
    }
    crate::fault::point("outcome:after_checkpoint");
    if next.kind == FinishKind::Switch {
        hand_over(sh, &lc.run, lc.behavior, &snapshot, &mut next).await?;
        return Ok(next);
    }
    if next.run_ended {
        finish_run(sh, &lc.run, &snapshot, lc.behavior, next.clone()).await?;
        return Ok(next);
    }
    commit_kept(sh, &lc.run, &snapshot, lc.behavior, &next).await?;
    if next.turn_end.is_some() {
        // The Turn this keep closed: its reply and its task.
        super::outbound::flush_outbox(sh).await;
        super::turn_task::flush_turn_tasks(sh).await;
    }
    Ok(next)
}

/// State of a run that is kept: paused (an error the runtime retries), or
/// waiting for the work it started — the session follows those tasks and
/// brings their ends back as input of this same run (freeze TODO F18). In a
/// multi-Turn Work Session the reply that keeps the run closes the Turn
/// (`next.turn_end`): the run stays, the next input opens a Turn in it
/// (simple Work Session TODO Q12). Redone by recovery from the run's `kept`
/// record.
pub(super) async fn commit_kept(
    sh: &Arc<Shared>,
    run: &RunHandle,
    snapshot: &LLMContextSnapshot,
    behavior: bool,
    next: &Next,
) -> Result<()> {
    let run_id = run.run_id().to_string();
    let mut s = sh.session.lock().await;
    // What the run did so far goes to the worklog, closed by the wait.
    let turn = s.state.current_turn();
    let mut bodies = Vec::new();
    if let Some(live) = s.state.live_run.clone().filter(|l| l.run_id == run_id) {
        let (history, marks) =
            run_history_entries(&run_id, snapshot, behavior, FlushMarks::of(&live), turn, &run.results());
        bodies = history;
        bodies.push(WorklogBody::Outcome {
            run_id: run_id.clone(),
            turn,
            kind: next.kind.as_str().into(),
            next_behavior: None,
            report: next.answer.clone(),
            error: turn_error_line(&s, turn, next.error.as_ref()),
            call_id: None,
        });
        if let Some(l) = s.state.live_run.as_mut() {
            marks.apply(l);
        }
    }
    let mut closed = false;
    if let Some(status) = next.turn_end {
        if close_open_turn(sh, &mut s, &run_id, turn, status, next).await?.is_some() {
            closed = true;
            bodies.push(WorklogBody::TurnEnded {
                run_id: run_id.clone(),
                turn,
                status,
                at_ms: crate::now_ms(),
            });
            s.state.one_line_status = one_line(next);
        }
    }
    s.append_worklog(&sh.lease, bodies)?;
    s.state.run_state = if next.waiting {
        RunState::Waiting
    } else {
        RunState::Ready
    };
    // A closed Activation lets go of what it started (TODO H0).
    let let_go = closed && super::goal::is_goal(&s.config);
    if next.waiting && !let_go {
        for task in &next.wait_tasks {
            if !s.state.watched_tasks.contains(task) {
                s.state.watched_tasks.push(task.clone());
            }
        }
        s.state.wait_children = next.wait_children.clone();
        // Ticks are counted from the moment the session began waiting.
        if next.idle || !next.wait_tasks.is_empty() || !next.wait_children.is_empty() {
            s.state.task_watch.last_tick_ms = crate::now_ms();
        }
        if next.turn_end.is_some() {
            s.state.task_watch.idle = next.idle;
        }
    }
    if next.nudge > 0 {
        s.state.nudge.count = s.state.nudge.count.max(next.nudge);
        s.state.nudge.pending = true;
    }
    if next.kind == FinishKind::Paused {
        // A resume that arrived meanwhile runs it on at once.
        match s.state.paused.as_mut() {
            Some(p) => p.in_run = true,
            None => s.state.resume_run = true,
        }
    }
    s.state.last_error = next.error.clone();
    s.state.retry = next.retry.clone();
    super::turn_task::note_live_line(&mut s, None, None);
    commit_and_report(sh, &mut s).await
}

/// The loop never waits (freeze TODO F17 / F18): a behavior step that
/// yields, or a reply of the function call loop, while work this run started
/// is still running (its tasks, the sub sessions the session must hear from)
/// keeps the run — it is not ended, and the ends of that work come back as
/// input of this same run. That work comes first: a reply that could not
/// finish the session without a final report (`missing_end_report`) waits
/// for it too. With nothing running the decision stands as it is (a yield's
/// report is the reply).
///
/// A multi-Turn Work Session ([`multi_turn_work`], not inside a sub
/// context): the reply that keeps the run closes the Turn — it is the
/// progress its caller sees — and with nothing running a reply that did not
/// end the session gets one correction (`nudge`) before it fails. A session
/// that may wait for something outside (`policy.waits_idle`) waits instead
/// of failing; one past its lifetime waits for nothing.
async fn keep_while_running(
    sh: &Arc<Shared>,
    lc: &LiveCtx,
    cfg: &SessionConfig,
    child: bool,
    next: &mut Next,
    yielded: bool,
) {
    let missing_end = next
        .error
        .as_ref()
        .and_then(|e| e.get("kind"))
        .and_then(Value::as_str)
        == Some("missing_end_report");
    let plain_reply = !lc.behavior
        && (next.kind == FinishKind::Done || missing_end)
        && next.report.is_none()
        && next.next_behavior.is_none();
    if !(yielded || plain_reply || next.kind == FinishKind::Wait && !next.wait_children.is_empty()) {
        return;
    }
    if next.finished && next.outcome != Some(Outcome::Succeeded) && !missing_end {
        return;
    }
    let multi_turn = !child && multi_turn_work(cfg);
    if multi_turn && cfg.life_over(crate::now_ms()) {
        if sh.session.lock().await.state.nudge.count == 0 {
            nudged(next);
        } else {
            missing_end_report(next);
        }
        return;
    }
    // Sub sessions report through the session's own channel
    // (`poll_children`); other tasks are followed by id: those running, and
    // those that ended without the model having their end yet (it comes
    // back as input).
    let recent = sh.session.lock().await.state.recent_keys.clone();
    let mut tasks = Vec::new();
    let mut own_children = Vec::new();
    for task_id in lc.run.noted_tasks() {
        if let Some(sid) = task_id.strip_prefix(super::children::SESSION_TASK_PREFIX) {
            own_children.push(sid.to_string());
            continue;
        }
        let running = matches!(
            lc.resolver.peek(&task_id).await,
            agent_tool::TaskState::Running { .. }
        );
        let undelivered = !lc.resolver.result_seen(&task_id)
            && !recent.contains(&super::receipts::internal_task_key(&task_id));
        if running || (multi_turn && undelivered) {
            tasks.push(task_id);
        }
    }
    // A multi-Turn Work Session waits for every sub session it must hear
    // from; otherwise for those this run started.
    let mut children = next.wait_children.clone();
    if multi_turn || !own_children.is_empty() {
        for sid in super::children::unsettled_children(sh).await.unwrap_or_default() {
            if (multi_turn || own_children.contains(&sid)) && !children.contains(&sid) {
                children.push(sid);
            }
        }
    }
    if tasks.is_empty() && children.is_empty() {
        if next.kind == FinishKind::Wait && next.run_ended {
            next.wait_children.clear();
        }
        if !multi_turn || !missing_end {
            return;
        }
        let (corrected, idle) = {
            let s = sh.session.lock().await;
            (s.state.nudge.count > 0, s.state.task_watch.idle)
        };
        if cfg.session.policy.waits_idle && (corrected || idle) {
            let usage = next.usage.take();
            let answer = next.answer.take();
            *next = Next {
                kind: FinishKind::Wait,
                waiting: true,
                usage,
                answer,
                idle: true,
                turn_end: Some(TurnStatus::Completed),
                ..Default::default()
            };
        } else if !corrected {
            nudged(next);
        }
        return;
    }
    let usage = next.usage.take();
    let answer = next.answer.take();
    *next = Next {
        kind: FinishKind::Wait,
        waiting: true,
        usage,
        wait_children: children,
        wait_tasks: tasks,
        ..Default::default()
    };
    if multi_turn {
        // The reply closes this Turn; the end of that work, or a tick while
        // it runs, opens the next one in this same run.
        next.turn_end = Some(TurnStatus::Completed);
        next.answer = answer;
    }
}

/// The reply gets the runner's correction as its next input (the run is
/// kept, the Turn stays open).
fn nudged(next: &mut Next) {
    let usage = next.usage.take();
    let answer = next.answer.take();
    *next = Next {
        kind: FinishKind::Wait,
        waiting: true,
        usage,
        answer,
        nudge: 1,
        ..Default::default()
    };
}

fn turn_error_line(session: &Session, turn: u64, error: Option<&Value>) -> Option<String> {
    let error = error?;
    let line = error_line(error)?;
    if buckyos_api::turn_interruption(error).is_some() {
        let task = session.state.turn_tasks.iter().find(|t| t.turn == turn).map(|t| t.task_id.as_str());
        return Some(format!("{line} (turn {turn}, task {}). Check the current task status before resuming.", task.unwrap_or("local")));
    }
    Some(line)
}

/// What an outcome entry says of the run's error (prompt review TODO P1-8):
/// its kind and the first line of its message, so a later history tells the
/// model why the run ended (`[outcome error: …]`), not only that it did.
pub(super) fn error_line(error: &Value) -> Option<String> {
    if let Some((event, title, _)) = buckyos_api::turn_interruption(error) {
        return Some(format!("{event}: {}", buckyos_api::notice_text(buckyos_api::DEFAULT_LOCALE, title, &[])));
    }
    if error["kind"] == PROVIDER_BALANCE_EXHAUSTED_ERROR_KIND {
        return Some("AI service interrupted".into());
    }
    let kind = error.get("kind").and_then(Value::as_str).unwrap_or_default().trim();
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .and_then(|m| m.lines().map(str::trim).find(|l| !l.is_empty()))
        .map(|m| {
            let mut s: String = m.chars().take(240).collect();
            if s.len() < m.len() {
                s.push('…');
            }
            s
        });
    match (kind.is_empty(), message) {
        (_, Some(m)) if m.contains(kind) => Some(m),
        (false, Some(m)) => Some(format!("{kind}: {m}")),
        (true, Some(m)) => Some(m),
        (false, None) => Some(kind.to_string()),
        (true, None) => None,
    }
}

/// The reply ends the session as failed: only a final report would have
/// ended it otherwise.
fn missing_end_report(next: &mut Next) {
    next.run_ended = true;
    next.waiting = false;
    next.finished = true;
    next.kind = FinishKind::Error;
    next.outcome = Some(Outcome::Failed);
    next.turn_end = Some(TurnStatus::Failed);
    next.error = Some(
        json!({"kind":"missing_end_report","message":"an explicit final report is required; nobody answers this session", "recoverable":false}),
    );
}

/// What a Work said last about where it stands: its progress report, else
/// the reply of its last Turn.
fn last_progress(s: &Session) -> Option<String> {
    s.state
        .latest_report
        .as_ref()
        .map(|r| r.report.clone())
        .or_else(|| last_reply(s))
        .filter(|t| !t.trim().is_empty())
}

/// The last reply that closed a Turn, from the worklog.
fn last_reply(s: &Session) -> Option<String> {
    let mut r = s.dir.worklog().reverse(s.state.worklog.committed_bytes, 0).ok()?;
    while let Ok(Some((_, e))) = r.next_json::<WorklogEntry>() {
        if let WorklogBody::Outcome { report: Some(text), kind, .. } = e.body {
            if kind == FinishKind::Wait.as_str() {
                return Some(text);
            }
        }
    }
    None
}

/// What the end-of-run commit leaves for the work after it.
struct RunEnded {
    run_id: String,
    sid: String,
    /// The run this one replaced as `last_run` (cleanup candidate).
    prev: Option<String>,
}

/// End a run (§8.3 `finish_run`; idempotent when redone by reconcile). When
/// `next.turn_end` is set the open Turn is closed in the same commit.
///
/// Two halves around one commit point: [`commit_run_end`] writes everything
/// that must survive a crash in a single state commit (a redo by reconcile
/// reaches the same result); [`after_run_end`] does the best-effort work
/// that follows it (cleanup, compaction, statistics, perception, report).
pub(super) async fn finish_run(
    sh: &Arc<Shared>,
    run: &RunHandle,
    snapshot: &LLMContextSnapshot,
    behavior: bool,
    next: Next,
) -> Result<()> {
    let mut s = sh.session.lock().await;
    let ended = Box::pin(commit_run_end(sh, &mut s, run, snapshot, behavior, &next)).await?;
    Box::pin(after_run_end(sh, s, run, &next, ended)).await
}

/// The end-of-run commit: flush the run's unwritten history and its
/// `outcome` entry to the worklog, close the Turn, register the artifact
/// version and write the report of a finished session, move the session
/// state (live_run, run_state, result, process_stack hand-back) — all
/// landing in one `state.json` commit.
async fn commit_run_end(
    sh: &Arc<Shared>,
    s: &mut Session,
    run: &RunHandle,
    snapshot: &LLMContextSnapshot,
    behavior: bool,
    next: &Next,
) -> Result<RunEnded> {
    let run_id = run.run_id().to_string();
    let sid = s.sid().to_string();
    // Notices go out before the reply of the Turn they were seen in.
    super::shared::store_route_notes(sh, s).await;
    // The run's unwritten history (after what a suspension already flushed).
    let marks = s
        .state
        .live_run
        .as_ref()
        .filter(|l| l.run_id == run_id)
        .map(FlushMarks::of)
        .unwrap_or_default();
    let turn = s.state.current_turn();
    let (mut bodies, _) = run_history_entries(&run_id, snapshot, behavior, marks, turn, &run.results());
    if let Some(report) = &next.report {
        if next.kind != FinishKind::ProcessDone {
            if !report.is_reply() {
                s.state.latest_report = Some(report.clone());
                s.state.final_report = Some(report.clone());
            }
            bodies.push(WorklogBody::ReportDelivery {
                run_id: run_id.clone(),
                turn,
                submission: report.clone(),
                assistant: report.delivery_text(),
            });
        }
    }
    // The conversation's topic, from its structured reply (MEM §1120): its
    // tags are what the session keeps watching in Memory from the next
    // batch on, until they decay; other sessions see it through the
    // registry. A reply without one reinforces nothing (recall wiring TODO
    // §3.3).
    let submitted_topic = next
        .report
        .as_ref()
        .filter(|r| r.is_reply() && next.kind != FinishKind::ProcessDone)
        .and_then(|r| topic_of(r.result.as_ref()?));
    if let Some(topic) = next.topic.as_ref().or(submitted_topic.as_ref()) {
        super::memory_batch::apply_reply_topic(sh, s, topic);
    }
    // A plan that ends: what still runs of its TodoList ends stopped, and
    // where every Todo stands is recorded with the end (never a gate).
    if next.finished && !super::goal::is_goal(&s.config) {
        super::todos::stop_open(sh, next.outcome);
        let list = super::todos::load(sh);
        if !list.todos.is_empty() {
            let summary = list.summary();
            bodies.push(WorklogBody::ControlApplied {
                input: InputRef {
                    src: "_runner".into(),
                    index: 0,
                    key: format!("todo_summary@{run_id}"),
                    kind: INPUT_TYPE_CONTROL.into(),
                },
                command: "todo_summary".into(),
                detail: json!({ "summary": summary.line(), "todos": summary }),
            });
        }
    }
    // Close the Turn before the report renders the counters.
    let turn_closed = match next.turn_end {
        Some(status) => close_open_turn(sh, s, &run_id, turn, status, next).await?,
        None => None,
    };
    let mut artifact_ref = None;
    if next.finished {
        if let Some(aid) = s.config.artifact_id.clone() {
            // New work continues from the version the user accepted (S-12).
            let base = sh
                .agent()
                .artifacts()
                .head(&aid)
                .await?
                .and_then(|h| h.head)
                .filter(|h| h != &format!("v-{}", s.sid()));
            let version = register_outputs(s, run, base, &bodies, next.report.as_ref())?;
            sh.agent()
                .artifacts()
                .register_version(&sh.lease, &aid, s.config.workspace.clone(), version.clone())
                .await?;
            artifact_ref = Some(json!({ "aid": aid, "ver": version.ver }));
        }
        let answer = next.answer.clone().unwrap_or_default();
        s.write_report(&sh.lease, &render_report(s, &answer, next))?;
    }
    if !next.finished
        && next.kind != FinishKind::ProcessDone
        && next.report.as_ref().is_some_and(|r| !r.is_reply())
    {
        s.write_report(
            &sh.lease,
            &render_report(s, next.answer.as_deref().unwrap_or_default(), next),
        )?;
    }
    // A run whose end closes the Turn ends the calls made in it (#828):
    // when it is a sub context, it and the callers it is nested in never
    // return (only the outermost caller's context goes on).
    let ends_calls = !next.finished && next.kind != FinishKind::ProcessDone && next.turn_end.is_some();
    let callers = if ends_calls { callers(&s.state) } else { Vec::new() };
    // A sub context that returns: the caller waiting for it, and what it
    // hands back.
    let child_behavior = s.state.current_behavior.clone();
    let returning = s
        .state
        .process_stack
        .last()
        .filter(|f| next.kind == FinishKind::ProcessDone && f.role == FrameRole::Caller)
        .cloned();
    let returned = returning
        .as_ref()
        .map(|f| returned_result(next, snapshot, child_behavior.clone(), f.call.as_ref()));
    // The tool call that ran this run, when it is a sub context that
    // returns or ends with its Turn.
    let call_id = returning
        .as_ref()
        .or(callers.first())
        .and_then(|f| f.call.as_ref())
        .and_then(ChildCall::tool_call_id)
        .map(str::to_string);
    // Flush the run's unwritten history into the worklog.
    bodies.push(WorklogBody::Outcome {
        run_id: run_id.clone(),
        turn,
        kind: if callers.is_empty() {
            next.kind.as_str().into()
        } else {
            PROCESS_ENDED.into()
        },
        next_behavior: next.next_behavior.clone(),
        report: if next.report.is_some() && next.kind != FinishKind::ProcessDone {
            None
        } else {
            next.answer
                .clone()
                .map(|a| match &next.reply_error {
                    Some(e) => format!("[reply not in the required format: {e}] {a}"),
                    None => a,
                })
                .map(|a| a.chars().take(2000).collect())
        },
        error: turn_error_line(&s, turn, next.error.as_ref()),
        call_id: call_id.clone(),
    });
    bodies.extend(ended_call_outcomes(&callers, turn, next.error.as_ref().and_then(error_line)));
    // The call a Turn's end leaves without a result gets one (#828).
    bodies.extend(ended_call_result(&callers, turn));
    // A sub context a tool call ran answers that call: its result replaces
    // the placeholder in the caller's history (xAgent §3.6).
    let mut answered = false;
    if let (Some(f), Some(r), Some(call_id)) = (&returning, &returned, &call_id) {
        let (text, is_error) = super::assembler::call_result_text(&s.config, &s.state, r);
        if answer_call(sh, &f.run_id, call_id, &text, is_error)? {
            answered = true;
            bodies.push(WorklogBody::ActionResult {
                run_id: f.run_id.clone(),
                turn,
                call_id: call_id.clone(),
                status: if is_error { "error" } else { "ok" }.into(),
                result: text,
                meta: ResultMeta::default(),
            });
        }
    }
    if let Some(status) = turn_closed {
        bodies.push(WorklogBody::TurnEnded {
            run_id: run_id.clone(),
            turn,
            status,
            at_ms: crate::now_ms(),
        });
    }
    s.append_worklog(&sh.lease, bodies)?;
    crate::fault::point("finish_run:after_flush");
    let prev = s.state.last_run.clone();
    s.state.live_run = None;
    s.state.last_run = Some(run_id.clone());
    s.state.one_line_status = one_line(next);
    s.state.last_error = next.error.clone();
    s.state.retry = None;
    s.state.wait_children.clear();
    s.state.activity.touching.clear();
    if next.finished {
        s.state.run_state = RunState::Finished;
        s.state.finished_at_ms = Some(crate::now_ms());
        // Nothing is left to resume.
        s.state.paused = None;
        s.state.process_stack.clear();
        s.state.outcome = next.outcome;
        s.state.stop_requested = false;
        s.state.activity = Activity::default();
        if s.config.session.kind == SessionKind::Work {
            s.state.acceptance = Acceptance::Pending;
        }
        let mut result = json!({
            "answer": next.answer.clone().map(|a| a.chars().take(2000).collect::<String>()),
            "answer_ref": REPORT_FILE,
        });
        // A Goal's Work says which Goal (and revision) it was done for.
        if let Some(g) = s.config.session.origin.as_ref().and_then(|o| o.goal.as_ref()) {
            result["goal"] = serde_json::to_value(g).unwrap_or(Value::Null);
        }
        if let Some(a) = artifact_ref {
            result["artifact_ref"] = a;
        }
        if let Some(report) = &next.report {
            result["submission"] = serde_json::to_value(report).unwrap_or(Value::Null);
            result["artifacts"] = json!(report.artifacts);
            if let Some(value) = &report.result {
                result["result"] = value.clone();
            }
        }
        s.state.result = Some(result);
    } else if next.waiting {
        // What it waits for follows from these (between Activations a Goal
        // Session waits for its next run opportunity, not for a person).
        s.state.run_state = RunState::Waiting;
        s.state.wait_children = next.wait_children.clone();
    } else {
        s.state.run_state = RunState::Ready;
    }
    if ends_calls {
        unwind_calls(&mut s.state);
    }
    if next.kind == FinishKind::ProcessDone {
        // A sub context ended: its caller becomes live again in this same
        // commit (same Turn). A tool call's sub context answered that call
        // above: the caller goes on from that result. Otherwise the result
        // is rendered into the caller's hand-over batch.
        if let Some(f) = s
            .state
            .process_stack
            .pop_if(|f| f.role == FrameRole::Caller)
        {
            let entry = f.entry.clone();
            s.state.live_run = Some(live_from_frame(f));
            let named = Some(entry.clone()).filter(|e| !e.is_empty());
            s.state.process_entry = named.clone();
            s.state.current_behavior = named;
            if answered {
                s.state.resume_run = true;
            } else {
                s.state.internal_continuation = Some(entry);
                s.state.process_result = returned;
            }
        }
    }
    // Background tasks the run started and that are still running (their
    // calls already returned): the session keeps following them after the
    // run — until it finishes, which never re-opens for a task. A Goal
    // Session lets go of them when the Activation closes (TODO H0): their
    // ends would open new Activations nobody asked for, and a task id it only
    // read about (a Work's) is not its own.
    if next.finished {
        s.state.watched_tasks.clear();
        s.state.pending_events.clear();
    } else if turn_closed.is_some() && super::goal::is_goal(&s.config) {
        s.state.watched_tasks.clear();
    } else {
        let resolver = sh.tasks.lock().expect("tasks").clone();
        if let Some(r) = resolver {
            for t in r.active().await {
                if t.status == "running" && !s.state.watched_tasks.contains(&t.task_id) {
                    s.state.watched_tasks.push(t.task_id);
                }
            }
        }
        // The same tasks read from the run itself: a finish redone after a
        // crash has no resolver that saw the run, but every task a call
        // returned is in its results. A task that already ended is found
        // (and reported once) by the query that follows — unless the model
        // already got its end (e.g. through `agent-session task wait`,
        // which no tool result records).
        let seen = sh.tasks.lock().expect("tasks").clone();
        for task_id in run.noted_tasks() {
            // Sub sessions report through `poll_children`.
            if task_id.starts_with(super::children::SESSION_TASK_PREFIX)
                || seen.as_ref().is_some_and(|r| r.result_seen(&task_id))
            {
                continue;
            }
            if !s.state.watched_tasks.contains(&task_id) {
                s.state.watched_tasks.push(task_id);
            }
        }
    }
    // No Runtime perception is written at the end of a run (no run digest,
    // no task outcome): progress stays in the Task / Goal, Memory material
    // comes from `ctl perceive` only.
    sh.hints.store(&mut s.state);
    s.commit_state(&sh.lease)?; // commit point
    sh.post_lock.lock().expect("post lock").take();
    crate::fault::point("finish_run:after_commit");
    Ok(RunEnded {
        run_id,
        sid,
        prev,
    })
}

/// Close the open Turn with `status` in the commit being prepared: its
/// reply (outbox), its task, the counters and a Goal's Activation. `None`
/// when no Turn is open.
async fn close_open_turn(
    sh: &Arc<Shared>,
    s: &mut Session,
    run_id: &str,
    turn: u64,
    status: TurnStatus,
    next: &Next,
) -> Result<Option<TurnStatus>> {
    let Some(open) = s.state.open_turn.take() else {
        return Ok(None);
    };
    // A delivered final report is the reply: its text, its artifacts as
    // attachments.
    let delivered = next.report.as_ref().filter(|_| next.kind != FinishKind::ProcessDone);
    super::outbound::queue_reply(
        sh,
        s,
        run_id,
        super::outbound::TurnReply {
            turn,
            status,
            answer: delivered.map(|r| r.report.clone()).or_else(|| next.answer.clone()),
            artifacts: delivered
                .map(|r| r.artifacts.clone())
                .unwrap_or_else(|| next.reply_artifacts.clone()),
            workdir: None,
            inputs: open.inputs,
            has_msg: open.has_msg,
            error: next.error.clone(),
            has_placeholder: false,
        },
    )
    .await;
    // The Turn that ends a plan tells where its Todos stand.
    let todos = next
        .finished
        .then(|| super::todos::load(sh))
        .filter(|l| !l.todos.is_empty())
        .map(|l| l.summary().line());
    let task_summary = match (todos, next.answer.as_deref()) {
        (Some(t), Some(a)) => Some(format!("{t}\n{a}")),
        (t, a) => t.or(a.map(str::to_string)),
    };
    super::turn_task::close_turn_task(s, turn, status, task_summary.as_deref(), next.error.as_ref());
    if status == TurnStatus::Completed {
        s.state.turns_completed += 1;
    }
    s.state.turn_stop_requested = false;
    s.state.nudge = Nudge::default();
    // The Activation ends with its Turn, in the same commit.
    Box::pin(super::goal::close_activation(
        sh,
        s,
        super::goal::TurnEnd {
            status,
            needs_input: next.needs_input,
            answer: next.answer.as_deref(),
            report: next.report.as_ref(),
            error: next.goal_error.as_ref().or(next.error.as_ref()),
        },
    ))
    .await?;
    crate::fault::point("goal:after_activation_close");
    *sh.turn_closed.lock().expect("turn closed") = Some(ClosedTurn {
        turn,
        status,
        answer: next.answer.clone(),
    });
    Ok(Some(status))
}

/// After the commit (none of this is redone by reconcile): cleanup of the
/// replaced run and old snapshots, compaction by ratio, statistics,
/// perception records, registry report + notification, and the
/// consolidation of a succeeded self-improve session. The session lock is
/// released before the report.
async fn after_run_end(
    sh: &Arc<Shared>,
    mut s: tokio::sync::MutexGuard<'_, Session>,
    run: &RunHandle,
    next: &Next,
    ended: RunEnded,
) -> Result<()> {
    let RunEnded { run_id, sid, prev } = ended;
    // Cleanup of the replaced run.
    if let Some(p) = prev.filter(|p| p != &run_id && !s.state.references(p)) {
        if let Err(e) = remove_if_safe(sh, &p).await {
            log::warn!("cleanup of previous run {p}: {e}");
        }
    }
    let _ = run.prune(sh.deps.options.keep_snapshots);
    // Compaction by ratio.
    let cfg = s.config.clone();
    let budget = cfg
        .prompt
        .history_budget_tokens
        .unwrap_or(sh.deps.options.history_budget_tokens);
    let ratio = cfg
        .prompt
        .compact_ratio
        .unwrap_or(sh.deps.options.compact_ratio);
    let record = run.record();
    let prefix = run
        .latest_snapshot()
        .ok()
        .flatten()
        .map(|snap| {
            let system: Vec<_> = snap
                .request
                .input
                .into_iter()
                .take_while(|m| m.role == buckyos_api::AiRole::System)
                .collect();
            super::history::estimate(&system)
        })
        .unwrap_or(0);
    let line = HistoryLine::of_window(&cfg, &sh.deps.options, &record.config.limits, prefix).unwrap_or(
        HistoryLine {
            trigger: (f64::from(ratio) * f64::from(budget)) as u32,
            target: budget / 2,
        },
    );
    let summarizer = sh.deps.summarizer.clone().map(|llm| super::history::Summarizer {
        llm,
        model: record.config.summary_model(),
    });
    if let Some(sm) = summarizer {
        if let Err(e) = maybe_compact(&mut s, &sh.lease, Some(&sm), line).await {
            log::warn!("compaction of {sid}: {e}");
        }
    } else {
        log::debug!(
            "opendan.context.compaction.skipped {}",
            json!({
                "session_id": sid,
                "run_id": run_id,
                "phase": "after_run",
                "reason": "no_summarizer",
                "threshold_tokens": line.trigger,
            })
        );
    }
    let usage = next.usage.clone();
    let turns = s.state.turns_completed;
    let _ = s.update_static(&sh.lease, |st| {
        st.runs += 1;
        st.turns = turns;
        if let Some(u) = &usage {
            st.input_tokens += u.input_tokens.unwrap_or(0);
            st.output_tokens += u.output_tokens.unwrap_or(0);
            st.total_tokens += u.total_tokens.unwrap_or(0);
            st.cost += u.reported_cost.unwrap_or(0.0);
        }
    });
    // Registry and notification (catch-up later).
    let status = s.status(sh.lease.epoch());
    drop(s);
    report(sh, status).await;
    if next.finished && !super::goal::is_goal(&cfg) {
        // Nothing hears the sub sessions of a finished session any more:
        // they are stopped with it (its TodoList says so already).
        super::drive::stop_children(sh, next.outcome).await;
    }
    super::share::after_finish(sh, run, next, super::share::Finished { config: cfg, turns });
    super::outbound::flush_outbox(sh).await;
    super::turn_task::flush_turn_tasks(sh).await;
    Ok(())
}

fn one_line(next: &Next) -> String {
    let base = match (next.finished, next.kind) {
        (true, FinishKind::Stopped) => "stopped".to_string(),
        (true, _) => "finished".to_string(),
        (false, FinishKind::Wait) if !next.wait_children.is_empty() => format!(
            "waiting for {} sub session(s)",
            next.wait_children.len()
        ),
        (false, FinishKind::Wait) if next.idle => "waiting".to_string(),
        (false, FinishKind::Wait) => "waiting for input".to_string(),
        (false, FinishKind::Switch) => format!(
            "switching to {}",
            next.next_behavior.clone().unwrap_or_default()
        ),
        (false, k) => k.as_str().to_string(),
    };
    let detail = next
        .answer
        .as_deref()
        .filter(|a| !a.trim().is_empty())
        .or_else(|| next.error.as_ref()?.get("message")?.as_str());
    match detail {
        Some(a) => {
            let first: String = a.trim().lines().next().unwrap_or("").chars().take(160).collect();
            format!("{base}: {first}")
        }
        None => base,
    }
}

fn render_report(s: &Session, answer: &str, next: &Next) -> String {
    let goal = s
        .config
        .session
        .origin
        .as_ref()
        .and_then(|o| o.goal.as_ref())
        .map(|g| {
            format!(
                "- goal: `{}` (revision {}, epoch {} activation {})\n",
                g.goal_id, g.revision, g.epoch, g.activation_seq
            )
        })
        .unwrap_or_default();
    format!(
        "# Report — {}\n\n- session: `{}`\n{goal}- outcome: {}\n- turns: {}\n\n{}\n",
        s.config
            .session
            .objective
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect::<String>(),
        s.sid(),
        next.outcome
            .map(|o| format!("{o:?}").to_lowercase())
            .unwrap_or_else(|| next.kind.as_str().to_string()),
        s.state.turns_completed,
        answer.trim()
    )
}

/// The session's contribution to its artifact (§6.5).
fn register_outputs(
    s: &Session,
    _run: &RunHandle,
    base: Option<String>,
    unflushed: &[WorklogBody],
    report: Option<&ReportSubmission>,
) -> Result<ArtifactVersion> {
    let mut outputs = Vec::new();
    if let Some(report) = report {
        outputs = report
            .artifacts
            .iter()
            // An object by its id, a file the host kept no object of by its stable copy.
            .map(|a| a.obj_id.clone().unwrap_or_else(|| a.reference.clone()))
            .collect();
    } else if let Ok(rd) = std::fs::read_dir(s.dir.path()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with('.') || n == README_FILE {
                continue;
            }
            outputs.push(n);
        }
    }
    outputs.sort();
    let mut side_effects = side_effects_from_worklog(s)?;
    // The run being finished is not in the worklog yet.
    for b in unflushed {
        let calls = match b {
            WorklogBody::Step { actions, .. } => actions,
            WorklogBody::AssistantMessage { tool_calls, .. } => tool_calls,
            _ => continue,
        };
        for a in calls {
            if a.effect != "read_only" {
                side_effects.push(SideEffectRef {
                    call_id: a.call_id.clone(),
                    tool: a.tool.clone(),
                    note: format!("{} cannot be undone by the session", a.tool),
                });
            }
        }
    }
    Ok(ArtifactVersion {
        ver: format!("v-{}", s.sid()),
        session: s.sid().to_string(),
        base,
        state: VersionState::Produced,
        outputs,
        workspace_ref: serde_json::to_value(&s.config.workspace_binding)
            .map_err(|e| crate::error::OpenDanError::Other(e.to_string()))?,
        side_effects,
        updated_at_ms: crate::now_ms(),
    })
}

