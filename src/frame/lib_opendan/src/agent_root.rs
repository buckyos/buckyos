//! The OpenDAN Loader's own files in an AgentRoot: which agent the
//! AgentRoot belongs to (`.meta/identity.json`) and what the agent package
//! installed into it (`.meta/rootfs_sync.json`).

use std::collections::BTreeMap;
use std::path::Path;

use ndn_lib::ObjId;
use serde::{Deserialize, Serialize};

use crate::error::{OpenDanError, Result};
use crate::fsutil::{read_marked_json_opt, read_schema_json_opt, FormatMark};

pub const IDENTITY_FILE: &str = ".meta/identity.json";
pub const ROOT_IDENTITY_SCHEMA: &str = "opendan.root_identity/1";
pub const SYNC_MANIFEST: &str = ".meta/rootfs_sync.json";
pub const SYNC_VERSION: u32 = 2;

/// The agent an AgentRoot belongs to. `agent_doc_object_id` is the
/// AgentDocument of its AgentSpec (`None` outside a zone): an agent deleted
/// and created again under the same name has a new one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootIdentity {
    pub schema: String,
    pub agent_did: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_doc_object_id: Option<ObjId>,
}

impl RootIdentity {
    pub fn new(agent_did: String, agent_doc_object_id: Option<ObjId>) -> Self {
        Self { schema: ROOT_IDENTITY_SCHEMA.to_string(), agent_did, agent_doc_object_id }
    }

    pub fn same_agent(&self, other: &RootIdentity) -> bool {
        self.agent_did == other.agent_did
            && match (&self.agent_doc_object_id, &other.agent_doc_object_id) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
    }
}

/// `.meta/identity.json` of `agent_root`; `None`: there is none.
pub fn read_root_identity(agent_root: &Path) -> Result<Option<RootIdentity>> {
    read_schema_json_opt(&agent_root.join(IDENTITY_FILE), ROOT_IDENTITY_SCHEMA, OpenDanError::Other)
}

/// Which package of the template a file of the AgentRoot came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Agent,
    AgentSkills,
}

/// `.meta/rootfs_sync.json`: the files the agent package installed, by
/// AgentRoot-relative path.
#[derive(Debug, Serialize, Deserialize)]
pub struct SyncManifest {
    pub version: u32,
    pub files: BTreeMap<String, SyncEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncEntry {
    pub source_sha256: String,
    pub installed_sha256: String,
    pub origin: Origin,
}

impl SyncManifest {
    pub fn empty() -> Self {
        Self { version: SYNC_VERSION, files: BTreeMap::new() }
    }
}

/// The sync manifest at `path`; `None`: there is none. Another `version`
/// is a pre-release build's; damaged JSON is [`OpenDanError::Json`].
pub fn read_sync_manifest(path: &Path) -> Result<Option<SyncManifest>> {
    read_marked_json_opt(path, FormatMark::Version(SYNC_VERSION as u64), OpenDanError::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_files_carry_their_schema() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_root_identity(dir.path()).unwrap().is_none());
        std::fs::create_dir_all(dir.path().join(".meta")).unwrap();
        let identity = RootIdentity::new("did:bns:jarvis".into(), None);
        crate::fsutil::atomic_replace_json(&dir.path().join(IDENTITY_FILE), &identity).unwrap();
        assert_eq!(read_root_identity(dir.path()).unwrap(), Some(identity));
        std::fs::write(dir.path().join(IDENTITY_FILE), r#"{"agent_did":"did:bns:jarvis"}"#).unwrap();
        let err = read_root_identity(dir.path()).unwrap_err().to_string();
        assert!(err.contains("found no schema") && err.contains(crate::error::PRE_RELEASE_DATA_HINT), "{err}");
        std::fs::write(
            dir.path().join(IDENTITY_FILE),
            format!(r#"{{"schema":"{ROOT_IDENTITY_SCHEMA}","agent_did":"did:bns:jarvis","owner":"alice"}}"#),
        )
        .unwrap();
        assert!(matches!(read_root_identity(dir.path()), Err(OpenDanError::Json { .. })));
    }

    #[test]
    fn a_sync_manifest_of_another_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rootfs_sync.json");
        assert!(read_sync_manifest(&path).unwrap().is_none());
        std::fs::write(&path, r#"{"version":2,"files":{"role.md":{"source_sha256":"a","installed_sha256":"a","origin":"agent"}}}"#).unwrap();
        assert_eq!(read_sync_manifest(&path).unwrap().unwrap().files["role.md"].origin, Origin::Agent);
        std::fs::write(&path, r#"{"version":1,"files":{}}"#).unwrap();
        let err = read_sync_manifest(&path).unwrap_err().to_string();
        assert!(err.contains("found version 1, expected version 2") && err.contains(crate::error::PRE_RELEASE_DATA_HINT), "{err}");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(matches!(read_sync_manifest(&path), Err(OpenDanError::Json { .. })));
    }
}
