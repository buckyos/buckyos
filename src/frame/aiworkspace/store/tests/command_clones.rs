//! Only an approval in this workspace may authorize a macro.

mod common;

use aiworkspace_store::wish::releases::{frozen_payload, CommandAgent, StepRequest};
use aiworkspace_store::workspace::Workspace;
use common::*;
use serde_json::{json, Value};

fn table() -> Value {
    json!([{ "name": "workspace", "line": "aiws-workspace" }])
}

fn grant_and_schedule(ws: &mut Workspace) -> Value {
    let agent = CommandAgent { agent_id: "agent.example".into(), did: "agent".into() };
    let revision = ws.command_table().unwrap().revision;
    let revision = ws.set_commands(&alice(), &revision, &table()).unwrap().revision;
    ws.allow_commands(&alice(), &revision, agent, &json!([{ "name": "system.info", "line": "system.info" }, { "name": "workspace", "line": "aiws-workspace" }])).unwrap();
    let payload = ws.read(&alice(), "w", None).unwrap()["content"]["payload"].clone();
    let body = json!({ "payload": frozen_payload(payload.as_object().unwrap()), "source": "s", "limits": { "max_concurrent": 1 } });
    let release = ws.release_create(&alice(), "w", &body, false).unwrap();
    let params = json!({"wish_id":"w","stage":"run","release_id":release["release_id"]});
    ws.schedule_set(&alice(), "w", Some((600, &params))).unwrap();
    params
}

fn rows(env: &Env, id: &str, sql: &str) {
    let local = env.dir.path().join("workspaces").join(id).join("local.sqlite");
    rusqlite::Connection::open(local).unwrap().execute_batch(sql).unwrap();
}

fn with_wish(env: &Env) -> String {
    let id = project(env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let source = ws.stage_asset(&alice(), b"export default async function main() {}").unwrap()["object_id"].clone();
    let program = json!({ "language": "js", "api_version": 6, "source": source, "digest": "0".repeat(64), "manifest": { "inputs": {}, "results": {}, "commands": ["system.info", "workspace"] }, "produces": [] });
    ok(
        &mut ws,
        &alice(),
        json!([{
            "op":"entity.create", "entity_id":"w", "type_id":"buckyos.wish", "parent_id":"data", "order_key":"w", "name":"w",
            "payload":{"title":"许愿格", "prompt":"汇总", "executor":"xllm", "output_mode":"overwrite", "program":program}
        }]),
    );
    drop(ws);
    id
}

#[test]
fn workspace_clone_import_and_restore_require_fresh_grants_and_publication() {
    let env = env();
    let source = with_wish(&env);
    let package = {
        let h = env.svc.workspace(&source).unwrap();
        let mut ws = h.lock().unwrap();
        grant_and_schedule(&mut ws);
        let backup = ws.export(&alice(), "personal_backup", true, None).unwrap();
        fetched(&ws.objects, &backup)
    };
    let cloned = env.svc.clone_workspace(&alice(), &source).unwrap();
    let imported = env.svc.import(&alice(), &package, "new", false).unwrap();
    let restored = env.svc.import(&alice(), &package, "restore", true).unwrap();
    assert_eq!(restored["workspace_id"], source);
    let copied = cloned["workspace_id"].clone();
    for copy in [cloned, imported, restored] {
        let h = env
            .svc
            .workspace(copy["workspace_id"].as_str().unwrap())
            .unwrap();
        let ws = h.lock().unwrap();
        assert!(ws.read(&alice(), "w", None).is_ok());
        let own = ws.command_table().unwrap();
        assert!(own.agent.is_none() && own.allowed.is_empty());
        assert_eq!(json!(own.commands), if copy["workspace_id"] == copied { table() } else { json!([]) });
        assert!(ws.releases("w").unwrap().is_empty());
        assert!(ws.schedule("w").unwrap().is_none());
    }
}

#[test]
fn presentation_copies_leave_command_authority_and_receipts_in_the_source() {
    let env = env();
    let source = with_wish(&env);
    let runs = |ws: &str| env.dir.path().join("workspaces").join(ws).join("runs");
    let h = env.svc.workspace(&source).unwrap();
    let mut ws = h.lock().unwrap();
    let params = grant_and_schedule(&mut ws);
    let (command, _) = ws
        .wish_run_create(&alice(), "wish.xllm@1", &params, "delegated", &json!(null))
        .unwrap();
    let step = StepRequest {
        key: "step",
        attempt: 1,
        target: "zone",
        action: "system.info",
        device: &json!({}),
        request: &json!({}),
    };
    ws.step_begin(&command, &step).unwrap();
    ws.step_end(
        &command,
        step.key,
        "done",
        &json!({"result":{"data":"a".repeat(40_000)}}),
    )
    .unwrap();
    let (ordinary, _) = ws
        .wish_run_create(
            &alice(),
            "wish.xllm@1",
            &json!({"wish_id":"w","stage":"code"}),
            "ordinary",
            &json!(null),
        )
        .unwrap();
    let ordinary_file = runs(&source).join(&ordinary).join("work/program/main.js");
    std::fs::create_dir_all(ordinary_file.parent().unwrap()).unwrap();
    std::fs::write(ordinary_file, "code").unwrap();
    drop(ws);

    let show = env.svc.clone_for_show(&source, "sh_1", "").unwrap();
    let (session, _) = env
        .svc
        .clone_for_session(&source, "se_1", "bob", "bob", "show")
        .unwrap();
    for id in [&show, &session] {
        let copy = env.svc.workspace(id).unwrap();
        let copy = copy.lock().unwrap();
        let table = copy.command_table().unwrap();
        assert_eq!((table.revision.as_str(), table.agent, table.commands, table.allowed), ("0", None, vec![], vec![]));
        assert!(copy.releases("w").unwrap().is_empty());
        assert!(copy.schedule("w").unwrap().is_none());
        assert!(copy.delegated_runs().unwrap().is_empty());
        assert!(copy.run_steps(&command).unwrap().is_empty());
        assert!(!runs(id).join(&command).exists());
    }
    assert_eq!(
        std::fs::read_to_string(runs(&show).join(&ordinary).join("work/program/main.js")).unwrap(),
        "code"
    );
    let ws = h.lock().unwrap();
    assert_eq!(ws.command_table().unwrap().allowed.len(), 2);
    assert_eq!(ws.releases("w").unwrap().len(), 1);
    assert_eq!(ws.schedule("w").unwrap().unwrap()["state"], "on");
    assert_eq!(ws.delegated_runs().unwrap().len(), 1);
    assert!(runs(&source).join(&command).join("steps/1.json").is_file());
}

#[test]
fn reopening_older_sessions_revokes_inherited_commands_and_keeps_local_approvals() {
    let env = env();
    let source = with_wish(&env);
    let (session, _) = env
        .svc
        .clone_for_session(&source, "se_1", "alice", "alice", "show")
        .unwrap();
    let (run, old) = {
        let h = env.svc.workspace(&session).unwrap();
        let mut ws = h.lock().unwrap();
        let params = grant_and_schedule(&mut ws);
        let (run, _) = ws
            .wish_run_create(&alice(), "wish.xllm@1", &params, "local", &Value::Null)
            .unwrap();
        let step = StepRequest {
            key: "step",
            attempt: 1,
            target: "zone",
            action: "system.info",
            device: &json!({}),
            request: &json!({}),
        };
        ws.step_begin(&run, &step).unwrap();
        ws.step_begin("source-run", &step).unwrap();
        (run, params["release_id"].as_str().unwrap().to_string())
    };
    // Previous session copies omitted the source audit and runs but copied all command tables.
    env.svc.close(&session);
    let local = env
        .dir
        .path()
        .join("workspaces")
        .join(&session)
        .join("local.sqlite");
    rusqlite::Connection::open(local)
        .unwrap()
        .execute("DELETE FROM acl_audit", [])
        .unwrap();
    let env = env.reopen();
    let fresh = {
        let h = env.svc.workspace(&session).unwrap();
        let mut ws = h.lock().unwrap();
        assert!(ws.command_table().unwrap().allowed.is_empty());
        assert!(ws.schedule("w").unwrap().is_none());
        assert!(ws.released_wishes().unwrap().is_empty());
        assert!(ws.run_steps("source-run").unwrap().is_empty());
        assert_eq!(ws.run_steps(&run).unwrap().len(), 1);
        assert_eq!(ws.release(&old).unwrap()["state"], "stopped");
        grant_and_schedule(&mut ws)
    };
    let env = env.reopen();
    let h = env.svc.workspace(&session).unwrap();
    let ws = h.lock().unwrap();
    assert_eq!(ws.command_table().unwrap().allowed.len(), 2);
    assert_eq!(
        ws.schedule("w").unwrap().unwrap()["release_id"],
        fresh["release_id"]
    );
    assert_eq!(ws.released_wishes().unwrap(), ["w"]);
    assert_eq!(ws.run_steps(&run).unwrap().len(), 1);
}

#[test]
fn grants_and_releases_of_the_old_format_are_cleared_when_a_workspace_opens() {
    let env = env();
    let id = with_wish(&env);
    let (ran, live) = {
        let h = env.svc.workspace(&id).unwrap();
        let mut ws = h.lock().unwrap();
        let params = grant_and_schedule(&mut ws);
        let (run, _) = ws.wish_run_create(&alice(), "wish.xllm@1", &params, "old", &json!(null)).unwrap();
        (params["release_id"].as_str().unwrap().to_string(), run)
    };
    env.svc.close(&id);
    rows(&env, &id, "UPDATE macro_grants SET grants_json = '[{\"id\":\"external.run\",\"resource\":\"dev\"}]';
        UPDATE macro_releases SET body_json = json_set(body_json, '$.grants', json('[]'));
        INSERT INTO macro_releases SELECT 'rel_unused', wish_id, version + 1, state, digest, body_json, created_by, created_at, opened_by, opened_at, ended_by, ended_at FROM macro_releases;");
    let env = env.reopen();
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    assert_eq!(ws.command_table().unwrap().revision, "0");
    assert!(ws.schedule("w").unwrap().is_none());
    assert_eq!(ws.releases("w").unwrap().len(), 1);
    assert_eq!(ws.release(&ran).unwrap()["state"], "stopped");
    assert_eq!(ws.wish_run(&alice(), &live).unwrap()["state"], "failed");
    grant_and_schedule(&mut ws);
    drop(ws);
    drop(h);
    let env = env.reopen();
    let h = env.svc.workspace(&id).unwrap();
    let ws = h.lock().unwrap();
    assert_eq!(ws.command_table().unwrap().allowed.len(), 2);
    assert!(ws.schedule("w").unwrap().is_some());
}

#[test]
fn only_the_approved_command_line_is_allowed() {
    let env = env();
    let id = with_wish(&env);
    let h = env.svc.workspace(&id).unwrap();
    let mut ws = h.lock().unwrap();
    let manifest = json!({ "commands": ["system.info", "workspace"] });
    grant_and_schedule(&mut ws);
    let table = ws.command_table().unwrap();
    assert!(table.commands_hold(&manifest).is_ok());
    assert!(ws.set_commands(&alice(), "0", &json!([])).is_err());
    let changed = ws.set_commands(&alice(), &table.revision, &json!([{ "name": "workspace", "line": "python3 workspace.py" }])).unwrap();
    assert_eq!(changed.commands_hold(&manifest).unwrap_err().data.unwrap()["commands"], json!(["workspace"]));
    let agent = CommandAgent { agent_id: "agent.example".into(), did: "agent".into() };
    let old = json!([{ "name": "workspace", "line": "aiws-workspace" }]);
    assert_eq!(ws.allow_commands(&alice(), &changed.revision, agent.clone(), &old).unwrap_err().sub, Some("GRANTS_CHANGED"));
    let back = ws.set_commands(&alice(), &changed.revision, &table_of("aiws-workspace")).unwrap();
    assert!(back.commands_hold(&manifest).is_ok());
    assert!(ws.set_commands(&bob(), &back.revision, &json!([])).is_err());
}

fn table_of(line: &str) -> Value {
    json!([{ "name": "workspace", "line": line }])
}
