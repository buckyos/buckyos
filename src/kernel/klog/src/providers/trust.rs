use crate::KNodeId;
use crate::auth::{KLogPrincipal, KLogRole, audience, decoding_key};
use jsonwebtoken::DecodingKey;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

const MAX_PRINCIPALS: usize = 10_000;
const MAX_DID_BYTES: usize = 1024;

pub struct TrustSnapshot {
    cluster_id: String,
    bootstrap_node_id: KNodeId,
    revision: u64,
    expires_at: Option<u64>,
    pub(crate) audience: String,
    principals: BTreeMap<String, (KLogPrincipal, DecodingKey)>,
}

impl TrustSnapshot {
    pub fn from_static_principals(
        cluster_id: &str,
        bootstrap_node_id: KNodeId,
        revision: u64,
        expires_at: Option<u64>,
        entries: &[KLogPrincipal],
    ) -> Result<Self, String> {
        if cluster_id.is_empty()
            || cluster_id.len() > MAX_DID_BYTES
            || entries.len() > MAX_PRINCIPALS
        {
            return Err("Invalid or oversized trust snapshot".into());
        }
        let mut principals = BTreeMap::new();
        let mut nodes = BTreeSet::new();
        for principal in entries {
            if principal.did.len() > MAX_DID_BYTES
                || principal.roles.is_empty()
                || principal.roles.contains(&KLogRole::Node) != principal.node_id.is_some()
            {
                return Err("Invalid principal roles, node binding or DID size".into());
            }
            let key = decoding_key(&principal.did)?;
            if let Some(id) = principal.node_id
                && (id == 0 || !nodes.insert(id))
            {
                return Err("Duplicate or invalid node identity in security.principals".into());
            }
            if principals
                .insert(principal.did.clone(), (principal.clone(), key))
                .is_some()
            {
                return Err("Duplicate DID in security.principals".into());
            }
        }
        if !principals
            .values()
            .any(|(p, _)| p.roles.contains(&KLogRole::Admin))
            || !nodes.contains(&bootstrap_node_id)
        {
            return Err(
                "Security configuration must authorize an administrator and the bootstrap node"
                    .into(),
            );
        }
        Ok(Self {
            cluster_id: cluster_id.into(),
            bootstrap_node_id,
            revision,
            expires_at,
            audience: audience(cluster_id, bootstrap_node_id),
            principals,
        })
    }

    pub fn cluster_id(&self) -> &str {
        &self.cluster_id
    }

    pub fn bootstrap_node_id(&self) -> KNodeId {
        self.bootstrap_node_id
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn ensure_valid(&self) -> Result<(), String> {
        if self
            .expires_at
            .is_some_and(|end| jsonwebtoken::get_current_timestamp() >= end)
        {
            return Err("Trust snapshot expired".into());
        }
        Ok(())
    }

    pub fn principal(&self, did: &str) -> Option<&KLogPrincipal> {
        self.principals.get(did).map(|(principal, _)| principal)
    }

    pub fn has_node(&self, id: KNodeId) -> bool {
        self.principals.values().any(|(p, _)| p.node_id == Some(id))
    }

    pub(crate) fn resolve(&self, did: &str) -> Option<&(KLogPrincipal, DecodingKey)> {
        self.principals.get(did)
    }
}

pub trait TrustProvider: Send + Sync {
    fn snapshot(&self) -> Result<Arc<TrustSnapshot>, String>;
}

pub struct InMemoryTrustProvider {
    current: RwLock<Arc<TrustSnapshot>>,
}

impl InMemoryTrustProvider {
    pub fn new(snapshot: TrustSnapshot) -> Self {
        Self {
            current: RwLock::new(Arc::new(snapshot)),
        }
    }

    pub fn publish(&self, snapshot: TrustSnapshot) -> Result<(), String> {
        snapshot.ensure_valid()?;
        let mut current = self
            .current
            .write()
            .map_err(|_| "Trust provider unavailable")?;
        if snapshot.cluster_id != current.cluster_id
            || snapshot.bootstrap_node_id != current.bootstrap_node_id
            || snapshot.revision <= current.revision
        {
            return Err("Trust scope changed or revision is stale".into());
        }
        *current = Arc::new(snapshot);
        Ok(())
    }
}

impl TrustProvider for InMemoryTrustProvider {
    fn snapshot(&self) -> Result<Arc<TrustSnapshot>, String> {
        let snapshot = self
            .current
            .read()
            .map_err(|_| "Trust provider unavailable")?
            .clone();
        snapshot.ensure_valid()?;
        Ok(snapshot)
    }
}
