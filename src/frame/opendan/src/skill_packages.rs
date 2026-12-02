//! Skill packages (`.pikg` of type `agent_skills`) the owner installs from the Zone: the package is staged through
//! the Control Panel's front door (`apps.staging.finalize` returns its `content_obj_id`) and this service reads it
//! from the Zone's named store itself, checks it with the PIKG reader and assesses it (pikg types, §3.13). Only a
//! Zone administrator who is the Agent's owner installs one (pikg types, §3.7); a draft the Agent wrote is the owner's.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use buckyos_api::pikg::PikgReader;
use buckyos_api::pikg_trust::{PikgSourceKind, PikgSourceRecord, PikgTrust};
use libopendan::skills::{SkillPackage, MAX_SKILL_PIKG_BYTES};
use libopendan::OpenDanError;
use ndn_lib::ObjId;
use serde::Deserialize;
use serde_json::Value;

/// `pikg` of `skills.install_plan` / `skills.install`: a staged skill PIKG in the Zone's named store.
#[derive(Debug, Clone, Deserialize)]
pub struct PikgRef {
    /// The FileObject of the `.pikg` (`apps.staging.finalize` → `content_obj_id`).
    pub content_obj_id: String,
    /// sha256 of the whole file, hex (`sha256:` allowed).
    pub pikg_digest: String,
}

impl PikgRef {
    pub fn of(params: &Value) -> Result<Option<Self>, OpenDanError> {
        match params.get("pikg") {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone())
                .map(Some)
                .map_err(|e| OpenDanError::InvalidArgument(format!("param `pikg` is {{content_obj_id, pikg_digest}}: {e}"))),
        }
    }
}

/// Copies a staged `.pikg` (a FileObject) to a local file.
#[async_trait]
pub trait PikgFetcher: Send + Sync {
    async fn fetch(&self, content_obj_id: &ObjId, dest: &Path) -> Result<(), OpenDanError>;
}

/// The Zone's named store, read as this Agent's runtime (`/ndm/proxy/v1` of the node's gateway: an Agent reads any
/// object when its owner may, and only an administrator installs a package).
pub struct ZonePikgs;

#[async_trait]
impl PikgFetcher for ZonePikgs {
    async fn fetch(&self, content_obj_id: &ObjId, dest: &Path) -> Result<(), OpenDanError> {
        let unavailable = |e: String| OpenDanError::Other(format!("the skill package {content_obj_id} is not readable from the Zone's named store: {e}"));
        let runtime = buckyos_api::get_buckyos_api_runtime().map_err(|e| unavailable(e.to_string()))?;
        let store = runtime.get_named_store().await.map_err(|e| unavailable(e.to_string()))?;
        let (reader, size) = store.open_reader(content_obj_id, None).await.map_err(|e| unavailable(e.to_string()))?;
        if size > MAX_SKILL_PIKG_BYTES {
            return Err(too_large(size));
        }
        let mut file = tokio::fs::File::create(dest).await.map_err(|e| OpenDanError::io(dest, e))?;
        let copied = tokio::io::copy(&mut tokio::io::AsyncReadExt::take(reader, MAX_SKILL_PIKG_BYTES + 1), &mut file)
            .await
            .map_err(|e| unavailable(e.to_string()))?;
        if copied > MAX_SKILL_PIKG_BYTES {
            return Err(too_large(copied));
        }
        tokio::io::AsyncWriteExt::flush(&mut file).await.map_err(|e| OpenDanError::io(dest, e))
    }
}

fn too_large(size: u64) -> OpenDanError {
    OpenDanError::InvalidArgument(format!("a skill package is at most {MAX_SKILL_PIKG_BYTES} bytes; this one is {size}"))
}

/// A scratch directory of one read, removed when it goes.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Read, check and assess a staged skill PIKG. `installer` is the user the levels are assessed for (who a "friend" is).
pub async fn read(fetcher: &dyn PikgFetcher, pikg: &PikgRef, source: PikgSourceRecord, installer: Option<&str>) -> Result<SkillPackage, OpenDanError> {
    let invalid = |e: String| OpenDanError::InvalidArgument(format!("skill package: {e}"));
    let obj = ObjId::new(&pikg.content_obj_id).map_err(|e| invalid(format!("content_obj_id: {e}")))?;
    if !obj.is_file_object() {
        return Err(invalid(format!("content_obj_id `{obj}` is not a FileObject")));
    }
    let scratch = Scratch(std::env::temp_dir().join(format!("opendan-pikg-{}", libopendan::ids::new_runner_id())));
    std::fs::create_dir_all(&scratch.0).map_err(|e| OpenDanError::io(&scratch.0, e))?;
    let file = scratch.0.join("package.pikg");
    fetcher.fetch(&obj, &file).await?;
    let reader = PikgReader::open(&file, Some(&pikg.pikg_digest)).await.map_err(|e| invalid(e.to_string()))?;
    let trust = trust_of(&reader, source.kind, installer).await?;
    libopendan::skills::read_pikg(&reader, &scratch.0.join("payload"), trust, source).await
}

/// The levels of pikg types §3.13 for a skill package (a text that guides an Agent): who signed it is looked up among
/// the Zone's users, the installer's contacts and the built-in publishers.
async fn trust_of(reader: &PikgReader, source: PikgSourceKind, installer: Option<&str>) -> Result<PikgTrust, OpenDanError> {
    buckyos_api::pikg_trust::assess_reader(reader, source, installer.unwrap_or_default())
        .await
        .map_err(|e| OpenDanError::InvalidArgument(format!("skill package: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGED: &str = "cyfile:4b2c8a1f00000000000000000000000000000000000000000000000000000000";

    fn sample() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/skills_pikg_sample/dapp_dist/hello-skills-0.1.0.pikg")
    }

    /// The staged object is a copy of a local file.
    struct LocalPikgs(PathBuf);

    #[async_trait]
    impl PikgFetcher for LocalPikgs {
        async fn fetch(&self, content_obj_id: &ObjId, dest: &Path) -> Result<(), OpenDanError> {
            assert_eq!(content_obj_id.to_string(), STAGED);
            std::fs::copy(&self.0, dest).map(|_| ()).map_err(|e| OpenDanError::io(dest, e))
        }
    }

    fn digest() -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(std::fs::read(sample()).unwrap()))
    }

    #[tokio::test]
    async fn a_staged_skill_pikg_is_read_checked_and_assessed_here() {
        let fetcher = LocalPikgs(sample());
        let source = PikgSourceRecord { kind: PikgSourceKind::ZoneFile, note: Some("from Downloads".into()), ..Default::default() };
        let reference = PikgRef { content_obj_id: STAGED.into(), pikg_digest: digest() };
        let package = read(&fetcher, &reference, source.clone(), None).await.unwrap();
        assert_eq!((package.package.as_str(), package.version.as_str()), ("hello-skills", "0.1.0"));
        let facts = package.pikg.unwrap();
        assert_eq!(facts.app_id, "hello-skills.devtest.bns.did");
        assert_eq!(facts.pikg_digest, format!("sha256:{}", digest()));
        assert_eq!(facts.source, source);
        assert_eq!(facts.trust.security_level, buckyos_api::pikg_trust::PikgSecurityLevel::Unsigned);
        assert_eq!(facts.trust.risk_level, buckyos_api::pikg_trust::PikgRiskLevel::Medium);

        let other = PikgRef { content_obj_id: STAGED.into(), pikg_digest: "00".repeat(32) };
        assert!(read(&fetcher, &other, PikgSourceRecord::default(), None).await.unwrap_err().to_string().contains("digest mismatch"));
        let chunk = PikgRef { content_obj_id: "mix256:00".into(), pikg_digest: digest() };
        assert!(read(&fetcher, &chunk, PikgSourceRecord::default(), None).await.is_err(), "only a FileObject is a staged package");
        assert!(PikgRef::of(&serde_json::json!({ "pikg": { "content_obj_id": STAGED } })).is_err(), "the digest is part of the reference");
        assert!(PikgRef::of(&serde_json::json!({ "draft": "x" })).unwrap().is_none());
    }
}
