use super::exec::{self, Mode};
use super::{macro_can_write, s, WishRuntime, PROGRAM_XLLM};
use crate::{blocking, prepare_caller, AppState};
use aiworkspace_core::access::Cap;
use aiworkspace_core::commands::{check_command, check_param, chosen_resource, has_commands, redact, step_digest, type_of};
use aiworkspace_core::freshness::pending_inputs;
use aiworkspace_core::model::JsonMap;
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
const START_TIMEOUT_SECS: u64 = 30;
const MAX_ATTEMPTS: u64 = 5;
const MAX_CONCURRENT: u64 = 8;
const UNCLAIMED_MS: i64 = 2 * 60_000;
const RECALL_MS: i64 = 10 * 60_000;
#[derive(Clone)]
pub struct Confirmed {
    principal: String,
    ws_id: String,
    wish_id: String,
    release_id: String,
    trial: bool,
    revision: String,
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
                .filter(|id| {
                    state
                        .with_ws(id, |ws| Ok(!ws.released_wishes()?.is_empty() || !ws.delegated_runs()?.is_empty()))
                        .unwrap_or(false)
                })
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

fn dispatch_error(error: kRPC::RPCErrors) -> WsError {
    use kRPC::RPCErrors;
    let unsupported = || unavailable("AGENT_MACRO_UNSUPPORTED", "the Agent does not support macro.start. Update its runtime and try again");
    let message = match &error {
        RPCErrors::UnknownMethod(method) if method == "macro.start" => return unsupported(),
        RPCErrors::Detailed(detail) if matches!(detail.code.as_str(), "unknown_method" | "method_not_found") => return unsupported(),
        RPCErrors::ReasonError(text) if text.starts_with("rpc call error: ") => text.as_str(),
        RPCErrors::Detailed(detail) if detail.code != "http_error" => detail.message.as_str(),
        RPCErrors::NoPermission(text) => text.as_str(),
        _ => return unavailable("NOT_DISPATCHED", "the Agent did not accept the run before dispatch ended"),
    };
    let lower = message.trim_end().to_ascii_lowercase();
    if lower.ends_with("the ai workspace service calls sync.run and sync.get of an agent, not macro.start")
        || lower.ends_with("unknown method: macro.start")
        || lower.ends_with("unknown method `macro.start`")
    {
        unsupported()
    } else {
        unavailable("AGENT_DISPATCH_REFUSED", "the Agent refused macro.start. No commands were started")
    }
}

async fn start_on_agent(state: &Arc<AppState>, agent_id: &str, params: Value) -> WsResult<Value> {
    let base = state
        .limits
        .agent_gateway
        .clone()
        .ok_or_else(|| unavailable("NOT_DISPATCHED", "no Agent is reachable from this deployment"))?;
    let token = match buckyos_api::get_buckyos_api_runtime() {
        Ok(runtime) => Some(runtime.get_session_token().await),
        Err(_) => None,
    };
    kRPC::kRPC::new_with_timeout_secs(&format!("{base}/{agent_id}"), token, START_TIMEOUT_SECS)
        .call("macro.start", params)
        .await
        .map_err(dispatch_error)
}

async fn owners_agents(state: &Arc<AppState>, owner: &str) -> WsResult<Vec<(String, String)>> {
    state
        .auth
        .agents_of(owner)
        .await
        .map_err(|e| unavailable("AGENT_UNAVAILABLE", format!("the owner's Agents could not be read: {e}")))
}

async fn owners_agent(state: &Arc<AppState>, owner: &str, asked: Option<&str>) -> WsResult<(String, String)> {
    let mine = owners_agents(state, owner).await?;
    match asked.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => mine
            .into_iter()
            .find(|(id, did)| id == a || did == a)
            .ok_or_else(|| WsError::denied(format!("{a} is not an Agent of this workspace's owner"))),
        None if mine.len() == 1 => Ok(mine.into_iter().next().unwrap()),
        None if mine.is_empty() => Err(unavailable("AGENT_UNAVAILABLE", "the workspace's owner has no Agent to run macros with")),
        None => Err(WsError::invalid_op("the owner has several Agents: name the one that runs this macro (agent)")
            .with_data(json!({ "agents": mine.iter().map(|(id, did)| json!({ "agent_id": id, "did": did })).collect::<Vec<_>>() }))),
    }
}

async fn provider(request: Value) -> WsResult<Value> {
    buckyos_api::aiws_command::invoke(request).await.map_err(|e| {
        let msg = e["message"].as_str().unwrap_or("command refused");
        let code = e["code"].as_str().unwrap_or("COMMAND_DENIED");
        match code {
            "COMMAND_UNAVAILABLE" => unavailable("COMMAND_UNAVAILABLE", msg),
            "COMMAND_DENIED" => WsError::sub(Code::PermissionDenied, "COMMAND_DENIED", msg),
            _ => WsError::sub(Code::InvalidOperation, "COMMAND_REFUSED", format!("{code}: {msg}")),
        }
    })
}

fn matching<'a>(grants: &'a [Value], request: &Value) -> Option<&'a Value> {
    grants
        .iter()
        .find(|g| ["id", "version", "resource"].iter().all(|k| g[*k] == request[*k]) && g["max_calls"].as_u64() >= request["max_calls"].as_u64())
}

fn denied(request: &Value) -> WsError {
    WsError::sub(Code::PermissionDenied, "COMMAND_DENIED", "the command, version, resource or call limit is not approved")
        .with_data(json!({"id":request["id"],"version":request["version"],"resource":request["resource"]}))
}

fn execution(contract: &Value) -> WsResult<&'static str> {
    match (contract["id"].as_str(), contract["resource_kind"].as_str(), contract["device"].as_bool()) {
        (Some("external.run"), Some("external"), Some(true)) if contract["version"] == 1 => Ok("external"),
        (Some("file.copy"), Some("transfer"), Some(true)) if contract["version"] == 1 => Ok("transfer"),
        (Some("external.run" | "file.copy"), _, _) | (_, Some("external" | "transfer"), _) => Err(denied(contract)),
        (_, _, Some(false)) => Ok("krpc"),
        (_, _, Some(true)) => Ok("job"),
        _ => Err(denied(contract)),
    }
}

async fn command_settings(state: &Arc<AppState>, ws_id: &str, caller: &Caller, update: Option<&Value>) -> WsResult<Value> {
    let c = caller.clone();
    with_ws(state, ws_id, move |ws| ws.require_macro_owner(&c)).await?;
    let clearing = update.is_some_and(|p| p["grants"].as_array().is_some_and(Vec::is_empty));
    let agents = match owners_agents(state, &caller.principal).await {
        Err(_) if clearing => Vec::new(),
        r => r?,
    };
    let catalog = match provider(json!({"op":"catalog"})).await {
        Err(_) if clearing => json!([]),
        r => r?,
    };
    if let Some(p) = update {
        let revision = s(p, "revision")?.to_string();
        let list = p["grants"]
            .as_array()
            .filter(|l| l.len() <= 256)
            .ok_or_else(|| WsError::invalid_op("grants must be a list of up to 256 commands"))?;
        let mut seen = BTreeSet::new();
        let mut grants: Vec<Value> = Vec::new();
        for item in list {
            let (id, resource) = check_command(item)?;
            if !seen.insert((id, resource))
                || item
                    .as_object()
                    .unwrap()
                    .keys()
                    .any(|k| !matches!(k.as_str(), "id" | "version" | "resource" | "binding" | "agent" | "max_calls" | "schedule"))
            {
                return Err(WsError::invalid_op("duplicate grant or unknown grant property"));
            }
            let contract = catalog
                .as_array()
                .into_iter()
                .flatten()
                .find(|c| c["id"] == id && c["version"] == item["version"])
                .ok_or_else(|| denied(item))?;
            execution(contract)?;
            let schedule = item["schedule"] == true;
            if contract["max_calls"].as_u64() < item["max_calls"].as_u64()
                || item.get("schedule").is_some_and(|s| !s.is_boolean())
                || schedule && (contract["effect"] != "read" || !contract["triggers"].as_array().is_some_and(|l| l.contains(&json!("schedule"))))
            {
                return Err(denied(item));
            }
            let (agent, did) = agents
                .iter()
                .find(|(a, _)| item["agent"] == *a)
                .ok_or_else(|| WsError::denied("select an Agent belonging to this workspace owner"))?;
            let binding = provider(json!({"op":"bind","id":id,"version":item["version"],"binding":item["binding"]})).await?;
            if grants
                .iter()
                .any(|g| g["resource"] == resource && (g["agent"] != *agent || g["binding"] != binding || g["contract"]["resource_kind"] != contract["resource_kind"]))
            {
                return Err(WsError::invalid_op("use one binding and Agent per resource alias"));
            }
            grants.push(json!({"id":id,"version":item["version"],"resource":resource,"binding":binding,"agent":agent,"did":did,"max_calls":item["max_calls"],"schedule":schedule,"contract":contract}));
        }
        let c = caller.clone();
        with_ws(state, ws_id, move |ws| {
            ws.set_command_grants(&c, &revision, grants)?;
            for w in ws.released_wishes()? {
                if let Some(schedule) = ws.schedule(&w)?.filter(|s| s["state"] == "on") {
                    let r = ws.release(schedule["release_id"].as_str().unwrap_or(""))?;
                    if ws.grants_hold(&r["body"], true).is_err() {
                        ws.schedule_set(&c, &w, None)?;
                    }
                }
            }
            for run in ws.delegated_runs()? {
                if waits(&run) {
                    if let Err(e) = ws.release_holds(&run) {
                        revoke(ws, &run, &e)?;
                    }
                }
            }
            Ok(())
        })
        .await?;
    }
    let c = caller.clone();
    with_ws(state,ws_id,move|ws| {
        ws.require_macro_owner(&c)?;
        let (revision,mut grants) = ws.command_grants()?;
        for g in &mut grants {
            if let Some(o)=g.as_object_mut(){o.remove("did");o.remove("grant_id");o.remove("contract");}
        }
        let macros = ws.macro_wishes(&c)?.iter().map(|e|macro_view(ws,&c,&e.entity_id)).collect::<WsResult<Vec<_>>>()?;
        Ok(json!({"ok":true,"revision":revision,"catalog":catalog,"grants":grants,"macros":macros,"agents":agents.iter().map(|(a,did)|json!({"agent_id":a,"did":did})).collect::<Vec<_>>()}))
    }).await
}

// V1 releases that depended on an implicit import must stop before their first side effect.
// Already recorded operations can still be queried and settled with the original grant.
fn check_legacy_imports(body: &Value) -> WsResult<()> {
    let ids: BTreeSet<_> = body["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| g["version"] == 1)
        .filter_map(|g| g["id"].as_str())
        .collect();
    if ids
        .iter()
        .any(|id| matches!(*id, "coding.worktree" | "coding.develop" | "coding.verify" | "coding.test" | "github.accept"))
        || ids.contains("github.bundle") && (ids.contains("coding.project") || ids.contains("coding.analyze"))
    {
        return Err(unavailable(
            "COMMAND_REBIND_REQUIRED",
            "this release depended on implicit file imports. Review the new commands, rebind and publish again",
        ));
    }
    Ok(())
}

async fn platform_holds(state: &Arc<AppState>, owner: &str, body: &Value) -> WsResult<()> {
    check_legacy_imports(body)?;
    let agent = &body["agent"];
    let (_, did) = owners_agent(state, owner, agent["agent_id"].as_str()).await?;
    if agent["did"] != did {
        return Err(stale("the delegated Agent changed"));
    }
    let catalog = provider(json!({"op":"catalog"})).await?;
    for g in body["grants"].as_array().into_iter().flatten() {
        if g["id"] != g["contract"]["id"] || g["version"] != g["contract"]["version"] || !catalog.as_array().is_some_and(|cs| cs.contains(&g["contract"])) {
            return Err(denied(g));
        }
        if matches!(execution(&g["contract"])?, "external" | "transfer") {
            let binding = provider(json!({"op":"bind","id":g["id"],"version":g["version"],"binding":g["binding"]})).await?;
            if binding != g["binding"] || g["schedule"] == true {
                return Err(denied(g));
            }
        }
    }
    Ok(())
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
            if let Some(input) = spec["input"].as_str() {
                p.insert("input_id".into(), manifest["inputs"][input]["entity_id"].clone());
            }
            Value::Object(p)
        })
        .collect();
    json!({ "params": params, "commands": manifest["commands"], "confirm": manifest["confirm"] == true, "exclusive": manifest["exclusive"] })
}

fn listed(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The commands a release still needs an approval for. Of the devices a `resource` parameter chooses among, one approved
/// is enough: the others are not offered, and a call on them is refused.
fn unapproved<'a>(manifest: &'a Value, grants: &[Value]) -> Vec<&'a Value> {
    let chosen = |cmd: &Value| {
        let mut by = manifest["params"].as_object().into_iter().flatten().filter(|(_, s)| type_of(s) == "resource" && s["command"] == cmd["id"]).peekable();
        by.peek().is_some() && by.all(|(_, spec)| !choices(manifest, grants, spec).is_empty())
    };
    listed(&manifest["commands"]).iter().filter(|cmd| matching(grants, cmd).is_none() && !chosen(cmd)).collect()
}

/// The approved resources a `resource` parameter offers: the aliases the macro declares for its command, each with the
/// device it is bound to in this release.
fn choices(manifest: &Value, grants: &[Value], spec: &Value) -> Vec<Value> {
    let of = |cmd: &Value| {
        let b = &matching(grants, cmd)?["binding"];
        (spec["os"].is_null() || spec["os"] == b["os"]).then(|| json!({ "value": cmd["resource"], "name": if b["name"].is_null() { &b["runtime_id"] } else { &b["name"] }, "os": b["os"] }))
    };
    manifest["commands"].as_array().into_iter().flatten().filter(|c| c["id"] == spec["command"]).filter_map(of).collect()
}

/// The command a receipt is of, as it was started: the approved program with the arguments of this call filled in.
fn command_line(request: &Value) -> Option<String> {
    let (binding, args) = (&request["binding"], &request["args"]);
    let word = |v: &Value| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
    let mut line = vec![word(binding.get("program")?)];
    line.extend(binding["argv"].as_array()?.iter().map(|a| a["param"].as_str().map(|p| word(&args[p])).unwrap_or_else(|| word(a))));
    let quoted: Vec<String> = line.iter().map(|w| if w.is_empty() || w.contains(|c: char| c.is_whitespace() || c == '"') { json!(w).to_string() } else { w.clone() }).collect();
    let text = redact(&quoted.join(" "));
    Some(if text.chars().count() > 4000 { text.chars().take(4000).chain(['…']).collect() } else { text })
}

fn manifest_of(payload: &JsonMap) -> &Value {
    payload.get("program").map(|p| &p["manifest"]).unwrap_or(&Value::Null)
}

fn release_view(release: &Value, owner: bool) -> Value {
    let body = &release["body"];
    let manifest = &body["payload"]["program"]["manifest"];
    let mut contract = contract(manifest);
    for p in contract["params"].as_array_mut().into_iter().flatten().filter(|p| p["type"] == "resource") {
        p["choices"] = json!(choices(manifest, listed(&body["grants"]), p));
    }
    contract["can_schedule"] = body["can_schedule"].clone();
    for cmd in contract["commands"].as_array_mut().into_iter().flatten() {
        if let Some(g) = matching(body["grants"].as_array().map(Vec::as_slice).unwrap_or_default(), cmd) {
            cmd["effect"] = g["contract"]["effect"].clone();
            cmd["execution"] = json!(execution(&g["contract"]).ok());
            cmd["timeout_ms"] = g["binding"].get("timeout_ms").unwrap_or(&g["contract"]["timeout_ms"]).clone();
            if owner {
                cmd["binding"] = g["binding"].clone();
            }
        }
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
        "ok": true, "wish_id": wish_id, "title": payload.get("title"), "declared": has_commands(manifest), "manage": manage,
        "runner": match runner { Some(Runner::Owner) => Some("owner"), Some(Runner::Member) => Some("member"), None => None },
        "release": mine.as_ref().map(|r| release_view(r, owner)),
        "outdated": latest.as_ref().is_some_and(|r| r["body"]["payload"].as_object() != Some(&frozen_payload(&payload))),
    });
    if owner {
        v["draft"] = if has_commands(manifest) { contract(manifest) } else { Value::Null };
        if has_commands(manifest) {
            let (_, grants) = ws.command_grants()?;
            v["draft"]["missing"] = json!(unapproved(manifest, &grants));
        }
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
        "macro.list" => {
            with_ws(state, &ws_id, move |ws| {
                Ok(json!({ "ok": true, "macros": ws.macro_wishes(&c)?.iter().map(|e| macro_view(ws, &c, &e.entity_id)).collect::<WsResult<Vec<_>>>()? }))
            })
            .await
        }
        "macro.get" => {
            let w = wish_id()?;
            with_ws(state, &ws_id, move |ws| macro_view(ws, &c, &w)).await
        }
        "macro.commands" => command_settings(state, &ws_id, caller, None).await,
        "macro.grant" => command_settings(state, &ws_id, caller, Some(p)).await,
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

fn runnable(ws: &Workspace, caller: &Caller, wish_id: &str) -> WsResult<Value> {
    ws.read(caller, wish_id, None)?;
    let runner = ws.macro_runner(caller, wish_id)?.ok_or_else(|| {
        WsError::sub(
            Code::PermissionDenied,
            "NOT_RUNNER",
            "the owner has not let you run this macro: ask for the run permission on it",
        )
    })?;
    ws.active_release(wish_id, runner)?.ok_or_else(|| {
        WsError::sub(
            Code::InvalidOperation,
            "NOT_PUBLISHED",
            match runner {
                Runner::Owner => "publish this macro and approve its commands first",
                Runner::Member => "the owner has not opened this macro yet",
            },
        )
    })
}

async fn release_body(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller) -> WsResult<Value> {
    let (c, w, reviewed) = (caller.clone(), wish_id.to_string(), p.get("draft_digest").cloned());
    if p.get("bindings").is_some() || p.get("confirm_buckyos").is_some() {
        return Err(WsError::invalid_op("device bindings are no longer supported"));
    }
    let revision = p.get("revision").cloned();
    let (payload, source, current) = with_ws(state, ws_id, move |ws| {
        ws.require_macro_owner(&c)?;
        let payload = ws.read(&c, &w, None)?["content"]["payload"].as_object().cloned().unwrap_or_default();
        let program = payload.get("program").cloned().unwrap_or(Value::Null);
        if !has_commands(&program["manifest"]) {
            return Err(WsError::sub(Code::InvalidOperation, "NEEDS_CODING", "this wish has no background macro: code it first"));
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
        let (rev, current) = ws.command_grants()?;
        if revision.is_some_and(|r| r != rev) {
            return Err(stale("workspace grants changed"));
        }
        aiworkspace_core::wish::check_manifest(&program["manifest"])?;
        if program["digest"] != aiworkspace_core::wish::macro_digest(&source, &program["manifest"]) {
            return Err(stale("the source does not match the reviewed digest"));
        }
        Ok((frozen_payload(&payload), source, current))
    })
    .await?;
    let manifest = manifest_of(&payload);
    let mut grants = Vec::new();
    let mut asked = p.get("agent").and_then(Value::as_str);
    let mut schedule = manifest["confirm"] != true;
    if let Some(cmd) = unapproved(manifest, &current).first() {
        return Err(denied(cmd));
    }
    for cmd in listed(&manifest["commands"]) {
        let Some(g) = matching(&current, cmd) else { continue };
        if asked.is_some_and(|a| g["agent"] != a) {
            return Err(denied(cmd));
        }
        asked = g["agent"].as_str();
        let mut frozen = g.clone();
        frozen["max_calls"] = cmd["max_calls"].clone();
        schedule &= frozen["schedule"] == true;
        grants.push(frozen);
    }
    let (agent_id, did) = owners_agent(state, &caller.principal, asked).await?;
    let max = p["limits"]["max_concurrent"].as_u64().unwrap_or(1).clamp(1, MAX_CONCURRENT);
    let body = json!({"payload":payload,"source":source,"agent":{"agent_id":agent_id,"did":did},"can_schedule":schedule && !grants.is_empty(),"grants":grants,"limits":{"max_concurrent":max}});
    platform_holds(state, &caller.principal, &body).await?;
    Ok(body)
}

async fn writable(state: &Arc<AppState>, ws_id: &str, wish_id: &str, body: &Value) -> WsResult<()> {
    let agent = executor_caller(state, ws_id, body["agent"]["did"].as_str().unwrap_or("")).await;
    if !agent.is_agent() || agent.principal != body["agent"]["did"] {
        return Err(WsError::denied("a current Agent identity is required"));
    }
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
    Ok(ws
        .acl_data()?
        .entries
        .iter()
        .filter(|e| e.scope == wish_id && e.allow.has(Cap::Run))
        .map(|e| e.subject.clone())
        .collect())
}

fn open(ws: &mut Workspace, caller: &Caller, release_id: &str, subjects: Option<&Value>) -> WsResult<String> {
    ws.require_macro_owner(caller)?;
    let release = ws.release(release_id)?;
    let wish_id = release["wish_id"].as_str().unwrap_or("").to_string();
    ws.grants_hold(&release["body"], false)?;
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
        if p.get("trial").is_some() {
            return Err(WsError::invalid_op("a trial cannot be scheduled"));
        }
        let ready = resolve(state, ws_id, wish_id, p, caller, true).await?;
        if let Some(problem) = ready.problems.first() {
            return Err(WsError::sub(
                Code::InvalidOperation,
                "PARAM_REFUSED",
                problem["detail"].as_str().unwrap_or("the parameters are not complete").to_string(),
            )
            .with_data(problem.clone()));
        }
        params = json!({ "params": ready.params, "release_id":ready.release["release_id"], "timezone": p["timezone"] });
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
    revision: String,
    shown: Vec<Value>,
    records: Vec<(String, String, String)>,
    problems: Vec<Value>,
}

async fn resolve(state: &Arc<AppState>, ws_id: &str, wish_id: &str, p: &Value, caller: &Caller, scheduled: bool) -> WsResult<Resolved> {
    if ["targets", "bindings", "prefer", "token", "endpoint", "zone", "profile", "agent"]
        .iter()
        .any(|k| p.get(*k).is_some())
    {
        return Err(WsError::invalid_op("the caller cannot change the execution context"));
    }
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
    platform_holds(state, release["created_by"].as_str().unwrap_or(""), body).await?;
    let (c, w, frozen) = (caller.clone(), wish_id.to_string(), body.clone());
    let (revision, (params, shown, records, problems)) = with_ws(state, ws_id, move |ws| {
        ws.grants_hold(&frozen, scheduled)?;
        let current = released_payload(
            ws.read(&c, &w, None)?["content"]["payload"].as_object().unwrap_or(&JsonMap::new()),
            frozen["payload"].as_object().unwrap_or(&JsonMap::new()),
        );
        ws.read_ctx(|ctx| released_ready(ctx, &current))?;
        Ok((ws.command_grants()?.0, parameters(ws, &c, &manifest, &frozen["grants"], &given)?))
    })
    .await?;
    Ok(Resolved {
        release,
        revision,
        params,
        shown,
        records,
        problems,
    })
}

pub(super) fn released_ready(ctx: &dyn aiworkspace_core::model::ReadCtx, payload: &JsonMap) -> WsResult<()> {
    let pending = pending_inputs(ctx, payload)?;
    if !pending.is_empty() {
        return Err(WsError::sub(
            Code::InvalidOperation,
            "NEEDS_INPUT",
            "a data source this macro reads has no valid data yet: run it after the first sync",
        )
        .with_data(json!({ "missing_inputs": pending })));
    }
    refuse_unfit(macro_check(ctx, payload)?)
}

fn refuse_unfit(reasons: Vec<Value>) -> WsResult<()> {
    if reasons.is_empty() {
        return Ok(());
    }
    Err(WsError::sub(
        Code::InvalidOperation,
        "NEEDS_CODING",
        "the macro does not fit the tables it reads or writes: code it again and publish it",
    )
    .with_data(json!({ "reasons": reasons })))
}

type Parameters = (Map<String, Value>, Vec<Value>, Vec<(String, String, String)>, Vec<Value>);

fn parameters(ws: &Workspace, caller: &Caller, manifest: &Value, grants: &Value, given: &Map<String, Value>) -> WsResult<Parameters> {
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
        if type_of(spec) == "record" {
            let input = &manifest["inputs"][spec["input"].as_str().unwrap_or("")];
            let fields: Map<String, Value> = input["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| Some((f["name"].as_str()?.to_string(), f["field_id"].clone())))
                .collect();
            item.insert("input_id".into(), input["entity_id"].clone());
            item.insert("field_ids".into(), Value::Object(fields));
        }
        let offered = (type_of(spec) == "resource").then(|| choices(manifest, listed(grants), spec));
        if let Some(list) = &offered {
            item.insert("choices".into(), json!(list));
            if list.len() == 1 && value.is_none() {
                value = Some(list[0]["value"].clone());
            }
        }
        if value.is_none() {
            let from = spec["from"]
                .as_str()
                .and_then(|f| f.split_once('.'))
                .and_then(|(p, f)| rows.get(p).map(|r: &Value| r["fields"][f].clone()))
                .filter(|v| !v.is_null() && *v != json!(""));
            let from = from.map(|v| if matches!(type_of(spec), "integer") || v.is_string() { v } else { json!(v.to_string()) });
            value = from.or_else(|| spec.get("default").cloned());
        }
        match value {
            None if spec["optional"] == json!(true) => {}
            None => problems.push(json!({ "param": name, "code": "PARAM_MISSING", "detail": format!("parameter {name} is missing") })),
            Some(v) if offered.as_ref().is_some_and(|l| !l.iter().any(|c| c["value"] == v)) => {
                problems.push(json!({ "param": name, "code": "RESOURCE_UNAVAILABLE", "detail": format!("parameter {name}: {v} is not an approved device for this macro") }));
            }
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
    let mut request = json!({ "today": now[..10], "now": now, "timezone": p["timezone"].as_str().unwrap_or("UTC"), "params": r.params, "trigger": { "principal": trigger },
                              "release": { "version": r.release["version"], "trial": trial } });
    if let Some(e) = p.get("event").filter(|e| e.is_object()) {
        request["event"] = e.clone();
    }
    let mut v = json!({ "wish_id": wish_id, "stage": STAGE_RUN, "execution": { "mode": Mode::Delegated.as_str() }, "release_id": r.release["release_id"], "params": r.params, "records": r.records, "request": request });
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
    let r = resolve(state, ws_id, wish_id, p, caller, false).await?;
    writable(state, ws_id, wish_id, &r.release["body"]).await?;
    let manifest = &r.release["body"]["payload"]["program"]["manifest"];
    let owner = r.release["created_by"] == caller.principal;
    let view = release_view(&r.release, owner);
    let mut v = json!({"ok":true,"wish_id":wish_id,"release":view,"params":r.shown,"commands":view["commands"],"problems":r.problems,"ready":r.problems.is_empty()});
    if let Some(key) = exclusive_key(manifest, wish_id, &r.params) {
        let (c, trial) = (caller.clone(), r.release["state"] == json!("trial"));
        let running = with_ws(state, ws_id, move |ws| {
            Ok(if trial {
                None
            } else {
                ws.exclusive_run(&key)?.filter(|run| ws.wish_run(&c, run["run_id"].as_str().unwrap_or("")).is_ok())
            })
        })
        .await?;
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
            revision: r.revision.clone(),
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
    ws.grants_hold(&release["body"], run["scheduled"].is_number())?;
    if run["scheduled"].is_number()
        && !ws
            .schedule(run["wish_id"].as_str().unwrap_or(""))?
            .is_some_and(|s| s["state"] == "on" && s["release_id"] == release["release_id"])
    {
        return Err(stale("the schedule changed"));
    }
    let mut delegation = json!({"release_id":release["release_id"],"version":release["version"],"agent_id":release["body"]["agent"]["agent_id"],"commands":release["body"]["payload"]["program"]["manifest"]["commands"]});
    for k in ["trial", "scheduled"] {
        if let Some(v) = run.get(k) {
            delegation[k] = v.clone();
        }
    }
    let detail = json!({ "context": context, "exec": exec_record, "delegation": delegation, "dispatch": { "status": "waiting" } });
    ws.wish_run_create_with(caller, PROGRAM_XLLM, run, key, &Value::Null, &detail)
}

pub fn confirm_key(token: &str) -> String {
    format!("confirm/{token}")
}

pub async fn start(state: &Arc<AppState>, caller: &Caller, ws_id: &str, params: &Value) -> WsResult<Value> {
    if params["stage"] != STAGE_RUN
        || params["execution"]
            .as_object()
            .is_none_or(|o| o.keys().any(|k| !matches!(k.as_str(), "mode" | "confirm_token")))
    {
        return Err(stale("use only the confirmed execution context for the run stage"));
    }
    let token = params["execution"]["confirm_token"]
        .as_str()
        .ok_or_else(|| stale("confirm this run first (macro.prepare)"))?
        .to_string();
    let key = confirm_key(&token);
    let (c, k) = (caller.clone(), key.clone());
    if let Some(run_id) = with_ws(state, ws_id, move |ws| ws.wish_run_by_key(&c.principal, &k)).await? {
        return view(state, caller, ws_id, &run_id).await;
    }
    let confirmed = state
        .wish
        .confirmed(&token, (state.svc.clock)())
        .filter(|f| f.principal == caller.principal && f.ws_id == ws_id && params["wish_id"] == f.wish_id)
        .ok_or_else(|| stale("the confirmation expired: look at the run again and confirm it"))?;
    let (c, f) = (caller.clone(), confirmed.clone());
    let release = with_ws(state, ws_id, move |ws| still_confirmed(ws, &c, &f)).await?;
    platform_holds(state, release["created_by"].as_str().unwrap_or(""), &release["body"]).await?;
    writable(state, ws_id, &confirmed.wish_id, &release["body"]).await?;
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
        let trial = ws.release(&f.release_id).map_err(|_| stale("the trial was prepared again: confirm the new one"))?;
        if trial["state"] != "trial" || ws.read(caller, &f.wish_id, None)?["content"]["payload"]["program"]["digest"] != trial["body"]["payload"]["program"]["digest"] {
            return Err(stale("the trial draft has changed"));
        }
        trial
    } else {
        let current = runnable(ws, caller, &f.wish_id)?;
        if current["release_id"] != json!(f.release_id) {
            return Err(stale("the owner published another version of this macro: look at it again and confirm it"));
        }
        current
    };
    if ws.command_grants()?.0 != f.revision {
        return Err(stale("workspace grants changed after preview"));
    }
    ws.grants_hold(&release["body"], false)?;
    let manifest = &release["body"]["payload"]["program"]["manifest"];
    for (name, record, digest) in &f.records {
        let now = ws
            .macro_record(caller, manifest, &manifest["params"][name], record)
            .map_err(|_| stale("the record this run is about is gone or no longer readable"))?;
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
    let mut steps = Vec::new();
    for x in ws.run_steps(run["run_id"].as_str().unwrap_or(""))? {
        let full_receipt;
        let r = if x["action"] == "external.run" && x["result"]["file"].is_string() {
            full_receipt = ws.step_result(&x)?;
            &full_receipt
        } else {
            &x["result"]
        };
        let mut o = json!({"seq":x["seq"],"kind":x["kind"],"target":x["target"],"action":x["action"],"version":x["request"]["version"],
            "device":x["device"]["name"],"state":x["state"],"duration_ms":r["duration_ms"],"error":r["error"],
            "started_at":x["started_at"],"ended_at":x["ended_at"]});
        if manage {
            o["op_id"] = x["op_id"].clone();
            o["store_id"] = x["device"]["store_id"].clone();
        } else if matches!(x["action"].as_str(), Some("external.run" | "file.copy")) && r["error"].is_object() {
            o["error"] = json!({"code":r["error"]["code"]});
        }
        if x["action"] == "external.run" && r["result"].is_object() {
            let process = &r["result"];
            o["process_state"] = process["state"].clone();
            for k in ["exit_code", "signal", "duration_ms", "truncated", "stdout_truncated", "stderr_truncated"] {
                o[k] = process[k].clone();
            }
            if process["error"].is_object() {
                o["error"] = json!({"code":process["error"]["code"]});
                if manage {
                    o["error"]["detail"] = process["error"]["detail"].clone();
                }
            }
            if manage {
                o["command"] = json!(command_line(&x["request"]));
                o["stdout"] = process["stdout"].clone();
                o["stderr"] = process["stderr"].clone();
            }
        }
        if x["action"] == "file.copy" {
            let copy = if r["result"].is_object() { &r["result"] } else { r };
            o["bytes_copied"] = copy["bytes_copied"].clone();
            o["size"] = copy["size"].clone();
            if manage {
                o["source_store_id"] = x["device"]["source_store_id"].clone();
                o["sha256"] = x["request"]["args"]["sha256"].clone();
            }
        }
        steps.push(o);
    }
    v["steps"] = Value::Array(steps);
    if run["params"]["trial"] == json!(true) && run["state"] == json!("succeeded") {
        v["trial_results"] = run["candidate"]["results"].clone();
    }
    Ok(())
}

pub async fn pump(state: &Arc<AppState>, ws_id: &str, wish_id: &str) {
    let w = wish_id.to_string();
    let picked = with_ws(state, ws_id, move |ws| {
        let runs = ws.background_runs(&w)?;
        let waiting = |r: &Value| r["state"] == json!("queued") && r["detail"]["dispatch"]["status"] == json!("waiting");
        let mut busy = runs.iter().filter(|r| !waiting(r)).count() as u64;
        let mut out = Vec::new();
        for r in runs.iter().filter(|r| waiting(r)) {
            let release = ws.run_release(r)?.unwrap_or(Value::Null);
            if r["detail"]["cancel"].is_null() && busy >= release["body"]["limits"]["max_concurrent"].as_u64().unwrap_or(1) {
                continue;
            }
            if r["detail"]["cancel"].is_null() {
                if !at_work(ws, r["run_id"].as_str().unwrap_or(""))? {
                    if let Err(e) = check_legacy_imports(&release["body"]) {
                        revoke(ws, r, &e)?;
                        continue;
                    }
                }
                if let Err(e) = ws.release_holds(r) {
                    revoke(ws, r, &e)?;
                    continue;
                }
            }
            if r["detail"]["dispatch_count"].as_u64().unwrap_or(0) >= MAX_ATTEMPTS {
                if at_work(ws, r["run_id"].as_str().unwrap_or(""))? {
                    end_cancelled(ws, r)?;
                } else {
                    ws.wish_run_fail(
                        r["run_id"].as_str().unwrap_or(""),
                        &unavailable("DISPATCH_LIMIT", "the Agent did not claim the run").to_json(),
                        None,
                    )?;
                }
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
    ws.wish_run_set(
        &run_id,
        None,
        None,
        None,
        None,
        Some(&json!({ "dispatch_count":run["detail"]["dispatch_count"].as_u64().unwrap_or(0)+1,"dispatch": { "status": "sending", "at": ws.now() } })),
    )?;
    Ok(Dispatch {
        run_id,
        token,
        agent_id: release["body"]["agent"]["agent_id"].as_str().unwrap_or("").to_string(),
    })
}

fn send(state: &Arc<AppState>, ws_id: &str, wish_id: &str, d: Dispatch) {
    let (st, ws_id, wish_id) = (state.clone(), ws_id.to_string(), wish_id.to_string());
    tokio::spawn(async move {
        let sent = start_on_agent(
            &st,
            &d.agent_id,
            json!({ "workspace_id": ws_id, "run_id": d.run_id, "claim_token": d.token }),
        )
        .await;
        let failed = sent.is_err();
        let run_id = d.run_id.clone();
        let _ = with_ws(&st, &ws_id, move |ws| {
            let run = ws.wish_run(&Caller::internal(&ws.owner()?.unwrap_or_default()), &run_id)?;
            let at = ws.now();
            match sent {
                Ok(_) => ws.wish_run_set(&run_id, None, None, None, None, Some(&json!({ "dispatch": { "status": "dispatched", "at": at } }))),
                Err(e) if run["state"] == json!("queued") && run["detail"]["exec"]["attempt"].as_u64().unwrap_or(0) > 0 => {
                    let error = json!({ "code": "INTERRUPTED", "detail": format!("the Agent did not take the run back: {}", e.detail) });
                    ws.wish_run_set(
                        &run_id,
                        Some("interrupted"),
                        None,
                        None,
                        None,
                        Some(&json!({ "error": error, "progress": { "phase": "interrupted" }, "dispatch": { "status": "failed", "at": at, "detail": e.detail } })),
                    )
                }
                Err(e) if run["state"] == json!("queued") => {
                    ws.wish_run_fail(&run_id, &e.to_json(), Some(&json!({ "dispatch": { "status": "failed", "at": at, "detail": e.detail } })))
                }
                Err(e) => ws.wish_run_set(
                    &run_id,
                    None,
                    None,
                    None,
                    None,
                    Some(&json!({ "dispatch": { "status": "failed", "at": at, "detail": e.detail } })),
                ),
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
        let wish = run["params"]["wish_id"].as_str().unwrap_or("");
        ws.read(&trigger, wish, None)
            .map_err(|_| WsError::new(Code::RunRevoked, "the trigger no longer has read access"))?;
        let release = ws.run_release(run)?.ok_or_else(|| stale("missing release"))?;
        let m = &release["body"]["payload"]["program"]["manifest"];
        for record in run["params"]["records"].as_array().into_iter().flatten() {
            let spec = &m["params"][record[0].as_str().unwrap_or("")];
            let current = ws.macro_record(&trigger, m, spec, record[1].as_str().unwrap_or(""));
            if !current.is_ok_and(|v| v["digest"] == record[2]) {
                return Err(WsError::sub(Code::RunRevoked, "RECORD_CHANGED", "a selected record changed or is no longer visible"));
            }
        }
        match ws.macro_runner(&trigger, wish) {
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
    ws.wish_run_set(
        run_id,
        Some("interrupted"),
        None,
        None,
        None,
        Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })),
    )?;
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
                state.with_ws(ws_id, |ws| {
                    ws.wish_run_set(
                        run["run_id"].as_str().unwrap_or(""),
                        None,
                        None,
                        None,
                        None,
                        Some(&json!({ "cancel": { "at": ws.now(), "reason": reason } })),
                    )
                })?;
                answer["cancel"] = json!(true);
            }
        }
        return Ok(());
    }
    answer["cancel"] = json!(true);
    Ok(())
}

pub fn claimed(state: &Arc<AppState>, ws_id: &str, run: &Value, stage: &mut Value) -> WsResult<()> {
    if run["detail"]["cancel"].is_null() {
        trigger_holds(state, ws_id, run)?;
    }
    let (body, steps) = state.with_ws(ws_id, |ws| {
        let release = ws.run_release(run)?.ok_or_else(|| stale("missing release"))?;
        let grants = release["body"]["grants"].as_array().ok_or_else(|| stale("legacy run"))?;
        let mut steps = ws.run_steps(run["run_id"].as_str().unwrap_or(""))?;
        for step in &mut steps {
            step["key"] = step["step_key"].clone();
            step["grant"] = grants
                .iter()
                .find(|g| g["id"] == step["action"] && g["resource"] == step["target"])
                .cloned()
                .ok_or_else(|| denied(step))?;
        }
        Ok((release["body"].clone(), steps))
    })?;
    stage["grants"] = body["grants"].clone();
    stage["steps"] = json!(steps
        .into_iter()
        .filter(|s| s["kind"] == "command" && s["grant"]["contract"]["device"] == true && s["state"] == "started")
        .collect::<Vec<_>>());
    Ok(())
}

fn validate(request: &Value, result: Option<&Value>) -> WsResult<Value> {
    let mut q = json!({"op":"validate","id":request["id"],"version":request["version"],"binding":request["binding"],"args":request["args"],"trigger":request["trigger"]});
    if let Some(r) = result {
        q["op"] = json!("check");
        q["result"] = r.clone();
    }
    tokio::runtime::Handle::current().block_on(provider(q))
}

fn sanitized(value: &mut Value) {
    match value {
        Value::String(s) => *s = redact(s),
        Value::Array(list) => list.iter_mut().for_each(sanitized),
        Value::Object(obj) => obj.values_mut().for_each(sanitized),
        _ => {}
    }
}

pub fn step(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let run_id = s(p, "run_id")?;
    let attempt = p["attempt"].as_u64().ok_or_else(|| WsError::invalid_op("attempt required"))?;
    let current = |ws: &mut Workspace| {
        let run = ws.wish_run(caller, run_id)?;
        exec::check_executor(caller, &run)?;
        ws.wish_run_check_attempt(&run, attempt)?;
        if !is_delegated(&run) || run["state"] != "running" {
            return Err(WsError::invalid_op("only a running delegated macro has command steps"));
        }
        Ok(run)
    };
    let run = state.with_ws(ws_id, current)?;
    if p["phase"] == "progress" {
        let key = s(p, "key")?;
        trigger_holds(state, ws_id, &run)?;
        return state.with_ws(ws_id, |ws| {
            let run = current(ws)?;
            ws.release_holds(&run)?;
            if !run["detail"]["cancel"].is_null() {
                return Err(WsError::new(Code::RunCancelled, "the run is being cancelled"));
            }
            let step = ws.run_step(run_id, key)?.ok_or_else(|| denied(p))?;
            let size = p["size"].as_u64().ok_or_else(|| denied(p))?;
            let offset = p["bytes_copied"].as_u64().ok_or_else(|| denied(p))?;
            let req = &step["request"];
            if step["action"] != "file.copy"
                || offset > size
                || size > req["binding"]["max_bytes"].as_u64().unwrap_or(0)
                || req["args"]["size"].as_u64().is_some_and(|expected| expected != size)
            {
                return Err(denied(p));
            }
            ws.copy_progress(run_id, key, size, offset)?;
            Ok(json!({"ok":true}))
        });
    }
    if p["phase"] == "end" {
        let key = s(p, "key")?;
        let step = state
            .with_ws(ws_id, |ws| ws.run_step(run_id, key))?
            .ok_or_else(|| WsError::not_found("the step was not started"))?;
        if step["kind"] != "command" {
            return Err(denied(p));
        }
        let status = match p["state"].as_str() {
            Some(x @ ("done" | "unknown")) => x,
            _ => return Err(WsError::invalid_op("state is done or unknown")),
        };
        let raw = &p["result"];
        let mut result = json!({"duration_ms":raw["duration_ms"].as_u64()});
        if raw["error"].is_object() || status == "unknown" {
            if step["action"] == "file.copy" {
                result["size"] = step["result"]["size"].clone();
                result["bytes_copied"] = step["result"]["bytes_copied"].clone();
            }
            let code = raw["error"]["code"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
                .unwrap_or("COMMAND_FAILED");
            result["error"] = json!({"code":code,"detail":redact(&raw["error"]["detail"].as_str().unwrap_or("command outcome unavailable").chars().take(1000).collect::<String>())});
        } else {
            result["result"] = validate(&step["request"], Some(&raw["result"]))?;
            if matches!(step["action"].as_str(), Some("external.run" | "file.copy"))
                && (result["result"]["op_id"] != step["op_id"] || result["result"]["store_id"] != step["device"]["store_id"])
            {
                return Err(denied(p));
            }
            sanitized(&mut result["result"]);
        }
        let kept = state.with_ws(ws_id, |ws| {
            current(ws)?;
            ws.step_end(run_id, key, status, &result)
        })?;
        return Ok(json!({"ok":true,"state":status,"result":kept}));
    }
    let replay = p["phase"] == "replay";
    if (!replay && p["phase"] != "begin")
        || p["kind"] != "command"
        || p.as_object().is_none_or(|o| {
            o.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "phase" | "kind" | "workspace_id" | "run_id" | "attempt" | "id" | "version" | "resource" | "args" | "nth" | "store_id" | "source_store_id"
                )
            })
        })
    {
        return Err(denied(p));
    }
    if !run["detail"]["cancel"].is_null() {
        return Err(WsError::new(Code::RunCancelled, "the run is being cancelled"));
    }
    let (id, resource) = (s(p, "id")?, s(p, "resource")?);
    let release = state.with_ws(ws_id, |ws| ws.run_release(&run))?.ok_or_else(|| stale("missing release"))?;
    let body = &release["body"];
    let g = body["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|g| g["id"] == id && g["version"] == p["version"] && g["resource"] == resource)
        .filter(|_| chosen_resource(&body["payload"]["program"]["manifest"], &run["params"]["params"], id, resource))
        .ok_or_else(|| denied(p))?;
    let device = g["contract"]["device"] == true;
    let transfer = execution(&g["contract"])? == "transfer";
    if replay {
        if !device || p.get("store_id").is_some() || p.get("source_store_id").is_some() {
            return Err(denied(p));
        }
    } else if device != p["store_id"].is_string()
        || transfer != p.get("source_store_id").is_some()
        || transfer && !p["source_store_id"].as_str().is_some_and(|s| !s.is_empty() && s.len() <= 256)
        || p["store_id"].as_str().is_some_and(|s| s.len() > 256 || s.is_empty() && id != "external.run")
    {
        return Err(denied(p));
    }
    let nth = p["nth"].as_u64().ok_or_else(|| WsError::invalid_op("nth required"))?;
    let trigger = if run["params"]["scheduled"].is_number() { "schedule" } else { "manual" };
    if !p["args"].is_object() || p["args"].to_string().len() > 1024 * 1024 {
        return Err(WsError::invalid_op("command args must be an object up to 1 MiB"));
    }
    let request = json!({"id":id,"version":g["version"],"binding":g["binding"],"args":p["args"],"trigger":trigger,"identity":g["did"],"workspace_id":ws_id,"run_id":run_id});
    if !replay && validate(&request, None)?["contract"] != g["contract"] {
        return Err(denied(p));
    }
    let (agent, did) = tokio::runtime::Handle::current().block_on(owners_agent(state, release["created_by"].as_str().unwrap_or(""), g["agent"].as_str()))?;
    if g["did"] != did || g["agent"] != agent {
        return Err(denied(p));
    }
    trigger_holds(state, ws_id, &run)?;
    tokio::runtime::Handle::current().block_on(writable(state, ws_id, s(&run["params"], "wish_id")?, body))?;
    let key = format!("{}#{nth}", step_digest("command", resource, id, &p["args"]));
    let device = json!({"runtime_id":g["binding"]["runtime_id"],"name":g["binding"]["name"],"store_id":p["store_id"],"source_store_id":p["source_store_id"],"identity":did});
    let step = StepRequest {
        key: &key,
        attempt,
        kind: "command",
        target: resource,
        action: id,
        device: &device,
        request: &request,
        max_calls: g["max_calls"].as_u64(),
    };
    let mut v = state.with_ws(ws_id, |ws| {
        let run = current(ws)?;
        if !run["detail"]["cancel"].is_null() {
            return Err(WsError::new(Code::RunCancelled, "the run is being cancelled"));
        }
        ws.release_holds(&run)?;
        if replay {
            match ws.run_step(run_id, &key)? {
                None => return Ok(json!({"state":"absent"})),
                Some(previous) if previous["state"] == "started" => return Err(stale("settle the pending operation before replay")),
                _ => {}
            }
        } else {
            check_legacy_imports(body)?;
        }
        ws.step_begin(run_id, &step)
    })?;
    v["key"] = json!(key);
    v["target"] = json!(resource);
    v["grant"] = g.clone();
    v["device"] = device;
    Ok(v)
}

pub fn interrupted(state: &Arc<AppState>, ws_id: &str, run: &Value, error: &Value) -> WsResult<()> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    state.with_ws(ws_id, |ws| {
        ws.wish_run_set(
            run_id,
            Some("interrupted"),
            None,
            None,
            None,
            Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })),
        )
    })
}

pub fn cancelled(state: &Arc<AppState>, ws_id: &str, run: &Value) -> WsResult<()> {
    state.with_ws(ws_id, |ws| end_cancelled(ws, run))
}

pub(super) fn end_cancelled(ws: &mut Workspace, run: &Value) -> WsResult<()> {
    let run_id = run["run_id"].as_str().unwrap_or("");
    let open = ws.run_steps(run_id)?.iter().filter(|x| x["kind"] == "command" && x["state"] != json!("done")).count();
    if open > 0 {
        let error = unavailable(
            "OUTCOME_UNKNOWN",
            format!("the run was cancelled, but it is not known whether {open} of its steps ended on the device: check the device"),
        )
        .to_json();
        return ws.wish_run_set(
            run_id,
            Some("interrupted"),
            None,
            None,
            None,
            Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })),
        );
    }
    let reason = run["detail"]["cancel"]["reason"].clone();
    let error = if reason.is_null() {
        json!({ "code": "RUN_CANCELLED", "detail": "Cancelled" })
    } else {
        json!({ "code": "RUN_REVOKED", "sub_code": reason["code"], "detail": reason["detail"] })
    };
    ws.wish_run_set(
        run_id,
        Some("cancelled"),
        None,
        None,
        None,
        Some(&json!({ "error": error, "progress": { "phase": "cancelled" } })),
    )
}

fn at_work(ws: &Workspace, run_id: &str) -> WsResult<bool> {
    Ok(ws.steps_unsettled(run_id)?.iter().any(|x| x["kind"] == "command"))
}

fn waits(run: &Value) -> bool {
    run["detail"]["cancel"].is_null()
        && (run["state"] == json!("queued")
            || run["state"] == json!("interrupted") && !matches!(run["detail"]["error"]["sub_code"].as_str(), Some("OUTCOME_UNKNOWN" | "LEGACY_RELEASE")))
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
        ws.wish_run_set(
            run_id,
            Some("cancelled"),
            None,
            None,
            None,
            Some(&json!({ "progress": { "phase": "cancelled" }, "cancel": { "at": ws.now(), "by": caller.principal } })),
        )?;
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
            ws.wish_run_set(
                run_id,
                None,
                None,
                None,
                None,
                Some(&json!({ "progress": progress, "cancel": { "at": ws.now(), "by": caller.principal } })),
            )?;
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
            return Err(WsError::invalid_op("only an interrupted background macro can be resumed"));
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
        ws.wish_run_set(
            &r,
            Some("validating"),
            None,
            None,
            None,
            Some(&json!({ "error": Value::Null, "overwrite": overwrite, "progress": { "phase": "applying" } })),
        )?;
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
                    ws.wish_run_fail(
                        &run_id,
                        &unavailable("NOT_DISPATCHED", "no Agent took the run within a day: nothing was started").to_json(),
                        None,
                    )?;
                } else if run["detail"]["error"]["sub_code"] != json!("OUTCOME_UNKNOWN") {
                    let error = unavailable("OUTCOME_UNKNOWN", "the run stopped halfway and no Agent took it back within a day: check the device").to_json();
                    ws.wish_run_set(
                        &run_id,
                        Some("interrupted"),
                        None,
                        None,
                        None,
                        Some(&json!({ "error": error, "progress": { "phase": "interrupted" } })),
                    )?;
                }
                continue;
            }
            if unanswered || stopped {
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
        if !ws.background_runs(&w)?.is_empty() {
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
    let resolved = resolve(state, ws_id, &wish_id, &json!({ "params": asked["params"] }), &caller, true).await;
    let (st, w) = (state.clone(), wish_id.clone());
    let timezone = asked["timezone"].clone();
    let reason = match &resolved {
        Ok(r) => r.problems.first().map(|p| json!({ "code": p["code"], "detail": p["detail"] })).unwrap_or(Value::Null),
        Err(e) => json!({ "code": e.sub.unwrap_or(e.code.as_str()), "detail": e.detail }),
    };
    if !reason.is_null() {
        return with_ws(state, ws_id, move |ws| ws.schedule_note(&w, window, None, &reason, false)).await;
    }
    let ready = resolved?;
    if ready.release["release_id"] != schedule["release_id"] {
        return Ok(());
    }
    let mut run = run_params(&st, &wish_id, &owner, &ready, &json!({ "timezone": timezone }));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incompatible_releases_stop_before_the_producer() {
        let release = |ids: &[&str]| json!({"grants":ids.iter().map(|id| json!({"id":id,"version":1})).collect::<Vec<_>>()});
        for ids in [
            ["github.bundle", "coding.project"],
            ["github.candidate", "coding.test"],
            ["coding.develop", "github.accept"],
        ] {
            let error = check_legacy_imports(&release(&ids)).unwrap_err();
            assert_eq!(error.sub, Some("COMMAND_REBIND_REQUIRED"));
        }
        for ids in [
            ["github.issues", "github.status"],
            ["github.candidate", "file.copy"],
            ["external.run", "coding.project"],
        ] {
            check_legacy_imports(&release(&ids)).unwrap();
        }
    }
}
