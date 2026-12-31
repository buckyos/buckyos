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
  const got=await aiws.buckyos.command('system.info',{resource:'zone'})
  const page=await aiws.buckyos.command('bucket.ls',{resource:'builds',limit:2})
  if (got.token || !got.version || !page.items.length) throw Error('invalid or unfiltered response')
  aiws.result.rows('tasks','tasks',[{编号:prompt === '另建一行' ? `${todo}-结果` : todo, 状态:'完成',设备:'备用机'}], {key:['编号'],fields:['编号','状态','设备'],title:'任务'})
  aiws.result.text('report',got.version+' '+page.items[0].key,{title:'报告'})
}"#;

fn source(m: &Value) -> String {
    format!(
        "const params = {}\nconst commands = {}\nconst confirm = {}\n{BODY}",
        m["params"], m["commands"], m["confirm"]
    )
}

fn manifest() -> Value {
    let f = |id: &str, name: &str| json!({ "field_id": id, "name": name, "type": "text" });
    json!({
        "inputs": { "tasks": { "entity_id": "tasks", "type_id": "buckyos.table-source", "fields": [f("no", "编号"), f("title", "标题"), f("state", "状态"), f("prompt", "提示词"), json!({ "field_id": "device", "name": "设备", "type": "select" })] } },
        "results": { "tasks": { "type": "table_rows", "input": "tasks", "fields": [f("no", "编号"), f("state", "状态"), json!({ "field_id": "device", "name": "设备", "type": "select" })] }, "report": { "type": "richtext" } },
        "params": { "todo": { "type": "record", "input": "tasks", "show": ["标题", "状态"], "title": "任务" },
                    "prompt": { "type": "text", "from": "todo.提示词", "editable": true } },
        "commands": [{"id":"system.info","resource":"zone","version":1,"max_calls":1},{"id":"bucket.ls","resource":"builds","version":1,"max_calls":1}],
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
}

async fn krpc(State(bot): State<Arc<Bot>>, Path(_agent): Path<String>, axum::Json(req): axum::Json<Value>) -> Result<axum::Json<Value>, axum::http::StatusCode> {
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
                tokio::spawn(async move { execute(&b, &run, &claim).await });
            }
            Ok(json!({ "accepted": true }))
        }
        _ => Err("unknown method"),
    };
    Ok(axum::Json(match answer {
        Ok(v) => json!({ "result": v, "sys": [seq] }),
        Err(e) => json!({ "error": e, "sys": [seq] }),
    }))
}

async fn execute(bot: &Arc<Bot>, run: &str, claim: &str) {
    bot.started.lock().unwrap().push(run.to_string());
    let devices = bot.devices.lock().unwrap().clone();
    let b = bot.clone();
    let counted: Devices = Arc::new(move |step: &Value| {
        let r = devices(step);
        if step["request"]["id"].is_string() {
            b.effects.fetch_add(1, Ordering::SeqCst);
        }
        r
    });
    bot.srv().execute_on("tok-bot", run, claim, Some(counted)).await;
}

fn healthy(step: &Value) -> Option<Value> {
    Some(json!({"result":match step["request"]["id"].as_str().unwrap() {
        "system.info"=>json!({"version":"0.7.1","token":"private"}),
        "bucket.ls"=>json!({"items":[{"key":"releases/a"}]}),
        _=>panic!("unapproved step {step}")
    },"duration_ms":5}))
}

async fn start() -> (Arc<Bot>, Arc<aiworkspace_server::AppState>) {
    command_tools();
    let bot = Arc::new(Bot {
        srv: OnceLock::new(),
        devices: Mutex::new(Arc::new(healthy)),
        started: Mutex::default(),
        refuse_start: Mutex::default(),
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
                       "program": { "language": "js", "api_version": 4, "source": staged["object_id"], "digest": aiworkspace_core::wish::macro_digest(&source(&manifest()), &manifest()), "manifest": manifest(), "produces": ["tasks", "report"], "size": source(&manifest()).len() } } },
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
    json!([{"id":"system.info","resource":"zone","version":1,"max_calls":1,"binding":{},"agent":"bot.example","schedule":true},{"id":"bucket.ls","resource":"builds","version":1,"max_calls":1,"binding":{"target":"user/test/alice/demo/releases/"},"agent":"bot.example","schedule":true}])
}

async fn grant(srv: &Srv, list: Value) -> Value {
    let revision = srv.rpc("macro.commands", json!({})).await["revision"].clone();
    srv.rpc("macro.grant", json!({"revision":revision,"grants":list})).await
}

async fn publish(srv: &Srv, open_to: &[&str]) -> Value {
    grant(srv, grants()).await;
    srv.rpc("macro.publish", json!({"wish_id":"w","open":!open_to.is_empty(),"subjects":open_to})).await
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
fn owner_approves_only_catalog_operations() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        let settings = srv.rpc("macro.commands", json!({})).await;
        assert_eq!(settings["macros"][0]["draft"]["missing"].as_array().unwrap().len(), 2);
        assert!(!settings["catalog"].to_string().contains("executor.exec"));
        assert_eq!(sub(&srv.call_as("tok-alice", "macro.publish", json!({"wish_id":"w"})).await), "COMMAND_DENIED");
        for id in ["executor.exec", "obj.call", "agent.runtime", "aiws.macro", "bucket.get", "bucket.*", "new.module"] {
            let mut list = grants();
            list[0]["id"] = json!(id);
            let refused = srv.rpc_raw("macro.grant", json!({"revision":"0","grants":list})).await;
            assert!(!sub(&refused).is_empty(), "{refused}");
        }
        for who in ["tok-bob", "tok-bot", "tok-other"] {
            for method in ["macro.commands", "macro.grant", "macro.publish"] {
                let result = srv.call_as(who, method, json!({"wish_id":"w","revision":"0","grants":grants()})).await;
                assert!(!sub(&result).is_empty(), "{who} {result}");
            }
        }
        assert_eq!(bot.effects(), 0);
        assert!(bot.started.lock().unwrap().is_empty());
        let r = grant(srv, json!([grants()[0]])).await;
        assert_eq!(r["macros"][0]["draft"]["missing"][0]["id"], "bucket.ls");
        assert_eq!(sub(&srv.rpc_raw("macro.grant", json!({"revision":"0","grants":grants()})).await), "GRANTS_CHANGED");
        let r = publish(srv, &["bob"]).await;
        assert_eq!(r["release"]["version"], 1);
        assert_eq!(sub(&srv.call_as("tok-carol", "macro.prepare", json!({"wish_id":"w"})).await), "NOT_RUNNER");
        let ready = prepare(srv, "tok-bob", "t1").await;
        assert!(ready["commands"][1]["binding"].is_null());
        let first = go(srv, "tok-bob", &ready["confirm_token"]).await;
        let again = go(srv, "tok-bob", &ready["confirm_token"]).await;
        assert_eq!(first["result"]["run_id"], again["result"]["run_id"]);
        let id = first["result"]["run_id"].as_str().unwrap();
        let done = srv.wait_as("tok-bob", id).await;
        srv.done(&done);
        assert_eq!(cell(srv, "t1", "state").await, "完成");
        assert_eq!(bot.effects(), 2);
        assert_eq!(done["steps"][1]["action"], "bucket.ls");
        assert_eq!(done["steps"][0]["version"], 1);
        assert!(done["steps"][0]["op_id"].is_null());
        assert!(srv.rpc("proc.get", json!({"run_id":id})).await["steps"][0]["op_id"].is_string());
    });
}

#[test]
fn changing_grants_invalidates_confirmation_and_cannot_widen_a_release() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let r = prepare(srv, "tok-bob", "t1").await;
        let mut wide = grants();
        wide[0]["max_calls"] = json!(20);
        grant(srv, wide).await;
        assert_eq!(sub(&go(srv, "tok-bob", &r["confirm_token"]).await), "CONFIRMATION_STALE");
        assert_eq!(prepare(srv, "tok-bob", "t1").await["commands"][0]["max_calls"], 1);
        let mut moved = grants();
        moved[1]["binding"]["target"] = json!("user/test/alice/demo/other/");
        grant(srv, moved).await;
        assert_eq!(prepare(srv, "tok-bob", "t1").await["error"]["sub_code"], "GRANT_REVOKED");
        grant(srv, grants()).await;
        assert_eq!(prepare(srv, "tok-bob", "t1").await["error"]["sub_code"], "GRANT_REVOKED");
        assert_eq!((runs(srv).await, bot.effects()), (0, 0));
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
            if step["request"]["id"] == "bucket.ls" {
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

/// One entry, several devices: a `resource` parameter offers the aliases this release was approved for, and the run
/// keeps to the one chosen.
#[test]
fn a_run_uses_the_approved_resource_it_was_started_for() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        let mut m = manifest();
        m["params"]["where"] = json!({ "type": "resource", "command": "bucket.ls", "title": "去哪里找" });
        m["commands"].as_array_mut().unwrap().push(json!({"id":"bucket.ls","resource":"archive","version":1,"max_calls":1}));
        let read = srv.rpc("doc.read", json!({ "entity_id": "w" })).await["content"].clone();
        let mut program = read["payload"]["program"].clone();
        program["digest"] = json!(aiworkspace_core::wish::macro_digest(&source(&manifest()), &m));
        program["manifest"] = m;
        srv.commit(json!([{ "op": "entity.set_keys", "entity_id": "w", "keys": [{ "key": "program", "value": program, "expect": { "rev": read["key_revs"]["program"] } }] }])).await;
        let mut list = grants();
        let mut archive = list[1].clone();
        archive["resource"] = json!("archive");
        archive["binding"]["target"] = json!("user/test/alice/demo/archive/");
        // one of the two is enough to publish: the other is not offered; none is not
        let two: Vec<Value> = list.as_array().unwrap().iter().filter(|g| g["id"] != "bucket.ls").cloned().collect();
        grant(srv, json!(two)).await;
        assert_eq!(sub(&srv.call_as("tok-alice", "macro.publish", json!({"wish_id":"w","open":true,"subjects":["bob"]})).await), "COMMAND_DENIED");
        grant(srv, list.clone()).await;
        let r = srv.rpc("macro.publish", json!({"wish_id":"w","open":true,"subjects":["bob"]})).await;
        assert_eq!(r["release"]["params"].as_array().unwrap().iter().find(|p| p["name"] == "where").unwrap()["choices"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!(r["draft"]["missing"], json!([]), "{r}");
        list.as_array_mut().unwrap().push(archive);
        grant(srv, list.clone()).await;
        let r = srv.rpc("macro.publish", json!({"wish_id":"w","open":true,"subjects":["bob"]})).await;
        assert_eq!(r["release"]["params"].as_array().unwrap().iter().find(|p| p["name"] == "where").unwrap()["choices"].as_array().unwrap().len(), 2, "{r}");
        let ask = |params: Value| srv.call_as("tok-bob", "macro.prepare", json!({ "wish_id": "w", "params": params, "location": { "cell_id": "blk-w" } }));
        // nothing chosen, or something this release was not approved for: it does not start
        for (params, code) in [(json!({"todo":"t1"}), "PARAM_MISSING"), (json!({"todo":"t1","where":"elsewhere"}), "RESOURCE_UNAVAILABLE"), (json!({"todo":"t1","where":"zone"}), "RESOURCE_UNAVAILABLE")] {
            let asked = ask(params).await["result"].clone();
            assert_eq!((asked["ready"].as_bool(), asked["problems"][0]["code"].as_str(), asked["confirm_token"].is_null()), (Some(false), Some(code), true), "{asked}");
        }
        bot.hold.store(true, Ordering::SeqCst);
        let ready = ask(json!({"todo":"t1","where":"archive"})).await["result"].clone();
        let id = go(srv, "tok-bob", &ready["confirm_token"]).await["result"]["run_id"].as_str().unwrap_or_else(|| panic!("{ready}")).to_string();
        let (rt, attempt, _) = taken(&bot, &id).await;
        let step = |resource: &str| srv.call_as(&rt, "proc.step", json!({"run_id":id,"attempt":attempt,"phase":"begin","kind":"command","id":"bucket.ls","version":1,"resource":resource,"args":{},"nth":0}));
        assert_eq!(sub(&step("builds").await), "COMMAND_DENIED");
        assert_eq!(step("archive").await["result"]["grant"]["binding"]["target"], "user/test/alice/demo/archive/");
        // the alias bound elsewhere since: the release it was started from no longer holds
        list[2]["binding"]["target"] = json!("user/test/alice/demo/other/");
        grant(srv, list).await;
        assert_eq!(sub(&ask(json!({"todo":"t1","where":"archive"})).await), "GRANT_REVOKED");
    });
}

#[test]
fn only_validated_steps_may_reach_a_handler() {
    run_test(|| async {
        let (bot, _) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        let p = json!({"run_id":id,"attempt":attempt,"phase":"begin","kind":"command","id":"bucket.ls","version":1,"resource":"builds","args":{},"nth":0});
        for (k, v) in [
            ("kind", json!("exec")),
            ("id", json!("executor.exec")),
            ("id", json!("obj.call")),
            ("version", json!(2)),
            ("resource", Value::Null),
            ("resource", json!("other")),
            ("args", json!({"prefix":"releases-old/"})),
            ("args", json!({"target":"user/test/eve/demo/releases/"})),
            ("args", json!({"token":"x"})),
            ("args", json!({"endpoint":"http://localhost"})),
            ("args", json!({"cmd":"date"})),
            ("args", json!({"limit":101})),
        ] {
            let mut request = p.clone();
            request[k] = v;
            let refused = srv.call_as(&rt, "proc.step", request).await;
            assert!(matches!(sub(&refused), "COMMAND_DENIED" | "COMMAND_REFUSED" | "INVALID_OPERATION"), "{refused}");
        }
        assert_eq!(srv.rpc("proc.get", json!({"run_id":id})).await["steps"], json!([]));
        let first = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
        let replay = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
        assert_eq!(first["state"], "new", "{first}");
        assert_eq!(replay["op_id"], first["op_id"]);
        assert_eq!(replay["state"], "repeat");
        let mut more = p.clone();
        more["nth"] = json!(1);
        more["id"] = json!("system.info");
        more["resource"] = json!("zone");
        assert_eq!(sub(&srv.call_as(&rt, "proc.step", more).await), "COMMAND_CALLS_EXCEEDED");
        grant(srv, json!([])).await;
        assert_eq!(sub(&srv.call_as(&rt, "proc.step", p).await), "GRANT_REVOKED");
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

async fn begin(srv: &Srv, rt: &str, id: &str, attempt: &Value, stage: &Value) -> Value {
    assert!(stage["targets"].is_null());
    srv.call_as(
        rt,
        "proc.step",
        json!({"run_id":id,"attempt":attempt,"phase":"begin","kind":"command","id":"system.info","version":1,"resource":"zone","args":{},"nth":0}),
    )
    .await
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
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        let begun = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
        state.wish.drop_hosted(&id);
        let beat = srv.call_as(&rt, "proc.heartbeat", json!({ "run_id": id, "attempt": attempt })).await;
        assert_eq!(sub(&beat), "RUN_REVOKED", "{beat}");
        aiworkspace_server::wish::macros::tick(&state).await;
        let (rt, next, stage) = taken(&bot, &id).await;
        let replay = begin(srv, &rt, &id, &next, &stage).await["result"].clone();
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
fn a_finished_step_is_read_back_after_an_upgrade_changed_its_command() {
    run_test(|| async {
        let (bot, state) = start().await;
        let srv = bot.srv();
        let mut m = manifest();
        m["commands"] = json!([{"id":"external.run","resource":"dev","version":1,"max_calls":2}]);
        let code = source(&m);
        let put = srv.nfs.put("alice", "assets", "device.js", code.as_bytes().to_vec()).await;
        let asset = srv.rpc("asset.import_object", json!({"bucket_id":put["bucket_id"],"key":put["key"],"media_type":"text/javascript"})).await;
        let program = json!({"language":"js","api_version":4,"source":asset["object_id"],"digest":aiworkspace_core::wish::macro_digest(&code,&m),"manifest":m,"produces":["tasks","report"],"size":code.len()});
        let rev = srv.rpc("doc.read", json!({"entity_id":"w"})).await["content"]["key_revs"]["program"].clone();
        srv.commit(json!([{"op":"entity.set_keys","entity_id":"w","keys":[{"key":"program","value":program,"expect":{"rev":rev}}]}])).await;
        let binding = json!({"runtime_id":"rt_dev","executor_id":"dev","profile_id":"dev","account":"dev","root":"/work","cwd":".","program":"/bin/true","argv":[],"env":{},"timeout_ms":60000,"max_output_bytes":1024});
        grant(srv, json!([{"agent":"bot.example","id":"external.run","resource":"dev","version":1,"max_calls":2,"binding":binding}])).await;
        srv.rpc("macro.publish", json!({"wish_id":"w","open":true,"subjects":["bob"]})).await;
        let (id, rt, attempt, _) = claimed_run(&bot, "t1").await;
        let step = |phase: &str, nth: u32| json!({"run_id":id,"phase":phase,"kind":"command","id":"external.run","version":1,"resource":"dev","args":{},"nth":nth});
        let begin = |attempt: &Value, nth: u32| {
            let mut p = step("begin", nth);
            p["attempt"] = attempt.clone();
            p["store_id"] = json!("st");
            p
        };
        let begun = srv.call_as(&rt, "proc.step", begin(&attempt, 0)).await["result"].clone();
        assert_eq!(begun["state"], "new", "{begun}");
        let receipt = json!({"state":"exited","exit_code":0,"signal":null,"stdout":"paid for","stderr":"","stdout_truncated":false,"stderr_truncated":false,"truncated":false,"duration_ms":1,"store_id":"st","op_id":begun["op_id"]});
        let ended = srv.call_as(&rt, "proc.step", json!({"run_id":id,"attempt":attempt,"phase":"end","key":begun["key"],"state":"done","result":{"result":receipt,"duration_ms":1}})).await;
        assert_eq!(ended["result"]["state"], "done", "{ended}");

        let db = srv._dir.path().join("data/workspaces").join(&srv.ws).join("local.sqlite");
        let changed = std::process::Command::new(std::path::Path::new(&std::env::var("BUCKYOS_ROOT").unwrap()).join("libexec/buckyos-tool/runtime/deno"))
            .args(["eval", "import { DatabaseSync } from 'node:sqlite'; const db = new DatabaseSync(Deno.args[0]); if (db.prepare(`UPDATE macro_releases SET body_json = json_set(body_json, '$.grants[0].contract.max_calls', 1)`).run().changes !== 1) throw Error('no release')"])
            .arg(&db)
            .output()
            .unwrap();
        assert!(changed.status.success(), "{}", String::from_utf8_lossy(&changed.stderr));
        state.wish.drop_hosted(&id);
        assert_eq!(sub(&srv.call_as(&rt, "proc.heartbeat", json!({"run_id":id,"attempt":attempt})).await), "RUN_REVOKED");
        aiworkspace_server::wish::macros::tick(&state).await;
        let (rt, next, _) = taken(&bot, &id).await;
        let mut again = step("replay", 0);
        again["attempt"] = next.clone();
        let read = srv.call_as(&rt, "proc.step", again).await["result"].clone();
        assert_eq!((read["state"].clone(), read["result"]["result"]["stdout"].clone()), (json!("done"), json!("paid for")), "{read}");
        assert_eq!(sub(&srv.call_as(&rt, "proc.step", begin(&next, 1)).await), "COMMAND_DENIED");
        assert_eq!(srv.rpc("proc.get", json!({"run_id":id})).await["steps"].as_array().map(Vec::len), Some(1));
    });
}

#[test]
fn cancellation_wins_over_a_late_program_report_without_hiding_an_unsettled_command() {
    run_test(|| async {
        let (bot, _state) = start().await;
        let srv = bot.srv();
        publish(srv, &["bob"]).await;
        for (task, settled, finished) in [("t1", true, false), ("t1", true, true), ("t2", false, false)] {
            let (id, rt, attempt, stage) = claimed_run(&bot, task).await;
            let begun = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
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
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        let begun = begin(srv, &rt, &id, &attempt, &stage).await["result"].clone();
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
            if step["request"]["id"] == "bucket.ls" {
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
            if step["request"]["id"] == "bucket.ls" {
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
        let (id, rt, attempt, stage) = claimed_run(&bot, "t1").await;
        let ready = prepare(srv, "tok-bob", "t2").await;
        let queued = go(srv, "tok-bob", &ready["confirm_token"]).await;
        let second = queued["result"]["run_id"].as_str().unwrap();
        assert_eq!(queued["result"]["state"], "queued");
        assert_eq!(
            sub(&srv.call_as(&rt, "proc.tool", json!({"run_id":id,"attempt":attempt,"name":"llm_cache","args":{}})).await),
            "PERMISSION_DENIED"
        );
        grant(srv, json!([])).await;
        assert_eq!(sub(&begin(srv, &rt, &id, &attempt, &stage).await), "GRANT_REVOKED");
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
