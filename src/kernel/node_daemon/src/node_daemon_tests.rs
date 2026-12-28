use super::*;
use jsonwebtoken::jwk::Jwk;
use named_store::{NamedLocalStore, StoreLayout, StoreTarget};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn a_missing_public_readme_is_restored() {
    let root = tempfile::tempdir().unwrap();
    let publish = root.path().join("data/srv/publish");
    assert!(restore_publish_readme(&publish).unwrap());
    let path = publish.join("readme");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), PUBLISH_README);
    std::fs::write(&path, "the user's own").unwrap();
    assert!(!restore_publish_readme(&publish).unwrap());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "the user's own");
}

const TEST_OWNER_PRIVATE_KEY: &str = r#"-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIJBRONAzbwpIOwm0ugIQNyZJrDXxZF7HoPWAZesMedOr
-----END PRIVATE KEY-----"#;
const TEST_OWNER_PUBLIC_X: &str = "T4Quc1L6Ogu4N2tTKOvneV1yYnBcmhP89B_RsuFsJZ8";

fn create_temp_pkg_env_path(test_name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("node-daemon-{test_name}-{unique}"));
    std::fs::create_dir_all(path.join("pkgs")).unwrap();
    path
}

fn cleanup_temp_pkg_env_path(path: &Path) {
    let _ = std::fs::remove_dir_all(path);
}

struct EmptyNameProvider;

#[async_trait::async_trait]
impl name_client::NsProvider for EmptyNameProvider {
    fn get_id(&self) -> String {
        "empty-test-provider".to_string()
    }

    async fn query(
        &self,
        name: &str,
        _record_type: Option<name_client::RecordType>,
        _from_ip: Option<std::net::IpAddr>,
    ) -> name_lib::NSResult<name_client::NameInfo> {
        Ok(name_client::NameInfo::new(name))
    }

}

async fn ensure_name_client_for_tests() {
    if name_client::GLOBAL_NAME_CLIENT.get().is_none() {
        let client = name_client::NameClient::new(name_client::NameClientConfig {
            enable_cache: true,
            cache_backend: name_client::CacheBackend::Memory,
            ..Default::default()
        });
        let _ = name_client::GLOBAL_NAME_CLIENT.set(client);
        let _ = name_client::IS_NAME_LIB_INITED.set(true);
    }
    let client = name_client::GLOBAL_NAME_CLIENT.get().unwrap();
    client.add_dns_provider(Box::new(EmptyNameProvider)).await;
    client.lock_document(
        DID::new("bns", "alice"),
        DidDocType::Owner,
        test_owner_document(),
        name_client::LockOptions {
            scope: "node-daemon-test".to_string(),
            simulate_history: true,
            ..Default::default()
        },
    );
}

fn same_zone_device_ip_options(target_did: &DID) -> ResolveIpOptions {
    ResolveIpOptions::verified_same_zone_device(VerifiedSameZoneDevice::from_verified_relation(
        target_did.clone(),
        DID::new("bns", "alice"),
        SameZoneEvidenceSource::VerifiedOwnerZoneDeviceRelation,
    ))
}

fn unique_test_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{}-{}", prefix, nanos)
}

fn test_owner_key() -> Jwk {
    serde_json::from_value(json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "x": "Bb325f2ed0XSxrPS5sKQaX7ylY9Jh9rfevXiidKA1zc"
    }))
    .unwrap()
}

fn test_cache_owner_key() -> Jwk {
    serde_json::from_value(json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "x": TEST_OWNER_PUBLIC_X
    }))
    .unwrap()
}

fn test_owner_document() -> EncodedDocument {
    let owner = OwnerDocument::new(
        DID::new("bns", "alice"),
        "alice".to_string(),
        "alice@test".to_string(),
        test_cache_owner_key(),
    );
    owner
        .encode(Some(
            &EncodingKey::from_ed_pem(TEST_OWNER_PRIVATE_KEY.as_bytes()).unwrap(),
        ))
        .unwrap()
}

fn test_zone_with_oods(oods: Vec<OODDescriptionString>) -> ZoneDocument {
    let mut zone_document = ZoneDocument::new(
        DID::new("web", "test-zone"),
        DID::new("bns", "test-owner"),
        test_owner_key(),
    );
    zone_document.oods = oods;
    zone_document
}

#[test]
fn first_ood_ignores_gateway_entries() {
    let zone_document = test_zone_with_oods(vec![
        OODDescriptionString::new("gate1".to_string(), DeviceNodeType::Gateway, None, None),
        OODDescriptionString::new("ood1".to_string(), DeviceNodeType::OOD, None, None),
        OODDescriptionString::new("ood2".to_string(), DeviceNodeType::OOD, None, None),
    ]);

    assert_eq!(first_ood_name(&zone_document), Some("ood1"));
    assert!(is_first_ood(&zone_document, "ood1"));
    assert!(!is_first_ood(&zone_document, "ood2"));
    assert_eq!(
        ood_device_names(&zone_document),
        vec!["ood1".to_string(), "ood2".to_string()]
    );
}

#[test]
fn first_ood_treats_ood_only_as_ood() {
    let zone_document = test_zone_with_oods(vec![
        OODDescriptionString::new("gate1".to_string(), DeviceNodeType::Gateway, None, None),
        OODDescriptionString::new("ood-only".to_string(), DeviceNodeType::OODOnly, None, None),
        OODDescriptionString::new("ood2".to_string(), DeviceNodeType::OOD, None, None),
    ]);

    assert_eq!(first_ood_name(&zone_document), Some("ood-only"));
    assert!(is_first_ood(&zone_document, "ood-only"));
    assert_eq!(
        ood_device_names(&zone_document),
        vec!["ood-only".to_string(), "ood2".to_string()]
    );
}

fn discovered_node_for_cache(peer_did: DID, endpoint_ip: std::net::IpAddr) -> DiscoveredNode {
    let mut device_doc = DeviceDocument::new(
        "ood2",
        "Bb325f2ed0XSxrPS5sKQaX7ylY9Jh9rfevXiidKA1zc".to_string(),
    );
    device_doc.id = peer_did;
    device_doc.zone_did = Some(DID::new("bns", "alice"));
    device_doc.owner = DID::new("bns", "alice");
    let mut device_info = DeviceInfo::from_device_doc(&device_doc);
    device_info.arch.clear();
    device_info.os.clear();
    device_info.update_time = buckyos_get_unix_timestamp();
    device_info.device_doc.ips.push(endpoint_ip);
    device_info.all_ip.push(endpoint_ip);
    let device_doc_jwt = device_doc
        .encode(Some(
            &EncodingKey::from_ed_pem(TEST_OWNER_PRIVATE_KEY.as_bytes()).unwrap(),
        ))
        .unwrap()
        .to_string();

    DiscoveredNode {
        node_id: "ood2".to_string(),
        device_doc,
        device_info,
        device_doc_jwt,
        addr: std::net::SocketAddr::new(endpoint_ip, 2980),
        rtcp_port: 2980,
        last_seen: buckyos_get_unix_timestamp(),
    }
}

fn index_test_pkg(pkg_env_path: &Path, unique_name: &str, version: &str) -> (String, String) {
    let owner = DID::from_str("did:bns:test").unwrap();
    let pkg_name = format!("{}.{}", PackageEnvConfig::get_default_prefix(), unique_name);
    let pkg_meta = PackageMeta::new(pkg_name.as_str(), version, "test", &owner, None);
    let pkg_meta_str = serde_json::to_string(&pkg_meta).unwrap();
    let (meta_obj_id, _) = pkg_meta.gen_obj_id();
    let meta_obj_id_str = meta_obj_id.to_string();
    let meta_db = MetaIndexDb::create_or_open(pkg_env_path.join("pkgs/meta_index.db")).unwrap();
    let package_id = pkg_meta.get_package_id();

    meta_db
        .add_pkg_meta(
            meta_obj_id_str.as_str(),
            pkg_meta_str.as_str(),
            pkg_meta.author.as_str(),
            None,
        )
        .unwrap();
    meta_db
        .set_pkg_version(
            package_id.name.as_str(),
            pkg_meta.author.as_str(),
            pkg_meta.version.as_str(),
            meta_obj_id_str.as_str(),
            pkg_meta.version_tag.as_deref(),
        )
        .unwrap();

    (pkg_name, meta_obj_id_str)
}

fn build_static_web_gateway_info(dir_pkg_id: &str, dir_pkg_objid: &str) -> Value {
    json!({
        "app_info": {
            "portal": {
                "app_id": "portal",
                "dir_pkg_id": dir_pkg_id,
                "dir_pkg_objid": dir_pkg_objid
            }
        }
    })
}

#[test]
fn static_web_directory_package_requires_exact_object_id() {
    let app_info = json!({ "dir_pkg_id": "portal-web#1.0.0" });
    let error = resolve_static_dir_pkg_id(app_info.as_object().unwrap()).unwrap_err();
    assert!(error.to_string().contains("Package Meta ObjectId"));
}

async fn create_test_store_mgr(base_dir: &Path) -> NamedDataMgr {
    let store = NamedLocalStore::get_named_store_by_path(base_dir.join("named_store"))
        .await
        .unwrap();
    let store_id = store.store_id().to_string();
    let store_ref = Arc::new(tokio::sync::Mutex::new(store));

    let store_mgr = NamedDataMgr::new();
    store_mgr.register_store(store_ref).await;
    store_mgr
        .add_layout(StoreLayout::new(
            1,
            vec![StoreTarget {
                store_id,
                device_did: String::new(),
                capacity: None,
                used: None,
                readonly: false,
                enabled: true,
                weight: 1,
            }],
            0,
            0,
        ))
        .await;

    store_mgr
}

#[tokio::test]
async fn test_discovered_device_cache_updates_resolve_did_and_ips() {
    ensure_name_client_for_tests().await;
    let peer_name = format!("{}.alice", unique_test_id("node-daemon-peer"));
    let peer_did = DID::new("bns", peer_name.as_str());
    let endpoint_ip = "192.168.1.22".parse().unwrap();
    let node = discovered_node_for_cache(peer_did.clone(), endpoint_ip);
    let mut discovered = HashMap::new();
    discovered.insert(node.node_id.clone(), node);

    assert!(name_client::resolve_ips(peer_did.to_string().as_str())
        .await
        .is_err());

    add_discovered_device_cache(&discovered);

    assert!(name_client::resolve_ips(peer_did.to_string().as_str())
        .await
        .is_err());
    assert_eq!(
        name_client::resolve_ips_with_options(
            peer_did.to_string().as_str(),
            same_zone_device_ip_options(&peer_did),
        )
        .await
        .unwrap(),
        vec![endpoint_ip]
    );
    let resolved_doc = name_client::resolve_did(&peer_did, Some(DidDocType::Device))
        .await
        .unwrap();
    let resolved_device_doc = DeviceDocument::decode(&resolved_doc, None).unwrap();
    assert_eq!(resolved_device_doc.id, peer_did);

    let resolved_info = name_client::resolve_did_ex(
        &peer_did,
        Some(name_client::DOC_TYPE_INFO),
        name_client::Revision::current(),
        name_client::ResolveOpts::default(),
    )
    .await
    .unwrap();
    assert!(resolved_info.type_state.is_none());
    assert!(!resolved_info.is_disabled());
}

#[tokio::test]
async fn test_index_static_dir_pkg_meta_from_named_store_populates_env_meta_db() {
    let pkg_env_path = create_temp_pkg_env_path("index_static_dir_pkg_meta_from_named_store");
    let store_mgr = create_test_store_mgr(pkg_env_path.as_path()).await;
    let owner = DID::from_str("did:bns:test").unwrap();
    let pkg_name = "portal-web".to_string();
    let pkg_meta = PackageMeta::new(pkg_name.as_str(), "1.0.0", "test", &owner, None);
    let (meta_obj_id, pkg_meta_str) = pkg_meta.gen_obj_id();
    store_mgr
        .put_object(&meta_obj_id, pkg_meta_str.as_str())
        .await
        .unwrap();

    let resolved_pkg_id =
        PackageId::get_pkgid_with_objid("portal-web#1.0.0", Some(meta_obj_id.clone())).unwrap();
    index_static_dir_pkg_meta_from_named_store(
        pkg_env_path.as_path(),
        resolved_pkg_id.as_str(),
        &store_mgr,
    )
    .await
    .unwrap();

    let pkg_env = PackageEnv::new(pkg_env_path.clone());
    let (indexed_meta_obj_id, indexed_meta) = pkg_env
        .get_pkg_meta(resolved_pkg_id.as_str())
        .await
        .unwrap();

    cleanup_temp_pkg_env_path(&pkg_env_path);
    assert_eq!(indexed_meta_obj_id, meta_obj_id.to_string());
    assert_eq!(indexed_meta.name, "portal-web");
    assert_eq!(indexed_meta.version, pkg_meta.version);
}

#[tokio::test]
async fn test_ensure_node_gateway_dir_pkgs_installed_accepts_exact_strict_pkg() {
    let pkg_env_path =
        create_temp_pkg_env_path("ensure_node_gateway_dir_pkgs_installed_accepts_exact");
    let (pkg_name, meta_obj_id) = index_test_pkg(&pkg_env_path, "portal-web", "1.0.0");
    let strict_dir = pkg_env_path
        .join("pkgs")
        .join(pkg_name)
        .join(ObjId::new(meta_obj_id.as_str()).unwrap().to_filename());
    std::fs::create_dir_all(&strict_dir).unwrap();
    std::fs::create_dir_all(pkg_env_path.join("portal-web")).unwrap();

    let gateway_info = build_static_web_gateway_info("portal-web", meta_obj_id.as_str());
    let pkgs =
        ensure_node_gateway_dir_pkgs_installed_in_env(pkg_env_path.as_path(), &gateway_info)
            .await;

    cleanup_temp_pkg_env_path(&pkg_env_path);
    assert!(pkgs.failures.is_empty() && pkgs.roots.len() == 1);
    assert!(!pkgs.installed_any);
}

#[tokio::test]
async fn test_ensure_node_gateway_dir_pkgs_installed_repairs_friendly_path_for_exact_pkg() {
    let pkg_env_path =
        create_temp_pkg_env_path("ensure_node_gateway_dir_pkgs_installed_repairs_friendly");
    let (pkg_name, meta_obj_id) = index_test_pkg(&pkg_env_path, "portal-web", "1.0.0");
    let strict_dir = pkg_env_path
        .join("pkgs")
        .join(pkg_name)
        .join(ObjId::new(meta_obj_id.as_str()).unwrap().to_filename());
    std::fs::create_dir_all(&strict_dir).unwrap();

    let gateway_info = build_static_web_gateway_info("portal-web", meta_obj_id.as_str());
    let pkgs =
        ensure_node_gateway_dir_pkgs_installed_in_env(pkg_env_path.as_path(), &gateway_info)
            .await;
    let friendly_is_dir = pkg_env_path.join("portal-web").is_dir();

    cleanup_temp_pkg_env_path(&pkg_env_path);
    assert!(pkgs.failures.is_empty() && pkgs.roots.len() == 1);
    assert!(pkgs.installed_any);
    assert!(friendly_is_dir);
}

#[tokio::test]
async fn test_ensure_node_gateway_dir_pkgs_installed_does_not_accept_friendly_dir_for_exact_pkg(
) {
    let pkg_env_path =
        create_temp_pkg_env_path("ensure_node_gateway_dir_pkgs_installed_requires_exact");
    let (_, meta_obj_id) = index_test_pkg(&pkg_env_path, "portal-web", "1.0.0");
    let friendly_dir = pkg_env_path.join("portal-web");
    std::fs::create_dir_all(&friendly_dir).unwrap();

    let gateway_info = build_static_web_gateway_info("portal-web", meta_obj_id.as_str());
    let pkgs =
        ensure_node_gateway_dir_pkgs_installed_in_env(pkg_env_path.as_path(), &gateway_info)
            .await;

    cleanup_temp_pkg_env_path(&pkg_env_path);
    assert!(!pkgs.installed_any && pkgs.roots.is_empty());
    let (pkg_id, failure) = pkgs.failures.iter().next().unwrap();
    assert!(pkg_id.contains("portal-web"));
    assert!(failure.contains("after install failed") || failure.contains("install static web"));
}

fn static_web_release(bin: &Path, version: &str, hash: &str) -> (Value, PathBuf) {
    std::fs::create_dir_all(bin.join("pkgs")).unwrap();
    let (package, id) = index_test_pkg(bin, "portal-web", version);
    let root = bin
        .join("pkgs")
        .join(package)
        .join(ObjId::new(&id).unwrap().to_filename());
    std::fs::create_dir_all(root.join("assets/js")).unwrap();
    std::fs::create_dir_all(bin.join("portal-web")).unwrap();
    std::fs::write(
        root.join("index.html"),
        format!(
            r#"<div id="root"></div><script type="module" src="/assets/index-{hash}.js"></script>"#
        ),
    )
    .unwrap();
    let script = format!(
        r#"import {{value}} from "./js/chunk-{hash}.mjs"; document.getElementById("root").textContent=value"#
    );
    std::fs::write(root.join(format!("assets/index-{hash}.js")), script).unwrap();
    std::fs::write(
        root.join(format!("assets/js/chunk-{hash}.mjs")),
        format!("export const value='{version}'"),
    )
    .unwrap();
    std::fs::write(root.join(format!("assets/index-{hash}.css")), "body{}").unwrap();
    std::fs::write(root.join("assets/shared-12345678.js"), version).unwrap();
    let info = json!({"app_info": {"portal": {
        "app_id": "portal.alice.bns.did",
        "app_instance_id": "portal.alice.bns.did@alice",
        "app_owner_user_id": "alice",
        "access_mode": "public",
        "dir_pkg_id": "portal-web",
        "dir_pkg_objid": id
    }}});
    (info, root)
}

async fn static_web_config(
    routes: &StaticWebRoutes,
    bin: &Path,
    info: &mut Value,
    now: Instant,
) -> (StaticWebRoutes, Value) {
    let pkgs = ensure_node_gateway_dir_pkgs_installed_in_env(bin, info).await;
    let next = routes.prepare(info, &pkgs.roots, now);
    let mut config =
        json!({"servers": {"portal-web": {"type": "dir", "root_path": "../bin/portal-web/"}}});
    next.configure(&mut config);
    (next, config)
}

#[tokio::test]
async fn static_web_cache_policy_follows_the_package_and_access_mode_across_restarts() {
    let bin = tempfile::tempdir().unwrap();
    let (mut info, root) = static_web_release(bin.path(), "1.0.0", "YBaQ49Va");
    std::fs::File::options()
        .write(true)
        .open(root.join("index.html"))
        .unwrap()
        .set_modified(UNIX_EPOCH)
        .unwrap();
    let apps = &mut info["app_info"];
    apps["private"] = apps["portal"].clone();
    apps["private"]["app_owner_user_id"] = json!("bob");
    apps["private"]["app_instance_id"] = json!("portal.alice.bns.did@bob");
    apps["private"]["access_mode"] = json!("private");
    let object = ObjId::new(apps["portal"]["dir_pkg_objid"].as_str().unwrap()).unwrap();
    let now = Instant::now();
    let (_, config) =
        static_web_config(&StaticWebRoutes::default(), bin.path(), &mut info, now).await;
    let (_, restarted) =
        static_web_config(&StaticWebRoutes::default(), bin.path(), &mut info, now).await;
    assert_eq!(config, restarted);
    for (host, policy, immutable) in [
        ("portal", "no-cache", true),
        ("private", "private, no-cache", false),
    ] {
        let id = info["app_info"][host]["static_server"].as_str().unwrap();
        let service = &config["servers"][id];
        assert_eq!(service["root_path"], json!(root));
        assert_eq!(service["etag_namespace"], object.to_base32());
        assert_eq!(service["html_cache_control"], policy);
        assert_eq!(service["cache_control"], policy);
        assert_eq!(service["immutable_assets"], immutable);
    }
    let fallback = &config["servers"]["portal-web"];
    assert!(fallback.get("etag_namespace").is_none());
    assert!(fallback.get("immutable_assets").is_none());
}

#[tokio::test]
async fn static_web_cutover_retains_only_missing_fingerprinted_files_until_expiry() {
    use std::time::Duration;
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path();
    let (mut a, old) = static_web_release(bin, "1.0.0", "YBaQ49Va");
    let (mut b, current) = static_web_release(bin, "1.1.0", "HSGSPBTM");
    for path in [
        "config.js",
        "assets/plain.js",
        "assets/index-settings.js",
        "assets/index-YBaQ49Va.js.map",
        "assets/users-12345678.json",
    ] {
        std::fs::write(old.join(path), "ignored").unwrap();
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../config.js", old.join("assets/link-12345678.js")).unwrap();
        std::os::unix::fs::symlink("js", old.join("assets/linked")).unwrap();
    }
    let now = Instant::now();
    let (a_routes, a_config) =
        static_web_config(&StaticWebRoutes::default(), bin, &mut a, now).await;
    let (b_routes, b_config) = static_web_config(&a_routes, bin, &mut b, now).await;
    let entry = &b["app_info"]["portal"];
    let server = entry["static_server"].as_str().unwrap();
    let previous = &entry["previous_static"];
    let alias = previous["server"].as_str().unwrap().to_owned();
    assert_eq!(
        previous["paths"],
        json!({
            "/assets/index-YBaQ49Va.js": true,
            "/assets/js/chunk-YBaQ49Va.mjs": true,
            "/assets/index-YBaQ49Va.css": true,
        })
    );
    assert_eq!(a_config["servers"][server]["root_path"], json!(old));
    assert_eq!(b_config["servers"][server]["root_path"], json!(current));
    for config in [&a_config, &b_config] {
        assert_eq!(config["servers"][&alias]["root_path"], json!(old));
        assert_eq!(config["servers"][&alias]["cache_control"], "no-store");
        assert!(config["servers"][&alias].get("immutable_assets").is_none());
    }
    let (mut refreshed, config) =
        static_web_config(&b_routes, bin, &mut b, now + Duration::from_secs(299)).await;
    assert_eq!(config, b_config);
    let local_info = bin.join("node_gateway_info.json");
    std::fs::write(&local_info, b.to_string()).unwrap();
    assert!(refreshed
        .expire(&local_info, now + Duration::from_secs(299))
        .unwrap()
        .is_none());
    assert!(refreshed
        .expire(&local_info, now + Duration::from_secs(300))
        .unwrap()
        .is_some());
    let offline: Value = serde_json::from_slice(&std::fs::read(local_info).unwrap()).unwrap();
    assert!(offline["app_info"]["portal"]
        .get("previous_static")
        .is_none());
    let (_, expired) =
        static_web_config(&refreshed, bin, &mut b, now + Duration::from_secs(300)).await;
    assert!(b["app_info"]["portal"].get("previous_static").is_none());
    assert_eq!(offline, b);
    assert!(expired["servers"].get(&alias).is_none());
    assert!(old.join("assets/index-YBaQ49Va.js").is_file());
}

#[tokio::test]
async fn static_web_history_follows_only_the_same_host_instance_and_access_mode() {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path();
    let (mut a, old) = static_web_release(bin, "1.0.0", "YBaQ49Va");
    let (b, current) = static_web_release(bin, "1.1.0", "HSGSPBTM");
    let now = Instant::now();
    let (first, initial) = static_web_config(&StaticWebRoutes::default(), bin, &mut a, now).await;
    let mut moved = b.clone();
    moved["node_info"] = json!({"this_zone_host": "other.example"});
    static_web_config(&first, bin, &mut moved, now).await;
    assert!(moved["app_info"]["portal"].get("previous_static").is_none());
    let mut info = b.clone();
    info["app_info"]["other"] = a["app_info"]["portal"].clone();
    info["app_info"]["other"]["app_instance_id"] = json!("portal.alice.bns.did@bob");
    info["app_info"]["other"]["app_owner_user_id"] = json!("bob");
    let (second, config) = static_web_config(&first, bin, &mut info, now).await;
    let apps = &info["app_info"];
    for (host, root) in [("portal", &current), ("other", &old)] {
        let id = apps[host]["static_server"].as_str().unwrap();
        let object = ObjId::new(apps[host]["dir_pkg_objid"].as_str().unwrap()).unwrap();
        assert_eq!(config["servers"][id]["root_path"], json!(root));
        assert_eq!(config["servers"][id]["etag_namespace"], object.to_base32());
    }
    assert!(apps["other"].get("previous_static").is_none());
    let (_, rollback) = static_web_config(&second, bin, &mut a, now).await;
    let restored = &a["app_info"]["portal"];
    let id = restored["static_server"].as_str().unwrap();
    assert_eq!(rollback["servers"][id]["root_path"], json!(old));
    assert_eq!(rollback["servers"][id], initial["servers"][id]);
    assert_ne!(
        rollback["servers"][id]["etag_namespace"],
        config["servers"][id]["etag_namespace"]
    );
    assert_eq!(
        restored["previous_static"]["paths"]["/assets/index-HSGSPBTM.js"],
        true
    );
    assert!(restored["previous_static"]["paths"]
        .get("/assets/index-YBaQ49Va.js")
        .is_none());
    let mut removed = json!({"app_info": {}});
    let (empty, _) = static_web_config(&first, bin, &mut removed, now).await;
    for (routes, owner, mode) in [
        (&first, "alice", "private"),
        (&first, "bob", "public"),
        (&empty, "alice", "public"),
    ] {
        let mut changed = b.clone();
        let app = &mut changed["app_info"]["portal"];
        app["app_owner_user_id"] = json!(owner);
        app["app_instance_id"] = json!(format!("portal.alice.bns.did@{owner}"));
        app["access_mode"] = json!(mode);
        app["previous_static"] = json!({"server":"forged"});
        static_web_config(routes, bin, &mut changed, now).await;
        assert!(changed["app_info"]["portal"]
            .get("previous_static")
            .is_none());
    }
}

#[tokio::test]
async fn static_web_private_upgrade_retains_one_deployment_and_drops_collected_files() {
    let bin = tempfile::tempdir().unwrap();
    let mut routes = StaticWebRoutes::default();
    let now = Instant::now();
    let mut previous = None;
    for (version, hash) in [
        ("1.0.0", "YBaQ49Va"),
        ("1.1.0", "Hs-9B_Tm"),
        ("1.2.0", "0123456789abcdef"),
    ] {
        let (mut info, root) = static_web_release(bin.path(), version, hash);
        info["app_info"]["portal"]["access_mode"] = json!("private");
        let (next, _) = static_web_config(&routes, bin.path(), &mut info, now).await;
        let paths = &info["app_info"]["portal"]["previous_static"]["paths"];
        if let Some((old_hash, old_root)) = previous {
            assert_eq!(paths.as_object().unwrap().len(), 3);
            assert_eq!(paths[format!("/assets/index-{old_hash}.js")], true);
            if version == "1.2.0" {
                std::fs::remove_dir_all(old_root).unwrap();
                static_web_config(&next, bin.path(), &mut info, now).await;
                assert!(info["app_info"]["portal"].get("previous_static").is_none());
            }
        }
        previous = Some((hash, root));
        routes = next;
    }
}

#[tokio::test]
async fn a_static_package_that_cannot_be_installed_only_holds_back_its_own_app() {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path();
    let now = Instant::now();
    let (a, old) = static_web_release(bin, "1.0.0", "YBaQ49Va");
    let (b, current) = static_web_release(bin, "1.1.0", "HSGSPBTM");
    let with_other = |portal: &Value, other: &Value| {
        let mut info = portal.clone();
        let app = &mut info["app_info"]["other"];
        *app = other["app_info"]["portal"].clone();
        app["app_owner_user_id"] = json!("bob");
        app["app_instance_id"] = json!("portal.alice.bns.did@bob");
        info
    };
    let mut before = with_other(&a, &a);
    let (served, _) = static_web_config(&StaticWebRoutes::default(), bin, &mut before, now).await;

    let mut broken = b.clone();
    broken["app_info"]["portal"]["dir_pkg_objid"] =
        json!(ObjId::new_by_raw("pkg".to_string(), vec![7; 32]).to_string());
    let mut info = with_other(&broken, &b);
    let pkgs = ensure_node_gateway_dir_pkgs_installed_in_env(bin, &info).await;
    assert_eq!((pkgs.roots.len(), pkgs.failures.len()), (1, 1));
    let (next, config) = static_web_config(&served, bin, &mut info, now).await;
    let app = |host: &str| info["app_info"][host].as_object().unwrap();
    for (host, root) in [("portal", &old), ("other", &current)] {
        let server = app(host)["static_server"].as_str().unwrap();
        assert_eq!(config["servers"][server]["root_path"], json!(root), "{host}");
    }

    let outcome = |host: &str, gateway, served: &StaticWebRoutes| {
        static_web_outcome(host, app(host), &pkgs.failures, gateway, served)
    };
    assert!(matches!(outcome("portal", Ok(()), &next), Some(Err(message)) if message.contains("portal-web")));
    assert_eq!(outcome("other", Ok(()), &next), Some(Ok(())));
    assert_eq!(
        outcome("other", Err("reload failed"), &served),
        Some(Err("reload failed".to_string()))
    );
    assert_eq!(outcome("other", Err("reload failed"), &next), None);

    let mut private = info.clone();
    private["app_info"]["portal"]["access_mode"] = json!("private");
    static_web_config(&next, bin, &mut private, now).await;
    assert!(private["app_info"]["portal"].get("static_server").is_none());

    let mut repaired = with_other(&b, &b);
    static_web_config(&next, bin, &mut repaired, now).await;
    assert_eq!(
        repaired["app_info"]["portal"]["previous_static"]["paths"]["/assets/index-YBaQ49Va.js"],
        true
    );
}

#[test]
fn only_a_missing_identity_leads_to_activation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("node_identity.json");
    assert!(local_node_identity(&path).unwrap().is_none());

    std::fs::write(
        &path,
        r#"{"zone_did":"did:web:test.buckyos.io","owner_did":"did:bns:devtest"}"#,
    )
    .unwrap();
    let error = local_node_identity(&path).unwrap_err();
    assert!(error.contains(completed_install::PRE_RELEASE_DATA_HINT), "{error}");

    std::fs::write(&path, "{").unwrap();
    assert!(local_node_identity(&path).is_err());
}

fn test_device_doc(name: &str, did_suffix: &str) -> DeviceDocument {
    DeviceDocument::new(name, did_suffix.to_string())
}

#[test]
fn derive_klog_node_id_from_device_is_stable_protocol() {
    let device_doc = test_device_doc("ood2", "ood2-device-key");

    assert_eq!(
        derive_klog_node_id_from_device(&device_doc),
        5_588_228_819_824_065_463
    );
}

#[test]
fn build_klog_service_env_bootstraps_first_ood() {
    let device_doc = test_device_doc("ood1", "ood1-device-key");
    let expected_node_id = derive_klog_node_id_from_device(&device_doc).to_string();
    let expected_device_id = device_doc.id.to_string();
    let env = build_klog_service_env(
        &device_doc,
        "test.zone",
        vec!["ood1".to_string(), "ood2".to_string()],
        None,
    )
    .unwrap();

    assert_eq!(
        env.get("KLOG_NODE_ID").map(String::as_str),
        Some(expected_node_id.as_str())
    );
    assert_eq!(
        env.get("KLOG_ADVERTISE_DEVICE_ID").map(String::as_str),
        Some(expected_device_id.as_str())
    );
    assert_eq!(
        env.get("KLOG_ADVERTISE_ADDR").map(String::as_str),
        Some("127.0.0.1")
    );
    assert_eq!(
        env.get("KLOG_AUTO_BOOTSTRAP").map(String::as_str),
        Some("true")
    );
    assert!(!env.contains_key("KLOG_JOIN_TARGETS"));
    assert_eq!(
        env.get("KLOG_CLUSTER_GATEWAY_ROUTE_PREFIX")
            .map(String::as_str),
        Some(KLOG_CLUSTER_ROUTE_PREFIX)
    );
}

#[test]
fn dev_klog_advertise_addr_override_from_env_trims_empty_values() {
    assert_eq!(
        dev_klog_advertise_addr_override_from_env(Some(" 192.168.64.12 ")).as_deref(),
        Some("192.168.64.12")
    );
    assert!(dev_klog_advertise_addr_override_from_env(None).is_none());
    assert!(dev_klog_advertise_addr_override_from_env(Some("   ")).is_none());
}

#[test]
fn parse_klog_buckyos_settings_reads_raft_settings() {
    let settings = parse_klog_buckyos_settings(
        r#"{
            "deployment": {
                "mode": "ood_voters"
            },
            "raft": {
                "election_timeout_min_ms": 1000,
                "election_timeout_max_ms": 2500,
                "heartbeat_interval_ms": 250,
                "install_snapshot_timeout_ms": 5000
            },
            "write": {
                "quorum_ack_max_age_ms": 3000,
                "quorum_ack_wait_ms": 800,
                "quorum_ack_poll_ms": 100
            }
        }"#,
        KLOG_SERVICE_SETTINGS_KEY,
    )
    .unwrap();

    let raft = settings.raft.unwrap();
    assert_eq!(raft.election_timeout_min_ms, Some(1000));
    assert_eq!(raft.election_timeout_max_ms, Some(2500));
    assert_eq!(raft.heartbeat_interval_ms, Some(250));
    assert_eq!(raft.install_snapshot_timeout_ms, Some(5000));

    let write = settings.write.unwrap();
    assert_eq!(write.quorum_ack_max_age_ms, Some(3000));
    assert_eq!(write.quorum_ack_wait_ms, Some(800));
    assert_eq!(write.quorum_ack_poll_ms, Some(100));
}

#[test]
fn build_klog_service_env_applies_formal_raft_settings() {
    let device_doc = test_device_doc("ood1", "ood1-device-key");
    let settings = KLogBuckyosSettings {
        raft: Some(KLogRaftSettings {
            election_timeout_min_ms: Some(1000),
            election_timeout_max_ms: Some(2500),
            heartbeat_interval_ms: Some(250),
            install_snapshot_timeout_ms: Some(5000),
        }),
        write: Some(KLogWriteSettings {
            quorum_ack_max_age_ms: Some(3000),
            quorum_ack_wait_ms: Some(800),
            quorum_ack_poll_ms: Some(100),
        }),
        ..Default::default()
    };

    let env = build_klog_service_env(
        &device_doc,
        "test.zone",
        vec!["ood1".to_string(), "ood2".to_string()],
        Some(&settings),
    )
    .unwrap();

    assert_eq!(
        env.get(KLOG_RAFT_ELECTION_TIMEOUT_MIN_MS)
            .map(String::as_str),
        Some("1000")
    );
    assert_eq!(
        env.get(KLOG_RAFT_ELECTION_TIMEOUT_MAX_MS)
            .map(String::as_str),
        Some("2500")
    );
    assert_eq!(
        env.get(KLOG_RAFT_HEARTBEAT_INTERVAL_MS).map(String::as_str),
        Some("250")
    );
    assert_eq!(
        env.get(KLOG_RAFT_INSTALL_SNAPSHOT_TIMEOUT_MS)
            .map(String::as_str),
        Some("5000")
    );
    assert_eq!(
        env.get(KLOG_WRITE_QUORUM_ACK_MAX_AGE_MS)
            .map(String::as_str),
        Some("3000")
    );
    assert_eq!(
        env.get(KLOG_WRITE_QUORUM_ACK_WAIT_MS).map(String::as_str),
        Some("800")
    );
    assert_eq!(
        env.get(KLOG_WRITE_QUORUM_ACK_POLL_MS).map(String::as_str),
        Some("100")
    );
}

#[test]
fn resolve_klog_advertise_addr_uses_dev_override_only_for_tcp_direct() {
    assert_eq!(
        resolve_klog_advertise_addr_inner(
            true,
            Some("192.168.64.12"),
            Some("10.0.0.8".to_string())
        ),
        "192.168.64.12"
    );
    assert_eq!(
        resolve_klog_advertise_addr_inner(
            false,
            Some("192.168.64.12"),
            Some("10.0.0.8".to_string())
        ),
        "127.0.0.1"
    );
}

#[test]
fn build_klog_service_env_joins_later_ood_to_seed() {
    let device_doc = test_device_doc("ood2", "ood2-device-key");
    let expected_node_id = derive_klog_node_id_from_device(&device_doc).to_string();
    let expected_device_id = device_doc.id.to_string();
    let env = build_klog_service_env(
        &device_doc,
        "test.zone",
        vec!["ood1".to_string(), "ood2".to_string()],
        None,
    )
    .unwrap();

    assert_eq!(
        env.get("KLOG_NODE_ID").map(String::as_str),
        Some(expected_node_id.as_str())
    );
    assert_eq!(
        env.get("KLOG_ADVERTISE_DEVICE_ID").map(String::as_str),
        Some(expected_device_id.as_str())
    );
    assert_eq!(
        env.get("KLOG_AUTO_BOOTSTRAP").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        env.get("KLOG_JOIN_TARGETS").map(String::as_str),
        Some("http://127.0.0.1:3180/.cluster/klog/ood1/admin")
    );
}

#[test]
fn build_klog_service_env_joins_later_ood_to_all_other_oods() {
    let device_doc = test_device_doc("ood4", "ood4-device-key");
    let env = build_klog_service_env(
        &device_doc,
        "test.zone",
        vec![
            "ood1".to_string(),
            "ood2".to_string(),
            "ood3".to_string(),
            "ood4".to_string(),
        ],
        None,
    )
    .unwrap();

    assert_eq!(
        env.get("KLOG_AUTO_BOOTSTRAP").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        env.get("KLOG_JOIN_TARGETS").map(String::as_str),
        Some(
            "http://127.0.0.1:3180/.cluster/klog/ood1/admin,http://127.0.0.1:3180/.cluster/klog/ood2/admin,http://127.0.0.1:3180/.cluster/klog/ood3/admin"
        )
    );
}

#[test]
fn build_klog_join_targets_deduplicates_and_excludes_self() {
    let targets = build_klog_join_targets(
        "ood2",
        &[
            "ood1".to_string(),
            "ood2".to_string(),
            "ood1".to_string(),
            "ood3".to_string(),
        ],
    );

    assert_eq!(
        targets,
        vec![
            "http://127.0.0.1:3180/.cluster/klog/ood1/admin".to_string(),
            "http://127.0.0.1:3180/.cluster/klog/ood3/admin".to_string(),
        ]
    );
}

#[test]
fn build_klog_service_env_keeps_node_id_stable_when_ood_order_changes() {
    let device_doc = test_device_doc("ood2", "ood2-device-key");
    let env1 = build_klog_service_env(
        &device_doc,
        "test.zone",
        vec!["ood1".to_string(), "ood2".to_string(), "ood3".to_string()],
        None,
    )
    .unwrap();
    let env2 = build_klog_service_env(
        &device_doc,
        "test.zone",
        vec!["ood1".to_string(), "ood3".to_string(), "ood2".to_string()],
        None,
    )
    .unwrap();

    assert_eq!(env1.get("KLOG_NODE_ID"), env2.get("KLOG_NODE_ID"));
    assert_eq!(
        env1.get("KLOG_AUTO_BOOTSTRAP").map(String::as_str),
        Some("false")
    );
    assert_eq!(
        env2.get("KLOG_AUTO_BOOTSTRAP").map(String::as_str),
        Some("false")
    );
}

#[test]
fn klog_service_token_is_a_bootstrap_login_assertion() {
    let device_doc = test_device_doc("ood1", "ood1-device-key");
    let key = EncodingKey::from_ed_pem(TEST_OWNER_PRIVATE_KEY.as_bytes()).unwrap();
    let mut env = HashMap::new();
    insert_klog_service_session_token(&mut env, &device_doc, &key).unwrap();

    let jwt = &env[&get_service_session_token_env_key(KLOG_SERVICE_UNIQUE_ID)];
    let token = kRPC::RPCSessionToken::from_string(jwt).unwrap();
    assert_eq!(token.aud.as_deref(), Some(SYSTEM_CONFIG_BOOTSTRAP_AUDIENCE));
    assert_eq!(token.appid.as_deref(), Some(KLOG_SERVICE_UNIQUE_ID));
    assert_eq!(token.iss.as_deref(), Some("ood1"));
    assert_eq!(token.sub.as_deref(), Some("ood1"));
}
