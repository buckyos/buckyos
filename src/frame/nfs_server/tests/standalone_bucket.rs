use buckyos_api::{
    bind_token_principal_kind, bind_token_target, AuthTarget, TokenPrincipalKind, TokenUse,
    VERIFY_HUB_UNIQUE_ID,
};
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use std::fs;
use std::net::TcpListener;
use std::process::{Child, Command};
use std::time::Duration;

const PHOTOS: &str = "photo-album.example.bns.did";
const EDITOR: &str = "editor";
const UNLISTED: &str = "unlisted";

struct Server {
    child: Child,
    _dir: tempfile::TempDir,
    base: String,
    http: Client,
    signing_key: EncodingKey,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    async fn start(installed_apps: Option<&[&str]>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir_all(home.join("alice")).unwrap();
        let (pem, jwk) = name_lib::generate_ed25519_key_pair();
        let signing_key = EncodingKey::from_ed_pem(pem.as_bytes()).unwrap();
        let mut auth = json!({"public_key": jwk["x"], "zone_owner": "alice"});
        if let Some(apps) = installed_apps {
            auth["installed_apps"] = json!(apps);
        }
        let mut specs = json!({});
        for app in [PHOTOS, EDITOR, UNLISTED] {
            specs[app] = json!({
                "storage_quota_mib": 1,
                "buckets": {"published": {"kind": "data", "data_policy": "app_data"}}
            });
        }
        fs::write(dir.path().join("auth.json"), auth.to_string()).unwrap();
        fs::write(dir.path().join("specs.json"), specs.to_string()).unwrap();
        let http = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let addr = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_nfs_server"))
            .current_dir(dir.path())
            .env("BUCKYOS_ROOT", dir.path())
            .arg("--listen")
            .arg(addr.to_string())
            .arg("--debug-api")
            .args(["--data-dir", "state"])
            .args(["--named-store", "objects"])
            .arg("--export")
            .arg(format!("home={}", home.display()))
            .args(["--auth-test-config", "auth.json"])
            .args(["--bucket-specs", "specs.json"])
            .args(["--log-level", "error"])
            .spawn()
            .unwrap();
        let mut server = Self {
            child,
            _dir: dir,
            base: format!("http://{addr}"),
            http,
            signing_key,
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            while tokio::net::TcpStream::connect(addr).await.is_err() {
                if let Some(status) = server.child.try_wait().unwrap() {
                    panic!("nfs_server exited during startup: {status}");
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("nfs_server startup timed out");
        server
    }

    fn token(&self, app: &str, kind: TokenPrincipalKind) -> String {
        let mut token = RPCSessionToken {
            token_type: RPCSessionTokenType::JWT,
            token: None,
            aud: None,
            exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 600),
            iss: Some(VERIFY_HUB_UNIQUE_ID.into()),
            jti: None,
            sub: Some("alice".into()),
            appid: None,
            sudo: false,
            extra: Default::default(),
        };
        let target = AuthTarget::from_canonical_key(&format!("app:{app}@alice")).unwrap();
        bind_token_principal_kind(&mut token, kind);
        bind_token_target(&mut token, &target, TokenUse::Session).unwrap();
        token.generate_jwt(None, &self.signing_key).unwrap()
    }

    async fn rpc(&self, token: &str, method: &str, params: Value) -> Value {
        let body = json!({"method": method, "params": params, "sys": [1, token]});
        self.http
            .post(format!("{}/kapi/nfs-server", self.base))
            .json(&body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn key_state(&self, token: &str, bucket: &str, key: &str) -> Value {
        self.rpc(
            token,
            "bucket.key_state",
            json!({"bucket_id": bucket, "key": key}),
        )
        .await
    }

    async fn create(&self, token: &str, url: &str) -> reqwest::Response {
        self.http
            .put(url)
            .bearer_auth(token)
            .header("If-None-Match", "*")
            .body("fixture")
            .send()
            .await
            .unwrap()
    }

    async fn assert_denied(&self, app: &str, bucket_app: &str) {
        let bucket = format!("user/{bucket_app}/alice/published");
        let url = format!("{}/bucket/v1/{bucket}/check", self.base);
        for kind in [TokenPrincipalKind::App, TokenPrincipalKind::User] {
            let token = self.token(app, kind);
            let state = self.key_state(&token, &bucket, "check").await;
            assert_eq!(
                state["code"], "permission_denied",
                "{kind:?} {app} on {bucket}: {state}"
            );
            let put = self.create(&token, &url).await;
            assert_eq!(
                put.status(),
                StatusCode::FORBIDDEN,
                "{kind:?} {app} on {bucket}"
            );
        }
    }
}

#[tokio::test]
async fn declaring_buckets_alone_does_not_assign_app_roles() {
    for roles in [None, Some([].as_slice())] {
        Server::start(roles)
            .await
            .assert_denied(PHOTOS, PHOTOS)
            .await;
    }
}

#[tokio::test]
async fn installed_apps_can_publish_only_in_their_own_buckets() {
    let server = Server::start(Some(&[PHOTOS, EDITOR])).await;
    server.assert_denied(UNLISTED, UNLISTED).await;
    for (app, other) in [(PHOTOS, EDITOR), (EDITOR, PHOTOS)] {
        server.assert_denied(other, app).await;
        let bucket = format!("user/{app}/alice/published");
        for kind in [TokenPrincipalKind::App, TokenPrincipalKind::User] {
            let owner = server.token(app, kind);
            let outsider = server.token(other, kind);
            let key = format!("albums/{}", kind.as_str());
            let state = |token| server.key_state(token, &bucket, &key);
            let never = state(&owner).await;
            assert_eq!(never["result"]["state"], "never", "{kind:?} {app}: {never}");

            let url = format!("{}/bucket/v1/{bucket}/{key}", server.base);
            let put = server.create(&owner, &url).await;
            assert_eq!(put.status(), StatusCode::CREATED, "{kind:?} {app}");
            let version = put.json::<Value>().await.unwrap()["version"]
                .as_u64()
                .unwrap();
            let live = state(&owner).await;
            assert_eq!(live["result"]["state"], "live", "{live}");
            let read = |token: &str| {
                server
                    .http
                    .get(format!("{url}?version={version}"))
                    .bearer_auth(token)
                    .send()
            };
            let response = read(&owner).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.bytes().await.unwrap().as_ref(), b"fixture");
            assert_eq!(state(&outsider).await["code"], "permission_denied");
            assert_eq!(
                read(&outsider).await.unwrap().status(),
                StatusCode::FORBIDDEN
            );

            let delete =
                json!({"intent": "delete", "key": key, "checkpoint": live["result"]["checkpoint"]});
            let done = server
                .rpc(
                    &owner,
                    "bucket.commit",
                    json!({"bucket_id": bucket, "ops": [delete]}),
                )
                .await;
            assert!(done.get("result").is_some(), "{done}");
            assert_eq!(state(&owner).await["result"]["state"], "deleted");
        }
    }
}
