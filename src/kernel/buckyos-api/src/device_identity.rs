use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{DecodingKey, EncodingKey};
use name_client::{IdentityMaterial, IdentityRoots, IdentityUsage};
use name_lib::{
    decode_jwt_claim_without_verify, load_private_key, DIDDocumentTrait, DeviceDocument,
    EncodedDocument, ZoneBootDocument, ZoneDocument, DID,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const START_CONFIG_SCHEMA: &str = "buckyos.start_config.v1";
/// Optional: the language activation was done in (BCP 47).
pub const START_CONFIG_LOCALE: &str = "locale";

pub fn validate_start_config_schema(value: &Value) -> Result<(), String> {
    if value.get("schema").and_then(Value::as_str) == Some(START_CONFIG_SCHEMA) {
        Ok(())
    } else {
        Err(format!("start_config.json requires schema {START_CONFIG_SCHEMA}"))
    }
}

pub const NODE_IDENTITY_SCHEMA_V2: &str = "buckyos.node_identity.v2";
pub const DEVICE_DOC_JWT_FILE_NAME: &str = "device_doc.jwt";
pub const DEVICE_MINI_DOC_JWT_FILE_NAME: &str = "device_mini_doc.jwt";
pub const NODE_GATEWAY_PARAMS_FILE_NAME: &str = "node_gateway_params.json";
pub const ZONE_DOCUMENT_JWT_FILE_NAME: &str = "zone_document.jwt";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalNodeIdentityConfig {
    pub schema: String,
    pub zone_did: DID,
    pub owner_did: DID,
    pub owner_public_key: Jwk,
    pub device_name: String,
    pub device_did: DID,
    pub zone_iat: u32,
}

impl LocalNodeIdentityConfig {
    pub fn new(
        zone_did: DID,
        owner_did: DID,
        owner_public_key: Jwk,
        device_name: String,
        device_did: DID,
        zone_iat: u32,
    ) -> Self {
        Self {
            schema: NODE_IDENTITY_SCHEMA_V2.to_string(),
            zone_did,
            owner_did,
            owner_public_key,
            device_name,
            device_did,
            zone_iat,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DeviceIdentityPaths {
    pub public_dir: PathBuf,
    pub security_dir: PathBuf,
    pub did_json: PathBuf,
    pub device_doc_jwt: PathBuf,
    pub device_mini_doc_jwt: PathBuf,
    pub authentication_private_key: PathBuf,
}

pub fn load_local_node_identity_config(
    file_path: &Path,
) -> std::result::Result<LocalNodeIdentityConfig, String> {
    let contents = fs::read_to_string(file_path)
        .map_err(|err| format!("read {} failed: {}", file_path.display(), err))?;
    let value: Value = serde_json::from_str(&contents)
        .map_err(|err| format!("parse {} failed: {}", file_path.display(), err))?;
    let schema = value.get("schema").and_then(Value::as_str).unwrap_or_default();
    if schema != NODE_IDENTITY_SCHEMA_V2 {
        return Err(crate::completed_install::pre_release_data(
            file_path.display(),
            format!("schema '{schema}'"),
            NODE_IDENTITY_SCHEMA_V2,
        ));
    }
    serde_json::from_value(value)
        .map_err(|err| format!("parse {} failed: {}", file_path.display(), err))
}

pub fn identity_roots() -> std::result::Result<IdentityRoots, String> {
    IdentityRoots::from_env_or_buckyos_root()
        .map_err(|err| format!("load identity roots failed: {}", err))
}

pub fn identity_roots_for_buckyos_root(root_dir: &Path) -> IdentityRoots {
    IdentityRoots::new(
        root_dir.join("local").join("identity"),
        root_dir.join("security"),
    )
}

pub fn device_identity_paths(device_did: &DID) -> std::result::Result<DeviceIdentityPaths, String> {
    let roots = identity_roots()?;
    device_identity_paths_for_roots(&roots, device_did)
}

pub fn device_identity_paths_for_roots(
    roots: &IdentityRoots,
    device_did: &DID,
) -> std::result::Result<DeviceIdentityPaths, String> {
    let device_did_str = device_did.to_string();
    let public_dir = roots
        .public_dir(device_did_str.as_str())
        .map_err(|err| format!("build public identity dir failed: {}", err))?;
    let security_dir = roots
        .security_dir(device_did_str.as_str())
        .map_err(|err| format!("build security identity dir failed: {}", err))?;
    let did_json = roots
        .public_file(
            device_did_str.as_str(),
            IdentityUsage::Authentication,
            IdentityMaterial::DidDocJson(None),
        )
        .map_err(|err| format!("build did.json path failed: {}", err))?;
    let authentication_private_key = roots
        .security_file(
            device_did_str.as_str(),
            IdentityUsage::Authentication,
            IdentityMaterial::PrivateKey,
        )
        .map_err(|err| format!("build authentication private key path failed: {}", err))?;
    Ok(DeviceIdentityPaths {
        device_doc_jwt: public_dir.join(DEVICE_DOC_JWT_FILE_NAME),
        device_mini_doc_jwt: public_dir.join(DEVICE_MINI_DOC_JWT_FILE_NAME),
        public_dir,
        security_dir,
        did_json,
        authentication_private_key,
    })
}

pub fn build_device_did(device_name: &str, zone_did: &DID) -> std::result::Result<DID, String> {
    let device_name = device_name.trim();
    if device_name.is_empty() {
        return Err("device name is empty".to_string());
    }
    let zone_name = match zone_did.method.as_str() {
        "web" => zone_did.to_raw_host_name(),
        "bns" => zone_did
            .id
            .split(':')
            .next()
            .unwrap_or(zone_did.id.as_str())
            .to_string(),
        _ => zone_did
            .id
            .split(':')
            .next()
            .unwrap_or(zone_did.id.as_str())
            .to_string(),
    };
    if zone_name.trim().is_empty() {
        return Err(format!(
            "zone DID {} has empty host/name",
            zone_did.to_string()
        ));
    }
    Ok(DID::new(
        zone_did.method.as_str(),
        format!("{}.{}", device_name, zone_name).as_str(),
    ))
}

pub fn bind_device_config_did(
    device_config: DeviceDocument,
    device_did: &DID,
) -> std::result::Result<DeviceDocument, String> {
    let mut value = serde_json::to_value(device_config)
        .map_err(|err| format!("serialize device config failed: {}", err))?;
    let device_did_str = device_did.to_string();
    value["id"] = Value::String(device_did_str.clone());

    let methods = value
        .get_mut("verificationMethod")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "device config verificationMethod is missing".to_string())?;
    for method in methods.iter_mut() {
        let method = method
            .as_object_mut()
            .ok_or_else(|| "device config verificationMethod item is not object".to_string())?;
        method.insert(
            "controller".to_string(),
            Value::String(device_did_str.clone()),
        );
    }

    serde_json::from_value(value)
        .map_err(|err| format!("parse rebound device config failed: {}", err))
}

pub fn new_device_config_by_jwk_with_did(
    name: &str,
    public_key: Jwk,
    device_did: &DID,
) -> std::result::Result<DeviceDocument, String> {
    bind_device_config_did(DeviceDocument::new_by_jwk(name, public_key), device_did)
}

pub fn load_device_doc_jwt(device_did: &DID) -> std::result::Result<String, String> {
    load_device_doc_jwt_for_roots(&identity_roots()?, device_did)
}

fn load_device_doc_jwt_for_roots(
    roots: &IdentityRoots,
    device_did: &DID,
) -> std::result::Result<String, String> {
    let paths = device_identity_paths_for_roots(roots, device_did)?;
    fs::read_to_string(paths.device_doc_jwt.as_path()).map_err(|err| {
        format!(
            "read device_doc.jwt {} failed: {}",
            paths.device_doc_jwt.display(),
            err
        )
    })
}

pub fn load_device_mini_doc_jwt(device_did: &DID) -> std::result::Result<String, String> {
    let paths = device_identity_paths(device_did)?;
    fs::read_to_string(paths.device_mini_doc_jwt.as_path()).map_err(|err| {
        format!(
            "read device_mini_doc.jwt {} failed: {}",
            paths.device_mini_doc_jwt.display(),
            err
        )
    })
}

pub fn load_local_device_config(
    node_identity: &LocalNodeIdentityConfig,
    verify: bool,
) -> std::result::Result<(String, DeviceDocument), String> {
    load_local_device_config_for_roots(&identity_roots()?, node_identity, verify)
}

/// [`load_local_device_config`] for the installation whose identity directories are `roots`
/// (see [`identity_roots_for_buckyos_root`]).
pub fn load_local_device_config_for_roots(
    roots: &IdentityRoots,
    node_identity: &LocalNodeIdentityConfig,
    verify: bool,
) -> std::result::Result<(String, DeviceDocument), String> {
    let device_doc_jwt = load_device_doc_jwt_for_roots(roots, &node_identity.device_did)?;
    let encoded_doc = EncodedDocument::from_str(device_doc_jwt.clone())
        .map_err(|err| format!("parse device_doc.jwt failed: {}", err))?;
    let owner_key = if verify {
        Some(
            DecodingKey::from_jwk(&node_identity.owner_public_key)
                .map_err(|err| format!("parse owner public key failed: {}", err))?,
        )
    } else {
        None
    };
    let device_config = DeviceDocument::decode(&encoded_doc, owner_key.as_ref())
        .map_err(|err| format!("decode device_doc.jwt failed: {}", err))?;
    if device_config.id != node_identity.device_did {
        return Err(format!(
            "device_doc.jwt id {} does not match node_identity device_did {}",
            device_config.id.to_string(),
            node_identity.device_did.to_string()
        ));
    }
    Ok((device_doc_jwt, device_config))
}

pub fn load_local_device_private_key(device_did: &DID) -> std::result::Result<EncodingKey, String> {
    load_local_device_private_key_for_roots(&identity_roots()?, device_did)
}

pub fn load_local_device_private_key_for_roots(
    roots: &IdentityRoots,
    device_did: &DID,
) -> std::result::Result<EncodingKey, String> {
    let paths = device_identity_paths_for_roots(roots, device_did)?;
    let key_path = paths.authentication_private_key;
    load_private_key(key_path.as_path()).map_err(|err| {
        format!(
            "load device authentication private key {} failed: {}",
            key_path.display(),
            err
        )
    })
}

pub fn save_local_device_identity(
    etc_dir: &Path,
    node_identity: &LocalNodeIdentityConfig,
    device_config: &DeviceDocument,
    device_doc_jwt: &str,
    device_mini_doc_jwt: &str,
    device_private_key_pem: &str,
) -> std::result::Result<DeviceIdentityPaths, String> {
    let roots = identity_roots()?;
    save_local_device_identity_for_roots(
        etc_dir,
        &roots,
        node_identity,
        device_config,
        device_doc_jwt,
        device_mini_doc_jwt,
        device_private_key_pem,
    )
}

pub fn save_local_device_identity_for_roots(
    etc_dir: &Path,
    roots: &IdentityRoots,
    node_identity: &LocalNodeIdentityConfig,
    device_config: &DeviceDocument,
    device_doc_jwt: &str,
    device_mini_doc_jwt: &str,
    device_private_key_pem: &str,
) -> std::result::Result<DeviceIdentityPaths, String> {
    let paths = device_identity_paths_for_roots(roots, &node_identity.device_did)?;
    fs::create_dir_all(paths.public_dir.as_path()).map_err(|err| {
        format!(
            "create public identity dir {} failed: {}",
            paths.public_dir.display(),
            err
        )
    })?;
    fs::create_dir_all(paths.security_dir.as_path()).map_err(|err| {
        format!(
            "create security identity dir {} failed: {}",
            paths.security_dir.display(),
            err
        )
    })?;

    write_json_pretty(paths.did_json.as_path(), device_config)?;
    atomic_write(paths.device_doc_jwt.as_path(), device_doc_jwt.as_bytes())?;
    atomic_write(
        paths.device_mini_doc_jwt.as_path(),
        device_mini_doc_jwt.as_bytes(),
    )?;
    atomic_write(
        paths.authentication_private_key.as_path(),
        device_private_key_pem.as_bytes(),
    )?;
    save_node_gateway_params(etc_dir, &node_identity.device_did, device_config.rtcp_port)?;
    let node_identity_path = etc_dir.join("node_identity.json");
    write_json_pretty(node_identity_path.as_path(), node_identity)?;

    Ok(paths)
}

pub fn save_zone_document_jwt(
    etc_dir: &Path,
    zone_document_jwt: &str,
) -> std::result::Result<PathBuf, String> {
    let path = etc_dir.join(ZONE_DOCUMENT_JWT_FILE_NAME);
    atomic_write(path.as_path(), zone_document_jwt.as_bytes())?;
    Ok(path)
}

pub fn atomic_write(path: &Path, content: &[u8]) -> std::result::Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("create {} failed: {}", parent.display(), err))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("invalid file name {}", path.display()))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("build temporary file name failed: {}", err))?
        .as_nanos();
    let temp_path = parent.join(format!(
        ".{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        nonce
    ));
    let mut temp_file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(temp_path.as_path())
        .map_err(|err| format!("create {} failed: {}", temp_path.display(), err))?;
    temp_file
        .write_all(content)
        .and_then(|_| temp_file.sync_all())
        .map_err(|err| {
            let _ = fs::remove_file(temp_path.as_path());
            format!("write {} failed: {}", temp_path.display(), err)
        })?;
    drop(temp_file);
    fs::rename(temp_path.as_path(), path).map_err(|err| {
        let _ = fs::remove_file(temp_path.as_path());
        format!(
            "atomically replace {} from {} failed: {}",
            path.display(),
            temp_path.display(),
            err
        )
    })?;
    sync_parent_dir(parent)
}

#[cfg(unix)]
fn sync_parent_dir(parent: &Path) -> std::result::Result<(), String> {
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|err| format!("sync {} failed: {}", parent.display(), err))
}

#[cfg(not(unix))]
fn sync_parent_dir(_parent: &Path) -> std::result::Result<(), String> {
    Ok(())
}

pub fn save_node_gateway_params(
    etc_dir: &Path,
    device_did: &DID,
    rtcp_port: Option<u32>,
) -> std::result::Result<(), String> {
    let rtcp_port = rtcp_port.unwrap_or(crate::network_observation::DEFAULT_RTCP_PORT);
    if !(1..=u16::MAX as u32).contains(&rtcp_port) {
        return Err(format!("invalid device RTCP port: {}", rtcp_port));
    }
    let params_path = etc_dir.join(NODE_GATEWAY_PARAMS_FILE_NAME);
    write_json_pretty(
        params_path.as_path(),
        &serde_json::json!({
            "params": {
                "device_did": device_did.to_string(),
                "rtcp_port": rtcp_port.to_string()
            }
        }),
    )
}

pub fn save_local_device_identity_for_buckyos_root(
    root_dir: &Path,
    etc_dir: &Path,
    node_identity: &LocalNodeIdentityConfig,
    device_config: &DeviceDocument,
    device_doc_jwt: &str,
    device_mini_doc_jwt: &str,
    device_private_key_pem: &str,
) -> std::result::Result<DeviceIdentityPaths, String> {
    let roots = identity_roots_for_buckyos_root(root_dir);
    save_local_device_identity_for_roots(
        etc_dir,
        &roots,
        node_identity,
        device_config,
        device_doc_jwt,
        device_mini_doc_jwt,
        device_private_key_pem,
    )
}

pub fn decode_device_config_without_verify(
    device_doc_jwt: &str,
) -> std::result::Result<DeviceDocument, String> {
    let value = decode_jwt_claim_without_verify(device_doc_jwt)
        .map_err(|err| format!("decode device doc jwt failed: {}", err))?;
    serde_json::from_value(value).map_err(|err| format!("parse device doc jwt failed: {}", err))
}

fn write_json_pretty<T: Serialize>(path: &Path, value: &T) -> std::result::Result<(), String> {
    let content = serde_json::to_string_pretty(value)
        .map_err(|err| format!("serialize {} failed: {}", path.display(), err))?;
    atomic_write(path, content.as_bytes())
}

/// `etc/<zone host>.zone.json`: a Zone Document or Zone Boot Document placed on the node
/// (`buckyos provision` writes it); boot uses it instead of discovering the Zone.
pub fn zone_document_override_path(etc_dir: &Path, zone_did: &DID) -> PathBuf {
    etc_dir.join(format!("{}.zone.json", zone_did.to_raw_host_name()))
}

/// The Zone Document at `path`, `None` when there is no file. A file that cannot be read, is not
/// signed by the owner key of `node_identity` or names another Zone is an error. A local file is
/// trusted like `node_identity`, so the JSON form is accepted too, anchored to the same key.
pub fn load_zone_document_override(
    path: &Path,
    node_identity: &LocalNodeIdentityConfig,
) -> std::result::Result<Option<ZoneDocument>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let owner_public_key = DecodingKey::from_jwk(&node_identity.owner_public_key)
        .map_err(|err| format!("parse owner public key from node_identity failed: {}", err))?;
    let content = fs::read_to_string(path).map_err(|err| {
        format!(
            "read debug zone document {} failed: {}",
            path.display(),
            err
        )
    })?;
    let encoded_doc = EncodedDocument::from_str(content.trim().to_string()).map_err(|err| {
        format!(
            "parse debug zone document {} failed: {}",
            path.display(),
            err
        )
    })?;
    if let Ok(zone_document) = ZoneDocument::decode(&encoded_doc, Some(&owner_public_key)) {
        return normalize_zone_document_with_local_trust(zone_document, node_identity).map(Some);
    }
    let boot_document =
        ZoneBootDocument::decode(&encoded_doc, Some(&owner_public_key)).map_err(|err| {
            format!(
                "parse debug zone document {} as zone/boot document failed: {}",
                path.display(),
                err
            )
        })?;
    zone_boot_document_to_zone_document(boot_document, &encoded_doc.to_string(), node_identity)
        .map(Some)
}

// The key material of a Jwk (kty/crv/x), without kid/alg/use: two Jwks of one ed25519 key may
// carry different metadata.
fn jwk_key_material(jwk: &Jwk) -> Option<(String, String, String)> {
    let value = serde_json::to_value(jwk).ok()?;
    let get = |k: &str| value.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
    Some((get("kty")?, get("crv").unwrap_or_default(), get("x")?))
}

/// Anchors a Zone Document to the root trust set up at activation: its id is the Zone of
/// `node_identity`, its owner is that owner (filled in when missing), and its signing key is the
/// owner key `node_identity` holds.
pub fn normalize_zone_document_with_local_trust(
    mut zone_document: ZoneDocument,
    node_identity: &LocalNodeIdentityConfig,
) -> std::result::Result<ZoneDocument, String> {
    if zone_document.id != node_identity.zone_did {
        return Err(format!(
            "zone document id {} does not match node_identity zone_did {}",
            zone_document.id.to_string(),
            node_identity.zone_did.to_string()
        ));
    }
    if zone_document.owner.is_valid() {
        if zone_document.owner != node_identity.owner_did {
            return Err(format!(
                "zone document owner {} does not match node_identity owner_did {}",
                zone_document.owner.to_string(),
                node_identity.owner_did.to_string()
            ));
        }
    } else {
        zone_document.owner = node_identity.owner_did.clone();
    }

    let default_key = zone_document
        .get_default_key()
        .ok_or_else(|| "zone document's owner key is missing".to_string())?;
    let candidate_material = jwk_key_material(&default_key)
        .ok_or_else(|| "zone document's owner key is not a valid jwk".to_string())?;
    let local_material = jwk_key_material(&node_identity.owner_public_key)
        .ok_or_else(|| "node_identity owner_public_key is not a valid jwk".to_string())?;
    if candidate_material != local_material {
        return Err(
            "zone document's key does not match local root trust (node_identity owner key)"
                .to_string(),
        );
    }
    Ok(zone_document)
}

/// The Zone Document a verified Zone Boot Document (`boot_jwt`) stands for, anchored like
/// [`normalize_zone_document_with_local_trust`].
pub fn zone_boot_document_to_zone_document(
    mut boot_document: ZoneBootDocument,
    boot_jwt: &str,
    node_identity: &LocalNodeIdentityConfig,
) -> std::result::Result<ZoneDocument, String> {
    boot_document.id = Some(node_identity.zone_did.clone());
    if let Some(owner) = boot_document.owner.as_ref() {
        if owner != &node_identity.owner_did {
            return Err(format!(
                "zone boot document owner {} does not match node_identity owner_did {}",
                owner.to_string(),
                node_identity.owner_did.to_string()
            ));
        }
    } else {
        boot_document.owner = Some(node_identity.owner_did.clone());
    }
    boot_document.owner_key = Some(node_identity.owner_public_key.clone());
    let zone_document = boot_document.to_zone_document(&boot_jwt.to_string());
    normalize_zone_document_with_local_trust(zone_document, node_identity)
}

/// The device's SN credentials: its key DID (`did:dev:<x>`) and a device token
/// (`aud` = `sn-device`) signed for the SN of `zone_document`.
pub fn generate_sn_device_credentials(
    device_doc: &DeviceDocument,
    device_private_key: &EncodingKey,
    zone_document: &ZoneDocument,
) -> std::result::Result<(String, String), String> {
    let default_key = device_doc
        .get_default_key()
        .ok_or_else(|| String::from("device doc has no default verification key"))?;
    let device_key_x = name_lib::get_x_from_jwk(&default_key)
        .map_err(|err| format!("extract device key x failed: {}", err))?;
    let device_key_did = format!("did:dev:{}", device_key_x);
    let device_scoped_did = if device_doc.id.method != "dev" {
        device_doc.id.to_string()
    } else {
        format!(
            "did:{}:{}.{}",
            zone_document.id.method, device_doc.name, zone_document.id.id
        )
    };
    let device_token = cyfs_gateway_api::generate_sn_device_token(
        device_key_did.as_str(),
        device_scoped_did.as_str(),
        None,
        device_private_key,
    )
    .map_err(|err| format!("generate sn device token failed: {}", err))?;
    Ok((device_key_did, device_token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jwk_key_material_ignores_metadata() {
        let a: Jwk = serde_json::from_str(
            r#"{"kty":"OKP","crv":"Ed25519","x":"qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM"}"#,
        )
        .unwrap();
        let b: Jwk = serde_json::from_str(
            r##"{"kty":"OKP","crv":"Ed25519","x":"qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM","kid":"#main_key","alg":"EdDSA"}"##,
        )
        .unwrap();
        assert_eq!(jwk_key_material(&a), jwk_key_material(&b));
    }

    #[test]
    fn the_zone_document_override_is_read_from_its_path_and_verified() {
        let private_key_pem = r#"-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEIBwApVoYjauZFuKMBRe02wKlKm2B6a1F0/WIPMqDaw5F
-----END PRIVATE KEY-----"#;
        let owner_jwk: Jwk = serde_json::from_str(
            r#"{"kty":"OKP","crv":"Ed25519","x":"qmtOLLWpZeBMzt97lpfj2MxZGWn3QfuDB7Q4uaP3Eok"}"#,
        )
        .unwrap();
        let identity = |owner_public_key: Jwk| {
            LocalNodeIdentityConfig::new(
                DID::new("web", "test.buckyos.io"),
                DID::new("bns", "testowner"),
                owner_public_key,
                "ood1".to_string(),
                DID::new("web", "ood1.test.buckyos.io"),
                0,
            )
        };
        let node_identity = identity(owner_jwk);
        let etc = std::env::temp_dir().join(format!("zone-override-{}", std::process::id()));
        fs::create_dir_all(&etc).unwrap();
        let path = zone_document_override_path(&etc, &node_identity.zone_did);
        assert_eq!(path, etc.join("test.buckyos.io.zone.json"));
        let _ = fs::remove_file(&path);
        assert!(load_zone_document_override(&path, &node_identity)
            .unwrap()
            .is_none());

        let boot_document = ZoneBootDocument {
            id: None,
            oods: vec!["ood1@wan".parse().unwrap()],
            sn: None,
            exp: 4_102_444_800,
            owner: None,
            owner_key: None,
            extra_info: Default::default(),
        };
        let jwt = boot_document
            .encode(Some(
                &EncodingKey::from_ed_pem(private_key_pem.as_bytes()).unwrap(),
            ))
            .unwrap();
        fs::write(&path, jwt.to_string()).unwrap();
        let zone = load_zone_document_override(&path, &node_identity)
            .unwrap()
            .unwrap();
        assert_eq!(zone.id, node_identity.zone_did);
        assert_eq!(zone.owner, node_identity.owner_did);

        let stranger: Jwk = serde_json::from_str(
            r#"{"kty":"OKP","crv":"Ed25519","x":"qJdNEtscIYwTo-I0K7iPEt_UZdBDRd4r16jdBfNR0tM"}"#,
        )
        .unwrap();
        assert!(load_zone_document_override(&path, &identity(stranger)).is_err());
        fs::write(&path, "{").unwrap();
        assert!(load_zone_document_override(&path, &node_identity).is_err());
        let _ = fs::remove_dir_all(&etc);
    }
}
