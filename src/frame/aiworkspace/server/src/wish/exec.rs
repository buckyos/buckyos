//! The execution model of a wish run (内核架构改进 §9, D14–D16, D22, D23, M3; 浏览器优先): every run binds an
//! explicit execution context; an executor outside the service — the browser (local) or an Agent of the
//! account that starts it (hosted, 2026-11-16) — claims the run, keeps a lease alive, works on the service's
//! stage and reports when done; the service plans what the stage collected and writes it (许愿格交互升级 §3.3).

use super::stages;
use crate::AppState;
use aiworkspace_core::canonical::sha256_hex;
use aiworkspace_core::value::format_utc_ms;
use aiworkspace_core::{Code, WsError, WsResult};
use aiworkspace_store::workspace::{random_id, Caller, CallerClass, Workspace};
use serde_json::{json, Value};
use std::sync::Arc;

/// Where a run executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Local,
    Hosted,
    Delegated,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "local" => Some(Mode::Local),
            "hosted" => Some(Mode::Hosted),
            "delegated" => Some(Mode::Delegated),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Local => "local",
            Mode::Hosted => "hosted",
            Mode::Delegated => "delegated",
        }
    }
}

/// A run's context lasts this long: an attempt reporting after it is refused.
pub(super) const CONTEXT_TTL_MS: i64 = 24 * 3_600_000;

/// The Agent a hosted run is handed to (2026-11-16): one of the starter's own — `requested` (its DID or AgentId), or the
/// only one the starter has. Only an account has Agents. `(AgentId, DID)`.
pub async fn starters_agent(state: &Arc<AppState>, caller: &Caller, requested: Option<&str>) -> WsResult<(String, String)> {
    let missing = |what: &str| WsError::new(Code::ExecutionContextMissing, format!("the run cannot be started: {what}"));
    if !matches!(caller.class, CallerClass::Account { .. }) {
        return Err(missing("a hosted run is executed by an Agent of the account that starts it, and this caller is no account"));
    }
    let mine = state.auth.agents_of(&caller.principal).await.map_err(|e| WsError::new(Code::DependencyUnavailable, format!("your Agents could not be read: {e}")))?;
    let mine: Vec<(String, String)> = mine.into_iter().map(|a| (a.agent_id, a.did)).collect();
    let Some(asked) = requested.map(str::trim).filter(|a| !a.is_empty()) else {
        return match mine.len() {
            1 => Ok(mine.into_iter().next().unwrap()),
            0 => Err(missing("you have no Agent to execute it; run it in this browser")),
            _ => Err(missing("you have several Agents: name the one to execute it (execution.agent)")
                .with_data(json!({ "agents": mine.iter().map(|(id, did)| json!({ "agent_id": id, "did": did })).collect::<Vec<_>>() }))),
        };
    };
    let id = name_lib::DID::from_str(asked).ok().and_then(|d| buckyos_api::AgentId::from_agent_did(&d).ok()).map(|a| a.to_string());
    mine.into_iter()
        .find(|(agent, did)| did == asked || agent == asked || id.as_deref() == Some(agent.as_str()))
        .ok_or_else(|| WsError::denied(format!("{asked} is not one of your Agents")))
}

/// The execution context of a new run (§9.6): who triggers, who executes, where, whose AI and compute
/// resources, the task configuration it binds (D16) and the outputs it may write. Anything that cannot be
/// named is `EXECUTION_CONTEXT_MISSING` — never the service's or another user's identity. `agent`: the starter's
/// Agent a hosted run is handed to ([`starters_agent`]).
pub fn execution_context(ws: &Workspace, caller: &Caller, wish_id: &str, payload: &Value, mode: Mode, aicc: &Value, agent: Option<&(String, String)>) -> WsResult<Value> {
    let missing = |what: &str| WsError::new(Code::ExecutionContextMissing, format!("the run cannot be started: {what}"));
    if caller.principal.is_empty() {
        return Err(missing("no trigger identity"));
    }
    if !aicc["user_id"].as_str().is_some_and(|u| !u.is_empty()) {
        return Err(missing("no AI resource attribution"));
    }
    let (executor, compute) = match mode {
        Mode::Local => (json!({ "kind": "browser", "principal": caller.principal }), json!({ "principal": caller.principal, "kind": "browser" })),
        Mode::Hosted | Mode::Delegated => {
            let (agent, did) = agent.ok_or_else(|| missing("no Agent to execute it"))?;
            (json!({ "kind": "agent", "principal": agent, "did": did, "owner": caller.principal }), json!({ "principal": caller.principal, "kind": "agent" }))
        }
    };
    let payload_map = payload.as_object().cloned().unwrap_or_default();
    let contract: Vec<Value> = if aiworkspace_core::wish::is_agent_only(&payload_map) {
        payload["program"]["manifest"]["results"].as_object().into_iter().flatten().map(|(n, r)| json!({ "name": n, "type": r["type"] })).collect()
    } else {
        payload["analysis"]["output_contract"]["results"].as_array().map(|a| a.iter().map(|r| json!({ "name": r["name"], "type": r["type"] })).collect()).unwrap_or_default()
    };
    Ok(json!({
        "trigger": caller.principal,
        // the class the trigger signed in as: the service acts for it later as the same kind of caller (权限需求 R14)
        "trigger_identity": caller.identity_json(),
        "executor": executor,
        "location": mode.as_str(),
        "ai": aicc,
        "compute": compute,
        // what the delegation binds (D16): the task as confirmed — prompt, knowledge, refinements, executor
        // configuration, inputs and contract — not the program a run writes back itself
        "task": { "wish_id": wish_id, "digest": aiworkspace_core::wish::basis_digest(&payload_map)[..32].to_string() },
        "outputs": { "container_id": payload["output"]["container_id"], "surface_id": payload["output"]["surface_id"], "name": payload["output"]["name"], "results": contract },
        "expires_at": format_utc_ms(now_ms(ws) + CONTEXT_TTL_MS),
    }))
}

fn now_ms(ws: &Workspace) -> i64 {
    (ws.clock)()
}

/// Whether `caller` is the executor a run's context names: the principal itself, or — a hosted run names the Agent by
/// its AgentId — that Agent's session (its DID, or the app it signs in as).
fn is_executor(caller: &Caller, named: &str) -> bool {
    if named.is_empty() {
        return false;
    }
    if caller.principal == named {
        return true;
    }
    caller.is_agent()
        && (caller.app_id.as_deref() == Some(named)
            || name_lib::DID::from_str(&caller.principal).ok().and_then(|d| buckyos_api::AgentId::from_agent_did(&d).ok()).is_some_and(|a| a.as_str() == named))
}

/// The executor record a new run starts with; the claim token leaves the service once, in the
/// `proc.start` answer (local) or the Agent's goal (hosted).
pub fn new_exec_record(mode: Mode) -> (Value, Option<String>) {
    let token = random_id("ct_");
    (json!({ "mode": mode.as_str(), "attempt": 0, "claim_hash": sha256_hex(token.as_bytes()) }), Some(token))
}

/// `proc.claim { run_id, claim_token, executor? }`: the attempt, its run token and lease, and the stage the executor
/// works on (`stage`: a model stage's prompts, tools, model and budget; or the stored macro to run).
pub fn claim(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let run_id = p.get("run_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("run_id required"))?;
    let token = p.get("claim_token").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("claim_token required"))?;
    let executor = json!({ "principal": caller.principal, "kind": caller.kind.clone().unwrap_or_else(|| "session".into()), "detail": p.get("executor").cloned().unwrap_or(Value::Null) });
    let (mut claimed, program) = state.with_ws(ws_id, |ws| {
        let run = ws.wish_run(caller, run_id)?;
        if run["detail"]["context"]["expires_at"].as_str().is_some_and(|e| e < ws.now().as_str()) {
            return Err(WsError::new(Code::RunRevoked, "the run's execution context expired"));
        }
        // only the executor the context names claims (权限需求 S6): the starter's Agent a hosted run was handed to, whoever
        // started a local one — a leaked claim token alone is not enough
        let named = run["detail"]["context"]["executor"]["principal"].as_str().unwrap_or("");
        if !is_executor(caller, named) {
            return Err(WsError::denied("this run is executed by another principal"));
        }
        Ok((ws.wish_run_claim(run_id, token, &executor)?, run["program"].as_str().unwrap_or("").to_string()))
    })?;
    if program == super::PROGRAM_XLLM {
        // the run's own principal opens the stage: what the executor may read is what the trigger may
        let run = state.with_ws(ws_id, |ws| ws.wish_run(caller, run_id))?;
        if super::macros::is_delegated(&run) && !run["detail"]["cancel"].is_null() {
            let mut stage = json!({ "cancel": true });
            super::macros::claimed(state, ws_id, &run, &mut stage)?;
            claimed["stage"] = stage;
            return Ok(claimed);
        }
        let as_run = tokio::runtime::Handle::current().block_on(super::delegated(state, ws_id, &run));
        match stages::host_open(state, &as_run, ws_id, run_id) {
            Ok(mut stage) => {
                if super::macros::is_delegated(&run) {
                    super::macros::claimed(state, ws_id, &run, &mut stage)?;
                }
                claimed["stage"] = stage
            }
            Err(e) => {
                let _ = state.with_ws(ws_id, |ws| ws.wish_run_fail(run_id, &e.to_json(), None));
                return Err(e);
            }
        }
    }
    Ok(claimed)
}

/// The open stage of a run an outside executor works on, for its executor only.
fn hosted_stage(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<(Arc<super::StageState>, String, u64)> {
    let run_id = p.get("run_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("run_id required"))?.to_string();
    let attempt = p.get("attempt").and_then(Value::as_u64).ok_or_else(|| WsError::invalid_op("attempt required"))?;
    state.with_ws(ws_id, |ws| {
        let run = ws.wish_run(caller, &run_id)?;
        check_executor(caller, &run)?;
        ws.wish_run_check_attempt(&run, attempt)?;
        super::macros::stage_open(ws, &state.wish, &run)
    })?;
    let st = state.wish.hosted(&run_id).ok_or_else(|| WsError::invalid_op("the run has no open stage: claim it first"))?;
    Ok((st, run_id, attempt))
}

/// `proc.tool { run_id, attempt, name, args }`.
pub async fn tool(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let (st, c, w, body) = (state.clone(), caller.clone(), ws_id.to_string(), p.clone());
    let (stage, _, _) = tokio::task::spawn_blocking(move || hosted_stage(&st, &c, &w, &body)).await.map_err(|e| WsError::io(e.to_string()))??;
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("name required"))?;
    if stage.released && name != "sql" {
        return Err(WsError::denied("delegated command macros may only use the snapshot SQL tool"));
    }
    if name == "command_preview" {
        let a = &p["args"];
        return Ok(match buckyos_api::aiws_command::invoke(json!({ "op": "preview", "name": a["name"], "args": a["args"] })).await {
            Ok(_) => json!({"ok":true,"status":"ok","simulated":true}),
            Err(e) => json!({"ok":true,"status":"error","text":e["message"],"code":e["code"]}),
        });
    }
    Ok(stages::host_tool(&stage, name, p.get("args").unwrap_or(&Value::Null)).await)
}

/// `proc.program { run_id, attempt, source, results?, log?, files? }`.
pub fn program(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let (stage, _, _) = hosted_stage(state, caller, ws_id, p)?;
    let source = p.get("source").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("source required"))?;
    stages::host_program(&stage, source, p.get("results").filter(|r| r.is_object()), p.get("log").and_then(Value::as_str).unwrap_or(""), p.get("files").unwrap_or(&Value::Null))
}

/// `proc.files { run_id, attempt }`: the stage directory; over the snapshot budget the run fails (`SNAPSHOT_TOO_LARGE`).
pub fn files(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let (stage, run_id, attempt) = hosted_stage(state, caller, ws_id, p)?;
    match stages::host_files(&stage) {
        Err(e) if e.sub == Some("SNAPSHOT_TOO_LARGE") => {
            let _ = state.with_ws(ws_id, |ws| ws.wish_run_fail(&run_id, &e.to_json(), Some(&json!({ "progress": { "attempt": attempt } }))));
            state.wish.drop_hosted(&run_id);
            state.wish.unregister(&run_id);
            Err(e)
        }
        other => other,
    }
}

/// `proc.heartbeat { run_id, attempt, progress? }`.
pub fn heartbeat(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let run_id = p.get("run_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("run_id required"))?;
    let attempt = p.get("attempt").and_then(Value::as_u64).ok_or_else(|| WsError::invalid_op("attempt required"))?;
    let (run, mut v) = state.with_ws(ws_id, |ws| {
        let run = ws.wish_run(caller, run_id)?;
        check_executor(caller, &run)?;
        ws.wish_run_check_attempt(&run, attempt)?;
        super::macros::stage_open(ws, &state.wish, &run)?;
        let v = ws.wish_run_heartbeat(run_id, attempt, p.get("progress").filter(|_| run["detail"]["cancel"].is_null()))?;
        Ok((run, v))
    })?;
    super::macros::heartbeat(state, ws_id, &run, &mut v)?;
    note_progress(state, run_id, p.get("progress"));
    Ok(v)
}

/// What the executor says about its progress also reaches the live view of a run with an open stage. Whether it is
/// waiting for its model is the executor's word each time: a report without it means it is not.
fn note_progress(state: &Arc<AppState>, run_id: &str, progress: Option<&Value>) {
    if let (Some(active), Some(o)) = (state.wish.active(run_id), progress.and_then(Value::as_object)) {
        let mut p = active.progress.lock().unwrap();
        for (k, v) in o {
            p[k] = v.clone();
        }
        if o.get("waiting_model") != Some(&json!(true)) {
            if let Some(m) = p.as_object_mut() {
                m.remove("waiting_model");
            }
        }
    }
}

/// `proc.report { run_id, attempt, progress? | error? | finished | analysis, usage? }`: the executor's word. `finished`:
/// what the stage collected (the macro's trial or real run) is planned and written; an `analysis` (an analyze run whose
/// analysis was made elsewhere, 第一期 §2.9) is validated like `submit_analysis`. `usage` (`{ model, input_tokens,
/// output_tokens, calls }` of the executor's model loop, §2.9) goes into the run and its record. Results are never
/// reported directly: they come from the macro (`proc.program`).
pub fn report(state: &Arc<AppState>, caller: &Caller, ws_id: &str, p: &Value) -> WsResult<Value> {
    let run_id = p.get("run_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("run_id required"))?.to_string();
    let attempt = p.get("attempt").and_then(Value::as_u64).ok_or_else(|| WsError::invalid_op("attempt required"))?;
    if p.get("results").is_some() {
        return Err(WsError::invalid_op("results come from the macro: hand in its run with proc.program, then report finished"));
    }
    if p["cancelled"] == json!(true) || p["interrupted"] == json!(true) {
        let run = state.with_ws(ws_id, |ws| {
            let run = ws.wish_run(caller, &run_id)?;
            check_executor(caller, &run)?;
            ws.wish_run_check_attempt(&run, attempt)?;
            if !super::macros::is_delegated(&run) || run["state"] != json!("running") {
                return Err(WsError::invalid_op("only a running delegated run is reported cancelled or interrupted"));
            }
            Ok(run)
        })?;
        if p["cancelled"] == json!(true) {
            super::macros::cancelled(state, ws_id, &run)?;
        } else {
            super::macros::interrupted(state, ws_id, &run, &p["error"])?;
        }
        state.wish.drop_hosted(&run_id);
        state.wish.unregister(&run_id);
        super::macros::after(state, ws_id, run["params"]["wish_id"].as_str().unwrap_or(""));
        return Ok(json!({ "ok": true, "run_id": run_id }));
    }
    if p.get("finished") == Some(&json!(true)) {
        hosted_stage(state, caller, ws_id, p)?;
    }
    let has_analysis = p.get("analysis").is_some_and(Value::is_object);
    let usage = p.get("usage").filter(|u| u.is_object()).map(|u| {
        let keep = |k: &str, ok: fn(&Value) -> bool| u.get(k).filter(|v| ok(v)).map(|v| (k.to_string(), v.clone()));
        Value::Object([keep("model", |v| v.as_str().is_some_and(|s| s.len() <= 256)), keep("input_tokens", |v| v.as_u64().is_some()), keep("output_tokens", |v| v.as_u64().is_some()), keep("calls", |v| v.as_u64().is_some())]
            .into_iter().flatten().collect())
    });
    let (c, rid, body) = (caller.clone(), run_id.clone(), p.clone());
    let provided = state.with_ws(ws_id, move |ws| {
        let run = ws.wish_run(&c, &rid)?;
        check_executor(&c, &run)?;
        ws.wish_run_check_attempt(&run, attempt)?;
        if !matches!(run["state"].as_str(), Some("running")) {
            return Err(WsError::invalid_op(format!("run is {}", run["state"].as_str().unwrap_or("?"))));
        }
        if let Some(u) = &usage {
            ws.wish_run_set(&rid, None, None, None, None, Some(&json!({ "usage": u })))?;
        }
        let failure = body.get("error").filter(|e| !e.is_null());
        // Cancellation can be accepted while the executor is preparing its final report.
        // Settle it under the same lock as the attempt check, including unknown device outcomes.
        if (failure.is_some() || body["finished"] == true) && super::macros::is_delegated(&run) && !run["detail"]["cancel"].is_null() {
            super::macros::end_cancelled(ws, &run)?;
            return Ok(None);
        }
        if let Some(err) = failure {
            ws.wish_run_fail(&rid, err, Some(&json!({ "progress": { "attempt": attempt } })))?;
            return Ok(None);
        }
        if body.get("finished") == Some(&json!(true)) {
            // the executor worked on the service's stage: what it collected is the candidate
            ws.wish_run_set(&rid, Some("validating"), None, None, None, Some(&json!({ "exec": merge_exec_field(&run["detail"]["exec"], json!({ "provided": { "attempt": attempt, "stage_host": true } })), "progress": { "phase": "validating", "attempt": attempt } })))?;
            return Ok(Some(json!({ "stage_host": true })));
        }
        if !has_analysis {
            let mut progress = body.get("progress").cloned().unwrap_or_else(|| json!({ "phase": "running" }));
            progress["attempt"] = json!(attempt);
            ws.wish_run_heartbeat(&rid, attempt, Some(&progress))?;
            return Ok(Some(json!({ "progress": progress })));
        }
        if run["params"]["stage"] != json!(aiworkspace_core::wish::STAGE_ANALYZE) {
            return Err(WsError::invalid_op("an analysis is reported by an analyze run"));
        }
        let provided = json!({ "attempt": attempt, "analysis": body["analysis"] });
        ws.wish_run_set(&rid, Some("validating"), None, None, None, Some(&json!({ "exec": merge_exec_field(&run["detail"]["exec"], json!({ "provided": provided.clone() })), "progress": { "phase": "validating", "attempt": attempt } })))?;
        Ok(Some(provided))
    })?;
    if let Some(provided) = provided.as_ref().filter(|v| v.get("progress").is_none()) {
        let run = state.with_ws(ws_id, |ws| ws.wish_run(caller, &run_id))?;
        let as_run = tokio::runtime::Handle::current().block_on(super::delegated(state, ws_id, &run));
        let (st, ws, rid) = (state.clone(), ws_id.to_string(), run_id.clone());
        if provided["stage_host"] == json!(true) {
            let stage = state.wish.hosted(&run_id).ok_or_else(|| WsError::invalid_op("the run has no open stage: claim it first"))?;
            if let Some(said) = p.get("summary").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) {
                *stage.said.lock().unwrap() = Some(said.chars().take(2000).collect());
            }
            tokio::runtime::Handle::current().spawn(async move {
                stages::drive_host(st, as_run, ws, rid, stage).await;
            });
        } else {
            // an analysis made elsewhere: validated and planned like the model's own
            state.wish.drop_hosted(&run_id);
            let active = state.wish.register(&run_id);
            tokio::runtime::Handle::current().spawn(async move {
                stages::drive(st, as_run, ws, rid, active).await;
            });
        }
    } else if provided.is_none() {
        state.wish.drop_hosted(&run_id);
        state.wish.unregister(&run_id);
        let run = state.with_ws(ws_id, |ws| ws.wish_run(caller, &run_id))?;
        if super::macros::is_delegated(&run) {
            super::macros::after(state, ws_id, run["params"]["wish_id"].as_str().unwrap_or(""));
        }
    } else {
        note_progress(state, &run_id, p.get("progress"));
    }
    state.with_ws(ws_id, |ws| {
        let run = ws.wish_run(caller, &run_id)?;
        super::view_for(ws, caller, &state.wish, &run, false)
    })
}

fn merge_exec_field(old: &Value, mut patch: Value) -> Value {
    if let (Some(o), Some(n)) = (old.as_object(), patch.as_object_mut()) {
        for (k, v) in o {
            n.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    patch
}

/// Only the run's executor speaks for it: the run token's holder, or a session of the run's own
/// principal (the browser that started a local run) or of the Agent a hosted run was handed to.
pub(super) fn check_executor(caller: &Caller, run: &Value) -> WsResult<()> {
    if caller.kind.as_deref() == Some("run") {
        if caller.run_scope.as_deref() != run["run_id"].as_str() {
            return Err(WsError::denied("this run token belongs to another run"));
        }
        return Ok(());
    }
    // the executor the context names, as `proc.claim` judged it (an Agent named by its AgentId signs in with its DID)
    let named = run["detail"]["context"]["executor"]["principal"].as_str().unwrap_or("");
    if is_executor(caller, named) || run["principal"] == json!(caller.principal) && !super::macros::is_delegated(run) {
        return Ok(());
    }
    Err(WsError::denied("only the run's executor reports on it"))
}

/// A local or hosted run whose lease ran out is `interrupted` the moment it is read (D15).
pub fn expire_if_due(ws: &mut Workspace, run: &Value) -> WsResult<bool> {
    ws.wish_run_expire_lease(run)
}

/// Hosted dispatch (D23, T3-5; 2026-11-16): the starter's Agent gets a Goal with the run reference and its claim
/// token, and is activated. Without a Zone runtime (standalone, tests) the run stays claimable and the
/// dispatch is recorded as `unavailable`.
pub async fn dispatch_hosted(ws_id: &str, run_id: &str, claim_token: &str, context: &Value, session: &str) -> Value {
    let agent = context["executor"]["principal"].as_str().unwrap_or("").to_string();
    let owner = context["executor"]["owner"].as_str().unwrap_or("").to_string();
    let objective = format!(
        "Execute AI Workspace run {run_id} of workspace {ws_id} (wish {}), started by {owner}, who you work for. Follow the `aiworkspace_run` command manual: claim the run with \
         `buckyos aiws run-claim --workspace {ws_id} --run {run_id} --claim-token {claim_token}`, read its stage (analyze, code: write and trial-run the macro, \
         run: run the stored macro) and inputs, hand macro runs in with `buckyos aiws run-program`, end with `buckyos aiws run-report --finished`, \
         and keep the lease alive with `buckyos aiws run-heartbeat` while you work. Resources: {owner}'s.",
        context["task"]["wish_id"].as_str().unwrap_or("")
    );
    match dispatch_goal(&agent, &owner, run_id, &objective, session).await {
        Ok(goal) => json!({ "status": "dispatched", "agent_id": agent, "goal": goal, "at": format_utc_ms(now_wall()) }),
        Err(e) => json!({ "status": "unavailable", "agent_id": agent, "detail": e, "at": format_utc_ms(now_wall()) }),
    }
}

fn now_wall() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// `goals.create` + `goals.activate` on the Agent's OpenDAN service (its AgentSpec binding names the service).
/// The Agent serves its kRPC at `/kapi/<agent_id>` behind the node gateway (the scheduler routes it by the Agent's id), and
/// takes requests from its owner only: the Goal is created with the session of whoever started the run (`session`), the
/// Agent's owner.
async fn dispatch_goal(agent_id: &str, owner: &str, run_id: &str, objective: &str, session: &str) -> Result<Value, String> {
    let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| format!("no zone runtime: {e}"))?;
    let agent = buckyos_api::AgentId::parse(agent_id).map_err(|e| format!("bad agent id: {e:?}"))?;
    let sysconf = runtime.get_system_config_client().await.map_err(|e| format!("system-config: {e}"))?;
    let key = buckyos_api::agent_spec_key(owner, &agent);
    let spec = sysconf.get(&key).await.map_err(|e| format!("agent spec {key}: {e}"))?;
    let spec: buckyos_api::AgentSpec = serde_json::from_str(&spec.value).map_err(|e| format!("agent spec: {e}"))?;
    if session.is_empty() {
        return Err("the run was started without a session to hand it to the Agent with".into());
    }
    let client = kRPC::kRPC::new(&format!("http://127.0.0.1:{}/kapi/{}", runtime.node_gateway_port, agent.as_str()), Some(session.to_string()));
    let created = client
        .call("goals.create", json!({ "request": { "key": format!("aiws/{run_id}"), "title": format!("AI Workspace run {run_id}"), "objective": objective, "initial_skills": [{ "name": "aiworkspace_run" }] } }))
        .await
        .map_err(|e| format!("goals.create: {e}"))?;
    let goal_id = created["goal_id"].as_str().or_else(|| created["id"].as_str()).unwrap_or("").to_string();
    if !goal_id.is_empty() {
        let _ = client.call("goals.activate", json!({ "goal_id": goal_id, "reason": format!("AI Workspace run {run_id}") })).await.map_err(|e| format!("goals.activate: {e}"))?;
    }
    Ok(json!({ "goal_id": goal_id, "service": spec.binding.service_name }))
}
