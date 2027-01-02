//! A macro starts a tool of the Agent's own on a machine: the host brings the script from `<agent_root>/tools` through a
//! real executor and starts it there, as the current user. Runs on every OS; needs Deno for the macro.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_tool::runtime::node::{NodeExecutorConnector, NodeIo};
use async_trait::async_trait;
use buckyos_api::*;
use libopendan::macros::{MacroHost, MacroService, ServiceError};
use libopendan::protocol::{RuntimeConnector, RuntimeGrant, RuntimeRegister};
use libopendan::state::AgentStateClient;
use node_executor::{ExecutorHost, ExecutorIdentityMode, ExecutorOptions, NodeExecutor, RbacChecker, TokenVerifier, VerifiedSession, WorkerLauncher};
use serde_json::{json, Value};

const APP: &str = "jarvis.test.buckyos.io";
const NODE: &str = "did:web:ood1.test.buckyos.io";

struct Verifier;
#[async_trait]
impl TokenVerifier for Verifier {
    async fn verify(&self, _: &str) -> Result<VerifiedSession, String> {
        Ok(VerifiedSession {
            subject: "devtest".into(),
            principal_kind: TokenPrincipalKind::App,
            token_use: TokenUse::Session,
            authorization_key: format!("app:{APP}"),
            app_instance_id: Some(format!("{APP}@devtest").parse().unwrap()),
            expires_at_ms: node_executor::now_ms() + 600_000,
        })
    }
}

struct AllowAll;
#[async_trait]
impl RbacChecker for AllowAll {
    async fn allowed(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
        true
    }
}

struct InProcess(NodeExecutor);
#[async_trait]
impl NodeExecutorConnector for InProcess {
    async fn connect(&self, _: &str) -> std::io::Result<Box<dyn NodeIo>> {
        let (a, b) = tokio::io::duplex(1 << 20);
        let exec = self.0.clone();
        tokio::spawn(async move { exec.serve(b).await });
        Ok(Box::new(a))
    }
    async fn session_token(&self) -> Result<String, String> {
        Ok("token".into())
    }
}

/// The workspace's side of one run: its macro, its commands, and what the host told it.
struct Workspace {
    source: String,
    told: Mutex<Vec<(String, Value)>>,
}

#[async_trait]
impl MacroService for Workspace {
    async fn call(&self, method: &str, params: Value) -> Result<Value, ServiceError> {
        self.told.lock().unwrap().push((method.into(), params.clone()));
        Ok(match (method, params["phase"].as_str()) {
            ("proc.claim", _) => json!({ "attempt": 1, "stage": { "source": self.source, "runtime": { "runtime_id": "dev" } } }),
            ("proc.files", _) => json!({ "files": {
                "lib/run.js": { "text": include_str!("../../../frame/aiworkspace/aiws/run.js") },
                "lib/aiws.js": { "text": include_str!("../../../frame/aiworkspace/aiws/aiws.js") },
            } }),
            ("proc.step", Some("begin")) => {
                let command: Vec<Value> = std::iter::once(params["name"].clone()).chain(params["request"]["argv"].as_array().unwrap().clone()).collect();
                let id = format!("{}-{}", params["run_id"].as_str().unwrap(), self.told.lock().unwrap().len());
                json!({ "state": "new", "key": id, "op_id": id, "request": { "command": command, "timeout_ms": 30_000 } })
            }
            ("proc.step", Some("end")) => json!({ "state": "done", "result": params["result"] }),
            _ => json!({}),
        })
    }
}

fn config(work: &Path) -> ExecutorConfig {
    let agent = AppId::parse(APP).unwrap().app_did().to_string();
    let env = if cfg!(unix) { BTreeMap::from([("PATH".into(), std::env::var("PATH").unwrap())]) } else { BTreeMap::new() };
    ExecutorConfig {
        enabled: true,
        revision: "sha256:r1".into(),
        generation: 1,
        auth_valid_until_ms: node_executor::now_ms() + 600_000,
        allowed_devices: vec!["did:dev:peer".into()],
        principal_bindings: BTreeMap::from([(
            agent.clone(),
            ExecutorPrincipalBinding {
                app_instance_id: format!("{APP}@devtest").parse().unwrap(),
                agent_generation: 1,
                binding_generation: 1,
                enabled: true,
                app_installed: true,
                permission_mode: AgentPermissionMode::ReadWrite,
            },
        )]),
        profiles: BTreeMap::from([(
            "dev".into(),
            ExecutorProfile { run_as: None, workdir_roots: vec![work.to_string_lossy().into()], env, principals: vec![agent], ops: ExecutorOp::ALL.to_vec() },
        )]),
        limits: ExecutorLimits::default(),
    }
}

async fn run(host: &Arc<MacroHost>, service: &Workspace, run_id: &str) -> Value {
    service.told.lock().unwrap().clear();
    libopendan::macros::call(host, "macro.start", &json!({ "workspace_id": "ws", "run_id": run_id, "claim_token": "claim" })).await.unwrap();
    for _ in 0..600 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let told = service.told.lock().unwrap();
        if let Some((_, report)) = told.iter().find(|(m, _)| m == "proc.report") {
            assert_eq!(report["finished"], json!(true), "{told:#?}");
            let program = told.iter().find(|(m, _)| m == "proc.program").unwrap_or_else(|| panic!("{told:#?}"));
            return serde_json::from_str(program.1["files"]["output/said.json"].as_str().unwrap_or_else(|| panic!("{told:#?}"))).unwrap();
        }
    }
    panic!("the run did not end: {:#?}", service.told.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_macro_starts_the_agents_own_tool_on_a_machine() {
    let temp = tempfile::tempdir().unwrap();
    let root = if cfg!(windows) { temp.path().to_path_buf() } else { temp.path().canonicalize().unwrap() };
    let (work, agent_root) = (root.join("work"), root.join("agent"));
    std::fs::create_dir_all(&work).unwrap();
    let exec = NodeExecutor::open_with_options(
        ExecutorHost {
            node_id: "ood1".into(),
            node_did: NODE.into(),
            store_dir: root.join("ledger"),
            worker: WorkerLauncher { program: PathBuf::from(env!("CARGO_BIN_EXE_node_executor_worker")), args: vec![] },
            shell: node_executor::default_shell(),
            verifier: Arc::new(Verifier),
            rbac: Arc::new(AllowAll),
        },
        ExecutorOptions { identity_mode: ExecutorIdentityMode::CurrentUser, ..Default::default() },
    )
    .unwrap();
    exec.apply_config(Some(config(&work))).await;
    libopendan::runtime::set_node_connector(Arc::new(InProcess(exec)));

    let did = AppId::parse(APP).unwrap().app_did().to_string();
    let state = libopendan::FsAgentStateClient::open(&agent_root, &did, None, None).unwrap();
    let register = RuntimeRegister {
        runtime_id: "dev".into(),
        connector: RuntimeConnector::NodeExecutor { node_did: Some(NODE.into()), executor_id: None, profile_id: "dev".into() },
        name: "ood1".into(),
        desc: String::new(),
        enabled: true,
        default: false,
        grant: RuntimeGrant { roots: vec![work.clone()], ..Default::default() },
    };
    state.runtimes().register(&register, "devtest").await.unwrap();

    let source = r#"export default async (aiws) => {
  aiws.declare({ inputs: {}, commands: ['greet', 'no-such-tool', 'unrunnable'] })
  const said = []
  for (const args of [['{"a":"一 \"b\" %PATH% & c"}'], ['again']]) said.push(await aiws.exec('greet', args))
  said.push(await aiws.exec('no-such-tool', []))
  said.push(await aiws.exec('unrunnable', []))
  Deno.writeTextFileSync(new URL('../output/said.json', import.meta.url), JSON.stringify(said))
}"#;
    let service = Arc::new(Workspace { source: source.into(), told: Default::default() });
    let tools = agent_root.join("tools");
    std::fs::create_dir_all(tools.join(".greet")).unwrap();
    std::fs::write(tools.join(".greet/word.txt"), "hello").unwrap();
    let script = |mark: &str| {
        format!(
            "#!/usr/bin/env -S deno run --allow-read\nconst word = Deno.readTextFileSync(new URL('.greet/word.txt', import.meta.url))\nconsole.error('at work')\nconsole.log(JSON.stringify({{ word, args: Deno.args, mark: '{mark}', at: import.meta.url }}))\n"
        )
    };
    std::fs::write(tools.join("greet"), script("one")).unwrap();
    std::fs::write(tools.join("unrunnable"), "#!/usr/bin/env no-such-interpreter\n").unwrap();
    let host = MacroHost::new(Arc::new(state), &agent_root, service.clone());
    if !host.ready() {
        eprintln!("skipped: no Deno on this host");
        return;
    }

    let said = run(&host, &service, "run_1").await;
    assert_eq!(said[0]["state"], "exited", "{said:#}");
    let first: Value = serde_json::from_str(said[0]["stdout"].as_str().unwrap()).unwrap_or_else(|e| panic!("{e}: {said:#}"));
    assert_eq!((&first["word"], &first["args"], &first["mark"]), (&json!("hello"), &json!([r#"{"a":"一 "b" %PATH% & c"}"#]), &json!("one")));
    assert!(first["at"].as_str().unwrap().contains(&format!("/work/.opendan/{APP}/tools/greet")), "{first}");
    assert!(said[1]["stdout"].as_str().unwrap().contains("again"), "{said:#}");
    let followed = |stream: &str, text: &str| service.told.lock().unwrap().iter().any(|(method, p)| method == "proc.step" && p["phase"] == "progress" && p[stream].as_str().is_some_and(|s| s.contains(text)));
    assert!(followed("stderr", "at work") && followed("stdout", "hello"), "what a tool prints is told while its step is open: {:#?}", service.told.lock().unwrap());
    assert_eq!(said[2]["state"], "start_failed", "a program the Agent has no tool for is the machine's: {said:#}");
    let why = said[3]["error"]["detail"].as_str().unwrap();
    assert!(said[3]["state"] == "start_failed" && why.contains("run by no-such-interpreter"), "what the machine lacks is named: {why}");

    std::fs::write(tools.join("greet"), script("two")).unwrap();
    let said = run(&host, &service, "run_2").await;
    assert!(said[0]["stdout"].as_str().unwrap().contains("two"), "a tool the Agent changed is brought again: {said:#}");

    // what the self improvement Goal looks after the tools by
    let read = || serde_json::from_slice::<Value>(&std::fs::read(agent_root.join("state/macro_tools.json")).unwrap()).unwrap()["commands"].clone();
    let kept = read();
    assert_eq!((&kept["greet"]["own"], &kept["greet"]["uses"], &kept["greet"]["failures"]), (&json!(true), &json!(4), &json!([])), "{kept:#}");
    let missing = &kept["no-such-tool"];
    assert_eq!((&missing["own"], missing["failures"].as_array().unwrap().len()), (&json!(false), 2), "{kept:#}");
    assert_eq!((&missing["failures"][1]["run_id"], &missing["failures"][1]["machine"], &missing["failures"][1]["failed"]), (&json!("run_2"), &json!("ood1"), &json!("command")), "{kept:#}");
    assert!(kept["unrunnable"]["own"] == true && kept["unrunnable"]["failures"][0]["said"].as_str().unwrap().contains("no-such-interpreter"), "{kept:#}");

    let broken = "#!/usr/bin/env -S deno run\nif (Deno.args[0] === 'again') { console.error('first\\nno such word'); Deno.exit(3) }\n";
    std::fs::write(tools.join("greet"), broken).unwrap();
    run(&host, &service, "run_3").await;
    let kept = read();
    let failures = kept["greet"]["failures"].as_array().unwrap();
    assert_eq!((failures.len(), &failures[0]["said"]), (1, &json!("first\nno such word")), "{kept:#}");

    std::fs::write(tools.join("greet"), script("three")).unwrap();
    let thrown = source.replace("  said.push(await aiws.exec('no-such-tool'", "  Deno.writeTextFileSync(new URL('../output/said.json', import.meta.url), '[]')\n  throw Error('the tool is too old')\n  said.push(await aiws.exec('no-such-tool'");
    let service = Arc::new(Workspace { source: thrown, told: Default::default() });
    let state = libopendan::FsAgentStateClient::open(&agent_root, &did, None, None).unwrap();
    run(&MacroHost::new(Arc::new(state), &agent_root, service.clone()), &service, "run_4").await;
    let kept = read();
    let last = kept["greet"]["failures"].as_array().unwrap().last().unwrap();
    assert_eq!((&last["failed"], &last["run_id"]), (&json!("macro"), &json!("run_4")), "{kept:#}");
    assert!(last["said"].as_str().unwrap().contains("the tool is too old"), "{kept:#}");
}
