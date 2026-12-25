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
    async fn check(
        &self,
        config: &AppServiceInstanceConfig,
        _launching: bool,
    ) -> Result<(), &'static str> {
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
        Self::start_spec(root, gateway, spec).await
    }

    async fn start_spec(root: &Path, gateway: &str, spec: AppServiceSpec) -> Self {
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
        let method = if method.starts_with("upgrade.") {
            method.to_string()
        } else {
            format!("rdb.{method}")
        };
        let wire: Value = reqwest::Client::new()
            .post(&self.url)
            .json(&json!({"method":method,"params":params,"sys":[42,token,"test"]}))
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

fn script_worker(
    app: &TestApp,
    root: &Path,
    pkg: &Path,
    gateway: &str,
    image: Option<&str>,
) -> tokio::process::Command {
    use crate::app_loader::{native_script_args, AppLoader};
    use std::fs;
    use tokio::process::Command;

    let spec = &app.config.node_execution_spec;
    let id = &spec.app_instance_id;
    let data = root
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
            root.join("data/alice/my-tool.example/games.db")
                .to_string_lossy()
                .into_owned(),
        ),
    ];
    let mut cmd = if let Some(image) = image {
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
        cmd.arg(image);
        cmd
    } else {
        let loader = AppLoader::new_for_service(&id.to_string(), app.config.clone());
        let permissions = loader
            .own_script_permissions(pkg)
            .into_iter()
            .map(|arg| {
                arg.replace(
                    get_buckyos_root_dir().to_str().unwrap(),
                    root.to_str().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        let mut cmd = Command::new("deno");
        cmd.args(native_script_args(&permissions, &pkg.join("main.ts")))
            .current_dir(pkg)
            .env("DENO_DIR", root.join("deno"))
            .env("BUCKYOS_DATA_DIR", data);
        cmd
    };
    cmd.envs(env).kill_on_drop(true);
    cmd
}

fn script_package(source: &Path, pkg: &Path, entry: &str) {
    use std::fs;
    let dist = "node_modules/buckyos/dist";
    fs::create_dir_all(pkg.join(dist)).unwrap();
    for entry in fs::read_dir(source.join(dist)).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), pkg.join(dist).join(entry.file_name())).unwrap();
    }
    fs::copy(source.join(entry), pkg.join(entry)).unwrap();
}

#[tokio::test]
#[ignore = "set BUCKYOS_RDB_TEST_PACKAGE to the unpacked sys_test script and optionally BUCKYOS_RDB_TEST_WORKER to a local paios image"]
async fn packaged_sdk() {
    use std::fs;
    let source = PathBuf::from(std::env::var_os("BUCKYOS_RDB_TEST_PACKAGE").unwrap());
    let root = tempfile::tempdir().unwrap();
    let pkg = root.path().join("pkg");
    script_package(&source, &pkg, "rdb_selftest.ts");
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
        let mut cmd = script_worker(
            &app,
            root.path(),
            &pkg,
            gateway,
            image.as_deref().filter(|_| docker),
        );
        let result = tokio::time::timeout(Duration::from_secs(60), cmd.output())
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

fn upgrade_spec(
    root: &Path,
    previous: Option<&AppServiceSpec>,
    version: u32,
    mode: &str,
    ddl: &str,
) -> AppServiceSpec {
    let mut doc = build_user_script_doc("did:bns:alice");
    doc.version = format!("{version}.0.0");
    doc.pkg_list.script.as_mut().unwrap().pkg_id =
        format!("all.script.my-tool.example#{}", doc.version);
    doc.schema_version = 2;
    let decl: buckyos_api::RdbInstanceDecl = serde_json::from_value(json!({
        "backend":"sqlite", "version":version, "partitions":["user_data"],
        "connection":"sqlite://$partdata/catalog/library.db?mode=rwc","schema":{"sqlite":ddl}
    }))
    .unwrap();
    let steps = (1..version).map(|from| json!({
        "from":from, "to":from+1, "id":format!("migrate-{from}"),"digest":format!("sha256:{from:064x}")
    })).collect::<Vec<_>>();
    let mut cfg = ServiceSpecConfig::default();
    cfg.rdb_instances.insert("library".into(), decl.to_config());
    doc.service_config_tips
        .rdb_instances
        .insert("library".into(), decl);
    doc.service_config_tips.rdb_upgrade = Some(
        serde_json::from_value(json!({
            "mode":mode, "resources":[{"name":"library","partition":"user_data","target":version,
              "readable":(1..=version).collect::<Vec<_>>(),"steps":steps}]
        }))
        .unwrap(),
    );
    doc.validate().unwrap();
    let id = AppInstanceId::from_app_did(doc.app_did(), "alice").unwrap();
    cfg.rdb_upgrade =
        buckyos_api::inspect_app_upgrade(root, &id, previous, &doc, &cfg.rdb_instances).unwrap();
    assert!(cfg.rdb_upgrade.is_some());
    let mut spec = build_test_app_spec(doc, cfg);
    spec.deployment.spec_generation = version.into();
    spec.deployment.task_id = format!("install-{version}");
    spec
}

fn copy_args(status: &Value, copy: &Value) -> Value {
    json!({"name":"library", "partition":"user_data","copyId":copy["copyId"],"taskId":status["taskId"]})
}

const SIMPLE_DDL: &str = "CREATE TABLE data(id INTEGER PRIMARY KEY)";

#[tokio::test]
async fn consecutive_upgrades_pin_sources_and_fence_writes_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut previous = None;
    let mut old_handle = Value::Null;
    let mut old_task = Value::Null;
    for version in 1..=3 {
        let spec = upgrade_spec(root, previous.as_ref(), version, "progressive", SIMPLE_DDL);
        let app = TestApp::start_spec(root, "127.0.0.1", spec.clone()).await;
        let jwt = app.token(|_| {});
        let status = app.call("upgrade.status", json!({})).await;
        assert_eq!(status["phase"], "preparing");
        if version == 3 {
            assert_eq!(status["inheritedTask"]["taskId"], old_task);
            assert_eq!(status["inheritedTask"]["progress"], json!({"rows":2}));
            assert_eq!(status["inheritedTask"]["steps"][0]["id"], "migrate-1");
        }
        assert_eq!(
            status["sources"].as_array().unwrap().len(),
            version as usize - 1
        );
        assert!(!status.to_string().contains("catalog/"));
        assert!(app
            .request("open", json!({"name":"library"}), &jwt)
            .await
            .get("error")
            .is_some());
        let task = json!({"taskId":status["taskId"]});
        let args = copy_args(&status, &status["targets"][0]);
        if version > 1 {
            let mut stale = args.clone();
            stale["taskId"] = old_task.clone();
            assert!(app
                .request("open", stale, &jwt)
                .await
                .get("error")
                .is_some());
            assert!(app
                .request("upgrade.ready", json!({"taskId":old_task}), &jwt)
                .await
                .get("error")
                .is_some());
            let stmt = json!({"handle":old_handle,"sql":"DELETE FROM data"});
            assert_eq!(
                app.request("execute", stmt, &jwt).await["code"],
                "handle_closed"
            );
        }
        let target = app.call("open", args).await;
        old_handle = target["handle"].clone();
        old_task = status["taskId"].clone();
        let begin = app.call("begin", json!({"handle":old_handle})).await;
        app.call(
            "execute",
            json!({"handle":old_handle,"txId":begin["txId"],
            "sql":format!("INSERT INTO data VALUES ({version})")}),
        )
        .await;
        assert_eq!(
            app.request("upgrade.ready", task.clone(), &jwt).await["code"],
            "transaction_active"
        );
        app.call("commit", json!({"handle":old_handle,"txId":begin["txId"]}))
            .await;
        app.call(
            "upgrade.progress",
            json!({"taskId":old_task,"progress":{"rows":version}}),
        )
        .await;
        let active = app.call("upgrade.ready", task.clone()).await;
        assert_eq!(active["phase"], "serving");
        let post = app.call("begin", json!({"handle":old_handle})).await;
        assert_eq!(
            app.call("upgrade.ready", task.clone()).await["phase"],
            "serving"
        );
        app.call("rollback", json!({"handle":old_handle,"txId":post["txId"]}))
            .await;
        assert_eq!(
            app.call("upgrade.ready", task.clone()).await["phase"],
            "serving"
        );
        app.stop().await;

        let app = TestApp::start_spec(root, "127.0.0.1", spec.clone()).await;
        let jwt = app.token(|_| {});
        let resumed = app.call("upgrade.status", json!({})).await;
        assert_eq!(resumed["phase"], "serving");
        assert_eq!(resumed["taskId"], old_task);
        assert_eq!(resumed["sources"], active["sources"]);
        let mut readers = Vec::new();
        for copy in resumed["sources"].as_array().unwrap() {
            let args = copy_args(&resumed, copy);
            let opened = app.call("open", args.clone()).await;
            let h = &opened["handle"];
            assert_eq!(
                app.request(
                    "execute",
                    json!({"handle":h,"sql":"DELETE FROM data"}),
                    &jwt
                )
                .await["code"],
                "read_only"
            );
            let mut create = args;
            create["create"] = json!({"sqlite":SIMPLE_DDL});
            assert_eq!(app.request("open", create, &jwt).await["code"], "read_only");
            readers.push((h.clone(), copy));
        }
        let current = app.call("open", json!({"name":"library"})).await;
        for (handle, copy) in readers.iter().cloned().chain(std::iter::once((
            current["handle"].clone(),
            &resumed["targets"][0],
        ))) {
            app.call("begin", json!({"handle":handle})).await;
            app.registration
                .service
                .handles
                .simulate_abandoned_transaction(handle.as_str().unwrap())
                .await;
            let select = json!({"handle":handle,"sql":"SELECT id FROM data"});
            let result = app.call("query", select).await;
            assert_eq!(
                result["rows"][0]["id"]["value"],
                copy["version"].to_string()
            );
        }
        if version == 3 {
            let mut left = readers.len();
            for (h, copy) in readers {
                let release = json!({"taskId":old_task,"copyIds":[copy["copyId"]]});
                assert_eq!(
                    app.request("upgrade.release", release.clone(), &jwt).await["code"],
                    "source_in_use"
                );
                app.call("close", json!({"handle":h})).await;
                let status = app.call("upgrade.release", release).await;
                left -= 1;
                assert_eq!(status["sources"].as_array().unwrap().len(), left);
                assert!(app
                    .request("open", copy_args(&resumed, copy), &jwt)
                    .await
                    .get("error")
                    .is_some());
            }
        } else {
            for (handle, _) in readers {
                app.call("close", json!({"handle":handle})).await;
            }
        }
        let stop = app.registration.service.quiesce();
        let respond = async {
            assert_eq!(
                app.call("upgrade.status", json!({})).await["phase"],
                "draining"
            );
            assert_eq!(
                app.request("upgrade.drained", task.clone(), &jwt).await["code"],
                "busy"
            );
            app.call("close", json!({"handle":current["handle"]})).await;
            app.call("upgrade.drained", task.clone()).await;
        };
        tokio::join!(stop, respond);
        assert_eq!(
            app.request("open", json!({"name":"library"}), &jwt).await["code"],
            DENIED
        );
        app.stop().await;
        previous = Some(spec);
    }
}

#[tokio::test]
async fn uncommitted_target_does_not_survive_revoke_or_reauthorize_old_handles() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let spec = upgrade_spec(root, None, 1, "offline", SIMPLE_DDL);
    let app = TestApp::start_spec(root, "127.0.0.1", spec.clone()).await;
    let status = app.call("upgrade.status", json!({})).await;
    let args = copy_args(&status, &status["targets"][0]);
    let h = app.call("open", args.clone()).await;
    let tx = app.call("begin", json!({"handle":h["handle"]})).await;
    app.call(
        "execute",
        json!({"handle":h["handle"],"txId":tx["txId"],"sql":"INSERT INTO data VALUES (9)"}),
    )
    .await;
    app.registration.service.revoke().await;
    assert_eq!(
        app.request(
            "commit",
            json!({"handle":h["handle"],"txId":tx["txId"]}),
            &app.token(|_| {})
        )
        .await["code"],
        DENIED
    );
    app.stop().await;
    let app = TestApp::start_spec(root, "127.0.0.1", spec).await;
    let resumed = app.call("upgrade.status", json!({})).await;
    assert_eq!(resumed["taskId"], status["taskId"]);
    assert_eq!(resumed["targets"], status["targets"]);
    let opened = app.call("open", args).await;
    assert_eq!(
        app.call(
            "query",
            json!({"handle":opened["handle"],"sql":"SELECT * FROM data"})
        )
        .await,
        json!({"rows":[]})
    );
    let failed = app
        .call(
            "upgrade.fail",
            json!({"taskId":status["taskId"],"error":"verification failed"}),
        )
        .await;
    assert_eq!(failed["phase"], "failed");
    assert!(app
        .request(
            "execute",
            json!({"handle":opened["handle"],"sql":"INSERT INTO data VALUES (1)"}),
            &app.token(|_| {})
        )
        .await
        .get("error")
        .is_some());
    app.stop().await;
}

fn sampled_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(t) if t.is_dir() => sampled_bytes(&entry.path()),
            Ok(t) if t.is_file() => entry.metadata().map(|m| m.len()).unwrap_or_default(),
            _ => 0,
        })
        .sum()
}

#[tokio::test]
#[ignore = "BUCKYOS_RDB_TEST_PACKAGE points at unpacked sys_test and BUCKYOS_RDB_TEST_WORKER optionally selects a local paios image"]
async fn packaged_upgrade_sdk() {
    use std::fs;
    use std::time::Instant;

    let source = PathBuf::from(std::env::var_os("BUCKYOS_RDB_TEST_PACKAGE").unwrap());
    let image = std::env::var("BUCKYOS_RDB_TEST_WORKER").ok();
    let gateway = if image.is_some() {
        "host.docker.internal"
    } else {
        "127.0.0.1"
    };
    let schemas: Value =
        serde_json::from_slice(&fs::read(source.join("rdb_upgrade_schema.json")).unwrap()).unwrap();
    let package = tempfile::tempdir().unwrap();
    let pkg = package.path();
    script_package(&source, pkg, "rdb_upgrade.ts");
    for count in [5000, 50000] {
        for (mode, last_version) in [("offline", 2), ("progressive", 2), ("progressive", 3)] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let data = root.join("data/alice/my-tool.example");
            let mut prior = None;
            for version in 1..=last_version {
                let half = version == 2 && last_version == 3;
                let ddl = schemas[version.to_string()].as_str().unwrap();
                let spec = upgrade_spec(root, prior.as_ref(), version, mode, ddl);
                fs::write(pkg.join("main.ts"),format!(r#"
import * as sdk from "./node_modules/buckyos/dist/node.mjs"
import {{runRdbUpgradeSelftest}} from "./rdb_upgrade.ts"
await sdk.buckyos.initBuckyOS("", {{
  appId: Deno.env.get("BUCKYOS_APP_ID"), ownerUserId:"alice", zoneHost:"test.example",
  sessionToken:Deno.env.get("BUCKYOS_APP_TOKEN"), runtimeType:sdk.RuntimeType.AppService, autoRenew:false,
}})
await sdk.buckyos.login()
console.log("RDB_UPGRADE "+JSON.stringify(await runRdbUpgradeSelftest(sdk,{count},{half})))
"#)).unwrap();
                let start = Instant::now();
                let app = TestApp::start_spec(root, gateway, spec.clone()).await;
                let mut cmd = script_worker(&app, root, pkg, gateway, image.as_deref());
                let mut peak = sampled_bytes(&data);
                let mut ready = None;
                let run = tokio::time::timeout(Duration::from_secs(300), cmd.output());
                tokio::pin!(run);
                let mut tick = tokio::time::interval(Duration::from_millis(25));
                let output = loop {
                    tokio::select! {
                        output = &mut run => break output.unwrap().unwrap(),
                        _ = tick.tick() => {
                            peak = peak.max(sampled_bytes(&data));
                            if ready.is_none() && buckyos_api::read_app_upgrade_status(root,&spec.app_instance_id)
                                .ok().flatten().is_some_and(|s|s.phase=="serving" && s.target_deployment==spec.deployment) {
                                ready=Some(start.elapsed());
                            }
                        }
                    }
                };
                let elapsed = start.elapsed();
                app.stop().await;
                assert!(
                    output.status.success(),
                    "{gateway} {mode} v{version} {count}: {} {}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                let mut result: Value = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .find_map(|line| serde_json::from_str(line.strip_prefix("RDB_UPGRADE ")?).ok())
                    .unwrap();
                assert_eq!(result["version"], version);
                assert_eq!(result["mode"], mode);
                assert_eq!(result["count"], count);
                assert_eq!(result["half"], half);
                let active = buckyos_api::read_app_upgrade_status(root, &spec.app_instance_id)
                    .unwrap()
                    .unwrap();
                assert_eq!(active.phase, "serving");
                assert_eq!(active.target_deployment, spec.deployment);
                assert_eq!(!active.sources.is_empty(), half);
                result["launchToReadyMs"] = json!(ready.unwrap_or(elapsed).as_millis());
                result["wallMs"] = json!(elapsed.as_millis());
                result["sampledPeakBytes"] = json!(peak.max(sampled_bytes(&data)));
                println!("{gateway} {result}");
                prior = Some(spec);
            }
        }
    }
}

#[tokio::test]
async fn reused_custom_database_stays_read_only_until_commit_without_replaying_ddl() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut doc = build_user_script_doc("did:bns:alice");
    let legacy: buckyos_api::RdbInstanceDecl = serde_json::from_value(json!({
        "backend":"sqlite", "version":1, "partitions":["user_data"],
        "connection":"sqlite://$partdata/catalog/library.db?mode=rwc","schema":{"sqlite":SIMPLE_DDL}
    }))
    .unwrap();
    let mut cfg = ServiceSpecConfig::default();
    cfg.rdb_instances
        .insert("library".into(), legacy.to_config());
    doc.service_config_tips
        .rdb_instances
        .insert("library".into(), legacy);
    let spec = build_test_app_spec(doc, cfg);
    let old = TestApp::start_spec(root, "127.0.0.1", spec.clone()).await;
    let handle = old.call("open", json!({"name":"library"})).await;
    old.call(
        "execute",
        json!({"handle":handle["handle"],"sql":"INSERT INTO data VALUES (1)"}),
    )
    .await;
    let target = upgrade_spec(root, Some(&spec), 1, "offline", "bad SQL");
    old.call(
        "execute",
        json!({"handle":handle["handle"],"sql":"INSERT INTO data VALUES (2)"}),
    )
    .await;
    old.stop().await;
    let app = TestApp::start_spec(root, "127.0.0.1", target).await;
    let status = app.call("upgrade.status", json!({})).await;
    assert_eq!(status["reused"], json!([status["targets"][0]["copyId"]]));
    let reuse = app
        .call("open", copy_args(&status, &status["targets"][0]))
        .await;
    let delete = json!({"handle":reuse["handle"],"sql":"DELETE FROM data"});
    let jwt = app.token(|_| {});
    assert_eq!(
        app.request("execute", delete.clone(), &jwt).await["code"],
        "read_only"
    );
    app.call("upgrade.ready", json!({"taskId":status["taskId"]}))
        .await;
    assert_eq!(
        app.request("execute", delete, &jwt).await["code"],
        "handle_closed"
    );
    let current = app.call("open", json!({"name":"library"})).await;
    app.call(
        "execute",
        json!({"handle":current["handle"],"sql":"INSERT INTO data VALUES (3)"}),
    )
    .await;
    app.stop().await;
    let path = root.join("data/alice/my-tool.example/catalog/library.db");
    let original =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let values: String = original
        .query_row("SELECT group_concat(id) FROM data", [], |r| r.get(0))
        .unwrap();
    assert_eq!(values, "1,2,3");
}

#[tokio::test]
async fn missing_prepared_copy_cannot_silently_reset_a_committed_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let spec = upgrade_spec(root, None, 1, "offline", SIMPLE_DDL);
    let app = TestApp::start_spec(root, "127.0.0.1", spec.clone()).await;
    let config = app.config.clone();
    let status = app.call("upgrade.status", json!({})).await;
    let args = copy_args(&status, &status["targets"][0]);
    let target = app.call("open", args.clone()).await;
    app.call(
        "execute",
        json!({"handle":target["handle"],"sql":"INSERT INTO data VALUES (42)"}),
    )
    .await;
    app.stop().await;
    let (instance, _) = buckyos_api::app_upgrade_rdb(
        root,
        &config,
        "library",
        None,
        args["copyId"].as_str(),
        args["taskId"].as_str(),
    )
    .unwrap();
    let saved = root.join("saved.sqlite");
    std::fs::rename(&instance.path, &saved).unwrap();
    assert!(begin_app_upgrade(root, &config).is_err());
    assert!(!instance.path.exists());
    std::fs::rename(saved, &instance.path).unwrap();
    let app = TestApp::start_spec(root, "127.0.0.1", spec).await;
    let reopened = app.call("open", args).await;
    assert_eq!(
        app.call(
            "query",
            json!({"handle":reopened["handle"],"sql":"SELECT id FROM data"})
        )
        .await["rows"][0]["id"]["value"],
        "42"
    );
    app.stop().await;
}
