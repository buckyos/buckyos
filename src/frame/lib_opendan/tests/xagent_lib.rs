//! Library side of xagent (xAgent §10): session templates, behaviors frozen
//! from the agent's catalog, the Turn return condition, bootstrap inputs of
//! a session without a queue, sub sessions, Agent State implementations.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_tool::{
    AgentTool, AgentToolError, AgentToolResult, AgentToolStatus, CallingConventions,
    SessionRuntimeContext, ToolSpec,
};
use async_trait::async_trait;
use buckyos_api::AiRole;
use common::*;
use libopendan::api::{create_session, create_sub_session, SubSessionSpec};
use libopendan::host::{run_session, HostDeps};
use libopendan::protocol::*;
use libopendan::runner::{
    drive, BehaviorAssembler, DriveResult, RunnerDeps, RunnerOptions, StopSignal, StopWhen,
};
use libopendan::state::{
    AgentStateClient, ForwardingStateClient, MemBehaviorCatalog, WithBehaviors,
};
use libopendan::{InputChannel, SessionDir, SessionTemplate};
use llm_context::deps::{LlmClient, LlmInferenceRequest};
use serde_json::{json, Value};

fn system_of(req: &LlmInferenceRequest) -> String {
    req.messages
        .iter()
        .filter(|m| m.role == AiRole::System)
        .map(|m| m.text_content())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The explicit final report that ends a work session.
fn done(text_: &str) -> buckyos_api::AiResponse {
    tool_call("done", "report", json!({ "report": text_, "outcome": "succeeded", "is_end": true }))
}

/// Inputs that opened or joined a Turn with a sub session's state.
fn child_batches(wl: &[WorklogEntry]) -> usize {
    wl.iter()
        .filter(|e| matches!(&e.body,
            WorklogBody::TurnStarted { inputs, .. } | WorklogBody::InputBatch { inputs, .. }
                if inputs.iter().any(|i| i.src == INTERNAL_CHILD_SRC)))
        .count()
}

fn template_spec(class: &str, objective: &str) -> libopendan::api::SessionSpec {
    let mut spec = SessionTemplate::load(class, None).unwrap().spec(objective);
    spec.prompt.llm_context = json!({ "tools": { "enabled": true } });
    spec
}

fn behavior_llm_context() -> Value {
    json!({ "loop_model": "behavior", "tools": { "enabled": true, "tools2actions": true } })
}

/// Deps of a host that takes behaviors from the agent's catalog.
fn frozen_deps(env: &Env, agent: Arc<dyn AgentStateClient>, llm: Arc<dyn LlmClient>) -> RunnerDeps {
    let mut deps = env.deps(llm);
    deps.agent = agent;
    deps.assembler = Arc::new(BehaviorAssembler::default());
    deps
}

fn write(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// E13: the queue of the work template takes controls only, and the
/// session ends with its explicit final report. Its first input is persisted with the configuration,
/// consumed through the same receipts, and survives a restart between
/// creation and the first drive.
#[tokio::test]
async fn work_template_takes_no_message_and_runs_until_its_final_report() {
    let env = Env::new();
    let mut spec = template_spec("work", "summarize the note");
    assert_eq!(spec.input_channel, Some(InputChannel::None));
    spec.prompt.initial_inputs = vec![msg("the note: buy milk"), msg("and eggs")];
    let sd = env.create_work(spec).await;
    let cfg = sd.config().unwrap();
    assert!(cfg.channels.kmsg().is_some(), "a queue for controls");
    assert_eq!(cfg.session.input_policy, InputPolicy::None);
    assert_eq!(cfg.session.policy.wait_user_msg, WaitPolicy::FinishFailed);
    assert_eq!(cfg.prompt.initial_inputs.len(), 2);
    // No message can be posted later.
    let agent = env.agent();
    let err = libopendan::post_input(agent.as_ref(), sd.sid(), &msg("late"))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("takes no messages"), "{err}");

    let llm = ScriptedLlm::new(|req, _| {
        let u = last_user_text(req);
        assert!(u.contains("buy milk") && u.contains("and eggs"), "{u}");
        assert!(u.contains("hook=\"on_init\""), "{u}");
        done("milk and eggs")
    });
    let r = drive(&sd, &env.deps(llm.clone()), StopWhen::TurnClosed).await;
    match &r {
        DriveResult::TurnClosed { turn, status, answer, .. } => {
            assert_eq!((*turn, *status), (1, TurnStatus::Completed));
            assert_eq!(answer.as_deref(), Some("milk and eggs"));
        }
        other => panic!("{other:?}"),
    }
    let st = sd.state().unwrap();
    assert!(st.is_finished());
    assert_eq!(st.outcome, Some(Outcome::Succeeded));
    let src = st.source(BOOTSTRAP_SRC);
    assert!(src.is_consumed(1) && src.is_consumed(2), "{src:?}");
    assert_eq!(llm.count(), 1);
    // Nothing left: no Turn closed by this drive, the session is finished.
    let again = drive(&sd, &env.deps(llm.clone()), StopWhen::TurnClosed).await;
    assert!(again.is_finished(), "{again:?}");
}

/// E13: a `single` consumption policy takes the bootstrap inputs one by one;
/// the second one is not dropped because the bootstrap is done.
#[tokio::test]
async fn bootstrap_inputs_are_consumed_one_by_one() {
    let env = Env::new();
    let mut spec = template_spec("work", "handle each input");
    // Its own end: two Turns, each ended by a plain reply.
    spec.end_condition = EndCondition {
        kind: EndConditionType::MaxTurns,
        detail: json!({ "n": 2 }),
    };
    spec.policy.completion = CompletionPolicy::Natural;
    spec.prompt.input.mode = InputMode::Single;
    spec.prompt.initial_inputs = vec![msg("first"), msg("second")];
    let sd = env.create_work(spec).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        s2.lock().unwrap().push(last_user_text(req));
        text("ok")
    });
    let deps = env.deps(llm.clone());
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { turn: 1, .. }), "{r:?}");
    assert!(!sd.state().unwrap().source(BOOTSTRAP_SRC).is_consumed(2));
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { turn: 2, .. }), "{r:?}");
    let seen = seen.lock().unwrap();
    assert!(seen[0].contains("first") && !seen[0].contains("second"), "{seen:?}");
    assert!(seen[1].contains("second") && seen[1].contains("hook=\"on_input\""), "{seen:?}");
    assert!(sd.state().unwrap().is_finished());
}

/// §4.7 / E13: nobody answers in a work session — `WAIT_USER_MSG` fails the
/// Turn with `needs_user_input` and the question is the report.
#[tokio::test]
async fn work_template_cannot_wait_for_the_user() {
    let env = Env::new();
    let mut spec = template_spec("work", "pick a color");
    spec.prompt.llm_context = behavior_llm_context();
    let sd = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|_, _| {
        text("<response><report><![CDATA[which color?]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
    });
    let r = drive(&sd, &env.deps(llm.clone()), StopWhen::TurnClosed).await;
    assert!(
        matches!(r, DriveResult::TurnClosed { status: TurnStatus::Failed, .. }),
        "{r:?}"
    );
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Failed));
    assert_eq!(st.last_error.as_ref().unwrap()["kind"], "needs_user_input");
    assert!(sd.report().unwrap().contains("which color?"));
}

/// E6: where waiting is allowed the Turn stays open; `TurnClosed` reports
/// the open Turn as it is, and the answer continues the same Turn.
#[tokio::test]
async fn turn_closed_reports_the_open_turn_and_then_its_result() {
    let env = Env::new();
    let mut spec = template_spec("ui", "chat");
    spec.prompt.llm_context = behavior_llm_context();
    let sd = env.create_work(spec).await;
    let agent = env.agent();
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => text("<response><next_behavior>WAIT_USER_MSG</next_behavior></response>"),
        _ => {
            assert!(render(&req.messages).contains("blue"));
            text("<response><report><![CDATA[blue it is]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
        }
    });
    let deps = env.deps(llm.clone());
    // Nothing to do and no Turn: never a made-up open Turn.
    libopendan::post_input(agent.as_ref(), sd.sid(), &msg("pick a color for me"))
        .await
        .unwrap();
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    match &r {
        DriveResult::TurnOpen { turn, needs_input, .. } => {
            assert_eq!(*turn, 1);
            assert!(*needs_input);
        }
        other => panic!("{other:?}"),
    }
    assert!(sd.state().unwrap().open_turn.is_some());
    libopendan::post_input(agent.as_ref(), sd.sid(), &msg("blue")).await.unwrap();
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    match &r {
        DriveResult::TurnClosed { turn, status, answer, .. } => {
            assert_eq!((*turn, *status), (1, TurnStatus::Completed));
            assert_eq!(answer.as_deref(), Some("blue it is"));
        }
        other => panic!("{other:?}"),
    }
    let st = sd.state().unwrap();
    assert_eq!((st.turn_seq, st.turns_completed), (1, 1), "one Turn, counted once");
    assert!(!st.is_finished());
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::Idle { .. }), "{r:?}");
}

const PLAN: &str = r#"
[meta]
objective = "plan the work"
next = ["do"]

[prompt]
mode = "behavior"
system = "PLAN-V1 for {{ session.id }} as {{ behavior.name }}. __INCLUDE(./rules.inc)__"
"#;

const DO: &str = r#"
[prompt]
mode = "behavior"
system = "DO-V1"

[entry]
mode = "create_sub_context"

[budget]
max_tool_iterations = 7
"#;

const REVIEW: &str = r#"
[prompt]
mode = "behavior"
system = "REVIEW-V1"

[entry]
mode = "switch_context"
"#;

fn write_catalog(env: &Env) {
    write(&env.agent_root.join("role.md"), "I am Jarvis.");
    write(&env.agent_root.join("behaviors/plan.toml"), PLAN);
    write(&env.agent_root.join("behaviors/rules.inc"), "RULES-V1");
    write(&env.agent_root.join("behaviors/do.toml"), DO);
    write(&env.agent_root.join("behaviors/review.toml"), REVIEW);
}

fn frozen_spec(objective: &str) -> libopendan::api::SessionSpec {
    let mut spec = template_spec("ui", objective);
    spec.prompt.llm_context = behavior_llm_context();
    spec.prompt.behavior = Some("plan".into());
    spec.freeze = true;
    spec
}

/// E2: a session freezes its behaviors when it is constructed. Changing the
/// catalog afterwards reaches new sessions only; a behavior used for the
/// first time later is frozen then, from the catalog as it is at that time.
#[tokio::test]
async fn behaviors_are_frozen_with_the_session() {
    let env = Env::new();
    write_catalog(&env);
    let sd = env.create_work(frozen_spec("frozen")).await;
    let cfg = sd.config().unwrap();
    let frozen = cfg.prompt.frozen.as_ref().expect("frozen at creation");
    assert_eq!(frozen.identity.role, "I am Jarvis.");
    assert_eq!(
        frozen.behaviors.keys().cloned().collect::<Vec<_>>(),
        vec!["do".to_string(), "plan".to_string()],
        "entry + declared closure, not the whole catalog"
    );
    let entries = cfg.behaviors().unwrap();
    assert_eq!(entries["do"].mode, ContextMode::CreateSubContext);
    assert_eq!(entries["do"].llm_context["max_tool_iterations"], 7);
    assert_eq!(entries["plan"].mode, ContextMode::SwitchContext);

    // The agent edits its behaviors.
    write(
        &env.agent_root.join("behaviors/plan.toml"),
        &PLAN.replace("PLAN-V1", "PLAN-V2"),
    );
    write(&env.agent_root.join("role.md"), "I am someone else.");
    write(
        &env.agent_root.join("behaviors/review.toml"),
        &REVIEW.replace("REVIEW-V1", "REVIEW-V2"),
    );
    let systems = Arc::new(Mutex::new(Vec::new()));
    let s2 = systems.clone();
    let llm = ScriptedLlm::new(move |req, n| {
        s2.lock().unwrap().push(system_of(req));
        match n {
            0 => text("<response><report><![CDATA[one]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>"),
            1 => text("<response><next_behavior>review</next_behavior></response>"),
            _ => text("<response><report><![CDATA[reviewed]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>"),
        }
    });
    let agent = env.agent();
    let deps = frozen_deps(&env, agent.clone(), llm.clone());
    libopendan::post_input(agent.as_ref(), sd.sid(), &msg("go")).await.unwrap();
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { .. }), "{r:?}");
    libopendan::post_input(agent.as_ref(), sd.sid(), &msg("again")).await.unwrap();
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { .. }), "{r:?}");
    let systems = systems.lock().unwrap();
    assert!(systems[0].contains("I am Jarvis.") && !systems[0].contains("someone else"));
    assert!(
        systems[0].contains(&format!("PLAN-V1 for {} as plan. RULES-V1", sd.sid())),
        "{}",
        systems[0]
    );
    // E11: the same behavior's next run has the same system prefix.
    assert_eq!(systems[0], systems[1]);
    // `review` was not in the closure: frozen on first use, as it is now.
    assert!(systems[2].contains("REVIEW-V2"), "{}", systems[2]);
    let cfg = sd.config().unwrap();
    assert!(cfg.prompt.frozen.as_ref().unwrap().behaviors.contains_key("review"));
    assert!(read_worklog(&sd).iter().any(|e| matches!(
        &e.body,
        WorklogBody::ControlApplied { command, detail, .. }
            if command == "behavior_frozen" && detail["behaviors"] == json!(["review"])
    )));

    // A new session takes the catalog as it is now.
    let sd2 = env.create_work(frozen_spec("second")).await;
    let f2 = sd2.config().unwrap().prompt.frozen.unwrap();
    assert_eq!(f2.identity.role, "I am someone else.");
    assert!(f2.behaviors["plan"].prompt.system.as_ref().unwrap().contains("PLAN-V2"));
}

/// E19 (configuration side): a target without an entry mode is refused when
/// the session is frozen — there is no fallback mode.
#[tokio::test]
async fn a_behavior_without_entry_mode_cannot_be_frozen() {
    let env = Env::new();
    write_catalog(&env);
    write(
        &env.agent_root.join("behaviors/do.toml"),
        "[prompt]\nsystem = \"DO\"\n",
    );
    let agent = env.agent();
    let ch = env.channels();
    let err = create_session(&env.app_dir, frozen_spec("bad"), agent.as_ref(), APP, ch.as_ref())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("declares no entry mode"), "{err}");
    // A fork target with its own system is refused as well.
    write(
        &env.agent_root.join("behaviors/do.toml"),
        "[prompt]\nsystem = \"DO\"\n[entry]\nmode = \"fork\"\n",
    );
    let err = create_session(&env.app_dir, frozen_spec("bad"), agent.as_ref(), APP, ch.as_ref())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("fork keeps the caller's system"), "{err}");
}

/// E12: without frozen behaviors and without a readable catalog nothing is
/// guessed and nothing is inferred.
#[tokio::test]
async fn missing_frozen_behaviors_block_the_drive() {
    let env = Env::new();
    let mut spec = frozen_spec("no catalog");
    spec.freeze = false;
    let sd = env.create_work(spec).await;
    assert!(sd.config().unwrap().prompt.frozen.is_none());
    let llm = ScriptedLlm::new(|_, _| panic!("no inference"));
    let agent = env.agent();
    libopendan::post_input(agent.as_ref(), sd.sid(), &msg("go")).await.unwrap();
    let r = drive(&sd, &frozen_deps(&env, agent.clone(), llm.clone()), StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::RecoveryBlocked(_)), "{r:?}");
    assert_eq!(llm.count(), 0);
    // The catalog appears: the driver freezes at its first drive.
    write_catalog(&env);
    let llm = ScriptedLlm::new(|req, _| {
        assert!(system_of(req).contains("PLAN-V1"));
        text("<response><report><![CDATA[ok]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
    });
    let r = drive(&sd, &frozen_deps(&env, agent, llm.clone()), StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { .. }), "{r:?}");
    let cfg = sd.config().unwrap();
    assert!(cfg.prompt.frozen.is_some());
    assert_eq!(cfg.config_rev, 2);
}

/// E4: the runner only depends on the `AgentStateClient` trait. The same
/// scenario gives the same result on the file client, on a client whose
/// behaviors live in the host process, and through the forwarding stand-in
/// of the kRPC client (which exposes no AgentRoot path).
#[tokio::test]
async fn agent_state_implementations_behave_alike() {
    async fn scenario(env: &Env, agent: Arc<dyn AgentStateClient>) -> (String, SessionState, RegistryEntry) {
        let ch = env.channels();
        let mut spec = SessionTemplate::load("work", None).unwrap().spec("say hi");
        spec.prompt.llm_context = json!({ "tools": { "enabled": true } });
        spec.prompt.behavior = Some("plan".into());
        spec.prompt.initial_inputs = vec![msg("hello")];
        spec.freeze = true;
        let sd = create_session(&env.app_dir, spec, agent.as_ref(), APP, ch.as_ref())
            .await
            .unwrap();
        let system = Arc::new(Mutex::new(String::new()));
        let s2 = system.clone();
        let llm = ScriptedLlm::new(move |req, _| {
            *s2.lock().unwrap() = system_of(req);
            done("hi")
        });
        let deps = frozen_deps(env, agent.clone(), llm);
        let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
        assert!(
            matches!(r, DriveResult::TurnClosed { status: TurnStatus::Completed, .. }),
            "{r:?}"
        );
        let entry = agent.sessions().lookup(sd.sid()).await.unwrap().unwrap();
        let system = system.lock().unwrap().clone();
        (system.replace(sd.sid(), "<sid>"), sd.state().unwrap(), entry)
    }
    let simple = "[prompt]\nsystem = \"SIMPLE for {{ session.id }}\"\n";

    let fs_env = Env::new();
    write(&fs_env.agent_root.join("role.md"), "I am Jarvis.");
    write(&fs_env.agent_root.join("behaviors/plan.toml"), simple);
    let (fs_system, fs_state, fs_entry) = scenario(&fs_env, fs_env.agent()).await;

    let mem_env = Env::new();
    let catalog = MemBehaviorCatalog::new(IdentityText {
        role: "I am Jarvis.".into(),
        ..Default::default()
    });
    catalog.put("plan", toml::from_str(simple).unwrap());
    let in_process: Arc<dyn AgentStateClient> =
        Arc::new(WithBehaviors::new(mem_env.agent(), Arc::new(catalog)));
    libopendan::state::register_in_process(in_process.clone());
    let connected = libopendan::state::connect(AGENT, APP, Default::default())
        .await
        .unwrap();
    libopendan::state::unregister_in_process(AGENT);
    let (mem_system, mem_state, mem_entry) = scenario(&mem_env, connected).await;

    let fwd_env = Env::new();
    write(&fwd_env.agent_root.join("role.md"), "I am Jarvis.");
    write(&fwd_env.agent_root.join("behaviors/plan.toml"), simple);
    let forwarding: Arc<dyn AgentStateClient> = Arc::new(ForwardingStateClient::new(fwd_env.agent()));
    assert!(forwarding.agent_root().is_none());
    let (fwd_system, fwd_state, fwd_entry) = scenario(&fwd_env, forwarding).await;

    assert!(fs_system.contains("SIMPLE for <sid>") && fs_system.contains("I am Jarvis."));
    assert_eq!(fs_system, mem_system);
    assert_eq!(fs_system, fwd_system);
    for (st, e) in [(&mem_state, &mem_entry), (&fwd_state, &fwd_entry)] {
        assert_eq!(
            (st.run_state, st.outcome, st.turn_seq, st.turns_completed, st.bootstrap_done),
            (
                fs_state.run_state,
                fs_state.outcome,
                fs_state.turn_seq,
                fs_state.turns_completed,
                fs_state.bootstrap_done
            )
        );
        assert_eq!(e.status.run_state, fs_entry.status.run_state);
        assert_eq!(e.status.outcome, fs_entry.status.outcome);
        assert_eq!(e.status.report_brief.replace(&e.session_id, ""), fs_entry.status.report_brief.replace(&fs_entry.session_id, ""));
    }
}

/// `spawn({objective, report, wait})`: what `agent-session create-worksession`
/// does, as an in-process tool (the CLI form is covered by the CLI tests).
struct Spawn {
    agent: Arc<dyn AgentStateClient>,
    channels: Arc<libopendan::channel::KmsgChannels>,
    parent: String,
}

#[async_trait]
impl AgentTool for Spawn {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "spawn".into(),
            description: "create a sub session".into(),
            args_schema: json!({ "type": "object", "properties": {
                "objective": { "type": "string" }, "report": { "type": "string" },
                "wait": { "type": "boolean" }, "key": { "type": "string" },
                "interactive": { "type": "boolean" }, "post_to": { "type": "string" },
                "behavior": { "type": "string" },
                "parent_objective": { "type": "string" },
                "text": { "type": "string" } } }),
            output_schema: json!({ "type": "object" }),
            usage: None,
        }
    }

    fn calling(&self) -> CallingConventions {
        CallingConventions::ALL
    }

    async fn call(
        &self,
        _ctx: &SessionRuntimeContext,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let text = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        // `post`: answer a sub session that waits for input.
        if let Some(to) = args.get("post_to").and_then(Value::as_str) {
            let input = msg(text("text"));
            self.agent
                .sessions()
                .post_input(to, &input)
                .await
                .map_err(|e| AgentToolError::ExecFailed(e.to_string()))?;
            return Ok(AgentToolResult::from_details(json!({ "posted": to })).with_tool("spawn"));
        }
        let sub = SubSessionSpec {
            objective: text("objective"),
            report: serde_json::from_value(json!(text("report"))).unwrap_or_default(),
            key: Some(text("key")),
            interactive: args.get("interactive").and_then(Value::as_bool).unwrap_or(false),
            behavior: args.get("behavior").and_then(Value::as_str).map(str::to_string),
            ..Default::default()
        };
        let parent = if let Some(objective) = args.get("parent_objective").and_then(Value::as_str) {
            self.agent
                .sessions()
                .query(&RegistryQuery::default())
                .await
                .map_err(|error| AgentToolError::ExecFailed(error.to_string()))?
                .into_iter()
                .find(|entry| entry.objective == objective)
                .map(|entry| entry.session_id)
                .ok_or_else(|| AgentToolError::ExecFailed("parent objective not found".into()))?
        } else {
            self.parent.clone()
        };
        let sd = create_sub_session(
            self.agent.as_ref(),
            APP,
            &parent,
            sub,
            self.channels.as_ref(),
        )
        .await
        .map_err(|e| AgentToolError::ExecFailed(e.to_string()))?;
        let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(false);
        let mut r = AgentToolResult::from_details(json!({ "session_id": sd.sid(), "status": "created" }))
            .with_tool("spawn")
            .with_status(if wait { AgentToolStatus::Pending } else { AgentToolStatus::Success });
        if wait {
            r.task_id = Some(format!("session:{}", sd.sid()));
        }
        r.summary = format!("sub session {}", sd.sid());
        Ok(r)
    }
}

fn spawn_host(env: &Env, llm: Arc<dyn LlmClient>, parent: &SessionDir) -> HostDeps {
    let agent: Arc<dyn AgentStateClient> = env.agent();
    let mut xllm = agent_tool::xllm::XllmDeps::default().with_llm(llm);
    xllm.host_tools.insert(
        "spawn".into(),
        Arc::new(Spawn {
            agent: agent.clone(),
            channels: env.channels(),
            parent: parent.sid().to_string(),
        }),
    );
    HostDeps {
        who: APP.into(),
        agent,
        inputs: env.channels(),
        waker: Arc::new(libopendan::channel::PollWaker),
        xllm,
        assembler: Arc::new(libopendan::runner::DefaultAssembler::default()),
        session_cli: None,
        session_helpers: Vec::new(),
        app_tools: Vec::new(),
        context_windows: None,
        options: RunnerOptions {
            poll_interval: Duration::from_millis(50),
            max_wait: Duration::from_secs(20),
            load_hints: false,
            ..Default::default()
        },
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

fn parent_spec(objective: &str) -> libopendan::api::SessionSpec {
    let mut spec = template_spec("work", objective);
    spec.prompt.llm_context = json!({
        "tools": { "enabled": true, "tools": [ { "groupname": "bash" }, { "name": "spawn" } ] }
    });
    spec
}

fn is_child(req: &LlmInferenceRequest) -> bool {
    system_of(req).contains("child work")
}

/// E21: a parent without a queue hands work to two sub sessions and
/// replies: that closes its Turn, the session does not finish while it must
/// hear from them, their ends open its next Turn and the parent concludes
/// with its final report. Each sub session has its own lease, Turn and run;
/// the same creating call never makes a second one.
#[tokio::test]
async fn a_parent_waits_for_its_reporting_sub_sessions() {
    let env = Env::new();
    let parent = env.create_work(parent_spec("delegate and summarize")).await;
    let llm = ScriptedLlm::new(|req, _| {
        if is_child(req) {
            return done(&format!("child result of {}", if system_of(req).contains("child work A") { "A" } else { "B" }));
        }
        let all = render(&req.messages);
        let heard = ["child result of A", "child result of B"].iter().filter(|r| all.contains(*r)).count();
        if heard == 2 {
            return done("summary of both");
        }
        if heard == 1 {
            return text("one child reported, waiting for the other");
        }
        if has_tool_result(req, "s2").is_some() {
            return text("delegated, done for now");
        }
        if has_tool_result(req, "s1").is_some() {
            return tool_call("s2", "spawn", json!({ "objective": "child work B", "report": "final", "key": "b" }));
        }
        tool_call("s1", "spawn", json!({ "objective": "child work A", "report": "final", "key": "a" }))
    });
    let host = spawn_host(&env, llm.clone(), &parent);
    let out = run_session(&host, &parent, StopWhen::Finished, StopSignal::default(), false).await;
    assert!(
        matches!(&out.result, DriveResult::Finished { outcome: Some(Outcome::Succeeded), .. }),
        "{:?}",
        out.result
    );
    assert!(out.children.is_empty(), "{:?}", out.children);
    let st = parent.state().unwrap();
    assert!(st.is_finished());
    assert_eq!(st.final_report.as_ref().unwrap().report, "summary of both");
    assert!(st.turn_seq >= 2, "the reply closed the first Turn");
    assert_eq!(st.turns_completed, st.turn_seq);
    let wl = read_worklog(&parent);
    assert!(child_batches(&wl) >= 1, "the children's end opened a Turn");
    let agent = env.agent();
    let children = agent.sessions().children_of(&[parent.sid().to_string()]).await.unwrap();
    assert_eq!(children.len(), 2);
    for c in &children {
        assert_eq!(c.status.run_state, RunState::Finished);
        assert_eq!(c.origin.as_ref().unwrap().report, Some(ReportMode::Final));
        let sd = SessionDir::open(&c.location).unwrap();
        let cs = sd.state().unwrap();
        assert_eq!((cs.turn_seq, cs.turns_completed), (1, 1), "its own Turn");
        assert_eq!(sd.config().unwrap().session.input_policy, InputPolicy::None);
        assert!(sd.binding_opt().unwrap().is_some(), "bound by its own first drive");
    }
    // The same call again: the same sub session.
    let again = create_sub_session(
        agent.as_ref(),
        APP,
        parent.sid(),
        SubSessionSpec {
            objective: "child work A".into(),
            key: Some("a".into()),
            ..Default::default()
        },
        env.channels().as_ref(),
    )
    .await
    .unwrap();
    assert!(children.iter().any(|c| c.session_id == again.sid()));
    assert_eq!(
        agent.sessions().children_of(&[parent.sid().to_string()]).await.unwrap().len(),
        2
    );
}

/// E21 (`--wait`): a session follows its sub sessions outside the loop:
/// the creating call returns "still running" on `session:<sid>` at once,
/// the reply closes the Turn and keeps the run (F18), and the sub session's
/// end opens the next Turn in that same run.
#[tokio::test]
async fn a_waited_sub_session_ends_into_the_kept_run() {
    let env = Env::new();
    let parent = env.create_work(parent_spec("delegate and wait")).await;
    let llm = ScriptedLlm::new(|req, _| {
        if is_child(req) {
            return done("forty-two");
        }
        let last = last_user_text(req);
        if last.contains("forty-two") {
            assert!(last.contains("event=\"finished\""), "{last}");
            return done("the child said forty-two");
        }
        match has_tool_result(req, "s1") {
            Some(r) => {
                assert!(r.contains("still running"), "{r}");
                text("waiting for the child")
            }
            None => tool_call("s1", "spawn", json!({ "objective": "child work", "report": "final", "wait": true, "key": "w" })),
        }
    });
    let host = spawn_host(&env, llm.clone(), &parent);
    let out = run_session(&host, &parent, StopWhen::Finished, StopSignal::default(), false).await;
    assert!(
        matches!(&out.result, DriveResult::Finished { outcome: Some(Outcome::Succeeded), .. }),
        "{:?}",
        out.result
    );
    let st = parent.state().unwrap();
    assert!(st.is_finished());
    assert_eq!(st.final_report.as_ref().unwrap().report, "the child said forty-two");
    assert_eq!((st.turn_seq, st.turns_completed), (2, 2), "the reply closed Turn 1, the end opened Turn 2");
    assert_eq!(llm.count(), 4, "parent three times, child once");
    assert_eq!(parent.runs().list().unwrap().len(), 1, "one run throughout");
    assert_eq!(child_batches(&read_worklog(&parent)), 1, "the end came once, as input");
}

/// §4.11: the number of unfinished sub sessions and their nesting are
/// bounded by the parent's policy; `report = none` children are not waited
/// for.
#[tokio::test]
async fn sub_session_limits_and_unreported_children() {
    let env = Env::new();
    let mut spec = template_spec("work", "limits");
    spec.policy.max_sub_sessions = 1;
    spec.policy.max_session_depth = 1;
    let parent = env.create_work(spec).await;
    let agent = env.agent();
    let ch = env.channels();
    let sub = |key: &str, report| SubSessionSpec {
        objective: "child work".into(),
        key: Some(key.into()),
        report,
        ..Default::default()
    };
    let c1 = create_sub_session(agent.as_ref(), APP, parent.sid(), sub("1", ReportMode::None), ch.as_ref())
        .await
        .unwrap();
    let err = create_sub_session(agent.as_ref(), APP, parent.sid(), sub("2", ReportMode::Final), ch.as_ref())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("max_sub_sessions"), "{err}");
    let err = create_sub_session(agent.as_ref(), APP, c1.sid(), sub("3", ReportMode::Final), ch.as_ref())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("max_session_depth"), "{err}");
    let ccfg = c1.config().unwrap();
    assert_eq!(ccfg.session.origin.as_ref().unwrap().parent_session.as_deref(), Some(parent.sid()));
    assert_eq!(ccfg.session.driver.principal, APP);
    assert!(
        ccfg.workspace.is_none(),
        "an unbound child uses its own SessionDir"
    );
    // The parent finishes without waiting for a child that does not report.
    let llm = ScriptedLlm::new(|_, _| done("done alone"));
    let r = drive(&parent, &env.deps(llm), StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { status: TurnStatus::Completed, .. }), "{r:?}");
    assert!(parent.state().unwrap().is_finished());
}

/// E22: stopping a parent stops the sub sessions its host drives — one
/// without a queue through the driver's own stop signal.
#[tokio::test]
async fn a_stopped_parent_stops_its_sub_sessions() {
    let env = Env::new();
    let mut spec = parent_spec("delegate, then get stopped");
    spec.input_channel = Some(InputChannel::Queue);
    let parent = env.create_work(spec).await;
    let (qd, q) = (env.queue_dir.clone(), queue_of(&parent));
    let llm = ScriptedLlm::new(move |req, _| {
        if is_child(req) {
            // The child works on something long.
            return tool_call("c1", "shell", json!({ "command": "sleep 30" }));
        }
        if has_tool_result(req, "s1").is_some() {
            post_blocking(
                &qd,
                &q,
                PostedInput::control(APP, "stop-1", ControlCommand::stop(None)),
            );
            return tool_call("p1", "shell", json!({ "command": "sleep 30" }));
        }
        tool_call("s1", "spawn", json!({ "objective": "child work", "report": "final", "key": "s" }))
    });
    let host = spawn_host(&env, llm.clone(), &parent);
    let started = std::time::Instant::now();
    let out = run_session(&host, &parent, StopWhen::TurnClosed, StopSignal::default(), false).await;
    assert!(
        matches!(out.result, DriveResult::TurnClosed { status: TurnStatus::Stopped, .. }),
        "{:?}",
        out.result
    );
    assert!(started.elapsed() < Duration::from_secs(25), "nobody waited for the sleeps");
    assert_eq!(parent.state().unwrap().outcome, Some(Outcome::Stopped));
    let agent = env.agent();
    let children = agent.sessions().children_of(&[parent.sid().to_string()]).await.unwrap();
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].status.outcome, Some(Outcome::Stopped), "{:?}", children[0].status);
    assert!(out.children.is_empty());
}

/// §4.4 / E28: a stop requested by the driving process itself (SIGINT) is
/// the same stop: the running tool is interrupted, the Turn closes as
/// stopped — also for a session without a queue.
#[tokio::test]
async fn the_drivers_own_stop_signal_stops_the_session() {
    let env = Env::new();
    let sd = env.create_work(template_spec("work", "long command")).await;
    let llm = ScriptedLlm::new(|_, _| tool_call("c1", "shell", json!({ "command": "sleep 30" })));
    let mut deps = env.deps(llm);
    let stop = StopSignal::default();
    deps.stop = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(600)).await;
        stop.request();
    });
    let started = std::time::Instant::now();
    let r = drive(&sd, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { status: TurnStatus::Stopped, .. }), "{r:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
    let st = sd.state().unwrap();
    assert_eq!(st.outcome, Some(Outcome::Stopped));
    assert!(read_worklog(&sd).iter().any(|e| matches!(
        &e.body,
        WorklogBody::ControlApplied { command, .. } if command == "stop"
    )));
}

/// E14: semi-subscription state that arrives while a run executes is shown
/// as a background line at the head of the hand-over input of the context
/// being entered — one message, one receipt — and only that version is
/// cleared.
#[tokio::test]
async fn semi_state_heads_a_context_switch_input() {
    let env = Env::new();
    let mut spec = work_spec("plan, then review");
    spec.prompt.llm_context = behavior_llm_context();
    spec.prompt.behavior = Some("plan".into());
    spec.extensions.insert(
        "opendan".into(),
        json!({ "behaviors": { "review": { "mode": "switch_context" } } }),
    );
    spec.subscriptions.push(Subscription {
        id: "watch".into(),
        mode: SubscriptionMode::Semi,
        source: SubscriptionSource::ObjectEvent {
            object: "doc".into(),
            event: String::new(),
        },
        watch: Vec::new(),
    });
    let sd = env.create_work(spec).await;
    let (qd, q) = (env.queue_dir.clone(), queue_of(&sd));
    let llm = ScriptedLlm::new(move |req, n| match n {
        0 => {
            post_blocking(&qd, &q, event("doc:7", Some("watch"), "object", "doc", Some(7), "doc is at v7"));
            text("<response><next_behavior>review</next_behavior></response>")
        }
        _ => {
            let users = user_texts(req);
            let input = &users[users.len() - 1];
            assert!(
                input.starts_with("<<background_context>>") && input.contains("doc is at v7"),
                "{input}"
            );
            assert!(input.contains("hook=\"on_context_switch\""), "{input}");
            text("<response><report end=\"true\"><![CDATA[reviewed]]></report></response>")
        }
    });
    let r = drive(&sd, &env.deps(llm.clone()), StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::TurnClosed { status: TurnStatus::Completed, .. }), "{r:?}");
    let st = sd.state().unwrap();
    assert_eq!((st.turn_seq, st.turns_completed), (1, 1));
    assert!(st.pending_events.iter().all(|p| p.latest.is_none() && p.terminal.is_none()) || st.pending_events.is_empty());
    let switched = read_worklog(&sd)
        .into_iter()
        .find_map(|e| match e.body {
            WorklogBody::InputBatch { hook, events, .. }
                if hook.as_deref() == Some("on_context_switch") =>
            {
                Some(events)
            }
            _ => None,
        })
        .expect("a hand-over batch");
    assert_eq!(switched, vec!["doc:7".to_string()], "the snapshot is part of the hand-over receipt");
}

/// E22: an interactive sub session asks its parent. The parent's reply
/// closed its Turn; it hears `needs_input` as the input of its next Turn and
/// answers through the child's queue; the child goes on with the answer and
/// its end is then reported like any other.
#[tokio::test]
async fn an_interactive_sub_session_asks_its_parent() {
    let env = Env::new();
    let parent = env.create_work(parent_spec("delegate a question")).await;
    let llm = ScriptedLlm::new(|req, _| {
        let all = render(&req.messages);
        if is_child(req) {
            // Behavior loop of the child: ask, then deliver.
            return if all.contains("the color is blue") {
                text("<response><report end=\"true\" outcome=\"succeeded\"><![CDATA[painted blue]]></report></response>")
            } else {
                text("<response><report><![CDATA[which color?]]></report><next_behavior>WAIT_USER_MSG</next_behavior></response>")
            };
        }
        let u = last_user_text(req);
        if u.contains("event=\"finished\"") {
            assert!(u.contains("painted blue"), "{u}");
            return done("the child painted it blue");
        }
        if has_tool_result(req, "a1").is_some() {
            return text("answered the child");
        }
        if u.contains("event=\"needs_input\"") {
            assert!(u.contains("which color?"), "{u}");
            let child = u
                .split("source=\"session:")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .unwrap()
                .to_string();
            return tool_call("a1", "spawn", json!({ "post_to": child, "text": "the color is blue" }));
        }
        if has_tool_result(req, "s1").is_some() {
            return text("asked a child to paint");
        }
        tool_call("s1", "spawn", json!({ "objective": "child work: paint", "report": "final", "interactive": true, "behavior": "painter", "key": "i" }))
    });
    // The child's behavior comes from the agent's catalog: a behavior loop,
    // so it can wait for input.
    write(
        &env.agent_root.join("behaviors/painter.toml"),
        "[prompt]\nmode = \"behavior\"\nsystem = \"You paint things.\"\n",
    );
    let mut host = spawn_host(&env, llm.clone(), &parent);
    host.assembler = Arc::new(BehaviorAssembler::default());
    host.options.max_wait = Duration::from_secs(30);
    let agent = env.agent();
    let out = run_session(&host, &parent, StopWhen::Finished, StopSignal::default(), false).await;
    assert!(
        matches!(&out.result, DriveResult::Finished { outcome: Some(Outcome::Succeeded), .. }),
        "{:?} {:?}",
        out.result,
        parent.state().unwrap().last_error
    );
    let st = parent.state().unwrap();
    assert_eq!(st.final_report.as_ref().unwrap().report, "the child painted it blue");
    assert_eq!(st.turns_completed, st.turn_seq);
    assert!(st.turn_seq >= 2, "every reply closed a Turn: {}", st.turn_seq);
    let children = agent.sessions().children_of(&[parent.sid().to_string()]).await.unwrap();
    assert_eq!(children.len(), 1);
    let child = SessionDir::open(&children[0].location).unwrap();
    let cs = child.state().unwrap();
    // The question was delivered as a report: that reply completed the
    // child's first Turn (D2); the parent's answer is its second.
    assert_eq!((cs.turn_seq, cs.turns_completed), (2, 2));
    assert_eq!(cs.outcome, Some(Outcome::Succeeded));
    assert!(child.config().unwrap().channels.kmsg().is_some(), "interactive: it has a queue");
}

/// E21 (`--report progress`) / §4.15: progress of a sub session is kept as
/// semi-subscription state and shown before the next controlled input; what
/// needs attention is an input; and a parent replying while a reporting sub
/// session is unsettled closes its Turn and keeps its run waiting for it.
#[tokio::test]
async fn progress_is_observed_and_the_parent_waits_for_children() {
    let env = Env::new();
    write(
        &env.agent_root.join("behaviors/painter.toml"),
        "[prompt]\nmode = \"behavior\"\nsystem = \"You paint things.\"\n",
    );
    let agent: Arc<dyn AgentStateClient> = env.agent();
    let mut spec = template_spec("work", "delegate");
    spec.prompt.initial_inputs = vec![msg("go")];
    let parent = env.create_work(spec).await;
    let child = create_sub_session(
        agent.as_ref(),
        APP,
        parent.sid(),
        SubSessionSpec {
            objective: "child work: paint".into(),
            report: ReportMode::Progress,
            interactive: true,
            behavior: Some("painter".into()),
            key: Some("p".into()),
            ..Default::default()
        },
        env.channels().as_ref(),
    )
    .await
    .unwrap();
    // The child asks without delivering anything: its Turn stays open.
    let child_llm = ScriptedLlm::new(|_, _| {
        text("<response><next_behavior>WAIT_USER_MSG</next_behavior></response>")
    });
    let r = drive(
        &child,
        &frozen_deps(&env, agent.clone(), child_llm),
        StopWhen::Idle,
    )
    .await;
    assert!(
        matches!(
            r,
            DriveResult::Idle {
                run_state: RunState::Waiting,
                ..
            }
        ),
        "{r:?}"
    );
    let entry = agent.sessions().lookup(child.sid()).await.unwrap().unwrap();
    assert!(entry.status.needs_input);
    assert!(entry.status.turn_open);

    let csid = child.sid().to_string();
    let llm = ScriptedLlm::new(move |req, _| {
        let users = user_texts(req);
        let input = &users[users.len() - 1];
        assert!(
            input.starts_with("<<background_context>>")
                && input.contains(&format!("sub session {csid} is waiting")),
            "{input}"
        );
        assert!(
            input.contains("event=\"needs_input\"") && input.contains(&format!("source=\"session:{csid}\"")),
            "{input}"
        );
        text("I will come back to it")
    });
    let mut deps = env.deps(llm.clone());
    deps.options.max_wait = Duration::from_millis(300);
    let r = drive(&parent, &deps, StopWhen::TurnClosed).await;
    assert!(
        matches!(&r, DriveResult::TurnClosed { turn: 1, status: TurnStatus::Completed, .. }),
        "{r:?}"
    );
    let st = parent.state().unwrap();
    assert!(!st.is_finished() && st.open_turn.is_none() && st.live_run.is_some());
    assert_eq!(st.run_state, RunState::Waiting);
    assert_eq!(st.wait_children, vec![child.sid().to_string()]);
    assert_eq!(llm.count(), 1);
    // The same state is not delivered twice.
    let r = drive(&parent, &deps, StopWhen::TurnClosed).await;
    assert!(matches!(r, DriveResult::Idle { .. }), "{r:?}");
    assert_eq!(llm.count(), 1);
}

/// §4.6: the timer bridge only produces events through the registry; the
/// session's subscription decides that they are inputs.
#[tokio::test]
async fn the_timer_bridge_posts_subscribed_events() {
    use libopendan::bridge::{EventBridge, TimerBridge};
    let env = Env::new();
    let mut spec = template_spec("ui", "tick");
    spec.subscriptions.push(Subscription {
        id: "tick".into(),
        mode: SubscriptionMode::Active,
        source: SubscriptionSource::Timer { name: "beat".into() },
        watch: Vec::new(),
    });
    spec.extensions
        .insert("opendan".into(), json!({ "timers": { "beat": { "every_secs": 1 } } }));
    let sd = env.create_work(spec).await;
    let agent: Arc<dyn AgentStateClient> = env.agent();
    let bridge = TimerBridge { agent: agent.clone(), who: APP.into() };
    let cfg = sd.config().unwrap();
    assert!(bridge.wants(&cfg));
    let task = tokio::spawn(async move { bridge.run(cfg).await });
    tokio::time::sleep(Duration::from_millis(2300)).await;
    task.abort();
    let llm = ScriptedLlm::new(|req, _| {
        let u = last_user_text(req);
        assert!(u.contains("source=\"timer:beat\"") && u.contains("event=\"fired\""), "{u}");
        text("tock")
    });
    let r = drive(&sd, &env.deps(llm.clone()), StopWhen::TurnClosed).await;
    assert!(
        matches!(
            r,
            DriveResult::TurnClosed {
                status: TurnStatus::Completed,
                ..
            }
        ),
        "{r:?}"
    );
    assert_eq!(llm.count(), 1);
}

#[tokio::test]
async fn a_waited_child_hands_the_workspace_back_to_its_parent() {
    let env = Env::new();
    let directory = env.root.join("shared-project");
    std::fs::create_dir(&directory).unwrap();
    let mut spec = parent_spec("delegate within one workspace and wait");
    spec.workspace = Some(env.workspace(&directory).await);
    let parent = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|req, _| {
        if is_child(req) {
            if has_tool_result(req, "child-write").is_some() {
                return done("child updated the project");
            }
            return tool_call(
                "child-write",
                "shell",
                json!({"command":"echo child > \"$OPENDAN_WORKSPACE_DIR/handover.txt\""}),
            );
        }
        if has_tool_result(req, "parent-write").is_some() {
            return done("parent completed the project");
        }
        // The child's end is the parent's input.
        if last_user_text(req).contains("child updated the project") {
            return tool_call(
                "parent-write",
                "shell",
                json!({"command":"echo parent >> \"$OPENDAN_WORKSPACE_DIR/handover.txt\""}),
            );
        }
        match has_tool_result(req, "delegate") {
            Some(result) => {
                assert!(result.contains("still running"), "{result}");
                text("waiting for the child")
            }
            None => tool_call(
                "delegate",
                "spawn",
                json!({
                    "objective":"child work", "report":"final", "wait":true, "key":"handover",
                }),
            ),
        }
    });
    let mut host = spawn_host(&env, llm.clone(), &parent);
    host.options.max_wait = Duration::from_millis(100);
    let parent_deps = host.runner_deps(&parent, StopSignal::default()).await.unwrap();
    // The reply closes Turn 1; the run waits for the child.
    let waiting = drive(&parent, &parent_deps, StopWhen::TurnClosed).await;
    assert!(
        matches!(waiting, DriveResult::TurnClosed { turn: 1, .. }),
        "{waiting:?}"
    );
    let children = host
        .agent
        .sessions()
        .children_of(&[parent.sid().into()])
        .await
        .unwrap();
    assert_eq!(children.len(), 1);
    let child = SessionDir::open(&children[0].location).unwrap();
    assert_eq!(
        parent.config().unwrap().workspace,
        child.config().unwrap().workspace
    );
    let child_deps = host.runner_deps(&child, StopSignal::default()).await.unwrap();
    let lease = parent
        .acquire(parent_deps.holder())
        .unwrap()
        .into_result("parent")
        .unwrap();
    assert!(matches!(
        drive(&child, &child_deps, StopWhen::Finished).await,
        DriveResult::Busy { .. }
    ));
    let run_id = parent.state().unwrap().live_run.unwrap().run_id;
    let original = parent.runs().record(&run_id).unwrap();
    // A background command of the parent's run (not a sub session it
    // delegated to): the hand-over is not safe.
    let mut unsafe_record = original.clone();
    unsafe_record.host.as_mut().unwrap().extra["tasks"] =
        serde_json::json!(["local:shell:unresolved-background-write"]);
    {
        let _run_lock = parent.runs().try_lock(&run_id).unwrap().unwrap();
        parent.runs().store().write_record(&unsafe_record).unwrap();
    }
    drop(lease);
    assert!(matches!(
        drive(&child, &child_deps, StopWhen::Finished).await,
        DriveResult::Busy { .. }
    ));
    assert_eq!(llm.count(), 2);
    // The command ended: its execution directory recorded the exit, even
    // though the run still lists it and nobody read its end.
    let exec = parent
        .runs()
        .dir()
        .join(&run_id)
        .join("exec")
        .join("unresolved-background-write");
    std::fs::create_dir_all(&exec).unwrap();
    std::fs::write(exec.join("exit"), "0").unwrap();
    let child_result = drive(&child, &child_deps, StopWhen::Finished).await;
    assert!(
        matches!(
            child_result,
            DriveResult::Finished {
                outcome: Some(Outcome::Succeeded),
                ..
            }
        ),
        "{child_result:?}"
    );
    {
        let _lease = parent
            .acquire(parent_deps.holder())
            .unwrap()
            .into_result("parent")
            .unwrap();
        let _run_lock = parent.runs().try_lock(&run_id).unwrap().unwrap();
        parent.runs().store().write_record(&original).unwrap();
    }
    let result = drive(&parent, &parent_deps, StopWhen::TurnClosed).await;
    assert!(
        matches!(
            result,
            DriveResult::TurnClosed {
                status: TurnStatus::Completed,
                ..
            }
        ),
        "{result:?}"
    );
    assert_eq!(
        std::fs::read_to_string(directory.join("handover.txt")).unwrap(),
        "child\nparent\n"
    );
    assert_eq!(llm.count(), 6);
}

/// A Work stopped before it ever ran ends as stopped while another writer
/// holds its workspace.
#[tokio::test]
async fn an_unstarted_work_stops_while_its_workspace_is_busy() {
    let env = Env::new();
    let directory = env.root.join("shared-project");
    std::fs::create_dir(&directory).unwrap();
    let mut spec = template_spec("work", "never started");
    spec.workspace = Some(env.workspace(&directory).await);
    let sd = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|_, _| text("a stopped Work does not infer"));
    let mut deps = env.deps(llm.clone());
    let workspace = sd.config().unwrap().workspace.unwrap().workspace_id;
    let _writer = env
        .agent()
        .locks()
        .acquire(&format!("workspace:{workspace}"), deps.holder())
        .unwrap()
        .into_result("writer")
        .unwrap();
    let busy = drive(&sd, &deps, StopWhen::Finished).await;
    assert!(matches!(busy, DriveResult::Busy { .. }), "{busy:?}");
    let stop = StopSignal::default();
    stop.request();
    deps.stop = stop;
    let r = drive(&sd, &deps, StopWhen::Finished).await;
    assert!(
        matches!(r, DriveResult::Finished { outcome: Some(Outcome::Stopped), .. }),
        "{r:?}"
    );
    assert_eq!(sd.state().unwrap().outcome, Some(Outcome::Stopped));
    assert_eq!(llm.count(), 0);
}

#[tokio::test]
async fn the_host_completes_a_workspace_delegation_chain_without_wait_timeouts() {
    let env = Env::new();
    let directory = env.root.join("shared-project");
    std::fs::create_dir(&directory).unwrap();
    let mut spec = parent_spec("root work");
    spec.workspace = Some(env.workspace(&directory).await);
    let parent = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|req, _| {
        let system = system_of(req);
        if system.contains("grandchild work") {
            return if has_tool_result(req, "write-c").is_some() {
                done("grandchild finished")
            } else {
                tool_call(
                    "write-c",
                    "shell",
                    json!({"command":"echo grandchild > \"$OPENDAN_WORKSPACE_DIR/handover.txt\""}),
                )
            };
        }
        let (delegate, write, objective, command, answer, sub_answer) = if system.contains("child work") {
            (
                "delegate-c",
                "write-b",
                "grandchild work",
                "echo child >> \"$OPENDAN_WORKSPACE_DIR/handover.txt\"",
                "child finished",
                "grandchild finished",
            )
        } else {
            (
                "delegate-b",
                "write-a",
                "child work",
                "echo parent >> \"$OPENDAN_WORKSPACE_DIR/handover.txt\"",
                "parent finished",
                "child finished",
            )
        };
        if has_tool_result(req, write).is_some() {
            return done(answer);
        }
        // The sub session's end is this session's input.
        if last_user_text(req).contains(sub_answer) {
            return tool_call(write, "shell", json!({"command":command}));
        }
        if has_tool_result(req, delegate).is_some() {
            return text("waiting for the sub session");
        }
        tool_call(
            delegate,
            "spawn",
            json!({"objective":objective,"report":"final","wait":true,"key":delegate,
                "parent_objective": if system.contains("child work") { Some("child work") } else { None },
            }),
        )
    });
    let mut host = spawn_host(&env, llm.clone(), &parent);
    host.options.max_wait = RunnerOptions::default().max_wait;
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        run_session(
            &host,
            &parent,
            StopWhen::Finished,
            StopSignal::default(),
            false,
        ),
    )
    .await;
    let result = result.expect("workspace handoff must not wait for max_wait");
    assert!(
        matches!(
            result.result,
            DriveResult::Finished {
                outcome: Some(Outcome::Succeeded),
                ..
            }
        ),
        "{result:?}"
    );
    assert!(result.children.is_empty(), "{result:?}");
    assert_eq!(
        std::fs::read_to_string(directory.join("handover.txt")).unwrap(),
        "grandchild\nchild\nparent\n"
    );
    assert_eq!(llm.count(), 10);
}

#[tokio::test]
async fn stopping_a_workspace_handoff_interrupts_the_child_and_parent() {
    let env = Env::new();
    let directory = env.root.join("shared-project");
    std::fs::create_dir(&directory).unwrap();
    let mut spec = parent_spec("wait for child until stopped");
    spec.workspace = Some(env.workspace(&directory).await);
    let parent = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|req, _| {
        if is_child(req) {
            return tool_call(
                "child-long-write",
                "shell",
                json!({"command":"touch \"$OPENDAN_WORKSPACE_DIR/child-started\"; sleep 30"}),
            );
        }
        if has_tool_result(req, "delegate").is_some() {
            return text("waiting for the child");
        }
        tool_call(
            "delegate",
            "spawn",
            json!({"objective":"child work","wait":true,"report":"final","key":"cancel"}),
        )
    });
    let mut host = spawn_host(&env, llm, &parent);
    host.options.max_wait = RunnerOptions::default().max_wait;
    let stop = StopSignal::default();
    let child_stop = stop.clone();
    let driven = parent.clone();
    let run = tokio::spawn(async move {
        run_session(&host, &driven, StopWhen::Finished, child_stop, false).await
    });
    for _ in 0..100 {
        if directory.join("child-started").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(directory.join("child-started").exists());
    stop.request();
    let result = tokio::time::timeout(Duration::from_secs(3), run)
        .await
        .expect("stop cannot wait for the handoff timeout")
        .unwrap();
    // The reply closed the parent's Turn while the child worked: the stop
    // finishes the waiting session.
    assert!(
        matches!(
            result.result,
            DriveResult::Finished { outcome: Some(Outcome::Stopped), .. }
                | DriveResult::TurnClosed { status: TurnStatus::Stopped, .. }
        ),
        "{result:?}"
    );
    assert_eq!(parent.state().unwrap().outcome, Some(Outcome::Stopped));
    assert!(result.children.is_empty(), "{result:?}");
}

fn skill_names(sd: &SessionDir) -> Vec<String> {
    sd.config()
        .unwrap()
        .prompt
        .frozen
        .map(|f| f.cmd_skills.into_iter().map(|c| c.name).collect())
        .unwrap_or_default()
}

async fn system_text_of(sd: &SessionDir) -> String {
    use libopendan::runner::SessionAssembler;
    BehaviorAssembler::default()
        .system_text(&sd.config().unwrap(), None)
        .await
        .unwrap()
}

/// A plan chooses manuals for its Todos and takes none itself (skills system TODO S07): the names given to it are
/// candidates it sees once, its prompt has no `## Commands`, and work it creates gets only what is named for it.
#[tokio::test]
async fn a_plan_sees_candidates_and_hands_on_nothing() {
    use libopendan::runner::{InputMaterial, SessionAssembler};
    let env = Env::new();
    write_catalog(&env);
    write(
        &env.agent_root.join("behaviors/planner.toml"),
        "[prompt]\nmode = \"function_call\"\nsystem = \"PLANNER\"\n[capabilities]\ncmd_skills = \"candidates\"\n",
    );
    write(&env.agent_root.join("cmd_skills/admin/SKILL.md"), "---\ndescription: settings <and> diagnosis\n---\nADMIN manual");
    write(&env.agent_root.join("cmd_skills/image/SKILL.md"), "---\ndescription: images\n---\nIMAGE manual");
    write(&env.agent_root.join("cmd_skills/off/SKILL.md"), "---\ndescription: off\n---\nOFF manual");
    libopendan::skills::set_enabled(&env.agent_root, SkillKind::Work, "off", false, None, APP).unwrap();
    let agent = env.agent();
    let ch = env.channels();
    let mut ui = frozen_spec("conversation");
    ui.policy.max_sub_sessions = 32;
    ui.policy.max_session_depth = 4;
    let ui = env.create_work(ui).await;
    let sub = |key: &str, behavior: Option<&str>, names: Option<&[&str]>| SubSessionSpec {
        objective: "child".into(),
        key: Some(key.into()),
        behavior: behavior.map(str::to_string),
        cmd_skills: names.map(|n| n.iter().map(|s| s.to_string()).collect()),
        report: ReportMode::None,
        ..Default::default()
    };
    let plan = create_sub_session(agent.as_ref(), APP, ui.sid(), sub("plan", Some("planner"), Some(&["admin", "image"])), ch.as_ref()).await.unwrap();
    let cfg = plan.config().unwrap();
    let frozen = cfg.prompt.frozen.clone().unwrap();
    assert!(frozen.cmd_skills.is_empty() && cfg.prompt.cmd_skills.is_empty(), "a plan freezes no manual");
    assert_eq!(frozen.skill_candidates.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["admin", "image"]);
    assert!(!system_text_of(&plan).await.contains("## Commands"));
    assert!(libopendan::skills::load_state(&env.agent_root).unwrap().usage.is_empty(), "a plan is not counted as work done with or without a manual");

    // Its first input names them; later inputs do not repeat them.
    let material = InputMaterial { hook: "on_init".into(), runtime_status: json!({"kind": "native"}), ..Default::default() };
    let mut state = plan.state().unwrap();
    let first = BehaviorAssembler::default().render_input(&cfg, &state, &cfg.prompt.templates, &material).await.unwrap().unwrap_or_default();
    assert!(first.contains("<skill_candidates>\n- admin: settings &lt;and&gt; diagnosis\n- image: images\n</skill_candidates>"), "{first}");
    state.bootstrap_done = true;
    let later = BehaviorAssembler::default().render_input(&cfg, &state, &cfg.prompt.templates, &material).await.unwrap().unwrap_or_default();
    assert!(!later.contains("skill_candidates"), "{later}");

    // A disabled candidate is left out without a word; one named for a work is refused.
    let err = create_sub_session(agent.as_ref(), APP, ui.sid(), sub("plan-off", Some("planner"), Some(&["off"])), ch.as_ref()).await.unwrap_err();
    assert!(err.to_string().contains("work skill `off` is off: disabled by owner"), "{err}");

    // The plan's work: nothing is inherited, a Todo's choice is all it gets.
    let bare = create_sub_session(agent.as_ref(), APP, plan.sid(), sub("t1", Some("do"), None), ch.as_ref()).await.unwrap();
    assert!(skill_names(&bare).is_empty(), "no --skill, no manual");
    let chosen = create_sub_session(agent.as_ref(), APP, plan.sid(), sub("t2", Some("do"), Some(&["image"])), ch.as_ref()).await.unwrap();
    assert_eq!(skill_names(&chosen), ["image"]);
    let usage = libopendan::skills::load_state(&env.agent_root).unwrap().usage;
    assert_eq!(usage[libopendan::skills::USAGE_NONE].recent_sessions, [bare.sid().to_string()]);
    assert_eq!(usage["work:image"].frozen, 1);
}

/// A work runs on the LLM usecase its creator chose, over its behavior's (prompt review TODO §5 M1): never
/// inherited, refused for a plan, and only an LLM usecase name.
#[tokio::test]
async fn a_work_runs_on_the_usecase_its_creator_chose() {
    let env = Env::new();
    write_catalog(&env);
    write(
        &env.agent_root.join("behaviors/worker.toml"),
        "[prompt]\nmode = \"function_call\"\nsystem = \"WORKER\"\n[model]\npreferred = \"llm.chat\"\n",
    );
    write(
        &env.agent_root.join("behaviors/planner.toml"),
        "[prompt]\nmode = \"function_call\"\nsystem = \"PLANNER\"\n[model]\npreferred = \"llm.plan\"\n",
    );
    let agent = env.agent();
    let ch = env.channels();
    let mut ui = frozen_spec("conversation");
    ui.prompt.llm_context = json!({ "model": "llm.chat", "tools": { "enabled": true } });
    ui.policy.max_sub_sessions = 32;
    ui.policy.max_session_depth = 4;
    let ui = env.create_work(ui).await;
    let sub = |key: &str, behavior: &str, model: Option<&str>| SubSessionSpec {
        objective: "child work".into(),
        key: Some(key.into()),
        msgs: vec!["go".into()],
        behavior: Some(behavior.into()),
        model: model.map(str::to_string),
        report: ReportMode::None,
        ..Default::default()
    };
    let models = Arc::new(Mutex::new(Vec::new()));
    let seen = models.clone();
    let llm = ScriptedLlm::new(move |req, _| {
        seen.lock().unwrap().push(req.model_alias.clone());
        done("ok")
    });
    let deps = frozen_deps(&env, agent.clone(), llm);

    let code = create_sub_session(agent.as_ref(), APP, ui.sid(), sub("code", "worker", Some("llm.code")), ch.as_ref())
        .await
        .unwrap();
    assert_eq!(code.config().unwrap().session.model.as_deref(), Some("llm.code"));
    let plain = create_sub_session(agent.as_ref(), APP, ui.sid(), sub("plain", "worker", None), ch.as_ref())
        .await
        .unwrap();
    for sd in [&code, &plain] {
        let r = drive(sd, &deps, StopWhen::Finished).await;
        assert!(r.is_finished(), "{r:?}");
    }
    assert_eq!(*models.lock().unwrap(), ["llm.code", "llm.chat"], "the chosen usecase, else the behavior's");

    // Work split off a work starts from its behavior's model again.
    let split = create_sub_session(agent.as_ref(), APP, code.sid(), sub("split", "worker", None), ch.as_ref())
        .await
        .unwrap();
    assert_eq!(split.config().unwrap().session.model, None);

    // A plan keeps its own model; the plan's model, the fallback and anything but a usecase name are refused.
    let err = create_sub_session(agent.as_ref(), APP, ui.sid(), sub("plan", "planner", Some("llm.code")), ch.as_ref())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("`planner` is a plan"), "{err}");
    for bad in ["llm.plan", "llm.fallback", "gpt-6@openai", "llm.code.x", "code"] {
        let key = format!("bad-{bad}");
        let err = create_sub_session(agent.as_ref(), APP, ui.sid(), sub(&key, "worker", Some(bad)), ch.as_ref())
            .await
            .unwrap_err();
        assert!(err.to_string().contains(&format!("--model {bad}")), "{bad}: {err}");
    }
}

/// A Zone host's sessions name the objects they start from (agent-object-url TODO A5): stable lines in the
/// system text, before the commands; a host whose `read` cannot reach objects names none.
#[tokio::test]
async fn zone_sessions_name_the_objects_they_start_from() {
    use libopendan::runner::{DefaultAssembler, SessionAssembler};
    let env = Env::new();
    write_catalog(&env);
    let ui = env.create_work(frozen_spec("conversation")).await;
    let cfg = ui.config().unwrap();
    let zone = BehaviorAssembler::new(DefaultAssembler { known_objects: true, ..Default::default() });
    let system = zone.system_text(&cfg, None).await.unwrap();
    let agent = name_lib::DID::from_str(&cfg.session.agent_did).unwrap();
    for line in [
        "## Objects\n".to_string(),
        format!("- obj://{} — you: your sessions, workspaces, goals and artifacts", agent.to_host_name()),
        format!("- obj://{}/sessions/{} — this session", agent.to_host_name(), ui.sid()),
        format!("- obj://msg-center/owners/{}/sessions — your message sessions", agent.to_string()),
    ] {
        assert!(system.contains(&line), "missing `{line}` in {system}");
    }
    assert_eq!(system, zone.system_text(&cfg, None).await.unwrap(), "stable for the session");
    assert!(!system_text_of(&ui).await.contains("## Objects"));
}

/// cmd_skills (opendan-builtin-cmd-skills-todo I01–I04): a work session
/// takes the manuals chosen when it is created — known names, each once, at
/// most 8 — frozen in that order and rendered as `## Commands` without
/// their front matter. A Work's sub session inherits its choice, a
/// conversation's manual is never inherited, a Todo's `--skill` replaces
/// it. Installing, changing or removing a manual reaches new sessions only.
#[tokio::test]
async fn work_sessions_take_the_cmd_skills_chosen_at_creation() {
    let env = Env::new();
    write_catalog(&env);
    write(&env.agent_root.join("behaviors/explore.toml"), "[prompt]\nmode = \"behavior\"\nsystem = \"EXPLORE\"\n");
    write(
        &env.agent_root.join("cmd_skills/admin/SKILL.md"),
        "---\nname: admin\ndescription: settings and diagnosis\nrequires: the buckyos command\n---\nADMIN-V1 manual\n",
    );
    write(&env.agent_root.join("cmd_skills/image/SKILL.md"), "---\ndescription: images\n---\nIMAGE-V1 manual");
    write(&env.agent_root.join("cmd_skills/ui_core/SKILL.md"), "---\nscope: ui\n---\nUI manual");
    let agent = env.agent();
    let ch = env.channels();
    let listed = agent.behaviors().skills(Some(SkillKind::Work)).await.unwrap();
    assert_eq!(listed.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["admin", "image", "ui_core"]);
    assert_eq!(listed[0].description, "settings and diagnosis");
    assert_eq!(listed[0].requires, "the buckyos command");

    let mut ui = frozen_spec("conversation");
    ui.prompt.cmd_skills = vec!["ui_core".into()];
    ui.policy.max_sub_sessions = 32;
    ui.policy.max_session_depth = 4;
    let ui = env.create_work(ui).await;
    assert!(system_text_of(&ui).await.contains("## Commands\nUI manual"), "a UI's one manual is its text");
    let sub = |key: &str, names: Option<&[&str]>| SubSessionSpec {
        objective: "child work".into(),
        key: Some(key.into()),
        cmd_skills: names.map(|n| n.iter().map(|s| s.to_string()).collect()),
        report: ReportMode::None,
        ..Default::default()
    };
    let create = |key: &'static str, parent: String, names: Option<&'static [&'static str]>| {
        let agent = agent.clone();
        let ch = ch.clone();
        async move { create_sub_session(agent.as_ref(), APP, &parent, sub(key, names), ch.as_ref()).await }
    };

    let w1 = create("w1", ui.sid().into(), Some(&["admin", "image"])).await.unwrap();
    assert_eq!(skill_names(&w1), ["admin", "image"]);
    let system = system_text_of(&w1).await;
    let (admin, image) = (system.find("### admin\nADMIN-V1 manual").unwrap(), system.find("### image\nIMAGE-V1 manual").unwrap());
    assert!(admin < image, "in the order chosen: {system}");
    assert!(system.contains("## Commands\nThe manuals below were chosen for this session"), "{system}");
    assert!(!system.contains("settings and diagnosis") && !system.contains("UI manual"), "{system}");

    let plain = create("w0", ui.sid().into(), None).await.unwrap();
    assert!(skill_names(&plain).is_empty(), "a conversation's manual is not a Work's");
    assert!(!system_text_of(&plain).await.contains("## Commands"));

    let err = create("bad1", ui.sid().into(), Some(&["nope"])).await.unwrap_err();
    assert!(err.to_string().contains("no work skill `nope`"), "{err}");
    let err = create("bad2", ui.sid().into(), Some(&["a", "b", "c", "d", "e", "f", "g", "h", "i"])).await.unwrap_err();
    assert!(err.to_string().contains("at most 8"), "{err}");
    let err = create("bad3", ui.sid().into(), Some(&["admin", "admin"])).await.unwrap_err();
    assert!(err.to_string().contains("named twice"), "{err}");

    // A Work hands its choice on; an explicit choice replaces it.
    let w2 = create("w2", w1.sid().into(), None).await.unwrap();
    assert_eq!(skill_names(&w2), ["admin", "image"]);
    let w3 = create("w3", w1.sid().into(), Some(&["image"])).await.unwrap();
    assert_eq!(skill_names(&w3), ["image"]);

    // A Todo's skills go to its exploration; without any it inherits.
    let store = libopendan::todos::store_of(&w1);
    let todo = |title: &str, skills: Vec<String>| libopendan::todos::NewTodo {
        title: title.into(),
        content: "look".into(),
        mode: libopendan::todos::TodoMode::Explore,
        accept: Vec::new(),
        scope: None,
        evidence: Vec::new(),
        skills,
        after: Some(Vec::new()),
        batch: None,
        runtime_id: None,
        workspace: None,
        model: None,
        behavior: None,
    };
    let t1 = store.update(|l| l.add(todo("with", vec!["image".into()]), 1)).unwrap();
    let t2 = store.update(|l| l.add(todo("without", Vec::new()), 1)).unwrap();
    let opts = libopendan::todos::DispatchOptions::default();
    let dispatched = |s: libopendan::todos::Scheduled| match s {
        libopendan::todos::Scheduled::Dispatched(d) => d.path,
        other => panic!("not dispatched: {other:?}"),
    };
    let d1 = dispatched(libopendan::todos::dispatch(agent.as_ref(), APP, ch.as_ref(), &w1, &t1, &opts).await.unwrap());
    let d2 = dispatched(libopendan::todos::dispatch(agent.as_ref(), APP, ch.as_ref(), &w1, &t2, &opts).await.unwrap());
    assert_eq!(skill_names(&SessionDir::open(&d1).unwrap()), ["image"]);
    assert_eq!(skill_names(&SessionDir::open(&d2).unwrap()), ["admin", "image"]);

    // Changing a manual: the running Work keeps its frozen text.
    write(&env.agent_root.join("cmd_skills/admin/SKILL.md"), "ADMIN-V2 manual");
    assert!(system_text_of(&w1).await.contains("ADMIN-V1 manual"));
    let w4 = create("w4", ui.sid().into(), Some(&["admin"])).await.unwrap();
    assert!(system_text_of(&w4).await.contains("ADMIN-V2 manual"));

    // Install / remove: new sessions see the change, earlier ones keep theirs.
    use base64::Engine;
    let pkg = libopendan::skills::SkillPackage {
        package: "extra-skills".into(),
        version: "1.0.0".into(),
        pikg: None,
        imported_from: None,
        files: [(
            "cmd_skills/extra/SKILL.md".to_string(),
            libopendan::skills::SkillFile {
                content: base64::engine::general_purpose::STANDARD.encode("---\ndescription: extra\n---\nEXTRA manual"),
            },
        )]
        .into_iter()
        .collect(),
    };
    let r = libopendan::skills::install(&env.agent_root, &pkg, false, APP, None).unwrap();
    assert_eq!(r.skills[0].origin, "installed");
    let w5 = create("w5", ui.sid().into(), Some(&["admin", "extra"])).await.unwrap();
    assert!(system_text_of(&w5).await.contains("### extra\nEXTRA manual"));
    libopendan::skills::remove(&env.agent_root, SkillKind::Work, "extra", APP).unwrap();
    let err = create("w6", ui.sid().into(), Some(&["extra"])).await.unwrap_err();
    assert!(err.to_string().contains("no work skill `extra`"), "{err}");
    assert!(system_text_of(&w5).await.contains("EXTRA manual"), "frozen before the removal");
    // An inherited manual removed since is left out, not an error.
    let w7 = create("w7", w5.sid().into(), None).await.unwrap();
    assert_eq!(skill_names(&w7), ["admin"]);
}

/// What a prompt shows of objects (prompt mechanics TODO E1–E4): `<runtime>` is readable lines (no time, no probe
/// fields), a plan keeps its `<runtimes>` table, and template variables placed whole render as text.
#[tokio::test]
async fn the_runtime_block_and_template_objects_read_as_text() {
    use libopendan::runner::{DefaultAssembler, InputMaterial, SessionAssembler};
    let env = Env::new();
    let sd = env.create_work(work_spec("readable objects")).await;
    let cfg = sd.config().unwrap();
    let mut state = sd.state().unwrap();
    let status = json!({
        "id": "rt-native", "kind": "native", "os": "linux", "arch": "x86_64", "platform": "linux",
        // A status of an earlier release still says the declared environment: not shown.
        "hostname": "pve", "cwd": "/s", "shell": "/usr/bin/bash", "shell_kind": "bash", "baseline": "standard",
        "tools": ["bash"], "current_time": "2026-11-26T10:00:00-1000", "timezone": "HST",
        "workspace": { "workspace_id": "ws-1", "runtime_id": "host", "directory": "/w", "access": "read_only", "same_runtime": true },
        "runtimes": {
            "view": "all", "working": "host",
            "private": { "id": "private", "os": "linux", "available": true, "computer": "none", "desc": "the agent's own container" },
            "lines": ["- host: Owner PC — native; macos; available; computer: none [owner default]"],
        },
    });
    let mut material = InputMaterial { hook: HOOK_ON_INIT.into(), runtime_status: status, ..Default::default() };
    let assembler = DefaultAssembler::default();
    let text = assembler.render_input(&cfg, &state, &InputTemplates::default(), &material).await.unwrap().unwrap();
    assert!(text.contains(concat!(
        "<runtime>\n",
        "- your working runtime `host` (linux): commands run here on pve, cwd /s, shell bash\n",
        "- your private runtime `private` (linux, available): the agent's own container\n",
        "- workspace ws-1 at /w on runtime host (read only; on this runtime: cd there or use absolute paths)\n",
        "</runtime>\n<runtimes>\n- host: Owner PC — native; macos; available; computer: none [owner default]\n</runtimes>\n",
    )), "{text}");
    assert!(!text.contains("current_time") && !text.contains("x86_64") && !text.contains('{'), "{text}");

    // A hand-over: the submission stays JSON; objects placed whole read as text.
    state.internal_continuation = Some("plan".into());
    state.process_result = Some(json!({ "behavior": "check", "status": "ok", "result": "done", "submission": { "answer": 42 } }));
    material.hook = HOOK_ON_CONTEXT_SWITCH.into();
    let templates = InputTemplates {
        on_context_switch: Some("{{ handover.process_result }}|{{ handover.process_result.submission }}|{{ input }}\n{{ runtime.status }}".into()),
        ..Default::default()
    };
    let text = assembler.render_input(&cfg, &state, &templates, &material).await.unwrap().unwrap();
    assert!(text.starts_with("status: ok|{\"answer\":42}|\n- your working runtime `host` (linux)"), "{text}");
    let builtin = assembler.render_input(&cfg, &state, &InputTemplates::default(), &material).await.unwrap().unwrap();
    assert!(builtin.contains("<process_result behavior=\"check\" status=\"ok\">{\"answer\":42}</process_result>"), "{builtin}");
}
