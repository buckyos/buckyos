#[cfg(unix)]
#[path = "common/wishkit.rs"]
mod wishkit;

#[cfg(unix)]
mod real {
    use super::wishkit::{self, model, run_test, Srv};
    use agent_tool::runtime::node::{NodeExecutorConnector, NodeIo};
    use async_trait::async_trait;
    use axum::extract::State;
    use buckyos_api::*;
    use libopendan::macros::{answer, MacroHost, MacroService, ServiceError};
    use libopendan::protocol::{RuntimeConnector, RuntimeGrant, RuntimeRegister};
    use libopendan::state::AgentStateClient;
    use libopendan::FsAgentStateClient;
    use node_executor::{ExecutorHost, ExecutorIdentityMode, ExecutorOptions, NodeExecutor, RbacChecker, TokenVerifier, VerifiedSession, WorkerLauncher};
    use serde_json::{json, Value};
    use std::collections::{BTreeMap, HashMap};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    const APP: &str = "bot.example";
    const DEV: &str = "did:web:dev.example";
    const OOD: &str = "did:web:ood1.example";

    struct Verifier;
    #[async_trait]
    impl TokenVerifier for Verifier {
        async fn verify(&self, token: &str) -> Result<VerifiedSession, String> {
            let inst: AppInstanceId = token.parse().map_err(|_| "bad")?;
            Ok(VerifiedSession {
                subject: inst.owner_user_id().into(),
                principal_kind: TokenPrincipalKind::App,
                token_use: TokenUse::Session,
                authorization_key: format!("app:{}", inst.app_id()),
                app_instance_id: Some(inst),
                expires_at_ms: node_executor::now_ms() + 3_600_000,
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

    #[derive(Default)]
    struct Network {
        nodes: Mutex<HashMap<String, NodeExecutor>>,
        down: AtomicBool,
        lines: Mutex<Vec<tokio::task::AbortHandle>>,
    }

    impl Network {
        fn cut(&self, down: bool) {
            self.down.store(down, Ordering::SeqCst);
            if down {
                self.lines.lock().unwrap().drain(..).for_each(|l| l.abort());
            }
        }
    }

    struct Link(Arc<Network>);

    #[async_trait]
    impl NodeExecutorConnector for Link {
        async fn connect(&self, node_did: &str) -> std::io::Result<Box<dyn NodeIo>> {
            let node = self.0.nodes.lock().unwrap().get(node_did).cloned();
            let Some(node) = node.filter(|_| !self.0.down.load(Ordering::SeqCst)) else {
                return Err(std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "no route to the device"));
            };
            let (a, b) = tokio::io::duplex(1 << 20);
            let line = tokio::spawn(async move { node.serve(b).await });
            self.0.lines.lock().unwrap().push(line.abort_handle());
            Ok(Box::new(a))
        }
        async fn session_token(&self) -> Result<String, String> {
            Ok(format!("{APP}@alice"))
        }
    }

    async fn node(dir: &Path, name: &str, did: &str, env: BTreeMap<String, String>) -> (NodeExecutor, PathBuf) {
        let work = dir.join(name).join("work");
        std::fs::create_dir_all(work.join("app")).unwrap();
        let agent = AppId::parse(APP).unwrap().app_did().to_string();
        let config = ExecutorConfig {
            enabled: true,
            revision: "sha256:r1".into(),
            generation: 1,
            auth_valid_until_ms: node_executor::now_ms() + 3_600_000,
            allowed_devices: vec!["did:dev:peer".into()],
            principal_bindings: BTreeMap::from([(
                agent.clone(),
                ExecutorPrincipalBinding { app_instance_id: format!("{APP}@alice").parse().unwrap(), agent_generation: 1, binding_generation: 1, enabled: true, app_installed: true, permission_mode: AgentPermissionMode::ReadWrite },
            )]),
            profiles: BTreeMap::from([(
                "dev".into(),
                ExecutorProfile { run_as: None, workdir_roots: vec![work.to_string_lossy().into()], env, principals: vec![agent], ops: ExecutorOp::ALL.to_vec() },
            )]),
            limits: ExecutorLimits::default(),
        };
        let exec = NodeExecutor::open_with_options(
            ExecutorHost {
                node_id: name.into(),
                node_did: did.into(),
                store_dir: dir.join(name).join("ledger"),
                worker: WorkerLauncher { program: std::env::current_exe().unwrap(), args: vec!["worker".into()] },
                shell: node_executor::default_shell(),
                verifier: Arc::new(Verifier),
                rbac: Arc::new(AllowAll),
            },
            ExecutorOptions { identity_mode: ExecutorIdentityMode::CurrentUser, ..Default::default() },
        )
        .unwrap();
        exec.apply_config(Some(config.clone())).await;
        let kept = exec.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                kept.apply_config(Some(ExecutorConfig { auth_valid_until_ms: node_executor::now_ms() + 3_600_000, ..config.clone() })).await;
            }
        });
        (exec, work)
    }

    fn plain() -> BTreeMap<String, String> {
        BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())])
    }

    async fn enrol(agent: &FsAgentStateClient, id: &str, name: &str, did: &str, work: &Path) {
        let r = RuntimeRegister {
            runtime_id: id.into(),
            connector: RuntimeConnector::NodeExecutor { node_did: Some(did.into()), executor_id: None, profile_id: "dev".into() },
            name: name.into(),
            desc: String::new(),
            enabled: true,
            default: false,
            grant: RuntimeGrant { roots: vec![work.into()], ..Default::default() },
        };
        agent.runtimes().register(&r, "alice").await.unwrap();
    }

    struct Wire {
        lab: Arc<Lab>,
        dead: Arc<AtomicBool>,
    }

    #[async_trait]
    impl MacroService for Wire {
        async fn call(&self, method: &str, params: Value) -> Result<Value, ServiceError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(ServiceError { code: "UNAVAILABLE".into(), detail: "the Agent is gone".into(), answered: false });
            }
            let r = self.lab.srv().call_as("tok-bot", method, params).await;
            answer(r["result"].clone())
        }
    }

    struct Lab {
        srv: OnceLock<Srv>,
        agent: Arc<dyn AgentStateClient>,
        root: PathBuf,
        net: Arc<Network>,
        dev: PathBuf,
        ood: PathBuf,
        host: Mutex<Option<(Arc<MacroHost>, Arc<AtomicBool>)>>,
    }

    impl Lab {
        fn srv(&self) -> &Srv {
            self.srv.get().unwrap()
        }
        fn boot(self: &Arc<Self>) {
            let dead = Arc::new(AtomicBool::new(false));
            let host = MacroHost::new(self.agent.clone(), &self.root, Arc::new(Wire { lab: self.clone(), dead: dead.clone() }));
            if let Some((_, old)) = self.host.lock().unwrap().replace((host, dead)) {
                old.store(true, Ordering::SeqCst);
            }
        }
        fn host(&self) -> Arc<MacroHost> {
            self.host.lock().unwrap().as_ref().unwrap().0.clone()
        }
        fn effects(&self) -> usize {
            std::fs::read_to_string(self.dev.join("effects.log")).unwrap_or_default().lines().count()
        }
    }

    async fn krpc(State(lab): State<Arc<Lab>>, axum::Json(req): axum::Json<Value>) -> axum::Json<Value> {
        let sys = json!([req["sys"][0]]);
        axum::Json(match libopendan::macros::call(&lab.host(), req["method"].as_str().unwrap(), &req["params"]).await {
            Ok(v) => json!({ "result": v, "sys": sys }),
            Err(e) => json!({ "error": e.to_string(), "sys": sys }),
        })
    }

    const BODY: &str = r#"
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['编号', '状态', '提示词'] }, params, targets, confirm: true, exclusive: 'todo' })
  const { todo, prompt, mode } = aiws.request.params
  const dev = aiws.runtime('dev'), ood = aiws.runtime('ood')
  await dev.write('prompt', prompt)
  const git = await dev.exec('status')
  await dev.exec('note', { todo })
  if (mode === 'slow') await dev.exec('wait', { secs: 4127 })
  if (mode === 'short') await dev.exec('wait', { secs: 3 })
  if (mode === 'mid') await dev.exec('wait', { secs: 12 })
  const loud = mode === 'loud' ? await dev.exec('loud') : null
  if (loud && !(loud.truncated && loud.stdout.endsWith('9\n') && loud.stderr.endsWith('8\n'))) throw new Error('the end of the output is missing')
  if (mode === 'hang') { try { await dev.exec('hang') } catch (e) { aiws.log?.(e.message) } ; await dev.exec('after') }
  const failed = await dev.exec('fail')
  const copied = await aiws.copy('dev:prompt', 'ood:inbox')
  const there = await ood.exec('digest')
  const back = await ood.read('inbox')
  aiws.result.rows('tasks', 'tasks', [{ 编号: todo, 状态: '完成' }], { key: ['编号'], fields: ['编号', '状态'], title: '任务' })
  aiws.result.text('report', [git.stdout.trim(), failed.exit_code, failed.stderr.trim(), `sha256:${there.stdout.trim().split(' ')[0]}` === copied.digest, back === prompt].join('|'), { title: '报告' })
}"#;

    fn manifest() -> Value {
        let f = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
        json!({
            "inputs": { "tasks": { "entity_id": "tasks", "type_id": "buckyos.table-source", "fields": [f("no", "编号"), f("state", "状态"), f("prompt", "提示词")] } },
            "results": { "tasks": { "type": "table_rows", "input": "tasks", "fields": [f("no", "编号"), f("state", "状态")] }, "report": { "type": "richtext" } },
            "params": { "todo": { "type": "record", "input": "tasks", "show": ["状态"], "title": "任务" }, "prompt": { "type": "text", "from": "todo.提示词" }, "mode": { "type": "enum", "values": ["ok", "slow", "short", "mid", "loud", "hang"], "default": "ok" } },
            "targets": {
                "dev": { "title": "开发机", "os": ["linux", "macos"], "files": { "prompt": "runs/{run_id}/prompt.md" }, "actions": {
                    "status": { "argv": ["git", "status", "--short", "--branch"], "cwd": "app" },
                    "note": { "argv": ["bash", "-c", "echo \"$1 $(cat)\" >> effects.log", "x", "{todo}"], "params": { "todo": "id" }, "stdin": "prompt" },
                    "wait": { "argv": ["sleep", "{secs}"], "params": { "secs": "integer" }, "timeout_secs": 120 },
                    "hang": { "argv": ["sleep", "4127"], "timeout_secs": 2 },
                    "loud": { "argv": ["bash", "-c", "yes 123456789 | head -c 7900000; yes 012345678 | head -c 7900000 >&2"] },
                    "after": { "argv": ["touch", "after.txt"] },
                    "fail": { "argv": ["bash", "-c", "echo no such thing >&2; exit 3"] } } },
                "ood": { "title": "OOD", "os": ["linux", "macos"], "files": { "inbox": "inbox/{run_id}.md" }, "actions": { "digest": { "argv": ["sha256sum", "{file:inbox}"] } } }
            },
            "confirm": true, "exclusive": "todo"
        })
    }

    fn source() -> String {
        let m = manifest();
        format!("const params = {}\nconst targets = {}\n{BODY}", m["params"], m["targets"])
    }

    const PROMPT: &str = "实现登录；$(rm -rf /) `id` \"引号\"\n第二行";

    async fn start() -> (Arc<Lab>, Arc<aiworkspace_server::AppState>) {
        let dir = tempfile::tempdir().unwrap();
        let (dev, dev_work) = node(dir.path(), "dev", DEV, plain()).await;
        let (ood, ood_work) = node(dir.path(), "ood1", OOD, plain()).await;
        assert!(std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(dev_work.join("app")).status().unwrap().success());
        let net = Arc::new(Network { nodes: Mutex::new(HashMap::from([(DEV.into(), dev), (OOD.into(), ood)])), ..Default::default() });
        libopendan::runtime::set_node_connector(Arc::new(Link(net.clone())));
        let root = dir.path().join("agent_root");
        let agent = Arc::new(FsAgentStateClient::open(&root, "did:web:bot.example", None, None).unwrap());
        for (id, name, did, work) in [("rt_dev", "工作机", DEV, &dev_work), ("rt_ood", "OOD1", OOD, &ood_work)] {
            enrol(&agent, id, name, did, work).await;
        }
        let lab = Arc::new(Lab { srv: OnceLock::new(), agent, root, net, dev: dev_work, ood: ood_work, host: Mutex::default() });
        lab.boot();

        let app = axum::Router::new().route("/kapi/{agent_id}", axum::routing::post(krpc)).with_state(lab.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gateway = format!("http://{}/kapi", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let nfs = wishkit::nfs::Nfs::start(dir.path()).await;
        let svc = aiworkspace_store::Service::open(&dir.path().join("data"), nfs.objects().await).unwrap();
        let tokens: aiworkspace_server::auth::StaticTokens =
            serde_json::from_value(json!({ "tokens": { "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-bot": { "principal": "did:web:bot.example", "class": "agent", "owner": "alice" } } })).unwrap();
        let limits = aiworkspace_server::Limits { agent_gateway: Some(gateway), ..Default::default() };
        let state = aiworkspace_server::AppState::new(svc, Arc::new(tokens), limits, None, aiworkspace_server::wish::WishConfig::default());
        let _ = state.ndm_gateway.set(nfs.base.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = aiworkspace_server::build_router(state.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut srv = Srv { base: format!("http://{addr}/kapi/aiworkspace"), http: reqwest::Client::new(), model: model(), _dir: dir, ws: String::new(), nfs };
        srv.ws = srv.rpc("ws.create", json!({ "title": "开发" })).await["workspace_id"].as_str().unwrap().to_string();
        let put = srv.nfs.put("alice", "assets", "macro.js", source().into_bytes()).await;
        let staged = srv.rpc("asset.import_object", json!({ "bucket_id": put["bucket_id"], "key": put["key"], "media_type": "text/javascript" })).await;
        let text = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
        let row = |id: &str| json!({ "record_id": id, "values": { "no": id, "state": "待开发", "prompt": PROMPT } });
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "s", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "看板" } },
            { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "s", "name": "看板", "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "看板", "content_folder_id": "sf-content" } },
            { "op": "entity.create", "entity_id": "tasks", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "a", "name": "任务", "payload": { "fields": [text("no", "编号"), text("state", "状态"), text("prompt", "提示词")] } },
            { "op": "table.insert_records", "source_id": "tasks", "records": [row("t1"), row("t2"), row("t3"), row("t4"), row("t5"), row("t6"), row("t7"), row("t8")] },
            { "op": "entity.create", "entity_id": "w", "type_id": "buckyos.wish", "parent_id": "sf-content", "order_key": "w", "name": "开发",
              "payload": { "title": "开发", "prompt": "在开发机上执行任务", "executor": "xllm", "output_mode": "overwrite", "output": { "container_id": "sf-content", "surface_id": "sf", "name": "结果" },
                           "inputs": [{ "name": "tasks", "entity_id": "tasks", "selector": { "kind": "entity" }, "version": { "mode": "follow" } }],
                           "analysis": { "schema_version": "wish.analysis.v3", "status": "ready", "prompt": "在开发机上执行任务", "context_prompt": "执行任务",
                                         "output_contract": { "results": [{ "name": "tasks", "type": "table_rows", "target": "tasks" }, { "name": "report", "type": "richtext", "title": "报告" }] }, "checks": [], "blockers": [], "warnings": [] },
                           "program": { "language": "js", "api_version": 4, "source": staged["object_id"], "digest": aiworkspace_core::wish::macro_digest(&source(), &manifest()), "manifest": manifest(), "produces": ["tasks", "report"], "size": source().len() } } },
            { "op": "entity.create", "entity_id": "blk-w", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "d", "placement": { "x": 0, "y": 0, "w": 400, "h": 300 }, "payload": { "view": { "type": "wish" }, "source_ref": { "entity_id": "w" } } },
        ]))
        .await;
        srv.rpc("acl.set", json!({ "changes": [{ "subject": "bob", "resource": "/", "allow": ["read"] }] })).await;
        let _ = lab.srv.set(srv);
        (lab, state)
    }

    async fn go(lab: &Lab, todo: &str, mode: &str) -> String {
        let ready = lab.srv().call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": todo, "mode": mode }, "location": { "cell_id": "blk-w" } })).await["result"].clone();
        assert_eq!(ready["ready"], true, "{ready}");
        let p = json!({ "program": "wish.xllm@1", "idempotency_key": "x", "params": { "wish_id": "w", "stage": "run", "execution": { "mode": "delegated", "confirm_token": ready["confirm_token"] } } });
        let (a, b) = tokio::join!(lab.srv().call_as("tok-bob", "proc.start", p.clone()), lab.srv().call_as("tok-bob", "proc.start", p));
        assert_eq!(a["result"]["run_id"], b["result"]["run_id"], "{a} {b}");
        a["result"]["run_id"].as_str().unwrap_or_else(|| panic!("{a}")).to_string()
    }

    async fn ended(lab: &Lab, id: &str) -> Value {
        for _ in 0..900 {
            let v = lab.srv().rpc("proc.get", json!({ "run_id": id })).await;
            if !matches!(v["state"].as_str(), Some("queued" | "running" | "validating" | "applying")) {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("run {id} did not end: {}", lab.srv().rpc("proc.get", json!({ "run_id": id })).await);
    }

    async fn until(what: &str, f: impl Fn() -> bool) {
        for _ in 0..300 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{what} did not happen");
    }

    async fn step_running(lab: &Lab, id: &str, action: &str) {
        for _ in 0..300 {
            let v = lab.srv().rpc("proc.get", json!({ "run_id": id })).await;
            if v["steps"].as_array().into_iter().flatten().any(|s| s["name"] == json!(action) || s["action"] == json!(action)) {
                tokio::time::sleep(Duration::from_millis(500)).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{action} did not start: {}", lab.srv().rpc("proc.get", json!({ "run_id": id })).await);
    }

    fn sleeping(secs: u32) -> bool {
        std::process::Command::new("pgrep").args(["-f", &format!("^sleep {secs}$")]).output().is_ok_and(|o| !o.stdout.is_empty())
    }

    async fn state_of(lab: &Lab, todo: &str) -> Value {
        lab.srv().records("tasks").await.into_iter().find(|r| r["record_id"] == json!(todo)).unwrap()["values"]["state"].clone()
    }

    pub async fn scenario() {
        let (lab, state) = start().await;
        let srv = lab.srv();
        let devices = srv.rpc("macro.devices", json!({ "refresh": true })).await;
        let list = devices["devices"].as_array().unwrap();
        assert_eq!(list.iter().map(|d| (d["name"].as_str().unwrap(), d["online"] == json!(true), d["exec"] == json!(true))).collect::<Vec<_>>(), [("工作机", true, true), ("OOD1", true, true)], "{devices}");
        let bind = |id: &str, root: &Path| json!([{ "runtime_id": id, "root": root }]);
        let published = srv.rpc_raw("macro.publish", json!({ "wish_id": "w", "bindings": { "dev": bind("rt_dev", &lab.dev), "ood": bind("rt_ood", &lab.ood) }, "confirm_buckyos": ["rt_dev", "rt_ood"], "open": true, "subjects": ["bob"] })).await;
        assert_eq!(published["result"]["release"]["version"], 1, "{published}");
        let tools = srv.call_as("tok-bob", "macro.targets", json!({ "wish_id": "w", "refresh": true })).await["result"].clone();
        assert_eq!(tools["targets"][0]["devices"][0]["tools"]["git"]["present"], true, "{tools}");

        println!("- a run on two devices");
        let id = go(&lab, "t1", "ok").await;
        let run = ended(&lab, &id).await;
        srv.done(&run);
        assert_eq!(lab.effects(), 2, "one command, a prompt of two lines");
        assert_eq!(std::fs::read_to_string(lab.dev.join("effects.log")).unwrap(), format!("t1 {PROMPT}\n"));
        assert_eq!(std::fs::read_to_string(lab.dev.join(format!("runs/{id}/prompt.md"))).unwrap(), PROMPT);
        assert_eq!(std::fs::read_to_string(lab.ood.join(format!("inbox/{id}.md"))).unwrap(), PROMPT);
        assert_eq!(std::fs::read_dir(lab.ood.join("inbox")).unwrap().count(), 1, "no partial file is left");
        assert_eq!(state_of(&lab, "t1").await, "完成");
        let made = run["record"]["outputs"]["results"].as_array().unwrap().iter().find(|r| r["name"] == json!("report")).unwrap()["entity_id"].clone();
        let report = srv.rpc("doc.read", json!({ "entity_id": made })).await.to_string();
        assert!(report.contains("No commits yet on main|3|no such thing|true|true"), "{report}");
        let codes: Vec<(String, Value)> = run["steps"].as_array().unwrap().iter().filter(|s| s["kind"] == json!("exec")).map(|s| (s["name"].as_str().or(s["action"].as_str()).unwrap_or("").to_string(), s["exit_code"].clone())).collect();
        assert_eq!(codes, [("status".to_string(), json!(0)), ("note".into(), json!(0)), ("fail".into(), json!(3)), ("digest".into(), json!(0))], "{run}");
        assert!(!lab.root.join("state/macro_runs").join(&id).exists(), "the run directory is gone");

        println!("- a cancelled run stops its command");
        let id = go(&lab, "t2", "slow").await;
        step_running(&lab, &id, "wait").await;
        assert!(sleeping(4127));
        let begun = Instant::now();
        srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": id })).await;
        let run = ended(&lab, &id).await;
        assert_eq!(run["state"], "cancelled", "{run}");
        assert!(begun.elapsed() < Duration::from_secs(30) && !sleeping(4127), "{:?}", begun.elapsed());
        assert_eq!(state_of(&lab, "t2").await, "待开发");

        println!("- a command over its time ends the run, nothing after it starts");
        let id = go(&lab, "t3", "hang").await;
        let run = ended(&lab, &id).await;
        assert_eq!(run["state"], "failed", "{run}");
        assert!(!lab.dev.join("after.txt").exists() && run.to_string().contains("COMMAND_TIMED_OUT"), "{run}");
        assert_eq!(run["error"]["sub_code"], "RUN_HALTED", "{run}");

        println!("- the device is lost for a while in the middle of a command");
        let before = lab.effects();
        let id = go(&lab, "t4", "short").await;
        step_running(&lab, &id, "wait").await;
        lab.net.cut(true);
        tokio::time::sleep(Duration::from_secs(4)).await;
        lab.net.cut(false);
        let run = ended(&lab, &id).await;
        srv.done(&run);
        assert_eq!(lab.effects(), before + 2, "{run}");

        println!("- the Agent restarts in the middle of a command: the next attempt asks for the same one");
        let before = lab.effects();
        let id = go(&lab, "t5", "short").await;
        step_running(&lab, &id, "wait").await;
        lab.boot();
        state
            .with_ws(&srv.ws, |ws| {
                let mut exec = ws.wish_run(&aiworkspace_store::Caller::user("alice"), &id)?["detail"]["exec"].clone();
                exec["lease_until"] = json!("2020-01-01T00:00:00.000Z");
                ws.wish_run_set(&id, None, None, None, None, Some(&json!({ "exec": exec })))
            })
            .unwrap();
        aiworkspace_server::wish::macros::tick(&state).await;
        let run = ended(&lab, &id).await;
        srv.done(&run);
        assert_eq!(lab.effects(), before + 2, "no command ran twice: {run}");
        assert_eq!(run["steps"].as_array().unwrap().iter().filter(|s| s["kind"] == json!("exec")).count(), 5, "{run}");

        println!("- the service restarts in the middle of a command: a new attempt asks for the same one");
        let before = lab.effects();
        let id = go(&lab, "t6", "mid").await;
        step_running(&lab, &id, "wait").await;
        state.wish.drop_hosted(&id);
        state.wish.unregister(&id);
        let run = loop {
            aiworkspace_server::wish::macros::tick(&state).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let v = srv.rpc("proc.get", json!({ "run_id": id })).await;
            if matches!(v["state"].as_str(), Some("succeeded" | "failed" | "cancelled")) {
                break v;
            }
        };
        srv.done(&run);
        assert_eq!(lab.effects(), before + 2, "no command ran twice: {run}");

        println!("- a command that prints more than a call can carry keeps the end of its output");
        let id = go(&lab, "t7", "loud").await;
        let run = ended(&lab, &id).await;
        srv.done(&run);

        println!("- a run cancelled while its Agent is away: the next Agent stops the command");
        let id = go(&lab, "t8", "slow").await;
        step_running(&lab, &id, "wait").await;
        lab.boot();
        state
            .with_ws(&srv.ws, |ws| {
                let mut exec = ws.wish_run(&aiworkspace_store::Caller::user("alice"), &id)?["detail"]["exec"].clone();
                exec["lease_until"] = json!("2020-01-01T00:00:00.000Z");
                ws.wish_run_set(&id, None, None, None, None, Some(&json!({ "exec": exec })))
            })
            .unwrap();
        assert_eq!(srv.rpc("proc.get", json!({ "run_id": id })).await["state"], "interrupted");
        assert!(sleeping(4127));
        srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": id })).await;
        let run = ended(&lab, &id).await;
        assert_eq!(run["state"], "cancelled", "{run}");
        assert!(!sleeping(4127), "{run}");

        println!("- an offline device starts nothing");
        lab.net.cut(true);
        let r = srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t2" }, "location": { "cell_id": "blk-w" }, "refresh": true })).await["result"].clone();
        assert!(r["confirm_token"].is_null() && r.to_string().contains("TARGET_OFFLINE"), "{r}");
        until("every sleep ends", || !sleeping(4127)).await;
    }

    struct Remote {
        http: reqwest::Client,
        url: String,
        token: String,
    }

    #[async_trait]
    impl MacroService for Remote {
        async fn call(&self, method: &str, params: Value) -> Result<Value, ServiceError> {
            let lost = |e: reqwest::Error| ServiceError { code: "UNAVAILABLE".into(), detail: e.to_string(), answered: false };
            let sent = self.http.post(&self.url).json(&json!({ "method": method, "params": params, "sys": [node_executor::now_ms(), self.token] })).send().await.map_err(lost)?;
            let r: Value = sent.json().await.map_err(lost)?;
            answer(r["result"].clone())
        }
    }

    async fn gate(State(host): State<Arc<MacroHost>>, axum::Json(req): axum::Json<Value>) -> axum::Json<Value> {
        let sys = json!([req["sys"][0]]);
        axum::Json(match libopendan::macros::call(&host, req["method"].as_str().unwrap_or(""), &req["params"]).await {
            Ok(v) => json!({ "result": v, "sys": sys }),
            Err(e) => json!({ "error": e.to_string(), "sys": sys }),
        })
    }

    async fn lab(config: Value) {
        let dir = PathBuf::from(config["dir"].as_str().unwrap());
        let text = |v: &Value| v.as_str().unwrap().to_string();
        let agent = Arc::new(FsAgentStateClient::open(&dir.join("agent_root"), "did:web:bot.example", None, None).unwrap());
        let net = Arc::new(Network::default());
        for m in config["machines"].as_array().unwrap() {
            let (id, name) = (text(&m["runtime_id"]), text(&m["name"]));
            let did = format!("did:web:{}.example", id.replace('_', "-"));
            let env = m["env"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), text(v))).collect();
            let (exec, work) = node(&dir, &id, &did, env).await;
            net.nodes.lock().unwrap().insert(did.clone(), exec);
            enrol(&agent, &id, &name, &did, &work).await;
        }
        libopendan::runtime::set_node_connector(Arc::new(Link(net)));
        let remote = Remote { http: reqwest::Client::new(), url: text(&config["service"]), token: text(&config["token"]) };
        let host = MacroHost::new(agent, &dir.join("agent_root"), Arc::new(remote));
        let app = axum::Router::new().route("/kapi/{agent_id}", axum::routing::post(gate)).with_state(host);
        let listener = tokio::net::TcpListener::bind(config["listen"].as_str().unwrap()).await.unwrap();
        println!("lab ready");
        axum::serve(listener, app).await.unwrap();
    }

    pub fn main() {
        match std::env::args().nth(1).as_deref() {
            Some("worker") => node_executor::worker::worker_main(),
            Some("lab") => {
                let config = std::fs::read(std::env::args().nth(2).unwrap()).unwrap();
                return tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(lab(serde_json::from_slice(&config).unwrap()));
            }
            _ => {}
        }
        run_test(scenario);
        println!("device_real: ok");
    }
}

fn main() {
    #[cfg(unix)]
    real::main();
}
