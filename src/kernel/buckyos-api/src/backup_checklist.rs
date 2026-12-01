//! Restore acceptance list (notepads/buckyos-app-backup-restore-todo.md §3.11). Each
//! service that publishes addresses lists them offline from its own data; `node_updater
//! export` writes the list into the backup and `node_updater verify` requests every item
//! after a restore.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChecklistCategory {
    Share,
    Public,
    Ndn,
    Homestation,
    Aiws,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub category: ChecklistCategory,
    /// Absolute `https://<host>/<path>` as visitors use it.
    pub url: String,
    pub expect: ChecklistExpect,
    /// What the address is for a person reading a failure: file name, share id, user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistExpect {
    /// False for an address that was already unusable when exported (expired or
    /// revoked share). It is recorded and not requested.
    pub available: bool,
    /// Accepted HTTP status codes; empty means 200.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status: Vec<u16>,
    /// Exact body length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// JSON pointer (RFC 6901) into the response body -> expected value.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub json: BTreeMap<String, serde_json::Value>,
    /// Why an unavailable address is unavailable, or anything else a reader needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ChecklistExpect {
    pub fn ok() -> Self {
        Self {
            available: true,
            status: Vec::new(),
            size: None,
            json: BTreeMap::new(),
            note: None,
        }
    }

    pub fn gone(note: impl Into<String>) -> Self {
        Self {
            available: false,
            note: Some(note.into()),
            ..Self::ok()
        }
    }
}

/// What a service's offline lister reads.
pub struct ChecklistSource<'a> {
    /// The installation tree (or a backup payload). Read only: never open SQLite here,
    /// even read-only, because SQLite may create a `-shm` file next to it.
    pub root: &'a Path,
    /// Private copies of the databases the lister names, at the same relative paths
    /// under this directory together with their `-wal`/`-journal`. Safe to open.
    pub copies: &'a Path,
    /// The Zone host name, e.g. `alice.web3.buckyos.ai`.
    pub zone_host: &'a str,
    /// Unix seconds at export, to classify expired items.
    pub now: u64,
}
