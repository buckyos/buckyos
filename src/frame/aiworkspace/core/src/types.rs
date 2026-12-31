//! Built-in keyed-document types (design doc §3.1, §3.2, §3.5–§3.7): payload
//! validation, normalization and the references each payload holds. Concurrency
//! is not implemented here — every type shares the keyed-document version cells.

use crate::access::Cap;
use crate::error::{Code, WsError, WsResult};
use crate::filter;
use crate::id::is_valid_id;
use crate::model::*;
use crate::order_key::{check_order_key, order_key_between};
use crate::plan::{selector_string, Planner};
use crate::value::{normalize_reference, reference_entity_id, reference_is_local, FieldDef, FieldType};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn change_class(type_id: &str) -> &'static str {
    match type_id {
        TYPE_CELL | TYPE_CONTAINER | TYPE_VIEWPORT | TYPE_SHOW_PATH => "view",
        TYPE_TABLE => "schema",
        _ => "value",
    }
}

/// `^[a-z0-9][a-z0-9._-]{0,63}$`: Renderer / Block definition identifiers (D6: the backend checks the
/// format only; whether a Renderer supports a data type is the front-end registry's judgement).
pub fn is_renderer_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-'))
}

/// A client-side preset icon id: `[a-z][a-z0-9-]{0,31}`.
pub fn is_icon_id(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn canonical_len(v: &Value) -> usize {
    crate::canonical::canonical_json(v).map(|s| s.len()).unwrap_or(usize::MAX)
}

pub fn annotation_author(e: &EntityRow) -> Option<&str> {
    e.payload.get("author").and_then(Value::as_str)
}

fn bad(detail: impl Into<String>) -> WsError {
    WsError::invalid_schema(detail)
}

fn check_keys(payload: &JsonMap, allowed: &[&str], what: &str) -> WsResult<()> {
    for k in payload.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(bad(format!("{what}: unknown key {k}")));
        }
    }
    Ok(())
}

/// `locked` on a Block or a group: a shared UI flag (the client stops moving, resizing and deleting it).
/// The planner also enforces it for viewport and sticky note wall edits.
fn check_locked(payload: &JsonMap) -> WsResult<()> {
    match payload.get("locked") {
        None | Some(Value::Bool(_)) => Ok(()),
        Some(_) => Err(bad("locked must be a boolean")),
    }
}

fn opt_text(payload: &JsonMap, key: &str, max: usize) -> WsResult<()> {
    match payload.get(key) {
        None => Ok(()),
        Some(Value::String(s)) if s.chars().count() <= max => Ok(()),
        Some(_) => Err(bad(format!("{key} must be a string of at most {max} chars"))),
    }
}

// ---- RecordObject ----

/// `schema.properties[]` uses `key` where table fields use `field_id`.
pub fn record_schema(payload: &JsonMap) -> WsResult<BTreeMap<String, FieldDef>> {
    let props = payload
        .get("schema")
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_array)
        .ok_or_else(|| bad("record needs schema.properties"))?;
    if payload["schema"].as_object().map_or(0, |o| o.len()) != 1 {
        return Err(bad("record schema has unknown keys"));
    }
    let mut out = BTreeMap::new();
    for prop in props {
        let mut o = prop.as_object().cloned().ok_or_else(|| bad("property must be an object"))?;
        let key = o.remove("key").ok_or_else(|| bad("property needs key"))?;
        o.insert("field_id".into(), key);
        let def = FieldDef::from_value(&Value::Object(o))?;
        if def.unique || def.submitter || def.default.is_some() {
            return Err(bad("unique, submitter and default are not supported on record properties"));
        }
        if out.insert(def.field_id.clone(), def).is_some() {
            return Err(bad("duplicate property key"));
        }
    }
    Ok(out)
}

/// Validator class: schema (property values under the record's declared schema); reference for `object_ref` targets.
fn validate_record(p: &Planner, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    let schema = record_schema(&e.payload)?;
    let keys: Vec<String> = e.payload.keys().cloned().collect();
    for k in keys {
        if k == "schema" {
            continue;
        }
        if k == "source" {
            check_source(&e.payload["source"])?;
            continue;
        }
        let Some(prop) = k.strip_prefix("p:") else { return Err(bad(format!("record: unknown key {k}"))) };
        let schema_changed = changed.map_or(true, |c| c.iter().any(|x| x == "schema"));
        let Some(def) = schema.get(prop) else {
            return Err(if schema_changed && changed.is_some_and(|c| !c.contains(&k)) {
                bad(format!("property {prop} was removed from the schema; unset p:{prop} in the same operation"))
            } else {
                bad(format!("property {prop} is not declared in the schema"))
            });
        };
        // re-validate values touched now, and all values whenever the schema itself changed
        if schema_changed || changed.map_or(true, |c| c.contains(&k)) {
            let v = def.normalize(&e.payload[&k]).map_err(|err| {
                if changed.is_some_and(|c| !c.contains(&k)) {
                    WsError::new(Code::SchemaConflict, format!("existing value of {prop} is invalid under the new schema: {}", err.detail))
                } else {
                    err
                }
            })?;
            if def.ty == FieldType::ObjectRef && !v.is_null() {
                p.check_ref_target(&v, def.target_types.as_ref().map(|t| t.iter().map(String::as_str).collect::<Vec<_>>()).as_deref())?;
            }
            e.payload.insert(k, v);
        }
    }
    for (key, def) in &schema {
        if def.required && !e.payload.contains_key(&format!("p:{key}")) {
            return Err(bad(format!("property {key} is required")));
        }
    }
    Ok(())
}

/// Nested read form `{ schema, props }` of a stored record payload.
pub fn record_nested(payload: &JsonMap) -> Value {
    let props: JsonMap =
        payload.iter().filter_map(|(k, v)| k.strip_prefix("p:").map(|p| (p.to_string(), v.clone()))).collect();
    json!({ "schema": payload.get("schema").cloned().unwrap_or(Value::Null), "props": props })
}

// ---- Cell / TableView ----

const CELL_KEYS: &[&str] = &[
    "source_ref", "view", "title", "fields", "filter", "sorts", "group", "row_order", "options", "config", "def_ref", "bindings", "locked",
    "flip", "start", "end", "route", "controls", "label", "presentation",
    "data_ownership", "slot", "on", "row_limit", "tree",
];
/// The most rows a table view's `row_limit` may name (B7-3; none: all rows).
pub const MAX_ROW_LIMIT: u64 = 100_000;
/// Named data bindings of a Block (`aiws` v2): at most this many names.
pub const MAX_BINDINGS: usize = 32;
/// Data one `many` binding names at most (控件 on_bind TODO Q2: a list of references).
pub const MAX_BINDING_ITEMS: usize = 32;

/// The references one binding holds: itself, or the items of a `many` binding's list.
pub fn binding_targets(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(list) => list.iter().collect(),
        other => vec![other],
    }
}
/// Largest canonical size of a Block's `config` / a definition's body.
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;
pub const MAX_BLOCK_DEF_BYTES: usize = 512 * 1024;
/// Version of the `window.aiws` Block host API (`aiws` v2) the wish planner writes into html results.
pub const HTML_API_VERSION: u64 = 2;
/// The newest Block host API a control may be written for (扩展控件 P2: `emit`, `createBlock.parent`, `interactive`;
/// 5: `aiws.on('bind')` / `aiws.on('init_control')` run before placing, 控件 on_bind TODO §2.9; 6: `aiws.query(sql,
/// params?)` is one SQL SELECT over the logical tables, 核心 API 调整 R17 — 5 and older have no `aiws.query`; 7:
/// `aiws.mediaUrl(…, { purpose })` / `input(name).bytes({ purpose })` give the Preview Pipeline's still for a box or the
/// inline rendition instead of the original, Preview 用途档 TODO 第二期); hosts run every version from 2 on.
pub const HTML_API_LATEST: u64 = 8;
/// The host API from which an HTML control may decide its bindings in its script (`on_bind: "script"`).
pub const HTML_BIND_API: u64 = 5;
/// Events one control declares, handlers one event of an instance binds, and the size of an instance's `on` (Q26).
pub const MAX_EVENTS: usize = 16;
pub const MAX_EVENT_HANDLERS: usize = 4;
pub const MAX_ON_BYTES: usize = 16 * 1024;
const HANDLER_KINDS: &[&str] = &["write", "wish", "open", "notify"];

/// An event name (`events`, `on`): `[a-z][a-z0-9_]{0,31}`.
pub fn is_event_name(s: &str) -> bool {
    is_binding_name(s)
}

/// Validator class: primitive. The shape of an instance's `on` (Q26): an object of at most `MAX_EVENTS` event names,
/// each one handler or an array of at most `MAX_EVENT_HANDLERS`, each an object whose `kind` is one of the four, in
/// all at most `MAX_ON_BYTES`. That the event is declared and the binding exists is the clients' and the build's.
pub fn check_on_shape(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("on must be an object of event → handler(s)"))?;
    if o.len() > MAX_EVENTS {
        return Err(WsError::limit(format!("on binds at most {MAX_EVENTS} events")));
    }
    if canonical_len(v) > MAX_ON_BYTES {
        return Err(WsError::limit(format!("on is limited to {MAX_ON_BYTES} bytes")));
    }
    for (name, h) in o {
        if !is_event_name(name) {
            return Err(bad(format!("on: event name {name:?} must be [a-z][a-z0-9_]{{0,31}}")));
        }
        let list: Vec<&Value> = match h {
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_EVENT_HANDLERS => a.iter().collect(),
            Value::Array(_) => return Err(bad(format!("on.{name}: 1…{MAX_EVENT_HANDLERS} handlers"))),
            h => vec![h],
        };
        for h in list {
            if !h.get("kind").and_then(Value::as_str).is_some_and(|k| HANDLER_KINDS.contains(&k)) || !h.is_object() {
                return Err(bad(format!("on.{name}: a handler is an object whose kind is {}", HANDLER_KINDS.join(", "))));
            }
            if let Some(ui) = h.get("ui").filter(|_| h["kind"] == "wish") {
                crate::uimacro::check_ui_binding(ui)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn check_open_targets(p: &Planner) -> WsResult<()> {
    for (id, row) in &p.ov.entities {
        let Some(on) = row.payload.get("on").and_then(Value::as_object) else { continue };
        if !row.alive() || !matches!(row.type_id.as_str(), TYPE_CELL | TYPE_CONTAINER) || p.env.replay {
            continue;
        }
        if !p.env.import && p.ov.base.entity(id)?.is_some_and(|old| old.payload.get("on") == row.payload.get("on") && old.payload.get("bindings") == row.payload.get("bindings")) {
            continue;
        }
        let target = |r: &Value| -> WsResult<EntityRow> {
            let key = r["entity_id"].as_str().filter(|id| is_valid_id(id)).ok_or_else(|| bad("open needs a local entity_id"))?;
            p.check_ref_target(&json!({"entity_id": key}), None)?.ok_or_else(|| bad("open needs a local target"))
        };
        for handler in on.values().flat_map(binding_targets) {
            if handler["kind"] != "open" || handler.get("destination").is_none() {
                continue;
            }
            let dest = target(&handler["destination"])?;
            let page = target(&handler["surface"])?;
            if page.type_id != TYPE_CONTAINER || container_kind_of(&page) != "surface" ||
                (dest.entity_id != page.entity_id && (!(dest.type_id == TYPE_CELL || dest.type_id == TYPE_CONTAINER && is_data_control(container_kind_of(&dest))) ||
                    !p.ov.edge(&dest.entity_id)?.is_some_and(|edge| edge.parent_id == page.entity_id))) {
                return Err(bad("open.destination must be its declared surface or a block on that surface"));
            }
            if handler.get("record").is_some() {
                let name = handler["binding"].as_str().ok_or_else(|| bad("open.record requires a binding"))?;
                let src = row.payload.get("bindings").and_then(|b| b.get(name)).ok_or_else(|| bad("open.record binding is missing"))?;
                let table = target(src)?;
                let attached = dest.payload.get("source_ref").and_then(reference_entity_id) == Some(table.entity_id.as_str())
                    || dest.payload.get("bindings").and_then(Value::as_object).into_iter().flat_map(|b| b.values()).flat_map(binding_targets)
                        .any(|r| reference_entity_id(r) == Some(table.entity_id.as_str()));
                if table.type_id != TYPE_TABLE || !attached || !handler["record"].is_string() {
                    return Err(bad("open.record must name a record of a table bound to the destination"));
                }
            }
        }
    }
    Ok(())
}

/// These built-in views bind one fixed data type each; any other Renderer id is accepted with a
/// known data type as source, or without a source (D6: the registry decides what it supports).
fn view_source_type(view_type: &str) -> Option<&'static str> {
    Some(match view_type {
        "table" => TYPE_TABLE,
        "richtext" => TYPE_RICHTEXT,
        "record" => TYPE_RECORD,
        "asset" => TYPE_ASSET,
        "note" => TYPE_ANNOTATION,
        _ => return None,
    })
}

const DATA_SOURCE_TYPES: &[&str] = &[TYPE_TABLE, TYPE_RICHTEXT, TYPE_RECORD, TYPE_ASSET, TYPE_WISH, TYPE_ANNOTATION, TYPE_BLOCK_DEF, TYPE_DIR];

/// Named data bindings of a Block or a composite (`{ <name>: { entity_id, selector? } | [{ entity_id, selector? }, …] }`,
/// at most `MAX_BINDINGS`, a list — a binding declared `many` — of at most `MAX_BINDING_ITEMS`, an empty one dropped);
/// the targets are judged (reference class) when `check`.
fn normalize_bindings(p: &Planner, payload: &mut JsonMap, check: bool, at: &str) -> WsResult<()> {
    match payload.get("bindings").cloned() {
        None => {}
        Some(Value::Null) => {
            payload.remove("bindings");
        }
        Some(Value::Object(b)) => {
            if b.len() > MAX_BINDINGS {
                return Err(WsError::limit(format!("at most {MAX_BINDINGS} bindings")));
            }
            let mut norm = Map::new();
            let one = |target: &Value| -> WsResult<Value> {
                let t = target.as_object().ok_or_else(|| bad("binding must be { entity_id, selector? } or a list of them"))?;
                if t.keys().any(|k| !matches!(k.as_str(), "entity_id" | "selector")) {
                    return Err(bad("binding: unknown key"));
                }
                if t.get("selector").is_some_and(|s| !s.is_object() || s.get("kind").and_then(Value::as_str).is_none()) {
                    return Err(bad("binding.selector must be an object with kind"));
                }
                let r = normalize_reference(&json!({ "entity_id": t.get("entity_id").cloned().unwrap_or(Value::Null) }))?;
                if check {
                    p.check_ref_target(&r, Some(DATA_SOURCE_TYPES))?;
                }
                let mut nt = Map::new();
                nt.insert("entity_id".into(), r["entity_id"].clone());
                if let Some(sel) = t.get("selector") {
                    if check && !p.env.import && !p.env.replay {
                        crate::params::validate_selector(&p.ov, p.access, at, r["entity_id"].as_str().unwrap(), sel)?;
                    }
                    nt.insert("selector".into(), sel.clone());
                }
                Ok(Value::Object(nt))
            };
            for (name, target) in b {
                if !crate::wish::is_input_name(&name) || name == "source" {
                    return Err(bad(format!("binding name {name:?} must be an identifier other than source")));
                }
                match &target {
                    Value::Array(list) => {
                        if list.len() > MAX_BINDING_ITEMS {
                            return Err(WsError::limit(format!("binding {name}: at most {MAX_BINDING_ITEMS} items")));
                        }
                        let items = list.iter().map(one).collect::<WsResult<Vec<_>>>()?;
                        let mut seen = std::collections::BTreeSet::new();
                        if items.iter().any(|i| !seen.insert(i["entity_id"].to_string())) {
                            return Err(bad(format!("binding {name}: an item is listed twice")));
                        }
                        if !items.is_empty() {
                            norm.insert(name, Value::Array(items));
                        }
                    }
                    _ => {
                        norm.insert(name, one(&target)?);
                    }
                }
            }
            payload.insert("bindings".into(), Value::Object(norm));
        }
        Some(_) => return Err(bad("bindings must be an object")),
    }
    Ok(())
}

/// Whose data a Block shows, for a copy of its canvas (`tree.clone`): `own` is copied, `fresh` is copied without its
/// content, `shared` stays the same data. Without it, data in the canvas's content folder is its own.
fn check_data_ownership(payload: &JsonMap) -> WsResult<()> {
    match payload.get("data_ownership") {
        None => Ok(()),
        Some(d) if matches!(d.as_str(), Some("own" | "shared" | "fresh")) => Ok(()),
        Some(_) => Err(bad("data_ownership must be own, shared or fresh")),
    }
}

/// Validator class: schema (view configuration); reference for `source_ref` / `bindings` / `def_ref`; primitive for `config.snapshot` (an AssetRef).
fn validate_cell(p: &mut Planner, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    check_data_ownership(&e.payload)?;
    check_keys(&e.payload, CELL_KEYS, "cell")?;
    // a package may legitimately carry dangling view configuration; it is preserved, not re-judged
    let importing = p.env.import;
    let is_changed = |k: &str| !importing && changed.map_or(true, |c| c.iter().any(|x| x == k));
    let view = e.payload.get("view").cloned().ok_or_else(|| bad("cell needs view"))?;
    let view_type = view.get("type").and_then(Value::as_str).ok_or_else(|| bad("cell needs view.type"))?.to_string();
    if !is_renderer_id(&view_type) {
        return Err(bad(format!("view.type {view_type:?} is not a valid renderer id")));
    }
    if view.as_object().is_some_and(|o| o.keys().any(|k| !matches!(k.as_str(), "type" | "version"))) {
        return Err(bad("view: unknown key"));
    }
    if view.get("version").is_some_and(|v| !v.as_u64().is_some_and(|n| n >= 1 && n <= 1_000_000)) {
        return Err(bad("view.version must be a positive integer"));
    }
    if view_type == "connector" {
        // a line shows no data and runs no definition: what it binds are Blocks, through `start` / `end`
        if let Some(k) = ["source_ref", "bindings", "def_ref", "on"].into_iter().find(|k| e.payload.get(*k).is_some_and(|v| !v.is_null())) {
            return Err(bad(format!("a connector cannot carry {k}")));
        }
    } else if let Some(k) = CONNECTOR_KEYS.iter().find(|k| e.payload.contains_key(**k)) {
        return Err(bad(format!("{k} is only valid on connectors")));
    }
    let builtin = view_source_type(&view_type);
    let source_ref = match e.payload.get("source_ref") {
        Some(r) if !r.is_null() => Some(normalize_reference(r)?),
        _ if builtin.is_some() => return Err(bad("cell needs source_ref")),
        _ => None,
    };
    if let Some(r) = &source_ref {
        e.payload.insert("source_ref".into(), r.clone());
    } else {
        e.payload.remove("source_ref");
    }
    let source = match &source_ref {
        None => None,
        Some(source_ref) if importing || is_changed("source_ref") || is_changed("view") => {
            p.check_ref_target(source_ref, Some(builtin.map(|t| vec![t]).unwrap_or_else(|| DATA_SOURCE_TYPES.to_vec()).as_slice()))?
        }
        // dangling configuration must stay editable: do not re-require the source here
        Some(source_ref) => match reference_entity_id(source_ref).filter(|_| reference_is_local(source_ref)) {
            Some(id) => p.ov.entity(id)?,
            None => None,
        },
    };
    if !importing && !p.env.replay && is_changed("config") && crate::params::configurable(e) {
        if let Some(config) = e.payload.get("config") {
            crate::params::validate_config(&p.ov, &e.entity_id, config)?;
        }
    }
    normalize_bindings(p, &mut e.payload, importing || is_changed("bindings"), &e.entity_id)?;
    if let Some(d) = e.payload.get("def_ref").filter(|v| !v.is_null()) {
        let d = normalize_reference(d)?;
        if is_changed("def_ref") || importing {
            p.check_ref_target(&d, Some(&[TYPE_BLOCK_DEF]))?;
        }
        e.payload.insert("def_ref".into(), d);
    } else {
        e.payload.remove("def_ref");
    }
    opt_text(&e.payload, "title", 256)?;
    check_locked(&e.payload)?;
    if e.payload.get("options").is_some_and(|o| !o.is_object()) {
        return Err(bad("options must be an object"));
    }
    if let Some(c) = e.payload.get("config") {
        if !c.is_object() {
            return Err(bad("config must be an object"));
        }
        if let Some(snapshot) = c.get("snapshot") {
            let mut asset = e.clone();
            asset.payload = snapshot.as_object().cloned().ok_or_else(|| bad("config.snapshot must be an asset object"))?;
            if importing || is_changed("config") {
                validate_asset(p, &mut asset)?;
                e.payload.get_mut("config").unwrap().as_object_mut().unwrap().insert("snapshot".into(), Value::Object(asset.payload));
            }
        }
        let c = &e.payload["config"];
        if canonical_len(c) > MAX_CONFIG_BYTES {
            return Err(WsError::limit(format!("config is limited to {MAX_CONFIG_BYTES} bytes")));
        }
    }
    if view_type != "table" {
        for k in ["filter", "sorts", "group", "row_order"] {
            if e.payload.get(k).is_some_and(|v| !v.is_null()) {
                return Err(bad(format!("{k} is only valid on table views")));
            }
        }
        if view_type != "record" && e.payload.get("fields").is_some_and(|v| !v.is_null()) {
            return Err(bad("fields is only valid on table and record views"));
        }
    }
    let live: BTreeMap<String, FieldDef> = match (&source, view_type.as_str()) {
        (Some(s), "table") => filter::live_fields(&p.ov, &s.entity_id)?.into_iter().map(|f| (f.field_id, f.def)).collect(),
        (Some(s), "record") => record_schema(&s.payload).unwrap_or_default(),
        _ => BTreeMap::new(),
    };
    if let Some(fields) = e.payload.get("fields").filter(|v| !v.is_null()) {
        let list = fields.as_array().ok_or_else(|| bad("fields must be an array"))?;
        let mut seen = BTreeSet::new();
        for f in list {
            let id = f.get("field_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad("fields[].field_id required"))?;
            if !seen.insert(id) {
                return Err(bad(format!("duplicate field {id} in fields")));
            }
            if f.as_object().is_some_and(|o| o.keys().any(|k| !matches!(k.as_str(), "field_id" | "width" | "hidden"))) {
                return Err(bad("fields[]: unknown key"));
            }
            if f.get("width").is_some_and(|w| !w.as_f64().is_some_and(|x| x > 0.0 && x.is_finite())) {
                return Err(bad("fields[].width must be a positive number"));
            }
            if is_changed("fields") && source.is_some() && !live.contains_key(id) {
                return Err(WsError::invalid_op(format!("view references unknown field {id}")));
            }
        }
    }
    if is_changed("filter") {
        if let Some(f) = e.payload.get("filter").filter(|v| !v.is_null()) {
            if crate::params::dynamic(f) {
                crate::params::bind(&p.ov, p.access, &e.entity_id, &live, &mut Some(f.clone()), None, true)?;
            } else {
                filter::compile(f, &live)?;
            }
        }
    }
    if let Some(sorts) = e.payload.get("sorts").filter(|v| !v.is_null()) {
        let list = sorts.as_array().ok_or_else(|| bad("sorts must be an array"))?;
        if list.len() > filter::MAX_SORTS {
            return Err(WsError::invalid_op("at most 4 sorts"));
        }
        for s in list {
            let id = s.get("field_id").and_then(Value::as_str).ok_or_else(|| bad("sorts[].field_id required"))?;
            if !matches!(s.get("direction").and_then(Value::as_str), Some("asc") | Some("desc")) {
                return Err(bad("sorts[].direction must be asc or desc"));
            }
            if is_changed("sorts") {
                match live.get(id) {
                    Some(d) if d.ty.sortable() => {}
                    _ => return Err(WsError::invalid_op(format!("cannot sort by {id}"))),
                }
            }
        }
    }
    if let Some(g) = e.payload.get("group").filter(|v| !v.is_null()) {
        let id = g.get("field_id").and_then(Value::as_str).ok_or_else(|| bad("group.field_id required"))?;
        if is_changed("group") {
            match live.get(id) {
                Some(d) if matches!(d.ty, FieldType::Select | FieldType::Boolean | FieldType::Date) => {}
                _ => return Err(WsError::invalid_op(format!("cannot group by {id}"))),
            }
        }
    }
    if let Some(m) = e.payload.get("row_order").filter(|v| !v.is_null()) {
        let o = m.as_object().ok_or_else(|| bad("row_order must be an object"))?;
        for (rid, key) in o {
            if !is_valid_id(rid) {
                return Err(bad("row_order: invalid record_id"));
            }
            crate::order_key::check_row_key(key.as_str().unwrap_or(""))?;
        }
    }
    // how many rows the table view shows (B7-3, §6 Q9): a display limit, the data keeps every row
    if let Some(n) = e.payload.get("row_limit").filter(|v| !v.is_null()) {
        if view_type != "table" || !n.as_u64().is_some_and(|n| (1..=MAX_ROW_LIMIT).contains(&n)) {
            return Err(bad(format!("row_limit (1..{MAX_ROW_LIMIT}) belongs to a table view")));
        }
    }
    // a view of a tree table shown flat (树形表格 TODO H4): `tree: false`; `true` or absent follows the table
    if let Some(t) = e.payload.get("tree").filter(|v| !v.is_null()) {
        if view_type != "table" || !t.is_boolean() {
            return Err(bad("tree (false: show a tree table flat) belongs to a table view"));
        }
    }
    if view_type == "connector" {
        validate_connector(p, e, changed)?;
    }
    if view_type == "ink" && view.get("version").and_then(Value::as_u64).unwrap_or(1) == 1 && (importing || is_changed("config") || is_changed("view")) {
        validate_ink(&e.payload)?;
    }
    // only a text view's size comes from its title (R17): another view inside a control keeps a numeric size
    if is_changed("view") && !is_text_view(&view_type) {
        if let Some(pl) = p.ov.edge(&e.entity_id)?.and_then(|edge| edge.placement) {
            if pl.get("w").is_some_and(Value::is_string) || pl.get("h").is_some_and(Value::is_string) {
                return Err(bad(format!("a {view_type} Block needs a numeric w / h: only text views ({}) size themselves", controls_contract().text_views.join(", "))));
            }
        }
    }
    check_presentation(&mut e.payload, &view_type)
}

// ---- Ink (手写笔 TODO D0) ----

/// Segments of one logical stroke, points of one segment.
pub const MAX_INK_SEGMENTS: u64 = 64;
pub const MAX_INK_POINTS: usize = 16_384;
const INK_CONFIG_KEYS: &[&str] = &["format", "stroke", "seg", "segs", "color", "width", "pressure", "frame", "points"];
const INK_CHANNELS: &[&str] = &["x", "y", "t", "p", "tilt_x", "tilt_y"];

/// The id of the logical stroke an ink Cell is a segment of.
pub fn ink_stroke(payload: &JsonMap) -> Option<&str> {
    let view = payload.get("view")?;
    if view.get("type").and_then(Value::as_str) != Some("ink") {
        return None;
    }
    payload.get("config")?.get("stroke")?.as_str()
}

/// `view { type: ink, version: 1 }`, one segment of a pen stroke: `config { format: 1, stroke, seg, segs, color,
/// width, pressure, frame { w, h }, points { x, y, t, p?, tilt_x?, tilt_y? } }`. Points are in the segment's own
/// frame (`0..frame.w`, `0..frame.h`), which the placement box shows; `t` is ms since the stroke began.
fn validate_ink(payload: &JsonMap) -> WsResult<()> {
    if let Some(k) = ["source_ref", "bindings", "def_ref", "on"].into_iter().find(|k| payload.get(*k).is_some_and(|v| !v.is_null())) {
        return Err(bad(format!("an ink stroke cannot carry {k}")));
    }
    let c = payload.get("config").and_then(Value::as_object).ok_or_else(|| bad("ink needs config"))?;
    if let Some(k) = c.keys().find(|k| !INK_CONFIG_KEYS.contains(&k.as_str())) {
        return Err(bad(format!("ink config: unknown key {k}")));
    }
    if c.get("format").and_then(Value::as_u64) != Some(1) {
        return Err(bad("ink config.format must be 1"));
    }
    if !c.get("stroke").and_then(Value::as_str).is_some_and(is_valid_id) {
        return Err(bad("ink config.stroke must be an id"));
    }
    let segs = c.get("segs").and_then(Value::as_u64).filter(|n| (1..=MAX_INK_SEGMENTS).contains(n)).ok_or_else(|| bad(format!("ink config.segs must be 1..={MAX_INK_SEGMENTS}")))?;
    if !c.get("seg").and_then(Value::as_u64).is_some_and(|n| n < segs) {
        return Err(bad("ink config.seg must be below segs"));
    }
    let color = c.get("color").and_then(Value::as_str).unwrap_or("");
    if !(color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(bad("ink config.color must be #rrggbb"));
    }
    if !finite(c.get("width")).is_some_and(|w| w > 0.0 && w <= 256.0) {
        return Err(bad("ink config.width must be in (0, 256]"));
    }
    if !c.get("pressure").is_some_and(Value::is_boolean) {
        return Err(bad("ink config.pressure must be a boolean"));
    }
    let frame = c.get("frame").and_then(Value::as_object).filter(|f| f.len() == 2).ok_or_else(|| bad("ink config.frame must be { w, h }"))?;
    let side = |k: &str| finite(frame.get(k)).filter(|v| *v > 0.0 && *v <= 1e7).ok_or_else(|| bad(format!("ink config.frame.{k} must be a positive number")));
    let (fw, fh) = (side("w")?, side("h")?);
    let points = c.get("points").and_then(Value::as_object).ok_or_else(|| bad("ink config.points must be an object"))?;
    if let Some(k) = points.keys().find(|k| !INK_CHANNELS.contains(&k.as_str())) {
        return Err(bad(format!("ink config.points: unknown channel {k}")));
    }
    let channel = |k: &str| -> WsResult<Option<Vec<f64>>> {
        let Some(v) = points.get(k) else { return Ok(None) };
        let list = v.as_array().ok_or_else(|| bad(format!("ink points.{k} must be an array")))?;
        list.iter().map(|n| finite(Some(n)).ok_or_else(|| bad(format!("ink points.{k} must hold finite numbers")))).collect::<WsResult<Vec<_>>>().map(Some)
    };
    let need = |k: &str| channel(k)?.ok_or_else(|| bad(format!("ink points.{k} is required")));
    let (x, y, t) = (need("x")?, need("y")?, need("t")?);
    let n = x.len();
    if n == 0 || n > MAX_INK_POINTS {
        return Err(bad(format!("an ink segment holds 1..={MAX_INK_POINTS} points")));
    }
    let in_range = |list: &[f64], lo: f64, hi: f64| list.iter().all(|v| *v >= lo && *v <= hi);
    if y.len() != n || t.len() != n {
        return Err(bad("ink points channels must have the same length"));
    }
    if !in_range(&x, 0.0, fw) || !in_range(&y, 0.0, fh) {
        return Err(bad("ink points must lie inside config.frame"));
    }
    if !t.iter().all(|v| v.fract() == 0.0 && *v >= 0.0 && *v <= 86_400_000.0) || t.windows(2).any(|w| w[1] < w[0]) {
        return Err(bad("ink points.t must be non-decreasing whole milliseconds"));
    }
    for (k, lo, hi) in [("p", 0.0, 1.0), ("tilt_x", -90.0, 90.0), ("tilt_y", -90.0, 90.0)] {
        if let Some(list) = channel(k)? {
            if list.len() != n || !in_range(&list, lo, hi) {
                return Err(bad(format!("ink points.{k} must have one value in [{lo}, {hi}] per point")));
            }
        }
    }
    Ok(())
}

// ---- presentation (third phase §4, §5, §6) ----

/// Speaker notes of a Frame or a Viewport: plain text shown only in the prompter.
pub const MAX_NOTES_BYTES: usize = 16 * 1024;
/// Public caption of a Frame or a Viewport (the guide's bubble).
pub const MAX_CAPTION_CHARS: usize = 2000;
pub const MAX_SHOW_STEPS: usize = 500;
pub const MAX_STEP_HIDE: usize = 200;

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub fn is_color(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        let hex = s.strip_prefix('#').unwrap_or("");
        matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Validator class: schema.
fn check_notes(payload: &JsonMap, what: &str) -> WsResult<()> {
    match payload.get("notes") {
        None => {}
        Some(Value::String(t)) if t.len() <= MAX_NOTES_BYTES => {}
        Some(Value::String(_)) => return Err(WsError::limit(format!("{what}notes are limited to {MAX_NOTES_BYTES} bytes"))),
        Some(_) => return Err(bad(format!("{what}notes must be a string"))),
    }
    match payload.get("caption") {
        None => Ok(()),
        Some(Value::String(t)) if t.chars().count() <= MAX_CAPTION_CHARS => Ok(()),
        Some(_) => Err(bad(format!("{what}caption must be a string of at most {MAX_CAPTION_CHARS} chars"))),
    }
}

/// Validator class: schema.
/// A Cell's `presentation`: `{ live? }` on any Block, plus `{ background?, notes?, caption? }` on a Frame.
/// `null` removes it. A line has none.
fn check_presentation(payload: &mut JsonMap, view_type: &str) -> WsResult<()> {
    let p = match payload.get("presentation") {
        None => return Ok(()),
        Some(Value::Null) => {
            payload.remove("presentation");
            return Ok(());
        }
        Some(Value::Object(o)) => o,
        Some(_) => return Err(bad("presentation must be an object")),
    };
    if view_type == "connector" {
        return Err(bad("a connector has no presentation properties"));
    }
    for (k, v) in p {
        match k.as_str() {
            "live" if v.is_boolean() => {}
            "live" => return Err(bad("presentation.live must be a boolean")),
            "background" | "notes" | "caption" if view_type != "frame" => {
                return Err(bad(format!("presentation.{k} is only valid on frames")))
            }
            "background" if is_color(v) => {}
            "background" => return Err(bad("presentation.background must be a #rrggbb color")),
            "notes" | "caption" => {}
            _ => return Err(bad(format!("presentation: unknown key {k}"))),
        }
    }
    check_notes(p, "presentation.")
}

const VIEWPORT_KEYS: &[&str] = &["title", "surface_ref", "center", "zoom", "notes", "caption"];

/// Validator class: schema (center, zoom, free-layout rule); reference for `surface_ref`.
/// `buckyos.viewport`: `{ title?, surface_ref: { entity_id }, center: { x, y }, zoom, notes?, caption? }`. The
/// visible area is `stage / zoom` around `center`, `stage` being the size of the path that shows it (§5.1).
fn validate_viewport(p: &Planner, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    check_keys(&e.payload, VIEWPORT_KEYS, "viewport")?;
    opt_text(&e.payload, "title", 256)?;
    let surface = e
        .payload
        .get("surface_ref")
        .and_then(Value::as_object)
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get("entity_id"))
        .and_then(Value::as_str)
        .filter(|s| is_valid_id(s))
        .ok_or_else(|| bad("viewport needs surface_ref { entity_id }"))?
        .to_string();
    let center_ok = e.payload.get("center").and_then(Value::as_object).is_some_and(|c| {
        c.len() == 2 && finite(c.get("x")).is_some() && finite(c.get("y")).is_some()
    });
    if !center_ok {
        return Err(bad("viewport needs center { x, y } with finite numbers"));
    }
    if !finite(e.payload.get("zoom")).is_some_and(|z| (0.05..=4.0).contains(&z)) {
        return Err(bad("viewport zoom must be a number in [0.05, 4]"));
    }
    check_notes(&e.payload, "")?;
    let is_changed = |k: &str| !p.env.import && changed.map_or(true, |c| c.iter().any(|x| x == k));
    if is_changed("surface_ref") {
        let t = p.check_ref_target(&json!({ "entity_id": surface }), Some(&[TYPE_CONTAINER]))?;
        let free = t.as_ref().is_some_and(|t| {
            t.payload.get("kind").and_then(Value::as_str) == Some("surface") && t.payload.get("layout").and_then(|l| l["mode"].as_str()) == Some("free")
        });
        if !free {
            return Err(WsError::invalid_op(format!("{surface} is not a free-layout Surface: a Viewport needs one")));
        }
    }
    Ok(())
}

const SHOW_PATH_KEYS: &[&str] = &["title", "purpose", "stage", "background", "steps"];

/// Validator class: schema (fields, Frame-on-free-Surface rule); reference for new or retargeted step targets.
/// `buckyos.show-path` (§6.1): `{ title?, purpose: presentation | guide, stage: { w, h }, background?, steps }`; a step is
/// `{ id, target: { kind: frame | viewport, entity_id }, title?, enabled?, transition?, hide? }`. Targets are judged
/// when a step is added or retargeted; an untouched step whose target went away stays (a dangling item, §6.2).
fn validate_show_path(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>, changed: Option<&[String]>) -> WsResult<()> {
    check_keys(&e.payload, SHOW_PATH_KEYS, "show path")?;
    opt_text(&e.payload, "title", 256)?;
    match e.payload.get("purpose").and_then(Value::as_str) {
        Some("presentation" | "guide") => {}
        _ => return Err(bad("purpose must be presentation or guide")),
    }
    let stage_ok = e.payload.get("stage").and_then(Value::as_object).is_some_and(|st| {
        let dim = |k: &str| finite(st.get(k)).is_some_and(|n| (16.0..=16384.0).contains(&n));
        st.len() == 2 && dim("w") && dim("h")
    });
    if !stage_ok {
        return Err(bad("stage must be { w, h } with numbers in [16, 16384]"));
    }
    if e.payload.get("background").is_some_and(|b| !is_color(b)) {
        return Err(bad("background must be a #rrggbb color"));
    }
    let steps = e.payload.get("steps").and_then(Value::as_array).ok_or_else(|| bad("steps must be an array"))?;
    if steps.len() > MAX_SHOW_STEPS {
        return Err(WsError::limit(format!("at most {MAX_SHOW_STEPS} steps")));
    }
    let known: BTreeMap<&str, &Value> = before
        .and_then(|b| b.payload.get("steps"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| Some((s.get("id")?.as_str()?, s.get("target")?)))
        .collect();
    let judge = !p.env.import && changed.map_or(true, |c| c.iter().any(|k| k == "steps"));
    let mut ids = BTreeSet::new();
    for step in steps {
        let o = step.as_object().ok_or_else(|| bad("a step must be an object"))?;
        for (k, v) in o {
            let ok = match k.as_str() {
                "id" | "target" => true,
                "title" => v.as_str().is_some_and(|t| t.chars().count() <= 256),
                "enabled" => v.is_boolean(),
                "transition" => matches!(v.as_str(), Some("auto" | "fly" | "fade" | "cut")),
                "hide" => v.as_array().is_some_and(|l| l.len() <= MAX_STEP_HIDE && l.iter().all(|x| x.as_str().is_some_and(is_valid_id))),
                _ => return Err(bad(format!("step: unknown key {k}"))),
            };
            if !ok {
                return Err(bad(format!("step.{k} is invalid (title ≤ 256 chars, enabled boolean, transition auto | fly | fade | cut, hide ≤ {MAX_STEP_HIDE} ids)")));
            }
        }
        let id = o.get("id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad("step.id must be an id"))?;
        if !ids.insert(id) {
            return Err(bad(format!("duplicate step id {id}")));
        }
        let target = o.get("target").ok_or_else(|| bad("step needs target"))?;
        let shape = || bad("step.target must be { kind: frame | viewport, entity_id }");
        let t = target.as_object().filter(|t| t.len() == 2).ok_or_else(shape)?;
        let kind = t.get("kind").and_then(Value::as_str).filter(|k| matches!(*k, "frame" | "viewport")).ok_or_else(shape)?;
        let target_id = t.get("entity_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(shape)?;
        if !judge || known.get(id) == Some(&target) {
            continue;
        }
        let Some(row) = p.check_ref_target(&json!({ "entity_id": target_id }), None)? else { continue };
        match kind {
            "frame" => {
                if !(row.type_id == TYPE_CELL && row.payload.get("view").and_then(|v| v["type"].as_str()) == Some("frame")) {
                    return Err(bad(format!("step {id}: {target_id} is not a Frame")));
                }
                let free = crate::plan::surface_of(&p.ov, target_id)?.is_some_and(|s| s.payload.get("layout").and_then(|l| l["mode"].as_str()) == Some("free"));
                if !free {
                    return Err(WsError::invalid_op(format!("step {id}: Frame {target_id} is not on a free-layout Surface")));
                }
            }
            _ => {
                if row.type_id != TYPE_VIEWPORT {
                    return Err(bad(format!("step {id}: {target_id} is not a Viewport")));
                }
            }
        }
    }
    Ok(())
}

// ---- Connector (连接线方案 §4, §6) ----

/// Payload keys only a connector (`view.type = connector`) carries; each is its own version cell, so two
/// people editing different aspects of one line merge.
pub const CONNECTOR_KEYS: &[&str] = &["flip", "start", "end", "route", "controls", "label"];
pub const MAX_CONNECTOR_CONTROLS: usize = 64;

/// A connector is a Cell drawn as a line between the two corners of its placement box.
pub fn is_connector(type_id: &str, payload: &JsonMap) -> bool {
    type_id == TYPE_CELL && payload.get("view").and_then(|v| v.get("type")).and_then(Value::as_str) == Some("connector")
}

fn finite(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|f| f.is_finite())
}

/// `start` / `end`: absent or `null` is a coordinate endpoint (its corner of the box); a bound endpoint is
/// `{ entity_id, anchor: { kind: named, id } }`, the id one of the target's anchors (declared by its renderer,
/// `[A-Za-z0-9_.:-]{1,64}`; which ids exist is not judged here). Returns the bound target's id.
fn connector_end<'v>(payload: &'v JsonMap, key: &str) -> WsResult<Option<&'v str>> {
    let v = match payload.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v,
    };
    let shape = || bad(format!("{key} must be null or {{ entity_id, anchor }}"));
    let o = v.as_object().filter(|o| o.len() == 2).ok_or_else(shape)?;
    let id = o.get("entity_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(shape)?;
    let a = o.get("anchor").and_then(Value::as_object).ok_or_else(shape)?;
    let named = a.len() == 2 && a.get("kind").and_then(Value::as_str) == Some("named") && a.get("id").and_then(Value::as_str).is_some_and(is_anchor_id);
    if !named {
        return Err(bad(format!("{key}.anchor must be {{ kind: named, id }} with an id of 1-64 of A-Z a-z 0-9 _ . : -")));
    }
    Ok(Some(id))
}

fn is_anchor_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// Validator class: schema (shapes, Surface rule); reference for bound endpoints.
/// Shapes always; bindings only when written (create, or `start` / `end` / `route` changed). Import and
/// replay keep dangling endpoints verbatim (写严读宽), and an endpoint that was not touched is not
/// re-judged, so a line whose target went away stays editable.
fn validate_connector(p: &Planner, e: &EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    let pl = &e.payload;
    match pl.get("flip") {
        None | Some(Value::Null) => {}
        Some(Value::Object(f)) if f.iter().all(|(k, v)| matches!(k.as_str(), "h" | "v") && v.is_boolean()) => {}
        Some(_) => return Err(bad("flip must be null or { h?, v? } with booleans")),
    }
    let start = connector_end(pl, "start")?;
    let end = connector_end(pl, "end")?;
    let route = match pl.get("route") {
        None => "straight",
        Some(Value::String(s)) if matches!(s.as_str(), "straight" | "elbow" | "curve") => s.as_str(),
        Some(_) => return Err(bad("route must be straight, elbow or curve")),
    };
    if let Some(c) = pl.get("controls") {
        let list = c.as_array().ok_or_else(|| bad("controls must be an array"))?;
        if list.len() > MAX_CONNECTOR_CONTROLS {
            return Err(WsError::limit(format!("at most {MAX_CONNECTOR_CONTROLS} controls")));
        }
        for pt in list {
            let ok = pt.as_object().is_some_and(|o| {
                o.keys().all(|k| matches!(k.as_str(), "u" | "v" | "dx" | "dy"))
                    && o.iter().all(|(_, v)| finite(Some(v)).is_some())
                    && o.contains_key("u")
                    && o.contains_key("v")
            });
            if !ok {
                return Err(bad("controls[] must be { u, v, dx?, dy? } with finite numbers"));
            }
        }
    }
    if let Some(l) = pl.get("label") {
        let ok = l.as_object().is_some_and(|o| {
            o.keys().all(|k| matches!(k.as_str(), "t" | "offset"))
                && finite(o.get("t")).is_some_and(|t| (0.0..=1.0).contains(&t))
                && (!o.contains_key("offset") || finite(o.get("offset")).is_some())
        });
        if !ok {
            return Err(bad("label must be { t in [0, 1], offset? } with finite numbers"));
        }
    }
    if p.env.import {
        return Ok(());
    }
    let is_changed = |k: &str| changed.map_or(true, |c| c.iter().any(|x| x == k));
    let surface = crate::plan::surface_of(&p.ov, &e.entity_id)?;
    let free = surface.as_ref().is_some_and(|s| s.payload.get("layout").and_then(|l| l["mode"].as_str()) == Some("free"));
    // a flow page does not draw lines (§8.3): creating one there is refused; a later move or layout switch
    // is not checked — the line is kept and simply not rendered
    if changed.is_none() && !free {
        return Err(WsError::invalid_op("a connector can only be created on a free-layout Surface"));
    }
    if changed.is_none() {
        if let Some(edge) = p.ov.edge(&e.entity_id)? {
            if laid_out_by_control(&p.ov, &edge.parent_id)? {
                return Err(WsError::invalid_op("a connector lives on the canvas, not inside a control"));
            }
        }
    }
    for (key, target) in [("start", start), ("end", end)] {
        let Some(id) = target.filter(|_| is_changed(key)) else { continue };
        if id == e.entity_id {
            return Err(bad(format!("{key}: a connector cannot be bound to itself")));
        }
        // unreadable targets read as missing (REFERENCE_BROKEN): an id must not bypass the read check
        let Some(t) = p.check_ref_target(&json!({ "entity_id": id }), None)? else { continue };
        if !is_block_container(&t) && (t.type_id != TYPE_CELL || is_connector(&t.type_id, &t.payload)) {
            return Err(bad(format!("{key}: {id} is not a Block or a group (connectors bind Blocks, groups and controls, not data, Surfaces or other lines)")));
        }
        // Blocks are bound, not data: the target must sit on this very canvas (an ancestor group is fine)
        if crate::plan::surface_of(&p.ov, id)?.map(|s| s.entity_id) != surface.as_ref().map(|s| s.entity_id.clone()) {
            return Err(bad(format!("{key}: {id} is not on the connector's Surface")));
        }
        if !free {
            return Err(WsError::invalid_op(format!("{key}: connectors are bound only on a free-layout Surface")));
        }
    }
    // a self loop needs two different anchors and a route that can leave and come back
    if start.is_some() && start == end && ["start", "end", "route"].iter().any(|k| is_changed(k)) {
        if pl["start"]["anchor"]["id"] == pl["end"]["anchor"]["id"] || route == "straight" {
            return Err(bad("a self loop needs two different anchors and a route other than straight"));
        }
    }
    Ok(())
}

// ---- Container ----

const CONTAINER_KEYS: &[&str] = &["kind", "layout", "title", "content_folder_id", "system", "surface_id", "icon", "locked", "config", "def_ref", "bindings", "slot", "on", "data_ownership"];

/// Validator class: primitive (tree node kinds, layout, system nodes); reference for `content_folder_id`, and for a
/// composite's `def_ref` / `bindings` and a slotted container's `slot`.
/// Container kinds (phase two §4.5): `folder` in the data tree, `surface` under `surfaces`, `group`
/// in a BlockTree. `root` / `data` / `surfaces` exist only as system nodes. A Surface names its
/// canvas content folder (`content_folder_id`, a folder under `canvas-content`); the folder may
/// point back (`surface_id`, informative). A control kind (`mindmap`, 脑图方案 §6.2; `composite`, 扩展控件 P1 K4) is a
/// BlockTree container too: its layout is implied by the kind. A composite names its definition (`def_ref`, a
/// `kind: composite` block definition, fixed for the instance's life) and may bind named data like a Cell.
fn container_primitive(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    check_keys(&e.payload, CONTAINER_KEYS, "container")?;
    let kind = e.payload.get("kind").and_then(Value::as_str).ok_or_else(|| bad("container needs kind"))?.to_string();
    let control = is_control_kind(&kind);
    match (kind.as_str(), before) {
        ("folder" | "surface" | "group", None) => {}
        (k, None) if is_control_kind(k) => {}
        ("root" | "data" | "surfaces", None) if p.env.internal => {}
        (_, None) => return Err(bad(format!("container kind must be folder, surface, group or a control ({})", controls_contract().control_kinds.join(", ")))),
        (k, Some(b)) if b.payload.get("kind").and_then(Value::as_str) == Some(k) => {}
        _ => return Err(WsError::invalid_op("container kind cannot be changed")),
    }
    if let Some(b) = before.filter(|_| !p.env.import && !p.env.replay) {
        let (old, new) = (b.payload.get("config"), e.payload.get("config"));
        if kind == "root" && old != new {
            p.require(ROOT_ID, Cap::Manage)?;
        }
        if matches!(kind.as_str(), "surface" | "folder") && old != new {
            let keys = [old, new].into_iter().flatten().filter_map(Value::as_object).flat_map(|c| c.keys());
            for key in keys {
                if !matches!(key.as_str(), "background" | "page_size") && old.and_then(|c| c.get(key)) != new.and_then(|c| c.get(key)) {
                    p.require(&e.entity_id, Cap::Structure)?;
                    break;
                }
            }
        }
    }
    if kind == "surface" && !p.env.import && !p.env.replay {
        if let Some(params) = e.payload.get("config").and_then(|c| c.get("params")) {
            if before.and_then(|b| b.payload.get("config")?.get("params")) != Some(params) {
                crate::params::definitions(params)?;
            }
        }
    }
    if crate::params::configurable(e) && !p.env.import && !p.env.replay && before.is_none_or(|b| b.payload.get("config") != e.payload.get("config")) {
        if let Some(config) = e.payload.get("config") {
            crate::params::validate_config(&p.ov, &e.entity_id, config)?;
        }
    }
    let mode = match e.payload.get("layout") {
        // a control's layout is its algorithm, implied by the kind (R2); a composite's comes from its definition
        None if control => control_layout(&kind).to_string(),
        Some(l) if control => {
            let m = control_layout(&kind);
            if l != &json!({ "mode": m }) {
                return Err(bad(format!("the layout of a {kind} is {{ mode: {m} }}")));
            }
            m.to_string()
        }
        None => "flow".to_string(),
        Some(l) => {
            let m = l.get("mode").and_then(Value::as_str).unwrap_or("");
            if l.as_object().map_or(0, |o| o.len()) != 1 || !matches!(m, "flow" | "free") {
                return Err(bad("layout must be { mode: flow | free }"));
            }
            m.to_string()
        }
    };
    e.payload.insert("layout".into(), json!({ "mode": mode }));
    match e.payload.get("system") {
        None => {}
        Some(Value::String(s)) if kind == "folder" && matches!(s.as_str(), "canvas_content" | "surface_content" | "shows") => {
            if crate::plan::in_surfaces_tree(&p.ov, &e.entity_id)? {
                return Err(bad("a canvas folder has no system role"));
            }
        }
        Some(_) => return Err(bad("system must be canvas_content, surface_content or shows on a folder")),
    }
    if let Some(sid) = e.payload.get("surface_id") {
        if kind != "folder" || !sid.as_str().is_some_and(is_valid_id) {
            return Err(bad("surface_id must be an entity id on a folder"));
        }
    }
    match e.payload.get("content_folder_id") {
        None if kind == "surface" => return Err(bad("a surface needs content_folder_id (its folder under canvas-content)")),
        None => {}
        Some(v) => {
            let fid = v.as_str().filter(|s| is_valid_id(s)).ok_or_else(|| bad("content_folder_id must be an entity id"))?;
            if kind != "surface" {
                return Err(bad("content_folder_id is only valid on a surface"));
            }
            // a package creates surfaces before their (deeper) folders: judged once the whole batch is staged
            if !p.env.import && before.is_none_or(|b| b.payload.get("content_folder_id") != Some(v)) {
                let folder = p.ov.entity(fid)?.filter(EntityRow::alive).ok_or_else(|| bad(format!("content folder {fid} does not exist")))?;
                let is_folder = folder.type_id == TYPE_CONTAINER && folder.payload.get("kind").and_then(Value::as_str) == Some("folder");
                let under_content = p.ov.edge(fid)?.is_some_and(|edge| edge.parent_id == CANVAS_CONTENT_ID);
                if !is_folder || !under_content {
                    return Err(bad(format!("content folder {fid} must be a folder under {CANVAS_CONTENT_ID}")));
                }
            }
        }
    }
    if kind == COMPOSITE {
        composite_refs(p, e, before)?;
        if let Some(on) = e.payload.get("on") {
            check_on_shape(on)?;
        }
    } else if is_data_control(&kind) {
        // a data control shows the tables it binds: named inputs checked as on a Cell
        if let Some(k) = ["def_ref", "on"].into_iter().find(|k| e.payload.contains_key(*k)) {
            return Err(bad(format!("{k} is not valid on a {kind}")));
        }
        let changed = before.is_none_or(|b| b.payload.get("bindings") != e.payload.get("bindings"));
        normalize_bindings(p, &mut e.payload, p.env.import || changed, &e.entity_id)?;
    } else if let Some(k) = ["def_ref", "bindings", "on"].into_iter().find(|k| e.payload.contains_key(*k)) {
        return Err(bad(format!("{k} is only valid on a composite or a data control")));
    }
    if e.payload.contains_key("data_ownership") && !e.payload.contains_key("bindings") {
        return Err(bad("data_ownership is only valid on a Block that shows data"));
    }
    check_data_ownership(&e.payload)?;
    let block = kind == "group" || control;
    if e.payload.contains_key("slot") && !block {
        return Err(bad("slot is only valid on a Block, a group or a control"));
    }
    if block && !p.env.import && before.is_none_or(|b| b.payload.get("slot") != e.payload.get("slot")) {
        check_slot(p, e)?;
    }
    Ok(())
}

/// The definition and the data inputs of a composite instance (reference class): `def_ref` names a live
/// `kind: composite` definition when written and never changes; `bindings` are checked as on a Cell.
fn composite_refs(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    let d = e.payload.get("def_ref").filter(|v| !v.is_null()).ok_or_else(|| bad("a composite needs def_ref (its composite control definition)"))?;
    let d = normalize_reference(d)?;
    if !reference_is_local(&d) {
        return Err(bad("a composite's def_ref names a definition of this Workspace"));
    }
    match before.and_then(|b| b.payload.get("def_ref")) {
        Some(old) if reference_entity_id(old) != reference_entity_id(&d) => {
            return Err(WsError::invalid_op("a composite's definition never changes: insert a new instance"));
        }
        Some(_) => {}
        None => {
            if let Some(def) = p.check_ref_target(&d, Some(&[TYPE_BLOCK_DEF]))? {
                if def.payload.get("kind").and_then(Value::as_str) != Some(COMPOSITE) {
                    return Err(bad(format!("def_ref {}: a composite instance needs a composite definition", def.entity_id)));
                }
            }
        }
    }
    e.payload.insert("def_ref".into(), d);
    let changed = before.is_none_or(|b| b.payload.get("bindings") != e.payload.get("bindings"));
    normalize_bindings(p, &mut e.payload, p.env.import || changed, &e.entity_id)
}

/// Validator class: schema (title, icon, page / control config, `locked`).
/// A Surface may carry `icon`, the stable id of a preset icon chosen by the client (the client owns the preset list;
/// an unknown id shows its default), and `config`, its page settings (background, page size, toolbar; ≤ 64 KiB, checked
/// by the client like a Cell's). The root's `config` is the Workspace's shared settings (toolbar, cover; ≤ 64 KiB, the
/// client checks the keys but the cover's, `root_cover`). A control's `config` is its attributes: a mind map's are checked here, a composite's
/// by its definition's `config_schema` in the clients (Q15).
fn container_schema(e: &EntityRow) -> WsResult<()> {
    let kind = e.payload.get("kind").and_then(Value::as_str).unwrap_or("");
    let control = is_control_kind(kind);
    opt_text(&e.payload, "title", 256)?;
    if e.payload.contains_key("locked") && kind != "group" && !control {
        return Err(bad("locked is only valid on a group or a control"));
    }
    check_locked(&e.payload)?;
    if let Some(icon) = e.payload.get("icon") {
        let valid = icon.as_str().is_some_and(is_icon_id);
        if kind != "surface" || !valid {
            return Err(bad("icon must be a preset id ([a-z][a-z0-9-]{0,31}) on a surface"));
        }
    }
    if let Some(c) = e.payload.get("config") {
        let c = c.as_object().filter(|_| matches!(kind, "surface" | "folder" | "root") || control).ok_or_else(|| bad("config must be an object on a surface, a folder, the root (the Workspace's settings) or a control"))?;
        if kind == "folder" && c.iter().any(|(k, v)| k != "unlisted" || !v.is_boolean()) {
            return Err(bad("the config of a folder is { unlisted: boolean }"));
        }
        if canonical_len(&Value::Object(c.clone())) > MAX_CONFIG_BYTES {
            return Err(WsError::limit(format!("config is limited to {MAX_CONFIG_BYTES} bytes")));
        }
        check_control_config(kind, c)?;
    }
    Ok(())
}

// ---- Block-control (脑图 TODO M0) ----

/// The constants the core shares with the Desktop's control registry (one file, read by both).
const CONTROLS_JSON: &str = include_str!("../../controls/core.json");

#[derive(serde::Deserialize)]
struct ControlsContract {
    viewport_views: Vec<String>,
    viewport_containers: Vec<String>,
    control_kinds: Vec<String>,
    text_views: Vec<String>,
    data_controls: Vec<String>,
    label_appearance: Vec<String>,
}

fn controls_contract() -> &'static ControlsContract {
    static C: std::sync::OnceLock<ControlsContract> = std::sync::OnceLock::new();
    C.get_or_init(|| serde_json::from_str(CONTROLS_JSON).expect("controls/core.json is valid JSON"))
}

pub fn viewport_allowed(type_id: &str, payload: &JsonMap) -> bool {
    let contract = controls_contract();
    match type_id {
        TYPE_CELL => payload.get("view").and_then(|v| v["type"].as_str()).is_some_and(|v| contract.viewport_views.iter().any(|s| s == v)),
        TYPE_CONTAINER => payload.get("kind").and_then(Value::as_str).is_some_and(|k| contract.viewport_containers.iter().any(|s| s == k)),
        _ => false,
    }
}

pub(crate) fn label_appearance_keys() -> &'static [String] {
    &controls_contract().label_appearance
}

/// Container kinds that are Block-controls (方案 §6.2, R2): the kind is the control id; the control lays out the
/// Blocks it holds with its named algorithm. `mindmap` is the first.
pub fn is_control_kind(kind: &str) -> bool {
    controls_contract().control_kinds.iter().any(|k| k == kind)
}

/// Data controls (控件机制 TODO G2, Q19): the official to-do and calendar. They show the records of the tables they bind
/// (`bindings`) as projected Blocks the clients compute and never store, hold no Blocks themselves and have a numeric
/// size the user sets.
pub fn is_data_control(kind: &str) -> bool {
    controls_contract().data_controls.iter().any(|k| k == kind)
}

/// Text views (R17): their size comes from the title, so their `w` / `h` may be `"auto"` inside a control.
pub fn is_text_view(view_type: &str) -> bool {
    controls_contract().text_views.iter().any(|k| k == view_type)
}

/// A container drawn on a canvas: a UI group or a control.
pub fn is_block_container(e: &EntityRow) -> bool {
    e.type_id == TYPE_CONTAINER && e.payload.get("kind").and_then(Value::as_str).is_some_and(|k| k == "group" || is_control_kind(k))
}

/// The host kind of every composite control instance (扩展控件 P1, K4): which control it is, is its `def_ref`.
pub const COMPOSITE: &str = "composite";

/// The PDF Frame (打印 TODO §3.3, T3): a page shape with a header and a footer band that printing scales onto every
/// page. Its only children are its two bands, groups slotted `header` and `footer` (placed by the frame); its size is
/// numeric (the clients derive the height from the width and the shape, `controls/pdfframe.ts`).
pub const PDF_FRAME: &str = "pdf-frame";
pub const NOTE_WALL: &str = "sticky-note-wall";
const PDF_FRAME_BANDS: &[&str] = &["header", "footer"];

/// The layout mode a control kind implies (stored in `layout`, never chosen by the writer). A composite's layout is
/// its definition's (`composition.layout`).
fn control_layout(kind: &str) -> &'static str {
    match kind {
        "mindmap" => "tree",
        COMPOSITE => "def",
        k if is_data_control(k) => "data",
        _ => "free",
    }
}

pub(crate) fn is_wall(e: &EntityRow) -> bool {
    e.type_id == TYPE_CONTAINER && container_kind_of(e) == NOTE_WALL
}

fn wall_slot(value: &Value) -> bool {
    value.as_str().and_then(|s| s.strip_prefix('s')).is_some_and(|s| {
        (1..=5).contains(&s.len()) && (s == "0" || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit())
    })
}

fn wall_source(p: &Planner, e: &EntityRow) -> WsResult<()> {
    let source = e.payload.get("source_ref").ok_or_else(|| bad("a wall note needs a source"))?;
    let r = normalize_reference(source)?;
    if !reference_is_local(&r) || r.get("selector").is_some() || r["version"]["mode"] != "live_head" {
        return Err(bad("a wall note needs a local, live source"));
    }
    let note = p.check_ref_target(&r, Some(&[TYPE_ANNOTATION]))?.ok_or_else(|| bad("wall note source missing"))?;
    let target = note.payload.get("target").and_then(reference_entity_id);
    if note.scope != SCOPE_SHARED || note.payload.get("kind").and_then(Value::as_str) != Some("note")
        || ["vote", "like", "check"].iter().any(|k| note.payload.contains_key(*k))
        || crate::anchor::photo_range(&note.payload).is_some()
        || target.map(|id| p.ov.entity(id)).transpose()?.flatten().is_some_and(|t| t.type_id == TYPE_ANNOTATION) {
        return Err(bad("a wall only displays shared discussion roots"));
    }
    Ok(())
}

fn has_note_content(fields: &JsonMap) -> bool {
    fields.contains_key("image_ref") || fields.get("body").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty())
}

// The canvas creates the annotation before its Cell and opens the editor after the Commit.
// Check the final bindings so that placing, clearing and undoing a blank note all work.
fn check_blank_note(p: &Planner, note: &EntityRow) -> WsResult<()> {
    let mut placed = false;
    for r in p.ov.refs_to(&note.entity_id)?.into_iter().filter(|r| r.kind == "bind" && r.src_selector.is_empty()) {
        let Some(cell) = p.ov.entity(&r.src_entity_id)?.filter(EntityRow::alive) else { continue };
        if cell.type_id != TYPE_CELL || !cell.payload.get("view").is_some_and(|v| v["type"] == "note") { continue; }
        let Some(edge) = p.ov.edge(&cell.entity_id)? else { continue };
        if p.ov.entity(&edge.parent_id)?.as_ref().is_some_and(is_wall) {
            return Err(bad("a wall post needs text or a picture"));
        }
        placed = true;
    }
    if !placed { return Err(bad("a sticky note needs text or a picture")); }
    Ok(())
}

pub(crate) fn check_note_walls(p: &Planner) -> WsResult<()> {
    if p.env.replay { return Ok(()); }
    let mut parents = BTreeSet::new();
    let mut changed = BTreeSet::new();
    for (id, row) in &p.ov.entities {
        if !row.alive() { continue; }
        if row.type_id == TYPE_CELL {
            changed.insert(id.clone());
        } else if row.type_id == TYPE_ANNOTATION {
            let created = row.created_seq == p.seq();
            if !p.env.import && (created || row.key_rev("body") == p.seq() || row.key_rev("image_ref") == p.seq())
                && row.payload.get("kind").is_some_and(|v| v == "note") && !row.payload.contains_key("target") && !has_note_content(&row.payload) {
                check_blank_note(p, row)?;
            }
            if !created && ["kind", "target", "range"].iter().any(|k| row.key_rev(k) == p.seq()) {
                changed.extend(p.ov.refs_to(id)?.into_iter().filter(|r| r.kind == "bind").map(|r| r.src_entity_id));
            }
        } else if row.type_id == TYPE_CONTAINER && container_kind_of(row) == "surface" && !p.env.import {
            if let Some(r) = row.payload.get("config").and_then(|c| c.get("default_note_wall")) {
                if p.ov.base.entity(id)?.as_ref().and_then(|e| e.payload.get("config")?.get("default_note_wall")) == Some(r) { continue; }
                let target = local_id(r, "config.default_note_wall")?;
                if !p.check_ref_target(r, Some(&[TYPE_CONTAINER]))?.as_ref().is_some_and(is_wall)
                    || !crate::plan::surface_of(&p.ov, target)?.is_some_and(|s| &s.entity_id == id) {
                    return Err(bad("default_note_wall must name a sticky-note-wall on this surface"));
                }
            }
        }
    }
    for id in &changed {
        if let Some(edge) = p.ov.edge(id)? { parents.insert(edge.parent_id); }
    }
    parents.extend(p.ov.edges.values().map(|e| e.parent_id.clone()));
    for parent in parents {
        if !p.ov.entity(&parent)?.as_ref().is_some_and(is_wall) { continue; }
        let (mut slots, mut sources) = (BTreeSet::new(), BTreeSet::new());
        for edge in p.ov.children(&parent)? {
            let Some(cell) = p.ov.entity(&edge.child_id)?.filter(EntityRow::alive) else { continue };
            if cell.type_id != TYPE_CELL || cell.payload.get("view").and_then(|v| v["type"].as_str()) != Some("note") {
                return Err(WsError::sub(Code::InvalidOperation, "CHILD_NOT_ALLOWED", "a sticky-note-wall only accepts note Cells"));
            }
            if changed.contains(&edge.child_id) || p.ov.edges.contains_key(&edge.child_id) {
                wall_source(p, &cell)?;
            }
            let source = cell.payload.get("source_ref").and_then(reference_entity_id).ok_or_else(|| bad("wall note source missing"))?;
            if !sources.insert(source.to_string()) {
                return Err(WsError::sub(Code::InvalidOperation, "DUPLICATE_NOTE", "this discussion is already on the wall"));
            }
            let pl = edge.placement.ok_or_else(|| bad("a wall note needs placement"))?;
            if let Some(slot) = cell.payload.get("slot") {
                if !wall_slot(slot) || pl["x"] != "auto" || pl["y"] != "auto" || pl.get("slot_hint").is_some() {
                    return Err(bad("automatic wall notes need an s0..s99999 slot and automatic coordinates"));
                }
                if !slots.insert(slot.as_str().unwrap().to_string()) {
                    return Err(WsError::sub(Code::InvalidOperation, "SLOT_CONFLICT", "wall slot is already occupied"));
                }
            } else if !pl["x"].as_f64().is_some_and(|x| (0.0..=1.0).contains(&x))
                || !pl["y"].as_f64().is_some_and(|y| (0.0..=10000.0).contains(&y))
                || pl.get("slot_hint").is_some_and(|s| !wall_slot(s)) {
                return Err(bad("pinned wall notes need x in 0..1, y in 0..10000 and an optional s0..s99999 slot_hint"));
            }
        }
    }
    Ok(())
}

pub(crate) fn check_reading(p: &Planner) -> WsResult<()> {
    if p.env.replay || p.env.import {
        return Ok(());
    }
    for (id, e) in &p.ov.entities {
        if !e.alive() || e.type_id != TYPE_CONTAINER || container_kind_of(e) != "surface" {
            continue;
        }
        let Some(reading) = e.payload.get("config").and_then(|c| c.get("reading")) else { continue };
        let original = p.ov.base.entity(id)?;
        if original.as_ref().and_then(|old| old.payload.get("config")?.get("reading")) == Some(reading) {
            continue;
        }
        if !reading.is_object() {
            return Err(bad("config.reading must be an object"));
        }
        let target = |r: &Value, path: &str| -> WsResult<EntityRow> {
            r.get("entity_id").and_then(Value::as_str).filter(|s| is_valid_id(s))
                .ok_or_else(|| bad(format!("{path}.entity_id is required")))?;
            p.check_ref_target(r, None)?
                .ok_or_else(|| bad(format!("{path} must point to a local entity")))
        };
        let block = |r: &Value, page: &str, path: &str| -> WsResult<String> {
            let child = target(r, path)?;
            if !(child.type_id == TYPE_CELL || child.type_id == TYPE_CONTAINER && is_data_control(container_kind_of(&child)))
                || !p.ov.edge(&child.entity_id)?.is_some_and(|edge| edge.parent_id == page) {
                return Err(bad(format!("{path} must be a Cell or data control on {page}")));
            }
            Ok(child.entity_id)
        };
        if let Some(regions) = reading.get("regions") {
            let regions = regions.as_array().ok_or_else(|| bad("config.reading.regions must be an array"))?;
            let mut seen = BTreeSet::new();
            for (i, region) in regions.iter().enumerate() {
                let path = format!("config.reading.regions[{i}]");
                if region.get("layout").is_some_and(|l| !matches!(l.as_str(), Some("single" | "split" | "columns"))) {
                    return Err(bad(format!("{path}.layout must be single, split or columns")));
                }
                let items = region["items"].as_array().filter(|items| !items.is_empty()).ok_or_else(|| bad(format!("{path}.items must be a non-empty array")))?;
                for (j, item) in items.iter().enumerate() {
                    let path = format!("{path}.items[{j}]");
                    let options = item.as_object().ok_or_else(|| bad(format!("{path} must be an object")))?;
                    opt_text(options, "art", 256)?;
                    if options.get("phone").is_some_and(|v| v != "separate") {
                        return Err(bad(format!("{path}.phone must be separate")));
                    }
                    if !seen.insert(block(item, id, &path)?) {
                        return Err(bad(format!("{path} repeats a Block")));
                    }
                }
            }
        }
        if let Some(nav) = reading.get("nav") {
            let nav = nav.as_array().ok_or_else(|| bad("config.reading.nav must be an array"))?;
            for (i, item) in nav.iter().enumerate() {
                let path = format!("config.reading.nav[{i}]");
                let page = target(item, &path)?;
                let link = item.as_object().ok_or_else(|| bad(format!("{path} must be an object")))?;
                for key in ["icon", "label", "art", "id"] {
                    opt_text(link, key, 256)?;
                }
                if page.type_id != TYPE_CONTAINER || container_kind_of(&page) != "surface" {
                    return Err(bad(format!("{path} must point to a Surface")));
                }
                if let Some(r) = item.get("target") {
                    block(r, &page.entity_id, &format!("{path}.target"))?;
                }
            }
        }
        if let Some(header) = reading.get("header") {
            let header = header.as_object().ok_or_else(|| bad("config.reading.header must be an object"))?;
            opt_text(header, "title", 256)?;
            opt_text(header, "art", 256)?;
            let binding = |r: &Value, path: &str| -> WsResult<()> {
                let source = target(r, path)?;
                if source.type_id != TYPE_TABLE {
                    return Err(bad(format!("{path} must point to a table")));
                }
                let obj = r.as_object().ok_or_else(|| bad(format!("{path} must be an object")))?;
                for key in ["prefix", "suffix", "separator"] {
                    opt_text(obj, key, 128)?;
                }
                if r.get("aggregate").is_some() {
                    if r["aggregate"] != "count" || r.get("field_id").is_some() || r.get("record_id").is_some() {
                        return Err(bad(format!("{path}.aggregate must count the whole table")));
                    }
                    return Ok(());
                }
                let id = |key: &str| r[key].as_str().filter(|s| is_valid_id(s))
                    .ok_or_else(|| bad(format!("{path}.{key} is required")));
                if !p.ov.field(&source.entity_id, id("field_id")?)?.is_some_and(|f| f.alive())
                    || !p.ov.record(&source.entity_id, id("record_id")?)?.is_some_and(|row| row.alive()) {
                    return Err(bad(format!("{path} must name an existing table cell")));
                }
                Ok(())
            };
            if let Some(r) = header.get("title_field") {
                binding(r, "config.reading.header.title_field")?;
            }
            if let Some(details) = header.get("details") {
                let list = details.as_array().filter(|v| v.len() <= MAX_BINDINGS)
                    .ok_or_else(|| bad(format!("config.reading.header.details must have at most {MAX_BINDINGS} entries")))?;
                for (i, r) in list.iter().enumerate() {
                    binding(r, &format!("config.reading.header.details[{i}]"))?;
                }
            }
            for (key, r) in header {
                if key != "title_field" && r.is_object() {
                    let path = format!("config.reading.header.{key}");
                    if target(r, &path)?.type_id != TYPE_TABLE {
                        return Err(bad(format!("{path} must point to a table")));
                    }
                }
            }
        }
    }
    Ok(())
}

fn container_kind_of(e: &EntityRow) -> &str {
    e.payload.get("kind").and_then(Value::as_str).unwrap_or("")
}

/// The definition a composite instance names, when it is alive.
pub fn composite_def(ctx: &dyn ReadCtx, composite: &EntityRow) -> WsResult<Option<EntityRow>> {
    let Some(id) = composite.payload.get("def_ref").and_then(reference_entity_id) else { return Ok(None) };
    Ok(ctx.entity(id)?.filter(|d| d.alive() && d.type_id == TYPE_BLOCK_DEF))
}

/// The layout algorithm of a composite's definition (`stack` | `fixed`), when it can be read.
pub fn composite_algorithm(ctx: &dyn ReadCtx, composite: &EntityRow) -> WsResult<Option<String>> {
    Ok(composite_def(ctx, composite)?.and_then(|d| d.payload.get("composition")?.get("layout")?.get("algorithm")?.as_str().map(str::to_string)))
}

/// Is the nearest container at or above `id` (walking up through Cells) a tree control? Only there a Cell holds
/// Blocks (a mind map node's children); a composite's children are its slots' content and stay leaves.
pub fn in_tree_control(ctx: &dyn ReadCtx, id: &str) -> WsResult<bool> {
    Ok(enclosing_container(ctx, id)?.is_some_and(|c| is_control_kind(container_kind_of(&c)) && control_layout(container_kind_of(&c)) == "tree"))
}

/// A slot (R22): a Block's role name inside its control, unique among its siblings; paths like `bkg.text` resolve
/// one slot per level.
pub fn is_slot(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 32 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

/// The configuration of a control container (its `attr_def`, §6.2).
pub fn check_control_config(kind: &str, c: &JsonMap) -> WsResult<()> {
    if kind == PDF_FRAME {
        return check_pdf_frame_config(c);
    }
    if kind != "mindmap" {
        return Ok(());
    }
    for (k, v) in c {
        let ok = match k.as_str() {
            "direction" => matches!(v.as_str(), Some("right" | "left" | "both" | "down")),
            "edge" => matches!(v.as_str(), Some("curve" | "elbow" | "straight")),
            "spacing" => v.as_object().is_some_and(|o| {
                o.iter().all(|(k, v)| matches!(k.as_str(), "sibling" | "level") && finite(Some(v)).is_some_and(|n| (0.0..=2000.0).contains(&n)))
            }),
            "branch_colors" => v.as_array().is_some_and(|a| a.len() <= 64 && a.iter().all(is_color)),
            _ => return Err(bad(format!("mindmap config: unknown key {k}"))),
        };
        if !ok {
            return Err(bad(format!(
                "mindmap config.{k} is invalid (direction: right | left | both | down; edge: curve | elbow | straight; spacing: {{ sibling?, level? }} in [0, 2000]; branch_colors: up to 64 colors)"
            )));
        }
    }
    Ok(())
}

/// A PDF Frame's page shape and bands (`controls/pdfframe.ts` `pdfFrameConfig`): `page` A | Letter | 16:9 | 4:3 | custom
/// (`custom_w` / `custom_h` in mm, (0, 10000]), `orientation`, and the band heights and side margin in the frame's units.
fn check_pdf_frame_config(c: &JsonMap) -> WsResult<()> {
    for (k, v) in c {
        let n = finite(Some(v));
        let ok = match k.as_str() {
            "page" => matches!(v.as_str(), Some("A" | "Letter" | "16:9" | "4:3" | "custom")),
            "orientation" => matches!(v.as_str(), Some("portrait" | "landscape")),
            "custom_w" | "custom_h" => n.is_some_and(|n| n > 0.0 && n <= 10000.0),
            "header" | "footer" | "margin" => n.is_some_and(|n| (0.0..=20000.0).contains(&n)),
            _ => return Err(bad(format!("pdf-frame config: unknown key {k}"))),
        };
        if !ok {
            return Err(bad(format!(
                "pdf-frame config.{k} is invalid (page: A | Letter | 16:9 | 4:3 | custom; orientation: portrait | landscape; custom_w, custom_h: mm in (0, 10000]; header, footer, margin: [0, 20000])"
            )));
        }
    }
    Ok(())
}

/// The kind of the container that lays out the Blocks under `parent_id`: the parent itself when it is a container,
/// else the nearest container walking up through Blocks (nodes of a mind map sit under other nodes). `None` outside
/// the BlockTree.
pub fn enclosing_container(ctx: &dyn ReadCtx, parent_id: &str) -> WsResult<Option<EntityRow>> {
    for id in ancestors(ctx, parent_id) {
        match ctx.entity(&id?)? {
            Some(e) if e.type_id == TYPE_CONTAINER => return Ok(Some(e)),
            Some(e) if e.type_id == TYPE_CELL => {}
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// Is the Block / container under `parent_id` laid out by a control (its placement may say `"auto"`)?
pub fn laid_out_by_control(ctx: &dyn ReadCtx, parent_id: &str) -> WsResult<bool> {
    Ok(enclosing_container(ctx, parent_id)?.is_some_and(|c| c.payload.get("kind").and_then(Value::as_str).is_some_and(is_control_kind)))
}

/// Validator class: reference. `slot` of a Block or a Block container (R22): only inside a control. Inside a
/// composite every child carries one, naming a slot of the definition's `composition.slots` (judged when written;
/// later definition changes do not re-judge children, and several Blocks may fill one slot — its `accepts` / `max`
/// are the clients' business rules, Q15). Inside another control it is unique among the live siblings (those
/// staged in this Commit included).
fn check_slot(p: &Planner, e: &EntityRow) -> WsResult<()> {
    let Some(edge) = p.ov.edge(&e.entity_id)? else { return Ok(()) };
    let host = enclosing_container(&p.ov, &edge.parent_id)?;
    if host.as_ref().is_some_and(is_wall) { return Ok(()); }
    if let Some(host) = host.filter(|c| container_kind_of(c) == COMPOSITE) {
        let slot = e.payload.get("slot").and_then(Value::as_str).ok_or_else(|| bad("a Block inside a composite needs slot (a slot of its definition)"))?;
        if let Some(slots) = composite_def(&p.ov, &host)?.and_then(|d| d.payload.get("composition")?.get("slots")?.as_object().cloned()) {
            if !slots.contains_key(slot) {
                let names: Vec<&str> = slots.keys().map(String::as_str).collect();
                return Err(bad(format!("slot {slot:?} is not a slot of the composite's definition ({})", names.join(", "))));
            }
        }
        return Ok(());
    }
    // a PDF Frame's children are its bands: each names one, once
    let band = p.ov.entity(&edge.parent_id)?.is_some_and(|parent| parent.type_id == TYPE_CONTAINER && container_kind_of(&parent) == PDF_FRAME);
    let Some(slot) = e.payload.get("slot") else {
        return if band { Err(bad("a band of a PDF Frame needs slot (header or footer)")) } else { Ok(()) };
    };
    let slot = slot.as_str().filter(|s| is_slot(s)).ok_or_else(|| bad("slot must match ^[a-z0-9][a-z0-9_-]{0,31}$"))?;
    if !laid_out_by_control(&p.ov, &edge.parent_id)? {
        return Err(bad("slot is only valid on a Block inside a control"));
    }
    if band && !PDF_FRAME_BANDS.contains(&slot) {
        return Err(bad(format!("slot {slot:?} is not a band of a PDF Frame (header, footer)")));
    }
    for sibling in p.ov.children(&edge.parent_id)? {
        if sibling.child_id == e.entity_id {
            continue;
        }
        if let Some(s) = p.ov.entity(&sibling.child_id)?.filter(|s| s.alive()) {
            if s.payload.get("slot").and_then(Value::as_str) == Some(slot) {
                return Err(WsError::sub(Code::InvalidOperation, "SLOT_CONFLICT", format!("slot {slot:?} is already used by {}", s.entity_id)));
            }
        }
    }
    Ok(())
}

/// Re-judge what depends on where a Block sits (after `tree.move`): its slot (reference class).
pub fn check_position(p: &Planner, e: &EntityRow) -> WsResult<()> {
    if (e.type_id == TYPE_CELL || is_block_container(e)) && !p.env.import {
        check_slot(p, e)?;
    }
    Ok(())
}

// ---- AssetRef ----

/// Pictures a poster may be: what every browser draws, never active content.
const POSTER_MEDIA_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif"];

pub(crate) fn is_note_image(asset: &EntityRow) -> bool {
    asset.payload.get("media_type").and_then(Value::as_str).is_some_and(|s| POSTER_MEDIA_TYPES.contains(&s))
}
pub fn is_image(asset: &EntityRow) -> bool {
    asset.type_id == TYPE_ASSET && asset.payload.get("media_type").and_then(Value::as_str).is_some_and(|s| s.starts_with("image/"))
}
/// Keys describing the content of `object_id`: they go when the content is replaced without new ones.
pub const ASSET_CONTENT_KEYS: &[&str] = &["image", "poster", "duration_ms", "page_count"];

/// Validator class: primitive (AssetRef shape, media type and size from the verified content); reference for the uploaded
/// object and its poster (a picture of the content: a video frame, a PDF's first page, an album cover).
fn validate_asset(p: &mut Planner, e: &mut EntityRow) -> WsResult<()> {
    check_keys(&e.payload, &["object_id", "media_type", "size", "file_name", "image", "poster", "duration_ms", "page_count", "source", "data_version"], "asset")?;
    if let Some(s) = e.payload.get("source") {
        check_source(s)?;
    }
    let object_id = e.payload.get("object_id").and_then(Value::as_str).ok_or_else(|| bad("asset needs object_id"))?.to_string();
    if object_id.starts_with("cyfoot:") || !crate::canonical::is_obj_id(&object_id) {
        return Err(bad("asset object_id must be a type:hex object id"));
    }
    let Some(info) = p.ov.asset(&object_id)? else {
        if p.env.import && e.payload.get("media_type").is_some_and(Value::is_string) && e.payload.get("size").is_some_and(Value::is_u64) {
            return Ok(()); // a package may list an asset as not included; it reads back as `missing`
        }
        return Err(WsError::new(Code::DependencyUnavailable, format!("asset {object_id} has not been uploaded")));
    };
    // media type and size come from the verified content, never from the client
    e.payload.insert("media_type".into(), json!(info.media_type));
    e.payload.insert("size".into(), json!(info.size));
    p.ov.assets.insert(object_id, info);
    opt_text(&e.payload, "file_name", 255)?;
    if let Some(img) = e.payload.get("image") {
        let dim = |k: &str| img.get(k).and_then(Value::as_u64).is_some_and(|n| n > 0 && n <= 1 << 20);
        if img.as_object().map_or(0, |o| o.len()) != 2 || !dim("width") || !dim("height") {
            return Err(bad("image must be { width, height }"));
        }
    }
    if let Some(poster) = e.payload.get("poster") {
        let poster = poster.as_str().filter(|id| crate::canonical::is_obj_id(id)).ok_or_else(|| bad("asset poster must be a type:hex object id"))?.to_string();
        match p.ov.asset(&poster)? {
            Some(info) if POSTER_MEDIA_TYPES.contains(&info.media_type.as_str()) => {
                p.ov.assets.insert(poster, info);
            }
            Some(info) => return Err(bad(format!("asset poster must be a PNG, JPEG, WebP or GIF picture, not {}", info.media_type))),
            None if p.env.import => {}
            None => return Err(WsError::new(Code::DependencyUnavailable, format!("poster {poster} has not been uploaded"))),
        }
    }
    for (key, max) in [("duration_ms", 1u64 << 40), ("page_count", 1 << 20)] {
        if e.payload.get(key).is_some_and(|v| !v.as_u64().is_some_and(|n| n > 0 && n <= max)) {
            return Err(bad(format!("asset {key} must be a positive integer")));
        }
    }
    Ok(())
}

/// Pictures a Workspace's cover may be: what the asset route serves as themselves (an SVG it serves as bytes: never).
pub const COVER_MEDIA_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp", "image/avif", "image/bmp"];
/// A cover is at most 8 MiB: the home page downloads each one whole.
pub const COVER_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Validator class: primitive; reference for the uploaded picture. The Workspace's cover (UI 框架 PRD §9.2, Q37) is
/// `config.cover` on the root, a setting like the others (`manage` writes it): `{ object_id, media_type, size }` of an
/// uploaded PNG, JPEG, GIF, WebP, AVIF or BMP picture of at most 8 MiB, the media type and size from the verified
/// content. Judged when it changes; a package may name one it did not bring (it reads back as no cover).
fn root_cover(p: &mut Planner, e: &mut EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    let cover = |m: &JsonMap| m.get("config").and_then(|c| c.get("cover")).cloned();
    let Some(c) = cover(&e.payload) else { return Ok(()) };
    if !p.env.import && before.is_some_and(|b| cover(&b.payload).as_ref() == Some(&c)) {
        return Ok(());
    }
    let o = c.as_object().filter(|o| o.keys().all(|k| matches!(k.as_str(), "object_id" | "media_type" | "size"))).ok_or_else(|| bad("config.cover must be { object_id }"))?;
    let object_id = o.get("object_id").and_then(Value::as_str).filter(|id| !id.starts_with("cyfoot:") && crate::canonical::is_obj_id(id)).ok_or_else(|| bad("config.cover.object_id must be a type:hex object id"))?.to_string();
    let Some(info) = p.ov.asset(&object_id)? else {
        if p.env.import && o.get("media_type").is_some_and(Value::is_string) && o.get("size").is_some_and(Value::is_u64) {
            return Ok(());
        }
        return Err(WsError::new(Code::DependencyUnavailable, format!("cover {object_id} has not been uploaded")));
    };
    if !COVER_MEDIA_TYPES.contains(&info.media_type.as_str()) {
        return Err(bad(format!("the cover must be a PNG, JPEG, GIF, WebP, AVIF or BMP picture, not {}", info.media_type)));
    }
    if info.size > COVER_MAX_BYTES {
        return Err(WsError::limit(format!("the cover is limited to {COVER_MAX_BYTES} bytes")));
    }
    let value = json!({ "object_id": object_id, "media_type": info.media_type, "size": info.size });
    p.ov.assets.insert(object_id, info);
    e.payload.get_mut("config").and_then(Value::as_object_mut).expect("config is an object").insert("cover".into(), value);
    Ok(())
}

// ---- resource directory (内核架构改进 D01, D25) ----

const DIR_KEYS: &[&str] = &["members", "meta", "source", "mount", "mount_uploads", "links"];
pub const MAX_DIR_MEMBERS: usize = 10_000;
pub const MAX_DIR_META_BYTES: usize = 64 * 1024;
const MAX_ADDED_BY_BYTES: usize = 512;

/// Who added a member (目录控件 C1): the service records the writer; undo, import and replay keep what was recorded.
pub fn member_added_by(m: &Value) -> Option<&str> {
    m.get("added_by").and_then(Value::as_str)
}

fn check_added_by(name: &str, o: &Map<String, Value>, member: &mut Value) -> WsResult<()> {
    if let Some(v) = o.get("added_by") {
        let by = v.as_str().filter(|s| !s.is_empty() && s.len() <= MAX_ADDED_BY_BYTES && !s.chars().any(char::is_control)).ok_or_else(|| bad(format!("member {name}: added_by must be an identity")))?;
        member["added_by"] = json!(by);
    }
    Ok(())
}

/// The folder a mounted directory is (目录控件 §3.5): `cyfs:///home/<owner>/…`; the owner and that it is a folder are
/// checked when the service reads it.
pub fn mount_path(mount: &str) -> WsResult<String> {
    let path = mount.strip_prefix("cyfs://").filter(|p| p.starts_with('/')).ok_or_else(|| bad("mount must be a folder of the owner's Files: cyfs:///home/<owner>/…"))?;
    let path = path.strip_suffix('/').unwrap_or(path);
    zone_path_segments(path).map_err(|_| bad("mount must be a folder of the owner's Files: cyfs:///home/<owner>/…, without . or .. segments"))?;
    Ok(path.to_string())
}

pub fn dir_mount(e: &EntityRow) -> Option<&str> {
    e.payload.get("mount").and_then(Value::as_str)
}

/// `mount` is the owner's to set or clear, on a directory without members and without a Source; `mount_uploads` is the
/// service's (a client's value is ignored) and goes with the mount.
fn check_dir_mount(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    let trusted = p.env.internal || p.env.import || p.env.replay;
    if !trusted {
        match before.and_then(|b| b.payload.get("mount_uploads")) {
            Some(v) => e.payload.insert("mount_uploads".into(), v.clone()),
            None => e.payload.remove("mount_uploads"),
        };
    }
    let mount = e.payload.get("mount").cloned();
    if mount.as_ref() != before.and_then(|b| b.payload.get("mount")) {
        if !trusted && !p.access.is_owner() {
            return Err(WsError::denied(format!("only the workspace owner mounts {} on a folder", e.entity_id)));
        }
        if before.is_some() {
            e.payload.remove("links");
            e.payload.remove("mount_uploads");
        }
    }
    let Some(mount) = mount else {
        if e.payload.contains_key("mount_uploads") {
            return Err(bad("mount_uploads belongs to a mounted directory"));
        }
        return Ok(());
    };
    mount_path(mount.as_str().ok_or_else(|| bad("mount must be a string"))?)?;
    if e.payload.contains_key("source") {
        return Err(bad("a directory with a Source cannot be mounted"));
    }
    if e.payload.get("members").and_then(Value::as_object).is_some_and(|m| !m.is_empty()) {
        return Err(WsError::sub(Code::InvalidOperation, "DIR_NOT_EMPTY", format!("{} has members: only an empty directory is mounted", e.entity_id)));
    }
    if let Some(u) = e.payload.get("mount_uploads") {
        let o = u.as_object().filter(|o| o.len() <= MAX_DIR_MEMBERS).ok_or_else(|| bad("mount_uploads must be an object of name → identity"))?;
        for (name, by) in o {
            check_member_name(name)?;
            if !by.as_str().is_some_and(|s| !s.is_empty() && s.len() <= MAX_ADDED_BY_BYTES) {
                return Err(bad(format!("mount_uploads.{name} must be an identity")));
            }
        }
    }
    Ok(())
}

/// A member name: a relative path of at most 255 bytes whose `/`-separated segments are non-empty and neither `.`
/// nor `..` (no leading, trailing or doubled `/`, no NUL). A name with `/` encodes a member of a sub-folder of the
/// flat member map (扩展控件 P1, Q23); a `folder` member names a sub-folder of its own, empty or not (UI 框架 PRD Q25).
pub fn check_member_name(name: &str) -> WsResult<()> {
    if name.is_empty() || name.len() > 255 || name.contains('\0') || name.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err(bad(format!("invalid directory member name {name:?}")));
    }
    Ok(())
}

/// Does the directory `from` reach `target` through child directory members (depth-limited)?
fn dir_reaches(ctx: &dyn ReadCtx, from: &str, target: &str, depth: usize) -> WsResult<bool> {
    if depth > 64 {
        return Ok(true);
    }
    let Some(e) = ctx.entity(from)? else { return Ok(false) };
    for (_, m) in e.payload.get("members").and_then(Value::as_object).into_iter().flatten() {
        if m["kind"] == json!("dir") {
            let child = m["entity_id"].as_str().unwrap_or("");
            if child == target || dir_reaches(ctx, child, target, depth + 1)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Validator class: primitive (the member map's shape, names and limits; a name is a file, a child directory or a
/// folder, never also a folder of other names); reference (file members name uploaded objects — media type and size
/// come from the content; child directories are alive directories that do not contain this one).
pub fn validate_dir(p: &mut Planner, e: &mut EntityRow) -> WsResult<()> {
    check_keys(&e.payload, DIR_KEYS, "dir")?;
    if let Some(s) = e.payload.get("source") {
        check_source(s)?;
    }
    let members = e.payload.get("members").cloned().unwrap_or_else(|| json!({}));
    let m = members.as_object().ok_or_else(|| bad("dir.members must be an object of name → member"))?;
    if m.len() > MAX_DIR_MEMBERS {
        return Err(WsError::limit(format!("a directory holds at most {MAX_DIR_MEMBERS} members; use child directories")));
    }
    let mut out = Map::new();
    for (name, v) in m {
        check_member_name(name)?;
        let o = v.as_object().ok_or_else(|| bad(format!("member {name} must be an object")))?;
        match o.get("kind").and_then(Value::as_str) {
            Some("file") => {
                if o.keys().any(|k| !matches!(k.as_str(), "kind" | "object_id" | "media_type" | "size" | "added_by" | "added_at")) {
                    return Err(bad(format!("member {name}: unknown key")));
                }
                let object_id = o.get("object_id").and_then(Value::as_str).filter(|s| !s.starts_with("cyfoot:") && crate::canonical::is_obj_id(s)).ok_or_else(|| bad(format!("member {name} needs a file object_id")))?.to_string();
                let mut member = json!({ "kind": "file", "object_id": object_id });
                check_added_by(name, o, &mut member)?;
                if let Some(at) = o.get("added_at") {
                    if at.as_str().and_then(crate::value::parse_datetime_ms).is_none() {
                        return Err(bad("added_at must be a timestamp"));
                    }
                    member["added_at"] = at.clone();
                }
                match p.ov.asset(&object_id)? {
                    Some(info) => {
                        member["media_type"] = json!(info.media_type);
                        member["size"] = json!(info.size);
                        p.ov.assets.insert(object_id, info);
                    }
                    None if p.env.import && o.get("size").is_some_and(Value::is_u64) => {
                        member["size"] = o["size"].clone();
                        if let Some(t) = o.get("media_type") {
                            member["media_type"] = t.clone();
                        }
                    }
                    None => return Err(WsError::new(Code::DependencyUnavailable, format!("member {name}: {object_id} has not been uploaded"))),
                }
                out.insert(name.clone(), member);
            }
            Some("dir") => {
                if o.keys().any(|k| !matches!(k.as_str(), "kind" | "entity_id")) {
                    return Err(bad(format!("member {name}: unknown key")));
                }
                let child = o.get("entity_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad(format!("member {name} needs a directory entity_id")))?;
                if child == e.entity_id {
                    return Err(WsError::sub(Code::InvalidOperation, "TREE_CYCLE", "a directory cannot contain itself"));
                }
                match p.ov.entity(child)? {
                    Some(c) if c.alive() && c.type_id == TYPE_DIR => {
                        if crate::access::direct_grants_only(&c) {
                            return Err(bad("a private directory cannot be nested in another directory"));
                        }
                        if dir_reaches(&p.ov, child, &e.entity_id, 0)? {
                            return Err(WsError::sub(Code::InvalidOperation, "TREE_CYCLE", format!("{child} already contains {}", e.entity_id)));
                        }
                    }
                    Some(c) if c.alive() => return Err(bad(format!("member {name}: {child} is not a directory"))),
                    None if p.env.import => {}
                    _ => return Err(WsError::new(Code::ReferenceBroken, format!("member {name}: directory {child} does not exist"))),
                }
                out.insert(name.clone(), json!({ "kind": "dir", "entity_id": child }));
            }
            Some("folder") => {
                if o.keys().any(|k| !matches!(k.as_str(), "kind" | "added_by")) {
                    return Err(bad(format!("member {name}: unknown key")));
                }
                let mut member = json!({ "kind": "folder" });
                check_added_by(name, o, &mut member)?;
                out.insert(name.clone(), member);
            }
            _ => return Err(bad(format!("member {name}: kind must be file, dir or folder"))),
        }
    }
    for name in out.keys() {
        let mut at = 0;
        while let Some(i) = name[at..].find('/') {
            let folder = &name[..at + i];
            if out.get(folder).is_some_and(|m| m["kind"] != json!("folder")) {
                return Err(bad(format!("member {folder} is not a folder: {name} cannot be inside it")));
            }
            at += i + 1;
        }
    }
    if let Some(links) = e.payload.get("links") {
        let links = links.as_object().filter(|l| l.len() <= MAX_DIR_MEMBERS).ok_or_else(|| bad("dir.links must be a member map"))?;
        for (name, link) in links {
            check_member_name(name)?;
            if dir_mount(e).is_none() && !out.get(name).is_some_and(|m| m["kind"] == "file") {
                return Err(bad(format!("missing file {name}")));
            }
            validate_photo_link(link)?;
        }
    }
    e.payload.insert("members".into(), Value::Object(out));
    if let Some(meta) = e.payload.get("meta") {
        if !meta.is_object() || canonical_len(meta) > MAX_DIR_META_BYTES {
            return Err(bad("dir.meta must be a small object"));
        }
    }
    Ok(())
}

pub fn validate_photo_link(link: &Value) -> WsResult<()> {
    for (k, v) in link.as_object().ok_or_else(|| bad("file link must be an object"))? {
        let valid = match k.as_str() {
            "date" => v.as_str().and_then(crate::value::parse_date).is_some(),
            "shift_s" => v.as_i64().is_some_and(|s| s.unsigned_abs() <= 3155760000),
            "geo" => v.as_object().is_some_and(|o| o.len() == 2)
                && v["lat"].as_f64().is_some_and(|n| n.abs() <= 90.)
                && v["lon"].as_f64().is_some_and(|n| n.abs() <= 180.),
            "place" | "item" => v.as_object().is_some_and(|o| o.len() == 2)
                && v["entity_id"].as_str().is_some_and(is_valid_id)
                && v["selector"].as_object().is_some_and(|o| o.len() == 2)
                && v["selector"]["kind"] == "table_record"
                && v["selector"]["record_id"].as_str().is_some_and(is_valid_id),
            _ => false,
        };
        if !valid {
            return Err(bad(format!("invalid photo link field {k}")));
        }
    }
    Ok(())
}

/// Reference edges of a directory's members: files as `asset` (fixed, strong), child directories as `member`.
fn dir_refs(e: &EntityRow, out: &mut BTreeSet<RefEdge>) {
    for (name, m) in e.payload.get("members").and_then(Value::as_object).into_iter().flatten() {
        let s = selector_string(&json!({ "kind": "folder_member", "name": name }));
        match m["kind"].as_str() {
            Some("file") => {
                if let Some(oid) = m["object_id"].as_str() {
                    let mut edge = RefEdge::local(&e.entity_id, &s, "asset", "");
                    edge.dst_object_id = oid.to_string();
                    out.insert(edge);
                }
            }
            Some("dir") => {
                if let Some(id) = m["entity_id"].as_str() {
                    out.insert(RefEdge::local(&e.entity_id, &s, "member", id));
                }
            }
            _ => {}
        }
    }
}

/// A DirObject (`cydir`) as a directory payload. `dirs` maps a child `cydir:` id to the entity holding it
/// (children are imported before their parents); an empty child DirObject not in `dirs` is a `folder` member.
/// Inline `{ obj_type, body }` members are hashed to their id.
pub fn dir_payload_from_dir_object(v: &Value, dirs: &BTreeMap<String, String>) -> WsResult<JsonMap> {
    let body = v.get("body").and_then(Value::as_object).ok_or_else(|| bad("DirObject needs a body"))?;
    let (empty, _) = crate::canonical::dir_object(&[])?;
    let mut members = Map::new();
    for (name, item) in body {
        check_member_name(name)?;
        let (id, size) = match item {
            Value::String(id) => (id.clone(), None),
            Value::Object(o) => {
                let t = o.get("obj_type").and_then(Value::as_str).ok_or_else(|| bad("DirObject member needs obj_type"))?;
                let b = o.get("body").ok_or_else(|| bad("DirObject member needs body"))?;
                let (id, _) = crate::canonical::named_object(t, b)?;
                (id, b.get("size").and_then(Value::as_u64))
            }
            _ => return Err(bad("DirObject member must be an object id or an inline object")),
        };
        if id.starts_with("cyfile:") {
            let mut m = json!({ "kind": "file", "object_id": id });
            if let Some(s) = size {
                m["size"] = json!(s);
            }
            members.insert(name.clone(), m);
        } else if id.starts_with("cydir:") {
            match dirs.get(&id) {
                Some(child) => members.insert(name.clone(), json!({ "kind": "dir", "entity_id": child })),
                None if id == empty => members.insert(name.clone(), json!({ "kind": "folder" })),
                None => return Err(WsError::new(Code::DependencyUnavailable, format!("child directory {id} of {name} is not imported"))),
            };
        } else {
            return Err(bad(format!("DirObject member {name} is neither a file nor a directory")));
        }
    }
    let mut payload = Map::new();
    payload.insert("members".into(), Value::Object(members));
    if let Some(meta) = v.get("meta").filter(|m| m.is_object()) {
        payload.insert("meta".into(), meta.clone());
    }
    Ok(payload)
}

// ---- Annotation ----

fn check_note_ref(p: &Planner, v: &Value, old: Option<&Value>) -> WsResult<()> {
    let table = v.get("entity_id").and_then(Value::as_str).filter(|id| is_valid_id(id)).ok_or_else(|| bad("note ref needs a table"))?;
    let record = crate::value::normalize_record_reference(table, v).map_err(bad)?;
    if old != Some(v) && !p.env.import {
        p.check_ref_target(v, Some(&[TYPE_TABLE]))?;
        if !p.ov.record(table, &record)?.is_some_and(|r| r.alive()) {
            return Err(WsError::new(Code::ReferenceBroken, "note record not found"));
        }
    }
    Ok(())
}

fn local_id<'a>(r: &'a Value, field: &str) -> WsResult<&'a str> {
    r.get("entity_id").and_then(Value::as_str)
        .filter(|id| is_valid_id(id) && r.as_object().is_some_and(|o| o.len() == 1))
        .ok_or_else(|| bad(format!("{field} must be a local {{ entity_id }}")))
}

fn check_note_fields(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    let fields = &e.payload;
    let old = |k: &str| before.and_then(|b| b.payload.get(k));
    if before.is_some() && ["like", "check", "notify_all", "reaction_order"].iter().any(|k| fields.get(*k) != old(k)) {
        return Err(bad("note reactions and notify_all can only be set on creation"));
    }
    if before.is_none() && fields.contains_key("reaction_order") {
        return Err(bad("reaction_order is set by the backend"));
    }
    if !["image_ref", "checklist", "like", "check", "notify_all"].iter().any(|k| fields.contains_key(*k)) {
        return Ok(());
    }
    if fields.get("kind").and_then(Value::as_str) != Some("note") {
        return Err(bad("discussion fields require a note"));
    }
    if fields.get("notify_all") == Some(&Value::Bool(true)) && !has_note_content(fields) {
        return Err(bad("notify_all requires text or a picture"));
    }
    if fields.get("notify_all").is_some_and(|v| !v.is_boolean()) {
        return Err(bad("notify_all must be a boolean"));
    }
    if let Some(image) = fields.get("image_ref").filter(|v| Some(*v) != old("image_ref")) {
        local_id(image, "image_ref")?;
        let asset = p.check_ref_target(image, Some(&[TYPE_ASSET]))?.ok_or_else(|| bad("image_ref needs an asset"))?;
        if !is_note_image(&asset) || asset.scope != SCOPE_SHARED {
            return Err(bad("image_ref must point to a PNG, JPEG, WebP or GIF image"));
        }
    }
    if let Some(list) = fields.get("checklist") {
        let items = list.as_array().filter(|a| (1..=50).contains(&a.len())).ok_or_else(|| bad("checklist needs 1 to 50 items"))?;
        let mut ids = BTreeSet::new();
        for item in items {
            let o = item.as_object().ok_or_else(|| bad("a checklist item must be an object"))?;
            check_keys(o, &["id", "text"], "checklist item")?;
            opt_text(o, "text", 200)?;
            if !item["id"].as_str().is_some_and(|id| is_valid_id(id) && ids.insert(id)) || item["text"].as_str().unwrap_or("").trim().is_empty() {
                return Err(bad("checklist items require unique ids and non-empty text"));
            }
        }
    }
    let (like, check) = (fields.get("like"), fields.get("check"));
    if like.is_none() && check.is_none() { return Ok(()); }
    if like.is_some() && check.is_some() || like.is_some_and(|v| !v.is_boolean())
        || fields.get("body").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty())
        || ["range", "vote", "poll", "resolution", "image_ref", "checklist", "notify_all"].iter().any(|k| fields.contains_key(*k)) {
        return Err(bad("a reaction is a standalone like or check"));
    }
    if before.is_some() {
        if old("target") != fields.get("target") { return Err(bad("reaction target cannot change")); }
        return Ok(());
    }
    let target = fields.get("target").ok_or_else(|| bad("reaction needs a target"))?;
    let id = local_id(target, "reaction target")?;
    let parent = p.check_ref_target(target, Some(&[TYPE_ANNOTATION]))?.ok_or_else(|| bad("reaction needs a note"))?;
    if parent.payload.get("kind").and_then(Value::as_str) != Some("note")
        || ["vote", "like", "check"].iter().any(|k| parent.payload.contains_key(*k))
        || crate::anchor::photo_range(&parent.payload).is_some()
        || parent.scope != SCOPE_SHARED || e.scope != SCOPE_SHARED
        || p.ov.edge(id)?.map(|e| e.parent_id) != p.ov.edge(&e.entity_id)?.map(|e| e.parent_id) {
        return Err(bad("reaction must share the note's folder and scope"));
    }
    p.require(id, Cap::Comment)?;
    if let Some(item) = check {
        let o = item.as_object().ok_or_else(|| bad("check must be an object"))?;
        check_keys(o, &["id", "checked"], "check")?;
        if !item["checked"].is_boolean() || !parent.payload.get("checklist").and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|v| v["id"] == item["id"] && item["id"].is_string())) {
            return Err(bad("check needs a checklist item id and a boolean checked"));
        }
    }
    let mut order = p.seq();
    for edge in p.ov.base.refs_to(id)?.into_iter().filter(|r| r.kind == "anchor") {
        if let Some(prior) = p.ov.base.entity(&edge.src_entity_id)?.and_then(|r| r.payload.get("reaction_order")?.as_u64()) {
            order = order.max(prior.saturating_add(1));
        }
    }
    e.payload.insert("reaction_order".into(), json!(order));
    Ok(())
}

fn check_discussion(p: &Planner, e: &EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    let old = |key: &str| before.and_then(|b| b.payload.get(key));
    if let Some(r) = e.payload.get("resolution") {
        let obj = r.as_object().ok_or_else(|| bad("resolution must be an object"))?;
        check_keys(obj, &["text", "ref"], "resolution")?;
        opt_text(obj, "text", 500)?;
        if let Some(v) = obj.get("ref") {
            check_note_ref(p, v, old("resolution").and_then(|r| r.get("ref")))?;
        } else if r["text"].as_str().unwrap_or("").trim().is_empty() {
            return Err(bad("resolution requires text or ref"));
        }
    }
    if let Some(poll) = e.payload.get("poll") {
        let obj = poll.as_object().ok_or_else(|| bad("poll must be an object"))?;
        check_keys(obj, &["options", "multiple", "closed"], "poll")?;
        if ["multiple", "closed"].iter().any(|k| obj.get(*k).is_some_and(|v| !v.is_boolean())) {
            return Err(bad("multiple and closed must be booleans"));
        }
        let options = poll["options"].as_array().filter(|v| (2..=10).contains(&v.len())).ok_or_else(|| bad("poll needs 2 to 10 options"))?;
        let mut seen = BTreeSet::new();
        for o in options {
            let item = o.as_object().ok_or_else(|| bad("poll option must be an object"))?;
            check_keys(item, &["id", "text", "ref"], "poll option")?;
            if !o["id"].as_str().is_some_and(|id| is_valid_id(id) && seen.insert(id)) {
                return Err(bad("poll option ids must be valid and unique"));
            }
            opt_text(item, "text", 100)?;
            if o["text"].as_str().unwrap_or("").trim().is_empty() {
                return Err(bad("poll option requires text"));
            }
            if let Some(v) = item.get("ref") {
                let prior = old("poll").and_then(|p| p["options"].as_array())
                    .and_then(|opts| opts.iter().find(|x| x["id"] == o["id"])).and_then(|x| x.get("ref"));
                check_note_ref(p, v, prior)?;
            }
        }
    }
    if before.is_some() {
        if old("vote") != e.payload.get("vote") || (old("vote").is_some() && old("target") != e.payload.get("target")) {
            return Err(bad("a vote and its target are immutable"));
        }
    } else if let Some(vote) = e.payload.get("vote") {
        let ids = vote.as_array().ok_or_else(|| bad("vote must be a list"))?;
        let target = e.payload.get("target").filter(|t| t.get("selector").is_none()).and_then(|t| t["entity_id"].as_str())
            .ok_or_else(|| bad("vote needs a poll target"))?;
        let parent = p.check_ref_target(&json!({"entity_id":target}), Some(&[TYPE_ANNOTATION]))?.ok_or_else(|| bad("poll missing"))?;
        let poll = parent.payload.get("poll").ok_or_else(|| bad("vote needs a poll"))?;
        if poll["closed"] == true || (poll["multiple"] != true && ids.len() > 1) {
            return Err(bad("poll closed or too many choices"));
        }
        let mut seen = BTreeSet::new();
        for id in ids {
            if !id.as_str().is_some_and(|s| seen.insert(s)) || !poll["options"].as_array().is_some_and(|opts| opts.iter().any(|o| o["id"] == *id)) {
                return Err(bad("invalid or duplicate vote choice"));
            }
        }
    }
    Ok(())
}

const ANCHOR_KEYS: &[&str] = &["target", "range", "context"];

/// Validator class: schema (kind, body, style, author rules); reference for the target and its anchor.
/// Anchor keys (`target`, `range`, `context`) are checked by `anchor`; changing them later
/// re-anchors the annotation, which only its author may do.
fn validate_annotation(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>, changed: Option<&[String]>) -> WsResult<()> {
    // replay keeps what a newer backend accepted
    let strict = !p.env.import;
    if strict {
        check_keys(&e.payload, &["target", "range", "context", "kind", "body", "style", "author", "author_name", "resolution", "poll", "vote", "image_ref", "checklist", "like", "check", "notify_all", "reaction_order"], "annotation")?;
        if before.is_some() && changed.is_some_and(|keys| keys.iter().any(|k| k == "vote")) {
            return Err(bad("vote can only be set on creation"));
        }
        check_note_fields(p, e, before)?;
        check_discussion(p, e, before)?;
    }
    let anchor_changed = match before {
        None => true,
        Some(b) => {
            if e.payload.get("author") != b.payload.get("author") {
                return Err(WsError::invalid_op("annotation author cannot be changed"));
            }
            let changed = changed.unwrap_or(&[]);
            let has = |k: &str| changed.iter().any(|c| c == k);
            if !ANCHOR_KEYS.iter().any(|k| has(k)) {
                false
            } else {
                if !p.env.internal && annotation_author(b) != Some(p.env.principal.as_str()) {
                    return Err(WsError::denied("only the author can re-anchor an annotation"));
                }
                // a range or quote of the old target means nothing on a new one
                if e.payload.get("target") != b.payload.get("target") {
                    if let Some(k) = ["range", "context"].into_iter().find(|k| b.payload.contains_key(*k) && !has(k)) {
                        return Err(WsError::invalid_op(format!("re-anchoring to another target must restate {k} (null clears it)")));
                    }
                }
                true
            }
        }
    };
    if anchor_changed {
        for k in ["target", "range", "context"] {
            if e.payload.get(k).is_some_and(Value::is_null) {
                e.payload.remove(k);
            }
        }
        if e.payload.contains_key("target") {
            if let Some(id) = e.payload.get("target").and_then(|t| t.get("entity_id")).and_then(Value::as_str) {
                p.check_ref_target(&json!({ "entity_id": id }), None)?;
            }
            crate::anchor::check(&p.ov, &mut e.payload, strict)?;
        } else if strict && (e.payload.contains_key("range") || e.payload.contains_key("context")) {
            // a free note (phase two §4.2) has nothing to range over or quote
            return Err(bad("range and context need a target"));
        }
    }
    if before.is_none() {
        e.payload.insert("author".into(), json!(p.env.principal));
    }
    match e.payload.get("kind").and_then(Value::as_str) {
        Some("note") | Some("highlight") => {}
        _ if !strict => {}
        _ => return Err(bad("annotation kind must be note or highlight")),
    }
    opt_text(&e.payload, "body", 4000)?;
    if e.payload.get("style").is_some_and(|s| !s.is_object()) {
        return Err(bad("style must be an object"));
    }
    Ok(())
}

// ---- Wish (phase two §7.1) ----

const WISH_KEYS: &[&str] = &["title", "prompt", "knowledge", "refinements", "analysis", "inputs", "executor", "output", "output_mode", "executor_config", "program", "last_run", "history"];
pub const MAX_PROMPT_CHARS: usize = 20_000;

/// Validator class: schema (selector and version shape); reference for the input target and its `table_view` cell.
/// One input reference of a wish or of a dependency record:
/// `{ entity_id, selector?, version: { mode: follow | fixed, rev? }, label?, name?, appended_by? }`.
/// A wish input (`wish`) selects *what* is read — the whole entity, a saved table view
/// (`table_view { cell_id }`) or a table query (`table_query { filter?, sorts?, fields? }`); a
/// dependency record lists the version cells that were read.
fn check_input(p: &Planner, v: &Value, require_target: bool, wish: bool) -> WsResult<Value> {
    let o = v.as_object().ok_or_else(|| bad("input must be an object"))?;
    for k in o.keys() {
        if !matches!(k.as_str(), "entity_id" | "selector" | "version" | "label" | "name" | "appended_by") {
            return Err(bad(format!("input: unknown key {k}")));
        }
    }
    let id = o.get("entity_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad("input.entity_id required"))?;
    let mut out = Map::new();
    out.insert("entity_id".into(), json!(id));
    if let Some(sel) = o.get("selector").filter(|s| !s.is_null()) {
        if !sel.is_object() || sel.get("kind").and_then(Value::as_str).is_none() || canonical_len(sel) > 4096 {
            return Err(bad("input.selector must be an object with kind"));
        }
        if wish {
            match sel["kind"].as_str().unwrap_or("") {
                "entity" => {}
                "table_view" => {
                    let cell = sel.get("cell_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad("table_view selector needs cell_id"))?;
                    if require_target {
                        match p.ov.entity(cell)?.filter(|c| c.alive()) {
                            // a package stages the Surfaces after the data tree: the view comes later
                            // (a view that never comes is reported by freshness as `view_missing`)
                            None if p.env.import => {}
                            None => return Err(WsError::invalid_op(format!("view {cell} does not exist"))),
                            Some(c) => {
                                let bound = c.payload.get("source_ref").and_then(reference_entity_id);
                                if c.type_id != TYPE_CELL || c.payload.get("view").and_then(|v| v["type"].as_str()) != Some("table") || bound != Some(id) {
                                    return Err(WsError::invalid_op(format!("{cell} is not a table view of {id}")));
                                }
                            }
                        }
                    }
                }
                "table_query" => {
                    let so = sel.as_object().unwrap();
                    if so.keys().any(|k| !matches!(k.as_str(), "kind" | "filter" | "sorts" | "fields" | "surface_id" | "params")) {
                        return Err(bad("table_query selector: unknown key"));
                    }
                    if so.get("sorts").is_some_and(|x| !x.is_array()) || so.get("fields").is_some_and(|x| !x.as_array().is_some_and(|a| a.iter().all(Value::is_string))) {
                        return Err(bad("table_query: sorts / fields must be arrays"));
                    }
                }
                k => return Err(bad(format!("a wish input selects entity, table_view or table_query, not {k}"))),
            }
        }
        out.insert("selector".into(), sel.clone());
    }
    let version = match o.get("version") {
        None => json!({ "mode": "follow" }),
        Some(ver) => {
            let mode = ver.get("mode").and_then(Value::as_str).unwrap_or("");
            let keys_ok = ver.as_object().is_some_and(|m| m.keys().all(|k| matches!(k.as_str(), "mode" | "rev" | "hash" | "object_id")));
            if !keys_ok || !matches!(mode, "follow" | "fixed") {
                return Err(bad("input.version must be { mode: follow | fixed, rev? | hash? }"));
            }
            ver.clone()
        }
    };
    out.insert("version".into(), version);
    if let Some(l) = o.get("label") {
        if !l.as_str().is_some_and(|s| s.chars().count() <= 256) {
            return Err(bad("input.label must be a short string"));
        }
        out.insert("label".into(), l.clone());
    }
    if let Some(n) = o.get("name") {
        if !n.as_str().is_some_and(crate::wish::is_input_name) {
            return Err(bad("input.name must be an identifier ([A-Za-z_][A-Za-z0-9_]*)"));
        }
        out.insert("name".into(), n.clone());
    }
    if let Some(r) = o.get("appended_by") {
        if !r.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 128) {
            return Err(bad("input.appended_by must be a run id"));
        }
        out.insert("appended_by".into(), r.clone());
    }
    if require_target {
        p.check_ref_target(&json!({ "entity_id": id }), None)?;
    }
    Ok(Value::Object(out))
}

/// Validator class: schema (prompt, executor, output, inputs, size limits); reference for the program source object.
fn validate_wish(p: &mut Planner, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    check_keys(&e.payload, WISH_KEYS, "wish")?;
    let importing = p.env.import;
    let is_changed = |k: &str| !importing && changed.map_or(true, |c| c.iter().any(|x| x == k));
    opt_text(&e.payload, "title", 256)?;
    opt_text(&e.payload, "prompt", MAX_PROMPT_CHARS)?;
    if !e.payload.get("prompt").is_some_and(Value::is_string) {
        return Err(bad("wish needs prompt"));
    }
    match e.payload.get("executor").and_then(Value::as_str) {
        Some("xllm" | "agent-work-session") => {}
        _ => return Err(bad("executor must be xllm or agent-work-session")),
    }
    match e.payload.get("output_mode") {
        None => {
            e.payload.insert("output_mode".into(), json!("overwrite"));
        }
        Some(Value::String(m)) if m == "overwrite" || m == "new" => {}
        Some(_) => return Err(bad("output_mode must be overwrite or new")),
    }
    for k in ["knowledge", "refinements", "analysis", "program"] {
        if e.payload.get(k).is_some_and(Value::is_null) {
            e.payload.remove(k);
        }
    }
    if let Some(k) = e.payload.get("knowledge") {
        crate::wish::check_knowledge(k)?;
    }
    if let Some(r) = e.payload.get("refinements") {
        crate::wish::check_refinements(r)?;
    }
    if let Some(prog) = e.payload.get("program").cloned() {
        let source = crate::wish::check_program(&prog)?.map(str::to_string);
        if let Some(source) = source.filter(|_| is_changed("program") || importing) {
            match p.ov.asset(&source)? {
                Some(info) => {
                    p.ov.assets.insert(source, info);
                }
                None if importing => {}
                None => return Err(WsError::new(Code::DependencyUnavailable, format!("program source {source} has not been uploaded"))),
            }
        }
    }
    if let Some(inputs) = e.payload.get("inputs").filter(|v| !v.is_null()).cloned() {
        let list = inputs.as_array().ok_or_else(|| bad("inputs must be an array"))?;
        if list.len() > 200 {
            return Err(WsError::limit("at most 200 inputs"));
        }
        let mut norm = Vec::new();
        let mut names = BTreeSet::new();
        for item in list {
            let input = check_input(p, item, is_changed("inputs") || importing, true)?;
            if let Some(n) = input.get("name").and_then(Value::as_str) {
                if !names.insert(n.to_string()) {
                    return Err(bad(format!("duplicate input name {n}")));
                }
            }
            norm.push(input);
        }
        e.payload.insert("inputs".into(), Value::Array(norm));
    } else {
        e.payload.remove("inputs");
    }
    if let Some(a) = e.payload.get("analysis") {
        crate::wish::check_analysis(a)?;
    }
    if e.payload.contains_key("analysis") && is_changed("analysis") && !p.env.internal {
        // the basis is the core's statement of what the analysis was made from, never the writer's; an undo or a
        // rollback (internal) restores an analysis as it was, basis included
        crate::wish::with_basis(&mut e.payload);
    }
    if let Some(out) = e.payload.get("output").filter(|v| !v.is_null()) {
        let o = out.as_object().ok_or_else(|| bad("output must be an object"))?;
        for k in o.keys() {
            if !matches!(k.as_str(), "container_id" | "name" | "type" | "surface_id") {
                return Err(bad(format!("output: unknown key {k}")));
            }
        }
        if let Some(c) = o.get("container_id") {
            if !c.as_str().is_some_and(is_valid_id) {
                return Err(bad("output.container_id must be an entity id"));
            }
        }
        if let Some(sid) = o.get("surface_id") {
            if !sid.as_str().is_some_and(is_valid_id) {
                return Err(bad("output.surface_id must be an entity id"));
            }
        }
        if !o.get("name").is_some_and(|n| n.as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= 128 && !s.contains('/'))) {
            return Err(bad("output.name required (1-128 chars, no '/')"));
        }
        if o.get("type").is_some_and(|t| !t.as_str().is_some_and(|s| s.chars().count() <= 64)) {
            return Err(bad("output.type must be a short string"));
        }
    } else {
        e.payload.remove("output");
    }
    if e.payload.get("executor_config").is_some_and(|c| !c.is_object() || canonical_len(c) > MAX_CONFIG_BYTES) {
        return Err(bad("executor_config must be a small object"));
    }
    if e.payload.get("last_run").is_some_and(|c| !c.is_object() || canonical_len(c) > MAX_CONFIG_BYTES) {
        return Err(WsError::limit("last_run must be an object of at most 64 KiB"));
    }
    if e.payload.get("analysis").is_some_and(|c| canonical_len(c) > MAX_CONFIG_BYTES * 2) {
        return Err(WsError::limit("analysis is limited to 128 KiB"));
    }
    if let Some(h) = e.payload.get("history") {
        crate::wish::check_history(h)?;
    }
    // the run records are the service's (许愿格交互升级 §3.4): a run's own Commit, a rollback or an undo (internal), an
    // import or a replay; nobody writes them by hand
    if is_changed("history") && (changed.is_some() || e.payload.contains_key("history")) && !(p.env.origin == "program" || p.env.internal || p.env.replay) {
        return Err(WsError::denied("a wish's history is written by its runs only"));
    }
    if is_changed("history") || importing {
        let ids: Vec<String> = crate::wish::history_objects(&e.payload).into_iter().map(|(id, _)| id.to_string()).collect();
        for id in ids {
            match p.ov.asset(&id)? {
                Some(info) => {
                    p.ov.assets.insert(id, info);
                }
                None if importing => {}
                None => return Err(WsError::new(Code::DependencyUnavailable, format!("history object {id} has not been uploaded"))),
            }
        }
    }
    Ok(())
}

// ---- Block definition (phase two §10.3; extension controls P0) ----

/// The newest `component.json` / definition `manifest_version` this core reads (扩展控件 P0, Q19: older ones stay
/// readable). 2 (P1) adds `kind: composite`, `composition` and non-empty `deps`; 3 (P2 / P3) `events`, the declarative
/// `button`, composite `events`, HTML host API 3 and Workspace templates; 4 (控件机制 TODO G13, G17, G19, H2) composite
/// `projections`, `media`, slot `visible`, events raised by a projection's role, `actions`, HTML host API 4; 5 a
/// composite's `on_bind` / `on_init_control`; 6 (PIKG freeze N2, M13) a template's `category` and a control's
/// `migrations` in the AIWS manifest; 7 (场景模板 schema TODO S6) a workspace template's `data` (its schema, wizard and
/// bindings) and its `schemas/` documents.
pub const MANIFEST_VERSION: u64 = 7;
/// Definitions one definition may depend on (`deps`).
pub const MAX_DEF_DEPS: usize = 32;
/// Slots of a composite (`composition.slots`).
pub const MAX_SLOTS: usize = 16;
/// Self-description text of a control (`agent`).
pub const MAX_AGENT_BYTES: usize = 64 * 1024;
/// Named data inputs a control declares.
pub const MAX_DEF_BINDINGS: usize = 32;

/// `did:<method>:<id>` as a control author: no `/`, `#`, whitespace or control characters (an identity is written
/// `<author_did>#<name>` and serves as an entity name).
pub fn is_author_did(s: &str) -> bool {
    let mut parts = s.splitn(3, ':');
    let (Some("did"), Some(method), Some(id)) = (parts.next(), parts.next(), parts.next()) else { return false };
    !method.is_empty()
        && method.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !id.is_empty()
        && !id.chars().any(|c| c == '/' || c == '#' || c.is_whitespace() || c.is_control())
}

/// The identity string `<author_did>#<name>` of `ident { author_did, name }`, checked (A3): ≤ 128 bytes.
pub fn ident_string(ident: &Value) -> WsResult<String> {
    let o = ident.as_object().ok_or_else(|| bad("ident must be { author_did, name }"))?;
    if o.keys().any(|k| k != "author_did" && k != "name") {
        return Err(bad("ident: unknown key (author_did, name)"));
    }
    let did = o.get("author_did").and_then(Value::as_str).filter(|d| is_author_did(d)).ok_or_else(|| bad("ident.author_did must be a DID (did:<method>:<id>, no '/', '#' or spaces)"))?;
    let name = o.get("name").and_then(Value::as_str).filter(|n| is_renderer_id(n)).ok_or_else(|| bad("ident.name must be [a-z0-9][a-z0-9._-]{0,63}"))?;
    let s = format!("{did}#{name}");
    if s.len() > 128 {
        return Err(bad("an identity <author_did>#<name> is at most 128 bytes"));
    }
    Ok(s)
}

/// A binding name of a control (`bindings`): `[a-z][a-z0-9_]{0,31}`.
pub fn is_binding_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 32 && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// `bindings { <name>: { accepts?, required?, title?, description? } }` of a control (its named data inputs).
pub fn check_def_bindings(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("bindings must be an object of name → declaration"))?;
    if o.len() > MAX_DEF_BINDINGS {
        return Err(WsError::limit(format!("a control declares at most {MAX_DEF_BINDINGS} bindings")));
    }
    for (name, d) in o {
        if !is_binding_name(name) {
            return Err(bad(format!("binding name {name:?} must be [a-z][a-z0-9_]{{0,31}}")));
        }
        let d = d.as_object().ok_or_else(|| bad(format!("binding {name} must be an object")))?;
        for (k, x) in d {
            let ok = match k.as_str() {
                "accepts" => x.as_array().is_some_and(|l| l.iter().all(|t| t.as_str().is_some_and(is_data_type))),
                "required" | "many" => x.is_boolean(),
                // only tables of this business schema (控件 on_bind TODO §2.3)
                "schema_id" => x.as_str().is_some_and(|t| !t.is_empty() && t.len() <= 128),
                "title" => x.as_str().is_some_and(|t| t.chars().count() <= 256),
                "description" => x.as_str().is_some_and(|t| t.chars().count() <= 4000),
                _ => return Err(bad(format!("binding {name}: unknown key {k}"))),
            };
            if !ok {
                return Err(bad(format!("binding {name}: bad {k}")));
            }
        }
    }
    Ok(())
}

/// (host API 5, 控件 on_bind TODO §2.9) An HTML control decides its bindings in its script: `on_bind` / `on_init_control`
/// are `"script"`, its `aiws.on('bind')` / `aiws.on('init_control')` run by the host without a page before placing.
pub fn check_script_events(on_bind: Option<&Value>, on_init: Option<&Value>) -> WsResult<()> {
    for (key, v) in [("on_bind", on_bind), ("on_init_control", on_init)] {
        if v.is_some_and(|v| v != "script") {
            return Err(bad(format!("{key}: an HTML control writes \"script\" (its behavior.js handles aiws.on('{}'))", if key == "on_bind" { "bind" } else { "init_control" })));
        }
    }
    Ok(())
}

/// (manifest 5, 控件 on_bind TODO §2.6) A composite's declared steps: `on_bind` — `{ binding, pick: one | many | all,
/// title?, allow_new? }`, `{ binding, from_parent }`, `{ binding, create: { standard } | { table: { name, title_field_id?,
/// fields } } | { dir: { name } }, when?: missing | always }` — and `on_init_control` — `{ require: "children" }`,
/// `{ then: { action } }` — against the bindings and actions it declares, 16 steps each at most.
pub fn check_bind_steps(on_bind: Option<&Value>, on_init: Option<&Value>, bindings: &Map<String, Value>, actions: &[String]) -> WsResult<()> {
    if let Some(v) = on_bind {
        let steps = v.as_array().filter(|l| l.len() <= 16).ok_or_else(|| bad("on_bind: at most 16 steps"))?;
        for (i, step) in steps.iter().enumerate() {
            let at = format!("on_bind[{i}]");
            let o = step.as_object().ok_or_else(|| bad(format!("{at}: an object")))?;
            let name = o.get("binding").and_then(Value::as_str).ok_or_else(|| bad(format!("{at}: names a binding")))?;
            let decl = bindings.get(name).ok_or_else(|| bad(format!("{at}: {name} is not a declared binding")))?;
            let many = decl.get("many") == Some(&json!(true));
            let kinds: Vec<&str> = ["pick", "from_parent", "create"].into_iter().filter(|k| o.contains_key(*k)).collect();
            if kinds.len() != 1 {
                return Err(bad(format!("{at}: one of pick, from_parent, create")));
            }
            let allowed: &[&str] = match kinds[0] {
                "pick" => &["binding", "pick", "title", "allow_new"],
                "from_parent" => &["binding", "from_parent"],
                _ => &["binding", "create", "when"],
            };
            if let Some(k) = o.keys().find(|k| !allowed.contains(&k.as_str())) {
                return Err(bad(format!("{at}: unknown key {k}")));
            }
            match kinds[0] {
                "pick" => match o["pick"].as_str() {
                    Some("one") => {}
                    Some("many" | "all") if many => {}
                    Some("many" | "all") => return Err(bad(format!("{at}: {name} takes one"))),
                    _ => return Err(bad(format!("{at}: pick is one, many or all"))),
                },
                "from_parent" if !o["from_parent"].as_str().is_some_and(is_binding_name) => return Err(bad(format!("{at}: from_parent names a binding of the parent"))),
                "from_parent" => {}
                _ => {
                    let c = o["create"].as_object().filter(|c| c.len() == 1).ok_or_else(|| bad(format!("{at}: create one of standard, table, dir")))?;
                    let ok = match c.iter().next().map(|(k, v)| (k.as_str(), v)) {
                        Some(("standard", v)) => v.as_str().is_some_and(|s| crate::standard::is_standard_schema(s)),
                        Some(("table", v)) => v.get("name").and_then(Value::as_str).is_some_and(|n| !n.is_empty() && n.chars().count() <= 256) && v.get("fields").is_some_and(Value::is_array)
                            && v.as_object().is_some_and(|t| t.keys().all(|k| matches!(k.as_str(), "name" | "fields" | "title_field_id"))),
                        Some(("dir", v)) => v.get("name").and_then(Value::as_str).is_some_and(|n| !n.is_empty() && n.chars().count() <= 256) && v.as_object().is_some_and(|t| t.len() == 1),
                        _ => false,
                    };
                    if !ok {
                        return Err(bad(format!("{at}: create one of {{ standard: <a standard schema> }}, {{ table: {{ name, fields, title_field_id? }} }}, {{ dir: {{ name }} }}")));
                    }
                    if o.get("when").is_some_and(|w| !matches!(w.as_str(), Some("missing" | "always"))) {
                        return Err(bad(format!("{at}: when is missing or always")));
                    }
                }
            }
        }
    }
    if let Some(v) = on_init {
        let steps = v.as_array().filter(|l| l.len() <= 16).ok_or_else(|| bad("on_init_control: at most 16 steps"))?;
        for (i, step) in steps.iter().enumerate() {
            let at = format!("on_init_control[{i}]");
            if step == &json!({ "require": "children" }) {
                continue;
            }
            match step.get("then").and_then(|t| t.get("action")).and_then(Value::as_str) {
                Some(a) if step.as_object().is_some_and(|o| o.len() == 1) && step["then"].as_object().is_some_and(|t| t.len() == 1) => {
                    if !actions.iter().any(|x| x == a) {
                        return Err(bad(format!("{at}: {a} is not a declared action")));
                    }
                }
                _ => return Err(bad(format!("{at}: {{ require: \"children\" }} or {{ then: {{ action }} }}"))),
            }
        }
    }
    Ok(())
}

/// `catalog { group?, icon?, description? }`: how the insert catalogue lists a control.
pub fn check_catalog(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("catalog must be an object"))?;
    for (k, x) in o {
        let ok = match k.as_str() {
            "group" => x.as_str().is_some_and(|t| !t.is_empty() && t.chars().count() <= 64),
            "icon" => x.as_str().is_some_and(is_icon_id),
            "description" => x.as_str().is_some_and(|t| t.chars().count() <= 1000),
            _ => return Err(bad(format!("catalog: unknown key {k}"))),
        };
        if !ok {
            return Err(bad(format!("catalog: bad {k}")));
        }
    }
    Ok(())
}

fn is_sha256_digest(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

/// The keys of a definition payload (`schemas/block-def.schema.json` lists the same).
pub const BLOCK_DEF_KEYS: &[&str] = &[
    "def_id", "version", "kind", "title", "accepts", "allow_no_source", "default_size", "declarative", "html", "config_schema", "actions", "inspector", "description",
    "ident", "manifest_version", "source_dir", "bindings", "catalog", "agent", "provenance", "deps", "composition", "events",
    "on_bind", "on_init_control", "trusted", "outputs",
];

/// A slot name of a composite (`composition.slots`): `[a-z][a-z0-9_]{0,31}`.
pub fn is_slot_name(s: &str) -> bool {
    is_binding_name(s)
}

/// Does the definition `from` reach `target` through `deps` (depth-limited)? The path is collected.
fn deps_reach(ctx: &dyn ReadCtx, from: &str, target: &str, path: &mut Vec<String>, depth: usize) -> WsResult<bool> {
    if depth > 64 {
        return Ok(true);
    }
    let Some(e) = ctx.entity(from)?.filter(|e| e.alive()) else { return Ok(false) };
    for d in e.payload.get("deps").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = d.get("entity_id").and_then(Value::as_str) else { continue };
        path.push(id.to_string());
        if id == target || deps_reach(ctx, id, target, path, depth + 1)? {
            return Ok(true);
        }
        path.pop();
    }
    Ok(false)
}

/// Validator class: primitive (`deps` shape; only builds and imports write it) and reference (`source_dir` names a
/// live resource directory; each `deps` entry a live definition, without closing a cycle — `REFERENCE_CYCLE`;
/// both judged when written).
/// The keys of an HTML definition that are code a viewer's browser runs (权限需求 R37).
const HTML_CODE_KEYS: &[&str] = &["kind", "html", "on_bind", "on_init_control"];

fn block_def_primitive(p: &Planner, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    let is_changed = |k: &str| changed.is_none_or(|c| c.iter().any(|x| x == k));
    // writing an HTML definition's code, or vouching for it, is a manager's (权限需求 R37, Q11); whoever does it marks
    // the definition `trusted` — a viewer's host runs only trusted code by itself (view mode)
    let html = e.payload.get("kind").and_then(Value::as_str) == Some("html");
    let code = html && HTML_CODE_KEYS.iter().any(|k| is_changed(k));
    let vouched = changed.is_some_and(|c| c.iter().any(|x| x == "trusted"));
    if code && !vouched && p.env.origin == "program" {
        // a run's result (origin `program`: written by the service when its stage ends, R32) writes its macro's page without `manage` — the code was
        // fixed when the macro was coded, and the run is written as its macro identity — but it is trusted only when that
        // identity may vouch for it (权限需求 Q32). A replay takes what history recorded: a created definition's stored
        // payload; a changed one carries `trusted` beside its code when it was trusted.
        let trusted = if p.env.replay {
            changed.is_none() && e.payload.get("trusted").is_some_and(|t| t.get("by").is_some())
        } else {
            p.can(&e.entity_id, crate::access::Cap::Manage)?
        };
        if trusted {
            e.payload.insert("trusted".into(), json!({ "by": p.env.principal, "rev": p.seq() }));
            e.key_revs.insert("trusted".into(), p.seq());
        } else {
            e.payload.remove("trusted");
        }
    } else if code || vouched {
        if !(p.env.import || p.env.internal || p.env.replay) {
            p.require(&e.entity_id, crate::access::Cap::Manage)?;
        }
        // an import vouches for what it brings, unless it brings code its writer must manage to trust (S3); a replay
        // takes what history recorded, as above
        let trusted = if p.env.replay {
            changed.map_or_else(|| e.payload.get("trusted").is_some_and(|t| t.get("by").is_some()), |_| vouched || code)
        } else if p.env.import && p.env.import_trust_needs_manage && code {
            p.can(&e.entity_id, crate::access::Cap::Manage)?
        } else {
            true
        };
        if html && trusted {
            e.payload.insert("trusted".into(), json!({ "by": p.env.principal, "rev": p.seq() }));
            e.key_revs.insert("trusted".into(), p.seq());
        } else {
            e.payload.remove("trusted");
        }
    }
    if let Some(d) = e.payload.get("source_dir") {
        let o = d.as_object().filter(|o| o.len() == 1).ok_or_else(|| bad("source_dir must be { entity_id }"))?;
        let id = o.get("entity_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad("source_dir.entity_id must be an entity id"))?;
        if is_changed("source_dir") {
            p.check_ref_target(&json!({ "entity_id": id }), Some(&[TYPE_DIR]))?;
        }
    }
    if let Some(ev) = e.payload.get("events") {
        if is_changed("events") && !(p.env.origin == "build" || p.env.import || p.env.internal || p.env.replay) {
            return Err(WsError::invalid_op("events are written by ext.build (component.json / composition.json events)"));
        }
        check_events_shape(ev)?;
    }
    if let Some(outputs) = e.payload.get("outputs") {
        crate::uimacro::check_outputs(outputs)?;
    }
    let Some(deps) = e.payload.get("deps") else { return Ok(()) };
    if is_changed("deps") && !(p.env.origin == "build" || p.env.import || p.env.internal || p.env.replay) {
        return Err(WsError::invalid_op("deps are written by ext.build (component.json deps)"));
    }
    let list = deps.as_array().ok_or_else(|| bad("deps must be an array of { ident, entity_id }"))?;
    if list.len() > MAX_DEF_DEPS {
        return Err(WsError::limit(format!("a definition depends on at most {MAX_DEF_DEPS} others")));
    }
    let mut seen = BTreeSet::new();
    for d in list {
        let o = d.as_object().filter(|o| o.len() == 2).ok_or_else(|| bad("deps[] must be { ident, entity_id }"))?;
        let ident = o.get("ident").and_then(Value::as_str).ok_or_else(|| bad("deps[].ident must be <author_did>#<name>"))?;
        let (did, name) = ident.split_once('#').ok_or_else(|| bad("deps[].ident must be <author_did>#<name>"))?;
        ident_string(&json!({ "author_did": did, "name": name }))?;
        let id = o.get("entity_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad("deps[].entity_id must be an entity id"))?;
        if !seen.insert(id) {
            return Err(bad(format!("deps lists {id} twice")));
        }
        if !is_changed("deps") {
            continue;
        }
        if id == e.entity_id {
            return Err(WsError::new(Code::ReferenceCycle, "a definition cannot depend on itself").with_data(json!({ "entity_id": id, "cycle": [id] })));
        }
        p.check_ref_target(&json!({ "entity_id": id }), Some(&[TYPE_BLOCK_DEF]))?;
        let mut path = vec![e.entity_id.clone(), id.to_string()];
        if deps_reach(&p.ov, id, &e.entity_id, &mut path, 0)? {
            return Err(WsError::new(Code::ReferenceCycle, format!("{} would depend on itself through {id}", e.entity_id)).with_data(json!({ "entity_id": e.entity_id, "cycle": path })));
        }
    }
    Ok(())
}

/// Validator class: primitive. A definition's `events` (P2, written by builds): an object of at most `MAX_EVENTS`
/// event names, each an object, at most `MAX_ON_BYTES`; what they declare is the build's (Q15).
fn check_events_shape(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("events must be an object of name → declaration"))?;
    if o.len() > MAX_EVENTS {
        return Err(WsError::limit(format!("a control declares at most {MAX_EVENTS} events")));
    }
    if canonical_len(v) > MAX_ON_BYTES {
        return Err(WsError::limit(format!("events are limited to {MAX_ON_BYTES} bytes")));
    }
    if let Some((n, _)) = o.iter().find(|(n, d)| !is_event_name(n) || !d.is_object()) {
        return Err(bad(format!("event {n:?}: a name [a-z][a-z0-9_]{{0,31}} declared by an object")));
    }
    Ok(())
}

/// The shape of a composite's `composition` the core keeps (Q15: what the slots, layout, chrome and events mean is
/// judged by `ext.build` and the clients): an object of at most 64 KiB, at most `MAX_SLOTS` slots named
/// `[a-z][a-z0-9_]{0,31}`, its `events` shaped as a definition's.
fn check_composition_shape(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("composition must be an object"))?;
    if canonical_len(v) > MAX_CONFIG_BYTES {
        return Err(WsError::limit(format!("composition is limited to {MAX_CONFIG_BYTES} bytes")));
    }
    if let Some(ev) = o.get("events") {
        check_events_shape(ev)?;
    }
    let slots = o.get("slots").and_then(Value::as_object).ok_or_else(|| bad("composition.slots must be an object"))?;
    if slots.len() > MAX_SLOTS {
        return Err(WsError::limit(format!("a composite has at most {MAX_SLOTS} slots")));
    }
    if let Some(n) = slots.keys().find(|n| !is_slot_name(n)) {
        return Err(bad(format!("slot name {n:?} must be [a-z][a-z0-9_]{{0,31}}")));
    }
    Ok(())
}

/// Validator class: schema (the payload's keys and shapes).
fn block_def_schema(e: &mut EntityRow) -> WsResult<()> {
    check_keys(&e.payload, BLOCK_DEF_KEYS, "block_def")?;
    if let Some(t) = e.payload.get("trusted") {
        if !(t.is_boolean() || t.get("by").is_some_and(Value::is_string)) {
            return Err(bad("trusted is written by the service (who vouched for the code, at which revision)"));
        }
    }
    let def_id = e.payload.get("def_id").and_then(Value::as_str).ok_or_else(|| bad("block_def needs def_id"))?;
    if !is_renderer_id(def_id) {
        return Err(bad("def_id must be a renderer id"));
    }
    if let Some(ident) = e.payload.get("ident") {
        ident_string(ident)?;
        if ident.get("name").and_then(Value::as_str) != Some(def_id) {
            return Err(bad("ident.name must equal def_id"));
        }
    }
    match e.payload.get("version") {
        None => {
            e.payload.insert("version".into(), json!(1));
        }
        Some(v) if v.as_u64().is_some_and(|n| n >= 1 && n <= 1_000_000) => {}
        Some(_) => return Err(bad("version must be a positive integer")),
    }
    if e.payload.get("manifest_version").is_some_and(|v| !v.as_u64().is_some_and(|n| (1..=MANIFEST_VERSION).contains(&n))) {
        return Err(WsError::new(Code::UnsupportedVersion, format!("manifest_version must be 1…{MANIFEST_VERSION}")));
    }
    let kind = e.payload.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "declarative" => {
            if !e.payload.get("declarative").is_some_and(Value::is_object) {
                return Err(bad("a declarative definition needs `declarative`"));
            }
        }
        "html" => {
            let h = e.payload.get("html").and_then(Value::as_object).ok_or_else(|| bad("an html definition needs `html`"))?;
            if !h.get("html").is_some_and(Value::is_string) {
                return Err(bad("html.html (the markup) required"));
            }
            for k in h.keys() {
                if !matches!(k.as_str(), "html" | "css" | "js" | "api_version") {
                    return Err(bad(format!("html: unknown key {k}")));
                }
            }
            // format only: whether a version runs is the Block host's decision (D6), so a definition
            // written for a newer host still travels and falls back locally
            if h.get("api_version").is_some_and(|v| v.as_u64().is_none_or(|n| n == 0)) {
                return Err(bad("html.api_version must be a positive integer"));
            }
        }
        COMPOSITE => {
            check_composition_shape(e.payload.get("composition").ok_or_else(|| bad("a composite definition needs `composition`"))?)?;
        }
        _ => return Err(bad("kind must be declarative, html or composite")),
    }
    if kind != COMPOSITE && e.payload.contains_key("composition") {
        return Err(bad("composition is only valid on a composite definition"));
    }
    if e.payload.contains_key("on_bind") || e.payload.contains_key("on_init_control") {
        if kind == "html" {
            check_script_events(e.payload.get("on_bind"), e.payload.get("on_init_control"))?;
            let api = e.payload.get("html").and_then(|h| h.get("api_version")).and_then(Value::as_u64).unwrap_or(HTML_API_VERSION);
            if api < HTML_BIND_API {
                return Err(bad(format!("on_bind / on_init_control \"script\" needs html api_version {HTML_BIND_API}")));
            }
        } else if kind != COMPOSITE {
            return Err(bad("on_bind / on_init_control are a composite's declared steps or an HTML control's \"script\""));
        }
    }
    if kind == COMPOSITE && (e.payload.contains_key("on_bind") || e.payload.contains_key("on_init_control")) {
        let empty = Map::new();
        let bindings = e.payload.get("bindings").and_then(Value::as_object).unwrap_or(&empty);
        let actions: Vec<String> = e.payload.get("actions").and_then(Value::as_array).into_iter().flatten().filter_map(|a| a.get("id").and_then(Value::as_str)).map(str::to_string).collect();
        check_bind_steps(e.payload.get("on_bind"), e.payload.get("on_init_control"), bindings, &actions)?;
    }
    opt_text(&e.payload, "title", 256)?;
    opt_text(&e.payload, "description", 4000)?;
    if let Some(a) = e.payload.get("accepts") {
        let ok = a.as_array().is_some_and(|l| l.iter().all(|t| t.as_str().is_some_and(is_data_type)));
        if !ok {
            return Err(bad("accepts must list known data types"));
        }
    }
    if e.payload.get("allow_no_source").is_some_and(|v| !v.is_boolean()) {
        return Err(bad("allow_no_source must be a boolean"));
    }
    if let Some(d) = e.payload.get("default_size") {
        let dim = |k: &str| d.get(k).and_then(Value::as_f64).is_some_and(|n| n > 0.0 && n.is_finite());
        if !(dim("w") && dim("h")) {
            return Err(bad("default_size must be { w, h }"));
        }
    }
    for k in ["config_schema", "actions", "inspector"] {
        if e.payload.get(k).is_some_and(|v| !(v.is_object() || v.is_array())) {
            return Err(bad(format!("{k} must be an object or array")));
        }
    }
    if let Some(b) = e.payload.get("bindings") {
        check_def_bindings(b)?;
    }
    if let Some(c) = e.payload.get("catalog") {
        check_catalog(c)?;
    }
    if e.payload.get("agent").is_some_and(|a| !a.as_str().is_some_and(|t| t.len() <= MAX_AGENT_BYTES)) {
        return Err(bad(format!("agent must be a text of at most {MAX_AGENT_BYTES} bytes")));
    }
    if let Some(v) = e.payload.get("provenance") {
        let o = v.as_object().ok_or_else(|| bad("provenance must be { pkg_id?, version?, digest? }"))?;
        for (k, x) in o {
            let ok = match k.as_str() {
                "pkg_id" => x.as_str().is_some_and(|t| !t.is_empty() && t.len() <= 128),
                "version" => x.as_str().is_some_and(|t| !t.is_empty() && t.len() <= 64),
                "digest" => x.as_str().is_some_and(is_sha256_digest),
                _ => return Err(bad(format!("provenance: unknown key {k}"))),
            };
            if !ok {
                return Err(bad(format!("provenance: bad {k}")));
            }
        }
    }
    if canonical_len(&Value::Object(e.payload.clone())) > MAX_BLOCK_DEF_BYTES {
        return Err(WsError::limit(format!("a block definition is limited to {MAX_BLOCK_DEF_BYTES} bytes")));
    }
    Ok(())
}

// ---- dependency record (phase two §7.3) ----

/// Validator class: schema (the dependency record of a generated result).
/// `{ wish_id, run_id, executor, inputs: [{ entity_id, selector?, version: { mode, rev? | hash? } }], generated_rev }`.
/// The version cells are the read set the application was guarded with; `generated_rev` is set here.
pub fn check_derived(p: &Planner, v: &Value, content_rev: u64) -> WsResult<Value> {
    let o = v.as_object().ok_or_else(|| bad("derived must be an object"))?;
    if o.contains_key("build") {
        return check_build_record(p, o, content_rev);
    }
    for k in o.keys() {
        if !matches!(
            k.as_str(),
            "wish_id" | "run_id" | "executor" | "inputs" | "generated_rev" | "at" | "output_mode" | "group" | "stale" | "stale_at_import" | "kept_manual"
                | "config_digest" | "result_key" | "approach" | "program_digest" | "model_judgment" | "external_data" | "mode"
        ) {
            return Err(bad(format!("derived: unknown key {k}")));
        }
    }
    let mut out = Map::new();
    let wish = o.get("wish_id").and_then(Value::as_str).filter(|s| is_valid_id(s)).ok_or_else(|| bad("derived.wish_id required"))?;
    out.insert("wish_id".into(), json!(wish));
    let run = o.get("run_id").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 128).ok_or_else(|| bad("derived.run_id required"))?;
    out.insert("run_id".into(), json!(run));
    let executor = o.get("executor").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 64).ok_or_else(|| bad("derived.executor required"))?;
    out.insert("executor".into(), json!(executor));
    let inputs = o.get("inputs").and_then(Value::as_array).ok_or_else(|| bad("derived.inputs must be an array"))?;
    if inputs.len() > 200 {
        return Err(WsError::limit("at most 200 derived inputs"));
    }
    let mut norm = Vec::new();
    for i in inputs {
        let mut input = check_input(p, i, false, false)?;
        if p.env.import {
            // a package's revisions belong to another deployment (§7.5 rule 4): the record is rebased onto
            // the versions the package itself carries, which were captured together with the result
            let target = json!({ "entity_id": input["entity_id"], "selector": input.get("selector").cloned().unwrap_or(json!({ "kind": "entity" })) });
            if let Some(ver) = input.get_mut("version").and_then(Value::as_object_mut) {
                ver.remove("rev");
                ver.remove("hash");
                if let Ok(cur) = crate::plan::resolve_cell(&p.ov, &target) {
                    ver.insert(if cur.is_string() { "hash".into() } else { "rev".into() }, cur);
                }
            }
        }
        norm.push(input);
    }
    out.insert("inputs".into(), Value::Array(norm));
    out.insert("generated_rev".into(), json!(content_rev));
    for k in ["at", "output_mode", "group", "model_judgment", "external_data"] {
        if let Some(x) = o.get(k) {
            out.insert(k.into(), x.clone());
        }
    }
    for k in ["config_digest", "result_key", "program_digest", "mode"] {
        if let Some(x) = o.get(k) {
            if !x.as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= 128) {
                return Err(bad(format!("derived.{k} must be a short string")));
            }
            out.insert(k.into(), x.clone());
        }
    }
    if let Some(a) = o.get("approach") {
        if !matches!(a.as_str(), Some("program" | "direct")) {
            return Err(bad("derived.approach must be program or direct"));
        }
        out.insert("approach".into(), a.clone());
    }
    if o.get("kept_manual") == Some(&json!(true)) {
        out.insert("kept_manual".into(), json!(true));
    }
    if p.env.import {
        // what was stale when exported stays stale until the wish runs again
        if o.get("stale") == Some(&json!(true)) || o.get("stale_at_import") == Some(&json!(true)) {
            out.insert("stale_at_import".into(), json!(true));
        }
    } else if o.get("stale_at_import") == Some(&json!(true)) {
        out.insert("stale_at_import".into(), json!(true));
    }
    if canonical_len(&Value::Object(out.clone())) > MAX_CONFIG_BYTES {
        return Err(WsError::limit("derived record too large"));
    }
    Ok(Value::Object(out))
}

/// Validator class: schema. The record of an extension build (扩展控件 P0, Q14): `{ build: { input_digest,
/// builder_version, built_at } }` on a Block definition. Only builds (origin `build`), packages and the undo path
/// write one: a person's Commit cannot claim that the service built something.
fn check_build_record(p: &Planner, o: &Map<String, Value>, content_rev: u64) -> WsResult<Value> {
    if !(p.env.origin == "build" || p.env.import || p.env.internal || p.env.replay) {
        return Err(WsError::invalid_op("a build record is written by ext.build"));
    }
    if o.keys().any(|k| k != "build" && k != "generated_rev") {
        return Err(bad("derived: a build record holds `build` only"));
    }
    let b = o["build"].as_object().ok_or_else(|| bad("derived.build must be an object"))?;
    if b.keys().any(|k| !matches!(k.as_str(), "input_digest" | "builder_version" | "built_at")) {
        return Err(bad("derived.build: unknown key"));
    }
    let short = |k: &str| b.get(k).and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s.len() <= 128);
    if !b.get("input_digest").and_then(Value::as_str).is_some_and(is_sha256_digest) || !short("builder_version") || !short("built_at") {
        return Err(bad("derived.build needs input_digest (sha256:…), builder_version and built_at"));
    }
    Ok(json!({ "build": b, "generated_rev": content_rev }))
}

// ---- Source (内核架构改进 D12, D24, D26): where a data entity's content comes from ----

/// `source{ kind: url | workspace | zone | session | builtin, provider?, url?, zone?, workspace_id?, entity_id?, path?, mode: live | fixed,
/// version?, query?, refresh?: { interval_s }, auth_mode: none | hosted, name?, def?, sync? }`. An entity with a Source is
/// read-only for Blocks and people: its content is written only by a refresh run (commit origin `source`). Credentials
/// never belong in it (§6.2): `auth_mode: hosted` means the owner's Agent refreshes it. `kind: zone` reads a file of the
/// workspace owner's home (`path`, AI Native 余下任务 §7.2); `def` says what the data is (meaning, primary key,
/// freshness, row limit); `sync` names the Agent's sync task that writes the file (§8.2, [`check_source_sync`]).
pub fn check_source(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("source must be an object"))?;
    let builtin = o.get("kind").and_then(Value::as_str) == Some("builtin");
    for k in o.keys() {
        if builtin && k == "provider" {
            continue;
        }
        if !matches!(k.as_str(), "kind" | "url" | "zone" | "workspace_id" | "entity_id" | "path" | "mode" | "version" | "query" | "refresh" | "auth_mode" | "name" | "feed" | "def" | "sync") {
            return Err(bad(format!("source: unknown key {k}")));
        }
    }
    match o.get("kind").and_then(Value::as_str) {
        Some("url") => {
            check_absolute_url(o.get("url").and_then(Value::as_str).unwrap_or(""))?;
        }
        Some("workspace") => {
            let ws = o.get("workspace_id").and_then(Value::as_str).unwrap_or("");
            if ws.is_empty() || ws.len() > 64 {
                return Err(bad("source.workspace_id required for kind workspace"));
            }
            let id = o.get("entity_id").and_then(Value::as_str).unwrap_or("");
            if !crate::id::is_valid_id(id) {
                return Err(bad("source.entity_id required for kind workspace"));
            }
            if let Some(z) = o.get("zone") {
                if !z.as_str().is_some_and(|z| !z.is_empty() && z.len() <= 256) {
                    return Err(bad("source.zone must be a host"));
                }
            }
            if let Some(u) = o.get("url") {
                check_absolute_url(u.as_str().unwrap_or(""))?;
            }
        }
        Some("builtin") => {
            if o.get("provider").and_then(Value::as_str) != Some("contacts")
                || o.keys().any(|k| !matches!(k.as_str(), "kind" | "provider" | "refresh" | "def"))
            {
                return Err(bad("a builtin Source accepts provider contacts, def and optional refresh"));
            }
            let def = o.get("def").and_then(Value::as_object).ok_or_else(|| bad("contacts requires source.def"))?;
            if def.get("primary_key") != Some(&json!(["did"])) || def.keys().any(|k| !matches!(k.as_str(), "primary_key" | "meaning")) {
                return Err(bad("contacts def requires meaning and primary_key [did]"));
            }
        }
        Some("zone") => {
            if o.keys().any(|k| !matches!(k.as_str(), "kind" | "path" | "mode" | "refresh" | "name" | "def" | "sync")) {
                return Err(bad("a zone source has kind, path, mode, refresh, name, def and sync only"));
            }
            let segs = zone_path_segments(o.get("path").and_then(Value::as_str).unwrap_or(""))?;
            if let Some(sync) = o.get("sync") {
                check_source_sync(sync, &segs)?;
            }
            if o.get("mode").is_some_and(|m| m != "live") {
                return Err(bad("a zone source is live"));
            }
        }
        Some("session") => {
            // a session feed (第四期规划 §5.3, Q19): live only, refreshed by the session service, never fetched
            if !o.get("feed").and_then(Value::as_str).is_some_and(|f| SESSION_FEEDS.contains(&f)) {
                return Err(bad(format!("source.feed must be one of {}", SESSION_FEEDS.join(", "))));
            }
            if o.keys().any(|k| !matches!(k.as_str(), "kind" | "feed" | "mode" | "name")) {
                return Err(bad("a session source has kind, feed, mode and name only"));
            }
        }
        _ => return Err(bad("source.kind must be url, workspace, zone, builtin or session")),
    }
    if o.get("kind").and_then(Value::as_str) != Some("session") && o.contains_key("feed") {
        return Err(bad("source.feed belongs to a session source"));
    }
    if o.get("kind").and_then(Value::as_str) != Some("zone") && o.contains_key("sync") {
        return Err(bad("source.sync belongs to a zone source"));
    }
    match (o.get("mode").and_then(Value::as_str), o.get("version")) {
        (None | Some("live"), None) => {}
        (Some("fixed"), Some(v)) => {
            if !v.get("content_root").and_then(Value::as_str).is_some_and(crate::canonical::is_obj_id) {
                return Err(bad("a fixed source names version.content_root (an object id)"));
            }
        }
        (Some("fixed"), None) => return Err(bad("a fixed source needs its version")),
        (Some("live"), Some(_)) => return Err(bad("a live source has no version")),
        _ => return Err(bad("source.mode must be live or fixed")),
    }
    if o.get("query").is_some_and(|q| !q.is_object()) {
        return Err(bad("source.query must be an object"));
    }
    if let Some(r) = o.get("refresh") {
        let secs = r.get("interval_s").and_then(Value::as_u64).ok_or_else(|| bad("source.refresh.interval_s must be a number of seconds"))?;
        if secs < MIN_REFRESH_INTERVAL_S {
            return Err(bad(format!("source.refresh.interval_s is at least {MIN_REFRESH_INTERVAL_S}")));
        }
        if r.as_object().is_some_and(|m| m.keys().any(|k| k != "interval_s")) {
            return Err(bad("source.refresh: only interval_s"));
        }
    }
    match o.get("auth_mode").and_then(Value::as_str) {
        None | Some("none") | Some("hosted") => {}
        _ => return Err(bad("source.auth_mode must be none or hosted")),
    }
    if let Some(n) = o.get("name") {
        if !n.as_str().is_some_and(|n| !n.is_empty() && n.len() <= 256) {
            return Err(bad("source.name must be a short string"));
        }
    }
    if let Some(d) = o.get("def") {
        check_source_def(d)?;
    }
    Ok(())
}

fn check_builtin_target(type_id: &str, payload: &JsonMap) -> WsResult<()> {
    if payload.get("source").is_some_and(|s| s["kind"] == "builtin")
        && (type_id != TYPE_TABLE || payload.get("data_mode").is_some_and(|m| m != "embedded"))
    {
        return Err(bad("a builtin Source requires a local table"));
    }
    Ok(())
}

/// The shortest refresh interval a Source may ask for (B5-2, a placeholder until the DV says otherwise).
pub const MIN_REFRESH_INTERVAL_S: u64 = 900;
/// The most rows `def.limit` may keep.
pub const MAX_SOURCE_LIMIT: u64 = 100_000;

/// `source.def { meaning, origin?, primary_key?, freshness?: { max_age_s }, limit? }` (B0-1): what the data means, where
/// it comes from, the fields that identify a record, how old it may get, and how many rows of it the workspace keeps.
pub fn check_source_def(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("source.def must be an object"))?;
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "meaning" | "origin" | "primary_key" | "freshness" | "limit")) {
        return Err(bad(format!("source.def: unknown key {k}")));
    }
    if !o.get("meaning").and_then(Value::as_str).is_some_and(|m| !m.trim().is_empty() && m.chars().count() <= 2000) {
        return Err(bad("source.def.meaning (what the data is, at most 2000 chars) required"));
    }
    if o.get("origin").is_some_and(|x| !x.as_str().is_some_and(|m| m.chars().count() <= 2000)) {
        return Err(bad("source.def.origin must be a string of at most 2000 chars"));
    }
    if let Some(k) = o.get("primary_key") {
        let ok = k.as_array().is_some_and(|a| (1..=4).contains(&a.len()) && a.iter().all(|f| f.as_str().is_some_and(|f| !f.is_empty() && f.len() <= 128)));
        let unique = k.as_array().is_some_and(|a| a.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>().len() == a.len());
        if !ok || !unique {
            return Err(bad("source.def.primary_key must list 1 to 4 distinct field ids"));
        }
    }
    if let Some(f) = o.get("freshness") {
        let ok = f.as_object().is_some_and(|m| m.len() == 1) && f.get("max_age_s").and_then(Value::as_u64).is_some_and(|s| s >= 1);
        if !ok {
            return Err(bad("source.def.freshness must be { max_age_s } (seconds)"));
        }
    }
    if o.get("limit").is_some_and(|l| !l.as_u64().is_some_and(|n| (1..=MAX_SOURCE_LIMIT).contains(&n))) {
        return Err(bad(format!("source.def.limit must be 1..{MAX_SOURCE_LIMIT}")));
    }
    Ok(())
}

/// The segments of a zone source's path: `/home/<owner>/<rest…>`, each a plain name (no `.`, `..`, empty segment or
/// separator). The owner is checked when the source is read: the workspace's owner then.
pub fn zone_path_segments(path: &str) -> WsResult<Vec<&str>> {
    let rest = path.strip_prefix('/').filter(|_| path.len() <= 1024).ok_or_else(|| bad("source.path must be an absolute Zone path /home/<owner>/…"))?;
    let segs: Vec<&str> = rest.split('/').collect();
    if segs.len() < 3 || segs[0] != "home" || segs.iter().any(|s| s.is_empty() || *s == "." || *s == ".." || s.contains(['\\', '\0']) || s.chars().any(char::is_control)) {
        return Err(bad("source.path must be a file in the owner's home: /home/<owner>/…, without . or .. segments"));
    }
    Ok(segs)
}

/// `source.sync { agent_id, task_id }` (AI Native 余下任务 §8.2): the owner's Agent runs the sync task `task_id` and leaves
/// its output in its AgentRoot, so the source reads exactly that file: `path` is
/// `/home/<owner>/agents/<agent_id>/sync/<task_id>/out.json`. The service asks the Agent to run the task before it reads the
/// file on a triggered refresh; that the Agent is the current owner's is checked then, with the owner.
pub fn check_source_sync(sync: &Value, path: &[&str]) -> WsResult<()> {
    let o = sync.as_object().ok_or_else(|| bad("source.sync must be { agent_id, task_id }"))?;
    let id = |k: &str| o.get(k).and_then(Value::as_str).filter(|v| !v.is_empty() && v.len() <= 253);
    let (Some(agent), Some(task)) = (id("agent_id"), id("task_id")) else { return Err(bad("source.sync must be { agent_id, task_id }")) };
    if o.len() != 2 {
        return Err(bad("source.sync has agent_id and task_id only"));
    }
    if path.len() != 7 || path[2] != "agents" || path[3] != agent || path[4] != "sync" || path[5] != task || path[6] != "out.json" {
        return Err(bad(format!("a synced source reads its task's output: source.path must be /home/<owner>/agents/{agent}/sync/{task}/out.json")));
    }
    Ok(())
}

/// The definition of a sourced entity's data (`source.def`), when it has one.
pub fn source_def(e: &EntityRow) -> Option<&Value> {
    e.payload.get("source").and_then(|s| s.get("def")).filter(|d| d.is_object())
}

/// Types that can carry a Source.
pub const SOURCE_TYPES: &[&str] = &[TYPE_TABLE, TYPE_RICHTEXT, TYPE_RECORD, TYPE_ASSET, TYPE_DIR];
/// Types a refresh writes content into: they carry `data_version` and can be pending.
pub const REFRESHED_TYPES: &[&str] = &[TYPE_TABLE, TYPE_RICHTEXT, TYPE_ASSET];

/// A data source defined but not yet satisfied (B0-3): a fetched Source (not a session feed) whose refresh has not
/// written a data version yet. It is no valid dependency: no rows to read, never shown as an empty table.
pub fn data_pending(e: &EntityRow) -> bool {
    REFRESHED_TYPES.contains(&e.type_id.as_str()) && has_source(e) && session_feed(e).is_none() && !e.payload.get("data_version").is_some_and(Value::is_object)
}

/// `data_version` (B0-2): the version a refresh wrote, only with a Source and only by the refresh (origin `source`;
/// an import or clone carries it). Without a Source it goes with the Source.
pub(crate) fn check_data_version(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    let Some(v) = e.payload.get("data_version") else { return Ok(()) };
    let changed = before.is_none_or(|b| b.payload.get("data_version") != Some(v));
    if !has_source(e) {
        if changed {
            return Err(bad("data_version belongs to an entity with a Source"));
        }
        e.payload.remove("data_version");
        return Ok(());
    }
    if changed && !(p.env.origin == "source" || p.env.internal || p.env.import || p.env.replay) {
        return Err(WsError::sub(Code::InvalidOperation, "SOURCE_READ_ONLY", format!("{}: data_version is written by the Source's refresh", e.entity_id)));
    }
    let o = v.as_object().ok_or_else(|| bad("data_version must be an object"))?;
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "synced_at" | "business_time" | "produced_at" | "program" | "records" | "truncated" | "content_root")) {
        return Err(bad(format!("data_version: unknown key {k}")));
    }
    if !o.get("synced_at").and_then(Value::as_str).is_some_and(|s| crate::value::parse_datetime_ms(s).is_some()) || canonical_len(v) > 4096 {
        return Err(bad("data_version needs synced_at (a time) and stays under 4 KiB"));
    }
    Ok(())
}

/// Changing where an entity's data comes from — adding, changing (its `def` too) or removing a Source — is the
/// workspace owner's (an Agent working for the owner included; B4-1, §6 Q7, Q13). A session feed is the session
/// service's; imports, clones and internal paths carry what they have.
pub fn require_source_owner(p: &Planner, entity_id: &str) -> WsResult<()> {
    if p.access.is_owner() || p.env.internal || p.env.import || p.env.replay || matches!(p.env.origin.as_str(), "session" | "source") {
        return Ok(());
    }
    Err(WsError::denied(format!("only the workspace owner sets the Source of {entity_id}")))
}

fn check_absolute_url(url: &str) -> WsResult<()> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| bad("source.url must be an absolute URL"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if !matches!(scheme, "http" | "https") || authority.is_empty() || authority.contains('@') || url.chars().any(|c| c.is_control() || c == ' ') || url.len() > 2048 {
        return Err(bad("source.url must be an http(s) URL without credentials"));
    }
    Ok(())
}

/// The fixed feed catalogue of a session (第四期规划 §5.3, Q19): it grows with the protocol, extensions only bind.
pub const SESSION_FEEDS: &[&str] = &["participants", "stage", "tasks", "my_responses", "responses", "results", "reactions"];

/// The feed a session-sourced entity shows, if it is one.
pub fn session_feed(e: &EntityRow) -> Option<&str> {
    let s = e.payload.get("source")?;
    if s.get("kind").and_then(Value::as_str) != Some("session") {
        return None;
    }
    s.get("feed").and_then(Value::as_str)
}

pub fn has_source(e: &EntityRow) -> bool {
    e.payload.get("source").is_some_and(Value::is_object)
}

/// Content of a sourced entity is written only by its refresh (origin `source`) or an internal path; a session feed
/// also by the session service (origin `session`), in the same Commit as the task or answer it reflects.
pub fn require_source_writable(p: &Planner, e: &EntityRow) -> WsResult<()> {
    if has_source(e) && p.env.origin != "source" && !p.env.internal && !p.env.import && !(p.env.origin == "session" && session_feed(e).is_some()) {
        return Err(WsError::sub(Code::InvalidOperation, "SOURCE_READ_ONLY", format!("{} comes from a Source: its content is refreshed, not edited", e.entity_id))
            .with_data(json!({ "entity_id": e.entity_id, "source": e.payload.get("source").cloned().unwrap_or(Value::Null) })));
    }
    Ok(())
}

/// Keys a sourced entity's `entity.set_keys` may still touch: the Source itself and presentation metadata.
pub const SOURCE_FREE_KEYS: &[&str] = &["source", "title", "description", "title_field_id", "file_name"];

// ---- TableSource metadata ----

pub fn is_url_table(e: &EntityRow) -> bool {
    e.payload.get("data_mode").and_then(Value::as_str) == Some("url_query")
}

/// Validator class: schema (URL query source reference).
/// Validate a `QueryReference` (design doc §2.4). Credentials never belong in it.
pub fn check_query_reference(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("source_ref must be an object"))?;
    for k in o.keys() {
        if !matches!(k.as_str(), "kind" | "source_url" | "query" | "version" | "consistency") {
            return Err(bad(format!("source_ref: unknown key {k}")));
        }
    }
    if o.get("kind").and_then(Value::as_str) != Some("url_query") {
        return Err(bad("source_ref.kind must be url_query"));
    }
    let url = o.get("source_url").and_then(Value::as_str).unwrap_or("");
    let (scheme, rest) = url.split_once("://").ok_or_else(|| bad("source_url must be an absolute URL"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if scheme.is_empty() || authority.is_empty() || authority.contains('@') || url.chars().any(|c| c.is_control() || c == ' ') {
        return Err(bad("source_url must be an absolute URL without credentials"));
    }
    if o.get("query").is_some_and(|q| !q.is_object()) {
        return Err(bad("source_ref.query must be an object"));
    }
    if o.get("query").is_some_and(|q| q.get("cursor").is_some()) {
        return Err(bad("a persisted query must not contain a cursor"));
    }
    match o.get("version").map(|v| v["mode"].as_str().unwrap_or("")) {
        None | Some("live_head") => {}
        Some("fixed_revision") if o["version"].get("source_revision").is_some_and(Value::is_string) => {}
        _ => return Err(bad("source_ref.version must be live_head or fixed_revision with source_revision")),
    }
    match o.get("consistency").and_then(Value::as_str) {
        None | Some("best_effort") | Some("snapshot") => Ok(()),
        _ => Err(bad("consistency must be snapshot or best_effort")),
    }
}

/// A table's own display defaults (Table 内核与扩展 TODO E1, E3.1): what a table Block of it shows when it says nothing
/// itself — `layout`, `card` (the card definition), `form` (the record form) and `displays` (named display
/// definitions). Objects the clients read; the kernel keeps their size and shape only.
fn check_table_config(c: &Value) -> WsResult<()> {
    let o = c.as_object().ok_or_else(|| bad("table config must be an object"))?;
    check_keys(o, &["layout", "card", "form", "forms", "displays", "checkin", "order_source", "attachments", "related_todos", "tree_notice"], "table config")?;
    opt_text(o, "tree_notice", 1000)?;
    for k in ["layout", "form"] {
        if o.get(k).is_some_and(|l| !l.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 64)) {
            return Err(bad(format!("table config.{k} must be a name of 1-64 bytes")));
        }
    }
    for k in ["card", "checkin", "attachments", "order_source", "related_todos"] {
        if o.get(k).is_some_and(|v| !v.is_object()) {
            return Err(bad(format!("table config.{k} must be an object")));
        }
    }
    for k in ["forms", "displays"] {
        if let Some(list) = o.get(k) {
            let list = list.as_array().filter(|a| a.len() <= 32).ok_or_else(|| bad(format!("table config.{k} must be a list of at most 32 definitions")))?;
            let mut seen = BTreeSet::new();
            for d in list {
                let id = d.get("id").and_then(Value::as_str).filter(|id| is_valid_id(id)).ok_or_else(|| bad(format!("table config.{k}: every definition needs an id")))?;
                if !seen.insert(id) {
                    return Err(bad(format!("table config.{k}: id {id:?} is given twice")));
                }
            }
        }
    }
    if c.to_string().len() > 64 * 1024 {
        return Err(WsError::limit("table config is larger than 64 KiB"));
    }
    Ok(())
}

/// Validator class: primitive (`title_field_id` names a live text field, `data_mode` fixed); schema for `description` and the `url_query` reference.
fn validate_table_meta(p: &Planner, e: &mut EntityRow, before: Option<&EntityRow>) -> WsResult<()> {
    check_keys(&e.payload, &["title_field_id", "description", "data_mode", "source_ref", "source", "data_version", "tree", "base_date", "view", "config"], "table")?;
    opt_text(&e.payload, "description", 4000)?;
    // the shape of the two declarations (format 1.2); what they name is judged at admission (`table_schema`)
    for (key, normalize) in [(crate::tree::TREE_KEY, crate::tree::normalize_decl as fn(&Value) -> WsResult<Value>), (crate::reldate::BASE_DATE_KEY, crate::reldate::normalize_base_decl)] {
        match e.payload.get(key) {
            None => {}
            Some(Value::Null) => {
                e.payload.remove(key);
            }
            Some(v) => {
                let n = normalize(v)?;
                e.payload.insert(key.to_string(), n);
            }
        }
    }
    if let Some(s) = e.payload.get("source") {
        check_source(s)?;
        if e.payload.contains_key("source_ref") {
            return Err(bad("a table has either a Source or a URL query source_ref"));
        }
    }
    let mode = e.payload.get("data_mode").and_then(Value::as_str).unwrap_or("embedded").to_string();
    if let Some(b) = before {
        if b.payload.get("data_mode") != e.payload.get("data_mode") {
            return Err(WsError::invalid_op("data_mode cannot be changed"));
        }
    }
    match mode.as_str() {
        "embedded" => {
            if e.payload.contains_key("source_ref") {
                return Err(bad("source_ref is only valid with data_mode url_query"));
            }
            e.payload.remove("data_mode"); // default is omitted
        }
        "url_query" => check_query_reference(e.payload.get("source_ref").ok_or_else(|| bad("url_query table needs source_ref"))?)?,
        crate::tableview::MODE_VIEW => {
            for k in ["source_ref", "source", "data_version", crate::tree::TREE_KEY] {
                if e.payload.contains_key(k) {
                    return Err(bad(format!("a table without records (data_mode view) has no {k}")));
                }
            }
            if !e.payload.get(crate::tableview::VIEW_KEY).is_some_and(Value::is_object) {
                return Err(bad("a table without records (data_mode view) needs view.sql"));
            }
        }
        _ => return Err(bad("data_mode must be embedded, url_query or view")),
    }
    match e.payload.get(crate::tableview::VIEW_KEY) {
        None => {}
        Some(Value::Null) => {
            e.payload.remove(crate::tableview::VIEW_KEY);
        }
        Some(_) if mode == "url_query" => return Err(bad("a URL table has no view part")),
        Some(v) => {
            let n = crate::tableview::normalize(v, &mode)?;
            e.payload.insert(crate::tableview::VIEW_KEY.to_string(), n);
        }
    }
    match e.payload.get("config") {
        None => {}
        Some(Value::Null) => {
            e.payload.remove("config");
        }
        Some(c) => check_table_config(c)?,
    }
    if let Some(t) = e.payload.get("title_field_id") {
        let fid = t.as_str().ok_or_else(|| bad("title_field_id must be a string"))?;
        match p.ov.field(&e.entity_id, fid)? {
            Some(f) if f.alive() && f.def.ty == FieldType::Text => {}
            _ => return Err(bad("title_field_id must name an existing text field")),
        }
    }
    Ok(())
}

// ---- entry points used by the planner ----

thread_local! {
    static SCHEMA_RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times this thread entered `validate_schema` (a test hook, Q15: replay must leave it unchanged).
pub fn schema_validations() -> u64 {
    SCHEMA_RUNS.with(|c| c.get())
}

/// The primitive entry (D01 方案 C, Q15): the storage primitives' own shape and the references they hold — the
/// replay semantics. Runs on every path: admission, `ws.import`, a replica re-applying accepted operations. `before`
/// and `changed` are `None` for a new entity.
pub fn validate_primitive(p: &mut Planner, before: Option<&EntityRow>, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    if canonical_len(&Value::Object(e.payload.clone())) > MAX_PAYLOAD_BYTES {
        return Err(WsError::limit(format!("payload of {} exceeds {MAX_PAYLOAD_BYTES} bytes", e.entity_id)));
    }
    check_builtin_target(&e.type_id, &e.payload)?;
    let has = |k: &str| changed.is_none_or(|c| c.iter().any(|x| x == k));
    if matches!(e.type_id.as_str(), TYPE_CELL | TYPE_CONTAINER) && !p.env.import && !p.env.replay {
        if let Some(b) = before {
            if ["def_ref", "bindings", "on"].iter().any(|key| b.payload.get(*key) != e.payload.get(*key)) {
                p.require(&e.entity_id, Cap::Structure)?;
            }
        }
    }
    match e.type_id.as_str() {
        TYPE_CONTAINER => {
            container_primitive(p, e, before)?;
            if e.payload.get("kind").and_then(Value::as_str) == Some("root") {
                root_cover(p, e, before)?;
            }
            Ok(())
        }
        TYPE_CELL => {
            // a line and a box are different geometries over the same placement: one object never turns into the other
            if let Some(b) = before {
                let view_type = |r: &EntityRow| r.payload.get("view").and_then(|v| v.get("type")).cloned();
                if view_type(b) != view_type(e) && (is_connector(&b.type_id, &b.payload) || is_connector(&e.type_id, &e.payload)) {
                    return Err(WsError::invalid_op("view.type cannot change to or from connector"));
                }
            }
            if !p.env.import && has("slot") {
                if before.is_some() && !p.env.replay {
                    if let Some(edge) = p.ov.edge(&e.entity_id)? {
                        if p.ov.entity(&edge.parent_id)?.as_ref().is_some_and(is_wall) {
                            return Err(bad("use tree.move with the current struct_rev to change a wall slot"));
                        }
                    }
                }
                check_slot(p, e)?;
            }
            if let Some(on) = e.payload.get("on") {
                check_on_shape(on)?;
            }
            Ok(())
        }
        TYPE_ASSET => {
            // new content: the dimensions, poster and length of the old content do not describe it
            if let (Some(b), Some(c)) = (before, changed) {
                let has = |k: &str| c.iter().any(|x| x == k);
                if has("object_id") && b.payload.get("object_id") != e.payload.get("object_id") {
                    for key in ASSET_CONTENT_KEYS.iter().filter(|k| !has(k)) {
                        e.payload.remove(*key);
                    }
                }
            }
            check_data_version(p, e, before)?;
            validate_asset(p, e)
        }
        TYPE_TABLE => {
            // a URL table's query definition is local document state; its remote rows are not
            // so are the declarations every reader of the table follows: its tree and its base date
            if let Some(b) = before {
                let moved = |k: &str| has(k) && b.payload.get(k) != e.payload.get(k);
                if has("source_ref") || moved(crate::tree::TREE_KEY) || moved(crate::reldate::BASE_DATE_KEY) || moved(crate::tableview::VIEW_KEY) || moved("config") {
                    p.require(&e.entity_id, Cap::Structure)?;
                }
            }
            check_data_version(p, e, before)?;
            validate_table_meta(p, e, before)
        }
        TYPE_RICHTEXT if before.is_some() => {
            // a rich text's content is edited with richtext.* operations; its Source and data version are keys
            if changed.unwrap_or(&[]).iter().any(|k| k != "source" && k != "data_version") {
                return Err(WsError::invalid_op("rich text content is edited with richtext.* operations"));
            }
            if let Some(s) = e.payload.get("source") {
                check_source(s)?;
            }
            check_data_version(p, e, before)
        }
        TYPE_DIR => {
            if before.is_some() && has("members") {
                return Err(WsError::invalid_op("directory members change through dir.set_member / dir.remove_member / dir.replace"));
            }
            if before.is_some() && has("links") && !p.env.internal && !p.env.import && !p.env.replay {
                return Err(WsError::invalid_op("use dir.link to edit file metadata"));
            }
            if before.is_some_and(|old| crate::access::direct_grants_only(old) != crate::access::direct_grants_only(e)) {
                return Err(bad("directory privacy is fixed at creation"));
            }
            check_dir_mount(p, e, before)?;
            validate_dir(p, e)
        }
        TYPE_BLOCK_DEF => block_def_primitive(p, e, changed),
        TYPE_RECORD | TYPE_ANNOTATION | TYPE_WISH | TYPE_VIEWPORT | TYPE_SHOW_PATH | TYPE_RICHTEXT | TYPE_TASK | TYPE_RESPONSE | TYPE_RESULT => Ok(()),
        _ if before.is_some() => Err(WsError::invalid_op("this type has no keyed content")),
        _ => Ok(()),
    }
}

/// The business-Schema entry (D01 方案 C, Q15): value ranges, counts, configuration and placement rules of the
/// built-in types. Admission only (`PlanEnv.schema_checks`); replay never calls it.
pub fn validate_schema(p: &mut Planner, before: Option<&EntityRow>, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    SCHEMA_RUNS.with(|c| c.set(c.get() + 1));
    match e.type_id.as_str() {
        TYPE_TABLE => table_schema(p, before, e, changed),
        TYPE_CONTAINER => container_schema(e),
        TYPE_RECORD => validate_record(p, e, changed),
        TYPE_CELL => validate_cell(p, e, changed),
        TYPE_ANNOTATION => validate_annotation(p, e, before, changed),
        TYPE_WISH => validate_wish(p, e, changed),
        TYPE_BLOCK_DEF => block_def_schema(e),
        TYPE_VIEWPORT => validate_viewport(p, e, changed),
        TYPE_SHOW_PATH => validate_show_path(p, e, before, changed),
        TYPE_TASK | TYPE_RESPONSE | TYPE_RESULT => validate_session_entity(e),
        _ => Ok(()),
    }
}

/// Validator class: schema. A table: the standard-table rules, what its tree declaration names, and — noted for the end
/// of the Commit — a base date taken away (`standard::check_base_dates`).
fn table_schema(p: &mut Planner, before: Option<&EntityRow>, e: &EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    crate::standard::check_table(p, before, e, changed)?;
    let has = |k: &str| changed.is_none_or(|c| c.iter().any(|x| x == k));
    if has(crate::tree::TREE_KEY) && e.payload.contains_key(crate::tree::TREE_KEY) {
        crate::tree::check_decl(e, &p.ov.fields(&e.entity_id)?)?;
    }
    if before.is_some_and(crate::reldate::has_base) && !crate::reldate::has_base(e) {
        p.base_dropped.insert(e.entity_id.clone(), p.op_index);
    }
    Ok(())
}

/// Validator class: schema. The session entities (第四期规划 §5.2, Q07): only the shape and bounds; what a task means —
/// question identity, reuse, picking, claiming rules — belongs to the extension that wrote it (`ext`) and to the
/// session service that admits answers.
fn validate_session_entity(e: &EntityRow) -> WsResult<()> {
    let p = &e.payload;
    let principals = |key: &str, max: usize| -> WsResult<()> {
        match p.get(key) {
            None => Ok(()),
            Some(Value::Array(a)) if a.len() <= max && a.iter().all(|x| x.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 256)) => Ok(()),
            Some(_) => Err(bad(format!("{key} must be a list of at most {max} principals"))),
        }
    };
    let object = |key: &str, max: usize| -> WsResult<()> {
        match p.get(key) {
            None => Ok(()),
            Some(v) if v.is_object() && canonical_len(v) <= max => Ok(()),
            Some(_) => Err(bad(format!("{key} must be an object of at most {max} bytes"))),
        }
    };
    let any = |key: &str, max: usize| -> WsResult<()> {
        match p.get(key) {
            Some(v) if canonical_len(v) > max => Err(WsError::limit(format!("{key} is limited to {max} bytes"))),
            _ => Ok(()),
        }
    };
    let one_of = |key: &str, values: &[&str], required: bool| -> WsResult<()> {
        match p.get(key).and_then(Value::as_str) {
            Some(v) if values.contains(&v) => Ok(()),
            None if !required && p.get(key).is_none() => Ok(()),
            _ => Err(bad(format!("{key} must be one of {}", values.join(", ")))),
        }
    };
    let task_ref = || -> WsResult<()> {
        if !p.get("task_id").and_then(Value::as_str).is_some_and(crate::id::is_valid_id) {
            return Err(bad("task_id required"));
        }
        Ok(())
    };
    for k in ["created_at", "closed_at", "submitted_at", "claimed_at", "published_at", "reviewed_at"] {
        opt_text(p, k, 64)?;
    }
    match e.type_id.as_str() {
        TYPE_TASK => {
            check_keys(p, &["title", "question", "block_id", "mode", "slots", "state", "assigned", "revoked", "pick", "ext", "show_names", "created_at", "closed_at"], "task")?;
            opt_text(p, "title", 256)?;
            object("question", 4096)?;
            object("pick", 16 * 1024)?;
            object("ext", 16 * 1024)?;
            one_of("mode", &["open", "assigned", "claim"], true)?;
            one_of("state", &["open", "closed"], true)?;
            principals("assigned", 1000)?;
            principals("revoked", 1000)?;
            if let Some(b) = p.get("block_id") {
                if !b.as_str().is_some_and(crate::id::is_valid_id) {
                    return Err(bad("block_id must be an entity id"));
                }
            }
            match p.get("slots") {
                None => {}
                Some(v) if v.as_u64().is_some_and(|n| (1..=10_000).contains(&n)) => {}
                Some(_) => return Err(bad("slots is a count in 1…10000")),
            }
            if p.get("show_names").is_some_and(|v| !v.is_boolean()) {
                return Err(bad("show_names must be a boolean"));
            }
            Ok(())
        }
        TYPE_RESPONSE => {
            check_keys(p, &["task_id", "participant", "name", "level", "state", "content", "version", "submitted_at", "claimed_at", "late", "origin_session", "review", "reviewed_at", "readers"], "response")?;
            task_ref()?;
            if !p.get("participant").and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s.len() <= 256) {
                return Err(bad("participant required"));
            }
            opt_text(p, "name", 256)?;
            opt_text(p, "origin_session", 64)?;
            one_of("level", &["verified", "guest"], true)?;
            one_of("state", &["assigned", "claimed", "submitted", "invalid"], true)?;
            any("content", 64 * 1024)?;
            object("review", 16 * 1024)?;
            principals("readers", 32)?;
            if p.get("version").is_some_and(|v| v.as_u64().is_none()) {
                return Err(bad("version must be a count"));
            }
            if p.get("late").is_some_and(|v| !v.is_boolean()) {
                return Err(bad("late must be a boolean"));
            }
            Ok(())
        }
        _ => {
            check_keys(p, &["task_id", "title", "content", "published_at"], "result")?;
            task_ref()?;
            opt_text(p, "title", 256)?;
            any("content", 64 * 1024)
        }
    }
}

/// Both classes, the second only at admission.
fn validate_entity(p: &mut Planner, before: Option<&EntityRow>, e: &mut EntityRow, changed: Option<&[String]>) -> WsResult<()> {
    validate_primitive(p, before, e, changed)?;
    if !p.env.schema_checks && matches!(e.schema_id.as_deref(), Some(crate::standard::FOOTPRINT_SCHEMA | crate::standard::ORDER_SCHEMA)) {
        crate::standard::check_table(p, before, e, changed)?;
    }
    if p.env.schema_checks {
        validate_schema(p, before, e, changed)?;
    }
    Ok(())
}

/// Validator class: dispatch — the `TYPE_TABLE` branch is primitive (field ids and names unique, order keys), the rest
/// goes through `validate_primitive` / `validate_schema`.
/// Initialize a newly created entity of a known type from the caller's
/// payload. Returns the payload as recorded in history (replayable form).
pub fn init_entity(p: &mut Planner, row: &mut EntityRow, mut payload: JsonMap) -> WsResult<Value> {
    // primitive shape first (always): a JSON object of bounded size
    if canonical_len(&Value::Object(payload.clone())) > MAX_PAYLOAD_BYTES {
        return Err(WsError::limit(format!("payload of {} exceeds {MAX_PAYLOAD_BYTES} bytes", row.entity_id)));
    }
    check_builtin_target(&row.type_id, &payload)?;
    match row.type_id.as_str() {
        TYPE_RECORD => {
            check_keys(&payload, &["schema", "props", "source"], "record")?;
            let mut stored = Map::new();
            stored.insert("schema".into(), payload.remove("schema").ok_or_else(|| bad("record needs schema"))?);
            if let Some(s) = payload.remove("source") {
                check_source(&s)?;
                stored.insert("source".into(), s);
            }
            if let Some(props) = payload.remove("props") {
                for (k, v) in props.as_object().ok_or_else(|| bad("props must be an object"))? {
                    stored.insert(format!("p:{k}"), v.clone());
                }
            }
            row.payload = stored;
            validate_entity(p, None, row, None)?;
            return Ok(record_nested(&row.payload));
        }
        TYPE_ANNOTATION => {
            if payload.contains_key("author") && !p.env.internal {
                return Err(bad("author is set by the backend"));
            }
            let author = payload.remove("author");
            row.payload = payload;
            validate_entity(p, None, row, None)?;
            if let (Some(a), true) = (author, p.env.internal) {
                row.payload.insert("author".into(), a); // import keeps the original author
            }
        }
        TYPE_TABLE => {
            let fields = payload.remove("fields");
            let title = payload.remove("title_field_id");
            row.payload = payload;
            let mut prev: Option<String> = None;
            let mut recorded = Vec::new();
            for f in fields.as_ref().and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
                let mut o = f.as_object().cloned().ok_or_else(|| bad("field must be an object"))?;
                let order_key = match o.remove("order_key") {
                    Some(Value::String(k)) => {
                        check_order_key(&k)?;
                        k
                    }
                    None => order_key_between(prev.as_deref(), None)?,
                    Some(_) => return Err(bad("field order_key must be a string")),
                };
                let def = FieldDef::from_value(&Value::Object(o))?;
                if p.ov.field(&row.entity_id, &def.field_id)?.is_some() {
                    return Err(WsError::sub(Code::InvalidOperation, "ID_CONFLICT", format!("duplicate field_id {}", def.field_id)));
                }
                if p.ov.fields(&row.entity_id)?.iter().any(|x| x.def.name == def.name) {
                    return Err(WsError::sub(Code::InvalidOperation, "NAME_CONFLICT", format!("duplicate field name {}", def.name)));
                }
                let mut rec = def.to_value();
                rec["order_key"] = json!(order_key);
                recorded.push(rec);
                prev = Some(order_key.clone());
                p.ov.put_field(FieldRow {
                    source_id: row.entity_id.clone(),
                    field_id: def.field_id.clone(),
                    def,
                    order_key,
                    def_rev: p.seq(),
                    type_rev: p.seq(),
                    values_rev: 0,
                    deleted_seq: None,
                });
            }
            if recorded.iter().filter(|f| f["submitter"] == json!(true)).count() > 1 {
                return Err(bad("a table has at most one submitter field"));
            }
            if let Some(t) = title {
                row.payload.insert("title_field_id".into(), t);
            }
            validate_entity(p, None, row, None)?;
            row.key_revs.insert(MEMBERS_KEY.to_string(), 0);
            let mut out = row.payload.clone();
            if !recorded.is_empty() {
                out.insert("fields".into(), Value::Array(recorded));
            }
            return Ok(Value::Object(out));
        }
        TYPE_RICHTEXT => return crate::plan_richtext::create(p, row, payload),
        TYPE_DIR => {
            row.payload = payload;
            if !(p.env.internal || p.env.import || p.env.replay) {
                // what the writer creates is the writer's (目录控件 C1)
                for m in row.payload.get_mut("members").and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut()) {
                    if let Some(o) = m.as_object_mut().filter(|o| matches!(o.get("kind").and_then(Value::as_str), Some("file" | "folder"))) {
                        o.insert("added_by".into(), json!(p.env.principal));
                        if o["kind"] == "file" {
                            o.insert("added_at".into(), json!(p.env.now));
                        }
                    }
                }
            }
            validate_entity(p, None, row, None)?;
            let seq = p.seq();
            for name in row.payload.get("members").and_then(Value::as_object).map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
                row.key_revs.insert(format!("m:{name}"), seq);
            }
        }
        TYPE_CONTAINER | TYPE_CELL | TYPE_ASSET | TYPE_WISH | TYPE_BLOCK_DEF | TYPE_VIEWPORT | TYPE_SHOW_PATH | TYPE_TASK | TYPE_RESPONSE | TYPE_RESULT => {
            row.payload = payload;
            validate_entity(p, None, row, None)?;
        }
        _ => row.payload = payload,
    }
    Ok(Value::Object(row.payload.clone()))
}

/// A keyed payload never exceeds this many canonical bytes (a primitive constraint, D01).
pub const MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

/// Validator class: dispatch to the two entries (see README “Validator classes”).
/// Validate a keyed document after `set_keys`/`unset_keys` changed `changed`.
pub fn validate_update(p: &mut Planner, before: &EntityRow, e: &mut EntityRow, changed: &[String]) -> WsResult<()> {
    if before.payload.get("source").is_some_and(|s| s["kind"] == "builtin") && data_pending(before)
        && !has_source(e) && !p.env.internal && !p.env.import && !p.env.replay {
        return Err(bad("a contacts table needs a successful refresh before it can be kept as a local copy"));
    }
    validate_entity(p, Some(before), e, Some(changed))
}

pub const CHECKIN_IMAGE: &str = r#"{"key":"config","kind":"entity_prop","name":"checkin"}"#;

fn ref_edge(src: &str, selector: &str, kind: &str, reference: &Value) -> RefEdge {
    let mut edge = RefEdge::local(src, selector, kind, reference_entity_id(reference).unwrap_or(""));
    if let Some(ws) = reference.get("workspace_id").and_then(Value::as_str) {
        edge.dst_workspace_id = ws.to_string();
    }
    if let Some(o) = reference.get("version").and_then(|v| v.get("object_id")).and_then(Value::as_str) {
        edge.dst_object_id = o.to_string();
    }
    edge
}

/// The references held by an entity's keyed payload. (Table values, record
/// bodies and rich text references are maintained by their own planners.)
pub fn entity_refs(e: &EntityRow) -> WsResult<BTreeSet<RefEdge>> {
    let mut out = BTreeSet::new();
    // a wish's run logs may print what a reader of the wish cannot read: their own kind, read with `update` (D9)
    let logs: BTreeSet<&str> = if e.type_id == TYPE_WISH {
        let objects = crate::wish::history_objects(&e.payload);
        let plain: BTreeSet<&str> = objects.iter().filter(|(_, log)| !log).map(|(id, _)| *id).chain(text_of(e.payload.get("program").and_then(|p| p.get("source")))).collect();
        objects.iter().filter(|(id, log)| *log && !plain.contains(id)).map(|(id, _)| *id).collect()
    } else {
        BTreeSet::new()
    };
    for object_id in asset_object_ids(&e.type_id, &e.payload) {
        let mut edge = RefEdge::local(&e.entity_id, "", if logs.contains(object_id) { "log" } else { "asset" }, "");
        edge.dst_object_id = object_id.to_string();
        out.insert(edge);
    }
    // generation dependencies: result → each input it read, and result → the wish that produced it
    // (neither blocks deletion)
    if let Some(d) = &e.derived {
        for (i, input) in d.get("inputs").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let s = selector_string(&json!({ "kind": "derived_input", "index": i }));
            out.insert(ref_edge(&e.entity_id, &s, "derived", input));
        }
        if let Some(w) = d.get("wish_id").and_then(Value::as_str) {
            out.insert(RefEdge::local(&e.entity_id, "", "produced", w));
        }
    }
    match e.type_id.as_str() {
        TYPE_CELL => {
            if let Some(r) = e.payload.get("source_ref") {
                out.insert(ref_edge(&e.entity_id, "", "bind", r));
            }
            if let Some(d) = e.payload.get("def_ref") {
                out.insert(ref_edge(&e.entity_id, "", "def", d));
            }
            for (name, binding) in e.payload.get("bindings").and_then(Value::as_object).into_iter().flatten() {
                let s = selector_string(&json!({ "kind": "binding", "name": name }));
                for target in binding_targets(binding) {
                    out.insert(ref_edge(&e.entity_id, &s, "bind", target));
                }
            }
            // endpoint bindings: listed in relations, never blocking deletion (the line freezes instead, §6)
            if is_connector(&e.type_id, &e.payload) {
                for end in ["start", "end"] {
                    if let Some(id) = e.payload.get(end).and_then(|b| b.get("entity_id")).and_then(Value::as_str) {
                        let s = selector_string(&json!({ "kind": "connector_end", "end": end }));
                        out.insert(ref_edge(&e.entity_id, &s, "connector_endpoint", &json!({ "entity_id": id })));
                    }
                }
            }
        }
        TYPE_WISH => {
            for (i, input) in e.payload.get("inputs").and_then(Value::as_array).into_iter().flatten().enumerate() {
                let s = selector_string(&json!({ "kind": "wish_input", "index": i }));
                out.insert(ref_edge(&e.entity_id, &s, "input", input));
            }
        }
        TYPE_ANNOTATION => {
            if let Some(t) = e.payload.get("target") {
                out.insert(ref_edge(&e.entity_id, "", "anchor", t));
            }
            if let Some(v) = e.payload.get("image_ref") {
                out.insert(ref_edge(&e.entity_id, "image_ref", "value_link", v));
            }
            if let Some(v) = e.payload.get("resolution").and_then(|r| r.get("ref")) {
                out.insert(ref_edge(&e.entity_id, "resolution", "value_link", v));
            }
            for option in e.payload.get("poll").and_then(|p| p["options"].as_array()).into_iter().flatten() {
                if let Some(v) = option.get("ref") {
                    out.insert(ref_edge(&e.entity_id, &format!("poll:{}", option["id"]), "value_link", v));
                }
            }
        }
        // presentation references never block deletion: a gone target leaves a dangling step (third phase §6.2)
        TYPE_VIEWPORT => {
            if let Some(id) = e.payload.get("surface_ref").and_then(|r| r.get("entity_id")).and_then(Value::as_str) {
                out.insert(RefEdge::local(&e.entity_id, "", "show_surface", id));
            }
        }
        TYPE_SHOW_PATH => {
            for step in e.payload.get("steps").and_then(Value::as_array).into_iter().flatten() {
                let (Some(id), Some(target)) = (step.get("id").and_then(Value::as_str), step.get("target").and_then(|t| t.get("entity_id")).and_then(Value::as_str)) else { continue };
                let s = selector_string(&json!({ "kind": "step", "id": id }));
                out.insert(RefEdge::local(&e.entity_id, &s, "show_target", target));
            }
        }
        TYPE_RECORD => {
            if let Ok(schema) = record_schema(&e.payload) {
                for (key, def) in schema {
                    if def.ty == FieldType::ObjectRef {
                        if let Some(v) = e.payload.get(&format!("p:{key}")).filter(|v| v.is_object()) {
                            let s = selector_string(&json!({ "kind": "doc_key", "key": format!("p:{key}") }));
                            out.insert(ref_edge(&e.entity_id, &s, "value", v));
                        }
                    }
                }
            }
        }
        TYPE_TABLE => {
            if let Some(q) = e.payload.get("source_ref") {
                let mut edge = RefEdge::local(&e.entity_id, "", "bind", "");
                edge.dst_query_json = crate::canonical::canonical_json(q)?;
                out.insert(edge);
            }
            for (alias, id) in crate::tableview::bound_tables(e) {
                let s = selector_string(&json!({ "kind": "view_table", "alias": alias }));
                out.insert(RefEdge::local(&e.entity_id, &s, "bind", &id));
            }
            if let Some(defaults) = e.payload.get("config").and_then(|c| c.get("checkin")) {
                let stations = defaults["by_title"].as_object().into_iter().flat_map(|m| m.values());
                for style in std::iter::once(defaults).chain(stations) {
                    for image in [&style["cover"], &style["motif"]] {
                        if image.get("workspace_id").is_none() && image.get("selector").is_none() {
                            if let Some(id) = image["entity_id"].as_str().filter(|id| is_valid_id(id)) {
                                out.insert(RefEdge::local(&e.entity_id, CHECKIN_IMAGE, "value_link", id));
                            }
                        }
                    }
                }
            }
        }
        TYPE_DIR => dir_refs(e, &mut out),
        // the source snapshot a build produced: kept alive while the definition names it (扩展控件 P0); the
        // definitions a composite builds on (P1, Q16)
        TYPE_BLOCK_DEF => {
            if let Some(id) = e.payload.get("source_dir").and_then(|d| d.get("entity_id")).and_then(Value::as_str) {
                out.insert(RefEdge::local(&e.entity_id, "", "def_source", id));
            }
            for (i, d) in e.payload.get("deps").and_then(Value::as_array).into_iter().flatten().enumerate() {
                if let Some(id) = d.get("entity_id").and_then(Value::as_str) {
                    let s = selector_string(&json!({ "kind": "doc_key", "key": format!("deps/{i}") }));
                    out.insert(RefEdge::local(&e.entity_id, &s, "def_dep", id));
                }
            }
        }
        // a composite instance: its definition and its named data inputs, as on a Cell
        TYPE_CONTAINER => {
            if let Some(theme) = crate::theme::theme(e) {
                for id in crate::theme::art_ids(theme) {
                    out.insert(RefEdge::local(&e.entity_id, crate::theme::SELECTOR, "value", id));
                }
            }
            if let Some(d) = e.payload.get("def_ref") {
                out.insert(ref_edge(&e.entity_id, "", "def", d));
            }
            for (name, binding) in e.payload.get("bindings").and_then(Value::as_object).into_iter().flatten() {
                let s = selector_string(&json!({ "kind": "binding", "name": name }));
                for target in binding_targets(binding) {
                    out.insert(ref_edge(&e.entity_id, &s, "bind", target));
                }
            }
        }
        _ => {}
    }
    Ok(out)
}

fn text_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
}

/// The stored content objects an entity's payload names: an AssetRef's file and its poster, a Block snapshot, a wish program
/// and the objects of its run records, the Workspace's cover (the root's settings).
pub fn asset_object_ids<'a>(type_id: &str, payload: &'a JsonMap) -> Vec<&'a str> {
    let text = |v: Option<&'a Value>| v.and_then(Value::as_str);
    match type_id {
        TYPE_ASSET => [text(payload.get("object_id")), text(payload.get("poster"))].into_iter().flatten().collect(),
        TYPE_CELL => text(payload.get("config").and_then(|c| c.get("snapshot")).and_then(|s| s.get("object_id"))).into_iter().collect(),
        TYPE_WISH => text(payload.get("program").and_then(|p| p.get("source"))).into_iter().chain(crate::wish::history_objects(payload).into_iter().map(|(id, _)| id)).collect(),
        TYPE_CONTAINER if text(payload.get("kind")) == Some("root") => text(payload.get("config").and_then(|c| c.get("cover")).and_then(|c| c.get("object_id"))).into_iter().collect(),
        _ => vec![],
    }
}

pub fn value_ref_edge(source_id: &str, record_id: &str, field: &FieldDef, reference: &Value) -> RefEdge {
    let s = selector_string(&json!({ "kind": "table_cell", "record_id": record_id, "field_id": field.field_id }));
    ref_edge(source_id, &s, if field.ref_purpose.is_some() { "value_link" } else { "value" }, reference)
}

pub fn body_ref_edge(source_id: &str, record_id: &str, body_entity_id: &str) -> RefEdge {
    let s = selector_string(&json!({ "kind": "table_record", "record_id": record_id }));
    RefEdge::local(source_id, &s, "body", body_entity_id)
}

/// `kind` is the rich text's own word: `embed` (object_embed, strong), `image` (image, strong) or `link` (object_link, weak).
pub fn richtext_ref_edge(entity_id: &str, block_id: &str, kind: &str, reference: &Value) -> RefEdge {
    let s = selector_string(&json!({ "kind": "richtext_block", "block_id": block_id }));
    ref_edge(entity_id, &s, if kind == "link" { "object_link" } else { "embed" }, reference)
}
