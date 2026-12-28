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
  aiws.declare({ inputs: { tasks: ['编号', '标题', '状态', '提示词', '设备'] }, params, targets, confirm, exclusive: 'todo' })
  const { todo, tool, prompt } = aiws.request.params
  const dev = aiws.runtime('dev')
  await dev.write('prompt', prompt)
  const git = await dev.exec('status')
  const ran = await dev.exec(tool, { id: aiws.request.event ? 'evt' : 'x1' })
  const state = ran.exit_code === 0 ? '完成' : '失败'
  aiws.result.rows('tasks', 'tasks', [{ 编号: prompt === '另建一行' ? `${todo}-结果` : todo, 状态: state, 设备: dev.info.name }], { key: ['编号'], fields: ['编号', '状态', '设备'], title: '任务' })
  aiws.result.text('report', `${dev.info.os} ${git.stdout.trim()} ${ran.exit_code}`, { title: '报告' })
}"#;

fn source(m: &Value) -> String {
    format!("const params = {}\nconst targets = {}\nconst confirm = {}\n{BODY}", m["params"], m["targets"], m["confirm"])
}

fn manifest() -> Value {
    let f = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
    json!({
        "inputs": { "tasks": { "entity_id": "tasks", "type_id": "buckyos.table-source", "fields": [f("no", "编号"), f("title", "标题"), f("state", "状态"), f("prompt", "提示词"), json!({ "field_id": "device", "name": "设备", "type": "select" })] } },
        "results": { "tasks": { "type": "table_rows", "input": "tasks", "fields": [f("no", "编号"), f("state", "状态"), json!({ "field_id": "device", "name": "设备", "type": "select" })] }, "report": { "type": "richtext" } },
        "params": { "todo": { "type": "record", "input": "tasks", "show": ["标题", "状态"], "title": "任务" }, "tool": { "type": "command", "target": "dev", "values": ["codex", "claude"], "default": "codex" },
                    "prompt": { "type": "text", "from": "todo.提示词", "editable": true }, "os": { "type": "system", "target": "dev", "optional": true } },
        "targets": { "dev": { "title": "开发机", "os": ["linux", "macos"], "files": { "prompt": "runs/{run_id}/prompt.md" },
            "actions": { "status": { "argv": ["git", "status", "--short", "--branch"], "cwd": "app" },
                         "codex": { "argv": ["codex", "exec", "--id={id}", "-"], "params": { "id": "id" }, "stdin": "prompt", "timeout_secs": 600 },
                         "claude": { "argv": ["claude", "-p", "--id={id}"], "params": { "id": "id" }, "stdin": "prompt" } } } },
        "confirm": true, "exclusive": "todo"
    })
}

#[derive(Clone)]
struct Machine {
    runtime_id: &'static str,
    name: &'static str,
    os: &'static str,
    online: bool,
    missing: Vec<&'static str>,
    buckyos: bool,
    executor: &'static str,
}

struct Bot {
    srv: OnceLock<Srv>,
    machines: Mutex<Vec<Machine>>,
    devices: Mutex<Devices>,
    started: Mutex<Vec<String>>,
    refuse_start: AtomicBool,
    hold: AtomicBool,
    held: Mutex<Vec<(String, String)>>,
    effects: AtomicUsize,
}

impl Bot {
    fn srv(&self) -> &Srv {
        self.srv.get().unwrap()
    }
    fn set(&self, id: &str, f: impl Fn(&mut Machine)) {
        f(self.machines.lock().unwrap().iter_mut().find(|m| m.runtime_id == id).unwrap());
    }
    fn devices(&self, f: impl Fn(&Value) -> Option<Value> + Send + Sync + 'static) {
        *self.devices.lock().unwrap() = Arc::new(f);
    }
    fn effects(&self) -> usize {
        self.effects.load(Ordering::SeqCst)
    }
}

fn target(m: &Machine, w: &Value) -> Value {
    let tools: serde_json::Map<String, Value> = w["commands"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .map(|c| (c.to_string(), json!({ "present": !m.missing.contains(&c) }))).collect();
    json!({ "alias": w["alias"], "runtime_id": m.runtime_id, "name": m.name, "os": m.os, "arch": "x86_64", "online": m.online, "exec": m.online, "tools": tools, "checked_at": "2026-12-27T00:00:00Z",
            "profile_id": "nxp_1", "executor_id": m.executor, "root": w["root"].as_str().unwrap_or("/srv/work"), "account": "dev", "hosts_buckyos": m.buckyos })
}

async fn krpc(State(bot): State<Arc<Bot>>, Path(_agent): Path<String>, axum::Json(req): axum::Json<Value>) -> axum::Json<Value> {
    let (seq, p) = (req["sys"][0].clone(), req["params"].clone());
    let answer = match req["method"].as_str().unwrap_or("") {
        "macro.targets" => {
            let machines = bot.machines.lock().unwrap().clone();
            let all: Vec<Value> = match p["targets"].as_array() {
                Some(list) => list.iter().map(|w| match machines.iter().find(|m| json!(m.runtime_id) == w["runtime_id"]) {
                    Some(m) => target(m, w),
                    None => json!({ "alias": w["alias"], "runtime_id": w["runtime_id"], "online": false, "exec": false, "error": { "code": "TARGET_NOT_FOUND", "detail": "no such device" } }),
                }).collect(),
                None => machines.iter().map(|m| target(m, &json!({}))).collect(),
            };
            Ok(json!({ "targets": all }))
        }
        "macro.start" if bot.refuse_start.load(Ordering::SeqCst) => Err("the Agent is shutting down"),
        "macro.start" => {
            let (run, claim) = (p["run_id"].as_str().unwrap().to_string(), p["claim_token"].as_str().unwrap().to_string());
            if bot.hold.load(Ordering::SeqCst) {
                bot.held.lock().unwrap().push((run, claim));
            } else {
                let b = bot.clone();
                tokio::spawn(async move { execute(&b, &run, &claim).await });
            }
            Ok(json!({ "accepted": true }))
        }
        _ => Err("unknown method"),
    };
    axum::Json(match answer {
        Ok(v) => json!({ "result": v, "sys": [seq] }),
        Err(e) => json!({ "error": e, "sys": [seq] }),
    })
}

async fn execute(bot: &Arc<Bot>, run: &str, claim: &str) {
    bot.started.lock().unwrap().push(run.to_string());
    let devices = bot.devices.lock().unwrap().clone();
    let b = bot.clone();
    let counted: Devices = Arc::new(move |step: &Value| {
        let r = devices(step);
        if step["request"]["cmd"].is_string() {
            b.effects.fetch_add(1, Ordering::SeqCst);
        }
        r
    });
    bot.srv().execute_on("tok-bot", run, claim, Some(counted)).await;
}

fn healthy(step: &Value) -> Option<Value> {
    let cmd = step["request"]["cmd"].as_str().unwrap_or("");
    Some(match cmd.contains("git") {
        true => json!({ "exit_code": 0, "stdout": "## main\n", "stderr": "", "truncated": false, "duration_ms": 5 }),
        false if cmd.is_empty() => json!({ "size": 1, "digest": "sha256:0" }),
        false => json!({ "exit_code": 0, "stdout": format!("token ghp_{}", "a".repeat(36)), "stderr": "", "truncated": false, "duration_ms": 9 }),
    })
}

async fn start() -> (Arc<Bot>, Arc<aiworkspace_server::AppState>) {
    let m = |runtime_id, name, os, buckyos| Machine { runtime_id, name, os, online: true, missing: vec![], buckyos, executor: "nxe_1" };
    let bot = Arc::new(Bot {
        srv: OnceLock::new(),
        machines: Mutex::new(vec![m("rt_linux", "工作机", "linux", false), m("rt_mac", "Mac", "macos", false), m("rt_ood", "OOD1", "linux", true), m("rt_win", "Windows", "windows", false)]),
        devices: Mutex::new(Arc::new(healthy)),
        started: Mutex::default(),
        refuse_start: AtomicBool::new(false),
        hold: AtomicBool::new(false),
        held: Mutex::default(),
        effects: AtomicUsize::new(0),
    });
    let app = axum::Router::new().route("/kapi/{agent_id}", axum::routing::post(krpc)).with_state(bot.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}/kapi", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tokens = json!({ "tok-alice": { "principal": "alice" }, "tok-bob": { "principal": "bob" }, "tok-carol": { "principal": "carol" }, "tok-cli": cli_identity(),
                         "tok-bot": { "principal": "did:web:bot.example", "class": "agent", "owner": "alice" }, "tok-other": { "principal": "did:web:other.example", "class": "agent", "owner": "bob" } });
    let dir = tempfile::tempdir().unwrap();
    let nfs = wishkit::nfs::Nfs::start(dir.path()).await;
    let svc = aiworkspace_store::Service::open(&dir.path().join("data"), nfs.objects().await).unwrap();
    let tokens: aiworkspace_server::auth::StaticTokens = serde_json::from_value(json!({ "tokens": tokens })).unwrap();
    let limits = aiworkspace_server::Limits { agent_gateway: Some(gateway), ..Default::default() };
    let state = aiworkspace_server::AppState::new(svc, Arc::new(tokens), limits, None, aiworkspace_server::wish::WishConfig::default());
    let _ = state.ndm_gateway.set(nfs.base.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = aiworkspace_server::build_router(state.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mut srv = Srv { base: format!("http://{addr}/kapi/aiworkspace"), http: reqwest::Client::new(), model: model(), _dir: dir, ws: String::new(), nfs };
    srv.ws = srv.rpc("ws.create", json!({ "title": "开发" })).await["workspace_id"].as_str().unwrap().to_string();
    let put = srv.nfs.put("alice", "assets", "macro.js", source(&manifest()).into_bytes()).await;
    let staged = srv.rpc("asset.import_object", json!({ "bucket_id": put["bucket_id"], "key": put["key"], "media_type": "text/javascript" })).await;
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
                       "program": { "language": "js", "api_version": 4, "source": staged["object_id"], "digest": aiworkspace_core::wish::macro_digest(&source(&manifest()), &manifest()), "manifest": manifest(), "produces": ["tasks", "report"], "size": source(&manifest()).len() } } },
        { "op": "entity.create", "entity_id": "blk-w", "type_id": "buckyos.cell", "parent_id": "sf", "order_key": "d", "placement": { "x": 0, "y": 0, "w": 400, "h": 300 },
          "payload": { "view": { "type": "wish" }, "source_ref": { "entity_id": "w" } } },
    ])).await;
    let shared = srv.rpc("acl.set", json!({ "changes": [{ "subject": "bob", "resource": "/", "allow": ["read"] }, { "subject": "carol", "resource": "/", "allow": ["read"] }] })).await;
    assert!(shared["error"].is_null(), "{shared}");
    let _ = bot.srv.set(srv);
    (bot, state)
}

fn sub(v: &Value) -> &str {
    let e = if v["result"]["error"].is_object() { &v["result"]["error"] } else { &v["error"] };
    e["sub_code"].as_str().or(e["code"].as_str()).or(e.as_str()).unwrap_or("")
}

async fn publish(srv: &Srv, ids: &[&str], open_to: &[&str]) -> Value {
    let bound: Vec<Value> = ids.iter().map(|id| json!({ "runtime_id": id, "root": "/srv/work" })).collect();
    srv.rpc("macro.publish", json!({ "wish_id": "w", "bindings": { "dev": bound }, "open": !open_to.is_empty(), "subjects": open_to })).await
}

async fn prepare(srv: &Srv, token: &str, todo: &str) -> Value {
    srv.call_as(token, "macro.prepare", json!({ "wish_id": "w", "params": { "todo": todo }, "location": { "cell_id": "blk-w" } })).await["result"].clone()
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
    srv.records("tasks").await.into_iter().find(|r| r["record_id"] == json!(record)).map(|r| r["values"][field].clone()).unwrap_or(Value::Null)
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
    srv.rpc("proc.list", json!({ "wish_id": "w", "limit": 100 })).await["runs"].as_array().map(Vec::len).unwrap_or(0)
}

#[test]
fn only_what_the_owner_published_and_opened_runs_on_a_device() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();

        let got = srv.rpc("macro.get", json!({ "wish_id": "w" })).await;
        assert_eq!((got["declared"].clone(), got["runner"].clone(), got["release"].clone()), (json!(true), json!("owner"), Value::Null), "{got}");
        assert_eq!(got["draft"]["targets"][0]["commands"], json!(["claude", "codex", "git"]), "{got}");
        let direct = srv.rpc_raw("proc.start", json!({ "program": "wish.xllm@1", "idempotency_key": "d1", "params": { "wish_id": "w", "stage": "run", "location": { "cell_id": "blk-w" } } })).await;
        assert_eq!(sub(&direct), "RUNS_ON_DEVICES", "{direct}");
        assert_eq!(sub(&srv.rpc_raw("macro.prepare", json!({ "wish_id": "w" })).await), "NOT_PUBLISHED");

        let devices = srv.rpc("macro.devices", json!({})).await;
        assert_eq!((devices["agent_id"].clone(), devices["devices"].as_array().map(Vec::len)), (json!("bot.example"), Some(4)), "{devices}");
        for token in ["tok-bob", "tok-bot", "tok-other"] {
            for (method, p) in [("macro.devices", json!({})), ("macro.publish", json!({ "wish_id": "w", "bindings": { "dev": [{ "runtime_id": "rt_linux" }] } })), ("macro.schedule", json!({ "wish_id": "w", "every_secs": 600 }))] {
                let r = srv.call_as(token, method, p).await;
                assert!(!sub(&r).is_empty(), "{token} {method}: {r}");
            }
        }
        let refused = |b: Value| async move { srv.rpc_raw("macro.publish", json!({ "wish_id": "w", "bindings": { "dev": b } })).await };
        assert_eq!(sub(&refused(json!([{ "runtime_id": "rt_ood" }])).await), "CONFIRM_BUCKYOS_HOST");
        assert!(!sub(&refused(json!([{ "runtime_id": "rt_win" }])).await).is_empty(), "windows is not declared");
        assert!(!sub(&refused(json!([])).await).is_empty());
        assert_eq!(sub(&refused(json!([{ "runtime_id": "rt_gone" }])).await), "TARGET_UNAVAILABLE");

        let published = publish(srv, &["rt_linux", "rt_mac"], &[]).await;
        assert_eq!((published["release"]["version"].clone(), published["release"]["state"].clone()), (json!(1), json!("ready")), "{published}");
        let again = publish(srv, &["rt_linux", "rt_mac"], &[]).await;
        assert_eq!(again["release"]["release_id"], published["release"]["release_id"], "the same content is the same version");

        assert_eq!(sub(&srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w" })).await), "NOT_RUNNER");
        srv.rpc("acl.set", json!({ "changes": [{ "subject": "carol", "resource": "/", "allow": ["read", "run"] }] })).await;
        assert_eq!(sub(&srv.call_as("tok-carol", "macro.prepare", json!({ "wish_id": "w" })).await), "NOT_RUNNER");
        let everyone = srv.rpc_raw("macro.open", json!({ "release_id": published["release"]["release_id"], "subjects": ["@all"] })).await;
        assert!(!sub(&everyone).is_empty(), "{everyone}");
        srv.rpc("macro.open", json!({ "release_id": published["release"]["release_id"], "subjects": ["bob"] })).await;
        let seen = srv.call_as("tok-bob", "macro.get", json!({ "wish_id": "w" })).await["result"].clone();
        assert_eq!(seen["runner"], "member", "{seen}");
        assert_eq!(seen["release"]["targets"][0]["candidates"][0], json!({ "runtime_id": "rt_linux", "name": "工作机", "os": "linux", "arch": "x86_64" }), "{seen}");
        assert!(!seen.to_string().contains("/srv/work") && seen["draft"].is_null(), "{seen}");
        assert!(sub(&srv.call_as("tok-bob", "macro.stop", json!({ "wish_id": "w" })).await).contains("DENIED"));

        let list = srv.call_as("tok-bob", "macro.targets", json!({ "wish_id": "w", "refresh": true })).await["result"].clone();
        assert_eq!(list["targets"][0]["devices"][1]["os"], "macos", "{list}");
        assert_eq!(list["targets"][0]["devices"][0]["tools"]["codex"]["present"], true, "{list}");

        let empty = srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w" })).await["result"].clone();
        assert!(empty["confirm_token"].is_null() && empty["problems"].as_array().unwrap().iter().any(|p| p["param"] == json!("todo")), "{empty}");
        let ready = prepare(srv, "tok-bob", "t1").await;
        assert_eq!(ready["ready"], true, "{ready}");
        let shown = |name: &str| ready["params"].as_array().unwrap().iter().find(|p| p["name"] == json!(name)).cloned().unwrap();
        assert_eq!(shown("prompt")["value"], "实现登录", "the prompt comes from the chosen record: {ready}");
        assert_eq!(shown("todo")["show"][0], json!({ "name": "标题", "value": "登录" }), "{ready}");
        assert_eq!(ready["targets"][0]["device"]["runtime_id"], "rt_linux", "{ready}");
        let other = srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1" }, "targets": { "dev": "rt_ood" } })).await;
        assert_eq!(sub(&other), "TARGET_NOT_ALLOWED");
        assert_eq!(sub(&go(srv, "tok-alice", &ready["confirm_token"]).await), "CONFIRMATION_STALE", "someone else's confirmation");
        assert_eq!(sub(&go(srv, "tok-bob", &json!("cf_made_up")).await), "CONFIRMATION_STALE");
        assert_eq!((runs(srv).await, bot.effects()), (0, 0), "nothing was started so far");

        let (a, b) = tokio::join!(go(srv, "tok-bob", &ready["confirm_token"]), go(srv, "tok-bob", &ready["confirm_token"]));
        assert_eq!(a["result"]["run_id"], b["result"]["run_id"], "{a} {b}");
        let id = a["result"]["run_id"].as_str().unwrap().to_string();
        let done = srv.wait_as("tok-bob", &id).await;
        srv.done(&done);
        assert_eq!((bot.effects(), bot.started.lock().unwrap().len()), (2, 1), "{done}");
        assert_eq!((cell(srv, "t1", "state").await, cell(srv, "t1", "device").await, cell(srv, "t2", "state").await), (json!("完成"), json!("o2"), json!("待开发")));
        let fields = srv.rpc("doc.read", json!({ "entity_id": "tasks" })).await["content"]["fields"].clone();
        assert_eq!(fields[4]["options"], json!([{ "option_id": "o1", "label": "备用机" }, { "option_id": "o2", "label": "工作机" }]), "a value nobody used yet becomes an option");
        assert_eq!((done["delegation"]["version"].clone(), done["delegation"]["targets"][0]["runtime_id"].clone()), (json!(1), json!("rt_linux")), "{done}");
        assert!(!done.to_string().contains("ghp_"), "{done}");
        let owners = srv.rpc("proc.get", json!({ "run_id": id })).await;
        let steps = owners["steps"].as_array().unwrap();
        assert_eq!(steps.iter().map(|s| (s["kind"].as_str().unwrap(), s["state"].as_str().unwrap())).collect::<Vec<_>>(), [("write", "done"), ("exec", "done"), ("exec", "done")], "{owners}");
        assert!(steps[2]["command"].as_str().unwrap().contains("codex") && steps[2]["stdout"].as_str().unwrap().contains(aiworkspace_core::targets::REDACTED), "{owners}");
        assert!(done["steps"][2]["command"].is_null() && done["steps"][2]["exit_code"] == json!(0), "{done}");
        let record = srv.records_of("w", "run").await;
        assert_eq!((record[0]["delegation"]["version"].clone(), record[0]["by"].clone()), (json!(1), json!("bob")), "{}", record[0]);
        assert_eq!(go(srv, "tok-bob", &ready["confirm_token"]).await["result"]["run_id"], json!(id), "the same confirmation is the same run");
        assert_eq!(bot.effects(), 2);
        let fresh = srv.rpc("doc.freshness", json!({ "entity_ids": ["w"] })).await["items"][0].clone();
        assert_eq!((fresh["status"].clone(), fresh["on_devices"].clone()), (json!("current"), json!(true)), "its own rows are no newer input: {fresh}");

        let release = published["release"]["release_id"].clone();
        srv.rpc("macro.open", json!({ "release_id": release, "subjects": ["carol"] })).await;
        assert_eq!(srv.rpc("macro.get", json!({ "wish_id": "w" })).await["runners"], json!(["carol"]));
        assert_eq!(sub(&srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w" })).await), "NOT_RUNNER");
        srv.rpc("macro.open", json!({ "release_id": release })).await;
        assert_eq!(srv.rpc("macro.get", json!({ "wish_id": "w" })).await["runners"], json!(["carol"]));
    });
}

#[test]
fn a_run_goes_to_a_device_of_its_system() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux", "rt_mac"], &["bob"]).await;
        let ask = |params: Value, more: Value| async move {
            let mut p = json!({ "wish_id": "w", "params": params });
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            srv.call_as("tok-bob", "macro.prepare", p).await
        };
        let picked = |v: &Value| v["result"]["targets"][0]["device"]["runtime_id"].clone();
        assert_eq!(picked(&ask(json!({ "todo": "t1" }), json!({})).await), "rt_linux");
        assert_eq!(picked(&ask(json!({ "todo": "t1" }), json!({ "prefer": "没有这台，Mac" })).await), "rt_mac");
        assert_eq!(picked(&ask(json!({ "todo": "t1", "os": "macos" }), json!({ "prefer": "工作机" })).await), "rt_mac");
        assert_eq!(sub(&ask(json!({ "todo": "t1", "os": "macos" }), json!({ "targets": { "dev": "rt_linux" } })).await), "TARGET_NOT_ALLOWED");
        let none = ask(json!({ "todo": "t1", "os": "windows" }), json!({})).await["result"].clone();
        assert_eq!((none["problems"][0]["code"].clone(), none["problems"][0]["system"].clone(), none["confirm_token"].clone()), (json!("SYSTEM_NOT_BOUND"), json!("windows"), Value::Null), "{none}");
        bot.set("rt_linux", |m| m.online = false);
        let other = ask(json!({ "todo": "t1", "os": "linux" }), json!({})).await["result"].clone();
        assert_eq!((other["ready"].clone(), other["problems"][0]["code"].clone()), (json!(false), json!("TARGET_OFFLINE")), "{other}");
        assert_eq!((runs(srv).await, bot.effects()), (0, 0));
    });
}

#[test]
fn a_run_uses_the_program_its_device_has() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux", "rt_mac"], &["bob"]).await;
        let ask = |params: Value, more: Value| async move {
            let mut p = json!({ "wish_id": "w", "params": params });
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            srv.call_as("tok-bob", "macro.prepare", p).await["result"].clone()
        };
        let picked = |v: &Value| (v["targets"][0]["device"]["runtime_id"].as_str().unwrap_or("").to_string(), v["params"].as_array().unwrap().iter().find(|p| p["name"] == "tool").unwrap()["value"].as_str().unwrap_or("").to_string(), v["ready"].clone());
        let of = |device: &str, tool: &str, ready: bool| (device.to_string(), tool.to_string(), json!(ready));
        bot.set("rt_mac", |m| m.missing = vec!["codex"]);
        assert_eq!(picked(&ask(json!({ "todo": "t1", "os": "macos" }), json!({})).await), of("rt_mac", "claude", true));
        assert_eq!(picked(&ask(json!({ "todo": "t1", "os": "macos", "tool": "codex" }), json!({})).await), of("rt_mac", "codex", false));
        assert_eq!(picked(&ask(json!({ "todo": "t1" }), json!({})).await), of("rt_linux", "codex", true));
        assert_eq!(picked(&ask(json!({ "todo": "t1" }), json!({ "prefer": "Mac" })).await), of("rt_mac", "claude", true));
        bot.set("rt_linux", |m| m.missing = vec!["codex", "claude"]);
        assert_eq!(picked(&ask(json!({ "todo": "t1" }), json!({ "targets": { "dev": "rt_linux" } })).await), of("rt_linux", "codex", false));
        let ready = ask(json!({ "todo": "t1" }), json!({})).await;
        assert_eq!(picked(&ready), of("rt_mac", "claude", true));
        let started = go(srv, "tok-bob", &ready["confirm_token"]).await;
        let done = srv.wait_as("tok-bob", started["result"]["run_id"].as_str().unwrap_or_else(|| panic!("{started}"))).await;
        assert_eq!((done["params"]["params"]["tool"].clone(), done["state"].clone()), (json!("claude"), json!("succeeded")), "{done}");
    });
}

#[test]
fn a_row_deleted_meanwhile_is_not_brought_back() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;
        let (st, ws) = (state.clone(), srv.ws.clone());
        bot.devices(move |step| {
            if step["request"]["cmd"].as_str().unwrap_or("").contains("codex") {
                st.with_ws(&ws, |w| {
                    let alice = aiworkspace_store::Caller::user("alice");
                    let epoch = w.epoch.clone();
                    let rev = w.read(&alice, "tasks", Some(&json!({ "kind": "table_record", "record_id": "t1" })))?["content"]["rev"].clone();
                    let gone = json!([{ "op": "table.delete_records", "source_id": "tasks", "records": [{ "record_id": "t1", "expect": { "rev": rev } }] }]);
                    let r = w.commit(&json!({ "protocol_version": "1.0", "workspace_id": ws, "epoch": epoch, "idempotency_key": "gone", "session_id": "s9", "operations": gone }), &alice, &Default::default());
                    assert_eq!(r["status"], "accepted", "{r}");
                    Ok(())
                })
                .unwrap();
            }
            healthy(step)
        });
        let done = run(srv, "tok-bob", "t1").await;
        srv.done(&done);
        assert_eq!(srv.records("tasks").await.iter().map(|r| r["record_id"].clone()).collect::<Vec<_>>(), [json!("t2")], "{done}");
        assert!(done["record"]["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w["code"] == json!("rows_gone"))), "{done}");
    });
}

#[test]
fn what_changed_after_the_confirmation_starts_nothing() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;

        let ready = prepare(srv, "tok-bob", "t1").await;
        bot.set("rt_linux", |m| m.online = false);
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "TARGET_UNAVAILABLE");
        let offline = prepare(srv, "tok-bob", "t1").await;
        assert_eq!((offline["problems"][0]["code"].clone(), offline["confirm_token"].clone()), (json!("TARGET_OFFLINE"), Value::Null), "{offline}");
        bot.set("rt_linux", |m| {
            m.online = true;
            m.missing = vec!["codex", "claude"];
        });
        let missing = prepare(srv, "tok-bob", "t1").await;
        assert_eq!((missing["problems"][0]["code"].clone(), missing["problems"][0]["tools"].clone()), (json!("TOOL_MISSING"), json!(["codex"])), "{missing}");
        bot.set("rt_linux", |m| m.missing = vec!["codex"]);
        let other = srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1", "tool": "claude" } })).await["result"].clone();
        assert_eq!(other["ready"], true, "{other}");
        bot.set("rt_linux", |m| m.missing = vec![]);

        let ready = prepare(srv, "tok-bob", "t1").await;
        let rev = srv.rpc("doc.read", json!({ "entity_id": "tasks", "selector": { "kind": "table_cell", "record_id": "t1", "field_id": "prompt" } })).await["content"]["rev"].clone();
        srv.commit(json!([{ "op": "table.set_values", "source_id": "tasks", "values": [{ "record_id": "t1", "field_id": "prompt", "value": "改过", "expect": { "rev": rev } }] }])).await;
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "CONFIRMATION_STALE");

        let ready = prepare(srv, "tok-bob", "t1").await;
        let v2 = publish(srv, &["rt_mac"], &[]).await;
        assert_eq!((v2["release"]["version"].clone(), v2["release"]["state"].clone()), (json!(2), json!("ready")));
        assert_eq!(prepare(srv, "tok-bob", "t1").await["release"]["version"], 1);
        assert_eq!(prepare(srv, "tok-alice", "t1").await["release"]["version"], 2);
        srv.rpc("macro.open", json!({ "release_id": v2["release"]["release_id"] })).await;
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "CONFIRMATION_STALE");

        bot.set("rt_mac", |m| m.executor = "nxe_2");
        assert_eq!(prepare(srv, "tok-bob", "t1").await["problems"][0]["code"], "TARGET_CHANGED");
        bot.set("rt_mac", |m| m.executor = "nxe_1");

        let ready = prepare(srv, "tok-bob", "t1").await;
        srv.rpc("macro.stop", json!({ "wish_id": "w" })).await;
        assert_eq!(sub(&go(srv, "tok-bob", &ready["confirm_token"]).await), "NOT_PUBLISHED");
        assert_eq!((runs(srv).await, bot.effects()), (0, 0));

        let v3 = publish(srv, &["rt_linux"], &["bob"]).await;
        assert_eq!(v3["outdated"], false, "{v3}");
        bot.refuse_start.store(true, Ordering::SeqCst);
        let failed = run(srv, "tok-bob", "t1").await;
        assert_eq!((failed["state"].clone(), failed["error"]["sub_code"].clone()), (json!("failed"), json!("NOT_DISPATCHED")), "{failed}");
        assert_eq!(bot.effects(), 0);
    });
}

#[test]
fn an_interrupted_run_asks_the_same_operations_again() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;
        let ops: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let seen = ops.clone();
        let dead = Arc::new(AtomicBool::new(true));
        let d = dead.clone();
        bot.devices(move |step| {
            let cmd = step["request"]["cmd"].as_str().unwrap_or("");
            seen.lock().unwrap().push((step["op_id"].as_str().unwrap().to_string(), step["kind"].as_str().unwrap_or("").to_string()));
            if cmd.contains("codex") && d.load(Ordering::SeqCst) {
                return None;
            }
            healthy(step)
        });
        let ready = prepare(srv, "tok-bob", "t1").await;
        let id = go(srv, "tok-bob", &ready["confirm_token"]).await["result"]["run_id"].as_str().unwrap().to_string();
        until("the third step", async || ops.lock().unwrap().len() == 3).await;

        let again = prepare(srv, "tok-bob", "t1").await;
        assert_eq!(again["running"]["run_id"], json!(id), "{again}");
        let same = go(srv, "tok-bob", &again["confirm_token"]).await["result"].clone();
        assert_eq!((same["run_id"].clone(), same["existing"].clone()), (json!(id), json!(true)), "{same}");

        dead.store(false, Ordering::SeqCst);
        state.with_ws(&srv.ws, |ws| {
            let mut exec = ws.wish_run(&aiworkspace_store::Caller::user("alice"), &id)?["detail"]["exec"].clone();
            exec["lease_until"] = json!("2020-01-01T00:00:00.000Z");
            ws.wish_run_set(&id, None, None, None, None, Some(&json!({ "exec": exec })))
        }).unwrap();
        aiworkspace_server::wish::macros::tick(&state).await;
        let done = srv.wait_as("tok-bob", &id).await;
        srv.done(&done);
        let ops = ops.lock().unwrap().clone();
        assert_eq!(ops.len(), 4, "only the unsettled step is asked again: {ops:?}");
        assert_eq!(ops[2], ops[3], "with the same operation: {ops:?}");
        assert_eq!(done["steps"].as_array().map(Vec::len), Some(3), "{done}");
        assert_eq!(cell(srv, "t1", "state").await, "完成");
        assert_eq!(runs(srv).await, 1);
    });
}

#[test]
fn queue_cancel_and_revoke() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;
        bot.hold.store(true, Ordering::SeqCst);
        let first = prepare(srv, "tok-bob", "t1").await;
        let first = go(srv, "tok-bob", &first["confirm_token"]).await["result"]["run_id"].as_str().unwrap().to_string();
        let second = prepare(srv, "tok-bob", "t2").await;
        let second = go(srv, "tok-bob", &second["confirm_token"]).await["result"].clone();
        let second_id = second["run_id"].as_str().unwrap().to_string();
        assert_eq!((second["state"].clone(), second["dispatch"]["status"].clone()), (json!("queued"), json!("waiting")), "{second}");
        until("the first dispatch", async || bot.held.lock().unwrap().len() == 1).await;

        let c = srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": second_id })).await["result"].clone();
        assert_eq!(c["state"], "cancelled", "{c}");

        let (run, claim) = bot.held.lock().unwrap().remove(0);
        assert_eq!(run, first);
        let claimed = srv.call_as("tok-bot", "proc.claim", json!({ "run_id": first, "claim_token": claim })).await["result"].clone();
        assert_eq!((claimed["stage"]["targets"]["dev"]["root"].clone(), claimed["stage"]["steps"].clone()), (json!("/srv/work"), json!([])), "{claimed}");
        let (rt, attempt) = (claimed["run_token"].as_str().unwrap().to_string(), claimed["attempt"].clone());
        let beat = || async { srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": first, "attempt": attempt })).await["result"].clone() };
        assert!(beat().await["cancel"].is_null());
        let mut device = claimed["stage"]["targets"]["dev"].clone();
        let step = |device: Value, action: &str, params: Value| {
            let action = action.to_string();
            let (rt, first, attempt) = (rt.clone(), first.clone(), attempt.clone());
            async move { srv.call_as(&rt, "proc.step", json!({ "run_id": first, "attempt": attempt, "phase": "begin", "kind": "exec", "target": "dev", "action": action, "params": params, "nth": 0, "device": device })).await }
        };
        assert!(!sub(&step(device.clone(), "status", json!({})).await).is_empty(), "the device names its store");
        device["store_id"] = json!("st_1");
        assert_eq!(sub(&step(device.clone(), "rm", json!({})).await), "ACTION_NOT_DECLARED");
        assert_eq!(sub(&step(device.clone(), "codex", json!({ "id": "a; rm -rf /" })).await), "PARAM_REFUSED");
        let mut wrong = device.clone();
        wrong["executor_id"] = json!("nxe_9");
        assert_eq!(sub(&step(wrong, "status", json!({})).await), "TARGET_CHANGED");
        let begun = step(device.clone(), "status", json!({})).await["result"].clone();
        assert_eq!((begun["state"].clone(), begun["request"]["cwd"].clone()), (json!("new"), json!("/srv/work/app")), "{begun}");
        assert_eq!(step(device.clone(), "status", json!({})).await["result"]["op_id"], begun["op_id"], "asked twice, one operation");
        let mut other_store = device.clone();
        other_store["store_id"] = json!("st_2");
        assert_eq!(step(other_store, "status", json!({})).await["result"]["state"], "unknown", "the ledger that knew the operation is gone");

        let c = srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": first })).await["result"].clone();
        assert_eq!((c["state"].clone(), c["cancelling"].clone()), (json!("running"), json!(true)), "{c}");
        assert_eq!(beat().await["cancel"], true);
        assert_eq!(sub(&step(device.clone(), "status", json!({})).await), "RUN_CANCELLED");
        srv.call_as(&rt, "proc.report", json!({ "run_id": first, "attempt": attempt, "cancelled": true })).await;
        let v = srv.rpc("proc.get", json!({ "run_id": first })).await;
        assert_eq!((v["state"].clone(), v["error"]["sub_code"].clone()), (json!("interrupted"), json!("OUTCOME_UNKNOWN")), "a step whose end is not known: {v}");
        let c = srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": first })).await["result"].clone();
        assert_eq!(c["state"], "cancelled", "abandoned: {c}");

        let third = prepare(srv, "tok-bob", "t2").await;
        let third = go(srv, "tok-bob", &third["confirm_token"]).await["result"]["run_id"].as_str().unwrap().to_string();
        until("the dispatch", async || bot.held.lock().unwrap().len() == 1).await;
        let (_, claim) = bot.held.lock().unwrap().remove(0);
        let claimed = srv.call_as("tok-bot", "proc.claim", json!({ "run_id": third, "claim_token": claim })).await["result"].clone();
        srv.rpc("acl.set", json!({ "changes": [{ "subject": "bob", "resource": "w", "allow": ["read"] }] })).await;
        let rt = claimed["run_token"].as_str().unwrap();
        let r = srv.call_as(rt, "proc.step", json!({ "run_id": third, "attempt": claimed["attempt"], "phase": "begin", "kind": "exec", "target": "dev", "action": "status", "params": {}, "nth": 0, "device": device })).await;
        assert!(!sub(&r).is_empty(), "{r}");
        let beat = srv.call_as(rt, "proc.heartbeat", json!({ "run_id": third, "attempt": claimed["attempt"] })).await["result"].clone();
        assert_eq!(beat["cancel"], true, "{beat}");
        srv.call_as(rt, "proc.report", json!({ "run_id": third, "attempt": claimed["attempt"], "cancelled": true })).await;
        let v = srv.rpc("proc.get", json!({ "run_id": third })).await;
        assert_eq!((v["state"].clone(), v["error"]["code"].clone()), (json!("cancelled"), json!("RUN_REVOKED")), "{v}");
        assert_eq!(bot.effects(), 0);

        srv.rpc("macro.open", json!({ "release_id": srv.rpc("macro.get", json!({ "wish_id": "w" })).await["release"]["release_id"], "subjects": ["bob"] })).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t2").await;
        srv.rpc("acl.set", json!({ "changes": [{ "subject": "bob", "resource": "w", "allow": [] }, { "subject": "bob", "resource": "/", "allow": [] }] })).await;
        assert!(!sub(&srv.call_as("tok-bob", "ws.get_info", json!({})).await).is_empty(), "bob is no member any more");
        let beat = srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await["result"].clone();
        assert_eq!(beat["cancel"], true, "{beat}");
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
    (claimed["run_token"].as_str().unwrap_or_else(|| panic!("{claimed}")).to_string(), claimed["attempt"].clone(), claimed["stage"].clone())
}

async fn begin(srv: &Srv, rt: &str, id: &str, attempt: &Value, stage: &Value) -> Value {
    let mut device = stage["targets"]["dev"].clone();
    device["store_id"] = json!("st_1");
    srv.call_as(rt, "proc.step", json!({ "run_id": id, "attempt": attempt, "phase": "begin", "kind": "exec", "target": "dev", "action": "status", "params": {}, "nth": 0, "device": device })).await
}

fn lapse(state: &Arc<aiworkspace_server::AppState>, ws: &str, id: &str) {
    state.with_ws(ws, |ws| {
        let mut exec = ws.wish_run(&aiworkspace_store::Caller::user("alice"), id)?["detail"]["exec"].clone();
        exec["lease_until"] = json!("2020-01-01T00:00:00.000Z");
        ws.wish_run_set(id, None, None, None, None, Some(&json!({ "exec": exec })))
    }).unwrap();
}

#[test]
fn whoever_started_a_run_does_not_speak_for_the_devices() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        let begun = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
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
                ("proc.step", p(json!({ "phase": "end", "key": begun["key"], "state": "done", "result": { "exit_code": 0 } }))),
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
            let r = srv.call_as("tok-alice", "proc.start", json!({ "program": "wish.xllm@1", "idempotency_key": key, "params": params })).await;
            assert!(r.to_string().contains("belongs to a run on devices"), "{key}: {r}");
        }
    });
}

#[test]
fn a_run_whose_service_restarted_goes_on_with_a_new_attempt() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        let mut device = stage["targets"]["dev"].clone();
        device["store_id"] = json!("st_1");
        let wrote = srv.call_as(&rt, "proc.step", json!({ "run_id": id, "attempt": attempt, "phase": "begin", "kind": "write", "target": "dev", "file": "prompt", "text": "实现登录", "nth": 0, "device": device })).await["result"].clone();
        srv.call_as(&rt, "proc.step", json!({ "run_id": id, "attempt": attempt, "phase": "end", "key": wrote["key"], "state": "done", "result": { "size": 12 } })).await;
        let begun = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
        state.wish.drop_hosted(&id);
        let beat = srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await;
        assert_eq!(sub(&beat), "RUN_REVOKED", "{beat}");
        aiworkspace_server::wish::macros::tick(&state).await;
        let (_, next, stage) = taken(&bot, &id).await;
        assert_eq!((next, stage["steps"][0]["op_id"].clone()), (json!(2), begun["op_id"].clone()), "{stage}");

        state.with_ws(&srv.ws, |ws| ws.wish_run_set(&id, Some("validating"), None, None, None, None)).unwrap();
        state.wish.drop_hosted(&id);
        state.wish.unregister(&id);
        bot.hold.store(false, Ordering::SeqCst);
        aiworkspace_server::wish::macros::tick(&state).await;
        let done = srv.wait_as("tok-bob", &id).await;
        srv.done(&done);
        assert_eq!(done["steps"].as_array().map(Vec::len), Some(3), "{done}");
    });
}

#[test]
fn cancelling_a_run_nobody_works_on_still_stops_its_command() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        let begun = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
        lapse(&state, &srv.ws, &id);
        assert_eq!(srv.call_as("tok-bob", "proc.get", json!({ "run_id": id })).await["result"]["state"], "interrupted");

        let c = srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": id })).await["result"].clone();
        assert_eq!((c["state"].clone(), c["cancelling"].clone()), (json!("queued"), json!(true)), "{c}");
        assert_eq!(prepare(srv, "tok-bob", "t1").await["running"]["run_id"], json!(id), "nobody starts a second one meanwhile");
        let (rt, attempt, stage) = taken(&bot, &id).await;
        assert_eq!((stage["cancel"].clone(), stage["steps"][0]["op_id"].clone(), stage["source"].clone()), (json!(true), begun["op_id"].clone(), Value::Null), "{stage}");
        assert_eq!(srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await["result"]["cancel"], true);
        assert_eq!(sub(&begin(srv, &rt, &id, &attempt, &stage).await), "RUN_CANCELLED");
        srv.call_as(&rt, "proc.step", json!({ "run_id": id, "attempt": attempt, "phase": "end", "key": begun["key"], "state": "done", "result": { "error": { "code": "RUN_CANCELLED", "detail": "stopped" } } })).await;
        srv.call_as(&rt, "proc.report", json!({ "run_id": id, "attempt": attempt, "cancelled": true })).await;
        assert_eq!(srv.rpc("proc.get", json!({ "run_id": id })).await["state"], "cancelled");

        let (id, rt, attempt, stage) = claimed_run(&bot, "t2").await;
        begin(srv, &rt, &id, &attempt, &stage).await;
        lapse(&state, &srv.ws, &id);
        srv.rpc("proc.get", json!({ "run_id": id })).await;
        srv.rpc("macro.stop", json!({ "wish_id": "w" })).await;
        let (rt, attempt, stage) = taken(&bot, &id).await;
        assert_eq!(stage["cancel"], true, "{stage}");
        srv.call_as(&rt, "proc.report", json!({ "run_id": id, "attempt": attempt, "cancelled": true })).await;
        let v = srv.rpc("proc.get", json!({ "run_id": id })).await;
        assert_eq!((v["state"].clone(), v["error"]["sub_code"].clone()), (json!("interrupted"), json!("OUTCOME_UNKNOWN")), "{v}");
        assert_eq!(srv.call_as("tok-bob", "proc.cancel", json!({ "run_id": id })).await["result"]["state"], "cancelled");
    });
}

#[test]
fn a_version_is_opened_only_to_named_people() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["rt_linux"], &["bob"]).await;
        let v2 = publish(srv, &["rt_mac"], &[]).await;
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
        publish(srv, &["rt_linux"], &["bob"]).await;
        let (st, ws) = (state.clone(), srv.ws.clone());
        bot.devices(move |step| {
            if step["request"]["cmd"].as_str().unwrap_or("").contains("codex") {
                st.with_ws(&ws, |w| {
                    let alice = aiworkspace_store::Caller::user("alice");
                    let epoch = w.epoch.clone();
                    let add = json!([{ "op": "table.insert_records", "source_id": "tasks", "records": [{ "record_id": "t9", "values": { "no": "t1-结果", "state": "别人写的" } }] }]);
                    let r = w.commit(&json!({ "protocol_version": "1.0", "workspace_id": ws, "epoch": epoch, "idempotency_key": "added", "session_id": "s9", "operations": add }), &alice, &Default::default());
                    assert_eq!(r["status"], "accepted", "{r}");
                    Ok(())
                })
                .unwrap();
            }
            healthy(step)
        });
        let ready = srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1", "prompt": "另建一行" }, "location": { "cell_id": "blk-w" } })).await["result"].clone();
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
        publish(srv, &["rt_linux"], &["bob"]).await;
        let (st, ws) = (state.clone(), srv.ws.clone());
        bot.devices(move |step| {
            if step["request"]["cmd"].as_str().unwrap_or("").contains("codex") {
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
        assert_eq!((cell(srv, "t1", "state").await, bot.effects(), bot.started.lock().unwrap().len()), (json!("完成"), 2, 1), "{v}");
    });
}

#[test]
fn a_trial_writes_nothing() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        let trial = json!({ "bindings": { "dev": [{ "runtime_id": "rt_linux", "root": "/srv/try" }] } });
        let bob = srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1" }, "trial": trial })).await;
        assert!(!sub(&bob).is_empty(), "{bob}");
        let ready = srv.rpc("macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t1" }, "trial": trial, "location": { "cell_id": "blk-w" } })).await;
        assert_eq!((ready["ready"].clone(), ready["release"]["state"].clone()), (json!(true), json!("trial")), "{ready}");
        let started = go(srv, "tok-alice", &ready["confirm_token"]).await["result"].clone();
        let done = srv.wait(started["run_id"].as_str().unwrap()).await;
        assert_eq!((done["state"].clone(), done["applied"].clone(), bot.effects()), (json!("succeeded"), Value::Null, 2), "{done}");
        assert!(done["trial_results"].as_array().is_some_and(|r| r.len() == 2), "{done}");
        srv.rpc("macro.prepare", json!({ "wish_id": "w", "params": { "todo": "t2" }, "trial": trial, "location": { "cell_id": "blk-w" } })).await;
        assert_eq!(srv.rpc("proc.get", json!({ "run_id": done["run_id"] })).await["trial_results"], done["trial_results"], "an earlier trial stays readable");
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
        publish(srv, &["rt_linux"], &["bob"]).await;
        let refused = srv.rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 600, "params": { "todo": "t1" } })).await;
        assert_eq!(sub(&refused), "NEEDS_PERSON", "{refused}");

        let mut m = manifest();
        m["confirm"] = json!(false);
        let payload = srv.wish_of("w").await;
        let mut program = payload["program"].clone();
        let put = srv.nfs.put("alice", "assets", "macro2.js", source(&m).into_bytes()).await;
        program["source"] = srv.rpc("asset.import_object", json!({ "bucket_id": put["bucket_id"], "key": put["key"], "media_type": "text/javascript" })).await["object_id"].clone();
        program["size"] = json!(source(&m).len());
        program["digest"] = json!(aiworkspace_core::wish::macro_digest(&source(&m), &m));
        program["manifest"] = m;
        let rev = srv.rpc("doc.read", json!({ "entity_id": "w" })).await["content"]["key_revs"]["program"].clone();
        srv.commit(json!([{ "op": "entity.set_keys", "entity_id": "w", "keys": [{ "key": "program", "value": program, "expect": { "rev": rev } }] }])).await;
        assert_eq!(srv.rpc("macro.get", json!({ "wish_id": "w" })).await["outdated"], true);
        assert_eq!(sub(&srv.rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 600, "params": { "todo": "t1" } })).await), "NEEDS_PERSON", "the published version decides");
        publish(srv, &["rt_linux"], &["bob"]).await;
        assert!(!sub(&srv.call_as("tok-bob", "macro.schedule", json!({ "wish_id": "w", "every_secs": 600, "params": { "todo": "t1" } })).await).is_empty());
        assert!(!sub(&srv.rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 1, "params": { "todo": "t1" } })).await).is_empty());
        assert_eq!(sub(&srv.rpc_raw("macro.schedule", json!({ "wish_id": "w", "every_secs": 600 })).await), "PARAM_REFUSED");
        let set = srv.rpc("macro.schedule", json!({ "wish_id": "w", "every_secs": 300, "params": { "todo": "t1" } })).await;
        assert_eq!(set["schedule"]["state"], "on", "{set}");

        aiworkspace_server::wish::macros::tick(&state).await;
        until("the scheduled run", async || cell(srv, "t1", "state").await == json!("完成")).await;
        for _ in 0..3 {
            aiworkspace_server::wish::macros::tick(&state).await;
        }
        until("its end", async || srv.rpc("proc.list", json!({ "wish_id": "w" })).await["runs"][0]["state"] == json!("succeeded")).await;
        assert_eq!((runs(srv).await, bot.effects()), (1, 2), "one run a window");
        let record = srv.records_of("w", "run").await;
        assert!(record[0]["delegation"]["scheduled"].is_number(), "{}", record[0]);

        publish(srv, &["rt_mac"], &["bob"]).await;
        let off = srv.rpc("macro.get", json!({ "wish_id": "w" })).await["schedule"].clone();
        assert_eq!((off["state"].clone(), off["reason"]["code"].clone()), (json!("off"), json!("REPUBLISHED")), "{off}");
    });
}
