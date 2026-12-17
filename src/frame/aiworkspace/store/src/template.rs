//! Workspace templates (扩展控件 P3, Q32; README “Workspace templates”): a template is one `materialize` of chosen
//! content — Surfaces with what their Blocks reference, the control definitions they use, chosen data — carried in a
//! control package as `templates/<id>/{snapshot.json, objects/, chunks/}`. It is loaded as a new Workspace (ids kept:
//! the snapshot is a whole Workspace of its own), or its Surfaces are added under a folder of an existing Workspace
//! (ids remapped from a seed, as `tree.clone` does).

mod instance;
mod migration;
mod theme_import;

use crate::ext::{content_digest, EXTENSIONS_FOLDER};
use crate::workspace::{random_id, Caller, CommitOpts, Workspace};
use aiworkspace_core::access::{Access, Cap};
use aiworkspace_core::theme;
use aiworkspace_core::canonical::{obj_id_from_filename, obj_id_to_filename, parse_strict};
use aiworkspace_core::materialize::{load_ops, materialize_template_with_stamps, ObjectSource};
use aiworkspace_core::model::*;
use aiworkspace_core::naming::{self, Base, Sibling};
use aiworkspace_core::order_key::order_key_between;
use aiworkspace_core::plan::clone_id;
use aiworkspace_core::types::{ident_string, is_url_table, CHECKIN_IMAGE, SOURCE_TYPES};
use aiworkspace_core::{Code, WsError, WsResult};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Where a template being added comes from (M18, S3): its package and version in the library, and whether its package's
/// risk level lets the HTML controls it brings be trusted without the caller managing them.
pub struct TemplateSource<'a> {
    pub pkg_id: &'a str,
    pub version: &'a str,
    pub vouch_html: bool,
}

/// `snapshot.json` `format`.
pub const SNAPSHOT_FORMAT: &str = "aiws-template/1";
/// `templates/<id>/permissions.json { format, design }`: the template's permission design (权限需求 R11).
pub const PERMISSIONS_FORMAT: &str = "aiws-permissions/1";
const PARAM_TYPES: &[&str] = &["string", "number", "boolean"];
/// A template's `meta`: any JSON object of at most this many bytes (its JSON text).
pub const MAX_META_BYTES: usize = 4096;

fn meta_ok(v: &Value) -> bool {
    v.is_object() && v.to_string().len() <= MAX_META_BYTES
}

fn invalid(detail: impl Into<String>) -> WsError {
    WsError::new(Code::LibraryPackageInvalid, detail)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupRule {
    when: String,
    equals: Value,
    #[serde(default)]
    omit_cells: Vec<String>,
    #[serde(default)]
    omit_fields: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    defaults: BTreeMap<String, BTreeMap<String, String>>,
}

fn prune_form(items: &mut Vec<Value>, omitted: &BTreeSet<String>) {
    items.retain_mut(|item| {
        if let Some(id) = item.as_str() {
            return !omitted.contains(id);
        }
        match item.get_mut("fields") {
            Some(Value::Array(group)) => {
                prune_form(group, omitted);
                !group.is_empty()
            }
            Some(Value::Object(editor)) => !editor.values().filter_map(Value::as_str).any(|id| omitted.contains(id)),
            _ => true,
        }
    });
}

fn prune_mappings(config: &mut Value, omitted: &BTreeSet<String>) {
    for name in ["card", "order_source"] {
        if let Some(mapping) = config.get_mut(name).and_then(Value::as_object_mut) {
            mapping.retain(|key, value| {
                matches!(key.as_str(), "mode" | "style" | "action" | "common" | "appearance")
                    || value.as_str().is_none_or(|id| !omitted.contains(id))
            });
        }
    }
    for display in config.get_mut("displays").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(options) = display.get_mut("config") {
            prune_mappings(options, omitted);
        }
    }
}

fn setup_ops(ctx: &dyn ReadCtx, setup: &Value, data: &Value, ops: &mut Vec<Value>) -> WsResult<()> {
    let rules: Vec<SetupRule> = serde_json::from_value(setup.clone()).map_err(|e| invalid(format!("meta.setup: {e}")))?;
    let mut omitted = BTreeMap::<String, BTreeSet<String>>::new();
    let valid_pointer = |s: &str| !s.is_empty() && crate::scene::is_pointer(s);
    for rule in rules {
        if !valid_pointer(&rule.when) || rule.equals.is_object() || rule.equals.is_array() || rule.defaults.values().flat_map(|d| d.values()).any(|p| !valid_pointer(p)) {
            return Err(invalid("meta.setup: expected data pointers and a scalar comparison"));
        }
        if data.pointer(&rule.when) != Some(&rule.equals) {
            continue;
        }
        for id in rule.omit_cells {
            let cell = ctx.entity(&id)?.filter(|e| e.alive() && e.type_id == TYPE_CELL).ok_or_else(|| invalid(format!("meta.setup: {id} is not a cell")))?;
            ops.push(json!({"op":"entity.delete", "entity_id":id, "subtree":"reject_if_children", "expect":{"rev":cell.life_rev}}));
        }
        for (table, ids) in rule.omit_fields {
            omitted.entry(table).or_default().extend(ids);
        }
        for (table, fields) in rule.defaults {
            for (id, pointer) in fields {
                let Some(value) = data.pointer(&pointer) else { continue };
                if !(value.is_string() || value.is_boolean() || value.is_number()) {
                    return Err(invalid(format!("meta.setup: {pointer} must supply a scalar default")));
                }
                let field = ctx.field(&table, &id)?.filter(FieldRow::alive).ok_or_else(|| invalid(format!("meta.setup: unknown field {table}.{id}")))?;
                ops.push(json!({"op":"table.update_field", "source_id":table, "field_id":id, "changes":{"default":value}, "expect":{"rev":field.def_rev}}));
            }
        }
    }
    for (table, ids) in omitted {
        let source = ctx.entity(&table)?.filter(|e| e.alive() && e.type_id == TYPE_TABLE).ok_or_else(|| invalid(format!("meta.setup: {table} is not a table")))?;
        let primary = aiworkspace_core::types::source_def(&source).and_then(|d| d["primary_key"].as_array());
        for id in &ids {
            let field = ctx.field(&table, id)?.filter(FieldRow::alive).ok_or_else(|| invalid(format!("meta.setup: unknown field {table}.{id}")))?;
            if field.def.required || field.def.unique || field.def.submitter || source.payload.get("title_field_id").and_then(Value::as_str) == Some(id) || primary.is_some_and(|keys| keys.iter().any(|k| k == id)) {
                return Err(invalid(format!("meta.setup: {table}.{id} is not an optional field")));
            }
            ops.push(json!({"op":"table.delete_field", "source_id":table, "field_id":id, "expect":{"rev":field.def_rev}}));
        }
        let Some(mut config) = source.payload.get("config").cloned() else { continue };
        prune_mappings(&mut config, &ids);
        for form in config.get_mut("forms").and_then(Value::as_array_mut).into_iter().flatten() {
            for usage in ["fields", "create", "edit", "detail"] {
                if let Some(items) = form.get_mut(usage).and_then(Value::as_array_mut) {
                    prune_form(items, &ids);
                }
            }
        }
        if source.payload.get("config") != Some(&config) {
            ops.push(json!({"op":"entity.set_keys", "entity_id":table, "keys":[{"key":"config", "value":config, "expect":{"rev":source.key_rev("config")}}]}));
        }
    }
    Ok(())
}

/// A template id: `[a-z0-9][a-z0-9-]{0,63}`.
pub fn is_template_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// The group ids of a permission design (`{ groups: [{ group_id, … }], … }`).
pub fn design_groups(design: &Value) -> BTreeSet<String> {
    design["groups"].as_array().into_iter().flatten().filter_map(|g| g["group_id"].as_str()).map(str::to_string).collect()
}

/// `params { <k>: { type, title?, default? } }` of a template.
pub fn check_params(v: &Value) -> WsResult<()> {
    let o = v.as_object().filter(|o| o.len() <= 32).ok_or_else(|| WsError::invalid_op("params: at most 32 { type, title?, default? }"))?;
    for (k, p) in o {
        let ty = p.get("type").and_then(Value::as_str).filter(|t| PARAM_TYPES.contains(t));
        let ok = aiworkspace_core::types::is_binding_name(k)
            && ty.is_some()
            && p.as_object().is_some_and(|po| po.keys().all(|x| matches!(x.as_str(), "type" | "title" | "default")))
            && p.get("title").is_none_or(|t| t.as_str().is_some_and(|t| t.chars().count() <= 256))
            && p.get("default").is_none_or(|d| match ty {
                Some("string") => d.is_string(),
                Some("number") => d.is_number(),
                _ => d.is_boolean(),
            });
        if !ok {
            return Err(WsError::invalid_op(format!("params.{k}: a name [a-z][a-z0-9_]{{0,31}} with {{ type: string | number | boolean, title?, default? }}")));
        }
    }
    Ok(())
}

/// The keys a placeholder is replaced in: titles, Cell and container `config`, record properties, a wish's prompt and
/// knowledge. A rich text's words are replaced block by block (`Fill::rich_text`).
fn substitutable(type_id: &str, key: &str) -> bool {
    match type_id {
        TYPE_RICHTEXT => false,
        TYPE_CELL | TYPE_CONTAINER if key == "config" => true,
        TYPE_RECORD if key.starts_with("p:") => true,
        TYPE_WISH if matches!(key, "prompt" | "knowledge") => true,
        _ => key == "title",
    }
}

/// The value `{{params.<k>}}` stands for: the given one, else the declared default, else an empty text.
fn param_value(k: &str, given: &Map<String, Value>, declared: &Map<String, Value>) -> Value {
    given.get(k).cloned().or_else(|| declared.get(k).and_then(|d| d.get("default")).cloned()).unwrap_or(json!(""))
}

/// What a template's placeholders are filled from: `{{params.<k>}}` from the given and declared parameters,
/// `{{data:<JSON Pointer>}}` from the data of a scene template (场景模板 schema TODO §3.4; without data it stays).
pub struct Fill<'a> {
    pub given: &'a Map<String, Value>,
    pub declared: &'a Map<String, Value>,
    pub data: Option<&'a Value>,
}

const PARAMS_OPEN: &str = "{{params.";
const DATA_OPEN: &str = "{{data:";

impl Fill<'_> {
    /// Does `t` hold a placeholder this fill replaces?
    pub fn holds(&self, t: &str) -> bool {
        t.contains(PARAMS_OPEN) || (self.data.is_some() && t.contains(DATA_OPEN))
    }

    fn value(&self, open: &str, inner: &str) -> Value {
        if open == PARAMS_OPEN {
            return param_value(inner.trim(), self.given, self.declared);
        }
        self.data.and_then(|d| d.pointer(inner.trim())).cloned().unwrap_or(json!(""))
    }

    fn next<'t>(&self, t: &'t str) -> Option<(usize, &'static str)> {
        let p = t.find(PARAMS_OPEN).map(|i| (i, PARAMS_OPEN));
        let d = self.data.and(t.find(DATA_OPEN)).map(|i| (i, DATA_OPEN));
        match (p, d) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        }
    }

    /// `v` with every placeholder replaced; a string that is exactly one placeholder takes the value's type.
    pub fn apply(&self, v: &Value) -> Value {
        match v {
            Value::String(t) if self.holds(t) => {
                let trimmed = t.trim();
                for open in [PARAMS_OPEN, DATA_OPEN] {
                    if open == DATA_OPEN && self.data.is_none() {
                        continue;
                    }
                    if let Some(k) = trimmed.strip_prefix(open).and_then(|r| r.strip_suffix("}}")).filter(|k| !k.contains("}}")) {
                        return self.value(open, k);
                    }
                }
                Value::String(self.text(t))
            }
            Value::Array(a) => Value::Array(a.iter().map(|x| self.apply(x)).collect()),
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), self.apply(x))).collect()),
            other => other.clone(),
        }
    }

    /// The value of a payload key: text stays text, only in a `config` does a whole placeholder take the value's type.
    fn key(&self, key: &str, v: &Value) -> Value {
        match v {
            Value::String(t) if key != "config" => json!(self.text(t)),
            _ => self.apply(v),
        }
    }

    /// `t` with every placeholder replaced by its value as text.
    fn text(&self, t: &str) -> String {
        let mut out = String::new();
        let mut rest = t;
        while let Some((i, open)) = self.next(rest) {
            out.push_str(&rest[..i]);
            let tail = &rest[i + open.len()..];
            let Some(end) = tail.find("}}") else {
                out.push_str(&rest[i..]);
                return out;
            };
            match self.value(open, &tail[..end]) {
                Value::String(s) => out.push_str(&s),
                other => out.push_str(&other.to_string()),
            }
            rest = &tail[end + 2..];
        }
        out.push_str(rest);
        out
    }

    /// A rich text node (a document, a block) with the placeholders of its words replaced, or `None` when it holds none.
    /// Only text nodes change, each on its own: a placeholder half of which is bold is two of them and stays. A text
    /// left empty is dropped when the node is canonicalized.
    pub fn rich_text(&self, node: &Value) -> Option<Value> {
        if node["type"] == "text" {
            let t = node["text"].as_str().filter(|t| self.holds(t))?;
            let mut out = node.clone();
            out["text"] = json!(self.text(t));
            return Some(out);
        }
        let content = node["content"].as_array()?;
        let next: Vec<Option<Value>> = content.iter().map(|c| self.rich_text(c)).collect();
        if next.iter().all(Option::is_none) {
            return None;
        }
        let mut out = node.clone();
        out["content"] = content.iter().zip(next).map(|(old, new)| new.unwrap_or_else(|| old.clone())).collect();
        Some(out)
    }
}

/// The name of an entity whose name holds a placeholder, or `None` when it stays: one following the title follows the
/// filled title, another is filled itself (the counter name of its type when nothing is left).
fn filled_name(fill: &Fill, type_id: &str, name: Option<&str>, before: &Map<String, Value>, after: &Map<String, Value>) -> Option<Base> {
    let name = name.filter(|n| fill.holds(n))?;
    if naming::follows(Some(name), &naming::base_of(type_id, before)) {
        return Some(naming::base_of(type_id, after));
    }
    Some(naming::slug(&fill.text(name)).map_or_else(|| Base::Counter(naming::counter_prefix(type_id, after)), Base::Title))
}

/// The fields of a table whose name holds a placeholder, by id with the filled name: unique among the table's fields,
/// the field's id when nothing is left.
fn filled_fields<'a>(fill: &Fill, fields: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<(&'a str, String)> {
    let (holding, kept): (Vec<_>, Vec<_>) = fields.partition(|(_, name)| fill.holds(name));
    let mut taken: BTreeSet<String> = kept.iter().map(|(_, name)| name.to_string()).collect();
    holding.into_iter().map(|(id, name)| {
        let text: String = fill.text(name).trim().chars().take(120).collect();
        let base = if text.is_empty() { id.to_string() } else { text };
        let name = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") }).find(|n| !taken.contains(n)).expect("a free number");
        taken.insert(name.clone());
        (id, name)
    }).collect()
}

/// The parameters a creation hands over, against the template's `params` (场景模板 schema TODO S9): every name declared,
/// every value of its declared type. Refused with each problem (`/<name>`, `additionalProperties` | `type`).
pub fn check_given(declared: &Map<String, Value>, given: &Map<String, Value>) -> WsResult<()> {
    let mut problems = Vec::new();
    for (k, v) in given {
        let Some(d) = declared.get(k) else {
            problems.push(crate::scene::problem(&format!("/{k}"), "additionalProperties", &format!("the template has no parameter {k}")));
            continue;
        };
        let ty = d.get("type").and_then(Value::as_str).unwrap_or("string");
        let ok = match ty {
            "number" => v.is_number(),
            "boolean" => v.is_boolean(),
            _ => v.is_string(),
        };
        if !ok {
            problems.push(crate::scene::problem(&format!("/{k}"), "type", &format!("{k} is a {ty}")));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    let names: Vec<&str> = problems.iter().filter_map(|p| p["pointer"].as_str()).collect();
    let detail = format!("params: {} (declared: {})", names.join(", "), declared.keys().cloned().collect::<Vec<_>>().join(", "));
    Err(WsError::sub(Code::InvalidSchema, "TEMPLATE_PARAMS_INVALID", detail).with_data(json!({ "problems": problems })))
}

/// One template of a bundle, checked: its manifest item and its files by name relative to `templates/<id>/`.
pub struct TemplateFiles {
    pub item: Value,
    pub files: BTreeMap<String, Vec<u8>>,
}

impl TemplateFiles {
    /// The content root its snapshot names.
    pub fn content_root(&self) -> WsResult<String> {
        let snap: Value = serde_json::from_slice(self.files.get("snapshot.json").ok_or_else(|| invalid("snapshot.json missing"))?).map_err(|e| invalid(format!("snapshot.json: {e}")))?;
        if snap["format"] != json!(SNAPSHOT_FORMAT) {
            return Err(invalid(format!("snapshot.json: format must be {SNAPSHOT_FORMAT}")));
        }
        snap["content_root"].as_str().map(str::to_string).ok_or_else(|| invalid("snapshot.json: content_root missing"))
    }

    /// Put its NamedObjects and chunks into `store` (each verified against its name): what `load_workspace` reads.
    /// The template's permission design, if it carries one.
    pub fn permission_design(&self) -> WsResult<Option<Value>> {
        let Some(b) = self.files.get("permissions.json") else { return Ok(None) };
        let v: Value = serde_json::from_slice(b).map_err(|e| invalid(format!("permissions.json: {e}")))?;
        if v["format"] != json!(PERMISSIONS_FORMAT) || !v["design"].is_object() {
            return Err(invalid(format!("permissions.json: format must be {PERMISSIONS_FORMAT} with a design")));
        }
        Ok(Some(v["design"].clone()))
    }

    /// The groups of its permission design (what a group binding may name).
    pub fn design_groups(&self) -> WsResult<BTreeSet<String>> {
        Ok(self.permission_design()?.map(|d| design_groups(&d)).unwrap_or_default())
    }

    /// The schema documents it carries over the system's (场景模板 schema TODO §3.1).
    pub fn schemas(&self) -> WsResult<crate::scene::Schemas> {
        crate::scene::Schemas::of_template(&self.files).map_err(invalid)
    }

    pub fn load_into(&self, store: &crate::objects::ObjectStore) -> WsResult<()> {
        for (name, bytes) in &self.files {
            if let Some(f) = name.strip_prefix("objects/") {
                let id = obj_id_from_filename(f).ok_or_else(|| invalid(format!("bad object file name {f}")))?;
                store.put_verified(&id, std::str::from_utf8(bytes).map_err(|_| invalid(format!("{name} is not UTF-8")))?).map_err(|e| invalid(format!("{name}: {}", e.detail)))?;
            } else if let Some(f) = name.strip_prefix("chunks/") {
                let id = obj_id_from_filename(f).ok_or_else(|| invalid(format!("bad chunk file name {f}")))?;
                store.put_chunk_verified(&id, bytes).map_err(|e| invalid(format!("{name}: {}", e.detail)))?;
            }
        }
        Ok(())
    }
}

/// Check the `workspace_templates` of a bundle (README “Workspace templates”): each item's shape, its digest over the
/// files under `templates/<id>/`, the snapshot naming a content root whose object is present, and `requires.controls`
/// among `controls` (the manifest's identities). Answers each template with its files.
pub fn verify_templates(items: &[Value], files: &BTreeMap<String, Vec<u8>>, controls: &[&str], manifest_version: u64) -> WsResult<Vec<TemplateFiles>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for t in items {
        let o = t.as_object().ok_or_else(|| invalid("a workspace_templates entry is an object"))?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "id" | "title" | "description" | "snapshot" | "digest" | "requires" | "params" | "reset" | "meta" | "category" | "data")) {
            return Err(invalid(format!("workspace_templates: unknown key {k}")));
        }
        if o.contains_key("data") && (manifest_version < 7 || o.get("category").and_then(Value::as_str) != Some("workspace")) {
            return Err(invalid(format!("template {}: data needs manifest_version 7 and category workspace", o.get("id").and_then(Value::as_str).unwrap_or("?"))));
        }
        match (o.get("category"), manifest_version >= 6) {
            (None, false) => {}
            (Some(c), true) if c.as_str().is_some_and(|c| crate::library::TEMPLATE_CATEGORIES.contains(&c)) => {}
            (None, true) | (Some(_), true) => return Err(invalid(format!("template {}: category is one of {} (manifest_version 6)", o.get("id").and_then(Value::as_str).unwrap_or("?"), crate::library::TEMPLATE_CATEGORIES.join(", ")))),
            (Some(_), false) => return Err(invalid("workspace_templates: category needs manifest_version 6")),
        }
        let id = o.get("id").and_then(Value::as_str).filter(|i| is_template_id(i)).ok_or_else(|| invalid("a template id is [a-z0-9][a-z0-9-]{0,63}"))?;
        if !seen.insert(id.to_string()) {
            return Err(invalid(format!("template {id} is listed twice")));
        }
        if !o.get("title").and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s.chars().count() <= 256) || o.get("description").is_some_and(|d| !d.as_str().is_some_and(|d| d.chars().count() <= 4000)) {
            return Err(invalid(format!("template {id}: title 1…256 characters, description at most 4000")));
        }
        let dir = format!("templates/{id}/");
        if o.get("snapshot").and_then(Value::as_str) != Some(format!("{dir}snapshot.json").as_str()) {
            return Err(invalid(format!("template {id}: snapshot must be {dir}snapshot.json")));
        }
        if let Some(p) = o.get("params") {
            check_params(p).map_err(|e| invalid(format!("template {id}: {}", e.detail)))?;
        }
        if o.get("meta").is_some_and(|m| !meta_ok(m)) {
            return Err(invalid(format!("template {id}: meta is a JSON object of at most {MAX_META_BYTES} bytes")));
        }
        let reset_ok = o.get("reset").is_none_or(|r| {
            r.as_object().is_some_and(|ro| ro.keys().all(|k| k == "tables")) && r.get("tables").is_none_or(|t| t.as_array().is_some_and(|a| a.len() <= 64 && a.iter().all(|x| x.as_str().is_some_and(aiworkspace_core::id::is_valid_id))))
        });
        if !reset_ok {
            return Err(invalid(format!("template {id}: reset is {{ tables: [entity ids] }}")));
        }
        let requires = o.get("requires").and_then(Value::as_object).ok_or_else(|| invalid(format!("template {id}: requires {{ controls, host_api? }} required")))?;
        for c in requires.get("controls").and_then(Value::as_array).ok_or_else(|| invalid(format!("template {id}: requires.controls required")))? {
            if !c.as_str().is_some_and(|c| controls.contains(&c)) {
                return Err(invalid(format!("template {id} requires {c}, which the package does not carry")));
            }
        }
        let mine: BTreeMap<String, Vec<u8>> = files.range(dir.clone()..).take_while(|(p, _)| p.starts_with(&dir)).map(|(p, b)| (p[dir.len()..].to_string(), b.clone())).collect();
        let digest = content_digest(mine.iter().map(|(n, b)| (n.as_str(), b.as_slice())));
        if o.get("digest").and_then(Value::as_str) != Some(digest.as_str()) {
            return Err(invalid(format!("{dir}: the files do not match the template digest (tampered or incomplete)")));
        }
        if let Some(n) = mine.keys().find(|n| *n != "snapshot.json" && *n != "permissions.json" && !n.starts_with("objects/") && !n.starts_with("chunks/") && !crate::scene::is_document_file(n)) {
            return Err(invalid(format!("{dir}{n} is neither the snapshot, the permission design, a schema document, an object nor a chunk")));
        }
        let tf = TemplateFiles { item: t.clone(), files: mine };
        let root = tf.content_root()?;
        let root_file = format!("objects/{}", obj_id_to_filename(&root).ok_or_else(|| invalid(format!("template {id}: bad content root")))?);
        if !tf.files.contains_key(&root_file) {
            return Err(invalid(format!("template {id}: its content root is not among its objects")));
        }
        // a scene template (manifest 7): its schema and what it uses are here or the system's, final versions by ObjId,
        // its bindings name groups of its permission design (场景模板 schema TODO S7)
        if let Some(d) = o.get("data") {
            let schemas = tf.schemas().map_err(|e| invalid(format!("template {id}: {}", e.detail)))?;
            crate::scene::check_declaration(d, &schemas, &tf.design_groups()?).map_err(|e| invalid(format!("template {id}: {e}")))?;
        }
        out.push(tf);
    }
    Ok(out)
}

/// Reference kinds a template follows: what an import would refuse to leave dangling (strong local references).
fn follows(r: &RefEdge) -> bool {
    r.blocks_delete() && r.dst_workspace_id.is_empty() && !r.dst_entity_id.is_empty()
}

impl Workspace {
    /// `ext.export_template { surfaces, data?, template: { id, title, description?, params?, reset?, meta?, category? } }` (README “Workspace
    /// templates”): the template's manifest item, the control definitions it needs (`controls`: entity ids, for the
    /// package) and its files (`templates/<id>/…`) by bundle path.
    /// The fourth part: permission entries left behind because their resource is not in the template (reported, §4.3).
    pub fn ext_export_template(&self, caller: &Caller, surfaces: &[String], data: &[String], spec: &Value) -> WsResult<(Value, Vec<String>, BTreeMap<String, Vec<u8>>, Vec<Value>)> {
        let access = self.require_ws_any(caller)?;
        let id = spec.get("id").and_then(Value::as_str).filter(|i| is_template_id(i)).ok_or_else(|| WsError::invalid_op("template.id: [a-z0-9][a-z0-9-]{0,63}"))?;
        let title = spec.get("title").and_then(Value::as_str).filter(|t| !t.is_empty() && t.chars().count() <= 256).ok_or_else(|| WsError::invalid_op("template.title: 1…256 characters"))?;
        if let Some(k) = spec.as_object().into_iter().flatten().map(|(k, _)| k).find(|k| !matches!(k.as_str(), "id" | "title" | "description" | "params" | "reset" | "meta" | "category" | "data" | "schemas")) {
            return Err(WsError::invalid_op(format!("template: unknown key {k}")));
        }
        let category = match spec.get("category") {
            None | Some(Value::Null) => "workspace",
            Some(c) => c.as_str().filter(|c| crate::library::TEMPLATE_CATEGORIES.contains(c)).ok_or_else(|| WsError::invalid_op(format!("template.category: one of {}", crate::library::TEMPLATE_CATEGORIES.join(", "))))?,
        };
        if let Some(p) = spec.get("params") {
            check_params(p)?;
        }
        if spec.get("meta").is_some_and(|m| !meta_ok(m)) {
            return Err(WsError::invalid_op(format!("template.meta: a JSON object of at most {MAX_META_BYTES} bytes")));
        }
        if surfaces.is_empty() || surfaces.len() > 64 || data.len() > 256 {
            return Err(WsError::invalid_op("surfaces: 1…64 Surfaces; data: at most 256 entities"));
        }
        let now = self.now();
        let ctx = self.ctx(&now);
        let alive = |id: &str| -> WsResult<EntityRow> {
            ctx.entity(id)?.filter(|e| e.alive() && e.scope == SCOPE_SHARED && access.can_read(&ctx, e).unwrap_or(false)).ok_or_else(|| WsError::not_found(format!("{id} not found")))
        };
        let mut queue: Vec<String> = Vec::new();
        for s in surfaces {
            let e = alive(s)?;
            if e.type_id != TYPE_CONTAINER || e.payload.get("kind").and_then(Value::as_str) != Some("surface") {
                return Err(WsError::invalid_op(format!("{s} is not a Surface")));
            }
            if !access.can(&ctx, s, Cap::Export)? {
                return Err(WsError::denied(format!("export capability required on {s}")));
            }
            queue.push(s.clone());
            if let Some(f) = e.payload.get("content_folder_id").and_then(Value::as_str) {
                queue.push(f.to_string());
            }
        }
        let add_art = |t: &Value, queue: &mut Vec<String>| -> WsResult<()> {
            for id in theme_assets(t) {
                if ctx.entity(id)?.is_some_and(|e| e.type_id == TYPE_ASSET) && access.can(&ctx, id, Cap::Export)? {
                    queue.push(id.to_string());
                }
            }
            Ok(())
        };
        if let Some(root) = ctx.entity(ROOT_ID)?.filter(|e| access.can_read(&ctx, e).unwrap_or(false)) {
            if let Some(t) = theme::theme(&root) {
                add_art(t, &mut queue)?;
            }
        }
        for d in data {
            if is_system_id(d) {
                return Err(WsError::invalid_op(format!("{d} is a system folder: choose what is in it")));
            }
            alive(d)?;
            queue.push(d.clone());
        }
        // what the chosen content holds and references (strongly), never the presentation paths or a session
        let mut set: BTreeSet<String> = BTreeSet::new();
        while let Some(cur) = queue.pop() {
            if cur == SESSION_ID || set.contains(&cur) {
                continue;
            }
            let Some(e) = ctx.entity(&cur)?.filter(|e| e.alive() && e.scope == SCOPE_SHARED) else { continue };
            if !access.can_read(&ctx, &e)? || !can_export_art(&ctx, &access, &e)? {
                continue;
            }
            if let Some(t) = theme::theme(&e) {
                add_art(t, &mut queue)?;
            }
            queue.extend(card_renderers(&ctx, &e)?);
            set.insert(cur.clone());
            for edge in ctx.children(&cur)? {
                queue.push(edge.child_id);
            }
            for r in ctx.refs_from(&cur)? {
                let picture = r.src_selector == CHECKIN_IMAGE
                    && ctx.entity(&r.dst_entity_id)?.is_some_and(|e| e.alive() && e.type_id == TYPE_ASSET
                        && e.payload.get("media_type").and_then(Value::as_str).is_some_and(|m| m.starts_with("image/")))
                    && access.can(&ctx, &r.dst_entity_id, Cap::Export)?;
                if follows(&r) || picture {
                    queue.push(r.dst_entity_id.clone());
                }
            }
        }
        // the system nodes and the parents of everything chosen, without the rest of their content
        for sys in [ROOT_ID, DATA_ID, SURFACES_ID, SHOWS_ID, CANVAS_CONTENT_ID] {
            if ctx.entity(sys)?.is_some_and(|e| e.alive()) {
                set.insert(sys.to_string());
            }
        }
        for id in set.clone() {
            let mut cur = id;
            while let Some(edge) = ctx.edge(&cur)? {
                if edge.parent_id == SHOWS_ID || edge.parent_id == SESSION_ID {
                    break;
                }
                set.insert(edge.parent_id.clone());
                cur = edge.parent_id;
            }
        }
        set.retain(|id| !self.under(&ctx, id, SHOWS_ID).unwrap_or(false) || id == SHOWS_ID);
        let mut sink = crate::objects::StoreSink::new(&self.objects);
        let visible = |e: &EntityRow| Ok(set.contains(&e.entity_id));
        let owner = self.owner()?;
        let m = materialize_template_with_stamps(&ctx, &mut sink, &visible, &|e| {
            Ok(e.created_by == owner && access.can(&ctx, &e.entity_id, Cap::Export)?)
        })?;
        let (objects, chunks, missing) = crate::export::closure(&self.objects, &m.content_root, true)?;
        if !missing.is_empty() {
            return Err(WsError::new(Code::DependencyUnavailable, format!("{} asset(s) of the template are not available here", missing.len())).with_data(json!({ "missing": missing })));
        }
        let mut rel: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for oid in &objects {
            rel.insert(format!("objects/{}", obj_id_to_filename(oid).ok_or_else(|| WsError::io("object id without a file name"))?), self.objects.get_object(oid)?.into_bytes());
        }
        for cid in &chunks {
            rel.insert(format!("chunks/{}", obj_id_to_filename(cid).ok_or_else(|| WsError::io("chunk id without a file name"))?), self.objects.get_chunk(cid)?);
        }
        let mut snapshot = serde_json::to_string_pretty(&json!({ "format": SNAPSHOT_FORMAT, "content_root": m.content_root, "entities": m.objects.len() })).map_err(|e| WsError::io(e.to_string()))?;
        snapshot.push('\n');
        rel.insert("snapshot.json".into(), snapshot.into_bytes());
        // a manager's template carries the permission design (权限需求 §4.3, R11): groups, their and the fixed groups'
        // entries on what the template holds, macro bindings — never a single caller or a member
        let mut dropped_entries = Vec::new();
        if access.ws_caps.has(Cap::Manage) {
            let (design, dropped) = self.permission_design(&|id| set.contains(id))?;
            dropped_entries = dropped;
            let has_any = ["groups", "entries", "macros"].iter().any(|k| design[*k].as_array().is_some_and(|a| !a.is_empty()));
            if has_any {
                let mut text = serde_json::to_string_pretty(&json!({ "format": PERMISSIONS_FORMAT, "design": design })).map_err(|e| WsError::io(e.to_string()))?;
                text.push('\n');
                rel.insert("permissions.json".into(), text.into_bytes());
            }
        }
        // what the snapshot's definitions are, by identity (the package must carry them), and the host APIs they speak
        let (mut controls, mut idents) = (Vec::new(), Vec::new());
        let (mut html, mut decl) = (0u64, 0u64);
        for eid in m.objects.keys() {
            let Some(e) = ctx.entity(eid)? else { continue };
            if e.type_id != TYPE_BLOCK_DEF {
                continue;
            }
            match e.payload.get("kind").and_then(Value::as_str) {
                Some("html") => html = html.max(e.payload.get("html").and_then(|h| h.get("api_version")).and_then(Value::as_u64).unwrap_or(aiworkspace_core::types::HTML_API_VERSION)),
                Some("declarative") => decl = decl.max(crate::ext::DECLARATIVE_API_VERSION),
                _ => {}
            }
            if let Some(ident) = e.payload.get("ident").and_then(|i| aiworkspace_core::types::ident_string(i).ok()) {
                controls.push(e.entity_id.clone());
                idents.push(ident);
            }
        }
        idents.sort();
        let mut host_api = Map::new();
        if html > 0 {
            host_api.insert("html".into(), json!(html));
        }
        if decl > 0 {
            host_api.insert("declarative".into(), json!(decl));
        }
        let mut item = json!({ "id": id, "title": title, "snapshot": format!("templates/{id}/snapshot.json"),
                               "digest": content_digest(rel.iter().map(|(n, b)| (n.as_str(), b.as_slice()))), "requires": { "host_api": host_api, "controls": idents },
                               "category": category });
        for k in ["description", "params", "meta"] {
            if let Some(v) = spec.get(k) {
                item[k] = v.clone();
            }
        }
        if let Some(tables) = spec.get("reset").and_then(|r| r.get("tables")).and_then(Value::as_array) {
            for t in tables {
                let tid = t.as_str().unwrap_or("");
                if !set.contains(tid) || ctx.entity(tid)?.is_none_or(|e| e.type_id != TYPE_TABLE) {
                    return Err(WsError::invalid_op(format!("reset.tables: {tid} is not a table of the template")));
                }
            }
            item["reset"] = json!({ "tables": tables });
        }
        // a scene template (场景模板 schema TODO §3.3): its data declaration, and the schema documents it uses — the
        // caller's (`schemas`) and the system's — carried along so the package stands on its own
        if let Some(decl) = spec.get("data") {
            if category != "workspace" {
                return Err(WsError::invalid_op("template.data: only a workspace template takes data"));
            }
            let extra = match spec.get("schemas") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(a)) => a.clone(),
                Some(_) => return Err(WsError::invalid_op("template.schemas: a list of schema documents")),
            };
            let schemas = crate::scene::Schemas::system().with(extra).map_err(|e| WsError::invalid_op(format!("template.schemas: {e}")))?;
            let groups = rel.get("permissions.json").and_then(|b| serde_json::from_slice::<Value>(b).ok()).map(|p| design_groups(&p["design"])).unwrap_or_default();
            crate::scene::check_declaration(decl, &schemas, &groups).map_err(|e| WsError::invalid_op(format!("template.{e}")))?;
            for b in decl.get("bindings").and_then(Value::as_array).into_iter().flatten().filter(|b| b["to"] == "table") {
                let tid = b["table"].as_str().unwrap_or("");
                if !set.contains(tid) || ctx.entity(tid)?.is_none_or(|e| e.type_id != TYPE_TABLE) {
                    return Err(WsError::invalid_op(format!("template.data.bindings: {tid} is not a table of the template")));
                }
            }
            let url = decl["schema"].as_str().unwrap_or("");
            for (u, doc) in schemas.closure(url).map_err(WsError::invalid_op)? {
                let mut text = serde_json::to_string_pretty(&doc).map_err(|e| WsError::io(e.to_string()))?;
                text.push('\n');
                rel.insert(crate::scene::document_file(&u), text.into_bytes());
            }
            item["data"] = decl.clone();
            item["digest"] = json!(content_digest(rel.iter().map(|(n, b)| (n.as_str(), b.as_slice()))));
        } else if spec.get("schemas").is_some_and(|v| !v.is_null()) {
            return Err(WsError::invalid_op("template.schemas go with template.data"));
        }
        let files = rel.into_iter().map(|(n, b)| (format!("templates/{id}/{n}"), b)).collect();
        Ok((item, controls, files, dropped_entries))
    }

    fn under(&self, ctx: &dyn ReadCtx, id: &str, ancestor: &str) -> WsResult<bool> {
        let mut cur = id.to_string();
        for _ in 0..4096 {
            match ctx.edge(&cur)? {
                Some(e) if e.parent_id == ancestor => return Ok(true),
                Some(e) => cur = e.parent_id,
                None => return Ok(false),
            }
        }
        Ok(false)
    }

    /// The first Commit of a Workspace created from a template (internal): `{{params.<k>}}` and `{{data:<pointer>}}`
    /// replaced in names, titles, Block and container `config`, record properties, wishes, field names, table values and
    /// the words of rich texts; the rows of `reset.tables` removed; the rows of the table bindings inserted; every
    /// control definition traced to the template's package, so `ext.upgrade` finds its next version. Then the members of
    /// the group bindings join their groups (场景模板 schema TODO §3.4). Answers what each binding did.
    pub fn template_finish(&mut self, caller: &Caller, item: &Value, origin: &Value, given: &Map<String, Value>, data: Option<&Value>) -> WsResult<Vec<Value>> {
        let declared = item.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
        let fill = Fill { given, declared: &declared, data };
        let reset: Vec<String> = item.get("reset").and_then(|r| r.get("tables")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let bindings: Vec<Value> = item.get("data").and_then(|d| d.get("bindings")).and_then(Value::as_array).cloned().unwrap_or_default();
        let bound = data.map(|d| crate::scene::bind(&bindings, d));
        let now = self.now();
        let (mut ops, mut renames) = (Vec::new(), Vec::new());
        {
            let ctx = self.ctx(&now);
            let mut named: BTreeMap<String, Vec<Sibling>> = BTreeMap::new();
            for (e, edge) in aiworkspace_core::materialize::shared_entities(&ctx)? {
                if is_system_id(&e.entity_id) {
                    continue;
                }
                // a name following the title changes with it
                if let Some((base, edge)) = filled_name(&fill, &e.type_id, e.name.as_deref(), &e.payload, &e.payload).filter(|_| !naming::entity_follows(&e)).zip(edge) {
                    if !named.contains_key(&edge.parent_id) {
                        named.insert(edge.parent_id.clone(), naming::siblings(&ctx, &edge.parent_id)?);
                    }
                    let sibs = named.get_mut(&edge.parent_id).expect("just read");
                    let name = naming::free_name(sibs, &base, &e.scope, &e.entity_id, None);
                    sibs.iter_mut().filter(|s| s.entity_id == e.entity_id).for_each(|s| s.name = Some(name.clone()));
                    renames.push(json!({ "op": "entity.rename", "entity_id": e.entity_id, "name": name, "expect": "any" }));
                }
                let mut keys = Vec::new();
                if e.type_id == TYPE_BLOCK_DEF {
                    let source_id = e.payload.get("source_dir").and_then(|d| d["entity_id"].as_str()).unwrap_or("");
                    match ctx.entity(source_id)?.filter(|d| d.type_id == TYPE_DIR && d.alive()) {
                        Some(dir) => {
                            let (digest, _) = self.ext_snapshot(&dir)?;
                            let provenance = json!({ "pkg_id": origin["pkg_id"], "version": origin["version"], "digest": digest });
                            keys.push(json!({ "key": "provenance", "value": provenance, "expect": "any" }));
                        }
                        None if e.payload.get("html").and_then(|h| h["api_version"].as_u64()).is_some_and(|v| v >= 8) => return Err(invalid("control source directory missing")),
                        None => {}
                    }
                }
                for (k, v) in &e.payload {
                    if !substitutable(&e.type_id, k) {
                        continue;
                    }
                    let next = fill.key(k, v);
                    if &next != v {
                        keys.push(json!({ "key": k, "value": next, "expect": "any" }));
                    }
                }
                if !keys.is_empty() {
                    ops.push(json!({ "op": "entity.set_keys", "entity_id": e.entity_id, "keys": keys }));
                }
                if e.type_id == TYPE_RICHTEXT {
                    for block in ctx.richtext(&e.entity_id)?.iter().flat_map(|rt| rt.meta.ast["content"].as_array()).flatten() {
                        if let Some(node) = fill.rich_text(block) {
                            ops.push(json!({ "op": "richtext.replace_block", "entity_id": e.entity_id, "block_id": node["attrs"]["block_id"], "node": node, "expect": "any" }));
                        }
                    }
                }
                if e.type_id != TYPE_TABLE {
                    continue;
                }
                let fields = if is_url_table(&e) { Vec::new() } else { ctx.fields(&e.entity_id)? };
                for (field_id, name) in filled_fields(&fill, fields.iter().filter(|f| f.alive()).map(|f| (f.field_id.as_str(), f.def.name.as_str()))) {
                    ops.push(json!({ "op": "table.update_field", "source_id": e.entity_id, "field_id": field_id, "changes": { "name": name }, "expect": "any" }));
                }
                let mut rows = Vec::new();
                let mut values = Vec::new();
                ctx.scan_records(&e.entity_id, &mut |r| {
                    if !r.alive() {
                        return Ok(true);
                    }
                    if reset.contains(&e.entity_id) {
                        rows.push(json!({ "record_id": r.record_id, "expect": "any" }));
                        return Ok(true);
                    }
                    for (fid, v) in &r.values {
                        if let Some(t) = v.as_str().filter(|t| fill.holds(t)) {
                            values.push(json!({ "record_id": r.record_id, "field_id": fid, "value": fill.text(t), "expect": "any" }));
                        }
                    }
                    Ok(true)
                })?;
                if !rows.is_empty() {
                    ops.push(json!({ "op": "table.delete_records", "source_id": e.entity_id, "records": rows }));
                }
                if !values.is_empty() {
                    ops.push(json!({ "op": "table.set_values", "source_id": e.entity_id, "values": values }));
                }
            }
            if let (Some(setup), Some(data)) = (item.pointer("/meta/setup"), data) {
                setup_ops(&ctx, setup, data, &mut ops)?;
            }
            for insert in bound.iter().flat_map(|b| b.inserts.iter()) {
                let table = insert["source_id"].as_str().unwrap_or("");
                if ctx.entity(table)?.is_none_or(|e| !e.alive() || e.type_id != TYPE_TABLE) {
                    return Err(WsError::invalid_op(format!("the template's data binding names {table}, which is not a table of the template")));
                }
                ops.push(insert.clone());
            }
        }
        // the names chosen here were free before any title moved one
        ops.splice(0..0, renames);
        if !ops.is_empty() {
            let req = json!({ "protocol_version": PROTOCOL_VERSION, "workspace_id": self.workspace_id, "epoch": self.epoch, "idempotency_key": random_id("template/"),
                              "origin": "system", "message": "create from template", "operations": ops });
            let r = self.commit(&req, caller, &CommitOpts { internal: true, as_build: true, ..Default::default() });
            if r["status"] != json!("accepted") {
                let detail = r["errors"][0]["detail"].as_str().map(|d| format!(": {d}")).unwrap_or_default();
                return Err(WsError::invalid_op(format!("the template's parameters and data could not be applied{detail}")).with_data(r));
            }
        }
        let Some(bound) = bound else { return Ok(Vec::new()) };
        for (group, members, _) in &bound.groups {
            if !members.is_empty() {
                self.acl_members(caller, group, members, &[])?;
            }
        }
        Ok(bound.summary)
    }

    /// `ext.add_from_template` (README “Workspace templates”): the template's Surfaces, in the snapshot's tree order, with
    /// their subtrees, their content folders and the rest of the snapshot, loaded under `parent` (an id or a path) in one
    /// `import` Commit as the caller. Every entity takes `clone_id(seed, its id)` and its references follow; the Surfaces
    /// go under `parent` (the canvas folders above them stay behind), what sat under `data` / `canvas-content` goes there,
    /// appended, a taken name moved aside. A control definition held here (by identity, in `data/extensions`) is used as
    /// it is; a missing one comes along with its source snapshot, traced to the template's package. `{{params.<k>}}` and `reset.tables` as at creation;
    /// `title` is the first Surface's. When the first Surface's id exists already nothing is written (`created: false`).
    pub fn template_add(&mut self, caller: &Caller, tf: &TemplateFiles, source: &TemplateSource, parent: &str, seed: Option<&str>, title: Option<&str>, given: &Map<String, Value>) -> WsResult<Value> {
        self.template_add_plan(caller, tf, source, parent, seed, title, given, None)
    }

    fn template_add_plan(&mut self, caller: &Caller, tf: &TemplateFiles, source: &TemplateSource, parent: &str, seed: Option<&str>, title: Option<&str>, given: &Map<String, Value>, local: Option<instance::InstancePlan>) -> WsResult<Value> {
        check_given(tf.item.get("params").and_then(Value::as_object).unwrap_or(&Map::new()), given)?;
        let seed = match seed {
            None => random_id("seed-"),
            Some(s) if !s.is_empty() && s.len() <= 64 => s.to_string(),
            Some(_) => return Err(WsError::invalid_op("id_seed must be a string of 1…64 bytes")),
        };
        let access = self.require_ws_any(caller)?;
        // the same seed again answers what it made, by the version it was made from (M18), as long as its first canvas is here
        let seed_key = format!("template_seed:{}#{}#{seed}", source.pkg_id, tf.item["id"].as_str().unwrap_or(""));
        if let Some(made) = crate::docdb::meta_get(&self.doc, &seed_key)?.and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            let now = self.now();
            if let Some(e) = made["root_id"].as_str().map(|r| self.ctx(&now).entity(r)).transpose()?.flatten() {
                let mut out = json!({ "ok": true, "workspace_id": self.workspace_id, "root_id": made["root_id"], "roots": made["roots"], "ids": made["ids"], "template": tf.item["id"],
                                      "version": made["version"], "created": false, "head_seq": self.head_seq });
                if !e.alive() {
                    out["deleted"] = json!(true);
                }
                return Ok(out);
            }
        }
        let now = self.now();
        let parent = {
            let ctx = self.ctx(&now);
            let id = aiworkspace_core::path::resolve(&ctx, &access, parent)?;
            access.require(&ctx, &id, Cap::Structure)?;
            id
        };
        let import = local.is_none();
        let (plan, mut ids) = if let Some(local) = local {
            (local.ops, local.ids)
        } else {
            tf.load_into(&self.objects)?;
            (load_ops(self.objects.as_ref(), &tf.content_root()?, &|_| None)?.ops, BTreeMap::new())
        };
        let source_theme = root_theme(&plan);
        let creates: BTreeMap<&str, &Value> = plan.iter().filter(|o| o["op"] == "entity.create").filter_map(|o| Some((o["entity_id"].as_str()?, o))).collect();
        let mut children: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
        for (id, o) in &creates {
            children.entry(o["parent_id"].as_str().unwrap_or("")).or_default().push((o["order_key"].as_str().unwrap_or(""), id));
        }
        for c in children.values_mut() {
            c.sort();
        }
        let kids = |id: &str| children.get(id).into_iter().flatten().rev().map(|(_, c)| *c);
        // the Surfaces in tree order; the canvas folders above them are not loaded
        let (mut surfaces, mut dropped): (Vec<&str>, BTreeSet<&str>) = (Vec::new(), BTreeSet::new());
        let mut stack: Vec<&str> = kids(SURFACES_ID).collect();
        while let Some(id) = stack.pop() {
            if creates[id]["payload"]["kind"] == "surface" {
                surfaces.push(id);
            } else {
                dropped.insert(id);
                stack.extend(kids(id));
            }
        }
        let first = *surfaces.first().ok_or_else(|| WsError::invalid_op(format!("template {} has no Surface", tf.item["id"])))?;
        // control definitions by identity: the one held here, or the template's brought into the extensions folder
        let (ext, ext_op) = self.ext_folder(&now, None)?;
        let mut to_ext: BTreeSet<&str> = BTreeSet::new();
        for (id, o) in creates.iter().filter(|(_, o)| o["type_id"] == TYPE_BLOCK_DEF) {
            let Some(ident) = o["payload"].get("ident").and_then(|i| ident_string(i).ok()) else { continue };
            let dir = o["payload"]["source_dir"]["entity_id"].as_str();
            let held = if ext_op.is_none() { self.ext_existing(&now, &ext, &ident)? } else { None };
            match held {
                Some(def) => {
                    if let (Some(d), Some(held_dir)) = (dir, def.payload.get("source_dir").and_then(|d| d.get("entity_id")).and_then(Value::as_str)) {
                        ids.insert(d.to_string(), held_dir.to_string());
                    }
                    ids.insert(id.to_string(), def.entity_id);
                    dropped.insert(id);
                    dropped.extend(dir);
                }
                None => {
                    to_ext.insert(id);
                    to_ext.extend(dir);
                }
            }
        }
        if let Some(f) = kids(DATA_ID).find(|id| creates[id]["name"] == EXTENSIONS_FOLDER && creates[id]["type_id"] == TYPE_CONTAINER) {
            ids.insert(f.to_string(), ext.clone());
            dropped.insert(f);
        }
        for id in creates.keys().filter(|id| !dropped.contains(*id)) {
            ids.entry(id.to_string()).or_insert_with(|| clone_id(&seed, id));
        }
        let roots: Vec<&String> = surfaces.iter().map(|s| &ids[*s]).collect();
        let mut out = json!({ "ok": true, "workspace_id": self.workspace_id, "root_id": roots[0], "roots": roots, "ids": ids, "template": tf.item["id"] });
        if let Some(e) = self.ctx(&now).entity(roots[0])? {
            out["created"] = json!(false);
            out["head_seq"] = json!(self.head_seq);
            if !e.alive() {
                out["deleted"] = json!(true);
            }
            return Ok(out);
        }
        let declared = tf.item.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
        let fill = Fill { given, declared: &declared, data: None };
        let reset: BTreeSet<&str> = tf.item["reset"]["tables"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let mut created: BTreeSet<&str> = creates.keys().filter(|id| !dropped.contains(*id)).map(|id| ids[*id].as_str()).collect();
        if ext_op.is_some() {
            created.insert(&ext);
        }
        let (mut ops, mut assets, mut into_ext) = (Vec::new(), Vec::new(), false);
        {
            let ctx = self.ctx(&now);
            // what goes under a parent that is here already: appended, with a free name
            let mut placed: BTreeMap<String, (Vec<Sibling>, Option<String>)> = BTreeMap::new();
            // the siblings of the template, by their parent there: where a filled name is chosen
            let mut inside: BTreeMap<&str, Vec<Sibling>> = BTreeMap::new();
            for o in &plan {
                let mut op = o.clone();
                match o["op"].as_str().unwrap_or("") {
                    "entity.create" => {
                        let old = o["entity_id"].as_str().unwrap_or("");
                        if dropped.contains(old) {
                            continue;
                        }
                        let type_id = o["type_id"].as_str().unwrap_or("");
                        // an import carries Sources as they are; where data comes from stays the owner's to set
                        if !access.is_owner() && SOURCE_TYPES.contains(&type_id) && o["payload"].get("source").is_some_and(|s| !s.is_null()) {
                            return Err(WsError::denied(format!("only the workspace owner adds content with a Source ({old})")));
                        }
                        let up = o["parent_id"].as_str().unwrap_or("");
                        let new_parent = if surfaces.contains(&old) {
                            parent.clone()
                        } else if to_ext.contains(old) {
                            ext.clone()
                        } else if is_system_id(up) {
                            up.to_string()
                        } else {
                            ids.get(up).cloned().ok_or_else(|| WsError::invalid_op(format!("template entity {old} sits under {up}, which is not loaded")))?
                        };
                        into_ext |= new_parent == ext;
                        let original = o["payload"].as_object().cloned().unwrap_or_default();
                        let mut payload = original.clone();
                        for (k, v) in payload.iter_mut().filter(|_| import) {
                            if substitutable(type_id, k) {
                                *v = fill.key(k, v);
                            } else if type_id == TYPE_RICHTEXT && k == "content" {
                                if let Some(next) = fill.rich_text(v) {
                                    *v = next;
                                }
                            }
                        }
                        if import && type_id == TYPE_BLOCK_DEF {
                            let members = original.get("source_dir").and_then(|d| d["entity_id"].as_str()).and_then(|d| creates.get(d)).and_then(|d| d["payload"].get("members"));
                            if let Some(members) = members {
                                let (digest, _) = self.ext_members(members)?;
                                payload.insert("provenance".into(), json!({ "pkg_id": source.pkg_id, "version": source.version, "digest": digest }));
                            }
                        }
                        if let Some(fields) = payload.get_mut("fields").and_then(Value::as_array_mut).filter(|_| import && type_id == TYPE_TABLE) {
                            let filled: BTreeMap<String, String> = filled_fields(&fill, fields.iter().filter_map(|f| Some((f["field_id"].as_str()?, f["name"].as_str()?))))
                                .into_iter().map(|(id, name)| (id.to_string(), name)).collect();
                            for f in fields {
                                if let Some(name) = f["field_id"].as_str().and_then(|id| filled.get(id)) {
                                    f["name"] = json!(name);
                                }
                            }
                        }
                        if let Some(t) = title.filter(|t| old == first && !t.trim().is_empty()) {
                            payload.insert("title".into(), json!(t));
                        }
                        let new_id = ids[old].clone();
                        let filled = filled_name(&fill, type_id, o["name"].as_str().filter(|_| import), &original, &payload);
                        if !created.contains(new_parent.as_str()) {
                            if !placed.contains_key(&new_parent) {
                                placed.insert(new_parent.clone(), (naming::siblings(&ctx, &new_parent)?, ctx.children(&new_parent)?.last().map(|e| e.order_key.clone())));
                            }
                            let (sibs, last) = placed.get_mut(&new_parent).expect("just placed");
                            let key = order_key_between(last.as_deref(), None)?;
                            *last = Some(key.clone());
                            // a name the template gave stays (moved aside when taken); one following the title follows the new title
                            let base = filled.unwrap_or_else(|| match o["name"].as_str() {
                                Some(n) if !naming::follows(Some(n), &naming::base_of(type_id, &original)) => Base::Title(n.to_string()),
                                _ => naming::base_of(type_id, &payload),
                            });
                            let name = naming::free_name(sibs, &base, SCOPE_SHARED, &new_id, None);
                            sibs.push(Sibling { entity_id: new_id.clone(), name: Some(name.clone()), scope: SCOPE_SHARED.to_string(), alive: true });
                            op["order_key"] = json!(key);
                            op["name"] = json!(name);
                        } else if let Some(base) = filled {
                            let sibs = inside.entry(up).or_insert_with(|| children[up].iter().map(|(_, id)| Sibling {
                                entity_id: id.to_string(), name: creates[id]["name"].as_str().map(str::to_string), scope: SCOPE_SHARED.to_string(), alive: true,
                            }).collect());
                            let name = naming::free_name(sibs, &base, SCOPE_SHARED, old, None);
                            sibs.iter_mut().filter(|s| s.entity_id == old).for_each(|s| s.name = Some(name.clone()));
                            op["name"] = json!(name);
                        }
                        let mut payload = Value::Object(payload);
                        if surfaces.contains(&old) {
                            if let Some(theme) = source_theme {
                                let mut inherited = theme.clone();
                                if let Some(local) = payload["config"]["theme"].as_object() {
                                    merge_theme(&mut inherited, local);
                                }
                                payload["config"]["theme"] = Value::Object(inherited);
                            }
                            if let Some(t) = payload.get_mut("config").and_then(|c| c.get_mut("theme")) {
                                remap_note_art(t, &ids);
                            }
                        }
                        remap(&mut payload, &ids);
                        assets.extend(aiworkspace_core::materialize::materialized_assets(type_id, payload.as_object().expect("an object")).into_iter().map(str::to_string));
                        if let Some(p) = op.get_mut("placement") {
                            remap(p, &ids);
                        }
                        op["entity_id"] = json!(new_id);
                        op["parent_id"] = json!(new_parent);
                        op["payload"] = payload;
                    }
                    "table.insert_records" => {
                        let old = o["source_id"].as_str().unwrap_or("");
                        if dropped.contains(old) || reset.contains(old) || !ids.contains_key(old) {
                            continue;
                        }
                        op["source_id"] = json!(ids[old]);
                        for r in op.get_mut("records").and_then(Value::as_array_mut).into_iter().flatten() {
                            if let Some(values) = r.get_mut("values").and_then(Value::as_object_mut) {
                                for v in values.values_mut() {
                                    if let Some(t) = v.as_str().filter(|t| fill.holds(t)) {
                                        *v = json!(fill.text(t));
                                    }
                                }
                            }
                            remap(r, &ids);
                        }
                    }
                    "entity.set_write_policy" | "entity.set_derived" => {
                        let old = o["entity_id"].as_str().unwrap_or("");
                        if dropped.contains(old) || !creates.contains_key(old) {
                            continue;
                        }
                        op["entity_id"] = json!(ids[old]);
                        if let Some(d) = op.get_mut("derived") {
                            remap(d, &ids);
                        }
                    }
                    // the session folder and the root's own keys belong to this Workspace
                    _ => continue,
                }
                ops.push(op);
            }
        }
        if let Some(f) = ext_op.filter(|_| into_ext) {
            ops.insert(0, f);
        }
        if import { self.stage_loaded(caller, &assets)?; }
        let req = json!({ "protocol_version": PROTOCOL_VERSION, "workspace_id": self.workspace_id, "epoch": self.epoch, "idempotency_key": random_id("template/"),
                          "origin": if import { "import" } else { "human" }, "message": format!("add from template {}", tf.item["id"].as_str().unwrap_or("")), "operations": ops });
        let r = self.commit(&req, caller, &CommitOpts { internal: import, import, import_trust_needs_manage: import && !source.vouch_html, ..Default::default() });
        if r["status"] != json!("accepted") {
            let code = r["code"].as_str().and_then(Code::parse).unwrap_or(Code::InvalidOperation);
            let detail = r["errors"][0]["detail"].as_str().unwrap_or("the template could not be added here").to_string();
            return Err(WsError::new(code, detail).with_data(json!({ "commit": r })));
        }
        let now = self.now();
        let mut trusted_html = true;
        for id in &created {
            if let Some(e) = self.ctx(&now).entity(id)?.filter(|e| e.type_id == TYPE_BLOCK_DEF && e.payload.get("kind").and_then(Value::as_str) == Some("html")) {
                trusted_html &= e.payload.get("trusted").is_some();
            }
        }
        let made = json!({ "pkg_id": source.pkg_id, "template_id": tf.item["id"], "version": source.version, "seed": seed, "root_id": out["root_id"], "roots": out["roots"], "ids": out["ids"] });
        crate::docdb::meta_set(&self.doc, &seed_key, &made.to_string())?;
        out["created"] = json!(true);
        out["version"] = json!(source.version);
        out["trusted_html"] = json!(trusted_html);
        out["commit_id"] = r["commit_id"].clone();
        out["head_seq"] = json!(self.head_seq);
        Ok(out)
    }
}

/// The keys whose text names an entity of the Workspace: references (`{ entity_id }`: bindings, sources, definitions,
/// anchors, record bodies and values — a record reference names its table, the parent of a tree table's record that
/// table itself —, a table's `base_date.ref`, rich text links, dependencies), a Surface's content folder and its way
/// back, a wish's output, a selector's Cell, a result's wish, the table a record reference field points into
/// (`ref_table`).
const ID_KEYS: &[&str] = &["entity_id", "content_folder_id", "surface_id", "container_id", "cell_id", "wish_id", "ref_table", "default_surface"];

/// Every entity id `v` names, as `ids` maps it; another Workspace's references (`workspace_id`) are left as they are.
fn remap(v: &mut Value, ids: &BTreeMap<String, String>) {
    match v {
        Value::Object(o) if !o.contains_key("workspace_id") => {
            for (k, x) in o.iter_mut() {
                match x {
                    Value::String(id) if ID_KEYS.contains(&k.as_str()) => {
                        if let Some(n) = ids.get(id.as_str()) {
                            *id = n.clone();
                        }
                    }
                    _ => remap(x, ids),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| remap(x, ids)),
        _ => {}
    }
}

/// Parse the item and files a client or the library hands over for creation.
pub fn parse_template(item: &Value, files: BTreeMap<String, Vec<u8>>) -> WsResult<TemplateFiles> {
    let tf = TemplateFiles { item: item.clone(), files };
    tf.content_root()?;
    Ok(tf)
}

/// What a content root is made of, read back for `load_workspace`: present in `store`.
pub fn root_present(store: &dyn ObjectSource, root: &str) -> bool {
    store.get_object(root).ok().and_then(|t| parse_strict(&t).ok()).is_some()
}

pub(crate) fn note_assets(style: &Value) -> impl Iterator<Item = &str> {
    [&style["background_image"], &style["fix"]].into_iter()
        .chain(style["decoration"].as_array().into_iter().flatten())
        .filter_map(|image| image["asset"].as_str())
}

pub(crate) fn can_export_art(ctx: &dyn ReadCtx, access: &Access, e: &EntityRow) -> WsResult<bool> {
    if e.type_id != TYPE_ASSET || access.can(ctx, &e.entity_id, Cap::Export)? {
        return Ok(true);
    }
    Ok(!ctx.refs_to(&e.entity_id)?.iter().any(|r| matches!(r.src_selector.as_str(), theme::SELECTOR | CHECKIN_IMAGE | "image_ref")))
}

/// The definitions drawing the cards of a table or of a Block showing one (`config.card.renderer`, no reference edge).
pub(crate) fn card_renderers(ctx: &dyn ReadCtx, e: &EntityRow) -> WsResult<Vec<String>> {
    let mut out = Vec::new();
    let Some(config) = e.payload.get("config").filter(|_| matches!(e.type_id.as_str(), TYPE_TABLE | TYPE_CELL)) else { return Ok(out) };
    let displays = config["displays"].as_array().into_iter().flatten().map(|d| &d["config"]);
    for definition in std::iter::once(config).chain(displays) {
        let renderer = &definition["card"]["renderer"];
        if let Some(id) = renderer["entity_id"].as_str().filter(|_| renderer["version"] == 1 && renderer.get("workspace_id").is_none()) {
            if ctx.entity(id)?.is_some_and(|d| d.type_id == TYPE_BLOCK_DEF && d.payload.get("kind").and_then(Value::as_str) == Some("html")) {
                out.push(id.to_string());
            }
        }
    }
    Ok(out)
}

fn theme_assets(t: &Value) -> impl Iterator<Item = &str> {
    let notes = t["styles"].as_object().into_iter().flatten().filter(|(_, v)| v["for"] == "note").flat_map(|(_, s)| note_assets(s));
    theme::art_ids(t).chain(notes)
}

fn root_theme(ops: &[Value]) -> Option<&Map<String, Value>> {
    ops.iter().filter(|o| o["op"] == "entity.set_keys" && o["entity_id"] == ROOT_ID)
        .flat_map(|o| o["keys"].as_array().into_iter().flatten()).find(|k| k["key"] == "config")
        .and_then(|k| k["value"]["theme"].as_object())
}

fn merge_theme(to: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        if let (Some(target), Some(local)) = (to.get_mut(k).and_then(Value::as_object_mut), v.as_object()) {
            merge_theme(target, local);
        } else {
            to.insert(k.clone(), v.clone());
        }
    }
}

fn remap_note_art(t: &mut Value, ids: &BTreeMap<String, String>) {
    for (_, style) in t.get_mut("styles").and_then(Value::as_object_mut).into_iter().flatten().filter(|(_, s)| s["for"] == "note") {
        let map = |image: &mut Value| {
            if let Some(asset) = image.get_mut("asset") {
                *asset = asset.as_str().and_then(|id| ids.get(id)).map_or(Value::Null, |id| json!(id));
            }
        };
        for slot in ["background_image", "fix"] {
            if let Some(image) = style.get_mut(slot) {
                map(image);
            }
        }
        for image in style.get_mut("decoration").and_then(Value::as_array_mut).into_iter().flatten() {
            map(image);
        }
    }
}
