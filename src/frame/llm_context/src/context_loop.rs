//! Core LLMContext driver — the "process" object that runs one bounded
//! LLM execution to completion (or to a cooperative yield).
//!
//! Terms: a **Round** is one LLM inference; a behavior **Step** is one
//! decision (with its actions and their results) sedimented as a
//! `StepRecord`, produced by an inner function call loop that may take
//! several Rounds; a **tool iteration** is one completed native tool batch
//! or one behavior step with actions (the unit of
//! `ToolPolicy.max_tool_iterations`). A `run()` call ends with one outcome;
//! the AgentSession, not this loop, decides when its logical Turn is done.
//!
//! Function call loop (traditional AiMessage-accumulating loop):
//! - one LLM inference (Round) per iteration of the loop
//! - if `tool_calls` are produced, policy-gate them, run them through
//!   `ToolManager`, append the assistant tool-call message + tool result
//!   messages to `accumulated`, and loop
//! - terminate with `Done` once the LLM stops requesting tools
//! - terminate with `BudgetExhausted` on token / wallclock / tool iteration
//!   caps
//! - terminate with `Error` on Fatal errors; LLM-correctable errors are
//!   fed back per `ErrorPolicy`
//!
//! Error ownership (see `LLMComputeError::source`):
//! - Provider failures end the run. The adapter has already exhausted its
//!   own tolerance; the waist never re-infers on its own and never feeds
//!   infrastructure errors to the LLM.
//! - Output-protocol violations, tool business failures and policy
//!   rejections are fed back for bounded self-correction.
//! - Runtime failures (checkpoint, tool dispatch) stop further side effects
//!   immediately, keep the results already obtained, and hand the run back
//!   to the runtime with the in-memory snapshot intact.
//!
//! No waiting inside the loop: every tool call returns a terminal
//! observation (work that outlives the call is the runtime's task and the
//! call says so). The calls of one response are dispatched in order, one
//! after the other, each preceded by a checkpoint; a resumed snapshot
//! dispatches the calls without a result again, and the runtime's tool
//! manager decides by call id whether that finds the earlier work.
//!
//! Cooperative yields (see `suspension.rs` for the resume side):
//! - `Interrupted` / `Settled`: the interrupt handle stops the run — at
//!   once (an inference is dropped, a running tool is cancelled or
//!   abandoned) or gracefully (nothing new starts, a cancellable tool is
//!   cancelled, the rest waits a grace period). Every tool call handed to
//!   the `ToolManager` carries a `ToolCallCtx` with those signals and the
//!   wallclock deadline; the waist keeps no other cancel path.
//! - `ContextLimitReached`: at an inference boundary the request about to be
//!   sent is checked against `BudgetSpec` (`context_window.rs`); a
//!   structured provider refusal yields too. Nothing is sent; the scheduler
//!   rewrites the history and resumes. The waist never compresses.
//! While suspended, `run()` refuses to advance.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use buckyos_api::{
    AiContent, AiCost, AiMessage, AiResponse, AiRole, AiToolCall, AiToolResultContent, AiUsage,
};
use serde_json::Value;

use crate::behavior_loop::{
    DecisionVerdict, LLMBehaviorResult, LLMResultParser, StepMeta, StepRecord,
};
use crate::context_window::{estimate_request, ContextLimits};
use crate::deps::{
    resolve_tool_specs, CancelCause, Injection, InjectionPosition, LLMContextDeps,
    LlmInferenceRequest, ToolCallCtx, ToolSpecLite, WorkEvent, MAX_INJECTIONS_PER_BOUNDARY,
};
use crate::error::{CheckpointStage, LLMComputeError, ProviderFailure};
use crate::interrupt::{
    InferenceAbortState, InferenceAbortToken, InferenceAbortTrace, LLMContextInterruptHandle,
};
use crate::observation::{
    Observation, ToolExecRecord, ToolExecStatus, MAX_TOOL_RESULT_IMAGES, OMITTED_IMAGE_TEXT,
};
use crate::outcome::{
    BudgetKind, ContextLimitKind, ContextOutput, ContextRunTrace, LLMContextOutcome, ResumeFill,
};
use crate::request::{ErrorClass, LLMContextRequest, OutputSpec, ToolMode};
use crate::state::{
    ActionStep, LLMContextSnapshot, LLMContextState, Suspension, ToolBatch, SNAPSHOT_FORMAT_VERSION,
};
use crate::suspension::{apply_fill, inner_transcript_of};

pub struct LLMContext {
    request: LLMContextRequest,
    state: LLMContextState,
    deps: LLMContextDeps,
    /// Per-run tool audit, flushed into the final `Done` / `Error` trace.
    tool_trace: Vec<ToolExecRecord>,
    /// Last raw provider response. Carried so we can populate
    /// `Outcome::Done.response`.
    last_response: AiResponse,
    /// Shared abort state (§3.13). `interrupt_handle()` clones it for the
    /// scheduler side; the waist clones a token into every `LlmInferenceRequest`.
    abort: Arc<InferenceAbortState>,
    native_result_parser: Option<Arc<dyn LLMResultParser>>,
    tool_checkpoint_hook: Option<Arc<dyn crate::deps::CheckpointHook>>,
    inner_parent: Option<(LLMContextSnapshot, usize)>,
    /// Wrap-up tools the policy does not offer were reported (once per
    /// instance).
    wrap_up_warned: bool,
}

impl LLMContext {
    pub fn new(request: LLMContextRequest, deps: LLMContextDeps) -> Self {
        // Behavior-mode invariant: parser without renderer is meaningless —
        // the renderer is how sedimented steps become the next inner prompt.
        // Construction failure here would force every caller to handle a
        // Result; instead we panic, mirroring "missing required dep" semantics
        // in the rest of the crate.
        if deps.result_parser.is_some() && deps.step_renderer.is_none() {
            panic!("LLMContext: result_parser requires step_renderer");
        }
        let started = now_ms();
        let state = LLMContextState::from_request(&request, started);
        Self {
            request,
            state,
            deps,
            tool_trace: Vec::new(),
            last_response: AiResponse::default(),
            abort: InferenceAbortState::new(),
            native_result_parser: None,
            tool_checkpoint_hook: None,
            inner_parent: None,
            wrap_up_warned: false,
        }
    }

    /// Hand the scheduler a clonable interrupt handle for this run. Safe to
    /// call before `run()` starts, while it's executing on another task, or
    /// after it returns (the handle just becomes a no-op once the run is
    /// gone). Each `LLMContext` instance has its own abort state — resuming
    /// from a snapshot yields a fresh instance with a fresh handle.
    pub fn interrupt_handle(&self) -> LLMContextInterruptHandle {
        LLMContextInterruptHandle::from_state(self.abort.clone())
    }

    fn is_behavior_mode(&self) -> bool {
        self.deps.result_parser.is_some()
    }

    /// Token to embed in `LlmInferenceRequest`. Cheap to clone.
    fn abort_token(&self) -> InferenceAbortToken {
        InferenceAbortToken::from_state(self.abort.clone())
    }

    /// Resume a context from a snapshot. `fill` must match the snapshot's
    /// suspension (`RewrittenHistory` / `RewrittenSteps` ↔
    /// `ContextLimitReached` in function call / behavior mode,
    /// `ResumeFromMidRun` ↔ not suspended); see `ResumeFill`.
    ///
    /// Everything is validated before the context exists: a mismatched or
    /// malformed fill, an unsupported snapshot version, or a history with
    /// provider tool calls left unanswered (other than the not yet dispatched
    /// rest of a batch) yields `SnapshotCorrupted`. Time spent suspended is
    /// not charged to the wallclock budget. A batch / step continuation
    /// dispatches its calls without a result first.
    pub fn resume(
        snapshot: LLMContextSnapshot,
        fill: ResumeFill,
        deps: LLMContextDeps,
    ) -> Result<Self, LLMComputeError> {
        let LLMContextSnapshot {
            mut request,
            mut state,
        } = snapshot;

        if state.snapshot_version != SNAPSHOT_FORMAT_VERSION {
            return Err(LLMComputeError::SnapshotCorrupted(
                buckyos_api::completed_install::pre_release_data(
                    "LLM context snapshot",
                    format!("format version {}", state.snapshot_version),
                    SNAPSHOT_FORMAT_VERSION,
                ),
            ));
        }
        let behavior = deps.result_parser.is_some();
        apply_fill(&mut request, &mut state, fill, behavior, now_ms())?;

        Ok(Self {
            request,
            state,
            deps,
            tool_trace: Vec::new(),
            last_response: AiResponse::default(),
            // Fresh abort state on resume: the previous handle is no longer
            // associated with this instance; the scheduler is expected to
            // request a new `interrupt_handle()` from the resumed context if
            // it wants to preempt the next inference.
            abort: InferenceAbortState::new(),
            native_result_parser: None,
            tool_checkpoint_hook: None,
            inner_parent: None,
            wrap_up_warned: false,
        })
    }

    pub fn snapshot(&self) -> LLMContextSnapshot {
        let mut state = self.state.clone();
        state.snapshot_version = SNAPSHOT_FORMAT_VERSION;
        LLMContextSnapshot {
            request: self.request.clone(),
            state,
        }
    }

    /// The context-limit yield this context is suspended by, if any.
    pub fn suspension(&self) -> Option<&Suspension> {
        self.state.suspended.as_ref()
    }

    /// Host metadata carried in every snapshot (see `LLMContextState.host`).
    pub fn host_meta(&self) -> Option<&Value> {
        self.state.host.as_ref()
    }

    pub fn set_host_meta(&mut self, host: Option<Value>) {
        self.state.host = host;
    }

    /// Append user messages to the live context (between runs, or from a
    /// [`crate::deps::CheckpointHook`] at an observation boundary).
    ///
    /// - function call mode: appended to `accumulated`;
    /// - behavior mode with a hot step (or, after a `Done`, the last
    ///   sedimented step): merged into that step's `next_user_message` (after
    ///   its default action-result rendering), so the injection stays part of
    ///   the rendered step history;
    /// - behavior mode before the first step: appended to `request.input`.
    ///
    /// Only valid at an inference boundary: while the context is suspended or
    /// a tool batch / step is partly dispatched nothing is placed
    /// (`InjectionPosition::None`), since a message between a tool call and
    /// its result would break the transcript.
    pub fn inject(&mut self, injection: Injection) -> InjectionPosition {
        if self.state.suspended.is_some() || self.state.has_continuation() {
            log::error!(
                "llm_context: inject ignored — the context is suspended or mid-batch; resume it first"
            );
            return InjectionPosition::None;
        }
        let Injection { messages, host } = injection;
        if let Some(h) = host {
            self.state.host = Some(h);
        }
        let messages: Vec<AiMessage> = messages
            .into_iter()
            .filter(|m| !m.content.is_empty())
            .collect();
        if messages.is_empty() {
            return InjectionPosition::None;
        }
        if !self.is_behavior_mode() {
            let at = self.state.accumulated.len();
            self.state.accumulated.extend(messages);
            return InjectionPosition::Accumulated(at);
        }
        let renderer = self.deps.step_renderer.clone();
        let behavior_name = self.request.behavior_name.clone();
        let target = match self.state.last_step.as_mut() {
            Some(step) => Some(step),
            // After a `Done` the hot step was sedimented. Steps of another
            // behavior render as inherited records (without their user
            // message), so only attach to a step of the current behavior.
            None => self
                .state
                .steps
                .last_mut()
                .filter(|s| s.meta.behavior_name == behavior_name),
        };
        match target {
            Some(step) => {
                let mut base = match step.next_user_message.take() {
                    Some(m) => m,
                    None => match &renderer {
                        Some(r) => r.render(step).1,
                        None => AiMessage::text(AiRole::User, String::new()),
                    },
                };
                for m in messages {
                    base.content.extend(m.content);
                }
                step.next_user_message = Some(base);
                InjectionPosition::Step(step.meta.step_index)
            }
            None => {
                let at = self.request.input.len();
                self.request.input.extend(messages.clone());
                // Keep `accumulated` a prefix-extension of `request.input`
                // so the inner transcript detection stays valid.
                if self.state.accumulated.len() >= at
                    && self.state.accumulated[..at] == self.request.input[..at]
                {
                    let tail: Vec<AiMessage> = self.state.accumulated.split_off(at);
                    self.state.accumulated.extend(messages);
                    self.state.accumulated.extend(tail);
                }
                InjectionPosition::RequestInput(at)
            }
        }
    }

    /// Run the checkpoint hook at an inference boundary (applies injections,
    /// re-checkpoints). `Some(outcome)` stops the run.
    async fn run_checkpoint_hook(&mut self) -> Option<LLMContextOutcome> {
        let hook = self.deps.checkpoint_hook.clone()?;
        let mut injections = 0usize;
        loop {
            let snapshot = self.snapshot();
            match hook.before_inference(&snapshot).await {
                Ok(None) => return None,
                Ok(Some(injection)) => {
                    injections += 1;
                    if injections > MAX_INJECTIONS_PER_BOUNDARY {
                        let message = format!(
                            "checkpoint hook injected more than {MAX_INJECTIONS_PER_BOUNDARY} times at one boundary"
                        );
                        return Some(self.finish_error(LLMComputeError::Checkpoint {
                            stage: CheckpointStage::BeforeInference,
                            message,
                        }));
                    }
                    self.inject(injection);
                }
                Err(message) => {
                    self.deps
                        .worklog
                        .emit(WorkEvent::CheckpointFailed {
                            trace_id: self.request.trace.clone(),
                            stage: CheckpointStage::BeforeInference,
                            error: message.clone(),
                        })
                        .await;
                    return Some(self.finish_error(LLMComputeError::Checkpoint {
                        stage: CheckpointStage::BeforeInference,
                        message,
                    }));
                }
            }
        }
    }

    /// Run the loop until an outcome is produced. Dispatches to the Behavior
    /// outer loop when a result parser is configured, otherwise drives the
    /// traditional Agent Loop directly.
    pub async fn run(&mut self) -> LLMContextOutcome {
        self.deps
            .worklog
            .emit(WorkEvent::LLMStarted {
                trace_id: self.request.trace.clone(),
                model: self.request.model_policy.preferred.clone(),
            })
            .await;

        let outcome = if self.state.suspended.is_some() {
            // A suspension only ends through `resume` with a rewritten history.
            self.refuse(
                "run() on a context suspended by ContextLimitReached; resume it with a rewritten history"
                    .to_string(),
            )
        } else if let Err(message) = ContextLimits::of(&self.request) {
            self.refuse(format!("invalid context limits: {message}"))
        } else if self.is_behavior_mode() {
            self.run_behavior().await
        } else {
            self.run_inner().await
        };

        self.deps
            .worklog
            .emit(WorkEvent::LLMFinished {
                trace_id: self.request.trace.clone(),
                ok: matches!(outcome, LLMContextOutcome::Done { .. }),
            })
            .await;

        outcome
    }

    async fn run_inner(&mut self) -> LLMContextOutcome {
        loop {
            // A provider tool batch (just returned, or resumed with calls
            // still without a result) is dispatched before anything else.
            if self.state.tool_batch.is_some() {
                if let Some(outcome) = self.run_tool_batch().await {
                    return outcome;
                }
                continue;
            }

            // A graceful finish requested at an inference boundary: nothing
            // is in flight, the snapshot is already paired.
            if self.abort.is_finishing() && !self.abort.is_aborted() {
                return self.finish_settled();
            }

            if let Some(budget_outcome) = self.check_wallclock_budget() {
                return budget_outcome;
            }

            // 0. Host checkpoint / observation boundary (async, outer
            //    snapshot). Injected messages become part of s0.
            if let Some(outcome) = self.run_checkpoint_hook().await {
                return outcome;
            }

            // 1. Pre-inference snapshot (s0): the state returned verbatim
            // when the inference is preempted (§3.13). Cheap to construct.
            let snapshot_before_inference = self.snapshot();
            let abort_requested_at_ms = if self.abort.is_aborted() {
                Some(now_ms())
            } else {
                None
            };

            // If the scheduler has already requested interrupt before this
            // inference started, short-circuit without burning one.
            if let Some(requested_at) = abort_requested_at_ms {
                return self.finish_interrupted(
                    snapshot_before_inference,
                    requested_at,
                    /*provider_cancel_supported=*/ true,
                    /*provider_task_ref=*/ None,
                );
            }

            let plain_text = self.accepts_text().await;
            let infer_req = self.build_inference_request(plain_text);

            // A request known not to fit is never sent. Checked after the
            // hooks, so a failed checkpoint is never masked by the yield.
            if let Some(limits) = ContextLimits::of(&self.request)
                .ok()
                .filter(ContextLimits::is_active)
            {
                let estimated = estimate_request(self.deps.tokenizer.as_ref(), &infer_req);
                if let Some(which) = limits.check(estimated) {
                    let history = self.state.accumulated.clone();
                    return self.suspend_context_limit(which, Some(estimated), history);
                }
            }

            let abort_token = infer_req.abort.clone();

            // Race the inference future against the abort signal. Even if the
            // provider adapter ignores `req.abort` and blocks, the
            // `cancelled().await` branch lets the waist drop the inference
            // future and release the scheduler thread immediately.
            let infer_future = self.deps.llm.infer(infer_req);
            let response = tokio::select! {
                biased;
                _ = abort_token.cancelled() => {
                    let requested_at = now_ms();
                    return self.finish_interrupted(
                        snapshot_before_inference,
                        requested_at,
                        /*provider_cancel_supported=*/ true,
                        /*provider_task_ref=*/ None,
                    );
                }
                result = infer_future => match result {
                    Ok(resp) => resp,
                    Err(err) => {
                        // Provider may have observed the abort and surfaced
                        // it as `Cancelled` — that path also funnels into
                        // Interrupted, *not* through ErrorPolicy.
                        if self.abort.is_aborted() {
                            let requested_at = now_ms();
                            return self.finish_interrupted(
                                snapshot_before_inference,
                                requested_at,
                                /*provider_cancel_supported=*/ true,
                                /*provider_task_ref=*/ None,
                            );
                        }
                        self.deps
                            .worklog
                            .emit(WorkEvent::LLMInferenceFailed {
                                trace_id: self.request.trace.clone(),
                                error: err.to_string(),
                            })
                            .await;
                        // A structured context-length refusal is a yield,
                        // not a failure: the history must be rewritten.
                        if matches!(
                            err,
                            LLMComputeError::Provider {
                                failure: ProviderFailure::ContextLimit,
                                ..
                            }
                        ) {
                            let history = self.state.accumulated.clone();
                            return self.suspend_context_limit(
                                ContextLimitKind::ProviderRefused,
                                None,
                                history,
                            );
                        }
                        // Whatever the adapter returned, the LLM cannot fix
                        // an inference that never produced a response. The
                        // adapter's tolerance is exhausted; the scheduler
                        // decides whether to run again.
                        return self.finish_error(err);
                    }
                }
            };

            if let Err(err) = response.validate() {
                return self.finish_error(LLMComputeError::Internal(format!(
                    "invalid LLM response: {err}"
                )));
            }

            self.account_response(&response);
            self.last_response = response.clone();

            if let Some(budget_outcome) = self.check_token_budget(&response) {
                return budget_outcome;
            }

            let tool_calls = response.message.tool_calls();
            let assistant_text = response.message.text_content();

            if tool_calls.is_empty() && assistant_text.trim().is_empty() {
                if let Some(reason) = response.finish_reason.as_deref().filter(|reason| {
                    matches!(*reason, "max_output_tokens" | "length" | "max_tokens")
                }) {
                    let usage = response.usage.clone().unwrap_or_default();
                    let error = format!(
                        "the reply ended at the output limit ({reason}) before any answer or tool call (output_tokens={}, reasoning_tokens={})",
                        usage.output_tokens.map_or("-".into(), |n| n.to_string()),
                        usage.reasoning_tokens.map_or("-".into(), |n| n.to_string()),
                    );
                    self.deps
                        .worklog
                        .emit(WorkEvent::OutputParseFailed {
                            trace_id: self.request.trace.clone(),
                            error: error.clone(),
                        })
                        .await;
                    self.state.accumulated.push(AiMessage::text(
                        AiRole::User,
                        "Your last reply used up the output token limit while still reasoning, so it has no answer and no tool call. Think briefly, then answer or make the next tool call.",
                    ));
                    if let Some(outcome) =
                        self.bump_consecutive_errors(LLMComputeError::OutputParse(error))
                    {
                        return outcome;
                    }
                    continue;
                }
            }

            if !tool_calls.is_empty() {
                if let Some(parser) = self.native_result_parser.as_ref() {
                    let parsed = parser.parse(&response).and_then(|result| {
                        result.validate()?;
                        Ok(result)
                    });
                    let validation = match parsed {
                        Ok(result) => self.accept_native_report(result).await,
                        Err(message) => Err(message),
                    };
                    if let Err(message) = validation {
                        self.reject_tool_batch(&response.message, &tool_calls, &message);
                        self.deps
                            .worklog
                            .emit(WorkEvent::OutputParseFailed {
                                trace_id: self.request.trace.clone(),
                                error: message.clone(),
                            })
                            .await;
                        if let Some(outcome) =
                            self.bump_consecutive_errors(LLMComputeError::OutputParse(message))
                        {
                            return outcome;
                        }
                        continue;
                    }
                }
            }

            // 2. No tool calls ⇒ finish (or self-correct a strict JSON output)
            if tool_calls.is_empty() || self.request.tool_policy.mode == ToolMode::None {
                match self.finish_done(response).await {
                    Some(outcome) => return outcome,
                    None => continue,
                }
            }

            // 3. Tool loop bookkeeping: this batch needs a tool iteration,
            //    unless it is a wrap-up batch (see `admits_wrap_up`).
            if self.state.tool_iterations_left == 0
                && !self.admits_wrap_up(tool_calls.iter().map(|call| call.name.as_str()))
            {
                return LLMContextOutcome::BudgetExhausted {
                    which: BudgetKind::ToolIterations,
                    partial: Some(ContextOutput::Text {
                        content: assistant_text.clone(),
                    }),
                    usage: self.state.usage.clone(),
                };
            }

            if tool_calls.len() as u32 > self.request.tool_policy.max_calls_per_round {
                let reason = format!(
                    "tool calls {} exceed max_calls_per_round {}",
                    tool_calls.len(),
                    self.request.tool_policy.max_calls_per_round
                );
                self.reject_tool_batch(&response.message, &tool_calls, &reason);
                if let Some(outcome) = self
                    .handle_error(LLMComputeError::PolicyRejected(reason).into())
                    .await
                {
                    return outcome;
                }
                continue;
            }

            // 4. Policy gate. A rejection is answered on every call of the
            // batch so the transcript stays paired, then fed back.
            let gated = match self
                .deps
                .policy
                .gate_tool_calls(&self.request, tool_calls.clone())
                .await
            {
                Ok(calls) => calls,
                Err(msg) => {
                    self.reject_tool_batch(
                        &response.message,
                        &tool_calls,
                        &format!("policy rejected: {msg}"),
                    );
                    if let Some(outcome) = self
                        .handle_error(LLMComputeError::PolicyRejected(msg).into())
                        .await
                    {
                        return outcome;
                    }
                    continue;
                }
            };

            // 5. Push the provider's assistant message into history exactly
            // as returned so content block order and non-text blocks survive,
            // then dispatch the batch at the top of the loop. A wrap-up batch
            // is counted here; its completion charges no iteration.
            if self.state.tool_iterations_left == 0 {
                self.state.wrap_up_rounds_used += 1;
            }
            self.state.accumulated.push(response.message.clone());
            self.state.tool_batch = Some(ToolBatch {
                remaining: gated,
                batch_error: None,
            });
        }
    }

    async fn accept_native_report(&mut self, mut result: LLMBehaviorResult) -> Result<(), String> {
        if result.self_report.is_none() || self.inner_parent.is_none() {
            return Ok(());
        }
        let snapshot = self.tool_checkpoint_snapshot();
        if let Some(hook) = &self.tool_checkpoint_hook {
            hook.validate_report(&snapshot, &result, snapshot.state.next_step_index)
                .await?;
        }
        result.do_actions.clear();
        result.next_behavior = None;
        let mut step = StepRecord::from_result(result);
        step.meta = StepMeta {
            behavior_name: snapshot.request.behavior_name.clone(),
            step_index: snapshot.state.next_step_index,
            started_at_ms: now_ms(),
            ended_at_ms: Some(now_ms()),
            ..Default::default()
        };
        let parent = &mut self.inner_parent.as_mut().unwrap().0;
        parent.state.next_step_index = parent.state.next_step_index.saturating_add(1);
        parent.state.last_report = step.self_report.clone();
        parent.state.report_end = false;
        if let Some(previous) = parent.state.last_step.take() {
            parent.state.steps.push(previous);
        }
        let chars = step
            .self_report
            .as_deref()
            .unwrap_or_default()
            .chars()
            .count();
        parent.state.steps.push(step);
        self.deps
            .worklog
            .emit(WorkEvent::SelfReportSet {
                trace_id: self.request.trace.clone(),
                chars,
            })
            .await;
        Ok(())
    }

    fn tool_checkpoint_snapshot(&self) -> LLMContextSnapshot {
        match &self.inner_parent {
            Some((parent, prefix_len)) => {
                let mut outer = parent.clone();
                outer.state.accumulated.truncate(outer.request.input.len());
                outer
                    .state
                    .accumulated
                    .extend(self.state.accumulated.iter().skip(*prefix_len).cloned());
                outer.state.tool_batch = self.state.tool_batch.clone();
                outer.state.usage = self.state.usage.clone();
                outer.state.consecutive_errors = self.state.consecutive_errors;
                outer.state.tool_iterations_left = self.state.tool_iterations_left;
                outer.state.wrap_up_rounds_used = self.state.wrap_up_rounds_used;
                outer
            }
            None => self.snapshot(),
        }
    }

    async fn checkpoint_before_tool_call(&mut self) -> Option<LLMContextOutcome> {
        let hook = self
            .tool_checkpoint_hook
            .as_ref()
            .or(self.deps.checkpoint_hook.as_ref())?;
        let snapshot = self.tool_checkpoint_snapshot();
        match hook.before_tool_call(&snapshot).await {
            Ok(()) => None,
            Err(message) => Some(self.finish_error(LLMComputeError::Checkpoint {
                stage: CheckpointStage::BeforeToolCall,
                message,
            })),
        }
    }

    /// Dispatch `state.tool_batch` serially, in the order the provider
    /// returned the calls, each after a checkpoint. Business errors do not
    /// stop the batch — the LLM sees every result and corrects the batch as
    /// a whole. Infrastructure failures stop dispatch immediately; the calls
    /// that never ran are answered as `Unresolved` so the transcript and the
    /// trace both show what happened. `None` once the batch completed and
    /// its tool iteration was charged.
    async fn run_tool_batch(&mut self) -> Option<LLMContextOutcome> {
        loop {
            // Finishing: the calls not started yet are paired as cancelled
            // and the run settles. An interrupt is handled by the next call
            // (its ctx fires at once).
            if self.abort.is_finishing() && !self.abort.is_aborted() {
                let rest = self.take_batch_rest();
                self.cancel_tool_batch(&rest, FINISHING_SKIP_REASON);
                return Some(self.finish_settled());
            }
            if self
                .state
                .tool_batch
                .as_ref()
                .is_some_and(|batch| !batch.remaining.is_empty())
            {
                if let Some(outcome) = self.checkpoint_before_tool_call().await {
                    return Some(outcome);
                }
            }
            let call = match self.state.tool_batch.as_mut() {
                Some(batch) if !batch.remaining.is_empty() => batch.remaining.remove(0),
                _ => break,
            };
            let started = now_ms();
            self.deps
                .worklog
                .emit(WorkEvent::ToolCallPlanned {
                    trace_id: self.request.trace.clone(),
                    tool: call.name.clone(),
                    call_id: call.call_id.clone(),
                    args: call.args.clone(),
                })
                .await;

            let ctx = self.tool_call_ctx();
            let dispatched = self.dispatch_tool(call.clone(), ctx.clone()).await;
            let duration_ms = now_ms().saturating_sub(started);

            let observation = match dispatched {
                Ok(observation) => observation,
                Err(dispatch) => {
                    self.deps
                        .worklog
                        .emit(WorkEvent::ToolDispatchFailed {
                            trace_id: self.request.trace.clone(),
                            tool: call.name.clone(),
                            call_id: call.call_id.clone(),
                            message: dispatch.message.clone(),
                            effect_unknown: dispatch.effect_unknown,
                        })
                        .await;
                    let status = if dispatch.effect_unknown {
                        ToolExecStatus::Unknown
                    } else {
                        ToolExecStatus::NotExecuted
                    };
                    self.record_tool(&call, status, duration_ms, Some(dispatch.message.clone()));
                    let unresolved = Observation::Unresolved {
                        call_id: call.call_id.clone(),
                        reason: dispatch.message.clone(),
                        effect_unknown: dispatch.effect_unknown,
                    };
                    self.state
                        .accumulated
                        .push(tool_observation_message(&call.call_id, &unresolved));
                    let rest = self.take_batch_rest();
                    self.abort_tool_batch(
                        &rest,
                        "not executed: dispatch of an earlier call in this batch failed",
                    );
                    return Some(self.finish_error(LLMComputeError::ToolRuntime {
                        tool: call.name.clone(),
                        call_id: call.call_id.clone(),
                        message: dispatch.message,
                        effect_unknown: dispatch.effect_unknown,
                    }));
                }
            };

            match &observation {
                Observation::Success { images, .. } => {
                    self.state
                        .accumulated
                        .push(tool_observation_message(&call.call_id, &observation));
                    if !images.is_empty() {
                        omit_older_tool_images(&mut self.state.accumulated, MAX_TOOL_RESULT_IMAGES);
                    }
                    self.record_tool(&call, ToolExecStatus::Succeeded, duration_ms, None);
                    self.deps
                        .worklog
                        .emit(WorkEvent::ToolCallFinished {
                            trace_id: self.request.trace.clone(),
                            tool: call.name.clone(),
                            call_id: call.call_id.clone(),
                            ok: true,
                            duration_ms,
                        })
                        .await;
                }
                Observation::Error { message, .. } => {
                    self.state
                        .accumulated
                        .push(tool_observation_message(&call.call_id, &observation));
                    self.record_tool(
                        &call,
                        ToolExecStatus::Failed,
                        duration_ms,
                        Some(message.clone()),
                    );
                    self.deps
                        .worklog
                        .emit(WorkEvent::ToolCallFailed {
                            trace_id: self.request.trace.clone(),
                            tool: call.name.clone(),
                            call_id: call.call_id.clone(),
                            message: message.clone(),
                        })
                        .await;
                    if let Some(batch) = self.state.tool_batch.as_mut() {
                        if batch.batch_error.is_none() {
                            batch.batch_error = Some(LLMComputeError::ToolFailed {
                                tool: call.name.clone(),
                                call_id: call.call_id.clone(),
                                message: message.clone(),
                            });
                        }
                    }
                }
                Observation::Cancelled { reason, .. } => {
                    let Some(cause) = ctx.cause() else {
                        let message =
                            "tool returned Cancelled inline without an interrupt, finish or deadline";
                        let rest = self.take_batch_rest();
                        self.abort_started_call(&call, &rest, message, duration_ms);
                        return Some(
                            self.finish_error(LLMComputeError::Internal(message.to_string())),
                        );
                    };
                    self.state
                        .accumulated
                        .push(tool_observation_message(&call.call_id, &observation));
                    self.record_tool(
                        &call,
                        ToolExecStatus::Cancelled,
                        duration_ms,
                        Some(reason.clone()),
                    );
                    let rest = self.take_batch_rest();
                    return Some(self.stop_after_cancel(cause, |this| match cause {
                        CancelCause::Finishing => {
                            this.cancel_tool_batch(&rest, FINISHING_SKIP_REASON)
                        }
                        _ => this.abort_tool_batch(&rest, INTERRUPTED_SKIP_REASON),
                    }));
                }
                Observation::Unresolved {
                    reason,
                    effect_unknown,
                    ..
                } => {
                    // The manager could not tell what became of an earlier
                    // dispatch of this call (resume) and did not run it
                    // again. Not an error the model has to correct.
                    self.state
                        .accumulated
                        .push(tool_observation_message(&call.call_id, &observation));
                    let status = if *effect_unknown {
                        ToolExecStatus::Unknown
                    } else {
                        ToolExecStatus::NotExecuted
                    };
                    self.record_tool(&call, status, duration_ms, Some(reason.clone()));
                }
            }
        }

        // The batch is complete: one tool iteration (none for a wrap-up
        // batch, dispatched at 0), one error count at most, whatever the
        // number of failed calls.
        let batch = self.state.tool_batch.take().unwrap_or_default();
        match batch.batch_error {
            Some(err) => {
                if let Some(outcome) = self.bump_consecutive_errors(err) {
                    return Some(outcome);
                }
            }
            None => self.state.consecutive_errors = 0,
        }
        self.state.tool_iterations_left = self.state.tool_iterations_left.saturating_sub(1);
        None
    }

    /// End the batch in progress, returning its undispatched calls.
    fn take_batch_rest(&mut self) -> Vec<AiToolCall> {
        self.state
            .tool_batch
            .take()
            .map(|b| b.remaining)
            .unwrap_or_default()
    }

    /// Context handed to every tool call: the shared interrupt / finish
    /// state and the absolute wallclock deadline of this run.
    fn tool_call_ctx(&self) -> ToolCallCtx {
        ToolCallCtx {
            abort: self.abort_token(),
            deadline_ms: self
                .request
                .budget
                .max_wallclock_ms
                .map(|m| self.state.started_at_ms.saturating_add(m)),
            wrap_up: self.state.tool_iterations_left == 0
                && !self.request.tool_policy.wrap_up_tools.is_empty(),
        }
    }

    /// Dispatch one call. A graceful finish requested while the tool runs
    /// is escalated to an interrupt once `finish_grace_ms` passed without
    /// the tool returning (a tool that cannot cancel its work is then
    /// abandoned by its manager).
    async fn dispatch_tool(
        &self,
        call: AiToolCall,
        ctx: ToolCallCtx,
    ) -> Result<Observation, crate::deps::ToolDispatchError> {
        let tools = self.deps.tools.clone();
        let abort = self.abort.clone();
        let grace = std::time::Duration::from_millis(self.request.tool_policy.finish_grace_ms);
        let escalate = async move {
            abort.stopping().await;
            if !abort.is_aborted() {
                tokio::time::sleep(grace).await;
                if !abort.is_aborted() {
                    abort.set("graceful finish: the running tool did not stop in time".into());
                }
            }
            std::future::pending::<()>().await
        };
        tokio::select! {
            result = tools.call_tool(call, ctx) => result,
            _ = escalate => unreachable!("escalation never completes"),
        }
    }

    /// After a legitimate inline `Cancelled`: pair the rest of the batch /
    /// step (`pair_rest`) and end the run according to `cause`.
    fn stop_after_cancel(
        &mut self,
        cause: CancelCause,
        pair_rest: impl FnOnce(&mut Self),
    ) -> LLMContextOutcome {
        pair_rest(self);
        match cause {
            CancelCause::Interrupted => self.finish_interrupted_after_tool(),
            CancelCause::Deadline => LLMContextOutcome::BudgetExhausted {
                which: BudgetKind::Wallclock,
                partial: None,
                usage: self.state.usage.clone(),
            },
            CancelCause::Finishing => self.finish_settled(),
        }
    }

    /// `Interrupted` after a tool call was cancelled: the snapshot already
    /// pairs the cancelled call, nothing re-runs on resume.
    fn finish_interrupted_after_tool(&mut self) -> LLMContextOutcome {
        let now = now_ms();
        let reason = self
            .abort
            .reason()
            .unwrap_or_else(|| "interrupted".to_string());
        let _ = self.take_trace();
        LLMContextOutcome::Interrupted {
            reason: reason.clone(),
            usage: self.state.usage.clone(),
            snapshot: self.snapshot(),
            abort: InferenceAbortTrace {
                reason,
                requested_at_ms: now,
                observed_at_ms: now,
                provider_cancel_supported: true,
                provider_task_ref: None,
            },
        }
    }

    /// `Settled` (graceful finish): every call is paired, nothing in flight.
    fn finish_settled(&mut self) -> LLMContextOutcome {
        let reason = self
            .abort
            .reason()
            .unwrap_or_else(|| "finished".to_string());
        let trace = self.take_trace();
        LLMContextOutcome::Settled {
            reason,
            usage: self.state.usage.clone(),
            snapshot: self.snapshot(),
            trace,
        }
    }

    /// Answer every call in `remaining` with `Cancelled { effect_unknown:
    /// false }` (graceful finish: never started) and record it as
    /// `NotExecuted`.
    fn cancel_tool_batch(&mut self, remaining: &[AiToolCall], reason: &str) {
        for call in remaining {
            self.record_tool(
                call,
                ToolExecStatus::NotExecuted,
                0,
                Some(reason.to_string()),
            );
            let cancelled = Observation::Cancelled {
                call_id: call.call_id.clone(),
                reason: reason.to_string(),
                effect_unknown: false,
            };
            self.state
                .accumulated
                .push(tool_observation_message(&call.call_id, &cancelled));
        }
    }

    /// Suspend with `ContextLimitReached` at an inference boundary (the
    /// state is the pre-inference one). `history` is what the scheduler may
    /// rewrite (see the outcome).
    fn suspend_context_limit(
        &mut self,
        which: ContextLimitKind,
        estimated_tokens: Option<u64>,
        history: Vec<AiMessage>,
    ) -> LLMContextOutcome {
        if log::log_enabled!(log::Level::Info) {
            let limits = ContextLimits::of(&self.request).ok();
            log::info!(
                "llm_context.context_limit {}",
                serde_json::json!({
                    "owner": self.request.owner,
                    "trace_id": self.request.trace,
                    "model": self.request.model_policy.preferred,
                    "reason": which,
                    "estimated_input_tokens": estimated_tokens,
                    "yield_threshold_tokens": limits.and_then(|limits| limits.threshold),
                    "context_window_tokens": limits.and_then(|limits| limits.window),
                    "completion_reserve_tokens": limits.map(|limits| limits.reserve),
                })
            );
        }
        self.state.suspended = Some(Suspension {
            which,
            estimated_tokens,
            at_ms: now_ms(),
        });
        let trace = self.take_trace();
        LLMContextOutcome::ContextLimitReached {
            which,
            usage: self.state.usage.clone(),
            accumulated: history,
            snapshot: self.snapshot(),
            deadline_ms: None,
            trace,
        }
    }

    /// `Error` outcome for a `run()` that must not start; leaves the state
    /// (including the ids of the trace) untouched.
    fn refuse(&self, message: String) -> LLMContextOutcome {
        LLMContextOutcome::Error {
            error: LLMComputeError::Internal(message),
            usage: self.state.usage.clone(),
            trace: ContextRunTrace::default(),
        }
    }

    fn record_tool(
        &mut self,
        call: &AiToolCall,
        status: ToolExecStatus,
        duration_ms: u64,
        error: Option<String>,
    ) {
        self.tool_trace.push(ToolExecRecord {
            tool_name: call.name.clone(),
            call_id: call.call_id.clone(),
            status,
            duration_ms,
            error,
        });
    }

    /// Answer every call in `remaining` with `Unresolved { effect_unknown:
    /// false }` and record it as `NotExecuted`, keeping the transcript paired
    /// after a batch is cut short.
    fn abort_tool_batch(&mut self, remaining: &[AiToolCall], reason: &str) {
        for call in remaining {
            self.record_tool(
                call,
                ToolExecStatus::NotExecuted,
                0,
                Some(reason.to_string()),
            );
            let unresolved = Observation::Unresolved {
                call_id: call.call_id.clone(),
                reason: reason.to_string(),
                effect_unknown: false,
            };
            self.state
                .accumulated
                .push(tool_observation_message(&call.call_id, &unresolved));
        }
    }

    /// `call` started but the adapter broke the observation contract: mark
    /// its effect unknown and abort `rest` of the batch.
    fn abort_started_call(
        &mut self,
        call: &AiToolCall,
        rest: &[AiToolCall],
        message: &str,
        duration_ms: u64,
    ) {
        self.record_tool(
            call,
            ToolExecStatus::Unknown,
            duration_ms,
            Some(message.to_string()),
        );
        let unresolved = Observation::Unresolved {
            call_id: call.call_id.clone(),
            reason: message.to_string(),
            effect_unknown: true,
        };
        self.state
            .accumulated
            .push(tool_observation_message(&call.call_id, &unresolved));
        self.abort_tool_batch(
            rest,
            "not executed: an earlier call in this batch broke the observation contract",
        );
    }

    /// Push the assistant message that requested `calls` and answer each
    /// call with an error observation carrying `reason`, so the next
    /// inference sees a paired transcript and can correct the batch.
    fn reject_tool_batch(&mut self, message: &AiMessage, calls: &[AiToolCall], reason: &str) {
        self.state.accumulated.push(message.clone());
        for call in calls {
            self.record_tool(
                call,
                ToolExecStatus::NotExecuted,
                0,
                Some(reason.to_string()),
            );
            let rejected = Observation::Error {
                call_id: call.call_id.clone(),
                message: reason.to_string(),
                host: None,
            };
            self.state
                .accumulated
                .push(tool_observation_message(&call.call_id, &rejected));
        }
    }

    /// The run has a reply contract and its host takes a plain text now.
    async fn accepts_text(&self) -> bool {
        let contract = matches!(
            self.request.output,
            OutputSpec::Json { max_repairs: Some(_), .. }
        );
        match &self.deps.output_validator {
            Some(v) if contract => v.accepts_text().await,
            _ => false,
        }
    }

    fn build_inference_request(&mut self, plain_text: bool) -> LlmInferenceRequest {
        let mut tool_specs =
            resolve_tool_specs(&self.request.tool_policy, self.deps.tools.as_ref());
        let native = self.request.tool_policy.mode != ToolMode::None;
        let allow_tool_calls = if self.in_wrap_up() {
            let wrap_up = &self.request.tool_policy.wrap_up_tools;
            tool_specs.retain(|spec| wrap_up.contains(&spec.name));
            self.note_wrap_up(&tool_specs);
            native && !tool_specs.is_empty()
        } else {
            native && self.state.tool_iterations_left > 0
        };

        let (force_json, json_schema) = match &self.request.output {
            OutputSpec::Text => (false, None),
            OutputSpec::Json { .. } if plain_text => (false, None),
            OutputSpec::Json { schema, .. } => (true, schema.clone()),
        };

        LlmInferenceRequest {
            trace_id: self.request.trace.clone(),
            messages: self.state.accumulated.clone(),
            model_alias: self.request.model_policy.preferred.clone(),
            fallbacks: self.request.model_policy.fallbacks.clone(),
            temperature: self.request.model_policy.temperature,
            max_completion_tokens: self.request.model_policy.max_completion_tokens,
            force_json,
            json_schema,
            provider_options: self.request.model_policy.provider_options.clone(),
            disable_capabilities: self.request.tool_policy.disable_capabilities.clone(),
            tool_specs,
            allow_tool_calls,
            route_group: None,
            abort: self.abort_token(),
        }
    }

    /// Wrap-up mode (`ToolPolicy.wrap_up_tools`): the tool iterations are
    /// used up, but wrap-up batches are left.
    fn in_wrap_up(&self) -> bool {
        let policy = &self.request.tool_policy;
        self.state.tool_iterations_left == 0
            && !policy.wrap_up_tools.is_empty()
            && self.state.wrap_up_rounds_used < policy.wrap_up_rounds
    }

    /// A batch (native calls or behavior actions) named `names` may run
    /// without a tool iteration: wrap-up mode, wrap-up tools only. The
    /// policy gate still applies.
    fn admits_wrap_up<'a>(&self, mut names: impl Iterator<Item = &'a str>) -> bool {
        let wrap_up = &self.request.tool_policy.wrap_up_tools;
        self.in_wrap_up() && names.all(|name| wrap_up.iter().any(|w| w == name))
    }

    /// Log a wrap-up inference (`offered`: the native specs it advertises);
    /// wrap-up tools the policy offers neither as a native tool nor as a
    /// behavior action are reported once.
    fn note_wrap_up(&mut self, offered: &[ToolSpecLite]) {
        let policy = &self.request.tool_policy;
        log::info!(
            "llm_context.budget.wrap_up {}",
            serde_json::json!({
                "owner": self.request.owner,
                "trace_id": self.request.trace,
                "wrap_up_tools": policy.wrap_up_tools,
                "offered": offered.iter().map(|spec| spec.name.as_str()).collect::<Vec<_>>(),
                "left_rounds": policy.wrap_up_rounds.saturating_sub(self.state.wrap_up_rounds_used),
            })
        );
        if self.wrap_up_warned {
            return;
        }
        self.wrap_up_warned = true;
        let behavior = self.native_result_parser.is_some() || self.is_behavior_mode();
        let as_action = |name: &String| {
            behavior
                && match policy.action_mode {
                    ToolMode::All => true,
                    ToolMode::Whitelist => policy.action_whitelist.contains(name),
                    ToolMode::None => false,
                }
        };
        let ignored: Vec<&String> = policy
            .wrap_up_tools
            .iter()
            .filter(|name| !offered.iter().any(|spec| &spec.name == *name) && !as_action(name))
            .collect();
        if !ignored.is_empty() {
            log::warn!(
                "llm_context.budget.wrap_up: {ignored:?} not offered by the tool policy, ignored (trace {:?})",
                self.request.trace
            );
        }
    }

    fn account_response(&mut self, response: &AiResponse) {
        if let Some(usage) = &response.usage {
            self.state.usage = merge_usage(&self.state.usage, usage);
        }
    }

    fn check_wallclock_budget(&self) -> Option<LLMContextOutcome> {
        let max = self.request.budget.max_wallclock_ms?;
        let elapsed = now_ms().saturating_sub(self.state.started_at_ms);
        if elapsed > max {
            return Some(LLMContextOutcome::BudgetExhausted {
                which: BudgetKind::Wallclock,
                partial: None,
                usage: self.state.usage.clone(),
            });
        }
        None
    }

    fn check_token_budget(&self, _response: &AiResponse) -> Option<LLMContextOutcome> {
        let max = self.request.budget.max_total_tokens?;
        let total = self.state.usage.total_tokens.unwrap_or(0);
        if total > max as u64 {
            return Some(LLMContextOutcome::BudgetExhausted {
                which: BudgetKind::Tokens,
                partial: None,
                usage: self.state.usage.clone(),
            });
        }
        None
    }

    /// Build an `Outcome::Interrupted` from the pre-inference snapshot. The
    /// snapshot is `s0` (state *before* the aborted inference), so resume via
    /// `ResumeFill::ResumeFromMidRun` will retry that inference instead of
    /// continuing from half-generated content. `usage` is taken from the
    /// snapshot too — anything spent within this run already shows up there.
    fn finish_interrupted(
        &self,
        snapshot: LLMContextSnapshot,
        requested_at_ms: u64,
        provider_cancel_supported: bool,
        provider_task_ref: Option<String>,
    ) -> LLMContextOutcome {
        let observed_at_ms = now_ms();
        let reason = self
            .abort
            .reason()
            .unwrap_or_else(|| "interrupted".to_string());
        let usage = snapshot.state.usage.clone();
        let trace = InferenceAbortTrace {
            reason: reason.clone(),
            requested_at_ms,
            observed_at_ms,
            provider_cancel_supported,
            provider_task_ref,
        };
        LLMContextOutcome::Interrupted {
            reason,
            usage,
            snapshot,
            abort: trace,
        }
    }

    fn take_trace(&mut self) -> ContextRunTrace {
        ContextRunTrace {
            trace_id: self.request.trace.clone().unwrap_or_default(),
            latency_ms: now_ms().saturating_sub(self.state.started_at_ms),
            tool_trace: std::mem::take(&mut self.tool_trace),
        }
    }

    /// Terminal `Error` outcome carrying the audit trace of this run.
    fn finish_error(&mut self, error: LLMComputeError) -> LLMContextOutcome {
        LLMContextOutcome::Error {
            error,
            usage: self.state.usage.clone(),
            trace: self.take_trace(),
        }
    }

    /// Returns `None` when a strict JSON output failed to parse and the loop
    /// should run another inference with the diagnostic fed back.
    async fn finish_done(&mut self, response: AiResponse) -> Option<LLMContextOutcome> {
        let text = response.message.text_content();
        let output = match &self.request.output {
            OutputSpec::Text => ContextOutput::Text {
                content: text.clone(),
            },
            OutputSpec::Json {
                schema,
                max_repairs: Some(max),
                ..
            } => {
                let (schema, max) = (schema.clone(), *max);
                let plain_text = self.accepts_text().await
                    && Self::parse_reply(&text, schema.as_ref()).is_err();
                match self.check_reply(&text, schema.as_ref()).await {
                    Ok(value) => {
                        self.state.output_repairs = 0;
                        ContextOutput::Json { content: value }
                    }
                    Err(_) if plain_text => {
                        self.state.output_repairs = 0;
                        ContextOutput::Text {
                            content: text.clone(),
                        }
                    }
                    Err(error) => {
                        self.deps
                            .worklog
                            .emit(WorkEvent::OutputParseFailed {
                                trace_id: self.request.trace.clone(),
                                error: error.clone(),
                            })
                            .await;
                        if self.state.output_repairs < max {
                            // One more inference with the reason fed back;
                            // the failed reply stays in the transcript.
                            self.state.output_repairs += 1;
                            self.state.accumulated.push(response.message.clone());
                            let mut correction = repair_message(&error, schema.as_ref());
                            if let Some(v) = &self.deps.output_validator {
                                if let Some(hint) = v.repair_hint().await {
                                    correction.push('\n');
                                    correction.push_str(&hint);
                                }
                            }
                            self.state
                                .accumulated
                                .push(AiMessage::text(AiRole::User, correction));
                            return None;
                        }
                        ContextOutput::Invalid {
                            content: text.clone(),
                            error,
                        }
                    }
                }
            }
            OutputSpec::Json { strict, .. } => match serde_json::from_str::<Value>(&text) {
                Ok(value) => ContextOutput::Json { content: value },
                Err(err) => {
                    if *strict {
                        self.deps
                            .worklog
                            .emit(WorkEvent::OutputParseFailed {
                                trace_id: self.request.trace.clone(),
                                error: err.to_string(),
                            })
                            .await;
                        // Keep the failed output in the transcript and add
                        // an actionable diagnostic; bounded by ErrorPolicy.
                        self.state.accumulated.push(response.message.clone());
                        self.state.accumulated.push(AiMessage::text(
                            AiRole::User,
                            format!(
                                "error: llm output parse failed: {err}\nReply again with exactly one valid JSON value and nothing else."
                            ),
                        ));
                        return self.bump_consecutive_errors(LLMComputeError::OutputParse(
                            err.to_string(),
                        ));
                    }
                    // Non-strict: pass the raw text through so the caller can
                    // recover. We still wrap it in `Text` so callers know it
                    // failed to parse.
                    ContextOutput::Text { content: text }
                }
            },
        };

        let trace = self.take_trace();

        self.state.accumulated.push(response.message.clone());

        Some(LLMContextOutcome::Done {
            reason: None,
            output,
            usage: self.state.usage.clone(),
            response,
            trace,
            behavior_result: None,
        })
    }

    fn parse_reply(text: &str, schema: Option<&Value>) -> Result<Value, String> {
        let mut value = crate::json_check::parse_reply(text)
            .map_err(|e| format!("the reply is not one JSON value ({e})"))?;
        if let Some(schema) = schema {
            crate::json_check::fill_absent_nulls(schema, &mut value);
            crate::json_check::validate(schema, &value)?;
        }
        Ok(value)
    }

    /// A reply under a reply contract: parsed (one code fence tolerated),
    /// matching the schema, accepted by the host's validator.
    async fn check_reply(&self, text: &str, schema: Option<&Value>) -> Result<Value, String> {
        let value = Self::parse_reply(text, schema)?;
        if let Some(v) = &self.deps.output_validator {
            v.validate(&value).await?;
        }
        Ok(value)
    }

    /// Decide what to do with a (already-emitted, already-logged) error whose
    /// feedback — if any — has already been appended to the history.
    /// Returns `Some(outcome)` when the loop should terminate; `None` when
    /// the loop should continue with the next inference.
    async fn handle_error(&mut self, class: ErrorClass) -> Option<LLMContextOutcome> {
        match class {
            ErrorClass::Fatal(err) => Some(self.finish_error(err)),
            ErrorClass::Recoverable(err) => self.bump_consecutive_errors(err),
        }
    }

    // ===================================================================
    // Behavior Loop (outer slim-waist scheduler)
    //
    // The traditional `run_inner` above is reused as a *subroutine* — one
    // step iteration of `run_behavior` starts a fresh traditional LLMContext
    // (with parser/renderer stripped), runs it to Done, hands the
    // raw response to the configured parser, and sediments the result as a
    // `StepRecord`. `run_inner` itself is untouched.
    // ===================================================================

    async fn run_behavior(&mut self) -> LLMContextOutcome {
        if self.state.report_end {
            let step = self
                .state
                .action_step
                .as_ref()
                .map(|active| &active.step)
                .or_else(|| self.state.steps.last().filter(|step| step.report_end))
                .or_else(|| self.state.last_step.as_ref().filter(|step| step.report_end))
                .cloned();
            let Some(step) = step else {
                return self.finish_error(LLMComputeError::SnapshotCorrupted(
                    "report_end requires its final report Step".into(),
                ));
            };
            let result = LLMBehaviorResult::from_step(&step);
            let validation = match result.validate() {
                Ok(()) => match &self.deps.checkpoint_hook {
                    Some(hook) => {
                        hook.validate_report(&self.snapshot(), &result, step.meta.step_index)
                            .await
                    }
                    None => Ok(()),
                },
                Err(message) => Err(message),
            };
            if let Err(message) = validation {
                self.state.report_end = false;
                self.state.action_step = None;
                self.state
                    .steps
                    .retain(|existing| existing.meta.step_index != step.meta.step_index);
                if self
                    .state
                    .last_step
                    .as_ref()
                    .is_some_and(|existing| existing.meta.step_index == step.meta.step_index)
                {
                    self.state.last_step = None;
                }
                self.state.last_report = self
                    .state
                    .steps
                    .iter()
                    .chain(self.state.last_step.iter())
                    .filter_map(|existing| existing.self_report.clone())
                    .last();
                let mut correction =
                    self.prepare_step(StepRecord::from_parse_error(&message), now_ms());
                correction.assistant_text = step.assistant_text;
                correction.assistant_message = step.assistant_message;
                correction.native_messages = step.native_messages;
                self.finish_step(&mut correction);
                self.sediment(correction);
                if let Some(outcome) =
                    self.bump_consecutive_errors(LLMComputeError::OutputParse(message))
                {
                    return outcome;
                }
            } else if self.state.action_step.is_none() {
                let response = AiResponse {
                    message: step.assistant_message.clone().unwrap_or_else(|| {
                        AiResponse::message_from_parts(
                            Some(step.assistant_text.clone()),
                            vec![],
                            vec![],
                        )
                    }),
                    ..Default::default()
                };
                return LLMContextOutcome::Done {
                    reason: None,
                    output: ContextOutput::Text {
                        content: step.assistant_text,
                    },
                    usage: self.state.usage.clone(),
                    response,
                    trace: self.take_trace(),
                    behavior_result: Some(result),
                };
            }
        }
        loop {
            // A step whose actions were just parsed (or resumed with actions
            // still without a result) is dispatched first.
            if self.state.action_step.is_some() {
                if let Some(outcome) = self.run_step_actions().await {
                    return outcome;
                }
                continue;
            }

            if self.abort.is_finishing()
                && !self.abort.is_aborted()
                && self.state.tool_batch.is_none()
            {
                return self.finish_settled();
            }

            if self.state.tool_batch.is_none() {
                if let Some(outcome) = self.check_wallclock_budget() {
                    return outcome;
                }
            }

            // Step boundary: the previous step (if any) has been sedimented
            // with its action results. The host checkpoints the OUTER
            // snapshot here and may inject observations. A step resumed with
            // an inner tool batch in progress is not at a boundary: its inner
            // loop continues first.
            if self.state.tool_batch.is_none() {
                if let Some(outcome) = self.run_checkpoint_hook().await {
                    return outcome;
                }
            }

            let step_started_at_ms = now_ms();

            // 1. Inner run — get one AiResponse, or bubble up an error
            //    / budget / yield translation as the outer outcome.
            let (response, native_messages) = match self.run_inner_for_step().await {
                Ok(result) => result,
                Err(outer) => return outer,
            };

            // 2. Parser. Failure is folded back as a synthetic error step so
            //    the next inner-run can self-correct (FeedAsObservation
            //    semantics, scoped to the behavior loop).
            let parser = self
                .deps
                .result_parser
                .as_ref()
                .expect("behavior mode requires result_parser");
            let parsed = parser.parse(&response).and_then(|result| {
                result.validate()?;
                Ok(result)
            });
            let parsed = match parsed {
                Ok(result) if result.self_report.is_some() => match &self.deps.checkpoint_hook {
                    Some(hook) => hook
                        .validate_report(&self.snapshot(), &result, self.state.next_step_index)
                        .await
                        .map(|()| result),
                    None => Ok(result),
                },
                other => other,
            };
            // A hand-over or a yield is reviewed by the host before it takes
            // effect: refused, it is corrected in this same run.
            let parsed = match (parsed, &self.deps.checkpoint_hook) {
                (Ok(result), Some(hook)) => match result.decision() {
                    Some(decision) => match hook
                        .review_decision(
                            &self.snapshot(),
                            &result,
                            self.state.next_step_index,
                            decision,
                        )
                        .await
                    {
                        Some(DecisionVerdict::Refuse(message)) => Err(message),
                        None | Some(DecisionVerdict::Accept) => Ok(result),
                    },
                    None => Ok(result),
                },
                (other, _) => other,
            };
            let result = match parsed {
                Ok(r) => r,
                Err(err_msg) => {
                    self.deps
                        .worklog
                        .emit(WorkEvent::OutputParseFailed {
                            trace_id: self.request.trace.clone(),
                            error: err_msg.clone(),
                        })
                        .await;
                    let mut err_step = self
                        .prepare_step(StepRecord::from_parse_error(&err_msg), step_started_at_ms);
                    err_step.assistant_text = response.message.text_content();
                    err_step.assistant_message = Some(response.message.clone());
                    err_step.native_messages = native_messages;
                    self.finish_step(&mut err_step);
                    self.sediment(err_step);
                    if let Some(outcome) =
                        self.bump_consecutive_errors(LLMComputeError::OutputParse(err_msg))
                    {
                        return outcome;
                    }
                    continue;
                }
            };

            // 3. Wrap into a StepRecord. action_result is filled below if we
            //    actually dispatch.
            let mut new_step =
                self.prepare_step(StepRecord::from_result(result), step_started_at_ms);
            new_step.assistant_message = Some(response.message.clone());
            new_step.native_messages = native_messages;

            if !new_step.actions.is_empty()
                && self.state.tool_iterations_left == 0
                && !self.admits_wrap_up(new_step.actions.iter().map(|a| a.name.as_str()))
            {
                self.set_inner_transcript(new_step.native_messages);
                return LLMContextOutcome::BudgetExhausted {
                    which: BudgetKind::ToolIterations,
                    partial: Some(ContextOutput::Text {
                        content: response.message.text_content(),
                    }),
                    usage: self.state.usage.clone(),
                };
            }

            // 3a. Honor `forbid_next_behavior`: a fork sub-ctx must terminate
            //     into its own caller, not jump to a sibling behavior. We
            //     scrub the slot before any "terminal: next_behavior pinned"
            //     short-circuit so the run continues toward natural Done.
            //     The original payload is preserved in `assistant_text`, so
            //     the LLM's reasoning isn't lost — only the control-flow
            //     directive is suppressed.
            if self.request.forbid_next_behavior {
                if let Some(violating) = new_step.next_behavior.take() {
                    log::warn!(
                        "behavior_loop: ignoring `<next_behavior>{}</next_behavior>` — forbid_next_behavior flag is set (likely a fork sub-context)",
                        violating
                    );
                }
            }

            // 4. Apply report side-effects BEFORE actions. self_report
            //    updates LLMContextState.last_report unconditionally (the
            //    snapshot / fork-and-collect contract).
            if let Some(report) = new_step.self_report.clone() {
                let chars = report.chars().count();
                self.state.last_report = Some(report);
                self.state.report_end = new_step.report_end;
                self.deps
                    .worklog
                    .emit(WorkEvent::SelfReportSet {
                        trace_id: self.request.trace.clone(),
                        chars,
                    })
                    .await;
            }
            // 4a. A yield (no action, not an end, no hand-over) ends the run:
            //     the loop never waits; the host decides what follows.
            if new_step.actions.is_empty()
                && !new_step.report_end
                && new_step.next_behavior.is_none()
            {
                return self.finish_done_behavior(new_step, response).await;
            }

            // 5. Gate parsed XML actions through the action policy. Mirrors
            //    the traditional loop's provider-tool policy gate while
            //    preserving the surface that produced the invocation.
            //    A rejection is folded back as a recoverable error step.
            let had_action_side_effects_before_gate = !new_step.actions.is_empty();
            let actions = match self
                .deps
                .policy
                .gate_action_calls(&self.request, new_step.actions.clone())
                .await
            {
                Ok(gated) => {
                    new_step.actions = gated.clone();
                    gated
                }
                Err(msg) => {
                    let mut err_step = self
                        .prepare_step(StepRecord::from_policy_rejection(&msg), step_started_at_ms);
                    err_step.assistant_text = response.message.text_content();
                    err_step.assistant_message = Some(response.message.clone());
                    err_step.native_messages = new_step.native_messages;
                    self.finish_step(&mut err_step);
                    self.sediment(err_step);
                    if let Some(outcome) =
                        self.bump_consecutive_errors(LLMComputeError::PolicyRejected(msg))
                    {
                        return outcome;
                    }
                    continue;
                }
            };

            if had_action_side_effects_before_gate {
                if let Some(violating) = new_step.next_behavior.take() {
                    log::warn!(
                        "behavior_loop: ignoring `<next_behavior>{violating}</next_behavior>` because actions are present; action results must be observed before changing behavior"
                    );
                }
            }

            // 6. Dispatch the actions at the top of the loop. A step with
            //    actions is one tool iteration, charged before dispatch (a
            //    wrap-up step, at 0, counts a wrap-up round instead).
            if !actions.is_empty() {
                if self.state.tool_iterations_left == 0 {
                    self.state.wrap_up_rounds_used += 1;
                } else {
                    self.state.tool_iterations_left -= 1;
                }
            }
            self.state.action_step = Some(ActionStep {
                step: new_step,
                response,
            });
        }
    }

    /// Dispatch the actions of `state.action_step` in document order. v2
    /// allows multiple actions per step via the `<actions>` container. On the
    /// first business error we stop dispatching (later actions are often
    /// conditional on earlier ones succeeding) and feed the full result list
    /// — including the skipped actions — back to the LLM. An infrastructure
    /// failure also stops dispatch, but the step is sedimented as-is and the
    /// run ends for the runtime to handle. `None` once the step was completed
    /// and the loop continues.
    async fn run_step_actions(&mut self) -> Option<LLMContextOutcome> {
        loop {
            let action = {
                let step = &self.state.action_step.as_ref()?.step;
                let idx = step.action_results.len();
                let stopped = step
                    .action_results
                    .last()
                    .is_some_and(|o| !matches!(o, Observation::Success { .. }));
                match step.actions.get(idx) {
                    Some(action) if !stopped => action.clone(),
                    _ => break,
                }
            };
            if self.abort.is_finishing() && !self.abort.is_aborted() {
                // Graceful finish between two actions: the rest of the step
                // is paired as cancelled and the step sedimented.
                return Some(self.settle_step(None, CancelCause::Finishing));
            }
            if let Some(outcome) = self.checkpoint_before_tool_call().await {
                return Some(outcome);
            }
            let started = now_ms();
            self.deps
                .worklog
                .emit(WorkEvent::ToolCallPlanned {
                    trace_id: self.request.trace.clone(),
                    tool: action.name.clone(),
                    call_id: action.call_id.clone(),
                    args: action.args.clone(),
                })
                .await;
            let ctx = self.tool_call_ctx();
            let dispatched = self.dispatch_tool(action.clone(), ctx.clone()).await;
            let duration_ms = now_ms().saturating_sub(started);

            let observation = match dispatched {
                Ok(observation) => observation,
                Err(dispatch) => {
                    self.deps
                        .worklog
                        .emit(WorkEvent::ToolDispatchFailed {
                            trace_id: self.request.trace.clone(),
                            tool: action.name.clone(),
                            call_id: action.call_id.clone(),
                            message: dispatch.message.clone(),
                            effect_unknown: dispatch.effect_unknown,
                        })
                        .await;
                    let status = if dispatch.effect_unknown {
                        ToolExecStatus::Unknown
                    } else {
                        ToolExecStatus::NotExecuted
                    };
                    self.record_tool(&action, status, duration_ms, Some(dispatch.message.clone()));
                    let unresolved = Observation::Unresolved {
                        call_id: action.call_id.clone(),
                        reason: dispatch.message.clone(),
                        effect_unknown: dispatch.effect_unknown,
                    };
                    return Some(self.abort_step(
                        unresolved,
                        "not executed: dispatch of an earlier action in this step failed",
                        LLMComputeError::ToolRuntime {
                            tool: action.name.clone(),
                            call_id: action.call_id.clone(),
                            message: dispatch.message,
                            effect_unknown: dispatch.effect_unknown,
                        },
                    ));
                }
            };

            match &observation {
                Observation::Success { .. } => {
                    self.record_tool(&action, ToolExecStatus::Succeeded, duration_ms, None);
                    self.deps
                        .worklog
                        .emit(WorkEvent::ToolCallFinished {
                            trace_id: self.request.trace.clone(),
                            tool: action.name.clone(),
                            call_id: action.call_id.clone(),
                            ok: true,
                            duration_ms,
                        })
                        .await;
                }
                Observation::Error { message, .. } => {
                    self.record_tool(
                        &action,
                        ToolExecStatus::Failed,
                        duration_ms,
                        Some(message.clone()),
                    );
                    self.deps
                        .worklog
                        .emit(WorkEvent::ToolCallFailed {
                            trace_id: self.request.trace.clone(),
                            tool: action.name.clone(),
                            call_id: action.call_id.clone(),
                            message: message.clone(),
                        })
                        .await;
                }
                Observation::Cancelled { reason, .. } => {
                    let Some(cause) = ctx.cause() else {
                        let message =
                            "behavior loop: tool returned Cancelled inline without an interrupt, finish or deadline";
                        return Some(self.abort_started_action(&action, message, duration_ms));
                    };
                    self.record_tool(
                        &action,
                        ToolExecStatus::Cancelled,
                        duration_ms,
                        Some(reason.clone()),
                    );
                    return Some(self.settle_step(Some(observation), cause));
                }
                Observation::Unresolved {
                    reason,
                    effect_unknown,
                    ..
                } => {
                    // See the function call batch; the step stops here.
                    let status = if *effect_unknown {
                        ToolExecStatus::Unknown
                    } else {
                        ToolExecStatus::NotExecuted
                    };
                    self.record_tool(&action, status, duration_ms, Some(reason.clone()));
                }
            }
            let mut observation = observation;
            if let Observation::Success { images, .. } = &mut observation {
                images.clear();
            }
            if let Some(a) = self.state.action_step.as_mut() {
                a.step.action_results.push(observation);
            }
        }

        let ActionStep { mut step, response } = self.state.action_step.take()?;
        let done = step.action_results.len();
        if done < step.actions.len() {
            let reason = match step.action_results.last() {
                Some(Observation::Error { .. }) => {
                    "not executed: an earlier action in this step failed"
                }
                _ => "not executed: an earlier action in this step did not complete",
            };
            let rest = step.actions[done..].to_vec();
            let skipped = self.skip_actions(&rest, reason);
            step.action_results.extend(skipped);
        }
        self.complete_step(step, response).await
    }

    /// The action being dispatched broke the observation contract: its
    /// effect is unknown, the rest of the step is skipped and the run ends.
    fn abort_started_action(
        &mut self,
        action: &AiToolCall,
        message: &str,
        duration_ms: u64,
    ) -> LLMContextOutcome {
        self.record_tool(
            action,
            ToolExecStatus::Unknown,
            duration_ms,
            Some(message.to_string()),
        );
        let unresolved = Observation::Unresolved {
            call_id: action.call_id.clone(),
            reason: message.to_string(),
            effect_unknown: true,
        };
        self.abort_step(
            unresolved,
            "not executed: an earlier action in this step broke the observation contract",
            LLMComputeError::Internal(message.to_string()),
        )
    }

    /// End the step in progress on an infrastructure / contract failure:
    /// record `failed` for the current action, skip the rest, sediment the
    /// truthful partial step so the snapshot keeps what ran, what failed and
    /// what never started, and end the run with `err`.
    fn abort_step(
        &mut self,
        failed: Observation,
        skip_reason: &str,
        err: LLMComputeError,
    ) -> LLMContextOutcome {
        if let Some(ActionStep { mut step, .. }) = self.state.action_step.take() {
            step.action_results.push(failed);
            let done = step.action_results.len();
            let rest = step.actions[done.min(step.actions.len())..].to_vec();
            let skipped = self.skip_actions(&rest, skip_reason);
            step.action_results.extend(skipped);
            self.finish_step(&mut step);
            self.sediment(step);
        }
        self.finish_error(err)
    }

    /// Stop the step in progress after an interrupt / finish / deadline:
    /// `cancelled` (the action that was running, if any) is recorded, the
    /// actions not started are paired (`Cancelled` on a graceful finish,
    /// `Unresolved` otherwise), the truthful partial step is sedimented and
    /// the run ends according to `cause`.
    fn settle_step(
        &mut self,
        cancelled: Option<Observation>,
        cause: CancelCause,
    ) -> LLMContextOutcome {
        if let Some(ActionStep { mut step, .. }) = self.state.action_step.take() {
            if let Some(obs) = cancelled {
                step.action_results.push(obs);
            }
            let done = step.action_results.len();
            let rest = step.actions[done.min(step.actions.len())..].to_vec();
            let skipped: Vec<Observation> = match cause {
                CancelCause::Finishing => rest
                    .iter()
                    .map(|action| {
                        self.record_tool(
                            action,
                            ToolExecStatus::NotExecuted,
                            0,
                            Some(FINISHING_SKIP_REASON.to_string()),
                        );
                        Observation::Cancelled {
                            call_id: action.call_id.clone(),
                            reason: FINISHING_SKIP_REASON.to_string(),
                            effect_unknown: false,
                        }
                    })
                    .collect(),
                _ => self.skip_actions(&rest, INTERRUPTED_SKIP_REASON),
            };
            step.action_results.extend(skipped);
            self.finish_step(&mut step);
            self.sediment(step);
        }
        self.stop_after_cancel(cause, |_| {})
    }

    /// Terminal checks and sedimentation of a step whose actions were all
    /// dispatched or skipped.
    async fn complete_step(
        &mut self,
        mut new_step: StepRecord,
        response: AiResponse,
    ) -> Option<LLMContextOutcome> {
        let error_to_bump = new_step
            .actions
            .iter()
            .zip(new_step.action_results.iter())
            .find_map(|(action, obs)| match obs {
                Observation::Error { message, .. } => Some(LLMComputeError::ToolFailed {
                    tool: action.name.clone(),
                    call_id: action.call_id.clone(),
                    message: message.clone(),
                }),
                _ => None,
            });
        if error_to_bump.is_none() {
            self.state.consecutive_errors = 0;
        }
        if new_step.report_end || new_step.next_behavior.is_some() {
            return Some(self.finish_done_behavior(new_step, response).await);
        }

        // 8. Action error path: sediment the step (so the LLM sees the
        //    failed action_result on the next inference) and bump the
        //    consecutive-error counter.
        self.finish_step(&mut new_step);
        self.sediment(new_step);
        if let Some(err) = error_to_bump {
            if let Some(outcome) = self.bump_consecutive_errors(err) {
                return Some(outcome);
            }
        }
        None
    }

    /// Record every action in `remaining` as `NotExecuted` and return the
    /// matching `Unresolved` observations to append to the step.
    fn skip_actions(&mut self, remaining: &[AiToolCall], reason: &str) -> Vec<Observation> {
        remaining
            .iter()
            .map(|action| {
                self.record_tool(
                    action,
                    ToolExecStatus::NotExecuted,
                    0,
                    Some(reason.to_string()),
                );
                Observation::Unresolved {
                    call_id: action.call_id.clone(),
                    reason: reason.to_string(),
                    effect_unknown: false,
                }
            })
            .collect()
    }

    /// Run one inner traditional LLMContext for the current behavior step.
    /// Returns the inner `AiResponse` on success, or the outer outcome
    /// to propagate when the inner ended in a non-Done state.
    ///
    /// The inner instance is seeded with the outer usage, start time,
    /// consecutive-error count and a tool batch still in progress, and
    /// hands them back afterwards, so recreating the inner context per step
    /// cannot bypass the budget or the self-correction cap, and a resumed
    /// step never re-runs the native tools it already ran.
    async fn run_inner_for_step(
        &mut self,
    ) -> Result<(AiResponse, Vec<AiMessage>), LLMContextOutcome> {
        let inner_request = self.build_inner_request();
        let prefix_len = inner_request.input.len() - self.inner_transcript().len();
        let inner_deps = self.deps.clone().into_traditional();

        let mut inner = LLMContext::new(inner_request, inner_deps);
        // Share the outer abort state so a single `interrupt_handle()` on
        // the outer Behavior LLMContext fires through to the in-flight inner
        // inference. Without this, the inner runs would be unreachable by
        // the scheduler's preemption control plane.
        inner.abort = self.abort.clone();
        inner.native_result_parser = self.deps.result_parser.clone();
        inner.tool_checkpoint_hook = self.deps.checkpoint_hook.clone();
        inner.inner_parent = Some((self.snapshot(), prefix_len));
        inner.state.usage = self.state.usage.clone();
        inner.state.started_at_ms = self.state.started_at_ms;
        inner.state.consecutive_errors = self.state.consecutive_errors;
        inner.state.tool_iterations_left = self.state.tool_iterations_left;
        inner.state.wrap_up_rounds_used = self.state.wrap_up_rounds_used;
        inner.state.tool_batch = self.state.tool_batch.take();
        let outcome = inner.run_inner().await;
        if let Some((parent, _)) = inner.inner_parent.take() {
            self.state.steps = parent.state.steps;
            self.state.last_step = parent.state.last_step;
            self.state.last_report = parent.state.last_report;
            self.state.report_end = parent.state.report_end;
            self.state.next_step_index = parent.state.next_step_index;
        }

        // Always take back whatever the inner spent and recorded, even on
        // error — we paid for those tokens and ran those tools.
        self.tool_trace.append(&mut inner.tool_trace);
        self.state.consecutive_errors = inner.state.consecutive_errors;
        self.state.tool_iterations_left = inner.state.tool_iterations_left;
        self.state.wrap_up_rounds_used = inner.state.wrap_up_rounds_used;
        self.state.usage = inner.state.usage.clone();
        if !matches!(outcome, LLMContextOutcome::Done { .. }) {
            // The step's inner transcript so far (native tool calls and
            // their results) stays in the outer state, so the outer
            // snapshot resumes the inner loop instead of replaying it.
            let tail = inner
                .state
                .accumulated
                .get(prefix_len..)
                .map(<[AiMessage]>::to_vec)
                .unwrap_or_default();
            self.set_inner_transcript(tail);
            self.state.tool_batch = inner.state.tool_batch.take();
        }

        match outcome {
            LLMContextOutcome::Done {
                response, trace, ..
            } => {
                self.absorb_trace(trace);
                let mut native_messages = inner
                    .state
                    .accumulated
                    .get(prefix_len..)
                    .map(<[AiMessage]>::to_vec)
                    .unwrap_or_default();
                native_messages.pop();
                self.clear_inner_transcript();
                Ok((response, native_messages))
            }
            // Graceful finish inside the step: the inner transcript (with
            // the cancelled calls paired) is kept; the outer snapshot is the
            // resume point.
            LLMContextOutcome::Settled { reason, trace, .. } => {
                self.absorb_trace(trace);
                let trace = self.take_trace();
                Err(LLMContextOutcome::Settled {
                    reason,
                    usage: self.state.usage.clone(),
                    snapshot: self.snapshot(),
                    trace,
                })
            }
            // Measured on the materialized prompt; the rewritable part is
            // everything before the inner transcript.
            LLMContextOutcome::ContextLimitReached {
                which,
                accumulated,
                trace,
                ..
            } => {
                self.absorb_trace(trace);
                self.state.suspended = inner.state.suspended.take();
                let mut history = accumulated;
                history.truncate(prefix_len);
                let trace = self.take_trace();
                Err(LLMContextOutcome::ContextLimitReached {
                    which,
                    usage: self.state.usage.clone(),
                    accumulated: history,
                    snapshot: self.snapshot(),
                    deadline_ms: None,
                    trace,
                })
            }
            // Inference interrupt propagates straight through — it is a
            // preemptive control-plane event, not an error. The inner
            // snapshot is a flattened prompt; the OUTER snapshot (with the
            // inner transcript taken from the inner pre-inference state) is the
            // resume point for the behavior loop.
            LLMContextOutcome::Interrupted { reason, abort, .. } => {
                Err(LLMContextOutcome::Interrupted {
                    reason,
                    usage: self.state.usage.clone(),
                    snapshot: self.snapshot(),
                    abort,
                })
            }
            LLMContextOutcome::Error { error, trace, .. } => {
                self.absorb_trace(trace);
                Err(self.finish_error(error))
            }
            LLMContextOutcome::BudgetExhausted { which, partial, .. } => {
                Err(LLMContextOutcome::BudgetExhausted {
                    which,
                    partial,
                    usage: self.state.usage.clone(),
                })
            }
        }
    }

    fn absorb_trace(&mut self, trace: ContextRunTrace) {
        self.tool_trace.extend(trace.tool_trace);
    }

    /// Assemble the inner request: system + user_init from the outer request,
    /// followed by the rendered step history, the hot `last_step` and the
    /// inner transcript of the step in progress.
    fn build_inner_request(&self) -> LLMContextRequest {
        let renderer = self
            .deps
            .step_renderer
            .as_ref()
            .expect("behavior mode requires step_renderer");
        let mut messages = materialize_history(&self.request, &self.state, renderer.as_ref());
        messages.extend(self.inner_transcript());

        let mut inner = self.request.clone();
        inner.input = messages;
        inner
    }

    /// The history a scheduler rewrites for a `ContextLimitReached`
    /// `snapshot` — the outcome's `accumulated` — rebuilt from the snapshot
    /// alone (e.g. when taking over a run persisted at that suspension).
    pub fn rewritable_history(
        snapshot: &LLMContextSnapshot,
        deps: &LLMContextDeps,
    ) -> Vec<AiMessage> {
        match (&deps.result_parser, &deps.step_renderer) {
            (Some(_), Some(renderer)) => {
                materialize_history(&snapshot.request, &snapshot.state, renderer.as_ref())
            }
            _ => snapshot.state.accumulated.clone(),
        }
    }

    fn inner_transcript(&self) -> Vec<AiMessage> {
        inner_transcript_of(&self.request, &self.state).to_vec()
    }

    fn set_inner_transcript(&mut self, tail: Vec<AiMessage>) {
        let mut accumulated = self.request.input.clone();
        accumulated.extend(tail);
        self.state.accumulated = accumulated;
    }

    fn clear_inner_transcript(&mut self) {
        if !inner_transcript_of(&self.request, &self.state).is_empty() {
            self.state.accumulated.truncate(self.request.input.len());
        }
    }

    /// Push `prev_last_step` (if any) into `steps`, install `new_step` as the
    /// new hot step.
    fn sediment(&mut self, new_step: StepRecord) {
        if let Some(prev) = self.state.last_step.replace(new_step) {
            self.state.steps.push(prev);
        }
    }

    fn prepare_step(&mut self, mut step: StepRecord, started_at_ms: u64) -> StepRecord {
        let step_index = self.state.next_step_index;
        self.state.next_step_index = self.state.next_step_index.saturating_add(1);
        for action in &mut step.actions {
            self.state.next_action_id = self.state.next_action_id.saturating_add(1);
            action.call_id = self.state.next_action_id.to_string();
        }
        step.meta = StepMeta {
            behavior_name: self.request.behavior_name.clone(),
            step_index,
            started_at_ms,
            ended_at_ms: None,
        };
        step
    }

    fn finish_step(&self, step: &mut StepRecord) {
        step.meta.ended_at_ms = Some(now_ms());
    }

    /// Count one failed iteration (tool batch, behavior step or output
    /// correction). Returns `Some(outcome)` when the cap is exceeded and the
    /// run must end with `err`.
    fn bump_consecutive_errors(&mut self, err: LLMComputeError) -> Option<LLMContextOutcome> {
        self.state.consecutive_errors = self.state.consecutive_errors.saturating_add(1);
        let cap = self.request.error_policy.max_consecutive_errors;
        if cap > 0 && self.state.consecutive_errors > cap {
            return Some(self.finish_error(err));
        }
        None
    }

    async fn finish_done_behavior(
        &mut self,
        mut last_step: StepRecord,
        response: AiResponse,
    ) -> LLMContextOutcome {
        self.finish_step(&mut last_step);
        let behavior_result = LLMBehaviorResult::from_step(&last_step);
        if let Some(prev) = self.state.last_step.take() {
            self.state.steps.push(prev);
        }
        self.state.steps.push(last_step);

        let output = ContextOutput::Text {
            content: response.message.text_content(),
        };
        let trace = self.take_trace();
        LLMContextOutcome::Done {
            reason: None,
            output,
            usage: self.state.usage.clone(),
            response,
            trace,
            behavior_result: Some(behavior_result),
        }
    }
}

/// Behavior prompt without the inner transcript of the step in progress:
/// input, rendered step history and the hot step.
fn materialize_history(
    request: &LLMContextRequest,
    state: &LLMContextState,
    renderer: &dyn crate::behavior_loop::StepRenderer,
) -> Vec<AiMessage> {
    let mut messages = request.input.clone();
    messages.extend(renderer.render_history(
        state.steps.clone(),
        request.behavior_name.as_str(),
        state.history_summaries.clone(),
    ));
    if let Some(last) = &state.last_step {
        let (assistant_msg, user_msg) = renderer.render(last);
        messages.push(assistant_msg);
        messages.push(user_msg);
    }
    messages
}


fn merge_usage(left: &AiUsage, right: &AiUsage) -> AiUsage {
    fn add_u64(a: Option<u64>, b: Option<u64>) -> Option<u64> {
        match (a, b) {
            (Some(x), Some(y)) => Some(x.saturating_add(y)),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        }
    }
    fn add_f64(a: Option<f64>, b: Option<f64>) -> Option<f64> {
        match (a, b) {
            (Some(x), Some(y)) => Some(x + y),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        }
    }
    fn add_cost(left: &Option<AiCost>, right: &Option<AiCost>) -> Option<AiCost> {
        match (left, right) {
            (Some(left), Some(right)) if left.currency == right.currency => Some(AiCost {
                amount: left.amount + right.amount,
                currency: left.currency.clone(),
            }),
            (Some(cost), None) | (None, Some(cost)) => Some(cost.clone()),
            _ => None,
        }
    }
    AiUsage {
        input_tokens: add_u64(left.input_tokens, right.input_tokens),
        output_tokens: add_u64(left.output_tokens, right.output_tokens),
        total_tokens: add_u64(left.total_tokens, right.total_tokens),
        cache_read_input_tokens: add_u64(
            left.cache_read_input_tokens,
            right.cache_read_input_tokens,
        ),
        cache_write_input_tokens: add_u64(
            left.cache_write_input_tokens,
            right.cache_write_input_tokens,
        ),
        cache_write_1h_input_tokens: add_u64(
            left.cache_write_1h_input_tokens,
            right.cache_write_1h_input_tokens,
        ),
        reasoning_tokens: add_u64(left.reasoning_tokens, right.reasoning_tokens),
        image_units: add_u64(left.image_units, right.image_units),
        audio_seconds: add_f64(left.audio_seconds, right.audio_seconds),
        video_seconds: add_f64(left.video_seconds, right.video_seconds),
        reference_images: add_u64(left.reference_images, right.reference_images),
        request_units: add_u64(left.request_units, right.request_units),
        characters: add_u64(left.characters, right.characters),
        compute_seconds: add_f64(left.compute_seconds, right.compute_seconds),
        megapixels: add_f64(left.megapixels, right.megapixels),
        audio_input_tokens: add_u64(left.audio_input_tokens, right.audio_input_tokens),
        image_input_tokens: add_u64(left.image_input_tokens, right.image_input_tokens),
        video_input_tokens: add_u64(left.video_input_tokens, right.video_input_tokens),
        audio_output_tokens: add_u64(left.audio_output_tokens, right.audio_output_tokens),
        image_output_tokens: add_u64(left.image_output_tokens, right.image_output_tokens),
        video_output_tokens: add_u64(left.video_output_tokens, right.video_output_tokens),
        reported_cost: None,
        cost: add_cost(&left.cost, &right.cost),
    }
}

/// Build the tool-role message that carries one observation back to the LLM.
/// Keyed by `call_id` so providers can wire it to the originating ToolUse.
pub(crate) fn tool_observation_message(call_id: &str, observation: &Observation) -> AiMessage {
    let images = match observation {
        Observation::Success { images, .. } => images.as_slice(),
        _ => &[],
    };
    let (content_text, is_error) = match observation {
        Observation::Success { content, .. } => {
            let text = if let Some(s) = content.as_str() {
                s.to_string()
            } else {
                serde_json::to_string(content).unwrap_or_else(|_| "{}".to_string())
            };
            (text, false)
        }
        Observation::Error { message, .. } => (message.clone(), true),
        Observation::Cancelled {
            reason,
            effect_unknown,
            ..
        } => {
            // Not a failure to correct: the text marker lets the LLM tell a
            // cancellation apart from an output. An abandoned call (effect
            // unknown) is flagged like an unresolved one.
            if *effect_unknown {
                (format!("[cancelled, result unknown] {reason}"), true)
            } else {
                (format!("[cancelled] {reason}"), false)
            }
        }
        Observation::Unresolved {
            reason,
            effect_unknown,
            ..
        } => {
            let text = if *effect_unknown {
                format!("[unresolved: result unknown] {reason}")
            } else {
                format!("[not executed] {reason}")
            };
            (text, true)
        }
    };
    let mut content = vec![AiToolResultContent::text(content_text)];
    content.extend(images.iter().map(|source| AiToolResultContent::Image {
        source: source.clone(),
    }));
    AiMessage::new(
        AiRole::Tool,
        vec![AiContent::ToolResult {
            call_id: call_id.to_string(),
            content,
            is_error,
        }],
    )
}

/// Keep the `keep` newest tool-result images of `messages`; each older one
/// becomes [`OMITTED_IMAGE_TEXT`].
pub(crate) fn omit_older_tool_images(messages: &mut [AiMessage], keep: usize) {
    let mut seen = 0;
    for message in messages.iter_mut().rev() {
        for part in message.content.iter_mut().rev() {
            let AiContent::ToolResult { content, .. } = part else {
                continue;
            };
            for block in content.iter_mut().rev() {
                if matches!(block, AiToolResultContent::Image { .. }) {
                    seen += 1;
                    if seen > keep {
                        *block = AiToolResultContent::text(OMITTED_IMAGE_TEXT);
                    }
                }
            }
        }
    }
}

const FINISHING_SKIP_REASON: &str = "not executed: the run is finishing";
const INTERRUPTED_SKIP_REASON: &str = "not executed: the run was interrupted";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// How the correction after a reply that broke the reply contract begins.
const REPAIR_MESSAGE_START: &str = "Your reply does not meet the required format";

/// The message is the correction a reply that broke the reply contract got
/// (`max_repairs`). A history rebuilt for a later run leaves such a pair
/// out: the reply that was corrected and the correction.
pub fn is_repair_message(text: &str) -> bool {
    text.starts_with(REPAIR_MESSAGE_START)
}

/// The correction message after a reply that broke the reply contract.
fn repair_message(error: &str, schema: Option<&Value>) -> String {
    let mut m = format!("{REPAIR_MESSAGE_START}: {error}.\n");
    if let Some(schema) = schema {
        m.push_str(&format!("The reply must be exactly one JSON value matching this JSON Schema: {schema}\n"));
    }
    m.push_str("Reply again with only that JSON value: no prose, no code fence.");
    m
}
