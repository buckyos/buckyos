//! Application object buckets through nfs-server: buckets declared by app
//! specs and created lazily, kRPC `bucket.*`, the `/bucket/v1` data plane with
//! RBAC (real model + default policy), capability tokens, holding proof and
//! `auto_bind` on import finalize. Tokens use the test key of tests/ndm.rs.

use buckyos_api::*;
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use ndn_lib::NamedObject;
use nfs_server::config::{AuthMode, ExportRoot, NamedStoreSource, ServerConfig};
use nfs_server::state::{AppState, SharedState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

const PRIVATE: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PUBLIC: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

static RBAC: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

async fn init_rbac() {
    RBAC.get_or_init(|| async {
        let groups = "g, owner, admin\ng, alice, users\ng, bob, users\ng, app:photos, app\ng, app:editor, app\ng, system:control-panel, system\n";
        let policy = overlap_rbac_policy(DEFAULT_RBAC_POLICY, groups);
        rbac::create_enforcer(DEFAULT_RBAC_MODEL.trim(), policy.trim()).await.unwrap();
    })
    .await;
}

fn token(sub: &str, kind: TokenPrincipalKind, target: &str) -> String {
    signed(sub, kind, target, false)
}

fn signed(sub: &str, kind: TokenPrincipalKind, target: &str, sudo: bool) -> String {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: None,
        exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 3600),
        iss: Some(VERIFY_HUB_UNIQUE_ID.into()),
        jti: None,
        sub: Some(sub.into()),
        appid: None,
        sudo,
        extra: Default::default(),
    };
    bind_token_principal_kind(&mut token, kind);
    bind_token_target(&mut token, &AuthTarget::from_canonical_key(target).unwrap(), TokenUse::Session).unwrap();
    token.generate_jwt(None, &EncodingKey::from_ed_pem(PRIVATE.as_bytes()).unwrap()).unwrap()
}

/// The user in their own system UI.
fn ui(name: &str) -> String {
    token(name, TokenPrincipalKind::User, "system:control-panel")
}

/// The user signed in on an app's origin.
fn via(name: &str, app: &str) -> String {
    token(name, TokenPrincipalKind::User, &format!("app:{app}@{name}"))
}

struct Server {
    base: String,
    state: SharedState,
    http: reqwest::Client,
    _tmp: tempfile::TempDir,
}

async fn start() -> Server {
    init_rbac().await;
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("exports");
    std::fs::create_dir_all(data.join("home/alice")).unwrap();
    let mut config = ServerConfig::new(tmp.path().join("fsdb"), vec![ExportRoot { id: "home".into(), path: data.join("home") }]);
    config.auth = AuthMode::TestKey { public_key: PUBLIC.into(), zone_owner: "owner".into() };
    config.named_store = NamedStoreSource::Dir(tmp.path().join("store"));
    config.bucket_specs = serde_json::from_value(json!({
        "photos": {
            "storage_quota_mib": 1,
            "buckets": {
                "library": {"kind": "data", "data_policy": "documents"},
                "index": {"kind": "data", "data_policy": "app_data", "quota_mib": 1},
                "drop": {"kind": "data", "data_policy": "app_data", "scope": "zone"}
            }
        },
        "editor": {"buckets": {
            "notes": {"kind": "object", "data_policy": "documents"},
            "pages": {"kind": "data", "data_policy": "app_data"}
        }}
    }))
    .unwrap();
    let state = AppState::new(config).unwrap();
    Server { base: serve(&state).await, state, http: reqwest::Client::new(), _tmp: tmp }
}

async fn serve(state: &SharedState) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = nfs_server::server::build_router(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

impl Server {
    /// The service comes up again on the same data.
    async fn restart(&mut self) {
        self.state = AppState::new(self.state.config.clone()).unwrap();
        self.base = serve(&self.state).await;
    }

    async fn finalize(&self, auth: &str, objects: &[(ndn_lib::ObjId, String)], root: &ndn_lib::ObjId) -> (StatusCode, Value) {
        let objects: Vec<_> = objects.iter().map(|(id, body)| json!({"obj_id": id.to_string(), "obj_data": body})).collect();
        let manifest = json!({"objects": objects, "roots": [root.to_string()]});
        let resp = self.http.post(format!("{}/ndm/v1/import/finalize", self.base)).bearer_auth(auth).json(&manifest).send().await.unwrap();
        (resp.status(), resp.json().await.unwrap())
    }

    /// Ends what an upload holds for a day by itself, then collects everything no longer held.
    async fn collect(&self, holder: &str) {
        let mgr = self.state.share.store(&self.state.config).await.unwrap();
        mgr.unpin_owner(&format!("ndm-hold:{holder}")).await.unwrap();
        loop {
            mgr.maintenance_round(false).await.unwrap();
            let gc = mgr.evict_unprotected(std::time::Duration::ZERO, 0).await.unwrap();
            assert!(!gc.deferred);
            if gc.evicted_objects + gc.evicted_chunks == 0 {
                return;
            }
        }
    }

    async fn call(&self, token: &str, method: &str, params: Value) -> Result<Value, (String, Value)> {
        let body = json!({"method": method, "params": params, "sys": [1, token]});
        let v: Value = self.http.post(format!("{}/kapi/nfs-server", self.base)).json(&body).send().await.unwrap().json().await.unwrap();
        match v.get("result") {
            Some(r) => Ok(r.clone()),
            None => Err((v["code"].as_str().unwrap_or_default().to_string(), v)),
        }
    }

    fn data(&self, method: Method, path: &str, auth: Option<&str>) -> reqwest::RequestBuilder {
        let r = self.http.request(method, format!("{}/bucket/v1/{}", self.base, path));
        match auth {
            Some(t) => r.bearer_auth(t),
            None => r,
        }
    }

    async fn write_chunk(&self, auth: &str, data: &[u8]) -> StatusCode {
        let chunk = ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(data).unwrap();
        self.http
            .put(format!("{}/ndm/proxy/v1/write/chunk/{}", self.base, chunk.to_string()))
            .header("NDM-Chunk-Size", data.len().to_string())
            .header("Content-Type", "application/octet-stream")
            .body(data.to_vec())
            .bearer_auth(auth)
            .send()
            .await
            .unwrap()
            .status()
    }
}

fn file_of(name: &str, data: &[u8]) -> (ndn_lib::ObjId, String) {
    let chunk = ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(data).unwrap();
    ndn_lib::FileObject::new(name.into(), data.len() as u64, chunk.to_string()).gen_obj_id()
}

const LIB: &str = "user/photos/alice/library";

#[tokio::test]
async fn declared_buckets_data_plane_and_rbac() {
    let srv = start().await;
    let alice_photos = via("alice", "photos");

    // Only declared buckets exist (D7).
    let resp = srv.data(Method::PUT, "user/photos/alice/nope/a.txt", Some(&alice_photos)).body("x").send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let put = srv
        .data(Method::PUT, &format!("{LIB}/2026/a.txt"), Some(&alice_photos))
        .header("content-type", "text/plain")
        .header("x-bucky-meta-album", "trip")
        .body("hello bucket")
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::CREATED);
    let put: Value = put.json().await.unwrap();
    let obj_id = put["obj_id"].as_str().unwrap().to_string();

    // `<img src>` style: the SSO cookie authenticates the read.
    let get = srv
        .http
        .get(format!("{}/bucket/v1/{LIB}/2026/a.txt", srv.base))
        .header("cookie", format!("buckyos_session_token={}", ui("alice")))
        .send()
        .await
        .unwrap();
    assert_eq!(get.status(), StatusCode::OK);
    assert_eq!(get.headers()["etag"], format!("\"{obj_id}\""));
    assert_eq!(get.headers()["x-bucky-meta-album"], "trip");
    assert_eq!(get.text().await.unwrap(), "hello bucket");
    let range = srv.data(Method::GET, &format!("{LIB}/2026/a.txt"), Some(&alice_photos)).header("range", "bytes=6-").send().await.unwrap();
    assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(range.text().await.unwrap(), "bucket");

    // Other users, other apps, anonymous: nothing.
    for who in [Some(ui("bob")), Some(via("alice", "editor")), None] {
        let r = srv.data(Method::GET, &format!("{LIB}/2026/a.txt"), who.as_deref()).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
    }
    // HEAD has no body: the header says which error it is, and no more than GET says to somebody without access.
    for (path, who, status, code) in [
        ("user/photos/alice/nope/a.txt".to_string(), Some(alice_photos.clone()), 404, "bucket_not_found"),
        (format!("{LIB}/2026/none.txt"), Some(alice_photos.clone()), 404, "no_such_key"),
        (format!("{LIB}/2026/none.txt"), Some(ui("bob")), 403, "permission_denied"),
        (format!("{LIB}/2026/a.txt"), Some(ui("bob")), 403, "permission_denied"),
        (format!("{LIB}/2026/a.txt"), None, 403, "permission_denied"),
    ] {
        let head = srv.data(Method::HEAD, &path, who.as_deref()).send().await.unwrap();
        assert_eq!((head.status().as_u16(), head.headers()["x-bucky-error-code"].to_str().unwrap()), (status, code), "{path}");
        let get = srv.data(Method::GET, &path, who.as_deref()).send().await.unwrap();
        assert_eq!(get.json::<Value>().await.unwrap()["error"], code);
    }
    // The zone owner may list and read (D16) but not write.
    assert_eq!(srv.data(Method::GET, &format!("{LIB}/2026/a.txt"), Some(&ui("owner"))).send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(
        srv.data(Method::PUT, &format!("{LIB}/admin.txt"), Some(&ui("owner"))).body("x").send().await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // kRPC: list, stat, objects.
    let list = srv.call(&alice_photos, "bucket.list", json!({})).await.unwrap();
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|b| b["bucket_id"].as_str().unwrap()).collect();
    assert!(ids.contains(&LIB) && ids.contains(&"user/photos/alice/index"), "{ids:?}");
    assert!(!ids.contains(&"zone/photos/_/drop"), "zone buckets are not shared by default");
    let objs = srv.call(&alice_photos, "bucket.list_objects", json!({"bucket_id": LIB, "delimiter": "/"})).await.unwrap();
    assert_eq!(objs["common_prefixes"], json!(["2026/"]));
    let stat = srv.call(&alice_photos, "bucket.stat", json!({"bucket_id": LIB})).await.unwrap();
    assert_eq!((stat["key_count"].as_u64(), stat["versioning"].as_bool()), (Some(1), Some(true)));

    // Knowing alice's ObjId does not let bob bind it (§6.4).
    let err = srv.call(&via("bob", "photos"), "bucket.put", json!({"bucket_id": "user/photos/bob/index", "key": "stolen", "obj_id": obj_id})).await;
    assert_eq!(err.unwrap_err().0, "not_held");

    // An app does not manage user documents; the user does, from their own UI.
    let grant = json!({"bucket_id": LIB, "grantee": {"kind": "zone_users"}, "prefix": "2026/", "actions": ["list", "read"]});
    assert_eq!(srv.call(&alice_photos, "bucket.grant", grant.clone()).await.unwrap_err().0, "permission_denied");
    srv.call(&ui("alice"), "bucket.grant", grant).await.unwrap();
    let bobs_view = srv.call(&ui("bob"), "bucket.list_objects", json!({"bucket_id": LIB})).await.unwrap();
    assert_eq!(bobs_view["items"].as_array().unwrap().len(), 1, "the family album grant");
    // Holding read is enough to hand out a read link (§4.4.5).
    let req = json!({"bucket_id": LIB, "key": "2026/a.txt", "actions": ["read"], "expires_at": bucket_store::now_ms() + 600_000});
    let issued = srv.call(&alice_photos, "bucket.create_access_token", req).await.unwrap();
    let path = issued["path"].as_str().unwrap();
    let shared = srv.http.get(format!("{}{}", srv.base, path)).send().await.unwrap();
    assert_eq!(shared.status(), StatusCode::OK, "a capability token needs no Zone identity");
    let token = issued["token"].as_str().unwrap();
    let listing = srv.call("", "bucket.list_objects", json!({"bucket_id": LIB, "access_token": token})).await;
    assert_eq!(listing.unwrap_err().0, "permission_denied");

    // Copying within alice's own buckets is fine (read on the source).
    let copied = srv
        .call(&alice_photos, "bucket.copy", json!({"src_bucket_id": LIB, "src_key": "2026/a.txt", "dst_bucket_id": "user/photos/alice/index", "dst_key": "a"}))
        .await
        .unwrap();
    assert_eq!(copied["etag"], json!(obj_id));

    // Quota: the 1 MiB app bucket refuses new bytes beyond it.
    let big = vec![1u8; 1024 * 1024];
    let r = srv.data(Method::PUT, "user/photos/alice/index/big", Some(&alice_photos)).body(big).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 507);
    assert_eq!(r.json::<Value>().await.unwrap()["data"]["level"], "bucket");

    let report = srv.call(&ui("owner"), "bucket.usage_report", json!({"kind": "zone"})).await.unwrap();
    assert!(report["by_policy"]["documents"].as_u64().unwrap() > 0);
    assert_eq!(srv.call(&ui("bob"), "bucket.usage_report", json!({"kind": "zone"})).await.unwrap_err().0, "permission_denied");

    let del = srv.data(Method::DELETE, &format!("{LIB}/2026/a.txt"), Some(&alice_photos)).send().await.unwrap();
    assert_eq!(del.status(), StatusCode::OK);
    assert_eq!(srv.data(Method::GET, &format!("{LIB}/2026/a.txt"), Some(&alice_photos)).send().await.unwrap().status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn strict_commits_through_the_service() {
    const SAVES: &str = "user/photos/alice/index";
    let srv = start().await;
    let alice = via("alice", "photos");
    let caps = srv.call(&alice, "bucket.capabilities", json!({})).await.unwrap();
    assert_eq!(caps, json!({"strict_commit": true, "strict_commit_enforced": false, "key_events": true}));
    let state = |key: &'static str| srv.call(&alice, "bucket.key_state", json!({"bucket_id": SAVES, "key": key}));
    let never = state("save.json").await.unwrap();
    assert_eq!((never["state"].as_str(), never.get("binding")), (Some("never"), None));

    let put = srv.data(Method::PUT, &format!("{SAVES}/other.json"), Some(&alice)).body("one").send().await.unwrap();
    let obj_id = put.json::<Value>().await.unwrap()["obj_id"].as_str().unwrap().to_string();
    let op = |intent: &str, checkpoint: &Value| json!({"bucket_id": SAVES, "ops": [{"intent": intent, "key": "save.json", "checkpoint": checkpoint, "obj_id": obj_id}]});
    let done = srv.call(&alice, "bucket.commit", op("create_first", &never["checkpoint"])).await.unwrap();
    assert_eq!((done["epoch"].clone(), done["results"][0]["op"].as_str(), done["results"][0]["key"].as_str()), (never["epoch"].clone(), Some("put"), Some("save.json")));
    let live = state("save.json").await.unwrap();
    assert_eq!((live["state"].as_str(), live["checkpoint"].clone()), (Some("live"), done["results"][0]["checkpoint"].clone()));
    assert_eq!(live["binding"]["obj_id"], json!(obj_id));

    // A delete through the data plane is on the record too: the first device must not create again.
    assert_eq!(srv.data(Method::DELETE, &format!("{SAVES}/save.json"), Some(&alice)).send().await.unwrap().status(), StatusCode::OK);
    for (intent, checkpoint) in [("create_first", &never["checkpoint"]), ("replace", &live["checkpoint"])] {
        assert_eq!(srv.call(&alice, "bucket.commit", op(intent, checkpoint)).await.unwrap_err().0, "precondition_failed");
    }
    let deleted = state("save.json").await.unwrap();
    assert_eq!(deleted["state"], "deleted");
    srv.call(&alice, "bucket.commit", op("restore", &deleted["checkpoint"])).await.unwrap();

    // The checkpoint gives no access.
    let live = state("save.json").await.unwrap();
    for who in [via("bob", "photos"), via("alice", "editor")] {
        assert_eq!(srv.call(&who, "bucket.key_state", json!({"bucket_id": SAVES, "key": "save.json"})).await.unwrap_err().0, "permission_denied");
        assert_eq!(srv.call(&who, "bucket.commit", op("replace", &live["checkpoint"])).await.unwrap_err().0, "permission_denied");
    }
    assert_eq!(srv.call(&alice, "bucket.key_state", json!({"bucket_id": "zone/photos/_/drop", "key": "k"})).await.unwrap_err().0, "policy_violation");
}

#[tokio::test]
async fn only_the_own_app_session_follows_keys() {
    let srv = start().await;
    let check = |who: String, bucket: &'static str, params: Value| {
        let keys = json!({"keys": [{"bucket_id": bucket, "key": "heads/library"}]});
        let mut params = params;
        params["keys"] = keys["keys"].clone();
        let srv = &srv;
        async move { srv.call(&who, "bucket.check_key_events", params).await }
    };
    // Before the first write, by key name alone.
    assert_eq!(check(via("alice", "photos"), LIB, json!({})).await.unwrap(), json!(true));
    assert_eq!(check(token("alice", TokenPrincipalKind::App, "app:photos@alice"), LIB, json!({})).await.unwrap(), json!(true));

    let grant = json!({"bucket_id": LIB, "grantee": {"kind": "user", "id": "bob"}, "actions": ["read", "list"], "prefix": ""});
    srv.call(&ui("alice"), "bucket.grant", grant).await.unwrap();
    let issued = srv.call(&ui("alice"), "bucket.create_access_token", json!({"bucket_id": LIB, "actions": ["read", "list"], "prefix": "", "expires_at": bucket_store::now_ms() + 600_000})).await.unwrap();
    for (who, bucket, params) in [
        (via("bob", "photos"), LIB, json!({})),
        (via("bob", "photos"), LIB, json!({"access_token": issued["token"]})),
        (via("alice", "editor"), LIB, json!({})),
        (ui("alice"), LIB, json!({})),
        (ui("owner"), LIB, json!({})),
        (via("alice", "photos"), "zone/photos/_/drop", json!({})),
        (via("alice", "photos"), "user/photos/alice/undeclared", json!({})),
        (token("photos", TokenPrincipalKind::System, "system:photos"), LIB, json!({})),
    ] {
        assert_eq!(check(who, bucket, params).await.unwrap(), json!(false), "{bucket}");
    }
    let many: Vec<_> = (0..101).map(|i| json!({"bucket_id": LIB, "key": i.to_string()})).collect();
    assert_eq!(srv.call(&via("alice", "photos"), "bucket.check_key_events", json!({"keys": many})).await.unwrap_err().0, "invalid_argument");
}

/// A page the way an app keeps one: its text and its pictures as parts of one folder object.
fn page_of(text: &[u8], pictures: &[(&str, &[u8])]) -> (ndn_lib::ObjId, Vec<(ndn_lib::ObjId, String)>) {
    let mut objects = Vec::new();
    let mut folder = |name: &str, files: &[(&str, &[u8])], inner: Option<(&str, ndn_lib::ObjId)>| {
        let mut dir = ndn_lib::DirObject::new(Some(name.into()));
        for (name, bytes) in files {
            let file = file_of(name, bytes);
            dir.object_map.insert((*name).into(), ndn_lib::SimpleMapItem::ObjId(file.0.clone()));
            objects.push(file);
        }
        if let Some((name, id)) = inner {
            dir.object_map.insert(name.into(), ndn_lib::SimpleMapItem::ObjId(id));
        }
        let built = dir.gen_obj_id().unwrap();
        objects.push(built.clone());
        built.0
    };
    let pictures = folder("pictures", pictures, None);
    let root = folder("page", &[("page.json", text)], Some(("pictures", pictures)));
    (root, objects)
}

#[tokio::test]
async fn pages_sharing_a_picture_are_kept_and_released_one_by_one() {
    const PAGES: &str = "user/photos/alice/index";
    const HOLDER: &str = "alice|app:photos@alice";
    let mut srv = start().await;
    let alice = via("alice", "photos");
    let shared: &[u8] = b"\x89PNG shared by both pages";
    let (first, first_objects) = page_of(b"{\"text\":\"first\"}", &[("shared.png", shared)]);
    let (second, second_objects) = page_of(b"{\"text\":\"second\"}", &[("shared.png", shared), ("own.png", b"\x89PNG own")]);
    let bind = |key: &str, id: &ndn_lib::ObjId, condition: Value| {
        let mut p = json!({"bucket_id": PAGES, "key": key, "obj_id": id.to_string()});
        p.as_object_mut().unwrap().extend(condition.as_object().unwrap().clone());
        p
    };
    let head = |srv: &Server, key: &str| {
        let (base, http, alice, key) = (srv.base.clone(), srv.http.clone(), alice.clone(), key.to_string());
        async move {
            let body = json!({"method": "bucket.head", "params": {"bucket_id": PAGES, "key": key}, "sys": [1, alice]});
            http.post(format!("{base}/kapi/nfs-server")).json(&body).send().await.unwrap().json::<Value>().await.unwrap()["result"].take()
        }
    };

    // Not all bytes are there yet: the page is not registered and cannot be bound.
    assert!(srv.write_chunk(&alice, shared).await.is_success());
    assert_eq!(srv.finalize(&alice, &first_objects, &first).await.0, StatusCode::CONFLICT);
    assert!(srv.call(&alice, "bucket.put", bind("pages/1", &first, json!({"if_none_match": "*"}))).await.is_err());
    assert!(head(&srv, "pages/1").await.is_null());
    for bytes in [b"{\"text\":\"first\"}".as_slice(), b"{\"text\":\"second\"}", b"\x89PNG own"] {
        assert!(srv.write_chunk(&alice, bytes).await.is_success());
    }
    let (status, ready) = srv.finalize(&alice, &first_objects, &first).await;
    assert_eq!(status, StatusCode::OK, "{ready}");

    // Stopped between the import and the bind: nothing is saved, and saving goes on after a restart.
    srv.restart().await;
    assert!(head(&srv, "pages/1").await.is_null());
    let one = srv.call(&alice, "bucket.put", bind("pages/1", &first, json!({"if_none_match": "*"}))).await.unwrap();
    assert_eq!(srv.finalize(&alice, &second_objects, &second).await.0, StatusCode::OK);
    let two = srv.call(&alice, "bucket.put", bind("pages/2", &second, json!({"if_none_match": "*"}))).await.unwrap();

    // Another device that has not seen this save changes nothing.
    for condition in [json!({"if_none_match": "*"}), json!({"if_version": 0})] {
        assert_eq!(srv.call(&alice, "bucket.put", bind("pages/2", &first, condition)).await.unwrap_err().0, "precondition_failed");
    }
    // Neither the other user nor the other app reads the page, or saves it as its own.
    for who in [via("bob", "photos"), via("alice", "editor")] {
        for (method, params) in [("bucket.head", json!({"bucket_id": PAGES, "key": "pages/2"})), ("bucket.put", bind("pages/2", &second, json!({})))] {
            assert_eq!(srv.call(&who, method, params).await.unwrap_err().0, "permission_denied", "{method}");
        }
    }
    assert_eq!(srv.call(&via("alice", "editor"), "bucket.put", json!({"bucket_id": "user/editor/alice/pages", "key": "copied", "obj_id": second.to_string()})).await.unwrap_err().0, "not_held");

    // One page goes; the other keeps the picture through a restart and a collection.
    srv.call(&alice, "bucket.delete", json!({"bucket_id": PAGES, "key": "pages/1", "if_version": one["version"]})).await.unwrap();
    srv.restart().await;
    srv.collect(HOLDER).await;
    let kept = head(&srv, "pages/2").await;
    assert_eq!((&kept["availability"], &kept["binding"]["obj_id"], &kept["binding"]["version"]), (&json!("local"), &json!(second.to_string()), &two["version"]));
    let store = srv.state.share.store(&srv.state.config).await.unwrap().clone();
    assert!(!store.is_object_exist(&first).await.unwrap(), "the released page is really collected");
    for (id, _) in &second_objects {
        assert!(store.is_object_stored(id, None).await.unwrap(), "{}", id.to_string());
    }
    let (mut reader, _) = store.open_reader(&file_of("shared.png", shared).0, None).await.unwrap();
    let mut bytes = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut bytes).await.unwrap();
    assert_eq!(bytes, shared);

    // Bytes that are gone say so: the page is still listed, but not as complete.
    let own = ndn_lib::ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(b"\x89PNG own").unwrap();
    store.remove_chunk(&own).await.unwrap();
    let broken = head(&srv, "pages/2").await;
    assert_eq!((&broken["availability"], &broken["binding"]["obj_id"]), (&json!("evicted"), &json!(second.to_string())));

    srv.call(&alice, "bucket.delete", json!({"bucket_id": PAGES, "key": "pages/2"})).await.unwrap();
    srv.collect(HOLDER).await;
    assert!(!store.is_object_exist(&second).await.unwrap());
}

#[tokio::test]
async fn import_finalize_auto_binds_the_upload() {
    let srv = start().await;
    let alice_photos = via("alice", "photos");
    let data = b"uploaded straight into a bucket";
    let (id, body) = file_of("photo.jpg", data);
    let status = srv.write_chunk(&alice_photos, data).await;
    assert!(status.is_success(), "{status}");
    let manifest = json!({
        "objects": [{"obj_id": id.to_string(), "obj_data": body}],
        "roots": [id.to_string()],
        "auto_bind": {"bucket_id": LIB, "key": "camera/photo.jpg", "content_type": "image/jpeg", "if_none_match": "*"}
    });
    let resp = srv.http.post(format!("{}/ndm/v1/import/finalize", srv.base)).bearer_auth(&alice_photos).json(&manifest).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let v: Value = resp.json().await.unwrap();
    assert_eq!(v["binding"]["obj_id"], json!(id.to_string()));
    assert_eq!(v["binding"]["created"], json!(true));
    let get = srv.data(Method::GET, &format!("{LIB}/camera/photo.jpg"), Some(&alice_photos)).send().await.unwrap();
    assert_eq!(get.headers()["content-type"], "image/jpeg");
    assert_eq!(get.bytes().await.unwrap().as_ref(), data);
    // The condition holds on a retry.
    let again = srv.http.post(format!("{}/ndm/v1/import/finalize", srv.base)).bearer_auth(&alice_photos).json(&manifest).send().await.unwrap();
    assert_eq!(again.status(), StatusCode::PRECONDITION_FAILED);

    // The binding is a retention promise in the named store.
    let store = srv.state.share.store(&srv.state.config).await.unwrap();
    let pins = store.list_pins_by_owner(&format!("bucket:{LIB}"), None, 10).await.unwrap();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].obj_id, id);
    // Reconcile keeps it; a full maintenance round (cascade delivery) works on the store.
    let buckets = srv.state.buckets.store(&srv.state).await.unwrap();
    assert_eq!(buckets.reconcile(true).await.unwrap(), bucket_store::ReconcileReport::default());
    store.maintenance_round(false).await.unwrap();
}

/// A request signed like an S3 client (SigV4 header form).
fn s3_request(srv: &Server, key: &Value, method: reqwest::Method, path: &str, body: Vec<u8>) -> reqwest::RequestBuilder {
    let authority = srv.base.trim_start_matches("http://").to_string();
    let date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut headers = http::HeaderMap::new();
    headers.insert("host", authority.parse().unwrap());
    headers.insert("x-amz-date", date.parse().unwrap());
    headers.insert("x-amz-content-sha256", "UNSIGNED-PAYLOAD".parse().unwrap());
    let signed: Vec<String> = ["host", "x-amz-content-sha256", "x-amz-date"].iter().map(|s| s.to_string()).collect();
    let (id, secret) = (key["access_key_id"].as_str().unwrap(), key["secret"].as_str().unwrap());
    let sig = s3_gateway::sigv4::sign(secret, id, "us-east-1", &date, method.as_str(), path, &[], &headers, &signed, "UNSIGNED-PAYLOAD");
    srv.http
        .request(method, format!("{}{}", srv.base, path))
        .header("x-amz-date", date.clone())
        .header("x-amz-content-sha256", "UNSIGNED-PAYLOAD")
        .header(
            "authorization",
            format!("AWS4-HMAC-SHA256 Credential={id}/{}/us-east-1/s3/aws4_request, SignedHeaders={}, Signature={sig}", &date[..8], signed.join(";")),
        )
        .body(body)
}

#[tokio::test]
async fn s3_face_with_keys_issued_by_the_user() {
    let srv = start().await;
    // Keys are issued by the user from their own UI, never by an app session.
    assert_eq!(srv.call(&via("alice", "photos"), "bucket.create_s3_key", json!({"appid": "photos"})).await.unwrap_err().0, "permission_denied");
    let key = srv.call(&ui("alice"), "bucket.create_s3_key", json!({"appid": "photos"})).await.unwrap();
    assert!(key["access_key_id"].as_str().unwrap().starts_with("BK"));

    let list = s3_request(&srv, &key, reqwest::Method::GET, "/s3/", Vec::new()).send().await.unwrap();
    assert_eq!(list.status(), StatusCode::OK);
    let body = list.text().await.unwrap();
    assert!(body.contains("<Name>photos-library</Name>") && body.contains("<Name>photos-index</Name>"), "{body}");

    let put = s3_request(&srv, &key, reqwest::Method::PUT, "/s3/photos-library/s3/hello.txt", b"via s3".to_vec()).send().await.unwrap();
    assert_eq!(put.status(), StatusCode::OK, "{}", put.text().await.unwrap());
    let get = s3_request(&srv, &key, reqwest::Method::GET, "/s3/photos-library/s3/hello.txt", Vec::new()).send().await.unwrap();
    assert_eq!(get.text().await.unwrap(), "via s3");
    // The same binding through the native interfaces.
    let b = srv.call(&via("alice", "photos"), "bucket.get", json!({"bucket_id": LIB, "key": "s3/hello.txt"})).await.unwrap();
    assert!(b["etag_md5"].is_string());
    assert_eq!(srv.data(Method::GET, &format!("{LIB}/s3/hello.txt"), Some(&ui("alice"))).send().await.unwrap().text().await.unwrap(), "via s3");

    // RBAC of the key's (user, app): bob's key for the same app sees only bob's buckets.
    let bobs = srv.call(&ui("bob"), "bucket.create_s3_key", json!({"appid": "photos"})).await.unwrap();
    let denied = s3_request(&srv, &bobs, reqwest::Method::GET, "/s3/photos-library/s3/hello.txt", Vec::new()).send().await.unwrap();
    assert_eq!(denied.status(), StatusCode::NOT_FOUND, "photos-library of bob's key is bob's own, empty bucket");

    let keys = srv.call(&ui("alice"), "bucket.list_s3_keys", json!({})).await.unwrap();
    assert_eq!(keys.as_array().unwrap().len(), 1);
    assert!(keys[0].get("secret").is_none(), "secrets are shown once");
    srv.call(&ui("alice"), "bucket.revoke_s3_key", json!({"access_key_id": key["access_key_id"]})).await.unwrap();
    let revoked = s3_request(&srv, &key, reqwest::Method::GET, "/s3/", Vec::new()).send().await.unwrap();
    assert_eq!(revoked.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn release_app_disposes_of_buckets_by_data_policy() {
    let srv = start().await;
    let control_panel = token("control-panel", TokenPrincipalKind::System, "system:control-panel");
    for user in ["alice", "bob"] {
        let app = via(user, "photos");
        for bucket in ["library", "index"] {
            let r = srv.data(Method::PUT, &format!("user/photos/{user}/{bucket}/a.txt"), Some(&app)).body(format!("{user} {bucket}")).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::CREATED);
        }
    }
    let release = json!({"appid": "photos", "owner": "alice"});
    assert_eq!(srv.call(&ui("alice"), "bucket.release_app", release.clone()).await.unwrap_err().0, "permission_denied");
    assert_eq!(srv.call(&via("alice", "photos"), "bucket.release_app", release.clone()).await.unwrap_err().0, "permission_denied");

    let released = srv.call(&control_panel, "bucket.release_app", release).await.unwrap();
    let actions: std::collections::BTreeMap<String, String> = released["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["bucket_id"].as_str().unwrap().to_string(), b["action"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(
        actions,
        [(LIB.to_string(), "orphaned".to_string()), ("user/photos/alice/index".to_string(), "deleted".to_string())].into_iter().collect()
    );
    let store = srv.state.share.store(&srv.state.config).await.unwrap();
    assert!(store.list_pins_by_owner("bucket:user/photos/alice/index", None, 10).await.unwrap().is_empty());
    assert_eq!(store.list_pins_by_owner(&format!("bucket:{LIB}"), None, 10).await.unwrap().len(), 1);

    let list = srv.call(&ui("alice"), "bucket.list", json!({"appid": "photos"})).await.unwrap();
    let mine: Vec<&Value> = list.as_array().unwrap().iter().filter(|b| b["owner"] == "alice").collect();
    assert_eq!(mine.len(), 1, "{list}");
    assert_eq!(mine[0]["bucket_id"], LIB);
    assert!(mine[0]["orphaned_at"].as_i64().is_some(), "documents stay as an orphan of the user");
    assert_eq!(srv.data(Method::GET, &format!("{LIB}/a.txt"), Some(&ui("alice"))).send().await.unwrap().text().await.unwrap(), "alice library");

    // The owner chose to keep the app's data: app_data stays too.
    let kept = srv.call(&ui("owner"), "bucket.release_app", json!({"appid": "photos", "owner": "bob", "keep_app_data": true})).await.unwrap();
    assert!(kept["buckets"].as_array().unwrap().iter().all(|b| b["action"] == "orphaned"), "{kept}");

    // Deleting an orphaned documents bucket takes the user's sudo session.
    let delete = json!({"bucket_id": LIB});
    assert_eq!(srv.call(&ui("alice"), "bucket.delete_bucket", delete.clone()).await.unwrap_err().0, "permission_denied");
    let sudo = signed("alice", TokenPrincipalKind::User, "system:control-panel", true);
    srv.call(&sudo, "bucket.delete_bucket", delete).await.unwrap();
    assert!(store.list_pins_by_owner(&format!("bucket:{LIB}"), None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_zone_device_administers_every_bucket() {
    let srv = start().await;
    for user in ["alice", "bob"] {
        let r = srv.data(Method::PUT, &format!("user/photos/{user}/library/a.txt"), Some(&via(user, "photos"))).body(user).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);
    }
    let device = token("ood1", TokenPrincipalKind::Device, "system:buckycli");
    let list = srv.call(&device, "bucket.list", json!({"appid": "photos"})).await.unwrap();
    let owners: std::collections::BTreeSet<&str> = list.as_array().unwrap().iter().map(|b| b["owner"].as_str().unwrap()).collect();
    assert!(owners.contains("alice") && owners.contains("bob"), "{list}");
    let stat = srv.call(&device, "bucket.stat", json!({"bucket_id": "user/photos/bob/library"})).await.unwrap();
    assert_eq!(stat["key_count"], 1, "{stat}");
    assert_eq!(srv.data(Method::GET, "user/photos/bob/library/a.txt", Some(&device)).send().await.unwrap().text().await.unwrap(), "bob");
    // a user's command line has the same target and stays a user
    let cli = token("alice", TokenPrincipalKind::User, "system:buckycli");
    let stat = srv.call(&cli, "bucket.stat", json!({"bucket_id": "user/photos/alice/library"})).await.unwrap();
    assert_eq!(stat["key_count"], 1, "{stat}");
    assert_eq!(srv.call(&cli, "bucket.stat", json!({"bucket_id": "user/photos/bob/library"})).await.unwrap_err().0, "permission_denied");
    assert_ne!(srv.data(Method::GET, "user/photos/bob/library/a.txt", Some(&cli)).send().await.unwrap().status(), StatusCode::OK);
    for service in [
        token("control-panel", TokenPrincipalKind::System, "system:control-panel"),
        token("ood1", TokenPrincipalKind::Device, "system:control-panel"),
    ] {
        assert_eq!(srv.call(&service, "bucket.stat", json!({"bucket_id": "user/photos/bob/library"})).await.unwrap_err().0, "permission_denied", "a service stays inside its own app's buckets");
    }
}

#[tokio::test]
async fn an_admin_collects_named_store_garbage_by_hand() {
    let srv = start().await;
    assert_eq!(srv.call(&ui("alice"), "bucket.collect_garbage", json!({})).await.unwrap_err().0, "permission_denied");
    assert_eq!(srv.call(&via("alice", "photos"), "bucket.collect_garbage", json!({})).await.unwrap_err().0, "permission_denied");

    // Far more unreferenced objects than one periodic round evicts (100 per store).
    let store = srv.state.share.store(&srv.state.config).await.unwrap();
    for i in 0..250 {
        let (id, text) = file_of(&format!("orphan-{i}.txt"), format!("orphan {i}").as_bytes());
        store.put_object(&id, &text).await.unwrap();
    }
    let (kept, kept_text) = file_of("kept.txt", b"kept");
    store.put_object(&kept, &kept_text).await.unwrap();
    store.pin(&kept, "test", named_store::PinScope::Skeleton, None).await.unwrap();

    // What was written within the last day may still be about to get its first holder.
    let report = srv.call(&ui("owner"), "bucket.collect_garbage", json!({})).await.unwrap();
    assert_eq!((report["complete"].as_bool(), report["evicted_objects"].as_u64()), (Some(true), Some(0)), "{report}");
    let db = rusqlite::Connection::open(srv._tmp.path().join("store/named_store.db")).unwrap();
    db.execute_batch("UPDATE objects SET create_time = create_time - 90000, last_access_time = last_access_time - 90000").unwrap();

    // While the store cannot tell what is garbage, the collection is not complete.
    store.pause_eviction("test");
    let put_off = nfs_server::bucket::tasks::collect_garbage(store, std::time::Duration::from_millis(1500)).await.unwrap();
    assert_eq!((put_off.complete, put_off.evicted_objects), (false, 0), "{put_off:?}");
    assert!(put_off.rounds >= 2, "{put_off:?}");
    store.resume_eviction("test");

    let report = srv.call(&ui("owner"), "bucket.collect_garbage", json!({})).await.unwrap();
    assert_eq!(report["complete"], true, "{report}");
    assert!(report["evicted_objects"].as_u64().unwrap() >= 250, "{report}");
    assert!(report["rounds"].as_u64().unwrap() >= 3, "{report}");
    assert!(store.get_object(&kept).await.is_ok(), "a pinned object stays");

    let again = srv.call(&ui("owner"), "bucket.collect_garbage", json!({})).await.unwrap();
    assert_eq!((again["evicted_objects"].as_u64(), again["rounds"].as_u64()), (Some(0), Some(1)), "{again}");

    // The page shows what the GC did lately: newest first, three at most.
    assert_eq!(srv.call(&ui("alice"), "bucket.gc_status", json!({})).await.unwrap_err().0, "permission_denied");
    srv.call(&ui("owner"), "bucket.collect_garbage", json!({})).await.unwrap();
    srv.call(&ui("owner"), "bucket.collect_garbage", json!({})).await.unwrap();
    let status = srv.call(&ui("owner"), "bucket.gc_status", json!({})).await.unwrap();
    let recent = status["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 3, "{status}");
    assert!(recent.iter().all(|r| r["trigger"] == "manual" && r["evicted_objects"] == 0 && r["at"].as_i64().unwrap() > 0), "{status}");
    assert!(status["evict_enabled"].is_boolean(), "{status}");
}
