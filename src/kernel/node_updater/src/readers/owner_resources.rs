//! The owner's personal resource bindings, object aliases and their control-panel records.
use super::config::{decode, text};
use super::{files, Context, Failure};
use buckyos_api::owner_resource::{
    ObjectAliasRecord, OwnerOperation, OwnerShareRecord, ResourceBinding,
};
use serde_json::Value;

pub(super) fn resources(ctx: &mut Context) -> Result<(), Failure> {
    for (k, v) in &ctx.snapshot {
        let Ok(key) = std::str::from_utf8(k) else {
            continue;
        };
        let parts: Vec<_> = key.split('/').collect();
        match parts.as_slice() {
            ["users", owner, "resource_bindings", slot] => {
                let binding = ResourceBinding::parse(key, text(ctx, key, v)?)
                    .map_err(|e| ctx.unsupported(key, e))?;
                if !files::component(owner) || binding.slot != *slot {
                    return Err(ctx.unsupported(key, "binding of another slot"));
                }
            }
            ["users", owner, "object_aliases", name] => {
                let alias = ObjectAliasRecord::parse(key, text(ctx, key, v)?)
                    .map_err(|e| ctx.unsupported(key, e))?;
                if !files::component(owner) || alias.name != *name {
                    return Err(ctx.unsupported(key, "alias of another name"));
                }
            }
            ["services", "control_panel", "owner_records", "binding_graph"] => {
                let graph: Value = decode(ctx, key, v)?;
                let edges = graph
                    .as_object()
                    .ok_or_else(|| ctx.unsupported(key, "not an object"))?;
                if !edges
                    .iter()
                    .all(|(from, to)| digest(from) && to.as_str().is_some_and(digest))
                {
                    return Err(ctx.unsupported(key, "edges are not digest pairs"));
                }
            }
            ["services", "control_panel", "owner_records", "bindings", id]
            | ["services", "control_panel", "owner_operations" | "owner_shares", id] => {
                if !digest(id) {
                    return Err(ctx.unsupported(key, "not keyed by a digest"));
                }
                let raw = text(ctx, key, v)?;
                match parts[2] {
                    "owner_records" => ResourceBinding::parse(key, raw).map(drop),
                    "owner_operations" => OwnerOperation::parse(key, raw).map(drop),
                    _ => OwnerShareRecord::parse(key, raw).map(drop),
                }
                .map_err(|e| ctx.unsupported(key, e))?;
            }
            _ => continue,
        }
    }
    Ok(())
}

/// control-panel keys these records by the hex SHA-256 of their subject.
fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
