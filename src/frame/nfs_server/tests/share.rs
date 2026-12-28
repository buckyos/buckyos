//! Share module over real HTTP (design §5 M1): snapshot shares in a temporary
//! named store, the `/s/{token}` data plane, policy changes, app handoffs,
//! sweeper expiry, statistics and snapshot retention through the bucket
//! `zone/nfs-server/_/shares`. Tokens are signed like verify-hub session
//! tokens (test key, same as tests/acl.rs).

use buckyos_api::*;
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use nfs_server::config::{AuthMode, ExportRoot, NamedStoreSource, ServerConfig};
use nfs_server::state::{AppState, SharedState};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PRIVATE: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PUBLIC: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

fn token_for(user: &str, kind: TokenPrincipalKind, target: AuthTarget) -> String {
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
    bind_token_target(&mut token, &target, TokenUse::Session).unwrap();
    token.generate_jwt(None, &EncodingKey::from_ed_pem(PRIVATE.as_bytes()).unwrap()).unwrap()
}

fn user_token(user: &str) -> String {
    token_for(
        user,
        TokenPrincipalKind::User,
        AuthTarget::system(SystemServiceId::parse(CONTROL_PANEL_SERVICE_NAME).unwrap()),
    )
}

/// The user on a page of an app.
fn on_page(user: &str, app: &str) -> String {
    token_for(user, TokenPrincipalKind::User, AuthTarget::from_canonical_key(&format!("app:{app}@{user}")).unwrap())
}

/// The service of an app acting for the user.
fn service_of(user: &str, app: &str) -> String {
    token_for(user, TokenPrincipalKind::App, AuthTarget::from_canonical_key(&format!("app:{app}@{user}")).unwrap())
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
    token: Option<String>,
    session: String,
    /// The folder grant an App names with its requests.
    grant: Option<String>,
    seq: AtomicU64,
}

async fn start() -> Server {
    start_with(|_| {}).await
}

async fn start_with(tune: impl FnOnce(&mut ServerConfig)) -> Server {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("exports");
    for d in ["home/alice/docs/sub", "home/alice/docs/.git", "home/alice/docs/node_modules/x", "home/bob", "srv/publish/site", "srv/library"] {
        std::fs::create_dir_all(data.join(d)).unwrap();
    }
    std::fs::write(data.join("home/alice/report.txt"), b"hello share world").unwrap();
    std::fs::write(data.join("home/alice/photo.jpg"), b"\xff\xd8\xff\xe0fake-jpeg").unwrap();
    std::fs::write(data.join("home/alice/paper.pdf"), b"%PDF-1.4 fake").unwrap();
    std::fs::write(data.join("home/alice/page.html"), b"<script>alert(1)</script>").unwrap();
    std::fs::write(data.join("home/alice/docs/a.txt"), b"aaa").unwrap();
    std::fs::write(data.join("home/alice/docs/sub/b.txt"), b"bbbb").unwrap();
    std::fs::write(data.join("home/alice/docs/.env"), b"SECRET=1").unwrap();
    std::fs::write(data.join("home/alice/docs/id.pem"), b"key").unwrap();
    std::fs::write(data.join("home/alice/docs/.git/HEAD"), b"ref").unwrap();
    std::fs::write(data.join("home/alice/docs/node_modules/x/i.js"), b"js").unwrap();
    std::fs::write(data.join("home/bob/secret.txt"), b"bob secret").unwrap();
    std::fs::write(data.join("srv/publish/index.html"), b"<h1>hi</h1>").unwrap();
    std::fs::write(data.join("srv/publish/site/app.js"), b"1").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc/hostname", data.join("srv/publish/escape")).unwrap();
        std::os::unix::fs::symlink(data.join("srv/publish/index.html"), data.join("srv/publish/inside")).unwrap();
        std::os::unix::fs::symlink(data.join("home/bob/secret.txt"), data.join("home/alice/docs/link.txt")).unwrap();
    }
    let mut config = ServerConfig::new(
        tmp.path().join("fsdb"),
        vec![
            ExportRoot { id: "home".into(), path: data.join("home") },
            ExportRoot { id: "srv".into(), path: data.join("srv") },
        ],
    );
    config.auth = AuthMode::TestKey { public_key: PUBLIC.into(), zone_owner: "owner".into() };
    config.named_store = NamedStoreSource::Dir(tmp.path().join("store"));
    config.share.public_base_url = Some("https://public.test.zone".into());
    config.share.zone_host = Some("test.zone".into());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    config.share.base_url = Some(base.clone());
    tune(&mut config);
    let state = AppState::new(config).unwrap();
    let app = nfs_server::server::build_router(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { base, data, state, _tmp: tmp }
}

impl Server {
    async fn client_with(&self, token: Option<String>) -> Client {
        let mut c = Client {
            base: self.base.clone(),
            http: reqwest::Client::new(),
            token,
            session: String::new(),
            grant: None,
            seq: AtomicU64::new(1),
        };
        let hello = c.post("hello", json!({"args": {"versions": ["nfsp/0"]}})).await;
        assert_eq!(hello["ok"], true, "{}", hello);
        assert!(hello["result"]["features"].as_array().unwrap().iter().any(|f| f == "share"));
        c.session = hello["result"]["session"].as_str().unwrap().to_string();
        c
    }

    async fn client(&self, user: &str) -> Client {
        self.client_with(Some(user_token(user))).await
    }

    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new().get(format!("{}{}", self.base, path))
    }
}

impl Client {
    async fn post(&self, method: &str, body: Value) -> Value {
        let mut req = self.http.post(format!("{}/nfs/v1/{}", self.base, method)).json(&body);
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        req.send().await.unwrap().json().await.unwrap()
    }

    async fn call(&self, method: &str, args: Value) -> Value {
        let mut body = json!({"session": self.session, "args": args});
        if let Some(g) = &self.grant {
            body["grant"] = json!(g);
        }
        if nfs_server::share::rpc::WRITE_METHODS.contains(&method) {
            body["seq"] = json!(self.seq.fetch_add(1, Ordering::SeqCst));
        }
        self.post(method, body).await
    }

    async fn ok(&self, method: &str, args: Value) -> Value {
        let v = self.call(method, args).await;
        assert_eq!(v["ok"], true, "{}: {}", method, v);
        v["result"].clone()
    }

    async fn err(&self, method: &str, args: Value) -> Value {
        let v = self.call(method, args).await;
        assert_eq!(v["ok"], false, "{} should fail: {}", method, v);
        v["error"].clone()
    }

    /// Lets the App `app` read the folder `path`; `more` adds `ops` or `ttl`.
    async fn grant(&self, path: &str, app: &str, more: Value) -> String {
        let mut args = json!({"subtree": {"path": path}, "app_instance": app});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let v = self.post("grant", json!({"session": self.session, "seq": seq, "args": args})).await;
        assert_eq!(v["ok"], true, "{v}");
        v["result"]["cap_id"].as_str().unwrap().to_string()
    }

    async fn create(&self, path: &str, policy: Value) -> Value {
        let key = uuid::Uuid::new_v4().to_string();
        let op = self.ok("share.create", json!({"source": {"path": path}, "policy": policy, "idempotency_key": key})).await;
        assert_eq!(op["state"], "completed", "{}", op);
        op
    }
}

fn token_of(url: &str) -> String {
    url.rsplit("/s/").next().unwrap().to_string()
}

mod shelf {
    use super::*;
    use bucket_store::{BucketError, Caller, PutRequest};
    use ndn_lib::{ChunkHasher, FileObject, NamedObject};
    use nfs_server::bucket::{rpc::dispatch, spec, Session};
    use sha2::{Digest, Sha256};

    const APP_ID: &str = "binder.test.zone";

    async fn server() -> Server {
        let srv = start_with(|config| {
            let repo = config.bucket_specs.entry(REPO_SERVICE_SERVICE_NAME.into()).or_default();
            repo.buckets = repo_service_bucket_decls();
            repo.storage_quota_mib = Some(REPO_SERVICE_STORAGE_QUOTA_MIB);
        })
        .await;
        spec::ensure(&srv.state, &repo_service_packages_bucket()).await.unwrap();
        srv
    }

    fn service(name: &str) -> Session {
        Session::Service { service: name.into(), subject: "ood1".into(), app: name.into(), token: String::new() }
    }

    async fn package(srv: &Server, version: &str, bytes: &[u8], publish: bool) -> Value {
        let doc_id = ndn_lib::build_obj_id(OBJ_TYPE_APP_DOC, version);
        bind_package(srv, APP_ID, version, &doc_id, bytes, publish).await
    }

    async fn bind_package(srv: &Server, app_id: &str, version: &str, doc_id: &ndn_lib::ObjId, bytes: &[u8], publish: bool) -> Value {
        let store = srv.state.share.store(&srv.state.config).await.unwrap();
        let chunk = ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(bytes).unwrap();
        store.put_chunk(&chunk, bytes).await.unwrap();
        let mut file = FileObject::new(format!("{app_id}.pikg"), bytes.len() as u64, chunk.to_string());
        let digest = format!("sha256:{}", hex::encode(Sha256::digest(bytes)));
        file.meta.insert(SHELF_META_APP_ID.into(), json!(app_id));
        file.meta.insert(SHELF_META_PIKG_DIGEST.into(), json!(digest));
        file.meta.insert("version".into(), json!(version));
        file.meta.insert("app_doc_id".into(), json!(doc_id.to_string()));
        file.meta.insert("app_type".into(), json!("web"));
        let (id, body) = file.gen_obj_id();
        store.put_object(&id, &body).await.unwrap();
        if publish {
            let buckets = srv.state.buckets.store(&srv.state).await.unwrap();
            let req = PutRequest { key: format!("{}/{version}", file.name), obj_id: id.to_string(), ..Default::default() };
            buckets.put(&repo_service_packages_bucket(), &Caller::system(), req).await.unwrap();
        }
        json!({
            "source_zone": "test.zone", "app_id": app_id, "version": version, "app_doc_object_id": doc_id.to_string(),
            "content_id": id.to_string(), "size": bytes.len(), "pikg_digest": digest
        })
    }

    async fn call(srv: &Server, method: &str, params: Value) -> bucket_store::BucketResult<Value> {
        dispatch(&srv.state, &service(CONTROL_PANEL_SERVICE_NAME), method, &params).await
    }

    async fn create(srv: &Server, pkg: &Value, seconds: u64) -> Value {
        let args = json!({"owner": "alice", "content_id": pkg["content_id"], "expires_in": seconds});
        let link = call(srv, "share.shelf.create", args).await.unwrap()["share"].clone();
        assert_eq!(link["status"], "active");
        assert!(link["share_id"].is_string());
        assert!(link["url"].as_str().unwrap().starts_with(&format!("{}/s/", srv.base)));
        let lifetime = link["expires_at"].as_i64().unwrap() - link["created_at"].as_i64().unwrap();
        assert!((lifetime - seconds as i64).abs() < 10, "{link}");
        link
    }

    async fn assert_unavailable(link: &Value) {
        let url = link["url"].as_str().unwrap();
        for path in ["meta", "d"] {
            assert_eq!(reqwest::get(format!("{url}/{path}")).await.unwrap().status(), 404, "{path}");
        }
    }

    #[tokio::test]
    async fn signed_pikg_round_trip_through_the_control_panel_service_session() {
        use buckyos_api::pikg::PikgReader;
        let srv = server().await;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test/app_installer_test/pikg_samples/vectors/signed.pikg");
        let original = PikgReader::open(&path, None).await.unwrap();
        let doc = &original.inspection().app_doc;
        let app_id = AppId::from_app_did(doc.app_did()).unwrap();
        let bytes = std::fs::read(path).unwrap();
        let pkg = bind_package(&srv, app_id.as_str(), &doc.version, &original.inspection().app_doc_object_id, &bytes, true).await;
        let token = token_for(
            CONTROL_PANEL_SERVICE_NAME,
            TokenPrincipalKind::System,
            AuthTarget::system(SystemServiceId::parse(CONTROL_PANEL_SERVICE_NAME).unwrap()),
        );
        let client = BucketClient::new(kRPC::kRPC::new(&format!("{}/kapi/nfs-server", srv.base), Some(token)));
        let result = client.call("share.shelf.create", json!({
            "owner": "alice", "content_id": pkg["content_id"], "expires_in": 604800,
        })).await.unwrap();
        let url = result["share"]["url"].as_str().unwrap();
        let meta: Value = reqwest::get(format!("{url}/meta")).await.unwrap().json().await.unwrap();
        assert_eq!(meta["install"], pkg);
        let range = reqwest::Client::new().get(format!("{url}/d")).header("Range", "bytes=0-15").send().await.unwrap();
        assert_eq!(range.status(), 206);
        assert_eq!(range.bytes().await.unwrap().as_ref(), &bytes[..16]);
        assert_eq!(reqwest::get(format!("{url}/d/other.pikg")).await.unwrap().status(), 404);
        let download = reqwest::get(format!("{url}/d?download=1")).await.unwrap().bytes().await.unwrap();
        assert_eq!(download.as_ref(), bytes.as_slice());
        let received = srv._tmp.path().join("received.pikg");
        std::fs::write(&received, download).unwrap();
        let reader = PikgReader::open(&received, meta["install"]["pikg_digest"].as_str()).await.unwrap();
        assert!(reader.inspection().signature.is_some());
        assert_eq!(reader.inspection().app_doc_object_id, original.inspection().app_doc_object_id);
    }

    #[tokio::test]
    async fn links_keep_the_original_package_and_revoke_by_version() {
        let srv = server().await;
        let old = package(&srv, "0.1.14", b"Binder 14", true).await;
        let query = json!({"owner": "alice", "content_id": old["content_id"]});
        assert_eq!(call(&srv, "share.shelf.list", query.clone()).await.unwrap()["items"], json!([]));
        let first = create(&srv, &old, 86400).await;
        let new = package(&srv, "0.1.15", b"Binder 15", true).await;
        let latest = create(&srv, &new, 604800).await;
        for (link, pkg, bytes) in [(&first, &old, b"Binder 14"), (&latest, &new, b"Binder 15")] {
            let url = link["url"].as_str().unwrap();
            let meta: Value = reqwest::get(format!("{url}/meta")).await.unwrap().json().await.unwrap();
            assert_eq!(meta["install"], *pkg);
            let data = reqwest::get(format!("{url}/d")).await.unwrap().bytes().await.unwrap();
            assert_eq!(data.as_ref(), bytes);
            assert_eq!(pkg["pikg_digest"], format!("sha256:{}", hex::encode(Sha256::digest(data))));
        }
        assert_eq!(call(&srv, "share.shelf.list", query.clone()).await.unwrap()["items"], json!([first]));
        let bob = json!({"owner": "bob", "content_id": old["content_id"]});
        assert_eq!(call(&srv, "share.shelf.list", bob.clone()).await.unwrap()["items"], json!([]));
        for (owner, id) in [("bob", &old["content_id"]), ("alice", &new["content_id"])] {
            let wrong = json!({"owner": owner, "content_id": id, "share_id": first["share_id"]});
            assert!(call(&srv, "share.shelf.revoke", wrong).await.is_err());
        }
        let other = create(&srv, &old, 2592000).await;
        let revoke = json!({"owner": "alice", "content_id": old["content_id"], "share_id": first["share_id"]});
        assert_eq!(call(&srv, "share.shelf.revoke", revoke).await.unwrap()["ok"], true);
        assert_unavailable(&first).await;
        let listed = call(&srv, "share.shelf.list", query).await.unwrap();
        let stopped = listed["items"].as_array().unwrap().iter().find(|item| item["share_id"] == first["share_id"]).unwrap();
        assert_eq!(stopped["status"], "stopped");
        assert!(stopped.get("url").is_none());

        let alice = srv.client("alice").await;
        let visible = alice.ok("share.list", json!({"include_hidden": true})).await;
        assert_eq!(visible["items"], json!([]));
        for method in ["share.get", "share.update", "share.stop", "share.hide"] {
            alice.err(method, json!({"share_id": other["share_id"], "revision": 1, "changes": {"expires_at": null}, "hidden": true})).await;
        }
        let download = |link: &Value| reqwest::get(format!("{}/d", link["url"].as_str().unwrap()));
        assert_eq!(download(&other).await.unwrap().status(), 200);
        let ordinary = alice.create("home/alice/report.txt", json!({"access": "holder"})).await;
        for _ in 0..2 {
            assert_eq!(call(&srv, "share.shelf.revoke_all", bob.clone()).await.unwrap()["ok"], true);
        }
        assert_unavailable(&other).await;
        let buckets = srv.state.buckets.store(&srv.state).await.unwrap();
        let key = format!("{APP_ID}.pikg/0.1.14");
        buckets.delete(&repo_service_packages_bucket(), &Caller::system(), &key, None, None).await.unwrap();
        let republished = package(&srv, "0.1.14", b"Binder 14", true).await;
        assert_eq!(republished, old);
        assert_unavailable(&other).await;
        let fresh = create(&srv, &republished, 86400).await;
        assert_ne!(fresh["url"], other["url"]);
        assert_eq!(download(&fresh).await.unwrap().text().await.unwrap(), "Binder 14");
        assert_eq!(download(&latest).await.unwrap().text().await.unwrap(), "Binder 15");
        assert_eq!(download(&ordinary).await.unwrap().text().await.unwrap(), "hello share world");
    }

    #[tokio::test]
    async fn only_control_panel_can_manage_links_for_published_objects() {
        let srv = server().await;
        let pkg = package(&srv, "0.1.14", b"Binder 14", true).await;
        let other = package(&srv, "0.1.14", b"unpublished", false).await;
        let unbound = json!({"owner": "alice", "content_id": other["content_id"], "expires_in": 86400});
        assert!(call(&srv, "share.shelf.create", unbound).await.is_err());
        let invalid = json!({"owner": "alice", "content_id": pkg["content_id"], "expires_in": 0});
        assert!(call(&srv, "share.shelf.create", invalid).await.is_err());
        let link = create(&srv, &pkg, 86400).await;
        let user = nfs_server::bucket::session_of(&srv.state, Some(&user_token("alice"))).await.unwrap();
        for session in [Session::Anonymous, Session::Open, user, service(REPO_SERVICE_SERVICE_NAME)] {
            for method in ["share.shelf.create", "share.shelf.list", "share.shelf.revoke", "share.shelf.revoke_all"] {
                let args = json!({"owner": "alice", "content_id": pkg["content_id"], "share_id": link["share_id"], "expires_in": 86400});
                let result = dispatch(&srv.state, &session, method, &args).await;
                assert!(matches!(result, Err(BucketError::PermissionDenied(_))), "{method}: {result:?}");
            }
        }
    }

    #[tokio::test]
    async fn missing_or_replaced_package_never_falls_back_to_another_object() {
        let srv = server().await;
        let pkg = package(&srv, "0.1.14", b"Binder 14", true).await;
        let link = create(&srv, &pkg, 86400).await;
        let url = link["url"].as_str().unwrap();
        let buckets = srv.state.buckets.store(&srv.state).await.unwrap();
        let key = format!("{APP_ID}.pikg/0.1.14");
        buckets.delete(&repo_service_packages_bucket(), &Caller::system(), &key, None, None).await.unwrap();
        for replace in [false, true] {
            if replace {
                package(&srv, "0.1.14", b"different package", true).await;
            }
            for path in ["meta", "d"] {
                let resp = reqwest::get(format!("{url}/{path}")).await.unwrap();
                assert_eq!(resp.status(), 410, "{path}");
                assert_eq!(resp.json::<Value>().await.unwrap()["reason"], "shelf_package_unavailable");
            }
        }
    }

    #[tokio::test]
    async fn expired_links_fail_before_the_sweeper_runs() {
        let srv = server().await;
        let pkg = package(&srv, "0.1.14", b"Binder 14", true).await;
        let link = create(&srv, &pkg, 86400).await;
        let id = link["share_id"].as_str().unwrap();
        srv.state.db.share_update(id, 1, |tx, row| {
            assert_eq!(tx.execute("UPDATE grants SET expires_at=1 WHERE cap_id=?1", [&row.cap_id])?, 1);
            Ok(())
        }).unwrap().unwrap();
        assert_unavailable(&link).await;
        let args = json!({"owner": "alice", "content_id": pkg["content_id"]});
        let listed = call(&srv, "share.shelf.list", args).await.unwrap();
        assert_eq!(listed["items"][0]["status"], "expired");
        assert!(listed["items"][0].get("url").is_none());
    }
}

#[tokio::test]
async fn file_share_lifecycle() {
    let srv = start().await;
    let alice = srv.client("alice").await;

    let caps = alice.ok("share.capabilities", json!({})).await;
    assert_eq!(caps["blocked"], json!([]));
    assert_eq!(caps["default_expiry"], 7 * 86400);

    let plan = alice.ok("share.plan", json!({"source": {"path": "home/alice/report.txt"}})).await;
    assert_eq!(plan["source"]["kind"], "file");
    assert_eq!(plan["estimate"]["total_size"], 17);
    assert_eq!(plan["existing"], json!([]));

    let op = alice.create("home/alice/report.txt", json!({"access": "holder"})).await;
    let url = op["url"].as_str().unwrap().to_string();
    assert!(url.starts_with(&format!("{}/s/", srv.base)));
    let share = &op["share"];
    assert_eq!(share["status"], "active");
    assert!(share["obj_id"].as_str().unwrap().starts_with("cyfile:"));
    let expires = share["expires_at"].as_i64().unwrap();
    assert!((expires - buckyos_kit::buckyos_get_unix_timestamp() as i64 - 7 * 86400).abs() < 10, "default is seven days");
    let token = token_of(&url);

    // Visitor page, meta and content.
    let page = srv.get(&format!("/s/{token}")).send().await.unwrap();
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["referrer-policy"], "no-referrer");
    assert!(page.text().await.unwrap().contains("<title>report.txt</title>"));
    let meta: Value = srv.get(&format!("/s/{token}/meta")).send().await.unwrap().json().await.unwrap();
    assert_eq!(meta["kind"], "file");
    assert!(meta.get("install").is_none());
    assert_eq!(meta["file"]["mime"], "text/plain");
    let body = srv.get(&format!("/s/{token}/d")).send().await.unwrap();
    assert_eq!(body.headers()["content-type"], "text/plain; charset=utf-8");
    assert!(body.headers()["content-disposition"].to_str().unwrap().starts_with("inline"));
    assert_eq!(body.text().await.unwrap(), "hello share world");
    let dl = srv.get(&format!("/s/{token}/d?download=1")).send().await.unwrap();
    assert!(dl.headers()["content-disposition"].to_str().unwrap().starts_with("attachment"));
    let part = srv.get(&format!("/s/{token}/d")).header("Range", "bytes=6-10").send().await.unwrap();
    assert_eq!(part.status(), 206);
    assert_eq!(part.headers()["content-range"], "bytes 6-10/17");
    assert_eq!(part.text().await.unwrap(), "share");

    // The snapshot does not follow later edits of the source.
    std::fs::write(srv.data.join("home/alice/report.txt"), b"changed!").unwrap();
    assert_eq!(srv.get(&format!("/s/{token}/d")).send().await.unwrap().text().await.unwrap(), "hello share world");

    // Owner sees the link again; existing shares show up in plan and access_urls.
    let got = alice.ok("share.get", json!({"share_id": share["share_id"]})).await;
    assert_eq!(got["url"], url);
    assert_eq!(got["audit"][0]["action"], "create");
    assert_eq!(got["retained"], true);
    assert_eq!(got["retention"][0]["bucket_id"], "zone/nfs-server/_/shares");
    assert_eq!(got["retention"][0]["key"], share["share_id"]);
    assert_eq!(got["retention"][0]["obj_id"], share["obj_id"]);
    std::fs::write(srv.data.join("home/alice/report.txt"), b"hello share world").unwrap();
    let plan = alice.ok("share.plan", json!({"source": {"path": "home/alice/report.txt"}})).await;
    assert_eq!(plan["existing"].as_array().unwrap().len(), 1);
    let info = alice
        .post("stat", json!({"session": alice.session, "at": {"path": "home/alice/report.txt"}, "want": ["access"]}))
        .await;
    let urls = info["result"]["access_urls"].as_array().unwrap();
    assert!(urls.iter().any(|u| u["kind"] == "signed" && u["url"] == url), "{:?}", urls);

    // Others cannot see or manage it.
    let bob = srv.client("bob").await;
    assert_eq!(bob.err("share.get", json!({"share_id": share["share_id"]})).await["code"], "NOT_FOUND");
    assert_eq!(bob.ok("share.list", json!({})).await["items"], json!([]));
    assert_eq!(alice.ok("share.list", json!({})).await["items"].as_array().unwrap().len(), 1);

    // Revision conflict, then stop: the link becomes an ordinary 404.
    let conflict = alice.err("share.stop", json!({"share_id": share["share_id"], "revision": 99})).await;
    assert_eq!(conflict["reason"], "revision_conflict");
    assert_eq!(conflict["current"]["revision"], 1);
    let stopped = alice.ok("share.stop", json!({"share_id": share["share_id"], "revision": 1})).await;
    assert_eq!(stopped["status"], "stopped");
    for path in [format!("/s/{token}"), format!("/s/{token}/meta"), format!("/s/{token}/d")] {
        assert_eq!(srv.get(&path).send().await.unwrap().status(), 404, "{path}");
    }
    let unknown = srv.get("/s/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").send().await.unwrap();
    assert_eq!(unknown.status(), 404);
    let got = alice.ok("share.get", json!({"share_id": share["share_id"]})).await;
    assert_eq!(got["retained"], false);
    assert_eq!(got["retention"], json!([]));
    assert_eq!(got["audit"][0]["action"], "stop");
}

#[tokio::test]
async fn password_unlock_and_rotation() {
    let srv = start().await;
    let alice = srv.client("alice").await;
    let op = alice.create("home/alice/report.txt", json!({"access": "password", "password": "s3cret", "expires_at": null})).await;
    let token = token_of(op["url"].as_str().unwrap());
    assert!(op["share"]["expires_at"].is_null());
    assert_eq!(op["share"]["has_password"], true);

    let page = srv.get(&format!("/s/{token}")).send().await.unwrap().text().await.unwrap();
    assert!(page.contains("\"locked\":true") && !page.contains("report.txt"), "locked page hides the title");
    assert_eq!(srv.get(&format!("/s/{token}/meta")).send().await.unwrap().status(), 401);
    assert_eq!(srv.get(&format!("/s/{token}/d")).send().await.unwrap().status(), 401);
    let http = reqwest::Client::new();
    let unlock = |pw: &'static str| {
        http.post(format!("{}/s/{token}/unlock", srv.base)).json(&json!({"password": pw})).send()
    };
    assert_eq!(unlock("wrong").await.unwrap().status(), 403);
    let ok = unlock("s3cret").await.unwrap();
    assert_eq!(ok.status(), 200);
    let set_cookie = ok.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(set_cookie.contains(&format!("Path=/s/{token}")) && set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Strict"));
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    let with_cookie = srv.get(&format!("/s/{token}/d")).header("Cookie", &cookie).send().await.unwrap();
    assert_eq!(with_cookie.text().await.unwrap(), "hello share world");

    // Changing the password invalidates earlier unlocks at once (T05).
    let share_id = op["share"]["share_id"].clone();
    let upd = alice.ok("share.update", json!({"share_id": share_id, "revision": 1, "changes": {"password": "n3w"}})).await;
    assert_eq!(upd["revision"], 2);
    assert_eq!(srv.get(&format!("/s/{token}/meta")).header("Cookie", &cookie).send().await.unwrap().status(), 401);

    // Removing the password opens the link to holders again.
    alice.ok("share.update", json!({"share_id": share_id, "revision": 2, "changes": {"password": null}})).await;
    assert_eq!(srv.get(&format!("/s/{token}/meta")).send().await.unwrap().status(), 200);

    // Download can be turned off; preview stays.
    alice.ok("share.update", json!({"share_id": share_id, "revision": 3, "changes": {"allow_download": false}})).await;
    assert_eq!(srv.get(&format!("/s/{token}/d?download=1")).send().await.unwrap().status(), 403);
    assert_eq!(srv.get(&format!("/s/{token}/d")).send().await.unwrap().status(), 200);

    // Unlock attempts are rate limited per token.
    alice.ok("share.update", json!({"share_id": share_id, "revision": 4, "changes": {"password": "again"}})).await;
    // Concurrent, so all attempts fall into one minute even when hashing is slow.
    let statuses = futures::future::join_all((0..12).map(|_| unlock("nope"))).await;
    assert!(statuses.into_iter().any(|r| r.unwrap().status() == 429));
}

#[tokio::test]
async fn folder_share_excludes_and_lists() {
    let srv = start().await;
    let alice = srv.client("alice").await;
    let plan = alice.ok("share.plan", json!({"source": {"path": "home/alice/docs"}})).await;
    let excluded: Vec<(String, String)> = plan["estimate"]["excluded"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["path"].as_str().unwrap().to_string(), e["reason"].as_str().unwrap().to_string()))
        .collect();
    for (path, why) in [(".env", "secret"), ("id.pem", "secret"), (".git/", "excluded_by_default"), ("node_modules/", "excluded_by_default")] {
        assert!(excluded.contains(&(path.to_string(), why.to_string())), "{path}: {:?}", excluded);
    }
    #[cfg(unix)]
    assert!(excluded.contains(&("link.txt".to_string(), "symlink".to_string())));
    assert_eq!(plan["estimate"]["item_count"], 2);
    assert_eq!(plan["estimate"]["total_size"], 7);
    let listed: Vec<(&str, u64)> =
        plan["estimate"]["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap(), f["size"].as_u64().unwrap())).collect();
    assert_eq!((listed.len(), listed.iter().map(|(_, size)| size).sum::<u64>()), (2, 7), "{listed:?}");
    assert!(listed.iter().any(|(path, _)| path.contains('/')), "{listed:?}");

    let op = alice.create("home/alice/docs", json!({"access": "holder"})).await;
    assert!(op["share"]["obj_id"].as_str().unwrap().starts_with("cydir:"));
    let token = token_of(op["url"].as_str().unwrap());
    let meta: Value = srv.get(&format!("/s/{token}/meta")).send().await.unwrap().json().await.unwrap();
    assert_eq!(meta["kind"], "folder");
    let names: Vec<&str> = meta["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["sub", "a.txt"]);
    assert_eq!(meta["items"][0]["size"], 4);
    let sub: Value = srv.get(&format!("/s/{token}/meta?p=sub")).send().await.unwrap().json().await.unwrap();
    assert_eq!(sub["items"][0]["name"], "b.txt");
    assert_eq!(srv.get(&format!("/s/{token}/d/sub/b.txt")).send().await.unwrap().text().await.unwrap(), "bbbb");
    assert_eq!(srv.get(&format!("/s/{token}/d/.env")).send().await.unwrap().status(), 404);
    assert_eq!(srv.get(&format!("/s/{token}/d/sub/..%2Fa.txt")).send().await.unwrap().status(), 404);
    assert_eq!(srv.get(&format!("/s/{token}/d")).send().await.unwrap().status(), 404, "a folder has no content");
}

fn write_finance_tree(root: &std::path::Path) {
    for (path, body) in [
        ("2025/Q1/jan.csv", "1"),
        ("2025/Q1/feb.csv", "22"),
        ("2025/Q2/apr.csv", "333"),
        ("2025/Q2/may.csv", "4444"),
        ("2025/summary.txt", "55555"),
        ("2026/Q1/jan.csv", "666666"),
        ("2026/Q1/feb.csv", "7777777"),
        ("readme.txt", "88888888"),
    ] {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
}

async fn dir_objects(srv: &Server, root: &str) -> Vec<(ndn_lib::ObjId, ndn_lib::DirObject, String)> {
    let mgr = srv.state.share.store(&srv.state.config).await.unwrap();
    let mut out = Vec::new();
    let mut pending = vec![ndn_lib::ObjId::new(root).unwrap()];
    while let Some(id) = pending.pop() {
        let stored = mgr.get_object(&id).await.unwrap();
        let dir: ndn_lib::DirObject = ndn_lib::load_named_obj(&stored).unwrap();
        for item in dir.values() {
            if let ndn_lib::SimpleMapItem::ObjId(child) = item {
                if child.is_dir_object() {
                    pending.push(child.clone());
                }
            }
        }
        out.push((id, dir, stored));
    }
    out
}

async fn assert_finance_visible(srv: &Server, url: &str) {
    let token = token_of(url);
    let names = |v: &Value| -> Vec<String> {
        v["items"].as_array().unwrap().iter().map(|i| format!("{}:{}", i["name"].as_str().unwrap(), i["size"])).collect()
    };
    let meta = |p: &str| srv.get(&format!("/s/{token}/meta?p={p}")).send();
    let root: Value = meta("").await.unwrap().json().await.unwrap();
    assert_eq!(names(&root), vec!["2025:15", "2026:13", "readme.txt:8"]);
    let y2025: Value = meta("2025").await.unwrap().json().await.unwrap();
    assert_eq!(names(&y2025), vec!["Q1:3", "Q2:7", "summary.txt:5"]);
    let q1: Value = meta("2026/Q1").await.unwrap().json().await.unwrap();
    assert_eq!(names(&q1), vec!["feb.csv:7", "jan.csv:6"]);
    assert_eq!(srv.get(&format!("/s/{token}/d/2026/Q1/feb.csv")).send().await.unwrap().text().await.unwrap(), "7777777");
    assert_eq!(srv.get(&format!("/s/{token}/d/2025/Q2/apr.csv")).send().await.unwrap().text().await.unwrap(), "333");
}

#[tokio::test]
async fn nested_folder_shares_again_and_again() {
    let srv = start().await;
    write_finance_tree(&srv.data.join("home/alice/Finance"));
    write_finance_tree(&srv.data.join("home/alice/backup/Finance"));
    let alice = srv.client("alice").await;
    let first = alice.create("home/alice/Finance", json!({"access": "holder"})).await;
    let obj_id = first["share"]["obj_id"].as_str().unwrap().to_string();
    for path in ["home/alice/Finance", "home/alice/Finance", "home/alice/Finance", "home/alice/backup/Finance"] {
        let again = alice.create(path, json!({"access": "holder"})).await;
        assert_eq!(again["share"]["obj_id"], obj_id.as_str(), "{path}");
    }
    let dirs = dir_objects(&srv, &obj_id).await;
    assert_eq!(dirs.len(), 6);
    for (id, dir, stored) in &dirs {
        assert_eq!(dir.gen_obj_id().unwrap(), (id.clone(), stored.clone()), "stored as its canonical text");
    }
    assert_finance_visible(&srv, first["url"].as_str().unwrap()).await;
}

#[tokio::test]
async fn folder_shares_over_an_older_snapshot_layout() {
    let fresh = start().await;
    write_finance_tree(&fresh.data.join("home/alice/Finance"));
    let made = fresh.client("alice").await.create("home/alice/Finance", json!({"access": "holder"})).await;
    let obj_id = made["share"]["obj_id"].as_str().unwrap().to_string();
    let fresh_mgr = fresh.state.share.store(&fresh.state.config).await.unwrap();
    let mut older = Vec::new();
    for (id, mut dir, _) in dir_objects(&fresh, &obj_id).await {
        let files: Vec<(String, ndn_lib::ObjId)> = dir
            .iter()
            .filter_map(|(name, item)| match item {
                ndn_lib::SimpleMapItem::ObjId(f) if f.is_file_object() => Some((name.clone(), f.clone())),
                _ => None,
            })
            .collect();
        for (name, f) in files {
            let body: Value = serde_json::from_str(&fresh_mgr.get_object(&f).await.unwrap()).unwrap();
            dir.object_map.insert(name, ndn_lib::SimpleMapItem::Object(ndn_lib::OBJ_TYPE_FILE.to_string(), body));
        }
        older.push((id, serde_json::to_string(&dir).unwrap()));
    }

    let srv = start().await;
    write_finance_tree(&srv.data.join("home/alice/Finance"));
    let mgr = srv.state.share.store(&srv.state.config).await.unwrap();
    for (id, text) in &older {
        mgr.put_object(id, text).await.unwrap();
    }
    let alice = srv.client("alice").await;
    let op = alice.create("home/alice/Finance", json!({"access": "holder"})).await;
    assert_eq!(op["share"]["obj_id"], obj_id.as_str());
    for (id, text) in &older {
        assert_eq!(&mgr.get_object(id).await.unwrap(), text, "the older layout is reused as stored");
    }
    assert_finance_visible(&srv, op["url"].as_str().unwrap()).await;
}

#[tokio::test]
async fn permissions_and_live_caps() {
    let srv = start().await;
    let alice = srv.client("alice").await;
    let denied = alice
        .err("share.create", json!({"source": {"path": "home/bob/secret.txt"}, "policy": {"access": "holder"}, "idempotency_key": "k1"}))
        .await;
    assert_eq!(denied["code"], "PERMISSION_DENIED");
    assert_eq!(denied["reason"], "source_not_readable");
    assert_eq!(alice.err("share.plan", json!({"source": {"path": "home"}})).await["code"], "PERMISSION_DENIED");

    // Zone services and node devices (the CLI on a node) act for the zone owner.
    let device = srv
        .client_with(Some(token_for(
            "ood1",
            TokenPrincipalKind::Device,
            AuthTarget::system(SystemServiceId::parse(CONTROL_PANEL_SERVICE_NAME).unwrap()),
        )))
        .await;
    let op = device
        .ok("share.create", json!({"source": {"path": "home/alice/docs/a.txt"}, "policy": {"access": "holder"}, "idempotency_key": "dev-1", "source_hint": "cli"}))
        .await;
    assert_eq!(op["share"]["owner_user_id"], "owner");
    let owner = srv.client("owner").await;
    let got = owner.ok("share.get", json!({"share_id": op["share_id"]})).await;
    assert_eq!(got["audit"][0]["actor_user_id"], "system");
    assert_eq!(got["audit"][0]["source"], "cli");

    // Anonymous callers cannot use share.*.
    let anon = srv.client_with(None).await;
    assert_eq!(anon.err("share.list", json!({})).await["reason"], "unauthenticated");

    // App sessions reach share.* only, and their user's files through a folder the user granted.
    let mut app = srv
        .client_with(Some(service_of("alice", "jarvis")))
        .await;
    app.grant = Some(alice.grant("home/alice", "jarvis@alice", json!({})).await);
    let op = app.create("home/alice/report.txt", json!({"access": "holder"})).await;
    assert_eq!(op["share"]["created_by_app"], "app:jarvis@alice");
    let got = alice.ok("share.get", json!({"share_id": op["share_id"]})).await;
    assert_eq!(got["audit"][0]["actor_app_id"], "app:jarvis@alice");
    assert_eq!(got["audit"][0]["source"], "agent");
    let own_grant = app.grant.take();
    let listing = app.call("list", json!({})).await;
    app.grant = own_grant;
    assert_eq!(listing["ok"], false);
    assert_eq!(listing["error"]["reason"], "delegated_session");
    let read = app.err("share.plan", json!({"source": {"path": "home/bob/secret.txt"}})).await;
    assert_eq!(read["reason"], "source_not_readable");
}

#[tokio::test]
async fn idempotency_and_plan_staleness() {
    let srv = start().await;
    let alice = srv.client("alice").await;
    let args = json!({"source": {"path": "home/alice/report.txt"}, "policy": {"access": "holder", "expires_at": null}, "idempotency_key": "same"});
    let first = alice.ok("share.create", args.clone()).await;
    let again = alice.ok("share.create", args.clone()).await;
    assert_eq!(first["operation_id"], again["operation_id"]);
    assert_eq!(first["share_id"], again["share_id"]);
    assert_eq!(alice.ok("share.list", json!({})).await["items"].as_array().unwrap().len(), 1);
    let mut other = args.clone();
    other["policy"]["access"] = json!("password");
    other["policy"]["password"] = json!("x");
    assert_eq!(alice.err("share.create", other).await["reason"], "idempotency_mismatch");

    let plan = alice.ok("share.plan", json!({"source": {"path": "home/alice/docs"}})).await;
    std::fs::write(srv.data.join("home/alice/docs/new.txt"), b"new").unwrap();
    let stale = alice
        .err(
            "share.create",
            json!({"source": {"path": "home/alice/docs"}, "policy": {"access": "holder"}, "idempotency_key": "k2", "plan_fingerprint": plan["plan_fingerprint"]}),
        )
        .await;
    assert_eq!(stale["reason"], "plan_stale");
}

#[tokio::test]
async fn background_snapshot_and_chunk_list() {
    let srv = start_with(|c| c.share.sync_threshold = 1024).await;
    // Larger than one 32 MiB chunk: stored as a chunk list.
    let big: Vec<u8> = (0..(33 * 1024 * 1024u32)).map(|i| (i % 251) as u8).collect();
    std::fs::write(srv.data.join("home/alice/big.bin"), &big).unwrap();
    let alice = srv.client("alice").await;
    let op = alice
        .ok("share.create", json!({"source": {"path": "home/alice/big.bin"}, "policy": {"access": "holder"}, "idempotency_key": "big"}))
        .await;
    assert_eq!(op["state"], "running");
    let mut done = Value::Null;
    for _ in 0..300 {
        let cur = alice.ok("share.operation", json!({"operation_id": op["operation_id"]})).await;
        if cur["state"] != "running" {
            done = cur;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(done["state"], "completed", "{}", done);
    assert_eq!(done["progress"]["done_bytes"], big.len());
    let token = token_of(done["url"].as_str().unwrap());
    let boundary = 32 * 1024 * 1024u64;
    let range = format!("bytes={}-{}", boundary - 3, boundary + 2);
    let part = srv.get(&format!("/s/{token}/d")).header("Range", range).send().await.unwrap();
    assert_eq!(part.status(), 206);
    let bytes = part.bytes().await.unwrap();
    assert_eq!(&bytes[..], &big[(boundary - 3) as usize..(boundary + 3) as usize]);
    let full = srv.get(&format!("/s/{token}/d")).send().await.unwrap().bytes().await.unwrap();
    assert_eq!(full.len(), big.len());
    assert!(full[..] == big[..]);
}

#[tokio::test]
async fn expiry_sweeper_and_stats() {
    let srv = start().await;
    let alice = srv.client("alice").await;
    let now = buckyos_kit::buckyos_get_unix_timestamp() as i64;
    let op = alice.create("home/alice/photo.jpg", json!({"access": "holder", "expires_at": now + 2})).await;
    let token = token_of(op["url"].as_str().unwrap());
    let share_id = op["share_id"].clone();

    // Two page views from one visitor, one from another; one download.
    for ua in ["ua-1", "ua-1", "ua-2"] {
        let r = srv.get(&format!("/s/{token}")).header("User-Agent", ua).send().await.unwrap();
        assert_eq!(r.status(), 200);
    }
    let img = srv.get(&format!("/s/{token}/d")).header("User-Agent", "ua-1").send().await.unwrap();
    assert_eq!(img.headers()["content-type"], "image/jpeg");
    let _ = img.bytes().await.unwrap();
    // The inline preview above is not a download; a saved copy is.
    let saved = srv.get(&format!("/s/{token}/d?download=1")).header("User-Agent", "ua-1").send().await.unwrap();
    let _ = saved.bytes().await.unwrap();
    srv.state.share.flush_stats(&srv.state.db);
    let stats = alice.ok("share.stats", json!({"share_id": share_id, "granularity": "hour"})).await;
    assert_eq!(stats["totals"]["views"], 3);
    assert_eq!(stats["totals"]["downloads"], 1);
    assert_eq!(stats["totals"]["visitors"], 2);
    assert!(stats["totals"]["bytes"].as_i64().unwrap() > 0);
    assert_eq!(stats["unavailable"], json!(["public", "messagehub", "homestation"]));
    let all = alice.ok("share.stats", json!({})).await;
    assert_eq!(all["totals"]["views"], 3);
    assert_eq!(all["summary"]["active"], 1);
    assert_eq!(all["summary"]["expiring_soon"], 1);

    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    assert_eq!(srv.get(&format!("/s/{token}")).send().await.unwrap().status(), 404, "expiry is checked per request");
    assert_eq!(alice.ok("share.get", json!({"share_id": share_id})).await["status"], "expired");
    nfs_server::share::sweep_once(&srv.state).await;
    let got = alice.ok("share.get", json!({"share_id": share_id})).await;
    assert_eq!(got["status"], "expired");
    assert_eq!(got["retention"], json!([]));
    assert_eq!(got["audit"][0]["action"], "expire");
    assert_eq!(got["audit"][0]["source"], "system");
    let upd = alice.err("share.update", json!({"share_id": share_id, "revision": got["revision"], "changes": {"title": "x"}})).await;
    assert_eq!(upd["reason"], "share_not_active");
}

#[tokio::test]
async fn app_handoffs() {
    let srv = start().await;
    let alice = srv.client("alice").await;

    // An image fits HomeStation as an attachment.
    let plan = alice.ok("share.plan", json!({"intent": "app_handoff", "source": {"path": "home/alice/photo.jpg"}, "target": "homestation"})).await;
    assert_eq!(plan["target_fit"]["mode"], "attachment");
    let op = alice
        .ok("share.app.handoff", json!({"source": {"path": "home/alice/photo.jpg"}, "target_app": "homestation", "idempotency_key": "h1"}))
        .await;
    let h = &op["handoff"];
    assert_eq!(h["mode"], "attachment");
    assert_eq!(h["kind"], "image");
    // The target is launched with the share id alone and asks for the rest with it.
    assert_eq!(h["launch"], json!({"appId": "homestation", "payload": {"shareId": h["share_id"]}}));
    let opened = alice.ok("share.operation", json!({"share_id": h["share_id"]})).await;
    assert_eq!(opened["handoff"], *h);
    assert_eq!(h["open"], true);
    assert_eq!(op["share"]["kind"], "app_delivery");
    assert_eq!(op["share"]["delivery_state"], "handed_off");
    let store = srv.state.share.store(&srv.state.config).await.unwrap();
    let file_id = ndn_lib::ObjId::new(h["obj_id"].as_str().unwrap()).unwrap();
    let body = store.get_object(&file_id).await.unwrap();
    let file: ndn_lib::FileObject = serde_json::from_str(&body).unwrap();
    assert!(!file.content.starts_with("clist"), "HomeStation needs a single chunk");
    assert_eq!(file.meta["mime"], "image/jpeg");

    // Reports: newer facts win, stale ones are refused.
    let share_id = h["share_id"].clone();
    let t = buckyos_kit::buckyos_get_unix_timestamp() as i64 * 1000;
    alice
        .ok("share.app.report", json!({"share_id": share_id, "delivery_state": "confirmed", "business_ref": {"entry": "e1"}, "observed_at": t}))
        .await;
    let stale = alice.err("share.app.report", json!({"share_id": share_id, "delivery_state": "canceled", "observed_at": t - 1000})).await;
    assert_eq!(stale["reason"], "stale_report");
    let got = alice.ok("share.get", json!({"share_id": share_id})).await;
    assert_eq!(got["delivery_state"], "confirmed");
    assert_eq!(got["business_ref"]["entry"], "e1");
    // The post holds its own copy; the handoff's hold ends with the report.
    assert_eq!((&got["status"], &got["retention"]), (&json!("stopped"), &json!([])));
    let opened = alice.ok("share.operation", json!({"share_id": share_id})).await;
    assert_eq!((&opened["handoff"]["open"], &opened["handoff"]["obj_id"]), (&json!(false), &Value::Null));
    let bob = srv.client("bob").await;
    assert_eq!(bob.err("share.operation", json!({"share_id": share_id})).await["code"], "NOT_FOUND");
    assert_eq!(bob.err("share.app.report", json!({"share_id": share_id, "delivery_state": "failed"})).await["code"], "NOT_FOUND");

    // A PDF does not fit HomeStation: a non-expiring holder link goes in the post (D14).
    let op = alice
        .ok("share.app.handoff", json!({"source": {"path": "home/alice/paper.pdf"}, "target_app": "homestation", "idempotency_key": "h2"}))
        .await;
    let h = &op["handoff"];
    assert_eq!(h["mode"], "link");
    let url = h["url"].as_str().unwrap();
    let link = alice.ok("share.get", json!({"share_id": h["link_share_id"]})).await;
    assert_eq!(link["kind"], "link");
    assert!(link["expires_at"].is_null());
    assert_eq!(link["related_share_id"], h["share_id"]);
    let pdf = srv.get(&format!("/s/{}/d", token_of(url))).send().await.unwrap();
    assert_eq!(pdf.headers()["content-type"], "application/pdf");

    // Closing the composer without posting releases both shares.
    alice.ok("share.app.report", json!({"share_id": h["share_id"], "delivery_state": "canceled"})).await;
    assert_eq!(alice.ok("share.get", json!({"share_id": h["share_id"]})).await["status"], "stopped");
    assert_eq!(alice.ok("share.get", json!({"share_id": h["link_share_id"]})).await["status"], "stopped");
    assert_eq!(srv.get(&format!("/s/{}", token_of(url))).send().await.unwrap().status(), 404);

    // A posted link stays a link (D17): stopping the link share ends it even though the post was confirmed.
    let op = alice
        .ok("share.app.handoff", json!({"source": {"path": "home/alice/paper.pdf"}, "target_app": "homestation", "idempotency_key": "h3"}))
        .await;
    let h = &op["handoff"];
    let url = h["url"].as_str().unwrap();
    alice.ok("share.app.report", json!({"share_id": h["share_id"], "delivery_state": "confirmed", "business_ref": {"entry": "e3"}})).await;
    assert_eq!(srv.get(&format!("/s/{}", token_of(url))).send().await.unwrap().status(), 200);
    let link = alice.ok("share.get", json!({"share_id": h["link_share_id"]})).await;
    alice.ok("share.stop", json!({"share_id": h["link_share_id"], "revision": link["revision"]})).await;
    assert_eq!(srv.get(&format!("/s/{}", token_of(url))).send().await.unwrap().status(), 404);
    assert_eq!(alice.ok("share.get", json!({"share_id": h["share_id"]})).await["delivery_state"], "confirmed");

    // MessageHub takes files as data_obj attachments, folders as links.
    let op = alice
        .ok("share.app.handoff", json!({"source": {"path": "home/alice/report.txt"}, "target_app": "messagehub", "idempotency_key": "m1"}))
        .await;
    assert_eq!(op["handoff"]["mode"], "attachment");
    assert_eq!(op["handoff"]["launch"]["payload"], json!({"shareId": op["share_id"]}));
    let op = alice
        .ok("share.app.handoff", json!({"source": {"path": "home/alice/docs"}, "target_app": "messagehub", "idempotency_key": "m2"}))
        .await;
    assert_eq!(op["handoff"]["mode"], "link");
    assert!(op["handoff"]["url"].is_string());
    assert_eq!(
        alice.err("share.app.handoff", json!({"source": {"path": "home/alice/report.txt"}, "target_app": "mail", "idempotency_key": "x"})).await["reason"],
        "target_unsupported"
    );
}

#[tokio::test]
async fn html_never_renders_and_list_filters() {
    let srv = start().await;
    let alice = srv.client("alice").await;
    let op = alice.create("home/alice/page.html", json!({"access": "holder"})).await;
    let token = token_of(op["url"].as_str().unwrap());
    let r = srv.get(&format!("/s/{token}/d")).send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "application/octet-stream");
    assert!(r.headers()["content-disposition"].to_str().unwrap().starts_with("attachment"));
    assert!(r.headers()["content-security-policy"].to_str().unwrap().starts_with("sandbox"));

    alice.create("home/alice/report.txt", json!({"access": "holder"})).await;
    alice.ok("share.app.handoff", json!({"source": {"path": "home/alice/photo.jpg"}, "target_app": "messagehub", "idempotency_key": "m"})).await;
    let links = alice.ok("share.list", json!({"kind": "link"})).await;
    assert_eq!(links["items"].as_array().unwrap().len(), 2);
    let apps = alice.ok("share.list", json!({"kind": "app_delivery"})).await;
    assert_eq!(apps["items"][0]["target_app"], "messagehub");
    let found = alice.ok("share.list", json!({"q": "page"})).await;
    assert_eq!(found["items"].as_array().unwrap().len(), 1);
    let paged = alice.ok("share.list", json!({"limit": 2})).await;
    assert_eq!(paged["items"].as_array().unwrap().len(), 2);
    let rest = alice.ok("share.list", json!({"limit": 2, "cursor": paged["next_cursor"]})).await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert!(rest["next_cursor"].is_null());

    let share_id = found["items"][0]["share_id"].clone();
    let hidden = alice.ok("share.hide", json!({"share_id": share_id, "hidden": true})).await;
    assert_eq!(hidden["hidden"], true);
    assert_eq!(alice.ok("share.list", json!({"q": "page"})).await["items"], json!([]));
    assert_eq!(alice.ok("share.list", json!({"q": "page", "include_hidden": true})).await["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn public_projection_and_host_guard() {
    let srv = start().await;
    let alice = srv.client("alice").await;
    let listed = alice.ok("share.public.list", json!({"refresh": true})).await;
    assert_eq!(listed["scan_ok"], true);
    let entries = listed["entries"].as_array().unwrap();
    let find = |p: &str| entries.iter().find(|e| e["rel_path"] == p).cloned().unwrap_or(Value::Null);
    assert_eq!(find("index.html")["url"], "https://public.test.zone/index.html");
    assert_eq!(find("site/app.js")["entry_kind"], "file");
    #[cfg(unix)]
    {
        assert_eq!(find("escape")["link_ok"], false, "links leaving srv/publish|library are flagged");
        assert_eq!(find("inside")["link_ok"], true);
    }
    std::fs::remove_file(srv.data.join("srv/publish/site/app.js")).unwrap();
    let again = alice.ok("share.public.list", json!({"refresh": true})).await;
    let gone = again["entries"].as_array().unwrap().iter().find(|e| e["rel_path"] == "site/app.js").unwrap().clone();
    assert!(gone["missing_since"].is_i64());

    // Files under srv/publish get a `public` access URL.
    let owner = srv.client("owner").await;
    let info = owner
        .post("stat", json!({"session": owner.session, "at": {"path": "srv/publish/index.html"}, "want": ["access"]}))
        .await;
    let urls = info["result"]["access_urls"].as_array().unwrap();
    assert!(urls.iter().any(|u| u["kind"] == "public" && u["url"] == "https://public.test.zone/index.html"), "{:?}", urls);
    let plan = owner.ok("share.plan", json!({"source": {"path": "srv/publish/index.html"}})).await;
    assert_eq!(plan["source_public"]["in_publish_dir"], true);
    assert!(plan["warnings"].as_array().unwrap().iter().any(|w| w == "already_public"));

    // On share.<zone>, only /s/* answers.
    let blocked = reqwest::Client::new()
        .post(format!("{}/nfs/v1/hello", srv.base))
        .header("X-Forwarded-Host", "share.test.zone")
        .json(&json!({"args": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 404);
}

async fn local_store(state: &SharedState) -> std::sync::Arc<tokio::sync::Mutex<named_store::NamedStore>> {
    let mgr = state.share.store(&state.config).await.unwrap();
    let id = mgr.get_store_ids().await.pop().unwrap();
    mgr.get_store(&id).await.unwrap()
}

async fn content_chunk(state: &SharedState, file: &ndn_lib::ObjId) -> ndn_lib::ObjId {
    let mgr = state.share.store(&state.config).await.unwrap();
    let body: Value = serde_json::from_str(&mgr.get_object(file).await.unwrap()).unwrap();
    ndn_lib::ObjId::new(body["content"].as_str().unwrap()).unwrap()
}

/// One GC pass as a deployment would run it: deliver pending pin cascades, then evict.
async fn run_gc(state: &SharedState) -> named_store::GcReport {
    let store = local_store(state).await;
    let store = store.lock().await;
    loop {
        let batch = store.fetch_outbox_ready(100).await.unwrap();
        if batch.is_empty() {
            break;
        }
        for entry in batch {
            store.apply_edge(entry.msg.clone()).await.unwrap();
            store.complete_outbox_entry(entry.seq).await.unwrap();
        }
    }
    store.gc_round(0).await.unwrap()
}

#[tokio::test]
async fn snapshots_are_retained_by_the_shares_bucket() {
    use bucket_store::{BucketError, Caller, PutRequest};
    let srv = start().await;
    let alice = srv.client("alice").await;
    let first = alice.create("home/alice/report.txt", json!({"access": "holder"})).await;
    let second = alice.create("home/alice/report.txt", json!({"access": "holder"})).await;
    let obj_id = first["share"]["obj_id"].as_str().unwrap().to_string();
    assert_eq!(second["share"]["obj_id"], obj_id.as_str(), "same content, same snapshot");
    let (a, b) = (first["share_id"].as_str().unwrap().to_string(), second["share_id"].as_str().unwrap().to_string());
    let (ta, tb) = (token_of(first["url"].as_str().unwrap()), token_of(second["url"].as_str().unwrap()));
    let oid = ndn_lib::ObjId::new(&obj_id).unwrap();
    let bucket = nfs_share_bucket();
    let owner = bucket.pin_owner();
    let buckets = srv.state.buckets.store(&srv.state).await.unwrap().clone();
    let bound = |key: String| {
        let buckets = buckets.clone();
        let bucket = bucket.clone();
        async move { buckets.get(&bucket, &Caller::system(), &key, None).await }
    };
    for id in [&a, &b] {
        assert_eq!(bound(id.clone()).await.unwrap().obj_id.as_deref(), Some(obj_id.as_str()));
    }
    let mgr = srv.state.share.store(&srv.state.config).await.unwrap();
    assert!(mgr.anchor_state(&oid, &owner).await.is_ok(), "the bucket pins the snapshot once");

    let stopped = alice.ok("share.stop", json!({"share_id": a, "revision": 1})).await;
    assert_eq!(stopped["status"], "stopped");
    for path in [format!("/s/{ta}"), format!("/s/{ta}/meta"), format!("/s/{ta}/d")] {
        assert_eq!(srv.get(&path).send().await.unwrap().status(), 404, "visitors lose access at once: {path}");
    }
    assert!(matches!(bound(a.clone()).await, Err(BucketError::NoSuchKey(_))));
    assert!(mgr.anchor_state(&oid, &owner).await.is_ok(), "the other share still retains the snapshot");

    // GC with the remaining share's binding: the snapshot and its chunk stay protected.
    let report = run_gc(&srv.state).await;
    assert_eq!(report.evicted_objects, 0, "{report:?}");
    let chunk = content_chunk(&srv.state, &oid).await;
    assert_eq!(mgr.debug_dump_expand_state(&oid).await.unwrap().eviction_class, 2);
    assert_eq!(mgr.debug_dump_expand_state(&chunk).await.unwrap().eviction_class, 1);
    let body = srv.get(&format!("/s/{tb}/d")).send().await.unwrap();
    assert_eq!(body.text().await.unwrap(), "hello share world");

    // A key whose release failed is removed by the startup reconciliation; active shares keep theirs.
    let stray = PutRequest { key: "sh_stray".into(), obj_id: obj_id.clone(), ..Default::default() };
    buckets.put(&bucket, &Caller::system(), stray).await.unwrap();
    let restarted = AppState::new(srv.state.config.clone()).unwrap();
    nfs_server::share::reconcile_retention(&restarted, 0).await.unwrap();
    assert!(matches!(bound("sh_stray".into()).await, Err(BucketError::NoSuchKey(_))));
    assert!(bound(b.clone()).await.is_ok());

    // The last stop completes even while the named store is busy; the bucket's own
    // reconcile releases the pin once the store answers again.
    let blocker = rusqlite::Connection::open(srv.data.parent().unwrap().join("store/named_store.db")).unwrap();
    blocker.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert_eq!(alice.ok("share.stop", json!({"share_id": b, "revision": 1})).await["status"], "stopped");
    blocker.execute_batch("ROLLBACK").unwrap();
    drop(blocker);
    assert!(matches!(bound(b.clone()).await, Err(BucketError::NoSuchKey(_))));
    buckets.reconcile(false).await.unwrap();
    assert!(matches!(mgr.anchor_state(&oid, &owner).await, Err(ndn_lib::NdnError::NotFound(_))));
    assert_eq!(run_gc(&srv.state).await.evicted_objects, 1);
    assert!(!mgr.is_object_exist(&oid).await.unwrap());
    assert_eq!(mgr.debug_dump_expand_state(&chunk).await.unwrap().eviction_class, 0);
}

/// Shares of what is an object already: a version in a bucket of the user, or an upload.
mod objects {
    use super::*;
    use bucket_store::{Caller, PutRequest};
    use ndn_lib::{ChunkHasher, DirObject, FileObject, NamedObject, ObjId};

    const NOTES: &str = "user/notes/alice/library";
    const DRAFTS: &str = "user/notes/alice/drafts";

    static RBAC: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

    async fn server() -> Server {
        RBAC.get_or_init(|| async {
            let groups = "g, owner, admin\ng, alice, users\ng, bob, users\ng, app:notes, app\ng, app:other, app\ng, system:control-panel, system\n";
            let policy = overlap_rbac_policy(DEFAULT_RBAC_POLICY, groups);
            rbac::create_enforcer(DEFAULT_RBAC_MODEL.trim(), policy.trim()).await.unwrap();
        })
        .await;
        let srv = start_with(|config| {
            config.bucket_specs = serde_json::from_value(json!({
                "notes": {"buckets": {
                    "library": {"kind": "data", "data_policy": "app_data"},
                    "drafts": {"kind": "object", "data_policy": "app_data"}
                }},
                "other": {"buckets": {"library": {"kind": "data", "data_policy": "app_data"}}}
            }))
            .unwrap();
        })
        .await;
        for id in [NOTES, DRAFTS, "user/notes/bob/library", "user/other/alice/library"] {
            nfs_server::bucket::spec::ensure(&srv.state, &id.parse().unwrap()).await.unwrap();
        }
        srv
    }

    async fn file(srv: &Server, name: &str, bytes: &[u8]) -> FileObject {
        let store = srv.state.share.store(&srv.state.config).await.unwrap();
        let chunk = ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(bytes).unwrap();
        store.put_chunk(&chunk, bytes).await.unwrap();
        let file = FileObject::new(name.into(), bytes.len() as u64, chunk.to_string());
        let (id, body) = file.gen_obj_id();
        store.put_object(&id, &body).await.unwrap();
        file
    }

    async fn store_dir(srv: &Server, dir: &DirObject) -> ObjId {
        let store = srv.state.share.store(&srv.state.config).await.unwrap();
        let (id, body) = dir.gen_obj_id().unwrap();
        store.put_object(&id, &body).await.unwrap();
        id
    }

    /// A page with two pictures in a folder of its own.
    async fn page(srv: &Server, text: &[u8]) -> ObjId {
        let mut pics = DirObject::new(Some("pictures".into()));
        for (name, bytes) in [("one.png", b"\x89PNG one".as_slice()), ("two.png", b"\x89PNG two")] {
            let (id, _) = file(srv, name, bytes).await.gen_obj_id();
            pics.object_map.insert(name.into(), ndn_lib::SimpleMapItem::ObjId(id));
        }
        let pics = store_dir(srv, &pics).await;
        let mut root = DirObject::new(Some("Trip".into()));
        root.add_file("page.json".into(), serde_json::to_value(file(srv, "page.json", text).await).unwrap(), text.len() as u64).unwrap();
        root.add_directory("pictures".into(), pics, 18).unwrap();
        store_dir(srv, &root).await
    }

    async fn bind(srv: &Server, bucket: &str, key: &str, id: &ObjId) -> u64 {
        let buckets = srv.state.buckets.store(&srv.state).await.unwrap();
        let req = PutRequest { key: key.into(), obj_id: id.to_string(), ..Default::default() };
        buckets.put(&bucket.parse().unwrap(), &Caller::system(), req).await.unwrap().version
    }

    fn link(source: Value) -> Value {
        json!({"source": source, "policy": {"access": "holder"}, "idempotency_key": uuid::Uuid::new_v4().to_string()})
    }

    async fn body(url: &str) -> (u16, Vec<u8>) {
        let r = reqwest::get(url).await.unwrap();
        (r.status().as_u16(), r.bytes().await.unwrap().to_vec())
    }

    #[tokio::test]
    async fn a_page_with_two_pictures_stays_what_was_shared() {
        let srv = server().await;
        let (first, second) = (page(&srv, b"{\"text\":\"first\"}").await, page(&srv, b"{\"text\":\"second\"}").await);
        let version = bind(&srv, NOTES, "notes/trip", &first).await;
        let source = json!({"bucket_id": NOTES, "key": "notes/trip", "version": version});
        let notes = srv.client_with(Some(on_page("alice", "notes"))).await;
        let plan = notes.ok("share.plan", json!({"source": source})).await;
        assert_eq!(plan["source"], json!({"path": format!("object:{}", first.to_string()), "name": "Trip", "kind": "dir", "mime": null}));
        assert_eq!((&plan["estimate"]["item_count"], &plan["requires_task"]), (&json!(3), &json!(false)));
        assert_eq!(plan["estimate"]["files"].as_array().unwrap().len(), 3, "{plan}");
        let op = notes.ok("share.create", link(source.clone())).await;
        assert_eq!(op["share"]["obj_id"], json!(first.to_string()));
        assert_eq!(op["share"]["created_by_app"], "app:notes@alice");
        let url = op["url"].as_str().unwrap().to_string();

        // A browser that knows nothing but the link reads the page and both pictures.
        let shared = || async {
            assert_eq!(body(&format!("{url}/d/page.json")).await, (200, b"{\"text\":\"first\"}".to_vec()));
            assert_eq!(body(&format!("{url}/d/pictures/one.png")).await, (200, b"\x89PNG one".to_vec()));
            assert_eq!(body(&format!("{url}/d/pictures/two.png")).await, (200, b"\x89PNG two".to_vec()));
        };
        shared().await;
        // Nothing outside the shared root, by name or by id.
        for path in ["d/other.json", "d/pictures/../../page.json", &format!("d/{}", second.to_string()), &format!("d/pictures/{}", first.to_string())] {
            assert_eq!(body(&format!("{url}/{path}")).await.0, 404, "{path}");
        }

        // The key moves on, then goes away; the share holds its own root through a collection.
        bind(&srv, NOTES, "notes/trip", &second).await;
        assert_eq!(notes.err("share.create", link(source)).await["reason"], "source_changed");
        let buckets = srv.state.buckets.store(&srv.state).await.unwrap();
        buckets.delete(&NOTES.parse().unwrap(), &Caller::system(), "notes/trip", None, None).await.unwrap();
        let store = srv.state.share.store(&srv.state.config).await.unwrap();
        store.maintenance_round(true).await.unwrap();
        nfs_server::share::reconcile_retention(&srv.state, 0).await.unwrap();
        shared().await;

        let share = notes.ok("share.get", json!({"share_id": op["share_id"]})).await;
        notes.ok("share.stop", json!({"share_id": op["share_id"], "revision": share["revision"]})).await;
        assert_eq!(body(&format!("{url}/d/page.json")).await.0, 404);
    }

    #[tokio::test]
    async fn only_what_the_caller_holds_can_be_shared() {
        let srv = server().await;
        let root = page(&srv, b"{}").await;
        let version = bind(&srv, NOTES, "a", &root).await;
        let theirs = bind(&srv, "user/notes/bob/library", "a", &root).await;
        let notes = srv.client_with(Some(on_page("alice", "notes"))).await;
        let service = srv.client_with(Some(service_of("alice", "notes"))).await;
        let other = srv.client_with(Some(on_page("alice", "other"))).await;
        let system = srv.client("alice").await;
        let bob = srv.client("bob").await;
        let mine = json!({"bucket_id": NOTES, "key": "a", "version": version});
        let object = json!({"obj_id": root.to_string()});
        for (client, source) in [
            (&notes, json!({"bucket_id": "user/notes/bob/library", "key": "a", "version": theirs})),
            (&other, mine.clone()),
            (&other, object.clone()),
            (&bob, mine.clone()),
        ] {
            assert_eq!(client.err("share.plan", json!({"source": source})).await["reason"], "source_not_shareable", "{source}");
        }
        for client in [&notes, &service, &system] {
            client.ok("share.plan", json!({"source": mine})).await;
            client.ok("share.plan", json!({"source": object})).await;
        }
        // The system's dialog asks for the App that opened it, and only the system may name one.
        system.ok("share.plan", json!({"source": mine, "source_app": "notes@alice"})).await;
        let asked = system.err("share.plan", json!({"source": mine, "source_app": "other@alice"})).await;
        assert_eq!(asked["reason"], "source_not_shareable");
        let op = system.ok("share.create", { let mut a = link(mine.clone()); a["source_app"] = json!("notes@alice"); a }).await;
        assert_eq!(op["share"]["created_by_app"], "app:notes@alice");

        // A document of the App's own format has no reader for visitors: refused, not left out.
        let store = srv.state.share.store(&srv.state.config).await.unwrap();
        let (note, note_body) = ndn_lib::build_named_object_by_json("jobj", &json!({"schema": "note", "text": "hi"}));
        store.put_object(&note, &note_body).await.unwrap();
        let mut dir = DirObject::new(Some("mixed".into()));
        dir.object_map.insert("note.jobj".into(), ndn_lib::SimpleMapItem::ObjId(note.clone()));
        let mixed = store_dir(&srv, &dir).await;
        for (bucket, id, path) in [(NOTES, &mixed, "note.jobj"), (DRAFTS, &note, "")] {
            let version = bind(&srv, bucket, "note", id).await;
            let refused = notes.err("share.create", link(json!({"bucket_id": bucket, "key": "note", "version": version}))).await;
            assert_eq!((&refused["reason"], &refused["path"]), (&json!("unsupported_content"), &json!(path)), "{refused}");
        }
        assert_eq!(notes.err("share.plan", json!({"source": {"bucket_id": NOTES, "key": "a"}})).await["code"], "INVALID_ARGUMENT");
    }

    #[tokio::test]
    async fn an_upload_is_shared_by_who_brought_it_in() {
        let srv = server().await;
        let token = on_page("alice", "notes");
        let bytes = b"\x89PNG fresh";
        let http = reqwest::Client::new();
        let chunk = ChunkHasher::new(None).unwrap().calc_mix_chunk_id_from_bytes(bytes).unwrap();
        let written = http
            .put(format!("{}/ndm/proxy/v1/write/chunk/{}", srv.base, chunk.to_string()))
            .header("NDM-Chunk-Size", bytes.len().to_string())
            .header("Content-Type", "application/octet-stream")
            .body(bytes.to_vec())
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert!(written.status().is_success());
        let (id, body) = FileObject::new("fresh.png".into(), bytes.len() as u64, chunk.to_string()).gen_obj_id();
        let manifest = json!({"objects": [{"obj_id": id.to_string(), "obj_data": body}], "roots": [id.to_string()]});
        let done = http.post(format!("{}/ndm/v1/import/finalize", srv.base)).bearer_auth(&token).json(&manifest).send().await.unwrap();
        assert!(done.status().is_success());
        let source = json!({"obj_id": id.to_string()});
        let notes = srv.client_with(Some(token)).await;
        let system = srv.client("alice").await;
        notes.ok("share.plan", json!({"source": source})).await;
        system.ok("share.plan", json!({"source": source, "source_app": "notes@alice"})).await;
        // Being able to read every object of the Zone does not make it one's own.
        for (client, args) in [
            (&system, json!({"source": source, "source_app": "other@alice"})),
            (&srv.client_with(Some(on_page("alice", "other"))).await, json!({"source": source})),
            (&srv.client("bob").await, json!({"source": source})),
        ] {
            assert_eq!(client.err("share.plan", args).await["reason"], "source_not_shareable");
        }
    }

    async fn handoff(client: &Client, source: Value, key: &str) -> Value {
        let args = json!({"source": source, "target_app": "homestation", "source_app": "notes@alice", "caption": "from the trip", "idempotency_key": key});
        client.ok("share.app.handoff", args).await
    }

    #[tokio::test]
    async fn the_asking_app_learns_nothing_past_the_handoff() {
        let srv = server().await;
        let picture = file(&srv, "one.png", b"\x89PNG one").await.gen_obj_id().0;
        let root = page(&srv, b"{}").await;
        let (picture_version, page_version) = (bind(&srv, NOTES, "p", &picture).await, bind(&srv, NOTES, "a", &root).await);
        let system = srv.client("alice").await;
        let notes = srv.client_with(Some(on_page("alice", "notes"))).await;
        let service = srv.client_with(Some(service_of("alice", "notes"))).await;
        let other = srv.client_with(Some(on_page("alice", "other"))).await;

        let op = handoff(&system, json!({"bucket_id": NOTES, "key": "p", "version": picture_version}), "h1").await;
        assert_eq!((&op["handoff"]["mode"], &op["handoff"]["caption"]), (&json!("attachment"), &json!("from the trip")));
        let linked = handoff(&system, json!({"bucket_id": NOTES, "key": "a", "version": page_version}), "h2").await;
        assert_eq!(linked["handoff"]["mode"], "link");

        let seen = |client: &'static str, v: &Value| {
            let text = v.to_string();
            for word in ["from the trip", "confirmed", "delivery_state", "business_ref", "/s/", "audit", "stopped"] {
                assert!(!text.contains(word), "{client} learns {word}: {text}");
            }
        };
        let before = notes.ok("share.get", json!({"share_id": op["share_id"]})).await;
        for id in [&op["share_id"], &linked["share_id"]] {
            let report = json!({"share_id": id, "delivery_state": "confirmed", "business_ref": {"entry": "e1"}});
            assert_eq!(notes.err("share.app.report", report.clone()).await["reason"], "not_target");
            assert_eq!(other.err("share.app.report", report.clone()).await["code"], "NOT_FOUND");
            system.ok("share.app.report", report).await;
        }
        assert_eq!(notes.ok("share.get", json!({"share_id": op["share_id"]})).await, before);
        for (name, client) in [("page", &notes), ("service", &service)] {
            for id in [&op, &linked] {
                seen(name, &client.ok("share.get", json!({"share_id": id["share_id"]})).await);
                seen(name, &client.ok("share.operation", json!({"operation_id": id["operation_id"]})).await);
                seen(name, &client.ok("share.operation", json!({"share_id": id["share_id"]})).await);
            }
            let list = client.ok("share.list", json!({"include_hidden": true})).await;
            assert_eq!(list["items"].as_array().unwrap().len(), 2);
            seen(name, &list);
            assert_eq!(client.err("share.get", json!({"share_id": linked["handoff"]["link_share_id"]})).await["code"], "NOT_FOUND");
            let stop = client.err("share.stop", json!({"share_id": op["share_id"], "revision": 1})).await;
            assert_eq!(stop["reason"], "handed_off");
        }
        assert_eq!(other.ok("share.list", json!({})).await["items"], json!([]));
        // The user sees it all, and the link that was posted lives on.
        let full = system.ok("share.get", json!({"share_id": linked["share_id"]})).await;
        assert_eq!((&full["delivery_state"], &full["status"]), (&json!("confirmed"), &json!("stopped")));
        assert_eq!(full["related"]["status"], "active");
        assert_eq!(body(&format!("{}/d/page.json", linked["handoff"]["url"].as_str().unwrap())).await.0, 200);
    }

    /// The targets are pages of the system: what an App brought in, or a file of the Zone, is not theirs to
    /// read until the user hands it over, and no longer than that lasts.
    #[tokio::test]
    async fn what_is_handed_over_can_be_read_by_its_user_until_the_handoff_ends() {
        let srv = server().await;
        let picture = file(&srv, "one.png", b"\x89PNG one").await.gen_obj_id().0;
        let version = bind(&srv, NOTES, "p", &picture).await;
        let system = srv.client("alice").await;
        let http = reqwest::Client::new();
        let read = |token: String, id: &str| {
            let call = http.post(format!("{}/ndm/v1/store/get_object", srv.base)).bearer_auth(token).json(&json!({"obj_id": id}));
            async move { call.send().await.unwrap().status().as_u16() }
        };
        let id = picture.to_string();
        assert_eq!(read(user_token("alice"), &id).await, 403);

        let op = handoff(&system, json!({"bucket_id": NOTES, "key": "p", "version": version}), "h1").await;
        assert_eq!(read(user_token("alice"), &id).await, 200);
        for other in [user_token("bob"), on_page("alice", "other"), service_of("alice", "other")] {
            assert_eq!(read(other, &id).await, 403);
        }
        system.ok("share.app.report", json!({"share_id": op["share_id"], "delivery_state": "confirmed"})).await;
        assert_eq!(read(user_token("alice"), &id).await, 403);

        let args = json!({"source": {"path": "home/alice/photo.jpg"}, "target_app": "messagehub", "idempotency_key": "h2"});
        let op = system.ok("share.app.handoff", args).await;
        let id = op["handoff"]["obj_id"].as_str().unwrap();
        assert_eq!(read(user_token("alice"), id).await, 200);
        system.ok("share.app.report", json!({"share_id": op["share_id"], "delivery_state": "canceled"})).await;
        assert_eq!(read(user_token("alice"), id).await, 403);
    }

    /// Several pictures go out as one share, in the order they were picked, and end together.
    #[tokio::test]
    async fn pictures_picked_together_are_one_share_in_their_order() {
        let srv = server().await;
        let mut ids = Vec::new();
        // Two of them have the same name.
        for (key, name, bytes) in [("p/1", "zoo.png", b"\x89PNG zoo".as_slice()), ("p/2", "map.png", b"\x89PNG map"), ("p/3", "zoo.png", b"\x89PNG zoo, later")] {
            let id = file(&srv, name, bytes).await.gen_obj_id().0;
            bind(&srv, NOTES, key, &id).await;
            ids.push(id.to_string());
        }
        let source = json!({"obj_ids": ids});
        let system = srv.client("alice").await;
        let notes = srv.client_with(Some(on_page("alice", "notes"))).await;
        let plan = notes.ok("share.plan", json!({"source": source, "intent": "app_handoff", "target": "homestation"})).await;
        assert_eq!((&plan["source"]["kind"], &plan["source"]["name"]), (&json!("images"), &json!("zoo.png")), "{plan}");
        let files: Vec<_> = plan["estimate"]["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
        assert_eq!(files, ["1-zoo.png", "2-map.png", "3-zoo.png"]);
        assert_eq!(plan["target_fit"]["mode"], "attachment", "{plan}");

        let http = reqwest::Client::new();
        let read = |token: String, id: &str| {
            let call = http.post(format!("{}/ndm/v1/store/get_object", srv.base)).bearer_auth(token).json(&json!({"obj_id": id}));
            async move { call.send().await.unwrap().status().as_u16() }
        };
        assert_eq!(read(user_token("alice"), &ids[1]).await, 403);
        let op = handoff(&system, source.clone(), "h1").await;
        let images = op["handoff"]["images"].as_array().unwrap();
        assert_eq!(images.iter().map(|i| i["obj_id"].as_str().unwrap()).collect::<Vec<_>>(), ids);
        assert_eq!(images[1], json!({"obj_id": ids[1], "name": "map.png", "mime": "image/png", "size": 8}));
        assert_eq!((&op["handoff"]["mode"], &op["share"]["content_kind"]), (&json!("attachment"), &json!("images")), "{op}");
        // Asked again, it is the same handoff; in another order, it is not the same request.
        assert_eq!(handoff(&system, source.clone(), "h1").await["share_id"], op["share_id"]);
        for id in &ids {
            assert_eq!(read(user_token("alice"), id).await, 200);
            for other in [user_token("bob"), on_page("alice", "other")] {
                assert_eq!(read(other, id).await, 403);
            }
        }
        system.ok("share.app.report", json!({"share_id": op["share_id"], "delivery_state": "confirmed"})).await;
        for id in &ids {
            assert_eq!(read(user_token("alice"), id).await, 403);
        }
        assert!(system.ok("share.operation", json!({"share_id": op["share_id"]})).await["handoff"].get("images").is_none());

        // As a link: one folder, and it holds every picture after the App lets go of them.
        let op = notes.ok("share.create", link(source)).await;
        let url = op["url"].as_str().unwrap().to_string();
        let buckets = srv.state.buckets.store(&srv.state).await.unwrap();
        for key in ["p/1", "p/2", "p/3"] {
            buckets.delete(&NOTES.parse().unwrap(), &Caller::system(), key, None, None).await.unwrap();
        }
        srv.state.share.store(&srv.state.config).await.unwrap().maintenance_round(true).await.unwrap();
        nfs_server::share::reconcile_retention(&srv.state, 0).await.unwrap();
        for (name, bytes) in [("1-zoo.png", b"\x89PNG zoo".to_vec()), ("2-map.png", b"\x89PNG map".to_vec()), ("3-zoo.png", b"\x89PNG zoo, later".to_vec())] {
            assert_eq!(body(&format!("{url}/d/{name}")).await, (200, bytes));
        }
        let share = notes.ok("share.get", json!({"share_id": op["share_id"]})).await;
        notes.ok("share.stop", json!({"share_id": op["share_id"], "revision": share["revision"]})).await;
        assert_eq!(body(&format!("{url}/d/2-map.png")).await.0, 404);
    }

    /// The limit of a target is for one attachment, not for all of them together.
    #[tokio::test]
    async fn pictures_go_as_a_link_when_one_is_too_large_to_attach() {
        let srv = server().await;
        let store = srv.state.share.store(&srv.state.config).await.unwrap();
        let mut ids = Vec::new();
        for (key, mib) in [("a", 17), ("b", 18), ("c", 33)] {
            let mut picture = file(&srv, &format!("{key}.png"), key.as_bytes()).await;
            picture.size = mib << 20;
            let (id, body) = picture.gen_obj_id();
            store.put_object(&id, &body).await.unwrap();
            bind(&srv, NOTES, key, &id).await;
            ids.push(id.to_string());
        }
        let notes = srv.client_with(Some(on_page("alice", "notes"))).await;
        for target in ["homestation", "messagehub"] {
            let ask = |ids: &[String]| json!({"source": {"obj_ids": ids}, "intent": "app_handoff", "target": target});
            assert_eq!(notes.ok("share.plan", ask(&ids[..2])).await["target_fit"]["mode"], "attachment");
            let plan = notes.ok("share.plan", ask(&ids)).await;
            assert_eq!((&plan["target_fit"]["mode"], &plan["target_fit"]["reason"]), (&json!("link"), &json!("too_large")), "{plan}");
        }
    }

    /// One that cannot go stops them all, and the error says which.
    #[tokio::test]
    async fn a_picture_that_cannot_be_shared_is_named() {
        let srv = server().await;
        let good = file(&srv, "one.png", b"\x89PNG one").await.gen_obj_id().0;
        let text = file(&srv, "notes.txt", b"words").await.gen_obj_id().0;
        let theirs = file(&srv, "theirs.png", b"\x89PNG theirs").await.gen_obj_id().0;
        let folder = page(&srv, b"{}").await;
        bind(&srv, NOTES, "a", &good).await;
        bind(&srv, NOTES, "b", &text).await;
        bind(&srv, NOTES, "c", &folder).await;
        bind(&srv, "user/notes/bob/library", "d", &theirs).await;
        let notes = srv.client_with(Some(on_page("alice", "notes"))).await;
        let (good, text, theirs, folder) = (good.to_string(), text.to_string(), theirs.to_string(), folder.to_string());
        for (ids, index, why) in [
            (vec![&good, &text], 1, "not_an_image"),
            (vec![&folder, &good], 0, "not_an_image"),
            (vec![&good, &good, &theirs], 2, "source_not_shareable"),
        ] {
            for (method, args) in [
                ("share.plan", json!({"source": {"obj_ids": ids}})),
                ("share.create", link(json!({"obj_ids": ids}))),
            ] {
                let e = notes.err(method, args).await;
                assert_eq!((&e["index"], &e["reason"]), (&json!(index), &json!(why)), "{method}: {e}");
            }
        }
        assert_eq!(notes.ok("share.list", json!({"include_hidden": true})).await["items"], json!([]));
        for count in [0, 10] {
            let e = notes.err("share.plan", json!({"source": {"obj_ids": vec![&good; count]}})).await;
            assert_eq!((&e["code"], &e["reason"], &e["max"]), (&json!("INVALID_ARGUMENT"), &json!("image_count"), &json!(9)), "{e}");
        }
        // A single one is shared as itself, not as a folder.
        let single = notes.ok("share.create", link(json!({"obj_ids": [&good]}))).await;
        assert_eq!((&single["share"]["obj_id"], &single["share"]["content_kind"]), (&json!(good), &json!("image")));
        let nine = notes.ok("share.plan", json!({"source": {"obj_ids": vec![&good; 9]}})).await;
        assert_eq!(nine["estimate"]["item_count"], 9);
    }

    #[tokio::test]
    async fn a_handoff_without_a_report_ends_after_a_day() {
        let srv = server().await;
        let root = page(&srv, b"{}").await;
        let version = bind(&srv, NOTES, "a", &root).await;
        let system = srv.client("alice").await;
        let op = handoff(&system, json!({"bucket_id": NOTES, "key": "a", "version": version}), "h1").await;
        let deadline = op["handoff"]["deadline"].as_i64().unwrap();
        let wait = deadline - bucket_store::now_ms();
        assert!((86_390_000..=86_400_000).contains(&wait), "{wait}");
        nfs_server::share::sweep_once(&srv.state).await;
        assert_eq!(system.ok("share.get", json!({"share_id": op["share_id"]})).await["delivery_state"], "handed_off");

        rusqlite::Connection::open(srv.state.config.db_path())
            .unwrap()
            .execute("UPDATE share_operations SET input_json=json_set(input_json, '$.handoff_deadline', ?1)", [bucket_store::now_ms()])
            .unwrap();
        // The outcome is unknown from that moment, before anything has swept.
        let late = system.err("share.app.report", json!({"share_id": op["share_id"], "delivery_state": "confirmed"})).await;
        assert_eq!(late["reason"], "handoff_expired");
        assert_eq!(system.ok("share.get", json!({"share_id": op["share_id"]})).await["delivery_state"], "unknown");
        assert_eq!(system.ok("share.operation", json!({"share_id": op["share_id"]})).await["handoff"]["open"], false);
        nfs_server::share::sweep_once(&srv.state).await;
        let ended = system.ok("share.get", json!({"share_id": op["share_id"]})).await;
        assert_eq!((&ended["status"], &ended["status_reason"], &ended["retention"]), (&json!("stopped"), &json!("unknown"), &json!([])));
        // The link may be in a post by now.
        assert_eq!(ended["related"]["status"], "active");
        assert_eq!(system.err("share.app.report", json!({"share_id": op["share_id"], "delivery_state": "confirmed"})).await["reason"], "handoff_expired");
    }
}

/// An App's service has only its own session: it shares files by path from the folders its user
/// granted it, and leaves everything else to the system's share dialog.
mod granted_folders {
    use super::*;

    async fn service(srv: &Server, user: &str, app: &str, grant: Option<&String>) -> Client {
        let mut c = srv.client_with(Some(service_of(user, app))).await;
        c.grant = grant.cloned();
        c
    }

    /// Every way to have a path read ends the same.
    async fn refused(app: &Client, path: &str, why: &str) -> Value {
        let source = json!({"path": path});
        let key = || uuid::Uuid::new_v4().to_string();
        let mut last = Value::Null;
        for (method, args) in [
            ("share.plan", json!({"source": source})),
            ("share.plan", json!({"source": source, "intent": "app_handoff", "target": "homestation"})),
            ("share.create", json!({"source": source, "policy": {"access": "holder"}, "idempotency_key": key()})),
            ("share.app.handoff", json!({"source": source, "target_app": "homestation", "idempotency_key": key()})),
        ] {
            let e = app.err(method, args).await;
            assert_eq!((&e["code"], &e["reason"]), (&json!("PERMISSION_DENIED"), &json!(why)), "{method} {path}: {e}");
            last = e;
        }
        last
    }

    #[tokio::test]
    async fn without_a_grant_no_path_is_read() {
        let srv = start().await;
        let alice = srv.client("alice").await;
        let notes = service(&srv, "alice", "notes", None).await;
        let there = refused(&notes, "home/alice/docs", "not_granted").await;
        for path in ["home/alice/docs/a.txt", "home/alice/nothing.txt", "home/bob/secret.txt", "srv/library"] {
            assert_eq!(refused(&notes, path, "not_granted").await, there, "{path}");
        }
        // Naming the App it stands for is for the system's pages.
        let named = json!({"source": {"path": "home/alice/report.txt"}, "source_app": "notes@alice"});
        assert_eq!(notes.err("share.plan", named.clone()).await["reason"], "system_page_required");
        assert_eq!(alice.ok("share.list", json!({"include_hidden": true})).await["items"], json!([]));

        // The user, on a page of the App and in the system's dialog opened by it.
        let page = srv.client_with(Some(on_page("alice", "notes"))).await;
        page.ok("share.plan", json!({"source": {"path": "home/alice/report.txt"}})).await;
        let op = page.create("home/alice/report.txt", json!({"access": "holder"})).await;
        assert_eq!(op["share"]["created_by_app"], "app:notes@alice");
        alice.ok("share.plan", named.clone()).await;
        let mut args = named;
        args["policy"] = json!({"access": "holder"});
        args["idempotency_key"] = json!("dialog");
        assert_eq!(alice.ok("share.create", args).await["state"], "completed");
    }

    #[tokio::test]
    async fn a_granted_folder_can_be_shared_from() {
        let srv = start().await;
        let (alice, bob) = (srv.client("alice").await, srv.client("bob").await);
        std::fs::create_dir_all(srv.data.join("home/alice/docs-old")).unwrap();
        let docs = alice.grant("home/alice/docs", "notes@alice", json!({})).await;
        let notes = service(&srv, "alice", "notes", Some(&docs)).await;

        let plan = notes.ok("share.plan", json!({"source": {"path": "home/alice/docs"}})).await;
        assert_eq!(plan["estimate"]["files"].as_array().unwrap().len(), 2, "{plan}");
        let op = notes.create("home/alice/docs/a.txt", json!({"access": "holder"})).await;
        assert_eq!(op["share"]["created_by_app"], "app:notes@alice");
        let seen = alice.ok("share.get", json!({"share_id": op["share_id"]})).await;
        assert_eq!((&seen["owner_user_id"], &seen["source_path"]), (&json!("alice"), &json!("cyfs:///home/alice/docs/a.txt")));
        assert_eq!(seen["audit"][0]["actor_app_id"], "app:notes@alice");
        notes.create("home/alice/docs/sub", json!({"access": "holder"})).await;
        let handoff = json!({"source": {"path": "home/alice/docs/a.txt"}, "target_app": "homestation", "idempotency_key": "h"});
        assert_eq!(notes.ok("share.app.handoff", handoff).await["state"], "completed");

        // Past the folder, whether something is there or not.
        for path in ["home/alice/report.txt", "home/alice/nothing.txt", "home/alice", "home/alice/docs-old", "home/bob/secret.txt"] {
            refused(&notes, path, "source_not_readable").await;
        }
        // A grant is good for the App it was given to, for reading, and as long as it lasts.
        for (user, app) in [("alice", "other"), ("bob", "notes")] {
            refused(&service(&srv, user, app, Some(&docs)).await, "home/alice/docs/a.txt", "not_granted").await;
        }
        let made_up = service(&srv, "alice", "notes", Some(&"cap_0".to_string())).await;
        refused(&made_up, "home/alice/docs/a.txt", "not_granted").await;
        let look = alice.grant("home/alice/docs/sub", "notes@alice", json!({"ops": ["list"]})).await;
        refused(&service(&srv, "alice", "notes", Some(&look)).await, "home/alice/docs/sub/b.txt", "not_granted").await;
        let brief = bob.grant("home/bob", "notes@bob", json!({"ttl": 1})).await;
        tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
        refused(&service(&srv, "bob", "notes", Some(&brief)).await, "home/bob/secret.txt", "grant_expired").await;

        // What was shared stays shared until the user stops it.
        let seq = alice.seq.fetch_add(1, Ordering::SeqCst);
        alice.post("revoke", json!({"session": alice.session, "seq": seq, "args": {"cap_id": docs}})).await;
        refused(&notes, "home/alice/docs/a.txt", "grant_revoked").await;
        let link = format!("/s/{}/d", token_of(op["url"].as_str().unwrap()));
        assert_eq!(srv.get(&link).send().await.unwrap().text().await.unwrap(), "aaa");
    }

    #[tokio::test]
    async fn a_resumed_share_checks_the_grant_again() {
        let srv = start_with(|c| c.share.sync_threshold = 1).await;
        let alice = srv.client("alice").await;
        let docs = alice.grant("home/alice/docs", "notes@alice", json!({})).await;
        let notes = service(&srv, "alice", "notes", Some(&docs)).await;
        let args = json!({"source": {"path": "home/alice/docs/a.txt"}, "policy": {"access": "holder"}, "idempotency_key": "big"});
        let op = notes.ok("share.create", args).await;
        let ended = || async {
            for _ in 0..200 {
                let now = alice.ok("share.operation", json!({"operation_id": op["operation_id"]})).await;
                if now["state"] != "running" {
                    return now;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            panic!("still running");
        };
        assert_eq!(ended().await["state"], "completed");

        // As after a restart in the middle, once with the grant and once without.
        let interrupted = || {
            let db = rusqlite::Connection::open(srv.state.config.db_path()).unwrap();
            db.execute("UPDATE share_operations SET state='running', share_id=NULL, result_json=NULL", []).unwrap();
            nfs_server::share::rpc::recover_operations(&srv.state);
        };
        interrupted();
        assert_eq!(ended().await["state"], "completed");
        let seq = alice.seq.fetch_add(1, Ordering::SeqCst);
        alice.post("revoke", json!({"session": alice.session, "seq": seq, "args": {"cap_id": docs}})).await;
        interrupted();
        let failed = ended().await;
        assert_eq!((&failed["state"], &failed["error"]["reason"]), (&json!("failed"), &json!("grant_revoked")), "{failed}");
    }
}
