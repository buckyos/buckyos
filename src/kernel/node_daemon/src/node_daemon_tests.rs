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
    let (installed, result) =
        ensure_node_gateway_dir_pkgs_installed_in_env(pkg_env_path.as_path(), &gateway_info)
            .await;

    cleanup_temp_pkg_env_path(&pkg_env_path);
    result.unwrap();
    assert!(!installed);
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
    let (installed, result) =
        ensure_node_gateway_dir_pkgs_installed_in_env(pkg_env_path.as_path(), &gateway_info)
            .await;
    let friendly_is_dir = pkg_env_path.join("portal-web").is_dir();

    cleanup_temp_pkg_env_path(&pkg_env_path);
    result.unwrap();
    assert!(installed);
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
    let (installed, result) =
        ensure_node_gateway_dir_pkgs_installed_in_env(pkg_env_path.as_path(), &gateway_info)
            .await;

    cleanup_temp_pkg_env_path(&pkg_env_path);
    assert!(!installed);
    let err = result.expect_err("friendly dir should not satisfy exact pkg objid");
    match err {
        NodeDaemonErrors::ReasonError(msg) => {
            assert!(msg.contains("portal-web"));
            assert!(msg.contains("after install failed") || msg.contains("install static web"));
        }
        other => panic!("unexpected error: {}", other),
    }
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
