//! Skill packages (`.pikg` of type `agent_skills`) installed from the Zone: the package is staged through the Control
//! Panel's front door (`apps.staging.finalize` returns its `content_obj_id`) and this service reads it from the
//! Zone's named store itself, checks it with the PIKG reader and assesses it (pikg types, §3.13). Who installs or
//! removes one (rule A): the Agent's owner, a Zone administrator, or a read-write Agent of that owner acting for them
//! — on itself or on another of the owner's Agents — when the package's risk level is not high. A read-only Agent
//! never does. A draft the Agent wrote, and a directory, are the owner's.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use buckyos_api::pikg::PikgReader;
use buckyos_api::pikg_trust::{
    assess, classify_signer_resolving, PikgRiskLevel, PikgSecurityLevel, PikgSourceKind, PikgSourceRecord, PikgTrust, SignerDirectory,
};
use buckyos_api::PikgActorKind;
use libopendan::protocol::SkillInstallRecord;
use libopendan::skills::{SkillFinding, SkillPackage, MAX_SKILL_PIKG_BYTES};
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

/// Who a package's signer is to an installer (pikg types §3.13): the Zone's publisher trust table, its users and
/// their Agents, the installer's contacts.
#[async_trait]
pub trait SignerLookup: Send + Sync {
    async fn directory(&self, installer: &str) -> SignerDirectory;
}

/// The Zone's, read as this Agent's runtime (what it may not read is left out, which only lowers a level).
pub struct ZoneSigners;

#[async_trait]
impl SignerLookup for ZoneSigners {
    async fn directory(&self, installer: &str) -> SignerDirectory {
        buckyos_api::pikg_trust::signer_directory_for(installer).await
    }
}

/// Read, check and assess a staged skill PIKG. `installer` is the user the levels are assessed for (who a "friend" is);
/// `actor` who installs it (an Agent rates a package nobody here signed as coming from outside).
pub async fn read(
    fetcher: &dyn PikgFetcher,
    signers: &dyn SignerLookup,
    pikg: &PikgRef,
    source: PikgSourceRecord,
    installer: Option<&str>,
    actor: PikgActorKind,
) -> Result<SkillPackage, OpenDanError> {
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
    let trust = trust_of(&reader, signers, source.kind, installer, actor).await;
    libopendan::skills::read_pikg(&reader, &scratch.0.join("payload"), trust, source).await
}

/// The levels of pikg types §3.13 for a skill package (a text that guides an Agent): who signed it is looked up in the
/// Zone's publisher trust table, among the Zone's users and their Agents, and the installer's contacts (as the front
/// door does, `classify_signer_resolving`); the risk is the one of the actor who installs it.
async fn trust_of(reader: &PikgReader, signers: &dyn SignerLookup, source: PikgSourceKind, installer: Option<&str>, actor: PikgActorKind) -> PikgTrust {
    let inspection = reader.inspection();
    let (level, trusted_by) = match inspection.signature.as_ref() {
        None => (PikgSecurityLevel::Unsigned, None),
        Some(signer) => {
            let directory = signers.directory(installer.unwrap_or_default()).await;
            classify_signer_resolving(Some(signer), &inspection.app_doc.controller.to_string(), directory).await
        }
    };
    assess(&inspection.app_doc, false, level, inspection.signature.clone(), source)
        .with_trusted_by(trusted_by)
        .for_actor(actor)
}

/// A refusal of an Agent's install of a skill package nobody here signed gets the way out: the Agent signs what it
/// wrote (`buckyos pikg sign <pikg> --as-agent`) and installs the signed file.
pub fn with_signing_hint(refusal: Refusal, trust: Option<&PikgTrust>) -> Refusal {
    if refusal.code != "password_required" || !trust.is_some_and(|t| t.counted_as_outside) {
        return refusal;
    }
    Refusal {
        message: format!(
            "{} Nobody this Zone knows signed it, so a skill package an Agent installs counts as coming from outside. If you wrote it, sign it first (`buckyos pikg sign <pikg> --as-agent`) and install the signed file",
            refusal.message
        ),
        ..refusal
    }
}

/// An Agent of the owner calling with its runtime's own identity, acting for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActingAgent {
    /// The Agent's DID, recorded as `acting_agent` of what it installs.
    pub did: String,
    /// Read-only, or its permission record cannot be found.
    pub read_only: bool,
}

/// Why an Agent may not install or remove a skill package; `code` is the installer's (`[install:<code>]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl Refusal {
    pub fn error(&self) -> OpenDanError {
        OpenDanError::Forbidden(format!("[install:{}] {}", self.code, self.message))
    }

    /// The same refusal in an install plan, before anything is asked.
    pub fn blocker(&self, place: &str) -> SkillFinding {
        SkillFinding { code: self.code.to_string(), level: "error".into(), place: place.to_string(), note: self.message.clone() }
    }
}

/// Rule A for an Agent installing or removing a skill package (`what`: "installing <AppId> <version>", "removing
/// <AppId>"): a read-write Agent of a Zone administrator does it for its owner, on itself or on another of the
/// owner's Agents, when the package's risk level is not high. `risk` `None` — no package level: a directory, a draft,
/// a skill installed without a PIKG — counts as high. What an Agent may not do is the owner's, who confirms it
/// themselves.
pub fn agent_may(agent: &ActingAgent, owner: &str, owner_admin: bool, risk: Option<PikgRiskLevel>, what: &str) -> Result<(), Refusal> {
    if agent.read_only {
        return Err(Refusal {
            code: "session_not_allowed",
            message: format!(
                "{what}: {} is a read-only Agent; it installs and removes no skill package, on itself or on another Agent. {owner} or one of their read-write Agents does",
                agent.did
            ),
        });
    }
    if !owner_admin {
        return Err(Refusal {
            code: "admin_required",
            message: format!("{what}: {owner} is not a Zone administrator; only an administrator, or their Agent, installs or removes a skill package"),
        });
    }
    let level = match risk {
        Some(PikgRiskLevel::Low | PikgRiskLevel::Medium) => return Ok(()),
        Some(PikgRiskLevel::High) => "its risk level is high",
        None => "it has no package risk level (a directory, a draft, or skills installed without a PIKG), which counts as high",
    };
    Err(Refusal {
        code: "password_required",
        message: format!(
            "{what}: {level}, so an Agent does not do it on its own. Ask {owner} to confirm with their password: they open the .pikg in Files (the installer dialog), use the Agent's Skills page, or run `buckyos skill` signed in as themselves"
        ),
    })
}

/// The risk level recorded when installed skills came from a skill PIKG (rule 3), for a removal of those `matching`
/// (key `<kind>:<name>`, record): the highest of them, `None` when one came from no PIKG. `NotFound` when nothing
/// installed matches (`what` names the removal).
pub fn recorded_risk(root: &Path, matching: impl Fn(&str, &SkillInstallRecord) -> bool, what: &str) -> Result<Option<PikgRiskLevel>, OpenDanError> {
    let record = libopendan::skills::load_record(root)?;
    let mut risks = record.installed.iter().filter(|(k, r)| matching(k, r)).map(|(_, r)| r.pikg.as_ref().map(|p| p.risk_level)).peekable();
    if risks.peek().is_none() {
        return Err(OpenDanError::NotFound(format!("{what}: no installed skill matches")));
    }
    Ok(risks.try_fold(PikgRiskLevel::Low, |highest, r| r.map(|r| highest.max(r))))
}

#[cfg(test)]
pub(crate) mod test_pikgs {
    use super::*;

    pub const STAGED: &str = "cyfile:4b2c8a1f00000000000000000000000000000000000000000000000000000000";

    /// `test/skills_pikg_sample`: `hello-skills` 0.1.0, unsigned.
    pub fn sample() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/skills_pikg_sample/dapp_dist/hello-skills-0.1.0.pikg")
    }

    pub fn digest() -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(std::fs::read(sample()).unwrap()))
    }

    /// The sample signed by `did` with `pem` (what `buckyos pikg sign --as-agent` makes of it), written into `dir`; its
    /// path and digest.
    pub async fn signed_sample(dir: &Path, did: &str, pem: &str) -> (PathBuf, String) {
        use sha2::{Digest, Sha256};
        let reader = PikgReader::open(&sample(), None).await.unwrap();
        let inspection = reader.inspection();
        let mut builder = buckyos_api::pikg::PikgBuilder::new().app_doc(&inspection.app_doc).unwrap();
        for value in inspection.package_meta.package_objects.values() {
            builder = builder.add_package_meta_value(value.clone()).unwrap().0;
        }
        for (digest, entry) in &inspection.package_meta.content_index {
            let payload = dir.join(&entry.path);
            reader.copy_content_to_file(digest, &payload).await.unwrap();
            builder = builder.add_payload_file(entry.sub_pkg_name.clone(), &payload).unwrap();
        }
        let path = dir.join("signed.pikg");
        builder.sign(did, pem).unwrap().write_to(&path).await.unwrap();
        let digest = hex::encode(Sha256::digest(std::fs::read(&path).unwrap()));
        (path, digest)
    }

    /// A Zone whose signer directory is fixed.
    pub struct FixedSigners(pub SignerDirectory);

    #[async_trait]
    impl SignerLookup for FixedSigners {
        async fn directory(&self, _installer: &str) -> SignerDirectory {
            self.0.clone()
        }
    }

    /// The staged object is a copy of a local file.
    pub struct LocalPikgs(pub PathBuf);

    #[async_trait]
    impl PikgFetcher for LocalPikgs {
        async fn fetch(&self, content_obj_id: &ObjId, dest: &Path) -> Result<(), OpenDanError> {
            assert_eq!(content_obj_id.to_string(), STAGED);
            std::fs::copy(&self.0, dest).map(|_| ()).map_err(|e| OpenDanError::io(dest, e))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_pikgs::*;
    use super::*;

    #[test]
    fn rule_a_for_an_agent_goes_by_its_mode_its_owner_and_the_risk_level() {
        use PikgRiskLevel::*;
        let writer = ActingAgent { did: "did:web:jarvis.test.buckyos.io".into(), read_only: false };
        let reader = ActingAgent { read_only: true, ..writer.clone() };
        let code = |r: Result<(), Refusal>| r.unwrap_err().code;
        assert!(agent_may(&writer, "alice", true, Some(Low), "installing x 1.0").is_ok());
        assert!(agent_may(&writer, "alice", true, Some(Medium), "installing x 1.0").is_ok());
        assert_eq!(code(agent_may(&writer, "alice", true, Some(High), "installing x 1.0")), "password_required");
        assert_eq!(code(agent_may(&writer, "alice", true, None, "removing x")), "password_required", "no package level counts as high");
        assert_eq!(code(agent_may(&writer, "alice", false, Some(Low), "installing x 1.0")), "admin_required");
        assert_eq!(code(agent_may(&reader, "alice", false, Some(Low), "installing x 1.0")), "session_not_allowed", "read-only, whoever the owner is");
        let refusal = agent_may(&writer, "alice", true, Some(High), "installing x 1.0").unwrap_err();
        assert!(refusal.error().to_string().starts_with("forbidden: [install:password_required] installing x 1.0: "), "{}", refusal.error());
        assert_eq!(refusal.blocker("x").code, "password_required");
    }

    #[tokio::test]
    async fn a_staged_skill_pikg_is_read_checked_and_assessed_here() {
        let fetcher = LocalPikgs(sample());
        let source = PikgSourceRecord { kind: PikgSourceKind::ZoneFile, note: Some("from Downloads".into()), ..Default::default() };
        let reference = PikgRef { content_obj_id: STAGED.into(), pikg_digest: digest() };
        let package = read(&fetcher, &ZoneSigners, &reference, source.clone(), None, PikgActorKind::Admin).await.unwrap();
        assert_eq!((package.package.as_str(), package.version.as_str()), ("hello-skills", "0.1.0"));
        let facts = package.pikg.unwrap();
        assert_eq!(facts.app_id, "hello-skills.devtest.bns.did");
        assert_eq!(facts.pikg_digest, format!("sha256:{}", digest()));
        assert_eq!(facts.source, source);
        assert_eq!(facts.trust.security_level, buckyos_api::pikg_trust::PikgSecurityLevel::Unsigned);
        assert_eq!(facts.trust.risk_level, buckyos_api::pikg_trust::PikgRiskLevel::Medium);

        // an Agent installing it: nobody here signed it, so it counts as from outside (high), and the refusal says how
        // to sign what it wrote
        let by_agent = read(&fetcher, &ZoneSigners, &reference, source.clone(), None, PikgActorKind::Agent).await.unwrap().pikg.unwrap();
        assert_eq!(by_agent.trust.risk_level, buckyos_api::pikg_trust::PikgRiskLevel::High);
        assert!(by_agent.trust.counted_as_outside);
        let writer = ActingAgent { did: "did:web:jarvis.test.buckyos.io".into(), read_only: false };
        let refusal = agent_may(&writer, "alice", true, Some(by_agent.trust.risk_level), "installing hello-skills 0.1.0").unwrap_err();
        let refusal = with_signing_hint(refusal, Some(&by_agent.trust));
        assert!(refusal.message.contains("buckyos pikg sign <pikg> --as-agent"), "{}", refusal.message);
        let plain = agent_may(&writer, "alice", true, None, "removing x").unwrap_err();
        assert!(!with_signing_hint(plain, Some(&facts.trust)).message.contains("pikg sign"), "a person's assessment needs no signature");

        let other = PikgRef { content_obj_id: STAGED.into(), pikg_digest: "00".repeat(32) };
        assert!(read(&fetcher, &ZoneSigners, &other, PikgSourceRecord::default(), None, PikgActorKind::Admin).await.unwrap_err().to_string().contains("digest mismatch"));
        let chunk = PikgRef { content_obj_id: "mix256:00".into(), pikg_digest: digest() };
        assert!(read(&fetcher, &ZoneSigners, &chunk, PikgSourceRecord::default(), None, PikgActorKind::Admin).await.is_err(), "only a FileObject is a staged package");
        assert!(PikgRef::of(&serde_json::json!({ "pikg": { "content_obj_id": STAGED } })).is_err(), "the digest is part of the reference");
        assert!(PikgRef::of(&serde_json::json!({ "draft": "x" })).unwrap().is_none());
    }
}
