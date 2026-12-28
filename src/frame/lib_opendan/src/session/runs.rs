//! `runs/` — xllm's run directory layout (`run.json` + `snapshots/NNNN.json`
//! + `.lock`), reused verbatim so xllm can continue an unfinished native run.
//!
//! [`RunHandle`] is an executing run: it holds the run lock and implements the
//! commit primitives of §8.3 / §8.5:
//! - `publish_input_checkpoint`: snapshot fsync → run.json with
//!   `host_commit_pending` (inputs not committed to state.json yet);
//! - `complete_host_commit`: clear the gate after state.json was committed;
//! - `checkpoint_with_results`: snapshot fsync → run.json publishing the new
//!   snapshot pointer.
//!
//! What a run dispatched is read from its snapshots only: the waist
//! checkpoints before every tool call.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_tool::xllm::{FileLock as RunLockFile, RunRecord, RunStatus, RunStore};
use llm_context::state::LLMContextSnapshot;

use crate::error::{OpenDanError, RecoveryBlocked, Result};
use crate::protocol::ResultMeta;

#[derive(Debug, Clone)]
pub struct SessionRuns {
    dir: PathBuf,
    store: RunStore,
}

impl SessionRuns {
    pub fn new(dir: PathBuf) -> Self {
        let store = RunStore::disk(dir.clone());
        Self { dir, store }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn store(&self) -> &RunStore {
        &self.store
    }

    /// Run ids present on disk (directories only).
    pub fn list(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(OpenDanError::io(&self.dir, e)),
        };
        for e in entries.flatten() {
            if e.path().is_dir() {
                let name = e.file_name().to_string_lossy().to_string();
                if !name.starts_with('.') {
                    out.push(name);
                }
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn exists(&self, run_id: &str) -> bool {
        self.dir.join(run_id).is_dir()
    }

    pub fn record(&self, run_id: &str) -> Result<RunRecord> {
        Ok(self.store.read_record(run_id)?)
    }

    /// The background tasks a run noted (`host.extra.tasks`) that may still
    /// run: a `shell` task whose execution directory recorded its exit is
    /// over, whoever started it and whether or not anyone read its end.
    pub fn unsettled_tasks(&self, record: &RunRecord) -> Vec<String> {
        let noted: Vec<String> = record
            .host
            .as_ref()
            .and_then(|h| h.extra.get("tasks"))
            .and_then(|t| serde_json::from_value(t.clone()).ok())
            .unwrap_or_default();
        if noted.is_empty() {
            return noted;
        }
        let runs = self.list().unwrap_or_default();
        noted
            .into_iter()
            .filter(|task_id| {
                let Some(call) = task_id.strip_prefix("local:shell:") else {
                    return true;
                };
                let ended = runs.iter().any(|run| {
                    let exec = self.dir.join(run).join("exec").join(call);
                    agent_tool::llm_bash::read_exit_file(&exec).is_some()
                });
                !ended
            })
            .collect()
    }

    pub fn settle_background_task(&self, lease: &crate::lock::Lease, task_id: &str) -> Result<()> {
        lease.check()?;
        for id in self.list()? {
            let record = self.record(&id)?;
            if !record.status.is_terminal() { continue; }
            let tracked = record.host.as_ref().and_then(|h| h.extra.get("tasks"))
                .and_then(serde_json::Value::as_array)
                .is_some_and(|tasks| tasks.iter().any(|t| t.as_str() == Some(task_id)));
            if !tracked { continue; }
            let Some(_lock) = self.try_lock(&id)? else {
                return Err(OpenDanError::RunBusy { run_id: id });
            };
            let mut record = self.record(&id)?;
            if let Some(tasks) = record.host.as_mut().and_then(|h| h.extra.get_mut("tasks"))
                .and_then(serde_json::Value::as_array_mut)
            {
                tasks.retain(|t| t.as_str() != Some(task_id));
            }
            lease.fenced(|| Ok(self.store.write_record(&record)?))?;
        }
        Ok(())
    }

    /// Take the run execution lock (shared with xllm).
    pub fn try_lock(&self, run_id: &str) -> Result<Option<RunLockFile>> {
        Ok(self.store.lock_run(run_id)?)
    }

    /// Create a new run directory and lock it.
    pub fn create_locked(&self) -> Result<(String, RunLockFile)> {
        self.store.ensure_writable()?;
        for _ in 0..4 {
            let run_id = self.store.create_run()?;
            if let Some(lock) = self.store.lock_run(&run_id)? {
                return Ok((run_id, lock));
            }
        }
        Err(OpenDanError::Other(
            "cannot lock a freshly created run".into(),
        ))
    }

    /// Load a run for recovery: record + the published snapshot. Unsupported,
    /// corrupted or missing data blocks recovery (the run stays untouched).
    pub fn load_checked(&self, run_id: &str) -> Result<(RunRecord, Option<LLMContextSnapshot>)> {
        let blocked = |reason: String| {
            OpenDanError::RecoveryBlocked(RecoveryBlocked {
                reason,
                run_id: Some(run_id.to_string()),
                refs: vec![self.dir.join(run_id).display().to_string()],
            })
        };
        let record = self
            .store
            .read_record(run_id)
            .map_err(|e| blocked(format!("run record unusable: {e}")))?;
        if record.version != agent_tool::xllm::RUN_RECORD_VERSION {
            return Err(blocked(crate::error::pre_release_message(
                format!("run record {run_id}"),
                format!("version {}", record.version),
                agent_tool::xllm::RUN_RECORD_VERSION,
            )));
        }
        let snapshot = match record.latest_snapshot_idx {
            Some(idx) => Some(
                self.store
                    .get_snapshot(run_id, idx)
                    .map_err(|e| blocked(format!("published snapshot {idx} unusable: {e}")))?,
            ),
            None => None,
        };
        if let Some(s) = &snapshot {
            if s.state.snapshot_version != llm_context::SNAPSHOT_FORMAT_VERSION {
                return Err(blocked(crate::error::pre_release_message(
                    format!("snapshot of run {run_id}"),
                    format!("format version {}", s.state.snapshot_version),
                    llm_context::SNAPSHOT_FORMAT_VERSION,
                )));
            }
        }
        Ok((record, snapshot))
    }

    /// Remove a run directory. The caller holds the run lock and verified
    /// that no execution of it is still unconfirmed.
    /// The call a run that stopped unfinished may have left running: the
    /// first call without a result in its latest snapshot (no snapshot or a
    /// terminal run: none).
    pub fn in_flight(&self, run_id: &str) -> Result<Option<buckyos_api::AiToolCall>> {
        let record = self.record(run_id)?;
        if record.status.is_terminal() {
            return Ok(None);
        }
        let Some(idx) = record.latest_snapshot_idx else {
            return Ok(None);
        };
        let snapshot = self.store.get_snapshot(run_id, idx).map_err(|e| {
            OpenDanError::Other(format!("snapshot {idx} of run {run_id}: {e}"))
        })?;
        Ok(agent_tool::exec_tracking::in_flight_call(&snapshot))
    }

    pub fn remove_locked(&self, run_id: &str, _lock: &RunLockFile) -> Result<()> {
        Ok(self.store.remove_run(run_id)?)
    }
}

/// The host's recorded end-of-run decision, if any.
pub fn finish_info(record: &RunRecord) -> Option<serde_json::Value> {
    record
        .host
        .as_ref()
        .and_then(|h| h.extra.get("finish"))
        .filter(|v| !v.is_null())
        .cloned()
}

/// An executing run: record in memory, run lock held.
#[derive(Clone)]
pub struct RunHandle {
    run_id: String,
    store: RunStore,
    record: Arc<Mutex<RunRecord>>,
    lock: Arc<RunLockFile>,
}

impl std::fmt::Debug for RunHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunHandle").field("run_id", &self.run_id).finish()
    }
}

/// run.json `host.extra` key of [`RunHandle::results`].
pub const EXTRA_RESULTS: &str = "results";

/// [`RunHandle::results`] of a record.
pub fn run_results(record: &RunRecord) -> std::collections::BTreeMap<String, ResultMeta> {
    record
        .host
        .as_ref()
        .and_then(|h| h.extra.get(EXTRA_RESULTS))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

impl RunHandle {
    pub fn new(store: RunStore, record: RunRecord, lock: RunLockFile) -> Self {
        Self {
            run_id: record.run_id.clone(),
            store,
            record: Arc::new(Mutex::new(record)),
            lock: Arc::new(lock),
        }
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn lock_file(&self) -> &RunLockFile {
        &self.lock
    }

    pub fn record(&self) -> RunRecord {
        self.record.lock().expect("run record lock").clone()
    }

    fn update(&self, f: impl FnOnce(&mut RunRecord)) -> Result<()> {
        let mut rec = self.record.lock().expect("run record lock");
        let mut next = rec.clone();
        f(&mut next);
        next.updated_at_ms = crate::now_ms();
        next.pid = std::process::id();
        self.store.write_record(&next)?;
        *rec = next;
        Ok(())
    }

    /// Persist the record as is (e.g. first write of a new run).
    pub fn write(&self) -> Result<()> {
        self.update(|_| {})
    }

    /// The envelope meta of the results this run's context shows in full
    /// (`host.extra.results`, by call id): the seeds its history brought
    /// (keys only) and its own results. Changed in memory; the next record
    /// write (every checkpoint) persists it with the snapshot that holds the
    /// result.
    pub fn results(&self) -> std::collections::BTreeMap<String, ResultMeta> {
        run_results(&self.record())
    }

    pub fn note_result(&self, call_id: &str, meta: ResultMeta) {
        let mut rec = self.record.lock().expect("run record lock");
        if let Some(h) = rec.host.as_mut() {
            if !h.extra.is_object() {
                h.extra = serde_json::json!({});
            }
            if !h.extra[EXTRA_RESULTS].is_object() {
                h.extra[EXTRA_RESULTS] = serde_json::json!({});
            }
            h.extra[EXTRA_RESULTS][call_id] = serde_json::to_value(meta).unwrap_or_default();
        }
    }

    /// A rewritten context: what its history shows in full replaces it all.
    pub fn set_results(&self, results: &std::collections::BTreeMap<String, ResultMeta>) {
        let mut rec = self.record.lock().expect("run record lock");
        if let Some(h) = rec.host.as_mut() {
            if !h.extra.is_object() {
                h.extra = serde_json::json!({});
            }
            h.extra[EXTRA_RESULTS] = serde_json::to_value(results).unwrap_or_default();
        }
    }

    /// § 8.3 ①②: snapshot (fsync) then run.json publishing the pointer and
    /// the host commit gate. No inference / tool may start until
    /// [`Self::complete_host_commit`].
    pub fn publish_input_checkpoint(
        &self,
        snapshot: &LLMContextSnapshot,
        input_seq: u64,
    ) -> Result<u32> {
        let idx = self.store.put_snapshot(&self.run_id, snapshot)?;
        self.update(|r| {
            r.latest_snapshot_idx = Some(idx);
            r.host_commit_pending = Some(input_seq);
            r.status = RunStatus::Running;
            r.handover = None;
            // A run kept for its work goes on with this input.
            if let Some(o) = r.host.as_mut().and_then(|h| h.extra.as_object_mut()) {
                o.remove("kept");
            }
        })?;
        Ok(idx)
    }

    /// The run is kept for the work it started (paused, not ended): the
    /// decision is recorded with the snapshot (`host.extra.kept`), so a
    /// crash before state took it over redoes it instead of inferring again.
    pub fn checkpoint_kept(
        &self,
        snapshot: &LLMContextSnapshot,
        kept: serde_json::Value,
    ) -> Result<u32> {
        let idx = self.store.put_snapshot(&self.run_id, snapshot)?;
        self.update(|r| {
            r.latest_snapshot_idx = Some(idx);
            r.status = RunStatus::Paused;
            if let Some(h) = r.host.as_mut() {
                if !h.extra.is_object() {
                    h.extra = serde_json::json!({});
                }
                h.extra["kept"] = kept;
            }
        })?;
        Ok(idx)
    }

    /// The keep decision recorded with the latest snapshot, if any.
    pub fn kept(&self) -> Option<serde_json::Value> {
        self.record()
            .host
            .as_ref()
            .and_then(|h| h.extra.get("kept"))
            .filter(|v| !v.is_null())
            .cloned()
    }

    /// § 8.3 ④: clear the gate after state.json committed the batch.
    pub fn complete_host_commit(&self) -> Result<()> {
        if self.record.lock().expect("run record lock").host_commit_pending.is_none() {
            return Ok(());
        }
        self.update(|r| r.host_commit_pending = None)
    }

    pub fn host_commit_pending(&self) -> Option<u64> {
        self.record.lock().expect("run record lock").host_commit_pending
    }

    /// Execution admission (§8.5): the host input gate must be clear.
    pub fn require_execution_admitted(&self) -> Result<()> {
        match self.host_commit_pending() {
            None => Ok(()),
            Some(seq) => Err(OpenDanError::blocked(
                format!("input batch {seq} is not committed yet"),
                Some(&self.run_id),
            )),
        }
    }

    /// § 8.5: results and snapshot first, then one atomic run.json write
    /// publishing the pointer and the status. Failure stops progress (the
    /// caller propagates it).
    pub fn checkpoint_with_results(
        &self,
        snapshot: &LLMContextSnapshot,
        status: Option<RunStatus>,
    ) -> Result<u32> {
        let idx = self.store.put_snapshot(&self.run_id, snapshot)?;
        self.update(|r| {
            r.latest_snapshot_idx = Some(idx);
            if let Some(s) = status {
                r.status = s;
            }
        })?;
        Ok(idx)
    }

    /// Like [`Self::checkpoint_with_results`], and in the same run.json write
    /// record the host's end-of-run decision (`host.extra.finish`) so a redo
    /// of the finish after a crash reaches the same result.
    pub fn checkpoint_finish(
        &self,
        snapshot: &LLMContextSnapshot,
        status: RunStatus,
        finish: serde_json::Value,
    ) -> Result<u32> {
        let idx = self.store.put_snapshot(&self.run_id, snapshot)?;
        self.update(|r| {
            r.latest_snapshot_idx = Some(idx);
            r.status = status;
            if let Some(h) = r.host.as_mut() {
                if !h.extra.is_object() {
                    h.extra = serde_json::json!({});
                }
                h.extra["finish"] = finish;
            }
        })?;
        Ok(idx)
    }

    /// A tool result referred to a background task: `running` — the task
    /// continues after the call (`host.extra.tasks` gains it); otherwise the
    /// LLM saw its end and the note is dropped. The list is what the session
    /// keeps following when the run ends, also when that end is redone after
    /// a crash.
    /// `brief`: what the call was (`{tool, what, intent}`), kept for the
    /// input that brings the task's end back (`host.extra.task_briefs`).
    pub fn note_task(
        &self,
        task_id: &str,
        running: bool,
        call_id: &str,
        brief: Option<serde_json::Value>,
    ) -> Result<()> {
        let noted = self.noted_tasks();
        if noted.iter().any(|t| t == task_id) == running {
            return Ok(());
        }
        self.update(|r| {
            if let Some(h) = r.host.as_mut() {
                if !h.extra.is_object() {
                    h.extra = serde_json::json!({});
                }
                let mut tasks: Vec<String> = noted.clone();
                tasks.retain(|t| t != task_id);
                if running {
                    tasks.push(task_id.to_string());
                    if !h.extra["task_calls"].is_object() {
                        h.extra["task_calls"] = serde_json::json!({});
                    }
                    h.extra["task_calls"][task_id] = serde_json::json!(call_id);
                    if let Some(b) = &brief {
                        if !h.extra["task_briefs"].is_object() {
                            h.extra["task_briefs"] = serde_json::json!({});
                        }
                        h.extra["task_briefs"][task_id] = b.clone();
                    }
                }
                h.extra["tasks"] = serde_json::json!(tasks);
            }
        })
    }

    /// A sub context call this run made (`call_behavior` or a behavior's
    /// named function): the session hands over to it when the run's segment
    /// ends (`host.extra.sub_call`). `None` clears it.
    pub fn set_sub_call(&self, call: Option<&crate::protocol::ChildCall>) -> Result<()> {
        let value = match call {
            Some(c) => serde_json::to_value(c).map_err(|e| OpenDanError::Other(e.to_string()))?,
            None => serde_json::Value::Null,
        };
        self.update(|r| {
            if let Some(h) = r.host.as_mut() {
                if !h.extra.is_object() {
                    h.extra = serde_json::json!({});
                }
                if value.is_null() {
                    if let Some(o) = h.extra.as_object_mut() {
                        o.remove("sub_call");
                    }
                } else {
                    h.extra["sub_call"] = value;
                }
            }
        })
    }

    pub fn sub_call(&self) -> Option<crate::protocol::ChildCall> {
        self.record()
            .host
            .as_ref()
            .and_then(|h| h.extra.get("sub_call"))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// The run's latest published snapshot.
    pub fn latest_snapshot(&self) -> Result<Option<LLMContextSnapshot>> {
        let Some(idx) = self.record().latest_snapshot_idx else {
            return Ok(None);
        };
        self.store
            .get_snapshot(&self.run_id, idx)
            .map(Some)
            .map_err(|e| OpenDanError::Other(format!("snapshot {idx} of run {}: {e}", self.run_id)))
    }

    /// Background tasks of the run whose end the LLM has not seen.
    pub fn noted_tasks(&self) -> Vec<String> {
        self.record()
            .host
            .as_ref()
            .and_then(|h| h.extra.get("tasks"))
            .and_then(|t| serde_json::from_value(t.clone()).ok())
            .unwrap_or_default()
    }

    /// The finished user task was shared (or decided not to be) as the
    /// agent's post (`host.extra.shared`): never asked again on a redo.
    pub fn mark_shared(&self) -> Result<()> {
        self.update(|r| {
            if let Some(h) = r.host.as_mut() {
                if !h.extra.is_object() {
                    h.extra = serde_json::json!({});
                }
                h.extra["shared"] = serde_json::json!(true);
            }
        })
    }

    /// A mid-run rewrite at the context limit (run.json `compactions`).
    pub fn count_compaction(&self) -> Result<()> {
        self.update(|r| r.compactions += 1)
    }

    pub fn shared(&self) -> bool {
        self.record()
            .host
            .as_ref()
            .and_then(|h| h.extra.get("shared"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub fn reports(&self) -> Result<Vec<crate::protocol::ReportSubmission>> {
        let record = self.record();
        let Some(value) = record.host.as_ref().and_then(|h| h.extra.get("reports")) else {
            return Ok(Vec::new());
        };
        serde_json::from_value(value.clone()).map_err(|e| {
            OpenDanError::blocked(format!("invalid report journal: {e}"), Some(&self.run_id))
        })
    }

    pub fn save_report(&self, submission: &crate::protocol::ReportSubmission) -> Result<()> {
        let mut reports = self.reports()?;
        if let Some(old) = reports.iter().find(|r| r.id == submission.id) {
            if old == submission {
                return Ok(());
            }
            return Err(OpenDanError::InvalidArgument(
                "report identity already submitted".into(),
            ));
        }
        reports.push(submission.clone());
        let value =
            serde_json::to_value(reports).map_err(|e| OpenDanError::Other(e.to_string()))?;
        self.update(|r| {
            if let Some(h) = r.host.as_mut() {
                if !h.extra.is_object() {
                    h.extra = serde_json::json!({});
                }
                h.extra["reports"] = value;
            }
        })
    }

    /// The final report is a progress report after all: the run goes on.
    pub fn reopen_final_report(&self) -> Result<()> {
        let mut reports = self.reports()?;
        for r in &mut reports {
            r.is_end = false;
            r.outcome = None;
        }
        let value =
            serde_json::to_value(reports).map_err(|e| OpenDanError::Other(e.to_string()))?;
        self.update(|r| {
            if let Some(h) = r.host.as_mut() {
                h.extra["reports"] = value;
            }
        })
    }

    pub fn set_status(
        &self,
        status: RunStatus,
        last_error: Option<agent_tool::xllm::RunErrorRecord>,
    ) -> Result<()> {
        self.update(|r| {
            r.status = status;
            if last_error.is_some() {
                r.last_error = last_error;
            }
            if status == RunStatus::Running {
                // Executing again: the hand-over it stopped at was committed.
                r.handover = None;
            }
        })
    }

    /// The run yields at a behavior hand-over (`next_behavior = target`):
    /// snapshot and, in the same run.json write, the non-terminal hand-over
    /// record. Whoever recovers the session commits the transfer exactly
    /// once from it; no executor infers on the run meanwhile.
    pub fn checkpoint_handover(&self, snapshot: &LLMContextSnapshot, target: &str) -> Result<u32> {
        let idx = self.store.put_snapshot(&self.run_id, snapshot)?;
        self.update(|r| {
            r.latest_snapshot_idx = Some(idx);
            r.status = RunStatus::Paused;
            r.handover = Some(agent_tool::xllm::RunHandover {
                next_behavior: target.to_string(),
                at_ms: crate::now_ms(),
            });
        })?;
        Ok(idx)
    }

    /// Record the run's cumulative context usage and add the Rounds
    /// (`llm_requests`) made since the previous call: run.json
    /// `usage.llm_requests` sums every executor's calls and is never reset.
    pub fn record_usage(
        &self,
        usage: Option<&buckyos_api::AiUsage>,
        llm_requests: u64,
    ) -> Result<()> {
        let usage = usage.cloned();
        self.update(|r| {
            if let Some(u) = usage {
                r.usage.main = Some(u);
            }
            r.usage.llm_requests += llm_requests;
        })
    }

    /// Drop old snapshots, keeping the latest few (§8.7 X1).
    pub fn prune(&self, keep_latest: usize) -> Result<usize> {
        let keep: Vec<u32> = self
            .record
            .lock()
            .expect("run record lock")
            .latest_snapshot_idx
            .into_iter()
            .collect();
        Ok(self.store.prune_snapshots(&self.run_id, &keep, keep_latest)?)
    }
}
