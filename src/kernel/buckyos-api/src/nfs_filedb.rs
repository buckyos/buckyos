//! Rows of the `kv` table in nfs-server's filedb.

use serde::{Deserialize, Serialize};

use crate::completed_install::pre_release_data;

/// The mount table, an [`NfsMountTable`].
pub const NFS_KV_MOUNTS: &str = "mounts";
/// Signs the tokens of share links: 32 bytes in hex.
pub const NFS_KV_SHARE_TOKEN_SECRET: &str = "share_token_secret";
/// Signs file handles: 32 bytes in hex.
pub const NFS_KV_HANDLE_KEY: &str = "handle_key";
/// `"1"` once the default ACLs of the zone-shared areas were written.
pub const NFS_KV_ACL_DEFAULTS_SEEDED: &str = "acl_defaults_seeded";
pub const NFS_MOUNT_TABLE_SCHEMA: &str = "buckyos.nfs_server.mounts.v1";

fn kv_area(key: &str) -> String {
    format!("nfs-server filedb kv '{key}'")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NfsMountTable {
    pub schema: String,
    pub mounts: Vec<NfsMountRecord>,
}

impl NfsMountTable {
    pub fn new(mounts: Vec<NfsMountRecord>) -> Self {
        Self {
            schema: NFS_MOUNT_TABLE_SCHEMA.to_string(),
            mounts,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let unreadable =
            |found: String| pre_release_data(kv_area(NFS_KV_MOUNTS), found, NFS_MOUNT_TABLE_SCHEMA);
        let value: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| unreadable(format!("invalid JSON ({e})")))?;
        let schema = value
            .get("schema")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if schema != NFS_MOUNT_TABLE_SCHEMA {
            return Err(unreadable(format!("schema '{schema}'")));
        }
        serde_json::from_value(value).map_err(|e| unreadable(format!("an unknown layout ({e})")))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NfsMountRecord {
    pub id: String,
    pub root: String,
    pub path: String,
    /// Canonical target address, without credentials.
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub created_by: String,
    pub created_at: i64,
}

/// `share_token_secret` or `handle_key`.
pub fn parse_nfs_kv_key(key: &str, raw: &str) -> Result<[u8; 32], String> {
    let unreadable = |found: String| pre_release_data(kv_area(key), found, "32 bytes in hex");
    let bytes = hex::decode(raw).map_err(|e| unreadable(format!("invalid hex ({e})")))?;
    bytes
        .try_into()
        .map_err(|bytes: Vec<u8>| unreadable(format!("{} bytes", bytes.len())))
}

pub fn check_nfs_kv_acl_defaults_seeded(raw: &str) -> Result<(), String> {
    if raw == "1" {
        Ok(())
    } else {
        Err(pre_release_data(
            kv_area(NFS_KV_ACL_DEFAULTS_SEEDED),
            format!("'{raw}'"),
            "'1'",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completed_install::PRE_RELEASE_DATA_HINT;

    #[test]
    fn the_mount_table_is_read_in_the_current_format_only() {
        let record = r#"{"id":"m1","root":"home","path":"alice/photo","target":"file:///disk/photos","created_by":"system","created_at":0}"#;
        let current = format!(r#"{{"schema":"{NFS_MOUNT_TABLE_SCHEMA}","mounts":[{record}]}}"#);
        assert_eq!(NfsMountTable::parse(&current).unwrap().mounts[0].id, "m1");
        let extra = record.replace(r#""created_at":0"#, r#""created_at":0,"label":"x""#);
        for old in [
            format!("[{record}]"),
            r#"{"schema":"buckyos.nfs_server.mounts.v0","mounts":[]}"#.to_string(),
            format!(r#"{{"schema":"{NFS_MOUNT_TABLE_SCHEMA}","mounts":[{extra}]}}"#),
        ] {
            let err = NfsMountTable::parse(&old).unwrap_err();
            assert!(err.contains(PRE_RELEASE_DATA_HINT), "{err}");
        }
    }

    #[test]
    fn keys_are_32_bytes_of_hex() {
        assert_eq!(
            parse_nfs_kv_key(NFS_KV_HANDLE_KEY, &"ab".repeat(32)).unwrap(),
            [0xab; 32]
        );
        for bad in ["zz".repeat(32), "ab".repeat(16)] {
            let err = parse_nfs_kv_key(NFS_KV_HANDLE_KEY, &bad).unwrap_err();
            assert!(err.contains(PRE_RELEASE_DATA_HINT), "{err}");
        }
        assert!(check_nfs_kv_acl_defaults_seeded("1").is_ok());
        assert!(check_nfs_kv_acl_defaults_seeded("true")
            .unwrap_err()
            .contains(PRE_RELEASE_DATA_HINT));
    }
}
