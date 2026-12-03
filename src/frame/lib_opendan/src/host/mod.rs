//! Hosting sessions in one process (xAgent §4.12, §5.2.1, §9.6): the
//! per-session runner dependencies, the driver of sub sessions and the
//! resident loop. A host never writes another session's state: everything
//! goes through that session's own `drive`, under its own lease.

pub mod goals;
pub mod maintenance;
pub mod queue;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_tool::xllm::XllmDeps;

use crate::bridge::EventBridge;
use crate::channel::{InputChannelFactory, Waker};
use crate::error::Result;
use crate::protocol::*;
use crate::runner::{
    drive, DriveResult, RunnerDeps, RunnerOptions, SessionAssembler, StopSignal, StopWhen,
};
use crate::session::SessionDir;
use crate::state::AgentStateClient;

/// What the sessions driven by one process share. The runtime is not among
/// them: every session gets its own, built from its configuration
/// ([`crate::runtime::runtime_for_session`]).
#[derive(Clone)]
pub struct HostDeps {
    pub who: String,
    pub agent: Arc<dyn AgentStateClient>,
    pub inputs: Arc<dyn InputChannelFactory>,
    pub waker: Arc<dyn Waker>,
    pub xllm: XllmDeps,
    pub assembler: Arc<dyn SessionAssembler>,
    /// Executable wrapped as `agent-session` in each session's bin.
    pub session_cli: Option<PathBuf>,
    /// Further commands of the host in each session's bin.
    pub session_helpers: Vec<crate::runtime::bin_overlay::SessionHelper>,
    pub app_tools: Vec<String>,
    /// Where the window of a run's model is looked up.
    pub context_windows: Option<Arc<dyn crate::runner::ContextWindowSource>>,
    pub options: RunnerOptions,
    /// Sub sessions driven at the same time.
    pub max_child_concurrency: usize,
    /// Producers started for the sessions being served.
    pub bridges: Vec<Arc<dyn EventBridge>>,
    /// Where the replies of the sessions leave the process.
    pub outbound: Option<Arc<dyn crate::runner::OutboundSink>>,
    /// Where report artifacts become objects.
    pub objects: Option<Arc<dyn crate::runner::ObjectStore>>,
    /// The task service Turns are reported to (`None`: no tasks).
    pub turn_tasks: Option<Arc<dyn crate::runner::TurnTaskSink>>,
    /// Where a Work's questions to the user go (`None`: a Work cannot ask).
    pub notify: Option<Arc<dyn crate::notify::NotifyHost>>,
    /// Where a finished user task is shared as the agent's own post
    /// (`None`: nothing is shared).
    pub share: Option<Arc<dyn crate::share::ShareHost>>,
    /// Binding identity required of the sessions driven directly (not of
    /// their sub sessions).
    pub runtime_id: Option<String>,
    /// Told of every reported state change of the sessions it drives (the host publishes their object events).
    pub notifier: Option<Arc<dyn crate::channel::Notifier>>,
}

impl HostDeps {
    /// Runner dependencies of one session (its own runtime, its own stop
    /// signal).
    pub async fn runner_deps(&self, sd: &SessionDir, stop: StopSignal) -> Result<RunnerDeps> {
        let cfg = sd.config()?;
        let runtime = crate::runtime::runtime_for_session(
            sd,
            &cfg,
            self.agent.as_ref(),
            self.runtime_id.as_deref(),
            &self.xllm,
        )
        .await?;
        let mut deps = RunnerDeps::new(
            &self.who,
            self.agent.clone(),
            self.inputs.clone(),
            runtime,
            self.xllm.clone(),
        )
        .with_waker(self.waker.clone())
        .with_assembler(self.assembler.clone())
        .with_options(self.options.clone());
        deps.session_cli = self.session_cli.clone();
        deps.session_helpers = self.session_helpers.clone();
        deps.app_tools = self.app_tools.clone();
        deps.context_windows = self.context_windows.clone();
        deps.outbound = self.outbound.clone();
        deps.objects = self.objects.clone();
        deps.turn_tasks = self.turn_tasks.clone();
        deps.notify = self.notify.clone();
        deps.share = self.share.clone();
        if let Some(notifier) = &self.notifier {
            deps.notifier = notifier.clone();
        }
        deps.stop = stop;
        Ok(deps)
    }

    async fn drive(
        &self,
        sd: &SessionDir,
        until: StopWhen,
        stop: StopSignal,
        recovering: Option<Arc<crate::runner::Recovering>>,
    ) -> DriveResult {
        match self.runner_deps(sd, stop).await {
            Ok(mut deps) => {
                deps.recovering = recovering;
                drive(sd, &deps, until).await
            }
            Err(e) => DriveResult::BindFailed { error: e.to_json() },
        }
    }
}

struct Child {
    task: tokio::task::JoinHandle<DriveResult>,
    stop: StopSignal,
}

/// Whether a session that is not finished is stopped from above: a sub
/// session with its stopped parent, a reporting one with its finished
/// parent (nobody hears it any more); a Goal's Work with its Goal
/// (archived), never with the epoch that created it (a restart keeps it
/// running).
pub async fn stopped_from_above(
    agent: &dyn AgentStateClient,
    e: &RegistryEntry,
) -> Result<bool> {
    if e.status.run_state == RunState::Finished {
        return Ok(false);
    }
    if let Some(g) = e.origin.as_ref().and_then(|o| o.goal.as_ref()) {
        return Ok(match agent.goals().get(&g.goal_id).await? {
            Some(goal) => goal.status == GoalStatus::Archived,
            None => true,
        });
    }
    let reports = e
        .origin
        .as_ref()
        .and_then(|o| o.report)
        .is_some_and(|r| r != ReportMode::None);
    match e.origin.as_ref().and_then(|o| o.parent_session.clone()) {
        Some(p) => Ok(agent.sessions().lookup(&p).await?.is_some_and(|p| {
            p.status.outcome == Some(Outcome::Stopped)
                || (reports && p.status.run_state == RunState::Finished)
        })),
        None => Ok(false),
    }
}

/// Advances the sub sessions of the sessions this process drives (and their
/// sub sessions). Each one runs under its own lease, in parallel with its
/// parent; stopping the host stops these tasks, never the committed state.
#[derive(Clone)]
pub struct ChildDriver {
    host: HostDeps,
    running: Arc<Mutex<HashMap<String, Child>>>,
    /// Last result per sub session that is not being driven right now.
    results: Arc<Mutex<HashMap<String, DriveResult>>>,
    /// When a sub session waiting for an answer without a queue was looked
    /// at last.
    checked: Arc<Mutex<HashMap<String, Instant>>>,
    /// The Work of conversations that run one task at a time.
    queues: Arc<queue::SerialQueues>,
}

impl ChildDriver {
    pub fn new(mut host: HostDeps) -> Self {
        host.runtime_id = None;
        Self {
            host,
            running: Arc::new(Mutex::new(HashMap::new())),
            results: Arc::new(Mutex::new(HashMap::new())),
            checked: Arc::new(Mutex::new(HashMap::new())),
            queues: Arc::new(queue::SerialQueues::default()),
        }
    }

    fn reap(&self) {
        let mut running = self.running.lock().expect("children");
        let done: Vec<String> = running
            .iter()
            .filter(|(_, c)| c.task.is_finished())
            .map(|(k, _)| k.clone())
            .collect();
        for sid in done {
            running.remove(&sid);
        }
    }

    /// Sub sessions being driven right now.
    pub fn busy(&self) -> usize {
        self.reap();
        self.running.lock().expect("children").len()
    }

    /// Whether the drive of `e` could advance it now.
    fn advanceable(&self, e: &RegistryEntry, parent_stopped: bool) -> bool {
        if e.status.run_state == RunState::Finished {
            // A queued `decide` is applied by the driver after the finish.
            return e.status.pending_decision.is_some()
                && !matches!(
                    self.results.lock().expect("results").get(&e.session_id),
                    Some(DriveResult::Finished { .. })
                );
        }
        if parent_stopped {
            return true;
        }
        // Backing off after retryable errors: driven again when its retry is
        // due, not every tick (and it takes no slot meanwhile).
        if e
            .status
            .retry_not_before_ms
            .is_some_and(|t| crate::now_ms() < t)
        {
            return false;
        }
        match self.results.lock().expect("results").get(&e.session_id) {
            // Blocked for a reason another drive cannot remove.
            Some(
                DriveResult::NotDriver { .. }
                | DriveResult::Unregistered
                | DriveResult::RecoveryBlocked(_),
            ) => false,
            Some(DriveResult::BindFailed { error }) if error["recoverable"] != true => false,
            // Waiting for input it has no channel for: only its parent's
            // answer (a new session input) or the answer to a question it
            // asked through a notification can change that; the latter is
            // looked at again every `recheck`.
            _ => {
                if !(e.status.run_state == RunState::Waiting
                    && e.status.needs_input
                    && e.input_queue.is_none())
                {
                    return true;
                }
                if self.host.notify.is_none() {
                    return false;
                }
                let mut checked = self.checked.lock().expect("checked");
                match checked.get(&e.session_id) {
                    Some(t) if t.elapsed() < self.recheck() => false,
                    _ => {
                        checked.insert(e.session_id.clone(), Instant::now());
                        true
                    }
                }
            }
        }
    }

    fn recheck(&self) -> Duration {
        self.host.options.poll_interval.saturating_mul(6)
    }

    /// One look at the registry: every sub session of `roots` (transitively)
    /// that this identity drives, is not finished and is not being driven
    /// gets a drive — after the queues of the conversations that run one
    /// task at a time told their Work what to wait for ([`queue`]). `true`:
    /// something is running or was started.
    pub async fn tick(&self, roots: &[String]) -> Result<bool> {
        self.reap();
        let mut parents: Vec<String> = roots.to_vec();
        let mut descendants = Vec::new();
        let mut seen = 0;
        while seen < parents.len() {
            let level: Vec<String> = parents[seen..].to_vec();
            seen = parents.len();
            for entry in self.host.agent.sessions().children_of(&level).await? {
                if !parents.contains(&entry.session_id) {
                    parents.push(entry.session_id.clone());
                    descendants.push(entry);
                }
            }
        }
        self.queues.look(self.host.agent.as_ref(), &self.host.who, &descendants).await;
        for e in descendants.into_iter().rev() {
            if e.driver.principal != self.host.who {
                continue;
            }
            let parent_stopped = stopped_from_above(self.host.agent.as_ref(), &e).await?;
            {
                let running = self.running.lock().expect("children");
                if let Some(c) = running.get(&e.session_id) {
                    // A stopped parent stops the sub sessions this host
                    // drives (a sub session without a queue has no other
                    // way to hear it).
                    if parent_stopped {
                        c.stop.request();
                    }
                    continue;
                }
                if running.len() >= self.host.max_child_concurrency.max(1) {
                    continue;
                }
            }
            if !self.advanceable(&e, parent_stopped) {
                continue;
            }
            let Ok(sd) = SessionDir::open(&e.location) else {
                continue;
            };
            let stop = StopSignal::default();
            if parent_stopped && e.status.run_state != RunState::Finished {
                stop.request();
            }
            let host = self.host.clone();
            let results = self.results.clone();
            let child_stop = stop.clone();
            let sid = e.session_id.clone();
            let task = tokio::spawn(async move {
                let r = host.drive(&sd, StopWhen::Idle, child_stop, None).await;
                results.lock().expect("results").insert(sid, r.clone());
                r
            });
            self.running
                .lock()
                .expect("children")
                .insert(e.session_id.clone(), Child { task, stop });
        }
        Ok(self.busy() > 0)
    }

    /// Sub sessions of `roots` (transitively) that are not finished.
    pub async fn unfinished(&self, roots: &[String]) -> Result<Vec<String>> {
        let mut parents: Vec<String> = roots.to_vec();
        let mut out = Vec::new();
        let mut seen = 0;
        while seen < parents.len() {
            let level: Vec<String> = parents[seen..].to_vec();
            seen = parents.len();
            for e in self.host.agent.sessions().children_of(&level).await? {
                if !parents.contains(&e.session_id) {
                    parents.push(e.session_id.clone());
                    if e.status.run_state != RunState::Finished {
                        out.push(e.session_id.clone());
                    }
                }
            }
        }
        Ok(out)
    }

    /// Keep driving until no sub session of `roots` is running or can be
    /// advanced, or `max` passed.
    pub async fn settle(&self, roots: &[String], max: Duration) -> Result<()> {
        let started = Instant::now();
        loop {
            let active = self.tick(roots).await?;
            if !active || started.elapsed() >= max {
                return Ok(());
            }
            tokio::time::sleep(self.host.options.poll_interval.min(Duration::from_millis(200)))
                .await;
        }
    }

    /// Stop the driving tasks of this process (committed state stays).
    pub async fn shutdown(&self) {
        let children: Vec<Child> = self
            .running
            .lock()
            .expect("children")
            .drain()
            .map(|(_, c)| c)
            .collect();
        for c in children {
            c.task.abort();
            let _ = c.task.await;
        }
    }
}

/// Result of [`run_session`].
#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub result: DriveResult,
    /// Sub sessions that are not finished when the call returns: registered
    /// and committed, to be taken over by a resident host.
    pub children: Vec<String>,
}

/// Drive one session until `until`, advancing the sub sessions it creates
/// in the same process. Afterwards the sub sessions are driven on until
/// they are idle or finished, unless `detach_children`.
pub async fn run_session(
    host: &HostDeps,
    sd: &SessionDir,
    until: StopWhen,
    stop: StopSignal,
    detach_children: bool,
) -> RunOutcome {
    let children = ChildDriver::new(host.clone());
    let roots = vec![sd.sid().to_string()];
    // Sub sessions are registered by tool calls while the parent runs: the
    // registry is polled independently of the parent's commits.
    let ticker = {
        let children = children.clone();
        let roots = roots.clone();
        let pause = host.options.poll_interval.min(Duration::from_secs(1));
        tokio::spawn(async move {
            loop {
                if let Err(e) = children.tick(&roots).await {
                    log::warn!("sub session driver: {e}");
                }
                tokio::time::sleep(pause).await;
            }
        })
    };
    let started = Instant::now();
    let mut stalled_busy = 0;
    let result = loop {
        let result = host.drive(sd, until, stop.clone(), None).await;
        if detach_children
            || !matches!(
                result,
                DriveResult::Idle { .. }
                    | DriveResult::TurnOpen { .. }
                    | DriveResult::Busy { .. }
                    | DriveResult::RunBusy { .. }
            )
        {
            break result;
        }
        let waiting = match (sd.config(), sd.state()) {
            (Ok(cfg), Ok(state)) => {
                crate::runtime::workspace_waiting_children(host.agent.as_ref(), &cfg, &state)
                    .await
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        if waiting.is_empty() || started.elapsed() >= host.options.max_wait {
            break result;
        }
        if matches!(
            result,
            DriveResult::Busy { .. } | DriveResult::RunBusy { .. }
        ) {
            if children.busy() == 0
                && waiting
                    .iter()
                    .all(|child| child.status.run_state == RunState::Finished)
            {
                stalled_busy += 1;
                if stalled_busy > 1 {
                    break result;
                }
            }
            tokio::time::sleep(host.options.poll_interval.min(Duration::from_millis(50))).await;
        } else {
            stalled_busy = 0;
        }
        loop {
            if started.elapsed() >= host.options.max_wait {
                break;
            }
            if stop.requested() {
                for child in children.running.lock().expect("children").values() {
                    child.stop.request();
                }
                tokio::time::sleep(host.options.poll_interval.min(Duration::from_millis(20))).await;
                break;
            }
            if children.busy() == 0 {
                let mut changed = false;
                for child in &waiting {
                    if host
                        .agent
                        .sessions()
                        .lookup(&child.session_id)
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|current| {
                            current.status.rev > child.status.rev
                                || current.status.run_state == RunState::Finished
                        })
                    {
                        changed = true;
                    }
                }
                if changed {
                    break;
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(host.options.poll_interval.min(Duration::from_millis(50))) => {}
                _ = stop.wait() => {}
            }
        }
        if started.elapsed() >= host.options.max_wait {
            break result;
        }
    };
    ticker.abort();
    let _ = ticker.await;
    if !detach_children {
        if let Err(e) = children
            .settle(
                &roots,
                host.options.max_wait.saturating_sub(started.elapsed()),
            )
            .await
        {
            log::warn!("sub session driver: {e}");
        }
    }
    children.shutdown().await;
    let unfinished = children.unfinished(&roots).await.unwrap_or_default();
    RunOutcome {
        result,
        children: unfinished,
    }
}

/// Whether an idle session still has work only a living host advances
/// (waiting on tools / sub sessions, followed tasks, pulled subscriptions).
fn has_pending_work(sd: &SessionDir) -> bool {
    let (Ok(state), Ok(cfg)) = (sd.state(), sd.config()) else {
        return false;
    };
    !state.watched_tasks.is_empty()
        || crate::runner::has_pending_outbound(&state)
        || crate::runner::has_pending_turn_tasks(&state)
        || state.follows_work()
        || cfg
            .subscriptions
            .iter()
            .any(|s| matches!(s.source, SubscriptionSource::Session { .. }))
}

struct BridgeSet {
    rev: u64,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl BridgeSet {
    fn stop(&mut self) {
        for t in self.tasks.drain(..) {
            t.abort();
        }
    }
}

fn start_bridges(host: &HostDeps, cfg: &SessionConfig) -> BridgeSet {
    let mut tasks = Vec::new();
    if cfg.channels.kmsg().is_some() {
        for b in host.bridges.iter().filter(|b| b.wants(cfg)) {
            let b = b.clone();
            let cfg = cfg.clone();
            tasks.push(tokio::spawn(async move {
                let sid = cfg.session.session_id.clone();
                if let Err(e) = b.run(cfg).await {
                    log::warn!("event bridge of {sid}: {e}");
                }
            }));
        }
    }
    BridgeSet {
        rev: cfg.config_rev,
        tasks,
    }
}

/// Serve one session until it finishes, is stopped, cannot be driven by
/// this host, or was idle without pending work for `idle_unload`.
async fn serve_one(
    host: HostDeps,
    sd: SessionDir,
    stop: StopSignal,
    idle_unload: Option<Duration>,
    observer: Option<Arc<dyn Fn(&DriveResult) + Send + Sync>>,
    recovering: Option<Arc<crate::runner::Recovering>>,
) -> DriveResult {
    let mut bridges: Option<BridgeSet> = None;
    let mut idle_since: Option<Instant> = None;
    let mut backoff = host.options.poll_interval;
    let mut waiting = false;
    let result = loop {
        if let Ok(cfg) = sd.config() {
            // Bridges live across drives; a changed configuration
            // (subscriptions) restarts them.
            if bridges.as_ref().map(|b| b.rev) != Some(cfg.config_rev) {
                if let Some(mut b) = bridges.take() {
                    b.stop();
                }
                bridges = Some(start_bridges(&host, &cfg));
            }
        }
        let r = host.drive(&sd, StopWhen::Idle, stop.clone(), recovering.clone()).await;
        if let Some(o) = &observer {
            o(&r);
        }
        let busy = matches!(
            r,
            DriveResult::Busy { .. } | DriveResult::RunBusy { .. } | DriveResult::LeaseLost
        );
        if busy && !waiting {
            log::warn!(
                "session {}: cannot be advanced yet: {}",
                sd.sid(),
                serde_json::to_string(&r).unwrap_or_default()
            );
        }
        waiting = busy;
        let pause = match &r {
            DriveResult::Finished { .. } => {
                // Controls queued for a finished session (decide) were
                // applied by this drive.
                break r;
            }
            DriveResult::BindFailed { error } => {
                log::warn!("session {}: binding failed: {error}", sd.sid());
                if error["recoverable"] != true {
                    break r;
                }
                backoff = (backoff * 2).min(Duration::from_secs(60));
                backoff
            }
            DriveResult::NotDriver { .. }
            | DriveResult::Unregistered
            | DriveResult::RecoveryBlocked(_) => break r,
            DriveResult::Busy { .. } | DriveResult::RunBusy { .. } | DriveResult::LeaseLost => {
                backoff = (backoff * 2).min(Duration::from_secs(30));
                backoff
            }
            DriveResult::Error { error, .. } => {
                let retry = error.get("recoverable").and_then(|v| v.as_bool()).unwrap_or(false);
                log::warn!("session {}: {error}", sd.sid());
                if !retry {
                    break r;
                }
                backoff = (backoff * 2).min(Duration::from_secs(60));
                backoff
            }
            _ => {
                backoff = host.options.poll_interval;
                if has_pending_work(&sd) {
                    idle_since = None;
                } else {
                    let since = *idle_since.get_or_insert_with(Instant::now);
                    if idle_unload.is_some_and(|d| since.elapsed() >= d) {
                        break r;
                    }
                }
                host.options.poll_interval
            }
        };
        if stop.requested() {
            break r;
        }
        let wake = sd.config().ok().and_then(|c| c.channels.wake_event);
        tokio::select! {
            _ = host.waker.wait(wake.as_deref(), pause) => {}
            _ = stop.wait() => {}
        }
    };
    if let Some(mut b) = bridges {
        b.stop();
    }
    result
}

/// Resident hosting (§9.6): every target is served by its own loop
/// (`drive(Idle)` → notification or bounded poll → `drive(Idle)`), their sub
/// sessions by one [`ChildDriver`]. Returns when every target ended its
/// loop; `stop` ends them (each session is stopped through its own drive).
pub async fn serve(
    host: &HostDeps,
    targets: Vec<SessionDir>,
    stop: StopSignal,
    idle_unload: Option<Duration>,
) -> Vec<(String, DriveResult)> {
    let children = ChildDriver::new(host.clone());
    let roots: Vec<String> = targets.iter().map(|sd| sd.sid().to_string()).collect();
    let ticker = {
        let children = children.clone();
        let roots = roots.clone();
        let pause = host.options.poll_interval.min(Duration::from_secs(1));
        tokio::spawn(async move {
            loop {
                if let Err(e) = children.tick(&roots).await {
                    log::warn!("sub session driver: {e}");
                }
                tokio::time::sleep(pause).await;
            }
        })
    };
    let mut loops = Vec::new();
    for sd in targets {
        let sid = sd.sid().to_string();
        let task = tokio::spawn(serve_one(host.clone(), sd, stop.clone(), idle_unload, None, None));
        loops.push((sid, task));
    }
    let mut out = Vec::new();
    for (sid, task) in loops {
        let r = task.await.unwrap_or(DriveResult::Error {
            rev: 0,
            error: serde_json::json!({ "kind": "host", "message": "the serving task ended abnormally" }),
        });
        out.push((sid, r));
    }
    // Sub sessions of a stopped parent are stopped by their own drives.
    if let Err(e) = children.settle(&roots, host.options.max_wait.min(Duration::from_secs(30))).await {
        log::warn!("sub session driver: {e}");
    }
    ticker.abort();
    let _ = ticker.await;
    children.shutdown().await;
    out
}

/// What a [`Supervisor`] knows about one session (memory only, rebuilt from
/// the registry after a restart; not a protocol).
#[derive(Debug, Clone, serde::Serialize)]
pub struct HostedStatus {
    pub session_id: String,
    pub class: String,
    /// A serving loop of this process advances the session.
    pub loaded: bool,
    pub loaded_at_ms: u64,
    pub drives: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_result: Option<DriveResult>,
    pub last_result_at_ms: u64,
    /// Drives in a row that ended with an error (rechecks back off).
    pub errors_in_a_row: u32,
    pub idle_unload_secs: Option<u64>,
    /// Why the loop was started last.
    pub reason: String,
}

struct Slot {
    task: Option<tokio::task::JoinHandle<DriveResult>>,
    stop: StopSignal,
    status: Arc<Mutex<HostedStatus>>,
    unloaded_at: Option<Instant>,
}

impl Slot {
    fn running(&self) -> bool {
        self.task.as_ref().is_some_and(|t| !t.is_finished())
    }
}

/// How long an unloaded session waits for its recheck: `recheck`, doubled
/// for every error in a row after the first, at most 16 times. New input
/// ([`Supervisor::ensure_task`]) does not wait.
fn recheck_after(recheck: Duration, errors_in_a_row: u32) -> Duration {
    recheck.saturating_mul(1 << errors_in_a_row.saturating_sub(1).min(4))
}

fn blocked(r: Option<&DriveResult>) -> bool {
    if let Some(DriveResult::BindFailed { error }) = r {
        return error["recoverable"] != true;
    }
    matches!(
        r,
        Some(
            DriveResult::NotDriver { .. }
                | DriveResult::Unregistered
                | DriveResult::RecoveryBlocked(_)
        )
    )
}

/// The resident host of an agent's sessions (xAgent §9.6): every hosted
/// session has its own serving loop under its own lease; which sessions are
/// hosted follows the registry (`driver = me`, not finished or with a
/// pending decision) — top-level sessions and sub sessions alike — plus
/// what the embedding process asks for with [`Supervisor::ensure_task`].
/// Stopping the supervisor ends the loops and waits for them; it never
/// stops a session.
pub struct Supervisor {
    host: HostDeps,
    default_idle: Option<Duration>,
    class_idle: HashMap<String, Duration>,
    /// How long an unloaded session with an input queue stays unchecked
    /// (notifications only speed this up).
    recheck: Duration,
    slots: Mutex<HashMap<String, Slot>>,
    closing: StopSignal,
    /// Goals hosted by this process ([`goals::GoalHost`]).
    goals: Option<Arc<goals::GoalHost>>,
    /// The first look at the registry after the start is over: sessions
    /// hosted from now on are advanced as they are.
    recovered: std::sync::atomic::AtomicBool,
    started_at_ms: u64,
    /// The Work of conversations that run one task at a time.
    queues: queue::SerialQueues,
}

impl Supervisor {
    pub fn new(mut host: HostDeps, default_idle: Option<Duration>) -> Arc<Self> {
        host.runtime_id = None;
        Arc::new(Self {
            host,
            default_idle,
            class_idle: HashMap::new(),
            recheck: Duration::from_secs(30),
            slots: Mutex::new(HashMap::new()),
            closing: StopSignal::default(),
            goals: None,
            recovered: std::sync::atomic::AtomicBool::new(false),
            started_at_ms: crate::now_ms(),
            queues: queue::SerialQueues::default(),
        })
    }

    /// Host the agent's Goals too: their Goal Sessions follow the Goal list
    /// and scheduled run opportunities are offered on every tick.
    pub fn with_goals(mut self: Arc<Self>, goals: goals::GoalHost) -> Arc<Self> {
        Arc::get_mut(&mut self).expect("configured before use").goals = Some(Arc::new(goals));
        self
    }

    /// Idle unload per session class (others use the default).
    pub fn with_class_idle(mut self: Arc<Self>, class: &str, idle: Duration) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configured before use")
            .class_idle
            .insert(class.to_string(), idle);
        self
    }

    pub fn host(&self) -> &HostDeps {
        &self.host
    }

    fn start(&self, sd: SessionDir, class: &str, reason: &str, stopped: bool) {
        if self.closing.requested() {
            return;
        }
        let sid = sd.sid().to_string();
        let idle = self.class_idle.get(class).copied().or(self.default_idle);
        let mut slots = self.slots.lock().expect("slots");
        if slots.get(&sid).is_some_and(Slot::running) {
            return;
        }
        let previous = slots
            .get(&sid)
            .map(|s| s.status.lock().expect("status").clone());
        let status = Arc::new(Mutex::new(HostedStatus {
            session_id: sid.clone(),
            class: class.to_string(),
            loaded: true,
            loaded_at_ms: crate::now_ms(),
            drives: previous.as_ref().map(|s| s.drives).unwrap_or(0),
            last_result: previous.as_ref().and_then(|s| s.last_result.clone()),
            last_result_at_ms: previous.as_ref().map(|s| s.last_result_at_ms).unwrap_or(0),
            errors_in_a_row: previous.as_ref().map(|s| s.errors_in_a_row).unwrap_or(0),
            idle_unload_secs: idle.map(|d| d.as_secs()),
            reason: reason.to_string(),
        }));
        let stop = StopSignal::default();
        if stopped {
            stop.request();
        }
        let seen = status.clone();
        let observer: Arc<dyn Fn(&DriveResult) + Send + Sync> = Arc::new(move |r| {
            let mut s = seen.lock().expect("status");
            s.drives += 1;
            s.errors_in_a_row = match r {
                DriveResult::Error { .. } => s.errors_in_a_row.saturating_add(1),
                _ => 0,
            };
            s.last_result = Some(r.clone());
            s.last_result_at_ms = crate::now_ms();
        });
        log::info!("supervisor: hosting {sid} ({reason})");
        let task = tokio::spawn(serve_one(
            self.host.clone(),
            sd,
            stop.clone(),
            idle,
            Some(observer),
            // Until the first look at the registry is over, what is found
            // working was interrupted by the restart: marked, not advanced.
            (!stopped && !self.recovered.load(std::sync::atomic::Ordering::SeqCst))
                .then(|| crate::runner::Recovering::new(self.started_at_ms)),
        ));
        slots.insert(
            sid,
            Slot {
                task: Some(task),
                stop,
                status,
                unloaded_at: None,
            },
        );
    }

    /// Make sure a serving loop advances `sid` (new input was posted, a
    /// decision was queued, the session was just created).
    pub async fn ensure_task(&self, sid: &str, reason: &str) -> Result<()> {
        let entry = self
            .host
            .agent
            .sessions()
            .lookup(sid)
            .await?
            .ok_or_else(|| crate::error::OpenDanError::NotFound(format!("session {sid}")))?;
        if entry.driver.principal != self.host.who {
            return Err(crate::error::OpenDanError::NotDriver {
                session_id: sid.to_string(),
                principal: self.host.who.clone(),
                driver: entry.driver.principal,
            });
        }
        // A Work of a conversation that runs one task at a time is told
        // whether to wait before it is driven.
        if entry.kind == SessionKind::Work && entry.status.run_state != RunState::Finished {
            self.advance_queues(std::slice::from_ref(&entry)).await;
        }
        let sd = SessionDir::open(&entry.location)?;
        self.start(sd, &entry.class, reason, false);
        Ok(())
    }

    /// The queues of the conversations of the unfinished Work among
    /// `entries` ([`queue`]): what they told is driven now. Not in the first
    /// look after a start, which marks what the restart interrupted.
    async fn advance_queues(&self, entries: &[RegistryEntry]) {
        if !self.recovered() {
            return;
        }
        for e in self.queues.look(self.host.agent.as_ref(), &self.host.who, entries).await {
            if let Ok(sd) = SessionDir::open(&e.location) {
                self.start(sd, &e.class, "queue", false);
            }
        }
    }

    pub async fn stop(&self, sid: &str) -> Result<()> {
        let entry = self
            .host
            .agent
            .sessions()
            .lookup(sid)
            .await?
            .ok_or_else(|| crate::error::OpenDanError::NotFound(format!("session {sid}")))?;
        if entry.driver.principal != self.host.who {
            return Err(crate::error::OpenDanError::NotDriver {
                session_id: sid.to_string(),
                principal: self.host.who.clone(),
                driver: entry.driver.principal,
            });
        }
        if entry.status.run_state == RunState::Finished {
            return Err(crate::error::OpenDanError::SessionFinished(sid.to_string()));
        }
        if let Some(slot) = self.slots.lock().expect("slots").get(sid).filter(|s| s.running()) {
            slot.stop.request();
            return Ok(());
        }
        let sd = SessionDir::open(&entry.location)?;
        self.start(sd, &entry.class, "stop", true);
        Ok(())
    }

    fn reap(&self) {
        let mut slots = self.slots.lock().expect("slots");
        for (sid, slot) in slots.iter_mut() {
            if slot.task.as_ref().is_some_and(|t| t.is_finished()) {
                slot.task = None;
                slot.unloaded_at = Some(Instant::now());
                let mut s = slot.status.lock().expect("status");
                s.loaded = false;
                log::info!("supervisor: {sid} unloaded ({:?})", s.last_result.as_ref().map(kind_of));
            }
        }
    }

    /// One look at the registry: sessions this identity drives that are not
    /// hosted and can be advanced get a serving loop, after the queues of
    /// the conversations that run one task at a time told their Work what to
    /// wait for ([`queue`]). The first look after a start finds what the
    /// restart interrupted: a session that was working is paused as
    /// interrupted by its own drive and waits for a `resume`; everything
    /// else goes on as it is.
    pub async fn tick(&self) -> Result<()> {
        let r = self.scan().await;
        if r.is_ok() {
            self.recovered.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        r
    }

    /// The first look at the registry is over.
    pub fn recovered(&self) -> bool {
        self.recovered.load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn scan(&self) -> Result<()> {
        self.reap();
        let entries = self
            .host
            .agent
            .sessions()
            .query(&RegistryQuery {
                driver: Some(self.host.who.clone()),
                not_finished_or_pending: Some(true),
                ..Default::default()
            })
            .await?;
        self.advance_queues(&entries).await;
        for e in entries {
            if e.unreachable {
                continue;
            }
            let finished = e.status.run_state == RunState::Finished;
            let parent_stopped = stopped_from_above(self.host.agent.as_ref(), &e).await?;
            let reason = {
                let slots = self.slots.lock().expect("slots");
                let slot = slots.get(&e.session_id);
                if let Some(s) = slot.filter(|s| s.running()) {
                    // A stopped parent stops the sub sessions this host
                    // drives (one without a queue has no other way to hear).
                    if parent_stopped {
                        s.stop.request();
                    }
                    continue;
                }
                let last = slot.and_then(|s| s.status.lock().expect("status").last_result.clone());
                match slot {
                    None if finished && e.status.pending_decision.is_none() => continue,
                    None => "registry",
                    Some(_) if finished => {
                        if e.status.pending_decision.is_none()
                            || matches!(last, Some(DriveResult::Finished { .. }))
                        {
                            continue;
                        }
                        "pending decision"
                    }
                    // A stop that could not get in is tried again every
                    // `recheck`, not on every tick.
                    Some(s) if parent_stopped => {
                        let held = matches!(
                            last,
                            Some(
                                DriveResult::Busy { .. }
                                    | DriveResult::RunBusy { .. }
                                    | DriveResult::LeaseLost
                            )
                        );
                        if held && s.unloaded_at.is_some_and(|t| t.elapsed() < self.recheck) {
                            continue;
                        }
                        "parent stopped"
                    }
                    Some(_) if blocked(last.as_ref()) => continue,
                    // Without a queue only its own progress moves it, and
                    // that happens while it is hosted — except an answer
                    // to a question asked through a notification (or its
                    // deadline): looked at again every `recheck`.
                    Some(_)
                        if e.input_queue.is_none()
                            && !e.status.needs_input =>
                    {
                        continue
                    }
                    Some(s) => {
                        let errors = s.status.lock().expect("status").errors_in_a_row;
                        let wait = recheck_after(self.recheck, errors);
                        if s.unloaded_at.is_some_and(|t| t.elapsed() < wait) {
                            continue;
                        }
                        "recheck"
                    }
                }
            };
            let Ok(sd) = SessionDir::open(&e.location) else {
                continue;
            };
            self.start(sd, &e.class, reason, parent_stopped);
        }
        Ok(())
    }

    /// Follow the registry until [`Supervisor::shutdown`].
    pub async fn run(self: Arc<Self>) {
        let pause = self.host.options.poll_interval.min(Duration::from_secs(2));
        while !self.closing.requested() {
            if let Err(e) = self.tick().await {
                log::warn!("supervisor: registry scan: {e}");
            }
            if let Err(e) = self.tick_goals().await {
                log::warn!("supervisor: goals: {e}");
            }
            tokio::select! {
                _ = tokio::time::sleep(pause) => {}
                _ = self.closing.wait() => {}
            }
        }
    }

    /// One look at the Goals (when they are hosted).
    pub async fn tick_goals(&self) -> Result<()> {
        match self.goals.clone() {
            Some(g) if !self.closing.requested() => g.tick(self).await,
            _ => Ok(()),
        }
    }

    /// Hosting state of every session seen since the start.
    pub fn status(&self) -> Vec<HostedStatus> {
        self.reap();
        let slots = self.slots.lock().expect("slots");
        let mut out: Vec<HostedStatus> = slots
            .values()
            .map(|s| s.status.lock().expect("status").clone())
            .collect();
        out.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        out
    }

    /// End hosting: no new loops, the running ones are cancelled and waited
    /// for (their leases are released). Sessions keep their committed state.
    pub async fn shutdown(&self) {
        self.closing.request();
        if let Some(g) = &self.goals {
            g.jobs.shutdown().await;
        }
        let tasks: Vec<tokio::task::JoinHandle<DriveResult>> = self
            .slots
            .lock()
            .expect("slots")
            .values_mut()
            .filter_map(|s| s.task.take())
            .collect();
        for t in tasks {
            t.abort();
            let _ = t.await;
        }
    }
}

fn kind_of(r: &DriveResult) -> String {
    serde_json::to_value(r)
        .ok()
        .and_then(|v| v.get("kind").and_then(|k| k.as_str().map(str::to_string)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rechecks_back_off_after_errors_in_a_row() {
        let base = Duration::from_secs(30);
        let secs: Vec<u64> = (0..8).map(|n| recheck_after(base, n).as_secs()).collect();
        assert_eq!(secs, vec![30, 30, 60, 120, 240, 480, 480, 480]);
        assert_eq!(recheck_after(base, u32::MAX).as_secs(), 480);
    }
}
