use std::collections::{BTreeMap, BTreeSet, HashMap};

use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::DecodingKey;
use serde::{Deserialize, Serialize};

use crate::error::{invalid, Result};
use crate::item::validate_name;

/// Local layers sit at 900 / 1000, so publishers stay below them.
pub const MAX_PUBLISHER_TRUST: i32 = 899;
pub const ANY_DOMAIN: &str = "*";
pub const UNKNOWN_PUBLISHER_TRUST: i32 = -1;
pub const OFFICIAL_PUBLISHER_TRUST: i32 = 100;
pub const OFFICIAL_PUBLISHERS: [&str; 2] = ["did:web:buckyos.org", "did:bns:buckyos"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherKey {
    pub kid: String,
    pub jwk: Jwk,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherTrust {
    pub did: String,
    #[serde(default)]
    pub keys: Vec<PublisherKey>,
    #[serde(default)]
    pub trust: BTreeMap<String, i32>,
}

impl PublisherTrust {
    pub fn trust_for(&self, domain: &str) -> i32 {
        self.trust
            .get(domain)
            .or_else(|| self.trust.get(ANY_DOMAIN))
            .copied()
            .unwrap_or(UNKNOWN_PUBLISHER_TRUST)
            .min(MAX_PUBLISHER_TRUST)
    }

    pub fn validate(&self) -> Result<()> {
        if !name_lib::is_did(&self.did)
            || self
                .did
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(invalid(format!("`{}` is not a DID", self.did)));
        }
        let mut kids = BTreeSet::new();
        for key in &self.keys {
            if key.kid.trim().is_empty() || key.kid.chars().any(|c| c.is_control()) {
                return Err(invalid(format!("{}: empty or invalid kid", self.did)));
            }
            if !kids.insert(key.kid.as_str()) {
                return Err(invalid(format!(
                    "{}: duplicate kid `{}`",
                    self.did, key.kid
                )));
            }
            validate_ed25519_jwk(&key.jwk)
                .map_err(|e| invalid(format!("{} key `{}`: {e}", self.did, key.kid)))?;
        }
        for (domain, value) in &self.trust {
            if domain != ANY_DOMAIN {
                validate_name("trust domain", domain)?;
            }
            if *value > MAX_PUBLISHER_TRUST {
                return Err(invalid(format!(
                    "{}: trust {value} for `{domain}` exceeds {MAX_PUBLISHER_TRUST}",
                    self.did
                )));
            }
        }
        Ok(())
    }
}

fn validate_ed25519_jwk(jwk: &Jwk) -> std::result::Result<(), String> {
    name_lib::jwk_to_ed25519_pk(jwk).map_err(|e| e.to_string())?;
    DecodingKey::from_jwk(jwk).map_err(|e| e.to_string())?;
    Ok(())
}

pub trait TrustStore: Send + Sync {
    /// `trust[domain]`, else `trust["*"]`; an unknown DID is -1; < 0 means not allowed.
    fn trust(&self, did: &str, domain: &str) -> i32;
    /// The DID owning `kid` and its verification key.
    fn key(&self, kid: &str) -> Option<(String, DecodingKey)>;
}

/// Effective publisher list. A kid claimed by two DIDs is ambiguous and
/// resolves to nothing.
#[derive(Clone, Default)]
pub struct TrustTable {
    publishers: BTreeMap<String, PublisherTrust>,
    keys: HashMap<String, Option<(String, DecodingKey)>>,
    warnings: Vec<String>,
}

impl TrustTable {
    pub fn new(entries: impl IntoIterator<Item = PublisherTrust>) -> Self {
        let mut table = TrustTable::default();
        for entry in entries {
            table.publishers.insert(entry.did.clone(), entry);
        }
        let mut keys: HashMap<String, Option<(String, DecodingKey)>> = HashMap::new();
        let mut warnings = Vec::new();
        for entry in table.publishers.values() {
            for key in &entry.keys {
                let decoding = match DecodingKey::from_jwk(&key.jwk) {
                    Ok(k) => k,
                    Err(e) => {
                        warnings.push(format!("{} key `{}` ignored: {e}", entry.did, key.kid));
                        continue;
                    }
                };
                match keys.get(&key.kid) {
                    Some(Some((owner, _))) if owner != &entry.did => {
                        warnings.push(format!(
                            "kid `{}` is claimed by both {owner} and {}; it is ignored",
                            key.kid, entry.did
                        ));
                        keys.insert(key.kid.clone(), None);
                    }
                    Some(None) => {}
                    _ => {
                        keys.insert(key.kid.clone(), Some((entry.did.clone(), decoding)));
                    }
                }
            }
        }
        table.keys = keys;
        table.warnings = warnings;
        table
    }

    pub fn publishers(&self) -> impl Iterator<Item = &PublisherTrust> {
        self.publishers.values()
    }

    pub fn publisher(&self, did: &str) -> Option<&PublisherTrust> {
        self.publishers.get(did)
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

impl TrustStore for TrustTable {
    fn trust(&self, did: &str, domain: &str) -> i32 {
        self.publishers
            .get(did)
            .map(|p| p.trust_for(domain))
            .unwrap_or(UNKNOWN_PUBLISHER_TRUST)
    }

    fn key(&self, kid: &str) -> Option<(String, DecodingKey)> {
        self.keys.get(kid).cloned().flatten()
    }
}

/// Official publishers ship with the binary. Their keys are filled in when
/// operations hand them over.
pub fn default_publishers() -> Vec<PublisherTrust> {
    OFFICIAL_PUBLISHERS
        .iter()
        .map(|did| PublisherTrust {
            did: did.to_string(),
            keys: Vec::new(),
            trust: BTreeMap::from([(ANY_DOMAIN.to_string(), OFFICIAL_PUBLISHER_TRUST)]),
        })
        .collect()
}
