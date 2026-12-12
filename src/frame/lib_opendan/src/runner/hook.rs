//! The checkpoint hook (§8.3 / §8.5).
//!
//! The hook runs before every tool call and every inference with the outer
//! snapshot: it publishes the snapshot (before a tool call: the record of
//! what is about to be dispatched), routes what the bus delivered meanwhile
//! (controls are applied, Observe events are merged into `pending_events`
//! and saved) and refreshes the activity heartbeat.
//!
//! A Work that reads messages while it works (`reads_messages`) stops here
//! for one, the work session of a Todo for an update of that Todo: the run is
//! kept, it is the next input in the same Turn. A Work past its lifetime stops
//! here to wrap up. A run whose call asked for a sub context stops here, right
//! after that call's batch: the session hands over to it (xAgent §3.6); the
//! model is never asked for a reply nobody receives.
//!
//! Nothing else is injected here: reaching a checkpoint, finishing a tool
//! call or receiving an Observe event never puts a message or an event into
//! the context. The one exception is the host's own `<<budget>>` line when
//! the tool budget runs out (`budget.rs`). Semi-subscription state (and the new output of followed tasks)
//! is never an input of its own: it waits for the next controlled input
//! (`on_init / on_input / on_context_switch`), whose template may place it
//! as background (`background.rs`). The tasks the run's calls just started
//! are only recorded where their output stands (`observe.rs`).

use std::sync::Arc;

use async_trait::async_trait;
use llm_context::deps::{CheckpointHook, Injection};
use llm_context::state::LLMContextSnapshot;
use serde_json::{json, Value};

use crate::error::Result;
use crate::protocol::*;
use crate::session::runs::RunHandle;
use crate::state::declared_refs;

use super::inputs::route_inputs;
use super::shared::{report, Shared};

pub(super) fn watched_view(status: &SessionStatus, watch: &[String]) -> Value {
    let full = json!({
        "run_state": status.run_state,
        "outcome": status.outcome,
        "acceptance": status.acceptance,
        "one_line_status": status.one_line_status,
    });
    let mut out = serde_json::Map::new();
    let fields: Vec<String> = if watch.is_empty() {
        vec![
            "run_state".into(),
            "outcome".into(),
            "acceptance".into(),
            "one_line_status".into(),
        ]
    } else {
        watch.to_vec()
    };
    for f in fields {
        out.insert(f.clone(), full.get(&f).cloned().unwrap_or(Value::Null));
    }
    Value::Object(out)
}

/// The per-run checkpoint hook.
pub struct SessionCheckpointHook {
    shared: Arc<Shared>,
    run: RunHandle,
    rounds: Arc<super::rounds::RoundCounter>,
}

impl SessionCheckpointHook {
    pub fn new(
        shared: Arc<Shared>,
        run: RunHandle,
        rounds: Arc<super::rounds::RoundCounter>,
    ) -> Self {
        Self {
            shared,
            run,
            rounds,
        }
    }

    /// `true`: the run stops here to hand over to the sub context a call
    /// of its last batch asked for.
    async fn boundary(&self, snapshot: &LLMContextSnapshot) -> Result<bool> {
        let sh = &self.shared;
        sh.lease.check()?;
        super::drive::verify_workspace_admission(sh).await?;
        // Tool results first.
        self.run.checkpoint_with_results(snapshot, None)?;
        crate::fault::point("boundary:after_checkpoint");
        super::rounds::flush_counts(sh, &self.run, &self.rounds).await?;
        super::reports::sync_xml(sh, &self.run, snapshot).await?;
        // Controls, rejected records, Observe events. msg / Input events
        // stay queued for the next controlled input.
        let routed = route_inputs(sh, true).await?;
        Box::pin(super::goal::stop_if_dormant(sh, true)).await?;
        let (stop, turn_stop, paused, lifetime, message) = {
            let s = sh.session.lock().await;
            let top = s.state.child_call().is_none();
            (
                s.state.stop_requested,
                s.state.turn_stop_requested,
                s.state.paused.is_some(),
                top && s.config.life_over(crate::now_ms())
                    && !super::budget::wrapping_up(snapshot, s.state.current_turn().max(1)),
                top && routed
                    .candidates
                    .iter()
                    .any(|m| super::inputs::read_while_working(&s.config, m)),
            )
        };
        // A sub context a call asked for goes before the lifetime and a
        // message (it returns within this Turn; the message waits as it
        // would for any call).
        let sub_call = self.run.sub_call().is_some();
        if stop || turn_stop || paused || sub_call || lifetime || message {
            if let Some(h) = sh.interrupt.lock().expect("interrupt lock").as_ref() {
                h.interrupt(if stop {
                    "session stop requested"
                } else if turn_stop {
                    "turn stop requested"
                } else if paused {
                    super::outcome::PAUSE_REASON
                } else if sub_call {
                    super::outcome::SUB_CALL_REASON
                } else if lifetime {
                    super::outcome::LIFETIME_REASON
                } else {
                    super::outcome::MESSAGE_REASON
                });
            }
            if !sub_call || stop || turn_stop || paused {
                return Ok(false);
            }
        }
        // A Turn that reached a tool call tells the other side it is being
        // worked on (a sub context it called works on): its task follows
        // what the session does.
        let tool_called = sh.current_tool.lock().expect("current tool").is_some();
        super::outbound::maybe_placeholder(sh, tool_called).await;
        super::turn_task::sync_turn_task(sh).await;
        self.heartbeat().await?;
        Ok(sub_call)
    }

    /// Merge inferred touching, refresh the heartbeat (throttled commit).
    async fn heartbeat(&self) -> Result<()> {
        let sh = &self.shared;
        let touched: Vec<Touching> = std::mem::take(&mut *sh.touched.lock().expect("touched"));
        let now = crate::now_ms();
        let mut s = sh.session.lock().await;
        let before = s.state.activity.touching.clone();
        for t in touched {
            s.state.activity.touch(t);
        }
        let changed = s.state.activity.touching != before;
        let due = now.saturating_sub(s.state.activity.heartbeat_ms)
            >= sh.deps.options.heartbeat_interval.as_millis() as u64;
        let line = sh.line_pending.swap(false, std::sync::atomic::Ordering::SeqCst);
        if changed || due || line {
            s.state.activity.heartbeat_ms = now;
            s.commit_state(&sh.lease)?;
            let status = s.status(sh.lease.epoch());
            drop(s);
            report(sh, status).await;
        }
        Ok(())
    }
}

#[async_trait]
impl CheckpointHook for SessionCheckpointHook {
    async fn before_tool_call(
        &self,
        snapshot: &LLMContextSnapshot,
    ) -> std::result::Result<(), String> {
        self.shared.lease.check().map_err(|e| e.to_string())?;
        super::drive::verify_workspace_admission(&self.shared)
            .await
            .map_err(|e| e.to_string())?;
        self.run
            .checkpoint_with_results(snapshot, None)
            .map_err(|e| e.to_string())?;
        super::rounds::flush_counts(&self.shared, &self.run, &self.rounds)
            .await
            .map_err(|e| e.to_string())?;
        super::reports::sync_xml(&self.shared, &self.run, snapshot)
            .await
            .map_err(|e| e.to_string())
    }

    async fn validate_report(
        &self,
        _snapshot: &LLMContextSnapshot,
        result: &llm_context::behavior_loop::LLMBehaviorResult,
        step_index: u32,
    ) -> std::result::Result<(), String> {
        let args = super::reports::ReportArgs::from_behavior(
            result.self_report.clone().unwrap_or_default(),
            result.report_end,
            result.report_outcome.as_deref(),
            result.report_result.as_ref(),
        )
        .map_err(|e| e.to_string())?;
        if self
            .run
            .reports()
            .map_err(|e| e.to_string())?
            .iter()
            .any(|r| r.source == ReportSource::Behavior { step_index })
        {
            return Ok(());
        }
        super::reports::validate(&self.shared, &self.run, &args)
            .await
            .map_err(|e| e.to_string())
    }

    async fn before_inference(
        &self,
        snapshot: &LLMContextSnapshot,
    ) -> std::result::Result<Option<Injection>, String> {
        if self.boundary(snapshot).await.map_err(|e| e.to_string())? {
            // Handing over: nothing more goes into this history, so the
            // call's result stays the last thing in it (it is replaced by the
            // sub context's result when that returns).
            return Ok(None);
        }
        // The TodoList follows its work sessions (what became ready starts).
        if let Err(e) = super::todos::sync(&self.shared).await {
            log::warn!("todo sync of {}: {e}", self.shared.dir.sid());
        }
        super::observe::note_started(&self.shared, &self.run)
            .await
            .map_err(|e| e.to_string())?;
        // The one injection of the host: the tool budget is running out.
        Ok(super::budget::warning(snapshot))
    }
}

/// Refs a session declared at creation (for activity initialization).
pub fn scope_touching(cfg: &SessionConfig, entry: Option<&RegistryEntry>) -> Vec<Touching> {
    let mut out = Vec::new();
    if let Some(e) = entry {
        for r in declared_refs(e) {
            let kind = if r.starts_with("artifact:") {
                "artifact"
            } else if r.starts_with("ws:") || r.starts_with('/') {
                "path"
            } else {
                "object"
            };
            out.push(Touching {
                kind: kind.into(),
                target: r,
                mode: "write".into(),
                since_ms: crate::now_ms(),
            });
        }
    } else if let Some(scope) = &cfg.session.scope {
        for p in &scope.paths {
            out.push(Touching {
                kind: "path".into(),
                target: p.clone(),
                mode: "write".into(),
                since_ms: crate::now_ms(),
            });
        }
    }
    out
}
