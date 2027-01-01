#[cfg(unix)]
#[path = "common/wishkit.rs"]
mod wishkit;

#[cfg(unix)]
#[path = "common/command_daemon.rs"]
mod command_daemon;

#[cfg(unix)]
mod real {
    use super::wishkit::{self, model, run_test, Srv};
    use agent_tool::runtime::node::{NodeExecutorConnector, NodeIo};
    use async_trait::async_trait;
    use axum::extract::State;
    use base64::Engine;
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
    use std::time::Duration;

    const APP: &str = "bot.example";
    const OOD: &str = "did:web:ood1.example";
    const SIGN: &str = "did:web:sign.example";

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
        disconnect: tokio::sync::Notify,
        offline_once: AtomicBool,
        read_only: AtomicBool,
        offsets: Mutex<Vec<u64>>,
    }

    struct Link(Arc<Network>);

    #[async_trait]
    impl NodeExecutorConnector for Link {
        async fn connect(&self, node_did: &str) -> std::io::Result<Box<dyn NodeIo>> {
            let net = self.0.clone();
            let dst = matches!(node_did, OOD | SIGN);
            if dst && net.offline_once.swap(false, Ordering::SeqCst) {
                return Err(std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "disconnected during copy"));
            }
            let (a, mut b) = tokio::io::duplex(1 << 20);
            if node_did == SIGN {
                let mut remote = tokio::net::UnixStream::connect(std::env::var_os("AIWS_TEST_SIGN_SOCKET").unwrap()).await?;
                tokio::spawn(async move {
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut b, &mut remote) => {}
                        _ = net.disconnect.notified() => {}
                    }
                });
            } else {
                let Some(node) = net.nodes.lock().unwrap().get(node_did).cloned() else {
                    return Err(std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "no route to the device"));
                };
                tokio::spawn(async move {
                    tokio::select! {
                        _ = node.serve(b) => {}
                        _ = net.disconnect.notified(), if dst => {}
                    }
                });
            }
            Ok(Box::new(a))
        }
        async fn session_token(&self) -> Result<String, String> {
            Ok(format!("{APP}@alice"))
        }
    }

    fn config(work: &Path, env: BTreeMap<String, String>, read_only: bool) -> ExecutorConfig {
        let agent = AppId::parse(APP).unwrap().app_did().to_string();
        ExecutorConfig {
            enabled: true,
            revision: format!("sha256:r{}", 1 + read_only as u8),
            generation: 1 + read_only as u64,
            auth_valid_until_ms: node_executor::now_ms() + 3_600_000,
            allowed_devices: vec!["did:dev:peer".into()],
            principal_bindings: BTreeMap::from([(
                agent.clone(),
                ExecutorPrincipalBinding {
                    app_instance_id: format!("{APP}@alice").parse().unwrap(),
                    agent_generation: 1,
                    binding_generation: 1,
                    enabled: true,
                    app_installed: true,
                    permission_mode: if read_only { AgentPermissionMode::ReadOnly } else { AgentPermissionMode::ReadWrite },
                },
            )]),
            profiles: BTreeMap::from([(
                "dev".into(),
                ExecutorProfile {
                    run_as: None,
                    workdir_roots: vec![work.to_string_lossy().into()],
                    env,
                    principals: vec![agent],
                    ops: ExecutorOp::ALL.to_vec(),
                },
            )]),
            limits: ExecutorLimits::default(),
        }
    }

    async fn node(dir: &Path, name: &str, did: &str, env: BTreeMap<String, String>, net: Arc<Network>) -> (NodeExecutor, PathBuf) {
        let work = dir.join(name).join("work");
        std::fs::create_dir_all(work.join("app")).unwrap();
        let exec = NodeExecutor::open_with_options(
            ExecutorHost {
                node_id: name.into(),
                node_did: did.into(),
                store_dir: dir.join(name).join("ledger"),
                worker: WorkerLauncher {
                    program: std::env::current_exe().unwrap(),
                    args: vec!["worker".into()],
                },
                shell: node_executor::default_shell(),
                verifier: Arc::new(Verifier),
                rbac: Arc::new(AllowAll),
            },
            ExecutorOptions {
                identity_mode: ExecutorIdentityMode::CurrentUser,
                ..Default::default()
            },
        )
        .unwrap();
        exec.apply_config(Some(config(&work, env.clone(), false))).await;
        let (kept, root) = (exec.clone(), work.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                kept.apply_config(Some(config(&root, env.clone(), net.read_only.load(Ordering::SeqCst)))).await;
            }
        });
        (exec, work)
    }

    async fn enrol(agent: &FsAgentStateClient, id: &str, name: &str, did: &str, work: &Path) {
        let r = RuntimeRegister {
            runtime_id: id.into(),
            connector: RuntimeConnector::NodeExecutor {
                node_did: (!did.is_empty()).then(|| did.into()),
                executor_id: did.is_empty().then(|| "dev".into()),
                profile_id: "dev".into(),
            },
            name: name.into(),
            desc: String::new(),
            enabled: true,
            default: false,
            grant: RuntimeGrant {
                roots: vec![work.into()],
                ..Default::default()
            },
        };
        agent.runtimes().register(&r, "alice").await.unwrap();
    }

    struct Wire {
        lab: Arc<Lab>,
        dead: Arc<AtomicBool>,
    }

    #[async_trait]
    impl MacroService for Wire {
        async fn command_session(&self, agent_id: &str) -> Option<(String, String, String)> {
            assert_eq!(agent_id, APP);
            Some((self.lab.endpoint.clone(), "did:web:test.example".into(), session()))
        }
        async fn call(&self, method: &str, params: Value) -> Result<Value, ServiceError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(ServiceError {
                    code: "UNAVAILABLE".into(),
                    detail: "the Agent is gone".into(),
                    answered: false,
                });
            }
            if method == "proc.step" && params["phase"] == "progress" {
                let n = params["bytes_copied"].as_u64().unwrap();
                let net = &self.lab.net;
                let mut offsets = net.offsets.lock().unwrap();
                if n > 0 && offsets.iter().all(|v| *v == 0) {
                    assert!(n < params["size"].as_u64().unwrap());
                    net.offline_once.store(true, Ordering::SeqCst);
                    net.disconnect.notify_waiters();
                }
                offsets.push(n);
            }
            // Interrupt the Agent after the workspace persisted the copy but before the
            // program saw its receipt. A new attempt must reuse both completed steps.
            let lost = method == "proc.step" && params["phase"] == "end" && params["result"]["result"]["state"] == "completed";
            let srv = self.lab.srv();
            let report = lost.then(|| json!({"run_id":params["run_id"],"attempt":params["attempt"],"interrupted":true,
                "error":{"code":"INTERRUPTED","detail":"lost the copy receipt"}}));
            let r = srv.call_as("tok-bot", method, params).await;
            if let Some(report) = report {
                assert_eq!(r["result"]["state"],"done","{r}");
                let stopped = srv.call_as("tok-bot", "proc.report", report).await;
                assert_eq!(stopped["result"]["ok"],true,"{stopped}");
                return Err(ServiceError { code:"RUN_REVOKED".into(),detail:"the attempt ended".into(),answered:true });
            }
            answer(r["result"].clone())
        }
    }

    struct Lab {
        srv: OnceLock<Srv>,
        agent: Arc<dyn AgentStateClient>,
        root: PathBuf,
        net: Arc<Network>,
        endpoint: String,
        calls: Mutex<Vec<Value>>,
        host: Mutex<Option<(Arc<MacroHost>, Arc<AtomicBool>)>>,
    }

    impl Lab {
        fn srv(&self) -> &Srv {
            self.srv.get().unwrap()
        }
        fn boot(self: &Arc<Self>) {
            let dead = Arc::new(AtomicBool::new(false));
            let host = MacroHost::new(
                self.agent.clone(),
                &self.root,
                Arc::new(Wire {
                    lab: self.clone(),
                    dead: dead.clone(),
                }),
            );
            if let Some((_, old)) = self.host.lock().unwrap().replace((host, dead)) {
                old.store(true, Ordering::SeqCst);
            }
        }
        fn host(&self) -> Arc<MacroHost> {
            self.host.lock().unwrap().as_ref().unwrap().0.clone()
        }
    }

    fn session() -> String {
        let claims = json!({"appid":APP,"sub":"alice","principal_kind":"app","target_kind":"app","token_use":"session"});
        format!(
            "eyJhbGciOiJub25lIn0.{}.signature",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
        )
    }

    async fn krpc(State(lab): State<Arc<Lab>>, axum::Json(req): axum::Json<Value>) -> axum::Json<Value> {
        let sys = json!([req["sys"][0]]);
        if !req["method"].as_str().unwrap().starts_with("macro.") {
            assert_eq!(req["sys"][1], session());
            let reply = match req["method"].as_str().unwrap() {
                "system.buckyos_info.get" => json!({"version":"0.7.1","token":"secret"}),
                "bucket.list_objects" => {
                    assert_eq!(req["params"]["prefix"], "releases/");
                    assert_eq!(req["params"]["bucket_id"], "user/app/alice/project");
                    json!({"items":[{"key":"releases/a","metadata":{"token":"secret"}}]})
                }
                "get_task" => {
                    assert_eq!(req["params"]["task_id"], "child");
                    json!({"task":{"task_id":"child","parent_id":"transcode","phase":"running","progress":0.5,"token":"secret"}})
                }
                "get_subtasks" => json!({ "tasks": [] }),
                _ => panic!("unexpected operation {req}"),
            };
            lab.calls.lock().unwrap().push(req);
            return axum::Json(json!({"result":reply,"sys":sys}));
        }
        axum::Json(match libopendan::macros::call(&lab.host(), req["method"].as_str().unwrap(), &req["params"]).await {
            Ok(v) => json!({ "result": v, "sys": sys }),
            Err(e) => json!({ "error": e.to_string(), "sys": sys }),
        })
    }

    const BODY: &str = r#"
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['编号','状态','提示词'] }, params, commands, confirm:true,exclusive:'todo' })
  const {todo}=aiws.request.params
  if (aiws.runtime || aiws.copy) throw Error('legacy bridge')
  for (const name of ['net','run','env']) {
    if ((await Deno.permissions.query({name})).state==='granted') throw Error('unexpected permission '+name)
  }
  const info=await aiws.buckyos.command('system.info')
  const page=await aiws.buckyos.command('bucket.ls',{target:'obj://bucket/user/app/alice/project/releases/'})
  const {task}=await aiws.buckyos.command('task.get',{task_id:'child'})
  if (info.version!=='0.7.1'||page.items[0].key!=='releases/a'||task.phase!=='running') throw Error('unexpected provider result')
  aiws.result.rows('tasks', 'tasks', [{ 编号: todo, 状态: '完成' }], { key: ['编号'], fields: ['编号', '状态'], title: '任务' })
  aiws.result.text('report',info.version+' '+page.items[0].key+' '+task.phase,{title:'报告'})
}"#;

    fn manifest() -> Value {
        let f = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
        json!({
            "inputs": { "tasks": { "entity_id": "tasks", "type_id": "buckyos.table-source", "fields": [f("no", "编号"), f("state", "状态"), f("prompt", "提示词")] } },
            "results": { "tasks": { "type": "table_rows", "input": "tasks", "fields": [f("no", "编号"), f("state", "状态")] }, "report": { "type": "richtext" } },
            "params": { "todo": { "type": "record", "input": "tasks", "show": ["状态"], "title": "任务" }, "prompt": { "type": "text", "from": "todo.提示词" }, "mode": { "type": "enum", "values": ["ok", "slow", "short", "mid", "loud", "hang"], "default": "ok" } },
            "commands": ["system.info", "bucket.ls", "task.get"],
            "confirm": true, "exclusive": "todo"
        })
    }

    fn source_for(m: &Value) -> String {
        format!("const params = {}\nconst commands = {}\n{BODY}", m["params"], m["commands"])
    }

    fn source() -> String {
        source_for(&manifest())
    }

    const PROMPT: &str = "实现登录；$(rm -rf /) `id` \"引号\"\n第二行";

    async fn start() -> (Arc<Lab>, Arc<aiworkspace_server::AppState>) {
        let dir = tempfile::tempdir().unwrap();
        wishkit::command_tools();
        let net = Arc::new(Network::default());
        libopendan::runtime::set_node_connector(Arc::new(Link(net.clone())));
        let root = dir.path().join("agent_root");
        let agent = Arc::new(FsAgentStateClient::open(&root, "did:web:bot.example", None, None).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let gateway = format!("{endpoint}/kapi");
        let lab = Arc::new(Lab {
            srv: OnceLock::new(),
            agent,
            root,
            net,
            endpoint,
            host: Mutex::default(),
            calls: Mutex::default(),
        });
        lab.boot();
        let app = axum::Router::new().route("/kapi/{agent_id}", axum::routing::post(krpc)).with_state(lab.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let nfs = wishkit::nfs::Nfs::start(dir.path()).await;
        let svc = aiworkspace_store::Service::open(&dir.path().join("data"), nfs.objects().await).unwrap();
        let tokens: aiworkspace_server::auth::StaticTokens =
            serde_json::from_value(json!({ "dev_mode": true, "tokens": { "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-bot": { "principal": "did:web:bot.example", "class": "agent", "owner": "alice" } } })).unwrap();
        let limits = aiworkspace_server::Limits {
            agent_gateway: Some(gateway),
            ..Default::default()
        };
        let state = aiworkspace_server::AppState::new(svc, Arc::new(tokens), limits, None, aiworkspace_server::wish::WishConfig::default());
        let _ = state.ndm_gateway.set(nfs.base.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = aiworkspace_server::build_router(state.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut srv = Srv {
            base: format!("http://{addr}/kapi/aiworkspace"),
            http: reqwest::Client::new(),
            model: model(),
            _dir: dir,
            ws: String::new(),
            nfs,
        };
        srv.ws = srv.rpc("ws.create", json!({ "title": "开发" })).await["workspace_id"].as_str().unwrap().to_string();
        let put = srv.nfs.put("alice", "assets", "macro.js", source().into_bytes()).await;
        let staged = srv
            .rpc(
                "asset.import_object",
                json!({ "bucket_id": put["bucket_id"], "key": put["key"], "media_type": "text/javascript" }),
            )
            .await;
        let text = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
        let row = |id: &str| json!({ "record_id": id, "values": { "no": id, "state": "待开发", "prompt": PROMPT } });
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "s", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "看板" } },
            { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "s", "name": "看板", "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "看板", "content_folder_id": "sf-content" } },
            { "op": "entity.create", "entity_id": "tasks", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "a", "name": "任务", "payload": { "fields": [text("no", "编号"), text("state", "状态"), text("prompt", "提示词")] } },
            { "op": "table.insert_records", "source_id": "tasks", "records": [row("t1"), row("t2"), row("t3"), row("t4"), row("t5"), row("t6"), row("t7"), row("t8"), row("t9")] },
            { "op": "entity.create", "entity_id": "w", "type_id": "buckyos.wish", "parent_id": "sf-content", "order_key": "w", "name": "开发",
              "payload": { "title": "开发", "prompt": "在开发机上执行任务", "executor": "xllm", "output_mode": "overwrite", "output": { "container_id": "sf-content", "surface_id": "sf", "name": "结果" },
                           "inputs": [{ "name": "tasks", "entity_id": "tasks", "selector": { "kind": "entity" }, "version": { "mode": "follow" } }],
                           "analysis": { "schema_version": "wish.analysis.v3", "status": "ready", "prompt": "在开发机上执行任务", "context_prompt": "执行任务",
                                         "output_contract": { "results": [{ "name": "tasks", "type": "table_rows", "target": "tasks" }, { "name": "report", "type": "richtext", "title": "报告" }] }, "checks": [], "blockers": [], "warnings": [] },
                           "program": { "language": "js", "api_version": aiworkspace_core::wish::COMMANDS_API_VERSION, "source": staged["object_id"], "digest": aiworkspace_core::wish::macro_digest(&source(), &manifest()), "manifest": manifest(), "produces": ["tasks", "report"], "size": source().len() } } },
            { "op": "entity.create", "entity_id": "blk-w", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "d", "placement": { "x": 0, "y": 0, "w": 400, "h": 300 }, "payload": { "view": { "type": "wish" }, "source_ref": { "entity_id": "w" } } },
        ]))
        .await;
        srv.rpc("acl.set", json!({ "changes": [{ "subject": "bob", "resource": "/", "allow": ["read"] }] })).await;
        let _ = lab.srv.set(srv);
        (lab, state)
    }

    async fn go(lab: &Lab, todo: &str, mode: &str, runtime: Value) -> String {
        let ready = lab
            .srv()
            .call_as(
                "tok-bob",
                "macro.prepare",
                json!({ "wish_id": "w", "params": { "todo": todo, "mode": mode }, "runtime": runtime, "location": { "cell_id": "blk-w" } }),
            )
            .await["result"]
            .clone();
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

    async fn allow(srv: &Srv, table: &[(&str, &str)]) {
        let row = |(name, line): &(&str, &str)| json!({ "name": name, "line": if line.is_empty() { name } else { line } });
        let custom: Vec<Value> = table.iter().filter(|(name, _)| !name.contains('.')).map(row).collect();
        let settings = srv.rpc("macro.commands", json!({})).await;
        let settings = srv.rpc("macro.set_commands", json!({ "revision": settings["revision"], "commands": custom })).await;
        srv.rpc("macro.grant", json!({ "revision": settings["revision"], "commands": table.iter().map(row).collect::<Vec<_>>() })).await;
    }

    async fn install_commands(srv: &Srv, table: &[(&str, &str)], body: &str) {
        let mut m = manifest();
        m["commands"] = json!(table.iter().map(|(name, _)| name).collect::<Vec<_>>());
        let code = format!(
            r#"
export default async function main(aiws) {{
  aiws.declare({{inputs:{{tasks:['编号','状态','提示词']}},params:{},commands:{},confirm:true,exclusive:'todo'}})
  const {{todo,mode}}=aiws.request.params
  {}
  aiws.result.rows('tasks','tasks',[{{编号:todo,状态:'完成'}}],{{key:['编号'],fields:['编号','状态'],title:'任务'}})
  aiws.result.text('report','ok',{{title:'报告'}})
}}"#,
            m["params"], m["commands"], body
        );
        let put = srv.nfs.put("alice", "assets", "direct.js", code.as_bytes().to_vec()).await;
        let asset = srv
            .rpc(
                "asset.import_object",
                json!({"bucket_id":put["bucket_id"],"key":put["key"],"media_type":"text/javascript"}),
            )
            .await;
        let program = json!({"language":"js","api_version":aiworkspace_core::wish::COMMANDS_API_VERSION,"source":asset["object_id"],"digest":aiworkspace_core::wish::macro_digest(&code,&m),"manifest":m,"produces":["tasks","report"],"size":code.len()});
        let rev = srv.rpc("doc.read", json!({"entity_id":"w"})).await["content"]["key_revs"]["program"].clone();
        srv.commit(json!([{"op":"entity.set_keys","entity_id":"w","keys":[{"key":"program","value":program,"expect":{"rev":rev}}]}]))
            .await;
        allow(srv, table).await;
        srv.rpc("macro.publish", json!({"wish_id":"w","open":true,"subjects":["bob"]})).await;
    }

    fn ledger(root: &Path) -> (Vec<Value>, u64) {
        let mut records = Vec::new();
        let mut total = 0;
        for entry in std::fs::read_dir(root.join("operations")).unwrap() {
            let dir = entry.unwrap().path();
            records.push(serde_json::from_slice(&std::fs::read(dir.join("request.json")).unwrap()).unwrap());
            total += std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum::<u64>();
        }
        (records, total)
    }

    /// The Agent's own command and a macro's end alike on the same machine: account, directory, output and exit code.
    async fn compare(lab: &Lab, root: &Path, program: &str, args: &[&str], todo: &str) {
        let srv = lab.srv();
        let store = root.parent().unwrap().join("ledger");
        let env = BTreeMap::from([("EXPLICIT".to_owned(), "ok".to_owned())]);
        install_commands(
            srv,
            &[("tool", program)],
            &format!("const r=await aiws.exec('tool',{},{{env:{{EXPLICIT:'ok'}},timeout_ms:60000}}); if(r.state!=='exited')throw Error(JSON.stringify(r))", json!(args)),
        )
        .await;
        let runtime = lab.agent.runtimes().lookup("rt_dev").await.unwrap().unwrap();
        let target = libopendan::runtime::open_node_target(&runtime, &lab.root.join("compare"))
            .await
            .unwrap()
            .into_inner()
            .in_run("agent-compare");
        let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (before, start) = ledger(&store);
        let op = format!("agent-{todo}");
        let mut status = target
            .submit_program(&op, program, &args, root.to_str().unwrap(), &env, 60000, 1024 * 1024, Duration::ZERO)
            .await
            .unwrap();
        while !status.state.is_terminal() {
            status = target.operation(&op, Duration::from_secs(1)).await.unwrap();
        }
        let result = status.result.unwrap();
        let stdout = target.operation_output(&op, ExecutorChannel::Stdout, 65536).await.unwrap();
        let stderr = target.operation_output(&op, ExecutorChannel::Stderr, 65536).await.unwrap();
        let (mid, halfway) = ledger(&store);
        assert_eq!(mid.len(), before.len() + 1);
        if program == "git" {
            assert_eq!(result.exit_code, Some(0), "{}", String::from_utf8_lossy(&stderr));
            std::fs::rename(root.join("clone"), root.join(format!("agent-{todo}"))).unwrap();
        }
        let id = go(lab, todo, "ok", json!("rt_dev")).await;
        let run = ended(lab, &id).await;
        srv.done(&run);
        assert_eq!(run["steps"].as_array().unwrap().len(), 1);
        let step = &run["steps"][0];
        assert_eq!(step["process_state"], "exited", "{step}");
        assert_eq!(step["exit_code"], json!(result.exit_code));
        assert_eq!(step["stdout"], String::from_utf8_lossy(&stdout).as_ref());
        assert_eq!(step["stderr"], String::from_utf8_lossy(&stderr).as_ref());
        assert_eq!(step["store_id"], target.store_id());
        assert!(step["command"].as_str().unwrap().starts_with(program), "{step}");
        assert_eq!(step["account"], target.described().info.home.as_deref().and_then(|h| h.rsplit('/').next()).unwrap());
        if program == "git" {
            assert_eq!(step["exit_code"], 0);
            std::fs::rename(root.join("clone"), root.join(format!("aiws-{todo}"))).unwrap();
        } else {
            assert_eq!(step["exit_code"], 17);
            assert_eq!(step["stdout"], format!("out ok {}\n", root.display()));
            assert_eq!(step["stderr"], "err\n");
            assert_eq!(std::fs::read_to_string(root.join("starts")).unwrap(), "xx");
        }
        let public = srv.call_as("tok-bob", "proc.get", json!({"run_id":id})).await;
        let visible = &public["result"]["steps"][0];
        assert_eq!(visible["exit_code"], step["exit_code"]);
        assert!(visible["stdout"].is_null() && visible["stderr"].is_null() && visible["store_id"].is_null() && visible["op_id"].is_null());
        let (after, total) = ledger(&store);
        assert_eq!(after.len(), mid.len() + 1);
        let request = |id: &str| after.iter().find(|r| r["identity"]["op_id"] == id).unwrap();
        let a = request(&op);
        let b = request(step["op_id"].as_str().unwrap());
        assert_eq!(a["spec"], b["spec"]);
        assert_eq!(b["spec"]["kind"], "exec");
        assert_eq!(a["reservation_bytes"], b["reservation_bytes"]);
        println!(
            "comparison {todo} agent={op} run={id} op={} reserve={} operation_bytes={}/{} stdout={} stderr={}",
            step["op_id"],
            b["reservation_bytes"],
            halfway - start,
            total - halfway,
            stdout.len(),
            stderr.len()
        );
    }

    async fn direct(lab: &Arc<Lab>, agent: &FsAgentStateClient, dst: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let srv = lab.srv();
        let did = "did:web:dev.example";
        let env = BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]);
        let (work, _daemon) = if let Some(bin) = std::env::var_os("AIWS_TEST_DAEMON") {
            let dir = srv._dir.path().join("standalone");
            let work = dir.join("dev/work");
            std::fs::create_dir_all(&work).unwrap();
            let child = super::command_daemon::start(Path::new(&bin), &dir, config(&work, env, false)).await;
            enrol(agent, "rt_dev", "Dev", "", &work).await;
            (work, Some(child))
        } else {
            let (exec, work) = node(srv._dir.path(), "dev", did, env, lab.net.clone()).await;
            lab.net.nodes.lock().unwrap().insert(did.into(), exec);
            enrol(agent, "rt_dev", "Dev", did, &work).await;
            (work, None)
        };
        let check = work.join("check");
        std::fs::write(
            &check,
            "#!/bin/sh\nprintf x >> starts\nprintf 'out %s %s\\n' \"$EXPLICIT\" \"$PWD\"\nprintf 'err\\n' >&2\nexit 17\n",
        )
        .unwrap();
        std::fs::set_permissions(&check, std::fs::Permissions::from_mode(0o755)).unwrap();
        compare(lab, &work, check.to_str().unwrap(), &[], "t3").await;
        if std::env::var_os("AIWS_COMPARE_CLONE").is_some() {
            use std::process::Command;
            for (todo, size) in [("t4", 4096), ("t5", 200 * 1024 * 1024)] {
                let repo = work.join(format!("repo-{todo}"));
                std::fs::create_dir(&repo).unwrap();
                let git = |args: &[&str]| assert!(Command::new("git").current_dir(&repo).args(args).status().unwrap().success());
                git(&["init", "-q", "-b", "main"]);
                std::io::copy(
                    &mut std::io::Read::take(std::fs::File::open("/dev/urandom").unwrap(), size),
                    &mut std::fs::File::create(repo.join("data")).unwrap(),
                )
                .unwrap();
                git(&["add", "data"]);
                git(&[
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.org",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "-qm",
                    "fixture",
                ]);
                compare(lab, &work, "git", &["clone", "-q", "--no-local", repo.to_str().unwrap(), "clone"], todo).await;
                println!(
                    "git {todo} checkout={size} pack={}",
                    std::fs::read_dir(work.join(format!("aiws-{todo}/.git/objects/pack")))
                        .unwrap()
                        .map(|p| p.unwrap())
                        .filter(|p| p.path().extension().is_some_and(|s| s == "pack"))
                        .map(|p| p.metadata().unwrap().len())
                        .sum::<u64>()
                );
            }
        }
        let script = |name: &str, body: &str| {
            let path = work.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path.display().to_string()
        };
        std::fs::create_dir_all(work.join("two words")).unwrap();
        let say = format!("{} 'one argument'", script("say", "printf '%s|' \"$@\"; pwd"));
        let loud = script("loud", "head -c 1100000 /dev/zero | tr '\\0' a; printf 1234567890 >&2");
        let sleeper = script("sleeper", "exec /bin/sleep 10");
        install_commands(srv, &[("say", &say), ("loud", &loud), ("missing", "/does-not-exist-git"), ("sleeper", &sleeper)], r#"
          const said=await aiws.exec('say',['$(touch injected)','"q" \'x\'',5],{cwd:'two words'})
          if(!said.stdout.startsWith('one argument|$(touch injected)|"q" \'x\'|5|')||!said.stdout.trim().endsWith('/two words'))throw Error(JSON.stringify(said))
          const loud=await aiws.exec('loud')
          const missing=await aiws.exec('missing',[])
          const timeout=await aiws.exec('sleeper',[],{timeout_ms:500})
          const outside=await aiws.exec('say',[],{cwd:'/usr'})
          const gone=await aiws.exec('say',[],{runtime:'rt_gone'})
          if(!loud.stdout_truncated||loud.stderr_truncated||loud.stdout.length!==1048576||missing.state!=='start_failed'||timeout.state!=='timed_out')throw Error(JSON.stringify([loud.stdout.length,loud.stdout_truncated,missing,timeout]))
          if(outside.state!=='start_failed'||!outside.error.detail.includes('outside the profile workdir roots')||gone.state!=='refused'||outside.exit_code!==null)throw Error(JSON.stringify([outside,gone]))
        "#).await;
        let id = go(lab, "t6", "ok", json!("rt_dev")).await;
        let run = ended(lab, &id).await;
        srv.done(&run);
        assert!(!work.join("injected").exists());
        assert_eq!(std::fs::read_to_string(work.join("starts")).unwrap(), "xx");
        let steps = run["steps"].as_array().unwrap();
        assert!(steps[2]["error"]["detail"].as_str().unwrap().contains("/does-not-exist-git did not start on Dev"), "{}", steps[2]);
        println!("edge cases {id} {}", json!(steps.iter().map(|s| json!([s["action"], s["process_state"], s["error"]])).collect::<Vec<_>>()));
        let slow = script("slow", "printf before\nprintf x >> started\nexec /bin/sleep 60");
        install_commands(srv, &[("slow", &slow)], "await aiws.exec('slow')").await;
        let id = go(lab, "t9", "ok", json!("rt_dev")).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while !work.join("started").exists() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        let cancel = srv.call_as("tok-bob", "proc.cancel", json!({"run_id":id})).await;
        assert_eq!(cancel["result"]["cancelling"], true, "{cancel}");
        let run = ended(lab, &id).await;
        assert_eq!(run["state"], "cancelled", "{run}");
        assert_eq!(run["steps"][0]["process_state"], "cancelled", "{run}");
        assert_eq!(run["steps"][0]["stdout"], "before");
        assert_eq!(std::fs::read_to_string(work.join("started")).unwrap(), "x");
        println!("cancelled {id} {}", run["steps"]);

        let data = vec![42u8; 2 * 1024 * 1024 + 153];
        std::fs::write(work.join("input"), &data).unwrap();
        let build = script("build-one", "printf x >> builds\ncp input build");
        let remote = std::env::var_os("AIWS_TEST_SIGN_SOCKET").is_some();
        let (signer, root) = if remote {
            let root = PathBuf::from(std::env::var_os("AIWS_TEST_SIGN_ROOT").unwrap());
            enrol(agent, "rt_sign", "Signer", SIGN, &root).await;
            ("rt_sign", root)
        } else {
            let sign = dst.join("sign-one");
            std::fs::write(&sign, "#!/bin/sh\ntest -f ready && printf x >> signed\n").unwrap();
            std::fs::set_permissions(&sign, std::fs::Permissions::from_mode(0o755)).unwrap();
            ("rt_ood", dst.to_path_buf())
        };
        let digest = aiworkspace_core::canonical::sha256_hex(&data);
        let sign = root.join("sign-one").display().to_string();
        install_commands(
            srv,
            &[("builder", &build), ("file.copy", ""), ("sign", &sign)],
            &format!(
                r#"
            if (mode==='ok') {{
              const b = await aiws.exec('builder')
              if (b.exit_code !== 0) throw Error(JSON.stringify(b))
            }}
            const checksum = mode==='ok'?'{digest}':'0'.repeat(64)
            const r=await aiws.buckyos.command('file.copy',{{from:{{path:'build'}},to:{{runtime:'{signer}',path:'ready'}},sha256:checksum}})
            if(r.sha256!==checksum||r.size!=={}||r.state!=='completed')throw Error('copy not verified')
            const signed=await aiws.exec('sign',[],{{runtime:'{signer}'}})
            if (signed.exit_code !== 0) throw Error(JSON.stringify(signed))
        "#,
                data.len()
            ),
        )
        .await;
        std::fs::write(work.join("build"), &data).unwrap();
        let wrong = go(lab, "t7", "short", json!("rt_dev")).await;
        let failed = ended(lab, &wrong).await;
        assert_eq!(failed["state"], "failed", "{failed}");
        assert_eq!(failed["steps"].as_array().unwrap().len(), 1);
        assert_eq!(failed["steps"][0]["error"]["code"], "FILE_FAILED");
        if !remote {
            assert!(!dst.join("ready").exists());
            assert!(!dst.join("signed").exists());
        }
        let id = go(lab, "t8", "ok", json!("rt_dev")).await;
        let interrupted = ended(lab, &id).await;
        assert_eq!(interrupted["state"], "interrupted", "{interrupted}");
        assert_eq!(interrupted["steps"].as_array().unwrap().len(), 2);
        lab.boot();
        let resumed = srv.call_as("tok-bob", "proc.resume", json!({"run_id":id})).await;
        assert_eq!(resumed["result"]["run_id"], id, "{resumed}");
        let run = ended(lab, &id).await;
        srv.done(&run);
        if !remote {
            assert_eq!(std::fs::read(dst.join("ready")).unwrap(), data);
            assert_eq!(std::fs::read_to_string(dst.join("signed")).unwrap(), "x");
        }
        assert_eq!(run["steps"][1]["sha256"], digest);
        assert_eq!(std::fs::read_to_string(work.join("builds")).unwrap(), "x");
        assert_eq!(run["steps"][2]["exit_code"], 0);
        let offsets = lab.net.offsets.lock().unwrap();
        assert!(!lab.net.offline_once.load(Ordering::SeqCst));
        assert_eq!(offsets.first(), Some(&0));
        assert_eq!(offsets.last().copied(), Some(data.len() as u64));
        assert!(offsets.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(offsets.windows(2).any(|pair| pair[0] > 0 && pair[0] == pair[1]), "{offsets:?}");
        println!("copy resumed at {offsets:?}");
        println!("file.copy mismatch {wrong} success {id} {}", run["steps"]);
        drop(offsets);

        // The Agent became read-only: commands of the Zone go on, programs and writes are the machine's to refuse.
        let refusals = r#"
          await aiws.buckyos.command('system.info')
          const r=await aiws.exec('builder',[],{runtime:'rt_ood'})
          const c=await aiws.buckyos.command('file.copy',{from:{runtime:'rt_ood',path:'ready'},to:{runtime:'rt_ood',path:'again'}}).catch(e=>e)
          if(r.state!=='refused'||!(c instanceof Error))throw Error(JSON.stringify([r,String(c)]))
        "#;
        install_commands(srv, &[("system.info", ""), ("builder", &build), ("file.copy", "")], refusals).await;
        lab.net.read_only.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let id = go(lab, "t2", "ok", json!("rt_ood")).await;
        let run = ended(lab, &id).await;
        srv.done(&run);
        println!("read-only {id} {}", run["steps"]);
        assert_eq!(run["steps"][0]["state"], "done");
        assert!(run["steps"][0]["error"].is_null());
        assert!(!run["steps"][1]["error"]["detail"].as_str().unwrap().is_empty());
        assert!(!dst.join("again").exists());
        lab.net.read_only.store(false, Ordering::SeqCst);

        // A machine taken from the Agent is out of reach at once, on both ends of a copy.
        let record = agent.runtimes().lookup("rt_ood").await.unwrap().unwrap();
        agent.runtimes().unregister("rt_ood", record.revision, "alice").await.unwrap();
        let id = go(lab, "t4", "ok", json!(null)).await;
        let run = ended(lab, &id).await;
        srv.done(&run);
        println!("removed {id} {}", run["steps"]);
        assert_eq!(run["steps"][1]["error"]["code"], "TARGET_REFUSED");
        assert_eq!(run["steps"][2]["error"]["code"], "TARGET_REFUSED");
    }

    pub async fn scenario() {
        let (lab, _) = start().await;
        let srv = lab.srv();
        allow(srv, &[("system.info", ""), ("bucket.ls", ""), ("task.get", "")]).await;
        let publish = || srv.rpc("macro.publish", json!({"wish_id":"w","open":true,"subjects":["bob"]}));
        publish().await;
        assert!(lab.net.nodes.lock().unwrap().is_empty());
        let id = go(&lab, "t1", "ok", json!(null)).await;
        let run = ended(&lab, &id).await;
        srv.done(&run);
        assert_eq!(run["steps"].as_array().unwrap().len(), 3);
        assert_eq!(srv.records("tasks").await[0]["values"]["state"], "完成");
        {
            let calls = lab.calls.lock().unwrap();
            assert_eq!(calls.len(), 4);
            println!(
                "run {id} operations {}",
                json!(run["steps"].as_array().unwrap().iter().map(|s| &s["op_id"]).collect::<Vec<_>>())
            );
            for (n, call) in calls.iter().enumerate() {
                assert_eq!(call["sys"][2], run["steps"][n.min(2)]["op_id"]);
            }
        }
        if std::env::var("USER").unwrap() == "root" {
            return;
        }
        let (exec, work) = node(
            srv._dir.path(),
            "ood",
            OOD,
            BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]),
            lab.net.clone(),
        )
        .await;
        lab.net.nodes.lock().unwrap().insert(OOD.into(), exec);
        let agent = FsAgentStateClient::open(&lab.root, "did:web:bot.example", None, None).unwrap();
        enrol(&agent, "rt_ood", "OOD", OOD, &work).await;
        direct(&lab, &agent, &work).await;
    }

    // Optional second host. Expose the test executor only on a private Unix socket.
    async fn signer() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (exec, work) = node(dir.path(), "sign", SIGN, BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]), Default::default()).await;
        let script = work.join("sign-one");
        std::fs::write(
            &script,
            r#"#!/bin/sh
set -eu
printf x >> signed
openssl genpkey -algorithm ED25519 -out key.pem
openssl pkey -in key.pem -pubout -out public.pem
openssl pkeyutl -sign -inkey key.pem -rawin -in ready -out signature
openssl pkeyutl -verify -pubin -inkey public.pem -rawin -in ready -sigfile signature
"#,
        )
        .unwrap();
        std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.path().join("sign.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        println!("{} {} {} {}", socket.display(), work.display(), std::env::var("USER").unwrap(), unsafe {
            libc::geteuid()
        });
        let mut input = tokio::io::stdin();
        let mut end = [0u8; 1];
        loop {
            tokio::select! {
                r = listener.accept() => {
                    let stream = r.unwrap().0;
                    let node = exec.clone();
                    tokio::spawn(async move { node.serve(stream).await });
                }
                _ = tokio::io::AsyncReadExt::read(&mut input, &mut end) => break,
            }
        }
        if end[0] == b'1' {
            assert_eq!(std::fs::read_to_string(work.join("signed")).unwrap(), "x");
            assert_eq!(std::fs::read(work.join("ready")).unwrap(), vec![42u8; 2 * 1024 * 1024 + 153]);
            println!("signature verified, one signing operation");
        }
    }

    pub fn main() {
        if std::env::args().nth(1).as_deref() == Some("signer") {
            return run_test(signer);
        }
        if std::env::args().nth(1).as_deref() == Some("worker") {
            node_executor::worker::worker_main();
        }
        run_test(scenario);
        println!("device_real: ok");
    }
}

fn main() {
    #[cfg(unix)]
    real::main();
}
