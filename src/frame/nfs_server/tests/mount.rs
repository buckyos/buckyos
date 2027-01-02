//! Mounts: a folder of the Zone that is a link to a `file://` directory of this
//! node or an `smb://` share (product/bucky_file/nfs_server.md §15). These tests
//! use `file://` targets, which need no privilege; tokens are signed as in tests/host.rs.

#![cfg(unix)]

use buckyos_api::*;
use jsonwebtoken::EncodingKey;
use kRPC::{RPCSessionToken, RPCSessionTokenType};
use nfs_server::config::{AuthMode, ExportRoot, NamedStoreSource, ServerConfig};
use nfs_server::state::{AppState, SharedState};
use serde_json::{json, Value};
use std::path::PathBuf;

const PRIVATE: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr\n-----END PRIVATE KEY-----";
const PUBLIC: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

static RBAC: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

async fn init_rbac() {
    RBAC.get_or_init(|| async {
        let groups = "g, owner, admin\ng, alice, users\ng, system:control-panel, system\n";
        let policy = overlap_rbac_policy(DEFAULT_RBAC_POLICY, groups);
        rbac::create_enforcer(DEFAULT_RBAC_MODEL.trim(), policy.trim()).await.unwrap();
    })
    .await;
}

fn token(user: &str, sudo: bool) -> String {
    let mut token = RPCSessionToken {
        token_type: RPCSessionTokenType::JWT,
        token: None,
        aud: sudo.then(|| "nfs-server".to_string()),
        exp: Some(buckyos_kit::buckyos_get_unix_timestamp() + 1800),
        iss: Some(VERIFY_HUB_UNIQUE_ID.into()),
        jti: None,
        sub: Some(user.into()),
        appid: None,
        sudo,
        extra: Default::default(),
    };
    bind_token_principal_kind(&mut token, TokenPrincipalKind::User);
    bind_token_target(&mut token, &AuthTarget::system(SystemServiceId::parse(CONTROL_PANEL_SERVICE_NAME).unwrap()), TokenUse::Session).unwrap();
    token.generate_jwt(None, &EncodingKey::from_ed_pem(PRIVATE.as_bytes()).unwrap()).unwrap()
}

struct Server {
    base: String,
    state: SharedState,
    /// A directory of "this device", outside the Zone's exports.
    disk: PathBuf,
    home: PathBuf,
    _tmp: tempfile::TempDir,
}

async fn start() -> Server {
    init_rbac().await;
    let tmp = tempfile::tempdir().unwrap();
    let disk = tmp.path().join("disk");
    let home = tmp.path().join("exports/home");
    std::fs::create_dir_all(disk.join("photos/2024")).unwrap();
    std::fs::write(disk.join("photos/2024/a.jpg"), b"jpeg bytes").unwrap();
    std::fs::write(disk.join("photos/readme.txt"), b"from the disk").unwrap();
    std::fs::create_dir_all(home.join("owner")).unwrap();
    std::fs::create_dir_all(home.join("alice/docs")).unwrap();
    let mut config = ServerConfig::new(tmp.path().join("fsdb"), vec![ExportRoot { id: "home".into(), path: home.clone() }]);
    config.auth = AuthMode::TestKey { public_key: PUBLIC.into(), zone_owner: "owner".into() };
    config.named_store = NamedStoreSource::Dir(tmp.path().join("store"));
    let state = AppState::new(config).unwrap();
    let app = nfs_server::server::build_router(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { base, state, disk, home, _tmp: tmp }
}

struct Client {
    base: String,
    http: reqwest::Client,
    token: String,
    session: String,
    hello: Value,
    seq: std::sync::atomic::AtomicU64,
}

impl Server {
    async fn client(&self, user: &str, sudo: bool) -> Client {
        let mut c = Client { base: self.base.clone(), http: reqwest::Client::new(), token: token(user, sudo), session: String::new(), hello: Value::Null, seq: 1.into() };
        let hello = c.post("hello", json!({"args": {"versions": ["nfsp/0"]}})).await;
        assert_eq!(hello["ok"], true, "{}", hello);
        c.session = hello["result"]["session"].as_str().unwrap().to_string();
        c.hello = hello["result"].clone();
        c
    }

    fn photos(&self) -> String {
        format!("file://{}", self.disk.join("photos").display())
    }
}

impl Client {
    async fn post(&self, method: &str, body: Value) -> Value {
        self.http.post(format!("{}/nfs/v1/{}", self.base, method)).bearer_auth(&self.token).json(&body).send().await.unwrap().json().await.unwrap()
    }

    async fn call(&self, method: &str, mut body: Value) -> Value {
        body["session"] = json!(self.session);
        if matches!(method, "mkdir" | "move" | "delete" | "open_write" | "commit_file" | "set_acl" | "bind_ref") {
            body["seq"] = json!(self.seq.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
        }
        self.post(method, body).await
    }

    async fn ok(&self, method: &str, body: Value) -> Value {
        let v = self.call(method, body).await;
        assert_eq!(v["ok"], true, "{}: {}", method, v);
        v["result"].clone()
    }

    async fn err(&self, method: &str, body: Value) -> Value {
        let v = self.call(method, body).await;
        assert_eq!(v["ok"], false, "{} unexpectedly ok: {}", method, v);
        v["error"].clone()
    }

    async fn add(&self, parent: &str, name: &str, target: &str) -> Value {
        self.call("mount.add", json!({"args": {"parent": {"path": parent}, "name": name, "target": target}})).await
    }

    async fn list(&self, path: &str) -> Value {
        self.ok("list", json!({"at": {"path": path}, "want": ["base", "access"]})).await
    }

    async fn mounts(&self) -> Vec<Value> {
        self.ok("mount.list", json!({})).await["mounts"].as_array().unwrap().clone()
    }
}

fn entry<'a>(listing: &'a Value, name: &str) -> &'a Value {
    listing["entries"].as_array().unwrap().iter().find(|e| e["name"] == name).unwrap_or_else(|| panic!("no {name} in {listing}"))
}

fn names(listing: &Value) -> Vec<String> {
    listing["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect()
}

fn flags(target: &Value) -> Vec<String> {
    target["attrs"]["flags"].as_array().map(|f| f.iter().map(|v| v.as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

#[tokio::test]
async fn hello_advertises_mounts_and_a_sudo_session_without_the_host_realm() {
    let s = start().await;
    let owner = s.client("owner", false).await;
    assert!(owner.hello["features"].as_array().unwrap().iter().any(|f| f == "mount"));
    assert!(owner.hello.get("sudo_exp").is_none());
    assert!(!owner.hello["realms"].as_array().unwrap().iter().any(|r| r["id"] == "host"));
    let schemes = owner.ok("mount.list", json!({})).await["schemes"].clone();
    assert_eq!(schemes["file"], json!({"available": true, "sudo": true}));

    let sudo = s.client("owner", true).await;
    assert!(sudo.hello["sudo_exp"].as_u64().is_some());
    assert!(!sudo.hello["realms"].as_array().unwrap().iter().any(|r| r["id"] == "host"));
    assert_eq!(sudo.ok("mount.list", json!({})).await["schemes"]["file"], json!({"available": true}));
    // The grant opens no host realm that is not configured.
    assert_eq!(sudo.err("list", json!({"at": {"realm": "host", "path": "/"}})).await["code"], "NOT_FOUND");

    let alice = s.client("alice", false).await;
    assert_eq!(alice.ok("mount.list", json!({})).await["schemes"]["file"], json!({"available": false, "reason": "mount_owner_only"}));
}

#[tokio::test]
async fn a_device_folder_needs_the_owner_and_sudo() {
    let s = start().await;
    let target = s.photos();
    let owner = s.client("owner", false).await;
    assert_eq!(owner.add("/home/owner", "photo", &target).await["error"]["code"], "SUDO_REQUIRED");
    assert_eq!(owner.err("mount.browse", json!({"args": {"target": "file:///"}})).await["code"], "SUDO_REQUIRED");

    let alice = s.client("alice", false).await;
    let denied = alice.add("/home/alice", "photo", &target).await["error"].clone();
    assert_eq!((denied["code"].as_str(), denied["reason"].as_str()), (Some("PERMISSION_DENIED"), Some("mount_owner_only")));
    assert_eq!(alice.err("mount.browse", json!({"args": {"target": target}})).await["reason"], "mount_owner_only");
    // Nobody adds a mount where they cannot write.
    assert_eq!(alice.add("/home/owner", "photo", "smb://nas/photo").await["error"]["code"], "PERMISSION_DENIED");
    assert!(std::fs::symlink_metadata(s.home.join("owner/photo")).is_err() && std::fs::symlink_metadata(s.home.join("alice/photo")).is_err());
    assert!(s.state.mounts.is_empty());
}

#[tokio::test]
async fn a_mount_is_a_folder_of_the_zone() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    let added = owner.add("/home/owner", "photo", &s.photos()).await;
    assert_eq!(added["ok"], true, "{}", added);
    let mount = &added["result"]["mount"];
    assert_eq!(mount["path"], "cyfs:///home/owner/photo");
    assert_eq!(mount["target"], s.photos());
    assert_eq!((mount["scheme"].as_str(), mount["state"].as_str()), (Some("file"), Some("online")));
    // In the file system it is a symbolic link, nothing else.
    assert_eq!(std::fs::read_link(s.home.join("owner/photo")).unwrap(), s.disk.join("photos"));

    let listing = owner.list("/home/owner").await;
    let photo = entry(&listing, "photo");
    assert_eq!(photo["target"]["kind"], "dir");
    assert_eq!(flags(&photo["target"]), vec!["mount"]);
    assert_eq!(photo["target"]["attrs"]["mount"]["target"], s.photos());
    assert_eq!(photo["target"]["attrs"]["mount"]["id"], mount["id"]);
    assert!(photo["target"]["attrs"]["mount"].get("password").is_none());

    let inside = owner.list("/home/owner/photo").await;
    assert_eq!(names(&inside), vec!["2024", "readme.txt"]);
    assert_eq!(inside["container"]["capabilities"]["accepts_content"], true);
    assert_eq!(names(&owner.list("/home/owner/photo/2024").await), vec!["a.jpg"]);
    let stat = owner.ok("stat", json!({"at": {"path": "/home/owner/photo"}, "want": ["base"]})).await;
    assert_eq!(stat["kind"], "dir");
    assert_eq!(stat["attrs"]["mount"]["target"], s.photos());
    // A folder inside is an ordinary folder.
    assert!(flags(&entry(&inside, "2024")["target"]).is_empty());

    // Reading a file through the mount.
    let read = entry(&inside, "readme.txt")["target"]["attrs"]["access_urls"].as_array().unwrap().iter().find(|u| u["kind"] == "read").unwrap()["url"].as_str().unwrap().to_string();
    let body = owner.http.get(format!("{}{}", s.base, read)).bearer_auth(&owner.token).send().await.unwrap();
    assert_eq!(body.text().await.unwrap(), "from the disk");

    // Writing through it lands on the device.
    owner.ok("mkdir", json!({"at": {"path": "/home/owner/photo/2025/trip"}})).await;
    assert!(s.disk.join("photos/2025/trip").is_dir());
    owner.ok("mkdir", json!({"at": {"path": "/home/owner/photo"}, "args": {"name": "album"}})).await;
    assert!(s.disk.join("photos/album").is_dir());

    assert_eq!(owner.mounts().await.len(), 1);
    // The record survives a restart of the service.
    let reloaded = nfs_server::mount::MountMgr::load(&s.state.db, PathBuf::from("/nonexistent")).unwrap();
    assert!(reloaded.contains("home", "owner/photo"));
}

#[tokio::test]
async fn content_under_a_mount_is_read_again_before_it_is_reused() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    assert_eq!(owner.add("/home/owner", "photo", &s.photos()).await["ok"], true);
    let at = json!({"path": "/home/owner/photo"});
    let parent = owner.ok("resolve", json!({"at": at})).await["ref"].clone();
    let ow = owner.ok("open_write", json!({"args": {"parent_ref": parent, "name": "b.txt", "size": 3}})).await;
    let url = format!("{}{}", s.base, ow["upload_url"].as_str().unwrap());
    owner.http.patch(url).bearer_auth(&owner.token).header("Upload-Offset", 0).body("one").send().await.unwrap();
    let committed = owner.ok("commit_file", json!({"at": at, "args": {"name": "b.txt", "fb_handle": ow["fb_handle"], "lease_id": ow["lease"]["lease_id"]}})).await;
    let hash = committed["obj"]["sha256"].clone();
    let probe = json!({"args": {"digests": [{"hash": hash, "size": 3}]}});
    assert_eq!(owner.ok("probe", probe.clone()).await["missing"], json!([]));

    // Another system wrote other bytes and the time it reports did not move.
    let path = s.disk.join("photos/b.txt");
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, "two").unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_times(std::fs::FileTimes::new().set_modified(modified)).unwrap();
    assert_eq!(owner.err("commit_file", json!({"at": {"path": "/home/owner"}, "args": {"name": "copy.txt", "hash": hash}})).await["code"], "NEED_PULL");
    assert_eq!(owner.ok("probe", probe).await["missing"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn targets_and_names_are_checked() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    let reason = |v: &Value| v["error"]["reason"].as_str().unwrap_or("").to_string();
    assert_eq!(reason(&owner.add("/home/owner", "zone", &format!("file://{}", s.home.join("alice").display())).await), "mount_inside_zone");
    assert_eq!(reason(&owner.add("/home/owner", "all", &format!("file://{}", s._tmp.path().display())).await), "mount_inside_zone");
    assert_eq!(reason(&owner.add("/home/owner", "gone", &format!("file://{}/missing", s.disk.display())).await), "mount_target");
    assert_eq!(reason(&owner.add("/home/owner", "file", &format!("file://{}/photos/readme.txt", s.disk.display())).await), "mount_target");
    let rejected = owner.add("/home/owner", "x", "ftp://user:p%40ssword@host/x").await;
    assert_eq!(reason(&rejected), "mount_scheme");
    assert!(!rejected.to_string().contains("p%40ssword"));
    let malformed = owner.err("mount.add", json!({"args": {"name": "x", "target": "smb://nas/photos", "password": 546789}})).await;
    assert_eq!(malformed["code"], "INVALID_ARGUMENT");
    assert!(!malformed.to_string().contains("546789"));
    assert_eq!(reason(&owner.add("/home/owner", "x", "smb://nas").await), "mount_target");
    assert_eq!(owner.add("/home/owner", "a/b", &s.photos()).await["error"]["code"], "INVALID_ARGUMENT");
    assert_eq!(owner.add("/home/owner", "con", &s.photos()).await["error"]["reason"], "unportable_name");
    assert_eq!(reason(&owner.call("mount.add", json!({"args": {"parent": {"path": "/"}, "name": "x", "target": s.photos()}})).await), "mount_parent");

    assert_eq!(owner.add("/home/owner", "photo", &s.photos()).await["ok"], true);
    assert_eq!(reason(&owner.add("/home/owner", "photo", &s.photos()).await), "mount_name");
    std::fs::create_dir(s.home.join("owner/docs")).unwrap();
    assert_eq!(reason(&owner.add("/home/owner", "docs", &s.photos()).await), "mount_name");
    // A mount is not added inside what another mount shows.
    assert_eq!(reason(&owner.add("/home/owner/photo/2024", "again", &s.photos()).await), "mount_nested");
    assert_eq!(reason(&owner.add("/home/owner/photo", "again", &s.photos()).await), "mount_nested");
    assert_eq!(owner.mounts().await.len(), 1);
    assert!(std::fs::symlink_metadata(s.disk.join("photos/again")).is_err());
}

#[tokio::test]
async fn other_users_reach_a_mount_by_the_path_permissions() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    assert_eq!(owner.add("/home/alice", "ext", &s.photos()).await["ok"], true);
    // A link nobody registered stays closed to them, as before.
    std::os::unix::fs::symlink(s.disk.join("photos"), s.home.join("alice/raw")).unwrap();

    let alice = s.client("alice", false).await;
    let listing = alice.list("/home/alice").await;
    assert_eq!(entry(&listing, "ext")["target"]["kind"], "dir");
    assert_eq!(entry(&listing, "raw")["target"]["kind"], "symlink");
    assert_eq!(names(&alice.list("/home/alice/ext/2024").await), vec!["a.jpg"]);
    assert_eq!(alice.err("list", json!({"at": {"path": "/home/alice/raw/2024"}})).await["reason"], "symlink");
    // She sees the mount in the list, and may remove it from her own folder.
    let mounts = alice.mounts().await;
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0]["path"], "cyfs:///home/alice/ext");

    // A mount in someone else's folder is none of her business.
    assert_eq!(owner.add("/home/owner", "mine", &s.photos()).await["ok"], true);
    assert_eq!(alice.mounts().await.len(), 1);
    let hidden = owner.mounts().await.iter().find(|m| m["path"] == "cyfs:///home/owner/mine").unwrap()["id"].clone();
    assert_eq!(alice.err("mount.remove", json!({"args": {"id": hidden}})).await["code"], "NOT_FOUND");

    alice.ok("mount.remove", json!({"args": {"id": mounts[0]["id"]}})).await;
    assert!(std::fs::symlink_metadata(s.home.join("alice/ext")).is_err());
    assert!(s.disk.join("photos/2024/a.jpg").is_file());
    assert_eq!(owner.mounts().await.len(), 1);
}

#[tokio::test]
async fn deleting_a_mount_never_touches_the_target() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    assert_eq!(owner.add("/home/owner", "photo", &s.photos()).await["ok"], true);
    std::fs::create_dir_all(s.home.join("owner/box/inner")).unwrap();
    assert_eq!(owner.add("/home/owner/box/inner", "nested", &s.photos()).await["ok"], true);
    assert_eq!(owner.mounts().await.len(), 2);

    // Delete (recursive, as the UI sends it for folders) on the mount itself only disconnects it.
    let gone = owner.ok("delete", json!({"at": {"path": "/home/owner"}, "args": {"name": "photo", "recursive": true}})).await;
    assert!(gone["unmounted"].is_string());
    assert!(std::fs::symlink_metadata(s.home.join("owner/photo")).is_err());
    assert!(s.disk.join("photos/2024/a.jpg").is_file());
    assert_eq!(names(&owner.list("/home/owner").await), vec!["box"]);

    // Deleting a folder around a mount drops the mount with it.
    owner.ok("delete", json!({"at": {"path": "/home/owner"}, "args": {"name": "box", "recursive": true}})).await;
    assert!(s.disk.join("photos/2024/a.jpg").is_file() && s.disk.join("photos/readme.txt").is_file());
    assert!(owner.mounts().await.is_empty());
    assert!(s.state.mounts.is_empty());

    // Inside a mount, delete is a real delete on the device.
    assert_eq!(owner.add("/home/owner", "photo", &s.photos()).await["ok"], true);
    owner.ok("delete", json!({"at": {"path": "/home/owner/photo"}, "args": {"name": "readme.txt"}})).await;
    assert!(!s.disk.join("photos/readme.txt").exists());
}

#[tokio::test]
async fn a_mount_follows_renames_and_moves() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    assert_eq!(owner.add("/home/owner", "photo", &s.photos()).await["ok"], true);
    std::fs::create_dir_all(s.home.join("owner/archive")).unwrap();
    let parent = owner.ok("stat", json!({"at": {"path": "/home/owner"}})).await["ref"].clone();
    let archive = owner.ok("stat", json!({"at": {"path": "/home/owner/archive"}})).await["ref"].clone();
    owner.ok("move", json!({"args": {"from": {"parent_ref": parent, "name": "photo"}, "to": {"parent_ref": parent, "name": "pictures"}}})).await;
    assert!(s.state.mounts.contains("home", "owner/pictures") && !s.state.mounts.contains("home", "owner/photo"));
    assert_eq!(flags(&entry(&owner.list("/home/owner").await, "pictures")["target"]), vec!["mount"]);

    owner.ok("move", json!({"args": {"from": {"parent_ref": parent, "name": "pictures"}, "to": {"parent_ref": archive, "name": "pictures"}}})).await;
    assert_eq!(names(&owner.list("/home/owner/archive/pictures").await), vec!["2024", "readme.txt"]);
    // The folder around it moves with the record.
    owner.ok("move", json!({"args": {"from": {"parent_ref": parent, "name": "archive"}, "to": {"parent_ref": parent, "name": "old"}}})).await;
    assert_eq!(owner.mounts().await[0]["path"], "cyfs:///home/owner/old/pictures");
    assert_eq!(names(&owner.list("/home/owner/old/pictures/2024").await), vec!["a.jpg"]);

    // A second mount cannot be moved into the first.
    assert_eq!(owner.add("/home/owner", "second", &s.photos()).await["ok"], true);
    let inside = owner.ok("stat", json!({"at": {"path": "/home/owner/old/pictures/2024"}})).await["ref"].clone();
    let refused = owner.err("move", json!({"args": {"from": {"parent_ref": parent, "name": "second"}, "to": {"parent_ref": inside, "name": "second"}}})).await;
    assert_eq!(refused["reason"], "mount_nested");
}

#[tokio::test]
async fn a_target_that_went_away_shows_as_offline() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    assert_eq!(owner.add("/home/owner", "photo", &s.photos()).await["ok"], true);
    let root_ref = owner.ok("stat", json!({"at": {"path": "/home/owner/photo"}})).await["ref"].clone();
    let dir_ref = owner.ok("stat", json!({"at": {"path": "/home/owner/photo/2024"}})).await["ref"].clone();
    // A reference elsewhere to a file inside the mount.
    let file_ref = owner.ok("stat", json!({"at": {"path": "/home/owner/photo/readme.txt"}})).await["ref"].clone();
    let home_ref = owner.ok("stat", json!({"at": {"path": "/home/owner"}})).await["ref"].clone();
    owner.ok("bind_ref", json!({"args": {"parent_ref": home_ref, "name": "readme", "target_ref": file_ref}})).await;
    let anchored = entry(&owner.list("/home/owner").await, "readme")["target"]["ref"].clone();
    std::fs::rename(s.disk.join("photos"), s.disk.join("elsewhere")).unwrap();

    let photo = entry(&owner.list("/home/owner").await, "photo").clone();
    assert_eq!(photo["target"]["kind"], "symlink");
    assert_eq!(flags(&photo["target"]), vec!["mount", "offline"]);
    assert_eq!(owner.mounts().await[0]["state"], "offline");
    let info = owner.ok("stat", json!({"at": {"path": "/home/owner/photo"}, "want": ["base"]})).await;
    assert_eq!((&info["flags"], &info["attrs"]["mount"]["state"]), (&json!(["mount", "offline"]), &json!("offline")));
    let offline = owner.err("list", json!({"at": {"path": "/home/owner/photo"}})).await;
    assert_eq!((offline["code"].as_str(), offline["reason"].as_str()), (Some("UNAVAILABLE"), Some("mount_offline")));
    // The same for what is inside, however it is named: out of reach is not deleted.
    for (method, at) in [
        ("stat", json!({"path": "/home/owner/photo/readme.txt"})),
        ("list", json!({"path": "/home/owner/photo/2024"})),
        ("list", json!({"ref": root_ref})),
        ("list", json!({"ref": dir_ref})),
        ("stat", json!({"ref": anchored})),
    ] {
        assert_eq!(owner.err(method, json!({"at": at})).await["reason"], "mount_offline", "{method} {at}");
    }
    assert_eq!(owner.err("mkdir", json!({"at": {"path": "/home/owner/photo"}, "args": {"name": "new"}})).await["reason"], "mount_offline");
    assert_eq!(owner.err("mkdir", json!({"at": {"path": "/home/owner/photo/new"}})).await["reason"], "mount_offline");
    let members = owner.list("/home/owner").await;
    assert_eq!(entry(&members, "readme")["target"]["target_state"], "offline");

    // Back again: nothing to repair, and the refs handed out before still lead there.
    std::fs::rename(s.disk.join("elsewhere"), s.disk.join("photos")).unwrap();
    assert_eq!(owner.mounts().await[0]["state"], "online");
    assert_eq!(names(&owner.list("/home/owner/photo").await), vec!["2024", "readme.txt"]);
    assert_eq!(names(&owner.ok("list", json!({"at": {"ref": root_ref}})).await), vec!["2024", "readme.txt"]);
    assert_eq!(names(&owner.ok("list", json!({"at": {"ref": dir_ref}})).await), vec!["a.jpg"]);
    assert_eq!(owner.ok("stat", json!({"at": {"ref": anchored}, "want": ["base"]})).await["size"], 13);
    assert_eq!(entry(&owner.list("/home/owner").await, "readme")["target"]["kind"], "file");
    // A file that is really missing from a connected mount still is.
    assert_eq!(owner.err("stat", json!({"at": {"path": "/home/owner/photo/nope"}})).await["code"], "NOT_FOUND");

    // A link removed behind the service's back: the next maintenance pass forgets the mount.
    std::fs::remove_file(s.home.join("owner/photo")).unwrap();
    nfs_server::mount::maintain(&s.state).await;
    assert!(owner.mounts().await.is_empty());
}

#[tokio::test]
async fn the_wizard_browses_folders_of_this_device() {
    let s = start().await;
    let owner = s.client("owner", true).await;
    let listed = owner.ok("mount.browse", json!({"args": {"target": format!("file://{}", s.disk.display())}})).await;
    assert_eq!(listed["mountable"], true);
    let entries = listed["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0]["name"].as_str(), entries[0]["kind"].as_str()), (Some("photos"), Some("dir")));
    assert_eq!(entries[0]["url"], s.photos());
    assert_eq!(listed["parent"], format!("file://{}", s._tmp.path().display()));

    // Files are not offered, only folders to mount or to go into.
    let inner = owner.ok("mount.browse", json!({"args": {"target": entries[0]["url"]}})).await;
    assert_eq!(inner["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["2024"]);
    let root = owner.ok("mount.browse", json!({"args": {"target": "file:///"}})).await;
    assert!(root["parent"].is_null());
    assert_eq!(owner.err("mount.browse", json!({"args": {"target": format!("file://{}/nope", s.disk.display())}})).await["code"], "NOT_FOUND");
}

#[tokio::test]
async fn network_shares_need_what_the_system_offers() {
    let s = start().await;
    let alice = s.client("alice", false).await;
    let schemes = alice.ok("mount.list", json!({})).await["schemes"].clone();
    if nfs_server::mount::os::smb_unavailable().is_some() {
        // Not root on Linux: the kernel will not mount for this process.
        assert_eq!(schemes["smb"]["available"], false);
        let refused = alice.add("/home/alice", "nas", "smb://192.0.2.1/photo").await["error"].clone();
        assert_eq!((refused["code"].as_str(), refused["reason"].as_str()), (Some("UNSUPPORTED"), Some("smb_unavailable")));
        assert_eq!(alice.err("mount.browse", json!({"args": {"target": "smb://192.0.2.1"}})).await["reason"], "smb_unavailable");
    } else {
        assert_eq!(schemes["smb"]["available"], true);
    }
    assert!(std::fs::symlink_metadata(s.home.join("alice/nas")).is_err());
    assert!(s.state.mounts.is_empty());
}
