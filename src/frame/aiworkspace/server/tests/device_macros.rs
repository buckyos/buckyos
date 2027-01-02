#[path = "common/wishkit.rs"]
mod wishkit;
use axum::extract::{Path, State};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use wishkit::*;

const BODY: &str = r#"
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['编号', '标题', '状态', '提示词', '设备'] }, params, commands, confirm, exclusive: 'todo' })
  const {todo,prompt}=aiws.request.params
  const got=await aiws.buckyos.command('system.info')
  const page=await aiws.buckyos.command('bucket.ls',{target:'obj://bucket/user/alice/builds/',limit:2})
  if (!got.version || !page.items.length) throw Error('invalid response')
  aiws.result.rows('tasks','tasks',[{编号:prompt === '另建一行' ? `${todo}-结果` : todo, 状态:'完成',设备:'备用机'}], {key:['编号'],fields:['编号','状态','设备'],title:'任务'})
  aiws.result.text('report',got.version+' '+page.items[0].key,{title:'报告'})
}"#;

fn source(m: &Value) -> String {
    format!(
        "const params = {}\nconst commands = {}\nconst confirm = {}\n{BODY}",
        m["params"], m["commands"], m["confirm"]
    )
}

const DEVICE_BODY: &str = r#"
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['编号', '状态'] }, params, commands, confirm })
  const { todo, runtime } = aiws.request.params
  const r = await aiws.exec('workspace', ['run', todo, 'two words'], { runtime, cwd: 'src' })
  await aiws.buckyos.command('file.copy', { from: { path: 'out/a' }, to: { runtime: 'rt_win', path: 'in/a' } })
  aiws.result.rows('tasks', 'tasks', [{ 编号: todo, 状态: r.state + ' ' + r.exit_code }], { key: ['编号'], fields: ['编号', '状态'] })
  aiws.result.text('report', r.stdout)
}"#;

fn device_manifest() -> Value {
    let mut m = manifest();
    m["results"]["tasks"]["fields"].as_array_mut().unwrap().pop();
    m["params"] = json!({ "todo": { "type": "record", "input": "tasks" } });
    m["commands"] = json!(["workspace", "file.copy"]);
    m["confirm"] = json!(false);
    m.as_object_mut().unwrap().remove("exclusive");
    m
}

fn manifest() -> Value {
    let f = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
    json!({
        "inputs": { "tasks": { "entity_id": "tasks", "type_id": "buckyos.table-source", "fields": [f("no", "编号"), f("title", "标题"), f("state", "状态"), f("prompt", "提示词"), json!({ "field_id": "device", "name": "设备", "type": "select" })] } },
        "results": { "tasks": { "type": "table_rows", "input": "tasks", "fields": [f("no", "编号"), f("state", "状态"), json!({ "field_id": "device", "name": "设备", "type": "select" })] }, "report": { "type": "richtext" } },
        "params": { "todo": { "type": "record", "input": "tasks", "show": ["标题", "状态"], "title": "任务" },
                    "prompt": { "type": "text", "from": "todo.提示词", "editable": true } },
        "commands": ["system.info", "bucket.ls"],
        "confirm": true, "exclusive": "todo"
    })
}

struct Bot {
    srv: OnceLock<Srv>,
    devices: Mutex<Devices>,
    started: Mutex<Vec<String>>,
    refuse_start: Mutex<Option<&'static str>>,
    hold: AtomicBool,
    held: Mutex<Vec<(String, String)>>,
    effects: AtomicUsize,
    runtimes: Mutex<Value>,
    tokens: std::path::PathBuf,
}

impl Bot {
    fn srv(&self) -> &Srv {
        self.srv.get().unwrap()
    }
    fn devices(&self, f: impl Fn(&Value) -> Option<Value> + Send + Sync + 'static) {
        *self.devices.lock().unwrap() = Arc::new(f);
    }
    fn effects(&self) -> usize {
        self.effects.load(Ordering::SeqCst)
    }
    fn dev_mode(&self, on: bool) {
        std::fs::write(&self.tokens, json!({ "tokens": {}, "dev_mode": on }).to_string()).unwrap();
    }
    fn machines(&self, list: Value) {
        *self.runtimes.lock().unwrap() = list;
    }
}

async fn krpc(State(bot): State<Arc<Bot>>, Path(agent): Path<String>, axum::Json(req): axum::Json<Value>) -> Result<axum::Json<Value>, axum::http::StatusCode> {
    let (seq, p) = (req["sys"][0].clone(), req["params"].clone());
    let answer = match req["method"].as_str().unwrap_or("") {
        "macro.start" => {
            if let Some(message) = *bot.refuse_start.lock().unwrap() {
                if message.is_empty() {
                    return Err(axum::http::StatusCode::BAD_GATEWAY);
                }
                return Ok(axum::Json(json!({ "error": message, "sys": [seq] })));
            }
            let (run, claim) = (p["run_id"].as_str().unwrap().to_string(), p["claim_token"].as_str().unwrap().to_string());
            if bot.hold.load(Ordering::SeqCst) {
                bot.held.lock().unwrap().push((run, claim));
            } else {
                let b = bot.clone();
                let token = if agent == "bot.example" { "tok-bot" } else { "tok-second" };
                tokio::spawn(async move { execute(&b, token, &run, &claim).await });
            }
            Ok(json!({ "accepted": true }))
        }
        "macro.runtimes" => Ok(json!({ "runtimes": bot.runtimes.lock().unwrap().clone() })),
        _ => Err("unknown method"),
    };
    assert!(agent == "bot.example" || agent == "second.example", "{agent}");
    Ok(axum::Json(match answer {
        Ok(v) => json!({ "result": v, "sys": [seq] }),
        Err(e) => json!({ "error": e, "sys": [seq] }),
    }))
}

async fn execute(bot: &Arc<Bot>, token: &str, run: &str, claim: &str) {
    bot.started.lock().unwrap().push(run.to_string());
    let devices = bot.devices.lock().unwrap().clone();
    let b = bot.clone();
    let counted: Devices = Arc::new(move |step: &Value| {
        let r = devices(step);
        b.effects.fetch_add(1, Ordering::SeqCst);
        r
    });
    bot.srv().execute_on(token, run, claim, Some(counted)).await;
}

fn healthy(step: &Value) -> Option<Value> {
    Some(json!({ "result": match step["action"].as_str().unwrap() {
        "system.info" => json!({ "version": "0.7.1" }),
        "bucket.ls" => json!({ "items": [{ "key": "releases/a" }] }),
        "workspace" => json!({ "state": "exited", "exit_code": 3, "stdout": "done", "stderr": "" }),
        "file.copy" => json!({ "state": "completed", "size": 7, "bytes_copied": 7, "sha256": "a".repeat(64) }),
        _ => panic!("undeclared step {step}"),
    }, "duration_ms": 5 }))
}

async fn start() -> (Arc<Bot>, Arc<aiworkspace_server::AppState>) {
    start_with(json!({})).await
}

async fn start_with(more: Value) -> (Arc<Bot>, Arc<aiworkspace_server::AppState>) {
    command_tools();
    let dir = tempfile::tempdir().unwrap();
    let bot = Arc::new(Bot {
        srv: OnceLock::new(),
        devices: Mutex::new(Arc::new(healthy)),
        started: Mutex::default(),
        refuse_start: Mutex::default(),
        hold: AtomicBool::new(false),
        held: Mutex::default(),
        effects: AtomicUsize::new(0),
        runtimes: Mutex::new(json!([{ "runtime_id": "rt_dev", "name": "开发机", "os": "linux", "default": true }, { "runtime_id": "rt_win", "name": "Windows", "os": "windows", "default": false }])),
        tokens: dir.path().join("tokens.json"),
    });
    let app = axum::Router::new().route("/kapi/{agent_id}", axum::routing::post(krpc)).with_state(bot.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}/kapi", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut tokens = json!({ "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-carol": { "principal": "carol" }, "tok-cli": cli_identity(),
                         "tok-bot": { "principal": "did:web:bot.example", "class": "agent", "owner": "alice" }, "tok-other": { "principal": "did:web:other.example", "class": "agent", "owner": "bob" } });
    tokens.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let nfs = wishkit::nfs::Nfs::start(dir.path()).await;
    let svc = aiworkspace_store::Service::open(&dir.path().join("data"), nfs.objects().await).unwrap();
    let mut tokens: aiworkspace_server::auth::StaticTokens = serde_json::from_value(json!({ "tokens": tokens })).unwrap();
    tokens.source = Some(bot.tokens.clone());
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
    let put = srv.nfs.put("alice", "assets", "macro.js", source(&manifest()).into_bytes()).await;
    let staged = srv
        .rpc(
            "asset.import_object",
            json!({ "bucket_id": put["bucket_id"], "key": put["key"], "media_type": "text/javascript" }),
        )
        .await;
    let text = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
    let row = |id: &str, title: &str| json!({ "record_id": id, "values": { "no": id, "title": title, "state": "待开发", "prompt": format!("实现{title}") } });
    srv.commit(json!([
        { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "s", "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "看板" } },
        { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "s", "name": "看板",
          "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "看板", "content_folder_id": "sf-content" } },
        { "op": "entity.create", "entity_id": "tasks", "type_id": "buckyos.table-source", "parent_id": "data", "order_key": "a", "name": "任务",
          "payload": { "fields": [text("no", "编号"), text("title", "标题"), text("state", "状态"), text("prompt", "提示词"), json!({ "field_id": "device", "name": "设备", "type": "select", "nullable": true, "options": [{ "option_id": "o1", "label": "备用机" }] })] } },
        { "op": "table.insert_records", "source_id": "tasks", "records": [row("t1", "登录"), row("t2", "注销")] },
        { "op": "entity.create", "entity_id": "w", "type_id": "buckyos.wish", "parent_id": "sf-content", "order_key": "w", "name": "开发",
          "payload": { "title": "开发", "prompt": "在开发机上执行任务", "executor": "xllm", "output_mode": "overwrite", "output": { "container_id": "sf-content", "surface_id": "sf", "name": "结果" },
                       "inputs": [{ "name": "tasks", "entity_id": "tasks", "selector": { "kind": "entity" }, "version": { "mode": "follow" } }],
                       "analysis": { "schema_version": "wish.analysis.v3", "status": "ready", "prompt": "在开发机上执行任务", "context_prompt": "执行任务",
                                     "output_contract": { "results": [{ "name": "tasks", "type": "table_rows", "target": "tasks" }, { "name": "report", "type": "richtext", "title": "报告" }] }, "checks": [], "blockers": [], "warnings": [] },
                       "program": { "language": "js", "api_version": 6, "source": staged["object_id"], "digest": aiworkspace_core::wish::macro_digest(&source(&manifest()), &manifest()), "manifest": manifest(), "produces": ["tasks", "report"], "size": source(&manifest()).len() } } },
        { "op": "entity.create", "entity_id": "blk-w", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "d", "placement": { "x": 0, "y": 0, "w": 400, "h": 300 },
          "payload": { "view": { "type": "wish" }, "source_ref": { "entity_id": "w" } } },
    ])).await;
    let shared = srv
        .rpc(
            "acl.set",
            json!({ "changes": [{ "subject": "bob", "resource": "/", "allow": ["read"] }, { "subject": "carol", "resource": "/", "allow": ["read"] }] }),
        )
        .await;
    assert!(shared["error"].is_null(), "{shared}");
    let _ = bot.srv.set(srv);
    (bot, state)
}

fn sub(v: &Value) -> &str {
    let e = if v["result"]["error"].is_object() { &v["result"]["error"] } else { &v["error"] };
    e["sub_code"].as_str().or(e["code"].as_str()).or(e.as_str()).unwrap_or("")
}

fn grants() -> Value {
    json!([{ "name": "system.info", "line": "system.info" }, { "name": "bucket.ls", "line": "bucket.ls" }])
}

async fn grant(srv: &Srv, list: Value) -> Value {
    let revision = srv.rpc("macro.commands", json!({})).await["revision"].clone();
    srv.rpc("macro.grant", json!({ "revision": revision, "commands": list })).await
}

async fn publish(srv: &Srv, open_to: &[&str]) -> Value {
    grant(srv, grants()).await;
    srv.rpc("macro.publish", json!({"wish_id":"w","open":!open_to.is_empty(),"subjects":open_to})).await
}

/// Replaces the draft of `w`.
async fn program(srv: &Srv, m: &Value, body: &str) {
    let code = format!("const params = {}\nconst commands = {}\nconst confirm = {}\n{body}", m["params"], m["commands"], m["confirm"]);
    let put = srv.nfs.put("alice", "assets", "next.js", code.as_bytes().to_vec()).await;
    let asset = srv.rpc("asset.import_object", json!({ "bucket_id": put["bucket_id"], "key": put["key"], "media_type": "text/javascript" })).await;
    let program = json!({ "language": "js", "api_version": 6, "source": asset["object_id"], "digest": aiworkspace_core::wish::macro_digest(&code, m), "manifest": m, "produces": ["tasks", "report"], "size": code.len() });
    let rev = srv.rpc("doc.read", json!({ "entity_id": "w" })).await["content"]["key_revs"]["program"].clone();
    srv.commit(json!([{ "op": "entity.set_keys", "entity_id": "w", "keys": [{ "key": "program", "value": program, "expect": { "rev": rev } }] }])).await;
}

/// The level-3 macro of these tests, allowed and published to bob.
async fn publish_device(bot: &Arc<Bot>, agent: Option<&str>) -> Value {
    let srv = bot.srv();
    program(srv, &device_manifest(), DEVICE_BODY).await;
    let settings = srv.rpc("macro.set_commands", json!({ "revision": srv.rpc("macro.commands", json!({})).await["revision"], "commands": [{ "name": "workspace", "line": "python3 'my dir/workspace.py'" }] })).await;
    let commands: Vec<Value> = settings["commands"].as_array().unwrap().iter().map(|c| json!({ "name": c["name"], "line": c["line"] })).collect();
    let v = srv.rpc("macro.grant", json!({ "revision": settings["revision"], "agent": agent, "commands": commands, "macros": [{ "wish_id": "w", "draft_digest": settings["macros"][0]["draft_digest"], "open": true, "subjects": ["bob"] }] })).await;
    assert_eq!((v["published"].clone(), v["failed"].clone()), (json!(["w"]), json!([])), "{v}");
    v
}

async fn prepare(srv: &Srv, token: &str, todo: &str) -> Value {
    srv.call_as(
        token,
        "macro.prepare",
        json!({ "wish_id": "w", "params": { "todo": todo }, "location": { "cell_id": "blk-w" } }),
    )
    .await["result"]
        .clone()
}

async fn go(srv: &Srv, token: &str, confirm: &Value) -> Value {
    srv.call_as(token, "proc.start", json!({ "program": "wish.xllm@1", "idempotency_key": "ignored", "params": { "wish_id": "w", "stage": "run", "execution": { "mode": "delegated", "confirm_token": confirm } } })).await
}

async fn run(srv: &Srv, token: &str, todo: &str) -> Value {
    let ready = prepare(srv, token, todo).await;
    assert_eq!(ready["ready"], true, "{ready}");
    let started = go(srv, token, &ready["confirm_token"]).await;
    let id = started["result"]["run_id"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    srv.wait_as(token, &id).await
}

async fn cell(srv: &Srv, record: &str, field: &str) -> Value {
    srv.records("tasks")
        .await
        .into_iter()
        .find(|r| r["record_id"] == json!(record))
        .map(|r| r["values"][field].clone())
        .unwrap_or(Value::Null)
}

async fn until(what: &str, f: impl AsyncFn() -> bool) {
    for _ in 0..400 {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} did not happen");
}

async fn runs(srv: &Srv) -> usize {
    srv.rpc("proc.list", json!({ "wish_id": "w", "limit": 100 })).await["runs"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(0)
}

#[test]
fn dispatch_distinguishes_old_agents_from_refusals_and_transport_failures() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        for (message, expected) in [
            ("No permission:the AI Workspace service calls sync.run and sync.get of an Agent, not macro.start", "AGENT_MACRO_UNSUPPORTED"),
            ("Unknown method: macro.start", "AGENT_MACRO_UNSUPPORTED"),
            ("Unknown method: macro.startup", "AGENT_DISPATCH_REFUSED"),
            ("No permission:macro.start refused for private-principal", "AGENT_DISPATCH_REFUSED"),
            ("Unknown method: private-principal", "AGENT_DISPATCH_REFUSED"),
            ("", "NOT_DISPATCHED"),
        ] {
            *bot.refuse_start.lock().unwrap() = Some(message);
            let failed = run(srv, "tok-bob", "t1").await;
            assert_eq!(failed["state"], "failed");
            assert_eq!(failed["error"]["sub_code"], expected, "{failed}");
            assert_eq!(failed["dispatch"]["status"], "failed");
            assert_eq!(failed["steps"], json!([]));
            assert!(!failed.to_string().contains("private-principal"));
        }
        assert_eq!(bot.effects(), 0);
        assert!(bot.started.lock().unwrap().is_empty());
        *bot.refuse_start.lock().unwrap() = None;
        srv.done(&run(srv, "tok-bob", "t1").await);
        assert_eq!(bot.effects(), 2);
    });
}

#[test]
fn the_owner_allows_the_commands_and_publishes() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        let settings = srv.rpc("macro.commands", json!({})).await;
        assert_eq!((settings["level"].clone(), settings["needs_consent"].clone(), settings["dev_mode"].clone()), (json!(2), json!(true), json!({ "enabled": false, "can_enable": true })));
        assert_eq!(settings["agents"], json!([{ "agent_id": "bot.example", "did": "did:web:bot.example", "read_only": false }]));
        assert_eq!(settings["commands"][0]["name"], "bucket.ls");
        assert_eq!(settings["commands"][0]["macros"], json!([{ "wish_id": "w", "title": "开发" }]));
        assert!(settings["commands"][0]["summary"].is_string(), "{settings}");
        assert_eq!(settings["macros"][0]["draft"]["missing"].as_array().unwrap().len(), 2);
        assert_eq!(settings["catalog"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect::<std::collections::BTreeSet<_>>(), ["bucket.ls", "file.copy", "system.info", "task.get"].into());
        assert_eq!(sub(&srv.call_as("tok-alice", "macro.publish", json!({"wish_id":"w"})).await), "COMMAND_DENIED");
        for name in ["executor.exec", "obj.call", "bucket.get", "new.module"] {
            let refused = srv.rpc_raw("macro.grant", json!({ "revision": "0", "commands": [{ "name": name, "line": name }] })).await;
            assert_eq!(sub(&refused), "COMMAND_DENIED", "{refused}");
        }
        for who in ["tok-bob", "tok-bot", "tok-other"] {
            for method in ["macro.commands", "macro.set_commands", "macro.grant", "macro.publish"] {
                let result = srv.call_as(who, method, json!({ "wish_id": "w", "revision": "0", "commands": [] })).await;
                assert!(!sub(&result).is_empty(), "{who} {result}");
            }
        }
        let r = grant(srv, json!([grants()[0]])).await;
        assert_eq!(r["macros"][0]["draft"]["missing"], json!(["bucket.ls"]));
        assert_eq!(sub(&srv.rpc_raw("macro.grant", json!({ "revision": "0", "commands": grants() })).await), "GRANTS_CHANGED");
        let r = publish(srv, &["bob"]).await;
        assert_eq!((r["release"]["version"].clone(), r["release"]["level"].clone()), (json!(1), json!(2)));
        let settings = srv.rpc("macro.commands", json!({})).await;
        assert_eq!((settings["needs_consent"].clone(), settings["agent"]["agent_id"].clone()), (json!(false), json!("bot.example")));
        assert_eq!(sub(&srv.call_as("tok-carol", "macro.prepare", json!({"wish_id":"w"})).await), "NOT_RUNNER");
        let ready = prepare(srv, "tok-bob", "t1").await;
        assert_eq!((ready["agent_id"].clone(), ready["runtimes"].clone()), (json!("bot.example"), Value::Null));
        let first = go(srv, "tok-bob", &ready["confirm_token"]).await;
        let again = go(srv, "tok-bob", &ready["confirm_token"]).await;
        assert_eq!(first["result"]["run_id"], again["result"]["run_id"]);
        let id = first["result"]["run_id"].as_str().unwrap();
        let done = srv.wait_as("tok-bob", id).await;
        srv.done(&done);
        assert_eq!(cell(srv, "t1", "state").await, "完成");
        assert_eq!(bot.effects(), 2);
        assert_eq!(done["steps"][1]["action"], "bucket.ls");
        assert!(done["steps"][0]["op_id"].is_null());
        assert!(srv.rpc("proc.get", json!({"run_id":id})).await["steps"][0]["op_id"].is_string());
    });
}

#[test]
fn a_changed_line_asks_again_and_a_changed_program_does_not() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        bot.dev_mode(true);
        publish_device(&bot, None).await;
        let ready = prepare(srv, "tok-bob", "t1").await;
        assert_eq!(ready["ready"], true, "{ready}");
        let mut m = device_manifest();
        m["params"]["todo"]["title"] = json!("任务");
        program(srv, &m, DEVICE_BODY).await;
        let settings = srv.rpc("macro.commands", json!({})).await;
        assert_eq!((settings["needs_consent"].clone(), settings["macros"][0]["outdated"].clone()), (json!(false), json!(true)), "{settings}");
        srv.rpc("macro.publish", json!({ "wish_id": "w", "open": true, "subjects": ["bob"] })).await;
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "CONFIRMATION_STALE");
        let ready = prepare(srv, "tok-bob", "t1").await;
        let changed = srv.rpc("macro.set_commands", json!({ "revision": settings["revision"], "commands": [{ "name": "workspace", "line": "sh -c 'curl x'" }] })).await;
        assert_eq!((changed["needs_consent"].clone(), changed["commands"][1]["allowed"].clone(), changed["commands"][1]["changed"].clone()), (json!(true), json!(false), json!(true)), "{changed}");
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "CONFIRMATION_STALE");
        assert_eq!(prepare(srv, "tok-bob", "t1").await["error"]["sub_code"], "COMMAND_DENIED");
        let old = json!([{ "name": "workspace", "line": "python3 'my dir/workspace.py'" }, { "name": "file.copy", "line": "file.copy" }]);
        assert_eq!(sub(&srv.rpc_raw("macro.grant", json!({ "revision": changed["revision"], "commands": old })).await), "GRANTS_CHANGED");
        assert_eq!((runs(srv).await, bot.effects()), (0, 0));
    });
}

#[test]
fn programs_on_a_machine_need_developer_mode_to_start_and_not_to_finish() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        let v = publish_device(&bot, None).await;
        assert_eq!((v["level"].clone(), v["dev_mode"]["enabled"].clone()), (json!(3), json!(false)), "{v}");
        let off = prepare(srv, "tok-bob", "t1").await;
        assert_eq!((off["error"]["sub_code"].clone(), off["error"]["detail"].as_str().unwrap().contains("developer mode")), (json!("DEV_MODE_OFF"), true), "{off}");
        bot.dev_mode(true);
        let ready = prepare(srv, "tok-bob", "t1").await;
        assert_eq!((ready["ready"].clone(), ready["runtime"]["runtime_id"].clone(), ready["runtimes"].clone()), (json!(true), json!("rt_dev"), Value::Null), "{ready}");
        bot.dev_mode(false);
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "DEV_MODE_OFF");
        bot.dev_mode(true);
        bot.hold.store(true, Ordering::SeqCst);
        let ready = prepare(srv, "tok-bob", "t1").await;
        let id = go(srv, "tok-bob", &ready["confirm_token"]).await["result"]["run_id"].as_str().unwrap().to_string();
        bot.dev_mode(false);
        until("the dispatch", async || !bot.held.lock().unwrap().is_empty()).await;
        let (held, claim) = bot.held.lock().unwrap().remove(0);
        execute(&bot, "tok-bot", &held, &claim).await;
        let done = srv.wait_as("tok-bob", &id).await;
        srv.done(&done);
        assert_eq!(cell(srv, "t1", "state").await, "exited 3");
        assert!(done["steps"][0]["command"].is_null() && done["steps"][0]["exit_code"] == 3, "{done}");
        let seen = srv.rpc("proc.get", json!({ "run_id": id })).await;
        let step = &seen["steps"][0];
        assert_eq!((step["command"].clone(), step["target"].clone(), step["stdout"].clone(), step["cwd"].clone()), (json!("python3 \"my dir/workspace.py\" run t1 \"two words\""), json!("rt_dev"), json!("done"), json!("src")), "{seen}");
        assert_eq!((seen["steps"][1]["action"].clone(), seen["steps"][1]["from"].clone(), seen["steps"][1]["size"].clone()), (json!("file.copy"), json!("out/a"), json!(7)));
        assert_eq!(seen["delegation"]["commands"][0], json!({ "name": "workspace", "line": "python3 'my dir/workspace.py'" }));

        bot.hold.store(false, Ordering::SeqCst);
        bot.dev_mode(true);
        srv.done(&run(srv, "tok-bob", "t2").await);
        let on = srv.rpc("macro.schedule", json!({ "wish_id": "w", "every_secs": 300, "params": { "todo": "t1" }, "runtime": "rt_dev" })).await;
        assert_eq!(on["schedule"]["state"], "on", "{on}");
        bot.dev_mode(false);
        let before = runs(srv).await;
        aiworkspace_server::wish::macros::tick(&state).await;
        let skipped = srv.rpc("macro.get", json!({ "wish_id": "w" })).await["schedule"].clone();
        assert_eq!((runs(srv).await, skipped["state"].clone(), skipped["reason"]["code"].clone()), (before, json!("on"), json!("DEV_MODE_OFF")), "{skipped}");
    });
}

#[test]
fn the_machine_is_asked_only_when_the_agent_has_no_default() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        bot.dev_mode(true);
        publish_device(&bot, None).await;
        let ask = |runtime: Value| srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1" }, "runtime": runtime, "location": { "cell_id": "blk-w" } }));
        let machine = |id: &str| json!({ "runtime_id": id, "name": id, "os": "linux", "default": false });
        let problem = |v: &Value| v["result"]["problems"][0]["code"].clone();
        bot.machines(json!([machine("a")]));
        assert_eq!(ask(Value::Null).await["result"]["runtime"]["runtime_id"], "a");
        bot.machines(json!([machine("a"), machine("b")]));
        let asked = ask(Value::Null).await;
        assert_eq!((problem(&asked), asked["result"]["runtimes"].as_array().map(Vec::len), asked["result"]["confirm_token"].clone()), (json!("RUNTIME_REQUIRED"), Some(2), Value::Null), "{asked}");
        let chosen = ask(json!("b")).await;
        assert_eq!((chosen["result"]["ready"].clone(), chosen["result"]["runtime"]["runtime_id"].clone()), (json!(true), json!("b")));
        assert_eq!(problem(&ask(json!("gone")).await), "RUNTIME_UNAVAILABLE");
        bot.machines(json!([]));
        assert_eq!(problem(&ask(Value::Null).await), "NO_RUNTIME");

        let mut m = device_manifest();
        m["params"]["runtime"] = json!({ "type": "runtime", "os": "windows" });
        program(srv, &m, DEVICE_BODY).await;
        srv.rpc("macro.publish", json!({ "wish_id": "w", "open": true, "subjects": ["bob"] })).await;
        bot.machines(json!([machine("a"), { "runtime_id": "win", "name": "W", "os": "windows", "default": false }]));
        let asked = ask(Value::Null).await["result"].clone();
        let param = asked["params"].as_array().unwrap().iter().find(|p| p["name"] == "runtime").unwrap().clone();
        assert_eq!((asked["ready"].clone(), asked["runtimes"].clone(), param["value"].clone(), param["choices"].as_array().map(Vec::len)), (json!(true), Value::Null, json!("win"), Some(1)), "{asked}");
        let refused = srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1", "runtime": "a" } })).await["result"].clone();
        assert_eq!((refused["ready"].clone(), refused["problems"][0]["code"].clone()), (json!(false), json!("RUNTIME_UNAVAILABLE")), "{refused}");
    });
}

#[test]
fn another_agent_takes_over_from_the_next_run() {
    run_test(|| async {
        let (bot, _) = start_with(json!({ "tok-second": { "principal": "did:web:second.example", "class": "agent", "owner": "alice", "agent_read_only": true } })).await;
        let srv = bot.srv();
        let settings = srv.rpc("macro.commands", json!({})).await;
        assert_eq!((settings["agent"].clone(), settings["agents"].as_array().map(Vec::len), settings["agents"][1]["read_only"].clone()), (Value::Null, Some(2), json!(true)), "{settings}");
        let unnamed = srv.rpc_raw("macro.grant", json!({ "revision": "0", "commands": grants() })).await;
        assert_eq!(sub(&unnamed), "AGENT_REQUIRED", "{unnamed}");
        let choose = async |agent: &str| {
            let revision = srv.rpc("macro.commands", json!({})).await["revision"].clone();
            srv.rpc_raw("macro.grant", json!({ "revision": revision, "commands": grants(), "agent": agent })).await
        };
        assert!(!sub(&choose("other.example").await).is_empty());
        choose("bot.example").await;
        srv.rpc("macro.publish", json!({ "wish_id": "w", "open": true, "subjects": ["bob"] })).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t1").await;
        choose("second.example").await;
        let begun = begin(srv, &rt, &id, &attempt).await;
        assert_eq!(begun["result"]["state"], "new", "the run in progress keeps its Agent: {begun}");
        bot.hold.store(false, Ordering::SeqCst);
        let ready = prepare(srv, "tok-bob", "t2").await;
        assert_eq!((ready["agent_id"].clone(), ready["release"]["version"].clone()), (json!("second.example"), json!(1)), "{ready}");
    });
}

#[test]
fn a_read_only_agent_runs_the_owners_macro() {
    run_test(|| async {
        let (bot, _) = start_with(json!({ "tok-second": { "principal": "did:web:second.example", "class": "agent", "owner": "alice", "agent_read_only": true } })).await;
        let srv = bot.srv();
        srv.rpc("macro.grant", json!({ "revision": "0", "commands": grants(), "agent": "second.example" })).await;
        srv.rpc("macro.publish", json!({ "wish_id": "w", "open": true, "subjects": ["bob"] })).await;
        let done = run(srv, "tok-bob", "t2").await;
        assert_eq!((done["state"].clone(), cell(srv, "t2", "state").await), (json!("succeeded"), json!("完成")), "a read-only Agent runs the owner's macro: {done}");
        let epoch = srv.rpc("ws.get_info", json!({})).await["epoch"].clone();
        let row = json!([{ "op": "table.insert_records", "source_id": "tasks", "records": [{ "record_id": "t8", "values": {} }] }]);
        srv.call_as("tok-second", "doc.commit", json!({ "protocol_version": "1.0", "epoch": epoch, "idempotency_key": "itself", "session_id": "s2", "operations": row })).await;
        assert!(srv.records("tasks").await.iter().all(|r| r["record_id"] != "t8"), "and writes nothing by itself");
    });
}

#[test]
fn a_row_deleted_meanwhile_is_not_brought_back() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (st, ws) = (state.clone(), srv.ws.clone());
        bot.devices(move |step| {
            if step["action"] == "bucket.ls" {
                st.with_ws(&ws, |w| {
                    let alice = aiworkspace_store::Caller::user("alice");
                    let epoch = w.epoch.clone();
                    let rev = w.read(&alice, "tasks", Some(&json!({ "kind": "table_record", "record_id": "t1" })))?["content"]["rev"].clone();
                    let gone = json!([{ "op": "table.delete_records", "source_id": "tasks", "records": [{ "record_id": "t1", "expect": { "rev": rev } }] }]);
                    let r = w.commit(
                        &json!({ "protocol_version": "1.0", "workspace_id": ws, "epoch": epoch, "idempotency_key": "gone", "session_id": "s9", "operations": gone }),
                        &alice,
                        &Default::default(),
                    );
                    assert_eq!(r["status"], "accepted", "{r}");
                    Ok(())
                })
                .unwrap();
            }
            healthy(step)
        });
        let done = run(srv, "tok-bob", "t1").await;
        srv.done(&done);
        assert_eq!(
            srv.records("tasks").await.iter().map(|r| r["record_id"].clone()).collect::<Vec<_>>(),
            [json!("t2")],
            "{done}"
        );
        assert!(
            done["record"]["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w["code"] == json!("rows_gone"))),
            "{done}"
        );
    });
}

#[test]
fn a_run_makes_only_the_calls_its_macro_declares() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t1").await;
        let p = json!({ "run_id": id, "attempt": attempt, "phase": "begin", "name": "bucket.ls", "request": { "target": "obj://bucket/a/" }, "nth": 0 });
        for (k, v) in [("name", json!("executor.exec")), ("name", json!("file.copy")), ("name", json!("gh")), ("request", json!("x")), ("nth", Value::Null), ("device", json!({ "name": "rt" })), ("phase", json!("run"))] {
            let mut request = p.clone();
            request[k] = v;
            let refused = srv.call_as(&rt, "proc.step", request).await;
            assert!(matches!(sub(&refused), "COMMAND_DENIED" | "INVALID_OPERATION"), "{refused}");
        }
        assert_eq!(srv.rpc("proc.get", json!({"run_id":id})).await["steps"], json!([]));
        let first = begin(srv, &rt, &id, &attempt).await["result"].clone();
        let replay = begin(srv, &rt, &id, &attempt).await["result"].clone();
        assert_eq!(first["state"], "new", "{first}");
        assert_eq!((replay["op_id"].clone(), replay["state"].clone()), (first["op_id"].clone(), json!("repeat")));
        assert_eq!(srv.call_as(&rt, "proc.step", p.clone()).await["result"]["state"], "new");
        grant(srv, json!([])).await;
        let mut more = p;
        more["nth"] = json!(1);
        assert_eq!(sub(&srv.call_as(&rt, "proc.step", more).await), "GRANT_REVOKED");
        assert_eq!(bot.effects(), 0);
    });
}

async fn claimed_run(bot: &Arc<Bot>, todo: &str) -> (String, String, Value, Value) {
    let srv = bot.srv();
    bot.hold.store(true, Ordering::SeqCst);
    let ready = prepare(srv, "tok-bob", todo).await;
    let started = go(srv, "tok-bob", &ready["confirm_token"]).await;
    let id = started["result"]["run_id"].as_str().unwrap_or_else(|| panic!("{ready} {started}")).to_string();
    let (rt, attempt, stage) = taken(bot, &id).await;
    (id, rt, attempt, stage)
}

async fn taken(bot: &Arc<Bot>, id: &str) -> (String, Value, Value) {
    until("the dispatch", async || bot.held.lock().unwrap().iter().any(|h| h.0 == id)).await;
    let claim = {
        let mut held = bot.held.lock().unwrap();
        let at = held.iter().position(|h| h.0 == id).unwrap();
        held.remove(at).1
    };
    let claimed = bot.srv().call_as("tok-bot", "proc.claim", json!({ "run_id": id, "claim_token": claim })).await["result"].clone();
    (
        claimed["run_token"].as_str().unwrap_or_else(|| panic!("{claimed}")).to_string(),
        claimed["attempt"].clone(),
        claimed["stage"].clone(),
    )
}

async fn begin(srv: &Srv, rt: &str, id: &str, attempt: &Value) -> Value {
    srv.call_as(rt, "proc.step", json!({ "run_id": id, "attempt": attempt, "phase": "begin", "name": "system.info", "request": {}, "nth": 0 })).await
}

fn lapse(state: &Arc<aiworkspace_server::AppState>, ws: &str, id: &str) {
    state
        .with_ws(ws, |ws| {
            let mut exec = ws.wish_run(&aiworkspace_store::Caller::user("alice"), id)?["detail"]["exec"].clone();
            exec["lease_until"] = json!("2020-01-01T00:00:00.000Z");
            ws.wish_run_set(id, None, None, None, None, Some(&json!({ "exec": exec })))
        })
        .unwrap();
}

#[test]
fn whoever_started_a_run_does_not_speak_for_the_devices() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t1").await;
        let begun = begin(srv, &rt, &id, &attempt).await["result"].clone();
        assert_eq!(begun["state"], "new", "{begun}");
        let p = |more: Value| {
            let mut p = json!({ "run_id": id, "attempt": attempt });
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            p
        };
        for who in ["tok-bob", "tok-alice", "tok-other"] {
            for (method, params) in [
                ("proc.files", p(json!({}))),
                ("proc.tool", p(json!({ "name": "sql", "args": { "query": "SELECT 1" } }))),
                ("proc.program", p(json!({ "source": "x", "results": {} }))),
                ("proc.heartbeat", p(json!({}))),
                (
                    "proc.step",
                    p(json!({ "phase": "end", "key": begun["key"], "state": "done", "result": { "exit_code": 0 } })),
                ),
                ("proc.report", p(json!({ "finished": true }))),
                ("proc.report", p(json!({ "cancelled": true }))),
                ("proc.report", p(json!({ "error": { "code": "X" } }))),
            ] {
                let r = srv.call_as(who, method, params).await;
                assert!(matches!(sub(&r), "PERMISSION_DENIED" | "NOT_FOUND"), "{who} {method}: {r}");
            }
        }
        let v = srv.call_as("tok-bob", "proc.get", json!({ "run_id": id })).await["result"].clone();
        assert_eq!((v["state"].clone(), v["steps"][0]["state"].clone()), (json!("running"), json!("started")), "{v}");
        for key in ["release_id", "exclusive", "trial", "targets"] {
            let mut params = json!({ "wish_id": "w", "stage": "analyze", "execution": { "mode": "local" } });
            params[key] = json!("tasks/t2");
            let r = srv
                .call_as("tok-alice", "proc.start", json!({ "program": "wish.xllm@1", "idempotency_key": key, "params": params }))
                .await;
            assert!(r.to_string().contains("belongs to a background run"), "{key}: {r}");
        }
    });
}

#[test]
fn a_run_whose_service_restarted_goes_on_with_a_new_attempt() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t1").await;
        let begun = begin(srv, &rt, &id, &attempt).await["result"].clone();
        state.wish.drop_hosted(&id);
        let beat = srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await;
        assert_eq!(sub(&beat), "RUN_REVOKED", "{beat}");
        aiworkspace_server::wish::macros::tick(&state).await;
        let (rt, next, stage) = taken(&bot, &id).await;
        let replay = begin(srv, &rt, &id, &next).await["result"].clone();
        assert_eq!((next, replay["op_id"].clone()), (json!(2), begun["op_id"].clone()), "{stage}");

        state.with_ws(&srv.ws, |ws| ws.wish_run_set(&id, Some("validating"), None, None, None, None)).unwrap();
        state.wish.drop_hosted(&id);
        state.wish.unregister(&id);
        bot.hold.store(false, Ordering::SeqCst);
        aiworkspace_server::wish::macros::tick(&state).await;
        let done = srv.wait_as("tok-bob", &id).await;
        srv.done(&done);
        assert_eq!(done["steps"].as_array().map(Vec::len), Some(2), "{done}");
    });
}

#[test]
fn a_finished_program_is_read_back_and_not_started_again() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        bot.dev_mode(true);
        publish_device(&bot, None).await;
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        assert_eq!((stage["runtime"]["runtime_id"].clone(), stage["steps"].clone()), (json!("rt_dev"), json!([])), "{stage}");
        let step = |attempt: &Value, phase: &str| json!({ "run_id": id, "attempt": attempt, "phase": phase, "name": "workspace", "runtime_id": "rt_dev", "device": { "name": "开发机", "store_id": "st" }, "request": { "argv": ["plan"] }, "nth": 0 });
        let begun = srv.call_as(&rt, "proc.step", step(&attempt, "begin")).await["result"].clone();
        assert_eq!((begun["state"].clone(), begun["request"]["command"].clone(), begun["request"]["timeout_ms"].clone()), (json!("new"), json!(["python3", "my dir/workspace.py", "plan"]), json!(3_600_000)), "{begun}");
        // what it prints meanwhile can be followed, without what is secret; its own result replaces it
        let printed = json!({ "run_id": id, "attempt": attempt, "phase": "progress", "key": begun["key"], "stdout": "", "stderr": "$ claude -p\n编译中\ntoken=ghp_0123456789abcdefghijklmnopqrstuvwxyzAB" });
        let told = srv.call_as(&rt, "proc.step", printed).await;
        assert_eq!(told["result"]["ok"], true, "{told}");
        let live = srv.rpc("proc.get", json!({ "run_id": id })).await["steps"][0].clone();
        assert_eq!((live["state"].clone(), live["argv"].clone(), live["exit_code"].clone()), (json!("started"), json!(["python3", "my dir/workspace.py", "plan"]), Value::Null), "{live}");
        assert!(live["stderr"].as_str().is_some_and(|s| s.starts_with("$ claude -p\n编译中\n") && !s.contains("ghp_0123")), "{live}");
        state.wish.drop_hosted(&id);
        srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await;
        aiworkspace_server::wish::macros::tick(&state).await;
        let (rt, second, stage) = taken(&bot, &id).await;
        assert_eq!((stage["steps"][0]["key"].clone(), stage["steps"][0]["op_id"].clone(), stage["steps"][0]["target"].clone()), (begun["key"].clone(), begun["op_id"].clone(), json!("rt_dev")), "{stage}");
        assert!(!sub(&srv.call_as(&rt, "proc.step", step(&second, "replay")).await).is_empty());
        let receipt = json!({ "state": "exited", "exit_code": 0, "stdout": "x".repeat(200_000), "stderr": "token=ghp_0123456789abcdefghijklmnopqrstuvwxyzAB" });
        let ended = srv.call_as(&rt, "proc.step", json!({ "run_id": id, "attempt": second, "phase": "end", "key": begun["key"], "state": "done", "result": { "result": receipt, "duration_ms": 1 } })).await;
        assert_eq!(ended["result"]["state"], "done", "{ended}");
        assert!(!ended.to_string().contains("ghp_0123"));
        let read = srv.call_as(&rt, "proc.step", step(&second, "replay")).await["result"].clone();
        assert_eq!((read["state"].clone(), read["result"]["result"]["stdout"].as_str().map(str::len)), (json!("done"), Some(200_000)));
        let shown = srv.rpc("proc.get", json!({ "run_id": id })).await["steps"].clone();
        assert_eq!((shown.as_array().map(Vec::len), shown[0]["stdout"].as_str().map(str::len), shown[0]["stdout_truncated"].clone()), (Some(1), Some(32 * 1024), json!(true)));
    });
}

#[test]
fn cancellation_wins_over_a_late_program_report_without_hiding_an_unsettled_command() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        for (task, settled, finished) in [("t1", true, false), ("t1", true, true), ("t2", false, false)] {
            let (id, rt, attempt, _) = claimed_run(&bot, task).await;
            let begun = begin(srv, &rt, &id, &attempt).await["result"].clone();
            assert_eq!(begun["state"], "new", "{begun}");
            let cancel = srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": id })).await;
            assert_eq!(cancel["result"]["cancelling"], true, "{cancel}");
            let beat = srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await;
            assert_eq!(beat["result"]["cancel"], true, "{beat}");
            if settled {
                let ended = srv.call_as(&rt, "proc.step", json!({
                    "run_id": id, "attempt": attempt, "phase": "end", "key": begun["key"], "state": "done",
                    "result": { "error": { "code": "RUN_CANCELLED", "detail": "cancelled before dispatch" } }
                })).await;
                assert_eq!(ended["result"]["state"], "done", "{ended}");
            }
            let mut report = json!({ "run_id": id, "attempt": attempt });
            if finished {
                report["finished"] = json!(true);
            } else {
                report["error"] = json!({ "code": "INVALID_OPERATION", "sub_code": "PROGRAM_FAILED" });
            }
            let reply = srv.call_as(&rt, "proc.report", report).await;
            assert_eq!(reply["result"]["ok"], true, "{reply}");
            let run = srv.rpc("proc.get", json!({ "run_id": id })).await;
            if settled {
                assert_eq!(run["state"], "cancelled", "{run}");
                assert_eq!(run["error"]["code"], "RUN_CANCELLED");
            } else {
                assert_eq!(run["state"], "interrupted", "{run}");
                assert_eq!(run["error"]["sub_code"], "OUTCOME_UNKNOWN");
            }
            assert_eq!(bot.effects(), 0);
        }
    });
}

#[test]
fn cancelling_a_run_nobody_works_on_still_stops_its_command() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t1").await;
        let begun = begin(srv, &rt, &id, &attempt).await["result"].clone();
        lapse(&state, &srv.ws, &id);
        assert_eq!(srv.call_as("tok-bob", "proc.get", json!({ "run_id": id })).await["result"]["state"], "interrupted");

        let c = srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": id })).await["result"].clone();
        assert_eq!((c["state"].clone(), c["cancelling"].clone()), (json!("queued"), json!(true)), "{c}");
        assert_eq!(prepare(srv, "tok-bob", "t1").await["running"]["run_id"], json!(id), "nobody starts a second one meanwhile");
        let (rt, attempt, stage) = taken(&bot, &id).await;
        assert_eq!((stage["cancel"].clone(), stage["source"].clone()), (json!(true), Value::Null), "{stage}");
        assert_eq!(
            srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await["result"]["cancel"],
            true
        );
        assert_eq!(sub(&begin(srv, &rt, &id, &attempt).await), "RUN_CANCELLED");
        srv.call_as(&rt, "proc.step", json!({ "run_id": id, "attempt": attempt, "phase": "end", "key": begun["key"], "state": "done", "result": { "error": { "code": "RUN_CANCELLED", "detail": "stopped" } } })).await;
        srv.call_as(&rt, "proc.report", json!({ "run_id": id, "attempt": attempt, "cancelled": true })).await;
        assert_eq!(srv.rpc("proc.get", json!({ "run_id": id })).await["state"], "cancelled");

        let (id, rt, attempt, _) = claimed_run(&bot, "t2").await;
        begin(srv, &rt, &id, &attempt).await;
        lapse(&state, &srv.ws, &id);
        srv.rpc("proc.get", json!({ "run_id": id })).await;
        srv.rpc("macro.stop", json!({ "wish_id": "w" })).await;
        let (rt, attempt, stage) = taken(&bot, &id).await;
        assert_eq!(stage["cancel"], true, "{stage}");
        srv.call_as(&rt, "proc.report", json!({ "run_id": id, "attempt": attempt, "cancelled": true })).await;
        let v = srv.rpc("proc.get", json!({ "run_id": id })).await;
        assert_eq!(
            (v["state"].clone(), v["error"]["sub_code"].clone()),
            (json!("interrupted"), json!("OUTCOME_UNKNOWN")),
            "{v}"
        );
        assert_eq!(srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": id })).await["result"]["state"], "cancelled");
    });
}

#[test]
fn a_version_is_opened_only_to_named_people() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let v2 = srv.rpc("macro.publish", json!({"wish_id":"w","limits":{"max_concurrent":2}})).await;
        for wrong in [json!(["@all"]), json!(["bob", "@no-such-group"])] {
            let r = srv.rpc_raw("macro.open", json!({ "release_id": v2["release"]["release_id"], "subjects": wrong })).await;
            assert!(!sub(&r).is_empty(), "{r}");
            assert_eq!(prepare(srv, "tok-bob", "t1").await["release"]["version"], 1, "nothing was opened");
        }
    });
}

#[test]
fn a_row_somebody_added_meanwhile_is_not_overwritten() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (st, ws) = (state.clone(), srv.ws.clone());
        bot.devices(move |step| {
            if step["action"] == "bucket.ls" {
                st.with_ws(&ws, |w| {
                    let alice = aiworkspace_store::Caller::user("alice");
                    let epoch = w.epoch.clone();
                    let add =
                        json!([{ "op": "table.insert_records", "source_id": "tasks", "records": [{ "record_id": "t9", "values": { "no": "t1-结果", "state": "别人写的" } }] }]);
                    let r = w.commit(
                        &json!({ "protocol_version": "1.0", "workspace_id": ws, "epoch": epoch, "idempotency_key": "added", "session_id": "s9", "operations": add }),
                        &alice,
                        &Default::default(),
                    );
                    assert_eq!(r["status"], "accepted", "{r}");
                    Ok(())
                })
                .unwrap();
            }
            healthy(step)
        });
        let ready = srv
            .call_as(
                "tok-bob",
                "macro.prepare",
                json!({ "wish_id": "w", "params": { "todo": "t1", "prompt": "另建一行" }, "location": { "cell_id": "blk-w" } }),
            )
            .await["result"]
            .clone();
        let id = go(srv, "tok-bob", &ready["confirm_token"]).await["result"]["run_id"].as_str().unwrap().to_string();
        let failed = srv.wait_as("tok-bob", &id).await;
        assert_eq!((failed["state"].clone(), failed["retry_write"].clone()), (json!("failed"), json!(true)), "{failed}");
        assert_eq!(cell(srv, "t9", "state").await, "别人写的");
        let again = || srv.call_as("tok-bob", "proc.retry_write", json!({ "run_id": id, "overwrite": true }));
        let (a, b) = tokio::join!(again(), again());
        assert_eq!([&a, &b].iter().filter(|r| sub(r).is_empty()).count(), 1, "{a} {b}");
        let v = srv.rpc("proc.get", json!({ "run_id": id })).await;
        assert_eq!((v["state"].clone(), cell(srv, "t9", "state").await), (json!("succeeded"), json!("完成")), "{v}");
    });
}

#[test]
fn a_conflict_is_written_again_without_running_again() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (st, ws) = (state.clone(), srv.ws.clone());
        bot.devices(move |step| {
            if step["action"] == "bucket.ls" {
                st.with_ws(&ws, |w| {
                    let alice = aiworkspace_store::Caller::user("alice");
                    let rev = w.read(&alice, "tasks", Some(&json!({ "kind": "table_cell", "record_id": "t1", "field_id": "state" })))?["content"]["rev"].clone();
                    let epoch = w.epoch.clone();
                    let c = json!({ "protocol_version": "1.0", "workspace_id": ws, "epoch": epoch, "idempotency_key": "someone", "session_id": "s9", "operations": [
                        { "op": "table.set_values", "source_id": "tasks", "values": [{ "record_id": "t1", "field_id": "state", "value": "已放弃", "expect": { "rev": rev } }] }] });
                    let r = w.commit(&c, &alice, &Default::default());
                    assert_eq!(r["status"], "accepted", "{r}");
                    Ok(())
                })
                .unwrap();
            }
            healthy(step)
        });
        let failed = run(srv, "tok-bob", "t1").await;
        assert_eq!((failed["state"].clone(), failed["retry_write"].clone()), (json!("failed"), json!(true)), "{failed}");
        assert_eq!((cell(srv, "t1", "state").await, bot.effects()), (json!("已放弃"), 2));
        let still = srv.call_as("tok-bob", "proc.retry_write", json!({ "run_id": failed["run_id"] })).await;
        assert!(!sub(&still).is_empty(), "the cell is still someone else's: {still}");
        let v = srv.call_as("tok-bob", "proc.retry_write", json!({ "run_id": failed["run_id"], "overwrite": true })).await["result"].clone();
        srv.done(&v);
        assert_eq!(
            (cell(srv, "t1", "state").await, bot.effects(), bot.started.lock().unwrap().len()),
            (json!("完成"), 2, 1),
            "{v}"
        );
    });
}

#[test]
fn a_trial_writes_nothing() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        grant(srv, grants()).await;
        let trial = json!({});
        let bob = srv
            .call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1" }, "trial": trial }))
            .await;
        assert!(!sub(&bob).is_empty(), "{bob}");
        let ready = srv
            .rpc(
                "macro.prepare",
                json!({ "wish_id": "w", "params": { "todo": "t1" }, "trial": trial, "location": { "cell_id": "blk-w" } }),
            )
            .await;
        assert_eq!((ready["ready"].clone(), ready["release"]["state"].clone()), (json!(true), json!("trial")), "{ready}");
        let started = go(srv, "tok-alice", &ready["confirm_token"]).await["result"].clone();
        let done = srv.wait(started["run_id"].as_str().unwrap()).await;
        assert_eq!(
            (done["state"].clone(), done["applied"].clone(), bot.effects()),
            (json!("succeeded"), Value::Null, 2),
            "{done}"
        );
        assert!(done["trial_results"].as_array().is_some_and(|r| r.len() == 2), "{done}");
        srv.rpc(
            "macro.prepare",
            json!({ "wish_id": "w", "params": { "todo": "t2" }, "trial": trial, "location": { "cell_id": "blk-w" } }),
        )
        .await;
        assert_eq!(
            srv.rpc("proc.get", json!({ "run_id": done["run_id"] })).await["trial_results"],
            done["trial_results"],
            "an earlier trial stays readable"
        );
        assert_eq!(cell(srv, "t1", "state").await, "待开发");
        assert_eq!(sub(&srv.rpc_raw("macro.prepare", json!({ "wish_id": "w" })).await), "NOT_PUBLISHED");
        assert!(srv.records_of("w", "run").await.is_empty());
    });
}

#[test]
fn a_schedule_runs_once_a_window_and_needs_no_confirmation() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let refused = srv
            .rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 600, "params": { "todo": "t1" } }))
            .await;
        assert_eq!(sub(&refused), "NEEDS_PERSON", "{refused}");

        let mut m = manifest();
        m["confirm"] = json!(false);
        let payload = srv.wish_of("w").await;
        let mut program = payload["program"].clone();
        let put = srv.nfs.put("alice", "assets", "macro2.js", source(&m).into_bytes()).await;
        program["source"] = srv
            .rpc(
                "asset.import_object",
                json!({ "bucket_id": put["bucket_id"], "key": put["key"], "media_type": "text/javascript" }),
            )
            .await["object_id"]
            .clone();
        program["size"] = json!(source(&m).len());
        program["digest"] = json!(aiworkspace_core::wish::macro_digest(&source(&m), &m));
        program["manifest"] = m;
        let rev = srv.rpc("doc.read", json!({ "entity_id": "w" })).await["content"]["key_revs"]["program"].clone();
        srv.commit(json!([{ "op": "entity.set_keys", "entity_id": "w", "keys": [{ "key": "program", "value": program, "expect": { "rev": rev } }] }]))
            .await;
        assert_eq!(srv.rpc("macro.get", json!({ "wish_id": "w" })).await["outdated"], true);
        assert_eq!(
            sub(&srv
                .rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 600, "params": { "todo": "t1" } }))
                .await),
            "NEEDS_PERSON",
            "the published version decides"
        );
        publish(srv, &["bob"]).await;
        assert!(!sub(&srv
            .call_as("tok-bob", "macro.schedule", json!({ "wish_id": "w", "every_secs": 600, "params": { "todo": "t1" } }))
            .await)
        .is_empty());
        assert!(!sub(&srv.rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 1, "params": { "todo": "t1" } })).await).is_empty());
        assert_eq!(sub(&srv.rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 600 })).await), "PARAM_REFUSED");
        let set = srv.rpc("macro.schedule", json!({ "wish_id": "w", "every_secs": 300, "params": { "todo": "t1" } })).await;
        assert_eq!(set["schedule"]["state"], "on", "{set}");

        aiworkspace_server::wish::macros::tick(&state).await;
        until("the scheduled run", async || cell(srv, "t1", "state").await == json!("完成")).await;
        for _ in 0..3 {
            aiworkspace_server::wish::macros::tick(&state).await;
        }
        until("its end", async || {
            srv.rpc("proc.list", json!({ "wish_id": "w" })).await["runs"][0]["state"] == json!("succeeded")
        })
        .await;
        assert_eq!((runs(srv).await, bot.effects()), (1, 2), "one run a window");
        let record = srv.records_of("w", "run").await;
        assert!(record[0]["delegation"]["scheduled"].is_number(), "{}", record[0]);

        srv.rpc("macro.publish", json!({"wish_id":"w","limits":{"max_concurrent":2}})).await;
        let off = srv.rpc("macro.get", json!({ "wish_id": "w" })).await["schedule"].clone();
        assert_eq!((off["state"].clone(), off["reason"]["code"].clone()), (json!("off"), json!("REPUBLISHED")), "{off}");
    });
}

#[test]
fn accepted_but_unclaimed_dispatches_are_bounded() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        bot.hold.store(true, Ordering::SeqCst);
        let ready = prepare(srv, "tok-bob", "t1").await;
        let started = go(srv, "tok-bob", &ready["confirm_token"]).await;
        let id = started["result"]["run_id"].as_str().unwrap();
        for n in 1..=5 {
            until("accepted but not claimed", async || {
                if bot.held.lock().unwrap().len() != n {
                    return false;
                }
                srv.rpc("proc.get", json!({"run_id":id})).await["dispatch"]["status"] == "dispatched"
            })
            .await;
            state
                .with_ws(&srv.ws, |ws| {
                    ws.wish_run_set(
                        id,
                        None,
                        None,
                        None,
                        None,
                        Some(&json!({"dispatch":{"status":"dispatched","at":"2020-01-01T00:00:00.000Z"}})),
                    )
                })
                .unwrap();
            aiworkspace_server::wish::macros::tick(&state).await;
        }
        let done = srv.rpc("proc.get", json!({"run_id":id})).await;
        assert_eq!(done["error"]["sub_code"], "DISPATCH_LIMIT", "{done}");
        assert_eq!(bot.held.lock().unwrap().len(), 5);
        assert_eq!(bot.effects(), 0);
    });
}

#[test]
fn revocation_blocks_new_steps_and_waiting_runs() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t1").await;
        let ready = prepare(srv, "tok-bob", "t2").await;
        let queued = go(srv, "tok-bob", &ready["confirm_token"]).await;
        let second = queued["result"]["run_id"].as_str().unwrap();
        assert_eq!(queued["result"]["state"], "queued");
        assert_eq!(
            sub(&srv.call_as(&rt, "proc.tool", json!({"run_id":id,"attempt":attempt,"name":"llm_cache","args":{}})).await),
            "PERMISSION_DENIED"
        );
        grant(srv, json!([])).await;
        assert_eq!(sub(&begin(srv, &rt, &id, &attempt).await), "GRANT_REVOKED");
        lapse(&state, &srv.ws, &id);
        aiworkspace_server::wish::macros::tick(&state).await;
        let done = srv.rpc("proc.get", json!({"run_id":second})).await;
        assert_eq!(done["error"]["sub_code"], "GRANT_REVOKED", "{done}");
        assert_eq!(bot.held.lock().unwrap().len(), 0);
        assert_eq!(bot.effects(), 0);
    });
}

#[test]
fn changed_record_or_release_invalidates_confirmation_without_dispatch() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let ready = prepare(srv, "tok-bob", "t1").await;
        let rev = srv
            .rpc(
                "doc.read",
                json!({ "entity_id": "tasks", "selector": { "kind": "table_cell", "record_id": "t1", "field_id": "prompt" } }),
            )
            .await["content"]["rev"]
            .clone();
        srv.commit(json!([{ "op": "table.set_values", "source_id": "tasks", "values": [{ "record_id": "t1", "field_id": "prompt", "value": "改过", "expect": { "rev": rev } }] }]))
            .await;
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "CONFIRMATION_STALE");

        let ready = prepare(srv, "tok-bob", "t1").await;
        let v2 = srv.rpc("macro.publish", json!({"wish_id":"w","limits":{"max_concurrent":2}})).await;
        assert_eq!((v2["release"]["version"].clone(), v2["release"]["state"].clone()), (json!(2), json!("ready")));
        assert_eq!(prepare(srv, "tok-bob", "t1").await["release"]["version"], 1);
        assert_eq!(prepare(srv, "tok-alice", "t1").await["release"]["version"], 2);
        srv.rpc("macro.open", json!({ "release_id": v2["release"]["release_id"] })).await;
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "CONFIRMATION_STALE");

        assert_eq!((runs(srv).await, bot.effects()), (0, 0));
        assert!(bot.started.lock().unwrap().is_empty());
    });
}
