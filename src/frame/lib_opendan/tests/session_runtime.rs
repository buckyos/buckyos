//! Session runtime and workspace decoupled (primary-runtime TODO §3–§6):
//! the session-runtime is chosen without the workspace, the session works
//! in its own directory, cmd_skills follow the session-runtime's platform
//! (nothing else), Session processes reach AgentService with a session token, and
//! files move between the session's runtimes by a verified copy.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use libopendan::api::{create_session, create_sub_session, SubSessionSpec, SubWorkspace};
use libopendan::protocol::*;
use libopendan::runner::{drive, StopWhen};
use libopendan::session_context::{is_session_method, HelperOutput, SessionService, TokenKey};
use libopendan::state::AgentStateClient;
use libopendan::transfer::{copy, request_cancel, status, CopyRequest, Endpoint, TransferState};
use libopendan::OpenDanError;
use serde_json::json;

fn lab(default: bool) -> RuntimeRegister {
    RuntimeRegister {
        runtime_id: "lab".into(),
        connector: RuntimeConnector::node("did:dev:lab", AGENT),
        name: "Lab node".into(),
        desc: String::new(),
        enabled: true,
        default,
        grant: RuntimeGrant { roots: vec!["/lab".into()], ..Default::default() },
    }
}

fn skill(env: &Env, name: &str, front: &str) {
    let dir = env.agent_root.join("cmd_skills").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {name} things\n{front}---\nRun `{name}`.\n"),
    )
    .unwrap();
}

#[tokio::test]
async fn native_owner_alias_freezes_to_private_and_keeps_workspace_local() {
    let env = Env::new();
    let agent = env.agent();
    let mut runtimes = builtin_runtimes(&Default::default(), AGENT, &PrivateRuntimeInfo::default());
    runtimes.truncate(1);
    runtimes[0].default = true;
    runtimes[0].connector = RuntimeConnector::Native { aliases: vec!["host".into()], computer: None };
    agent.runtimes().ensure_builtin(&runtimes, APP).await.unwrap();
    let workspace = agent.workspaces().create(&WorkspaceCreate {
        operation_id: "native-alias".into(), name: "Native workspace".into(), description: String::new(),
        url: None, location: WorkspaceLocation { runtime_id: "host".into(), directory: env.root.join("native-workspace") },
        usage: WorkspaceUsage::Private, source_session: None, policy_ref: None,
    }, APP).await.unwrap();
    assert_eq!(workspace.location.runtime_id, "private");
    let mut spec = work_spec("owner work locally");
    spec.runtime.requirement.runtime_id = Some("host".into());
    spec.workspace = Some(WorkspaceRef { workspace_id: workspace.workspace_id, access: WorkspaceAccess::ReadWrite });
    let sd = env.create_work(spec).await;
    let cfg = sd.config().unwrap();
    assert_eq!(cfg.runtime.runtime_id(), "private");
    assert!(!cfg.runtime.is_node());
    let mut chat = cfg.clone();
    chat.session.policy.runtime_view = RuntimeView::Chat;
    let view = libopendan::runtime::runtimes_view(agent.as_ref(), &chat).await;
    assert_eq!(view["private"]["id"], "private");
    assert_eq!(view["owner_default"]["id"], "private");
    assert_eq!(libopendan::runtime::workspace_view(&cfg).unwrap()["same_runtime"], true);
}

/// A device issued for one work directory: the agent's directory goes under
/// that root when the account home lies outside it; a runtime that does not
/// allow creating directories is refused when the session is created.
#[tokio::test]
async fn a_node_session_is_placed_where_it_can_be_or_refused_at_creation() {
    let env = Env::new();
    let agent = env.agent();
    mock_node(&["/lab"], "/home/u");
    agent.runtimes().register(&lab(true), APP).await.unwrap();
    let mut spec = work_spec("on the lab");
    spec.runtime.requirement.runtime_id = Some("lab".into());
    let sd = env.create_work(spec.clone()).await;
    assert_eq!(sd.config().unwrap().runtime.runtime_id(), "lab");
    let record = agent.runtimes().lookup("lab").await.unwrap().unwrap();
    let target = libopendan::runtime::open_node_target(&record, &env.root.join("ops")).await.unwrap();
    assert_eq!(
        libopendan::runtime::node_agent_dir(&target, "lab", agent.agent_id()).unwrap(),
        format!("/lab/.opendan/{}", agent.agent_id())
    );

    mock_node_with_caps(&["/lab"], "/home/u", &["open_stream", "describe", "exec", "read", "write", "query", "cancel"]);
    spec.idempotency_key = Some("again".into());
    let refused = create_session(&env.app_dir, spec, agent.as_ref(), APP, env.channels().as_ref()).await.unwrap_err();
    assert!(refused.to_string().contains("does not allow creating directories"), "{refused}");
}

/// D11: a node whose grant only reads takes an exploration, which needs no
/// directory of its own there and starts from the account home; work that
/// writes is refused when it is created.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_only_node_takes_explorations_and_no_work() {
    let env = Env::new();
    plan::install_jarvis(&env);
    let agent = env.agent();
    mock_node_with_caps(&["/lab"], "/lab/home", &["open_stream", "describe", "read", "stat", "query", "cancel"]);
    let record = agent.runtimes().register(&lab(true), APP).await.unwrap();
    assert!(record.grant.read_only() && record.usable(), "{record:?}");
    let spec = |behavior: &str| {
        let mut s = libopendan::SessionTemplate::load("work", Some(&env.agent_root)).unwrap().spec(format!("{behavior} on the lab"));
        s.prompt.behavior = Some(behavior.into());
        s.prompt.llm_context = serde_json::json!({ "tools": { "enabled": true } });
        s.runtime.requirement.runtime_id = Some("lab".into());
        s.idempotency_key = Some(behavior.into());
        s.freeze = true;
        s
    };
    let refused = create_session(&env.app_dir, spec("work_simple"), agent.as_ref(), APP, env.channels().as_ref()).await.unwrap_err();
    assert!(refused.to_string().contains("grants this agent read-only operations"), "{refused}");

    let sd = env.create_work(spec("explore")).await;
    let cfg = sd.config().unwrap();
    assert!(cfg.runtime.is_node() && cfg.runtime.frozen.as_ref().unwrap().grant.read_only());
    let llm = ScriptedLlm::new(|req, n| match n {
        0 => tool_call("c1", "shell", serde_json::json!({ "command": "ls" })),
        1 => {
            let r = has_tool_result(req, "c1").unwrap();
            assert!(r.contains("mock node: no exec"), "commands are refused there: {r}");
            tool_call("r1", "report", serde_json::json!({ "report": "could not run anything", "outcome": "blocked", "is_end": true }))
        }
        _ => panic!("unexpected inference {n}"),
    });
    let mut deps = env.deps(llm.clone());
    deps.runtime = libopendan::runtime::runtime_for_session(&sd, &cfg, agent.as_ref(), None, &deps.xllm).await.unwrap();
    let r = libopendan::runner::drive(&sd, &deps, libopendan::runner::StopWhen::Finished).await;
    assert!(r.is_finished(), "{r:?} {:?}", sd.state().unwrap().last_error);
    assert_eq!(llm.count(), 2);
    assert_eq!(sd.binding_opt().unwrap().unwrap().workdir, "/lab/home");
}

struct Device;

#[async_trait::async_trait]
impl agent_tool::runtime::node::NodeExecutorConnector for Device {
    async fn connect(&self, _executor: &str) -> std::io::Result<Box<dyn agent_tool::runtime::node::NodeIo>> {
        use tokio::io::AsyncWriteExt;
        let (client, mut server) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut ops = std::collections::HashMap::<String, serde_json::Value>::new();
            while let Ok(Some(buckyos_api::ExecutorFrame::Control(bytes))) = buckyos_api::read_executor_frame(&mut server).await {
                let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                let id = &request["request_id"];
                let response = match request["type"].as_str().unwrap() {
                    "login" => serde_json::json!({"type":"login_ok", "request_id":id, "posture":"normal", "principal":AGENT, "app_instance_id":"app2@alice",
                        "caps":["open_stream","describe","exec","read","write","mkdir","stat","query","cancel"],
                        "limits":buckyos_api::ExecutorLimits::default(), "revision":"one", "generation":1,
                        "auth_valid_until_ms":u64::MAX, "token_expires_at_ms":u64::MAX, "store_id":"laptop-ledger", "server_epoch":"one"}),
                    "describe" => serde_json::json!({"type":"describe_ok", "request_id":id,
                        "target":{"node_did":"", "executor_id":"laptop", "profile_id":"default", "uid":1000, "gid":1000,
                            "workdir":request["workdir"], "workdir_roots":["/work"], "store_id":"laptop-ledger", "protocol_version":1},
                        "info":{"os":"linux", "arch":"x86_64", "hostname":"laptop", "shell":"bash", "time_ms":1, "home":"/home/friend", "identity_mode":"current_user"}}),
                    "mkdir" => {
                        let op = serde_json::json!({"op_id":request["op_id"], "kind":"mkdir", "state":"succeeded", "accepted_at_ms":1,
                            "result":{"state":"succeeded", "file":{"path":request["path"], "size":0, "hash":"", "path_type":"directory"}, "finished_at_ms":2}});
                        ops.insert(request["op_id"].as_str().unwrap().into(), op.clone());
                        serde_json::json!({"type":"accepted", "request_id":id, "op":op})
                    }
                    "query" => serde_json::json!({"type":"query_ok", "request_id":id, "op":ops[request["op_id"].as_str().unwrap()], "chunk":null}),
                    other => serde_json::json!({"type":"error", "request_id":id, "error":{"code":"capability", "message":format!("device: no {other}")}}),
                };
                server.write_all(&buckyos_api::encode_executor_control(&response).unwrap()).await.unwrap();
            }
        });
        Ok(Box::new(client))
    }

    async fn session_token(&self) -> std::result::Result<String, String> {
        Ok("device-session".into())
    }

    fn executor_target(&self) -> Option<agent_tool::runtime::executor::ExecutorTarget> {
        Some(agent_tool::runtime::executor::ExecutorTarget {
            executor_id: "laptop".into(),
            generation: 1,
            profile_id: "default".into(),
            store_id: "laptop-ledger".into(),
        })
    }
}

struct Devices;

#[async_trait::async_trait]
impl libopendan::runtime::ExecutorResolver for Devices {
    async fn resolve(&self, _executor_id: &str, _profile_id: &str) -> libopendan::Result<libopendan::runtime::ExecutorRoute> {
        Ok(libopendan::runtime::ExecutorRoute { connector: std::sync::Arc::new(Device), profile_id: "default".into(), name: Some("Lab laptop".into()), expires_at_ms: None })
    }
}

/// A session on a device (form B) binds through its executor's route, also
/// where the host already has a node connector (the Loader does).
#[tokio::test]
async fn a_device_session_binds_through_its_executor_route() {
    let env = Env::new();
    let agent = env.agent();
    mock_node(&["/lab"], "/lab/home");
    libopendan::runtime::set_executor_resolver(std::sync::Arc::new(Devices));
    let mut settings = buckyos_api::AgentSettings::default();
    settings.runtimes.insert(
        "exec-laptop".into(),
        buckyos_api::AgentRuntimeSettings {
            enabled: true,
            target: buckyos_api::AgentRuntimeTarget::Executor { executor_id: "laptop".into(), profile_id: None },
        },
    );
    let registers = libopendan::protocol::builtin_runtimes(&settings, AGENT, &PrivateRuntimeInfo::default());
    agent.runtimes().ensure_builtin(&registers, APP).await.unwrap();
    let mut spec = work_spec("on the laptop");
    spec.runtime.requirement.runtime_id = Some("exec-laptop".into());
    let sd = env.create_work(spec).await;
    let cfg = sd.config().unwrap();
    let mut deps = agent_tool::xllm::XllmDeps::default();
    deps.node_executor = Some(std::sync::Arc::new(MockNode { roots: vec!["/lab".into()], home: "/lab/home".into(), caps: vec![] }));
    libopendan::runtime::runtime_for_session(&sd, &cfg, agent.as_ref(), None, &deps)
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    // Its record takes the name the owner gave the device, and keeps it.
    assert_eq!(agent.runtimes().check("exec-laptop").await.unwrap().name, "Lab laptop");
    agent.runtimes().ensure_builtin(&registers, APP).await.unwrap();
    assert_eq!(agent.runtimes().lookup("exec-laptop").await.unwrap().unwrap().name, "Lab laptop");
}

#[tokio::test]
async fn the_workspace_never_chooses_the_session_runtime() {
    let env = Env::new();
    let agent = env.agent();
    mock_node(&["/lab"], "/lab/home");
    agent.runtimes().register(&lab(true), APP).await.unwrap();
    let directory = env.root.join("project");
    std::fs::create_dir(&directory).unwrap();
    let workspace = env.workspace(&directory).await;

    // Nobody placed the work: it runs on the private runtime, never on the
    // owner's default (`lab`), with a workspace on the private runtime.
    let mut spec = work_spec("unplaced work, private workspace");
    spec.workspace = Some(workspace.clone());
    let sd = env.create_work(spec).await;
    let cfg = sd.config().unwrap();
    let frozen = cfg.runtime.frozen.clone().unwrap();
    assert_eq!((frozen.runtime_id.as_str(), frozen.selected_by), ("private", RuntimeSelection::Private));
    assert_eq!(cfg.workspace_binding.as_ref().unwrap().location.runtime_id, "container");
    let view = libopendan::runtime::workspace_view(&cfg).unwrap();
    assert_eq!(view["runtime_id"], "private");
    assert_eq!(view["same_runtime"], true);

    // The owner's default runtime, named explicitly, with the same workspace
    // on the private runtime: no conflict.
    let mut spec = work_spec("lab runtime");
    spec.workspace = Some(workspace.clone());
    spec.runtime.requirement.runtime_id = Some("lab".into());
    let on_lab = env.create_work(spec).await;
    let lcfg = on_lab.config().unwrap();
    assert_eq!(lcfg.runtime.runtime_id(), "lab");
    assert_eq!(lcfg.runtime.frozen.as_ref().unwrap().caps.platform.os, "linux");
    assert_eq!(libopendan::runtime::workspace_view(&lcfg).unwrap()["same_runtime"], false);
    // The former name of the private runtime is still understood.
    let mut spec = work_spec("container runtime");
    spec.workspace = Some(workspace.clone());
    spec.runtime.requirement.runtime_id = Some("container".into());
    let parent = env.create_work(spec).await;
    let pcfg = parent.config().unwrap();
    assert_eq!(pcfg.runtime.runtime_id(), "private");
    assert_eq!(pcfg.runtime.frozen.as_ref().unwrap().selected_by, RuntimeSelection::Explicit);
    assert_eq!(libopendan::runtime::workspace_view(&pcfg).unwrap()["same_runtime"], true);

    // A chat always runs on the private runtime, whatever the default.
    let mut chat = work_spec("chat");
    chat.kind = SessionKind::Ui;
    chat.class = "ui".into();
    let chat = env.create_work(chat).await;
    let ccfg = chat.config().unwrap();
    assert_eq!(ccfg.runtime.runtime_id(), "private");
    assert_eq!(ccfg.runtime.frozen.as_ref().unwrap().selected_by, RuntimeSelection::Private);
    assert!(ccfg.runtime.is_private());

    // A sub session inherits the workspace and names another runtime; the
    // parent keeps both of its own.
    let ch = env.channels();
    let child = create_sub_session(
        agent.as_ref(),
        APP,
        parent.sid(),
        SubSessionSpec {
            objective: "on the lab node".into(),
            runtime_id: Some("lab".into()),
            workspace: SubWorkspace::Inherit,
            key: Some("lab-child".into()),
            ..Default::default()
        },
        ch.as_ref(),
    )
    .await
    .unwrap();
    let ccfg = child.config().unwrap();
    assert_eq!(ccfg.runtime.runtime_id(), "lab");
    assert_eq!(ccfg.runtime.frozen.as_ref().unwrap().selected_by, RuntimeSelection::Explicit);
    assert_eq!(ccfg.workspace, pcfg.workspace);
    let inherited = create_sub_session(
        agent.as_ref(),
        APP,
        parent.sid(),
        SubSessionSpec { objective: "inherits".into(), key: Some("inherit-child".into()), ..Default::default() },
        ch.as_ref(),
    )
    .await
    .unwrap();
    let icfg = inherited.config().unwrap();
    assert_eq!(icfg.runtime.runtime_id(), "private");
    assert_eq!(icfg.runtime.frozen.as_ref().unwrap().selected_by, RuntimeSelection::Inherited);
}

#[tokio::test]
async fn a_session_works_in_its_own_directory_and_is_told_where_the_workspace_is() {
    let env = Env::new();
    let directory = env.root.join("project");
    std::fs::create_dir(&directory).unwrap();
    let mut spec = work_spec("look around");
    spec.workspace = Some(env.workspace(&directory).await);
    let sd = env.create_work(spec).await;
    let llm = ScriptedLlm::new(|_, n| match n {
        0 => tool_call("pwd", "shell", json!({"command":"pwd > where.txt"})),
        _ => text("done"),
    });
    assert!(drive(&sd, &env.deps(llm.clone()), StopWhen::Finished).await.is_finished());
    let here = std::fs::read_to_string(sd.path().join("where.txt")).unwrap();
    assert_eq!(Path::new(here.trim()), sd.path().canonicalize().unwrap());
    let first = llm.requests.lock().unwrap()[0].clone();
    let text = serde_json::to_string(&first.messages).unwrap();
    let line = format!(
        "- workspace {} at {} on runtime private (on this runtime: cd there or use absolute paths)",
        sd.config().unwrap().workspace.unwrap().workspace_id,
        directory.canonicalize().unwrap().display()
    );
    assert!(text.contains(&line), "{text}");
}

/// A session frozen by an earlier release kept the commands each manual
/// missed on its runtime: still read, never written again.
#[test]
fn a_manual_frozen_with_its_missing_commands_still_reads() {
    let skill: CmdSkill = serde_json::from_value(serde_json::json!({"name": "media", "text": "# media", "missing_commands": ["magick"]})).unwrap();
    assert_eq!((skill.name.as_str(), skill.text.as_str()), ("media", "# media"));
    assert!(serde_json::to_value(&skill).unwrap().get("missing_commands").is_none());
}

#[tokio::test]
async fn cmd_skills_follow_only_the_session_runtimes_platform() {
    let env = Env::new();
    let agent = env.agent();
    mock_node(&["/lab"], "/lab/home");
    agent.runtimes().register(&lab(false), APP).await.unwrap();
    skill(&env, "plain", "");
    // A manual of an earlier release still says what environment it wanted: read and ignored.
    skill(&env, "media", "baseline: extended\ncommands: ffmpeg\n");
    skill(&env, "mac_only", "platforms: macos\n");
    let mut spec = work_spec("lab runtime");
    spec.runtime.requirement.runtime_id = Some("lab".into());
    spec.prompt.cmd_skills = vec!["plain".into(), "media".into(), "mac_only".into()];
    spec.freeze = true;
    let sd = env.create_work(spec).await;
    let frozen = sd.config().unwrap().prompt.frozen.unwrap();
    assert_eq!(frozen.cmd_skills.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["plain", "media"], "nothing is probed, the commands are not checked");
    assert_eq!(frozen.unavailable_cmd_skills.len(), 1);
    assert_eq!((frozen.unavailable_cmd_skills[0].name.as_str(), frozen.unavailable_cmd_skills[0].reason.as_str()), ("mac_only", "runs on macos; runtime `lab` is linux"));
    // What the session is told of its manuals: their text, nothing of what is missing or left out.
    let text = serde_json::to_string(&frozen).unwrap();
    assert!(!text.contains("missing_commands") && !text.contains("baseline"), "{text}");

    // Work that names a manual of another platform is refused, with the way out; inherited manuals are resolved
    // again for the child's runtime.
    let mut spec = work_spec("parent on lab");
    spec.runtime.requirement.runtime_id = Some("lab".into());
    spec.prompt.cmd_skills = vec!["plain".into()];
    spec.freeze = true;
    let parent = env.create_work(spec).await;
    let ch = env.channels();
    let err = create_sub_session(
        agent.as_ref(),
        APP,
        parent.sid(),
        SubSessionSpec {
            objective: "needs the mac manual on lab".into(),
            runtime_id: Some("lab".into()),
            cmd_skills: Some(vec!["mac_only".into()]),
            key: Some("strict".into()),
            ..Default::default()
        },
        ch.as_ref(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, OpenDanError::InvalidArgument(_)), "{err:?}");
    assert_eq!(
        err.to_string().trim_start_matches("invalid argument: "),
        "`mac_only` runs on macos; runtime `lab` is linux: put this work on a runtime of one of them, or leave the manual out"
    );
    let child = create_sub_session(
        agent.as_ref(),
        APP,
        parent.sid(),
        SubSessionSpec { objective: "inherits plain on lab".into(), runtime_id: Some("lab".into()), key: Some("lenient".into()), ..Default::default() },
        ch.as_ref(),
    )
    .await
    .unwrap();
    let frozen = child.config().unwrap().prompt.frozen.unwrap();
    assert_eq!(frozen.cmd_skills.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["plain"]);

    // `skill list` shows the platforms; a `baseline` is no reason to refuse a package, a platform that is no platform is.
    let listed = agent.behaviors().skills(Some(SkillKind::Work)).await.unwrap();
    assert_eq!(listed.iter().find(|s| s.name == "mac_only").unwrap().platforms, ["macos"]);
    assert!(listed.iter().find(|s| s.name == "media").unwrap().platforms.is_empty());
    let package = |name: &str, front: &str| libopendan::skills::SkillPackage {
        package: name.into(),
        files: [(
            format!("cmd_skills/{name}/SKILL.md"),
            libopendan::skills::SkillFile {
                content: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("---\ndescription: {name}\n{front}---\nx")),
            },
        )]
        .into(),
        ..Default::default()
    };
    libopendan::skills::install(&env.agent_root, &package("old", "baseline: huge\n"), false, APP, None).unwrap();
    let err = libopendan::skills::install(&env.agent_root, &package("bad", "platforms: beos\n"), false, APP, None).unwrap_err();
    assert!(err.to_string().contains("beos"), "{err}");
}

async fn helper_env() -> (Env, libopendan::SessionDir, SessionService) {
    let env = Env::new();
    let mut spec = work_spec("helpers from elsewhere");
    spec.input_channel = Some(libopendan::InputChannel::None);
    let sd = env.create_work(spec).await;
    let svc = SessionService::new(&env.agent_root, Some(PathBuf::from(env!("CARGO_BIN_EXE_xagent")))).unwrap();
    (env, sd, svc)
}

#[cfg(windows)]
#[tokio::test]
async fn forwarded_helpers_work_in_a_long_windows_session_directory() {
    use std::os::windows::ffi::OsStrExt;

    let tmp = tempfile::tempdir().unwrap();
    let mut root = tmp.path().canonicalize().unwrap();
    while root.as_os_str().encode_wide().count() < 280 {
        root = root.join("session helper 中文 directory");
    }
    let env = Env::at(&root);
    let agent = env.agent();
    mock_node(&["/lab"], "/lab/home");
    agent.runtimes().register(&lab(false), APP).await.unwrap();
    let sd = env.create_work(work_spec("long helper directory")).await;
    assert!(sd.path().as_os_str().encode_wide().count() > 260);
    let cli = Path::new(env!("CARGO_BIN_EXE_xagent"));
    let run = |argv: Vec<String>| libopendan::session_context::HelperRequest {
        argv,
        stdin: None,
        call_id: None,
    };
    let out = libopendan::session_context::run_helper(
        agent.as_ref(),
        cli,
        sd.sid(),
        &run(vec!["runtime".into(), "list".into()]),
    )
    .await
    .unwrap();
    assert_eq!(out.exit_code, 0, "{out:?}");
    assert!(out.stdout.contains("lab"), "{out:?}");

    std::fs::write(sd.path().join("任务.txt"), "content from the session directory").unwrap();
    let out = libopendan::session_context::run_helper(
        agent.as_ref(),
        cli,
        sd.sid(),
        &run(vec![
            "todo".into(),
            "add".into(),
            "relative file".into(),
            "--content-file".into(),
            "任务.txt".into(),
            "--queue-dir".into(),
            env.queue_dir.to_str().unwrap().into(),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(out.exit_code, 0, "{out:?}");
    let list = libopendan::todos::store_of(&sd).load().unwrap();
    assert_eq!(list.todos[0].content, "content from the session directory");
}

#[tokio::test]
async fn a_session_token_reaches_only_its_own_session_methods() {
    let (env, sd, svc) = helper_env().await;
    let agent = env.agent();
    let key = TokenKey::load_or_create(&env.agent_root).unwrap();
    let now = libopendan::now_ms();
    let token = key.sign(agent.agent_id(), sd.sid(), now + 60_000);
    let claims = svc.authenticate(agent.agent_id(), &token).unwrap();
    assert_eq!(claims.session_id, sd.sid());
    assert!(svc.authenticate("another-agent", &token).is_err());
    assert!(svc.authenticate(agent.agent_id(), &key.sign(agent.agent_id(), sd.sid(), now - 1)).is_err());
    assert!(is_session_method("session.helper") && !is_session_method("sessions.post_input"));

    // A forwarded helper runs as the session's own command on this side.
    let out: HelperOutput = serde_json::from_value(
        svc.call(
            agent.as_ref(),
            &claims,
            "session.helper",
            &json!({ "sid": sd.sid(), "request": { "argv": ["sessions"] } }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(out.exit_code, 0, "{out:?}");
    assert!(out.stdout.contains(sd.sid()), "{out:?}");
    let out: HelperOutput = serde_json::from_value(
        svc.call(
            agent.as_ref(),
            &claims,
            "session.helper",
            &json!({
                "request": {
                    "argv": ["todo", "add", "first", "--content", "-", "--queue-dir", env.queue_dir],
                    "stdin": "from stdin"
                }
            }),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(out.exit_code, 0, "{out:?}");
    let list = libopendan::todos::store_of(&sd).load().unwrap();
    assert!(list.render_view().contains("first"));
    assert_eq!(list.todos[0].content, "from stdin");

    let other = svc
        .call(agent.as_ref(), &claims, "session.helper", &json!({ "sid": "another", "request": { "argv": ["sessions"] } }))
        .await
        .unwrap_err();
    assert!(other.to_string().contains("another") || other.to_string().contains(sd.sid()), "{other}");
    let task = svc
        .call(agent.as_ref(), &claims, "session.task", &json!({ "request": { "op": "state", "task_id": "t1" } }))
        .await
        .unwrap();
    assert_eq!(task["state"], "unknown");
    let renewed = svc
        .call(agent.as_ref(), &claims, "session.token_refresh", &json!({}))
        .await
        .unwrap();
    let fresh = renewed["token"].as_str().unwrap();
    assert_eq!(svc.authenticate(agent.agent_id(), fresh).unwrap().session_id, sd.sid());
}

#[tokio::test]
async fn live_task_lookups_are_scoped_to_the_agent() {
    use std::sync::Arc;
    use std::time::Duration;

    use agent_tool::task_bridge::{TaskBridgeRequest, TaskOp};
    use async_trait::async_trait;
    use buckyos_api::AiResponse;
    use libopendan::api::create_session;
    use libopendan::runner::answer_session_task;
    use libopendan::FsAgentStateClient;
    use llm_context::deps::{LlmClient, LlmInferenceRequest};
    use llm_context::error::LLMComputeError;
    use tokio::sync::Notify;

    #[derive(Default)]
    struct WaitingLlm {
        entered: Notify,
        finish: Notify,
    }

    #[async_trait]
    impl LlmClient for WaitingLlm {
        async fn infer(&self, _: LlmInferenceRequest) -> Result<AiResponse, LLMComputeError> {
            self.entered.notify_one();
            self.finish.notified().await;
            Ok(text("done"))
        }
    }

    let first = Env::new();
    let second = Env::new();
    let sid = "work-20260101-1";
    let mut runs = Vec::new();
    for (env, did) in [(&first, "did:bns:first.alice"), (&second, "did:bns:second.alice")] {
        let channels = env.channels();
        let agent = Arc::new(FsAgentStateClient::open(
            &env.agent_root,
            did,
            Some(channels.client()),
            None,
        ).unwrap());
        let mut spec = work_spec("stay live until released");
        spec.session_id = Some(sid.into());
        let sd = create_session(&env.app_dir, spec, agent.as_ref(), APP, channels.as_ref()).await.unwrap();
        let llm = Arc::new(WaitingLlm::default());
        let mut deps = env.deps(llm.clone());
        deps.agent = agent;
        let task = tokio::spawn(async move { drive(&sd, &deps, StopWhen::Finished).await });
        tokio::time::timeout(Duration::from_secs(10), llm.entered.notified()).await.unwrap();
        runs.push((did, llm, task));
    }
    let request = TaskBridgeRequest { op: TaskOp::State, task_id: "absent".into(), wait_ms: None };
    for (did, _, _) in &runs {
        assert!(answer_session_task(did, sid, &request).await.is_some());
    }
    assert!(answer_session_task("did:bns:unknown.alice", sid, &request).await.is_none());
    let (second_did, second_llm, second_task) = runs.pop().unwrap();
    second_llm.finish.notify_one();
    assert!(second_task.await.unwrap().is_finished());
    assert!(answer_session_task(second_did, sid, &request).await.is_none());
    let (first_did, first_llm, first_task) = runs.pop().unwrap();
    assert!(answer_session_task(first_did, sid, &request).await.is_some());
    first_llm.finish.notify_one();
    assert!(first_task.await.unwrap().is_finished());
}

fn endpoint(s: &str) -> Endpoint {
    s.parse().unwrap()
}

#[tokio::test]
async fn files_are_copied_between_the_session_and_its_workspace() {
    let env = Env::new();
    let directory = env.root.join("中文 project");
    std::fs::create_dir(&directory).unwrap();
    let workspace = env.workspace(&directory).await;
    let mut spec = work_spec("copy material");
    spec.workspace = Some(workspace.clone());
    let sd = env.create_work(spec).await;
    let agent = env.agent();
    let payload: Vec<u8> = (0..(9 * 1024 * 1024 + 77)).map(|i| (i % 253) as u8).collect();
    std::fs::write(directory.join("素材 a.bin"), &payload).unwrap();

    let req = |from: &str, to: &str, replace: bool, call: Option<&str>| CopyRequest {
        from: endpoint(from),
        to: endpoint(to),
        replace,
        call_id: call.map(str::to_string),
    };
    let got = copy(agent.as_ref(), &sd, &req("workspace:素材 a.bin", "session:in/a.bin", false, Some("c1")))
        .await
        .unwrap();
    assert_eq!(got.state, TransferState::Committed, "{got:?}");
    assert_eq!((got.size, got.bytes_done), (payload.len() as u64, payload.len() as u64));
    assert_eq!(std::fs::read(sd.path().join("in/a.bin")).unwrap(), payload);
    assert!(got.hash.as_deref().unwrap().starts_with("sha256:"));
    assert_eq!(got.to.runtime_id, "private");
    assert_eq!(status(&sd, &got.transfer_id).unwrap(), got);
    // The same call again: the committed copy is checked, not redone.
    let again = copy(agent.as_ref(), &sd, &req("workspace:素材 a.bin", "session:in/a.bin", false, Some("c1")))
        .await
        .unwrap();
    assert_eq!(again, got);
    // A record that cannot be read is dropped: the call copies again.
    std::fs::write(sd.state_dir().join("transfers").join(format!("{}.json", got.transfer_id)), "{ not json").unwrap();
    assert!(matches!(status(&sd, &got.transfer_id), Err(OpenDanError::NotFound(_))));
    std::fs::remove_file(sd.path().join("in/a.bin")).unwrap();
    let recopied = copy(agent.as_ref(), &sd, &req("workspace:素材 a.bin", "session:in/a.bin", false, Some("c1")))
        .await
        .unwrap();
    assert_eq!((recopied.state, recopied.transfer_id.as_str()), (TransferState::Committed, got.transfer_id.as_str()), "{recopied:?}");
    assert_eq!(std::fs::read(sd.path().join("in/a.bin")).unwrap(), payload);
    assert_eq!(status(&sd, &got.transfer_id).unwrap(), recopied);

    // Back into the workspace: an existing target only with --replace.
    std::fs::write(sd.path().join("in/a.bin"), b"processed").unwrap();
    let refused = copy(agent.as_ref(), &sd, &req("session:in/a.bin", "workspace:素材 a.bin", false, None))
        .await
        .unwrap();
    assert_eq!(refused.state, TransferState::Failed);
    assert_eq!(refused.step.as_deref(), Some("commit"));
    assert!(refused.error.as_deref().unwrap().contains("--replace"));
    assert_eq!(std::fs::read(directory.join("素材 a.bin")).unwrap(), payload, "untouched");
    assert!(std::fs::read_dir(&directory).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
    let replaced = copy(agent.as_ref(), &sd, &req("session:in/a.bin", "workspace:out/", true, None))
        .await
        .unwrap();
    assert_eq!(replaced.state, TransferState::Committed);
    assert_eq!(std::fs::read(directory.join("out/a.bin")).unwrap(), b"processed");

    // What a copy does not do.
    for (from, to, why) in [
        ("workspace:missing.bin", "session:x", "missing.bin"),
        ("workspace:out", "session:x", "not a regular file"),
        ("session:../escape", "session:x", ".."),
        ("session:in/a.bin", "session:in/a.bin", "same file"),
        ("nowhere:/x", "session:x", "nowhere"),
        ("container:relative", "session:x", "absolute"),
    ] {
        let err = copy(agent.as_ref(), &sd, &req(from, to, false, None)).await.unwrap_err();
        assert!(err.to_string().contains(why), "{from} → {to}: {err}");
    }
    let mut readonly = work_spec("read only");
    readonly.workspace = Some(WorkspaceRef { access: WorkspaceAccess::ReadOnly, ..workspace });
    let ro = env.create_work(readonly).await;
    let err = copy(agent.as_ref(), &ro, &req("session:x", "workspace:y", false, None)).await.unwrap_err();
    assert!(err.to_string().contains("read-only"), "{err}");
    assert!(request_cancel(agent.as_ref(), &sd, &got.transfer_id).await.unwrap().state == TransferState::Committed);
}

#[tokio::test]
async fn agent_session_copy_runs_in_the_session() {
    let env = Env::new();
    let directory = env.root.join("project");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("in.txt"), "material").unwrap();
    let mut spec = work_spec("copy by command");
    spec.workspace = Some(env.workspace(&directory).await);
    let sd = env.create_work(spec).await;
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_xagent"))
        .args(["copy", "--from", "workspace:in.txt", "--to", "session:got.txt"])
        .current_dir(sd.path())
        .env("OPENDAN_AGENT_DID", AGENT)
        .env("OPENDAN_AGENT_ROOT", &env.agent_root)
        .env("OPENDAN_SESSION_ID", sd.sid())
        .env("LIBOPENDAN_QUEUE_DIR", &env.queue_dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let record: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(record["state"], "committed");
    assert_eq!(std::fs::read_to_string(sd.path().join("got.txt")).unwrap(), "material");
}
