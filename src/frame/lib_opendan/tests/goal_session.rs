//! Goal Sessions (notepads/done/opendan-goal-session-todo.md, phase 1): Goals and
//! their Goal Sessions hosted by a Supervisor with a hand-moved clock and a
//! scripted LLM. Acceptance ids (V01…) refer to §5 of the TODO.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use libopendan::api::{create_sub_session, SubSessionSpec};
use libopendan::host::goals::{GoalClock, GoalHost, GoalHostOptions, ManualClock};
use libopendan::host::{HostDeps, Supervisor};
use libopendan::protocol::*;
use libopendan::runner::DefaultAssembler;
use libopendan::state::{
    ActivationQuery, AgentStateClient, GoalCaller, GoalCreate, GoalReopen, GoalRestart,
    GoalRevise, GoalStatusChange,
};
use libopendan::{FsAgentStateClient, OpenDanError, SessionDir};
use llm_context::deps::LlmInferenceRequest;
use serde_json::{json, Value};

const SLOT: u64 = 300;

struct Hosted {
    sup: Arc<Supervisor>,
    clock: Arc<ManualClock>,
    agent: Arc<FsAgentStateClient>,
}

fn host_deps(env: &Env, llm: Arc<ScriptedLlm>) -> HostDeps {
    let mut deps = env.deps(llm);
    // A retryable error is retried almost at once here (the backoff:
    // tests/retry.rs).
    deps.options.retry_backoff_base = Duration::from_millis(50);
    HostDeps {
        who: APP.into(),
        agent: deps.agent.clone(),
        inputs: deps.inputs.clone(),
        waker: deps.waker.clone(),
        xllm: deps.xllm.clone(),
        assembler: Arc::new(DefaultAssembler::default()),
        session_cli: None,
        session_helpers: Vec::new(),
        app_tools: Vec::new(),
        context_windows: None,
        options: deps.options.clone(),
        max_child_concurrency: 4,
        bridges: Vec::new(),
        outbound: None,
        objects: None,
        turn_tasks: None,
        notify: None,
        share: None,
        runtime_id: None,
        notifier: None,
    }
}

fn hosted(env: &Env, llm: Arc<ScriptedLlm>) -> Hosted {
    hosted_with(env, llm, json!({ "tools": { "enabled": true } }))
}

fn hosted_with(env: &Env, llm: Arc<ScriptedLlm>, llm_context: Value) -> Hosted {
    hosted_opts(env, llm, llm_context, |_| {})
}

/// A host whose Goals and Goal Sessions read one hand-moved clock.
fn hosted_opts(env: &Env, llm: Arc<ScriptedLlm>, llm_context: Value, f: impl FnOnce(&mut GoalHostOptions)) -> Hosted {
    hosted_notify(env, llm, llm_context, None, f)
}

/// … with a notification service.
fn hosted_notify(
    env: &Env,
    llm: Arc<ScriptedLlm>,
    llm_context: Value,
    notify: Option<Arc<dyn libopendan::notify::NotifyHost>>,
    f: impl FnOnce(&mut GoalHostOptions),
) -> Hosted {
    let clock = ManualClock::at(libopendan::now_ms());
    let mut opts = GoalHostOptions::new(env.agent_root.join("sessions"), llm_context);
    opts.clock = clock.clone();
    opts.budget_every = Duration::ZERO;
    f(&mut opts);
    let mut deps = host_deps(env, llm);
    deps.notify = notify;
    deps.options.goal_clock = GoalClock(clock.clone());
    let sup = Supervisor::new(deps, None).with_goals(GoalHost::new(opts));
    Hosted {
        sup,
        clock,
        agent: env.agent(),
    }
}

impl Hosted {
    /// One host pass: sessions, then goals.
    async fn tick(&self) {
        self.sup.tick().await.unwrap();
        self.sup.tick_goals().await.unwrap();
    }

    /// Tick until `f` holds (panics after ~10s).
    async fn until(&self, what: &str, f: impl Fn(&Hosted) -> bool) {
        for _ in 0..400 {
            self.tick().await;
            if f(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("timed out waiting for {what}");
    }

    async fn goal(&self, id: &str) -> GoalDefinition {
        self.agent.goals().get(id).await.unwrap().unwrap()
    }

    fn goal_now(&self, id: &str) -> GoalDefinition {
        block(self.agent.goals().get(id)).unwrap().unwrap()
    }

    fn activations(&self, id: &str) -> Vec<GoalActivation> {
        block(self.agent.goals().activations(id, &ActivationQuery::default())).unwrap()
    }

    fn state(&self, id: &str) -> Option<GoalState> {
        block(self.agent.goals().state(id)).unwrap()
    }

    fn session(&self, id: &str) -> SessionDir {
        let g = self.goal_now(id);
        let e = block(self.agent.sessions().lookup(&g.session.sid)).unwrap().unwrap();
        SessionDir::open(&e.location).unwrap()
    }

    async fn shutdown(&self) {
        self.sup.shutdown().await;
    }

    /// The host came back after it was killed: the session it was working
    /// on is interrupted until its owner resumes it.
    async fn resume_after_restart(&self, sid: &str) {
        self.until("interrupted", |h| {
            block(h.agent.sessions().lookup(sid))
                .unwrap()
                .is_some_and(|e| e.status.paused == Some(PauseSource::Interrupted))
        })
        .await;
        assert_eq!(resume_interrupted(self.agent.as_ref()).await, 1);
    }
}

/// Run a future to completion from synchronous code (a closure of a test).
fn block<T: Send + 'static>(f: impl std::future::Future<Output = T> + Send) -> T {
    std::thread::scope(|s| {
        s.spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(f)
        })
        .join()
        .unwrap()
    })
}

fn owner() -> GoalCaller {
    GoalCaller::owner(APP)
}

/// A Goal without a hard interval (the gate's own tests set one).
fn goal_req(objective: &str) -> GoalCreate {
    GoalCreate {
        objective: objective.into(),
        distance_evaluation: "count open items".into(),
        schedule: GoalScheduleSpec {
            min_interval_secs: Some(0),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn is_goal_req(req: &LlmInferenceRequest) -> bool {
    render(&req.messages).contains("(goal session)")
}

/// The result of `call_id` in the current Activation: the session history
/// before its header carries the calls of the earlier ones.
fn this_result(req: &LlmInferenceRequest, call_id: &str) -> Option<String> {
    let from = req
        .messages
        .iter()
        .rposition(|m| {
            m.role == buckyos_api::AiRole::User && m.text_content().starts_with("<goal_activation")
        })
        .unwrap_or(0);
    let mut current = req.clone();
    current.messages = req.messages[from..].to_vec();
    has_tool_result(&current, call_id)
}

fn report(result: Value) -> buckyos_api::AiResponse {
    tool_call(
        "r1",
        "report",
        json!({ "report": "looked; nothing to do", "is_end": true, "result": result }),
    )
}

fn no_action() -> buckyos_api::AiResponse {
    report(json!({ "decision": "no_action", "distance": "nothing open" }))
}

/// The goal header of the newest goal-session request.
fn last_header(llm: &ScriptedLlm) -> String {
    let reqs = llm.requests.lock().unwrap();
    reqs.iter()
        .rev()
        .filter(|r| is_goal_req(r))
        .flat_map(user_texts)
        .find(|t| t.starts_with("<goal_activation"))
        .unwrap_or_default()
}

/// V01 / V02: the host creates the Goal Session from the Goal (once, with a
/// derived id and no parent); the same key creates no second Goal.
#[tokio::test]
async fn the_host_creates_one_goal_session_per_goal_and_epoch() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|_, _| no_action());
    let h = hosted(&env, llm);
    let mut req = goal_req("keep TODO.md short");
    req.key = Some("k1".into());
    let g1 = h.agent.goals().create(&req, &owner()).await.unwrap();
    let g2 = h.agent.goals().create(&req, &owner()).await.unwrap();
    assert_eq!(g1.goal_id, g2.goal_id);
    assert_eq!(g1.session.sid, g2.session.sid);
    assert_eq!(h.agent.goals().list().await.unwrap().len(), 1);
    // Written, not hosted yet: no session.
    assert!(h.agent.sessions().lookup(&g1.session.sid).await.unwrap().is_none());
    assert_eq!(
        g1.session.sid,
        h.agent
            .sessions()
            .reserve_id(
                SessionKind::Goal,
                &libopendan::ids::goal_session_key(AGENT, &g1.goal_id, 1),
                None,
            )
            .await
            .unwrap()
    );
    let (date, number) = g1.session.sid.strip_prefix("goal-").unwrap().split_once('-').unwrap();
    assert_eq!(date.len(), 8);
    assert!(chrono::NaiveDate::parse_from_str(date, "%Y%m%d").is_ok());
    assert!(number.parse::<u64>().unwrap() > 0);
    h.tick().await;
    h.tick().await;
    let goal_sessions: Vec<RegistryEntry> = h
        .agent
        .sessions()
        .query(&RegistryQuery {
            kind: Some(SessionKind::Goal),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(goal_sessions.len(), 1);
    let e = &goal_sessions[0];
    assert_eq!(e.session_id, g1.session.sid);
    assert_eq!(Path::new(&e.location).file_name().unwrap().to_str(), Some(e.session_id.as_str()));
    assert_eq!(e.goal_id.as_deref(), Some(g1.goal_id.as_str()));
    assert!(e.origin.is_none(), "a goal session has no parent");
    let cfg = SessionDir::open(&e.location).unwrap().config().unwrap();
    assert_eq!(
        cfg.session.goal,
        Some(GoalBinding {
            goal_id: g1.goal_id.clone(),
            epoch: 1
        })
    );
    // The definition is not copied into the session.
    assert!(!cfg.session.objective.contains("TODO.md"));
    // Without start_on_create nothing runs.
    assert!(h.activations(&g1.goal_id).is_empty());
    // A goal session is never created like an ordinary one.
    let agent = env.agent();
    let mut spec = libopendan::SessionTemplate::load("goal", None).unwrap().spec("x");
    spec.prompt.llm_context = json!({});
    let err = libopendan::create_session(
        &env.app_dir,
        spec,
        agent.as_ref(),
        APP,
        env.channels().as_ref(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, OpenDanError::InvalidArgument(_)), "{err}");
    h.shutdown().await;
}

/// V03 / V05: a scheduled slot gives one Activation with the full Goal
/// header; `no_action` keeps the Goal active and the session waiting for
/// its next run opportunity.
#[tokio::test]
async fn a_scheduled_slot_runs_one_activation_and_no_action_is_valid() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| {
        assert!(is_goal_req(req));
        no_action()
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("keep TODO.md short");
    req.title = Some("todo keeper".into());
    req.schedule.every_secs = Some(SLOT);
    req.initial_skills = vec![GoalSkill {
        name: "triage".into(),
        reference: Some("skills/triage.md".into()),
        version: None,
        note: None,
    }];
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.tick().await;
    h.tick().await;
    assert_eq!(llm.count(), 0, "nothing before the first slot");
    h.clock.advance(SLOT * 1000);
    h.until("first activation", |h| h.activations(&g.goal_id).len() == 1)
        .await;
    let header = last_header(&llm);
    for needle in [
        "<goal_activation",
        "kind=\"scheduled\"",
        "<title>todo keeper</title>",
        "<objective>keep TODO.md short</objective>",
        "<skill name=\"triage\" ref=\"skills/triage.md\"",
        "<budget ",
        "<result_format>",
        "none: this is the first activation",
    ] {
        assert!(header.contains(needle), "{needle} missing in\n{header}");
    }
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!((a.epoch, a.seq), (1, 1));
    assert_eq!(a.outcome, ActivationOutcome::Completed);
    assert_eq!(a.decision, ActivationDecision::NoAction);
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Scheduled);
    assert!(a.cost.total_tokens > 0);
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.distance.as_ref().unwrap().text, "nothing open");
    assert_eq!(st.last_activation.as_ref().unwrap().decision, ActivationDecision::NoAction);
    assert_eq!(st.usage.activations, 1);
    // Waiting for the next run opportunity, not for a person.
    let sd = h.session(&g.goal_id);
    h.until("waiting", |h| {
        let s = h.session(&g.goal_id).state().unwrap();
        s.run_state == RunState::Waiting
            && !s.follows_work()
            && !s.needs_input(true)
            && s.goal.as_ref().is_some_and(|g| !g.needs_flush())
    })
    .await;
    assert_eq!(h.goal(&g.goal_id).await.status, GoalStatus::Active);
    // The next slot: the second Activation sees the first one's state.
    h.clock.advance(SLOT * 1000);
    h.until("second activation", |h| h.activations(&g.goal_id).len() == 2)
        .await;
    let header = last_header(&llm);
    assert!(header.contains(" activation=\"2\" revision="), "{header}");
    assert!(header.contains("<distance"), "{header}");
    assert!(header.contains("decision=\"no_action\""), "{header}");
    assert_eq!(sd.state().unwrap().turn_seq, 2);
    h.shutdown().await;
}

/// V04: slots missed while nothing hosted the Goal fold into one fire.
#[tokio::test]
async fn missed_slots_fold_into_one_activation() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|_, _| no_action());
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("watch the queue");
    req.schedule.every_secs = Some(SLOT);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.tick().await;
    // Down for three slots.
    h.clock.advance(3 * SLOT * 1000);
    h.until("one activation", |h| h.activations(&g.goal_id).len() == 1)
        .await;
    for _ in 0..10 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let acts = h.activations(&g.goal_id);
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert_eq!(acts[0].reasons.len(), 1);
    assert_eq!(acts[0].reasons[0].missed, Some(3));
    assert!(last_header(&llm).contains("missed_slots=\"3\""));
    h.shutdown().await;
}

/// V06: an Activation out of budget ends; the session does not, and the
/// next run opportunity has a budget of its own.
#[tokio::test]
async fn an_activation_out_of_budget_ends_alone() {
    let env = Env::new();
    // Never reports: every round is a shell call (15 tokens each).
    let llm = ScriptedLlm::new(|req, n| {
        if act(req) == 2 {
            return no_action();
        }
        tool_call(&format!("s{n}"), "shell", json!({ "command": "true" }))
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("busy goal");
    req.budget.activation.max_total_tokens = Some(40);
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("first activation", |h| h.activations(&g.goal_id).len() == 1)
        .await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.outcome, ActivationOutcome::BudgetExhausted);
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Created);
    let sd = h.session(&g.goal_id);
    let st = sd.state().unwrap();
    assert!(!st.is_finished());
    assert!(st.last_error.is_none(), "{:?}", st.last_error);
    // A manual run opportunity runs normally.
    h.sup.goal_activate(&g.goal_id, "r-1", "look again").await.unwrap();
    h.until("second activation", |h| h.activations(&g.goal_id).len() == 2)
        .await;
    let a = &h.activations(&g.goal_id)[1];
    assert_eq!(a.outcome, ActivationOutcome::Completed);
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Manual);
    h.shutdown().await;
}

/// A model that sends the result as JSON text is understood.
#[tokio::test]
async fn a_goal_result_sent_as_text_is_its_object() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|_, _| report(json!("{\"decision\": \"needs_info\", \"questions\": [{\"text\": \"Which one?\", \"options\": [{\"id\": \"a\", \"label\": \"A\"}]}]}")));
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("result as text");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!((a.outcome, a.decision), (ActivationOutcome::Completed, ActivationDecision::NeedsInfo));
    assert_eq!(a.result.as_ref().unwrap()["decision"], "needs_info");
    assert_eq!(h.state(&g.goal_id).unwrap().questions[0].options.len(), 1);
    h.shutdown().await;
}

/// The Goal result is checked when it is reported: a wrong one is refused
/// to the model, which can correct it.
#[tokio::test]
async fn a_wrong_goal_result_is_refused_to_the_model() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| {
        match this_result(req, "r1") {
            Some(r) => {
                assert!(r.contains("decision"), "{r}");
                tool_call(
                    "r2",
                    "report",
                    json!({ "report": "fixed", "is_end": true, "result": { "decision": "acted", "pending": ["write summary"] } }),
                )
            }
            None => report(json!({ "decision": "done" })),
        }
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("result check");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation", |h| h.activations(&g.goal_id).len() == 1)
        .await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.decision, ActivationDecision::Acted);
    assert_eq!(h.state(&g.goal_id).unwrap().pending, vec!["write summary".to_string()]);
    h.shutdown().await;
}

#[tokio::test]
async fn a_goal_rejects_a_work_outcome_and_accepts_its_own_result() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => tool_call("work-outcome", "report", json!({
            "report": "looked; nothing to do",
            "is_end": true,
            "outcome": "blocked",
            "result": { "decision": "no_action", "distance": "nothing open" }
        })),
        1 => {
            let error = this_result(req, "work-outcome").expect("the rejected call must reach the Goal");
            assert!(error.contains("outcome"), "{error}");
            no_action()
        }
        _ => panic!("the corrected Goal result should close this activation"),
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("check for open tasks");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("corrected activation", |h| !h.activations(&g.goal_id).is_empty()).await;

    let acts = h.activations(&g.goal_id);
    assert_eq!(llm.count(), 2);
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0].decision, ActivationDecision::NoAction);
    assert_eq!(acts[0].outcome, ActivationOutcome::Completed);
    h.shutdown().await;
}

/// Create a Work of the goal session `parent` from inside an LLM script.
fn create_work(root: &Path, parent: &str, objective: &str, key: &str) -> Result<String, OpenDanError> {
    let env = Env::at(root);
    block(async move {
        let agent = env.agent();
        let ch = env.channels();
        create_sub_session(
            agent.as_ref(),
            APP,
            parent,
            SubSessionSpec {
                objective: objective.into(),
                msgs: vec![format!("please {objective}")],
                key: Some(key.into()),
                ..Default::default()
            },
            ch.as_ref(),
        )
        .await
        .map(|sd| sd.sid().to_string())
    })
}

fn session_id_of(req: &LlmInferenceRequest) -> String {
    let all = render(&req.messages);
    let start = all.find("working in session `").unwrap() + "working in session `".len();
    all[start..].split('`').next().unwrap().to_string()
}

/// V09 / V10: an Activation creates Work and ends while it runs; the Work's
/// end is a later Activation's input, absorbed once, with its tokens; a
/// revision made meanwhile is flagged in the next header.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn work_created_by_an_activation_is_absorbed_later() {
    let env = Env::new();
    let root = env.root.clone();
    let release = env.root.join("release");
    let rel = release.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return work_reply(req, &rel);
        }
        if act(req) == 1 && this_result(req, "r1").is_none() {
            let sid = session_id_of(req);
            create_work(&root, &sid, "check item 1", "w1").unwrap();
            create_work(&root, &sid, "check item 2", "w2").unwrap();
            return report(json!({ "decision": "created_work", "pending": ["items 1 and 2 in progress"] }));
        }
        report(json!({ "decision": "no_action" }))
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("finish the TODO list");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("first activation", |h| h.activations(&g.goal_id).len() == 1)
        .await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.decision, ActivationDecision::CreatedWork);
    assert_eq!(a.works_created.len(), 2, "{a:?}");
    let works: Vec<RegistryEntry> = h
        .agent
        .sessions()
        .query(&RegistryQuery {
            goal_id: Some(g.goal_id.clone()),
            kind: Some(SessionKind::Work),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(works.len(), 2);
    for w in &works {
        let o = w.origin.as_ref().unwrap().goal.as_ref().unwrap();
        assert_eq!((o.goal_id.as_str(), o.revision, o.epoch, o.activation_seq), (g.goal_id.as_str(), 1, 1, 1));
        assert_ne!(w.status.run_state, RunState::Finished);
    }
    // Revised while the Work runs.
    let g2 = h
        .agent
        .goals()
        .revise(
            &g.goal_id,
            &GoalRevise {
                expected_revision: 1,
                objective: Some("finish the TODO list, oldest first".into()),
                ..Default::default()
            },
            &owner(),
        )
        .await
        .unwrap();
    assert_eq!(g2.revision, 2);
    std::fs::write(&release, "go").unwrap();
    h.until("works absorbed", |h| {
        h.state(&g.goal_id)
            .is_some_and(|s| s.absorbed.len() == 2 && s.active_works.is_empty())
            && h.activations(&g.goal_id)
                .iter()
                .map(|a| a.works_absorbed.len())
                .sum::<usize>()
                >= 2
    })
    .await;
    let acts = h.activations(&g.goal_id);
    let absorbed: Vec<&String> = acts.iter().flat_map(|a| &a.works_absorbed).collect();
    assert_eq!(absorbed.len(), 2, "each work absorbed once: {acts:?}");
    assert!(acts[1..]
        .iter()
        .all(|a| a.reasons.iter().all(|r| r.kind == ActivationReasonKind::Child)));
    // The first Activation after the revision is told what changed; the
    // ones after it are not told again.
    let headers: Vec<String> = llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| is_goal_req(r))
        .map(header_of)
        .filter(|h| h.lines().next().unwrap_or_default().contains(" revision=\"2\""))
        .collect();
    assert!(headers[0].contains("changed_since_last_activation=\"objective\""), "{}", headers[0]);
    // A Work still running is listed as made for the older revision; one
    // that ended comes as its event and is not listed (B5).
    if headers[0].contains("<works>") {
        assert!(headers[0].contains("goal_revision=\"1\" outdated=\"true\""), "{}", headers[0]);
    }
    assert!(!headers[0].contains("state=\"finished\""), "{}", headers[0]);
    let last = headers.last().unwrap();
    if !std::ptr::eq(last, &headers[0]) && act_of(last) != act_of(&headers[0]) {
        assert!(!last.contains("changed_since_last_activation"), "{last}");
    }
    let st = h.state(&g.goal_id).unwrap();
    assert!(st.usage.work_tokens > 0);
    assert_eq!(st.recent_works.len(), 2);
    // The Work's result names its Goal.
    let w = SessionDir::open(&works[0].location).unwrap();
    assert_eq!(w.state().unwrap().result.unwrap()["goal"]["goal_id"], g.goal_id);
    assert!(w.report().unwrap().contains(&g.goal_id));
    h.shutdown().await;
}

/// A Work that runs until the test lets it (a shell command waiting for a
/// file), then reports.
fn work_reply(req: &LlmInferenceRequest, release: &Path) -> buckyos_api::AiResponse {
    match has_tool_result(req, "w") {
        Some(_) => text("work done: item checked"),
        None => tool_call(
            "w",
            "shell",
            json!({ "command": format!("while [ ! -f {} ]; do sleep 0.05; done; echo released", release.display()) }),
        ),
    }
}

/// The Activation number of the request's Goal header (0: none).
fn act(req: &LlmInferenceRequest) -> u64 {
    act_of(&header_of(req))
}

fn act_of(h: &str) -> u64 {
    let root = h.lines().next().unwrap_or_default();
    root.split(" activation=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

fn header_of(req: &LlmInferenceRequest) -> String {
    user_texts(req)
        .into_iter()
        .find(|t| t.starts_with("<goal_activation"))
        .unwrap_or_default()
}

fn works_of(h: &Hosted, goal_id: &str) -> Vec<RegistryEntry> {
    block(h.agent.sessions().query(&RegistryQuery {
        goal_id: Some(goal_id.to_string()),
        kind: Some(SessionKind::Work),
        ..Default::default()
    }))
    .unwrap()
}

/// V07 / H5: at the period limit scheduled checks are skipped (and
/// recorded), no Work is created and the running Work is paused at its next
/// inference boundary; its end waits for the next period, which resumes it
/// and gives its end one Activation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_period_limit_skips_fires_pauses_work_and_the_next_period_resumes_it() {
    let env = Env::new();
    let root = env.root.clone();
    let release = env.root.join("release");
    let rel = release.clone();
    let refused = Arc::new(std::sync::Mutex::new(None::<String>));
    let seen = refused.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return work_reply(req, &rel);
        }
        if act(req) == 1 && this_result(req, "r1").is_none() {
            create_work(&root, &session_id_of(req), "check item 1", "w1").unwrap();
            return report(json!({ "decision": "created_work" }));
        }
        if act(req) == 2 && this_result(req, "r1").is_none() {
            let err = create_work(&root, &session_id_of(req), "check item 2", "w2").unwrap_err();
            *seen.lock().unwrap() = Some(err.to_json()["kind"].as_str().unwrap().to_string());
        }
        report(json!({ "decision": "no_action" }))
    });
    let h = hosted(&env, llm);
    // An hour into a day of the hand-moved clock: the slots below stay in it.
    const DAY: u64 = 86_400_000;
    h.clock.set((libopendan::now_ms() / DAY + 1) * DAY + 3_600_000);
    let mut req = goal_req("bounded goal");
    req.schedule.every_secs = Some(SLOT);
    req.budget.period.window_secs = Some(86_400);
    req.budget.period.max_activations = Some(2);
    req.budget.period.max_works = Some(1);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.tick().await;
    h.clock.advance(SLOT * 1000);
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.clock.advance(SLOT * 1000);
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    assert_eq!(refused.lock().unwrap().as_deref(), Some("goal_budget_exhausted"));
    // Over the limit: the next slot is skipped and recorded, the Work paused.
    h.clock.advance(SLOT * 1000);
    h.until("skip recorded", |h| {
        block(h.agent.goals().schedule(&g.goal_id))
            .unwrap()
            .is_some_and(|s| s.skipped.iter().any(|k| k.reason == "period_budget") && s.stats.skipped_budget >= 1)
    })
    .await;
    let work = works_of(&h, &g.goal_id);
    assert_eq!(work.len(), 1);
    let wsid = work[0].session_id.clone();
    // Its command returns: the pause stops it at that inference boundary.
    std::fs::write(&release, "go").unwrap();
    h.until("work paused by the budget", |h| {
        block(h.agent.sessions().lookup(&wsid)).unwrap().is_some_and(|e| e.status.paused == Some(PauseSource::Budget))
    })
    .await;
    for _ in 0..40 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(h.state(&g.goal_id).unwrap().absorbed.is_empty(), "a paused Work does not end");
    assert_eq!(h.activations(&g.goal_id).len(), 2);
    // The next period: the Work resumes, ends, and one Activation takes it in.
    h.clock.advance(DAY);
    h.until("work absorbed", |h| h.state(&g.goal_id).is_some_and(|s| s.absorbed.len() == 1))
        .await;
    let all = h.activations(&g.goal_id);
    let taker = all.iter().find(|a| a.works_absorbed.contains(&wsid)).expect("an activation absorbed the work");
    assert!(taker.reasons.iter().any(|r| r.kind == ActivationReasonKind::Child), "{taker:?}");
    assert!(block(h.agent.sessions().lookup(&wsid)).unwrap().unwrap().status.paused.is_none());
    h.shutdown().await;
}

/// V08: a question nobody answers ends the Activation (needs input); it is
/// recorded in the Goal State, the session goes on.
#[tokio::test]
async fn a_question_ends_the_activation_and_is_recorded() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|_, _| {
        text("<response><report><![CDATA[Which repository should I watch?]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
    });
    let h = hosted_with(
        &env,
        llm,
        json!({ "loop_model": "behavior", "tools": { "enabled": true, "tools2actions": true } }),
    );
    let mut req = goal_req("watch a repository");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.outcome, ActivationOutcome::NeedsInput);
    assert_eq!(a.decision, ActivationDecision::NeedsInfo);
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.questions.len(), 1);
    assert!(st.questions[0].text.contains("Which repository"));
    let s = h.session(&g.goal_id).state().unwrap();
    assert!(!s.is_finished());
    assert!(s.open_turn.is_none());
    h.shutdown().await;
}

/// V11: a dormant Goal opens no Activation (fires skipped) and the Work it
/// started is paused with it; woken, the Work goes on and its end makes one
/// Activation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_goal_holds_its_inputs_until_resumed() {
    let env = Env::new();
    let root = env.root.clone();
    let release = env.root.join("release");
    let rel = release.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return work_reply(req, &rel);
        }
        if act(req) == 1 && this_result(req, "r1").is_none() {
            create_work(&root, &session_id_of(req), "check item 1", "w1").unwrap();
            return report(json!({ "decision": "created_work" }));
        }
        no_action()
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("pausable");
    req.schedule.start_on_create = true;
    req.schedule.every_secs = Some(SLOT);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.agent
        .goals()
        .set_status(
            &g.goal_id,
            &GoalStatusChange {
                status: GoalStatus::Paused,
                reason: Some("holiday".into()),
                evidence: None,
            },
            &owner(),
        )
        .await
        .unwrap();
    // The Work's command in flight is not interrupted; at its next
    // inference boundary the Work is paused, for its Goal's sleep.
    std::fs::write(&release, "go").unwrap();
    h.until("work paused", |h| {
        works_of(h, &g.goal_id)
            .iter()
            .all(|w| w.status.paused == Some(PauseSource::Goal))
    })
    .await;
    h.clock.advance(SLOT * 1000);
    for _ in 0..20 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(h.activations(&g.goal_id).len(), 1, "nothing runs while dormant");
    assert!(
        works_of(&h, &g.goal_id).iter().all(|w| w.status.run_state != RunState::Finished),
        "the work waits for its goal"
    );
    let sch = h.agent.goals().schedule(&g.goal_id).await.unwrap().unwrap();
    assert!(sch.skipped.iter().any(|k| k.reason == "paused"), "{sch:?}");
    h.agent
        .goals()
        .set_status(
            &g.goal_id,
            &GoalStatusChange {
                status: GoalStatus::Active,
                reason: None,
                evidence: None,
            },
            &owner(),
        )
        .await
        .unwrap();
    h.until("work finished", |h| {
        works_of(h, &g.goal_id)
            .iter()
            .all(|w| w.status.run_state == RunState::Finished)
    })
    .await;
    // Woken, the Goal runs again: the slot that passed meanwhile and the
    // Work's end (one Activation or two, as they arrive).
    h.until("the work's end reaches the goal", |h| {
        h.activations(&g.goal_id)
            .iter()
            .skip(1)
            .any(|a| a.reasons.iter().any(|r| r.kind == ActivationReasonKind::Child))
    })
    .await;
    for _ in 0..10 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let acts = h.activations(&g.goal_id);
    assert!((2..=3).contains(&acts.len()), "{acts:?}");
    h.shutdown().await;
}

/// D26: a Goal put to sleep in the middle of an Activation infers no more —
/// the call in flight finishes, the Activation closes as stopped at the
/// next inference boundary, and nothing runs until the Goal is woken.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_goal_put_to_sleep_mid_activation_infers_no_more() {
    let env = Env::new();
    let root = env.root.clone();
    let llm = ScriptedLlm::new(move |_, n| match n {
        0 => tool_call("s0", "shell", json!({ "command": "echo step 0" })),
        // Its owner puts the Goal to sleep while this step runs.
        1 => {
            std::fs::write(root.join("sleep_now"), "1").unwrap();
            tool_call("s1", "shell", json!({ "command": "sleep 1.5; echo step 1" }))
        }
        _ => no_action(),
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("sleepy");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    let flag = env.root.join("sleep_now");
    h.until("the second step runs", |_| flag.exists()).await;
    h.agent
        .goals()
        .set_status(
            &g.goal_id,
            &GoalStatusChange { status: GoalStatus::Paused, reason: Some("no use".into()), evidence: None },
            &owner(),
        )
        .await
        .unwrap();
    h.until("activation stopped", |h| h.activations(&g.goal_id).len() == 1).await;
    assert_eq!(h.activations(&g.goal_id)[0].outcome, ActivationOutcome::Stopped);
    let calls = llm.count();
    assert_eq!(calls, 2, "the step in flight finished and nothing was inferred after it");
    for _ in 0..20 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(llm.count(), calls, "no inference while dormant");
    let s = h.session(&g.goal_id).state().unwrap();
    assert!(!s.is_finished() && s.paused.is_none() && s.open_turn.is_none(), "{s:?}");
    h.shutdown().await;
}

/// V12: archiving a Goal ends its Goal Session (stopped) and stops its
/// running Work.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn archive_stops_the_session_and_its_work() {
    let env = Env::new();
    let root = env.root.clone();
    let release = env.root.join("never");
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return work_reply(req, &release);
        }
        if act(req) == 1 && this_result(req, "r1").is_none() {
            create_work(&root, &session_id_of(req), "long work", "w1").unwrap();
            return report(json!({ "decision": "created_work" }));
        }
        no_action()
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("archivable");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.until("work running", |h| {
        works_of(h, &g.goal_id)
            .iter()
            .any(|w| w.status.run_state == RunState::Running)
    })
    .await;
    h.agent
        .goals()
        .set_status(
            &g.goal_id,
            &GoalStatusChange {
                status: GoalStatus::Archived,
                reason: Some("no longer needed".into()),
                evidence: None,
            },
            &owner(),
        )
        .await
        .unwrap();
    h.until("ended", |h| {
        let sd = h.session(&g.goal_id);
        let s = sd.state().unwrap();
        s.outcome == Some(Outcome::Stopped)
            && works_of(h, &g.goal_id)
                .iter()
                .all(|w| w.status.outcome == Some(Outcome::Stopped))
            && h.goal_now(&g.goal_id).epochs[0].ended_at_ms.is_some()
    })
    .await;
    let goal = h.goal(&g.goal_id).await;
    assert_eq!(goal.epochs[0].end, Some(EpochEnd::Archived));
    h.shutdown().await;
}

/// Deleting a Goal: refused to its own session, while it is live and for a
/// built-in one; once archived and ended, it goes with its Goal Session and
/// its Work.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ended_goal_is_deleted_with_its_sessions() {
    let env = Env::new();
    let root = env.root.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return work_reply(req, &root.join("released"));
        }
        if act(req) == 1 && this_result(req, "r1").is_none() {
            create_work(&root, &session_id_of(req), "short work", "w1").unwrap();
            return report(json!({ "decision": "created_work" }));
        }
        no_action()
    });
    std::fs::write(env.root.join("released"), "").unwrap();
    let h = hosted(&env, llm);
    let mut req = goal_req("deletable");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    let mut breq = goal_req("built in");
    breq.extensions.insert("opendan".into(), json!({ "builtin": "test_builtin" }));
    let b = h.agent.goals().create(&breq, &owner()).await.unwrap();
    h.until("work done", |h| {
        let works = works_of(h, &g.goal_id);
        !works.is_empty() && works.iter().all(|w| w.status.run_state == RunState::Finished)
    })
    .await;
    let me = GoalCaller::from_session(APP, &g.session.sid);
    assert!(matches!(h.agent.goals().delete(&g.goal_id, &me).await, Err(OpenDanError::Forbidden(_))));
    assert!(matches!(h.sup.goal_delete(&g.goal_id, &owner()).await, Err(OpenDanError::GoalConflict(_))));
    let archive = GoalStatusChange {
        status: GoalStatus::Archived,
        reason: Some("no longer needed".into()),
        evidence: None,
    };
    for id in [&g.goal_id, &b.goal_id] {
        h.agent.goals().set_status(id, &archive, &owner()).await.unwrap();
    }
    h.until("ended", |h| {
        [&g.goal_id, &b.goal_id].iter().all(|id| h.goal_now(id).epochs[0].ended_at_ms.is_some())
    })
    .await;
    assert!(matches!(h.sup.goal_delete(&b.goal_id, &owner()).await, Err(OpenDanError::Forbidden(_))));
    let mut sessions: Vec<String> = works_of(&h, &g.goal_id).into_iter().map(|w| w.session_id).collect();
    sessions.push(g.session.sid.clone());
    sessions.sort();
    let mut deleted = h.sup.goal_delete(&g.goal_id, &owner()).await.unwrap();
    deleted.sessions.sort();
    assert_eq!(deleted.sessions, sessions);
    h.tick().await;
    assert!(h.agent.goals().get(&g.goal_id).await.unwrap().is_none());
    assert_eq!(h.agent.goals().list().await.unwrap().iter().map(|x| &x.goal_id).collect::<Vec<_>>(), vec![&b.goal_id]);
    for sid in &sessions {
        assert!(h.agent.sessions().lookup(sid).await.unwrap().is_none(), "{sid}");
    }
    let left: Vec<String> = std::fs::read_dir(env.agent_root.join("state").join("goals"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(left, vec![b.goal_id.clone()]);
    assert!(matches!(h.sup.goal_delete(&g.goal_id, &owner()).await, Err(OpenDanError::NotFound(_))));
    h.shutdown().await;
}

/// V13: a Goal Session archives its own Goal (recorded as its own change);
/// the owner reopens it: a new epoch keeps the Goal State and starts with a
/// `reopened` Activation.
#[tokio::test]
async fn a_goal_archived_by_itself_is_reopened_in_a_new_epoch() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| {
        if header_of(req).contains("kind=\"reopened\"") {
            assert!(header_of(req).contains("still relevant"));
            return no_action();
        }
        report(json!({ "decision": "acted", "pending": ["one thing left"] }))
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("self archiving");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    let me = GoalCaller::from_session(APP, &g.session.sid);
    // What a goal session may not do.
    assert!(matches!(
        h.agent
            .goals()
            .set_status(&g.goal_id, &GoalStatusChange { status: GoalStatus::Archived, reason: None, evidence: None }, &me)
            .await,
        Err(OpenDanError::InvalidArgument(_))
    ));
    h.agent
        .goals()
        .set_status(
            &g.goal_id,
            &GoalStatusChange {
                status: GoalStatus::Archived,
                reason: Some("looks done".into()),
                evidence: None,
            },
            &me,
        )
        .await
        .unwrap();
    let changes = h.agent.goals().changes(&g.goal_id, 0).await.unwrap();
    assert_eq!(changes.last().unwrap().via, format!("goal_session:{}", g.session.sid));
    h.until("epoch 1 ended", |h| h.goal_now(&g.goal_id).epochs[0].ended_at_ms.is_some())
        .await;
    assert_eq!(h.session(&g.goal_id).state().unwrap().outcome, Some(Outcome::Stopped));
    let g2 = h
        .agent
        .goals()
        .reopen(
            &g.goal_id,
            &GoalReopen {
                reason: "still relevant".into(),
                fresh_state: false,
            },
            &owner(),
        )
        .await
        .unwrap();
    assert_eq!((g2.session.epoch, g2.status), (2, GoalStatus::Active));
    assert_ne!(g2.session.sid, g.session.sid);
    h.until("reopened activation", |h| h.activations(&g.goal_id).len() == 2).await;
    let a = &h.activations(&g.goal_id)[1];
    assert_eq!((a.epoch, a.seq), (2, 1));
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Reopened);
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.epoch, 2);
    assert_eq!(st.pending, vec!["one thing left".to_string()], "the state is kept");
    assert!(h.agent.goals().epoch_state(&g.goal_id, 1).await.unwrap().is_some());
    h.shutdown().await;
}

/// V14: a restart ends the epoch's session (superseded) without stopping
/// its Work, archives its Goal State and starts a fresh context; the Work's
/// end is taken in by the new epoch, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_starts_a_fresh_context_that_takes_over_the_work() {
    let env = Env::new();
    let root = env.root.clone();
    let release = env.root.join("release");
    let rel = release.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return work_reply(req, &rel);
        }
        let header = header_of(req);
        if header.contains("kind=\"created\"") && this_result(req, "r1").is_none() {
            create_work(&root, &session_id_of(req), "slow work", "w1").unwrap();
            return report(json!({ "decision": "created_work", "pending": ["context of epoch 1"] }));
        }
        no_action()
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("restartable");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    let g2 = h
        .agent
        .goals()
        .restart(
            &g.goal_id,
            &GoalRestart {
                reason: "fresh start".into(),
                carry_state: false,
            },
            &owner(),
        )
        .await
        .unwrap();
    assert_eq!(g2.session.epoch, 2);
    h.until("restarted activation", |h| {
        h.activations(&g.goal_id)
            .iter()
            .any(|a| a.epoch == 2 && a.reasons.iter().any(|r| r.kind == ActivationReasonKind::Restarted))
    })
    .await;
    // The old session ended as superseded; the Work runs on.
    let old = SessionDir::open(
        &h.agent.sessions().lookup(&g.session.sid).await.unwrap().unwrap().location,
    )
    .unwrap();
    assert_eq!(old.state().unwrap().outcome, Some(Outcome::Stopped));
    let w = &works_of(&h, &g.goal_id)[0];
    assert_ne!(w.status.run_state, RunState::Finished);
    let archived = h.agent.goals().epoch_state(&g.goal_id, 1).await.unwrap().unwrap();
    assert_eq!(archived.pending, vec!["context of epoch 1".to_string()]);
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.epoch, 2);
    assert!(st.pending.is_empty(), "only the facts are kept");
    assert_eq!(st.active_works.len(), 1);
    // A fresh context: nothing of epoch 1 in the new session's request.
    {
        let reqs = llm.requests.lock().unwrap();
        let first_of_2 = reqs
            .iter()
            .find(|r| header_of(r).contains("kind=\"restarted\""))
            .unwrap();
        assert!(!render(&first_of_2.messages).contains("context of epoch 1\"]"));
        assert_eq!(
            user_texts(first_of_2).iter().filter(|t| t.starts_with("<goal_activation")).count(),
            1
        );
    }
    std::fs::write(&release, "go").unwrap();
    h.until("absorbed by epoch 2", |h| h.state(&g.goal_id).is_some_and(|s| s.absorbed.len() == 1))
        .await;
    for _ in 0..10 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let acts = h.activations(&g.goal_id);
    let takers: Vec<(u64, u64)> = acts
        .iter()
        .filter(|a| !a.works_absorbed.is_empty())
        .map(|a| (a.epoch, a.seq))
        .collect();
    assert_eq!(takers.len(), 1, "{acts:?}");
    assert_eq!(takers[0].0, 2);
    let goal = h.goal(&g.goal_id).await;
    assert_eq!(goal.epochs[0].end, Some(EpochEnd::Restarted));
    assert!(goal.epochs[0].ended_at_ms.is_some());
    h.shutdown().await;
}

/// A Goal Session whose run cannot be rebuilt any more (its session bin is
/// another one) does not hold its Goal: a restart ends it and the next epoch
/// starts, with the state carried over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_supersedes_a_session_whose_run_cannot_be_recovered() {
    let env = Env::new();
    let failing = ScriptedLlm::fallible(|_, _| {
        Err(llm_context::error::LLMComputeError::Provider {
            failure: llm_context::error::ProviderFailure::Transient,
            message: "AI service temporarily unavailable".into(),
        })
    });
    let mut deps = host_deps(&env, failing);
    // The run stays open between its retries.
    deps.options.retry_backoff_base = Duration::from_secs(600);
    let clock = ManualClock::at(libopendan::now_ms());
    let mut opts = GoalHostOptions::new(env.agent_root.join("sessions"), json!({ "tools": { "enabled": true } }));
    opts.clock = clock.clone();
    deps.options.goal_clock = GoalClock(clock.clone());
    let h = Hosted {
        sup: Supervisor::new(deps, None).with_goals(GoalHost::new(opts)),
        clock,
        agent: env.agent(),
    };
    let mut req = goal_req("survives an upgrade");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    let live_run = |h: &Hosted| {
        let entry = block(h.agent.sessions().lookup(&g.session.sid)).unwrap()?;
        let state = SessionDir::open(&entry.location).ok()?.state().ok()?;
        state.retry.and(state.live_run).map(|r| r.run_id)
    };
    h.until("a run kept for its retry", |h| live_run(h).is_some()).await;
    let run_id = live_run(&h).unwrap();
    let sd = h.session(&g.goal_id);
    h.shutdown().await;

    let record = sd.runs().dir().join(&run_id).join("run.json");
    let mut run: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    run["host"]["env_check"]["bin_manifest"]["tool_plan"] = json!("another plan");
    std::fs::write(&record, serde_json::to_vec(&run).unwrap()).unwrap();

    let llm = ScriptedLlm::new(|_, _| no_action());
    let h = hosted(&env, llm.clone());
    h.resume_after_restart(&g.session.sid).await;
    h.until("recovery blocked", |_| {
        sd.state().unwrap().last_error.is_some_and(|e| e["kind"] == "recovery_blocked")
    })
    .await;
    assert_eq!(sd.state().unwrap().live_run.unwrap().run_id, run_id, "nothing of it is touched");

    let restart = GoalRestart { reason: "its run is lost".into(), carry_state: true };
    let g2 = h.agent.goals().restart(&g.goal_id, &restart, &owner()).await.unwrap();
    assert_eq!(g2.session.epoch, 2);
    h.until("an activation of epoch 2", |h| {
        h.activations(&g.goal_id).iter().any(|a| a.epoch == 2 && a.outcome == ActivationOutcome::Completed)
    })
    .await;
    let old = sd.state().unwrap();
    assert_eq!((old.run_state, old.outcome), (RunState::Finished, Some(Outcome::Stopped)));
    assert!(old.live_run.is_none());
    assert_eq!(
        sd.runs().record(&run_id).unwrap().status,
        agent_tool::xllm::RunStatus::Interrupted,
        "a running one would hold its workspace"
    );
    let goal = h.goal(&g.goal_id).await;
    assert_eq!(goal.epochs[0].end, Some(EpochEnd::Restarted));
    assert!(goal.epochs[0].ended_at_ms.is_some());
    assert_eq!(llm.count(), 1, "the lost run infers no more");
    h.shutdown().await;
}

/// V17: stopping an Activation (a TaskMgr cancel, `session.stop` of the
/// Turn) closes only its Turn; a stop of the Goal Session itself puts its
/// Goal to sleep.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_an_activation_keeps_the_goal_session() {
    let env = Env::new();
    let release = env.root.join("never");
    let llm = ScriptedLlm::new(move |req, _| {
        if act(req) == 2 {
            return no_action();
        }
        match has_tool_result(req, "long") {
            Some(_) => no_action(),
            None => tool_call(
                "long",
                "shell",
                json!({ "command": format!("while [ ! -f {} ]; do sleep 0.05; done", release.display()) }),
            ),
        }
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("stoppable");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("running", |h| {
        block(h.agent.sessions().lookup(&h.goal_now(&g.goal_id).session.sid))
            .unwrap()
            .is_some_and(|e| e.status.run_state == RunState::Running)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.agent
        .sessions()
        .post_input(
            &g.session.sid,
            &PostedInput::control(APP, "stop-1", ControlCommand::Stop { reason: Some("enough".into()), scope: StopScope::Turn }),
        )
        .await
        .unwrap();
    h.until("activation stopped", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.outcome, ActivationOutcome::Stopped);
    let s = h.session(&g.goal_id).state().unwrap();
    assert!(!s.is_finished());
    assert!(!s.turn_stop_requested);
    h.sup.goal_activate(&g.goal_id, "again", "go on").await.unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    assert_eq!(h.activations(&g.goal_id)[1].outcome, ActivationOutcome::Completed);
    // A stop of the session: the Goal sleeps, the session stays.
    h.agent
        .sessions()
        .post_input(&g.session.sid, &PostedInput::control(APP, "stop-2", ControlCommand::stop(Some("no use".into()))))
        .await
        .unwrap();
    h.until("dormant", |h| h.goal_now(&g.goal_id).status == GoalStatus::Paused).await;
    assert!(!h.session(&g.goal_id).state().unwrap().is_finished());
    assert_eq!(h.goal_now(&g.goal_id).status_reason.as_deref(), Some("no use"));
    h.shutdown().await;
}

/// V18: later Activations carry earlier Goal headers as one line of history;
/// everything needed comes back in the new header.
#[tokio::test]
async fn earlier_headers_are_one_line_in_history() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|_, _| report(json!({ "decision": "acted", "pending": ["keep going"], "skills": { "add": ["notes"] } })));
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("long lived");
    req.schedule.start_on_create = true;
    req.schedule.context = Some(GoalContext::Carry);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    for i in 2..=3 {
        h.sup.goal_activate(&g.goal_id, &format!("r{i}"), "again").await.unwrap();
        h.until("next activation", |h| h.activations(&g.goal_id).len() == i).await;
    }
    let reqs = llm.requests.lock().unwrap();
    let last = reqs.last().unwrap();
    let all = render(&last.messages);
    assert_eq!(
        user_texts(last).iter().filter(|t| t.contains("<goal_activation goal=")).count(),
        1,
        "{all}"
    );
    assert!(all.contains("goal activation 1 of goal"), "{all}");
    assert!(all.contains("goal activation 2 of goal"), "{all}");
    let header = header_of(last);
    assert!(header.contains("<skill name=\"notes\""), "{header}");
    assert!(header.contains("<item>keep going</item>"), "{header}");
    drop(reqs);
    h.shutdown().await;
}

/// V19: what each kind of caller may do with a Goal.
#[tokio::test]
async fn callers_are_kept_to_their_kind() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|_, _| no_action());
    let h = hosted(&env, llm);
    // A UI session creates and steers; a Work only reads.
    let ui = env.create_work({
        let mut spec = libopendan::SessionTemplate::load("ui", None).unwrap().spec("chat");
        spec.prompt.llm_context = json!({ "tools": { "enabled": true } });
        spec
    })
    .await;
    let work = env.create_work(work_spec("a task")).await;
    let from_ui = GoalCaller::from_session(APP, ui.sid());
    let from_work = GoalCaller::from_session(APP, work.sid());
    let g = h.agent.goals().create(&goal_req("ui goal"), &from_ui).await.unwrap();
    assert_eq!(g.created_by.via, format!("ui_session:{}", ui.sid()));
    assert!(matches!(
        h.agent.goals().create(&goal_req("work goal"), &from_work).await,
        Err(OpenDanError::Forbidden(_))
    ));
    h.tick().await;
    let me = GoalCaller::from_session(APP, &g.session.sid);
    let revise = GoalRevise {
        expected_revision: 1,
        objective: Some("bigger".into()),
        ..Default::default()
    };
    assert!(matches!(h.agent.goals().revise(&g.goal_id, &revise, &me).await, Err(OpenDanError::Forbidden(_))));
    let budget = GoalRevise {
        expected_revision: 1,
        budget: Some(GoalBudget::default()),
        ..Default::default()
    };
    assert!(matches!(h.agent.goals().revise(&g.goal_id, &budget, &me).await, Err(OpenDanError::Forbidden(_))));
    let pause = GoalStatusChange {
        status: GoalStatus::Paused,
        reason: None,
        evidence: None,
    };
    assert!(matches!(h.agent.goals().set_status(&g.goal_id, &pause, &me).await, Err(OpenDanError::Forbidden(_))));
    let achieved = GoalStatusChange {
        status: GoalStatus::Achieved,
        reason: None,
        evidence: Some("done".into()),
    };
    assert!(matches!(
        h.agent.goals().set_status(&g.goal_id, &achieved, &me).await,
        Err(OpenDanError::Forbidden(_))
    ), "a maintain goal is never achieved by itself");
    let restart = GoalRestart {
        reason: "x".into(),
        carry_state: false,
    };
    assert!(matches!(h.agent.goals().restart(&g.goal_id, &restart, &me).await, Err(OpenDanError::Forbidden(_))));
    assert!(matches!(
        h.agent.goals().reopen(&g.goal_id, &GoalReopen { reason: "x".into(), fresh_state: false }, &me).await,
        Err(OpenDanError::Forbidden(_))
    ));
    // The UI that created it revises it; a stale revision is a conflict.
    let g2 = h.agent.goals().revise(&g.goal_id, &revise, &from_ui).await.unwrap();
    assert_eq!(g2.revision, 2);
    assert!(matches!(
        h.agent.goals().revise(&g.goal_id, &revise, &from_ui).await,
        Err(OpenDanError::GoalConflict(_))
    ));
    assert!(h.agent.goals().revision(&g.goal_id, 1).await.unwrap().unwrap().objective == "ui goal");
    // An achieve goal marks itself achieved with evidence, not with open work.
    let mut areq = goal_req("one-off");
    areq.lifecycle = GoalLifecycle::Achieve;
    let a = h.agent.goals().create(&areq, &owner()).await.unwrap();
    h.tick().await;
    let a_me = GoalCaller::from_session(APP, &a.session.sid);
    let done = h.agent.goals().set_status(&a.goal_id, &achieved, &a_me).await.unwrap();
    assert_eq!(done.status, GoalStatus::Achieved);
    h.until("achieved session ends", |h| {
        let sd = h.session(&a.goal_id);
        sd.state().unwrap().outcome == Some(Outcome::Succeeded)
    })
    .await;
    h.shutdown().await;
}

/// The Agent State facade over kRPC: Goals are read and changed through it;
/// what only a driver or the host writes is refused.
#[tokio::test]
async fn goals_over_krpc() {
    use libopendan::state::krpc::{serve_call, KrpcAgentStateClient, StateTransport};
    struct Loop(Arc<FsAgentStateClient>);
    #[async_trait::async_trait]
    impl StateTransport for Loop {
        async fn call(&self, method: &str, params: Value) -> libopendan::Result<Value> {
            serve_call(self.0.as_ref(), APP, method, &params)
                .await
                .unwrap_or_else(|| Err(OpenDanError::InvalidArgument(format!("unknown {method}"))))
                .map_err(|e| libopendan::state::krpc::error_from_wire(&libopendan::state::krpc::error_to_wire(&e)))
        }
    }
    let env = Env::new();
    let remote = KrpcAgentStateClient::connect(AGENT, Arc::new(Loop(env.agent()))).await.unwrap();
    let g = remote.goals().create(&goal_req("remote goal"), &owner()).await.unwrap();
    assert_eq!(remote.goals().list().await.unwrap().len(), 1);
    assert_eq!(remote.goals().get(&g.goal_id).await.unwrap().unwrap().objective, "remote goal");
    let st = GoalState::initial(&g, 1, 1);
    let lease_free = serve_call(env.agent().as_ref(), APP, "goals.write_state", &json!({ "state": st })).await;
    assert!(matches!(lease_free, Some(Err(_))), "{lease_free:?}");
    assert!(remote.goals().state(&g.goal_id).await.unwrap().is_none());
    let err = remote
        .goals()
        .set_status(
            &g.goal_id,
            &GoalStatusChange {
                status: GoalStatus::Active,
                reason: None,
                evidence: None,
            },
            &owner(),
        )
        .await
        .unwrap();
    assert_eq!(err.status, GoalStatus::Active);
    assert!(matches!(
        remote.goals().reopen(&g.goal_id, &GoalReopen { reason: "x".into(), fresh_state: false }, &owner()).await,
        Err(OpenDanError::GoalConflict(_))
    ));
}

/// The Goal's current skills change from inside an Activation (a control
/// the driver applies), and a UI's feedback is a run opportunity of its own.
#[tokio::test]
async fn skills_control_and_feedback() {
    let env = Env::new();
    let qd = env.queue_dir.clone();
    let root = env.root.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        let header = header_of(req);
        if act(req) == 1 && this_result(req, "r1").is_none() {
            let sid = session_id_of(req);
            let queue = {
                let env = Env::at(&root);
                let e = block(async move { env.agent().sessions().lookup(&sid).await })
                    .unwrap()
                    .unwrap();
                queue_of(&SessionDir::open(&e.location).unwrap())
            };
            post_blocking(
                &qd,
                &queue,
                PostedInput::control(
                    APP,
                    "skills-1",
                    ControlCommand::GoalSkills {
                        add: vec![GoalSkill {
                            name: "triage".into(),
                            reference: Some("skills/triage.md".into()),
                            version: None,
                            note: None,
                        }],
                        remove: Vec::new(),
                    },
                ),
            );
            return tool_call("s1", "shell", json!({ "command": "true" }));
        }
        if header.contains("kind=\"feedback\"") {
            assert!(render(&req.messages).contains("please also check the wiki"));
        }
        no_action()
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("skillful");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.until("skill", |h| h.state(&g.goal_id).is_some_and(|s| s.current_skills.iter().any(|k| k.name == "triage")))
        .await;
    h.sup
        .goal_feedback(&g.goal_id, "please also check the wiki", "ui_session:ui-1")
        .await
        .unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    let a = &h.activations(&g.goal_id)[1];
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Feedback);
    assert!(a.reasons[0].note.as_deref().unwrap().contains("ui_session:ui-1"));
    h.shutdown().await;
}

// ---- crash windows: a child process hosts the goal and dies ----

const ENV_ROOT: &str = "LIBOPENDAN_GOAL_TEST_ROOT";
const ENV_SCENARIO: &str = "LIBOPENDAN_GOAL_TEST_SCENARIO";

/// Content based scripts the child and the parent share.
fn crash_script(scenario: &str, root: &Path) -> Arc<ScriptedLlm> {
    let marker = root.join("marker");
    match scenario {
        // The Activation runs a long tool call (the parent kills the child
        // meanwhile), then reports.
        "slow" => ScriptedLlm::new(move |req, _| match has_tool_result(req, "long") {
            Some(_) => no_action(),
            None if act(req) > 1 => no_action(),
            None => tool_call(
                "long",
                "shell",
                json!({ "command": format!("touch {}; sleep 30", marker.display()) }),
            ),
        }),
        // Recovery must not infer again.
        "silent" => ScriptedLlm::new(|req, _| panic!("no inference expected: {}", render(&req.messages))),
        _ => ScriptedLlm::new(|_, _| no_action()),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn child_goal_host() {
    let (Ok(root), Ok(scenario)) = (std::env::var(ENV_ROOT), std::env::var(ENV_SCENARIO)) else {
        return;
    };
    let env = Env::at(Path::new(&root));
    let h = hosted(&env, crash_script(&scenario, Path::new(&root)));
    let started = std::time::Instant::now();
    let mut advanced = false;
    while started.elapsed() < Duration::from_secs(60) {
        h.tick().await;
        if scenario == "fire" && !advanced {
            h.clock.advance(SLOT * 1000);
            advanced = true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn spawn_host(env: &Env, scenario: &str, fault: Option<&str>) -> std::process::Child {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "child_goal_host", "--nocapture", "--test-threads=1"])
        .env(ENV_ROOT, &env.root)
        .env(ENV_SCENARIO, scenario)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match fault {
        Some(f) => cmd.env("LIBOPENDAN_FAULT", f),
        None => cmd.env_remove("LIBOPENDAN_FAULT"),
    };
    cmd.spawn().unwrap()
}

fn wait_exit(child: &mut std::process::Child) -> std::process::ExitStatus {
    let start = std::time::Instant::now();
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            return st;
        }
        if start.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            panic!("child did not exit in time");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn goal_sessions(h: &Hosted) -> usize {
    block(h.agent.sessions().query(&RegistryQuery {
        kind: Some(SessionKind::Goal),
        ..Default::default()
    }))
    .unwrap()
    .len()
}

/// V02: the host dies after the Goal is written and its epoch prepared, before
/// the Goal Session exists: the next host creates it, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_dying_before_the_session_exists_is_caught_up() {
    let env = Env::new();
    let agent = env.agent();
    let mut req = goal_req("crash before create");
    req.schedule.start_on_create = true;
    let g = agent.goals().create(&req, &owner()).await.unwrap();
    let mut child = spawn_host(&env, "quick", Some("goal:before_session_create"));
    assert!(!wait_exit(&mut child).success());
    assert!(agent.sessions().lookup(&g.session.sid).await.unwrap().is_none());
    let h = hosted(&env, crash_script("quick", &env.root));
    h.until("activation", |h| h.activations(&g.goal_id).len() == 1).await;
    assert_eq!(goal_sessions(&h), 1);
    h.shutdown().await;
}

/// V15: an Activation killed in the middle goes on in the same (epoch, seq):
/// its header is not assembled again and one record is written.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_activation_killed_mid_run_continues_where_it_was() {
    let env = Env::new();
    let agent = env.agent();
    let mut req = goal_req("crash mid run");
    req.schedule.start_on_create = true;
    let g = agent.goals().create(&req, &owner()).await.unwrap();
    let mut child = spawn_host(&env, "slow", None);
    let marker = env.root.join("marker");
    let start = std::time::Instant::now();
    while !marker.exists() {
        assert!(start.elapsed() < Duration::from_secs(30), "the tool never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    let _ = child.wait();
    let llm = crash_script("slow", &env.root);
    let h = hosted(&env, llm.clone());
    // Nothing goes on by itself after the restart.
    h.resume_after_restart(&g.session.sid).await;
    h.until("activation", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!((a.epoch, a.seq, a.outcome), (1, 1, ActivationOutcome::Completed));
    let last = llm.requests.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        user_texts(&last).iter().filter(|t| t.contains("<goal_activation goal=")).count(),
        1
    );
    assert_eq!(h.session(&g.goal_id).state().unwrap().turn_seq, 1);
    for _ in 0..10 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(h.activations(&g.goal_id).len(), 1);
    h.shutdown().await;
}

/// V16: the Turn's close is committed but the Goal State / Activation record
/// are not (fully) written: the next drive writes them once, without
/// inferring again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_closed_activation_is_written_back_once_after_a_crash() {
    for fault in [
        "finish_run:after_commit",
        "goal:after_state_publish",
        "goal:after_activation_append",
    ] {
        let env = Env::new();
        let agent = env.agent();
        let mut req = goal_req("crash at write back");
        req.schedule.start_on_create = true;
        let g = agent.goals().create(&req, &owner()).await.unwrap();
        let mut child = spawn_host(&env, "quick", Some(fault));
        assert!(!wait_exit(&mut child).success(), "{fault}");
        let h = hosted(&env, crash_script("silent", &env.root));
        h.until("written back", |h| {
            h.activations(&g.goal_id).len() == 1
                && h.state(&g.goal_id).is_some_and(|s| s.usage.activations == 1)
                && h.session(&g.goal_id)
                    .state()
                    .unwrap()
                    .goal
                    .is_some_and(|x| !x.needs_flush())
        })
        .await;
        for _ in 0..10 {
            h.tick().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(h.activations(&g.goal_id).len(), 1, "{fault}");
        assert_eq!(h.state(&g.goal_id).unwrap().last_activation.unwrap().seq, 1);
        h.shutdown().await;
    }
}

/// A fire recorded as pending but not posted is posted again with the same
/// key: one Activation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pending_fire_is_posted_once_after_a_crash() {
    let env = Env::new();
    let agent = env.agent();
    let mut req = goal_req("crash at fire");
    req.schedule.every_secs = Some(SLOT);
    let g = agent.goals().create(&req, &owner()).await.unwrap();
    let mut child = spawn_host(&env, "fire", Some("goal:after_fire_pending"));
    assert!(!wait_exit(&mut child).success());
    let pending = agent.goals().schedule(&g.goal_id).await.unwrap().unwrap().pending.unwrap();
    let h = hosted(&env, crash_script("quick", &env.root));
    h.until("activation", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.reasons[0].key, pending.key);
    let sch = h.agent.goals().schedule(&g.goal_id).await.unwrap().unwrap();
    assert!(sch.pending.is_none());
    assert_eq!(sch.last_posted_key.as_deref(), Some(pending.key.as_str()));
    h.shutdown().await;
}

/// A kill -9 in the middle of a tool call, and a run opportunity queued
/// meanwhile: the resumed run first finishes its tool batch (the input
/// cannot be placed in the middle of it), the queued fire is the next
/// Activation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn input_queued_while_a_killed_activation_was_down_waits_for_its_batch() {
    let env = Env::new();
    let agent = env.agent();
    let mut req = goal_req("queued while down");
    req.schedule.start_on_create = true;
    let g = agent.goals().create(&req, &owner()).await.unwrap();
    let mut child = spawn_host(&env, "slow", None);
    let marker = env.root.join("marker");
    let start = std::time::Instant::now();
    while !marker.exists() {
        assert!(start.elapsed() < Duration::from_secs(30), "the tool never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    let _ = child.wait();
    let key = libopendan::goal::scheduled_key(&g.goal_id, "e300", 42, 3);
    libopendan::goal::post_activation(
        agent.as_ref(),
        &g,
        APP,
        ActivationReasonKind::Scheduled,
        &key,
        "scheduled run (every 300s); 3 slots passed",
    )
    .await
    .unwrap();
    let h = hosted(&env, crash_script("slow", &env.root));
    h.resume_after_restart(&g.session.sid).await;
    h.until("two activations", |h| h.activations(&g.goal_id).len() == 2).await;
    let acts = h.activations(&g.goal_id);
    assert_eq!(acts[0].reasons[0].kind, ActivationReasonKind::Created);
    assert_eq!(acts[0].outcome, ActivationOutcome::Completed);
    assert_eq!(acts[1].reasons[0].key, key);
    assert_eq!(acts[1].reasons[0].missed, Some(3));
    assert!(h.session(&g.goal_id).state().unwrap().last_error.is_none());
    h.shutdown().await;
}

/// A run opportunity taken in while an Activation is open (its run resumes
/// after a retryable error) joins that Activation; the record lists it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_opportunity_joining_an_open_activation_is_one_of_its_reasons() {
    let env = Env::new();
    let ok = env.root.join("provider_ok");
    let flag = ok.clone();
    let llm = ScriptedLlm::fallible(move |_, _| {
        if flag.exists() {
            Ok(no_action())
        } else {
            Err(llm_context::error::LLMComputeError::Provider {
                failure: llm_context::error::ProviderFailure::Transient,
                message: "busy".into(),
            })
        }
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("joined reasons");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation open, provider busy", |h| {
        block(h.agent.sessions().lookup(&h.goal_now(&g.goal_id).session.sid))
            .unwrap()
            .is_some_and(|e| e.status.turn_open && e.status.last_error.is_some())
    })
    .await;
    let key = libopendan::goal::scheduled_key(&g.goal_id, "e300", 42, 3);
    libopendan::goal::post_activation(
        h.agent.as_ref(),
        &g,
        APP,
        ActivationReasonKind::Scheduled,
        &key,
        "scheduled run (every 300s); 3 slots passed",
    )
    .await
    .unwrap();
    std::fs::write(&ok, "ok").unwrap();
    h.until("activation", |h| h.activations(&g.goal_id).len() == 1).await;
    for _ in 0..20 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let acts = h.activations(&g.goal_id);
    assert_eq!(acts.len(), 1, "{acts:?}");
    let kinds: Vec<ActivationReasonKind> = acts[0].reasons.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, vec![ActivationReasonKind::Created, ActivationReasonKind::Scheduled]);
    assert_eq!(acts[0].reasons[1].missed, Some(3));
    h.shutdown().await;
}

/// V14 (notify TODO): the questions of an Activation reach the user as
/// notifications — one per question text, a question that is no longer
/// asked is canceled; the answer comes back as an `answer` Activation and
/// the question records it.
#[tokio::test]
async fn goal_questions_reach_the_user_and_answers_come_back() {
    use libopendan::notify::{LocalNotify, NotifyAnswer, NotifyHost, NotifyListReq, NotifyStatus};
    let env = Env::new();
    let local = Arc::new(LocalNotify::enable(&env.agent_root, AGENT).unwrap());
    let llm = ScriptedLlm::new(|req, _| {
        if !is_goal_req(req) {
            return text("not a goal");
        }
        match act(req) {
            1 => report(json!({ "decision": "needs_info",
                                "questions": ["Which repository should I watch?", "How often?"] })),
            2 => report(json!({ "decision": "needs_info",
                                "questions": ["Which repository should I watch?"] })),
            _ => report(json!({ "decision": "acted", "distance": "watching" })),
        }
    });
    let mut deps = host_deps(&env, llm.clone());
    deps.notify = Some(local.clone());
    let clock = ManualClock::at(libopendan::now_ms());
    deps.options.goal_clock = GoalClock(clock.clone());
    let mut opts = GoalHostOptions::new(
        env.agent_root.join("sessions"),
        json!({ "tools": { "enabled": true } }),
    );
    opts.clock = clock.clone();
    opts.answers_every = Duration::ZERO;
    let h = Hosted {
        sup: Supervisor::new(deps, None).with_goals(GoalHost::new(opts)),
        clock,
        agent: env.agent(),
    };
    let mut req = goal_req("watch a repository");
    req.title = Some("repo watcher".into());
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    let sent = local.list(NotifyListReq::default()).await.unwrap();
    assert_eq!(sent.len(), 2, "{sent:#?}");
    for v in &sent {
        assert_eq!(v.source.goal_id.as_deref(), Some(g.goal_id.as_str()));
        assert_eq!(v.source.operation.as_deref(), Some("repo watcher"));
    }
    let st = h.state(&g.goal_id).unwrap();
    assert!(st.questions.iter().all(|q| q.notify_id.is_some()));
    let repo = st.questions[0].notify_id.clone().unwrap();
    let often = st.questions[1].notify_id.clone().unwrap();

    // The same question again is the same notification; the dropped one is
    // canceled.
    h.sup.goal_activate(&g.goal_id, "again", "look again").await.unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    assert_eq!(local.list(NotifyListReq::default()).await.unwrap().len(), 2);
    let dropped = local.state(&often).await.unwrap();
    assert_eq!(dropped.status, NotifyStatus::Canceled);
    assert_eq!(dropped.closed_reason.as_deref(), Some("goal_dropped"));
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.questions.len(), 1);
    assert_eq!(st.questions[0].notify_id.as_deref(), Some(repo.as_str()));

    // The user answers: an `answer` Activation, once.
    local.answer(&repo, NotifyAnswer::text("buckyos/buckyos"), None).await.unwrap();
    h.until("answer activation", |h| h.activations(&g.goal_id).len() == 3).await;
    let a = &h.activations(&g.goal_id)[2];
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Answer);
    assert_eq!(a.reasons[0].reference.as_deref(), Some(repo.as_str()));
    let header = last_header(&llm);
    assert!(header.contains("kind=\"answer\""), "{header}");
    assert!(header.contains("buckyos/buckyos"), "{header}");
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.questions[0].status, Some(GoalQuestionStatus::Answered));
    assert_eq!(st.questions[0].answer.as_deref(), Some("buckyos/buckyos"));
    for _ in 0..10 {
        h.tick().await;
    }
    assert_eq!(h.activations(&g.goal_id).len(), 3, "an answer opens one Activation");
    h.shutdown().await;
}

/// A Goal whose workspace is gone: its Goal Session fails for good, the
/// Goal State says why (no Activation was open, so none is recorded), and a
/// restart after the workspace is back runs it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_workspace_is_told_by_the_goal_state_and_restart_recovers() {
    let env = Env::new();
    let directory = env.root.join("project");
    let moved = env.root.join("moved");
    std::fs::create_dir(&directory).unwrap();
    let ws = env.workspace(&directory).await;
    let llm = ScriptedLlm::new(|_, _| no_action());
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("keep the project tidy");
    req.schedule.every_secs = Some(SLOT);
    req.schedule.start_on_create = true;
    req.scope.workspace = Some(ws.workspace_id.clone());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    std::fs::rename(&directory, &moved).unwrap();
    h.clock.advance(SLOT * 1000);
    h.until("the reason in the goal state", |h| {
        h.state(&g.goal_id).is_some_and(|s| s.last_error.is_some())
    })
    .await;
    let error = h.state(&g.goal_id).unwrap().last_error.unwrap();
    assert_eq!(error["kind"], "workspace_binding_invalid");
    assert!(error["message"].as_str().unwrap().contains(&ws.workspace_id), "{error}");
    assert!(error["recovery"].as_str().unwrap().contains("restart the goal"), "{error}");
    let sd = h.session(&g.goal_id);
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Failed));
    assert_eq!(h.activations(&g.goal_id).len(), 1, "no activation was open");
    assert_eq!(h.goal(&g.goal_id).await.status, GoalStatus::Active);
    assert_eq!(llm.count(), 1);
    std::fs::rename(&moved, &directory).unwrap();
    let restart = GoalRestart { reason: "the workspace is back".into(), carry_state: true };
    let g2 = h.agent.goals().restart(&g.goal_id, &restart, &owner()).await.unwrap();
    assert_eq!(g2.session.epoch, 2);
    h.until("an activation of epoch 2", |h| {
        h.activations(&g.goal_id).iter().any(|a| a.epoch == 2 && a.outcome == ActivationOutcome::Completed)
    })
    .await;
    assert!(last_header(&llm).contains("<last_error>"), "the new context is told what happened");
    h.until("the error cleared", |h| h.state(&g.goal_id).is_some_and(|s| s.last_error.is_none())).await;
    h.shutdown().await;
}

/// The workspace goes away while an Activation runs: that Activation is
/// recorded as failed with the reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_workspace_lost_mid_activation_closes_it_as_failed() {
    let env = Env::new();
    let directory = env.root.join("project");
    let moved = env.root.join("moved");
    std::fs::create_dir(&directory).unwrap();
    let ws = env.workspace(&directory).await;
    let (from, to) = (directory.clone(), moved.clone());
    let llm = ScriptedLlm::new(move |req, _| {
        if this_result(req, "c1").is_some() {
            return no_action();
        }
        std::fs::rename(&from, &to).unwrap();
        tool_call("c1", "shell", json!({ "command": "echo looked" }))
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("keep the project tidy");
    req.schedule.start_on_create = true;
    req.scope.workspace = Some(ws.workspace_id.clone());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("the failed activation", |h| !h.activations(&g.goal_id).is_empty()).await;
    let acts = h.activations(&g.goal_id);
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0].outcome, ActivationOutcome::Failed);
    assert!(acts[0].end_reason.as_deref().unwrap().contains("workspace binding invalid"), "{acts:?}");
    assert!(acts[0].cost.total_tokens > 0);
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.last_error.as_ref().unwrap()["kind"], "workspace_binding_invalid");
    assert_eq!(st.last_activation.as_ref().unwrap().outcome, ActivationOutcome::Failed);
    assert_eq!(st.usage.activations, 1);
    let state = h.session(&g.goal_id).state().unwrap();
    assert_eq!(state.outcome, Some(Outcome::Failed));
    assert!(!state.goal.as_ref().unwrap().needs_flush());
    assert_eq!(llm.count(), 1);
    h.shutdown().await;
}

/// The runtime of the workspace is out for a while (switched off, or
/// registered by another host for a moment): the Goal Session waits instead
/// of ending, and the activation that came due meanwhile runs once the
/// runtime is back, in the same session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_runtime_out_for_a_while_holds_the_goal_session_instead_of_ending_it() {
    let env = Env::new();
    let directory = env.root.join("project");
    std::fs::create_dir(&directory).unwrap();
    let ws = env.workspace(&directory).await;
    let llm = ScriptedLlm::new(|_, _| no_action());
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("keep the project tidy");
    req.schedule.every_secs = Some(SLOT);
    req.schedule.start_on_create = true;
    req.scope.workspace = Some(ws.workspace_id.clone());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.agent.workspaces().set_runtime_available("container", false, "test").await.unwrap();
    h.clock.advance(SLOT * 1000);
    for _ in 0..40 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let state = h.session(&g.goal_id).state().unwrap();
    assert_ne!(state.run_state, RunState::Finished, "the session waits: {:?}", state.last_error);
    assert_eq!(h.activations(&g.goal_id).len(), 1, "nothing ran meanwhile");
    assert!(h.state(&g.goal_id).unwrap().last_error.is_none());
    h.agent.workspaces().set_runtime_available("container", true, "test").await.unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    assert_eq!(h.goal(&g.goal_id).await.session.epoch, 1, "the same session went on");
    assert_eq!(llm.count(), 2);
    h.shutdown().await;
}

/// A Goal Session that ended on its workspace is replaced by the host once
/// the workspace is usable again. When an epoch the host started ends the
/// same way soon after, the Goal waits for the user, who is told once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_host_restarts_a_goal_whose_session_lost_its_workspace_once_it_is_back() {
    let env = Env::new();
    let directory = env.root.join("project");
    let moved = env.root.join("moved");
    std::fs::create_dir(&directory).unwrap();
    let ws = env.workspace(&directory).await;
    let llm = ScriptedLlm::new(|_, _| no_action());
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("keep the project tidy");
    req.schedule.every_secs = Some(SLOT);
    req.schedule.start_on_create = true;
    req.scope.workspace = Some(ws.workspace_id.clone());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    let ended = |h: &Hosted| h.session(&g.goal_id).state().unwrap().run_state == RunState::Finished;
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;

    std::fs::rename(&directory, &moved).unwrap();
    h.clock.advance(SLOT * 1000);
    h.until("epoch 1 ended", ended).await;
    for _ in 0..5 {
        h.tick().await;
    }
    assert_eq!(h.goal(&g.goal_id).await.session.epoch, 1, "not while the workspace is gone");
    std::fs::rename(&moved, &directory).unwrap();
    h.clock.advance(61_000);
    h.until("restarted by the host", |h| h.goal_now(&g.goal_id).session.epoch == 2).await;
    let changes = h.agent.goals().changes(&g.goal_id, 50).await.unwrap();
    let restart = changes.iter().rev().find(|c| c.kind == "restarted").expect("a restart change");
    assert!(restart.reason.as_deref().unwrap().contains("usable again"), "{restart:?}");
    h.until("an activation of epoch 2", |h| {
        h.activations(&g.goal_id).iter().any(|a| a.epoch == 2 && a.outcome == ActivationOutcome::Completed)
    })
    .await;

    // Lost again soon after: no second restart; the user is told once the
    // host has waited for the workspace long enough.
    std::fs::rename(&directory, &moved).unwrap();
    h.clock.advance(SLOT * 1000);
    h.until("epoch 2 ended", ended).await;
    std::fs::rename(&moved, &directory).unwrap();
    h.clock.advance(61_000);
    for _ in 0..5 {
        h.tick().await;
    }
    assert_eq!(h.goal(&g.goal_id).await.session.epoch, 2, "the host does not restart an epoch it started that ended soon");
    let refused = h.sup.goal_activate(&g.goal_id, "meanwhile", "look").await.unwrap_err();
    assert!(refused.to_string().contains("restart the goal"), "{refused}");
    assert_eq!(schedule_of(&h, &g.goal_id).ended_notified_epoch, 0, "not told before the wait is over");
    h.clock.advance(600_000);
    h.until("told", |h| schedule_of(h, &g.goal_id).ended_notified_epoch == 2).await;
    assert_eq!(h.goal(&g.goal_id).await.session.epoch, 2);
    h.shutdown().await;
}

/// A Goal Session's shell names its Goal in `OPENDAN_GOAL_ID`, as the
/// Goal's jobs do: the manuals build paths and keys from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_goal_sessions_shell_knows_its_goal() {
    let env = Env::new();
    let seen = Arc::new(std::sync::Mutex::new(None::<String>));
    let out = seen.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if let Some(result) = this_result(req, "c1") {
            *out.lock().unwrap() = Some(result);
            return no_action();
        }
        tool_call("c1", "shell", json!({ "command": "echo \"goal=[$OPENDAN_GOAL_ID]\"" }))
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("look after the notes");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("the activation", |h| !h.activations(&g.goal_id).is_empty()).await;
    let result = seen.lock().unwrap().clone().expect("the shell ran");
    assert!(result.contains(&format!("goal=[{}]", g.goal_id)), "{result}");
    h.shutdown().await;
}

// ---- the gate of run opportunities (TODO H, architecture §12.1.1) ------

fn schedule_of(h: &Hosted, id: &str) -> GoalSchedule {
    block(h.agent.goals().schedule(id)).unwrap().expect("schedule")
}

/// H3 with a test double: a scheduled check that returns false does not
/// infer; one that returns true opens an Activation with its reason; the
/// script's `state` goes back to the next check; an error infers nothing
/// and is recorded with its count.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_check_script_decides_scheduled_inferences_and_keeps_its_state() {
    use libopendan::goal_check::{CheckVerdict, FnCheckRunner};
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let ctxs = seen.clone();
    let h = hosted_opts(&env, llm.clone(), json!({ "tools": { "enabled": true } }), move |o| {
        o.checks = Arc::new(FnCheckRunner(move |_script: &Path, ctx: &Value, state: &Value| {
            ctxs.lock().unwrap().push(ctx.clone());
            let n = state["n"].as_u64().unwrap_or(0);
            if n == 3 {
                return Err("boom: the script threw".into());
            }
            Ok(CheckVerdict { run: n == 2, reason: Some(format!("n={n}")), state: Some(json!({ "n": n + 1 })), ..Default::default() })
        }));
    });
    let mut req = goal_req("watch a folder");
    req.schedule.every_secs = Some(SLOT);
    req.check_script = Some("export default (ctx, state) => true;\n".into());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    assert_eq!(g.schedule.check.as_ref().unwrap().version, 1);
    h.tick().await;
    // The start was a check (no `--start`): n=0, false.
    assert_eq!(schedule_of(&h, &g.goal_id).last_check.unwrap().outcome, CheckOutcome::False);
    h.clock.advance(SLOT * 1000);
    h.tick().await;
    assert!(h.activations(&g.goal_id).is_empty());
    h.clock.advance(SLOT * 1000);
    h.until("an activation the check let through", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Scheduled);
    assert!(a.reasons[0].note.as_deref().unwrap().contains("n=2"), "{a:?}");
    let s = schedule_of(&h, &g.goal_id);
    assert_eq!((s.stats.checks_false, s.stats.checks_true), (2, 1), "{s:?}");
    assert_eq!(s.check_state, Some(json!({ "n": 3 })));
    // The ctx the script got.
    let ctx = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(ctx["goal_id"], g.goal_id);
    assert_eq!(ctx["trigger"], "scheduled");
    assert!(ctx["last_check_at_ms"].is_number() && ctx["agent_root"].is_string(), "{ctx}");
    // An error: no inference, recorded with the count.
    h.clock.advance(SLOT * 1000);
    h.tick().await;
    let s = schedule_of(&h, &g.goal_id);
    assert_eq!(s.check_errors, 1);
    assert!(s.last_check_error.as_deref().unwrap().contains("boom"));
    assert!(s.skipped.iter().any(|k| k.reason == "check_error"));
    assert_eq!(h.activations(&g.goal_id).len(), 1);
    // The header shows the gate to the Goal.
    let header = last_header(&llm);
    assert!(header.contains("<gate hard_interval_secs=\"0\""), "{header}");
    assert!(header.contains("check_script=\"version 1 by owner\""), "{header}");
    assert!(header.contains("checks_false=\"2\""), "{header}");
    h.shutdown().await;
}


/// A reminder at a known time needs no inference: the check names the
/// notification and the host sends it, also while the hard interval holds
/// the Goal's inferences (`ctx.held`). Held, a `run: true` is set aside
/// whole (no notification, the state stays) and comes back at the next
/// check; past the gate it is sent with the Activation. A notification
/// that cannot be sent is a failed check whose state stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_check_sends_reminders_without_inference_even_while_held() {
    use libopendan::goal_check::{CheckNotify, CheckVerdict, FnCheckRunner};
    use libopendan::notify::{LocalNotify, NotifyHost, NotifyLevel, NotifyListReq};
    let env = Env::new();
    let local = Arc::new(LocalNotify::enable(&env.agent_root, AGENT).unwrap());
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let ctxs = seen.clone();
    let notice = |title: &str| CheckNotify {
        title: title.into(),
        message: Some("10 minutes away from the desk".into()),
        url: None,
        level: Some(NotifyLevel::Timely),
    };
    let h = hosted_notify(&env, llm.clone(), json!({ "tools": { "enabled": true } }), Some(local.clone()), move |o| {
        o.checks = Arc::new(FnCheckRunner(move |_: &Path, ctx: &Value, state: &Value| {
            ctxs.lock().unwrap().push(ctx.clone());
            let n = state["n"].as_u64().unwrap_or(0);
            Ok(match n {
                0 => CheckVerdict { notify: Some(notice("Stand up")), state: Some(json!({ "n": 1 })), ..Default::default() },
                1 => CheckVerdict {
                    run: true,
                    reason: Some("the reminders changed".into()),
                    notify: Some(notice("Stand up again")),
                    state: Some(json!({ "n": 2 })),
                },
                _ => CheckVerdict::default(),
            })
        }));
    });
    let mut req = goal_req("remind the user to stand up");
    req.title = Some("stand-up reminder".into());
    req.schedule.every_secs = Some(SLOT);
    req.schedule.min_interval_secs = Some(3 * SLOT);
    req.schedule.timezone = Some("Asia/Shanghai".into());
    req.schedule.start_on_create = true;
    req.check_script = Some("export default () => false;\n".into());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;

    // Held by the hard interval: the reminder goes out, nothing infers.
    h.clock.advance(SLOT * 1000);
    h.until("the reminder", |h| schedule_of(h, &g.goal_id).stats.notified == 1).await;
    let sent = local.list(NotifyListReq::default()).await.unwrap();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(sent[0].prompt.title.as_deref(), Some("Stand up"));
    assert_eq!(sent[0].level, NotifyLevel::Timely);
    assert_eq!(sent[0].source.goal_id.as_deref(), Some(g.goal_id.as_str()));
    assert_eq!(sent[0].source.operation.as_deref(), Some("stand-up reminder"));
    let s = schedule_of(&h, &g.goal_id);
    let last = s.last_check.clone().unwrap();
    assert_eq!((last.held.as_deref(), last.notified.as_deref()), (Some("min_interval"), Some("Stand up")));
    assert_eq!(s.check_state, Some(json!({ "n": 1 })));
    assert_eq!(s.stats.skipped_min_interval, 1);
    let ctx = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!((ctx["held"].as_str(), ctx["timezone"].as_str()), (Some("min_interval"), Some("Asia/Shanghai")));
    assert_eq!(h.activations(&g.goal_id).len(), 1);

    // Still held: a `true` is set aside with its notification and state.
    h.clock.advance(SLOT * 1000);
    h.until("the held check", |h| schedule_of(h, &g.goal_id).stats.checks_true == 1).await;
    let s = schedule_of(&h, &g.goal_id);
    assert_eq!(s.check_state, Some(json!({ "n": 1 })), "the state stays");
    assert_eq!(s.stats.notified, 1);
    assert_eq!(local.list(NotifyListReq::default()).await.unwrap().len(), 1);
    assert_eq!(h.activations(&g.goal_id).len(), 1);

    // Past the interval the same check opens an Activation and its
    // notification goes out.
    h.clock.advance(SLOT * 1000);
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    let a = &h.activations(&g.goal_id)[1];
    assert!(a.reasons[0].note.as_deref().unwrap().contains("the reminders changed"), "{a:?}");
    let s = schedule_of(&h, &g.goal_id);
    assert_eq!((s.stats.notified, s.check_state.clone()), (2, Some(json!({ "n": 2 }))));
    let titles: Vec<_> = local.list(NotifyListReq::default()).await.unwrap().into_iter().filter_map(|v| v.prompt.title).collect();
    assert!(titles.contains(&"Stand up again".to_string()), "{titles:?}");
    let header = last_header(&llm);
    assert!(header.contains("notifications_by_checks=\"2\""), "{header}");
    assert!(header.contains("notified=\"Stand up again\""), "{header}");
    h.shutdown().await;

    // No notification service: the check failed, its state stays.
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted_opts(&env, llm, json!({ "tools": { "enabled": true } }), move |o| {
        o.checks = Arc::new(FnCheckRunner(move |_: &Path, _: &Value, _: &Value| {
            Ok(CheckVerdict { notify: Some(notice("Stand up")), state: Some(json!({ "n": 1 })), ..Default::default() })
        }));
    });
    let mut req = goal_req("remind the user to stand up");
    req.schedule.every_secs = Some(SLOT);
    req.check_script = Some("export default () => false;\n".into());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.tick().await;
    let s = schedule_of(&h, &g.goal_id);
    assert_eq!(s.check_errors, 1, "{s:?}");
    assert!(s.last_check_error.as_deref().unwrap().contains("was not sent"), "{s:?}");
    assert_eq!((s.check_state.clone(), s.stats.notified), (None, 0));
    assert!(h.activations(&g.goal_id).is_empty());
    h.shutdown().await;
}

/// H2: Work ends that come closer than the hard interval to the last
/// inference wait in the queue (one hold recorded) and open one Activation
/// together when the interval ends; a manual activation does not wait; the
/// header tells the Goal what its Work used and what was held.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hard_interval_holds_events_and_merges_them_into_one_activation() {
    let env = Env::new();
    let root = env.root.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return text("work done");
        }
        if act(req) == 1 && this_result(req, "r1").is_none() {
            create_work(&root, &session_id_of(req), "check item 1", "w1").unwrap();
            create_work(&root, &session_id_of(req), "check item 2", "w2").unwrap();
            return report(json!({ "decision": "created_work" }));
        }
        no_action()
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("two items");
    req.schedule.start_on_create = true;
    req.schedule.min_interval_secs = Some(600);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.until("both works finished", |h| {
        works_of(h, &g.goal_id).iter().filter(|e| e.status.run_state == RunState::Finished).count() == 2
    })
    .await;
    h.until("the events are held", |h| h.state(&g.goal_id).is_some_and(|s| s.holding.is_some())).await;
    for _ in 0..20 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let st = h.state(&g.goal_id).unwrap();
    assert_eq!(st.holding.as_ref().unwrap().reason, HoldReason::MinInterval);
    assert_eq!(st.holds.min_interval, 1, "one hold, however many polls");
    assert_eq!(h.activations(&g.goal_id).len(), 1);
    // The interval ends: one Activation takes both ends in.
    h.clock.advance(600 * 1000);
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    let a = &h.activations(&g.goal_id)[1];
    assert_eq!(a.works_absorbed.len(), 2, "{a:?}");
    assert_eq!(a.reasons.iter().filter(|r| r.kind == ActivationReasonKind::Child).count(), 2, "{a:?}");
    let header = last_header(&llm);
    assert!(header.contains("events_held_by_interval=\"1\""), "{header}");
    let used_by_works: u64 = header
        .split("tokens_used_by_works=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .and_then(|n| n.parse().ok())
        .unwrap();
    assert!(used_by_works > 0, "the Work's tokens count: {header}");
    assert!(header.contains("period_resets_at=") && header.contains("no_action_in_a_row=\"0\""), "{header}");
    assert!(h.state(&g.goal_id).unwrap().holding.is_none());
    // A manual activation right after does not wait for the interval.
    h.sup.goal_activate(&g.goal_id, "now", "look again").await.unwrap();
    h.until("activation 3", |h| h.activations(&g.goal_id).len() == 3).await;
    assert_eq!(h.activations(&g.goal_id)[2].reasons[0].kind, ActivationReasonKind::Manual);
    assert_eq!(h.state(&g.goal_id).unwrap().consecutive_no_action, 2);
    h.shutdown().await;
}

/// H4: past the hard guarantee one Activation runs whatever the budget and
/// the check say, and says how the checks went; a dormant Goal gets none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hard_guarantee_wakes_a_goal_past_budget_and_check_but_not_a_dormant_one() {
    use libopendan::goal_check::FnCheckRunner;
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted_opts(&env, llm, json!({ "tools": { "enabled": true } }), |o| {
        o.checks = Arc::new(FnCheckRunner(|_: &Path, _: &Value, _: &Value| Err("ReferenceError: x is not defined".into())));
    });
    // The hard guarantee overrides the budget: 0 (off) or at least an hour.
    for short in [60, 600, 3599] {
        let mut bad = goal_req("too eager");
        bad.schedule.guarantee_secs = Some(short);
        let e = h.agent.goals().create(&bad, &owner()).await.unwrap_err();
        assert!(e.to_string().contains("at least 3600"), "{e}");
    }
    let mut off = goal_req("no guarantee");
    off.schedule.guarantee_secs = Some(0);
    let off = h.agent.goals().create(&off, &owner()).await.unwrap();
    let mut s = off.schedule.clone();
    s.guarantee_secs = Some(1800);
    let refused = h
        .agent
        .goals()
        .revise(&off.goal_id, &GoalRevise { expected_revision: off.revision, schedule: Some(s), ..Default::default() }, &owner())
        .await;
    assert!(refused.is_err(), "a revision is held to the same floor");
    std::fs::write(env.agent_root.join("agent.toml"), "[session.goal]\nguarantee_secs = 600\n").unwrap();
    assert!(libopendan::SessionTemplate::load("goal", Some(&env.agent_root)).is_err());
    std::fs::remove_file(env.agent_root.join("agent.toml")).unwrap();
    let mut req = goal_req("guarded");
    req.schedule.every_secs = Some(SLOT);
    req.schedule.guarantee_secs = Some(3600);
    req.check_script = Some("export default () => x;\n".into());
    req.budget.period.max_activations = Some(0);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.tick().await;
    h.clock.advance(SLOT * 1000);
    h.tick().await;
    let s = schedule_of(&h, &g.goal_id);
    assert!(s.skipped.iter().any(|k| k.reason == "period_budget"), "the budget refuses the slot: {s:?}");
    assert!(h.activations(&g.goal_id).is_empty());
    h.clock.advance(3600 * 1000);
    h.until("the guarantee", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Guarantee, "{a:?}");
    assert_eq!(schedule_of(&h, &g.goal_id).stats.guarantees, 1);
    // Once per quiet stretch.
    for _ in 0..5 {
        h.tick().await;
    }
    assert_eq!(h.activations(&g.goal_id).len(), 1);
    // A dormant Goal: no guarantee.
    h.agent
        .goals()
        .set_status(&g.goal_id, &GoalStatusChange { status: GoalStatus::Paused, reason: Some("sleep".into()), evidence: None }, &owner())
        .await
        .unwrap();
    h.clock.advance(2 * 3600 * 1000);
    for _ in 0..10 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(h.activations(&g.goal_id).len(), 1);
    h.shutdown().await;
}

/// H5: the agent's background total stops every Goal when their tokens
/// together reach it; each one's hard guarantee still wakes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_agent_total_holds_every_goal_but_their_guarantees() {
    let env = Env::new();
    // The first Activations count against no total (`early_activations`): none here.
    std::fs::write(env.agent_root.join("agent.toml"), "[session.goal]\nearly_activations = 0\n[session.goal.agent_budget]\nmax_total_tokens = 20\n").unwrap();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted(&env, llm);
    let mut ids = Vec::new();
    for name in ["a", "b"] {
        let mut req = goal_req(name);
        req.schedule.every_secs = Some(SLOT);
        req.schedule.guarantee_secs = Some(3600);
        ids.push(h.agent.goals().create(&req, &owner()).await.unwrap().goal_id);
    }
    h.tick().await;
    h.clock.advance(SLOT * 1000);
    h.until("one activation each", |h| ids.iter().all(|id| h.activations(id).len() == 1)).await;
    h.clock.advance(SLOT * 1000);
    h.until("both skipped by the total", |h| {
        ids.iter().all(|id| schedule_of(h, id).skipped.iter().any(|k| k.reason == "agent_budget"))
    })
    .await;
    assert!(ids.iter().all(|id| h.activations(id).len() == 1));
    h.clock.advance(3600 * 1000);
    h.until("both guarantees", |h| ids.iter().all(|id| h.activations(id).len() == 2)).await;
    for id in &ids {
        assert_eq!(h.activations(id)[1].reasons[0].kind, ActivationReasonKind::Guarantee);
    }
    h.shutdown().await;
}

/// #830: a Goal's first Activations (`early_activations`) get
/// `early_multiplier` times their budget, and their Rounds count against
/// neither the period budget nor the agent's total; the next one is the
/// usual size and counted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_first_activations_get_a_larger_budget_that_no_total_counts() {
    let env = Env::new();
    std::fs::write(
        env.agent_root.join("agent.toml"),
        "[session.goal]\nearly_activations = 2\nearly_multiplier = 10\n[session.goal.agent_budget]\nmax_total_tokens = 10\n",
    )
    .unwrap();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("watch");
    req.schedule.every_secs = Some(SLOT);
    req.schedule.guarantee_secs = Some(3600);
    req.budget.activation.max_total_tokens = Some(1000);
    req.budget.activation.max_wall_secs = Some(600);
    let id = h.agent.goals().create(&req, &owner()).await.unwrap().goal_id;
    h.tick().await;
    for n in 1..=3 {
        h.clock.advance(SLOT * 1000);
        h.until(&format!("activation {n}"), |h| h.activations(&id).len() == n).await;
        let header = last_header(&llm);
        if n <= 2 {
            assert!(header.contains(r#"activation_max_tokens="10000""#), "{n}: {header}");
            assert!(header.contains(r#"activation_max_wall_secs="6000""#), "{n}: {header}");
            assert!(header.contains(r#"activation_early="true""#), "{n}: {header}");
        } else {
            assert!(header.contains(r#"activation_max_tokens="1000""#), "{n}: {header}");
            assert!(!header.contains("activation_early"), "{n}: {header}");
        }
    }
    // The third was counted: the agent's total is used up now.
    h.clock.advance(SLOT * 1000);
    h.until("skipped by the total", |h| schedule_of(h, &id).skipped.iter().any(|k| k.reason == "agent_budget")).await;
    assert_eq!(h.activations(&id).len(), 3);
    let usage = h.session(&id).usage().unwrap();
    let exempt: u64 = usage.iter().filter(|r| r.budget_exempt).map(|r| r.total_tokens).sum();
    let counted: u64 = usage.iter().filter(|r| !r.budget_exempt).map(|r| r.total_tokens).sum();
    assert!(exempt > 0 && counted > 0, "{usage:?}");
    let state = h.state(&id).unwrap();
    assert_eq!((state.usage.early_tokens, state.usage.tokens), (exempt, counted));
    h.shutdown().await;
}

/// The owner sets the activation budget of every Goal (`goals.settings_set`):
/// it goes over `agent.toml`, and a Goal's own over it.
#[test]
fn the_owners_activation_budget_goes_over_the_package() {
    let env = Env::new();
    std::fs::write(env.agent_root.join("agent.toml"), "[session.goal.budget.activation]\nmax_total_tokens = 300000\nmax_wall_secs = 1800\n").unwrap();
    let root = env.agent_root.as_path();
    assert_eq!(libopendan::goal::defaults(Some(root), "goal").budget.activation.max_total_tokens, Some(300_000));
    let budget = ActivationBudget { max_total_tokens: Some(1_000_000), ..Default::default() };
    let set = libopendan::goal::set_owner_activation_budget(root, budget, "alice", 7).unwrap();
    assert_eq!(set.updated_by.as_deref(), Some("alice"));
    let path = root.join(libopendan::goal::GOAL_SETTINGS_FILE);
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved, serde_json::json!({
        "schema": "opendan.goal_settings/1", "activation": {"max_total_tokens": 1_000_000}, "updated_by": "alice", "updated_at_ms": 7,
    }));
    let d = libopendan::goal::defaults(Some(root), "goal");
    assert_eq!((d.budget.activation.max_total_tokens, d.budget.activation.max_wall_secs), (Some(1_000_000), Some(1800)));
    assert_eq!((d.early_activations, d.early_multiplier), (3, 10));
    let view = libopendan::goal::settings_view(Some(root));
    assert_eq!(view["package"]["activation"]["max_total_tokens"], 300_000);
    assert_eq!(view["effective"]["activation"]["max_total_tokens"], 1_000_000);
    assert_eq!(view["settings"]["activation"]["max_total_tokens"], 1_000_000);
    // A Goal's own budget goes over the owner's.
    let mut goal_budget = GoalBudget::default();
    goal_budget.activation.max_total_tokens = Some(50_000);
    let goal = GoalBudget { activation: goal_budget.activation.clone(), ..Default::default() }.over(&d.budget);
    assert_eq!(goal.activation.max_total_tokens, Some(50_000));
    // Settings of another format are left out until the owner sets the budget again.
    let mut other = saved.clone();
    other["schema"] = "opendan.goal_settings/2".into();
    std::fs::write(&path, other.to_string()).unwrap();
    assert_eq!(libopendan::goal::defaults(Some(root), "goal").budget.activation.max_total_tokens, Some(300_000));
    std::fs::write(&path, saved.to_string()).unwrap();
    assert_eq!(libopendan::goal::defaults(Some(root), "goal").budget.activation.max_total_tokens, Some(1_000_000));
    // Back to the package's.
    libopendan::goal::set_owner_activation_budget(root, ActivationBudget::default(), "alice", 8).unwrap();
    assert_eq!(libopendan::goal::defaults(Some(root), "goal").budget.activation.max_total_tokens, Some(300_000));
    assert!(libopendan::goal::set_owner_activation_budget(root, ActivationBudget { max_runs: Some(3), ..Default::default() }, "alice", 9).is_err());
    assert!(libopendan::goal::set_owner_activation_budget(root, ActivationBudget { max_total_tokens: Some(0), ..Default::default() }, "alice", 9).is_err());
}

/// H0: a closed Activation lets go of the tasks it started; their ends open
/// no Activation of their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_closed_activation_lets_go_of_its_tasks() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| {
        if !is_goal_req(req) {
            return text("not a goal");
        }
        match this_result(req, "s1") {
            None => tool_call("s1", "shell", json!({ "command": "sleep 1; echo slept" })),
            Some(_) => no_action(),
        }
    });
    let h = hosted_with(&env, llm, json!({ "tools": { "enabled": true }, "runtime": { "task_wait_ms": 200 } }));
    let mut req = goal_req("start something long");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    assert!(h.session(&g.goal_id).state().unwrap().watched_tasks.is_empty(), "the task is not followed");
    // Its end comes and goes without an Activation.
    for _ in 0..60 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(h.activations(&g.goal_id).len(), 1, "{:?}", h.activations(&g.goal_id));
    h.shutdown().await;
}

/// H3 on the real Deno: a check may read and use the host's calls, never
/// run a command or write a file; its state goes round; it is bounded in
/// time. (Skipped without a Deno.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checks_run_on_deno_with_read_and_network_only() {
    use libopendan::goal_check::{run_for, DenoCheckRunner};
    let env = Env::new();
    let Some(mut runner) = DenoCheckRunner::discover(env.root.join("checks")) else {
        eprintln!("no Deno: skipped");
        return;
    };
    let agent = env.agent();
    let script = |name: &str, body: &str| {
        let p = env.root.join(format!("{name}.ts"));
        std::fs::write(&p, body).unwrap();
        p
    };
    let g = agent.goals().create(&goal_req("deno checks"), &owner()).await.unwrap();
    let now = libopendan::now_ms();
    let run = |p: std::path::PathBuf, r: &DenoCheckRunner| {
        let agent = agent.clone();
        let g = g.clone();
        let r = DenoCheckRunner { deno: r.deno.clone(), config: r.config.clone(), timeout: r.timeout, work_dir: r.work_dir.clone() };
        async move { run_for(agent.as_ref(), &r, &g, Some(&p), &libopendan::goal_check::CheckWhen::new("test"), now).await.unwrap() }
    };
    let cmd = run(script("cmd", "export default async () => { await new Deno.Command('echo', { args: ['x'] }).output(); return true; };\n"), &runner).await;
    assert_eq!(cmd.outcome(), CheckOutcome::Error);
    assert!(cmd.verdict.as_ref().unwrap_err().contains("run"), "{cmd:?}");
    let write = run(script("write", "export default async (ctx) => { await Deno.writeTextFile(ctx.agent_root + '/x.txt', 'x'); return true; };\n"), &runner).await;
    assert_eq!(write.outcome(), CheckOutcome::Error);
    assert!(write.verdict.as_ref().unwrap_err().contains("write"), "{write:?}");
    assert!(!env.agent_root.join("x.txt").exists());
    let ok = run(
        script(
            "ok",
            "export default async (ctx, state) => {\n  const m = await ctx.host.call('memory.status');\n  console.log('looked at', ctx.goal_id);\n  return { run: true, reason: `digest ${typeof m.digest}`, state: { n: (state?.n ?? 0) + 1, read: (await Deno.readTextFile(ctx.agent_root + '/agent.json')).length > 0 } };\n};\n",
        ),
        &runner,
    );
    std::fs::write(env.agent_root.join("agent.json"), "{}").unwrap();
    let ok = ok.await;
    let v = ok.verdict.clone().unwrap_or_else(|e| panic!("{e}\n{}", ok.log));
    assert!(v.run);
    assert_eq!(v.reason.as_deref(), Some("digest string"));
    assert_eq!(v.state, Some(json!({ "n": 1, "read": true })));
    assert!(ok.log.contains("looked at"), "{}", ok.log);
    let bad = run(script("bad", "export default () => 42;\n"), &runner).await;
    assert!(bad.verdict.unwrap_err().contains("returns {run"));
    // A notification: a title, the rest optional; the level is one of four.
    let remind = run(
        script(
            "remind",
            "export default (ctx) => ({ run: false, notify: { title: `Stand up (${ctx.timezone ?? 'UTC'})`, level: 'timely' }, state: { at: ctx.now_ms } });\n",
        ),
        &runner,
    )
    .await;
    let v = remind.verdict.clone().unwrap_or_else(|e| panic!("{e}\n{}", remind.log));
    let n = v.notify.unwrap();
    assert_eq!((n.title.as_str(), n.level), ("Stand up (UTC)", Some(libopendan::notify::NotifyLevel::Timely)));
    let loud = run(script("loud", "export default () => ({ run: false, notify: { title: 'x', level: 'loud' } });\n"), &runner).await;
    assert!(loud.verdict.unwrap_err().contains("notify"), "an unknown level");
    let empty = run(script("empty", "export default () => ({ run: false, notify: { title: ' ' } });\n"), &runner).await;
    assert!(empty.verdict.unwrap_err().contains("notify.title"));
    let link = run(script("link", "export default () => ({ run: false, notify: { title: 'x', url: 'javascript:alert(1)' } });\n"), &runner).await;
    assert!(link.verdict.unwrap_err().contains("notify.url"));
    runner.timeout = Duration::from_secs(2);
    let slow = run(script("slow", "export default () => new Promise((r) => setTimeout(() => r(true), 10000));\n"), &runner).await;
    assert!(slow.verdict.unwrap_err().contains("did not finish"));
}

/// G1: a Goal's Work is ready only when no unfinished Work of the Goal has
/// the same task and the task is not the Goal's whole objective.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn work_is_refused_when_it_repeats_running_work_or_the_whole_goal() {
    let env = Env::new();
    let root = env.root.clone();
    let release = env.root.join("release");
    let rel = release.clone();
    let errors = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = errors.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return work_reply(req, &rel);
        }
        if act(req) == 1 && this_result(req, "r1").is_none() {
            let sid = session_id_of(req);
            create_work(&root, &sid, "check item 1", "w1").unwrap();
            let mut e = seen.lock().unwrap();
            e.push(create_work(&root, &sid, "  Check   item 1 ", "w2").unwrap_err().to_string());
            e.push(create_work(&root, &sid, "keep the list tidy", "w3").unwrap_err().to_string());
            return report(json!({ "decision": "created_work" }));
        }
        no_action()
    });
    let h = hosted(&env, llm);
    let mut req = goal_req("keep the list tidy");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    let e = errors.lock().unwrap().clone();
    assert!(e[0].contains("with the same objective is still running"), "{e:?}");
    assert!(e[1].contains("not the goal's whole objective"), "{e:?}");
    assert_eq!(works_of(&h, &g.goal_id).len(), 1);
    std::fs::write(&release, "go").unwrap();
    h.shutdown().await;
}

/// D1: a cron timetable counts slots on the wall clock of its zone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cron_timetable_fires_on_the_wall_clock_of_its_zone() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted(&env, llm);
    // 08:55 in Shanghai (00:55 UTC) on the next day of the hand-moved clock.
    const DAY: u64 = 86_400_000;
    h.clock.set((libopendan::now_ms() / DAY + 1) * DAY + 55 * 60_000);
    let mut req = goal_req("morning look");
    req.schedule.cron = Some("0 9 * * *".into());
    req.schedule.timezone = Some("Asia/Shanghai".into());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    // Not both, and a zone that exists.
    let mut bad = goal_req("bad timetable");
    bad.schedule.cron = Some("0 9 * * *".into());
    bad.schedule.every_secs = Some(600);
    assert!(h.agent.goals().create(&bad, &owner()).await.is_err());
    bad.schedule.every_secs = None;
    bad.schedule.timezone = Some("Mars/Base".into());
    assert!(h.agent.goals().create(&bad, &owner()).await.is_err());
    h.tick().await;
    h.clock.advance(4 * 60_000);
    h.tick().await;
    assert!(h.activations(&g.goal_id).is_empty(), "08:59 is not 09:00");
    h.clock.advance(2 * 60_000);
    h.until("the 09:00 slot", |h| h.activations(&g.goal_id).len() == 1).await;
    let note = h.activations(&g.goal_id)[0].reasons[0].note.clone().unwrap();
    assert!(note.contains("cron `0 9 * * *` Asia/Shanghai"), "{note}");
    assert_eq!(schedule_of(&h, &g.goal_id).timetable.as_deref(), Some("cron:0 9 * * *@Asia/Shanghai"));
    h.shutdown().await;
}

/// F1 / F2: a skill named in the Goal header carries where its text is (an
/// installed goal skill, a file of the AgentRoot); what the Goal adds for
/// itself survives a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn goal_skills_are_readable_from_the_header_and_survive_a_restart() {
    let env = Env::new();
    let dir = env.agent_root.join("goal_skills/watch_folder");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), "---\nname: watch_folder\ndescription: watch a folder\n---\nList it.\n").unwrap();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("watch the inbox");
    req.schedule.start_on_create = true;
    req.initial_skills = vec![GoalSkill { name: "watch_folder".into(), reference: None, version: None, note: None }];
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    let header = last_header(&llm);
    let path = dir.join("SKILL.md").display().to_string();
    assert!(header.contains(&format!("<skill name=\"watch_folder\" path=\"{path}\"")), "{header}");
    // The Goal records a tool it made for itself.
    libopendan::post_input(
        h.agent.as_ref(),
        &g.session.sid,
        &PostedInput::control(
            APP,
            "goal_skills:tool",
            ControlCommand::GoalSkills {
                add: vec![GoalSkill { name: "inbox_check".into(), reference: Some("https://example.invalid/inbox".into()), version: None, note: Some("the page I made".into()) }],
                remove: Vec::new(),
            },
        ),
    )
    .await
    .unwrap();
    h.until("skill recorded", |h| h.state(&g.goal_id).is_some_and(|s| s.current_skills.len() == 2)).await;
    // A restart (fresh context, `facts`) keeps both.
    h.agent
        .goals()
        .restart(&g.goal_id, &GoalRestart { reason: "fresh context".into(), carry_state: false }, &owner())
        .await
        .unwrap();
    h.until("epoch 2", |h| h.state(&g.goal_id).is_some_and(|s| s.epoch == 2)).await;
    let names: Vec<String> = h.state(&g.goal_id).unwrap().current_skills.iter().map(|k| k.name.clone()).collect();
    assert_eq!(names, ["watch_folder", "inbox_check"]);
    h.shutdown().await;
}

/// CX2: an Activation starts with its header alone unless the Goal carries
/// its history; switching is no revision, and the Goal Session may do it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_activation_starts_fresh_unless_the_goal_carries_its_history() {
    use libopendan::state::GoalCheckChange;
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| {
        if !is_goal_req(req) {
            return text("not a goal");
        }
        let n = act(req);
        match this_result(req, &format!("s{n}")) {
            None => tool_call(&format!("s{n}"), "shell", json!({ "command": format!("echo marker-{n}") })),
            Some(_) => no_action(),
        }
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("long lived");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.sup.goal_activate(&g.goal_id, "r2", "again").await.unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    let last = render(&llm.requests.lock().unwrap().last().unwrap().messages);
    assert!(last.contains("marker-2"), "{last}");
    assert!(!last.contains("marker-1"), "the first activation is not in the second: {last}");
    assert!(last_header(&llm).contains(" context=\"fresh\""), "{}", last_header(&llm));
    // The worklog keeps everything.
    assert!(read_worklog(&h.session(&g.goal_id)).iter().any(|e| serde_json::to_string(&e.body).unwrap().contains("marker-1")));
    // The Goal Session itself switches; no revision.
    let me = GoalCaller::from_session(APP, &g.session.sid);
    let change = GoalCheckChange { context: Some(GoalContext::Carry), reason: Some("a long thread".into()), ..Default::default() };
    let g2 = h.agent.goals().set_check(&g.goal_id, &change, &me).await.unwrap();
    assert_eq!((g2.revision, g2.schedule.context), (g.revision, Some(GoalContext::Carry)));
    let logged = h.agent.goals().changes(&g.goal_id, 1).await.unwrap();
    assert_eq!((logged[0].kind.as_str(), &logged[0].detail["context"]), ("check", &json!("carry")));
    h.sup.goal_activate(&g.goal_id, "r3", "again").await.unwrap();
    h.until("activation 3", |h| h.activations(&g.goal_id).len() == 3).await;
    let last = render(&llm.requests.lock().unwrap().last().unwrap().messages);
    assert!(last.contains("marker-1") && last.contains("marker-2") && last.contains("marker-3"), "{last}");
    // A revision of the schedule leaves it as it is.
    let req = GoalRevise { expected_revision: g.revision, schedule: Some(GoalScheduleSpec { every_secs: Some(600), ..Default::default() }), ..Default::default() };
    let g3 = h.agent.goals().revise(&g.goal_id, &req, &owner()).await.unwrap();
    assert_eq!(g3.schedule.context, Some(GoalContext::Carry));
    h.shutdown().await;
}

/// A fresh Activation rebuilt in its middle (here: the context limit) keeps
/// its own history and none of the earlier ones'.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fresh_activation_rewritten_midway_keeps_its_own_history() {
    use llm_context::error::{LLMComputeError, ProviderFailure};
    let env = Env::new();
    let refused = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let once = refused.clone();
    let llm = ScriptedLlm::fallible(move |req, _| {
        if !is_goal_req(req) {
            return Ok(text("not a goal"));
        }
        let n = act(req);
        match this_result(req, &format!("s{n}")) {
            None => Ok(tool_call(&format!("s{n}"), "shell", json!({ "command": format!("echo marker-{n}") }))),
            Some(_) if n == 2 && !once.swap(true, std::sync::atomic::Ordering::SeqCst) => {
                Err(LLMComputeError::provider(ProviderFailure::ContextLimit, "context_length_exceeded"))
            }
            Some(_) => Ok(no_action()),
        }
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("long lived");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.sup.goal_activate(&g.goal_id, "r2", "again").await.unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    assert!(refused.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(h.activations(&g.goal_id)[1].outcome, ActivationOutcome::Completed);
    let rewritten = read_worklog(&h.session(&g.goal_id))
        .iter()
        .any(|e| matches!(&e.body, WorklogBody::Outcome { kind, .. } if kind == "context_rewritten"));
    assert!(rewritten, "the run was rewritten");
    let last = render(&llm.requests.lock().unwrap().last().unwrap().messages);
    assert!(last.contains("marker-2"), "{last}");
    assert!(!last.contains("marker-1"), "{last}");
    h.shutdown().await;
}

/// FH1 / FH2: failed Activations and Work are counted in a row and shown to
/// the Goal; the user is told once at the third, and again only after it
/// recovered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_goal_that_keeps_failing_tells_the_user_once_per_row() {
    use libopendan::notify::{LocalNotify, NotifyHost, NotifyListReq, NotifyStatus};
    let env = Env::new();
    let local = Arc::new(LocalNotify::enable(&env.agent_root, AGENT).unwrap());
    let good = env.root.join("good");
    let flag = good.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return text("not a goal");
        }
        // Never a valid result: the Activation ends as failed.
        if flag.exists() { no_action() } else { tool_call("r1", "report", json!({ "report": "I could not reach it", "is_end": true })) }
    });
    let h = hosted_notify(&env, llm.clone(), json!({ "tools": { "enabled": true } }), Some(local.clone()), |_| {});
    let mut req = goal_req("watch a site");
    req.title = Some("site watcher".into());
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    let sent = || async { local.list(NotifyListReq::default()).await.unwrap().len() };
    for n in 1..=4u32 {
        if n > 1 {
            h.sup.goal_activate(&g.goal_id, &format!("r{n}"), "again").await.unwrap();
        }
        h.until("activation", |h| h.activations(&g.goal_id).len() == n as usize).await;
        h.until("the count", |h| h.state(&g.goal_id).is_some_and(|s| s.activations_failed_in_a_row == n)).await;
        for _ in 0..3 {
            h.tick().await;
        }
        assert_eq!(sent().await, usize::from(n >= 3), "after {n}");
    }
    assert!(last_header(&llm).contains("<state activations_failed_in_a_row=\"3\">"), "{}", last_header(&llm));
    let v = local.list(NotifyListReq::default()).await.unwrap().remove(0);
    assert!(v.prompt.title.as_deref().unwrap().contains("site watcher"), "{v:?}");
    assert!(v.prompt.message.as_deref().unwrap().contains("did not finish properly"), "{v:?}");
    assert_eq!(v.source.goal_id.as_deref(), Some(g.goal_id.as_str()));
    // It recovers: the row ends. Three more: told again.
    std::fs::write(&good, "").unwrap();
    h.clock.advance(60_000);
    h.sup.goal_activate(&g.goal_id, "ok", "again").await.unwrap();
    assert_eq!(local.state(&v.notify_id).await.unwrap().status, NotifyStatus::Open, "it still fails");
    h.until("recovered", |h| h.state(&g.goal_id).is_some_and(|s| s.activations_failed_in_a_row == 0)).await;
    // What the user was told is over: the notice is withdrawn.
    h.until("withdrawn", |h| schedule_of(h, &g.goal_id).failing_notified_for_ms == 0).await;
    let withdrawn = local.state(&v.notify_id).await.unwrap();
    assert_eq!(withdrawn.status, NotifyStatus::Canceled);
    assert_eq!(withdrawn.closed_reason.as_deref(), Some("resolved"));
    assert_eq!(sent().await, 1, "no other notice is made to withdraw it");
    std::fs::remove_file(&good).unwrap();
    for n in 6..=8usize {
        h.sup.goal_activate(&g.goal_id, &format!("r{n}"), "again").await.unwrap();
        h.until("activation", |h| h.activations(&g.goal_id).len() == n).await;
    }
    h.until("the second notice", |h| schedule_of(h, &g.goal_id).failing_notified_for_ms == h.state(&g.goal_id).unwrap().failing_since_ms).await;
    assert_eq!(sent().await, 2);
    let open = local.list(NotifyListReq { status: Some(vec![NotifyStatus::Open]), ..Default::default() }).await.unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    assert_ne!(open[0].notify_id, v.notify_id);
    h.shutdown().await;
}

/// FH1: Work of the Goal that does not succeed is counted in a row.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_work_is_counted_in_a_row() {
    let env = Env::new();
    let root = env.root.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return tool_call("e1", "report", json!({ "report": "it did not work", "is_end": true, "outcome": "failed" }));
        }
        if act(req) <= 2 {
            if this_result(req, "r1").is_none() {
                create_work(&root, &session_id_of(req), &format!("try {}", act(req)), &format!("w{}", act(req))).unwrap();
            }
            return report(json!({ "decision": "created_work" }));
        }
        no_action()
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("try things");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("three activations", |h| h.activations(&g.goal_id).len() >= 3).await;
    h.until("both taken in", |h| h.state(&g.goal_id).is_some_and(|s| s.recent_works.len() == 2)).await;
    assert_eq!(h.state(&g.goal_id).unwrap().works_failed_in_a_row, 2);
    h.sup.goal_activate(&g.goal_id, "look", "again").await.unwrap();
    h.until("one more", |h| h.activations(&g.goal_id).len() >= 4).await;
    assert!(last_header(&llm).contains("works_failed_in_a_row=\"2\""), "{}", last_header(&llm));
    h.shutdown().await;
}

/// FH4: a question may offer choices; the answer names the choice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_goal_question_may_offer_choices() {
    use libopendan::notify::{prompt_options, LocalNotify, NotifyAnswer, NotifyHost, NotifyListReq};
    let env = Env::new();
    let local = Arc::new(LocalNotify::enable(&env.agent_root, AGENT).unwrap());
    let llm = ScriptedLlm::new(|req, _| {
        if !is_goal_req(req) {
            return text("not a goal");
        }
        match act(req) {
            1 if this_result(req, "r1").is_none() => report(json!({ "decision": "needs_info",
                "questions": [{ "text": "x", "options": [{ "id": "a", "label": "A" }, { "id": "a", "label": "B" }] }] })),
            1 => tool_call("r2", "report", json!({ "report": "asked", "is_end": true, "result": { "decision": "needs_info",
                "questions": [{ "text": "Upgrade the site?", "options": [{ "id": "yes", "label": "Upgrade now" }, { "id": "no", "label": "Not now" }], "allow_text": true },
                              "Anything else?"] } })),
            _ => report(json!({ "decision": "acted" })),
        }
    });
    let h = hosted_notify(&env, llm.clone(), json!({ "tools": { "enabled": true } }), Some(local.clone()), |o| o.answers_every = Duration::ZERO);
    let mut req = goal_req("keep the site");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    let refused = render(&llm.requests.lock().unwrap().last().unwrap().messages);
    assert!(refused.contains("different ids"), "{refused}");
    let sent = local.list(NotifyListReq::default()).await.unwrap();
    let v = sent.iter().find(|v| v.prompt.title.as_deref() == Some("Upgrade the site?")).unwrap();
    let labels: Vec<String> = prompt_options(&v.prompt).into_iter().map(|o| o.label).collect();
    assert_eq!(labels, vec!["Upgrade now", "Not now"]);
    assert_eq!(v.prompt.controls.len(), 2, "free text besides the choices");
    let plain = sent.iter().find(|v| v.prompt.title.as_deref() == Some("Anything else?")).unwrap();
    assert!(prompt_options(&plain.prompt).is_empty());
    local.answer(&v.notify_id, NotifyAnswer::option("yes"), None).await.unwrap();
    h.until("answer activation", |h| h.activations(&g.goal_id).len() == 2).await;
    let header = last_header(&llm);
    assert!(header.contains("<option id=\"yes\">Upgrade now</option>"), "{header}");
    assert!(header.contains("answered the question") && header.contains("Upgrade now"), "{header}");
    let st = h.state(&g.goal_id).unwrap();
    assert!(st.questions.iter().all(|q| q.notify_id.is_some()));
    h.shutdown().await;
}

/// FH5: three check errors in a row wake the Goal once like the hard
/// guarantee, never closer than the hard interval; a check that works again
/// starts a new row.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn check_errors_in_a_row_wake_the_goal_once() {
    use libopendan::goal_check::{CheckVerdict, FnCheckRunner};
    let env = Env::new();
    let broken = env.root.join("broken");
    std::fs::write(&broken, "").unwrap();
    let flag = broken.clone();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted_opts(&env, llm.clone(), json!({ "tools": { "enabled": true } }), move |o| {
        o.checks = Arc::new(FnCheckRunner(move |_: &Path, _: &Value, _: &Value| {
            if flag.exists() { Err("ReferenceError: x is not defined".into()) } else { Ok(CheckVerdict::default()) }
        }));
    });
    let mut req = goal_req("guarded");
    req.schedule.every_secs = Some(SLOT);
    req.schedule.min_interval_secs = Some(4 * SLOT);
    req.check_script = Some("export default () => x;\n".into());
    // The budget does not hold it: a broken script is what it wakes for.
    req.budget.period.max_activations = Some(0);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    for _ in 0..2 {
        h.tick().await;
        h.clock.advance(SLOT * 1000);
    }
    h.tick().await;
    h.clock.advance(SLOT * 1000);
    h.until("woken", |h| h.activations(&g.goal_id).len() == 1).await;
    let a = &h.activations(&g.goal_id)[0];
    assert_eq!(a.reasons[0].kind, ActivationReasonKind::Guarantee, "{a:?}");
    let note = a.reasons[0].note.clone().unwrap();
    assert!(note.contains("keeps failing") && note.contains("x is not defined"), "{note}");
    assert!(schedule_of(&h, &g.goal_id).check_errors >= 3);
    // Once per row.
    for _ in 0..8 {
        h.clock.advance(SLOT * 1000);
        h.tick().await;
    }
    assert_eq!(h.activations(&g.goal_id).len(), 1);
    // It works again, then breaks again: a new row (past the hard interval).
    std::fs::remove_file(&broken).unwrap();
    h.clock.advance(SLOT * 1000);
    h.until("works", |h| schedule_of(h, &g.goal_id).check_errors == 0).await;
    std::fs::write(&broken, "").unwrap();
    for _ in 0..4 {
        h.clock.advance(SLOT * 1000);
        h.tick().await;
    }
    h.until("woken again", |h| h.activations(&g.goal_id).len() == 2).await;
    h.shutdown().await;
}

/// CA2: a check is told the slot it runs for and how many passed before it,
/// so a reminder at a known time is sent once however late the host is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_check_is_told_its_slot() {
    use libopendan::goal_check::{CheckNotify, CheckVerdict, FnCheckRunner};
    use libopendan::notify::{LocalNotify, NotifyHost, NotifyListReq};
    let env = Env::new();
    let local = Arc::new(LocalNotify::enable(&env.agent_root, AGENT).unwrap());
    let llm = ScriptedLlm::new(|_, _| no_action());
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let ctxs = seen.clone();
    let due = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let at = due.clone();
    let h = hosted_notify(&env, llm, json!({ "tools": { "enabled": true } }), Some(local.clone()), move |o| {
        o.checks = Arc::new(FnCheckRunner(move |_: &Path, ctx: &Value, state: &Value| {
            ctxs.lock().unwrap().push(ctx.clone());
            let (slot, due) = (ctx["slot_ms"].as_u64().unwrap(), at.load(std::sync::atomic::Ordering::SeqCst));
            let hit = slot == due && state["sent"] != json!(due);
            Ok(CheckVerdict {
                notify: hit.then(|| CheckNotify { title: "Stand up".into(), message: None, url: None, level: None }),
                state: hit.then(|| json!({ "sent": due })),
                ..Default::default()
            })
        }));
    });
    let mut req = goal_req("remind the user");
    req.schedule.every_secs = Some(SLOT);
    req.check_script = Some("export default () => false;\n".into());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.tick().await;
    let start = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!((start["trigger"].as_str(), start["missed"].as_u64()), (Some("start"), Some(0)));
    assert_eq!(start["slot_ms"], start["now_ms"], "the start has no slot");
    // Three minutes into the next slot.
    let next = (h.clock.0.load(std::sync::atomic::Ordering::SeqCst) / (SLOT * 1000) + 1) * SLOT * 1000;
    due.store(next, std::sync::atomic::Ordering::SeqCst);
    h.clock.set(next + 180_000);
    h.tick().await;
    h.tick().await;
    let ctx = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!((ctx["slot_ms"].as_u64(), ctx["now_ms"].as_u64()), (Some(next), Some(next + 180_000)));
    assert_eq!(ctx["missed"], 0);
    assert_eq!(local.list(NotifyListReq::default()).await.unwrap().len(), 1, "sent, once");
    // Down for three slots: the check runs once and says two were missed.
    h.clock.set(next + 3 * SLOT * 1000 + 5_000);
    h.tick().await;
    let ctx = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!((ctx["slot_ms"].as_u64(), ctx["missed"].as_u64()), (Some(next + 3 * SLOT * 1000), Some(2)));
    assert_eq!(local.list(NotifyListReq::default()).await.unwrap().len(), 1);
    assert!(h.activations(&g.goal_id).is_empty());
    h.shutdown().await;
}

/// RT1: while the Goal Session cannot take the scheduled run opportunity in
/// (its workspace is taken), no second one is posted behind it: one
/// Activation opens when it can, and it knows how many slots passed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduled_run_opportunities_do_not_pile_up() {
    let env = Env::new();
    let directory = env.root.join("project");
    std::fs::create_dir(&directory).unwrap();
    let reference = env.workspace(&directory).await;
    // A Work of the owner holds the workspace.
    let mut spec = work_spec("first writer");
    spec.workspace = Some(reference.clone());
    let writer = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let hold = |on: bool| {
        let lease = writer.acquire(env.deps(llm.clone()).holder()).unwrap().into_result("session").unwrap();
        let mut session = writer.load(&lease).unwrap();
        session.state.watched_tasks = if on { vec!["external-task-unconfirmed".into()] } else { Vec::new() };
        session.commit_state(&lease).unwrap();
    };
    assert!(drive_idle(&env, &writer, &llm).await);
    hold(true);
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("keep the project tidy");
    req.schedule.every_secs = Some(SLOT);
    req.scope.workspace = Some(reference.workspace_id.clone());
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.tick().await;
    for _ in 0..36 {
        h.clock.advance(SLOT * 1000);
        h.tick().await;
    }
    assert!(h.activations(&g.goal_id).is_empty(), "the workspace is taken");
    let s = schedule_of(&h, &g.goal_id);
    assert_eq!(s.waiting.as_ref().unwrap().missed, 36, "{s:?}");
    assert!(s.skipped.iter().all(|k| k.reason == "waiting"), "{s:?}");
    hold(false);
    for _ in 0..1600 {
        h.tick().await;
        if !h.activations(&g.goal_id).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    for _ in 0..20 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let acts = h.activations(&g.goal_id);
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert_eq!(acts[0].reasons[0].missed, Some(36), "{acts:?}");
    // Taken in: the next slot is posted again.
    h.clock.advance(SLOT * 1000);
    h.until("the next slot", |h| h.activations(&g.goal_id).len() == 2).await;
    h.shutdown().await;
}

async fn drive_idle(env: &Env, sd: &SessionDir, llm: &Arc<ScriptedLlm>) -> bool {
    use libopendan::runner::{drive, StopWhen};
    drive(sd, &env.deps(llm.clone()), StopWhen::Finished).await;
    true
}

/// RT2: a shell task of another session that a result of the Goal names is
/// let go of with the Activation: its end is no reason of a later one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_the_goal_only_reads_about_is_not_followed() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| {
        if !is_goal_req(req) {
            return text("not a goal");
        }
        match this_result(req, "s1") {
            None => tool_call(
                "s1",
                "shell",
                json!({ "command": "printf '%s\\n' '{\"agent_tool_protocol\":\"1\",\"status\":\"success\",\"cmd_name\":\"task\",\"task_id\":\"local:shell:call_of_a_work\",\"summary\":\"still running\",\"detail\":{\"state\":\"running\"}}'" }),
            ),
            Some(_) => text("looked, waiting"),
        }
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("follow the work");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("the call returned", |h| llm.count() >= 2 && block(h.agent.sessions().lookup(&g.session.sid)).unwrap().is_some()).await;
    for _ in 0..20 {
        h.tick().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let first = render(&llm.requests.lock().unwrap()[1].messages);
    assert!(first.contains("call_of_a_work"), "{first}");
    assert!(h.session(&g.goal_id).state().unwrap().watched_tasks.is_empty());
    let acts = h.activations(&g.goal_id);
    assert!(acts.iter().all(|a| a.reasons.iter().all(|r| r.kind != ActivationReasonKind::Event)), "{acts:?}");
    h.shutdown().await;
}

/// UX4: what the user says opens an Activation inside the hard interval;
/// the budget still holds it, and says until when.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_users_words_do_not_wait_for_the_hard_interval() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("not a goal") });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("listen");
    req.schedule.start_on_create = true;
    req.schedule.min_interval_secs = Some(3600);
    req.budget.period.max_activations = Some(2);
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    h.sup.goal_feedback(&g.goal_id, "leave the weekends out", "the owner").await.unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    assert_eq!(h.activations(&g.goal_id)[1].reasons[0].kind, ActivationReasonKind::Feedback);
    h.sup.goal_feedback(&g.goal_id, "and the holidays", "the owner").await.unwrap();
    h.until("held by the budget", |h| h.state(&g.goal_id).is_some_and(|s| s.holding.is_some())).await;
    let hold = h.state(&g.goal_id).unwrap().holding.unwrap();
    assert_eq!(hold.reason, HoldReason::PeriodBudget);
    assert!(hold.until_ms.is_some());
    assert_eq!(h.activations(&g.goal_id).len(), 2);
    h.shutdown().await;
}

/// CX1: the numbers of `goal stats` against 50 Activation records.
#[tokio::test]
async fn goal_stats_add_up() {
    let env = Env::new();
    let agent = env.agent();
    let mut req = goal_req("counted");
    req.budget.period.window_secs = Some(3600);
    let g = agent.goals().create(&req, &owner()).await.unwrap();
    let now = libopendan::now_ms();
    let start = libopendan::goal::period_start(now, 3600);
    let dir = env.agent_root.join("state/goals").join(&g.goal_id);
    // 10 Activations in each of the last five periods; the current one is
    // the last. Every fifth acts (and creates a Work), one fails.
    let mut lines = String::new();
    for p in 0..5u64 {
        for i in 0..10u64 {
            let at = start - (4 - p) * 3_600_000 + i * 1000;
            let (decision, outcome, works) = match i {
                0 => ("unknown", "failed", vec![]),
                5 => ("created_work", "completed", vec!["work-1"]),
                _ => ("no_action", "completed", vec![]),
            };
            lines.push_str(&format!(
                "{}\n",
                json!({ "schema": GOAL_ACTIVATION_SCHEMA, "goal_id": g.goal_id, "epoch": 1, "seq": p * 10 + i + 1, "session_id": "goal-x",
                        "goal_revision": 1, "started_at_ms": at, "ended_at_ms": at, "outcome": outcome, "decision": decision,
                        "works_created": works, "cost": { "runs": 1, "total_tokens": 1000 * (p + 1) },
                        "reasons": [{ "kind": "scheduled", "key": "k" }, { "kind": "scheduled", "key": "k2" }] })
            ));
        }
    }
    std::fs::write(dir.join("activations.jsonl"), lines).unwrap();
    let mut s = GoalSchedule::new(&g.goal_id, "local");
    for p in 0..5u64 {
        let st = s.stats_mut(start - (4 - p) * 3_600_000);
        st.checks_true = p;
        st.checks_false = 10 + p;
        st.skipped_budget = 1;
    }
    s.check_errors = 2;
    agent.goals().write_schedule(&s).await.unwrap();
    let t = agent.goals().stats(&g.goal_id, 3).await.unwrap();
    assert_eq!((t.period_secs, t.periods.len(), t.check_errors_in_a_row), (3600, 3, 2));
    for (i, p) in t.periods.iter().enumerate() {
        let n = i as u64 + 2;
        assert_eq!(p.start_ms, start - (4 - n) * 3_600_000);
        assert_eq!((p.activations, p.works_created, p.tokens_per_activation), (10, 1, 1000 * (n + 1)));
        assert_eq!((p.decisions["no_action"], p.decisions["created_work"], p.decisions["unknown"]), (8, 1, 1));
        assert_eq!((p.outcomes["completed"], p.outcomes["failed"]), (9, 1));
        assert_eq!(p.reasons["scheduled"], 10, "counted once per Activation");
        assert_eq!((p.checks_true, p.checks_false, p.skipped_by_budget), (n, 10 + n, 1));
    }
    let all = agent.goals().stats(&g.goal_id, 99).await.unwrap();
    assert_eq!(all.periods.iter().map(|p| p.activations).sum::<u64>(), 50);
}

/// A conversation of `peer`, of an agent owned by `did:bns:alice`.
async fn conversation(env: &Env, peer: &str) -> SessionDir {
    let mut spec = libopendan::SessionTemplate::load("ui", None).unwrap().spec("chat");
    spec.prompt.llm_context = json!({ "tools": { "enabled": true } });
    spec.owner = Some("did:bns:alice".into());
    spec.outbound = Some(OutboundBinding { to: peer.into(), to_session: None, kind: "chat".into() });
    env.create_work(spec).await
}

async fn sub(env: &Env, parent: &str, objective: &str, class: Option<&str>) -> SessionDir {
    create_sub_session(
        env.agent().as_ref(),
        APP,
        parent,
        SubSessionSpec { objective: objective.into(), msgs: vec!["go".into()], class: class.map(str::to_string), key: Some(objective.into()), ..Default::default() },
        env.channels().as_ref(),
    )
    .await
    .unwrap()
}

/// WG1: a Work a conversation started itself builds a Goal, rewrites it and
/// ends it as that conversation could; a Todo's and a Goal's Work may not;
/// the owner's conversations rewrite every Goal that is not built in, any
/// other only those it created.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn work_of_a_conversation_hands_over_to_a_goal() {
    use libopendan::state::GoalCheckChange;
    let env = Env::new();
    std::fs::write(env.agent_root.join("agent.toml"), "[session.plan_simple]\nbase = \"work\"\n").unwrap();
    let root = env.root.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        if !is_goal_req(req) {
            return text("working");
        }
        if this_result(req, "r1").is_none() && act(req) == 1 {
            create_work(&root, &session_id_of(req), "a goal's own work", "gw").unwrap();
        }
        report(json!({ "decision": "created_work" }))
    });
    let h = hosted(&env, llm);
    let goals = h.agent.goals();
    let from = |sid: &str| GoalCaller::from_session(APP, sid);
    let ui = conversation(&env, "did:bns:alice").await;
    let later = conversation(&env, "did:bns:alice").await;
    let group = conversation(&env, "did:bns:some-group").await;
    let work = sub(&env, ui.sid(), "build the status page", None).await;
    let plan = sub(&env, ui.sid(), "build the station", Some("plan_simple")).await;
    let todo = sub(&env, plan.sid(), "a todo of the station", None).await;

    // The Work creates it: it belongs to its conversation, the Work is named.
    let mut req = goal_req("keep the status page up");
    req.check_script = Some("export default () => false;\n".into());
    req.schedule.every_secs = Some(SLOT);
    let g = goals.create(&req, &from(work.sid())).await.unwrap();
    assert_eq!(g.created_by.via, format!("ui_session:{}", ui.sid()));
    assert_eq!(g.created_by.work.as_deref(), Some(work.sid()));
    assert_eq!(g.schedule.check.as_ref().unwrap().source, format!("work_session:{}", work.sid()));
    // A plan may as well, its Todos and a Goal's Work not.
    assert!(goals.create(&goal_req("of the plan"), &from(plan.sid())).await.is_ok());
    let me = h.agent.goals().create(&{ let mut r = goal_req("has work"); r.schedule.start_on_create = true; r }, &owner()).await.unwrap();
    h.until("the goal's work", |h| !works_of(h, &me.goal_id).is_empty()).await;
    let gw = works_of(&h, &me.goal_id).remove(0).session_id;
    for sid in [todo.sid(), gw.as_str()] {
        assert!(matches!(goals.create(&goal_req("no"), &from(sid)).await, Err(OpenDanError::Forbidden(_))), "{sid}");
    }

    // Revising: the Work, its conversation, a later conversation of the
    // owner; not a group's, a Todo's, a Goal's Work, the Goal itself.
    let mut rev = 1;
    let mut revise = |sid: &str, objective: &str| {
        let req = GoalRevise { expected_revision: rev, objective: Some(objective.into()), ..Default::default() };
        let (agent, id, who) = (h.agent.clone(), g.goal_id.clone(), from(sid));
        let r = block(async move { agent.goals().revise(&id, &req, &who).await });
        if let Ok(g) = &r {
            rev = g.revision;
        }
        r
    };
    for (n, sid) in [work.sid(), ui.sid(), later.sid(), plan.sid()].iter().enumerate() {
        assert_eq!(revise(sid, &format!("step {n}")).unwrap().revision, n as u64 + 2);
    }
    for sid in [group.sid(), todo.sid(), gw.as_str(), g.session.sid.as_str()] {
        if sid == g.session.sid {
            h.tick().await;
        }
        assert!(matches!(revise(sid, "no"), Err(OpenDanError::Forbidden(_))), "{sid}");
    }
    let check = |every: u64| GoalCheckChange { every_secs: Some(every), reason: Some("x".into()), ..Default::default() };
    goals.set_check(&g.goal_id, &check(600), &from(work.sid())).await.unwrap();
    goals.set_check(&g.goal_id, &check(700), &from(later.sid())).await.unwrap();
    for sid in [group.sid(), todo.sid(), gw.as_str()] {
        assert!(matches!(goals.set_check(&g.goal_id, &check(800), &from(sid)).await, Err(OpenDanError::Forbidden(_))), "{sid}");
    }
    // A group's own goal is its to rewrite; a built-in one nobody's but the
    // owner side's.
    let own = goals.create(&goal_req("of the group"), &from(group.sid())).await.unwrap();
    let req = GoalRevise { expected_revision: 1, title: Some("t".into()), ..Default::default() };
    goals.revise(&own.goal_id, &req, &from(group.sid())).await.unwrap();
    let mut builtin = goal_req("built in");
    builtin.extensions.insert(OPENDAN_EXTENSION.into(), OpendanGoalExtension::self_improve().to_value());
    let b = goals.create(&builtin, &owner()).await.unwrap();
    for sid in [later.sid(), work.sid()] {
        assert!(matches!(goals.revise(&b.goal_id, &req, &from(sid)).await, Err(OpenDanError::Forbidden(_))), "{sid}");
    }
    // Its check and its jobs are the owner's conversations' and their Work's
    // to change as well; not a group's, a Todo's, a Goal's Work's.
    let job = libopendan::goal_jobs::JobPut {
        job_id: "tune".into(),
        command: vec!["run.sh".into()],
        every_secs: Some(600),
        files: [("run.sh".to_string(), libopendan::skills::SkillFile::of(b"#!/bin/sh\ntrue\n"))].into_iter().collect(),
        ..Default::default()
    };
    for (n, sid) in [later.sid(), work.sid()].into_iter().enumerate() {
        goals.set_check(&b.goal_id, &check(900 + n as u64), &from(sid)).await.unwrap();
        goals.job_put(&b.goal_id, &job, &from(sid)).await.unwrap();
    }
    assert_eq!(h.goal(&b.goal_id).await.schedule.every_secs, Some(901));
    let tune = goals.jobs(&b.goal_id).await.unwrap().remove(0).job;
    assert_eq!((tune.version, tune.updated_by), (2, format!("work_session:{}", work.sid())));
    for sid in [group.sid(), todo.sid(), gw.as_str()] {
        assert!(matches!(goals.set_check(&b.goal_id, &check(950), &from(sid)).await, Err(OpenDanError::Forbidden(_))), "{sid}");
        assert!(matches!(goals.job_put(&b.goal_id, &job, &from(sid)).await, Err(OpenDanError::Forbidden(_))), "{sid}");
        assert!(matches!(goals.job_set_enabled(&b.goal_id, "tune", false, &from(sid)).await, Err(OpenDanError::Forbidden(_))), "{sid}");
    }
    // Its notifications find the conversation.
    let mut source = libopendan::notify::NotifySource { goal_id: Some(g.goal_id.clone()), session_id: Some(g.session.sid.clone()), ..Default::default() };
    libopendan::notify::complete_notify_source(h.agent.as_ref(), &mut source).await;
    assert_eq!(source.conversation.map(|c| c.to).as_deref(), Some("did:bns:alice"));
    // It failed half way: the Work takes its goal back.
    let gone = GoalStatusChange { status: GoalStatus::Archived, reason: Some("the page could not be built".into()), evidence: None };
    assert!(matches!(goals.set_status(&g.goal_id, &gone, &from(todo.sid())).await, Err(OpenDanError::Forbidden(_))));
    assert_eq!(goals.set_status(&g.goal_id, &gone, &from(work.sid())).await.unwrap().status, GoalStatus::Archived);
    h.shutdown().await;
}

/// A skill a revision hands over is among the Goal's current ones from its
/// next Activation on; the ones the Goal added stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revision_hands_over_skills() {
    let env = Env::new();
    let llm = ScriptedLlm::new(|req, _| {
        report(json!({ "decision": "acted", "skills": { "add": [{ "name": format!("own-{}", act(req)) }] } }))
    });
    let h = hosted(&env, llm.clone());
    let mut req = goal_req("operate the page");
    req.schedule.start_on_create = true;
    let g = h.agent.goals().create(&req, &owner()).await.unwrap();
    h.until("activation 1", |h| h.activations(&g.goal_id).len() == 1).await;
    let req = GoalRevise {
        expected_revision: 1,
        initial_skills: Some(vec![GoalSkill { name: "page_ops".into(), reference: Some("docs/ops.md".into()), version: None, note: None }]),
        ..Default::default()
    };
    h.agent.goals().revise(&g.goal_id, &req, &owner()).await.unwrap();
    h.sup.goal_activate(&g.goal_id, "r2", "again").await.unwrap();
    h.until("activation 2", |h| h.activations(&g.goal_id).len() == 2).await;
    let header = last_header(&llm);
    assert!(header.contains("<skill name=\"page_ops\"") && header.contains("<skill name=\"own-1\""), "{header}");
    let names: Vec<String> = h.state(&g.goal_id).unwrap().current_skills.into_iter().map(|k| k.name).collect();
    assert_eq!(names, vec!["own-1", "page_ops", "own-2"]);
    h.shutdown().await;
}

/// Q6: a Goal's Work is one bounded task unless the Goal asks for a plan.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_goal_may_send_a_plan() {
    let env = Env::new();
    for name in ["work_simple", "plan_simple"] {
        let dir = env.agent_root.join("behaviors");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{name}.toml")),
            format!("[meta]\nname = \"{name}\"\nobjective = \"x\"\n\n[prompt]\nmode = \"function_call\"\nsystem = \"\"\"\nyou are {name}\n\"\"\"\n"),
        )
        .unwrap();
    }
    std::fs::write(
        env.agent_root.join("agent.toml"),
        "[session.work]\ndefault_behavior = \"plan_simple\"\ncompletion = \"explicit_report\"\n[session.plan_simple]\nbase = \"work\"\ndefault_behavior = \"plan_simple\"\n",
    )
    .unwrap();
    let llm = ScriptedLlm::new(|req, _| if is_goal_req(req) { no_action() } else { text("working") });
    let h = hosted(&env, llm);
    let g = h.agent.goals().create(&goal_req("sends work"), &owner()).await.unwrap();
    h.tick().await;
    let one = sub(&env, &g.session.sid, "one thing", None).await;
    let plan = sub(&env, &g.session.sid, "find out, then act", Some("plan_simple")).await;
    assert_eq!(one.config().unwrap().prompt.behavior.as_deref(), Some("work_simple"));
    assert_eq!(plan.config().unwrap().prompt.behavior.as_deref(), Some("plan_simple"));
    h.shutdown().await;
}

const JARVIS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/jarvis_agent/agent");

/// SI2 on the real Deno: the package's check of the self improvement Goal
/// names the duty that has material — manuals used, commands not found —
/// and has none otherwise; a duty switched off has none either. (Skipped
/// without a Deno.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_self_improvement_check_names_the_duty() {
    use libopendan::goal_check::{run_for, CheckWhen, DenoCheckRunner};
    let env = Env::new();
    let Some(runner) = DenoCheckRunner::discover(env.root.join("checks")) else {
        eprintln!("no Deno: skipped");
        return;
    };
    let agent = env.agent();
    let g = agent.goals().create(&goal_req("self improvement"), &owner()).await.unwrap();
    let script = Path::new(JARVIS).join("goal_checks/self_improve.ts");
    let state = |mut v: Value| {
        v["schema"] = json!(libopendan::skills::SKILLS_STATE_SCHEMA);
        std::fs::create_dir_all(env.agent_root.join(".meta")).unwrap();
        std::fs::write(env.agent_root.join(".meta/skills_state.json"), v.to_string()).unwrap();
    };
    let now = libopendan::now_ms();
    // Each look is a gathering of its own (6 hours apart).
    let looks = std::sync::atomic::AtomicU64::new(0);
    let run = || {
        let (agent, g, runner, script) = (agent.clone(), g.clone(), &runner, script.clone());
        let at = now + looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) * 6 * 3_600_000;
        async move {
            let r = run_for(agent.as_ref(), runner, &g, Some(&script), &CheckWhen::new("scheduled"), at).await.unwrap();
            r.verdict.unwrap_or_else(|e| panic!("{e}\n{}", r.log))
        }
    };
    let keep = |v: Option<Value>| {
        let mut s = GoalSchedule::new(&g.goal_id, "local");
        s.check_state = v;
        block(agent.goals().write_schedule(&s)).unwrap();
    };
    // Nothing at all.
    let v = run().await;
    assert!(!v.run, "{v:?}");
    // Manuals only.
    state(json!({ "usage": { "work:share": { "frozen": 3 }, "none": { "frozen": 2 } } }));
    let v = run().await;
    assert!(v.run && v.reason.as_deref().unwrap().starts_with("manuals: 5 new"), "{v:?}");
    keep(v.state);
    let v = run().await;
    assert!(!v.run, "looked at: {v:?}");
    // Two works that did not find the same command, one that missed another.
    let work = |sid: &str, command: &str| {
        let dir = env.agent_root.join("sessions").join(sid);
        std::fs::create_dir_all(dir.join(".opendan_agent_session")).unwrap();
        let entry = json!({ "session_id": sid, "kind": "work", "location": dir.display().to_string(),
            "status": { "run_state": "finished", "updated_at_ms": now + looks.load(std::sync::atomic::Ordering::SeqCst) } });
        std::fs::create_dir_all(env.agent_root.join("state/sessions")).unwrap();
        std::fs::write(env.agent_root.join("state/sessions").join(format!("{sid}.json")), entry.to_string()).unwrap();
        let line = json!({ "seq": 1, "t": "action_result", "run_id": "r", "turn": 1, "call_id": "c", "status": "error",
            "result": format!("bash: line 1: {command}: command not found\n(exit 127)") });
        std::fs::write(dir.join(".opendan_agent_session/worklog.jsonl"), format!("{line}\n")).unwrap();
    };
    work("work-1", "xlsx2csv");
    work("work-2", "jq5");
    let v = run().await;
    assert!(!v.run, "one work each is an incident: {v:?}");
    let incident = v.state.clone();
    work("work-3", "xlsx2csv");
    let v = run().await;
    assert!(v.run, "{v:?}");
    let reason = v.reason.clone().unwrap();
    assert!(reason.starts_with("tools: `xlsx2csv`") && reason.contains("work-1") && reason.contains("work-3") && !reason.contains("jq5"), "{reason}");
    keep(v.state);
    assert!(!run().await.run, "told once");
    // The evidence of separate looks adds up.
    keep(incident);
    work("work-4", "jq5");
    std::fs::remove_file(env.agent_root.join("state/sessions/work-3.json")).unwrap();
    let v = run().await;
    assert!(v.run && v.reason.as_deref().unwrap().contains("`jq5`"), "{v:?}");
    // A command two works only looked for: theirs when the task names it.
    keep(v.state);
    let looked = |sid: &str, task: &str| {
        work(sid, "nothing-lacking-here");
        let lines = [
            json!({ "seq": 1, "t": "user_message", "run_id": "r", "turn": 1, "content": task }),
            json!({ "seq": 2, "t": "assistant_message", "run_id": "r", "turn": 1, "assistant": "", "tool_calls": [{ "call_id": "c1", "tool": "shell", "args": { "command": "which fwxsum python 2>/dev/null; echo ---" } }] }),
            json!({ "seq": 3, "t": "action_result", "run_id": "r", "turn": 1, "call_id": "c1", "status": "ok", "result": "/usr/bin/python\n---" }),
        ];
        let dir = env.agent_root.join("sessions").join(sid).join(".opendan_agent_session/worklog.jsonl");
        std::fs::write(dir, lines.map(|l| format!("{l}\n")).concat()).unwrap();
    };
    looked("work-5", "sum it with `fwxsum a.fwx`");
    looked("work-6", "sum it with fwxsum, or another way");
    looked("work-7", "write the report");
    let v = run().await;
    let reason = v.reason.clone().unwrap_or_default();
    assert!(v.run && reason.contains("`fwxsum` not found by 2 work sessions") && !reason.contains("work-7") && !reason.contains("python"), "{v:?}");
    // Macros: the same command failed in two runs, told once in the same words; again after the tool was changed.
    keep(v.state);
    let at = || now + looks.load(std::sync::atomic::Ordering::SeqCst) * 6 * 3_600_000 - 1;
    let failures = std::cell::RefCell::new(Vec::new());
    let failed = |run: &str, said: &str| {
        failures.borrow_mut().push(json!({ "at_ms": at(), "workspace_id": "ws", "run_id": run, "failed": "command", "said": said }));
        let commands = json!({ "project-tool": { "own": true, "uses": 9, "last_at_ms": at(), "failures": *failures.borrow() },
            "gh": { "own": false, "uses": 1, "last_at_ms": at(), "failures": [{ "at_ms": now, "workspace_id": "ws", "run_id": "run_a", "failed": "command", "said": "not found" }] } });
        std::fs::write(env.agent_root.join("state/macro_tools.json"), json!({ "commands": commands }).to_string()).unwrap();
    };
    let tool = env.agent_root.join("tools/project-tool");
    let made = |at_ms: u64| {
        std::fs::create_dir_all(tool.parent().unwrap()).unwrap();
        std::fs::write(&tool, "#!/usr/bin/env python3\n").unwrap();
        std::fs::File::options().write(true).open(&tool).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(at_ms)).unwrap();
    };
    made(now - 1000);
    failed("run_1", "Traceback\nKeyError: 'a' at line 12");
    failed("run_1", "Traceback\nKeyError: 'a' at line 12");
    let v = run().await;
    assert!(!v.run, "one run is an incident: {v:?}");
    keep(v.state);
    failed("run_2", "Traceback\nKeyError: 'a' at line 14");
    let v = run().await;
    let reason = v.reason.clone().unwrap_or_default();
    assert!(v.run && reason.starts_with("tools: `project-tool` (the agent's own) failed in 2 macro runs (run_1, run_2)") && !reason.contains("gh"), "{v:?}");
    keep(v.state);
    failed("run_3", "KeyError: 'a' at line 14");
    failed("run_4", "KeyError: 'a' at line 14");
    let v = run().await;
    assert!(!v.run, "the same words: {v:?}");
    keep(v.state);
    made(at());
    let v = run().await;
    assert!(!v.run, "the tool was changed since: {v:?}");
    keep(v.state);
    failed("run_5", "KeyError: 'a' at line 14");
    failed("run_6", "KeyError: 'a' at line 14");
    let v = run().await;
    assert!(v.run && v.reason.as_deref().unwrap().contains("(run_5, run_6)"), "{v:?}");
    // A duty the owner switched off has no material.
    keep(None);
    state(json!({ "usage": { "none": { "frozen": 9 } }, "self_improve": { "memory": false, "manuals": false, "tools": false } }));
    assert!(!run().await.run);
    // Memory has none here; its part is looked at every time.
    state(json!({ "self_improve": { "manuals": false, "tools": false } }));
    let v = run().await;
    assert!(!v.run && v.state.as_ref().unwrap()["memory"]["digest"].is_string(), "{v:?}");
}

/// SI1 / SI6: the self improvement Goal is seeded once, with the standard
/// goal behavior and the package's check; a built-in Goal of a pre-release
/// build (`memory_maintenance`, `skill_crystallize`) refuses the seeding and
/// is left as it is; a switched-off Goal says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_self_improvement_goal_is_seeded_once() {
    let env = Env::new();
    std::fs::write(env.agent_root.join("agent.toml"), "[session.goal.self_improve]\nenabled = true\n").unwrap();
    std::fs::create_dir_all(env.agent_root.join("goal_checks")).unwrap();
    let llm = ScriptedLlm::new(|_, _| no_action());
    let former = |key: &str, builtin: &str, budget: u64| {
        let mut req = goal_req(builtin);
        req.key = Some(key.into());
        req.behavior = Some(builtin.into());
        req.budget.period.max_total_tokens = Some(budget);
        req.budget.period.max_works = Some(0);
        req.check_script = Some("export default () => false;\n".into());
        req.check_package = Some(format!("goal_checks/{builtin}.ts"));
        req.extensions.insert(
            OPENDAN_EXTENSION.into(),
            json!({ "builtin": builtin, "policy_version": 1, "capabilities": [], "records_perception": false }),
        );
        block({
            let agent = env.agent();
            async move { agent.goals().create(&req, &owner()).await.unwrap() }
        })
    };
    let manuals = former("builtin:skill_crystallize", "skill_crystallize", 600_000);
    let old = former("builtin:memory_maintenance", "memory_maintenance", 123_000);
    std::fs::write(env.agent_root.join("goal_checks/self_improve.ts"), "export default () => ({ run: false });\n").unwrap();
    let agent = env.agent();
    let err = libopendan::host::maintenance::seed_self_improve(agent.goals(), agent.agent_did(), agent.agent_root())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("built-in `") && err.contains(libopendan::error::PRE_RELEASE_DATA_HINT), "{err}");
    let h = hosted(&env, llm.clone());
    for _ in 0..3 {
        h.tick().await;
    }
    let goals = h.agent.goals().list().await.unwrap();
    assert_eq!(goals.len(), 2, "none is added: {goals:?}");
    for (before, after) in [(&manuals, goals.iter().find(|g| g.goal_id == manuals.goal_id).unwrap()), (&old, goals.iter().find(|g| g.goal_id == old.goal_id).unwrap())] {
        assert_eq!((after.revision, after.status, after.extensions.clone()), (before.revision, before.status, before.extensions.clone()), "left as it is");
    }
    h.shutdown().await;

    // A new agent: one Goal, the standard behavior and the package's check.
    let env = Env::new();
    std::fs::write(env.agent_root.join("agent.toml"), "[session.goal.self_improve]\nenabled = true\n").unwrap();
    std::fs::create_dir_all(env.agent_root.join("goal_checks")).unwrap();
    std::fs::write(env.agent_root.join("goal_checks/self_improve.ts"), "export default () => ({ run: false });\n").unwrap();
    let h = hosted(&env, llm.clone());
    h.tick().await;
    let goals = h.agent.goals().list().await.unwrap();
    assert_eq!(goals.len(), 1);
    let g = goals[0].clone();
    assert_eq!((g.behavior.clone(), g.idempotency_key.as_deref()), (None, Some(BUILTIN_SELF_IMPROVE_KEY)));
    assert!(g.is_builtin(BUILTIN_SELF_IMPROVE) && g.has_capability(CAP_MEMORY_CONSOLIDATION));
    assert_eq!(g.schedule.check.as_ref().unwrap().source, "package:goal_checks/self_improve.ts");
    assert_eq!(g.schedule.every_secs, Some(1800), "the times of its check");
    let names: Vec<&str> = g.initial_skills.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, vec!["self_improve_memory", "self_improve_manuals", "self_improve_tools", "goal_upkeep"]);
    // A restart of the host changes nothing more.
    let h2 = hosted(&env, llm.clone());
    for _ in 0..2 {
        h2.tick().await;
    }
    assert_eq!(h2.goal(&g.goal_id).await.revision, g.revision);
    // Every duty off: no session, no checks, and it says so; one on again.
    for duty in libopendan::skills::SELF_IMPROVE_DUTIES {
        libopendan::skills::set_duty(&env.agent_root, duty, false, "owner").unwrap();
    }
    h2.tick().await;
    assert!(schedule_of(&h2, &g.goal_id).switched_off);
    libopendan::skills::set_duty(&env.agent_root, "tools", true, "owner").unwrap();
    h2.tick().await;
    assert!(!schedule_of(&h2, &g.goal_id).switched_off);
    h.shutdown().await;
    h2.shutdown().await;
}

/// A self improvement Goal seeded by an older policy gets the present definition and keeps its budget.
#[tokio::test]
async fn the_self_improvement_goal_takes_up_the_new_policy() {
    use libopendan::host::maintenance::{seed_self_improve, self_improve_create};
    let env = Env::new();
    let agent = env.agent();
    let mut old = self_improve_create(AGENT);
    old.objective = "Duties: `memory`, `manuals`.".into();
    old.budget.period.max_total_tokens = Some(900_000);
    let mut ext: OpendanGoalExtension = serde_json::from_value(old.extensions[OPENDAN_EXTENSION].clone()).unwrap();
    ext.policy_version = 1;
    old.extensions.insert(OPENDAN_EXTENSION.into(), serde_json::to_value(&ext).unwrap());
    let g = agent.goals().create(&old, &owner()).await.unwrap();
    let seeded = seed_self_improve(agent.goals(), AGENT, Some(&env.agent_root)).await.unwrap();
    assert_eq!((&seeded.goal_id, seeded.opendan().unwrap().policy_version), (&g.goal_id, SELF_IMPROVE_POLICY_VERSION));
    assert!(seeded.objective.contains("that macros use") && seeded.constraints.iter().any(|c| c.contains("never set from here")), "{seeded:?}");
    assert_eq!(seeded.budget.period.max_total_tokens, Some(900_000), "the owner's budget stays");
    let again = seed_self_improve(agent.goals(), AGENT, Some(&env.agent_root)).await.unwrap();
    assert_eq!(again.revision, seeded.revision);
}

/// A Goal file another schema wrote is refused wherever it is read.
#[tokio::test]
async fn a_goal_of_another_schema_is_refused() {
    let env = Env::new();
    let agent = env.agent();
    let g = agent.goals().create(&goal_req("keep the inbox empty"), &owner()).await.unwrap();
    let path = env.agent_root.join("state/goals").join(&g.goal_id).join("goal.json");
    let mut old: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("schema");
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    for e in [agent.goals().get(&g.goal_id).await.unwrap_err(), agent.goals().list().await.unwrap_err()] {
        let e = e.to_string();
        assert!(e.contains("found no schema, expected opendan.goal/1") && e.contains(libopendan::error::PRE_RELEASE_DATA_HINT), "{e}");
    }
}

/// TG3 (ai-topic-goal-pictorial-todo): a HomeStation Goal seeded by an older
/// policy is rewritten to the one with `topics` — its definition, the goal
/// skill handed over, the Topic job installed beside the scan — and keeps its
/// budget and the scan job it ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_homestation_goal_takes_up_topics_at_the_new_policy() {
    use libopendan::host::maintenance::{homestation_create, seed_homestation};
    let env = Env::new();
    for (dir, id) in [("hs_scan", "hs-scan"), ("topic_scan", "topic-scan")] {
        let job = env.agent_root.join("goal_jobs").join(dir);
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(job.join("job.json"), format!(r#"{{ "id": "{id}", "command": ["sh", "{{dir}}/run.sh"], "every_secs": 900 }}"#)).unwrap();
        std::fs::write(job.join("run.sh"), "echo '{\"summary\": \"looked\"}'\n").unwrap();
    }
    let h = hosted(&env, ScriptedLlm::new(|_, _| no_action()));
    let mut old = homestation_create(AGENT);
    old.objective = "Keep the owner's HomeStation Inbox sorted. Duties: `scan`.".into();
    old.initial_skills.retain(|k| k.name != "topic_desk");
    old.budget.period.max_total_tokens = Some(3_000_000);
    let mut ext: OpendanGoalExtension = serde_json::from_value(old.extensions[OPENDAN_EXTENSION].clone()).unwrap();
    ext.policy_version = 1;
    old.extensions.insert(OPENDAN_EXTENSION.into(), serde_json::to_value(&ext).unwrap());
    let g = h.agent.goals().create(&old, &owner()).await.unwrap();
    let seeded = seed_homestation(h.agent.goals(), AGENT, Some(&env.agent_root)).await.unwrap();
    assert_eq!(seeded.goal_id, g.goal_id);
    assert_eq!(seeded.opendan().unwrap().policy_version, HOMESTATION_POLICY_VERSION);
    assert!(seeded.objective.contains("`topics`") && seeded.objective.contains("topic_desk"), "{}", seeded.objective);
    let names: Vec<&str> = seeded.initial_skills.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, vec!["inbox_scan", "topic_desk", "goal_upkeep"]);
    assert_eq!(seeded.budget.period.max_total_tokens, Some(3_000_000), "the owner's budget stays");
    let mut jobs: Vec<String> = h.agent.goals().jobs(&g.goal_id).await.unwrap().into_iter().map(|j| j.job.job_id).collect();
    jobs.sort();
    assert_eq!(jobs, vec!["hs-scan", "topic-scan"]);
    let again = seed_homestation(h.agent.goals(), AGENT, Some(&env.agent_root)).await.unwrap();
    assert_eq!(again.revision, seeded.revision, "the same policy revises nothing");
    h.shutdown().await;
}

/// OG3: the HomeStation Goal lives in the owner's main Agent: seeded there
/// with the package's check and scan job; archived, with the reason, once
/// another Agent is the main one, and reopened when this one is again; one
/// the owner archived stays. A package without the job (or with a bad one)
/// seeds the Goal without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_homestation_goal_follows_the_main_agent() {
    use libopendan::host::maintenance::{MainAgentSource, NOT_MAIN_AGENT};
    struct Main(std::sync::Mutex<buckyos_api::MainAgentView>);
    #[async_trait::async_trait]
    impl MainAgentSource for Main {
        async fn main_agent(&self) -> Result<buckyos_api::MainAgentView, String> {
            Ok(self.0.lock().unwrap().clone())
        }
    }
    let view = |did: &str, id: &str| buckyos_api::MainAgentView { agent_id: Some(id.into()), did: Some(did.into()), explicit: false };
    let with = |env: &Env, main: Arc<Main>| {
        hosted_opts(env, ScriptedLlm::new(|_, _| no_action()), json!({ "tools": { "enabled": true } }), move |o| {
            o.main_agent = Some(main);
            o.main_agent_every = Duration::ZERO;
        })
    };
    let env = Env::new();
    std::fs::create_dir_all(env.agent_root.join("goal_checks")).unwrap();
    std::fs::write(env.agent_root.join("goal_checks/homestation.ts"), "export default () => false;\n").unwrap();
    let job = env.agent_root.join("goal_jobs/hs_scan");
    std::fs::create_dir_all(&job).unwrap();
    std::fs::write(job.join("job.json"), r#"{ "id": "hs-scan", "title": "Inbox scan", "command": ["sh", "{dir}/scan.sh"], "every_secs": 600, "timeout_secs": 300 }"#).unwrap();
    std::fs::write(job.join("scan.sh"), "echo '{\"summary\": \"scanned\"}'\n").unwrap();
    let main = Arc::new(Main(std::sync::Mutex::new(view(AGENT, "jarvis.alice"))));
    let h = with(&env, main.clone());
    h.tick().await;
    let goals = h.agent.goals().list().await.unwrap();
    assert_eq!(goals.len(), 1, "{goals:?}");
    let g = goals[0].clone();
    assert!(g.is_builtin(BUILTIN_HOMESTATION));
    assert_eq!(g.idempotency_key.as_deref(), Some(BUILTIN_HOMESTATION_KEY));
    assert_eq!(g.schedule.check.as_ref().unwrap().source, "package:goal_checks/homestation.ts");
    let names: Vec<&str> = g.initial_skills.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, vec!["inbox_scan", "topic_desk", "goal_upkeep"]);
    let jobs = h.agent.goals().jobs(&g.goal_id).await.unwrap();
    assert_eq!(jobs.len(), 1);
    let scan = &jobs[0].job;
    assert_eq!((scan.job_id.as_str(), scan.version, scan.updated_by.as_str(), scan.every_secs), ("hs-scan", 1, "owner", Some(600)));
    h.tick().await;
    assert_eq!(h.agent.goals().jobs(&g.goal_id).await.unwrap()[0].versions, vec![1], "seeding again installs nothing");

    // Another Agent is the main one now.
    *main.0.lock().unwrap() = view("did:bns:other.alice", "other.alice");
    h.tick().await;
    let gone = h.goal(&g.goal_id).await;
    assert_eq!(gone.status, GoalStatus::Archived);
    let why = gone.status_reason.clone().unwrap();
    assert!(why.starts_with(NOT_MAIN_AGENT) && why.contains("other.alice"), "{why}");
    // This one again: the same Goal, reopened.
    *main.0.lock().unwrap() = view(AGENT, "jarvis.alice");
    h.tick().await;
    let back = h.goal(&g.goal_id).await;
    assert_eq!((back.status, back.session.epoch), (GoalStatus::Active, 2));
    // What the owner archived stays archived.
    let off = GoalStatusChange { status: GoalStatus::Archived, reason: Some("not now".into()), evidence: None };
    h.agent.goals().set_status(&g.goal_id, &off, &owner()).await.unwrap();
    *main.0.lock().unwrap() = view("did:bns:other.alice", "other.alice");
    h.tick().await;
    *main.0.lock().unwrap() = view(AGENT, "jarvis.alice");
    h.tick().await;
    let kept = h.goal(&g.goal_id).await;
    assert_eq!((kept.status, kept.status_reason.as_deref()), (GoalStatus::Archived, Some("not now")));
    h.shutdown().await;

    // Without the package job, or with a bad one: the Goal without it.
    for bad in [None, Some(r#"{ "id": "hs-scan", "command": ["x"], "every": 600 }"#)] {
        let env = Env::new();
        if let Some(text) = bad {
            std::fs::create_dir_all(env.agent_root.join("goal_jobs/hs_scan")).unwrap();
            std::fs::write(env.agent_root.join("goal_jobs/hs_scan/job.json"), text).unwrap();
        }
        let h = with(&env, Arc::new(Main(std::sync::Mutex::new(view(AGENT, "jarvis.alice")))));
        h.tick().await;
        let goals = h.agent.goals().list().await.unwrap();
        assert_eq!(goals.len(), 1);
        assert!(goals[0].schedule.check.is_none());
        assert!(h.agent.goals().jobs(&goals[0].goal_id).await.unwrap().is_empty());
        // Not the main Agent: never seeded.
        let other = Env::new();
        let o = with(&other, Arc::new(Main(std::sync::Mutex::new(view("did:bns:other.alice", "other.alice")))));
        o.tick().await;
        assert!(o.agent.goals().list().await.unwrap().is_empty());
        h.shutdown().await;
        o.shutdown().await;
    }
}
