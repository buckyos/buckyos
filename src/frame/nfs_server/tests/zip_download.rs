//! ZIP downloads over real HTTP: what is packed, what is reported as left out, who may fetch it,
//! and that nothing stays on disk after a cancel, a failure or a restart.

use buckyos_api::*;
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use nfs_server::config::{AuthMode, ExportRoot, ServerConfig};
use nfs_server::state::{AppState, SharedState};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const PRIVATE: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PUBLIC: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

fn token(user: &str) -> String {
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
    bind_token_principal_kind(&mut token, TokenPrincipalKind::User);
    bind_token_target(&mut token, &AuthTarget::system(SystemServiceId::parse(CONTROL_PANEL_SERVICE_NAME).unwrap()), TokenUse::Session).unwrap();
    token.generate_jwt(None, &EncodingKey::from_ed_pem(PRIVATE.as_bytes()).unwrap()).unwrap()
}

struct Server {
    base: String,
    home: PathBuf,
    state: SharedState,
    config: ServerConfig,
    _tmp: tempfile::TempDir,
}

async fn start(tune: impl FnOnce(&mut ServerConfig)) -> Server {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join("alice")).unwrap();
    std::fs::create_dir_all(home.join("bob")).unwrap();
    let mut config = ServerConfig::new(tmp.path().join("fsdb"), vec![ExportRoot { id: "home".into(), path: home.clone() }]);
    config.auth = AuthMode::TestKey { public_key: PUBLIC.into(), zone_owner: "owner".into() };
    tune(&mut config);
    let state = AppState::new(config.clone()).unwrap();
    let app = nfs_server::server::build_router(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { base, home, state, config, _tmp: tmp }
}

impl Server {
    async fn client(&self, user: &str) -> Client {
        let mut c = Client { base: self.base.clone(), http: reqwest::Client::new(), token: token(user), session: String::new(), hello: Value::Null };
        c.hello = c.post("hello", json!({"args": {"versions": ["nfsp/0"]}})).await["result"].clone();
        c.session = c.hello["session"].as_str().unwrap().to_string();
        c
    }

    fn temp_files(&self) -> usize {
        std::fs::read_dir(self.config.zip_dir()).unwrap().count()
    }
}

struct Client {
    base: String,
    http: reqwest::Client,
    token: String,
    session: String,
    hello: Value,
}

impl Client {
    async fn post(&self, method: &str, body: Value) -> Value {
        self.http.post(format!("{}/nfs/v1/{}", self.base, method)).bearer_auth(&self.token).json(&body).send().await.unwrap().json().await.unwrap()
    }

    async fn call(&self, method: &str, args: Value) -> Value {
        self.post(method, json!({"session": self.session, "args": args})).await
    }

    async fn begin(&self, paths: &[&str], name: &str) -> String {
        let items: Vec<Value> = paths.iter().map(|p| json!({"at": {"path": p}})).collect();
        let v = self.call("zip_start", json!({"items": items, "name": name, "utc_offset_minutes": 480})).await;
        assert_eq!(v["ok"], true, "{v}");
        v["result"]["id"].as_str().unwrap().to_string()
    }

    async fn settled(&self, id: &str) -> Value {
        for _ in 0..600 {
            let v = self.call("zip_status", json!({"id": id})).await;
            assert_eq!(v["ok"], true, "{v}");
            if matches!(v["result"]["state"].as_str(), Some("ready" | "failed")) {
                return v["result"].clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the ZIP never settled");
    }

    async fn pack(&self, paths: &[&str], name: &str) -> Value {
        self.settled(&self.begin(paths, name).await).await
    }

    fn get(&self, id: &str) -> reqwest::RequestBuilder {
        self.http.get(format!("{}/nfs/v1/zip/{}/x.zip", self.base, id)).bearer_auth(&self.token)
    }

    async fn unpack(&self, task: &Value) -> BTreeMap<String, (Option<String>, i64)> {
        let bytes = self.get(task["id"].as_str().unwrap()).send().await.unwrap().bytes().await.unwrap();
        assert_eq!(bytes.len() as u64, task["size"].as_u64().unwrap());
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut f = zip.by_index(i).unwrap();
                let time = f
                    .extra_data_fields()
                    .find_map(|x| match x {
                        zip::extra_fields::ExtraField::ExtendedTimestamp(t) => t.mod_time().map(i64::from),
                        _ => None,
                    })
                    .unwrap();
                let hash = (!f.is_dir()).then(|| {
                    let mut data = Vec::new();
                    f.read_to_end(&mut data).unwrap();
                    hex::encode(Sha256::digest(&data))
                });
                (f.name().to_string(), (hash, time))
            })
            .collect()
    }
}

fn put(path: &Path, content: &[u8], mtime: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(mtime)).unwrap();
}

fn hash(content: &[u8]) -> Option<String> {
    Some(hex::encode(Sha256::digest(content)))
}

fn omitted(task: &Value) -> BTreeMap<String, String> {
    let of = |v: &Value, k: &str| v[k].as_str().unwrap().to_string();
    task["omitted"].as_array().unwrap().iter().map(|o| (of(o, "path"), of(o, "reason"))).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_and_files_arrive_unchanged() {
    let s = start(|_| {}).await;
    let alice = s.home.join("alice");
    let big: Vec<u8> = (0..33 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    put(&alice.join("照片/2026/海边.jpg"), b"jpeg", 1_700_000_001);
    put(&alice.join("照片/大文件.bin"), &big, 1_700_000_002);
    std::fs::create_dir_all(alice.join("照片/空目录")).unwrap();
    put(&alice.join("docs/a/b/c.txt"), &b"text ".repeat(5000), 1_700_000_003);
    put(&alice.join("docs/empty.txt"), b"", 1_700_000_004);
    put(&alice.join("readme.md"), b"# hi", 1_700_000_005);

    let c = s.client("alice").await;
    assert_eq!(c.hello["zip"], json!({"max_bytes": 2147483648u64, "max_items": 10000}));
    let task = c.pack(&["/home/alice/照片", "/home/alice/docs", "/home/alice/readme.md"], "alice").await;
    assert_eq!(task["state"], "ready", "{task}");
    assert_eq!((&task["name"], &task["items"], &task["omitted_count"]), (&json!("alice.zip"), &json!(11), &json!(0)));
    let got = c.unpack(&task).await;
    let names: Vec<&str> = got.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["docs/", "docs/a/", "docs/a/b/", "docs/a/b/c.txt", "docs/empty.txt", "readme.md", "照片/", "照片/2026/", "照片/2026/海边.jpg", "照片/大文件.bin", "照片/空目录/"]
    );
    assert_eq!(got["照片/2026/海边.jpg"], (hash(b"jpeg"), 1_700_000_001));
    assert_eq!(got["照片/大文件.bin"], (hash(&big), 1_700_000_002));
    assert_eq!(got["docs/a/b/c.txt"], (hash(&b"text ".repeat(5000)), 1_700_000_003));
    assert_eq!(got["docs/empty.txt"], (hash(b""), 1_700_000_004));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_resumes_and_is_an_attachment() {
    let s = start(|_| {}).await;
    put(&s.home.join("alice/旅行/a.txt"), b"hello", 1_700_000_000);
    let c = s.client("alice").await;
    let task = c.pack(&["/home/alice/旅行"], "旅行").await;
    let id = task["id"].as_str().unwrap();
    assert_eq!(task["url"], format!("/nfs/v1/zip/{id}/%E6%97%85%E8%A1%8C.zip"));
    let whole = c.get(id).send().await.unwrap();
    let disposition = whole.headers()["content-disposition"].to_str().unwrap().to_string();
    assert!(disposition.starts_with("attachment") && disposition.contains("%E6%97%85%E8%A1%8C.zip"), "{disposition}");
    assert_eq!(whole.headers()["content-type"], "application/zip");
    let whole = whole.bytes().await.unwrap();
    let rest = c.get(id).header("range", "bytes=10-").send().await.unwrap();
    assert_eq!(rest.status(), 206);
    assert_eq!(rest.bytes().await.unwrap(), whole[10..]);
    assert_eq!(c.get(id).header("range", format!("bytes={}-", whole.len())).send().await.unwrap().status(), 416);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_packed_is_listed() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    let s = start(|_| {}).await;
    let dir = s.home.join("alice/mix");
    put(&dir.join("real.txt"), b"real", 1_700_000_000);
    put(&s.home.join("alice/other.txt"), b"other", 1_700_000_009);
    put(&s.home.join("bob/secret.txt"), b"secret", 1_700_000_000);
    symlink("../other.txt", dir.join("to-file")).unwrap();
    symlink("..", dir.join("to-parent")).unwrap();
    symlink("loop", dir.join("loop")).unwrap();
    symlink("nowhere", dir.join("broken")).unwrap();
    symlink(s.home.join("bob/secret.txt"), dir.join("to-secret")).unwrap();
    std::fs::write(dir.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt")), b"x").unwrap();
    std::fs::write(dir.join("back\\slash"), b"x").unwrap();
    assert!(std::process::Command::new("mkfifo").arg(dir.join("pipe")).status().unwrap().success());
    symlink("pipe", dir.join("to-pipe")).unwrap();

    let c = s.client("alice").await;
    let task = c.pack(&["/home/alice/mix"], "mix").await;
    assert_eq!(task["state"], "ready", "{task}");
    let want: BTreeMap<String, String> = [
        ("mix/to-parent", "directory_link"),
        ("mix/loop", "broken_link"),
        ("mix/broken", "broken_link"),
        ("mix/to-secret", "denied"),
        ("mix/bad\u{fffd}.txt", "name"),
        ("mix/back\\slash", "name"),
        ("mix/pipe", "special"),
        ("mix/to-pipe", "special"),
    ]
    .map(|(p, r)| (p.to_string(), r.to_string()))
    .into();
    assert_eq!(omitted(&task), want);
    let got = c.unpack(&task).await;
    assert_eq!(got.keys().map(String::as_str).collect::<Vec<_>>(), ["mix/", "mix/real.txt", "mix/to-file"]);
    assert_eq!(got["mix/to-file"], (hash(b"other"), 1_700_000_009));

    let listing = c.post("list", json!({"session": c.session, "at": {"path": "/home/alice/mix"}})).await;
    let named: BTreeMap<String, String> =
        listing["result"]["omitted"].as_array().unwrap().iter().map(|o| (o["name"].as_str().unwrap().into(), o["reason"].as_str().unwrap().into())).collect();
    assert_eq!(named, [("bad\u{fffd}.txt", "name"), ("back\\slash", "name")].map(|(a, b)| (a.to_string(), b.to_string())).into());

    let task = c.pack(&["/home/alice/mix/broken", "/home/alice/gone"], "none").await;
    assert_eq!((&task["state"], &task["error"]["reason"]), (&json!("failed"), &json!("zip_empty")));
    assert_eq!(omitted(&task).len(), 2);
    assert_eq!(s.temp_files(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn same_names_do_not_overwrite_each_other() {
    let s = start(|_| {}).await;
    put(&s.home.join("alice/x/note.txt"), b"one", 1_700_000_000);
    put(&s.home.join("alice/y/note.txt"), b"two", 1_700_000_000);
    let c = s.client("alice").await;
    let task = c.pack(&["/home/alice/x/note.txt", "/home/alice/y/note.txt"], "search").await;
    let got = c.unpack(&task).await;
    assert_eq!(got["note.txt"].0, hash(b"one"));
    assert_eq!(got["note (2).txt"].0, hash(b"two"));
}

#[tokio::test(flavor = "multi_thread")]
async fn over_the_limits_nothing_is_packed() {
    let s = start(|c| {
        c.zip.max_bytes = 1000;
        c.zip.max_items = 5;
    })
    .await;
    put(&s.home.join("alice/large/a.bin"), &[7; 900], 1_700_000_000);
    put(&s.home.join("alice/large/b.bin"), &[7; 300], 1_700_000_000);
    for i in 0..8 {
        put(&s.home.join(format!("alice/many/{i}")), b"", 1_700_000_000);
    }
    let c = s.client("alice").await;
    let large = c.pack(&["/home/alice/large"], "large").await;
    assert_eq!(large["state"], "failed");
    assert_eq!(large["error"]["code"], "QUOTA_EXCEEDED");
    let error = &large["error"];
    assert_eq!((&error["reason"], &error["bytes"], &error["items"], &error["partial"]), (&json!("zip_too_large"), &json!(1200), &json!(3), &json!(false)));
    let many = c.pack(&["/home/alice/many"], "many").await;
    assert_eq!((&many["error"]["items"], &many["error"]["max_items"]), (&json!(9), &json!(5)));
    assert_eq!(s.temp_files(), 0);
    assert_eq!(c.get(large["id"].as_str().unwrap()).send().await.unwrap().status(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn all_packages_together_are_limited() {
    let s = start(|c| c.zip.max_stored_bytes = 5000).await;
    put(&s.home.join("alice/a.jpg"), &[7; 3000], 1_700_000_000);
    let c = s.client("alice").await;
    assert_eq!(c.pack(&["/home/alice/a.jpg"], "one").await["state"], "ready");
    let second = c.pack(&["/home/alice/a.jpg"], "two").await;
    assert_eq!((&second["state"], &second["error"]["reason"]), (&json!("failed"), &json!("zip_busy")));
    assert_eq!(s.temp_files(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_user_who_started_it_gets_it() {
    let s = start(|_| {}).await;
    put(&s.home.join("alice/a.txt"), b"a", 1_700_000_000);
    put(&s.home.join("bob/b.txt"), b"b", 1_700_000_000);
    let (alice, bob, owner) = (s.client("alice").await, s.client("bob").await, s.client("owner").await);
    let task = alice.pack(&["/home/alice/a.txt"], "a").await;
    let id = task["id"].as_str().unwrap();
    for other in [&bob, &owner] {
        assert_eq!(other.get(id).send().await.unwrap().status(), 404);
        assert_eq!(other.call("zip_status", json!({"id": id})).await["error"]["code"], "NOT_FOUND");
        assert_eq!(other.call("zip_cancel", json!({"id": id})).await["error"]["code"], "NOT_FOUND");
    }
    assert_eq!(reqwest::get(format!("{}/nfs/v1/zip/{}/x.zip", s.base, id)).await.unwrap().status(), 404);
    let cookie = reqwest::Client::new().get(format!("{}/nfs/v1/zip/{}/x.zip", s.base, id)).header("authorization", format!("Bearer {}", token("alice")));
    assert_eq!(cookie.send().await.unwrap().status(), 200);
    let foreign = alice.pack(&["/home/alice/a.txt", "/home/bob/b.txt"], "b").await;
    assert_eq!(omitted(&foreign), [("b.txt".to_string(), "denied".to_string())].into());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_stays_after_a_cancel_an_expiry_or_a_restart() {
    let s = start(|c| c.zip.keep_secs = 1).await;
    let noise: Vec<u8> = (0..60 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect();
    put(&s.home.join("alice/big.bin"), &noise, 1_700_000_000);
    let c = s.client("alice").await;
    let id = c.begin(&["/home/alice/big.bin"], "big").await;
    while c.call("zip_status", json!({"id": id})).await["result"]["state"] != "packing" {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(c.call("zip_cancel", json!({"id": id})).await["ok"], true);
    assert_eq!(c.call("zip_status", json!({"id": id})).await["error"]["code"], "NOT_FOUND");
    for _ in 0..200 {
        if s.temp_files() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(s.temp_files(), 0);

    put(&s.home.join("alice/a.txt"), b"a", 1_700_000_000);
    let task = c.pack(&["/home/alice/a.txt"], "a").await;
    assert_eq!(s.temp_files(), 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    assert_eq!(c.get(task["id"].as_str().unwrap()).send().await.unwrap().status(), 404);
    s.state.zips.sweep();
    assert_eq!(s.temp_files(), 0);

    std::fs::write(s.config.zip_dir().join("left-by-a-crash"), b"half").unwrap();
    AppState::new(s.config.clone()).unwrap();
    assert_eq!(s.temp_files(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_never_a_mix_of_two_versions() {
    let s = start(|_| {}).await;
    let file = s.home.join("alice/live.jpg");
    put(&file, &vec![b'a'; 24 * 1024 * 1024], 1_700_000_000);
    let c = s.client("alice").await;
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (path, stopped) = (file.clone(), stop.clone());
    let writer = std::thread::spawn(move || {
        let mut n = 0u8;
        while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
            n = (n + 1) % 26;
            std::fs::write(&path, vec![b'a' + n; 24 * 1024 * 1024]).unwrap();
        }
    });
    let task = c.pack(&["/home/alice/live.jpg"], "live").await;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    writer.join().unwrap();
    if task["state"] == "failed" {
        assert_eq!((&task["error"]["reason"], &task["error"]["path"]), (&json!("source_changing"), &json!("live.jpg")));
        assert_eq!(s.temp_files(), 0);
    }
    let task = c.pack(&["/home/alice/live.jpg"], "live").await;
    assert_eq!(task["state"], "ready", "{task}");
    assert_eq!(c.unpack(&task).await["live.jpg"].0, hash(&std::fs::read(&file).unwrap()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_changes_once_is_read_again() {
    let s = start(|_| {}).await;
    let file = s.home.join("alice/once.bin");
    let noise: Vec<u8> = (0..40 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect();
    put(&file, &noise, 1_700_000_000);
    put(&s.home.join("alice/z.txt"), b"after", 1_700_000_000);
    let c = s.client("alice").await;
    let id = c.begin(&["/home/alice/once.bin", "/home/alice/z.txt"], "once").await;
    loop {
        let v = c.call("zip_status", json!({"id": id})).await;
        if v["result"]["packed_bytes"].as_u64().unwrap_or(0) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    put(&file, b"short now", 1_700_000_100);
    let task = c.settled(&id).await;
    assert_eq!(task["state"], "ready", "{task}");
    let got = c.unpack(&task).await;
    assert_eq!(got["once.bin"], (hash(b"short now"), 1_700_000_100));
    assert_eq!(got["z.txt"].0, hash(b"after"));
    assert!(task["size"].as_u64().unwrap() < 4096, "{task}");
}
