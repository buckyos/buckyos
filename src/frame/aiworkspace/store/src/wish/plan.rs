//! The result planner (许愿格 §10, §11; 许愿格交互升级 §3.3): one candidate (`wish.results.v2`) → the ordinary
//! operations and preconditions of exactly one Commit, which the service writes when the stage ends. Deterministic for
//! a given document state and candidate. Nothing is asked first: a result edited by hand is overwritten and rows or
//! fields the wish wrote and no longer produces are deleted — each said in `warnings`, and undone by rolling the run
//! back; what cannot be written (`problems`) fails the run.
//!
//! Identity rules: a logical result keeps its data entity through `last_run.result_bindings`
//! (never inferred from titles); table rows keep their record ids through the logical key
//! (`record_id_for_key`), fields through their names; a type change of a logical result is a
//! conflict, not a silent conversion; results missing this time are listed, never deleted.

use super::history::warning;
use super::outline::{node_title, tree_of, OutlineNode};
use crate::docdb::SqlCtx;
use crate::workspace::{Caller, Workspace};
use aiworkspace_core::canonical::{canonical_json, sha256_hex};
use aiworkspace_core::filter::live_fields;
use aiworkspace_core::model::*;
use aiworkspace_core::types::MANIFEST_VERSION;
use aiworkspace_core::order_key::order_key_between;
use aiworkspace_core::value::FieldType;
use aiworkspace_core::wish::{config_digest, current_results, record_id_for_key, with_basis};
use aiworkspace_core::{richtext, WsError, WsResult};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Wish keys whose revision at the start of the run guards the application (§11.2).
pub const GUARDED_KEYS: &[&str] = &["prompt", "knowledge", "refinements", "analysis", "inputs", "executor", "executor_config", "program", "output", "output_mode", "last_run"];
/// Rows per insert / set operation.
const CHUNK: usize = 5000;
/// A commit request above this size is refused before submission (the service limit is 8 MiB).
pub const MAX_PLAN_BYTES: usize = 7 * 1024 * 1024 + 512 * 1024;

pub fn default_renderer(ty: &str) -> &'static str {
    match ty {
        "table" => "table",
        "richtext" => "richtext",
        "record" => "record",
        "image" | "asset" => "asset",
        "video" => "sample.video",
        _ => "richtext",
    }
}

/// The grid slot a new control takes (its real box is its layout's).
const CONTROL_SIZE: (f64, f64) = (480.0, 320.0);

fn default_size(renderer: &str, ty: &str) -> (f64, f64) {
    match (renderer, ty) {
        ("table", _) => (560.0, 320.0),
        ("richtext", _) => (460.0, 300.0),
        ("record", _) => (360.0, 240.0),
        ("asset", _) => (360.0, 280.0),
        ("sample.metric", _) => (240.0, 140.0),
        (_, "html") => (480.0, 360.0),
        _ => (420.0, 300.0),
    }
}

fn short_hash(s: &str, n: usize) -> String {
    sha256_hex(s.as_bytes())[..n].to_string()
}

/// A lowercase id-safe slug of a result name.
pub fn slug(name: &str) -> String {
    let ascii: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let ascii = ascii.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    let tail = short_hash(name, 6);
    if ascii.is_empty() {
        format!("r{tail}")
    } else {
        format!("{}-{tail}", ascii.chars().take(20).collect::<String>().trim_matches('-'))
    }
}

/// A valid, bounded entity id from parts.
fn make_id(parts: &[&str]) -> String {
    let joined = parts.join("-");
    if joined.len() <= 60 && aiworkspace_core::id::is_valid_id(&joined) {
        joined
    } else {
        format!("w{}", short_hash(&joined, 30))
    }
}

/// A plain value (as programs write it) in the stored form of `ty`; `None` = no value.
pub fn store_value(ty: FieldType, scale: Option<u8>, options: &BTreeMap<String, String>, v: &Value) -> Option<Value> {
    if v.is_null() || v.as_str() == Some("") && ty != FieldType::Text {
        return None;
    }
    Some(match ty {
        FieldType::Text => match v {
            Value::String(s) => json!(s),
            other => json!(other.to_string()),
        },
        FieldType::Boolean => match v {
            Value::Bool(b) => json!(b),
            // i18n-exempt: "是" (Chinese "yes") in a result value is input
            Value::String(s) => json!(matches!(s.as_str(), "true" | "是" | "yes" | "1")),
            Value::Number(n) => json!(n.as_f64().unwrap_or(0.0) != 0.0),
            _ => return None,
        },
        FieldType::Number => match v {
            Value::Number(n) => json!(n),
            Value::String(s) => json!(super::profile::numeric_text(s)?),
            _ => return None,
        },
        FieldType::Decimal => {
            let n = match v {
                Value::Number(n) => n.as_f64()?,
                Value::String(s) => super::profile::numeric_text(s)?,
                _ => return None,
            };
            json!(format!("{:.*}", scale.unwrap_or(2) as usize, n))
        }
        FieldType::Date => json!(v.as_str()?.chars().take(10).collect::<String>()),
        FieldType::Datetime => json!(v.as_str()?),
        FieldType::Select => json!(options.get(v.as_str()?)?),
        FieldType::MultiSelect => {
            let list: Vec<Value> = match v {
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().and_then(|s| options.get(s)).map(|o| json!(o))).collect(),
                // i18n-exempt: Chinese list separators in a result value are input
                Value::String(s) => s.split([',', '，', '、']).map(str::trim).filter(|s| !s.is_empty()).filter_map(|s| options.get(s)).map(|o| json!(o)).collect(),
                _ => return None,
            };
            json!(list)
        }
        FieldType::ObjectRef => match v {
            Value::String(s) => json!({ "entity_id": s }),
            Value::Object(_) => v.clone(),
            _ => return None,
        },
        // a bare amount takes the field's default currency (the core fills it in)
        FieldType::Currency => {
            let digits = scale.unwrap_or(aiworkspace_core::value::CURRENCY_DEFAULT_SCALE) as usize;
            let amount = |a: &Value| match a {
                Value::Number(n) => n.as_f64().map(|n| format!("{n:.digits$}")),
                Value::String(s) => super::profile::numeric_text(s).map(|n| format!("{n:.digits$}")),
                _ => None,
            };
            match v {
                Value::Object(o) => json!({ "amount": amount(o.get("amount")?)?, "currency": o.get("currency")?.as_str()?.to_ascii_uppercase() }),
                other => json!(amount(other)?),
            }
        }
        FieldType::Json => match v {
            Value::Object(_) | Value::Array(_) => v.clone(),
            _ => return None,
        },
        // principal ids, as given (one, or a list for a field that takes several)
        FieldType::Person => match v {
            Value::String(_) => v.clone(),
            Value::Array(a) if a.iter().all(Value::is_string) => v.clone(),
            _ => return None,
        },
    })
}

/// The default currency of a result's currency field: declared, else the most common code of its values, else USD.
fn default_currency(declared: Option<&str>, values: &mut dyn Iterator<Item = &Value>) -> String {
    if let Some(c) = declared.filter(|c| c.len() == 3 && c.chars().all(|c| c.is_ascii_alphabetic())) {
        return c.to_ascii_uppercase();
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for v in values {
        if let Some(c) = v.get("currency").and_then(Value::as_str) {
            *counts.entry(c.to_ascii_uppercase()).or_default() += 1;
        }
    }
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0))).map(|(c, _)| c).unwrap_or_else(|| "USD".into())
}

fn field_type(s: &str) -> FieldType {
    match s {
        "boolean" => FieldType::Boolean,
        "number" => FieldType::Number,
        "decimal" => FieldType::Decimal,
        "date" => FieldType::Date,
        "datetime" => FieldType::Datetime,
        "select" => FieldType::Select,
        "multi_select" => FieldType::MultiSelect,
        "currency" => FieldType::Currency,
        _ => FieldType::Text,
    }
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub operations: Vec<Value>,
    pub preconditions: Vec<Value>,
    /// Assets the plan references (staged when the candidate was collected; bound again at apply).
    pub assets: Vec<String>,
    pub summary: Value,
    pub digest: String,
    /// No problem: the plan can be written.
    pub ready: bool,
    /// What writing it does that a person may not expect (overwritten hand edits, deleted rows or fields, results not
    /// produced this time), most important first: `{ code, … }` (README "Run records").
    pub warnings: Vec<Value>,
}

impl Plan {
    pub fn to_json(&self) -> Value {
        json!({ "operations": self.operations, "preconditions": self.preconditions,
                "assets": self.assets.iter().map(|o| json!({ "object_id": o })).collect::<Vec<_>>(),
                "summary": self.summary, "plan_digest": self.digest, "ready": self.ready, "warnings": self.warnings })
    }
}

/// A new Block of a result, laid out in the result group's grid.
struct Place {
    id: String,
    type_id: &'static str,
    payload: Value,
    size: (f64, f64),
    /// A control: its box wraps its children (`w` / `h` "auto").
    auto_size: bool,
    /// What follows its creation (a control's nodes).
    then: Vec<Value>,
}

struct Planner<'a> {
    ctx: SqlCtx<'a>,
    ops: Vec<Value>,
    problems: Vec<String>,
    warnings: Vec<Value>,
    structure: Vec<Value>,
    destructive: bool,
    results_summary: Vec<Value>,
    assets: Vec<String>,
    /// result name → entity id (links between results and html bindings)
    ids: BTreeMap<String, String>,
    inputs: BTreeMap<String, String>,
    last_key: BTreeMap<String, String>,
    /// The author of the controls a wish generates (扩展控件 P0 identity): the Workspace itself, `did:aiws:<workspace_id>`.
    author_did: String,
    /// HTML result name → the code digest the macro version written with these results fixed.
    code_digests: Map<String, Value>,
}

impl<'a> Planner<'a> {
    fn next_key(&mut self, parent: &str) -> WsResult<String> {
        let last = match self.last_key.get(parent) {
            Some(k) => Some(k.clone()),
            None => self.ctx.children(parent)?.last().map(|e| e.order_key.clone()),
        };
        let k = order_key_between(last.as_deref(), None)?;
        self.last_key.insert(parent.to_string(), k.clone());
        Ok(k)
    }

    fn alive(&self, id: &str) -> WsResult<Option<EntityRow>> {
        Ok(self.ctx.entity(id)?.filter(|e| e.alive()))
    }

    fn cells_of(&self, entity_id: &str) -> WsResult<Vec<EntityRow>> {
        let mut out = Vec::new();
        for r in self.ctx.refs_to(entity_id)? {
            if r.kind == "bind" {
                if let Some(c) = self.alive(&r.src_entity_id)?.filter(|c| c.type_id == TYPE_CELL) {
                    out.push(c);
                }
            }
        }
        Ok(out)
    }
}

/// What the planner needs besides the candidate: the run and where it started.
pub struct PlanRequest<'a> {
    pub run_id: &'a str,
    pub candidate: &'a Value,
    /// `{ cell_id?, surface_id? }`
    pub location: &'a Value,
    pub release: Option<&'a JsonMap>,
    pub overwrite_rows: bool,
}

/// What a candidate changes of the wish's configuration (§11.4): the inputs the coding appended, the refinements it
/// distilled, the macro it wrote — and the analysis re-stated when its inputs or refinements moved, so its basis
/// includes what the host sanctioned. `after` is the wish as it is once they are written.
struct ConfigKeys {
    after: JsonMap,
    keys: Vec<Value>,
    assets: Vec<String>,
    program_change: Value,
}

fn config_keys(wish: &EntityRow, cand: &Value, run_id: &str) -> ConfigKeys {
    let payload = &wish.payload;
    let mut after = payload.clone();
    let mut keys: Vec<Value> = Vec::new();
    let mut assets = Vec::new();
    let mut inputs_changed = false;
    if let Some(app) = cand["appended_inputs"].as_array().filter(|a| !a.is_empty()) {
        let mut list = payload.get("inputs").and_then(Value::as_array).cloned().unwrap_or_default();
        for a in app {
            if !list.iter().any(|i| i["entity_id"] == a["entity_id"] && i.get("selector").is_none()) {
                list.push(a.clone());
                inputs_changed = true;
            }
        }
        if inputs_changed {
            after.insert("inputs".into(), json!(list));
            keys.push(json!({ "key": "inputs", "value": list, "expect": { "rev": wish.key_rev("inputs") } }));
        }
    }
    let mut refinements_changed = false;
    if let Some(add) = cand["refinements"].as_array().filter(|a| !a.is_empty()) {
        let mut list = payload.get("refinements").and_then(Value::as_array).cloned().unwrap_or_default();
        list.extend(add.iter().cloned());
        let start = list.len().saturating_sub(aiworkspace_core::wish::MAX_REFINEMENTS);
        let list: Vec<Value> = list[start..].to_vec();
        after.insert("refinements".into(), json!(list));
        keys.push(json!({ "key": "refinements", "value": list, "expect": { "rev": wish.key_rev("refinements") } }));
        refinements_changed = true;
    }
    let mut program_change = Value::Null;
    if let Some(prog) = cand.get("program").filter(|p| p.is_object() && p.get("digest").is_some()) {
        let before = payload.get("program").and_then(|p| p.get("digest")).cloned();
        if before.as_ref() != prog.get("digest") {
            let stored = json!({ "language": "js", "api_version": aiworkspace_core::wish::api_version_of(&prog["manifest"]), "source": prog["object_id"], "digest": prog["digest"],
                                 "manifest": prog.get("manifest").cloned().unwrap_or(json!({ "inputs": {}, "results": {} })),
                                 "produces": prog.get("produces").cloned().unwrap_or(json!([])), "run_id": run_id });
            if let Some(source) = prog.get("object_id").and_then(Value::as_str) {
                assets.push(source.to_string());
            }
            after.insert("program".into(), stored.clone());
            keys.push(json!({ "key": "program", "value": stored, "expect": { "rev": wish.key_rev("program") } }));
            program_change = json!({ "from": before, "to": prog["digest"] });
        }
    }
    if (inputs_changed || refinements_changed) && after.get("analysis").is_some() {
        let a = after.get("analysis").cloned().unwrap_or(Value::Null);
        with_basis(&mut after);
        keys.push(json!({ "key": "analysis", "value": a, "expect": { "rev": wish.key_rev("analysis") } }));
    }
    ConfigKeys { after, keys, assets, program_change }
}

impl Workspace {
    /// Plan the application of a candidate against the document as it is now (§11.1).
    pub fn wish_plan(&self, caller: &Caller, req: &PlanRequest) -> WsResult<Plan> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let cand = req.candidate;
        let wish_id = cand["wish_id"].as_str().ok_or_else(|| WsError::invalid_op("candidate.wish_id missing"))?.to_string();
        let mut wish = aiworkspace_core::read::readable_entity(&ctx, &access, &wish_id)?;
        if !wish.alive() {
            return Err(WsError::deleted("the wish was deleted"));
        }
        if let Some(frozen) = req.release {
            wish.payload = super::releases::released_payload(&wish.payload, frozen);
        }
        let mut p = Planner {
            ctx,
            ops: Vec::new(),
            problems: Vec::new(),
            warnings: Vec::new(),
            structure: Vec::new(),
            destructive: false,
            results_summary: Vec::new(),
            assets: Vec::new(),
            ids: BTreeMap::new(),
            inputs: BTreeMap::new(),
            last_key: BTreeMap::new(),
            author_did: format!("did:aiws:{}", self.workspace_id),
            code_digests: Map::new(),
        };
        let payload = &wish.payload;
        // the wish as it was when the run started: any change since means the candidate answers an old question
        let basis = cand.get("basis").and_then(|b| b.get("key_revs")).cloned().unwrap_or(json!({}));
        let guarded = super::readset::guarded(&p.ctx, cand["read_set"].as_array().map(Vec::as_slice).unwrap_or(&[]));
        let mut preconditions: Vec<Value> = if req.release.is_some() { Vec::new() } else { super::readset::preconditions(&guarded) };
        for k in GUARDED_KEYS {
            if req.release.is_some() {
                break;
            }
            let at_start = basis.get(*k).and_then(Value::as_u64).unwrap_or(0);
            preconditions.push(json!({ "target": { "entity_id": wish_id, "selector": { "kind": "doc_key", "key": k } }, "expect": { "rev": at_start } }));
            if wish.key_rev(k) != at_start {
                p.problems.push(match *k {
                    "last_run" => "This wish block wrote another set of results since this run started: run it again".to_string(),
                    _ => format!("The wish block's {k} was modified after the run started: the run was made for the old configuration; run it again"),
                });
            }
        }
        for i in payload.get("inputs").and_then(Value::as_array).into_iter().flatten().chain(cand["appended_inputs"].as_array().into_iter().flatten()) {
            if let (Some(n), Some(id)) = (i["name"].as_str(), i["entity_id"].as_str()) {
                p.inputs.insert(n.to_string(), id.to_string());
            }
        }

        // ---- result group: data folder + canvas group (§10.1)
        let mode = payload.get("output_mode").and_then(Value::as_str).unwrap_or("overwrite").to_string();
        let output = payload.get("output").cloned().unwrap_or(json!({}));
        let wish_parent = p.ctx.edge(&wish_id)?.map(|e| e.parent_id).unwrap_or_else(|| DATA_ID.to_string());
        let container = output.get("container_id").and_then(Value::as_str).unwrap_or(&wish_parent).to_string();
        if p.alive(&container)?.is_none() {
            p.problems.push(format!("Output location {container} does not exist: change the wish block's output settings"));
        }
        let out_name = output.get("name").and_then(Value::as_str).unwrap_or("Results").to_string();
        let last_run = payload.get("last_run").cloned().unwrap_or(json!({}));
        let prev_bindings: BTreeMap<String, Value> = current_results(payload).into_iter().collect();
        let seq = last_run.get("seq").and_then(Value::as_u64).unwrap_or(0) + 1;
        // the wish's Block the run started from anchors the layout
        let wish_cells: Vec<EntityRow> = p.cells_of(&wish_id)?;
        let wanted_surface = output.get("surface_id").and_then(Value::as_str).map(str::to_string);
        let origin_cell = req
            .location
            .get("cell_id")
            .and_then(Value::as_str)
            .and_then(|c| wish_cells.iter().find(|x| x.entity_id == c))
            .or_else(|| wish_cells.iter().find(|c| wanted_surface.as_deref().map_or(true, |s| surface_of(&p.ctx, &c.entity_id).ok().flatten().as_deref() == Some(s))))
            .cloned();
        let surface = match (&origin_cell, &wanted_surface) {
            (Some(c), _) => surface_of(&p.ctx, &c.entity_id)?,
            (None, Some(s)) => Some(s.clone()),
            (None, None) => None,
        };
        if let Some(s) = &surface {
            if !p.alive(s)?.is_some_and(|e| e.payload.get("kind").and_then(Value::as_str) == Some("surface")) {
                p.problems.push(format!("Output canvas {s} does not exist: change the wish block's output canvas; results are never placed on another canvas"));
            }
        }
        let anchor = match &origin_cell {
            Some(c) => abs_rect(&p.ctx, &c.entity_id)?,
            None => (40.0, 40.0, 0.0, 0.0),
        };
        let prev_group = last_run.get("result_bindings").and_then(|b| b.get("group")).and_then(Value::as_str).map(str::to_string);
        let prev_folder = last_run.get("result_bindings").and_then(|b| b.get("folder")).and_then(Value::as_str).map(str::to_string);
        let fresh = |p: &Planner, live: Option<String>, base: String| -> WsResult<String> {
            if let Some(l) = live.filter(|g| p.alive(g).ok().flatten().is_some()) {
                return Ok(l);
            }
            // a deleted entity keeps its id: never revive it by accident
            Ok(if p.ctx.entity(&base)?.is_some() { make_id(&[&base, req.run_id]) } else { base })
        };
        let (group_id, folder_id, title) = if mode == "overwrite" {
            (fresh(&p, prev_group, make_id(&[&wish_id, "out"]))?, fresh(&p, prev_folder, make_id(&[&wish_id, "out", "data"]))?, out_name.clone())
        } else {
            let mut n = seq;
            while p.ctx.entity(&make_id(&[&wish_id, &format!("run{n}")]))?.is_some() || p.ctx.entity(&make_id(&[&wish_id, &format!("run{n}"), "data"]))?.is_some() {
                n += 1;
            }
            (make_id(&[&wish_id, &format!("run{n}")]), make_id(&[&wish_id, &format!("run{n}"), "data"]), format!("{out_name} #{n}"))
        };
        let folder_exists = p.alive(&folder_id)?.is_some();
        if !folder_exists {
            let key = p.next_key(&container)?;
            p.ops.push(json!({ "op": "entity.create", "entity_id": folder_id, "type_id": TYPE_CONTAINER, "parent_id": container, "order_key": key,
                               "name": title, "payload": { "kind": "folder", "title": title } }));
        }

        // ---- results
        let mut results: Vec<Value> = cand["results"].as_array().cloned().unwrap_or_default();
        // a table result of a business schema (B0-4): its contract names the schema, its table carries it
        let schemas: BTreeMap<String, String> = payload.get("analysis").and_then(|a| a["output_contract"]["results"].as_array()).into_iter().flatten()
            .filter_map(|r| Some((r["name"].as_str()?.to_string(), r["schema_id"].as_str()?.to_string()))).collect();
        for r in results.iter_mut().filter(|r| r["type"] == json!("table")) {
            if let Some(sid) = r["name"].as_str().and_then(|n| schemas.get(n)) {
                r["schema_id"] = json!(sid);
            }
        }
        // pass 1: identities (links between results need them before content is built)
        let mut items = Vec::new();
        for r in &results {
            let name = r["name"].as_str().unwrap_or("").to_string();
            let ty = r["type"].as_str().unwrap_or("").to_string();
            let binding = if mode == "overwrite" { prev_bindings.get(&name).cloned() } else { None };
            if ty == "control" {
                // a control is a new container each time (an overwrite deletes the last one), or nodes under a node
                // the wish read; there is no data entity
                let entity_id = match r["control"]["under_id"].as_str() {
                    Some(t) => t.to_string(),
                    None => {
                        let base = make_id(&[&group_id, &slug(&name)]);
                        if p.ctx.entity(&base)?.is_some() { make_id(&[&group_id, &slug(&name), req.run_id]) } else { base }
                    }
                };
                if let Some(was) = binding.as_ref().and_then(|b| b["type"].as_str()).filter(|t| *t != "control") {
                    p.problems.push(format!("The type of result \"{name}\" changed from {was} to control: it cannot be converted in place; use a different result name, or switch to \"Create a new set each time\""));
                }
                p.ids.insert(name.clone(), entity_id.clone());
                items.push(Item { r: r.clone(), name, ty, entity_id, existing: None, binding });
                continue;
            }
            let mut entity_id = match (&binding, ty.as_str()) {
                (_, "table_columns") => r["columns"]["target_id"].as_str().unwrap_or("").to_string(),
                (_, "table_rows") => r["rows"]["target_id"].as_str().unwrap_or("").to_string(),
                (Some(b), _) => b["entity_id"].as_str().unwrap_or("").to_string(),
                (None, _) => make_id(&[&group_id, &slug(&name)]),
            };
            let on_input = matches!(ty.as_str(), "table_columns" | "table_rows");
            let existing = if on_input { None } else { p.alive(&entity_id)? };
            if let (Some(b), Some(e)) = (&binding, &existing) {
                let was = b["type"].as_str().unwrap_or("");
                if was != ty {
                    p.problems.push(format!("The type of result \"{name}\" changed from {was} to {ty}: it cannot be converted in place; use a different result name, or switch to \"Create a new set each time\""));
                }
                if e.derived.as_ref().and_then(|d| d.get("wish_id")).and_then(Value::as_str) != Some(wish_id.as_str()) {
                    p.problems.push(format!("The target {} of result \"{name}\" does not belong to this wish block: it will not be taken over", e.entity_id));
                }
            }
            if existing.is_none() && !on_input {
                if let Some(other) = p.ctx.entity(&entity_id)? {
                    if other.alive() || other.type_id != type_for(&ty) {
                        // a deleted result of the same type would be revived by an id clash: take a fresh id instead
                        entity_id = make_id(&[&group_id, &slug(&name), req.run_id]);
                    } else {
                        entity_id = make_id(&[&group_id, &slug(&name), req.run_id]);
                    }
                }
            }
            if let Some(e) = &existing {
                // a hand edit is overwritten (D3): the run's rollback brings it back
                if e.derived.as_ref().is_some_and(|d| aiworkspace_core::freshness::hand_edited(e, d.get("generated_rev").and_then(Value::as_u64).unwrap_or(0))) {
                    p.warnings.push(warning("overwrote_manual", json!({ "name": name })));
                }
            }
            p.ids.insert(name.clone(), entity_id.clone());
            items.push(Item { r: r.clone(), name, ty, entity_id, existing, binding });
        }
        // the configuration the results are generated under: the wish as it is after this Commit
        let ConfigKeys { after, keys: mut wish_keys, assets, program_change } = config_keys(&wish, cand, req.run_id);
        p.assets.extend(assets);
        p.code_digests = after.get("program").and_then(|g| g["manifest"]["results"].as_object()).map(|r| r.iter().map(|(n, x)| (n.clone(), x["code_digest"].clone())).collect()).unwrap_or_default();
        let config = config_digest(&after);
        let program_digest = after.get("program").and_then(|p| p.get("digest")).cloned();
        let mut read_set = cand["read_set"].clone();
        for input in read_set.as_array_mut().into_iter().flatten() {
            if items.iter().any(|it| it.ty == "table_rows" && input["entity_id"] == json!(it.entity_id)) {
                input["version"]["mode"] = json!("fixed");
            }
        }
        let derived_base = |name: &str, approach: &Value| {
            let mut d = json!({ "wish_id": wish_id, "run_id": req.run_id, "executor": cand["executor"], "inputs": read_set,
                                "at": cand["executed_at"], "output_mode": mode, "group": group_id,
                                "config_digest": config, "result_key": name, "mode": cand.get("mode").cloned().unwrap_or(json!("generate")) });
            if approach.is_string() {
                d["approach"] = approach.clone();
            }
            if let Some(pd) = &program_digest {
                if approach == "program" {
                    d["program_digest"] = pd.clone();
                }
            }
            if cand["model_judgment"].as_array().is_some_and(|a| a.iter().any(|x| x == name)) {
                d["model_judgment"] = json!(true);
            }
            if cand["external_data"].as_array().is_some_and(|a| !a.is_empty()) && approach == "program" {
                d["external_data"] = json!(true);
            }
            d
        };

        // canvas group
        let group_exists = p.alive(&group_id)?.is_some();
        let mut cells_to_place: Vec<Place> = Vec::new();
        let mut bindings_out: Map<String, Value> = Map::new();
        let mut produced: Vec<String> = Vec::new();
        // composites go last: their slots take the Blocks of other results of this run
        let mut composites: Vec<&Item> = Vec::new();
        for it in &items {
            let approach = it.r.get("approach").cloned().unwrap_or(Value::Null);
            if it.ty == "control" && it.r["control"]["kind"] == json!(aiworkspace_core::types::COMPOSITE) {
                composites.push(it);
                continue;
            }
            if it.ty == "control" {
                let id_base = make_id(&[&wish_id, &slug(&it.name), req.run_id]);
                let (binding, summary) = plan_control(&mut p, it, &approach, surface.is_some(), &id_base, &mut cells_to_place)?;
                match binding.get("under") {
                    Some(_) => produced.extend(binding["nodes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string)),
                    None => produced.push(it.entity_id.clone()),
                }
                p.results_summary.push(summary);
                bindings_out.insert(it.name.clone(), binding);
                continue;
            }
            let mut action = if it.existing.is_some() { "update" } else { "create" };
            let mut cells: Vec<String> = it.binding.as_ref().and_then(|b| b["cells"].as_array()).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            let mut binding = json!({ "type": it.ty, "entity_id": it.entity_id, "approach": approach, "title": it.r.get("title") });
            let parent = folder_id.clone();
            let mut row_order: Option<Vec<String>> = None;
            let changed = match it.ty.as_str() {
                "richtext" => plan_richtext(&mut p, it, &parent)?,
                "record" | "video" => plan_record(&mut p, it, &parent)?,
                "table" => plan_table(&mut p, it, &parent, &mut binding, &mut row_order)?,
                "table_columns" => plan_columns(&mut p, it, &wish_id, req.run_id, &mut binding)?,
                "table_rows" => plan_rows(&mut p, it, &wish_id, req, &mut binding)?,
                "image" | "asset" => plan_asset(&mut p, it, &parent)?,
                "html" => plan_html(&mut p, it, &parent, &wish_id, &mut binding)?,
                t => {
                    p.problems.push(format!("Result \"{}\" has unsupported type {t}", it.name));
                    false
                }
            };
            if it.existing.is_some() && !changed {
                action = "unchanged";
            }
            let on_input = matches!(it.ty.as_str(), "table_columns" | "table_rows");
            if !on_input {
                p.ops.push(json!({ "op": "entity.set_derived", "entity_id": it.entity_id, "derived": derived_base(&it.name, &approach) }));
                produced.push(it.entity_id.clone());
            }
            // the program's row order is shown by its table Blocks (records have no order of their own)
            let order = row_order.filter(|ids| ids.len() <= MAX_ORDERED_ROWS).map(|ids| result_row_order(&ids));
            let order_digest = order.as_ref().map(|o| sha256_hex(canonical_json(o).unwrap_or_default().as_bytes())[..16].to_string());
            let mut reordered = false;
            if let Some(d) = &order_digest {
                binding["order_digest"] = json!(d);
            }
            // Blocks: existing ones keep their place, size and view settings (§10.2)
            cells.retain(|c| p.alive(c).ok().flatten().is_some());
            if it.existing.is_some() && cells.is_empty() {
                cells = p.cells_of(&it.entity_id)?.into_iter().map(|c| c.entity_id).collect();
            }
            if surface.is_some() && cells.is_empty() && !on_input {
                let views: Vec<Value> = match it.r.get("views").and_then(Value::as_array).filter(|v| !v.is_empty()) {
                    Some(v) => v.clone(),
                    None => vec![json!({ "renderer": it.r.get("renderer").and_then(Value::as_str).unwrap_or(default_renderer(&it.ty)) })],
                };
                for (vi, v) in views.iter().enumerate() {
                    // an HTML result is shown by the generic `html` Block running its definition (`def_ref`)
                    let renderer = if it.ty == "html" { "html".to_string() } else { v["renderer"].as_str().unwrap_or(default_renderer(&it.ty)).to_string() };
                    let cell_id = make_id(&[&it.entity_id, &format!("v{vi}")]);
                    let (w, h) = match v.get("size") {
                        Some(s) => (s["w"].as_f64().unwrap_or(400.0), s["h"].as_f64().unwrap_or(280.0)),
                        None => it.r.get("size").map(|s| (s["w"].as_f64().unwrap_or(400.0), s["h"].as_f64().unwrap_or(280.0))).unwrap_or_else(|| default_size(&renderer, &it.ty)),
                    };
                    let mut cp = json!({ "view": { "type": renderer }, "title": v.get("title").or_else(|| it.r.get("title")).cloned().unwrap_or(json!(it.name)) });
                    if it.ty == "html" {
                        cp["def_ref"] = json!({ "entity_id": it.entity_id });
                        if let Some(b) = binding.get("bindings").filter(|b| b.as_object().is_some_and(|o| !o.is_empty())) {
                            cp["bindings"] = b.clone();
                        }
                    } else {
                        cp["source_ref"] = json!({ "entity_id": it.entity_id });
                    }
                    if let Some(cfg) = v.get("config").filter(|c| c.is_object()) {
                        cp["config"] = map_view_config(cfg, &binding);
                    } else if let Some(cfg) = it.r.get("config").filter(|c| c.is_object()) {
                        cp["config"] = cfg.clone();
                    }
                    if renderer == "asset" {
                        cp["options"] = json!({ "fit": "contain" });
                    }
                    if let (true, Some(o)) = (renderer == "table", &order) {
                        cp["row_order"] = o.clone();
                    }
                    cells_to_place.push(Place { id: cell_id.clone(), type_id: TYPE_CELL, payload: cp, size: (w, h), auto_size: false, then: Vec::new() });
                    cells.push(cell_id);
                }
            } else if let Some(o) = &order {
                // a table Block follows the new row order unless the user sorted or reordered it
                let prev = it.binding.as_ref().and_then(|b| b.get("order_digest")).and_then(Value::as_str);
                for c in &cells {
                    let Some(cell) = p.alive(c)? else { continue };
                    let is_table = cell.payload.get("view").and_then(|v| v["type"].as_str()) == Some("table");
                    let sorted = cell.payload.get("sorts").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
                    let current = cell.payload.get("row_order").filter(|m| !m.is_null());
                    let current_digest = current.map(|m| sha256_hex(canonical_json(m).unwrap_or_default().as_bytes())[..16].to_string());
                    if is_table && !sorted && current_digest.as_deref() == prev && current != Some(o) {
                        p.ops.push(json!({ "op": "entity.set_keys", "entity_id": c, "keys": [{ "key": "row_order", "value": o, "expect": { "rev": cell.key_rev("row_order") } }] }));
                        reordered = true;
                    }
                }
            } else if it.ty == "html" {
                // a regenerated HTML Block keeps its place; its bindings follow the result
                for c in &cells {
                    if let Some(cell) = p.alive(c)? {
                        let want = binding.get("bindings").cloned().unwrap_or(json!({}));
                        if cell.payload.get("bindings").cloned().unwrap_or(json!({})) != want {
                            p.ops.push(json!({ "op": "entity.set_keys", "entity_id": c, "keys": [{ "key": "bindings", "value": want, "expect": { "rev": cell.key_rev("bindings") } }] }));
                        }
                    }
                }
            }
            binding["cells"] = json!(cells);
            p.results_summary.push(json!({ "name": it.name, "type": it.ty, "title": it.r.get("title"), "entity_id": it.entity_id, "action": action,
                                           "approach": approach, "blocks": binding["cells"].as_array().map_or(0, Vec::len), "reordered": reordered }));
            bindings_out.insert(it.name.clone(), binding);
        }
        for it in composites {
            let approach = it.r.get("approach").cloned().unwrap_or(Value::Null);
            let id_base = make_id(&[&wish_id, &slug(&it.name), req.run_id]);
            let (binding, summary) = plan_composite(&mut p, it, &approach, surface.is_some(), &id_base, &folder_id, &items, &mut bindings_out, &mut cells_to_place)?;
            match binding.get("under") {
                Some(_) => produced.extend(binding["nodes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string)),
                None => produced.push(it.entity_id.clone()),
            }
            p.results_summary.push(summary);
            bindings_out.insert(it.name.clone(), binding);
        }
        // results produced earlier and not this time: listed, never deleted (§10.2); a program re-run
        // leaves the written results as they are
        let mut missing = Vec::new();
        if mode == "overwrite" {
            for (name, b) in &prev_bindings {
                if bindings_out.contains_key(name) {
                    continue;
                }
                if p.alive(b["entity_id"].as_str().unwrap_or(""))?.is_some() {
                    missing.push(json!({ "name": name, "entity_id": b["entity_id"] }));
                }
            }
        }
        // layout of the new Blocks (§8.5 placement): right of / below the wish, in a two-column grid
        let mut group_rect = Value::Null;
        if let Some(s) = &surface {
            if !cells_to_place.is_empty() {
                let (ax, ay, aw, ah) = anchor;
                let placement_hint = cand.get("placement").and_then(Value::as_str).unwrap_or("right_of_wish");
                let col_w = cells_to_place.iter().map(|c| c.size.0).fold(0.0, f64::max);
                let mut x: f64 = 20.0;
                let mut y: f64 = 48.0;
                let mut row_h: f64 = 0.0;
                let mut col = 0;
                let start_y = if group_exists {
                    let mut max_y: f64 = 0.0;
                    for edge in p.ctx.children(&group_id)? {
                        if let Some(pl) = edge.placement {
                            let h = pl["h"].as_f64().unwrap_or(if pl["h"] == json!("auto") { CONTROL_SIZE.1 } else { 0.0 });
                            max_y = max_y.max(pl["y"].as_f64().unwrap_or(0.0) + h);
                        }
                    }
                    max_y + 20.0
                } else {
                    48.0
                };
                y = y.max(start_y);
                let mut max_x: f64 = 0.0;
                let mut max_y: f64 = 0.0;
                for c in &cells_to_place {
                    let (w, h) = c.size;
                    if col == 2 {
                        col = 0;
                        x = 20.0;
                        y += row_h + 20.0;
                        row_h = 0.0;
                    }
                    let key = p.next_key(&group_id)?;
                    let placement = if c.auto_size { json!({ "x": x, "y": y, "w": "auto", "h": "auto" }) } else { json!({ "x": x, "y": y, "w": w, "h": h }) };
                    p.ops.push(json!({ "op": "entity.create", "entity_id": c.id, "type_id": c.type_id, "parent_id": group_id, "order_key": key,
                                       "placement": placement, "payload": c.payload }));
                    p.ops.extend(c.then.iter().cloned());
                    max_x = max_x.max(x + w);
                    max_y = max_y.max(y + h);
                    row_h = row_h.max(h);
                    x += col_w + 20.0;
                    col += 1;
                }
                if !group_exists {
                    // `frame:<id>`: inside that frame (below its title) when it is on this Surface
                    let frame = match placement_hint.strip_prefix("frame:") {
                        Some(f) if p.alive(f)?.is_some() && surface_of(&p.ctx, f)?.as_deref() == Some(s.as_str()) => Some(abs_rect(&p.ctx, f)?),
                        _ => None,
                    };
                    let (gx, gy) = match (frame, placement_hint) {
                        (Some((fx, fy, _, _)), _) => (fx + 20.0, fy + 40.0),
                        (None, "below_wish") => (ax, ay + ah + 60.0),
                        _ => (ax + aw + 60.0, ay),
                    };
                    let offset = if mode == "new" { (seq.saturating_sub(1)) as f64 * 40.0 } else { 0.0 };
                    let rect = json!({ "x": gx + offset, "y": gy + offset, "w": max_x + 20.0, "h": max_y + 20.0 });
                    let key = p.next_key(s)?;
                    p.ops.insert(
                        if folder_exists { 0 } else { 1 },
                        json!({ "op": "entity.create", "entity_id": group_id, "type_id": TYPE_CONTAINER, "parent_id": s, "order_key": key, "placement": rect,
                                "payload": { "kind": "group", "layout": { "mode": "free" }, "title": title } }),
                    );
                    group_rect = rect;
                }
            }
        }
        if !group_exists && cells_to_place.is_empty() && surface.is_some() && p.ops.iter().any(|o| o["parent_id"] == json!(group_id)) {
            p.problems.push("Internal error: the result group is missing".into());
        }
        // ---- the wish: last run, program, refinements, appended inputs — the same commit (§11.4)
        let checks = cand.get("checks").cloned().unwrap_or(json!([]));
        let check_summary = summarize_checks(&checks);
        let last = json!({
            "run_id": req.run_id, "state": "succeeded", "at": cand["executed_at"], "seq": seq, "mode": cand.get("mode").cloned().unwrap_or(json!("generate")),
            "executor": cand["executor"], "group": group_id,
            "config_digest": config, "program_digest": program_digest, "read_set": read_set, "produced": produced,
            "missing": missing.iter().map(|m| m["entity_id"].clone()).collect::<Vec<_>>(), "checks": check_summary,
            "result_bindings": { "group": group_id, "folder": folder_id, "results": bindings_out },
        });
        wish_keys.push(json!({ "key": "last_run", "value": last, "expect": { "rev": wish.key_rev("last_run") } }));
        p.ops.push(json!({ "op": "entity.set_keys", "entity_id": wish_id, "keys": wish_keys }));
        // rows and fields the wish no longer produces go (D4): said, not asked
        for st in &p.structure {
            let name = st["name"].as_str().unwrap_or("");
            for c in st["changes"].as_array().into_iter().flatten().filter(|c| c["destructive"] == json!(true)) {
                p.warnings.push(match c["kind"].as_str() {
                    Some("delete_rows") => warning("deleted_rows", json!({ "name": name, "count": c["count"] })),
                    Some("delete_field") => warning("deleted_field", json!({ "name": name, "field": c["field"] })),
                    Some("change_type") => warning("changed_type", json!({ "name": name, "field": c["field"], "from": c["from"], "to": c["to"] })),
                    _ => warning("changed_structure", json!({ "name": name })),
                });
            }
        }
        for m in &missing {
            p.warnings.push(warning("not_produced", json!({ "name": m["name"] })));
        }
        let mut plan = Plan { operations: std::mem::take(&mut p.ops), preconditions, assets: std::mem::take(&mut p.assets), warnings: std::mem::take(&mut p.warnings), ..Default::default() };
        let size = canonical_json(&json!({ "o": plan.operations })).map(|s| s.len()).unwrap_or(0);
        if size > MAX_PLAN_BYTES {
            p.problems.push(format!("The application is about {} MiB, over the limit for a single commit: reduce the size of the results", size / (1024 * 1024)));
        }
        if plan.operations.len() > 9000 {
            p.problems.push("The application contains too many operations: reduce the size of the results".into());
        }
        let failed_checks: Vec<Value> = checks.as_array().into_iter().flatten().filter(|c| c["status"] == json!("failed")).cloned().collect();
        plan.ready = p.problems.is_empty();
        plan.digest = sha256_hex(canonical_json(&json!({ "o": plan.operations, "p": plan.preconditions }))?.as_bytes())[..32].to_string();
        plan.summary = json!({
            "mode": mode,
            "group": { "group_id": group_id, "folder_id": folder_id, "surface_id": surface, "exists": group_exists, "rect": group_rect, "title": title },
            "results": p.results_summary, "missing": missing, "structure": p.structure, "destructive": p.destructive,
            "appended_inputs": cand["appended_inputs"], "program": program_change, "refinements": cand["refinements"],
            "checks": checks, "failed_checks": failed_checks.len(), "problems": p.problems, "operations": plan.operations.len(), "config_digest": config,
        });
        Ok(plan)
    }
}

fn type_for(ty: &str) -> &'static str {
    match ty {
        "richtext" => TYPE_RICHTEXT,
        "record" | "video" => TYPE_RECORD,
        "table" => TYPE_TABLE,
        "image" | "asset" => TYPE_ASSET,
        "html" => TYPE_BLOCK_DEF,
        _ => "",
    }
}

pub fn summarize_checks(checks: &Value) -> Value {
    let mut passed = 0;
    let mut failed = 0;
    let mut not_run = 0;
    let mut review = 0;
    for c in checks.as_array().into_iter().flatten() {
        match c["status"].as_str().unwrap_or("") {
            "passed" => passed += 1,
            "failed" => failed += 1,
            "review" => review += 1,
            _ => not_run += 1,
        }
    }
    json!({ "passed": passed, "failed": failed, "not_run": not_run, "review": review,
            "items": checks.as_array().map(|a| a.iter().map(|c| json!({ "id": c["id"], "kind": c["kind"], "status": c["status"], "text": c["text"] })).collect::<Vec<_>>()).unwrap_or_default() })
}

fn surface_of(ctx: &dyn ReadCtx, id: &str) -> WsResult<Option<String>> {
    Ok(aiworkspace_core::plan::surface_of(ctx, id)?.map(|s| s.entity_id))
}

/// A Block's rectangle in Surface coordinates.
fn abs_rect(ctx: &dyn ReadCtx, id: &str) -> WsResult<(f64, f64, f64, f64)> {
    let edge = ctx.edge(id)?;
    let pl = edge.as_ref().and_then(|e| e.placement.clone()).unwrap_or(json!({}));
    let (mut x, mut y) = (pl["x"].as_f64().unwrap_or(0.0), pl["y"].as_f64().unwrap_or(0.0));
    let (w, h) = (pl["w"].as_f64().unwrap_or(0.0), pl["h"].as_f64().unwrap_or(0.0));
    let mut parent = edge.map(|e| e.parent_id);
    for _ in 0..32 {
        let Some(pid) = parent.clone() else { break };
        let Some(pe) = ctx.edge(&pid)? else { break };
        if ctx.entity(&pid)?.is_some_and(|e| e.type_id == TYPE_CONTAINER && e.payload.get("kind").and_then(Value::as_str) == Some("surface")) {
            break;
        }
        if let Some(pp) = &pe.placement {
            x += pp["x"].as_f64().unwrap_or(0.0);
            y += pp["y"].as_f64().unwrap_or(0.0);
        }
        parent = Some(pe.parent_id);
    }
    Ok((x, y, w, h))
}

/// View configuration writes field names; Blocks store field ids (§8.5).
fn map_view_config(cfg: &Value, binding: &Value) -> Value {
    let fields = binding.get("fields").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut out = cfg.clone();
    if let Some(o) = out.as_object_mut() {
        for (_, v) in o.iter_mut() {
            if let Some(s) = v.as_str() {
                if let Some(fid) = fields.get(s).and_then(Value::as_str) {
                    *v = json!(fid);
                }
            }
        }
    }
    out
}

// ---- per type

struct Item {
    r: Value,
    name: String,
    ty: String,
    entity_id: String,
    existing: Option<EntityRow>,
    binding: Option<Value>,
}

impl Item {
    fn r(&self) -> &Value {
        &self.r
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn entity_id(&self) -> &str {
        &self.entity_id
    }
    fn existing(&self) -> Option<&EntityRow> {
        self.existing.as_ref()
    }
    fn binding(&self) -> Option<&Value> {
        self.binding.as_ref()
    }
}

fn link_resolver<'b>(p: &'b Planner) -> impl Fn(&str) -> Option<Value> + 'b {
    move |s: &str| {
        let (scheme, target) = s.split_once(':')?;
        match scheme {
            "result" => p.ids.get(target).map(|id| json!({ "entity_id": id })),
            "input" => p.inputs.get(target).map(|id| json!({ "entity_id": id })),
            "entity" if aiworkspace_core::id::is_valid_id(target) => Some(json!({ "entity_id": target })),
            "image" | "embed" => p.ctx.entity(target).ok().flatten()
                .filter(|e| e.alive() && if scheme == "image" { aiworkspace_core::types::is_image(e) } else { e.type_id == TYPE_CELL })
                .map(|_| json!({ "entity_id": target })),
            _ => None,
        }
    }
}

fn block_prefix(entity_id: &str) -> String {
    format!("b{}", short_hash(entity_id, 8))
}

fn plan_richtext(p: &mut Planner, it: &Item, parent: &str) -> WsResult<bool> {
    let md = it.r()["markdown"].as_str().unwrap_or("");
    let ast = {
        let resolve = link_resolver(p);
        aiworkspace_core::markdown::to_richtext(md, &block_prefix(it.entity_id()), &resolve)?
    };
    match it.existing() {
        Some(e) => {
            let rt = p.ctx.richtext(&e.entity_id)?.ok_or_else(|| WsError::io("rich text state missing"))?;
            let ops = richtext::diff_blocks(&e.entity_id, &rt.meta.ast, &ast, &rt.meta.block_index)?;
            let changed = !ops.is_empty();
            p.ops.extend(ops);
            Ok(changed)
        }
        None => {
            let key = p.next_key(parent)?;
            p.ops.push(json!({ "op": "entity.create", "entity_id": it.entity_id(), "type_id": TYPE_RICHTEXT, "parent_id": parent, "order_key": key,
                               "name": it.name(), "payload": { "content": ast } }));
            Ok(true)
        }
    }
}

/// `record.properties: [{ name, type, key? }]`, `record.props: { name: value }`.
fn plan_record(p: &mut Planner, it: &Item, parent: &str) -> WsResult<bool> {
    let rec = &it.r()["record"];
    let existing_schema = it.existing().map(|e| aiworkspace_core::types::record_schema(&e.payload).unwrap_or_default()).unwrap_or_default();
    let by_name: BTreeMap<String, String> = existing_schema.values().map(|d| (d.name.clone(), d.field_id.clone())).collect();
    let mut props_schema = Vec::new();
    let mut props = Map::new();
    let mut used = BTreeSet::new();
    for (i, prop) in rec["properties"].as_array().into_iter().flatten().enumerate() {
        let name = prop["name"].as_str().unwrap_or("").to_string();
        let ty = prop["type"].as_str().unwrap_or("text");
        let key = by_name
            .get(&name)
            .cloned()
            .or_else(|| prop["key"].as_str().filter(|k| aiworkspace_core::id::is_valid_id(k)).map(str::to_string))
            .or_else(|| {
                let s: String = name.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                aiworkspace_core::id::is_valid_id(&s).then_some(s)
            })
            .unwrap_or_else(|| format!("k{}", i + 1));
        let key = if used.contains(&key) { format!("{key}{}", i + 1) } else { key };
        used.insert(key.clone());
        let mut def = json!({ "key": key, "name": name, "type": ty });
        let ft = field_type(ty);
        let scale = match ft {
            FieldType::Decimal => Some(prop["scale"].as_u64().unwrap_or(2) as u8),
            FieldType::Currency => prop["scale"].as_u64().map(|s| s.min(18) as u8),
            _ => None,
        };
        if let Some(s) = scale {
            def["scale"] = json!(s);
        }
        if ft == FieldType::Currency {
            def["currency"] = json!(default_currency(prop["currency"].as_str(), &mut rec["props"].get(&name).into_iter()));
        }
        let mut options = BTreeMap::new();
        if matches!(ft, FieldType::Select | FieldType::MultiSelect) {
            let labels: Vec<String> = prop["options"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            def["options"] = json!(labels.iter().enumerate().map(|(j, l)| json!({ "option_id": format!("o{}", j + 1), "label": l })).collect::<Vec<_>>());
            options = labels.iter().enumerate().map(|(j, l)| (l.clone(), format!("o{}", j + 1))).collect();
        }
        if let Some(v) = rec["props"].get(&name).and_then(|v| store_value(ft, scale, &options, v)) {
            props.insert(key, v);
        }
        props_schema.push(def);
    }
    let schema = json!({ "properties": props_schema });
    match it.existing() {
        Some(e) => {
            let cur = aiworkspace_core::types::record_nested(&e.payload);
            let mut keys = Vec::new();
            if cur["schema"] != schema {
                keys.push(json!({ "key": "schema", "value": schema, "expect": { "rev": e.key_rev("schema") } }));
                for k in cur["props"].as_object().into_iter().flatten().map(|(k, _)| k.clone()) {
                    if !props.contains_key(&k) {
                        keys.push(json!({ "key": format!("p:{k}"), "value": Value::Null, "expect": { "rev": e.key_rev(&format!("p:{k}")) } }));
                    }
                }
            }
            for (k, v) in &props {
                if cur["props"].get(k) != Some(v) {
                    keys.push(json!({ "key": format!("p:{k}"), "value": v, "expect": { "rev": e.key_rev(&format!("p:{k}")) } }));
                }
            }
            let changed = !keys.is_empty();
            if changed {
                // nulls unset a property
                let (set, unset): (Vec<Value>, Vec<Value>) = keys.into_iter().partition(|k| !k["value"].is_null());
                if !set.is_empty() {
                    p.ops.push(json!({ "op": "entity.set_keys", "entity_id": e.entity_id, "keys": set }));
                }
                if !unset.is_empty() {
                    p.ops.push(json!({ "op": "entity.unset_keys", "entity_id": e.entity_id, "keys": unset.iter().map(|k| json!({ "key": k["key"], "expect": k["expect"] })).collect::<Vec<_>>() }));
                }
            }
            Ok(changed)
        }
        None => {
            let key = p.next_key(parent)?;
            p.ops.push(json!({ "op": "entity.create", "entity_id": it.entity_id(), "type_id": TYPE_RECORD, "parent_id": parent, "order_key": key,
                               "name": it.name(), "payload": { "schema": schema, "props": props } }));
            Ok(true)
        }
    }
}

/// Field definitions with option ids for `table` / `table_columns`: existing ids are kept by name,
/// new ones numbered after them.
struct FieldPlan {
    field_id: String,
    name: String,
    ty: FieldType,
    scale: Option<u8>,
    /// label → option id
    options: BTreeMap<String, String>,
    new_options: Vec<(String, String)>,
    rev: Option<u64>,
    /// An existing decimal field too narrow for the values: its `def_rev`, migrated to `scale`.
    widen: Option<u64>,
    def: Value,
}

/// Fraction digits a decimal column needs so that no program value is rounded (at most 6).
fn needed_scale(rows: &[&Map<String, Value>], name: &str) -> u8 {
    let digits = |v: &Value| {
        let s = match v {
            Value::Number(n) => n.as_f64().map(|f| format!("{f}")).unwrap_or_default(),
            Value::String(s) => s.trim().to_string(),
            _ => String::new(),
        };
        s.split_once('.').map_or(0, |(_, f)| f.trim_end_matches('0').len())
    };
    rows.iter().filter_map(|r| r.get(name)).map(digits).max().unwrap_or(0).min(6) as u8
}

fn field_plans(spec: &[Value], rows: &[&Map<String, Value>], existing: &[FieldRow], prefix: &str, taken_ids: &BTreeSet<String>, schema_ids: &[String]) -> Vec<FieldPlan> {
    let mut ids: BTreeSet<String> = taken_ids.clone();
    let mut n = existing.len() + 1;
    let mut out = Vec::new();
    for f in spec {
        let name = f["name"].as_str().unwrap_or("").to_string();
        let ty = field_type(f["type"].as_str().unwrap_or("text"));
        let cur = existing.iter().find(|x| x.def.name == name && x.def.ty == ty);
        let field_id = match cur {
            Some(c) => c.field_id.clone(),
            None if schema_ids.contains(&name) && ids.insert(name.clone()) => name.clone(),
            None => loop {
                let id = format!("{prefix}{n}");
                n += 1;
                if !ids.contains(&id) {
                    ids.insert(id.clone());
                    break id;
                }
            },
        };
        // decimals are never rounded silently: the declared scale, else what the values need; an
        // existing field keeps its scale unless that is too small
        let (scale, widen) = if ty == FieldType::Currency {
            (f["scale"].as_u64().map(|s| s.min(18) as u8).or_else(|| cur.and_then(|c| c.def.scale)), None)
        } else if ty == FieldType::Decimal {
            let need = f["scale"].as_u64().map_or_else(|| needed_scale(rows, &name), |s| s.min(18) as u8);
            match cur.and_then(|c| c.def.scale.map(|s| (s, c.def_rev))) {
                Some((s, rev)) if s < need => (Some(need), Some(rev)),
                Some((s, _)) => (Some(s), None),
                None => (Some(need), None),
            }
        } else {
            (None, None)
        };
        let mut options: BTreeMap<String, String> = cur.and_then(|c| c.def.options.as_ref()).map(|o| o.iter().map(|x| (x.label.clone(), x.option_id.clone())).collect()).unwrap_or_default();
        let mut new_options = Vec::new();
        if matches!(ty, FieldType::Select | FieldType::MultiSelect) {
            let mut labels: Vec<String> = f["options"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            for r in rows {
                match r.get(&name) {
                    Some(Value::String(s)) if !s.is_empty() => labels.push(s.clone()),
                    Some(Value::Array(a)) => labels.extend(a.iter().filter_map(Value::as_str).map(str::to_string)),
                    _ => {}
                }
            }
            let mut on = options.len() + 1;
            for l in labels {
                if !options.contains_key(&l) {
                    let mut oid = format!("o{on}");
                    while options.values().any(|x| *x == oid) {
                        on += 1;
                        oid = format!("o{on}");
                    }
                    on += 1;
                    options.insert(l.clone(), oid.clone());
                    new_options.push((l, oid));
                }
            }
        }
        let mut def = json!({ "field_id": field_id, "name": name, "type": ty.as_str() });
        if let Some(s) = scale {
            def["scale"] = json!(s);
        }
        if ty == FieldType::Currency {
            // an existing field keeps its default currency (stored values carry their own)
            let code = cur.and_then(|c| c.def.currency.clone()).unwrap_or_else(|| default_currency(f["currency"].as_str(), &mut rows.iter().filter_map(|r| r.get(&name))));
            def["currency"] = json!(code);
        }
        if matches!(ty, FieldType::Select | FieldType::MultiSelect) {
            let mut opts: Vec<(&String, &String)> = options.iter().collect();
            opts.sort_by_key(|(_, id)| id[1..].parse::<u64>().unwrap_or(u64::MAX));
            def["options"] = json!(opts.iter().map(|(l, id)| json!({ "option_id": id, "label": l })).collect::<Vec<_>>());
        }
        out.push(FieldPlan { field_id, name, ty, scale, options, new_options, rev: cur.map(|c| c.def_rev), widen, def });
    }
    out
}

/// A decimal field that must hold more fraction digits is migrated before its values are written.
fn widen_op(f: &FieldPlan, source_id: &str, changes: &mut Vec<Value>, ops: &mut Vec<Value>) {
    if let (Some(rev), Some(scale)) = (f.widen, f.scale) {
        changes.push(json!({ "kind": "widen_scale", "field": f.name, "to": scale }));
        ops.push(json!({ "op": "table.migrate_field", "source_id": source_id, "field_id": f.field_id, "expect": { "rev": rev }, "to": { "type": "decimal", "scale": scale } }));
    }
}

/// Table results keep the program's row order on their Blocks up to this many rows.
const MAX_ORDERED_ROWS: usize = 1000;

/// A table Block's `row_order` for rows in this order (fixed-width keys sort as listed).
fn result_row_order(ids: &[String]) -> Value {
    let width = format!("{:x}", ids.len()).len();
    Value::Object(ids.iter().enumerate().map(|(i, id)| (id.clone(), json!(format!("0000000000000000!wish!{:0>w$x}x", i, w = width)))).collect())
}

fn plan_table(p: &mut Planner, it: &Item, parent: &str, binding: &mut Value, row_order: &mut Option<Vec<String>>) -> WsResult<bool> {
    let t = &it.r()["table"];
    let rows: Vec<&Map<String, Value>> = t["rows"].as_array().into_iter().flatten().filter_map(Value::as_object).collect();
    let key: Vec<String> = t["key"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let spec: Vec<Value> = t["fields"].as_array().cloned().unwrap_or_default();
    let existing_fields: Vec<FieldRow> = match it.existing() {
        Some(e) => live_fields(&p.ctx, &e.entity_id)?,
        None => Vec::new(),
    };
    let all_ids: BTreeSet<String> = match it.existing() {
        Some(e) => p.ctx.fields(&e.entity_id)?.into_iter().map(|f| f.field_id).collect(),
        None => BTreeSet::new(),
    };
    // the fields of its schema: a result field named like one of them takes its id
    let schema = it.r()["schema_id"].as_str().map(str::to_string);
    let schema_ids: Vec<String> = match schema.as_deref() {
        None => Vec::new(),
        Some(sid) if aiworkspace_core::standard::is_standard_schema(sid) => aiworkspace_core::standard::schema_field_ids(sid),
        Some(sid) => match aiworkspace_core::standard::user_schema_fields(&p.ctx, sid)? {
            Some((_, f)) => f.into_iter().map(|(id, _)| id).collect(),
            None => {
                p.problems.push(format!("Result \"{}\" names schema {sid}, which no table of this Workspace defines (a table with that schema_id and a source.def)", it.name()));
                Vec::new()
            }
        },
    };
    if let (Some(e), Some(sid)) = (it.existing(), schema.as_deref()) {
        if e.schema_id.as_deref() != Some(sid) {
            p.problems.push(format!("Result \"{}\" now names schema {sid}, but its table was made without it: use a different result name, or switch to \"Create a new set each time\"", it.name()));
        }
    }
    let fps = field_plans(&spec, &rows, &existing_fields, "f", &all_ids, &schema_ids);
    // record ids from the logical key (or the row position when the result has no key)
    let mut desired: Vec<(String, Map<String, Value>)> = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, r) in rows.iter().enumerate() {
        let id = if key.is_empty() {
            format!("p{}", i + 1)
        } else {
            record_id_for_key(&key.iter().map(|k| r.get(k).cloned().unwrap_or(Value::Null)).collect::<Vec<_>>())
        };
        if !seen.insert(id.clone()) {
            p.problems.push(format!("Result \"{}\" has duplicate values for key {}", it.name(), key.join("+")));
            break;
        }
        let mut vals = Map::new();
        for f in &fps {
            if let Some(v) = r.get(&f.name).and_then(|v| store_value(f.ty, f.scale, &f.options, v)) {
                vals.insert(f.field_id.clone(), v);
            }
        }
        desired.push((id, vals));
    }
    binding["key"] = json!(key);
    binding["fields"] = json!(fps.iter().map(|f| (f.name.clone(), json!(f.field_id))).collect::<Map<String, Value>>());
    *row_order = Some(desired.iter().map(|(id, _)| id.clone()).collect());
    let sid = it.entity_id().to_string();
    match it.existing() {
        None => {
            let key_field = fps.iter().find(|f| key.first() == Some(&f.name) && f.ty == FieldType::Text).or_else(|| fps.iter().find(|f| f.ty == FieldType::Text));
            let mut payload = json!({ "fields": fps.iter().map(|f| f.def.clone()).collect::<Vec<_>>() });
            if let Some(kf) = key_field {
                payload["title_field_id"] = json!(kf.field_id);
            }
            // a standard table's title field is `title`
            if schema.as_deref().is_some_and(aiworkspace_core::standard::is_standard_schema) && fps.iter().any(|f| f.field_id == "title") {
                payload["title_field_id"] = json!("title");
            }
            let k = p.next_key(parent)?;
            let mut create = json!({ "op": "entity.create", "entity_id": sid, "type_id": TYPE_TABLE, "parent_id": parent, "order_key": k, "name": it.name(), "payload": payload });
            if let Some(s) = &schema {
                create["schema_id"] = json!(s);
            }
            p.ops.push(create);
            for chunk in desired.chunks(CHUNK) {
                p.ops.push(json!({ "op": "table.insert_records", "source_id": sid, "records": chunk.iter().map(|(id, v)| json!({ "record_id": id, "values": v })).collect::<Vec<_>>() }));
            }
            Ok(true)
        }
        Some(e) => {
            let mut changes = Vec::new();
            let mut ops = Vec::new();
            let prev_fields: BTreeMap<String, String> = it
                .binding()
                .and_then(|b| b["fields"].as_object())
                .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
                .unwrap_or_default();
            // fields: the wish's own fields that are gone or changed type are removed (destructive);
            // fields a person added to the result table are left alone
            for f in &existing_fields {
                let produced_by_wish = prev_fields.values().any(|id| *id == f.field_id);
                let still = fps.iter().any(|x| x.field_id == f.field_id);
                if produced_by_wish && !still {
                    changes.push(json!({ "kind": "delete_field", "field": f.def.name, "destructive": true }));
                    ops.push(json!({ "op": "table.delete_field", "source_id": sid, "field_id": f.field_id, "expect": { "rev": f.def_rev } }));
                    p.destructive = true;
                }
            }
            for f in &fps {
                if f.rev.is_none() {
                    if existing_fields.iter().any(|x| x.def.name == f.name) {
                        let old = existing_fields.iter().find(|x| x.def.name == f.name).unwrap();
                        if prev_fields.values().any(|id| *id == old.field_id) {
                            changes.push(json!({ "kind": "change_type", "field": f.name, "from": old.def.ty.as_str(), "to": f.ty.as_str(), "destructive": true }));
                            ops.push(json!({ "op": "table.delete_field", "source_id": sid, "field_id": old.field_id, "expect": { "rev": old.def_rev } }));
                            p.destructive = true;
                        } else {
                            p.problems.push(format!("Field \"{1}\" of result \"{0}\" conflicts with a manually added field of the same name", it.name(), f.name));
                            continue;
                        }
                    } else {
                        changes.push(json!({ "kind": "add_field", "field": f.name, "type": f.ty.as_str() }));
                    }
                    ops.push(json!({ "op": "table.add_field", "source_id": sid, "field": f.def }));
                } else {
                    widen_op(f, &sid, &mut changes, &mut ops);
                    for (label, oid) in &f.new_options {
                        ops.push(json!({ "op": "table.add_option", "source_id": sid, "field_id": f.field_id, "option": { "option_id": oid, "label": label }, "expect": { "rev": f.rev } }));
                    }
                }
            }
            if key != it.binding().and_then(|b| b["key"].as_array()).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>()).unwrap_or_default()
                && it.binding().is_some()
            {
                changes.push(json!({ "kind": "key_changed", "key": key }));
            }
            // rows: by record id
            let mut current: BTreeMap<String, RecordRow> = BTreeMap::new();
            p.ctx.scan_records(&sid, &mut |r| {
                if r.alive() {
                    current.insert(r.record_id.clone(), r.clone());
                }
                Ok(true)
            })?;
            let desired_ids: BTreeSet<&String> = desired.iter().map(|(id, _)| id).collect();
            let mut deletes = Vec::new();
            for (id, r) in &current {
                if desired_ids.contains(id) {
                    continue;
                }
                // rows the wish wrote (program provenance) go; rows a person added stay
                let by_program = r.meta.values().any(|m| m.get("derived").is_some()) || id.starts_with('k') || id.starts_with('p');
                if by_program {
                    deletes.push(json!({ "record_id": id, "expect": { "rev": r.rev } }));
                }
            }
            if !deletes.is_empty() {
                changes.push(json!({ "kind": "delete_rows", "count": deletes.len(), "destructive": true }));
                p.destructive = true;
                for chunk in deletes.chunks(CHUNK) {
                    ops.push(json!({ "op": "table.delete_records", "source_id": sid, "records": chunk }));
                }
            }
            let mut inserts = Vec::new();
            let mut sets = Vec::new();
            let mut unsets = Vec::new();
            for (id, vals) in &desired {
                match current.get(id) {
                    None => inserts.push(json!({ "record_id": id, "values": vals })),
                    Some(r) => {
                        for f in &fps {
                            let want = vals.get(&f.field_id);
                            let have = r.values.get(&f.field_id);
                            if want == have {
                                continue;
                            }
                            match want {
                                Some(v) => sets.push(json!({ "record_id": id, "field_id": f.field_id, "value": v, "expect": { "rev": r.value_rev(&f.field_id) } })),
                                None => unsets.push(json!({ "record_id": id, "field_id": f.field_id, "expect": { "rev": r.value_rev(&f.field_id) } })),
                            }
                        }
                    }
                }
            }
            if !inserts.is_empty() {
                changes.push(json!({ "kind": "insert_rows", "count": inserts.len() }));
                for chunk in inserts.chunks(CHUNK) {
                    ops.push(json!({ "op": "table.insert_records", "source_id": sid, "records": chunk }));
                }
            }
            if !sets.is_empty() {
                changes.push(json!({ "kind": "update_values", "count": sets.len() }));
                for chunk in sets.chunks(CHUNK * 4) {
                    ops.push(json!({ "op": "table.set_values", "source_id": sid, "values": chunk }));
                }
            }
            if !unsets.is_empty() {
                changes.push(json!({ "kind": "clear_values", "count": unsets.len() }));
                for chunk in unsets.chunks(CHUNK * 4) {
                    ops.push(json!({ "op": "table.unset_values", "source_id": sid, "values": chunk }));
                }
            }
            let changed = !ops.is_empty();
            if !changes.is_empty() {
                p.structure.push(json!({ "name": it.name(), "entity_id": sid, "changes": changes, "rows_before": current.len(), "rows_after": desired.len() }));
            }
            let _ = e;
            p.ops.extend(ops);
            Ok(changed)
        }
    }
}

/// Derived columns on an input table (§10.4): only the wish's own fields are written.
fn plan_columns(p: &mut Planner, it: &Item, wish_id: &str, run_id: &str, binding: &mut Value) -> WsResult<bool> {
    let c = &it.r()["columns"];
    let tid = c["target_id"].as_str().unwrap_or("").to_string();
    let Some(table) = p.alive(&tid)?.filter(|t| t.type_id == TYPE_TABLE) else {
        p.problems.push(format!("The target table of derived-column result \"{}\" does not exist", it.name()));
        return Ok(false);
    };
    let fields = live_fields(&p.ctx, &tid)?;
    let all_ids: BTreeSet<String> = p.ctx.fields(&tid)?.into_iter().map(|f| f.field_id).collect();
    let owned: BTreeMap<String, String> = it
        .binding()
        .and_then(|b| b["fields"].as_object())
        .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
        .unwrap_or_default();
    let spec: Vec<Value> = c["fields"].as_array().cloned().unwrap_or_default();
    let values: Map<String, Value> = c["values"].as_object().cloned().unwrap_or_default();
    let rows: Vec<&Map<String, Value>> = values.values().filter_map(Value::as_object).collect();
    // fields: the wish's own by id; a new one must not collide with a person's field name
    let own_rows: Vec<FieldRow> = fields.iter().filter(|f| owned.values().any(|id| *id == f.field_id)).cloned().collect();
    let prefix = format!("w{}", short_hash(&format!("{wish_id}/{}", it.name()), 6));
    let mut fps = field_plans(&spec, &rows, &own_rows, &format!("{prefix}-"), &all_ids, &[]);
    let mut ops = Vec::new();
    let mut changes = Vec::new();
    for f in &mut fps {
        if owned.get(&f.name).is_some_and(|id| !fields.iter().any(|x| x.field_id == *id)) {
            // the person deleted the wish's column: the run writes it again, and says so
            p.warnings.push(warning("recreated_column", json!({ "name": it.name(), "field": f.name })));
            changes.push(json!({ "kind": "recreate_field", "field": f.name }));
        }
        if f.rev.is_none() {
            if fields.iter().any(|x| x.def.name == f.name) {
                p.problems.push(format!("Derived column \"{}\" has the same name as an existing field of the table: use a different column name", f.name));
                continue;
            }
            f.def["maintained_by"] = json!("program");
            changes.push(json!({ "kind": "add_field", "field": f.name, "type": f.ty.as_str() }));
            ops.push(json!({ "op": "table.add_field", "source_id": tid, "field": f.def }));
        } else {
            widen_op(&f, &tid, &mut changes, &mut ops);
            for (label, oid) in &f.new_options {
                ops.push(json!({ "op": "table.add_option", "source_id": tid, "field_id": f.field_id, "option": { "option_id": oid, "label": label }, "expect": { "rev": f.rev } }));
            }
        }
    }
    // the wish's own fields that are not produced any more are removed (destructive)
    for (name, id) in &owned {
        if !fps.iter().any(|f| f.field_id == *id) {
            if let Some(f) = fields.iter().find(|x| x.field_id == *id) {
                changes.push(json!({ "kind": "delete_field", "field": name, "destructive": true }));
                ops.push(json!({ "op": "table.delete_field", "source_id": tid, "field_id": id, "expect": { "rev": f.def_rev } }));
                p.destructive = true;
            }
        }
    }
    // values; cells changed by hand are overwritten and counted (D3)
    let mut sets = Vec::new();
    let mut manual_cells = 0;
    for (rid, vals) in &values {
        let Some(r) = p.ctx.record(&tid, rid)?.filter(|r| r.alive()) else { continue };
        let Some(vals) = vals.as_object() else { continue };
        for f in &fps {
            let want = vals.get(&f.name).and_then(|v| store_value(f.ty, f.scale, &f.options, v));
            let have = r.values.get(&f.field_id);
            if want.as_ref() == have {
                continue;
            }
            if r.meta.get(&f.field_id).is_some_and(|m| m["manual_override"] == json!(true)) {
                manual_cells += 1;
            }
            if let Some(v) = want {
                sets.push(json!({ "record_id": rid, "field_id": f.field_id, "value": v, "expect": { "rev": r.value_rev(&f.field_id) } }));
            }
        }
    }
    if manual_cells > 0 {
        p.warnings.push(warning("overwrote_manual_cells", json!({ "name": it.name(), "count": manual_cells })));
    }
    if !sets.is_empty() {
        changes.push(json!({ "kind": "update_values", "count": sets.len() }));
        for chunk in sets.chunks(CHUNK * 4) {
            ops.push(json!({ "op": "table.set_values", "source_id": tid, "values": chunk, "derived": { "wish_id": wish_id, "run_id": run_id, "result_key": it.name() } }));
        }
    }
    if !changes.is_empty() {
        p.structure.push(json!({ "name": it.name(), "entity_id": tid, "changes": changes, "manual_cells": manual_cells }));
    }
    binding["entity_id"] = json!(tid);
    binding["target"] = c["target"].clone();
    binding["fields"] = json!(fps.iter().map(|f| (f.name.clone(), json!(f.field_id))).collect::<Map<String, Value>>());
    let changed = !ops.is_empty();
    p.ops.extend(ops);
    let _ = table;
    Ok(changed)
}

type NamedField = (String, FieldRow, BTreeMap<String, String>);

fn stored_cell(r: &Map<String, Value>, (name, f, options): &NamedField) -> Option<Option<Value>> {
    r.get(name).map(|v| store_value(f.def.ty, f.def.scale, options, v))
}

fn row_key(key: &[String], fields: &[NamedField], r: &Map<String, Value>) -> Vec<Value> {
    key.iter().filter_map(|k| fields.iter().find(|f| f.0 == *k)).map(|f| stored_cell(r, f).flatten().unwrap_or(Value::Null)).collect()
}

fn named_rows(ctx: &SqlCtx, tid: &str, key: &[String], fields: &[NamedField], rows: &[&Map<String, Value>]) -> WsResult<Vec<Option<String>>> {
    let mut by_key: BTreeMap<String, String> = BTreeMap::new();
    if !key.is_empty() {
        let ids: Vec<String> = key.iter().filter_map(|k| fields.iter().find(|f| f.0 == *k)).map(|f| f.1.field_id.clone()).collect();
        ctx.scan_records(tid, &mut |r| {
            if r.alive() {
                let k: Vec<Value> = ids.iter().map(|f| r.values.get(f).cloned().unwrap_or(Value::Null)).collect();
                by_key.entry(json!(k).to_string()).or_insert_with(|| r.record_id.clone());
            }
            Ok(true)
        })?;
    }
    Ok(rows
        .iter()
        .map(|r| r.get("_id").and_then(Value::as_str).map(str::to_string).or_else(|| (!key.is_empty()).then(|| by_key.get(&json!(row_key(key, fields, r)).to_string()).cloned()).flatten()))
        .collect())
}

pub fn guard_rows(ctx: &SqlCtx, results: &mut [Value]) -> WsResult<()> {
    for t in results.iter_mut().filter_map(|r| r.get_mut("rows")).filter(|t| t["target_id"].is_string()) {
        let tid = t["target_id"].as_str().unwrap_or("").to_string();
        let live = live_fields(ctx, &tid)?;
        let key: Vec<String> = t["key"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let fields: Vec<NamedField> = t["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let row = live.iter().find(|x| Some(x.field_id.as_str()) == f["field_id"].as_str())?;
                Some((f["name"].as_str()?.to_string(), row.clone(), row.def.options.iter().flatten().map(|o| (o.label.clone(), o.option_id.clone())).collect()))
            })
            .collect();
        let ids = {
            let rows: Vec<&Map<String, Value>> = t["rows"].as_array().into_iter().flatten().filter_map(Value::as_object).collect();
            named_rows(ctx, &tid, &key, &fields, &rows)?
        };
        for (row, id) in t["rows"].as_array_mut().into_iter().flatten().zip(ids) {
            let Some(rec) = id.map(|i| ctx.record(&tid, &i)).transpose()?.flatten().filter(|r| r.alive()) else { continue };
            row["_id"] = json!(rec.record_id);
            row["_revs"] = fields.iter().map(|f| (f.1.field_id.clone(), json!(rec.value_rev(&f.1.field_id)))).collect::<Map<String, Value>>().into();
        }
    }
    Ok(())
}

fn plan_rows(p: &mut Planner, it: &Item, wish_id: &str, req: &PlanRequest, binding: &mut Value) -> WsResult<bool> {
    let t = &it.r()["rows"];
    let tid = t["target_id"].as_str().unwrap_or("").to_string();
    if p.alive(&tid)?.is_none_or(|t| t.type_id != TYPE_TABLE) {
        p.problems.push(format!("The target table of result \"{}\" does not exist", it.name()));
        return Ok(false);
    }
    let live = live_fields(&p.ctx, &tid)?;
    let key: Vec<String> = t["key"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let rows: Vec<&Map<String, Value>> = t["rows"].as_array().into_iter().flatten().filter_map(Value::as_object).collect();
    let mut fields: Vec<(String, FieldRow, BTreeMap<String, String>)> = Vec::new();
    let mut ops = Vec::new();
    for f in t["fields"].as_array().into_iter().flatten() {
        let (id, name) = (f["field_id"].as_str().unwrap_or(""), f["name"].as_str().unwrap_or("").to_string());
        let Some(row) = live.iter().find(|x| x.field_id == id && Some(x.def.ty.as_str()) == f["type"].as_str()) else {
            p.problems.push(format!("Field \"{name}\" that result \"{}\" writes was deleted or changed to another type", it.name()));
            return Ok(false);
        };
        let mut options: BTreeMap<String, String> = row.def.options.iter().flatten().map(|o| (o.label.clone(), o.option_id.clone())).collect();
        if matches!(row.def.ty, FieldType::Select | FieldType::MultiSelect) {
            for r in &rows {
                let labels: Vec<&str> = match r.get(&name) {
                    Some(Value::String(s)) if !s.is_empty() => vec![s.as_str()],
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
                    _ => continue,
                };
                for l in labels {
                    if !options.contains_key(l) {
                        let oid = (options.len() + 1..).map(|n| format!("o{n}")).find(|o| !options.values().any(|x| x == o)).unwrap_or_default();
                        ops.push(json!({ "op": "table.add_option", "source_id": tid, "field_id": id, "option": { "option_id": oid, "label": l }, "expect": { "rev": row.def_rev } }));
                        options.insert(l.to_string(), oid);
                    }
                }
            }
        }
        fields.push((name, row.clone(), options));
    }
    let ids = named_rows(&p.ctx, &tid, &key, &fields, &rows)?;
    let (mut inserts, mut sets, mut unsets, mut gone, mut over) = (Vec::new(), Vec::new(), Vec::new(), 0, 0);
    for (r, id) in rows.iter().zip(ids) {
        let current = match &id {
            Some(i) => p.ctx.record(&tid, i)?.filter(|x| x.alive()),
            None => None,
        };
        let Some(cur) = current else {
            if id.is_some() {
                gone += 1;
                continue;
            }
            let values: Map<String, Value> = fields.iter().filter_map(|f| Some((f.1.field_id.clone(), stored_cell(r, f)??))).collect();
            let base = record_id_for_key(&row_key(&key, &fields, r));
            let rid = if p.ctx.record(&tid, &base)?.is_some() { make_id(&[&base, req.run_id]) } else { base };
            inserts.push(json!({ "record_id": rid, "values": values }));
            continue;
        };
        for f in &fields {
            let Some(want) = stored_cell(r, f) else { continue };
            let fid = &f.1.field_id;
            if want.as_ref() == cur.values.get(fid) || want == Some(json!("")) && !cur.values.contains_key(fid) {
                continue;
            }
            let now = cur.value_rev(fid);
            let read = r.get("_revs").and_then(|v| v.get(fid)).and_then(Value::as_u64).unwrap_or(0);
            let changed = read != now;
            if changed && req.overwrite_rows {
                over += 1;
            }
            let expect = json!({ "rev": if changed && !req.overwrite_rows { read } else { now } });
            match want {
                Some(v) => sets.push(json!({ "record_id": cur.record_id, "field_id": fid, "value": v, "expect": expect })),
                None => unsets.push(json!({ "record_id": cur.record_id, "field_id": fid, "expect": expect })),
            }
        }
    }
    if gone > 0 {
        p.warnings.push(warning("rows_gone", json!({ "name": it.name(), "count": gone })));
    }
    if over > 0 {
        p.warnings.push(warning("overwrote_manual_cells", json!({ "name": it.name(), "count": over })));
    }
    let mut changes = Vec::new();
    for (kind, list) in [("insert_rows", &inserts), ("update_values", &sets), ("clear_values", &unsets)] {
        if !list.is_empty() {
            changes.push(json!({ "kind": kind, "count": list.len() }));
        }
    }
    let derived = json!({ "wish_id": wish_id, "run_id": req.run_id, "result_key": it.name() });
    for chunk in inserts.chunks(CHUNK) {
        ops.push(json!({ "op": "table.insert_records", "source_id": tid, "records": chunk }));
    }
    for chunk in sets.chunks(CHUNK * 4) {
        ops.push(json!({ "op": "table.set_values", "source_id": tid, "values": chunk, "derived": derived }));
    }
    for chunk in unsets.chunks(CHUNK * 4) {
        ops.push(json!({ "op": "table.unset_values", "source_id": tid, "values": chunk }));
    }
    if !changes.is_empty() {
        p.structure.push(json!({ "name": it.name(), "entity_id": tid, "changes": changes }));
    }
    binding["target"] = t["target"].clone();
    binding["key"] = json!(key);
    binding["fields"] = json!(fields.iter().map(|(n, f, _)| (n.clone(), json!(f.field_id))).collect::<Map<String, Value>>());
    let changed = !ops.is_empty();
    p.ops.extend(ops);
    Ok(changed)
}

fn plan_asset(p: &mut Planner, it: &Item, parent: &str) -> WsResult<bool> {
    let f = &it.r()["file"];
    let obj = f["object_id"].as_str().ok_or_else(|| WsError::invalid_op(format!("result {} has no staged file", it.name())))?.to_string();
    p.assets.push(obj.clone());
    let image = f.get("image").filter(|i| i["width"].as_u64().is_some() && i["height"].as_u64().is_some()).cloned();
    match it.existing() {
        Some(e) => {
            if e.payload.get("object_id").and_then(Value::as_str) == Some(obj.as_str()) {
                return Ok(false);
            }
            let mut keys = vec![json!({ "key": "object_id", "value": obj, "expect": { "rev": e.key_rev("object_id") } })];
            if let Some(i) = image {
                keys.push(json!({ "key": "image", "value": i, "expect": { "rev": e.key_rev("image") } }));
            }
            p.ops.push(json!({ "op": "entity.set_keys", "entity_id": e.entity_id, "keys": keys }));
            Ok(true)
        }
        None => {
            let key = p.next_key(parent)?;
            let mut payload = json!({ "object_id": obj, "file_name": f.get("file_name").cloned().unwrap_or(json!(it.name())) });
            if let Some(i) = image {
                payload["image"] = i;
            }
            p.ops.push(json!({ "op": "entity.create", "entity_id": it.entity_id(), "type_id": TYPE_ASSET, "parent_id": parent, "order_key": key, "name": it.name(), "payload": payload }));
            Ok(true)
        }
    }
}

/// An HTML result: a Block definition (kind html, `aiws` v2) plus Blocks bound by name (§8.5, §9.4). Its code belongs
/// to the macro version (AI Native 第一期 §2.5): coding writes it; running the stored macro only moves the data its
/// Blocks are bound to, never the definition.
fn plan_html(p: &mut Planner, it: &Item, parent: &str, wish_id: &str, binding: &mut Value) -> WsResult<bool> {
    let h = &it.r()["html"];
    let def_id = format!("wish.{}", short_hash(&format!("{wish_id}/{}", it.name()), 12));
    let mut bindings = Map::new();
    for (name, target) in h["bindings"].as_object().into_iter().flatten() {
        let t = target.as_str().unwrap_or("");
        let id = match t.split_once(':') {
            Some(("result", n)) => p.ids.get(n).cloned(),
            Some(("input", n)) => p.inputs.get(n).cloned(),
            _ => None,
        };
        match id {
            Some(id) => {
                bindings.insert(name.clone(), json!({ "entity_id": id }));
            }
            None => p.problems.push(format!("Binding {name} → {t} of HTML result \"{}\" cannot be resolved", it.name())),
        }
    }
    binding["def_id"] = json!(def_id);
    binding["bindings"] = Value::Object(bindings);
    let body = json!({ "html": h["html"], "css": h.get("css").cloned().unwrap_or(json!("")), "js": h.get("js").cloned().unwrap_or(json!("")), "api_version": aiworkspace_core::types::HTML_API_VERSION });
    match it.existing() {
        Some(e) => {
            // only the code the macro version fixed is written (the first run after a coding); other code never is
            let coded = p.code_digests.get(it.name()).and_then(Value::as_str) == Some(super::results::html_code_digest(h).as_str());
            if e.payload.get("html") == Some(&body) || !coded {
                return Ok(false);
            }
            let version = e.payload.get("version").and_then(Value::as_u64).unwrap_or(1) + 1;
            let mut keys = vec![json!({ "key": "html", "value": body, "expect": { "rev": e.key_rev("html") } }),
                                json!({ "key": "version", "value": version, "expect": { "rev": e.key_rev("version") } })];
            // definitions generated before controls had identities get one (the control catalogue lists them alike)
            if e.payload.get("ident").is_none() && e.payload.get("def_id").and_then(Value::as_str) == Some(def_id.as_str()) {
                keys.push(json!({ "key": "ident", "value": { "author_did": p.author_did, "name": def_id }, "expect": { "rev": e.key_rev("ident") } }));
                keys.push(json!({ "key": "manifest_version", "value": MANIFEST_VERSION, "expect": { "rev": e.key_rev("manifest_version") } }));
            }
            p.ops.push(json!({ "op": "entity.set_keys", "entity_id": e.entity_id, "keys": keys }));
            Ok(true)
        }
        None => {
            let key = p.next_key(parent)?;
            p.ops.push(json!({ "op": "entity.create", "entity_id": it.entity_id(), "type_id": TYPE_BLOCK_DEF, "parent_id": parent, "order_key": key, "name": it.name(),
                               "payload": { "def_id": def_id, "version": 1, "kind": "html", "title": it.r().get("title").cloned().unwrap_or(json!(it.name())),
                                            "ident": { "author_did": p.author_did, "name": def_id }, "manifest_version": MANIFEST_VERSION,
                                            "allow_no_source": true, "html": body, "description": h.get("description").cloned().unwrap_or(json!("HTML block generated by a wish block")) } }));
            Ok(true)
        }
    }
}

/// The text node of the controls so far (mindmap).
const CONTROL_NODE_VIEW: &str = "mindnode";

fn sibling_keys(n: usize) -> WsResult<Vec<String>> {
    let mut out: Vec<String> = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(order_key_between(out.last().map(String::as_str), None)?);
    }
    Ok(out)
}

/// One text node per outline item under `parent`, all placed by the control. Returns the ids of `list`.
fn node_ops(list: &[OutlineNode], parent: &str, keys: Vec<String>, base: &str, n: &mut usize, ops: &mut Vec<Value>) -> WsResult<Vec<String>> {
    let mut ids = Vec::new();
    for (node, key) in list.iter().zip(keys) {
        *n += 1;
        let id = make_id(&[base, &format!("n{n}")]);
        ops.push(json!({ "op": "entity.create", "entity_id": id, "type_id": TYPE_CELL, "parent_id": parent, "order_key": key,
                         "placement": { "x": "auto", "y": "auto", "w": "auto", "h": "auto" },
                         "payload": { "view": { "type": CONTROL_NODE_VIEW }, "title": node.text } }));
        node_ops(&node.children, &id, sibling_keys(node.children.len())?, base, n, ops)?;
        ids.push(id);
    }
    Ok(ids)
}

/// `entity.delete` of `id` with every live Block below it.
fn delete_subtree(p: &mut Planner, id: &str) -> WsResult<()> {
    let Some(e) = p.alive(id)? else { return Ok(()) };
    let mut below = Vec::new();
    let mut stack = vec![id.to_string()];
    while let Some(cur) = stack.pop() {
        for edge in p.ctx.children(&cur)? {
            if p.alive(&edge.child_id)?.is_some() {
                below.push(json!(edge.child_id));
                stack.push(edge.child_id);
            }
        }
    }
    p.ops.push(json!({ "op": "entity.delete", "entity_id": id, "subtree": { "delete": below }, "expect": { "rev": e.life_rev } }));
    Ok(())
}

/// A control result (脑图 TODO M3): a container of the control's kind with one text node per outline item, laid
/// out by the control, or (`under`) the items as new children of a node the wish read. A control has no data
/// entity and no generation record: the result binding owns what was made, so an overwrite deletes it (with
/// everything below) and puts the new tree in its place. Returns the binding and the summary line.
fn plan_control(p: &mut Planner, it: &Item, approach: &Value, on_canvas: bool, id_base: &str, places: &mut Vec<Place>) -> WsResult<(Value, Value)> {
    let c = &it.r()["control"];
    let kind = c["kind"].as_str().unwrap_or("").to_string();
    let tree = tree_of(&c["nodes"]);
    let under = c["under_id"].as_str();
    let mut old_place: Option<TreeEdge> = None;
    let mut replaced = false;
    if let Some(b) = it.binding().filter(|b| b["type"] == json!("control")) {
        let was_under = b.get("under").is_some();
        let owned: Vec<String> = if was_under {
            b["nodes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
        } else {
            b["entity_id"].as_str().map(str::to_string).into_iter().collect()
        };
        for id in owned {
            if p.alive(&id)?.is_none() {
                continue;
            }
            if !was_under {
                old_place = p.ctx.edge(&id)?;
            }
            delete_subtree(p, &id)?;
            replaced = true;
        }
    }
    let mut ops = Vec::new();
    let mut n = 0;
    let roots = match under {
        Some(target) => {
            if p.alive(target)?.is_none() {
                p.problems.push(format!("The node {target} that control result \"{}\" goes under no longer exists", it.name()));
            }
            let mut keys = Vec::new();
            for _ in &tree {
                keys.push(p.next_key(target)?);
            }
            let roots = node_ops(&tree, target, keys, id_base, &mut n, &mut ops)?;
            p.ops.extend(ops);
            roots
        }
        None => {
            let title = it.r()["title"].as_str().or_else(|| (tree.len() == 1).then(|| tree[0].text.as_str())).unwrap_or(it.name());
            // the layout is implied by the kind
            let mut payload = json!({ "kind": kind, "title": node_title(title) });
            if c["config"].as_object().is_some_and(|o| !o.is_empty()) {
                payload["config"] = c["config"].clone();
            }
            let roots = node_ops(&tree, it.entity_id(), sibling_keys(tree.len())?, it.entity_id(), &mut n, &mut ops)?;
            match old_place {
                Some(edge) => {
                    let mut op = json!({ "op": "entity.create", "entity_id": it.entity_id(), "type_id": TYPE_CONTAINER, "parent_id": edge.parent_id, "order_key": edge.order_key, "payload": payload });
                    if let Some(mut pl) = edge.placement {
                        pl["w"] = json!("auto");
                        pl["h"] = json!("auto");
                        op["placement"] = pl;
                    }
                    p.ops.push(op);
                    p.ops.extend(ops);
                }
                None if on_canvas => places.push(Place { id: it.entity_id().to_string(), type_id: TYPE_CONTAINER, payload, size: CONTROL_SIZE, auto_size: true, then: ops }),
                None => p.problems.push(format!("Control result \"{}\" is drawn on a canvas: set the wish block's output canvas", it.name())),
            }
            roots
        }
    };
    let mut binding = json!({ "type": "control", "entity_id": it.entity_id(), "approach": approach, "title": it.r().get("title"), "kind": kind, "nodes": roots });
    if let Some(t) = under {
        binding["under"] = json!(t);
    }
    let summary = json!({ "name": it.name(), "type": "control", "title": it.r().get("title"), "entity_id": it.entity_id(), "action": if replaced { "update" } else { "create" },
                          "approach": approach, "kind": kind, "nodes": n, "under": under, "blocks": if under.is_some() { 0 } else { 1 } });
    Ok((binding, summary))
}

/// A composite result (扩展控件 P3): an instance of a composite definition of the Workspace whose slots hold Blocks — the
/// Blocks of other results of this run (taken off the result grid), copies of input Blocks (`tree.clone`), new Blocks
/// showing input data, and new rich texts — or (`under`) those Blocks added to a slot of a composite the wish read. Like
/// a mind map result it has no data entity: an overwrite deletes the last instance (or what it added) and plans anew.
#[allow(clippy::too_many_arguments)]
fn plan_composite(p: &mut Planner, it: &Item, approach: &Value, on_canvas: bool, id_base: &str, folder: &str, items: &[Item], bindings: &mut Map<String, Value>, places: &mut Vec<Place>) -> WsResult<(Value, Value)> {
    let c = &it.r()["control"];
    let def_id = c["def_id"].as_str().unwrap_or("").to_string();
    let under = c["under_id"].as_str().map(str::to_string);
    let container = under.clone().unwrap_or_else(|| it.entity_id().to_string());
    let def = p.alive(&def_id)?;
    let algorithm = def.as_ref().and_then(|d| d.payload.get("composition")?.get("layout")?.get("algorithm")?.as_str().map(str::to_string)).unwrap_or_else(|| "stack".into());
    let slots_def = def.as_ref().and_then(|d| d.payload.get("composition")?.get("slots")?.as_object().cloned()).unwrap_or_default();
    if def.is_none() {
        p.problems.push(format!("The composite control {} of result \"{}\" is no longer in this Workspace", c["def"].as_str().unwrap_or(""), it.name()));
    }
    let mut old_place: Option<TreeEdge> = None;
    let mut replaced = false;
    let mut doomed: BTreeSet<String> = BTreeSet::new();
    if let Some(b) = it.binding().filter(|b| b["type"] == json!("control")) {
        let was_under = b.get("under").is_some();
        let owned: Vec<String> = if was_under { b["nodes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() } else { b["entity_id"].as_str().map(str::to_string).into_iter().collect() };
        for id in owned {
            if p.alive(&id)?.is_none() {
                continue;
            }
            if !was_under {
                old_place = p.ctx.edge(&id)?;
            }
            let mut stack = vec![id.clone()];
            while let Some(cur) = stack.pop() {
                doomed.insert(cur.clone());
                for edge in p.ctx.children(&cur)? {
                    stack.push(edge.child_id);
                }
            }
            delete_subtree(p, &id)?;
            replaced = true;
        }
    }
    let mut ops = Vec::new();
    let mut nodes: Vec<String> = Vec::new();
    let mut n = 0;
    let mut key: Option<String> = if under.is_some() { p.ctx.children(&container)?.last().map(|e| e.order_key.clone()) } else { None };
    let next = |key: &mut Option<String>| -> WsResult<String> {
        let k = order_key_between(key.as_deref(), None)?;
        *key = Some(k.clone());
        Ok(k)
    };
    for (slot, list) in c["slots"].as_object().into_iter().flatten() {
        let free = algorithm == "fixed" || slots_def.get(slot).and_then(|s| s["placement"].as_str()) == Some("free");
        for item in list.as_array().into_iter().flatten() {
            let place = |w: f64, h: f64, i: usize| if free { json!({ "x": 16, "y": 16 + i as u64 * 24, "w": w, "h": h }) } else { json!({ "x": "auto", "y": "auto", "w": w, "h": h }) };
            let cell_id = make_id(&[id_base, &format!("s{n}")]);
            let i = n;
            n += 1;
            let cell = |payload: Value, size: (f64, f64), ops: &mut Vec<Value>, key: &mut Option<String>| -> WsResult<String> {
                let mut payload = payload;
                payload["slot"] = json!(slot);
                ops.push(json!({ "op": "entity.create", "entity_id": cell_id, "type_id": TYPE_CELL, "parent_id": container, "order_key": next(key)?, "placement": place(size.0, size.1, i), "payload": payload }));
                Ok(cell_id.clone())
            };
            let id = match item {
                Value::String(s) if s.starts_with("result:") => {
                    let r = &s[7..];
                    let Some(src) = items.iter().find(|x| x.name == r && x.ty != "control") else {
                        p.problems.push(format!("Control result \"{}\" puts {s} into {slot}: no result of this run is called {r}", it.name()));
                        continue;
                    };
                    // the result's new Blocks leave the grid for the slot; Blocks of an earlier instance are replaced
                    let mut kept: Vec<Value> = Vec::new();
                    let mut moved = None;
                    for cid in bindings.get(r).and_then(|b| b["cells"].as_array()).cloned().unwrap_or_default() {
                        let Some(cid) = cid.as_str() else { continue };
                        if let Some(pos) = places.iter().position(|pl| pl.id == cid) {
                            let pl = places.remove(pos);
                            let mut payload = pl.payload;
                            payload["slot"] = json!(slot);
                            ops.push(json!({ "op": "entity.create", "entity_id": pl.id, "type_id": TYPE_CELL, "parent_id": container, "order_key": next(&mut key)?, "placement": place(pl.size.0, pl.size.1, i), "payload": payload }));
                            moved.get_or_insert(pl.id.clone());
                            kept.push(json!(pl.id));
                        } else if !doomed.contains(cid) {
                            kept.push(json!(cid));
                        }
                    }
                    let id = match moved {
                        Some(id) => id,
                        None => {
                            let renderer = if src.ty == "html" { "html" } else { src.r.get("renderer").and_then(Value::as_str).unwrap_or(default_renderer(&src.ty)) };
                            let mut payload = json!({ "view": { "type": renderer }, "title": src.r.get("title").cloned().unwrap_or(json!(src.name)) });
                            if src.ty == "html" {
                                payload["def_ref"] = json!({ "entity_id": src.entity_id });
                            } else {
                                payload["source_ref"] = json!({ "entity_id": src.entity_id });
                            }
                            let id = cell(payload, default_size(renderer, &src.ty), &mut ops, &mut key)?;
                            kept.push(json!(id));
                            id
                        }
                    };
                    if let Some(b) = bindings.get_mut(r) {
                        b["cells"] = json!(kept);
                    }
                    id
                }
                Value::String(s) if s.starts_with("input:") => {
                    let Some(src_id) = p.inputs.get(&s[6..]).cloned() else { continue };
                    let Some(src) = p.alive(&src_id)? else {
                        p.problems.push(format!("Control result \"{}\": the input {} is gone", it.name(), &s[6..]));
                        continue;
                    };
                    if src.type_id == TYPE_CELL || aiworkspace_core::types::is_block_container(&src) {
                        let seed = make_id(&[id_base, &format!("c{i}")]);
                        let pl = p.ctx.edge(&src_id)?.and_then(|e| e.placement).unwrap_or(json!({ "w": 360, "h": 240 }));
                        let num = |k: &str, d: f64| pl[k].as_f64().unwrap_or(d);
                        ops.push(json!({ "op": "tree.clone", "source_id": src_id, "parent_id": container, "order_key": next(&mut key)?, "slot": slot, "id_seed": seed,
                                         "placement": place(num("w", 360.0), num("h", 240.0), i) }));
                        aiworkspace_core::plan::clone_id(&seed, &src_id)
                    } else {
                        let ty = match src.type_id.as_str() {
                            TYPE_TABLE => "table",
                            TYPE_RICHTEXT => "richtext",
                            TYPE_RECORD => "record",
                            TYPE_ASSET => "asset",
                            t => {
                                p.problems.push(format!("Control result \"{}\": the input {} is a {t}, which no Block shows", it.name(), &s[6..]));
                                continue;
                            }
                        };
                        cell(json!({ "view": { "type": ty }, "source_ref": { "entity_id": src_id } }), default_size(ty, ty), &mut ops, &mut key)?
                    }
                }
                Value::Object(o) => {
                    let text_id = make_id(&[id_base, &format!("t{i}")]);
                    let ast = {
                        let resolve = link_resolver(p);
                        aiworkspace_core::markdown::to_richtext(o.get("markdown").and_then(Value::as_str).unwrap_or(""), &block_prefix(&text_id), &resolve)?
                    };
                    let k = p.next_key(folder)?;
                    p.ops.push(json!({ "op": "entity.create", "entity_id": text_id, "type_id": TYPE_RICHTEXT, "parent_id": folder, "order_key": k, "payload": { "content": ast } }));
                    cell(json!({ "view": { "type": "richtext" }, "source_ref": { "entity_id": text_id } }), default_size("richtext", "richtext"), &mut ops, &mut key)?
                }
                _ => continue,
            };
            nodes.push(id);
        }
    }
    if under.is_none() {
        let mut payload = json!({ "kind": aiworkspace_core::types::COMPOSITE, "def_ref": { "entity_id": def_id } });
        if c["config"].as_object().is_some_and(|o| !o.is_empty()) {
            payload["config"] = c["config"].clone();
        }
        if let Some(t) = it.r()["title"].as_str() {
            payload["title"] = json!(node_title(t));
        }
        match old_place {
            Some(edge) => {
                let mut op = json!({ "op": "entity.create", "entity_id": it.entity_id(), "type_id": TYPE_CONTAINER, "parent_id": edge.parent_id, "order_key": edge.order_key, "payload": payload });
                if let Some(mut pl) = edge.placement {
                    pl["w"] = json!("auto");
                    pl["h"] = json!("auto");
                    op["placement"] = pl;
                }
                p.ops.push(op);
                p.ops.extend(ops);
            }
            None if on_canvas => places.push(Place { id: it.entity_id().to_string(), type_id: TYPE_CONTAINER, payload, size: CONTROL_SIZE, auto_size: true, then: ops }),
            None => p.problems.push(format!("Control result \"{}\" is drawn on a canvas: set the wish block's output canvas", it.name())),
        }
    } else {
        p.ops.extend(ops);
    }
    let mut binding = json!({ "type": "control", "entity_id": it.entity_id(), "approach": approach, "title": it.r().get("title"), "kind": aiworkspace_core::types::COMPOSITE, "def": c["def"], "nodes": nodes });
    if let Some(u) = &under {
        binding["under"] = json!(u);
    }
    let summary = json!({ "name": it.name(), "type": "control", "title": it.r().get("title"), "entity_id": it.entity_id(), "action": if replaced { "update" } else { "create" },
                          "approach": approach, "kind": aiworkspace_core::types::COMPOSITE, "def": c["def"], "nodes": n, "under": under, "blocks": if under.is_some() { 0 } else { 1 } });
    Ok((binding, summary))
}

/// Wish keys an analysis write-back is guarded by (§7.3): a newer prompt never gets an old analysis.
pub const ANALYSIS_GUARDED_KEYS: &[&str] = &["prompt", "knowledge", "refinements", "executor", "executor_config", "inputs", "analysis"];

impl Workspace {
    /// The write-back of a validated analysis: `analysis` + normalized `inputs` in one Commit.
    pub fn wish_analysis_plan(&self, caller: &Caller, candidate: &Value) -> WsResult<Plan> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let wish_id = candidate["wish_id"].as_str().ok_or_else(|| WsError::invalid_op("candidate.wish_id missing"))?;
        let wish = aiworkspace_core::read::readable_entity(&ctx, &access, wish_id)?;
        let basis = candidate.get("basis").and_then(|b| b.get("key_revs")).cloned().unwrap_or(json!({}));
        let mut problems = Vec::new();
        let mut preconditions = Vec::new();
        for k in ANALYSIS_GUARDED_KEYS {
            let at_start = basis.get(*k).and_then(Value::as_u64).unwrap_or(0);
            preconditions.push(json!({ "target": { "entity_id": wish_id, "selector": { "kind": "doc_key", "key": k } }, "expect": { "rev": at_start } }));
            if wish.key_rev(k) != at_start {
                problems.push(format!("The wish block's {k} was modified during the analysis: this analysis is kept only in the run record; analyze again"));
            }
        }
        let mut analysis = candidate["analysis"].clone();
        analysis["at"] = candidate.get("executed_at").cloned().unwrap_or(json!(now));
        let operations = vec![json!({ "op": "entity.set_keys", "entity_id": wish_id, "keys": [
            { "key": "analysis", "value": analysis, "expect": { "rev": wish.key_rev("analysis") } },
            { "key": "inputs", "value": candidate["inputs"], "expect": { "rev": wish.key_rev("inputs") } }] })];
        let digest = sha256_hex(canonical_json(&json!({ "o": operations, "p": preconditions }))?.as_bytes())[..32].to_string();
        Ok(Plan {
            summary: json!({ "kind": "analysis", "inputs": candidate["inputs"], "problems": problems }),
            ready: problems.is_empty(),
            operations,
            preconditions,
            assets: Vec::new(),
            digest,
            warnings: Vec::new(),
        })
    }

    /// What a coding run writes (§3.3, D1): the macro and what it brought — refinements, appended inputs, the analysis
    /// re-stated — never its trial results, guarded by the wish's configuration as the run found it.
    pub fn wish_macro_plan(&self, caller: &Caller, run_id: &str, candidate: &Value) -> WsResult<Plan> {
        let access = self.require_ws_any(caller)?;
        let now = self.now();
        let ctx = self.ctx(&now);
        let wish_id = candidate["wish_id"].as_str().ok_or_else(|| WsError::invalid_op("candidate.wish_id missing"))?;
        let wish = aiworkspace_core::read::readable_entity(&ctx, &access, wish_id)?;
        let basis = candidate.get("basis").and_then(|b| b.get("key_revs")).cloned().unwrap_or(json!({}));
        let mut problems = Vec::new();
        let mut preconditions = Vec::new();
        for k in ANALYSIS_GUARDED_KEYS.iter().chain(["program", "output"].iter()) {
            let at_start = basis.get(*k).and_then(Value::as_u64).unwrap_or(0);
            preconditions.push(json!({ "target": { "entity_id": wish_id, "selector": { "kind": "doc_key", "key": k } }, "expect": { "rev": at_start } }));
            if wish.key_rev(k) != at_start {
                problems.push(format!("The wish block's {k} was modified during the coding: code it again"));
            }
        }
        let ConfigKeys { keys, assets, program_change, .. } = config_keys(&wish, candidate, run_id);
        let operations = if keys.is_empty() { Vec::new() } else { vec![json!({ "op": "entity.set_keys", "entity_id": wish_id, "keys": keys })] };
        let digest = sha256_hex(canonical_json(&json!({ "o": operations, "p": preconditions }))?.as_bytes())[..32].to_string();
        Ok(Plan {
            summary: json!({ "kind": "macro", "program": program_change, "refinements": candidate["refinements"], "appended_inputs": candidate["appended_inputs"], "problems": problems }),
            ready: problems.is_empty(),
            operations,
            preconditions,
            assets,
            digest,
            warnings: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currency_results() {
        let none = BTreeMap::new();
        let usd = |v: Value| store_value(FieldType::Currency, None, &none, &v);
        assert_eq!(usd(json!(12.5)), Some(json!("12.50")));
        assert_eq!(usd(json!("1,200")), Some(json!("1200.00")));
        assert_eq!(usd(json!({ "amount": 3, "currency": "cny" })), Some(json!({ "amount": "3.00", "currency": "CNY" })));
        assert_eq!(store_value(FieldType::Currency, Some(0), &none, &json!({ "amount": "300", "currency": "JPY" })), Some(json!({ "amount": "300", "currency": "JPY" })));
        assert_eq!(usd(json!({ "amount": "x", "currency": "USD" })), None);
        assert_eq!(usd(Value::Null), None);
        let a = json!({ "price": { "amount": 1, "currency": "EUR" } });
        let b = json!({ "price": { "amount": 2, "currency": "EUR" } });
        let c = json!({ "price": 3 });
        let rows: Vec<&Map<String, Value>> = vec![a.as_object().unwrap(), b.as_object().unwrap(), c.as_object().unwrap()];
        let fps = field_plans(&[json!({ "name": "price", "type": "currency" })], &rows, &[], "f", &BTreeSet::new(), &[]);
        assert_eq!(fps[0].def, json!({ "field_id": "f1", "name": "price", "type": "currency", "currency": "EUR" }));
        let fps = field_plans(&[json!({ "name": "price", "type": "currency", "currency": "gbp", "scale": 0 })], &rows, &[], "f", &BTreeSet::new(), &[]);
        assert_eq!(fps[0].def, json!({ "field_id": "f1", "name": "price", "type": "currency", "scale": 0, "currency": "GBP" }));
        aiworkspace_core::value::FieldDef::from_value(&fps[0].def).expect("a valid field definition");
    }
}
