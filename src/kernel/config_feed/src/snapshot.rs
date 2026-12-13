use std::collections::{BTreeSet, HashSet};
use std::fmt;

use jsonwebtoken::{Algorithm, EncodingKey, Validation};
use ndn_lib::{named_obj_to_jwt, try_build_named_object_by_json, ObjId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{invalid, Result};
use crate::item::{
    obj_hash_hex, validate_id, validate_kind, validate_name, FeedItem, ItemHeader, ItemKey,
    OBJ_TYPE_ITEM, OBJ_TYPE_SNAPSHOT,
};
use crate::trust::TrustStore;

/// Snapshots and items whose `iat` is further ahead of the local clock are refused.
pub const MAX_FUTURE_SKEW_SECS: u64 = 24 * 3600;
pub const SNAPSHOT_FILE: &str = "snapshot.jwt";
pub const UNSIGNED_SNAPSHOT_FILE: &str = "snapshot.unsigned.json";
pub const ITEMS_DIR: &str = "items";
/// The compatibility version of a stream that does not name one.
pub const BASE_COMPAT_VERSION: u32 = 1;

pub(crate) fn default_compat_version() -> u32 {
    BASE_COMPAT_VERSION
}

pub(crate) fn is_base_compat_version(version: &u32) -> bool {
    *version == BASE_COMPAT_VERSION
}

/// The `compat` claim for a compatibility version: version 1 is never written.
pub(crate) fn compat_claim(compat_version: u32) -> Option<u32> {
    (compat_version != BASE_COMPAT_VERSION).then_some(compat_version)
}

fn present_compat<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<u32>, D::Error> {
    u32::deserialize(deserializer).map(Some)
}

fn validate_compat_claim(compat: Option<u32>) -> Result<()> {
    match compat {
        Some(version) if version <= BASE_COMPAT_VERSION => Err(invalid(format!(
            "compat {version} must be left out: only versions above {BASE_COMPAT_VERSION} are written"
        ))),
        _ => Ok(()),
    }
}

/// `v<N>` names the directory of compatibility version N under a namespace.
pub fn compat_dir_version(name: &str) -> Option<u32> {
    let digits = name.strip_prefix('v')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse().unwrap_or(u32::MAX))
}

/// Where a stream's snapshot lives under `<namespace>/`: `<channel>` for
/// compatibility version 1, `v<N>/<channel>` above it.
pub fn stream_path(compat_version: u32, channel: &str) -> String {
    if compat_version == BASE_COMPAT_VERSION {
        channel.to_string()
    } else {
        format!("v{compat_version}/{channel}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotEntry {
    pub kind: String,
    pub id: String,
    pub obj_id: ObjId,
    /// Relative to `<url>/<namespace>/`.
    pub path: String,
    pub iat: u64,
    pub schema_version: u32,
}

impl SnapshotEntry {
    pub fn for_item(item: &FeedItem) -> Self {
        SnapshotEntry {
            kind: item.header.kind.clone(),
            id: item.header.id.clone(),
            obj_id: item.obj_id.clone(),
            path: item_path(&item.obj_id),
            iat: item.header.iat,
            schema_version: item.header.schema_version,
        }
    }

    pub fn key(&self) -> ItemKey {
        ItemKey::new(self.kind.clone(), self.id.clone())
    }

    /// The header fields the snapshot promises must equal the object's.
    pub fn matches_header(&self, header: &ItemHeader) -> bool {
        self.kind == header.kind
            && self.id == header.id
            && self.iat == header.iat
            && self.schema_version == header.schema_version
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotClaims {
    pub publisher: String,
    pub namespace: String,
    pub channel: String,
    pub iat: u64,
    pub exp: u64,
    pub items: Vec<SnapshotEntry>,
    /// Compatibility version of the stream, left out for version 1.
    #[serde(
        default,
        deserialize_with = "present_compat",
        skip_serializing_if = "Option::is_none"
    )]
    pub compat: Option<u32>,
}

impl SnapshotClaims {
    pub fn compat_version(&self) -> u32 {
        self.compat.unwrap_or(BASE_COMPAT_VERSION)
    }

    pub fn with_compat_version(mut self, compat_version: u32) -> Self {
        self.compat = compat_claim(compat_version);
        self
    }

    pub fn obj_id(&self) -> Result<ObjId> {
        let value = serde_json::to_value(self).map_err(|e| invalid(e.to_string()))?;
        let (obj_id, _) = try_build_named_object_by_json(OBJ_TYPE_SNAPSHOT, &value)
            .map_err(|e| invalid(e.to_string()))?;
        Ok(obj_id)
    }

    pub fn is_expired(&self, now: u64) -> bool {
        self.exp <= now
    }

    pub fn validate_shape(&self) -> Result<()> {
        if !name_lib::is_did(&self.publisher) {
            return Err(invalid(format!(
                "publisher `{}` is not a DID",
                self.publisher
            )));
        }
        validate_name("namespace", &self.namespace)?;
        validate_name("channel", &self.channel)?;
        validate_compat_claim(self.compat)?;
        let mut keys = BTreeSet::new();
        for entry in &self.items {
            validate_kind(&entry.kind)?;
            validate_id(&entry.id)?;
            if entry.obj_id.obj_type != OBJ_TYPE_ITEM {
                return Err(invalid(format!(
                    "{}: obj_id type must be {OBJ_TYPE_ITEM}",
                    entry.key()
                )));
            }
            validate_relative_path(&entry.path)?;
            if !keys.insert(entry.key()) {
                return Err(invalid(format!("{} is listed more than once", entry.key())));
            }
        }
        Ok(())
    }
}

/// The part `config-feed build` writes; `sign` adds publisher, iat and exp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnsignedSnapshot {
    pub namespace: String,
    pub channel: String,
    pub items: Vec<SnapshotEntry>,
    #[serde(
        default,
        deserialize_with = "present_compat",
        skip_serializing_if = "Option::is_none"
    )]
    pub compat: Option<u32>,
}

impl UnsignedSnapshot {
    pub fn compat_version(&self) -> u32 {
        self.compat.unwrap_or(BASE_COMPAT_VERSION)
    }

    pub fn validate_compat(&self) -> Result<()> {
        validate_compat_claim(self.compat)
    }
}

pub fn item_file_name(obj_id: &ObjId) -> String {
    format!("{}.json", obj_hash_hex(obj_id))
}

pub fn item_path(obj_id: &ObjId) -> String {
    format!("{ITEMS_DIR}/{}", item_file_name(obj_id))
}

fn validate_relative_path(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.len() > 512
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains("//")
        || path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'));
    if bad {
        Err(invalid(format!(
            "item path `{path}` is not a safe relative path"
        )))
    } else {
        Ok(())
    }
}

pub fn build_snapshot(
    publisher: &str,
    namespace: &str,
    channel: &str,
    iat: u64,
    exp: u64,
    items: &[FeedItem],
) -> Result<SnapshotClaims> {
    let mut entries: Vec<SnapshotEntry> = items.iter().map(SnapshotEntry::for_item).collect();
    entries.sort_by_key(|a| a.key());
    for item in items {
        if item.header.namespace != namespace {
            return Err(invalid(format!(
                "{} belongs to namespace `{}`, not `{namespace}`",
                item.key(),
                item.header.namespace
            )));
        }
    }
    let claims = SnapshotClaims {
        publisher: publisher.to_string(),
        namespace: namespace.to_string(),
        channel: channel.to_string(),
        iat,
        exp,
        items: entries,
        compat: None,
    };
    claims.validate_shape()?;
    Ok(claims)
}

pub fn sign_snapshot(claims: &SnapshotClaims, key: &EncodingKey, kid: &str) -> Result<String> {
    claims.validate_shape()?;
    let value = serde_json::to_value(claims).map_err(|e| invalid(e.to_string()))?;
    named_obj_to_jwt(&value, key, Some(kid.to_string())).map_err(|e| invalid(e.to_string()))
}

#[derive(Debug, Clone)]
pub struct VerifiedSnapshot {
    pub claims: SnapshotClaims,
    pub obj_id: ObjId,
    pub kid: String,
    pub jwt: String,
}

/// Why a snapshot was refused. `publisher` is set only once the signing key
/// has been resolved through the trust table, so an unsigned claim cannot
/// pin a rejection on someone else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRejection {
    pub publisher: Option<String>,
    pub snapshot_iat: Option<u64>,
    pub reason: String,
}

impl fmt::Display for SnapshotRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.publisher {
            Some(did) => write!(f, "{did}: {}", self.reason),
            None => f.write_str(&self.reason),
        }
    }
}

fn reject(publisher: Option<&str>, iat: Option<u64>, reason: String) -> SnapshotRejection {
    SnapshotRejection {
        publisher: publisher.map(str::to_string),
        snapshot_iat: iat,
        reason,
    }
}

fn parse_claims(value: Value) -> std::result::Result<(SnapshotClaims, ObjId), String> {
    let (obj_id, _) =
        try_build_named_object_by_json(OBJ_TYPE_SNAPSHOT, &value).map_err(|e| e.to_string())?;
    let claims: SnapshotClaims =
        serde_json::from_value(value).map_err(|e| format!("invalid snapshot claims: {e}"))?;
    claims.validate_shape().map_err(|e| e.to_string())?;
    Ok((claims, obj_id))
}

/// Client-side verification (TODO §3.4 step 2 plus the clock check). `exp`
/// is not enforced: an expired snapshot is still valid data.
pub fn verify_snapshot(
    jwt: &str,
    trust: &dyn TrustStore,
    namespace: &str,
    channel: Option<&str>,
    compat_version: u32,
    now: u64,
) -> std::result::Result<VerifiedSnapshot, SnapshotRejection> {
    let jwt = jwt.trim();
    let header = jsonwebtoken::decode_header(jwt)
        .map_err(|e| reject(None, None, format!("not a JWT: {e}")))?;
    if header.alg != Algorithm::EdDSA {
        return Err(reject(
            None,
            None,
            format!("algorithm {:?} is not EdDSA", header.alg),
        ));
    }
    let kid = header
        .kid
        .ok_or_else(|| reject(None, None, "JWT header has no kid".to_string()))?;
    let (key_did, key) = trust
        .key(&kid)
        .ok_or_else(|| reject(None, None, format!("kid `{kid}` is not in the trust table")))?;

    let mut validation = Validation::new(Algorithm::EdDSA);
    validation.validate_exp = false;
    validation.validate_nbf = false;
    validation.validate_aud = false;
    validation.required_spec_claims = HashSet::new();
    let decoded = jsonwebtoken::decode::<Value>(jwt, &key, &validation).map_err(|e| {
        reject(
            Some(&key_did),
            None,
            format!("signature check with kid `{kid}` failed: {e}"),
        )
    })?;
    let (claims, obj_id) =
        parse_claims(decoded.claims).map_err(|e| reject(Some(&key_did), None, e))?;
    let iat = Some(claims.iat);
    if claims.publisher != key_did {
        return Err(reject(
            Some(&key_did),
            iat,
            format!(
                "kid `{kid}` belongs to {key_did} but the snapshot claims publisher {}",
                claims.publisher
            ),
        ));
    }
    let trust_value = trust.trust(&key_did, namespace);
    if trust_value < 0 {
        return Err(reject(
            Some(&key_did),
            iat,
            format!("publisher is not allowed in `{namespace}` (trust {trust_value})"),
        ));
    }
    if claims.namespace != namespace {
        return Err(reject(
            Some(&key_did),
            iat,
            format!(
                "snapshot is for namespace `{}`, expected `{namespace}`",
                claims.namespace
            ),
        ));
    }
    if claims.compat_version() != compat_version {
        return Err(reject(
            Some(&key_did),
            iat,
            format!(
                "snapshot is for compat version {}, expected {compat_version}",
                claims.compat_version()
            ),
        ));
    }
    if let Some(channel) = channel {
        if claims.channel != channel {
            return Err(reject(
                Some(&key_did),
                iat,
                format!(
                    "snapshot is for channel `{}`, expected `{channel}`",
                    claims.channel
                ),
            ));
        }
    }
    let limit = now.saturating_add(MAX_FUTURE_SKEW_SECS);
    if claims.iat > limit {
        return Err(reject(
            Some(&key_did),
            iat,
            format!(
                "snapshot iat {} is more than 24 h ahead of the local clock",
                claims.iat
            ),
        ));
    }
    if let Some(entry) = claims.items.iter().find(|e| e.iat > limit) {
        return Err(reject(
            Some(&key_did),
            iat,
            format!(
                "{} iat {} is more than 24 h ahead of the local clock",
                entry.key(),
                entry.iat
            ),
        ));
    }
    Ok(VerifiedSnapshot {
        claims,
        obj_id,
        kid,
        jwt: jwt.to_string(),
    })
}

/// Reads a snapshot that was verified before it was cached.
pub fn decode_snapshot_unverified(jwt: &str) -> Result<(SnapshotClaims, ObjId)> {
    let value = name_lib::decode_jwt_claim_without_verify(jwt.trim())
        .map_err(|e| invalid(format!("cached snapshot: {e}")))?;
    parse_claims(value).map_err(invalid)
}
