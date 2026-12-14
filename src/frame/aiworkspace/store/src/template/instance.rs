use super::{TemplateFiles, TemplateSource};
use crate::workspace::{Caller, Workspace};
use aiworkspace_core::access::Cap;
use aiworkspace_core::id::is_valid_id;
use aiworkspace_core::model::*;
use aiworkspace_core::order_key::order_key_between;
use aiworkspace_core::types::binding_targets;
use aiworkspace_core::{WsError, WsResult};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct InstancePlan {
    pub ops: Vec<Value>,
    pub ids: BTreeMap<String, String>,
}

impl Workspace {
    pub fn template_instance(&mut self, caller: &Caller, instance: &str, seed: &str, page: &Value) -> WsResult<Value> {
        let now = self.now();
        let ctx = self.ctx(&now);
        let access = self.require_ws_any(caller)?;
        let read = |id: &str| -> WsResult<EntityRow> {
            access.require(&ctx, id, Cap::Read)?;
            ctx.entity(id)?.filter(|e| e.alive()).ok_or_else(|| WsError::invalid_op("missing template input"))
        };
        let cell = read(instance)?;
        let definition = cell.payload.get("def_ref").and_then(|v| v["entity_id"].as_str()).unwrap_or("");
        let def = read(definition)?;
        if cell.type_id != TYPE_CELL || def.type_id != TYPE_BLOCK_DEF || !def.payload.get("html").is_some_and(|h| h["api_version"] == 8) {
            return Err(WsError::invalid_op("an HTML 8 instance is required"));
        }
        let folder = format!("{seed}-content");
        if !is_valid_id(seed) || !is_valid_id(&folder) || page["seed"] != seed {
            return Err(WsError::invalid_op("invalid page seed"));
        }
        let marker = json!({"seed":seed, "definition":{"entity_id":definition}});
        if ctx.entity(seed)?.is_some() {
            let held = read(seed)?;
            let data = read(&folder)?;
            if held.type_id != TYPE_CONTAINER || held.payload.get("kind") != Some(&json!("surface")) ||
                held.payload.get("content_folder_id") != Some(&json!(folder)) || data.payload.get("surface_id") != Some(&json!(seed)) ||
                held.payload.get("config").is_none_or(|v| v["instance"] != marker) {
                return Err(WsError::invalid_op("page identity conflict"));
            }
        }
        let title = page["title"].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| WsError::invalid_op("expected a page title"))?;
        let layout = page["layout"].as_str().filter(|s| matches!(*s, "flow" | "free")).ok_or_else(|| WsError::invalid_op("invalid page layout"))?;
        let blocks = page["blocks"].as_array().filter(|a| !a.is_empty() && a.len() <= 512).ok_or_else(|| WsError::invalid_op("expected 1 to 512 blocks"))?;
        let mut config = page["config"].as_object().cloned().unwrap_or_default();
        config.insert("instance".into(), marker);
        let mut ops = vec![
            json!({"op":"entity.create", "entity_id":"#folder", "type_id":TYPE_CONTAINER, "parent_id":CANVAS_CONTENT_ID, "order_key":"a",
                "payload":{"kind":"folder","title":title,"system":"surface_content","surface_id":"#page"}}),
            json!({"op":"entity.create", "entity_id":"#page", "type_id":TYPE_CONTAINER, "parent_id":SURFACES_ID, "order_key":"a",
                "payload":{"kind":"surface","title":title,"layout":{"mode":layout},"content_folder_id":"#folder","config":config}}),
        ];
        let mut ids = BTreeMap::from([("#page".into(), seed.to_string()), ("#folder".into(), folder)]);
        let inputs: BTreeSet<_> = cell.payload.get("bindings").and_then(Value::as_object).into_iter().flat_map(|m| m.values())
            .flat_map(binding_targets).chain(cell.payload.get("source_ref")).filter_map(|r| r["entity_id"].as_str()).collect();
        let mut order = None;
        for block in blocks {
            let name = block["id"].as_str().filter(|id| is_valid_id(id)).ok_or_else(|| WsError::invalid_op("invalid block id"))?;
            let id = format!("{seed}-{name}");
            let key = format!("#block/{name}");
            if !is_valid_id(&id) || ids.insert(key.clone(), id.clone()).is_some() {
                return Err(WsError::invalid_op("invalid or repeated block id"));
            }
            order = Some(order_key_between(order.as_deref(), None)?);
            let mut payload = block["payload"].clone();
            if !payload.is_object() || payload.get("def_ref").is_some() || payload.get("on").is_some() {
                return Err(WsError::invalid_op("an instance page can only reuse its own extension"));
            }
            for target in payload["bindings"].as_object().into_iter().flat_map(|m| m.values()).flat_map(binding_targets).chain(payload.get("source_ref")) {
                let source = target["entity_id"].as_str().unwrap_or("");
                let row = read(source)?;
                if !inputs.contains(source) && !(row.type_id == TYPE_ANNOTATION &&
                    row.payload.get("target").and_then(|v| v["entity_id"].as_str()).is_some_and(|id| inputs.contains(id))) {
                    return Err(WsError::invalid_op("unbound page source"));
                }
            }
            if payload["view"]["type"] == "html" {
                for k in ["def_ref", "bindings", "on"] {
                    if let Some(value) = cell.payload.get(k) { payload[k] = value.clone(); }
                }
            } else if let Some(text) = block["text"].as_str().filter(|_| payload["view"]["type"] == "richtext") {
                let data = format!("{id}-d");
                if !is_valid_id(&data) { return Err(WsError::invalid_op("invalid text id")); }
                let local = format!("#text/{name}");
                ids.insert(local.clone(), data.clone());
                ops.push(json!({"op":"entity.create","entity_id":local,"type_id":TYPE_RICHTEXT,"parent_id":"#folder","order_key":order,"name":name,
                    "payload":{"content":{"type":"doc","content":[{"type":"paragraph","attrs":{"block_id":data},"content":[{"type":"text","text":text}]}]}}}));
                payload["source_ref"] = json!({"entity_id":local});
            }
            let mut op = json!({"op":"entity.create","entity_id":key,"type_id":TYPE_CELL,"parent_id":"#page","order_key":order,"payload":payload});
            if let Some(placement) = block.get("placement") { op["placement"] = placement.clone(); }
            ops.push(op);
        }
        if ids.values().collect::<BTreeSet<_>>().len() != ids.len() {
            return Err(WsError::invalid_op("page entity id conflict"));
        }
        let tf = TemplateFiles { item: json!({"id":definition}), files:BTreeMap::new() };
        let version = def.payload.get("version").map(Value::to_string).unwrap_or_default();
        let source = TemplateSource { pkg_id:"@workspace", version:&version, vouch_html:false };
        self.template_add_plan(caller, &tf, &source, SURFACES_ID, Some(seed), Some(title), &Map::new(), Some(InstancePlan { ops, ids }))
    }
}
