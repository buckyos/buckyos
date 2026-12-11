//! Simple Work Session, all asynchronous (notepads/
//! opendan-simple-worksession-async-todo.md §5 B10): a `work_simple`
//! session of the Jarvis package has many Turns — a reply closes one, the
//! end of a task it started or a timer tick opens the next — and only
//! `report(is_end=true)` ends it. Long `shell` commands become tasks of
//! the runner process after the in-call wait; the session follows them
//! itself (no `task wait`), shows their new output before every inference
//! and gives a reply that ends nothing one correction.
//!
//! The Jarvis package of this repository is the AgentRoot (the real
//! `work_simple` behavior and `[session.work]` class); the model is
//! scripted. Commands are real `sleep`s (never `std::thread::sleep` in a
//! script: it holds a runtime worker).

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use buckyos_api::{AiContent, AiMessage, AiResponse, AiRole};
use common::*;
use libopendan::protocol::*;
use libopendan::runner::{
    drive, DriveResult, RunnerDeps, RunnerOptions, StopWhen, TurnTaskEnd, TurnTaskOpen,
    TurnTaskSink, TurnTaskStatus,
};
use libopendan::{AgentStateClient, SessionDir, SessionTemplate};
use llm_context::deps::LlmInferenceRequest;
use serde_json::{json, Value};

const PACKAGE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/jarvis_agent/agent");

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// The Jarvis package as the AgentRoot.
fn install_jarvis(env: &Env) {
    let pkg = Path::new(PACKAGE);
    for f in ["agent.toml", "role.md"] {
        std::fs::copy(pkg.join(f), env.agent_root.join(f)).unwrap();
    }
    for d in ["behaviors", "cmd_skills"] {
        copy_dir(&pkg.join(d), &env.agent_root.join(d));
    }
}

/// Turn tasks as a host's task service sees them.
#[derive(Default)]
struct Tasks {
    opened: Mutex<Vec<TurnTaskOpen>>,
    updates: Mutex<Vec<(String, TurnTaskStatus)>>,
    closed: Mutex<Vec<(String, TurnTaskEnd)>>,
}

#[async_trait]
impl TurnTaskSink for Tasks {
    async fn open(&self, turn: &TurnTaskOpen) -> Result<String, String> {
        let mut o = self.opened.lock().unwrap();
        if let Some(i) = o.iter().position(|t| t.session_id == turn.session_id && t.turn == turn.turn) {
            return Ok(format!("t-turn-{i}"));
        }
        o.push(turn.clone());
        Ok(format!("t-turn-{}", o.len() - 1))
    }
    async fn update(&self, task_id: &str, status: &TurnTaskStatus) -> Result<(), String> {
        self.updates
            .lock()
            .unwrap()
            .push((task_id.to_string(), status.clone()));
        Ok(())
    }
    async fn close(&self, task_id: &str, end: &TurnTaskEnd) -> Result<(), String> {
        let mut c = self.closed.lock().unwrap();
        if !c.iter().any(|(id, _)| id == task_id) {
            c.push((task_id.to_string(), end.clone()));
        }
        Ok(())
    }
}

struct Setup {
    env: Env,
    tasks: Arc<Tasks>,
}

fn setup() -> Setup {
    let env = Env::new();
    install_jarvis(&env);
    std::env::set_var("LIBOPENDAN_WHO", APP);
    std::env::set_var("LIBOPENDAN_QUEUE_DIR", &env.queue_dir);
    std::env::remove_var("LIBOPENDAN_FAULT");
    Setup {
        env,
        tasks: Arc::new(Tasks::default()),
    }
}

/// A `work_simple` session of the `work` class as `create-worksession`
/// makes it; commands become tasks after 300 ms; `tick_secs` as given.
async fn create(s: &Setup, objective: &str, tick_secs: u64) -> SessionDir {
    let mut spec = SessionTemplate::load("work", Some(&s.env.agent_root))
        .unwrap()
        .spec(objective);
    spec.prompt.behavior = Some("work_simple".into());
    spec.prompt.llm_context = json!({
        "tools": { "enabled": true },
        "runtime": { "task_wait_ms": 300 }
    });
    spec.policy.tick_secs = tick_secs;
    spec.freeze = true;
    s.env.create_work(spec).await
}

fn deps(s: &Setup, llm: Arc<ScriptedLlm>) -> RunnerDeps {
    let mut d = s
        .env
        .deps(llm)
        .with_session_cli(PathBuf::from(env!("CARGO_BIN_EXE_xagent")))
        .with_options(RunnerOptions {
            poll_interval: Duration::from_millis(50),
            max_wait: Duration::from_secs(30),
            load_hints: false,
            ..Default::default()
        });
    d.turn_tasks = Some(s.tasks.clone());
    d
}

fn shell(call_id: &str, command: &str, intent: Option<&str>) -> AiResponse {
    let mut args = json!({ "command": command });
    if let Some(i) = intent {
        args["intent"] = json!(i);
    }
    tool_call(call_id, "shell", args)
}

/// Several tool calls in one response.
fn calls(list: &[(&str, &str, Value)]) -> AiResponse {
    AiResponse::new(AiMessage::new(
        AiRole::Assistant,
        list.iter()
            .map(|(id, name, args)| {
                AiContent::tool_use(
                    *id,
                    *name,
                    args.as_object().unwrap().clone().into_iter().collect(),
                )
            })
            .collect(),
    ))
}

fn report_end(text_: &str) -> AiResponse {
    tool_call("rep", "report", json!({ "report": text_, "outcome": "succeeded", "is_end": true }))
}

/// User messages after the last assistant message: what this inference got.
fn new_inputs(req: &LlmInferenceRequest) -> String {
    let last_assistant = req
        .messages
        .iter()
        .rposition(|m| m.role == AiRole::Assistant)
        .map(|i| i + 1)
        .unwrap_or(0);
    req.messages[last_assistant..]
        .iter()
        .filter(|m| m.role == AiRole::User)
        .map(|m| m.text_content())
        .collect::<Vec<_>>()
        .join("\n")
}

fn system_of(req: &LlmInferenceRequest) -> String {
    req.messages
        .iter()
        .filter(|m| m.role == AiRole::System)
        .map(|m| m.text_content())
        .collect::<Vec<_>>()
        .join("\n")
}

fn all_requests(llm: &ScriptedLlm) -> Vec<String> {
    llm.requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| render(&r.messages))
        .collect()
}

async fn drive_to_end(s: &Setup, llm: &Arc<ScriptedLlm>, sd: &SessionDir) -> DriveResult {
    drive(sd, &deps(s, llm.clone()), StopWhen::Finished).await
}

// 1. A command that ends within the wait is a synchronous result: no task,
//    one Turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_short_command_is_synchronous() {
    let s = setup();
    let sd = create(&s, "print hello", 30).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "echo hello", None),
        1 => {
            let r = has_tool_result(req, "c1").unwrap();
            assert!(r.contains("hello") && !r.contains("task"), "{r}");
            report_end("printed hello")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Succeeded));
    assert_eq!(st.turns_completed, 1);
    assert!(st.watched_tasks.is_empty());
    assert_eq!(llm.count(), 2);
}

// 2 + 12b + 9. A long command: the reply closes Turn 1 (the session waits),
//    the task's end opens Turn 2 with its whole result in the same run, and
//    `report` ends the session. Nobody waits for the task; the intent shows
//    as progress and in the worklog.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_command_closes_the_turn_and_its_end_opens_the_next() {
    let s = setup();
    let sd = create(&s, "build it", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => {
            let system = system_of(req);
            assert!(system.contains("Only `report` with `is_end: true` ends this session"), "{system}");
            let shell_spec = req.tool_specs.iter().find(|t| t.name == "shell").expect("shell");
            assert!(shell_spec.args_schema["properties"].get("wait_ms").is_none());
            assert!(shell_spec.args_schema["properties"]["intent"].is_object());
            assert!(req.tool_specs.iter().all(|t| t.name != "wait_task"));
            shell("c1", "sleep 1; echo built", Some("build the crate"))
        }
        1 => {
            let r = has_tool_result(req, "c1").unwrap();
            assert!(r.contains("it continues as task local:shell:c1"), "{r}");
            assert!(r.contains("comes back to you as input"), "{r}");
            assert!(!r.contains("wait_task") && !r.contains("task wait"), "{r}");
            text("The build is still running.")
        }
        2 => {
            // Turn 2 in the same run: Turn 1's call is in its history.
            assert!(has_tool_result(req, "c1").is_some());
            let input = new_inputs(req);
            assert!(
                input.contains("<<task_result task=\"local:shell:c1\" call_id=\"c1\" status=\"finished\">>"),
                "{input}"
            );
            assert!(input.contains("Call c1: shell `sleep 1; echo built` — intent: build the crate"), "{input}");
            assert!(input.contains("built"), "{input}");
            assert!(input.contains("This is the end of task local:shell:c1"), "{input}");
            report_end("built")
        }
        _ => panic!("unexpected inference {n}: {}", last_user_text(req)),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Succeeded));
    assert_eq!(st.turns_completed, 2);
    // Two inferences for Turn 1 (dispatch, the reply that closes it), one
    // for Turn 2: nothing in between waits for the task.
    assert_eq!(llm.count(), 3);
    assert!(all_requests(&llm).iter().all(|r| !r.contains("<tick")));
    // One run for both Turns.
    assert_eq!(sd.runs().list().unwrap().len(), 1);
    // Each Turn has its task, the first with the reply as its result.
    let opened = s.tasks.opened.lock().unwrap().clone();
    assert_eq!(opened.iter().map(|t| t.turn).collect::<Vec<_>>(), [1, 2]);
    let closed = s.tasks.closed.lock().unwrap().clone();
    assert_eq!(closed.len(), 2, "{closed:?}");
    assert_eq!(closed[0].1.status, TurnStatus::Completed);
    assert!(closed[0].1.summary.as_deref().unwrap_or("").contains("still running"), "{closed:?}");
    let updates = s.tasks.updates.lock().unwrap().clone();
    assert!(
        updates.iter().any(|(_, u)| u.message == "build the crate"),
        "{:?}",
        updates.iter().map(|(_, u)| u.message.clone()).collect::<Vec<_>>()
    );
    // The worklog: the reply that closed Turn 1, both Turn ends, the intent.
    let log = read_worklog(&sd);
    let turn_ends: Vec<u64> = log
        .iter()
        .filter_map(|e| match &e.body {
            WorklogBody::TurnEnded { turn, .. } => Some(*turn),
            _ => None,
        })
        .collect();
    assert_eq!(turn_ends, [1, 2]);
    assert!(log.iter().any(|e| matches!(&e.body,
        WorklogBody::Outcome { kind, report: Some(r), turn: 1, .. } if kind == "wait" && r.contains("still running"))));
    assert!(log.iter().any(|e| matches!(&e.body,
        WorklogBody::AssistantMessage { tool_calls, .. }
            if tool_calls.iter().any(|c| c.intent.as_deref() == Some("build the crate")))));
}

// 3 + 4 + 11. Two commands side by side: ticks open Turns while they run,
//    the new output of a task heads the next input (only what is new), each
//    end opens a Turn in the order the tasks ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_tasks_tick_and_show_only_new_output() {
    let s = setup();
    let sd = create(&s, "build both", 1).await;
    let ends: Arc<Mutex<Vec<String>>> = Default::default();
    let seen = ends.clone();
    let llm = ScriptedLlm::new(move |req, n| {
        if n == 0 {
            return calls(&[
                (
                    "c1",
                    "shell",
                    json!({ "command": "echo a1; for i in 2 3 4 5; do sleep 0.7; echo a$i; done" }),
                ),
                ("c2", "shell", json!({ "command": "sleep 4.5; echo b-done" })),
            ]);
        }
        let input = new_inputs(req);
        for id in ["c1", "c2"] {
            if input.contains(&format!("<<task_result task=\"local:shell:{id}\"")) {
                seen.lock().unwrap().push(id.to_string());
            }
        }
        if seen.lock().unwrap().len() == 2 {
            return report_end("both built");
        }
        text("Still running.")
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(*ends.lock().unwrap(), ["c1", "c2"], "ends in the order the tasks ended");
    let reqs = all_requests(&llm);
    assert!(reqs.iter().any(|r| r.contains("<tick timer=\"task_watch\">")), "a tick opened a Turn");
    let backgrounds: Vec<String> = llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|r| r.messages.iter().map(|m| m.text_content()))
        .filter(|t| t.starts_with("<<background_context>>"))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(
        backgrounds.iter().any(|b| b.contains("task local:shell:c1") && b.contains("new output")),
        "{backgrounds:#?}"
    );
    // The background is never a message of its own (after an input or
    // after tool results): it heads the input that places it.
    for b in &backgrounds {
        assert!(b.contains("<session_input"), "{b}");
    }
    assert!(
        backgrounds
            .iter()
            .any(|b| b.contains("task local:shell:c1") && (b.contains("<tick timer=") || b.contains("<<task_result"))),
        "{backgrounds:#?}"
    );
    // Only the new output: the call's own result showed `a1`, and every
    // later line is shown once at most.
    let shown: Vec<&str> = backgrounds
        .iter()
        .flat_map(|b| b.split("new output:\n").skip(1))
        .flat_map(|o| o.lines().take_while(|l| !l.starts_with("- task") && !l.starts_with("<</")))
        .collect();
    assert!(!shown.contains(&"a1"), "{backgrounds:#?}");
    assert!(shown.contains(&"a2"), "{backgrounds:#?}");
    for line in ["a2", "a3", "a4", "a5"] {
        assert!(shown.iter().filter(|l| **l == line).count() <= 1, "{line}: {backgrounds:#?}");
    }
    let st = sd.state().unwrap();
    assert!(st.turns_completed >= 3, "{}", st.turns_completed);
    assert_eq!(st.outcome, Some(Outcome::Succeeded));
}

// 5. A failed task comes back as `status="failed"` with its exit code and
//    output.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_task_is_reported_as_failed() {
    let s = setup();
    let sd = create(&s, "run the check", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 0.8; echo oops >&2; exit 3", None),
        1 => text("The check runs."),
        2 => {
            let input = new_inputs(req);
            assert!(input.contains("call_id=\"c1\" status=\"failed\">>"), "{input}");
            assert!(input.contains("exit=3") && input.contains("oops"), "{input}");
            tool_call("rep", "report", json!({ "report": "the check failed with exit 3", "outcome": "failed", "is_end": true }))
        }
        _ => panic!("unexpected inference {n}"),
    });
    assert!(drive_to_end(&s, &llm, &sd).await.is_finished());
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Failed));
    assert_eq!(llm.count(), 3);
}

// D4. Half an hour of waiting for a command: the ticks back off from 30 s to
//    10 minutes, six of them in all. A command's end comes at once, and after
//    every end the interval starts over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ticks_back_off_and_start_over_with_every_end() {
    let s = setup();
    let sd = create(&s, "two long builds", 30).await;
    let workdir = libopendan::runtime::resolve_workdir(&sd).unwrap();
    let wait = |name: &str| format!("for i in $(seq 1 1200); do test -f {name} && echo {name} built && exit 0; sleep 0.1; done; exit 1");
    let (one, two) = (wait("one"), wait("two"));
    let llm = ScriptedLlm::new(move |req, n| {
        if n == 0 {
            return calls(&[
                ("c1", "shell", json!({ "command": one })),
                ("c2", "shell", json!({ "command": two })),
            ]);
        }
        if new_inputs(req).contains("<<task_result task=\"local:shell:c2\"") {
            return report_end("both built");
        }
        text("Building.")
    });
    let deps = deps(&s, llm.clone());
    drive(&sd, &deps, StopWhen::Idle).await;
    assert_eq!(llm.count(), 2);
    // `secs` of waiting in steps of ten: the seconds at which it inferred.
    async fn wait_secs(sd: &SessionDir, deps: &RunnerDeps, llm: &ScriptedLlm, secs: u64) -> Vec<u64> {
        let mut at = Vec::new();
        for step in 1..=secs / 10 {
            pass_time(sd, 10);
            let before = llm.count();
            drive(sd, deps, StopWhen::Idle).await;
            if llm.count() > before {
                at.push(step * 10);
            }
        }
        at
    }
    let at = wait_secs(&sd, &deps, &llm, 1800).await;
    assert_eq!(at, [30, 90, 210, 450, 930, 1530], "seconds");
    assert_eq!(sd.state().unwrap().task_watch.ticks, 6);
    // The first build ends: its end is an input at once, whatever the interval.
    async fn end_of(sd: &SessionDir, deps: &RunnerDeps, llm: &ScriptedLlm) {
        let before = llm.count();
        for _ in 0..200 {
            drive(sd, deps, StopWhen::Idle).await;
            if llm.count() > before || sd.state().unwrap().is_finished() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no end came in");
    }
    std::fs::write(workdir.join("one"), "").unwrap();
    end_of(&sd, &deps, &llm).await;
    assert_eq!(sd.state().unwrap().task_watch.ticks, 0);
    assert_eq!(wait_secs(&sd, &deps, &llm, 100).await, [30, 90]);
    std::fs::write(workdir.join("two"), "").unwrap();
    end_of(&sd, &deps, &llm).await;
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Succeeded));
}

// 6 + 10. A reply that ends nothing and waits for nothing gets one
//    correction (its own input) and then fails the session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_reply_without_work_is_nudged_once_then_fails() {
    let s = setup();
    let sd = create(&s, "say done", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => text("I think it is done."),
        1 => {
            let input = new_inputs(req);
            assert!(input.contains("<runner_notice>Nothing you started is running"), "{input}");
            text("Still done.")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Failed));
    assert_eq!(
        st.last_error.as_ref().and_then(|e| e.get("kind")).and_then(Value::as_str),
        Some("missing_end_report"),
        "{:?}",
        st.last_error
    );
    assert_eq!(llm.count(), 2);
}

// A task that ends while the model works on (it did not wait for it) is not
// used up by the host's own look at it: the reply that closes the Turn waits
// for that end, which opens the next Turn with its result — never the
// correction that says nothing runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_that_ends_while_the_model_works_on_comes_back_as_input() {
    let s = setup();
    // In-call wait of 2 s: the quick commands stay synchronous on a slow
    // shell, the build outlives it.
    let sd = create_with(&s, "build and check", json!({ "runtime": { "task_wait_ms": 2000 } })).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 3; echo built", None),
        1 => {
            let r = has_tool_result(req, "c1").unwrap();
            assert!(r.contains("it continues as task local:shell:c1"), "{r}");
            shell("c2", "echo checked", None)
        }
        2 => {
            assert!(has_tool_result(req, "c2").unwrap().contains("checked"));
            text("The build is still running.")
        }
        3 => {
            let input = new_inputs(req);
            assert!(!input.contains("<runner_notice>"), "{input}");
            assert!(
                input.contains("<<task_result task=\"local:shell:c1\" call_id=\"c1\" status=\"finished\">>"),
                "{input}"
            );
            assert!(input.contains("built"), "{input}");
            report_end("built and checked")
        }
        _ => panic!("unexpected inference {n}: {}", new_inputs(req)),
    });
    // The build ends while inference 1 is still thinking.
    let d = slow_deps(&s, &llm, vec![(1, Duration::from_secs(4))]);
    let r = drive(&sd, &d, StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Succeeded), "{:?}", st.last_error);
    assert_eq!(st.turns_completed, 2);
    assert_eq!(llm.count(), 4);
}

// 7. `report(is_end=true)` is refused while a task runs; cancelled, the
//    session can end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_report_waits_for_running_tasks_or_their_cancel() {
    let s = setup();
    let sd = create(&s, "start and stop", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 30", None),
        1 => report_end("done"),
        2 => {
            let r = has_tool_result(req, "rep").unwrap();
            assert!(r.contains("cannot finish while tasks you started are still active (local:shell:c1)"), "{r}");
            tool_call("cx", "cancel_task", json!({ "task_id": "local:shell:c1" }))
        }
        3 => {
            let r = has_tool_result(req, "cx").unwrap();
            assert!(r.contains("cancelled"), "{r}");
            tool_call("rep2", "report", json!({ "report": "stopped it", "outcome": "succeeded", "is_end": true }))
        }
        _ => panic!("unexpected inference {n}: {}", new_inputs(req)),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Succeeded));
    assert_eq!(llm.count(), 4);
}

// 8. A new drive goes on with the kept run: in the same process the task's
//    end opens the next Turn there; after a restart the end is read from
//    the command's execution directory (`exit` recorded), or is unknown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_session_resumes_in_a_new_drive() {
    let s = setup();
    let sd = create(&s, "build it", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 1.5; echo built", None),
        1 => text("Building."),
        2 => {
            let input = new_inputs(req);
            assert!(input.contains("status=\"finished\"") && input.contains("built"), "{input}");
            assert!(has_tool_result(req, "c1").is_some(), "same run, same history");
            report_end("built")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let first = deps(&s, llm.clone());
    let r = drive(&sd, &first, StopWhen::Idle).await;
    assert!(matches!(r, DriveResult::Idle { run_state: RunState::Waiting, .. }), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.turns_completed, 1);
    assert!(st.open_turn.is_none());
    assert!(st.live_run.is_some(), "the run is kept between Turns");
    assert_eq!(st.watched_tasks, ["local:shell:c1".to_string()]);
    let r = drive(&sd, &first, StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().turns_completed, 2);
    assert_eq!(llm.count(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resumed_work_can_report_failure_with_an_older_saved_tool_schema() {
    let s = setup();
    let sd = create(&s, "verify the input", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("check", "for i in $(seq 1 600); do test -f release-check && exit 3; sleep 0.1; done; exit 124", None),
        1 => text("The check is running."),
        2 => {
            assert!(new_inputs(req).contains("exit=3"));
            let report = req.tool_specs.iter().find(|t| t.name == "report").unwrap();
            let outcomes = report.args_schema["properties"]["outcome"]["enum"].as_array().unwrap();
            assert!(outcomes.contains(&json!("failed")), "{outcomes:?}");
            tool_call("end", "report", json!({ "report": "The check exited with 3.", "outcome": "failed", "is_end": true }))
        }
        _ => panic!("unexpected inference {n}"),
    });
    let deps = deps(&s, llm);
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { .. }), "{r:?}");

    let run_id = sd.state().unwrap().live_run.unwrap().run_id;
    {
        let runs = sd.runs();
        let _lock = runs.try_lock(&run_id).unwrap().unwrap();
        let mut record = runs.record(&run_id).unwrap();
        let report = record.config.tools.native.iter_mut().find(|t| t.name == "report").unwrap();
        report.description = "Submit a report and set is_end to finish.".into();
        assert_eq!(report.args_schema["additionalProperties"], false);
        assert!(report.args_schema["properties"].as_object_mut().unwrap().remove("outcome").is_some());
        runs.store().write_record(&record).unwrap();
    }
    std::fs::write(sd.path().join("release-check"), "").unwrap();

    let r = drive(&sd, &deps, StopWhen::Finished).await;
    assert!(matches!(r, DriveResult::Finished { outcome: Some(Outcome::Failed), .. }), "{r:?}");
    assert_eq!(sd.state().unwrap().final_report.unwrap().report, "The check exited with 3.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_restart_a_task_end_is_read_from_its_execution_directory() {
    let s = setup();
    let sd = create(&s, "build it", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 1; echo built", None),
        1 => text("Building."),
        2 => {
            let input = new_inputs(req);
            assert!(input.contains("status=\"finished\""), "{input}");
            assert!(input.contains("exited with code 0") && input.contains("built"), "{input}");
            report_end("built")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let first = deps(&s, llm.clone());
    let r = drive(&sd, &first, StopWhen::Idle).await;
    assert!(matches!(r, DriveResult::Idle { run_state: RunState::Waiting, .. }), "{r:?}");
    // The host ends as the Loader does: its commands are handed to the OS.
    first.xllm.local_tasks.release_running().await;
    drop(first);
    // The command ends while no host runs; its execution directory records it.
    let run_id = sd.state().unwrap().live_run.unwrap().run_id;
    let exit = sd.runs().dir().join(&run_id).join("exec").join("c1").join("exit");
    let started = std::time::Instant::now();
    while !exit.exists() && started.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(exit.exists());
    // A new host process: its task manager does not know the task.
    let r = drive(&sd, &deps(&s, llm.clone()), StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().turns_completed, 2);
    assert_eq!(llm.count(), 3);
}

// 12. The followup of a task is said once per session; a file read again
//     unchanged is one line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hints_are_shown_once_and_unchanged_reads_deduplicated() {
    let s = setup();
    let sd = create(&s, "two builds and a read", 0).await;
    let workdir = libopendan::runtime::resolve_workdir(&sd).unwrap();
    std::fs::write(workdir.join("notes.txt"), "alpha\nbeta\n").unwrap();
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 2; echo one", None),
        1 => {
            let r = has_tool_result(req, "c1").unwrap();
            assert!(r.contains("<runtime_hints>"), "{r}");
            shell("c2", "sleep 2.5; echo two", None)
        }
        2 => {
            let r = has_tool_result(req, "c2").unwrap();
            assert!(r.contains("local:shell:c2") && !r.contains("<runtime_hints>"), "said once: {r}");
            tool_call("r1", "read_file", json!({ "path": "notes.txt" }))
        }
        3 => {
            assert!(has_tool_result(req, "r1").unwrap().contains("beta"));
            tool_call("r2", "read_file", json!({ "path": "notes.txt" }))
        }
        4 => {
            let r = has_tool_result(req, "r2").unwrap();
            assert!(r.contains("`notes.txt` is unchanged; same as the result of call r1 above.") && !r.contains("beta"), "{r}");
            text("Both are running.")
        }
        _ => {
            let input = new_inputs(req);
            if input.contains("local:shell:c2") || sd_both_done(req) {
                report_end("done")
            } else {
                text("Waiting for the other one.")
            }
        }
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    assert!(sd.state().unwrap().hints_once.contains("shell.task_followup"));
}

// 12b. Prompt mechanics TODO D1: a read the context still shows in full is
//      one line in the next Turn too, read by another host process.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_shown_in_an_earlier_turn_is_one_line_after_a_restart() {
    let s = setup();
    let sd = create(&s, "read, build, read again", 0).await;
    let workdir = libopendan::runtime::resolve_workdir(&sd).unwrap();
    std::fs::write(workdir.join("notes.txt"), "alpha\nbeta\n").unwrap();
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => tool_call("r1", "read_file", json!({ "path": "notes.txt" })),
        1 => {
            assert!(has_tool_result(req, "r1").unwrap().contains("beta"));
            shell("c1", "sleep 1.5; echo built", None)
        }
        2 => text("Building."),
        3 => tool_call("r2", "read_file", json!({ "path": "./notes.txt" })),
        4 => {
            let r = has_tool_result(req, "r2").unwrap();
            assert_eq!(r, "`./notes.txt` is unchanged; same as the result of call r1 above.");
            report_end("built")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive(&sd, &deps(&s, llm.clone()), StopWhen::Idle).await;
    assert!(matches!(r, DriveResult::Idle { run_state: RunState::Waiting, .. }), "{r:?}");
    // Another host process: nothing of the first one's memory is left.
    let r = drive(&sd, &deps(&s, llm.clone()), StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(llm.count(), 5);
    let read = read_worklog(&sd)
        .into_iter()
        .find_map(|e| match e.body {
            WorklogBody::ActionResult { call_id, meta, .. } if call_id == "r2" => Some(meta),
            _ => None,
        })
        .unwrap();
    assert_eq!(read.dedup_of.as_deref(), Some("r1"));
}

/// Both task results are in the request's history.
fn sd_both_done(req: &LlmInferenceRequest) -> bool {
    let all = render(&req.messages);
    all.contains("<<task_result task=\"local:shell:c1\"") && all.contains("<<task_result task=\"local:shell:c2\"")
}

// 13. `ask_user` (a TaskMgr task of a krpc tool, `t-`): the reply closes the
//     Turn, the answer opens the next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_to_a_question_opens_the_next_turn() {
    let s = setup();
    let sd = create(&s, "ask and go on", 0).await;
    let backend = agent_tool::MemoryTaskBackend::new();
    backend.seed(agent_tool::ZoneTaskRecord {
        task_id: "t-0000000000000000000000000000ask1".into(),
        schema_id: Some("human.input/v1".into()),
        name: "which color?".into(),
        message: Some("which color?".into()),
        ..Default::default()
    });
    // `ask_user` stands in as a command that prints its pending envelope.
    let envelope = json!({
        "agent_tool_protocol": "1",
        "status": "pending",
        "task_id": "t-0000000000000000000000000000ask1",
        "summary": "asked the user",
        "detail": {}
    });
    let workdir = libopendan::runtime::resolve_workdir(&sd).unwrap();
    std::fs::write(workdir.join("ask.json"), envelope.to_string()).unwrap();
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "cat ask.json", None),
        1 => {
            let r = has_tool_result(req, "c1").unwrap();
            assert!(r.contains("t-0000000000000000000000000000ask1"), "{r}");
            text("I asked which color to use.")
        }
        2 => {
            let input = new_inputs(req);
            assert!(input.contains("<<task_result task=\"t-0000000000000000000000000000ask1\""), "{input}");
            assert!(input.contains("blue"), "{input}");
            report_end("used blue")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let mut d = deps(&s, llm.clone());
    d.xllm.buckyos_tasks = Some(agent_tool::ZoneTaskResolver::new(backend.clone()));
    let r = drive(&sd, &d, StopWhen::Idle).await;
    assert!(matches!(r, DriveResult::Idle { .. }), "{r:?}");
    assert_eq!(sd.state().unwrap().turns_completed, 1);
    backend
        .complete("t-0000000000000000000000000000ask1", json!({"action": "submit", "values": {"color": "blue"}}))
        .unwrap();
    let r = drive(&sd, &d, StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().turns_completed, 2);
    assert_eq!(llm.count(), 3);
}

// ---------------------------------------------------------------------
// Budgets as runaway protection (work context budget TODO §3.2 / §3.4)
// ---------------------------------------------------------------------

/// The `work_simple` behavior with other `[budget]` lines (before the
/// session is created: the behavior is frozen with it).
fn set_work_budget(s: &Setup, lines: &str) {
    let path = s.env.agent_root.join("behaviors").join("work_simple.toml");
    let toml = std::fs::read_to_string(&path).unwrap();
    assert!(toml.contains("max_tool_iterations = 256"), "{toml}");
    std::fs::write(&path, toml.replace("max_tool_iterations = 256", lines)).unwrap();
}

/// [`create`] with more `.llm_context` keys.
async fn create_with(s: &Setup, objective: &str, extra: Value) -> SessionDir {
    let mut spec = SessionTemplate::load("work", Some(&s.env.agent_root))
        .unwrap()
        .spec(objective);
    spec.prompt.behavior = Some("work_simple".into());
    let mut llm_context = json!({
        "tools": { "enabled": true },
        "runtime": { "task_wait_ms": 300 }
    });
    for (k, v) in extra.as_object().unwrap() {
        llm_context[k.as_str()] = v.clone();
    }
    spec.prompt.llm_context = llm_context;
    spec.policy.tick_secs = 0;
    spec.freeze = true;
    s.env.create_work(spec).await
}

/// A scripted model whose listed inferences take a while (the run's
/// wallclock goes on meanwhile).
struct SlowLlm {
    inner: Arc<ScriptedLlm>,
    slow: Vec<(usize, Duration)>,
}

#[async_trait]
impl llm_context::deps::LlmClient for SlowLlm {
    async fn infer(
        &self,
        req: LlmInferenceRequest,
    ) -> Result<AiResponse, llm_context::error::LLMComputeError> {
        let n = self.inner.count();
        if let Some((_, d)) = self.slow.iter().find(|(i, _)| *i == n) {
            tokio::time::sleep(*d).await;
        }
        self.inner.infer(req).await
    }
}

fn slow_deps(s: &Setup, llm: &Arc<ScriptedLlm>, slow: Vec<(usize, Duration)>) -> RunnerDeps {
    let mut d = deps(s, llm.clone());
    d.xllm = d.xllm.clone().with_llm(Arc::new(SlowLlm {
        inner: llm.clone(),
        slow,
    }));
    d
}

fn tool_names(req: &LlmInferenceRequest) -> Vec<String> {
    req.tool_specs.iter().map(|t| t.name.clone()).collect()
}

fn host_meta(sd: &SessionDir) -> (HostMeta, llm_context::state::LLMContextSnapshot) {
    let st = sd.state().unwrap();
    let run_id = st.last_run.or(st.live_run.map(|l| l.run_id)).unwrap();
    let (_, snap) = sd.runs().load_checked(&run_id).unwrap();
    let snap = snap.unwrap();
    let meta = serde_json::from_value(snap.state.host.as_ref().unwrap()[HOST_META_KEY].clone()).unwrap();
    (meta, snap)
}

fn wrap_ups(sd: &SessionDir) -> Vec<Value> {
    read_worklog(sd)
        .into_iter()
        .filter_map(|e| match e.body {
            WorklogBody::ControlApplied { command, detail, .. } if command == "budget_wrap_up" => Some(detail),
            _ => None,
        })
        .collect()
}

fn last_error_kind(sd: &SessionDir) -> Option<String> {
    sd.state()
        .unwrap()
        .last_error
        .as_ref()
        .and_then(|e| e.get("kind"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

// B1 / A3 / A4. The model is told once when a fifth of the Turn's tool
// iterations is left; used up, only `report` is offered (a plain reply
// still gets its correction) and ends the session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tool_budget_warns_once_then_only_report_remains() {
    let s = setup();
    set_work_budget(&s, "max_tool_iterations = 5");
    let sd = create_with(&s, "five steps", json!({ "runtime": { "task_wait_ms": 2000 } })).await;
    let llm = ScriptedLlm::new(|req, n| {
        let all = render(&req.messages);
        match n {
            0..=3 => {
                assert!(!all.contains("<<budget>>"), "{n}: {all}");
                assert!(tool_names(req).contains(&"shell".to_string()));
                shell(&format!("c{n}"), &format!("echo step{n}"), None)
            }
            4 => {
                let input = new_inputs(req);
                assert!(input.contains("<<budget>> 1 of 5 tool iterations left in this Turn"), "{input}");
                assert!(input.contains("`report` (is_end: true)"), "{input}");
                shell("c4", "echo step4", None)
            }
            5 => {
                assert_eq!(tool_names(req), vec!["report".to_string()]);
                let input = new_inputs(req);
                assert!(
                    input.contains("<<budget>> The tool budget of this Turn (5 iterations) is used up: only report remain"),
                    "{input}"
                );
                assert!(input.contains("A progress report (is_end false) is not accepted now"), "{input}");
                text("All five steps are done.")
            }
            6 => {
                assert!(new_inputs(req).contains("<runner_notice>"), "{}", new_inputs(req));
                assert_eq!(tool_names(req), vec!["report".to_string()]);
                assert_eq!(all.matches("<<budget>>").count(), 2, "warned once, told once it is used up: {all}");
                report_end("did five steps")
            }
            _ => panic!("unexpected inference {n}"),
        }
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Succeeded));
    assert_eq!(llm.count(), 7);
    // The line is the model's view only: not a worklog entry.
    assert!(read_worklog(&sd).iter().all(|e| match &e.body {
        WorklogBody::UserMessage { content, .. } => !content.contains("<<budget>>"),
        _ => true,
    }));
    let (meta, snap) = host_meta(&sd);
    assert!(meta.budget_warned);
    assert_eq!(snap.request.tool_policy.wrap_up_tools, vec!["report".to_string()]);
    assert_eq!(
        (snap.state.tool_iterations_left, snap.state.wrap_up_rounds_used),
        (0, 1)
    );
}

// Out of tool iterations, a progress report is refused (it would use up a
// wrap-up round and end nothing); the final report that follows ends the
// session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_progress_report_in_wrap_up_mode_is_refused() {
    let s = setup();
    set_work_budget(&s, "max_tool_iterations = 1");
    let sd = create_with(&s, "one step", json!({ "runtime": { "task_wait_ms": 2000 } })).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c0", "echo one", None),
        1 => {
            assert_eq!(tool_names(req), vec!["report".to_string()]);
            tool_call("p1", "report", json!({ "report": "continuing" }))
        }
        2 => {
            let r = has_tool_result(req, "p1").unwrap();
            assert!(r.contains("a progress report (is_end false) ends nothing"), "{r}");
            report_end("did one step")
        }
        _ => panic!("unexpected inference {n}: {}", new_inputs(req)),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Succeeded), "{:?}", st.last_error);
    assert_eq!(llm.count(), 3);
    let (_, snap) = host_meta(&sd);
    assert_eq!(snap.state.wrap_up_rounds_used, 2);
}

// A4. In wrap-up mode another tool still exhausts the budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_tool_in_wrap_up_mode_exhausts_the_budget() {
    let s = setup();
    set_work_budget(&s, "max_tool_iterations = 1");
    let sd = create(&s, "one step", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c0", "echo one", None),
        1 => {
            assert_eq!(tool_names(req), vec!["report".to_string()]);
            shell("c1", "echo two", None)
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Failed));
    assert_eq!(last_error_kind(&sd).as_deref(), Some("budget_exhausted"));
    assert_eq!(st.last_error.as_ref().unwrap()["message"], "ToolIterations");
    assert!(wrap_ups(&sd).is_empty(), "tool iterations get no second wrap-up");
}

// A6. The wallclock measures one stretch of running: a session that lives
// far longer than `timeout`, Turn by Turn, never reaches it — in one drive,
// or across a host restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_between_turns_is_not_charged_to_the_wallclock() {
    let s = setup();
    let sd = create_with(&s, "two long steps", json!({ "timeout": 2 })).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 1.5; echo first", None),
        1 => text("The first step is running."),
        2 => {
            assert!(new_inputs(req).contains("first"), "{}", new_inputs(req));
            shell("c2", "sleep 1.5; echo second", None)
        }
        3 => text("The second step is running."),
        4 => {
            assert!(new_inputs(req).contains("second"), "{}", new_inputs(req));
            assert!(!render(&req.messages).contains("<<budget>>"));
            report_end("both steps done")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let started = std::time::Instant::now();
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    assert!(started.elapsed() > Duration::from_secs(3));
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Succeeded));
    assert_eq!(sd.state().unwrap().turns_completed, 3);
    assert!(wrap_ups(&sd).is_empty());
    let (_, snap) = host_meta(&sd);
    assert_eq!(snap.request.budget.max_wallclock_ms, Some(2000));

    // A restart: the run is resumed from its snapshot by another drive.
    let sd = create_with(&s, "one long step", json!({ "timeout": 2 })).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 1; echo done", None),
        1 => text("Running."),
        2 => {
            assert!(new_inputs(req).contains("done"), "{}", new_inputs(req));
            report_end("done")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive(&sd, &deps(&s, llm.clone()), StopWhen::Idle).await;
    assert!(matches!(r, DriveResult::Idle { .. }), "{r:?}");
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let r = drive(&sd, &deps(&s, llm.clone()), StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Succeeded));
    assert!(wrap_ups(&sd).is_empty());
}

// A7 (inference check). One stretch past the wallclock: the run is not
// failed but wraps up — its clock restarts, only `report` is offered, and
// a `<<budget>>` line asks for the end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_out_of_time_wraps_up_with_its_report() {
    let s = setup();
    let sd = create_with(&s, "think long", json!({ "timeout": 2 })).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => text("I think it is done."),
        1 => {
            let input = new_inputs(req);
            assert!(input.contains("<runner_notice>"), "{input}");
            assert!(input.contains("<<budget>> This run has used its time budget"), "{input}");
            assert_eq!(tool_names(req), vec!["report".to_string()]);
            report_end("thought it through")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let d = slow_deps(&s, &llm, vec![(0, Duration::from_millis(2500))]);
    let r = drive(&sd, &d, StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Succeeded));
    assert_eq!(llm.count(), 2);
    let wraps = wrap_ups(&sd);
    assert_eq!(wraps.len(), 1, "{wraps:?}");
    assert_eq!(wraps[0]["which"], "wallclock");
    assert_eq!(wraps[0]["turn"], 1);
    let (meta, snap) = host_meta(&sd);
    assert_eq!(meta.budget_wrap_up_turn, 1);
    assert_eq!(snap.state.tool_iterations_left, 0);
    // The line is not a worklog message; the control entry is.
    assert!(read_worklog(&sd).iter().all(|e| match &e.body {
        WorklogBody::UserMessage { content, .. } => !content.contains("<<budget>>"),
        _ => true,
    }));
}

// A7 (tool deadline). A command still running at the deadline is
// cancelled in the middle of its batch (the call is paired as cancelled)
// and the run wraps up the same way, with the clock restarted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_past_the_deadline_wraps_up_the_run() {
    let s = setup();
    let sd = create_with(
        &s,
        "a long command",
        json!({ "timeout": 2, "runtime": { "task_wait_ms": 20000 } }),
    )
    .await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c1", "sleep 3; echo late", None),
        1 => {
            let r = has_tool_result(req, "c1").unwrap();
            assert!(r.contains("Deadline") || r.contains("cancelled"), "{r}");
            let input = new_inputs(req);
            assert!(input.contains("<<budget>> This run has used its time budget"), "{input}");
            assert_eq!(tool_names(req), vec!["report".to_string()]);
            tool_call("rep", "report", json!({
                "report": "the command did not finish within the time budget", "outcome": "failed", "is_end": true
            }))
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Failed));
    assert_eq!(llm.count(), 2);
    let wraps = wrap_ups(&sd);
    assert_eq!(wraps.len(), 1, "{wraps:?}");
    assert_eq!(wraps[0]["which"], "wallclock");
}

// A7. In the wrap-up another tool still fails the session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_tool_in_the_time_wrap_up_fails_the_session() {
    let s = setup();
    let sd = create_with(&s, "think long", json!({ "timeout": 2 })).await;
    let llm = ScriptedLlm::new(|_, n| match n {
        0 => text("I think it is done."),
        1 => shell("c1", "echo more", None),
        _ => panic!("unexpected inference {n}"),
    });
    let d = slow_deps(&s, &llm, vec![(0, Duration::from_millis(2500))]);
    let r = drive(&sd, &d, StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Failed));
    assert_eq!(last_error_kind(&sd).as_deref(), Some("budget_exhausted"));
    assert_eq!(wrap_ups(&sd).len(), 1);
}

// A7 (total tokens). `[budget] max_total_tokens` used up: the same wrap-up,
// with room for its inferences.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_out_of_tokens_wraps_up_with_its_report() {
    let s = setup();
    // Every scripted inference counts 15 tokens.
    set_work_budget(&s, "max_tool_iterations = 100\nmax_total_tokens = 40");
    let sd = create(&s, "count tokens", 0).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => shell("c0", "echo a", None),
        1 => shell("c1", "echo b", None),
        // 45 tokens: this response is over the cap and not used.
        2 => shell("c2", "echo c", None),
        3 => {
            let input = new_inputs(req);
            assert!(input.contains("<<budget>> This run has used its token budget (45 tokens)"), "{input}");
            assert_eq!(tool_names(req), vec!["report".to_string()]);
            assert!(has_tool_result(req, "c2").is_none());
            report_end("counted")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive_to_end(&s, &llm, &sd).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Succeeded));
    let wraps = wrap_ups(&sd);
    assert_eq!(wraps.len(), 1, "{wraps:?}");
    assert_eq!(wraps[0]["which"], "tokens");
    let (_, snap) = host_meta(&sd);
    assert!(snap.request.budget.max_total_tokens.unwrap() > 60);
}

// A7. A sub context out of time returns its failure to the caller: no
// wrap-up there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_context_out_of_time_returns_its_failure() {
    let s = setup();
    let mut spec = work_spec("delegate");
    spec.prompt.llm_context = json!({
        "tools": { "enabled": true, "tools": [ { "groupname": "bash" }, { "name": "call_behavior" } ] }
    });
    spec.extensions.insert(
        "opendan".into(),
        json!({ "behaviors": { "do": {
            "mode": "create_sub_context",
            "llm_context": { "tools": { "enabled": true }, "timeout": 1 }
        } } }),
    );
    let sd = s.env.create_work(spec).await;
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => tool_call("d1", "call_behavior", json!({ "behavior": "do", "task": "slow work" })),
        // The sub context: its first inference outlasts its wallclock.
        1 => shell("c1", "echo child", None),
        2 => {
            // The failure is the call's result.
            let r = has_tool_result(req, "d1").unwrap();
            assert!(r.starts_with("status: failed") && r.contains("ran out of budget (Wallclock)"), "{r}");
            text("the sub context failed")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let d = slow_deps(&s, &llm, vec![(1, Duration::from_millis(1500))]);
    let r = drive(&sd, &d, StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert!(wrap_ups(&sd).is_empty());
    assert_eq!(llm.count(), 3);
}

// ---------------------------------------------------------------------
// The inbox of a conversation's work (chat route TODO §3, D6)
// ---------------------------------------------------------------------

async fn conversation(s: &Setup) -> SessionDir {
    let mut spec = SessionTemplate::load("ui", None).unwrap().spec("chat");
    spec.prompt.llm_context = json!({
        "tools": { "enabled": true },
        "runtime": { "task_wait_ms": 8000 }
    });
    spec.outbound = Some(OutboundBinding {
        to: "did:bns:bob".into(),
        to_session: None,
        kind: "chat".into(),
    });
    s.env.create_work(spec).await
}

/// A `work_simple` of `parent` that reads messages while it works.
async fn inbox_work(s: &Setup, parent: &SessionDir) -> SessionDir {
    let agent = s.env.agent();
    libopendan::api::create_sub_session(
        agent.as_ref(),
        APP,
        parent.sid(),
        libopendan::api::SubSessionSpec {
            objective: "paint the door".into(),
            msgs: vec!["start with the front door".into()],
            behavior: Some("work_simple".into()),
            workspace: libopendan::api::SubWorkspace::None,
            reads_messages: true,
            key: Some("k".into()),
            ..Default::default()
        },
        s.env.channels().as_ref(),
    )
    .await
    .unwrap()
}

fn outcome_kinds(sd: &SessionDir) -> Vec<String> {
    read_worklog(sd)
        .into_iter()
        .filter_map(|e| match e.body {
            WorklogBody::Outcome { kind, .. } => Some(kind),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_addition_is_read_before_the_next_inference() {
    let s = setup();
    let sd = inbox_work(&s, &conversation(&s).await).await;
    let cfg = sd.config().unwrap();
    assert!(cfg.session.policy.reads_messages && cfg.channels.kmsg().is_some());
    let (queue_dir, queue) = (s.env.queue_dir.clone(), queue_of(&sd));
    let llm = ScriptedLlm::new(move |req, n| match n {
        0 => {
            assert!(last_user_text(req).contains("start with the front door"));
            post_blocking(&queue_dir, &queue, msg("use blue paint"));
            shell("c1", "echo one", None)
        }
        1 => {
            // The same run and Turn: the result, then the addition.
            assert!(has_tool_result(req, "c1").unwrap().contains("one"));
            let input = new_inputs(req);
            assert!(input.contains("use blue paint") && input.contains("the newest requirement holds"), "{input}");
            shell("c2", "echo two", None)
        }
        2 => {
            assert!(!new_inputs(req).contains("use blue paint"), "read once");
            report_end("painted it blue, as added")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive(&sd, &deps(&s, llm.clone()), StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Succeeded));
    assert_eq!((st.turn_seq, llm.count()), (1, 3));
    assert_eq!(outcome_kinds(&sd), ["message", "done"]);
    // It is over: an addition is refused, not swallowed.
    let late = s.env.agent().sessions().post_input(sd.sid(), &msg("and the back door")).await;
    assert!(matches!(late, Err(libopendan::OpenDanError::SessionFinished(_))), "{late:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_report_waits_for_an_unread_addition() {
    let s = setup();
    let sd = inbox_work(&s, &conversation(&s).await).await;
    let (queue_dir, queue) = (s.env.queue_dir.clone(), queue_of(&sd));
    let llm = ScriptedLlm::new(move |req, n| match n {
        0 => {
            post_blocking(&queue_dir, &queue, msg("use blue paint"));
            report_end("painted it white")
        }
        1 => {
            assert!(has_tool_result(req, "rep").unwrap().contains("a message for you arrived"));
            assert!(new_inputs(req).contains("use blue paint"));
            tool_call("rep2", "report", json!({ "report": "painted it blue", "outcome": "succeeded", "is_end": true }))
        }
        _ => panic!("unexpected inference {n}"),
    });
    let r = drive(&sd, &deps(&s, llm.clone()), StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    assert_eq!(sd.state().unwrap().final_report.unwrap().report, "painted it blue");
}

/// The host keeps an artifact — and a message arrives meanwhile, after the
/// final report was checked.
struct PostingStore {
    queue_dir: PathBuf,
    queue: String,
    posted: Mutex<bool>,
}

#[async_trait]
impl libopendan::runner::ObjectStore for PostingStore {
    async fn put_file(&self, _path: &Path, _name: &str) -> Result<libopendan::runner::StoredObject, String> {
        if !std::mem::replace(&mut *self.posted.lock().unwrap(), true) {
            post_blocking(&self.queue_dir, &self.queue, msg("use blue paint"));
        }
        Err("no store".into())
    }

    async fn retain_url(&self, url: &str) -> Result<libopendan::runner::StoredObject, String> {
        let _ = self.put_file(Path::new(""), "").await;
        Ok(libopendan::runner::StoredObject {
            obj_id: ndn_lib::ObjId::new("cyfile:12345678901234567890123456789012").unwrap(),
            url: Some(url.to_string()),
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_addition_that_comes_with_the_end_keeps_the_work_open() {
    let s = setup();
    let sd = inbox_work(&s, &conversation(&s).await).await;
    let store = Arc::new(PostingStore {
        queue_dir: s.env.queue_dir.clone(),
        queue: queue_of(&sd),
        posted: Mutex::new(false),
    });
    let report = |id: &str, t: &str| {
        tool_call(
            id,
            "report",
            json!({ "report": t, "outcome": "succeeded", "is_end": true, "artifacts": ["obj://bucket/user/x/y/artifacts/a"] }),
        )
    };
    let llm = ScriptedLlm::new(move |req, n| match n {
        0 => report("rep", "painted it white"),
        1 => {
            assert!(has_tool_result(req, "rep").unwrap().contains("accepted"));
            let input = new_inputs(req);
            assert!(input.contains("use blue paint") && input.contains("report again"), "{input}");
            report("rep2", "painted it blue")
        }
        _ => panic!("unexpected inference {n}"),
    });
    let mut d = deps(&s, llm.clone());
    d.objects = Some(store);
    let r = drive(&sd, &d, StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!(st.final_report.unwrap().report, "painted it blue");
    assert_eq!(llm.count(), 2);
    assert_eq!(outcome_kinds(&sd), ["message", "done"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_conversations_simple_work_gets_the_inbox() {
    let s = setup();
    let ui = conversation(&s).await;
    post_blocking(&s.env.queue_dir, &queue_of(&ui), msg("do it"));
    let create = |id: &str, more: &str| {
        shell(id, &format!("agent-session create-worksession --title t --objective 'o {id}' {more}"), None)
    };
    let llm = ScriptedLlm::new(move |_, n| match n {
        0 => create("c1", "--behavior work_simple"),
        1 => create("c2", "--behavior explore"),
        2 => text("started"),
        _ => panic!("unexpected inference {n}"),
    });
    drive(&ui, &deps(&s, llm.clone()), StopWhen::TurnClosed).await;
    let mut inbox: Vec<(String, bool, bool)> = Vec::new();
    for e in s.env.agent().sessions().children_of(&[ui.sid().to_string()]).await.unwrap() {
        let cfg = SessionDir::open(&e.location).unwrap().config().unwrap();
        inbox.push((e.objective.clone(), cfg.session.policy.reads_messages, cfg.session.input_policy != InputPolicy::None));
    }
    inbox.sort();
    assert_eq!(
        inbox,
        [("o c1".to_string(), true, true), ("o c2".to_string(), false, false)]
    );
}
