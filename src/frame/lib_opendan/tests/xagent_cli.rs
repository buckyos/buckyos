//! Process level acceptance of the `xagent` executable (xAgent §8, §10):
//! exit codes, readable lists or JSON on stdout, state on disk. The LLM is an
//! OpenAI compatible mock served by the test.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libopendan::protocol::*;
use libopendan::SessionDir;
use serde_json::{json, Value};

const AGENT: &str = "did:bns:jarvis.alice";
const WHO: &str = "app:xagent-test@alice";

/// An OpenAI compatible chat completion endpoint: `script(request, n)`
/// returns the assistant message, or an HTTP status to fail with.
struct MockLlm {
    port: u16,
    calls: Arc<AtomicUsize>,
}

impl MockLlm {
    fn start(script: impl Fn(&Value, usize) -> Result<Value, u16> + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let script = Arc::new(script);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let script = script.clone();
                let counter = counter.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut len = 0usize;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        let l = line.trim().to_ascii_lowercase();
                        if l.is_empty() {
                            break;
                        }
                        if let Some(v) = l.strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut body = vec![0u8; len];
                    if reader.read_exact(&mut body).is_err() {
                        return;
                    }
                    let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let n = counter.fetch_add(1, Ordering::SeqCst);
                    let (status, payload) = match script(&request, n) {
                        Ok(message) => (
                            200,
                            json!({
                                "id": format!("mock-{n}"), "object": "chat.completion", "model": "mock",
                                "choices": [{ "index": 0, "message": message, "finish_reason": "stop" }],
                                "usage": { "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 }
                            }),
                        ),
                        Err(code) => (code, json!({ "error": { "message": "mock failure", "type": "server_error" } })),
                    };
                    let text = payload.to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                        text.len()
                    );
                });
            }
        });
        Self { port, calls }
    }

    fn count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn llm_context(&self, extra: Value) -> String {
        let mut v = json!({
            "provider": { "type": "openai", "base_url": format!("http://127.0.0.1:{}/v1", self.port) },
            "model": "mock",
            "tools": { "enabled": true },
        });
        for (k, val) in extra.as_object().cloned().unwrap_or_default() {
            v[k] = val;
        }
        v.to_string()
    }
}

fn say(text: &str) -> Result<Value, u16> {
    Ok(json!({ "role": "assistant", "content": text }))
}

/// The final report that ends a work session.
fn end_report(id: &str, report: &str) -> Result<Value, u16> {
    call_report(id, json!({ "report": report, "outcome": "succeeded", "is_end": true }))
}

fn call_shell(id: &str, command: &str) -> Result<Value, u16> {
    Ok(json!({ "role": "assistant", "content": null, "tool_calls": [{
        "id": id, "type": "function",
        "function": { "name": "shell", "arguments": json!({ "command": command }).to_string() }
    }]}))
}

fn text_of(m: &Value) -> String {
    match &m["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn messages(req: &Value) -> Vec<Value> {
    req["messages"].as_array().cloned().unwrap_or_default()
}

fn system_of(req: &Value) -> String {
    messages(req)
        .iter()
        .filter(|m| m["role"] == "system")
        .map(text_of)
        .collect::<Vec<_>>()
        .join("\n")
}

fn last_user(req: &Value) -> String {
    messages(req)
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default()
}

fn tool_result(req: &Value, call_id: &str) -> Option<String> {
    messages(req)
        .iter()
        .find(|m| m["role"] == "tool" && m["tool_call_id"] == call_id)
        .map(text_of)
}

struct Cli {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Cli {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["agent_root", "sessions", "kmsg"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        Self { _tmp: tmp, root }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_xagent"));
        c.args(args)
            .env("OPENDAN_AGENT_ROOT", self.root.join("agent_root"))
            .env("OPENDAN_AGENT_DID", AGENT)
            .env("LIBOPENDAN_QUEUE_DIR", self.root.join("kmsg"))
            .env("LIBOPENDAN_WHO", WHO)
            .env("OPENAI_API_KEY", "test")
            .env_remove("OPENDAN_SESSION_ID")
            .env_remove("LIBOPENDAN_FAULT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn run(&self, args: &[&str]) -> (i32, Value, String) {
        let out = self.command(args).output().unwrap();
        parse(out)
    }

    fn text(&self, args: &[&str]) -> String {
        let out = self.command(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn sessions(&self) -> String {
        self.root.join("sessions").display().to_string()
    }

    /// `new --no-run`, returning the session directory.
    fn create(&self, args: &[&str]) -> SessionDir {
        let parent = self.sessions();
        let mut all = vec!["new", "--parent", parent.as_str(), "--no-run", "--poll-ms", "50"];
        all.extend_from_slice(args);
        let (code, v, err) = self.run(&all);
        assert_eq!(code, 0, "{v} {err}");
        SessionDir::open(v["path"].as_str().unwrap()).unwrap()
    }
}

/// stdout must be exactly one JSON document (or nothing); logs go to stderr.
fn parse(out: Output) -> (i32, Value, String) {
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let v = if stdout.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("stdout is not one JSON document ({e}):\n{stdout}\n--- stderr\n{stderr}"))
    };
    (out.status.code().unwrap_or(-1), v, stderr)
}

fn worklog(sd: &SessionDir) -> Vec<WorklogEntry> {
    sd.worklog().read_all_for_audit().unwrap()
}

/// E13 / E28: the queue of the default work session takes controls only.
/// Its first input is persisted by `new --no-run`, a later `run` (another
/// process) consumes it and closes the Turn; no message can be posted to it
/// afterwards.
#[test]
fn new_no_run_then_run_a_work_session_that_takes_no_message() {
    let cli = Cli::new();
    let llm = MockLlm::start(|req, _| {
        assert!(last_user(req).contains("the note: buy milk"), "{}", last_user(req));
        // G3: a session is not worded as a one-shot task.
        assert!(system_of(req).contains("You are running inside an Agent Session"));
        assert!(!system_of(req).contains("one-shot task runner"));
        end_report("r1", "milk")
    });
    let lc = llm.llm_context(json!({}));
    let sd = cli.create(&["--objective", "summarize the note", "--llm-context", &lc, "--msg", "the note: buy milk"]);
    let cfg = sd.config().unwrap();
    assert!(cfg.channels.kmsg().is_some(), "every session has a queue for controls");
    assert_eq!(cfg.session.input_policy, InputPolicy::None);
    assert_eq!(cfg.prompt.initial_inputs.len(), 1);
    assert!(cfg.prompt.frozen.is_some(), "frozen at creation (identity; no behavior)");
    assert!(sd.binding_opt().unwrap().is_none(), "nothing is bound before the first drive");
    assert_eq!(llm.count(), 0);

    let dir = sd.path().display().to_string();
    // It takes no message on `run` or `post`; a control reaches it.
    let (code, _, err) = cli.run(&["run", &dir, "--msg", "more"]);
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("takes no messages"), "{err}");
    let (code, _, err) = cli.run(&["post", sd.sid(), "--msg", "more"]);
    assert_ne!(code, 0, "{err}");
    let (code, _, err) = cli.run(&["ctl", sd.sid(), "pause", "--reason", "hold"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = cli.run(&["ctl", sd.sid(), "resume"]);
    assert_eq!(code, 0, "{err}");

    let (code, v, err) = cli.run(&["run", &dir, "--poll-ms", "50"]);
    assert_eq!(code, 0, "{v} {err}");
    assert_eq!(v["kind"], "turn_closed");
    assert_eq!((v["turn"].as_u64(), v["status"].as_str()), (Some(1), Some("completed")));
    assert_eq!(v["answer"], "milk");
    assert_eq!(llm.count(), 1);
    let st = sd.state().unwrap();
    assert!(st.is_finished() && st.source(BOOTSTRAP_SRC).is_consumed(1));

    // By session id, finished: nothing to close, the session's result.
    let (code, v, _) = cli.run(&["run", sd.sid(), "--poll-ms", "50"]);
    assert_eq!((code, v["kind"].as_str()), (0, Some("finished")));
    // Read-only commands.
    let (code, v, _) = cli.run(&["status", sd.sid(), "--report", "--worklog", "3", "--run", "--events"]);
    assert_eq!(code, 0);
    assert_eq!(v["entry"]["status"]["run_state"], "finished");
    assert!(v["report"].as_str().unwrap().contains("milk"));
    assert_eq!(v["turn"]["completed"], 1);
    assert_eq!(v["run"]["status"], "completed");
    let (code, v, _) = cli.run(&["list"]);
    assert_eq!((code, v.as_array().map(Vec::len)), (0, Some(1)));
    let (code, _, err) = cli.run(&["xllm", sd.sid()]);
    assert_eq!(code, 2, "{err}");
    let out = cli.root.join("schema");
    let o = cli.command(&["schema", out.to_str().unwrap()]).output().unwrap();
    assert!(o.status.success());
    assert!(out.join("session_config.schema.json").is_file());
    let (code, _, _) = cli.run(&["nonsense"]);
    assert_eq!(code, 2);
    let (code, _, err) = cli.run(&["run", "work-does-not-exist"]);
    assert_eq!(code, 2, "{err}");
}

/// E6 / E9 / E15: a session whose template allows waiting. `run --msg`
/// leaves the Turn open (exit 3) when the agent asks; a posted answer is
/// consumed by the next `run` in the same Turn; control records are a
/// separate protocol; `stop` ends the session (exit 4).
#[test]
fn ui_session_waits_for_input_and_control_is_separate() {
    let cli = Cli::new();
    let llm = MockLlm::start(|req, _| {
        let u = last_user(req);
        if u.contains("blue") {
            say("<response><report><![CDATA[blue it is]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
        } else if u.contains("thanks") {
            say("<response><report><![CDATA[welcome]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
        } else {
            say("<response><next_behavior>WAIT_USER_MSG</next_behavior></response>")
        }
    });
    let lc = llm.llm_context(json!({ "loop_model": "behavior", "tools": { "enabled": true, "tools2actions": true } }));
    let sd = cli.create(&["--class", "ui", "--objective", "chat", "--llm-context", &lc]);
    assert!(sd.config().unwrap().channels.kmsg().is_some());
    let sid = sd.sid().to_string();

    // Nothing to do yet: no Turn is made up.
    let (code, v, _) = cli.run(&["run", &sid, "--poll-ms", "50"]);
    assert_eq!((code, v["kind"].as_str()), (3, Some("turn_open")), "{v}");
    assert_eq!(v["needs_input"], true, "the bootstrap Turn waits for input: {v}");

    let (code, v, err) = cli.run(&["run", &sid, "--msg", "pick a color for me", "--poll-ms", "50"]);
    assert_eq!((code, v["kind"].as_str()), (3, Some("turn_open")), "{v} {err}");
    let turn = v["turn"].as_u64().unwrap();
    assert!(sd.state().unwrap().open_turn.is_some());

    // The same delivery as a posted record, then a plain `run`.
    let (code, v, err) = cli.run(&["post", &sid, "--msg", "blue"]);
    assert_eq!(code, 0, "{v} {err}");
    let (code, v, err) = cli.run(&["run", &sid, "--poll-ms", "50"]);
    assert_eq!((code, v["kind"].as_str()), (0, Some("turn_closed")), "{v} {err}");
    assert_eq!((v["turn"].as_u64(), v["answer"].as_str()), (Some(turn), Some("blue it is")));
    let st = sd.state().unwrap();
    assert_eq!(st.turns_completed, 1);
    assert!(!st.is_finished());

    // Idle: no open Turn and nothing closed.
    let (code, v, _) = cli.run(&["run", &sid, "--poll-ms", "50"]);
    assert_eq!((code, v["kind"].as_str()), (3, Some("idle")), "{v}");

    // A logical record from a file: msg accepted, control refused.
    let rec = cli.root.join("rec.json");
    let me = "did:bns:alice";
    std::fs::write(
        &rec,
        json!({ "type": "control", "key": "c-1", "payload": { "command": "stop" } }).to_string(),
    )
    .unwrap();
    let (code, _, err) = cli.run(&["post", &sid, "--json", rec.to_str().unwrap()]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("ctl"), "{err}");
    let (code, v, err) = cli.run(&["post", &sid, "--msg", "thanks", "--from", me]);
    assert_eq!(code, 0, "{v} {err}");

    // Controls never enter the context and open no Turn.
    let (code, _, err) = cli.run(&["ctl", &sid, "activity", "--summary", "chatting", "--touch", "ws:notes.md"]);
    assert_eq!(code, 0, "{err}");
    let (code, v, err) = cli.run(&["run", &sid, "--poll-ms", "50"]);
    assert_eq!((code, v["answer"].as_str()), (0, Some("welcome")), "{v} {err}");
    let st = sd.state().unwrap();
    assert_eq!((st.turn_seq, st.turns_completed), (turn + 1, 2));
    assert_eq!(st.activity.summary, "chatting");

    // A conversation is not stopped (the control is refused); it ends when
    // it is archived.
    let before = llm.count();
    let (code, _, err) = cli.run(&["ctl", &sid, "stop"]);
    assert_eq!(code, 0, "{err}");
    let (code, v, err) = cli.run(&["run", &sid, "--poll-ms", "50"]);
    assert_eq!((code, v["kind"].as_str()), (3, Some("idle")), "{v} {err}");
    let (code, _, err) = cli.run(&["ctl", &sid, "stop", "--scope", "archive"]);
    assert_eq!(code, 0, "{err}");
    let (code, v, err) = cli.run(&["run", &sid, "--poll-ms", "50"]);
    assert_eq!(code, 4, "{v} {err}");
    assert_eq!(llm.count(), before, "a control is not an input");
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Stopped));
    assert_eq!(sd.state().unwrap().turn_seq, turn + 1, "no Turn was opened for it");
    // A late input after the end.
    let (code, _, err) = cli.run(&["post", &sid, "--msg", "anyone?"]);
    assert_eq!(code, 1, "{err}");
}

/// E21 / E5: a sub session created by the layer ② tool through `shell`
/// (`agent-session create-worksession`; there is no `--wait`). A session is
/// followed outside the loop: the reply closes the parent's Turn and keeps
/// the run, the same process drives the child, and its end opens the kept
/// run's next Turn.
#[test]
fn a_sub_session_is_created_and_followed_through_the_shell_tool() {
    let cli = Cli::new();
    let llm = MockLlm::start(|req, _| {
        if system_of(req).contains("compute the answer") {
            return end_report("c1", "forty-two");
        }
        if last_user(req).contains("forty-two") {
            return end_report("p1", "the child said forty-two");
        }
        match (tool_result(req, "w0"), tool_result(req, "w1")) {
            (None, _) => call_shell(
                "w0",
                "agent-session create-worksession --title 'The answer' --objective 'compute the answer' --msg 'be brief' --wait",
            ),
            (Some(r), None) => {
                assert!(r.contains("there is no --wait") && r.contains("comes back to you as input"), "{r}");
                call_shell(
                    "w1",
                    "agent-session create-worksession --title 'The answer' --objective 'compute the answer' --msg 'be brief'",
                )
            }
            (_, Some(r)) => {
                assert!(r.contains("\"status\": \"created\""), "{r}");
                say("waiting for the child")
            }
        }
    });
    let lc = llm.llm_context(json!({}));
    let parent = cli.sessions();
    let (code, v, err) = cli.run(&[
        "new", "--parent", &parent, "--objective", "delegate", "--llm-context", &lc, "--poll-ms", "50",
        "--max-wait", "60",
    ]);
    assert_eq!(code, 0, "{v}\n{err}");
    assert_eq!(v["kind"], "turn_closed");
    assert_eq!(v["answer"], "waiting for the child");
    assert!(v.get("children").is_none(), "{v}");
    let sd = SessionDir::open(v["path"].as_str().unwrap()).unwrap();
    // The child's end opens the parent's next Turn.
    let (code, v, err) = cli.run(&["run", sd.sid(), "--poll-ms", "50"]);
    assert_eq!(code, 0, "{v}\n{err}");
    assert_eq!((v["kind"].as_str(), v["turn"].as_u64()), (Some("turn_closed"), Some(2)), "{v}");
    assert_eq!(v["answer"], "the child said forty-two");
    assert!(sd
        .runtime_bin_dir()
        .join(libopendan::runtime::bin_overlay::entry_name("agent-session"))
        .is_file());

    let (code, list, _) = cli.run(&["sessions", "--json", "--children", "--of", sd.sid()]);
    assert_eq!(code, 0);
    let children = list.as_array().unwrap();
    assert_eq!(children.len(), 1, "{list}");
    assert_eq!(children[0]["run_state"], "finished");
    let child = children[0]["session_id"].as_str().unwrap();
    assert_eq!(children[0]["parent"], sd.sid());
    assert!(children[0].get("needs_input").is_some());
    assert!(children[0].get("pending_decision").is_some());
    let text = cli.text(&["sessions", "--children", "--of", sd.sid()]);
    assert!(text.starts_with("Sessions (1):\n"), "{text}");
    assert!(text.contains(child) && text.contains("finished") && text.contains("compute the answer"), "{text}");
    let text = cli.text(&["sessions", "--children", "--active", "--of", sd.sid()]);
    assert!(text.starts_with("Sessions (0):\n") && text.contains("(none)"), "{text}");
    let (code, active, err) = cli.run(&["sessions", "--json", "--active", "--children", "--of", sd.sid()]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(active, json!([]));
    // What ended lately, bounded; only this session's children.
    let (code, ended, err) = cli.run(&["sessions", "--json", "--children", "--finished", "5", "--of", sd.sid()]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(ended.as_array().unwrap().len(), 1, "{ended}");
    assert_eq!(ended[0]["session_id"], children[0]["session_id"]);
    assert!(ended[0]["ended_at_ms"].as_u64().unwrap() > 0);
    let text = cli.text(&["sessions", "--children", "--finished", "5", "--of", sd.sid()]);
    assert!(text.contains("  Ended: 20"), "{text}");
    for bad in [&["--finished", "21"][..], &["--finished", "0"], &["--finished", "5", "--active"]] {
        let mut args = vec!["sessions", "--json", "--children", "--of", sd.sid()];
        args.extend_from_slice(bad);
        assert_ne!(cli.run(&args).0, 0, "{bad:?}");
    }
    let (_, st, _) = cli.run(&["status", child, "--report"]);
    assert_eq!(st["entry"]["title"], "The answer");
    let origin = &st["entry"]["origin"];
    assert_eq!(origin["parent_session"], sd.sid());
    assert_eq!(origin["report"], "final");
    assert!(origin["created_by_call"].as_str().unwrap().ends_with("/w1"), "{origin}");
    assert!(st["report"].as_str().unwrap().contains("forty-two"));
    // One call, one result; the end came as one input event.
    let results: Vec<_> = worklog(&sd)
        .into_iter()
        .filter(|e| matches!(&e.body, WorklogBody::ActionResult { call_id, .. } if call_id == "w1"))
        .collect();
    assert_eq!(results.len(), 1);
    assert!(sd.state().unwrap().is_finished());
    assert_eq!(llm.count(), 5);
}

/// E1: a run stopped by xagent is finished by xllm from the run directory
/// alone; xagent then commits its end exactly once.
#[test]
fn xllm_takes_over_the_live_run_and_xagent_commits_its_end() {
    use agent_tool::xllm::{ResumeLimits, ResumeStart, RunStore, XllmDeps, XllmRun};
    let cli = Cli::new();
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let f2 = fail.clone();
    let llm = MockLlm::start(move |req, _| {
        if f2.load(Ordering::SeqCst) {
            return Err(503);
        }
        assert!(last_user(req).contains("the note"), "{}", last_user(req));
        say("taken over")
    });
    let lc = llm.llm_context(json!({}));
    let sd = cli.create(&["--objective", "summarize", "--llm-context", &lc, "--msg", "the note"]);
    let sid = sd.sid().to_string();
    // The provider is down: the run is kept, the Turn stays open.
    let (code, v, err) = cli.run(&["run", &sid, "--until", "outcomes:1", "--poll-ms", "50"]);
    assert_eq!(code, 1, "{v} {err}");
    assert_eq!(v["kind"], "error");
    let st = sd.state().unwrap();
    let run_id = st.live_run.as_ref().expect("the run is kept").run_id.clone();
    assert!(st.open_turn.is_some());

    let (code, v, _) = cli.run(&["xllm", &sid]);
    assert_eq!(code, 0);
    assert_eq!(v["run_id"], run_id.as_str());
    assert_eq!(v["blockers"], json!([]));
    let command = v["command"].as_str().unwrap();
    assert!(
        command.contains("xllm --resume --run") && command.contains(&run_id)
            && command.contains(&Path::new(".opendan_agent_session").join("runs").display().to_string()),
        "{command}"
    );

    // xllm continues it from the run directory: no session template, no
    // frozen behavior, no receipt is needed.
    fail.store(false, Ordering::SeqCst);
    let before_system = {
        let (_, snap) = sd.runs().load_checked(&run_id).unwrap();
        serde_json::to_string(&snap.unwrap().request.input[0]).unwrap()
    };
    std::env::set_var("OPENAI_API_KEY", "test");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let store = RunStore::disk(sd.runs_dir());
        let started = XllmRun::resume(&store, Some(&run_id), None, ResumeLimits::default(), XllmDeps::default())
            .await
            .unwrap();
        let ResumeStart::Run(mut run) = started else {
            panic!("the run must be resumable")
        };
        let _ = run.execute().await;
    });
    let (record, snap) = sd.runs().load_checked(&run_id).unwrap();
    assert!(record.status.is_terminal(), "{:?}", record.status);
    assert_eq!(
        serde_json::to_string(&snap.unwrap().request.input[0]).unwrap(),
        before_system,
        "the system section was not re-assembled"
    );
    assert!(sd.state().unwrap().live_run.is_some(), "the session has not committed it yet");

    // A work session ends only with an explicit final report, which a run
    // taken over by xllm cannot submit: its plain end fails the session —
    // committed once, like any end.
    let (code, v, err) = cli.run(&["run", &sid, "--poll-ms", "50"]);
    assert_eq!(code, 1, "{v} {err}");
    assert_eq!(
        (v["kind"].as_str(), v["status"].as_str(), v["answer"].as_str()),
        (Some("turn_closed"), Some("failed"), Some("taken over")),
        "{v}"
    );
    let st = sd.state().unwrap();
    assert_eq!(st.last_error.as_ref().unwrap()["kind"], "missing_end_report");
    assert_eq!((st.turn_seq, st.turns_completed), (1, 0));
    let wl = worklog(&sd);
    assert_eq!(wl.iter().filter(|e| e.body.kind() == "turn_started").count(), 1);
    assert_eq!(wl.iter().filter(|e| e.body.kind() == "turn_ended").count(), 1);
    for (i, e) in wl.iter().enumerate() {
        assert_eq!(e.seq, i as u64 + 1);
    }
}

fn wait_for(what: &str, max: Duration, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < max, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// E8 / E28: one driver per session (exit 5 for the second), and SIGINT of
/// the driving process stops the session through the normal stop path
/// (exit 4) although it has no queue.
#[cfg(unix)]
#[test]
fn a_second_driver_is_busy_and_sigint_stops_the_session() {
    let cli = Cli::new();
    let llm = MockLlm::start(|_, _| call_shell("c1", "echo started > started.txt; sleep 60"));
    let lc = llm.llm_context(json!({}));
    let sd = cli.create(&["--objective", "long command", "--llm-context", &lc]);
    let dir = sd.path().display().to_string();
    let child = cli.command(&["run", &dir, "--poll-ms", "50"]).spawn().unwrap();
    wait_for("the tool to start", Duration::from_secs(60), || sd.path().join("started.txt").exists());

    let (code, v, _) = cli.run(&["run", &dir, "--poll-ms", "50"]);
    assert_eq!((code, v["kind"].as_str()), (5, Some("busy")), "{v}");

    unsafe {
        libc::kill(child.id() as i32, libc::SIGINT);
    }
    let started = Instant::now();
    let (code, v, err) = parse(child.wait_with_output().unwrap());
    assert!(started.elapsed() < Duration::from_secs(30), "the sleep was interrupted");
    assert_eq!(code, 4, "{v} {err}");
    assert_eq!((v["kind"].as_str(), v["status"].as_str()), (Some("turn_closed"), Some("stopped")), "{v}");
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Stopped));
    assert!(st.live_run.is_none());
}

/// E9 / E27: resident hosting. A message posted while `serve` runs is
/// handled without restarting anything; the host keeps the session while it
/// waits; archiving the conversation (`stop --scope archive`; a plain stop
/// is refused by a conversation) ends the session and with it the serving
/// loop.
#[test]
fn serve_handles_posted_input_until_the_session_is_stopped() {
    let cli = Cli::new();
    let llm = MockLlm::start(|req, _| {
        let u = last_user(req);
        if u.contains("ping") {
            say("<response><report><![CDATA[pong]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
        } else {
            say("<response><next_behavior>WAIT_USER_MSG</next_behavior></response>")
        }
    });
    let lc = llm.llm_context(json!({ "loop_model": "behavior", "tools": { "enabled": true, "tools2actions": true } }));
    let sd = cli.create(&["--class", "ui", "--objective", "serve me", "--llm-context", &lc]);
    let sid = sd.sid().to_string();
    let child = cli.command(&["serve", &sid, "--poll-ms", "50"]).spawn().unwrap();
    wait_for("the bootstrap Turn", Duration::from_secs(60), || {
        sd.state().is_ok_and(|s| s.bootstrap_done && s.run_state == RunState::Waiting)
    });
    // Driven by the resident host: a second driver is refused only while a
    // drive is in progress; posting is always possible.
    let (code, v, err) = cli.run(&["post", &sid, "--msg", "ping"]);
    assert_eq!(code, 0, "{v} {err}");
    wait_for("the posted message to be answered", Duration::from_secs(60), || {
        sd.state().is_ok_and(|s| s.turns_completed == 1)
    });
    assert!(sd.state().unwrap().open_turn.is_none());
    let (code, _, err) = cli.run(&["ctl", &sid, "stop", "--scope", "archive"]);
    assert_eq!(code, 0, "{err}");
    let (code, v, err) = parse(child.wait_with_output().unwrap());
    assert_eq!(code, 4, "{v} {err}");
    assert_eq!(v[0]["kind"], "finished");
    assert_eq!(v[0]["session_id"], sid.as_str());
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Stopped));
}

fn _unused(_: &Path) {}

#[test]
fn workspace_commands_preserve_identity_and_create_fixed_session_bindings() {
    let cli = Cli::new();
    let directory = cli.root.join("project");
    let path = directory.to_str().unwrap();
    let args = [
        "workspace",
        "create",
        "--directory",
        path,
        "--name",
        "Project",
        "--key",
        "project-1",
    ];
    let (code, created, err) = cli.run(&args);
    assert_eq!(code, 0, "{err}");
    let id = created["workspace_id"].as_str().unwrap();
    let (code, retry, err) = cli.run(&args);
    assert_eq!(code, 0, "{err}");
    assert_eq!(retry["workspace_id"], id);
    let text = cli.text(&["workspace", "list", "--active", "--text", "Project", "--runtime", "container"]);
    assert!(text.starts_with("Workspaces (1):\n"), "{text}");
    assert!(text.contains(id) && text.contains("Project") && text.contains(path), "{text}");
    let (code, listed, err) = cli.run(&[
        "workspace", "list", "--json", "--active", "--text", "Project", "--runtime", "container",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(listed, json!([created]));
    let text = cli.text(&["workspace", "list", "--text", "unmatched-name"]);
    assert!(text.starts_with("Workspaces (0):\n") && text.contains("(none)"), "{text}");
    let sd = cli.create(&["--objective", "work in project", "--workspace", id]);
    let cfg = sd.config().unwrap();
    assert_eq!(cfg.workspace.as_ref().unwrap().workspace_id, id);
    assert_eq!(
        cfg.workspace_binding.as_ref().unwrap().location.directory,
        std::fs::canonicalize(&directory).unwrap()
    );
    std::fs::write(directory.join("result.txt"), "retained").unwrap();
    let (code, _, err) = cli.run(&["workspace", "set-runtime", "container", "unavailable"]);
    assert_eq!(code, 0, "{err}");
    let (code, listed, err) = cli.run(&["workspace", "list", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["availability"], "runtime_unavailable");
    assert_eq!(
        sd.config().unwrap().workspace_binding,
        cfg.workspace_binding
    );
    assert_eq!(
        std::fs::read_to_string(directory.join("result.txt")).unwrap(),
        "retained"
    );
}

/// The commands are `sh` words; a PowerShell target's quoting is `a_powershell_target_calls_the_command_with_its_words_quoted`.
#[cfg(unix)]
#[test]
fn run_keeps_the_words_of_a_command_apart() {
    use libopendan::state::{AgentStateClient, FsAgentStateClient};
    let cli = Cli::new();
    let state = FsAgentStateClient::open(cli.root.join("agent_root"), AGENT, None, None).unwrap();
    let builtin = builtin_runtimes(&Default::default(), AGENT, &PrivateRuntimeInfo::default());
    tokio::runtime::Runtime::new().unwrap().block_on(state.runtimes().ensure_builtin(&builtin, WHO)).unwrap();
    let directory = cli.root.join("project");
    let (code, created, err) = cli.run(&[
        "workspace", "create", "--directory", directory.to_str().unwrap(), "--name", "Project", "--key", "project-1",
    ]);
    assert_eq!(code, 0, "{err}");
    let sd = cli.create(&["--objective", "work in project", "--workspace", created["workspace_id"].as_str().unwrap()]);
    let run = |words: &[&str]| {
        let mut args = vec!["run", "--runtime", "workspace", "--"];
        args.extend_from_slice(words);
        parse(cli.command(&args).env("OPENDAN_SESSION_ID", sd.sid()).output().unwrap())
    };

    // Several words are a command and its arguments.
    let (code, op, err) = run(&["sh", "-c", "printf '[%s]' \"$0\"; echo second", "it's a $word"]);
    assert_eq!(code, 0, "{op} {err}");
    assert_eq!(op["stdout"], "[it's a $word]second\n");
    let (_, op, _) = run(&["printf", "[%s]", "a b", ""]);
    assert_eq!(op["stdout"], "[a b][]");

    // One word is a command line of that shell.
    let (code, op, err) = run(&["echo first | tr a-z A-Z; echo second"]);
    assert_eq!(code, 0, "{op} {err}");
    assert_eq!(op["stdout"], "FIRST\nsecond\n");

    let (code, _, err) = run(&[" "]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn workspace_import_and_unregister_never_delete_project_files() {
    let cli = Cli::new();
    let directory = cli.root.join("existing");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("README.md"), "user content").unwrap();
    let path = directory.to_str().unwrap();
    let (code, record, err) = cli.run(&[
        "workspace",
        "import",
        "--directory",
        path,
        "--name",
        "Existing",
        "--key",
        "import-1",
    ]);
    assert_eq!(code, 0, "{err}");
    let id = record["workspace_id"].as_str().unwrap();
    let rev = record["revision"].to_string();
    let (code, _, _) = cli.run(&["workspace", "unregister", id, "--expected-revision", "0"]);
    assert_ne!(code, 0);
    let (code, _, err) = cli.run(&["workspace", "unregister", id, "--expected-revision", &rev]);
    assert_eq!(code, 0, "{err}");
    let (code, list, err) = cli.run(&["workspace", "list", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert!(list.as_array().unwrap().is_empty());
    let text = cli.text(&["workspace", "list"]);
    assert!(text.starts_with("Workspaces (0):\n") && text.contains("(none)"), "{text}");
    assert!(directory.join(WORKSPACE_METADATA_FILE).is_file());
    assert_eq!(
        std::fs::read_to_string(directory.join("README.md")).unwrap(),
        "user content"
    );
}

#[test]
fn runtime_lists_are_readable_and_json_preserves_records_and_filters() {
    let cli = Cli::new();
    for (args, title) in [
        (vec!["workspace", "list"], "Workspaces"),
        (vec!["runtime", "list"], "Runtimes"),
        (vec!["sessions"], "Sessions"),
    ] {
        let text = cli.text(&args);
        assert!(text.starts_with(&format!("{title} (0):\n")) && text.contains("(none)"), "{text}");
        let mut json_args = args;
        json_args.push("--json");
        let (code, list, err) = cli.run(&json_args);
        assert_eq!(code, 0, "{err}");
        assert_eq!(list, json!([]));
    }

    // The private runtime is the host's projection, never registered by hand;
    // a registration needs a connector and at least one granted root.
    let (code, _, err) = cli.run(&["runtime", "register", "local-box", "--kind", "container", "--name", "Local box"]);
    assert_eq!(code, 2);
    assert!(err.contains("--connector"), "{err}");
    let (code, _, err) = cli.run(&["runtime", "register", "remote-box", "--connector", "ssh", "--host", "studio", "--name", "Remote box"]);
    assert_eq!(code, 2);
    assert!(err.contains("root"), "{err}");
    let (code, remote, err) = cli.run(&[
        "runtime", "register", "remote-box", "--connector", "ssh", "--host", "studio", "--user", "owner",
        "--name", "Remote box", "--desc", "the studio workstation", "--root", "/srv/studio", "--baseline", "extended",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(remote["connector"]["type"], "ssh");
    assert_eq!(remote["grant"]["roots"], json!(["/srv/studio"]));
    assert_eq!(remote["caps"]["baseline"], "extended");
    assert_eq!(remote["lifecycle"], "active");
    let text = cli.text(&["runtime", "list"]);
    assert!(text.starts_with("Runtimes (1):\n"), "{text}");
    assert!(text.contains("remote-box: Remote box") && text.contains("ssh") && text.contains("/srv/studio"), "{text}");
    assert!(text.contains("extended") && text.contains("runtime_unavailable") && text.contains("the studio workstation"), "{text}");
    let (code, all, err) = cli.run(&["runtime", "list", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(all, json!([remote]));

    // An ssh runtime cannot host sessions yet: nothing is available.
    let text = cli.text(&["runtime", "list", "--available"]);
    assert!(text.starts_with("Runtimes (0):\n") && text.contains("(none)"), "{text}");
    let (code, available, err) = cli.run(&["runtime", "list", "--json", "--available"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(available, json!([]));

    // Unregistering retires the record: it stays, listed with its history.
    let revision = remote["revision"].to_string();
    let (code, retired, err) = cli.run(&["runtime", "unregister", "remote-box", "--expected-revision", &revision]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(retired["lifecycle"], "retired");
    let text = cli.text(&["runtime", "list"]);
    assert!(text.starts_with("Runtimes (1):\n") && text.contains("retired"), "{text}");
    let (code, available, err) = cli.run(&["runtime", "list", "--json", "--available"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(available, json!([]));
}

/// `runtime baseline`: what a level lists, and what a check says of this
/// machine: where each command is, who provides it, and exit 1 when the level
/// is not met.
#[cfg(unix)]
#[test]
fn runtime_baseline_checks_a_level_against_this_machine() {
    use std::os::unix::fs::PermissionsExt;
    let cli = Cli::new();
    let (code, listed, err) = cli.run(&["runtime", "baseline", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert!(listed.as_array().unwrap().iter().any(|t| t["name"] == "xagent"));
    let (code, listed, err) = cli.run(&["runtime", "baseline", "--json", "--level", "extended"]);
    assert_eq!(code, 0, "{err}");
    assert!(listed["standard"].as_array().unwrap().iter().any(|t| t["name"] == "xagent"));
    assert!(listed["extended"].as_array().unwrap().iter().any(|t| t["id"] == "imagemagick" && t["commands"][0]["name"] == "magick"));
    assert!(cli.text(&["runtime", "baseline", "--level", "extended"]).contains("ffmpeg"));
    assert!(!cli.text(&["runtime", "baseline"]).contains("ffmpeg"));
    let (code, _, err) = cli.run(&["runtime", "baseline", "--level", "huge"]);
    assert_eq!(code, 2);
    assert!(err.contains("--level"), "{err}");

    let root = cli.root.join("buckyos");
    let entries = root.join("bin/agent-tools");
    let tools_bin = root.join("tools/bin");
    let system = cli.root.join("system");
    let tool = |dir: &Path, name: &str| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let standard = cli.run(&["runtime", "baseline", "--json"]).1;
    for t in standard.as_array().unwrap() {
        tool(&entries, t["name"].as_str().unwrap());
    }
    tool(&tools_bin, "ffmpeg");
    let extended = cli.run(&["runtime", "baseline", "--json", "--level", "extended"]).1;
    for t in extended["extended"].as_array().unwrap() {
        for c in t["commands"].as_array().unwrap() {
            if !["ffmpeg", "pandoc"].contains(&c["name"].as_str().unwrap()) {
                tool(&system, c["name"].as_str().unwrap());
            }
        }
    }
    let path = std::env::join_paths([&tools_bin, &entries, &system]).unwrap();
    let check = |level: &str| {
        let out = cli
            .command(&["runtime", "baseline", "--check", "--level", level])
            .env("PATH", &path)
            .env("BUCKYOS_ROOT", &root)
            .output()
            .unwrap();
        parse(out)
    };

    let (code, report, _) = check("standard");
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["baseline"], "standard");
    assert_eq!(report["resolved"]["xagent"]["provided_by"], "buckyos_root");
    assert_eq!(report["resolved"]["ffmpeg"]["provided_by"], "exttools");
    assert_eq!(report["resolved"]["python3"]["provided_by"], "system");
    assert_eq!(report["ext"]["status"], "partial");

    let (code, report, _) = check("extended");
    assert_eq!(code, 1, "pandoc is missing: {report}");
    assert_eq!(report["missing"], json!(["pandoc"]));
    assert_eq!(report["ok"], false);

    tool(&system, "pandoc");
    let (code, report, _) = check("extended");
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["ext"]["status"], "system", "the machine provides them: still extended");

    // The user's `xagent` is on PATH and the installed entry is gone.
    std::fs::remove_file(entries.join("xagent")).unwrap();
    tool(&system, "xagent");
    let (code, report, _) = check("standard");
    assert_eq!(code, 1, "{report}");
    assert_eq!(report["unmanaged"], json!(["xagent"]));
    assert_eq!(report["resolved"]["xagent"]["provided_by"], "system");

    // A development build's helpers beside the program serve, and say so.
    std::fs::remove_file(system.join("xagent")).unwrap();
    let (code, report, _) = check("standard");
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["resolved"]["xagent"]["provided_by"], "dev");
}

fn call_report(id: &str, args: Value) -> Result<Value, u16> {
    Ok(json!({ "role": "assistant", "content": null, "tool_calls": [{
        "id": id, "type": "function",
        "function": { "name": "report", "arguments": args.to_string() }
    }]}))
}

/// Goals from the command line: `goal create` (idempotent by key), `goal
/// serve` hosts them (the Goal Session, an Activation with the mock
/// provider), `goal show / activate / pause / revise`, permissions by the
/// calling session, exit codes of a conflict and a refusal.
#[test]
fn goals_from_the_command_line() {
    let cli = Cli::new();
    let llm = MockLlm::start(|req, _| {
        assert!(system_of(req).contains("(goal session)"), "{}", system_of(req));
        let header = messages(req)
            .iter()
            .map(text_of)
            .find(|t| t.starts_with("<goal_activation"))
            .unwrap_or_default();
        assert!(header.contains("<objective>keep notes.md short</objective>"), "{header}");
        call_report("r1", json!({ "report": "notes are short", "is_end": true, "result": { "decision": "no_action" } }))
    });
    let lc = llm.llm_context(json!({}));
    let create = ["goal", "create", "--objective", "keep notes.md short", "--every", "300", "--start", "--key", "k1"];
    let (code, g, err) = cli.run(&create);
    assert_eq!(code, 0, "{g} {err}");
    let goal_id = g["goal_id"].as_str().unwrap().to_string();
    let sid = g["session"]["sid"].as_str().unwrap().to_string();
    let (_, again, _) = cli.run(&create);
    assert_eq!(again["goal_id"], goal_id.as_str());
    let (code, _, err) = cli.run(&["new", "--class", "goal", "--objective", "x", "--no-run"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("goal create"), "{err}");
    let (_, list, _) = cli.run(&["goal", "list"]);
    assert_eq!(list.as_array().unwrap().len(), 1);

    let mut serve = cli
        .command(&["goal", "serve", "--llm-context", &lc, "--poll-ms", "50"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let activations = |cli: &Cli| -> usize {
        let (_, v, _) = cli.run(&["goal", "show", &goal_id, "--activations", "10"]);
        v["activations"].as_array().map(|a| a.len()).unwrap_or(0)
    };
    let started = Instant::now();
    while activations(&cli) < 1 {
        assert!(started.elapsed() < Duration::from_secs(30), "no activation");
        std::thread::sleep(Duration::from_millis(100));
    }
    let (_, v, _) = cli.run(&["goal", "show", &goal_id, "--state", "--schedule", "--activations", "5"]);
    assert_eq!(v["activations"][0]["decision"], "no_action");
    assert_eq!(v["activations"][0]["reasons"][0]["kind"], "created");
    assert_eq!(v["session"]["session_id"], sid.as_str());
    assert_eq!(v["state"]["usage"]["activations"], 1);
    assert_eq!(v["schedule"]["start_posted_epoch"], 1);
    // A manual run opportunity.
    let (code, v, err) = cli.run(&["goal", "activate", &goal_id, "--reason", "look again"]);
    assert_eq!(code, 0, "{v} {err}");
    let started = Instant::now();
    while activations(&cli) < 2 {
        assert!(started.elapsed() < Duration::from_secs(30), "no second activation");
        std::thread::sleep(Duration::from_millis(100));
    }
    // From inside its own session the goal may not pause itself.
    let out = cli
        .command(&["goal", "pause", &goal_id])
        .env("OPENDAN_SESSION_ID", &sid)
        .output()
        .unwrap();
    let (code, _, err) = parse(out);
    assert_eq!(code, 6, "{err}");
    // ... but it may show itself without naming it.
    let out = cli
        .command(&["goal", "show"])
        .env("OPENDAN_SESSION_ID", &sid)
        .output()
        .unwrap();
    let (code, v, err) = parse(out);
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["goal"]["goal_id"], goal_id.as_str());
    let (code, _, err) = cli.run(&["goal", "revise", &goal_id, "--expected-revision", "7", "--objective", "x"]);
    assert_eq!(code, 5, "{err}");
    let (code, v, _) = cli.run(&["goal", "revise", &goal_id, "--expected-revision", "1", "--objective", "keep notes.md short"]);
    assert_eq!((code, v["revision"].as_u64()), (0, Some(1)), "no change is no revision");
    // The whole definition is reachable without --json.
    let (code, v, err) = cli.run(&[
        "goal", "revise", &goal_id, "--expected-revision", "1", "--healthy-state", "notes.md has at most 50 lines",
        "--constraint", "never delete a heading", "--constraint", "ask before merging", "--lifecycle", "maintain", "--path", "notes.md",
        "--skill", "notes_ops=docs/ops.md", "--reason", "handed over",
    ]);
    assert_eq!((code, v["revision"].as_u64()), (0, Some(2)), "{v} {err}");
    assert_eq!(v["healthy_state"], "notes.md has at most 50 lines");
    assert_eq!(v["constraints"], json!(["never delete a heading", "ask before merging"]));
    assert_eq!((&v["scope"]["paths"], &v["initial_skills"][0]["name"]), (&json!(["notes.md"]), &json!("notes_ops")));
    let (code, v, err) = cli.run(&["goal", "check", "set", &goal_id, "--context", "carry", "--reason", "a long thread"]);
    assert_eq!((code, v["schedule"]["context"].as_str(), v["revision"].as_u64()), (0, Some("carry"), Some(2)), "{err}");
    let (code, v, err) = cli.run(&["goal", "stats", &goal_id, "--periods", "2"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["periods"][1]["activations"], 2, "{v}");
    assert!(v["periods"][1]["tokens_by_goal"].as_u64().unwrap() > 0, "{v}");
    let (code, v, err) = cli.run(&["goal", "pause", &goal_id, "--reason", "holiday"]);
    assert_eq!((code, v["status"].as_str()), (0, Some("paused")), "{err}");
    let _ = serve.kill();
    let _ = serve.wait();
    assert!(llm.count() >= 2);
}

/// SI3: only the self improvement Goal (and work it sent) adds a manual.
#[test]
fn only_self_improvement_adds_a_manual() {
    let cli = Cli::new();
    let file = cli.root.join("SKILL.md");
    std::fs::write(&file, "---\nname: xlsx2csv_tool\ndescription: Turn a workbook into CSV files.\nrequires: the private runtime\ncommands: xlsx2csv\nscope: work\n---\nRun `xlsx2csv <file>`.\n").unwrap();
    let file = file.display().to_string();
    let add = ["skill", "add", "xlsx2csv_tool", "--file", &file, "--reason", "work-1 and work-3 lacked it"];
    let registry = cli.root.join("agent_root/state/sessions");
    std::fs::create_dir_all(&registry).unwrap();
    let session = |sid: &str, kind: &str, goal: Option<&str>, origin: Value| {
        let mut e = json!({ "session_id": sid, "kind": kind, "class": kind, "created_by": { "principal": WHO, "via": "x" },
            "driver": { "principal": WHO }, "location": cli.root.join("sessions").join(sid).display().to_string(),
            "objective": "x", "status": { "rev": 1, "run_state": "running", "one_line_status": "", "updated_at_ms": 1 } });
        if let Some(g) = goal {
            e["goal_id"] = json!(g);
        }
        if !origin.is_null() {
            e["origin"] = origin;
        }
        std::fs::write(registry.join(format!("{sid}.json")), e.to_string()).unwrap();
    };
    let goal = |objective: &str, builtin: Option<&str>| -> String {
        let mut req = json!({ "objective": objective });
        if let Some(b) = builtin {
            req["extensions"] = json!({ "opendan": { "builtin": b, "policy_version": 1, "capabilities": [], "records_perception": true } });
        }
        let (code, v, err) = cli.run(&["goal", "create", "--json", &req.to_string(), "--objective", objective]);
        assert_eq!(code, 0, "{v} {err}");
        v["goal_id"].as_str().unwrap().to_string()
    };
    let own = goal("self improvement", Some("self_improve"));
    let other = goal("another goal", None);
    session("goal-1", "goal", Some(&own), Value::Null);
    session("goal-2", "goal", Some(&other), Value::Null);
    session("ui-1", "ui", None, Value::Null);
    let sent = |g: &str| json!({ "parent_session": "goal-1", "goal": { "goal_id": g, "revision": 1, "epoch": 1, "activation_seq": 1, "at_ms": 1 } });
    session("work-1", "work", Some(&own), sent(&own));
    session("work-2", "work", Some(&other), sent(&other));
    session("work-3", "work", None, json!({ "parent_session": "ui-1" }));
    let run = |sid: Option<&str>| {
        let mut c = cli.command(&add);
        if let Some(sid) = sid {
            c.env("OPENDAN_SESSION_ID", sid);
        }
        parse(c.output().unwrap())
    };
    assert_eq!(run(None).0, 2, "nobody's session");
    for sid in ["goal-2", "ui-1", "work-2", "work-3"] {
        let (code, v, err) = run(Some(sid));
        assert_eq!(code, 6, "{sid}: {v} {err}");
    }
    let (code, v, err) = run(Some("work-1"));
    assert_eq!((code, v["added"]["origin"].as_str()), (0, Some("local")), "{v} {err}");
    let listed = cli.text(&["skill", "list", "--kind", "work", "--scope", "work"]);
    assert!(listed.contains("xlsx2csv_tool"), "{listed}");
    let (code, _, _) = run(Some("goal-1"));
    assert_eq!(code, 2, "it is there already");
}

/// FX3: a check script is tried out before its goal exists, with the
/// timetable, the zone and the scope the goal will have. (Skipped without a
/// Deno.)
#[test]
fn a_check_script_runs_before_its_goal_exists() {
    let cli = Cli::new();
    let script = cli.root.join("check.ts");
    std::fs::write(
        &script,
        "export default (ctx, state) => ({ run: false, reason: `${ctx.timezone} ${ctx.scope.paths.join()} ${state === null} ${typeof ctx.slot_ms} ${ctx.missed}` });\n",
    )
    .unwrap();
    let path = script.display().to_string();
    let (code, v, err) = cli.run(&["goal", "check", "run", "--script", &path, "--cron", "0 9 * * 1-5", "--timezone", "Asia/Shanghai", "--path", "sites.json"]);
    if v["error"].as_str().is_some_and(|e| e.contains("no Deno")) {
        eprintln!("no Deno: skipped");
        return;
    }
    assert_eq!(code, 0, "{v} {err}");
    assert_eq!(v["outcome"], "false");
    assert_eq!(v["reason"], "Asia/Shanghai sites.json true number 0");
    let (code, _, err) = cli.run(&["goal", "check", "run", "--script", &path, "--every", "10"]);
    assert_eq!(code, 2, "{err}");
    let (code, _, err) = cli.run(&["goal", "check", "run"]);
    assert_eq!(code, 2, "{err}");
    let (_, list, _) = cli.run(&["goal", "list"]);
    assert!(list.as_array().unwrap().is_empty(), "nothing was created");
}

/// `ask-user` prints the pending result the `shell` tool forwards; it only
/// runs as a call of a session's run and checks its options.
/// A skill PIKG as `buckyos pikg pack` writes it: APPDOC.json (app_type `agent_skills`, AppId
/// `hello-skills.devtest.bns.did`), PACKAGE_META.json and the `agent_skills.tar.gz` payload.
fn skill_pikg(path: &Path, files: &[(&str, &str, u32)]) {
    use sha2::{Digest, Sha256};
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()));
    for (name, text, mode) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(text.len() as u64);
        h.set_mode(*mode);
        h.set_cksum();
        tar.append_data(&mut h, name, text.as_bytes()).unwrap();
    }
    let payload = tar.into_inner().unwrap().finish().unwrap();
    let payload_path = path.with_extension("tar.gz");
    std::fs::write(&payload_path, &payload).unwrap();
    let chunk = ndn_lib::ChunkId::from_mix_hash_result(payload.len() as u64, &Sha256::digest(&payload), ndn_lib::ChunkType::Mix256);
    let meta = json!({
        "name": "all.agent_skills.hello-skills.devtest.bns.did", "author": "did:bns:devtest", "owner": "did:bns:devtest",
        "create_time": 1794290480u64, "last_update_time": 1794290480u64, "size": payload.len(), "content": chunk.to_string(), "version": "0.1.0"
    });
    let block_on = |f| tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f);
    let (builder, meta_id) = buckyos_api::pikg::PikgBuilder::new().add_package_meta_value(meta).unwrap();
    let app: buckyos_api::AppDoc = serde_json::from_value(json!({
        "schema_version": 1, "doc_type": "app", "did": "did:bns:hello-skills.devtest", "name": "hello-skills", "version": "0.1.0",
        "app_type": "agent_skills", "author": "did:bns:devtest", "owner": "did:bns:devtest", "controller": "did:bns:devtest",
        "create_time": 1794290480u64, "last_update_time": 1794290480u64, "exp": 1951970480u64, "categories": ["agent_skills"],
        "pkg_list": { "agent_skills": { "pkg_id": "all.agent_skills.hello-skills.devtest.bns.did#0.1.0", "pkg_objid": meta_id.to_string(), "required": true } },
        "show_name": "hello-skills", "selector_type": "single", "service_config_tips": {}
    }))
    .unwrap();
    let write = builder.app_doc(&app).unwrap().add_payload_file("agent_skills", &payload_path).unwrap().write_to(path);
    block_on(Box::pin(write)).unwrap();
}

/// The owner's way in: the host opens the PIKG with the PIKG reader and reads its skills.
fn read_skill_pikg(path: &Path) -> libopendan::Result<libopendan::skills::SkillPackage> {
    use buckyos_api::pikg_trust::{assess, PikgSecurityLevel, PikgSourceKind, PikgSourceRecord};
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let reader = buckyos_api::pikg::PikgReader::open(path, None).await.map_err(|e| libopendan::OpenDanError::InvalidArgument(e.to_string()))?;
        let trust = assess(&reader.inspection().app_doc, false, PikgSecurityLevel::Unsigned, None, PikgSourceKind::Cli);
        let scratch = tempfile::tempdir().unwrap();
        libopendan::skills::read_pikg(&reader, scratch.path(), trust, PikgSourceRecord { kind: PikgSourceKind::Cli, ..Default::default() }).await
    })
}

/// `skill list` and `create-worksession --cmd-skill` (skills system TODO S01 / S03 / S10 / S23): the owner installs a
/// skill PIKG (the Agent has no `skill install` / `skill remove`), a Work created afterwards takes the manuals chosen,
/// an unknown, disabled or conversation-only one is refused, the host counts what was frozen, and a removed skill
/// cannot be chosen again.
#[test]
fn skills_are_installed_by_the_owner_listed_chosen_and_counted() {
    use libopendan::skills;
    let cli = Cli::new();
    let root = cli.root.join("agent_root");
    let manual = |name: &str, text: &str| {
        std::fs::create_dir_all(root.join("cmd_skills").join(name)).unwrap();
        std::fs::write(root.join("cmd_skills").join(name).join("SKILL.md"), text).unwrap();
    };
    manual("admin", "---\ndescription: settings\n---\nADMIN manual");
    manual("chat", "---\ndescription: conversation commands\nscope: ui\n---\nCHAT manual");
    let pikg = cli.root.join("hello-skills-0.1.0.pikg");
    skill_pikg(
        &pikg,
        &[
            ("cmd_skills/hello/SKILL.md", "---\nname: hello\ndescription: say hello\nrequires: nothing\n---\nRun `hello`.", 0o644),
            ("cmd_skills/hello/references/more.md", "More.", 0o644),
            ("goal_skills/greet/SKILL.md", "---\ndescription: greet daily\n---\nGreet.", 0o644),
            ("plan_skills/steps/SKILL.md", "---\ndescription: cut work into steps\n---\nCut by risk.", 0o644),
        ],
    );
    // The Agent's own command line installs and removes nothing: a package goes through `buckyos skill` (rule A).
    for sub in ["install", "remove"] {
        let (code, _, err) = cli.run(&["skill", sub, pikg.to_str().unwrap()]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("the owner's") && err.contains("buckyos --yes skill"), "{err}");
    }
    assert!(!root.join("cmd_skills/hello").exists());

    // The owner's path: read the package, look at the plan, install what the plan said.
    let package = read_skill_pikg(&pikg).unwrap();
    let plan = skills::plan(&root, &package).unwrap();
    assert_eq!(plan.risk.level, "low", "{:?}", plan.risk.findings);
    let accepted = skills::Accepted { level: plan.risk.level.clone(), plan_digest: plan.plan_digest.clone(), ..Default::default() };
    let report = skills::install(&root, &package, false, "did:bns:owner", Some(&accepted)).unwrap();
    assert_eq!(report.package, "hello-skills");
    assert!(report.skills.iter().all(|s| {
        let pikg = s.install.as_ref().unwrap().pikg.as_ref().unwrap();
        pikg.app_id == "hello-skills.devtest.bns.did" && pikg.pikg_digest.starts_with("sha256:") && pikg.app_doc_object_id.starts_with("appdoc:")
    }));
    assert!(!root.join("tools").exists(), "a skill brings text only");
    let listed = |args: &[&str]| -> Vec<(String, String, String)> {
        let mut all = vec!["skill", "list", "--json"];
        all.extend_from_slice(args);
        let (code, v, err) = cli.run(&all);
        assert_eq!(code, 0, "{err}");
        v.as_array().unwrap().iter().map(|s| (s["kind"].as_str().unwrap().into(), s["name"].as_str().unwrap().into(), s["origin"].as_str().unwrap().into())).collect()
    };
    let t = |k: &str, n: &str, o: &str| (k.to_string(), n.to_string(), o.to_string());
    assert_eq!(
        listed(&[]),
        [t("work", "admin", "local"), t("work", "chat", "local"), t("work", "hello", "installed"), t("plan", "steps", "installed"), t("goal", "greet", "installed")]
    );
    assert_eq!(listed(&["--kind", "plan"]), [t("plan", "steps", "installed")]);
    assert_eq!(listed(&["--kind", "work", "--scope", "work"]), [t("work", "admin", "local"), t("work", "hello", "installed")]);
    assert_eq!(listed(&["--scope", "ui"]), [t("work", "chat", "local")]);
    let (code, _, err) = cli.run(&["skill", "list", "--kind", "cmd"]);
    assert_eq!(code, 2, "the kind is called work: {err}");
    // Installed again: the same package updates its own skills.
    skills::install(&root, &package, false, "did:bns:owner", Some(&accepted)).unwrap();

    let parent = cli.create(&["--objective", "parent work"]);
    let create = |extra: &[&str]| {
        let mut args = vec!["create-worksession", "--title", "child", "--objective", "child", "--report", "none"];
        args.extend_from_slice(extra);
        let out = cli.command(&args).env("OPENDAN_SESSION_ID", parent.sid()).output().unwrap();
        parse(out)
    };
    let (code, v, err) = create(&["--cmd-skill", "hello", "--cmd-skill", "admin", "--key", "c1"]);
    assert_eq!(code, 0, "{v} {err}");
    let child = SessionDir::open(v["path"].as_str().unwrap()).unwrap();
    let frozen = child.config().unwrap().prompt.frozen.unwrap();
    assert_eq!(frozen.cmd_skills.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["hello", "admin"]);
    assert_eq!(frozen.cmd_skills[0].text, "Run `hello`.");
    let (code, _, err) = create(&["--cmd-skill", "nope", "--key", "c2"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("no work skill `nope`"), "{err}");
    let (code, _, err) = create(&["--cmd-skill", "chat", "--key", "c2b"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("conversation manual"), "{err}");
    let (code, _, err) = create(&["--cmd-skill", "steps", "--key", "c2c"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("is a plan skill") && err.contains("plan_skills/steps/SKILL.md"), "{err}");

    // The host counted the work: one with both manuals, none without any yet.
    let state = skills::load_state(&root).unwrap();
    assert_eq!(state.usage["work:hello"].frozen, 1);
    assert_eq!(state.usage["work:admin"].recent_sessions, [child.sid().to_string()]);
    let none_before = state.usage.get(skills::USAGE_NONE).map(|u| u.frozen).unwrap_or(0);
    let (code, v, _) = create(&["--key", "c-none"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(skills::load_state(&root).unwrap().usage[skills::USAGE_NONE].frozen, none_before + 1, "a work without a manual is counted too");
    let out = cli.command(&["skill", "list", "--stats"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.lines().any(|l| l.starts_with("hello ") && l.contains("frozen 1 times")), "{text}");
    assert!(text.lines().any(|l| l.starts_with("steps ") && l.contains("read: $OPENDAN_AGENT_ROOT/plan_skills/steps/SKILL.md")), "{text}");

    // Disabled by the owner: not listed, refused when named, the earlier Work keeps it.
    skills::set_enabled(&root, SkillKind::Work, "admin", false, Some("not now"), "did:bns:owner").unwrap();
    assert!(listed(&[]).iter().all(|s| s.1 != "admin"));
    assert!(listed(&["--all"]).iter().any(|s| s.1 == "admin"));
    let (code, _, err) = create(&["--cmd-skill", "admin", "--key", "c-off"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("disabled by owner: not now"), "{err}");
    // A Work hands its manuals on, without the one that is off now.
    let out = cli
        .command(&["create-worksession", "--title", "grandchild", "--objective", "g", "--report", "none", "--key", "g1"])
        .env("OPENDAN_SESSION_ID", child.sid())
        .output()
        .unwrap();
    let (code, v, err) = parse(out);
    assert_eq!(code, 0, "{v} {err}");
    let grandchild = SessionDir::open(v["path"].as_str().unwrap()).unwrap().config().unwrap().prompt.frozen.unwrap();
    assert_eq!(grandchild.cmd_skills.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["hello"]);

    skills::remove(&root, SkillKind::Work, "hello", "did:bns:owner").unwrap();
    assert!(!root.join("cmd_skills/hello").exists());
    assert!(skills::remove(&root, SkillKind::Work, "admin", "did:bns:owner").is_err(), "a skill that was not installed is not removed");
    let (code, _, err) = create(&["--cmd-skill", "hello", "--key", "c3"]);
    assert_eq!(code, 2, "{err}");
    let frozen = child.config().unwrap().prompt.frozen.unwrap();
    assert_eq!(frozen.cmd_skills[0].text, "Run `hello`.", "the earlier Work keeps its manual");

    // Not a skill package.
    std::fs::write(cli.root.join("bad.pikg"), "not a zip").unwrap();
    assert!(read_skill_pikg(&cli.root.join("bad.pikg")).is_err());

    // The agent rewrites the text of a manual that is its own; the old text stays.
    manual("mine", "---\ndescription: old\n---\nold body");
    let new = cli.root.join("new.md");
    std::fs::write(&new, "---\ndescription: new\n---\nnew body").unwrap();
    let (code, v, err) = cli.run(&["skill", "revise", "mine", "--file", new.to_str().unwrap(), "--reason", "two works had to guess step 2"]);
    assert_eq!(code, 0, "{v} {err}");
    assert_eq!(v["revised"]["description"], "new");
    assert_eq!(std::fs::read_dir(root.join("cmd_skills/mine/revisions")).unwrap().count(), 1);
    assert_eq!(skills::load_state(&root).unwrap().audit.last().unwrap().action, "revise");
}

/// `create-worksession --title` is required like `--objective`, and kept
/// on one line within 60 chars (TODO messagehub-worksession-ui §3.7).
#[test]
fn create_worksession_requires_a_title_and_cuts_it() {
    let cli = Cli::new();
    let parent = cli.create(&["--objective", "parent work"]);
    let create = |args: &[&str]| {
        let mut all = vec!["create-worksession", "--objective", "child", "--report", "none"];
        all.extend_from_slice(args);
        parse(cli.command(&all).env("OPENDAN_SESSION_ID", parent.sid()).output().unwrap())
    };
    let (code, _, err) = create(&["--key", "k1"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("missing --title"), "{err}");
    let (code, _, err) = create(&["--title", "  ", "--key", "k2"]);
    assert_eq!(code, 2, "{err}");
    let long = format!("Build\n {}", "x".repeat(80));
    let (code, v, err) = create(&["--title", &long, "--key", "k3"]);
    assert_eq!(code, 0, "{v} {err}");
    let child = SessionDir::open(v["path"].as_str().unwrap()).unwrap();
    let title = child.config().unwrap().session.title.unwrap();
    assert_eq!(title.chars().count(), 60, "{title}");
    assert!(title.starts_with("Build xxx") && title.ends_with('…'), "{title}");
    let (_, st, _) = cli.run(&["status", child.sid()]);
    assert_eq!(st["entry"]["title"], title.as_str());
}

/// `--objective` / `--msg` take `@<path>`: a long task is written as full
/// sentences in a file, not squeezed into a shell argument (prompt review
/// TODO P1-5); `--model` is checked and kept (§5 M1).
#[test]
fn create_worksession_reads_its_texts_from_files() {
    let cli = Cli::new();
    let parent = cli.create(&["--objective", "parent work"]);
    let dir = tempfile::tempdir().unwrap();
    let task = dir.path().join("task.md");
    std::fs::write(&task, "Fix the date parser.\n\nC:\\data\\in.csv has 100 rows; keep 3 notes at most.\n").unwrap();
    let at = format!("@{}", task.display());
    let create = |args: &[&str]| {
        let mut all = vec!["create-worksession", "--title", "t", "--report", "none"];
        all.extend_from_slice(args);
        parse(cli.command(&all).env("OPENDAN_SESSION_ID", parent.sid()).output().unwrap())
    };
    let (code, v, err) = create(&["--objective", "Fix the date parser.", "--msg", &at, "--model", "llm.code", "--key", "k1"]);
    assert_eq!(code, 0, "{v} {err}");
    assert_eq!(v["model"], "llm.code");
    let child = SessionDir::open(v["path"].as_str().unwrap()).unwrap();
    assert_eq!(child.config().unwrap().session.model.as_deref(), Some("llm.code"));
    let (code, v, err) = create(&["--objective", &at, "--key", "k2"]);
    assert_eq!(code, 0, "{v} {err}");
    let objective = SessionDir::open(v["path"].as_str().unwrap()).unwrap().config().unwrap().session.objective;
    assert!(objective.contains("C:\\data\\in.csv has 100 rows"), "{objective}");
    let (code, _, err) = create(&["--objective", "@/no/such/file.md", "--key", "k3"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--objective @/no/such/file.md: cannot read"), "{err}");
    let (code, _, err) = create(&["--objective", "x", "--model", "gpt-6@openai", "--key", "k4"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--model gpt-6@openai"), "{err}");
}

/// On Windows the session's `agent-session` is the `xagent` program itself:
/// PowerShell, `cmd`, `Start-Process` (which would hand a script to its file
/// association) and a direct process start all run it with its words intact.
#[cfg(windows)]
#[test]
fn windows_agent_session_is_a_program_every_caller_runs() {
    use libopendan::runtime::bin_overlay::{prepare, verify, BinPlan};
    use std::os::windows::process::CommandExt;
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let bin = dir.path().join("bin");
    let plan = BinPlan { session_cli: Some(PathBuf::from(env!("CARGO_BIN_EXE_xagent"))), ..Default::default() };
    prepare(&bin, &plan).unwrap();
    verify(&bin, &plan).unwrap();
    assert!(bin.join("agent-session.exe").is_file());
    assert!(!bin.join("agent-session.ps1").exists() && !bin.join("agent-session").exists());
    let path = format!("{};{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let target = |how: &str| dir.path().join(format!("out {how} & 'q' 中文"));
    let psq = |p: PathBuf| p.display().to_string().replace('\'', "''");

    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $c = Get-Command agent-session\n\
         if ($c.CommandType -ne 'Application' -or -not $c.Source.EndsWith('agent-session.exe')) {{ throw \"resolved to $($c.Source)\" }}\n\
         agent-session schema '{}' | Out-Null\n\
         if ($LASTEXITCODE -ne 0) {{ exit 3 }}\n\
         $p = Start-Process agent-session -ArgumentList 'schema', '\"{}\"' -WindowStyle Hidden -Wait -PassThru\n\
         exit $p.ExitCode\n",
        psq(target("ps")),
        psq(target("start")),
    );
    let out = Command::new("powershell.exe")
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script])
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let out = Command::new("cmd.exe")
        .raw_arg(format!("/d /c agent-session schema \"{}\"", target("cmd").display()))
        .env("PATH", &path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let out = Command::new("agent-session").arg("schema").arg(target("direct")).env("PATH", &path).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    for how in ["ps", "start", "cmd", "direct"] {
        let written = std::fs::read_dir(target(how)).map(|d| d.count()).unwrap_or(0);
        assert!(written > 0, "`{how}` did not run agent-session with its argument");
    }
}

/// The manuals and methods that ship with Jarvis pass the same check an owner's install runs (skills system TODO S06):
/// the directory layout, fixed words in the front matter, plan skills without commands, and `commands` that name what
/// the shell blocks run.
#[test]
fn the_built_in_skills_pass_the_package_check() {
    use libopendan::skills;
    let package_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/jarvis_agent/agent");
    let package = skills::read_package_dir(&package_root, "jarvis", "").unwrap();
    assert!(package.files.keys().any(|p| p == "cmd_skills/ui_core/SKILL.md"), "{:?}", package.files.keys().collect::<Vec<_>>());
    let findings = skills::lint_package(&package);
    let serious: Vec<String> = findings
        .iter()
        .filter(|f| matches!(f.level.as_str(), "error") || matches!(f.code.as_str(), "undeclared_commands" | "unused_commands" | "plan_depends_on_commands" | "no_description"))
        .map(|f| format!("{} {}: {}", f.code, f.place, f.note))
        .collect();
    assert!(serious.is_empty(), "{}", serious.join("\n"));
    let root = tempfile::tempdir().unwrap();
    let plan = skills::plan(root.path(), &package).unwrap();
    let scope = |name: &str| plan.skills.iter().find(|s| s.meta.name == name && s.meta.kind == SkillKind::Work).map(|s| s.meta.scope);
    assert_eq!(scope("ui_core"), Some(SkillScope::Ui));
    assert_eq!(scope("share"), Some(SkillScope::UiWork));
    assert_eq!(scope("skill_authoring"), Some(SkillScope::Work));
    for name in ["plan_software_change", "plan_content_production", "plan_research"] {
        let skill = plan.skills.iter().find(|s| s.meta.name == name).unwrap_or_else(|| panic!("plan skill {name}"));
        assert_eq!(skill.meta.kind, SkillKind::Plan);
        assert!(skill.meta.size <= skills::PLAN_MANUAL_WARN_BYTES, "{name}: {} bytes", skill.meta.size);
    }
    // The sample skill package of the repository is in the same layout and reads as the CLI packed it.
    let sample = read_skill_pikg(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/skills_pikg_sample/dapp_dist/hello-skills-0.1.0.pikg")).unwrap();
    let sample_plan = skills::plan(root.path(), &sample).unwrap();
    assert_eq!(
        sample_plan.skills.iter().map(|s| (s.meta.kind, s.meta.name.as_str())).collect::<Vec<_>>(),
        [(SkillKind::Work, "hello"), (SkillKind::Plan, "hello_plan")]
    );
    assert_eq!(sample_plan.risk.level, "low", "{:?}", sample_plan.risk.findings);
    let ui = plan.skills.iter().find(|s| s.meta.name == "ui_core").unwrap();
    assert!(ui.meta.size <= skills::UI_MANUAL_WARN_BYTES, "ui_core: {} bytes go into every conversation", ui.meta.size);
}
