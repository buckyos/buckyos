use super::TemplateFiles;
use aiworkspace_core::plan::remap_ids;
use crate::ext::{BuildInput, BuildOpts};
use crate::workspace::{Caller, Workspace};
use aiworkspace_core::access::Cap;
use aiworkspace_core::canonical::sha256_hex;
use aiworkspace_core::materialize::{load_ops, shared_entities};
use aiworkspace_core::model::{EntityRow, ReadCtx, DATA_ID, TYPE_BLOCK_DEF, TYPE_CELL, TYPE_CONTAINER, TYPE_RICHTEXT};
use aiworkspace_core::types::ident_string;
use aiworkspace_core::{Code, WsError, WsResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Fields = BTreeMap<String, Vec<String>>;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Migration {
    cells: BTreeMap<String, Map<String, Value>>,
    surfaces: Vec<String>,
    replace: Fields,
    defaults: Fields,
    copy_keys: Fields,
    fallback_filters: BTreeMap<String, Fallback>,
    remove: Vec<String>,
    pages: Vec<Page>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fallback {
    when_missing: String,
    filter: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    id: Option<String>,
    prefix: Option<String>,
    marker: String,
    cell: String,
    r#match: Map<String, Value>,
    from: String,
    config: Map<String, Value>,
    #[serde(default)]
    inherit: Fields,
    #[serde(default)]
    within: BTreeMap<String, Child>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Child {
    from: String,
    config: Vec<String>,
}

#[derive(Default)]
struct Plan {
    changes: Vec<String>,
    warnings: Vec<String>,
    ops: Vec<Value>,
    controls: bool,
}

impl Plan {
    fn set(&mut self, target: &EntityRow, key: &str, value: Value) {
        if target.payload.get(key) == Some(&value) {
            return;
        }
        let id = &target.entity_id;
        let item = json!({"key":key, "value":value, "expect":{"rev":target.key_rev(key)}});
        if let Some(op) = self.ops.last_mut().filter(|op| op["entity_id"] == *id) {
            op["keys"].as_array_mut().unwrap().push(item);
        } else {
            self.ops.push(json!({"op":"entity.set_keys", "entity_id":id, "keys":[item]}));
        }
        self.changes.push(format!("{id}.{key}"));
    }

    fn instance(&mut self, target: &EntityRow, source: &Value) {
        for key in ["view", "def_ref", "source_ref", "bindings", "config", "on"] {
            if target.payload.contains_key(key) || source.get(key).is_some() {
                self.set(target, key, source[key].clone());
            }
        }
        self.controls = true;
    }
}

fn update_reading(ctx: &dyn ReadCtx, id: &str, old: Option<&Value>, mut next: Value, warnings: &mut Vec<String>) -> WsResult<Value> {
    if let Some(current) = old {
        let mut keep = current.clone();
        if let Some(nav) = current["nav"].as_array() {
            if next["nav"].as_array().is_some_and(|links| links.len() == nav.len() && links.iter().zip(nav).all(|(new, old)|
                old["entity_id"] == new["entity_id"] && old["target"] == new["target"] && old.get("label").is_none() && old.get("id").is_none())) {
                keep["nav"] = next["nav"].clone();
            }
        }
        if next["header"].is_object() && current["header"].as_object().is_some_and(|h|
            !h.is_empty() && h.values().all(|v| v["entity_id"].is_string())) {
            keep["header"] = next["header"].clone();
        }
        return Ok(keep);
    }
    if let Some(regions) = next.get_mut("regions").and_then(Value::as_array_mut) {
        for region in regions.iter_mut() {
            let Some(items) = region.get_mut("items").and_then(Value::as_array_mut) else { continue };
            for item in std::mem::take(items) {
                let block = item["entity_id"].as_str().unwrap_or("");
                if ctx.entity(block)?.is_some_and(|e| e.alive()) && ctx.edge(block)?.is_some_and(|e| e.parent_id == id) {
                    items.push(item);
                } else {
                    warnings.push(format!("{id}: omitted absent or moved block {block}"));
                }
            }
        }
        regions.retain(|r| r["items"].as_array().is_some_and(|a| !a.is_empty()));
    }
    Ok(next)
}

fn placeholder_content(row: &EntityRow, ast: &Value) -> bool {
    let Some([paragraph]) = ast["content"].as_array().map(Vec::as_slice) else { return false };
    let Some(items) = paragraph["content"].as_array().filter(|_| paragraph["type"] == "paragraph") else { return false };
    if let Some(title) = row.payload.get("title") {
        return items.len() == 1 && items[0] == json!({"type":"text", "text":title});
    }
    items.iter().any(|v| v["type"] == "object_link") && items.iter().all(|v|
        v["type"] == "object_link" || (v["type"] == "text" && v["text"].as_str().is_some_and(|s| s.trim().is_empty())))
}

fn is_placeholder(row: &EntityRow, signature: &Map<String, Value>) -> bool {
    row.type_id == TYPE_CELL && row.payload.get("def_ref").is_none()
        && row.payload.get("view").is_some_and(|v| v["type"] == "richtext")
        && !signature.is_empty() && row.payload.get("config").and_then(Value::as_object) == Some(signature)
}

impl Workspace {
    pub fn template_migrate(&mut self, caller: &Caller, tf: &TemplateFiles, mut controls: Vec<BuildInput>, request: &Value, max_bytes: u64) -> WsResult<Value> {
        let access = self.require_ws(caller, Cap::Manage)?;
        let now = self.now();
        access.require(&self.ctx(&now), DATA_ID, Cap::Structure)?;
        let dry = request["dry_run"] == true;
        let versions: Vec<_> = controls.iter().map(|c| &c.provenance).collect();
        let digest = sha256_hex(json!([tf.item, versions]).to_string().as_bytes());
        if !dry && (request["expect_digest"] != digest || request["expect_head_seq"] != self.head_seq || request["expect_epoch"] != self.epoch) {
            return Err(WsError::new(Code::RevisionConflict, "workspace or package changed since preview"));
        }
        let origin = crate::docdb::meta_get(&self.doc, "from_template")?.map(|s| serde_json::from_str::<Value>(&s)).transpose().map_err(|e| WsError::io(e.to_string()))?;
        if origin.as_ref().is_some_and(|o| o["pkg_id"] != request["pkg_id"] || o["template_id"] != tf.item["id"]) {
            return Err(WsError::invalid_op("workspace was created from a different template"));
        }
        let rules: Migration = serde_json::from_value(tf.item["meta"]["migration"].clone())
            .map_err(|e| WsError::invalid_op(format!("template.meta.migration: {e}")))?;
        let source = load_ops(tf, &tf.content_root()?, &|_| None)?;
        let creates: BTreeMap<_, _> = source.ops.iter().filter(|o| o["op"] == "entity.create").filter_map(|o| Some((o["entity_id"].as_str()?, o))).collect();
        let mut plan = Plan::default();
        let mut ids = BTreeMap::new();
        let mut opts = BuildOpts { import: true, dry_run: true, id_seed: Some(sha256_hex(format!("{digest}:{}", self.head_seq).as_bytes())), ..Default::default() };
        let mut replacements = Vec::new();
        let mut instances = BTreeMap::new();
        let mut surfaces = BTreeMap::new();
        let mut children = BTreeMap::new();
        let ctx = self.ctx(&now);
        let mut inspect = |id: &str, parent: &str, signature: &Map<String, Value>, from: &str, config: Map<String, Value>| -> WsResult<bool> {
            let row = ctx.entity(id)?.filter(|e| e.alive());
            let prototype = creates.get(from).ok_or_else(|| WsError::invalid_op(format!("missing instance {from}")))?;
            let def_id = prototype["payload"]["def_ref"]["entity_id"].as_str().ok_or_else(|| WsError::invalid_op(format!("{from} has no definition")))?;
            let def = creates.get(def_id).filter(|o| o["type_id"] == TYPE_BLOCK_DEF).ok_or_else(|| WsError::invalid_op(format!("missing definition {def_id}")))?;
            let ident = ident_string(&def["payload"]["ident"])?;
            let placed = ctx.edge(id)?.is_some_and(|edge| edge.parent_id == parent);
            if let Some(row) = row.filter(|e| placed && e.type_id == TYPE_CELL) {
                access.require(&ctx, id, Cap::Read)?;
                if let Some(existing) = row.payload.get("def_ref").and_then(|d| d["entity_id"].as_str()) {
                    access.require(&ctx, existing, Cap::Read)?;
                    if ctx.entity(existing)?.filter(|e| e.alive() && e.type_id == TYPE_BLOCK_DEF).and_then(|e| e.payload.get("ident").cloned()).as_ref() == Some(&def["payload"]["ident"]) {
                        ids.insert(def_id.to_string(), existing.to_string());
                        instances.insert(id.to_string(), existing.to_string());
                        return Ok(false);
                    }
                } else if is_placeholder(&row, signature) {
                    let source_id = row.payload.get("source_ref").and_then(|d| d["entity_id"].as_str()).unwrap_or("");
                    access.require(&ctx, source_id, Cap::Read)?;
                    if ctx.entity(source_id)?.is_some_and(|e| e.alive() && e.type_id == TYPE_RICHTEXT && e.content_rev <= e.created_seq)
                        && ctx.richtext(source_id)?.is_some_and(|text| placeholder_content(&row, &text.meta.ast)) {
                        let mut payload = prototype["payload"].clone();
                        for (k, v) in config { payload["config"][k] = v; }
                        replacements.push((row, payload, def_id.to_string(), ident));
                        return Ok(true);
                    }
                }
            }
            plan.warnings.push(format!("{id}: missing, moved or modified"));
            Ok(false)
        };
        for (id, signature) in &rules.cells {
            let parent = creates.get(id.as_str()).and_then(|o| o["parent_id"].as_str()).ok_or_else(|| WsError::invalid_op(format!("missing cell {id}")))?;
            inspect(id, parent, signature, id, Map::new())?;
        }
        if !rules.pages.is_empty() {
            for (row, _) in shared_entities(&ctx)? {
                if row.type_id != TYPE_CONTAINER || row.payload.get("kind").and_then(Value::as_str) != Some("surface") || !access.can(&ctx, &row.entity_id, Cap::Read)? {
                    continue;
                }
                let id = &row.entity_id;
                for rule in &rules.pages {
                    let Some(marker) = row.payload.get("config").and_then(|c| c.get(&rule.marker)) else { continue };
                    if rule.id.as_ref() != Some(id) && !rule.prefix.as_ref().is_some_and(|prefix| marker.is_u64() && id == &format!("{prefix}{marker}")) {
                        continue;
                    }
                    let cell = format!("{id}{}", rule.cell);
                    let mut config = rule.config.clone();
                    for v in config.values_mut().filter(|v| **v == "$value") { *v = marker.clone(); }
                    if inspect(&cell, id, &rule.r#match, &rule.from, config)? {
                        surfaces.insert(id.clone(), (cell, &rule.inherit));
                        for (suffix, child) in &rule.within {
                            if suffix.is_empty() {
                                return Err(WsError::invalid_op("expected child suffix"));
                            }
                            children.insert(format!("{id}{suffix}"), (id.clone(), child));
                        }
                    }
                }
            }
        }
        if replacements.is_empty() && instances.is_empty() {
            return Err(WsError::invalid_op("no matching template instances"));
        }
        if !replacements.is_empty() {
            let build = self.ext_build(caller, controls.clone(), &opts)?;
            for (row, mut payload, old, ident) in replacements {
                let new = build["controls"].as_array().into_iter().flatten().find(|c| c["ident"] == ident)
                    .and_then(|c| c["def_entity_id"].as_str()).ok_or_else(|| WsError::invalid_op(format!("control {ident} not included")))?;
                if ids.insert(old.clone(), new.to_string()).is_some_and(|current| current != new) {
                    return Err(WsError::invalid_op("conflicting definition; use ext.upgrade first"));
                }
                instances.insert(row.entity_id.clone(), new.to_string());
                remap_ids(&mut payload, &ids);
                plan.instance(&row, &payload);
            }
        } else {
            controls.clear();
        }
        let ctx = self.ctx(&now);
        let targets: BTreeSet<_> = rules.surfaces.iter().chain(rules.defaults.keys()).chain(rules.replace.keys()).chain(rules.copy_keys.keys()).chain(surfaces.keys()).chain(children.keys()).collect();
        for id in targets {
            let Some(row) = ctx.entity(id)?.filter(|e| e.alive()) else {
                plan.warnings.push(format!("{id}: missing"));
                continue;
            };
            access.require(&ctx, id, Cap::Read)?;
            let mut config = row.payload.get("config").and_then(Value::as_object).cloned().unwrap_or_default();
            let old = config.clone();
            if let Some((cell, inherit)) = surfaces.get(id) {
                for (from, names) in *inherit {
                    let Some(page) = creates.get(from.as_str()) else { return Err(WsError::invalid_op(format!("missing page {from}"))) };
                    for name in names {
                        if let Some(value) = page["payload"]["config"].get(name) {
                            if name == "reading" && old.contains_key(name) { continue; }
                            config.insert(name.clone(), value.clone());
                        }
                    }
                }
                config.insert("instance".into(), json!({"seed":id, "definition":{"entity_id":instances[cell]}}));
            } else {
                let child = children.get(id);
                let source_id = child.map_or(id.as_str(), |(_, spec)| spec.from.as_str());
                let Some(prototype) = creates.get(source_id) else { return Err(WsError::invalid_op(format!("missing target {source_id}"))) };
                let parent = child.map_or_else(|| prototype["parent_id"].as_str().unwrap_or(""), |(id, _)| id.as_str());
                let edge = ctx.edge(id)?;
                if !matches!(row.type_id.as_str(), TYPE_CELL | TYPE_CONTAINER) || prototype["type_id"] != row.type_id
                    || prototype["payload"].get("kind") != row.payload.get("kind") || prototype["payload"].get("view") != row.payload.get("view")
                    || prototype["payload"].get("source_ref") != row.payload.get("source_ref") || !edge.as_ref().is_some_and(|e| e.parent_id == parent) {
                    plan.warnings.push(format!("{id}: moved or modified"));
                    continue;
                }
                let defaults = rules.defaults.get(id);
                if !plan.controls && defaults.is_some() && edge.and_then(|e| e.placement).as_ref() != prototype.get("placement").filter(|p| !p.is_null()) {
                    plan.warnings.push(format!("{id}: custom placement retained"));
                }
                let mut payload = prototype["payload"].clone();
                remap_ids(&mut payload, &ids);
                let surface = rules.surfaces.contains(id) && payload["kind"] == "surface";
                for (key, value) in payload["config"].as_object().into_iter().flatten() {
                    if let Some((_, spec)) = child {
                        if spec.config.contains(key) {
                            config.entry(key.clone()).or_insert_with(|| value.clone());
                        }
                        continue;
                    }
                    let missing = !old.contains_key(key);
                    let default = defaults.is_some_and(|list| list.contains(key));
                    if key == "reading" && plan.controls && surface {
                        let updated = update_reading(&ctx, id, old.get(key), value.clone(), &mut plan.warnings)?;
                        config.insert(key.clone(), updated);
                    } else if (missing && (surface || default)) ||
                        (plan.controls && rules.replace.get(id).is_some_and(|list| list.contains(key))) {
                        config.insert(key.clone(), value.clone());
                    } else if default && old.get(key) != Some(value) {
                        plan.warnings.push(format!("{id}.config.{key}: custom value retained"));
                    }
                }
                if plan.controls {
                    for key in rules.copy_keys.get(id).into_iter().flatten() {
                        if !matches!(key.as_str(), "filter" | "bindings" | "on") || payload.get(key).is_none() {
                            return Err(WsError::invalid_op(format!("unsupported migration key {key}")));
                        }
                        if key == "filter" && row.payload.get(key).is_some_and(|current| !current.is_null() && current != &payload[key]) {
                            plan.warnings.push(format!("{id}.{key}: custom filter retained"));
                            continue;
                        }
                        if key == "filter" {
                            if let Some(fallback) = rules.fallback_filters.get(id) {
                                let source = payload["source_ref"]["entity_id"].as_str().ok_or_else(|| WsError::invalid_op("filter requires a source"))?;
                                access.require(&ctx, source, Cap::Read)?;
                                if !ctx.field(source, &fallback.when_missing)?.is_some_and(|f| f.alive()) {
                                    plan.warnings.push(format!("{id}: alternate filter because {source}.{} is missing", fallback.when_missing));
                                    plan.set(&row, key, fallback.filter.clone());
                                    continue;
                                }
                            }
                        }
                        plan.set(&row, key, payload[key].clone());
                    }
                }
            }
            if plan.controls && row.payload.get("kind").is_some_and(|kind| kind == "surface") {
                for k in &rules.remove { config.remove(k); }
            }
            if config != old {
                let names: BTreeSet<_> = config.keys().chain(old.keys()).filter(|key| config.get(*key) != old.get(*key)).cloned().collect();
                plan.set(&row, "config", Value::Object(config));
                *plan.changes.last_mut().unwrap() = format!("{id}.config [{}]", names.into_iter().collect::<Vec<_>>().join(", "));
            }
        }
        plan.ops.sort_by_key(|op| !op["keys"].as_array().is_some_and(|keys|
            keys.iter().any(|k| k["key"] == "config" && k["value"]["params"].is_object())));
        for op in &plan.ops {
            let id = op["entity_id"].as_str().unwrap();
            access.require(&ctx, id, Cap::Update)?;
            access.require(&ctx, id, Cap::Structure)?;
        }
        let mut out = json!({"ok":true, "workspace_id":self.workspace_id, "changes":plan.changes, "warnings":plan.warnings,
            "digest":digest, "epoch":self.epoch, "head_seq":self.head_seq, "created":false});
        if dry || plan.ops.is_empty() {
            return Ok(out);
        }
        for input in &controls {
            for file in &input.files {
                self.stage_object(caller, &file.obj_id, max_bytes)?;
            }
        }
        opts.dry_run = false;
        let result = self.ext_build_with_instances(caller, controls, &opts, plan.ops)?;
        out["commit_id"] = result["commit_id"].clone();
        out["head_seq"] = json!(self.head_seq);
        out["created"] = json!(true);
        Ok(out)
    }
}
