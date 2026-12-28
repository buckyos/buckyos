//! K3a: the offline list of nfs-server's public addresses, built from copies of a running
//! server's databases, names the links the server shows its owner, and the server answers each
//! listed address the way the list expects.

use buckyos_api::backup_checklist::{ChecklistCategory, ChecklistItem, ChecklistSource};
use buckyos_api::*;
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use ndn_lib::NamedObject;
use nfs_server::backup_checklist::{checklist, checklist_databases};
use nfs_server::config::{AuthMode, ExportRoot, NamedStoreSource, ServerConfig};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const PRIVATE: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PUBLIC: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";
const ZONE: &str = "test.zone";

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
    bind_token_target(
        &mut token,
        &AuthTarget::from_canonical_key(target).unwrap(),
        TokenUse::Session,
    )
    .unwrap();
    token
        .generate_jwt(None, &EncodingKey::from_ed_pem(PRIVATE.as_bytes()).unwrap())
        .unwrap()
}

struct Client {
    base: String,
    http: reqwest::Client,
    token: String,
    session: String,
    seq: AtomicU64,
}

impl Client {
    async fn post(&self, method: &str, body: Value) -> Value {
        self.http
            .post(format!("{}/nfs/v1/{}", self.base, method))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn ok(&self, method: &str, args: Value) -> Value {
        let mut body = json!({"session": self.session, "args": args});
        if nfs_server::share::rpc::WRITE_METHODS.contains(&method) {
            body["seq"] = json!(self.seq.fetch_add(1, Ordering::SeqCst));
        }
        let v = self.post(method, body).await;
        assert_eq!(v["ok"], true, "{method}: {v}");
        v["result"].clone()
    }

    async fn share(&self, path: &str, policy: Value) -> Value {
        let key = uuid::Uuid::new_v4().to_string();
        let op = self
            .ok(
                "share.create",
                json!({"source": {"path": path}, "policy": policy, "idempotency_key": key}),
            )
            .await;
        assert_eq!(op["state"], "completed", "{op}");
        op
    }
}

fn copy_databases(root: &Path, from: &[(&str, &str)], copies: &Path) {
    let wanted = checklist_databases(root).unwrap();
    for (rel, at) in from {
        assert!(
            wanted.iter().any(|w| w == Path::new(at)),
            "{at} is named by checklist_databases: {wanted:?}"
        );
        for ext in ["", "-wal", "-journal"] {
            let src = root.join(format!("{rel}{ext}"));
            if src.is_file() {
                let dst = copies.join(format!("{at}{ext}"));
                std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
                std::fs::copy(&src, &dst).unwrap();
            }
        }
    }
}

/// The local server's answer to a listed address, checked against the item's expectations.
async fn request(http: &reqwest::Client, base: &str, item: &ChecklistItem) {
    let path = item
        .url
        .split_once("://")
        .unwrap()
        .1
        .split_once('/')
        .unwrap()
        .1;
    let r = http.get(format!("{base}/{path}")).send().await.unwrap();
    let status = r.status().as_u16();
    let want = if item.expect.status.is_empty() {
        vec![200]
    } else {
        item.expect.status.clone()
    };
    assert!(want.contains(&status), "{} answered {status}", item.url);
    let body = r.bytes().await.unwrap();
    if let Some(size) = item.expect.size {
        assert_eq!(body.len() as u64, size, "{}", item.url);
    }
    if !item.expect.json.is_empty() {
        let v: Value = serde_json::from_slice(&body).unwrap();
        for (pointer, expected) in &item.expect.json {
            assert_eq!(
                v.pointer(pointer),
                Some(expected),
                "{} {pointer} in {v}",
                item.url
            );
        }
    }
}

#[tokio::test]
async fn shares_public_files_and_public_roots() {
    let groups = "g, owner, admin\ng, alice, users\ng, ood1, ood\ng, app:photos, app\n";
    rbac::create_enforcer(
        DEFAULT_RBAC_MODEL.trim(),
        overlap_rbac_policy(DEFAULT_RBAC_POLICY, groups).trim(),
    )
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    let data = root.join("data");
    for d in ["home/alice/docs", "srv/publish/site", "srv/library"] {
        std::fs::create_dir_all(data.join(d)).unwrap();
    }
    std::fs::write(data.join("home/alice/report.txt"), b"hello share world").unwrap();
    std::fs::write(data.join("home/alice/docs/a.txt"), b"aaa").unwrap();
    std::fs::write(data.join("home/alice/docs/b.txt"), b"bbbb").unwrap();
    std::fs::write(data.join("srv/publish/index.html"), b"<h1>hi</h1>").unwrap();
    std::fs::write(data.join("srv/publish/site/年报 2026.txt"), b"report").unwrap();
    std::fs::write(data.join("srv/library/book.txt"), b"a library book").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            data.join("srv/library/book.txt"),
            data.join("srv/publish/book"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            data.join("home/alice/report.txt"),
            data.join("srv/publish/escape"),
        )
        .unwrap();
    }

    let mut config = ServerConfig::new(
        data.join(".fsdb"),
        vec![
            ExportRoot {
                id: "home".into(),
                path: data.join("home"),
            },
            ExportRoot {
                id: "srv".into(),
                path: data.join("srv"),
            },
        ],
    );
    config.auth = AuthMode::TestKey {
        public_key: PUBLIC.into(),
        zone_owner: "owner".into(),
    };
    config.named_store = NamedStoreSource::Dir(tmp.path().join("store"));
    config.ndn_anonymous_bytes_per_sec = 0;
    config.share.base_url = Some(format!("https://share.{ZONE}"));
    config.share.public_base_url = Some(format!("https://public.{ZONE}"));
    config.share.zone_host = Some(ZONE.into());
    config.bucket_specs = serde_json::from_value(json!({"photos": {"storage_quota_mib": 16, "buckets": {"library": {"kind": "data", "data_policy": "documents"}}}})).unwrap();
    let state = nfs_server::state::AppState::new(config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = nfs_server::server::build_router(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();

    let user = token(
        "alice",
        TokenPrincipalKind::User,
        &format!("system:{CONTROL_PANEL_SERVICE_NAME}"),
    );
    let mut alice = Client {
        base: base.clone(),
        http: http.clone(),
        token: user,
        session: String::new(),
        seq: AtomicU64::new(1),
    };
    let hello = alice
        .post("hello", json!({"args": {"versions": ["nfsp/0"]}}))
        .await;
    alice.session = hello["result"]["session"].as_str().unwrap().to_string();

    // Shares: open file, open folder, password, about to expire, stopped.
    let now = buckyos_kit::buckyos_get_unix_timestamp() as i64;
    let file = alice
        .share("home/alice/report.txt", json!({"access": "holder"}))
        .await;
    let folder = alice
        .share("home/alice/docs", json!({"access": "holder"}))
        .await;
    let locked = alice
        .share(
            "home/alice/report.txt",
            json!({"access": "password", "password": "s3cret"}),
        )
        .await;
    let expiring = alice
        .share(
            "home/alice/docs/a.txt",
            json!({"access": "holder", "expires_at": now + 30}),
        )
        .await;
    let stopped = alice
        .share("home/alice/docs/b.txt", json!({"access": "holder"}))
        .await;
    alice
        .ok(
            "share.stop",
            json!({"share_id": stopped["share"]["share_id"], "revision": 1}),
        )
        .await;
    let mut shown = BTreeMap::new();
    for (name, op) in [
        ("file", &file),
        ("folder", &folder),
        ("locked", &locked),
        ("expiring", &expiring),
        ("stopped", &stopped),
    ] {
        let got = alice
            .ok("share.get", json!({"share_id": op["share"]["share_id"]}))
            .await;
        let url = got["url"]
            .as_str()
            .unwrap_or_else(|| op["url"].as_str().unwrap())
            .to_string();
        shown.insert(name, format!("{url}/meta"));
    }
    let public = alice
        .ok("share.public.list", json!({"refresh": true}))
        .await;

    // `/ndn/`: a file alice uploaded, provided publicly by a system service.
    let bytes = b"published for everyone";
    let chunk = ndn_lib::ChunkHasher::new(None)
        .unwrap()
        .calc_mix_chunk_id_from_bytes(bytes)
        .unwrap();
    let (root_id, body) =
        ndn_lib::FileObject::new("post.txt".into(), bytes.len() as u64, chunk.to_string())
            .gen_obj_id();
    let app = token("alice", TokenPrincipalKind::User, "app:photos@alice");
    let put = http
        .put(format!(
            "{base}/ndm/proxy/v1/write/chunk/{}",
            chunk.to_string()
        ))
        .header("NDM-Chunk-Size", bytes.len().to_string())
        .header("Content-Type", "application/octet-stream")
        .body(bytes.to_vec())
        .bearer_auth(&app)
        .send()
        .await
        .unwrap();
    assert!(put.status().is_success());
    let manifest = json!({"objects": [{"obj_id": root_id.to_string(), "obj_data": body}], "roots": [root_id.to_string()]});
    assert!(http
        .post(format!("{base}/ndm/v1/import/finalize"))
        .bearer_auth(&app)
        .json(&manifest)
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    let service = token("ood1", TokenPrincipalKind::System, "system:homestation");
    let provided: Value = http
        .post(format!("{base}/kapi/nfs-server"))
        .json(&json!({"method": "bucket.provide_public", "params": {"entry": "hs/e1", "root_obj_id": root_id.to_string(), "requested_by": "alice"}, "sys": [1, service]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(provided.get("result").is_some(), "{provided}");

    // The export: the databases copied as node_updater copies them, then listed offline.
    let copies = tmp.path().join("copies");
    let index = checklist_databases(&root).unwrap()[1]
        .to_string_lossy()
        .into_owned();
    copy_databases(
        &root,
        &[
            ("data/.fsdb/filedb.sqlite", "data/.fsdb/filedb.sqlite"),
            ("data/.fsdb/bucket-index.db", &index),
        ],
        &copies,
    );
    let fresh = tmp.path().join("fresh");
    assert!(checklist(&ChecklistSource {
        root: &fresh,
        copies: &fresh,
        zone_host: ZONE,
        now: now as u64
    })
    .unwrap()
    .is_empty());
    let src = ChecklistSource {
        root: &root,
        copies: &copies,
        zone_host: ZONE,
        now: (now + 60) as u64,
    };
    let items = checklist(&src).unwrap();
    let by_url: BTreeMap<&str, &ChecklistItem> =
        items.iter().map(|i| (i.url.as_str(), i)).collect();

    // Shares: the owner's links, each with its verdict.
    let shares: Vec<_> = items
        .iter()
        .filter(|i| i.category == ChecklistCategory::Share)
        .collect();
    assert_eq!(shares.len(), 5, "{shares:?}");
    for (name, url) in &shown {
        let item = by_url
            .get(url.as_str())
            .unwrap_or_else(|| panic!("{name} {url} not listed: {items:?}"));
        let available = matches!(*name, "file" | "folder" | "locked");
        assert_eq!(item.expect.available, available, "{name}: {item:?}");
    }
    assert_eq!(
        by_url[shown["expiring"].as_str()].expect.note.as_deref(),
        Some("expired")
    );
    assert_eq!(
        by_url[shown["stopped"].as_str()].expect.note.as_deref(),
        Some("share stopped")
    );
    assert_eq!(by_url[shown["locked"].as_str()].expect.status, vec![401]);
    assert_eq!(
        by_url[shown["file"].as_str()].expect.json["/file/size"],
        json!(17)
    );
    assert_eq!(
        by_url[shown["folder"].as_str()].expect.json["/kind"],
        json!("folder")
    );

    // Public: what share.public.list links, with the size on disk; a link out of the shareable areas is recorded only.
    let listed: BTreeMap<String, Value> = public["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| Some((e["url"].as_str()?.to_string(), e.clone())))
        .collect();
    let public_items: Vec<_> = items
        .iter()
        .filter(|i| i.category == ChecklistCategory::Public)
        .collect();
    assert_eq!(
        public_items
            .iter()
            .map(|i| i.url.clone())
            .collect::<std::collections::BTreeSet<_>>(),
        listed.keys().cloned().collect()
    );
    assert!(
        listed.contains_key(&format!(
            "https://public.{ZONE}/site/%E5%B9%B4%E6%8A%A5%202026.txt"
        )),
        "{listed:?}"
    );
    for item in &public_items {
        let e = &listed[&item.url];
        assert_eq!(
            item.expect.available,
            e["link_ok"] != json!(false),
            "{item:?}"
        );
        if item.expect.available {
            assert_eq!(item.expect.size, e["size"].as_u64(), "{item:?}");
        }
    }
    #[cfg(unix)]
    {
        assert_eq!(
            by_url[format!("https://public.{ZONE}/book").as_str()]
                .expect
                .size,
            Some(14)
        );
        assert!(
            !by_url[format!("https://public.{ZONE}/escape").as_str()]
                .expect
                .available
        );
    }

    // `/ndn/`: the public root, with its content size.
    let ndn = by_url[format!("https://{ZONE}/ndn/{}", root_id.to_string()).as_str()];
    assert_eq!(ndn.expect.size, Some(bytes.len() as u64));
    assert_eq!(
        items
            .iter()
            .filter(|i| i.category == ChecklistCategory::Ndn)
            .count(),
        1
    );

    // The running server answers every usable share and `/ndn/` address as listed.
    for item in items
        .iter()
        .filter(|i| i.expect.available && i.category != ChecklistCategory::Public)
    {
        request(&http, &base, item).await;
    }
}
