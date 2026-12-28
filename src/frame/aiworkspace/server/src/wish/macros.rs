use super::exec::{self, Mode};
use super::{macro_can_write, s, WishRuntime, PROGRAM_XLLM};
use crate::{blocking, prepare_caller, AppState};
use aiworkspace_core::access::Cap;
use aiworkspace_core::freshness::pending_inputs;
use aiworkspace_core::model::JsonMap;
use aiworkspace_core::targets::{self, check_param, check_params, commands_of, enum_values, file_path, has_targets, redact, render_action, step_digest, system_of, target_oses, type_of, Site, MAX_CANDIDATES};
use aiworkspace_core::value::format_utc_ms;
use aiworkspace_core::wish::{macro_check, STAGE_RUN};
use aiworkspace_core::{Code, WsError, WsResult};
use aiworkspace_store::wish::releases::{frozen_payload, released_payload, Runner, StepRequest};
use aiworkspace_store::workspace::{random_id, Workspace};
use aiworkspace_store::Caller;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

const CONFIRM_TTL_MS: i64 = 10 * 60_000;
const PROBE_TIMEOUT_SECS: u64 = 60;
const START_TIMEOUT_SECS: u64 = 30;
const MAX_ATTEMPTS: u64 = 5;
const MAX_CONCURRENT: u64 = 8;
const UNCLAIMED_MS: i64 = 2 * 60_000;
const RECALL_MS: i64 = 10 * 60_000;
const FILE_STEPS: u64 = 100;
const MAX_FILE_TEXT_BYTES: usize = 1024 * 1024;
const OUTPUT_TAIL_CHARS: usize = 2000;

#[derive(Clone)]
pub struct Confirmed {
    principal: String,
    ws_id: String,
    wish_id: String,
    release_id: String,
    trial: bool,
    records: Vec<(String, String, String)>,
    run: Value,
    expires_ms: i64,
}

impl WishRuntime {
    fn confirm(&self, token: String, c: Confirmed, now_ms: i64) {
        let mut all = self.confirmations.lock().unwrap();
        all.retain(|_, c| c.expires_ms > now_ms);
        all.insert(token, c);
    }

    fn confirmed(&self, token: &str, now_ms: i64) -> Option<Confirmed> {
        self.confirmations.lock().unwrap().get(token).filter(|c| c.expires_ms > now_ms).cloned()
    }

    fn watch(&self, ws_id: &str) {
        if let Some(w) = self.watched.lock().unwrap().as_mut() {
            w.insert(ws_id.to_string());
        }
    }

    fn watched(&self, state: &Arc<AppState>) -> Vec<String> {
        if self.watched.lock().unwrap().is_none() {
            let found: BTreeSet<String> = state
                .svc
                .all_workspace_ids()
                .unwrap_or_default()
                .into_iter()
                .filter(|id| state.with_ws(id, |ws| Ok(!ws.released_wishes()?.is_empty() || !ws.delegated_runs()?.is_empty())).unwrap_or(false))
                .collect();
            self.watched.lock().unwrap().get_or_insert_with(BTreeSet::new).extend(found);
        }
        self.watched.lock().unwrap().iter().flatten().cloned().collect()
    }
}

fn unavailable(sub: &'static str, detail: impl Into<String>) -> WsError {
    WsError::sub(Code::DependencyUnavailable, sub, detail)
}

fn stale(detail: &str) -> WsError {
    WsError::sub(Code::DelegationStale, "CONFIRMATION_STALE", detail)
}

async fn with_ws<T: Send + 'static>(state: &Arc<AppState>, ws_id: &str, f: impl FnOnce(&mut Workspace) -> WsResult<T> + Send + 'static) -> WsResult<T> {
    let (st, id) = (state.clone(), ws_id.to_string());
    blocking(move || st.with_ws(&id, f)).await
}

async fn agent_call(state: &Arc<AppState>, agent_id: &str, method: &str, params: Value, timeout_secs: u64) -> WsResult<Value> {
    let base = state.limits.agent_gateway.clone().ok_or_else(|| unavailable("AGENT_UNAVAILABLE", "no Agent is reachable from this deployment"))?;
    let token = match buckyos_api::get_buckyos_api_runtime() {
        Ok(runtime) => Some(runtime.get_session_token().await),
        Err(_) => None,
    };
    kRPC::kRPC::new_with_timeout_secs(&format!("{base}/{agent_id}"), token, timeout_secs)
        .call(method, params)
        .await
        .map_err(|e| unavailable("AGENT_UNAVAILABLE", format!("{agent_id} did not answer {method}: {e}")))
}

async fn owners_agents(state: &Arc<AppState>, owner: &str) -> WsResult<Vec<(String, String)>> {
    state.auth.agents_of(owner).await.map_err(|e| unavailable("AGENT_UNAVAILABLE", format!("the owner's Agents could not be read: {e}")))
}

async fn owners_agent(state: &Arc<AppState>, owner: &str, asked: Option<&str>) -> WsResult<(String, String)> {
    let mine = owners_agents(state, owner).await?;
    match asked.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => mine.into_iter().find(|(id, did)| id == a || did == a).ok_or_else(|| WsError::denied(format!("{a} is not an Agent of this workspace's owner"))),
        None if mine.len() == 1 => Ok(mine.into_iter().next().unwrap()),
        None if mine.is_empty() => Err(unavailable("AGENT_UNAVAILABLE", "the workspace's owner has no Agent to run macros with")),
        None => Err(WsError::invalid_op("the owner has several Agents: name the one that runs this macro (agent)").with_data(json!({ "agents": mine.iter().map(|(id, did)| json!({ "agent_id": id, "did": did })).collect::<Vec<_>>() }))),
    }
}

async fn probe(state: &Arc<AppState>, agent_id: &str, wanted: Vec<Value>, refresh: bool) -> WsResult<Vec<Value>> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let answer = agent_call(state, agent_id, "macro.targets", json!({ "targets": wanted, "refresh": refresh }), PROBE_TIMEOUT_SECS).await?;
    Ok(answer["targets"].as_array().cloned().unwrap_or_default())
}

pub fn is_delegated(run: &Value) -> bool {
    run["detail"]["exec"]["mode"] == json!(Mode::Delegated.as_str())
}

pub async fn executor_caller(state: &Arc<AppState>, ws_id: &str, agent_did: &str) -> Caller {
    let mut c = state.auth.caller_for(agent_did).await;
    prepare_caller(state, &mut c, "proc.delegate", Some(ws_id)).await;
    c
}

fn contract(manifest: &Value) -> Value {
    let params: Vec<Value> = manifest["params"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, spec)| {
            let mut p = spec.as_object().cloned().unwrap_or_default();
            p.insert("name".into(), json!(name));
            p.insert("type".into(), json!(type_of(spec)));
            Value::Object(p)
        })
        .collect();
    let targets: Vec<Value> = manifest["targets"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(alias, t)| {
            let (commands, required) = commands_of(manifest, alias);
            let actions: Vec<Value> = t["actions"].as_object().into_iter().flatten()
                .map(|(n, a)| json!({ "action": n, "title": a["title"], "argv": a["argv"], "timeout_secs": a["timeout_secs"], "max_calls": targets::max_calls(t, n) })).collect();
            json!({ "alias": alias, "title": t["title"], "os": target_oses(t), "commands": commands, "required": required, "actions": actions })
        })
        .collect();
    json!({ "params": params, "targets": targets, "confirm": manifest["confirm"] == json!(true), "exclusive": manifest["exclusive"] })
}

fn manifest_of(payload: &JsonMap) -> &Value {
    payload.get("program").map(|p| &p["manifest"]).unwrap_or(&Value::Null)
}

fn release_view(release: &Value, owner: bool) -> Value {
    let body = &release["body"];
    let mut contract = contract(&body["payload"]["program"]["manifest"]);
    for t in contract["targets"].as_array_mut().into_iter().flatten() {
        let bound = body["bindings"][t["alias"].as_str().unwrap_or("")].as_array().cloned().unwrap_or_default();
        t["candidates"] = json!(bound
            .into_iter()
            .map(|b| if owner { b } else { json!({ "runtime_id": b["runtime_id"], "name": b["name"], "os": b["os"], "arch": b["arch"] }) })
            .collect::<Vec<_>>());
    }
    let mut v = json!({ "release_id": release["release_id"], "version": release["version"], "state": release["state"], "created_by": release["created_by"], "created_at": release["created_at"],
                        "opened_at": release["opened_at"], "agent_id": body["agent"]["agent_id"], "limits": body["limits"] });
    for (k, x) in contract.as_object().into_iter().flatten() {
        v[k] = x.clone();
    }
    v
}

fn macro_view(ws: &Workspace, caller: &Caller, wish_id: &str) -> WsResult<Value> {
    let read = ws.read(caller, wish_id, None)?;
    if read["type_id"] != json!("buckyos.wish") {
        return Err(WsError::invalid_op(format!("{wish_id} is not a wish")));
    }
    let payload = read["content"]["payload"].as_object().cloned().unwrap_or_default();
    let manifest = manifest_of(&payload);
    let runner = ws.macro_runner(caller, wish_id)?;
    let owner = runner == Some(Runner::Owner);
    let latest = ws.active_release(wish_id, Runner::Owner)?;
    let mine = match runner {
        Some(r) => ws.active_release(wish_id, r)?,
        None => ws.active_release(wish_id, Runner::Member)?,
    };
    let manage = owner || ws.require_on(caller, Some(wish_id), Cap::Manage).is_ok();
    let mut v = json!({
        "ok": true, "wish_id": wish_id, "title": payload.get("title"), "declared": has_targets(manifest), "manage": manage,
        "runner": match runner { Some(Runner::Owner) => Some("owner"), Some(Runner::Member) => Some("member"), None => None },
        "release": mine.as_ref().map(|r| release_view(r, owner)),
        "outdated": latest.as_ref().is_some_and(|r| r["body"]["payload"].as_object() != Some(&frozen_payload(&payload))),
    });
    if owner {
        v["draft"] = if has_targets(manifest) { contract(manifest) } else { Value::Null };
        v["draft_digest"] = payload.get("program").map(|p| p["digest"].clone()).unwrap_or(Value::Null);
        v["schedule"] = ws.schedule(wish_id)?.unwrap_or(Value::Null);
        v["runners"] = json!(runners(ws, wish_id)?);
        v["versions"] = json!(ws.releases(wish_id)?.iter().take(20).map(|r| json!({ "release_id": r["release_id"], "version": r["version"], "state": r["state"], "created_at": r["created_at"], "opened_at": r["opened_at"], "ended_at": r["ended_at"] })).collect::<Vec<_>>());
    }
    Ok(v)
}

pub async fn handle(state: &Arc<AppState>, method: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let ws_id = s(p, "workspace_id")?.to_string();
    let (c, wish) = (caller.clone(), p.get("wish_id").and_then(Value::as_str).map(str::to_string));
    let wish_id = || wish.clone().ok_or_else(|| WsError::invalid_op("wish_id required"));
    match method {
        "macro.list" => with_ws(state, &ws_id, move |ws| Ok(json!({ "ok": true, "macros": ws.macro_wishes(&c)?.iter().map(|e| macro_view(ws, &c, &e.entity_id)).collect::<WsResult<Vec<_>>>()? }))).await,
        "macro.get" => {
            let w = wish_id()?;
            with_ws(state, &ws_id, move |ws| macro_view(ws, &c, &w)).await
        }
        "macro.devices" => devices(state, &ws_id, p, caller).await,
        "macro.targets" => candidates(state, &ws_id, &wish_id()?, p, caller).await,
        "macro.publish" => publish(state, &ws_id, &wish_id()?, p, caller).await,
        "macro.open" => {
            let (id, subjects) = (s(p, "release_id")?.to_string(), p.get("subjects").cloned());
            let w = with_ws(state, &ws_id, move |ws| open(ws, &c, &id, subjects.as_ref())).await?;
            let c = caller.clone();
            with_ws(state, &ws_id, move |ws| macro_view(ws, &c, &w)).await
        }
        "macro.stop" => {
            let w = wish_id()?;
            with_ws(state, &ws_id, move |ws| {
                let stopped = ws.release_stop(&c, &w)?;
                for run in ws.delegated_runs()?.iter().filter(|r| r["params"]["wish_id"] == json!(w) && waits(r)) {
                    revoke(ws, run, &WsError::sub(Code::RunRevoked, "RELEASE_REVOKED", "the owner stopped this macro"))?;
                }
                Ok(json!({ "ok": true, "stopped": stopped }))
            })
            .await
            .inspect(|_| after(state, &ws_id, wish.as_deref().unwrap_or("")))
        }
        "macro.schedule" => schedule(state, &ws_id, &wish_id()?, p, caller).await,
        "macro.prepare" => prepare(state, &ws_id, &wish_id()?, p, caller).await,
        _ => Err(WsError::invalid_op(crate::UNKNOWN_METHOD)),
    }
}

async fn devices(state: &Arc<AppState>, ws_id: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let c = caller.clone();
    with_ws(state, ws_id, move |ws| ws.require_macro_owner(&c)).await?;
    let agents = owners_agents(state, &caller.principal).await?;
    let listed: Vec<Value> = agents.iter().map(|(id, did)| json!({ "agent_id": id, "did": did })).collect();
    let asked = p.get("agent").and_then(Value::as_str);
    if asked.is_none() && agents.len() != 1 {
        return Ok(json!({ "ok": true, "agents": listed, "agent_id": Value::Null, "devices": [] }));
    }
    let (agent_id, _) = owners_agent(state, &caller.principal, asked).await?;
    let answer = agent_call(state, &agent_id, "macro.targets", json!({ "commands": p["commands"], "refresh": p["refresh"] == json!(true) }), PROBE_TIMEOUT_SECS).await?;
    Ok(json!({ "ok": true, "agents": listed, "agent_id": agent_id, "devices": answer["targets"] }))
}

fn wanted(manifest: &Value, alias: &str, bindings: &Value, only: Option<&str>) -> Vec<Value> {
    let (commands, _) = commands_of(manifest, alias);
    bindings[alias]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| only.is_none_or(|o| b["runtime_id"] == json!(o)))
        .map(|b| json!({ "alias": alias, "runtime_id": b["runtime_id"], "profile_id": b["profile_id"], "root": b["root"], "commands": commands }))
        .collect()
}

fn device_view(binding: &Value, probed: Option<&Value>, required: &[String]) -> Value {
    let null = Value::Null;
    let d = probed.unwrap_or(&null);
    let same = d["profile_id"].is_null() || d["profile_id"] == binding["profile_id"] && d["executor_id"] == binding["executor_id"] && d["node_did"] == binding["node_did"];
    let missing: Vec<&String> = required.iter().filter(|c| d["tools"][c.as_str()]["present"] == json!(false)).collect();
    let error = match (d["error"].is_object(), same, d["online"] == json!(true), missing.is_empty()) {
        (true, ..) => d["error"].clone(),
        (_, false, ..) => json!({ "code": "TARGET_CHANGED", "detail": "the device was connected again under another identity: the owner must bind it again" }),
        (_, _, false, _) => json!({ "code": "TARGET_OFFLINE", "detail": "the device is offline" }),
        (_, _, _, false) => json!({ "code": "TOOL_MISSING", "detail": format!("missing on the device: {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")), "tools": missing }),
        _ => Value::Null,
    };
    json!({ "runtime_id": binding["runtime_id"], "name": binding["name"], "os": binding["os"], "arch": binding["arch"], "online": d["online"] == json!(true), "exec": d["exec"] == json!(true),
            "tools": d["tools"], "checked_at": d["checked_at"], "usable": error.is_null() && d["exec"] == json!(true), "error": error })
}

async fn candidates(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let (c, w) = (caller.clone(), wish_id.to_string());
    let release = with_ws(state, ws_id, move |ws| runnable(ws, &c, &w)).await?;
    let body = &release["body"];
    let manifest = &body["payload"]["program"]["manifest"];
    let aliases: Vec<&String> = manifest["targets"].as_object().into_iter().flatten().map(|(a, _)| a).collect();
    let list = aliases.iter().flat_map(|a| wanted(manifest, a, &body["bindings"], None)).collect();
    let probed = probe(state, body["agent"]["agent_id"].as_str().unwrap_or(""), list, p["refresh"] == json!(true)).await?;
    let targets: Vec<Value> = aliases
        .iter()
        .map(|a| {
            let (_, required) = commands_of(manifest, a);
            let devices: Vec<Value> = body["bindings"][a.as_str()].as_array().into_iter().flatten()
                .map(|b| device_view(b, probed.iter().find(|d| d["alias"] == json!(a) && d["runtime_id"] == b["runtime_id"]), &required)).collect();
            json!({ "alias": a, "title": manifest["targets"][a.as_str()]["title"], "devices": devices })
        })
        .collect();
    Ok(json!({ "ok": true, "wish_id": wish_id, "release_id": release["release_id"], "version": release["version"], "targets": targets }))
}

fn runnable(ws: &Workspace, caller: &Caller, wish_id: &str) -> WsResult<Value> {
    ws.read(caller, wish_id, None)?;
    let runner = ws.macro_runner(caller, wish_id)?.ok_or_else(|| WsError::sub(Code::PermissionDenied, "NOT_RUNNER", "the owner has not let you run this macro: ask for the run permission on it"))?;
    ws.active_release(wish_id, runner)?.ok_or_else(|| WsError::sub(Code::InvalidOperation, "NOT_PUBLISHED", match runner {
        Runner::Owner => "publish this macro and bind its devices first",
        Runner::Member => "the owner has not opened this macro yet",
    }))
}

async fn release_body(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let (c, w, reviewed) = (caller.clone(), wish_id.to_string(), p.get("draft_digest").cloned());
    let (payload, source) = with_ws(state, ws_id, move |ws| {
        ws.require_macro_owner(&c)?;
        let payload = ws.read(&c, &w, None)?["content"]["payload"].as_object().cloned().unwrap_or_default();
        let program = payload.get("program").cloned().unwrap_or(Value::Null);
        if !has_targets(&program["manifest"]) {
            return Err(WsError::sub(Code::InvalidOperation, "NEEDS_CODING", "this wish has no macro that runs on devices: code it first"));
        }
        if reviewed.is_some_and(|d| !d.is_null() && d != program["digest"]) {
            return Err(stale("the macro changed after you looked at it: review it again"));
        }
        let reasons = ws.read_ctx(|ctx| {
            super::ready(ctx, &payload, aiworkspace_core::wish::STAGE_CODE)?;
            macro_check(ctx, &payload)
        })?;
        refuse_unfit(reasons)?;
        let source = ws.asset_text(program["source"].as_str().unwrap_or(""))?;
        Ok((frozen_payload(&payload), source))
    })
    .await?;
    let manifest = manifest_of(&payload).clone();
    let (agent_id, did) = owners_agent(state, &caller.principal, p.get("agent").and_then(Value::as_str)).await?;
    let asked = p.get("bindings").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut wanted = Vec::new();
    for (alias, t) in manifest["targets"].as_object().into_iter().flatten() {
        let list = asked.get(alias).and_then(Value::as_array).cloned().unwrap_or_default();
        if list.is_empty() || list.len() > MAX_CANDIDATES {
            return Err(WsError::invalid_op(format!("bind {alias} to 1–{MAX_CANDIDATES} devices")).with_data(json!({ "target": alias })));
        }
        let mut seen = BTreeSet::new();
        for b in list {
            let id = b["runtime_id"].as_str().filter(|id| seen.insert(id.to_string())).ok_or_else(|| WsError::invalid_op(format!("bindings.{alias}: each device once, by runtime_id")))?;
            let (commands, _) = commands_of(&manifest, alias);
            wanted.push(json!({ "alias": alias, "runtime_id": id, "root": b["root"], "commands": commands, "os": target_oses(t) }));
        }
    }
    if let Some(k) = asked.keys().find(|k| manifest["targets"].get(k.as_str()).is_none()) {
        return Err(WsError::invalid_op(format!("the macro declares no target {k}")));
    }
    let probed = probe(state, &agent_id, wanted.clone(), true).await?;
    let confirmed: BTreeSet<&str> = p["confirm_buckyos"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut bindings: Map<String, Value> = Map::new();
    for w in &wanted {
        let (alias, id) = (w["alias"].as_str().unwrap_or(""), w["runtime_id"].as_str().unwrap_or(""));
        let d = probed.iter().find(|d| d["alias"] == json!(alias) && d["runtime_id"] == json!(id)).ok_or_else(|| unavailable("TARGET_UNAVAILABLE", format!("device {id} was not found")))?;
        let refuse = |code: &'static str, m: String| WsError::sub(Code::DependencyUnavailable, code, m).with_data(json!({ "target": alias, "runtime_id": id, "error": d["error"] }));
        if d["online"] != json!(true) || d["error"].is_object() {
            return Err(refuse("TARGET_UNAVAILABLE", format!("{} cannot be bound: {}", d["name"].as_str().unwrap_or(id), d["error"]["detail"].as_str().unwrap_or("it is offline"))));
        }
        if !w["os"].as_array().into_iter().flatten().any(|o| *o == d["os"]) {
            return Err(WsError::invalid_op(format!("{} runs {}, which {alias} does not support", d["name"].as_str().unwrap_or(id), d["os"].as_str().unwrap_or("?"))).with_data(json!({ "target": alias, "runtime_id": id })));
        }
        if d["hosts_buckyos"] == json!(true) && !confirmed.contains(id) {
            return Err(WsError::sub(Code::InvalidOperation, "CONFIRM_BUCKYOS_HOST", format!("{} also runs BuckyOS: a macro there runs as {} and may read this Zone's files and keys; confirm it separately (confirm_buckyos)", d["name"].as_str().unwrap_or(id), d["account"].as_str().unwrap_or("its account")))
                .with_data(json!({ "target": alias, "runtime_id": id, "account": d["account"] })));
        }
        let bound = json!({ "runtime_id": id, "name": d["name"], "os": d["os"], "arch": d["arch"], "profile_id": d["profile_id"], "executor_id": d["executor_id"], "node_did": d["node_did"],
                            "root": d["root"], "account": d["account"], "hosts_buckyos": d["hosts_buckyos"] == json!(true) });
        bindings.entry(alias.to_string()).or_insert_with(|| json!([])).as_array_mut().unwrap().push(bound);
    }
    let max = p["limits"]["max_concurrent"].as_u64().unwrap_or(1).clamp(1, MAX_CONCURRENT);
    Ok(json!({ "payload": payload, "source": source, "agent": { "agent_id": agent_id, "did": did }, "bindings": bindings, "limits": { "max_concurrent": max } }))
}

async fn writable(state: &Arc<AppState>, ws_id: &str, wish_id: &str, body: &Value) -> WsResult<()> {
    let agent = executor_caller(state, ws_id, body["agent"]["did"].as_str().unwrap_or("")).await;
    let (w, frozen) = (wish_id.to_string(), body["payload"].as_object().cloned().unwrap_or_default());
    with_ws(state, ws_id, move |ws| {
        let live = ws.read(&agent, &w, None)?["content"]["payload"].as_object().cloned().unwrap_or_default();
        let identity = ws.macro_access(&agent, &w)?;
        let binding = ws.macro_binding(&w)?;
        let payload = released_payload(&live, &frozen);
        ws.read_ctx(|ctx| macro_can_write(ctx, &identity, &w, &payload, binding.as_ref().map(|(g, _)| g.as_str())))
    })
    .await
}

async fn publish(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let body = release_body(state, ws_id, wish_id, p, caller).await?;
    writable(state, ws_id, wish_id, &body).await?;
    let (c, w) = (caller.clone(), wish_id.to_string());
    let (open_now, subjects) = (p["open"] == json!(true), p.get("subjects").cloned());
    let v = with_ws(state, ws_id, move |ws| {
        let release = ws.release_create(&c, &w, &body, false)?;
        if open_now {
            open(ws, &c, release["release_id"].as_str().unwrap_or(""), subjects.as_ref())?;
        }
        macro_view(ws, &c, &w)
    })
    .await?;
    state.wish.watch(ws_id);
    Ok(v)
}

fn runners(ws: &Workspace, wish_id: &str) -> WsResult<Vec<String>> {
    Ok(ws.acl_data()?.entries.iter().filter(|e| e.scope == wish_id && e.allow.has(Cap::Run)).map(|e| e.subject.clone()).collect())
}

fn open(ws: &mut Workspace, caller: &Caller, release_id: &str, subjects: Option<&Value>) -> WsResult<String> {
    ws.require_macro_owner(caller)?;
    let release = ws.release(release_id)?;
    let wish_id = release["wish_id"].as_str().unwrap_or("").to_string();
    let Some(subjects) = subjects.and_then(Value::as_array).filter(|_| matches!(release["state"].as_str(), Some("ready" | "open"))) else {
        ws.release_open(caller, release_id)?;
        return Ok(wish_id);
    };
    let list: BTreeSet<String> = subjects.iter().filter_map(Value::as_str).map(str::to_string).collect();
    if list.iter().any(|x| matches!(x.as_str(), "@all" | "@guest" | "@creator" | "@owner" | "*")) {
        return Err(WsError::invalid_op("name the people or groups that may run this macro: it cannot be opened to everyone"));
    }
    let before: BTreeSet<String> = runners(ws, &wish_id)?.into_iter().collect();
    let data = ws.acl_data()?;
    let changes: Vec<Value> = list
        .symmetric_difference(&before)
        .map(|subject| {
            let old = data.entries.iter().find(|e| e.scope == wish_id && e.subject == *subject);
            let mut allow: BTreeSet<&str> = old.map(|o| o.allow.names().into_iter().collect()).unwrap_or_default();
            if list.contains(subject) {
                allow.extend(["read", "run"]);
            } else {
                allow.remove("run");
            }
            let deny: Vec<&str> = old.map(|o| o.deny.names().into_iter().filter(|c| !allow.contains(c)).collect()).unwrap_or_default();
            json!({ "subject": subject, "resource": wish_id, "allow": allow, "deny": deny })
        })
        .collect();
    if !changes.is_empty() {
        ws.acl_set(caller, &json!(changes))?;
    }
    ws.release_open(caller, release_id)?;
    Ok(wish_id)
}

async fn schedule(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let every = p.get("every_secs").and_then(Value::as_u64);
    let mut params = Value::Null;
    if every.is_some() {
        let ready = resolve(state, ws_id, wish_id, p, caller, true).await?;
        if let Some(problem) = ready.problems.first() {
            return Err(WsError::sub(Code::InvalidOperation, "PARAM_REFUSED", problem["detail"].as_str().unwrap_or("the parameters are not complete").to_string()).with_data(problem.clone()));
        }
        params = json!({ "params": ready.params, "targets": ready.targets, "timezone": p["timezone"] });
    }
    let (c, w) = (caller.clone(), wish_id.to_string());
    let v = with_ws(state, ws_id, move |ws| {
        let schedule = ws.schedule_set(&c, &w, every.map(|e| (e, &params)))?;
        Ok(json!({ "ok": true, "wish_id": w, "schedule": schedule }))
    })
    .await?;
    state.wish.watch(ws_id);
    Ok(v)
}

struct Resolved {
    release: Value,
    params: Map<String, Value>,
    targets: Map<String, Value>,
    devices: Vec<Value>,
    shown: Vec<Value>,
    records: Vec<(String, String, String)>,
    problems: Vec<Value>,
}

async fn resolve(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller, live: bool) -> WsResult<Resolved> {
    let trial = p.get("trial").filter(|t| t.is_object());
    let release = match trial {
        Some(t) => {
            let body = release_body(state, ws_id, wish_id, t, caller).await?;
            let (c, w) = (caller.clone(), wish_id.to_string());
            with_ws(state, ws_id, move |ws| ws.release_create(&c, &w, &body, true)).await?
        }
        None => {
            let (c, w) = (caller.clone(), wish_id.to_string());
            with_ws(state, ws_id, move |ws| runnable(ws, &c, &w)).await?
        }
    };
    let body = &release["body"];
    let manifest = body["payload"]["program"]["manifest"].clone();
    let given = p.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
    let named: BTreeSet<String> = given.iter().filter(|(_, v)| !v.is_null()).map(|(k, _)| k.clone()).collect();
    let (c, m, w, frozen) = (caller.clone(), manifest.clone(), wish_id.to_string(), body["payload"].as_object().cloned().unwrap_or_default());
    let (mut params, mut shown, records, mut problems) = with_ws(state, ws_id, move |ws| {
        let current = released_payload(ws.read(&c, &w, None)?["content"]["payload"].as_object().unwrap_or(&JsonMap::new()), &frozen);
        ws.read_ctx(|ctx| released_ready(ctx, &current))?;
        parameters(ws, &c, &m, &given)
    })
    .await?;
    let chosen = p.get("targets").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut bindings = body["bindings"].clone();
    for (alias, list) in bindings.as_object_mut().into_iter().flatten() {
        if let (Some(os), Some(list)) = (system_of(&manifest, alias, &params), list.as_array_mut()) {
            list.retain(|b| b["os"] == json!(os));
        }
    }
    let mut wants = Vec::new();
    for (alias, _) in manifest["targets"].as_object().into_iter().flatten() {
        let asked = chosen.get(alias).and_then(Value::as_str);
        let list = wanted(&manifest, alias, &bindings, asked);
        if asked.is_some() && list.is_empty() {
            return Err(WsError::sub(Code::PermissionDenied, "TARGET_NOT_ALLOWED", format!("{} is not one of the devices this run of {alias} may use", asked.unwrap_or(""))).with_data(json!({ "target": alias })));
        }
        wants.extend(list);
    }
    let probed = probe(state, body["agent"]["agent_id"].as_str().unwrap_or(""), wants, live).await?;
    let prefer: Vec<&str> = p.get("prefer").and_then(Value::as_str).unwrap_or("").split([',', '，', '、']).map(str::trim).filter(|s| !s.is_empty()).collect();
    let mut targets = Map::new();
    let mut devices = Vec::new();
    for (alias, t) in manifest["targets"].as_object().into_iter().flatten() {
        let (_, required) = commands_of(&manifest, alias);
        let programs: Vec<(&String, &Value)> = manifest["params"].as_object().into_iter().flatten().filter(|(_, s)| type_of(s) == "command" && s["target"] == json!(alias)).collect();
        let asked = chosen.get(alias).and_then(Value::as_str);
        let mut views: Vec<(Value, Vec<(String, String)>)> = bindings[alias.as_str()].as_array().into_iter().flatten().filter(|b| asked.is_none_or(|a| b["runtime_id"] == json!(a)))
            .map(|b| {
                let d = probed.iter().find(|d| d["alias"] == json!(alias) && d["runtime_id"] == b["runtime_id"]);
                let absent = |c: &str| d.is_some_and(|d| d["tools"][c]["present"] == json!(false));
                let (mut required, mut instead) = (required.clone(), Vec::new());
                for (name, spec) in &programs {
                    let Some(value) = params.get(*name).and_then(Value::as_str) else { continue };
                    let program = if absent(value) && !named.contains(*name) { enum_values(spec).into_iter().find(|c| !absent(c)).unwrap_or(value) } else { value };
                    if program != value {
                        instead.push((name.to_string(), program.to_string()));
                    }
                    required.push(program.to_string());
                }
                (device_view(b, d, &required), instead)
            })
            .collect();
        views.sort_by_key(|(d, instead)| (prefer.iter().position(|p| d["name"] == json!(p) || d["runtime_id"] == json!(p)).unwrap_or(prefer.len()), instead.len()));
        let Some((pick, instead)) = views.iter().find(|(d, _)| d["usable"] == json!(true)).or(views.first()).cloned() else {
            problems.push(match system_of(&manifest, alias, &params) {
                Some(os) => json!({ "target": alias, "code": "SYSTEM_NOT_BOUND", "system": os, "detail": format!("no {os} device is bound to {alias}") }),
                None => json!({ "target": alias, "code": "TARGET_REQUIRED", "detail": format!("no device is bound to {alias}") }),
            });
            continue;
        };
        if pick["usable"] != json!(true) {
            problems.push(json!({ "target": alias, "runtime_id": pick["runtime_id"], "code": pick["error"]["code"].as_str().unwrap_or("TARGET_UNAVAILABLE"), "tools": pick["error"]["tools"],
                                  "detail": format!("{}: {}", pick["name"].as_str().unwrap_or(alias), pick["error"]["detail"].as_str().unwrap_or("commands may not run on it")) }));
        }
        for (name, program) in instead {
            for item in shown.iter_mut().filter(|item| item["name"] == json!(name)) {
                item["value"] = json!(program);
            }
            params.insert(name, json!(program));
        }
        targets.insert(alias.clone(), pick["runtime_id"].clone());
        devices.push(json!({ "alias": alias, "title": t["title"], "device": pick }));
    }
    Ok(Resolved { release, params, targets, devices, shown, records, problems })
}

pub(super) fn released_ready(ctx: &dyn aiworkspace_core::model::ReadCtx, payload: &JsonMap) -> WsResult<()> {
    let pending = pending_inputs(ctx, payload)?;
    if !pending.is_empty() {
        return Err(WsError::sub(Code::InvalidOperation, "NEEDS_INPUT", "a data source this macro reads has no valid data yet: run it after the first sync").with_data(json!({ "missing_inputs": pending })));
    }
    refuse_unfit(macro_check(ctx, payload)?)
}

fn refuse_unfit(reasons: Vec<Value>) -> WsResult<()> {
    if reasons.is_empty() {
        return Ok(());
    }
    Err(WsError::sub(Code::InvalidOperation, "NEEDS_CODING", "the macro does not fit the tables it reads or writes: code it again and publish it").with_data(json!({ "reasons": reasons })))
}

type Parameters = (Map<String, Value>, Vec<Value>, Vec<(String, String, String)>, Vec<Value>);

fn parameters(ws: &Workspace, caller: &Caller, manifest: &Value, given: &Map<String, Value>) -> WsResult<Parameters> {
    let specs = manifest["params"].as_object().cloned().unwrap_or_default();
    if let Some(k) = given.keys().find(|k| !specs.contains_key(*k)) {
        return Err(WsError::sub(Code::InvalidOperation, "PARAM_REFUSED", format!("this macro takes no parameter {k}")).with_data(json!({ "param": k })));
    }
    let (mut params, mut shown, mut records, mut problems, mut rows) = (Map::new(), Vec::new(), Vec::new(), Vec::new(), Map::new());
    let mut order: Vec<(&String, &Value)> = specs.iter().collect();
    order.sort_by_key(|(_, s)| type_of(s) != "record");
    for (name, spec) in order {
        let mut value = given.get(name).filter(|v| !v.is_null()).cloned();
        let mut item = spec.as_object().cloned().unwrap_or_default();
        item.insert("name".into(), json!(name));
        item.insert("type".into(), json!(type_of(spec)));
        if value.is_none() {
            let from = spec["from"].as_str().and_then(|f| f.split_once('.')).and_then(|(p, f)| rows.get(p).map(|r: &Value| r["fields"][f].clone())).filter(|v| !v.is_null() && *v != json!(""));
            let from = from.map(|v| if matches!(type_of(spec), "integer") || v.is_string() { v } else { json!(v.to_string()) });
            value = from.or_else(|| spec.get("default").cloned());
        }
        match value {
            None if spec["optional"] == json!(true) => {}
            None => problems.push(json!({ "param": name, "code": "PARAM_MISSING", "detail": format!("parameter {name} is missing") })),
            Some(v) => match check_param(name, spec, &v) {
                Ok(v) => {
                    if type_of(spec) == "record" {
                        match ws.macro_record(caller, manifest, spec, v.as_str().unwrap_or("")) {
                            Ok(row) => {
                                item.insert("show".into(), row["show"].clone());
                                records.push((name.clone(), v.as_str().unwrap_or("").to_string(), row["digest"].as_str().unwrap_or("").to_string()));
                                rows.insert(name.clone(), row);
                            }
                            Err(e) => problems.push(json!({ "param": name, "code": "RECORD_UNAVAILABLE", "detail": e.detail })),
                        }
                    }
                    item.insert("value".into(), v.clone());
                    params.insert(name.clone(), v);
                }
                Err(e) => {
                    item.insert("value".into(), v);
                    problems.push(json!({ "param": name, "code": "PARAM_REFUSED", "detail": e.detail }));
                }
            },
        }
        shown.push(Value::Object(item));
    }
    Ok((params, shown, records, problems))
}

fn exclusive_key(manifest: &Value, wish_id: &str, params: &Map<String, Value>) -> Option<String> {
    let name = manifest["exclusive"].as_str()?;
    let value = params.get(name)?;
    let text = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
    let spec = &manifest["params"][name];
    let scope = match type_of(spec) {
        "record" => manifest["inputs"][spec["input"].as_str().unwrap_or("")]["entity_id"].as_str().unwrap_or(wish_id),
        _ => wish_id,
    };
    Some(format!("{scope}/{text}"))
}

fn run_params(state: &Arc<AppState>, wish_id: &str, trigger: &str, r: &Resolved, p: &Value) -> Value {
    let body = &r.release["body"];
    let trial = r.release["state"] == json!("trial");
    let now = format_utc_ms((state.svc.clock)());
    let infos: Map<String, Value> = r.devices.iter().map(|d| (d["alias"].as_str().unwrap_or("").to_string(), json!({ "runtime_id": d["device"]["runtime_id"], "name": d["device"]["name"], "os": d["device"]["os"], "arch": d["device"]["arch"] }))).collect();
    let mut request = json!({ "today": now[..10], "now": now, "timezone": p["timezone"].as_str().unwrap_or("UTC"), "params": r.params, "targets": infos, "trigger": { "principal": trigger },
                              "release": { "version": r.release["version"], "trial": trial } });
    if let Some(e) = p.get("event").filter(|e| e.is_object()) {
        request["event"] = e.clone();
    }
    let mut v = json!({ "wish_id": wish_id, "stage": STAGE_RUN, "execution": { "mode": Mode::Delegated.as_str() }, "release_id": r.release["release_id"], "params": r.params, "targets": r.targets, "request": request });
    if trial {
        v["trial"] = json!(true);
    } else if let Some(k) = exclusive_key(&body["payload"]["program"]["manifest"], wish_id, &r.params) {
        v["exclusive"] = json!(k);
    }
    for k in ["location", "session_id"] {
        if let Some(x) = p.get(k).filter(|x| !x.is_null()) {
            v[k] = x.clone();
        }
    }
    v
}

async fn prepare(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let r = resolve(state, ws_id, wish_id, p, caller, p["refresh"] == json!(true)).await?;
    writable(state, ws_id, wish_id, &r.release["body"]).await?;
    let manifest = &r.release["body"]["payload"]["program"]["manifest"];
    let owner = r.release["created_by"] == json!(caller.principal);
    let mut v = json!({ "ok": true, "wish_id": wish_id, "release": release_view(&r.release, owner), "params": r.shown, "targets": r.devices, "problems": r.problems, "ready": r.problems.is_empty() });
    let c = contract(manifest);
    for t in v["targets"].as_array_mut().into_iter().flatten() {
        t["actions"] = c["targets"].as_array().into_iter().flatten().find(|x| x["alias"] == t["alias"]).map(|x| x["actions"].clone()).unwrap_or(json!([]));
    }
    if let Some(key) = exclusive_key(manifest, wish_id, &r.params) {
        let (c, trial) = (caller.clone(), r.release["state"] == json!("trial"));
        let running = with_ws(state, ws_id, move |ws| Ok(if trial { None } else { ws.exclusive_run(&key)?.filter(|run| ws.wish_run(&c, run["run_id"].as_str().unwrap_or("")).is_ok()) })).await?;
        v["running"] = running.map(|r| json!({ "run_id": r["run_id"], "state": r["state"] })).unwrap_or(Value::Null);
    }
    if r.problems.is_empty() {
        let token = random_id("cf_");
        let expires_ms = (state.svc.clock)() + CONFIRM_TTL_MS;
        let confirmed = Confirmed {
            principal: caller.principal.clone(),
            ws_id: ws_id.to_string(),
            wish_id: wish_id.to_string(),
            release_id: r.release["release_id"].as_str().unwrap_or("").to_string(),
            trial: r.release["state"] == json!("trial"),
            records: r.records.clone(),
            run: run_params(state, wish_id, &caller.principal, &r, p),
            expires_ms,
        };
        state.wish.confirm(token.clone(), confirmed, (state.svc.clock)());
        v["confirm_token"] = json!(token);
        v["expires_at"] = json!(format_utc_ms(expires_ms));
    }
    Ok(v)
}

fn context_of(ws: &Workspace, caller: &Caller, release: &Value, run: &Value) -> Value {
    let agent = &release["body"]["agent"];
    json!({
        "trigger": caller.principal, "trigger_identity": caller.identity_json(),
        "executor": { "kind": "agent", "principal": agent["agent_id"], "did": agent["did"], "owner": release["created_by"] },
        "location": Mode::Delegated.as_str(),
        "task": { "wish_id": run["wish_id"], "release_id": release["release_id"], "version": release["version"] },
        "expires_at": format_utc_ms((ws.clock)() + exec::CONTEXT_TTL_MS),
    })
}

fn create_run(ws: &mut Workspace, caller: &Caller, run: &Value, key: &str) -> WsResult<(String, bool)> {
    if let Some(existing) = run["exclusive"].as_str().map(|k| ws.exclusive_run(k)).transpose()?.flatten() {
        return Ok((existing["run_id"].as_str().unwrap_or("").to_string(), true));
    }
    let release = ws.release(run["release_id"].as_str().unwrap_or(""))?;
    let context = context_of(ws, caller, &release, run);
    let (exec_record, _) = exec::new_exec_record(Mode::Delegated);
    let targets: Vec<Value> = run["request"]["targets"].as_object().into_iter().flatten().map(|(a, t)| json!({ "alias": a, "runtime_id": t["runtime_id"], "name": t["name"], "os": t["os"] })).collect();
    let mut delegation = json!({ "release_id": release["release_id"], "version": release["version"], "agent_id": release["body"]["agent"]["agent_id"], "targets": targets });
    for k in ["trial", "scheduled"] {
        if let Some(v) = run.get(k) {
            delegation[k] = v.clone();
        }
    }
    let detail = json!({ "context": context, "exec": exec_record, "delegation": delegation, "dispatch": { "status": "waiting" } });
    ws.wish_run_create_with(caller, PROGRAM_XLLM, run, key, &Value::Null, &detail)
}

pub async fn start(state: &Arc<AppState>, caller: &Caller, ws_id: &str, params: &Value) -> WsResult<Value> {
    let token = params["execution"]["confirm_token"].as_str().ok_or_else(|| stale("confirm this run first (macro.prepare)"))?.to_string();
    let key = format!("confirm/{token}");
    let (c, k) = (caller.clone(), key.clone());
    if let Some(run_id) = with_ws(state, ws_id, move |ws| ws.wish_run_by_key(&c.principal, &k)).await? {
        return view(state, caller, ws_id, &run_id).await;
    }
    let confirmed = state.wish.confirmed(&token, (state.svc.clock)()).filter(|f| f.principal == caller.principal && f.ws_id == ws_id).ok_or_else(|| stale("the confirmation expired: look at the run again and confirm it"))?;
    let (c, f) = (caller.clone(), confirmed.clone());
    let release = with_ws(state, ws_id, move |ws| {
        let release = still_confirmed(ws, &c, &f)?;
        Ok(release)
    })
    .await?;
    let body = &release["body"];
    let manifest = &body["payload"]["program"]["manifest"];
    let mut wants = Vec::new();
    for (alias, id) in confirmed.run["targets"].as_object().into_iter().flatten() {
        wants.extend(wanted(manifest, alias, &body["bindings"], id.as_str()));
    }
    let probed = probe(state, body["agent"]["agent_id"].as_str().unwrap_or(""), wants, true).await?;
    for (alias, id) in confirmed.run["targets"].as_object().into_iter().flatten() {
        let (_, mut required) = commands_of(manifest, alias);
        required.extend(manifest["params"].as_object().into_iter().flatten().filter(|(_, s)| type_of(s) == "command" && s["target"] == json!(alias)).filter_map(|(n, _)| confirmed.run["params"][n].as_str().map(str::to_string)));
        let binding = body["bindings"][alias.as_str()].as_array().into_iter().flatten().find(|b| b["runtime_id"] == *id).cloned().unwrap_or(Value::Null);
        let d = device_view(&binding, probed.iter().find(|d| d["alias"] == json!(alias) && d["runtime_id"] == *id), &required);
        if d["usable"] != json!(true) {
            return Err(unavailable("TARGET_UNAVAILABLE", format!("nothing was started: {}: {}", d["name"].as_str().unwrap_or(alias), d["error"]["detail"].as_str().unwrap_or("commands may not run on it"))).with_data(json!({ "target": alias, "device": d })));
        }
    }
    let (c, f) = (caller.clone(), confirmed.clone());
    let (run_id, existing) = with_ws(state, ws_id, move |ws| {
        still_confirmed(ws, &c, &f)?;
        create_run(ws, &c, &f.run, &key)
    })
    .await?;
    state.wish.watch(ws_id);
    pump(state, ws_id, &confirmed.wish_id).await;
    let mut v = view(state, caller, ws_id, &run_id).await?;
    v["existing"] = json!(existing);
    Ok(v)
}

fn still_confirmed(ws: &Workspace, caller: &Caller, f: &Confirmed) -> WsResult<Value> {
    let release = if f.trial {
        ws.require_macro_owner(caller)?;
        ws.release(&f.release_id).map_err(|_| stale("the trial was prepared again: confirm the new one"))?
    } else {
        let current = runnable(ws, caller, &f.wish_id)?;
        if current["release_id"] != json!(f.release_id) {
            return Err(stale("the owner published another version of this macro: look at it again and confirm it"));
        }
        current
    };
    let manifest = &release["body"]["payload"]["program"]["manifest"];
    for (name, record, digest) in &f.records {
        let now = ws.macro_record(caller, manifest, &manifest["params"][name], record).map_err(|_| stale("the record this run is about is gone or no longer readable"))?;
        if now["digest"] != json!(digest) {
            return Err(stale("the record this run is about changed after you looked at it: confirm it again").with_data(json!({ "param": name })));
        }
    }
    Ok(release)
}

async fn view(state: &Arc<AppState>, caller: &Caller, ws_id: &str, run_id: &str) -> WsResult<Value> {
    let (st, c, w, r) = (state.clone(), caller.clone(), ws_id.to_string(), run_id.to_string());
    blocking(move || super::get(&st, &c, &w, &r)).await
}

pub fn decorate(ws: &Workspace, caller: &Caller, run: &Value, v: &mut Value, full: bool) -> WsResult<()> {
    if !is_delegated(run) {
        return Ok(());
    }
    v["delegation"] = run["detail"]["delegation"].clone();
    v["cancel"] = run["detail"]["cancel"].clone();
    v["retry_write"] = json!(run["state"] == json!("failed") && run["candidate"].is_object() && run["params"]["trial"] != json!(true));
    if !full {
        return Ok(());
    }
    let manage = ws.access(caller)?.ws_caps.has(Cap::Manage);
    let tail = |t: &Value| t.as_str().map(|t| { let n = t.chars().count(); t.chars().skip(n.saturating_sub(OUTPUT_TAIL_CHARS)).collect::<String>() });
    let release = ws.run_release(run).ok().flatten().unwrap_or(Value::Null);
    let targets = &release["body"]["payload"]["program"]["manifest"]["targets"];
    v["steps"] = json!(ws
        .run_steps(run["run_id"].as_str().unwrap_or(""))?
        .iter()
        .map(|x| {
            let r = &x["result"];
            let mut o = json!({ "seq": x["seq"], "kind": x["kind"], "target": x["target"], "action": x["action"], "title": targets[x["target"].as_str().unwrap_or("")]["actions"][x["action"].as_str().unwrap_or("")]["title"], "device": x["device"]["name"], "state": x["state"], "exit_code": r["exit_code"],
                                "duration_ms": r["duration_ms"], "error": r["error"], "started_at": x["started_at"], "ended_at": x["ended_at"] });
            if manage {
                o["op_id"] = x["op_id"].clone();
                o["command"] = x["request"]["cmd"].clone();
                o["cwd"] = x["request"]["cwd"].clone();
                o["stdout"] = json!(tail(&r["stdout"]));
                o["stderr"] = json!(tail(&r["stderr"]));
            }
            o
        })
        .collect::<Vec<_>>());
    if run["params"]["trial"] == json!(true) && run["state"] == json!("succeeded") {
        v["trial_results"] = run["candidate"]["results"].clone();
    }
    Ok(())
}

pub async fn pump(state: &Arc<AppState>, ws_id: &str, wish_id: &str) {
    let w = wish_id.to_string();
    let picked = with_ws(state, ws_id, move |ws| {
        let runs = ws.device_runs(&w)?;
        let waiting = |r: &Value| r["state"] == json!("queued") && r["detail"]["dispatch"]["status"] == json!("waiting");
        let mut busy = runs.iter().filter(|r| !waiting(r)).count() as u64;
        let mut out = Vec::new();
        for r in runs.iter().filter(|r| waiting(r)) {
            let release = ws.run_release(r)?.unwrap_or(Value::Null);
            if r["detail"]["cancel"].is_null() && busy >= release["body"]["limits"]["max_concurrent"].as_u64().unwrap_or(1) {
                continue;
            }
            out.push(armed(ws, r, &release)?);
            busy += 1;
        }
        Ok(out)
    })
    .await
    .unwrap_or_else(|e| {
        log::warn!("the queued macro runs of {wish_id} in {ws_id} were not dispatched: {e}");
        Vec::new()
    });
    for d in picked {
        send(state, ws_id, wish_id, d);
    }
}

struct Dispatch {
    run_id: String,
    agent_id: String,
    token: String,
}

fn armed(ws: &mut Workspace, run: &Value, release: &Value) -> WsResult<Dispatch> {
    let run_id = run["run_id"].as_str().unwrap_or("").to_string();
    let token = ws.wish_run_rearm(&run_id)?;
    ws.wish_run_set(&run_id, None, None, None, None, Some(&json!({ "dispatch": { "status": "sending", "at": ws.now() } })))?;
    Ok(Dispatch { run_id, token, agent_id: release["body"]["agent"]["agent_id"].as_str().unwrap_or("").to_string() })
}

fn send(state: &Arc<AppState>, ws_id: &str, wish_id: &str, d: Dispatch) {
    let (st, ws_id, wish_id) = (state.clone(), ws_id.to_string(), wish_id.to_string());
    tokio::spawn(async move {
        let sent = agent_call(&st, &d.agent_id, "macro.start", json!({ "workspace_id": ws_id, "run_id": d.run_id, "claim_token": d.token }), START_TIMEOUT_SECS).await;
        let failed = sent.is_err();
        let run_id = d.run_id.clone();
        let _ = with_ws(&st, &ws_id, move |ws| {
            let run = ws.wish_run(&Caller::internal(&ws.owner()?.unwrap_or_default()), &run_id)?;
            let at = ws.now();
            match sent {
                Ok(_) => ws.wish_run_set(&run_id, None, None, None, None, Some(&json!({ "dispatch": { "status": "dispatched", "at": at } }))),
                Err(e) if run["state"] == json!("queued") && run["detail"]["exec"]["attempt"].as_u64().unwrap_or(0) > 0 => {
                    let error = json!({ "code": "INTERRUPTED", "detail": format!("the Agent did not take the run back: {}", e.detail) });
                    ws.wish_run_set(&run_id, Some("interrupted"), None, None, None, Some(&json!({ "error": error, "progress": { "phase": "interrupted" }, "dispatch": { "status": "failed", "at": at, "detail": e.detail } })))
                }
                Err(e) if run["state"] == json!("queued") => {
                    let error = unavailable("NOT_DISPATCHED", format!("the run was not handed to the Agent, nothing was started: {}", e.detail)).to_json();
                    ws.wish_run_fail(&run_id, &error, Some(&json!({ "dispatch": { "status": "failed", "at": at, "detail": e.detail } })))
                }
                Err(e) => ws.wish_run_set(&run_id, None, None, None, None, Some(&json!({ "dispatch": { "status": "failed", "at": at, "detail": e.detail } }))),
            }
        })
        .await;
        if failed {
            Box::pin(pump(&st, &ws_id, &wish_id)).await;
        }
    });
}

pub fn after(state: &Arc<AppState>, ws_id: &str, wish_id: &str) {
    let (st, w, id) = (state.clone(), ws_id.to_string(), wish_id.to_string());
    tokio::runtime::Handle::current().spawn(async move { pump(&st, &w, &id).await });
}

fn trigger_holds(state: &Arc<AppState>, ws_id: &str, run: &Value) -> WsResult<()> {
    let mut trigger = Caller::delegated(&run["detail"]["context"]["trigger_identity"], run["principal"].as_str().unwrap_or(""));
    tokio::runtime::Handle::current().block_on(prepare_caller(state, &mut trigger, "proc.delegate", Some(ws_id)));
    state.with_ws(ws_id, |ws| {
        ws.release_holds(run)?;
        match ws.macro_runner(&trigger, run["params"]["wish_id"].as_str().unwrap_or("")) {
            Ok(Some(Runner::Owner)) => Ok(()),
            Ok(Some(Runner::Member)) if run["params"]["trial"] != json!(true) => Ok(()),
            Err(e) if !matches!(e.code, Code::NotFound | Code::PermissionDenied | Code::TargetDeleted) => Err(e),
            _ => Err(WsError::sub(Code::RunRevoked, "RELEASE_REVOKED", "whoever started this run may no longer run the macro")),
        }
    })
}

pub fn stage_open(ws: &mut Workspace, rt: &WishRuntime, run: &Value) -> WsResult<()> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    if !is_delegated(run) || run["state"] != json!("running") || !run["detail"]["cancel"].is_null() || rt.hosted(run_id).is_some() {
        return Ok(());
    }
    let error = json!({ "code": "INTERRUPTED", "detail": "the service restarted while the macro was at work" });
    ws.wish_run_set(run_id, Some("interrupted"), None, None, None, Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })))?;
    Err(WsError::new(Code::RunRevoked, "the service restarted while the macro was at work: a new attempt goes on"))
}

pub fn heartbeat(state: &Arc<AppState>, ws_id: &str, run: &Value, answer: &mut Value) -> WsResult<()> {
    if !is_delegated(run) {
        return Ok(());
    }
    if run["detail"]["cancel"].is_null() {
        if let Err(e) = trigger_holds(state, ws_id, run) {
            if e.code == Code::RunRevoked {
                let reason = json!({ "code": e.sub.unwrap_or(e.code.as_str()), "detail": e.detail });
                state.with_ws(ws_id, |ws| ws.wish_run_set(run["run_id"].as_str().unwrap_or(""), None, None, None, None, Some(&json!({ "cancel": { "at": ws.now(), "reason": reason } }))))?;
                answer["cancel"] = json!(true);
            }
        }
        return Ok(());
    }
    answer["cancel"] = json!(true);
    Ok(())
}

pub fn claimed(state: &Arc<AppState>, ws_id: &str, run: &Value, stage: &mut Value) -> WsResult<()> {
    let (release, steps) = state.with_ws(ws_id, |ws| Ok((ws.run_release(run)?.unwrap_or(Value::Null), ws.steps_unsettled(run["run_id"].as_str().unwrap_or(""))?)))?;
    let mut targets = Map::new();
    for (alias, id) in run["params"]["targets"].as_object().into_iter().flatten() {
        let bound = release["body"]["bindings"][alias.as_str()].as_array().into_iter().flatten().find(|b| b["runtime_id"] == *id).cloned();
        targets.insert(alias.clone(), bound.ok_or_else(|| WsError::sub(Code::RunRevoked, "RELEASE_REVOKED", "the device this run was started for is no longer bound"))?);
    }
    stage["targets"] = Value::Object(targets);
    stage["steps"] = json!(steps.iter().map(|x| json!({ "key": x["step_key"], "kind": x["kind"], "target": x["target"], "op_id": x["op_id"], "device": x["device"], "request": x["request"] })).collect::<Vec<_>>());
    Ok(())
}

pub fn step(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let run_id = s(p, "run_id")?;
    let attempt = p.get("attempt").and_then(Value::as_u64).ok_or_else(|| WsError::invalid_op("attempt required"))?;
    let run = state.with_ws(ws_id, |ws| {
        let run = ws.wish_run(caller, run_id)?;
        exec::check_executor(caller, &run)?;
        ws.wish_run_check_attempt(&run, attempt)?;
        Ok(run)
    })?;
    if !is_delegated(&run) || run["state"] != json!("running") {
        return Err(WsError::invalid_op("only a running delegated run has steps"));
    }
    if p["phase"] == json!("end") {
        let state_name = match p["state"].as_str() {
            Some(x @ ("done" | "unknown")) => x,
            _ => return Err(WsError::invalid_op("state is done or unknown")),
        };
        let mut result = p.get("result").cloned().unwrap_or(json!({}));
        for k in ["stdout", "stderr", "text"] {
            if let Some(t) = result[k].as_str().map(redact) {
                result[k] = json!(t);
            }
        }
        let key = s(p, "key")?;
        let kept = state.with_ws(ws_id, |ws| {
            if let Some(t) = result["error"]["detail"].as_str().map(redact) {
                let release = ws.run_release(&run)?.unwrap_or(Value::Null);
                let roots = release["body"]["bindings"].as_object().into_iter().flatten().flat_map(|(_, l)| l.as_array().into_iter().flatten()).filter_map(|b| b["root"].as_str()).filter(|r| r.len() > 1);
                result["error"]["detail"] = json!(roots.fold(t, |t, r| t.replace(r, "…")));
            }
            ws.step_end(run_id, key, state_name, &result)
        })?;
        return Ok(json!({ "ok": true, "state": state_name, "result": kept }));
    }
    if !run["detail"]["cancel"].is_null() {
        return Err(WsError::new(Code::RunCancelled, "the run is being cancelled"));
    }
    trigger_holds(state, ws_id, &run)?;
    let release = state.with_ws(ws_id, |ws| ws.run_release(&run))?.unwrap_or(Value::Null);
    let manifest = &release["body"]["payload"]["program"]["manifest"];
    let bound = |alias: &str| -> WsResult<Value> {
        let id = &run["params"]["targets"][alias];
        release["body"]["bindings"][alias].as_array().into_iter().flatten().find(|b| b["runtime_id"] == *id && !id.is_null()).cloned()
            .ok_or_else(|| WsError::sub(Code::PermissionDenied, "TARGET_NOT_ALLOWED", format!("{alias} is not a target of this run")))
    };
    let kind = s(p, "kind")?;
    let alias = s(p, "target")?;
    let binding = bound(alias)?;
    let device = p.get("device").cloned().unwrap_or(json!({}));
    if ["runtime_id", "profile_id", "executor_id", "node_did"].iter().any(|k| device[*k] != binding[*k]) {
        return Err(WsError::sub(Code::PermissionDenied, "TARGET_CHANGED", "the device answers under another identity than the owner bound: it must be bound again"));
    }
    if !device["store_id"].is_string() {
        return Err(WsError::invalid_op("device.store_id required"));
    }
    let spec = &manifest["targets"][alias];
    let (os, root) = (binding["os"].as_str().unwrap_or(""), binding["root"].as_str().unwrap_or(""));
    let site = Site { os, root, run_id };
    let params = p.get("params").cloned().unwrap_or(json!({}));
    let (action, request, params, max) = match kind {
        "exec" => {
            let action = s(p, "action")?;
            let r = render_action(spec, action, &params, &site)?;
            let params = Value::Object(check_params(&spec["actions"][action]["params"], &params, action)?);
            (action.to_string(), json!({ "cmd": r.cmd, "cwd": r.cwd, "env": r.env, "timeout_ms": r.timeout_secs * 1000 }), params, targets::max_calls(spec, action))
        }
        "write" => {
            let (file, text) = (s(p, "file")?, s(p, "text")?);
            if text.len() > MAX_FILE_TEXT_BYTES {
                return Err(WsError::limit(format!("a file written by a macro is at most {} KiB", MAX_FILE_TEXT_BYTES / 1024)));
            }
            let digest = aiworkspace_core::canonical::sha256_hex(text.as_bytes());
            (file.to_string(), json!({ "path": file_path(spec, file, &site)?, "bytes": text.len(), "sha256": digest }), json!({ "sha256": digest }), FILE_STEPS)
        }
        "read" => {
            let file = s(p, "file")?;
            (file.to_string(), json!({ "path": file_path(spec, file, &site)?, "max_bytes": MAX_FILE_TEXT_BYTES }), json!({}), FILE_STEPS)
        }
        "copy" => {
            let (file, from, from_file) = (s(p, "file")?, s(&p["from"], "target")?, s(&p["from"], "file")?);
            let other = bound(from)?;
            let source = Site { os: other["os"].as_str().unwrap_or(""), root: other["root"].as_str().unwrap_or(""), run_id };
            let request = json!({ "path": file_path(spec, file, &site)?, "from": { "target": from, "path": file_path(&manifest["targets"][from], from_file, &source)? } });
            (file.to_string(), request, json!({ "from": from, "file": from_file }), FILE_STEPS)
        }
        _ => return Err(WsError::invalid_op("kind is exec, write, read or copy")),
    };
    let nth = p.get("nth").and_then(Value::as_u64).unwrap_or(0);
    let key = format!("{}#{nth}", step_digest(kind, alias, &action, &params));
    let device = json!({ "runtime_id": binding["runtime_id"], "name": binding["name"], "os": binding["os"], "profile_id": binding["profile_id"], "executor_id": binding["executor_id"], "node_did": binding["node_did"], "store_id": device["store_id"] });
    let step = StepRequest { key: &key, attempt, kind, target: alias, action: &action, device: &device, request: &request, max_calls: Some(max) };
    let mut v = state.with_ws(ws_id, |ws| ws.step_begin(run_id, &step))?;
    v["key"] = json!(key);
    v["kind"] = json!(kind);
    v["target"] = json!(alias);
    Ok(v)
}

pub fn interrupted(state: &Arc<AppState>, ws_id: &str, run: &Value, error: &Value) -> WsResult<()> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    state.with_ws(ws_id, |ws| {
        ws.wish_run_set(run_id, Some("interrupted"), None, None, None, Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })))
    })
}

pub fn cancelled(state: &Arc<AppState>, ws_id: &str, run: &Value) -> WsResult<()> {
    state.with_ws(ws_id, |ws| end_cancelled(ws, run))
}

fn end_cancelled(ws: &mut Workspace, run: &Value) -> WsResult<()> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    let open = ws.run_steps(run_id)?.iter().filter(|x| x["kind"] == json!("exec") && x["state"] != json!("done")).count();
    if open > 0 {
        let error = unavailable("OUTCOME_UNKNOWN", format!("the run was cancelled, but it is not known whether {open} of its steps ended on the device: check the device")).to_json();
        return ws.wish_run_set(run_id, Some("interrupted"), None, None, None, Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })));
    }
    let reason = run["detail"]["cancel"]["reason"].clone();
    let error = if reason.is_null() { json!({ "code": "RUN_CANCELLED", "detail": "Cancelled" }) } else { json!({ "code": "RUN_REVOKED", "sub_code": reason["code"], "detail": reason["detail"] }) };
    ws.wish_run_set(run_id, Some("cancelled"), None, None, None, Some(&json!({ "error": error, "progress": { "phase": "cancelled" } })))
}

fn at_work(ws: &Workspace, run_id: &str) -> WsResult<bool> {
    Ok(ws.steps_unsettled(run_id)?.iter().any(|x| x["kind"] == json!("exec")))
}

fn waits(run: &Value) -> bool {
    run["detail"]["cancel"].is_null() && (run["state"] == json!("queued") || run["state"] == json!("interrupted") && run["detail"]["error"]["sub_code"] != json!("OUTCOME_UNKNOWN"))
}

fn recall(ws: &mut Workspace, run: &Value, cancel: Value) -> WsResult<()> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    if run["state"] == json!("interrupted") {
        ws.wish_run_requeue(run_id)?;
    }
    ws.wish_run_set(run_id, None, None, None, None, Some(&json!({ "cancel": cancel, "progress": { "phase": "cancelling" } })))
}

fn revoke(ws: &mut Workspace, run: &Value, e: &WsError) -> WsResult<()> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    if at_work(ws, run_id)? {
        let cancel = json!({ "at": ws.now(), "reason": { "code": e.sub.unwrap_or(e.code.as_str()), "detail": e.detail } });
        return recall(ws, run, cancel);
    }
    ws.wish_run_fail(run_id, &e.to_json(), None)
}

pub fn cancel(ws: &mut Workspace, caller: &Caller, run: &Value) -> WsResult<Value> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    let done = |ws: &mut Workspace| -> WsResult<Value> {
        ws.wish_run_set(run_id, Some("cancelled"), None, None, None, Some(&json!({ "progress": { "phase": "cancelled" }, "cancel": { "at": ws.now(), "by": caller.principal } })))?;
        Ok(json!({ "ok": true, "state": "cancelled", "already_applied": false }))
    };
    match run["state"].as_str() {
        Some("queued" | "interrupted") if run["detail"]["error"]["sub_code"] != json!("OUTCOME_UNKNOWN") && at_work(ws, run_id)? => {
            if run["detail"]["cancel"].is_null() || run["state"] == json!("interrupted") {
                let cancel = json!({ "at": ws.now(), "by": caller.principal });
                recall(ws, run, cancel)?;
            }
            Ok(json!({ "ok": true, "state": "queued", "cancelling": true, "already_applied": false }))
        }
        Some("queued" | "interrupted") => done(ws),
        Some("running") => {
            let mut progress = run["detail"]["progress"].clone();
            progress["phase"] = json!("cancelling");
            ws.wish_run_set(run_id, None, None, None, None, Some(&json!({ "progress": progress, "cancel": { "at": ws.now(), "by": caller.principal } })))?;
            Ok(json!({ "ok": true, "state": "running", "cancelling": true, "already_applied": false }))
        }
        _ => Ok(json!({ "ok": true, "state": run["state"], "already_applied": run["state"] == json!("succeeded") })),
    }
}

pub async fn resume(state: &Arc<AppState>, caller: &Caller, ws_id: &str, run_id: &str) -> WsResult<Value> {
    let (c, r) = (caller.clone(), run_id.to_string());
    let wish_id = with_ws(state, ws_id, move |ws| {
        let run = ws.wish_run(&c, &r)?;
        if !is_delegated(&run) || run["state"] != json!("interrupted") {
            return Err(WsError::invalid_op("only an interrupted run on devices is resumed"));
        }
        if run["detail"]["cancel"].is_null() {
            ws.release_holds(&run)?;
            ws.wish_run_requeue(&r)?;
        } else {
            let mut cancel = run["detail"]["cancel"].clone();
            cancel["at"] = json!(ws.now());
            recall(ws, &run, cancel)?;
        }
        Ok(run["params"]["wish_id"].as_str().unwrap_or("").to_string())
    })
    .await?;
    pump(state, ws_id, &wish_id).await;
    view(state, caller, ws_id, run_id).await
}

pub async fn retry_write(state: &Arc<AppState>, caller: &Caller, ws_id: &str, run_id: &str, overwrite: bool) -> WsResult<Value> {
    let (c, r) = (caller.clone(), run_id.to_string());
    let unwritten = |run: &Value| {
        if !is_delegated(run) || run["state"] != json!("failed") || !run["candidate"].is_object() || run["params"]["trial"] == json!(true) {
            return Err(WsError::invalid_op("this run has no results waiting to be written"));
        }
        Ok(())
    };
    let run = with_ws(state, ws_id, move |ws| ws.wish_run(&c, &r)).await?;
    unwritten(&run)?;
    let agent = super::delegated(state, ws_id, &run).await;
    let r = run_id.to_string();
    let failed = with_ws(state, ws_id, move |ws| {
        unwritten(&ws.wish_run(&agent, &r)?)?;
        ws.wish_run_set(&r, Some("validating"), None, None, None, Some(&json!({ "error": Value::Null, "overwrite": overwrite, "progress": { "phase": "applying" } })))?;
        let run = ws.wish_run(&agent, &r)?;
        let log = run["detail"]["program_log"].as_str().unwrap_or("").to_string();
        if let Err(e) = super::commit_stage(ws, &agent, &run, &log) {
            ws.wish_run_fail(&r, &e.to_json(), None)?;
            return Ok(Some(e));
        }
        ws.wish_run_set(&r, None, None, None, None, Some(&json!({ "progress": { "phase": "succeeded" } })))?;
        Ok(None)
    })
    .await?;
    match failed {
        Some(e) => Err(e),
        None => view(state, caller, ws_id, run_id).await,
    }
}

pub async fn tick(state: &Arc<AppState>) {
    let watched = {
        let st = state.clone();
        tokio::task::spawn_blocking(move || st.wish.watched(&st)).await.unwrap_or_default()
    };
    futures_util::future::join_all(watched.iter().map(|ws_id| async move {
        if let Err(e) = tick_ws(state, ws_id).await {
            log::warn!("the macro runs of {ws_id}: {e}");
        }
    }))
    .await;
}

async fn tick_ws(state: &Arc<AppState>, ws_id: &str) -> WsResult<()> {
    let rt = state.wish.clone();
    let (wishes, due) = with_ws(state, ws_id, move |ws| {
        let mut wishes = BTreeSet::new();
        let owner = Caller::internal(&ws.owner()?.unwrap_or_default());
        let ago = |ws: &Workspace, ms: i64| format_utc_ms((ws.clock)() - ms);
        for run in ws.delegated_runs()? {
            let run_id = run["run_id"].as_str().unwrap_or("").to_string();
            let run = super::settle_lapsed(ws, &rt, &owner, run)?;
            let wish_id = run["params"]["wish_id"].as_str().unwrap_or("").to_string();
            wishes.insert(wish_id);
            let sent = &run["detail"]["dispatch"];
            let unanswered = run["state"] == json!("queued") && sent["status"] != json!("waiting") && sent["at"].as_str().is_some_and(|at| at < ago(ws, UNCLAIMED_MS).as_str());
            let stopped = run["state"] == json!("interrupted") && run["detail"]["error"]["code"] == json!("INTERRUPTED");
            if let Some(at) = run["detail"]["cancel"]["at"].as_str().filter(|_| unanswered || stopped) {
                if at_work(ws, &run_id)? && at > ago(ws, RECALL_MS).as_str() {
                    ws.wish_run_requeue(&run_id)?;
                    ws.wish_run_set(&run_id, None, None, None, None, Some(&json!({ "progress": { "phase": "cancelling" } })))?;
                } else {
                    end_cancelled(ws, &run)?;
                }
                continue;
            }
            if waits(&run) {
                if let Some(e) = ws.release_holds(&run).err().filter(|e| e.code == Code::RunRevoked) {
                    revoke(ws, &run, &e)?;
                    continue;
                }
            }
            if matches!(run["state"].as_str(), Some("queued" | "interrupted")) && run["detail"]["context"]["expires_at"].as_str().is_some_and(|e| e < ws.now().as_str()) {
                if ws.run_steps(&run_id)?.is_empty() {
                    ws.wish_run_fail(&run_id, &unavailable("NOT_DISPATCHED", "no Agent took the run within a day: nothing was started").to_json(), None)?;
                } else if run["detail"]["error"]["sub_code"] != json!("OUTCOME_UNKNOWN") {
                    let error = unavailable("OUTCOME_UNKNOWN", "the run stopped halfway and no Agent took it back within a day: check the device").to_json();
                    ws.wish_run_set(&run_id, Some("interrupted"), None, None, None, Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })))?;
                }
                continue;
            }
            if unanswered || stopped && run["detail"]["exec"]["attempt"].as_u64().unwrap_or(0) < MAX_ATTEMPTS {
                ws.wish_run_requeue(&run_id)?;
            }
        }
        Ok((wishes, ws.schedules_due()?))
    })
    .await?;
    for wish_id in wishes {
        pump(state, ws_id, &wish_id).await;
    }
    for (schedule, window) in due {
        run_schedule(state, ws_id, &schedule, window).await?;
    }
    Ok(())
}

async fn run_schedule(state: &Arc<AppState>, ws_id: &str, schedule: &Value, window: i64) -> WsResult<()> {
    let wish_id = schedule["wish_id"].as_str().unwrap_or("").to_string();
    let w = wish_id.clone();
    let release_id = schedule["release_id"].clone();
    let owner = with_ws(state, ws_id, move |ws| {
        let owner = ws.owner()?.unwrap_or_default();
        let active = ws.active_release(&w, Runner::Owner)?;
        if active.is_none_or(|r| r["release_id"] != release_id) {
            ws.schedule_note(&w, window, None, &json!({ "code": "REPUBLISHED" }), true)?;
            return Ok(None);
        }
        if !ws.device_runs(&w)?.is_empty() {
            ws.schedule_note(&w, window, None, &json!({ "code": "STILL_RUNNING" }), false)?;
            return Ok(None);
        }
        Ok(Some(owner))
    })
    .await?;
    let Some(owner) = owner else { return Ok(()) };
    let mut caller = state.auth.caller_for(&owner).await;
    prepare_caller(state, &mut caller, "proc.delegate", Some(ws_id)).await;
    let asked = &schedule["params"];
    let resolved = resolve(state, ws_id, &wish_id, &json!({ "params": asked["params"], "targets": asked["targets"] }), &caller, true).await;
    let (st, w) = (state.clone(), wish_id.clone());
    let timezone = asked["timezone"].clone();
    let reason = match &resolved {
        Ok(r) => r.problems.first().map(|p| json!({ "code": p["code"], "detail": p["detail"] })).unwrap_or(Value::Null),
        Err(e) => json!({ "code": e.sub.unwrap_or(e.code.as_str()), "detail": e.detail }),
    };
    if !reason.is_null() {
        return with_ws(state, ws_id, move |ws| ws.schedule_note(&w, window, None, &reason, false)).await;
    }
    let mut run = run_params(&st, &wish_id, &owner, &resolved?, &json!({ "timezone": timezone }));
    run["scheduled"] = json!(window);
    run["request"]["trigger"]["schedule"] = json!(window);
    with_ws(state, ws_id, move |ws| {
        let (run_id, _) = create_run(ws, &caller, &run, &format!("sched/{w}/{window}"))?;
        ws.schedule_note(&w, window, Some(&run_id), &Value::Null, false)
    })
    .await?;
    pump(state, ws_id, &wish_id).await;
    Ok(())
}

