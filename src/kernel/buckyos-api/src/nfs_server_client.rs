// nfs-server (NFSP v0 file service) service constants + settings schema.
// The service speaks plain HTTP/REST (see cyfs-ndn NamedFileSystem_Protocol_v0),
// not kRPC, so unlike repo/msg-center there is no RPC client wrapper here —
// clients use the TS NfspClient against /kapi/nfs-server.

use serde::{Deserialize, Serialize};

pub const NFS_SERVER_UNIQUE_ID: &str = "nfs-server";
pub const NFS_SERVER_SERVICE_NAME: &str = "nfs-server";
pub const NFS_SERVER_SERVICE_PORT: u16 = 4110;

pub const NFS_SERVER_SETTINGS_SCHEMA: &str = "buckyos.nfs_server.settings.v1";

/// `services/nfs-server/settings`. Seeded by the scheduler boot builder with
/// defaults (insert_json_if_absent, so user edits survive re-boot).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NfsServerSettings {
    pub schema: String,
    /// Reconciler scan interval in seconds; 0 disables the background loop.
    pub scan_interval_secs: u64,
    /// Enables `POST /nfs/v1/debug/*` (dev/test only).
    pub debug_api: bool,
    /// nfs-server is the Zone's named-store GC host; evicts unretained
    /// (class 0) objects and chunks. Every writer binds what it keeps into a
    /// bucket or holds a lease, so off is only for diagnosis.
    pub named_store_gc_evict: bool,
    /// Size limit of the Preview Pipeline cache (`preview-cache` bucket); least
    /// recently used results go first.
    pub preview_cache_mib: u64,
    /// Bytes per second all anonymous `/ndn/` responses of this server may send;
    /// token reads are not limited; 0 turns the limit off (bucket design D25).
    pub ndn_anonymous_bytes_per_sec: u64,
    /// What one app may keep in the `public-cache` bucket (bucket design D25).
    pub public_cache_app_mib: u64,
}

impl Default for NfsServerSettings {
    fn default() -> Self {
        NfsServerSettings {
            schema: NFS_SERVER_SETTINGS_SCHEMA.to_string(),
            scan_interval_secs: 30,
            debug_api: false,
            named_store_gc_evict: true,
            preview_cache_mib: 20 * 1024,
            ndn_anonymous_bytes_per_sec: 32 * 1024 * 1024,
            public_cache_app_mib: 4 * 1024,
        }
    }
}

impl NfsServerSettings {
    pub fn parse(raw: &str) -> Result<Self, String> {
        crate::completed_install::decode_marked_json("services/nfs-server/settings", raw, NFS_SERVER_SETTINGS_SCHEMA)
    }
}
