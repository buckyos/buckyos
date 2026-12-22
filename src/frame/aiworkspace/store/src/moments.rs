//! A film shown to others with what belongs to its moments (`media.moments`; notepads/smart-video-editing-todo.md
//! G1–G3). The page a person shares holds a Block showing one video asset and nothing else; what happens when is kept in
//! a table that is not shared. The two name each other — the Block's `config.moments` names the table, a row's `page`
//! the Block — so neither whoever writes a page nor whoever writes a table can bring the other's rows out alone. A
//! reader of the Block gets the rows whose target they may read, and nothing that says there are others.

use crate::workspace::{Caller, Workspace};
use aiworkspace_core::model::{ReadCtx, TYPE_ASSET, TYPE_CELL, TYPE_TABLE};
use aiworkspace_core::value::reference_entity_id;
use aiworkspace_core::{read, WsError, WsResult};
use serde_json::{json, Value};

/// More than this many moments under one film are cut off.
const MAX_MOMENTS: usize = 1000;

impl Workspace {
    /// The video a Block shows and its moments, read at one state: never one film's times with another film.
    pub fn media_moments(&self, caller: &Caller, cell_id: &str) -> WsResult<Value> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let cell = read::readable_entity(&ctx, &access, cell_id)?;
        if cell.type_id != TYPE_CELL || !cell.alive() {
            return Err(WsError::not_found(format!("Block {cell_id} not found")));
        }
        let asset_id = cell.payload.get("source_ref").and_then(reference_entity_id).ok_or_else(|| WsError::invalid_op("the Block shows no video"))?;
        let asset = read::readable_entity(&ctx, &access, asset_id)?;
        if asset.type_id != TYPE_ASSET || !asset.alive() {
            return Err(WsError::not_found("the video of the Block is gone"));
        }
        let object = asset.payload["object_id"].clone();
        let mut moments: Vec<(u64, u64, Value)> = Vec::new();
        let table = cell.payload.get("config").and_then(|c| c["moments"].as_str());
        let table = table.map(|id| ctx.entity(id)).transpose()?.flatten().filter(|t| t.type_id == TYPE_TABLE && t.alive());
        if let Some(table) = table {
            ctx.scan_records(&table.entity_id, &mut |r| {
                let v = &r.values;
                let at = |k: &str| v.get(k).and_then(Value::as_f64).filter(|n| *n >= 0.0).map(|n| n as u64);
                if r.alive() && v.get("page").and_then(Value::as_str) == Some(cell_id) && v.get("object") == Some(&object) {
                    let target = v.get("target").cloned().unwrap_or_default();
                    if let (Some(from), Some(to), Some(id)) = (at("start_ms"), at("end_ms"), target["entity_id"].as_str()) {
                        let there = match ctx.entity(id)? {
                            Some(e) if e.alive() && access.can_read(&ctx, &e)? => match target["record_id"].as_str() {
                                Some(record) => ctx.record(id, record)?.is_some_and(|r| r.alive()),
                                None => true,
                            },
                            _ => false,
                        };
                        if there && to > from {
                            moments.push((from, to, json!({ "id": r.record_id, "start_ms": from, "end_ms": to, "target": target })));
                        }
                    }
                }
                Ok(moments.len() < MAX_MOMENTS)
            })?;
        }
        moments.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        let mut media = asset.payload.clone();
        media.retain(|k, _| matches!(k.as_str(), "object_id" | "media_type" | "size" | "file_name" | "duration_ms" | "poster"));
        Ok(json!({ "ok": true, "media": media, "moments": moments.into_iter().map(|(_, _, m)| m).collect::<Vec<_>>(), "head_seq": self.head_seq }))
    }
}
