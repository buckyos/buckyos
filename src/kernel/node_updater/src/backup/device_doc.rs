//! Whether a node runs containers is in the device document the owner signed at
//! activation (`support_container`); the scheduler places Apps by it. A backup
//! restored onto another edition (full <-> Lite) gets the document signed again
//! by the owner at import: only `support_container` and `iat` change.
use super::*;
use anyhow::ensure;
use name_lib::{DIDDocumentTrait, DeviceDocument, EncodedDocument, DID};

fn paths(root: &Path, security: &Path, device: &str) -> Result<buckyos_api::DeviceIdentityPaths> {
    let did = DID::from_str(device).map_err(|e| anyhow::anyhow!("device DID {device}: {e}"))?;
    let roots = name_client::IdentityRoots::new(root.join("local").join("identity"), security.to_path_buf());
    buckyos_api::device_identity_paths_for_roots(&roots, &did).map_err(anyhow::Error::msg)
}

fn owner_key(manifest: &Manifest) -> Result<jsonwebtoken::DecodingKey> {
    let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(manifest.owner.public_key.clone())?;
    Ok(jsonwebtoken::DecodingKey::from_jwk(&jwk)?)
}

/// The device document in the backup, verified with the owner key.
pub fn in_backup(backup: &Path, manifest: &Manifest) -> Result<DeviceDocument> {
    let payload = backup.join(PAYLOAD);
    let path = paths(&payload, &payload.join("security"), &manifest.device.did)?.device_doc_jwt;
    let jwt = fs::read_to_string(&path).context("the backup has no device document")?;
    let doc = DeviceDocument::decode(&EncodedDocument::from_str(jwt.trim().to_string())?, Some(&owner_key(manifest)?))
        .map_err(|e| refuse("owner_mismatch", format!("the device document is not signed by the owner: {e}")))?;
    ensure!(doc.id.to_string() == manifest.device.did, "the device document is for another device");
    Ok(doc)
}

/// What the owner signs so that this node's edition can run the backup's Apps,
/// or `None` when the document already fits.
pub fn to_sign(backup: &Path, manifest: &Manifest, root: &Path) -> Result<Option<Value>> {
    let Ok(product) = buckyos_api::ProductProfile::load_installed(root) else {
        return Ok(None);
    };
    let mut doc = in_backup(backup, manifest)?;
    if doc.support_container == product.container_enabled() {
        return Ok(None);
    }
    doc.support_container = product.container_enabled();
    doc.iat = doc.iat.max(now());
    Ok(Some(serde_json::to_value(doc)?))
}

/// The owner's new document: the backup's, with only `support_container` set
/// for this node and a later `iat`.
pub fn check_signed(jwt: &str, backup: &Path, manifest: &Manifest, root: &Path) -> Result<DeviceDocument> {
    let original = in_backup(backup, manifest)?;
    let want = buckyos_api::ProductProfile::load_installed(root)
        .map_err(anyhow::Error::msg)?
        .container_enabled();
    let signed = DeviceDocument::decode(&EncodedDocument::from_str(jwt.trim().to_string())?, Some(&owner_key(manifest)?))
        .map_err(|e| refuse("owner_mismatch", format!("the new device document is not signed by the owner: {e}")))?;
    let mut expected = original.clone();
    expected.support_container = want;
    expected.iat = signed.iat;
    if signed != expected || signed.iat < original.iat {
        return Err(refuse(
            "owner_mismatch",
            "the new device document changes more than whether this node runs containers",
        ));
    }
    Ok(signed)
}

/// Put the new document where the node reads it at boot (node_daemon registers
/// it in system-config every start) and in the start configuration.
pub fn install(root: &Path, security: &Path, manifest: &Manifest, jwt: &str, doc: &DeviceDocument) -> Result<()> {
    let p = paths(root, security, &manifest.device.did)?;
    write_atomic(&p.did_json, &serde_json::to_vec_pretty(doc)?)?;
    write_atomic(&p.device_doc_jwt, jwt.trim().as_bytes())?;
    let start = security.join("start_config.json");
    if let Ok(mut config) = read_json(&start) {
        if config.get("device_doc_jwt").is_some() {
            config["device_doc_jwt"] = jwt.trim().into();
            write_atomic(&start, &serde_json::to_vec_pretty(&config)?)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&start, fs::Permissions::from_mode(0o600))?;
            }
        }
    }
    Ok(())
}
