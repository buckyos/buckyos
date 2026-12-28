//! A check script gets a session token lent like a job's: the runtime's
//! current one, not the one this process was started with (that one
//! expires). Its own process: it sets the BuckyOS runtime. (Skipped without
//! a Deno.)

use agent_tool::BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV as TOKEN_ENV;
use buckyos_api::{get_buckyos_api_runtime, set_buckyos_api_runtime, BuckyOSRuntime, BuckyOSRuntimeType};
use libopendan::goal_check::{CheckRunner, DenoCheckRunner, NoCalls};
use libopendan::goal_jobs::lend_session_token;
use serde_json::json;

fn token(id: &str) -> String {
    let exp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600;
    json!({ "iss": "verify-hub", "sub": "alice", "appid": "jarvis.buckyos.bns.did", "jti": id, "exp": exp }).to_string()
}

#[tokio::test]
async fn checks_get_the_runtimes_current_token_like_jobs() {
    let tmp = tempfile::tempdir().unwrap();
    let Some(runner) = DenoCheckRunner::discover(tmp.path().join("checks")) else {
        eprintln!("no Deno: skipped");
        return;
    };
    std::env::set_var(TOKEN_ENV, "stale-parent-token");
    let runtime = BuckyOSRuntime::new("jarvis.buckyos.bns.did", Some("alice".into()), BuckyOSRuntimeType::AppService);
    runtime.set_all_background_tasks_enabled(false).await;
    *runtime.session_token.write().await = token("initial");
    set_buckyos_api_runtime(runtime).unwrap();
    let runtime = get_buckyos_api_runtime().unwrap();
    let script = tmp.path().join("token.ts");
    std::fs::write(&script, format!("export default () => ({{ run: false, reason: Deno.env.get('{TOKEN_ENV}') ?? 'none' }});\n")).unwrap();
    for id in ["initial", "renewed"] {
        let current = token(id);
        *runtime.session_token.write().await = current.clone();
        let run = runner.run(&script, &json!({}), &json!(null), &NoCalls).await;
        let verdict = run.verdict.unwrap_or_else(|e| panic!("{e}\n{}", run.log));
        assert_eq!(verdict.reason.as_deref(), Some(current.as_str()), "{id}");
        let mut vars = Vec::new();
        lend_session_token(&mut vars).await.unwrap();
        assert_eq!(vars, vec![(TOKEN_ENV.to_string(), current)], "a job's run gets the same");
    }
    std::env::remove_var(TOKEN_ENV);
}
