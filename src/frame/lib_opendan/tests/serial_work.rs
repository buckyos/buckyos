//! Conversations whose Work runs one task at a time
//! (`extensions.opendan.serial_work`, the browser conversation;
//! notepads/agent-browser-product-upgrade-todo.md §3.4, BK5): the host
//! pauses a Work that would start while an earlier one has not ended (source
//! `queue`), starts the next one after a success, holds the queue after a
//! failure or a stop until the owner resumes the next one, and a queued task
//! taken out holds nothing. The tasks are the conversation's Work, hosted by
//! a Supervisor; their model waits for the steps a case gives it.

mod common;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use libopendan::api::{create_sub_session, SubSessionSpec, SubWorkspace};
use libopendan::host::{HostDeps, Supervisor};
use libopendan::protocol::*;
use libopendan::runner::DefaultAssembler;
use libopendan::state::AgentStateClient;
use libopendan::work_card::{work_tree, CardState, WorkCard};
use libopendan::{SessionDir, SessionTemplate};
use buckyos_api::{AiResponse, AiUsage};
use llm_context::deps::{LlmClient, LlmInferenceRequest};
use llm_context::error::LLMComputeError;
use serde_json::json;

const NAMES: [&str; 6] = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot"];

#[derive(Clone, Copy, Debug)]
enum Step {
    Succeed,
    Fail,
    Shell,
    Text,
}

/// What the tasks' model is to answer next, per task; a task with nothing
/// given waits.
#[derive(Default)]
struct Steps {
    next: Mutex<HashMap<&'static str, VecDeque<Step>>>,
    calls: Mutex<Vec<&'static str>>,
    shells: AtomicUsize,
}

impl Steps {
    fn give(&self, name: &'static str, steps: &[Step]) {
        self.next.lock().unwrap().entry(name).or_default().extend(steps.iter().copied());
    }

    fn calls(&self, name: &str) -> usize {
        self.calls.lock().unwrap().iter().filter(|n| **n == name).count()
    }

    /// The tasks in the order they were first inferred for.
    fn started(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for n in self.calls.lock().unwrap().iter() {
            if !out.contains(n) {
                out.push(*n);
            }
        }
        out
    }
}

/// The tasks' model: it waits (without holding a worker) for the step the
/// case gives the task it is asked for.
#[async_trait::async_trait]
impl LlmClient for Steps {
    async fn infer(&self, req: LlmInferenceRequest) -> Result<AiResponse, LLMComputeError> {
        let seen = render(&req.messages);
        let Some(name) = NAMES.iter().copied().find(|n| seen.contains(&format!("{n}: go"))) else {
            return Ok(text("noted"));
        };
        self.calls.lock().unwrap().push(name);
        let report = |outcome: &str| {
            tool_call("end", "report", json!({ "report": format!("{name} {outcome}"), "outcome": outcome, "is_end": true }))
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        // What a Round consumed, as a real model reports it: the queue counts
        // the Rounds a task ran by it (`usage.jsonl`).
        let used = |mut r: AiResponse| {
            r.usage = Some(AiUsage { input_tokens: Some(10), output_tokens: Some(5), total_tokens: Some(15), ..Default::default() });
            r
        };
        loop {
            let step = self.next.lock().unwrap().get_mut(name).and_then(|q| q.pop_front());
            return Ok(used(match step {
                Some(Step::Succeed) => report("succeeded"),
                Some(Step::Fail) => report("failed"),
                Some(Step::Shell) => {
                    let n = self.shells.fetch_add(1, Ordering::SeqCst);
                    tool_call(&format!("sh{n}"), "shell", json!({ "command": "true" }))
                }
                Some(Step::Text) => text("working on it"),
                // Stopped or paused while it waits: the call is dropped, as AICC's is.
                None if req.abort.is_aborted() => return Err(LLMComputeError::Cancelled),
                None if Instant::now() > deadline => panic!("{name} was given no next step"),
                None => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
            }));
        }
    }
}

fn supervisor(env: &Env, llm: Arc<dyn LlmClient>) -> Arc<Supervisor> {
    let deps = env.deps(llm);
    Supervisor::new(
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
        },
        None,
    )
}

struct Case {
    env: Env,
    agent: Arc<libopendan::FsAgentStateClient>,
    steps: Arc<Steps>,
    sup: Arc<Supervisor>,
}

impl Case {
    async fn new() -> Self {
        let env = Env::new();
        let steps = Arc::new(Steps::default());
        let sup = supervisor(&env, steps.clone());
        // The first look after a start is the restart's: over before any
        // session exists.
        sup.tick().await.unwrap();
        Self { agent: env.agent(), env, steps, sup }
    }

    /// The owner's conversation; `serial`: the browser conversation.
    async fn conversation(&self, serial: bool) -> SessionDir {
        let template = SessionTemplate::load("ui", None).unwrap();
        let mut spec = template.spec(template.objective_or_default(false));
        spec.route_key = Some(format!("{AGENT}/dm%3Adid%3Abns%3Aalice-{serial}"));
        spec.owner = Some(USER.into());
        spec.outbound = Some(OutboundBinding { to: USER.into(), to_session: None, kind: "chat".into() });
        spec.prompt.llm_context = json!({ "tools": { "enabled": true } });
        if serial {
            libopendan::template::set_serial_work(&mut spec);
        }
        let sd = self.env.create_work(spec).await;
        assert_eq!(libopendan::template::serial_work(&sd.config().unwrap().extensions), serial);
        sd
    }

    /// A task the conversation hands to a Work (`create-worksession`).
    async fn task(&self, ui: &SessionDir, name: &str) -> SessionDir {
        let spec = SubSessionSpec {
            objective: format!("do {name}"),
            title: Some(name.into()),
            msgs: vec![format!("{name}: go")],
            key: Some(name.into()),
            report: ReportMode::None,
            workspace: SubWorkspace::None,
            ..Default::default()
        };
        create_sub_session(self.agent.as_ref(), APP, ui.sid(), spec, self.env.channels().as_ref()).await.unwrap()
    }

    /// What the App does with `session.stop` / `session.pause` /
    /// `session.resume`.
    async fn control(&self, sd: &SessionDir, command: ControlCommand) {
        let key = format!("{}:{}:{}", command.name(), sd.sid(), libopendan::now_ms());
        self.agent.sessions().post_input(sd.sid(), &PostedInput::control(USER, key, command)).await.unwrap();
        self.sup.ensure_task(sd.sid(), "control").await.unwrap();
    }

    async fn until(&self, what: &str, f: impl Fn() -> bool) {
        for _ in 0..600 {
            self.sup.tick().await.unwrap();
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("timed out waiting for {what}");
    }

    /// Host passes in which nothing is expected to change.
    async fn idle(&self) {
        for _ in 0..20 {
            self.sup.tick().await.unwrap();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn card(&self, ui: &SessionDir, sd: &SessionDir) -> WorkCard {
        work_tree(self.agent.as_ref(), ui.sid(), false)
            .await
            .unwrap()
            .sessions
            .into_iter()
            .find(|c| c.session_id == sd.sid())
            .unwrap()
    }
}

fn paused(sd: &SessionDir) -> Option<PauseSource> {
    sd.state().unwrap().paused.map(|p| p.source)
}

fn outcome(sd: &SessionDir) -> Option<Outcome> {
    sd.state().unwrap().outcome
}

fn turns(sd: &SessionDir) -> u64 {
    sd.state().unwrap().turn_seq
}

fn queued(sd: &SessionDir) -> bool {
    paused(sd) == Some(PauseSource::Queue) && turns(sd) == 0
}

/// The controls a Work took in: `(command, reason)`.
fn applied(sd: &SessionDir) -> Vec<(String, Option<String>)> {
    read_worklog(sd)
        .into_iter()
        .filter_map(|e| match e.body {
            WorklogBody::ControlApplied { command, detail, .. } if detail["applied"] == true => {
                Some((command, detail["reason"].as_str().map(str::to_string)))
            }
            _ => None,
        })
        .collect()
}

/// K1 rules 1–3 with a success: two tasks, one runs; the second waits
/// paused by the queue (its card says `paused: queue`, an empty line, no
/// Turn) and starts once the first succeeded. A conversation without the
/// mark runs both at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_tasks_run_one_after_the_other() {
    let c = Case::new().await;
    let ui = c.conversation(true).await;
    let a = c.task(&ui, "alpha").await;
    let b = c.task(&ui, "bravo").await;
    c.until("alpha starts", || c.steps.calls("alpha") == 1).await;
    c.until("bravo waits", || queued(&b)).await;
    c.idle().await;
    assert_eq!(c.steps.calls("bravo"), 0);
    assert_eq!(c.agent.sessions().lookup(b.sid()).await.unwrap().unwrap().status.paused, Some(PauseSource::Queue));
    let card = c.card(&ui, &b).await;
    assert_eq!((card.state, card.paused, card.line.as_str(), card.turns), (CardState::Paused, Some(PauseSource::Queue), "", 0));
    let wire = serde_json::to_value(&card).unwrap();
    assert_eq!((wire["state"].as_str(), wire["paused"].as_str(), wire["turns"].as_u64()), (Some("paused"), Some("queue"), Some(0)));
    let first = c.card(&ui, &a).await;
    assert_eq!((first.state, first.turns), (CardState::Running, 1));

    c.steps.give("alpha", &[Step::Succeed]);
    c.steps.give("bravo", &[Step::Succeed]);
    c.until("bravo succeeds", || outcome(&b) == Some(Outcome::Succeeded)).await;
    assert_eq!(outcome(&a), Some(Outcome::Succeeded));
    assert_eq!(c.steps.started(), ["alpha", "bravo"]);
    let told = applied(&b);
    assert_eq!(
        told.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(),
        ["pause", "resume"],
        "{told:?}"
    );
    assert_eq!(told[0].1.as_deref(), Some(libopendan::host::queue::QUEUE_PAUSE_REASON));
    assert_eq!(told[1].1.as_deref(), Some(libopendan::host::queue::QUEUE_RESUME_REASON));

    // Another conversation's Work is not queued: both run at once.
    let other = c.conversation(false).await;
    let x = c.task(&other, "charlie").await;
    let y = c.task(&other, "delta").await;
    c.until("both start", || c.steps.calls("charlie") == 1 && c.steps.calls("delta") == 1).await;
    assert!(paused(&x).is_none() && paused(&y).is_none());
    c.steps.give("charlie", &[Step::Succeed]);
    c.steps.give("delta", &[Step::Succeed]);
    c.until("both end", || outcome(&x).is_some() && outcome(&y).is_some()).await;
    assert!(applied(&x).is_empty() && applied(&y).is_empty());
    c.sup.shutdown().await;
}

/// K1 rule 3, Q18/Q20: a task that failed while others waited holds the
/// queue; what is handed over meanwhile waits behind them; the owner's
/// `session.resume` of the next one goes on, and the queue with it. The
/// same after a task the owner stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_or_stopped_task_holds_the_queue_until_the_next_is_resumed() {
    let c = Case::new().await;
    let ui = c.conversation(true).await;
    let a = c.task(&ui, "alpha").await;
    let b = c.task(&ui, "bravo").await;
    let d = c.task(&ui, "charlie").await;
    c.until("alpha starts", || c.steps.calls("alpha") == 1).await;
    c.until("the others wait", || queued(&b) && queued(&d)).await;
    c.steps.give("alpha", &[Step::Fail]);
    c.until("alpha fails", || outcome(&a) == Some(Outcome::Failed)).await;
    c.idle().await;
    assert!(queued(&b) && queued(&d), "the queue holds after a failure");
    let late = c.task(&ui, "delta").await;
    c.until("a task handed over meanwhile waits", || queued(&late)).await;
    c.idle().await;
    assert_eq!((c.steps.calls("bravo"), c.steps.calls("charlie"), c.steps.calls("delta")), (0, 0, 0));

    c.steps.give("bravo", &[Step::Succeed]);
    c.steps.give("charlie", &[Step::Succeed]);
    c.steps.give("delta", &[Step::Succeed]);
    c.control(&b, ControlCommand::Resume { reason: None }).await;
    c.until("the queue goes on to its end", || outcome(&late) == Some(Outcome::Succeeded)).await;
    assert_eq!(c.steps.started(), ["alpha", "bravo", "charlie", "delta"]);

    // A task the owner stops, after it did something, while another waits.
    c.steps.give("echo", &[Step::Shell]);
    let e = c.task(&ui, "echo").await;
    c.until("echo ran a Round", || c.steps.calls("echo") == 2).await;
    let f = c.task(&ui, "foxtrot").await;
    c.until("the next waits", || queued(&f)).await;
    c.control(&e, ControlCommand::Stop { reason: None, scope: StopScope::Session }).await;
    c.steps.give("echo", &[Step::Text]);
    c.until("echo is stopped", || outcome(&e) == Some(Outcome::Stopped)).await;
    c.idle().await;
    assert!(queued(&f), "the queue holds after a stop");
    c.control(&f, ControlCommand::Resume { reason: None }).await;
    c.until("the next one runs", || turns(&f) == 1).await;
    c.sup.shutdown().await;
}

/// A task stopped in its first Round (the Agent took back a task it got
/// wrong and handed over another): it did nothing, and the queue goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_stopped_before_it_did_anything_does_not_hold_the_queue() {
    let c = Case::new().await;
    let ui = c.conversation(true).await;
    let a = c.task(&ui, "alpha").await;
    c.until("alpha starts", || c.steps.calls("alpha") == 1).await;
    let b = c.task(&ui, "bravo").await;
    c.until("bravo waits", || queued(&b)).await;
    c.control(&a, ControlCommand::Stop { reason: None, scope: StopScope::Session }).await;
    c.until("alpha is stopped", || outcome(&a) == Some(Outcome::Stopped)).await;
    c.steps.give("bravo", &[Step::Succeed]);
    c.until("bravo runs on", || outcome(&b) == Some(Outcome::Succeeded)).await;
    let card = c.card(&ui, &a).await;
    assert_eq!((card.state, card.turns, card.usage.rounds), (CardState::Stopped, 1, 0));
    c.sup.shutdown().await;
}

/// K1 rule 4: a queued task taken out (`session.stop`) ends as stopped
/// without a Turn, and the queue goes on past it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_task_taken_out_does_not_hold_the_queue() {
    let c = Case::new().await;
    let ui = c.conversation(true).await;
    let a = c.task(&ui, "alpha").await;
    let b = c.task(&ui, "bravo").await;
    let d = c.task(&ui, "charlie").await;
    c.until("alpha starts", || c.steps.calls("alpha") == 1).await;
    c.until("the others wait", || queued(&b) && queued(&d)).await;

    c.control(&b, ControlCommand::Stop { reason: Some("taken out of the queue".into()), scope: StopScope::Session }).await;
    c.until("bravo is taken out", || outcome(&b) == Some(Outcome::Stopped)).await;
    assert_eq!(turns(&b), 0, "it never started");
    let card = c.card(&ui, &b).await;
    assert_eq!((card.state, card.turns), (CardState::Stopped, 0));

    c.steps.give("alpha", &[Step::Succeed]);
    c.steps.give("charlie", &[Step::Succeed]);
    c.until("charlie runs after alpha", || outcome(&d) == Some(Outcome::Succeeded)).await;
    assert_eq!(outcome(&a), Some(Outcome::Succeeded));
    assert_eq!(c.steps.started(), ["alpha", "charlie"]);
    assert_eq!(c.steps.calls("bravo"), 0);
    c.sup.shutdown().await;
}

/// K1 rule 1: the owner pausing the task in progress (“暂停交还”) keeps the
/// others waiting, a new one too; resumed, it goes on and the queue after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_owner_pausing_the_task_in_progress_keeps_the_others_waiting() {
    let c = Case::new().await;
    let ui = c.conversation(true).await;
    let a = c.task(&ui, "alpha").await;
    let b = c.task(&ui, "bravo").await;
    c.until("alpha starts", || c.steps.calls("alpha") == 1).await;
    c.until("bravo waits", || queued(&b)).await;

    c.control(&a, ControlCommand::Pause { reason: Some("the owner takes over".into()) }).await;
    c.steps.give("alpha", &[Step::Shell]);
    c.until("alpha is paused", || paused(&a) == Some(PauseSource::User)).await;
    let d = c.task(&ui, "charlie").await;
    c.until("a new task waits", || queued(&d)).await;
    c.idle().await;
    assert!(queued(&b) && paused(&a) == Some(PauseSource::User));
    assert_eq!((c.steps.calls("alpha"), c.steps.calls("bravo"), c.steps.calls("charlie")), (1, 0, 0));

    c.steps.give("alpha", &[Step::Succeed]);
    c.steps.give("bravo", &[Step::Succeed]);
    c.steps.give("charlie", &[Step::Succeed]);
    c.control(&a, ControlCommand::Resume { reason: None }).await;
    c.until("all end", || outcome(&d) == Some(Outcome::Succeeded)).await;
    assert_eq!(c.steps.started(), ["alpha", "bravo", "charlie"]);
    c.sup.shutdown().await;
}

/// A failure with nothing waiting leaves nothing behind: the next task
/// starts at once; one handed over while it runs waits for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failure_with_nothing_waiting_does_not_hold_the_next_task() {
    let c = Case::new().await;
    let ui = c.conversation(true).await;
    let a = c.task(&ui, "alpha").await;
    c.steps.give("alpha", &[Step::Fail]);
    c.until("alpha fails", || outcome(&a) == Some(Outcome::Failed)).await;
    let b = c.task(&ui, "bravo").await;
    c.until("bravo starts at once", || c.steps.calls("bravo") == 1).await;
    assert!(paused(&b).is_none());
    assert!(applied(&b).is_empty(), "{:?}", applied(&b));
    let d = c.task(&ui, "charlie").await;
    c.until("charlie waits for bravo", || queued(&d)).await;
    c.steps.give("bravo", &[Step::Fail]);
    c.until("bravo fails", || outcome(&b) == Some(Outcome::Failed)).await;
    c.idle().await;
    assert!(queued(&d), "charlie waited when bravo failed: the queue holds");
    c.sup.shutdown().await;
}

/// A restart: the task that was working is interrupted, the queued one
/// stays queued (not interrupted); resuming what the restart interrupted
/// does not start it, the success of the interrupted task does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_does_not_mix_the_queue_with_what_it_interrupted() {
    let c = Case::new().await;
    let ui = c.conversation(true).await;
    let a = c.task(&ui, "alpha").await;
    let b = c.task(&ui, "bravo").await;
    c.until("alpha starts", || c.steps.calls("alpha") == 1).await;
    c.until("bravo waits", || queued(&b)).await;
    // The host stops while alpha is in the middle of its Turn.
    let gone = c.sup.clone();
    let stopping = tokio::spawn(async move { gone.shutdown().await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    c.steps.give("alpha", &[Step::Shell]);
    stopping.await.unwrap();

    let sup = supervisor(&c.env, c.steps.clone());
    for _ in 0..20 {
        sup.tick().await.unwrap();
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(paused(&a), Some(PauseSource::Interrupted));
    assert!(queued(&b), "the queue's pause is not an interruption");
    assert_eq!(resume_interrupted(c.agent.as_ref()).await, 1, "only alpha was interrupted");
    c.steps.give("alpha", &[Step::Succeed]);
    c.steps.give("bravo", &[Step::Succeed]);
    let mut done = false;
    for _ in 0..600 {
        sup.tick().await.unwrap();
        if outcome(&b) == Some(Outcome::Succeeded) {
            done = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(done, "bravo ran after alpha: {:?} {:?}", sd_state(&a), sd_state(&b));
    assert_eq!(outcome(&a), Some(Outcome::Succeeded));
    sup.shutdown().await;
}

fn sd_state(sd: &SessionDir) -> (Option<PauseSource>, Option<Outcome>, u64) {
    (paused(sd), outcome(sd), turns(sd))
}

/// Real model (`--ignored`): the browser conversation — the Jarvis package
/// with the `browser` manual and the mark — is given two tasks in a row in
/// the fixed form Agent Browser writes. Each becomes a Work of its own; the
/// host's queue pauses the second one before its first Turn. The Work are
/// not run here (the first stays the task in progress).
///
/// ```text
/// cargo test -p libopendan --test serial_work -- --ignored --nocapture --test-threads=1
/// ```
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "real model through the local Zone's AICC"]
async fn the_browser_conversation_queues_its_second_task() {
    use common::replay::{mixed, real_context, say, setup, transcript, works_of, write_to, OWNER};
    let env = setup();
    let template = SessionTemplate::load("ui", Some(&env.agent_root)).unwrap();
    let mut spec = template.spec(template.objective_or_default(false));
    spec.route_key = Some(format!("{AGENT}/dm%3Adid%3Abns%3Aalice"));
    spec.owner = Some(OWNER.into());
    spec.outbound = Some(OutboundBinding { to: OWNER.into(), to_session: None, kind: "chat".into() });
    spec.prompt.llm_context = real_context();
    spec.freeze = true;
    libopendan::template::add_own_cmd_skills(&mut spec, &["browser"]);
    libopendan::template::set_serial_work(&mut spec);
    let ui = env.create_work(spec).await;
    // Only the conversation is driven with it.
    let llm = mixed(|_| None).await;
    let agent = env.agent();
    let queues = libopendan::host::queue::SerialQueues::default();
    let look = async |queues: &libopendan::host::queue::SerialQueues| {
        let entries = agent.sessions().query(&RegistryQuery::default()).await.unwrap();
        queues.look(agent.as_ref(), APP, &entries).await
    };
    say(
        &env,
        &ui,
        &llm,
        "Please do this task in my browser.\nURL: https://example.com/\nTitle: Example Domain\n\nFind where the \"More information\" link on this page leads and tell me.",
    )
    .await;
    let after_first = works_of(&env, Some(ui.sid())).await;
    look(&queues).await;
    say(
        &env,
        &ui,
        &llm,
        "Please do this task in my browser.\nURL: https://www.iana.org/domains/reserved\nTitle: IANA-managed Reserved Domains\n\nList the example domains this page says are reserved.",
    )
    .await;
    let told = look(&queues).await;
    let mut works = works_of(&env, Some(ui.sid())).await;
    works.sort_by_key(|w| w.config().unwrap().session.created_at_ms);
    // The second one takes in what it was told, and nothing else.
    let never = ScriptedLlm::new(|_, _| panic!("a queued task is not inferred"));
    for w in &works {
        if told.iter().any(|e| e.session_id == w.sid()) {
            libopendan::runner::drive(w, &env.deps(never.clone()), libopendan::runner::StopWhen::Idle).await;
        }
    }
    let mut out = String::new();
    for w in &works {
        let cfg = w.config().unwrap();
        out.push_str(&format!(
            "work {} title={:?} manuals={:?} paused={:?} turns={}\nobjective:\n{}\n\n",
            w.sid(),
            cfg.session.title,
            cfg.prompt.cmd_skills,
            paused(w),
            turns(w),
            cfg.session.objective
        ));
    }
    write_to("serial-work-replay", "the_browser_conversation_queues_its_second_task", format!("{out}{}", transcript(&ui)));
    assert_eq!(after_first.len(), 1, "the first task is a Work of its own");
    assert_eq!(works.len(), 2, "each task is a Work of its own");
    assert!(paused(&works[0]).is_none() && turns(&works[0]) == 0, "the first is the task in progress (not run here)");
    assert!(queued(&works[1]), "the second waits for it: {:?}", paused(&works[1]));
}
