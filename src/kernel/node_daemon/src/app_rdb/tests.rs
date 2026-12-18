use super::*;
use crate::test_app_loader::{build_test_app_spec, build_user_script_doc};
use buckyos_api::{
    bind_token_principal_kind, bind_token_target, AppServiceSpec, BuckyOSRuntime,
    BuckyOSRuntimeType, ServiceSpecConfig, VERIFY_HUB_TOKEN_ISSUER,
};
use jsonwebtoken::{DecodingKey, EncodingKey};
use std::path::Path;

struct TestAuthority {
    runtime: BuckyOSRuntime,
    spec: Arc<std::sync::Mutex<AppServiceSpec>>,
}

#[async_trait]
impl Authority for TestAuthority {
    async fn verify(&self, raw: &str) -> Result<RPCSessionToken, &'static str> {
        self.runtime
            .verify_trusted_session_token(raw)
            .await
            .map_err(|_| DENIED)
    }
    async fn check(&self, config: &AppServiceInstanceConfig) -> Result<(), &'static str> {
        validate_app_launch_config(config, &self.spec.lock().unwrap(), "ood1").map_err(|_| DENIED)
    }
}

struct TestApp {
    key: EncodingKey,
    config: AppServiceInstanceConfig,
    spec: Arc<std::sync::Mutex<AppServiceSpec>>,
    url: String,
    registration: Registration,
}

impl TestApp {
    async fn start(root: &Path, gateway: &str) -> Self {
        let manifest: Value =
            serde_json::from_str(include_str!("../../../../apps/sys_test/dapp_meta/app.json"))
                .unwrap();
        let mut installed = ServiceSpecConfig::default();
        installed.rdb_instances =
            serde_json::from_value(manifest["service_config_tips"]["rdb_instances"].clone())
                .unwrap();
        let spec = build_test_app_spec(build_user_script_doc("did:bns:alice"), installed);
        let mut config = AppServiceInstanceConfig::new("ood1", &spec).unwrap();
        if gateway == "127.0.0.1" {
            config.run_mode = buckyos_api::AppRunMode::Native;
        }
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let key = EncodingKey::from_ed_pem(pem.as_bytes()).unwrap();
        let runtime = BuckyOSRuntime::new("node-daemon", None, BuckyOSRuntimeType::KernelService);
        let public = DecodingKey::from_jwk(&serde_json::from_value(jwk).unwrap()).unwrap();
        runtime
            .set_trust_key(VERIFY_HUB_TOKEN_ISSUER, &public)
            .await
            .unwrap();
        let spec = Arc::new(std::sync::Mutex::new(spec));
        let authority = TestAuthority {
            runtime,
            spec: spec.clone(),
        };
        let (assertion, _) = buckyos_api::generate_service_login_assertion(
            "alice",
            config.node_execution_spec.app_instance_id.app_id().as_str(),
            "ood1",
            &key,
        )
        .unwrap();
        let family = buckyos_api::app_login_session_id(&assertion);
        let (url, registration) = listen(
            config.clone(),
            gateway,
            family,
            root.into(),
            Box::new(authority),
        )
        .await
        .unwrap();
        Self {
            key,
            config,
            spec,
            url,
            registration,
        }
    }

    fn token(&self, change: impl FnOnce(&mut RPCSessionToken)) -> String {
        let id = self.config.node_execution_spec.app_instance_id.clone();
        let (_, mut token) = RPCSessionToken::generate_jwt_token(
            id.owner_user_id(),
            id.app_id().as_str(),
            None,
            &self.key,
        )
        .unwrap();
        token.iss = Some(VERIFY_HUB_TOKEN_ISSUER.into());
        token
            .extra
            .insert("session".into(), json!(self.registration.service.family));
        bind_token_principal_kind(&mut token, TokenPrincipalKind::App);
        bind_token_target(&mut token, &AuthTarget::app(id), TokenUse::Session).unwrap();
        change(&mut token);
        token
            .generate_jwt(Some(VERIFY_HUB_TOKEN_ISSUER.into()), &self.key)
            .unwrap()
    }

    async fn request(&self, method: &str, params: Value, token: &str) -> Value {
        let wire: Value = reqwest::Client::new()
            .post(&self.url)
            .json(
                &json!({"method":format!("rdb.{method}"),"params":params,"sys":[42,token,"test"]}),
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(wire["sys"], json!([42, "test"]));
        wire
    }

    async fn call(&self, method: &str, params: Value) -> Value {
        let wire = self.request(method, params, &self.token(|_| {})).await;
        assert!(wire.get("error").is_none(), "{wire}");
        wire["result"].clone()
    }

    async fn stop(self) {
        self.registration.stop().await;
    }
}

#[tokio::test]
async fn only_the_authorized_running_instance_can_use_its_handles() {
    let root = tempfile::tempdir().unwrap();
    let app = TestApp::start(root.path(), "127.0.0.1").await;
    let args = json!({"name":"games"});
    for invalid in [
        "forged".to_owned(),
        app.token(|t| {
            t.extra.insert("session".into(), json!(999));
        }),
        app.token(|t| t.exp = Some(1)),
        app.token(|t| t.sub = Some("bob".into())),
        app.token(|t| bind_token_principal_kind(t, TokenPrincipalKind::User)),
        app.token(|t| {
            bind_token_target(
                t,
                &AuthTarget::app("other.example@alice".parse().unwrap()),
                TokenUse::Session,
            )
            .unwrap()
        }),
        app.token(|t| {
            t.sub = Some("bob".into());
            bind_token_target(
                t,
                &AuthTarget::app("my-tool.example@bob".parse().unwrap()),
                TokenUse::Session,
            )
            .unwrap()
        }),
    ] {
        assert_eq!(
            app.request("open", args.clone(), &invalid).await["code"],
            DENIED
        );
    }
    assert!(!root.path().join("data").exists());
    let jwt = app.token(|_| {});
    let forged = json!({"name":"games","owner":"bob","path":"private.db"});
    assert_eq!(
        app.request("open", forged, &jwt).await["code"],
        "invalid_request"
    );
    let opened = app.call("open", args.clone()).await;
    assert_eq!(opened.as_object().unwrap().len(), 4);
    let read = json!({"handle":opened["handle"],"sql":"SELECT 1 AS ok"});
    let other_session = app.token(|t| {
        t.extra.insert("session".into(), json!(999));
    });
    assert_eq!(
        app.request("query", read.clone(), &other_session).await["code"],
        DENIED
    );
    assert_eq!(
        app.call("query", read.clone()).await["rows"][0]["ok"]["value"],
        "1"
    );
    app.spec.lock().unwrap().deployment.spec_generation += 1;
    assert_eq!(
        app.request("query", read.clone(), &jwt).await["code"],
        DENIED
    );
    app.spec.lock().unwrap().deployment.spec_generation -= 1;
    assert_eq!(app.request("open", args, &jwt).await["code"], DENIED);
    app.stop().await;
    let next = TestApp::start(root.path(), "127.0.0.1").await;
    assert_eq!(
        next.request("query", read, &next.token(|_| {})).await["code"],
        "handle_closed"
    );
    next.stop().await;
}

#[tokio::test]
async fn failed_transactions_cannot_be_committed_or_reused() {
    let root = tempfile::tempdir().unwrap();
    let app = TestApp::start(root.path(), "127.0.0.1").await;
    let jwt = app.token(|_| {});
    let open = app.call("open", json!({"name":"games"})).await;
    let h = json!({"handle":open["handle"]});
    let begin = app.call("begin", h.clone()).await;
    let end = json!({"handle":open["handle"],"txId":begin["txId"]});
    let mut insert = end.clone();
    insert["sql"] = json!("INSERT INTO claims VALUES ('demo',1,$1)");
    insert["params"] = json!(["sensitive-id"]);
    app.call("execute", insert.clone()).await;
    let failure = app.request("execute", insert.clone(), &jwt).await;
    assert_eq!(failure["code"], "statement_failed");
    assert!(!failure.to_string().contains("sensitive-id"));
    assert_eq!(
        app.request("commit", end.clone(), &jwt).await["code"],
        "transaction_closed"
    );
    app.call("rollback", end).await;
    assert_eq!(
        app.request("execute", insert, &jwt).await["code"],
        "transaction_closed"
    );
    let read = json!({"handle":open["handle"],"sql":"SELECT request_id FROM claims"});
    assert_eq!(app.call("query", read).await, json!({"rows":[]}));
    app.call("close", h.clone()).await;
    app.call("close", h).await;
    app.stop().await;
}

#[test]
fn private_network_filters_peers() {
    let local = Network::private(true).unwrap();
    assert!(!local.allows("10.0.0.1".parse().unwrap()));
    let network = Network {
        address: Ipv4Addr::new(172, 17, 0, 1),
        mask: Ipv4Addr::new(255, 255, 0, 0),
    };
    assert!(network.allows("172.17.0.3".parse().unwrap()));
    assert!(!network.allows("172.18.0.3".parse().unwrap()));
    assert!(!network.allows("192.168.0.3".parse().unwrap()));
}

#[tokio::test]
#[ignore = "set BUCKYOS_RDB_TEST_PACKAGE to the unpacked sys_test script and optionally BUCKYOS_RDB_TEST_WORKER to a local paios image"]
async fn packaged_sdk() {
    use crate::app_loader::{native_script_args, AppLoader};
    use std::fs;
    use tokio::process::Command;

    let source = PathBuf::from(std::env::var_os("BUCKYOS_RDB_TEST_PACKAGE").unwrap());
    let root = tempfile::tempdir().unwrap();
    let pkg = root.path().join("pkg");
    let dist = "node_modules/buckyos/dist";
    fs::create_dir_all(pkg.join(dist)).unwrap();
    for entry in fs::read_dir(source.join(dist)).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), pkg.join(dist).join(entry.file_name())).unwrap();
    }
    fs::copy(source.join("rdb_selftest.ts"), pkg.join("rdb_selftest.ts")).unwrap();
    fs::write(pkg.join("main.ts"),r#"
import * as sdk from "./node_modules/buckyos/dist/node.mjs"
import { runRdbSelftest } from "./rdb_selftest.ts"
await sdk.buckyos.initBuckyOS("", {
  appId: Deno.env.get("BUCKYOS_APP_ID"), ownerUserId:"alice", zoneHost:"test.example",
  sessionToken:Deno.env.get("BUCKYOS_APP_TOKEN"), runtimeType:sdk.RuntimeType.AppService, autoRenew:false,
})
await sdk.buckyos.login()
const result = await runRdbSelftest(sdk)
const db = await sdk.buckyos.openRdb("games")
const [r] = await db.query("SELECT $2 AS b, $1 AS a, $2 AS c", [-9223372036854775808n, new Uint8Array([0,255])])
if (r.a !== -9223372036854775808n || r.b[1] !== 255 || r.c[0] !== 0) throw Error("values")
for (const sql of ["ATTACH DATABASE 'other.db' AS other", "PRAGMA user_version=2"]) {
  try { await db.execute(sql); throw Error("unsafe SQL") }
  catch(e) { if (!(e instanceof sdk.RdbError)) throw e }
}
await db.close()
let commits = 0
const real = globalThis.fetch
globalThis.fetch = async (url, init) => {
  const response = await real(url, init)
  if (JSON.parse(init.body).method === "rdb.commit") {
    commits++
    await response.text()
    throw Error("lost reply")
  }
  return response
}
const uncertain = await sdk.buckyos.openRdb("games")
try {
  await uncertain.transaction(tx => tx.execute("UPDATE claims SET revision=revision WHERE game_id=$1", ["systest"]))
  throw Error("expected uncertain commit")
} catch(e) {
  if (e.code !== "outcome_unknown" || e.retryable || commits !== 1) throw e
} finally {
  globalThis.fetch = real
  await uncertain.close()
}
try {
  await Deno.readFile(Deno.env.get("TEST_DATABASE"))
  throw Error("direct file access")
} catch (e) {
  if (!(e instanceof Deno.errors.NotCapable || e instanceof Deno.errors.NotFound)) throw e
}
const interrupted = await sdk.buckyos.openRdb("games")
await interrupted.transaction(async tx => {
  const deletion = await tx.execute("DELETE FROM claims WHERE game_id=$1", ["systest"])
  if (deletion.rowsAffected !== 1) throw Error("missing checkpoint")
  console.log("RDB_RESULT " + JSON.stringify(result))
  Deno.exit(0)
})
"#).unwrap();
    let mut first = None;
    let image = std::env::var("BUCKYOS_RDB_TEST_WORKER").ok();
    for docker in [false, false]
        .into_iter()
        .chain(image.is_some().then_some(true))
    {
        let gateway = if docker {
            "host.docker.internal"
        } else {
            "127.0.0.1"
        };
        let app = TestApp::start(root.path(), gateway).await;
        let spec = &app.config.node_execution_spec;
        let id = &spec.app_instance_id;
        let data = root
            .path()
            .join("data/home/alice/.local/share")
            .join(id.app_id().as_str());
        fs::create_dir_all(&data).unwrap();
        let env = [
            ("BUCKYOS_APP_ID", id.app_id().to_string()),
            ("BUCKYOS_OWNER_USER_ID", "alice".into()),
            ("BUCKYOS_APP_INSTANCE_ID", id.to_string()),
            ("BUCKYOS_APP_DID", spec.app_did.to_string()),
            ("BUCKYOS_APP_TYPE", "script".into()),
            ("BUCKYOS_HOST_GATEWAY", gateway.into()),
            ("BUCKYOS_APP_TOKEN", app.token(|_| {})),
            (
                "app_instance_config",
                serde_json::to_string(&app.config).unwrap(),
            ),
            (ENV, app.url.clone()),
            (
                "TEST_DATABASE",
                root.path()
                    .join("data/alice/my-tool.example/games.db")
                    .to_string_lossy()
                    .into_owned(),
            ),
        ];
        let mut cmd = if docker {
            let mut cmd = Command::new("docker");
            cmd.args([
                "run",
                "--rm",
                "--pull=never",
                "--add-host",
                "host.docker.internal:host-gateway",
                "-e",
                "BUCKYOS_DATA_DIR=/opt/buckyos/data/home/alice/.local/share/my-tool.example",
                "-v",
            ])
            .arg(format!("{}:/mnt/buckyos/pkg:ro", pkg.display()));
            for (name, _) in &env {
                cmd.args(["-e", name]);
            }
            cmd.arg(image.as_ref().unwrap());
            cmd
        } else {
            let loader = AppLoader::new_for_service(&id.to_string(), app.config.clone());
            let permissions = loader
                .own_script_permissions(&pkg)
                .into_iter()
                .map(|arg| {
                    arg.replace(
                        get_buckyos_root_dir().to_str().unwrap(),
                        root.path().to_str().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            let mut cmd = Command::new("deno");
            cmd.args(native_script_args(&permissions, &pkg.join("main.ts")))
                .current_dir(&pkg)
                .env("DENO_DIR", root.path().join("deno"))
                .env("BUCKYOS_DATA_DIR", data);
            cmd
        };
        let result = tokio::time::timeout(
            Duration::from_secs(60),
            cmd.envs(env).kill_on_drop(true).output(),
        )
        .await
        .unwrap()
        .unwrap();
        app.stop().await;
        assert!(root
            .path()
            .join("data/alice/my-tool.example/games.db")
            .is_file());
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let record: Value = String::from_utf8_lossy(&result.stdout)
            .lines()
            .find_map(|line| serde_json::from_str(line.strip_prefix("RDB_RESULT ")?).ok())
            .unwrap();
        assert_eq!(record["acquired"], 1);
        assert_eq!(record["created"], first.is_none());
        assert_eq!(
            record["requestId"],
            *first.get_or_insert_with(|| record["requestId"].clone())
        );
        let db = rusqlite::Connection::open_with_flags(
            root.path().join("data/alice/my-tool.example/games.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let saved: String = db
            .query_row(
                "SELECT request_id FROM claims WHERE game_id='systest'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(record["requestId"], saved);
        println!("{gateway} {record}");
    }
}

#[tokio::test]
async fn an_abandoned_transaction_times_out_and_idle_handles_reopen() {
    let root = tempfile::tempdir().unwrap();
    let app = TestApp::start(root.path(), "127.0.0.1").await;
    let opened = app.call("open", json!({"name":"games"})).await;
    let handle = opened["handle"].as_str().unwrap();
    let begin = app.call("begin", json!({"handle":handle})).await;
    let tx = json!({"handle":handle,"txId":begin["txId"]});
    let mut insert = tx.clone();
    insert["sql"] = json!("INSERT INTO claims VALUES ('demo',1,'req')");
    app.call("execute", insert).await;
    app.registration
        .service
        .handles
        .simulate_abandoned_transaction(handle)
        .await;
    assert_eq!(
        app.request("commit", tx, &app.token(|_| {})).await["code"],
        "transaction_closed"
    );
    let rows = app
        .call(
            "query",
            json!({"handle":handle,"sql":"SELECT * FROM claims"}),
        )
        .await;
    assert_eq!(rows, json!({"rows":[]}));
    for _ in 1..8 {
        app.call("open", json!({"name":"games"})).await;
    }
    let refused = app
        .request("open", json!({"name":"games"}), &app.token(|_| {}))
        .await;
    assert_eq!(refused["code"], "connection_limit");
    assert_eq!(refused["data"]["retryable"], true);
    app.stop().await;
}
