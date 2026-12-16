//! What a Workspace takes when its user shares something with BuckyOS from another App: `config.share_targets` of the
//! root, a shared setting like the others. An entry that is not one is passed over, so that it never keeps a Workspace
//! from opening.

use crate::scene::check_fields;
use crate::Workspace;
use aiworkspace_core::access::{Access, Cap};
use aiworkspace_core::id::is_valid_id;
use aiworkspace_core::model::{EntityRow, ReadCtx, SCOPE_SHARED, TYPE_DIR, TYPE_TABLE};
use aiworkspace_core::standard::FOOTPRINT_SCHEMA;
use aiworkspace_core::types::has_source;
use aiworkspace_core::WsResult;
use serde_json::Value;
use std::collections::BTreeSet;

pub const MAX_SHARE_TARGETS: usize = 8;
const MAX_SELECTORS: usize = 8;
const MAX_TITLE_CHARS: usize = 80;
const MAX_ID_BYTES: usize = 64;

/// As a content handler's selector (`buckyos_api::validate_content_handlers`).
fn is_selector(v: &Value) -> bool {
    let Some(s) = v.as_object() else { return false };
    let names = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty()) || v.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty())));
    s.keys().all(|k| matches!(k.as_str(), "mime" | "objType" | "schema" | "ext" | "maxSize"))
        && ["mime", "objType", "schema", "ext"].iter().any(|k| s.contains_key(*k))
        && ["mime", "objType", "schema"].iter().all(|k| s.get(*k).is_none_or(names))
        && s.get("ext").is_none_or(|v| v.is_array() && names(v))
        && s.get("maxSize").is_none_or(Value::is_u64)
}

fn is_share_target(v: &Value) -> bool {
    let Some(o) = v.as_object() else { return false };
    let text = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or_default();
    let id = text("id");
    let title = text("title");
    o.keys().all(|k| matches!(k.as_str(), "id" | "title" | "selectors" | "to" | "target" | "fields"))
        && !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !title.trim().is_empty()
        && title.chars().count() <= MAX_TITLE_CHARS
        && o.get("selectors").and_then(Value::as_array).is_some_and(|s| !s.is_empty() && s.len() <= MAX_SELECTORS && s.iter().all(is_selector))
        && o.get("target").and_then(|t| t.get("entity_id")).and_then(Value::as_str).is_some_and(is_valid_id)
        && match text("to") {
            "table" => check_fields(o.get("fields")).is_ok(),
            "directory" => !o.contains_key("fields"),
            _ => false,
        }
}

/// The entries of the settings that are one, each `id` once, at most [`MAX_SHARE_TARGETS`].
pub fn share_targets(settings: &Value) -> Vec<&Value> {
    let mut ids = BTreeSet::new();
    settings["share_targets"].as_array().into_iter().flatten()
        .filter(|v| is_share_target(v) && ids.insert(v["id"].as_str()))
        .take(MAX_SHARE_TARGETS)
        .collect()
}

/// Whether what is shared can be added to it at all: not what a Source refreshes, nor a table without rows of its own.
fn takes_content(to: &Value, e: &EntityRow) -> bool {
    e.alive() && e.scope == SCOPE_SHARED && !has_source(e) && match to.as_str() {
        Some("table") => e.type_id == TYPE_TABLE && !e.payload.contains_key("data_mode") && e.schema_id.as_deref() != Some(FOOTPRINT_SCHEMA),
        Some("directory") => e.type_id == TYPE_DIR,
        _ => false,
    }
}

impl Workspace {
    /// `ws.list`'s `share_targets`: the entries whose table or directory `access` may add to — judged on that entity,
    /// not on the Workspace (a member may write one table only).
    pub fn open_share_targets(&self, access: &Access, settings: &Value) -> WsResult<Vec<Value>> {
        let now = self.now();
        let ctx = self.ctx(&now);
        let mut out = Vec::new();
        for target in share_targets(settings) {
            let Some(e) = ctx.entity(target["target"]["entity_id"].as_str().unwrap_or_default())? else { continue };
            let caps = access.caps_of(&ctx, &e)?;
            if takes_content(&target["to"], &e) && (caps.has(Cap::Append) || caps.has(Cap::Update)) {
                out.push(target.clone());
            }
        }
        Ok(out)
    }
}
