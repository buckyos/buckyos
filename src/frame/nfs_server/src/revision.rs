//! Dir revision tokens (nfs_server.md §3.4).
//!
//! Dir revisions are lazily-created in-memory counters, encoded with a process
//! epoch so tokens never survive a restart looking valid. They are opaque
//! equality tokens only — documented deviation from I3. View/Collection/Group
//! revisions come from filedb generations and are encoded as "g-<n>".

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Canonical container key used for revision tracking.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ContainerKey {
    Root,
    Dir { root: String, rel: String },
    Node(i64),
    /// A directory inside an archive (never changes).
    Archive(String),
}

impl ContainerKey {
    pub fn canonical(&self) -> String {
        match self {
            ContainerKey::Root => "root".to_string(),
            ContainerKey::Dir { root, rel } => format!("dir:{}\u{0}{}", root, rel),
            ContainerKey::Node(id) => format!("node:{}", id),
            ContainerKey::Archive(key) => format!("archive:{}", key),
        }
    }
}

pub struct RevisionMgr {
    epoch: u64,
    counters: Mutex<HashMap<String, u64>>,
    server_rev: AtomicU64,
}

impl RevisionMgr {
    pub fn new() -> Self {
        RevisionMgr {
            epoch: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            counters: Mutex::new(HashMap::new()),
            server_rev: AtomicU64::new(1),
        }
    }

    /// The envelope's logical clock (NFSP §4.2): moves on with every change made or found.
    pub fn server_rev(&self) -> u64 {
        self.server_rev.load(Ordering::SeqCst)
    }

    /// A change that no dir revision records: a collection's entries, metadata.
    pub fn advance(&self) {
        self.server_rev.fetch_add(1, Ordering::SeqCst);
    }

    pub fn current(&self, key: &ContainerKey) -> String {
        if matches!(key, ContainerKey::Root) {
            return format!("root-{}", self.epoch);
        }
        let mut map = self.counters.lock().unwrap();
        let c = map.entry(key.canonical()).or_insert(1);
        format!("d-{}-{}", self.epoch, c)
    }

    pub fn bump(&self, key: &ContainerKey) -> String {
        self.advance();
        let mut map = self.counters.lock().unwrap();
        let c = map.entry(key.canonical()).or_insert(1);
        *c += 1;
        format!("d-{}-{}", self.epoch, c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_are_equality_tokens() {
        let m = RevisionMgr::new();
        let k = ContainerKey::Dir { root: "home".into(), rel: "a".into() };
        let r1 = m.current(&k);
        assert_eq!(m.current(&k), r1);
        let r2 = m.bump(&k);
        assert_ne!(r1, r2);
        assert_eq!(m.current(&k), r2);
        // Distinct dirs don't interfere; the key uses a NUL separator so
        // ("ho", "me/x") and ("home", "x") can't collide.
        let ka = ContainerKey::Dir { root: "ho".into(), rel: "me/x".into() };
        let kb = ContainerKey::Dir { root: "home".into(), rel: "x".into() };
        assert_ne!(ka.canonical(), kb.canonical());
    }
}
