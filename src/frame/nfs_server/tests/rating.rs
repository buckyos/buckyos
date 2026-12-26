//! NFSP `rating.set` / `rating.get`: one rating per rater on a file's content,
//! users write only their own, a service names the rater, and the same
//! content read by object or by path (with or without a committed hash) has
//! one set of ratings. Tokens are signed with the test key of tests/acl.rs.

use buckyos_api::*;
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use ndn_lib::NamedObject;
use nfs_server::config::{AuthMode, ExportRoot, NamedStoreSource, ServerConfig};
use nfs_server::state::{AppState, SharedState};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PRIVATE: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PUBLIC: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

static RBAC: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

async fn init_rbac() {
    RBAC.get_or_init(|| async {
        let groups = "g, owner, admin\ng, alice, users\ng, bob, users\ng, app:photos, app\ng, aiworkspace, frame\ng, system:control-panel, system\n";
        let policy = overlap_rbac_policy(DEFAULT_RBAC_POLICY, groups);
        rbac::create_enforcer(DEFAULT_RBAC_MODEL.trim(), policy.trim()).await.unwrap();
    })
    .await;
}

fn token(sub: &str, kind: TokenPrincipalKind, target: &str) -> String {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 3600),
        iss: Some(VERIFY_HUB_UNIQUE_ID.into()),
        jti: None,
        sub: Some(sub.into()),
        appid: None,
        sudo: false,
        extra: Default::default(),
    };
    bind_token_principal_kind(&mut token, kind);
    bind_token_target(&mut token, &AuthTarget::from_canonical_key(target).unwrap(), TokenUse::Session).unwrap();
    token.generate_jwt(None, &EncodingKey::from_ed_pem(PRIVATE.as_bytes()).unwrap()).unwrap()
}

fn user(name: &str) -> String {
    token(name, TokenPrincipalKind::User, "system:control-panel")
}

fn service() -> String {
    token("aiworkspace", TokenPrincipalKind::System, "system:aiworkspace")
}

struct Server {
    base: String,
    home: PathBuf,
    state: SharedState,
    http: reqwest::Client,
    _tmp: tempfile::TempDir,
}

async fn start() -> Server {
    init_rbac().await;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("exports/home");
    std::fs::create_dir_all(home.join("alice/trip")).unwrap();
    std::fs::create_dir_all(home.join("bob")).unwrap();
    let mut config = ServerConfig::new(tmp.path().join("fsdb"), vec![ExportRoot { id: "home".into(), path: home.clone() }]);
    config.auth = AuthMode::TestKey { public_key: PUBLIC.into(), zone_owner: "owner".into() };
    config.named_store = NamedStoreSource::Dir(tmp.path().join("store"));
    config.preview_tool_dirs = Some(Vec::new());
    let state = AppState::new(config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = nfs_server::server::build_router(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { base, home, state, http: reqwest::Client::new(), _tmp: tmp }
}

struct Client<'a> {
    srv: &'a Server,
    token: String,
    session: String,
    seq: AtomicU64,
}

impl Server {
    async fn client(&self, token: String) -> Client<'_> {
        let hello: Value = self.http.post(format!("{}/nfs/v1/hello", self.base)).bearer_auth(&token).json(&json!({"args": {}})).send().await.unwrap().json().await.unwrap();
        assert_eq!(hello["ok"], true, "{hello}");
        assert!(hello["result"]["features"].as_array().unwrap().iter().any(|f| f == "rating"), "{hello}");
        Client { srv: self, session: hello["result"]["session"].as_str().unwrap().into(), token, seq: AtomicU64::new(1) }
    }

    /// Puts `data` in the named store as a FileObject `name` that `owner` holds.
    async fn import(&self, owner: &str, name: &str, data: &[u8]) -> String {
        let chunk = ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(data).unwrap();
        let (file_id, body) = ndn_lib::FileObject::new(name.into(), data.len() as u64, chunk.to_string()).gen_obj_id();
        let write = self
            .http
            .put(format!("{}/ndm/proxy/v1/write/chunk/{}", self.base, chunk.to_string()))
            .bearer_auth(user(owner))
            .header("NDM-Chunk-Size", data.len().to_string())
            .header("Content-Type", "application/octet-stream")
            .body(data.to_vec())
            .send()
            .await
            .unwrap();
        assert!(write.status().is_success(), "{}", write.status());
        let manifest = json!({"objects": [{"obj_id": file_id.to_string(), "obj_data": body}], "roots": [file_id.to_string()]});
        let done: Value = self.http.post(format!("{}/ndm/v1/import/finalize", self.base)).bearer_auth(user(owner)).json(&manifest).send().await.unwrap().json().await.unwrap();
        assert_eq!(done["ready"], true, "{done}");
        file_id.to_string()
    }

    fn count(&self, sql: &str, arg: &str) -> i64 {
        rusqlite::Connection::open(self.state.config.db_path()).unwrap().query_row(sql, [arg], |r| r.get(0)).unwrap()
    }

    fn rows(&self, anchor: &str) -> i64 {
        self.count("SELECT COUNT(*) FROM meta_records WHERE anchor=?1 AND ns='rating'", anchor)
    }

    fn hashed(&self, name: &str) -> i64 {
        self.count("SELECT COUNT(*) FROM preview_inputs WHERE source LIKE '%/' || ?1", name)
    }
}

impl Client<'_> {
    async fn call(&self, method: &str, mut body: Value) -> Value {
        body["session"] = json!(self.session);
        if method == "rating.set" || method == "set_meta" || method.starts_with("open_write") || method == "commit_file" {
            body["seq"] = json!(self.seq.fetch_add(1, Ordering::SeqCst));
        }
        self.srv.http.post(format!("{}/nfs/v1/{method}", self.srv.base)).bearer_auth(&self.token).json(&body).send().await.unwrap().json().await.unwrap()
    }

    async fn ok(&self, method: &str, body: Value) -> Value {
        let v = self.call(method, body).await;
        assert_eq!(v["ok"], true, "{method}: {v}");
        v["result"].clone()
    }

    async fn err(&self, method: &str, body: Value, code: &str) -> Value {
        let v = self.call(method, body).await;
        assert_eq!(v["ok"], false, "{method} unexpectedly ok: {v}");
        assert_eq!(v["error"]["code"], code, "{method}: {v}");
        v["error"].clone()
    }

    async fn rate_at(&self, path: &str, value: Value) -> Value {
        self.call("rating.set", json!({"at": {"path": path}, "args": {"value": value}})).await
    }

    /// Uploads `data` over `parent/name` through NFSP (commit_file records the content hash).
    async fn upload(&self, parent: &str, name: &str, data: &[u8]) {
        let parent_ref = self.ok("resolve", json!({"at": {"path": parent}})).await["ref"].clone();
        let ow = self.ok("open_write", json!({"args": {"parent_ref": parent_ref, "name": name, "size": data.len()}})).await;
        let fb = ow["fb_handle"].as_str().unwrap();
        let resp = self
            .srv
            .http
            .patch(format!("{}/nfs/v1/uploads/{}", self.srv.base, fb))
            .bearer_auth(&self.token)
            .header("Upload-Offset", 0)
            .header("Content-Type", "application/offset+octet-stream")
            .body(data.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 204);
        self.ok("commit_file", json!({"at": {"path": parent}, "args": {"name": name, "fb_handle": fb, "lease_id": ow["lease"]["lease_id"], "overwrite": true}})).await;
    }
}

fn content_id(data: &[u8]) -> String {
    ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(data).unwrap().to_string()
}

#[tokio::test]
async fn one_rating_per_rater_and_only_your_own() {
    let srv = start().await;
    let photo = b"\xff\xd8\xff\xe0 a photo of the temple";
    std::fs::write(srv.home.join("alice/trip/temple.jpg"), photo).unwrap();
    let anchor = content_id(photo);
    let alice = srv.client(user("alice")).await;

    let set = alice.rate_at("/home/alice/trip/temple.jpg", json!(4)).await;
    assert_eq!(set["ok"], true, "{set}");
    assert_eq!(set["result"], json!({"anchor": anchor, "ratings": {"alice": 4}, "mine": 4, "rater": "alice"}));
    let again = alice.rate_at("/home/alice/trip/temple.jpg", json!(0)).await;
    assert_eq!(again["result"]["ratings"], json!({"alice": 0}), "{again}");
    assert_eq!(srv.rows(&anchor), 1);

    let someone_else = alice.call("rating.set", json!({"at": {"path": "/home/alice/trip/temple.jpg"}, "args": {"value": 5, "rater": "bob"}})).await;
    assert_eq!(someone_else["error"]["code"], "PERMISSION_DENIED", "{someone_else}");
    let as_self = alice.call("rating.set", json!({"at": {"path": "/home/alice/trip/temple.jpg"}, "args": {"value": 5, "rater": "alice"}})).await;
    assert_eq!(as_self["result"]["mine"], 5, "{as_self}");
    for bad in [json!(6), json!(3.5), json!("4"), json!(-1)] {
        alice.err("rating.set", json!({"at": {"path": "/home/alice/trip/temple.jpg"}, "args": {"value": bad}}), "INVALID_ARGUMENT").await;
    }
    alice.err("rating.set", json!({"at": {"path": "/home/alice/trip/temple.jpg"}, "args": {}}), "INVALID_ARGUMENT").await;
    alice.err("rating.set", json!({"at": {"path": "/home/alice/trip"}, "args": {"value": 3}}), "INVALID_ARGUMENT").await;
    let no_seq = srv.http.post(format!("{}/nfs/v1/rating.set", srv.base)).bearer_auth(&alice.token).json(&json!({"session": alice.session, "at": {"path": "/home/alice/trip/temple.jpg"}, "args": {"value": 1}})).send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(no_seq["error"]["code"], "INVALID_ARGUMENT", "a write op needs seq: {no_seq}");

    let cleared = alice.rate_at("/home/alice/trip/temple.jpg", Value::Null).await;
    assert_eq!(cleared["result"], json!({"anchor": anchor, "ratings": {}, "mine": null, "rater": "alice"}));
    assert_eq!(srv.rows(&anchor), 0);

    let bob = srv.client(user("bob")).await;
    bob.err("rating.set", json!({"at": {"path": "/home/alice/trip/temple.jpg"}, "args": {"value": 5}}), "PERMISSION_DENIED").await;
    let got = bob.ok("rating.get", json!({"args": {"ats": [{"path": "/home/alice/trip/temple.jpg"}]}})).await;
    assert_eq!(got["items"][0]["error"]["code"], "PERMISSION_DENIED", "{got}");

    let app = srv.client(token("alice", TokenPrincipalKind::App, "app:photos@alice")).await;
    let refused = app.err("rating.set", json!({"at": {"path": "/home/alice/trip/temple.jpg"}, "args": {"value": 5}}), "PERMISSION_DENIED").await;
    assert_eq!(refused["reason"], "delegated_session", "{refused}");
}

#[tokio::test]
async fn a_service_rates_for_the_rater_it_names() {
    let srv = start().await;
    let photo = b"\xff\xd8\xff\xe0 the bamboo grove";
    let obj = srv.import("alice", "bamboo.jpg", photo).await;
    let anchor = content_id(photo);
    let aiws = srv.client(service()).await;

    let missing = aiws.err("rating.set", json!({"args": {"obj": obj, "value": 4}}), "INVALID_ARGUMENT").await;
    assert!(missing["message"].as_str().unwrap().contains("rater"), "{missing}");
    let maya = aiws.ok("rating.set", json!({"args": {"obj": obj, "value": 4, "rater": "did:web:maya.example.com"}})).await;
    assert_eq!(maya, json!({"anchor": anchor, "ratings": {"did:web:maya.example.com": 4}, "mine": 4, "rater": "did:web:maya.example.com"}));
    aiws.ok("rating.set", json!({"args": {"obj": obj, "value": 2, "rater": "bob"}})).await;
    aiws.err("rating.set", json!({"args": {"obj": obj, "value": 2, "rater": ""}}), "INVALID_ARGUMENT").await;
    aiws.err("rating.set", json!({"at": {"path": "/home/alice/x"}, "args": {"obj": obj, "value": 2, "rater": "bob"}}), "INVALID_ARGUMENT").await;

    let got = aiws.ok("rating.get", json!({"args": {"objs": [obj, "not an id"]}})).await;
    assert_eq!(got["items"][0], json!({"obj": obj, "anchor": anchor, "ratings": {"did:web:maya.example.com": 4, "bob": 2}, "mine": null}));
    assert_eq!(got["items"][1]["error"]["code"], "INVALID_ARGUMENT", "{got}");

    let alice = srv.client(user("alice")).await;
    let seen = alice.ok("rating.get", json!({"args": {"objs": [obj]}})).await;
    assert_eq!(seen["items"][0]["mine"], Value::Null);
    assert_eq!(seen["items"][0]["ratings"]["bob"], 2);
    let bob = srv.client(user("bob")).await;
    let denied = bob.ok("rating.get", json!({"args": {"objs": [obj]}})).await;
    assert_eq!(denied["items"][0]["error"]["code"], "PERMISSION_DENIED", "bob holds nothing: {denied}");
    bob.err("rating.set", json!({"args": {"obj": obj, "value": 5}}), "PERMISSION_DENIED").await;
}

#[tokio::test]
async fn the_same_photo_has_one_set_of_ratings_by_object_and_by_path() {
    let srv = start().await;
    let photo: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let anchor = content_id(&photo);
    std::fs::write(srv.home.join("alice/trip/IMG_0001.jpg"), &photo).unwrap();
    std::fs::write(srv.home.join("alice/trip/committed.jpg"), b"older bytes").unwrap();
    let alice = srv.client(user("alice")).await;
    alice.ok("set_meta", json!({"at": {"path": "/home/alice/trip/committed.jpg"}, "args": {"records": [{"ns": "user", "key": "note", "value": "x"}]}})).await;
    alice.upload("/home/alice/trip", "committed.jpg", &photo).await;
    let stat = alice.ok("stat", json!({"at": {"path": "/home/alice/trip/committed.jpg"}, "want": ["ident"]})).await;
    assert!(stat["obj_id"].as_str().is_some_and(|h| h.starts_with("sha256:")), "the upload recorded the hash: {stat}");
    let obj = srv.import("alice", "renamed in a workspace.jpg", &photo).await;

    let by_obj = alice.ok("rating.set", json!({"args": {"obj": obj, "value": 5}})).await;
    assert_eq!(by_obj["anchor"], anchor);
    let aiws = srv.client(service()).await;
    aiws.ok("rating.set", json!({"at": {"path": "/home/alice/trip/IMG_0001.jpg"}, "args": {"value": 1, "rater": "did:web:tom.example.com"}})).await;

    let got = alice
        .ok("rating.get", json!({"args": {"objs": [obj], "ats": [{"path": "/home/alice/trip/IMG_0001.jpg"}, {"path": "/home/alice/trip/committed.jpg"}]}}))
        .await;
    let items = got["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    for item in items {
        assert_eq!(item["anchor"], anchor, "{item}");
        assert_eq!(item["ratings"], json!({"alice": 5, "did:web:tom.example.com": 1}), "{item}");
        assert_eq!(item["mine"], 5, "{item}");
    }
    assert_eq!(items[1]["at"], json!({"path": "/home/alice/trip/IMG_0001.jpg"}));
    assert_eq!(srv.hashed("IMG_0001.jpg"), 1, "a file without a committed hash is hashed once and kept");
    assert_eq!(srv.hashed("committed.jpg"), 1, "the commit recorded the hash it had");

    std::fs::write(srv.home.join("alice/trip/IMG_0001.jpg"), b"edited elsewhere").unwrap();
    let edited = alice.ok("rating.get", json!({"args": {"ats": [{"path": "/home/alice/trip/IMG_0001.jpg"}]}})).await;
    assert_eq!(edited["items"][0]["anchor"], content_id(b"edited elsewhere"), "{edited}");
    assert_eq!(edited["items"][0]["ratings"], json!({}));
}
