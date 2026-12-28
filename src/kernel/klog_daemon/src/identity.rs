use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const IDENTITY_VERSION: u32 = 1;
const IDENTITY_FILE: &str = "identity.json";
const LOCK_FILE: &str = ".klog.lock";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredIdentity {
    pub schema_version: u32,
    pub cluster_id: String,
    pub node_id: u64,
    pub bootstrap_node_id: u64,
    pub device_did: String,
    pub stores_ready: bool,
    pub initialized: bool,
}

pub struct IdentityGuard {
    directory: PathBuf,
    identity: StoredIdentity,
    _lock: File,
}

impl IdentityGuard {
    pub fn open(
        directory: &Path,
        cluster_id: &str,
        node_id: u64,
        bootstrap_node_id: u64,
        device_did: &str,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(directory).map_err(|e| format!("Create klog directory: {e}"))?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(LOCK_FILE))
            .map_err(|e| format!("Open klog directory lock: {e}"))?;
        lock.try_lock().map_err(|e| {
            format!(
                "Klog data directory is already in use: {}: {e}",
                directory.display()
            )
        })?;
        let path = directory.join(IDENTITY_FILE);
        let expected = StoredIdentity {
            schema_version: IDENTITY_VERSION,
            cluster_id: cluster_id.to_string(),
            node_id,
            bootstrap_node_id,
            device_did: device_did.to_string(),
            stores_ready: false,
            initialized: false,
        };
        let identity = match std::fs::read(&path) {
            Ok(bytes) => {
                let stored: StoredIdentity = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("Invalid klog identity at {}: {e}", path.display()))?;
                if stored.schema_version != IDENTITY_VERSION {
                    return Err(format!(
                        "Unsupported klog identity schema {}",
                        stored.schema_version
                    ));
                }
                if stored.device_did != device_did
                    || stored.cluster_id != cluster_id
                    || stored.node_id != node_id
                    || stored.bootstrap_node_id != bootstrap_node_id
                {
                    return Err(format!(
                        "Klog persistent identity mismatch: stored cluster_id={}, node_id={}, bootstrap_node_id={}; configured cluster_id={}, node_id={}, bootstrap_node_id={}",
                        stored.cluster_id,
                        stored.node_id,
                        stored.bootstrap_node_id,
                        cluster_id,
                        node_id,
                        bootstrap_node_id
                    ));
                }
                if stored.stores_ready {
                    for name in ["raft_log.rocks", "state_store.rocks"] {
                        if !directory
                            .join(name)
                            .join(if name == "state_store.rocks" {
                                "CURRENT_STATE"
                            } else {
                                "CURRENT"
                            })
                            .is_file()
                        {
                            return Err(format!(
                                "Missing initialized klog store {name}; refusing to recreate it"
                            ));
                        }
                    }
                }
                stored
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                for item in
                    std::fs::read_dir(directory).map_err(|e| format!("Read klog directory: {e}"))?
                {
                    let item = item.map_err(|e| format!("Read klog directory entry: {e}"))?;
                    if item.file_name() != LOCK_FILE {
                        return Err("Missing klog identity in non-empty data directory; refusing to adopt existing state".into());
                    }
                }
                expected
            }
            Err(error) => return Err(format!("Read klog identity: {error}")),
        };
        let guard = Self {
            directory: directory.to_path_buf(),
            identity,
            _lock: lock,
        };
        if !path.exists() {
            guard.save()?;
        }
        Ok(guard)
    }

    fn save(&self) -> Result<(), String> {
        let pending = self.directory.join(".identity.pending");
        let bytes = serde_json::to_vec_pretty(&self.identity)
            .map_err(|e| format!("Encode klog identity: {e}"))?;
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&pending)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            std::fs::rename(&pending, self.directory.join(IDENTITY_FILE))?;
            #[cfg(unix)]
            File::open(&self.directory)?.sync_all()?;
            Ok(())
        })();
        result.map_err(|e| format!("Persist klog identity: {e}"))
    }

    pub fn mark_stores_ready(&mut self) -> Result<(), String> {
        if !self.identity.stores_ready {
            self.identity.stores_ready = true;
            self.save()?;
        }
        Ok(())
    }

    pub fn was_initialized(&self) -> bool {
        self.identity.initialized
    }

    pub fn mark_initialized(&mut self) -> Result<(), String> {
        if !self.identity.initialized {
            self.identity.initialized = true;
            self.save()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory() -> PathBuf {
        std::env::temp_dir().join(format!(
            "klog_identity_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ))
    }

    #[test]
    fn identity_reopen_mismatch_and_lock() -> Result<(), String> {
        let path = directory();
        let first = IdentityGuard::open(&path, "cluster-a", 1, 1, "did:dev:test")?;
        assert!(IdentityGuard::open(&path, "cluster-a", 1, 1, "did:dev:test").is_err());
        drop(first);
        for (cluster, node, bootstrap) in [
            ("cluster-b", 1, 1),
            ("cluster-a", 2, 1),
            ("cluster-a", 1, 2),
        ] {
            assert!(IdentityGuard::open(&path, cluster, node, bootstrap, "did:dev:test").is_err());
        }
        drop(IdentityGuard::open(
            &path,
            "cluster-a",
            1,
            1,
            "did:dev:test",
        )?);
        std::fs::remove_dir_all(path).unwrap();
        Ok(())
    }

    #[test]
    fn missing_corrupt_or_unknown_identity_is_not_adopted() -> Result<(), String> {
        let path = directory();
        drop(IdentityGuard::open(
            &path,
            "cluster-a",
            1,
            1,
            "did:dev:test",
        )?);
        std::fs::write(path.join("preserve"), "existing data").unwrap();
        std::fs::remove_file(path.join(IDENTITY_FILE)).unwrap();
        assert!(IdentityGuard::open(&path, "cluster-a", 1, 1, "did:dev:test").is_err());
        for raw in [
            "not json",
            r#"{"schema_version":999,"cluster_id":"cluster-a","node_id":1,"bootstrap_node_id":1,"device_did":"did:dev:test","stores_ready":false,"initialized":false}"#,
        ] {
            std::fs::write(path.join(IDENTITY_FILE), raw).unwrap();
            assert!(IdentityGuard::open(&path, "cluster-a", 1, 1, "did:dev:test").is_err());
            assert_eq!(
                std::fs::read_to_string(path.join("preserve")).unwrap(),
                "existing data"
            );
        }
        std::fs::remove_dir_all(path).unwrap();
        Ok(())
    }

    #[test]
    fn initialized_storage_loss_fails_closed() -> Result<(), String> {
        let path = directory();
        let mut guard = IdentityGuard::open(&path, "cluster-a", 1, 1, "did:dev:test")?;
        for name in ["raft_log.rocks", "state_store.rocks"] {
            std::fs::create_dir(path.join(name)).unwrap();
            std::fs::write(
                path.join(name).join(if name == "state_store.rocks" {
                    "CURRENT_STATE"
                } else {
                    "CURRENT"
                }),
                "manifest",
            )
            .unwrap();
        }
        guard.mark_stores_ready()?;
        guard.mark_initialized()?;
        drop(guard);
        assert!(IdentityGuard::open(&path, "cluster-a", 1, 1, "did:dev:test")?.was_initialized());
        std::fs::remove_dir_all(path.join("raft_log.rocks")).unwrap();
        assert!(IdentityGuard::open(&path, "cluster-a", 1, 1, "did:dev:test").is_err());
        assert!(!path.join("raft_log.rocks").exists());
        std::fs::remove_dir_all(path).unwrap();
        Ok(())
    }
}
