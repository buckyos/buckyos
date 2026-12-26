//! A user lets one App read a folder while they are away (src/app_grant.rs), over real HTTP.

use buckyos_api::*;
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use nfs_server::config::{AuthMode, ExportRoot, ServerConfig};
use nfs_server::state::{AppState, SharedState};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PRIVATE: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PUBLIC: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

fn token(user: &str, kind: TokenPrincipalKind, target: &str) -> String {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 3600),
        iss: Some(VERIFY_HUB_UNIQUE_ID.into()),
        jti: None,
        sub: Some(user.into()),
        appid: None,
        sudo: false,
        extra: Default::default(),
    };
    bind_token_principal_kind(&mut token, kind);
    bind_token_target(&mut token, &AuthTarget::from_canonical_key(target).unwrap(), TokenUse::Session).unwrap();
    token.generate_jwt(None, &EncodingKey::from_ed_pem(PRIVATE.as_bytes()).unwrap()).unwrap()
}

struct Server {
    base: String,
    data: PathBuf,
    state: SharedState,
    _tmp: tempfile::TempDir,
}

struct Client {
    base: String,
    http: reqwest::Client,
    token: String,
    session: String,
    grant: Option<String>,
    seq: AtomicU64,
}

async fn start() -> Server {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("exports");
    for d in ["home/alice/photos/2024", "home/alice/private", "home/bob/album", "home/bob/other", "srv"] {
        std::fs::create_dir_all(data.join(d)).unwrap();
    }
    for f in ["home/alice/photos/a.jpg", "home/alice/photos/2024/b.jpg", "home/alice/private/diary.txt", "home/bob/album/c.jpg"] {
        std::fs::write(data.join(f), f).unwrap();
    }
    std::os::unix::fs::symlink(data.join("home/alice/private"), data.join("home/alice/photos/away")).unwrap();
    std::os::unix::fs::symlink(data.join("home/alice/private/diary.txt"), data.join("home/alice/photos/link.txt")).unwrap();
    let mut config = ServerConfig::new(
        tmp.path().join("fsdb"),
        vec![
            ExportRoot { id: "home".into(), path: data.join("home") },
            ExportRoot { id: "srv".into(), path: data.join("srv") },
        ],
    );
    config.auth = AuthMode::TestKey { public_key: PUBLIC.into(), zone_owner: "owner".into() };
    let state = AppState::new(config).unwrap();
    let app = nfs_server::server::build_router(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { base, data, state, _tmp: tmp }
}

impl Server {
    async fn client(&self, token: String) -> Client {
        let mut c = Client {
            base: self.base.clone(),
            http: reqwest::Client::new(),
            token,
            session: String::new(),
            grant: None,
            seq: AtomicU64::new(1),
        };
        let hello = c.call("hello", json!({"args": {"versions": ["nfsp/0"]}})).await;
        assert!(hello["result"]["features"].as_array().unwrap().contains(&json!("grant.app")), "{hello}");
        c.session = hello["result"]["session"].as_str().unwrap().to_string();
        c
    }

    async fn user(&self, user: &str) -> Client {
        self.client(token(user, TokenPrincipalKind::User, "system:control-panel")).await
    }

    async fn app(&self, instance: &str, grant: &Value) -> Client {
        let user = instance.split_once('@').unwrap().1;
        let mut c = self.client(token(user, TokenPrincipalKind::App, &format!("app:{instance}"))).await;
        c.grant = Some(grant["cap_id"].as_str().unwrap().to_string());
        c
    }
}

impl Client {
    async fn call(&self, method: &str, mut body: Value) -> Value {
        body["session"] = json!(self.session);
        body["seq"] = json!(self.seq.fetch_add(1, Ordering::SeqCst));
        if let Some(g) = &self.grant {
            body["grant"] = json!(g);
        }
        let url = format!("{}/nfs/v1/{}", self.base, method);
        self.http.post(url).bearer_auth(&self.token).json(&body).send().await.unwrap().json().await.unwrap()
    }

    async fn ok(&self, method: &str, body: Value) -> Value {
        let v = self.call(method, body).await;
        assert_eq!(v["ok"], true, "{method}: {v}");
        v["result"].clone()
    }

    async fn reason(&self, method: &str, body: Value) -> String {
        let v = self.call(method, body).await;
        assert_eq!(v["ok"], false, "{method}: {v}");
        v["error"]["reason"].as_str().unwrap_or(v["error"]["code"].as_str().unwrap()).to_string()
    }

    async fn grant(&self, path: &str, app: &str) -> Value {
        self.ok("grant", json!({"args": {"subtree": {"path": path}, "app_instance": app}})).await
    }

    async fn names(&self, path: &str) -> Vec<String> {
        let r = self.ok("list", json!({"at": {"path": path}})).await;
        r["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect()
    }

    async fn node(&self, path: &str) -> String {
        self.ok("stat", json!({"at": {"path": path}})).await["ref"]["node_id"].as_str().unwrap().to_string()
    }

    async fn read(&self, node: &str) -> (u16, String) {
        let grant = self.grant.as_deref().map(|g| format!("?grant={g}")).unwrap_or_default();
        let url = format!("{}/nfs/v1/read/{}{}", self.base, node, grant);
        let r = self.http.get(url).bearer_auth(&self.token).send().await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }
}

fn at(path: &str) -> Value {
    json!({"at": {"path": path}})
}

#[tokio::test]
async fn an_app_reads_the_granted_folder_and_nothing_else() {
    let s = start().await;
    let alice = s.user("alice").await;
    let g = alice.grant("/home/alice/photos", "luz@alice").await;
    assert_eq!((&g["subtree"], &g["issuer"], &g["ops"]), (&json!("cyfs:///home/alice/photos"), &json!("alice"), &json!(["list", "read"])));
    let ttl = g["expires_at"].as_i64().unwrap() - g["created_at"].as_i64().unwrap();
    assert_eq!(ttl, 30 * 24 * 3600);

    let luz = s.app("luz@alice", &g).await;
    assert_eq!(luz.names("/home/alice/photos").await, ["2024", "a.jpg", "away", "link.txt"]);
    assert_eq!(luz.names("/home/alice/photos/2024").await, ["b.jpg"]);
    let node = luz.node("/home/alice/photos/2024/b.jpg").await;
    assert_eq!(luz.read(&node).await, (200, "home/alice/photos/2024/b.jpg".to_string()));
    let batch = luz.ok("batch", json!({"at": {"path": "/home/alice/photos"}, "args": {"ops": [{"m": "walk", "args": {"name": "2024"}}, {"m": "list"}]}})).await;
    assert_eq!(batch["completed"], 2, "{batch}");

    // Beside, above and through a link: closed, and no hint whether it exists.
    let diary = alice.node("/home/alice/private/diary.txt").await;
    assert_eq!(luz.read(&diary).await.0, 403);
    for path in ["/", "/home", "/home/alice", "/home/alice/private", "/home/alice/nope", "/home/alice/photos2", "/home/bob/album", "/home/alice/photos/away/diary.txt"] {
        assert_eq!(luz.call("list", at(path)).await["error"]["code"], "PERMISSION_DENIED", "{path}");
    }
    let link = luz.node("/home/alice/photos/link.txt").await;
    assert_eq!(luz.read(&link).await.0, 403);

    // Read only: no writes, no search, no passing it on.
    for (method, body) in [
        ("mkdir", json!({"at": {"path": "/home/alice/photos"}, "args": {"name": "x"}})),
        ("delete", json!({"at": {"path": "/home/alice/photos"}, "args": {"name": "a.jpg"}})),
        ("open_write", json!({"at": {"path": "/home/alice/photos"}, "args": {"name": "x", "size": 1}})),
        ("search", json!({"args": {"q": "jpg"}})),
        ("get_acl", at("/home/alice/photos")),
        ("grant", json!({"args": {"subtree": {"path": "/home/alice/photos"}, "app_instance": "luz@alice"}})),
        ("list_grants", json!({})),
    ] {
        assert_eq!(luz.reason(method, body).await, "not_granted", "{method}");
    }
    assert!(s.data.join("home/alice/photos/a.jpg").exists());

    // The id alone is worth nothing: without it, for another App, and for another user's copy.
    let mut bare = s.app("luz@alice", &g).await;
    bare.grant = None;
    assert_eq!(bare.reason("list", at("/home/alice/photos")).await, "delegated_session");
    for other in ["other@alice", "luz@bob"] {
        let other = s.app(other, &g).await;
        assert_eq!(other.reason("list", at("/home/alice/photos")).await, "not_granted");
        assert_eq!(other.read(&node).await.0, 403);
    }
}

#[tokio::test]
async fn access_ends_when_it_should() {
    let s = start().await;
    let alice = s.user("alice").await;
    let photos = at("/home/alice/photos");

    let g = alice.grant("/home/alice/photos", "luz@alice").await;
    let luz = s.app("luz@alice", &g).await;
    luz.ok("list", photos.clone()).await;
    let bob = s.user("bob").await;
    assert_eq!(bob.reason("revoke", json!({"args": {"cap_id": g["cap_id"]}})).await, "NOT_FOUND");
    assert_eq!(alice.ok("list_grants", json!({})).await["grants"], json!([g]));
    assert_eq!(bob.ok("list_grants", json!({})).await["grants"], json!([]));
    alice.ok("revoke", json!({"args": {"cap_id": g["cap_id"]}})).await;
    assert_eq!(luz.reason("list", photos.clone()).await, "grant_revoked");
    assert_eq!(alice.ok("list_grants", json!({})).await["grants"], json!([]));

    // Renewing keeps the id; a run-out one says so.
    let short = json!({"args": {"subtree": {"path": "/home/alice/photos"}, "app_instance": "luz@alice", "ops": ["list"], "ttl": 1}});
    let g = alice.ok("grant", short).await;
    let luz = s.app("luz@alice", &g).await;
    // Names without contents.
    assert_eq!(luz.names("/home/alice/photos/2024").await, ["b.jpg"]);
    let node = luz.node("/home/alice/photos/a.jpg").await;
    assert_eq!(luz.read(&node).await.0, 403);
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    assert_eq!(luz.reason("list", photos.clone()).await, "grant_expired");
    assert_eq!(alice.grant("/home/alice/photos", "luz@alice").await["cap_id"], g["cap_id"]);
    luz.ok("list", photos.clone()).await;
    assert_eq!(luz.read(&node).await.0, 200);

    // The folder is moved: the App still reads that folder. Deleted: a new one of that name is another.
    let home = alice.ok("stat", at("/home/alice")).await["ref"].clone();
    alice.ok("move", json!({"args": {"from": {"parent_ref": home, "name": "photos"}, "to": {"parent_ref": home, "name": "pictures"}}})).await;
    assert_eq!(luz.names("/home/alice/pictures/2024").await, ["b.jpg"]);
    alice.ok("delete", json!({"at": {"path": "/home/alice"}, "args": {"name": "pictures", "recursive": true}})).await;
    alice.ok("mkdir", json!({"at": {"path": "/home/alice"}, "args": {"name": "pictures"}})).await;
    assert_eq!(luz.reason("list", at("/home/alice/pictures")).await, "grant_revoked");

    // The App is uninstalled.
    let g = alice.grant("/home/alice/private", "luz@alice").await;
    let kept = alice.grant("/home/alice/private", "other@alice").await;
    s.state.end_app_grants("luz@alice").unwrap();
    assert_eq!(s.app("luz@alice", &g).await.reason("list", at("/home/alice/private")).await, "grant_revoked");
    s.app("other@alice", &kept).await.ok("list", at("/home/alice/private")).await;
}

#[tokio::test]
async fn an_app_never_reads_more_than_its_user() {
    let s = start().await;
    let (alice, bob) = (s.user("alice").await, s.user("bob").await);
    let grant = json!({"args": {"subtree": {"path": "/home/bob/album"}, "app_instance": "luz@alice"}});
    assert_eq!(alice.reason("grant", grant.clone()).await, "PERMISSION_DENIED");
    let share = |entries: Value| json!({"at": {"path": "/home/bob/album"}, "args": {"inherit": true, "entries": entries}});
    bob.ok("set_acl", share(json!([{"principal": "user:alice", "level": "write"}]))).await;
    let g = alice.ok("grant", grant).await;
    let luz = s.app("luz@alice", &g).await;
    let listing = luz.ok("list", at("/home/bob/album")).await;
    assert_eq!(listing["container"]["access_level"], "read");
    // Bob sees who reads his folder.
    assert_eq!(bob.ok("list_grants", json!({})).await["grants"], json!([g]));
    bob.ok("set_acl", share(json!([]))).await;
    assert_eq!(luz.reason("list", at("/home/bob/album")).await, "not_granted");
}

#[tokio::test]
async fn what_cannot_be_granted_is_refused() {
    let s = start().await;
    let alice = s.user("alice").await;
    let args = |change: Value| {
        let mut args = json!({"subtree": {"path": "/home/alice/photos"}, "app_instance": "luz@alice"});
        for (k, v) in change.as_object().unwrap() {
            args[k] = v.clone();
        }
        json!({ "args": args })
    };
    for bad in [
        json!({"ops": ["read"]}),
        json!({"ops": ["list", "write"]}),
        json!({"ops": ["list", "watch"]}),
        json!({"ttl": 0}),
        json!({"ttl": 366 * 24 * 3600}),
        json!({"app_instance": "luz"}),
        json!({"audience": "luz"}),
        json!({"subtree": {"path": "/home/alice/photos/a.jpg"}}),
    ] {
        assert_eq!(alice.reason("grant", args(bad.clone())).await, "INVALID_ARGUMENT", "{bad}");
    }
    assert_eq!(alice.reason("grant", args(json!({"app_instance": "luz@bob"}))).await, "other_users_app");
    // An App's own page holds a session of the user, but the user decides on a page of the system.
    let page = s.client(token("alice", TokenPrincipalKind::User, "app:luz@alice")).await;
    assert_eq!(page.reason("grant", args(json!({}))).await, "system_page_required");
    // The owner reaches a folder behind a link, the App would not.
    let owner = s.user("owner").await;
    std::fs::create_dir(s.data.join("home/alice/private/deep")).unwrap();
    let behind = json!({"args": {"subtree": {"path": "/home/alice/photos/away/deep"}, "app_instance": "luz@owner"}});
    assert_eq!(owner.reason("grant", behind).await, "symlink");
    owner.grant("/srv", "luz@owner").await;
}
