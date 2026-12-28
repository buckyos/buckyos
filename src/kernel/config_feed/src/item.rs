use std::fmt;

use ndn_lib::{try_build_named_object_by_json, ObjId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{invalid, Result};

pub const OBJ_TYPE_ITEM: &str = "cfgitem";
pub const OBJ_TYPE_CONTENT: &str = "cfgcontent";
pub const OBJ_TYPE_SNAPSHOT: &str = "cfgfeed";

const MAX_NAME_LEN: usize = 64;
const MAX_ID_LEN: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ItemKey {
    pub kind: String,
    pub id: String,
}

impl ItemKey {
    pub fn new(kind: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            id: id.into(),
        }
    }
}

impl fmt::Display for ItemKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.kind, self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemHeader {
    pub namespace: String,
    pub kind: String,
    pub id: String,
    pub iat: u64,
    pub schema_version: u32,
}

impl ItemHeader {
    pub fn key(&self) -> ItemKey {
        ItemKey::new(self.kind.clone(), self.id.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FeedItem {
    pub header: ItemHeader,
    pub content: Value,
    pub obj_id: ObjId,
}

impl FeedItem {
    pub fn key(&self) -> ItemKey {
        self.header.key()
    }

    pub fn to_json(&self) -> Value {
        item_json(&self.header, &self.content)
    }

    /// The JCS form whose sha256 is `obj_id`; this is what goes into
    /// `objects/` and the publish folder.
    pub fn canonical_json(&self) -> Result<String> {
        let (_, text) = try_build_named_object_by_json(OBJ_TYPE_ITEM, &self.to_json())
            .map_err(|e| invalid(e.to_string()))?;
        Ok(text)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemWire {
    namespace: String,
    kind: String,
    id: String,
    iat: u64,
    schema_version: u32,
    content: Value,
}

fn item_json(header: &ItemHeader, content: &Value) -> Value {
    json!({
        "namespace": header.namespace,
        "kind": header.kind,
        "id": header.id,
        "iat": header.iat,
        "schema_version": header.schema_version,
        "content": content,
    })
}

pub fn build_item(
    namespace: &str,
    kind: &str,
    id: &str,
    iat: u64,
    schema_version: u32,
    content: Value,
) -> Result<FeedItem> {
    let header = ItemHeader {
        namespace: namespace.to_string(),
        kind: kind.to_string(),
        id: id.to_string(),
        iat,
        schema_version,
    };
    validate_header(&header)?;
    let (obj_id, _) = try_build_named_object_by_json(OBJ_TYPE_ITEM, &item_json(&header, &content))
        .map_err(|e| invalid(e.to_string()))?;
    Ok(FeedItem {
        header,
        content,
        obj_id,
    })
}

pub fn parse_item(bytes: &[u8]) -> Result<FeedItem> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| invalid(format!("item is not JSON: {e}")))?;
    let wire: ItemWire = serde_json::from_value(value.clone())
        .map_err(|e| invalid(format!("item has an invalid shape: {e}")))?;
    let header = ItemHeader {
        namespace: wire.namespace,
        kind: wire.kind,
        id: wire.id,
        iat: wire.iat,
        schema_version: wire.schema_version,
    };
    validate_header(&header)?;
    let (obj_id, _) = try_build_named_object_by_json(OBJ_TYPE_ITEM, &value)
        .map_err(|e| invalid(e.to_string()))?;
    Ok(FeedItem {
        header,
        content: wire.content,
        obj_id,
    })
}

/// ObjId of the content alone: the lock file uses it so that a new `iat`
/// does not look like a content change.
pub fn content_obj_id(content: &Value) -> Result<ObjId> {
    let (obj_id, _) = try_build_named_object_by_json(OBJ_TYPE_CONTENT, content)
        .map_err(|e| invalid(e.to_string()))?;
    Ok(obj_id)
}

pub(crate) fn validate_header(header: &ItemHeader) -> Result<()> {
    validate_name("namespace", &header.namespace)?;
    validate_kind(&header.kind)?;
    validate_id(&header.id)
}

/// Namespace and channel appear in URLs and directory names.
pub(crate) fn validate_name(what: &str, value: &str) -> Result<()> {
    let ok = !value.is_empty()
        && value.len() <= MAX_NAME_LEN
        && value
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "{what} `{value}` must be 1-{MAX_NAME_LEN} chars of [a-z0-9_-] starting with a letter or digit"
        )))
    }
}

pub(crate) fn validate_kind(value: &str) -> Result<()> {
    let ok = !value.is_empty()
        && value.len() <= MAX_NAME_LEN
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b'.'
        });
    if ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "kind `{value}` must be 1-{MAX_NAME_LEN} chars of [a-z0-9_.-]"
        )))
    }
}

pub(crate) fn validate_id(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_ID_LEN || value.chars().any(|c| c.is_control()) {
        return Err(invalid(format!(
            "id `{}` must be 1-{MAX_ID_LEN} bytes without control characters",
            value.escape_debug()
        )));
    }
    Ok(())
}

pub(crate) fn obj_hash_hex(obj_id: &ObjId) -> String {
    hex::encode(&obj_id.obj_hash)
}
