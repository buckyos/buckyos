#[cfg(unix)]
#[path = "common/wishkit.rs"]
mod wishkit;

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
    }

    struct Link(Arc<Network>);

    #[async_trait]
    impl NodeExecutorConnector for Link {
        async fn connect(&self, node_did: &str) -> std::io::Result<Box<dyn NodeIo>> {
            let node = self.0.nodes.lock().unwrap().get(node_did).cloned();
            let Some(node) = node else {
                return Err(std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "no route to the device"));
            };
            let (a, b) = tokio::io::duplex(1 << 20);
            tokio::spawn(async move { node.serve(b).await });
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
                ExecutorPrincipalBinding {
                    app_instance_id: format!("{APP}@alice").parse().unwrap(),
                    agent_generation: 1,
                    binding_generation: 1,
                    enabled: true,
                    app_installed: true,
                    permission_mode: AgentPermissionMode::ReadWrite,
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
        };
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
        exec.apply_config(Some(config.clone())).await;
        let kept = exec.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                kept.apply_config(Some(ExecutorConfig {
                    auth_valid_until_ms: node_executor::now_ms() + 3_600_000,
                    ..config.clone()
                }))
                .await;
            }
        });
        (exec, work)
    }

    async fn enrol(agent: &FsAgentStateClient, id: &str, name: &str, did: &str, work: &Path) {
        let r = RuntimeRegister {
            runtime_id: id.into(),
            connector: RuntimeConnector::NodeExecutor {
                node_did: Some(did.into()),
                executor_id: None,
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
            let r = self.lab.srv().call_as("tok-bot", method, params).await;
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
        if req["method"] != "macro.start" {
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
  const info=await aiws.buckyos.command('system.info',{resource:'zone'})
  const page=await aiws.buckyos.command('bucket.ls',{resource:'builds'})
  const {task}=await aiws.buckyos.command('task.get',{resource:'media',child:'child'})
  if (info.version!=='0.7.1'||page.items[0].key!=='releases/a'||task.phase!=='running'||JSON.stringify([info,page,task]).includes('secret')) throw Error('unexpected provider result')
  if (commands.length>3) {
    const probe=await aiws.buckyos.command('github.status',{resource:'repo',repo:'example/project',base:'main'})
    if (probe.problem!=='no_tools') throw Error('unexpected response from fixture')
  }
  aiws.result.rows('tasks', 'tasks', [{ 编号: todo, 状态: '完成' }], { key: ['编号'], fields: ['编号', '状态'], title: '任务' })
  aiws.result.text('report',info.version+' '+page.items[0].key+' '+task.phase,{title:'报告'})
}"#;

    fn manifest() -> Value {
        let f = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
        json!({
            "inputs": { "tasks": { "entity_id": "tasks", "type_id": "buckyos.table-source", "fields": [f("no", "编号"), f("state", "状态"), f("prompt", "提示词")] } },
            "results": { "tasks": { "type": "table_rows", "input": "tasks", "fields": [f("no", "编号"), f("state", "状态")] }, "report": { "type": "richtext" } },
            "params": { "todo": { "type": "record", "input": "tasks", "show": ["状态"], "title": "任务" }, "prompt": { "type": "text", "from": "todo.提示词" }, "mode": { "type": "enum", "values": ["ok", "slow", "short", "mid", "loud", "hang"], "default": "ok" } },
            "commands":[{"id":"system.info","version":1,"resource":"zone","max_calls":1},{"id":"bucket.ls","version":1,"resource":"builds","max_calls":1},{"id":"task.get","version":1,"resource":"media","max_calls":1}],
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
            serde_json::from_value(json!({ "tokens": { "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-bot": { "principal": "did:web:bot.example", "class": "agent", "owner": "alice" } } })).unwrap();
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
        let ready = lab
            .srv()
            .call_as(
                "tok-bob",
                "macro.prepare",
                json!({ "wish_id": "w", "params": { "todo": todo, "mode": mode }, "location": { "cell_id": "blk-w" } }),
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

    pub async fn scenario() {
        let (lab, _) = start().await;
        let srv = lab.srv();
        let mut grants = json!([
            {"agent":APP,"id":"system.info","resource":"zone","version":1,"max_calls":1,"binding":{}},
            {"agent":APP,"id":"bucket.ls","resource":"builds","version":1,"max_calls":1,"binding":{"target":"obj://bucket/user/app/alice/project/releases/"}},
            {"agent":APP,"id":"task.get","resource":"media","version":1,"max_calls":1,"binding":{"task_id":"transcode","children":["child"]}}
        ]);
        let settings = srv.rpc("macro.grant", json!({"revision":"0","grants":grants})).await;
        let publish = || srv.rpc("macro.publish", json!({"wish_id":"w","open":true,"subjects":["bob"]}));
        publish().await;
        assert!(lab.net.nodes.lock().unwrap().is_empty());
        let id = go(&lab, "t1", "ok").await;
        let run = ended(&lab, &id).await;
        srv.done(&run);
        assert_eq!(run["steps"].as_array().unwrap().len(), 3);
        assert_eq!(srv.records("tasks").await[0]["values"]["state"], "完成");
        {
            let calls = lab.calls.lock().unwrap();
            assert_eq!(calls.len(), 3);
            println!(
                "run {id} operations {}",
                json!(run["steps"].as_array().unwrap().iter().map(|s| &s["op_id"]).collect::<Vec<_>>())
            );
            for (n, call) in calls.iter().enumerate() {
                assert_eq!(call["sys"][2], run["steps"][n]["op_id"]);
            }
        }
        let user = std::env::var("USER").unwrap();
        if user == "root" {
            return;
        }
        let (exec, work) = node(
            srv._dir.path(),
            "ood",
            OOD,
            BTreeMap::from([
                ("PATH".into(), srv._dir.path().join("no-tools").display().to_string()),
                ("AIWS_WORKSPACES".into(), srv.ws.clone()),
                ("AIWS_REPOS".into(), "example/project".into()),
            ]),
        )
        .await;
        lab.net.nodes.lock().unwrap().insert(OOD.into(), exec);
        let agent = FsAgentStateClient::open(&lab.root, "did:web:bot.example", None, None).unwrap();
        enrol(&agent, "rt_ood", "OOD", OOD, &work).await;
        let mut m = manifest();
        let mut cmd = json!({"id":"github.status","version":1,"resource":"repo","max_calls":1});
        m["commands"].as_array_mut().unwrap().push(cmd.clone());
        cmd["agent"] = json!(APP);
        cmd["binding"] = json!({"runtime_id":"rt_ood","profile_id":"dev","node_did":OOD,"account":user,"repos":["example/project"],"isolated":false});
        grants.as_array_mut().unwrap().push(cmd);
        srv.rpc("macro.grant", json!({"revision":settings["revision"],"grants":grants})).await;
        let code = source_for(&m);
        let put = srv.nfs.put("alice", "assets", "device.js", code.as_bytes().to_vec()).await;
        let asset = srv
            .rpc("asset.import_object", json!({"bucket_id":put["bucket_id"],"key":put["key"],"media_type":"text/javascript"}))
            .await;
        let program = json!({"language":"js","api_version":4,"source":asset["object_id"],"digest":aiworkspace_core::wish::macro_digest(&code,&m),"manifest":m,"produces":["tasks","report"],"size":code.len()});
        let rev = srv.rpc("doc.read", json!({"entity_id":"w"})).await["content"]["key_revs"]["program"].clone();
        srv.commit(json!([{"op":"entity.set_keys","entity_id":"w","keys":[{"key":"program","value":program,"expect":{"rev":rev}}]}]))
            .await;
        publish().await;
        let id = go(&lab, "t2", "ok").await;
        let run = ended(&lab, &id).await;
        srv.done(&run);
        println!("run {id} device operation {}", run["steps"][3]["op_id"]);
        assert_eq!(run["steps"][3]["action"], "github.status");
        assert_eq!(run["steps"][3]["state"], "done");
    }

    pub fn main() {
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
