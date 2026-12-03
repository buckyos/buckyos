//! Conversations whose Work runs one task at a time
//! (`extensions.opendan.serial_work`, the browser conversation: notepads/
//! agent-browser-product-upgrade-todo.md §3.4). The host holds back the Work
//! such a conversation starts while an earlier one has not ended — paused
//! with [`QUEUE_PAUSE_REASON`] (source `queue`) before its first Turn — and
//! resumes the next one once the task before it succeeded. A task that
//! failed or was stopped while others waited holds the queue until the owner
//! resumes the next one by hand; one stopped before it did anything (a queued
//! task taken out, or one stopped before its first Round) holds nothing. Only the direct Work of the conversation
//! that this host drives is queued; what that Work starts is not.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use crate::error::Result;
use crate::protocol::*;
use crate::session::SessionDir;
use crate::state::AgentStateClient;

/// Reason of the pause that holds back a Work of a serial conversation
/// (source [`PauseSource::Queue`]).
pub const QUEUE_PAUSE_REASON: &str = "queued: this conversation runs one task at a time";
/// Reason of the resume that starts the next task.
pub const QUEUE_RESUME_REASON: &str = "its turn came: the task before it succeeded";

/// What the queue reads of one Work of the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub sid: String,
    pub created_at_ms: u64,
    /// Its state revision (part of the key of what it is told).
    pub rev: u64,
    /// It opened a Turn; of one stopped, also ran a Round (one stopped
    /// before it did anything is not the last task that ran).
    pub started: bool,
    pub paused: Option<PauseSource>,
    /// Ended: how and when.
    pub ended: Option<(Outcome, u64)>,
}

impl Task {
    fn queued(&self) -> bool {
        self.ended.is_none() && self.paused == Some(PauseSource::Queue)
    }

    /// Not started and nothing holds it: its first drive opens a Turn.
    fn fresh(&self) -> bool {
        self.ended.is_none() && !self.started && self.paused.is_none()
    }
}

/// What the Work of one serial conversation is told: `tasks` are its Work
/// that has not ended, and the last one that ran and ended.
///
/// - A task in progress (started and not held by the queue, or paused by
///   anything else: its owner, a restart) keeps the others waiting: what
///   would start now is paused.
/// - Otherwise the next one goes on — the earliest of those waiting — unless
///   the last task that ran failed or was stopped while some of them
///   already waited: then the queue holds, and what is new waits behind
///   them, until the owner resumes one by hand.
pub fn plan(tasks: &[Task]) -> Vec<(&Task, ControlCommand)> {
    let pause = || ControlCommand::Pause { reason: Some(QUEUE_PAUSE_REASON.to_string()) };
    let mut open: Vec<&Task> = tasks.iter().filter(|t| t.ended.is_none()).collect();
    open.sort_by(|a, b| (a.created_at_ms, &a.sid).cmp(&(b.created_at_ms, &b.sid)));
    if open.iter().any(|t| !t.queued() && !t.fresh()) {
        return open.into_iter().filter(|t| t.fresh()).map(|t| (t, pause())).collect();
    }
    let (bad, ended_at) = tasks
        .iter()
        .filter(|t| t.started)
        .filter_map(|t| t.ended)
        .max_by_key(|(_, at)| *at)
        .map(|(outcome, at)| (outcome != Outcome::Succeeded, at))
        .unwrap_or((false, 0));
    // Waiting already when the last task ended badly.
    let held = |t: &Task| bad && t.created_at_ms < ended_at;
    // One of them the owner resumed by hand: the queue goes on from it.
    let resumed = open.iter().copied().find(|t| t.fresh() && held(t));
    let halted = resumed.is_none() && open.iter().any(|t| t.queued() && held(t));
    let head = if halted { None } else { resumed.or(open.first().copied()) };
    let mut out = Vec::new();
    for t in open {
        if head.is_some_and(|h| h.sid == t.sid) {
            if t.queued() {
                out.push((t, ControlCommand::Resume { reason: Some(QUEUE_RESUME_REASON.to_string()) }));
            }
        } else if t.fresh() {
            out.push((t, pause()));
        }
    }
    out
}

/// The queues of the serial conversations a host drives: which
/// conversations are serial, and what was told to which Work (not told
/// again while it has not taken it in).
#[derive(Default)]
pub struct SerialQueues {
    serial: Mutex<HashMap<String, bool>>,
    told: Mutex<HashMap<String, String>>,
}

impl SerialQueues {
    async fn serial(&self, agent: &dyn AgentStateClient, parent: &str) -> bool {
        if let Some(v) = self.serial.lock().expect("serial").get(parent) {
            return *v;
        }
        let read = async {
            let entry = agent.sessions().lookup(parent).await?;
            match entry {
                Some(e) => Ok::<_, crate::error::OpenDanError>(Some(
                    SessionDir::open(&e.location)?
                        .config()
                        .map(|c| crate::template::serial_work(&c.extensions))?,
                )),
                None => Ok(None),
            }
        };
        match read.await {
            Ok(Some(v)) => {
                self.serial.lock().expect("serial").insert(parent.to_string(), v);
                v
            }
            Ok(None) => false,
            Err(e) => {
                log::warn!("queue: whether session {parent} runs one task at a time: {e}");
                false
            }
        }
    }

    /// One look at the conversations of the unfinished Work among `entries`
    /// that this host (`who`) drives: the serial ones are told what [`plan`]
    /// says. Returns the Work told something, to be driven so that it takes
    /// it in.
    pub async fn look(&self, agent: &dyn AgentStateClient, who: &str, entries: &[RegistryEntry]) -> Vec<RegistryEntry> {
        let parents: BTreeSet<&str> = entries
            .iter()
            .filter(|e| e.kind == SessionKind::Work && e.driver.principal == who && e.status.run_state != RunState::Finished)
            .filter_map(|e| e.origin.as_ref().and_then(|o| o.parent_session.as_deref()))
            .collect();
        let mut told = Vec::new();
        for parent in parents {
            if !self.serial(agent, parent).await {
                continue;
            }
            match self.advance(agent, who, parent).await {
                Ok(mut t) => told.append(&mut t),
                Err(e) => log::warn!("queue of session {parent}: {e}"),
            }
        }
        told
    }

    async fn advance(&self, agent: &dyn AgentStateClient, who: &str, parent: &str) -> Result<Vec<RegistryEntry>> {
        let works: Vec<RegistryEntry> = agent
            .sessions()
            .children_of(&[parent.to_string()])
            .await?
            .into_iter()
            .filter(|e| e.kind == SessionKind::Work && e.driver.principal == who && !e.unreachable)
            .collect();
        let task = |e: &RegistryEntry| -> Result<Task> {
            let sd = SessionDir::open(&e.location)?;
            let (cfg, st) = (sd.config()?, sd.state()?);
            let ended = st
                .is_finished()
                .then(|| (st.outcome.unwrap_or(Outcome::Stopped), st.finished_at_ms.unwrap_or(st.updated_at_ms)));
            let idle = || crate::work_card::usage_of(&sd).0.rounds == 0;
            Ok(Task {
                sid: e.session_id.clone(),
                created_at_ms: cfg.session.created_at_ms,
                rev: st.rev,
                started: st.turn_seq > 0 && !(matches!(ended, Some((Outcome::Stopped, _))) && idle()),
                paused: st.paused.as_ref().map(|p| p.source),
                ended,
            })
        };
        let mut tasks = Vec::new();
        for e in works.iter().filter(|e| e.status.run_state != RunState::Finished) {
            tasks.push(task(e)?);
        }
        // The last one that ran: the newest of those that ended and started.
        let mut ended: Vec<&RegistryEntry> = works.iter().filter(|e| e.status.run_state == RunState::Finished).collect();
        ended.sort_by_key(|e| std::cmp::Reverse(e.status.updated_at_ms));
        for e in ended {
            match task(e) {
                Ok(t) if t.started => {
                    tasks.push(t);
                    break;
                }
                Ok(_) => {}
                Err(err) => log::warn!("queue of session {parent}: work {}: {err}", e.session_id),
            }
        }
        let mut out = Vec::new();
        {
            let mut told = self.told.lock().expect("told");
            told.retain(|sid, _| !works.iter().any(|e| &e.session_id == sid && e.status.run_state == RunState::Finished));
        }
        for (t, command) in plan(&tasks) {
            let what = command.name();
            let key = format!("{what}:queue:{}", t.rev);
            if self.told.lock().expect("told").get(&t.sid) == Some(&key) {
                continue;
            }
            let input = PostedInput::control(who, key.clone(), command);
            match agent.sessions().post_input(&t.sid, &input).await {
                Ok(_) => {
                    log::info!("queue of session {parent}: {what} {}", t.sid);
                    self.told.lock().expect("told").insert(t.sid.clone(), key);
                    if let Some(e) = works.iter().find(|e| e.session_id == t.sid) {
                        out.push(e.clone());
                    }
                }
                Err(err) => log::warn!("queue of session {parent}: work {} not told: {err}", t.sid),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(sid: &str, at: u64) -> Task {
        Task { sid: sid.into(), created_at_ms: at, rev: 1, started: false, paused: None, ended: None }
    }

    fn running(sid: &str, at: u64) -> Task {
        Task { started: true, ..task(sid, at) }
    }

    fn queued(sid: &str, at: u64) -> Task {
        Task { paused: Some(PauseSource::Queue), ..task(sid, at) }
    }

    fn ended(sid: &str, at: u64, outcome: Outcome, end: u64) -> Task {
        Task { started: true, ended: Some((outcome, end)), ..task(sid, at) }
    }

    fn said(tasks: &[Task]) -> Vec<(String, &'static str)> {
        plan(tasks).into_iter().map(|(t, c)| (t.sid.clone(), c.name())).collect()
    }

    fn pair(sid: &str, what: &'static str) -> (String, &'static str) {
        (sid.to_string(), what)
    }

    #[test]
    fn one_task_at_a_time_in_the_order_given() {
        assert_eq!(said(&[task("a", 1), task("b", 2)]), [pair("b", "pause")]);
        assert_eq!(said(&[running("a", 1), task("b", 2), task("c", 3)]), [pair("b", "pause"), pair("c", "pause")]);
        assert_eq!(said(&[running("a", 1), queued("b", 2)]), []);
        // The owner paused the task in progress, or a restart did: it has not ended.
        let held = Task { paused: Some(PauseSource::User), ..running("a", 1) };
        assert_eq!(said(&[held, queued("b", 2), task("c", 3)]), [pair("c", "pause")]);
        let interrupted = Task { paused: Some(PauseSource::Interrupted), ..task("a", 1) };
        assert_eq!(said(&[interrupted, task("c", 3)]), [pair("c", "pause")]);
    }

    #[test]
    fn the_next_one_goes_on_after_a_success_only() {
        assert_eq!(said(&[ended("a", 1, Outcome::Succeeded, 5), queued("b", 2), queued("c", 3)]), [pair("b", "resume")]);
        assert_eq!(said(&[ended("a", 1, Outcome::Failed, 5), queued("b", 2), queued("c", 3)]), []);
        assert_eq!(said(&[ended("a", 1, Outcome::Stopped, 5), queued("b", 2)]), []);
        // What is new waits behind a held queue.
        assert_eq!(said(&[ended("a", 1, Outcome::Failed, 5), queued("b", 2), task("d", 9)]), [pair("d", "pause")]);
        // The owner resumed the next one: the queue goes on from it.
        assert_eq!(said(&[ended("a", 1, Outcome::Failed, 5), task("b", 2), queued("c", 3), task("d", 9)]), [pair("d", "pause")]);
        // Nothing waited when it failed: the next task starts at once.
        assert_eq!(said(&[ended("a", 1, Outcome::Failed, 5), task("d", 9)]), []);
        assert_eq!(said(&[ended("a", 1, Outcome::Failed, 5), task("d", 9), task("e", 10)]), [pair("e", "pause")]);
        // A fresh task does not pass one that waits.
        assert_eq!(said(&[ended("a", 1, Outcome::Succeeded, 5), queued("b", 2), task("d", 9)]), [pair("b", "resume"), pair("d", "pause")]);
    }
}
