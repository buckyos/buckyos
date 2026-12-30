//! Only an approval in this workspace may authorize a macro.

mod common;

use aiworkspace_store::wish::releases::{frozen_payload, StepRequest};
use aiworkspace_store::workspace::Workspace;
use common::*;
use serde_json::{json, Value};

fn grant_and_schedule(ws: &mut Workspace) -> Value {
    let grants = vec![
        json!({"id":"system.info","version":1,"resource":"zone","did":"agent","max_calls":1,"schedule":true}),
        json!({"id":"external.run","version":1,"resource":"dev","did":"agent","max_calls":1,"schedule":false}),
    ];
    ws.set_command_grants(&alice(), "0", grants).unwrap();
    let payload = ws.read(&alice(), "w", None).unwrap()["content"]["payload"].clone();
    let body = json!({"payload":frozen_payload(payload.as_object().unwrap()), "agent":{"did":"agent"},
        "grants":[ws.command_grants().unwrap().1[0]], "can_schedule":true});
    let release = ws.release_create(&alice(), "w", &body, false).unwrap();
    let params = json!({"wish_id":"w","stage":"run","release_id":release["release_id"]});
    ws.schedule_set(&alice(), "w", Some((600, &params)))
        .unwrap();
    params
}

fn with_wish(env: &Env) -> String {
    let id = project(env);
    let h = env.svc.workspace(&id).unwrap();
    ok(
        &mut h.lock().unwrap(),
        &alice(),
        json!([{
            "op":"entity.create", "entity_id":"w", "type_id":"buckyos.wish", "parent_id":"data", "order_key":"w", "name":"w",
            "payload":{"title":"许愿格", "prompt":"汇总", "executor":"xllm", "output_mode":"overwrite"}
        }]),
    );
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
    for copy in [cloned, imported, restored] {
        let h = env
            .svc
            .workspace(copy["workspace_id"].as_str().unwrap())
            .unwrap();
        let ws = h.lock().unwrap();
        assert!(ws.read(&alice(), "w", None).is_ok());
        assert!(ws.command_grants().unwrap().1.is_empty());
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
        kind: "command",
        target: "zone",
        action: "system.info",
        device: &json!({}),
        request: &json!({}),
        max_calls: Some(1),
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
        assert_eq!(copy.command_grants().unwrap(), ("0".to_string(), vec![]));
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
    assert_eq!(ws.command_grants().unwrap().1.len(), 2);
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
            kind: "command",
            target: "zone",
            action: "system.info",
            device: &json!({}),
            request: &json!({}),
            max_calls: Some(1),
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
        assert!(ws.command_grants().unwrap().1.is_empty());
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
    assert_eq!(ws.command_grants().unwrap().1.len(), 2);
    assert_eq!(
        ws.schedule("w").unwrap().unwrap()["release_id"],
        fresh["release_id"]
    );
    assert_eq!(ws.released_wishes().unwrap(), ["w"]);
    assert_eq!(ws.run_steps(&run).unwrap().len(), 1);
}
