//! Scene template data (`notepads/aiws-scene-template-schema-todo.md`): a template may declare the data a Workspace
//! is made from — a JSON Schema 2020-12 document named by its URL — with a wizard for people and the mechanical
//! bindings that put the data into the new Workspace. The system's own schema documents (`publish/schemas/`) are
//! compiled in; a template carries the documents it uses under `templates/<id>/schemas/`. Validation never fetches a
//! document over the network.

use aiworkspace_core::canonical::{self, ObjId};
use aiworkspace_core::{Code, WsError, WsResult};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// The dialect every scene schema document is written in.
pub const SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";
/// Where the official documents are published (`<name>/v<major>.json`).
pub const OFFICIAL_BASE: &str = "https://ndn.buckyos.org/schemas/";
/// The NamedObject type of a schema document.
pub const OBJ_TYPE_SCHEMA: &str = "cyschema";
/// The keyword a business schema names the type of its instances with.
pub const OBJ_TYPE_KEY: &str = "x-buckyos:obj-type";
/// The folder of a template's schema documents, under `templates/<id>/`.
pub const SCHEMAS_DIR: &str = "schemas/";
/// The JSON text of the data a Workspace is created from.
pub const MAX_DATA_BYTES: usize = 64 * 1024;
const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
const MAX_DOCUMENTS: usize = 64;
const MAX_STEPS: usize = 32;
const MAX_STEP_FIELDS: usize = 64;
const MAX_BINDINGS: usize = 32;
const MAX_BINDING_FIELDS: usize = 64;

/// The documents the system carries, by `$id` (S3: compiled in, so they are there offline).
const SYSTEM: &[&str] = &[
    include_str!("../../../../../publish/schemas/date-range/v0.json"),
    include_str!("../../../../../publish/schemas/party/v0.json"),
    include_str!("../../../../../publish/schemas/place/v0.json"),
];
/// The final versions of the system's documents: URL → ObjId (`publish/schemas/schemas.lock.json`).
const LOCK: &str = include_str!("../../../../../publish/schemas/schemas.lock.json");

fn invalid(detail: impl Into<String>) -> WsError {
    WsError::new(Code::InvalidSchema, detail)
}

/// The system's schema documents by `$id`.
pub fn system_documents() -> &'static BTreeMap<String, Value> {
    static DOCS: OnceLock<BTreeMap<String, Value>> = OnceLock::new();
    DOCS.get_or_init(|| {
        SYSTEM
            .iter()
            .map(|text| {
                let doc: Value = serde_json::from_str(text).expect("a system schema document is JSON");
                let id = check_document(&doc).expect("a system schema document is well-formed");
                (id, doc)
            })
            .collect()
    })
}

/// The final versions the system knows: URL → ObjId.
pub fn locked() -> &'static BTreeMap<String, String> {
    static LOCKED: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    LOCKED.get_or_init(|| {
        let lock: Value = serde_json::from_str(LOCK).expect("schemas.lock.json is JSON");
        lock["items"].as_array().into_iter().flatten().filter_map(|i| Some((i["url"].as_str()?.to_string(), i["obj_id"].as_str()?.to_string()))).collect()
    })
}

/// The ObjId of a schema document: `cyschema:` + SHA-256 of its RFC 8785 text.
pub fn schema_obj_id(doc: &Value) -> WsResult<ObjId> {
    Ok(canonical::named_object(OBJ_TYPE_SCHEMA, doc)?.0)
}

/// A final version (`…/v<N>.json`, N ≥ 1) never changes; anything else is a draft.
pub fn is_final(url: &str) -> bool {
    let last = url.rsplit('/').next().unwrap_or("");
    last.strip_prefix('v').and_then(|r| r.strip_suffix(".json")).is_some_and(|n| !n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The type name of a business schema's instances: lowercase letters, digits and `-` (an ObjId type; `.` would clash
/// with the `<hex>.<type>` file names).
pub fn is_obj_type(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') && s != OBJ_TYPE_SCHEMA
}

/// A JSON Pointer (RFC 6901): empty, or `/`-separated tokens where `~` is only `~0` or `~1`.
pub fn is_pointer(s: &str) -> bool {
    (s.is_empty() || s.starts_with('/')) && s.len() <= 512 && {
        let b = s.as_bytes();
        b.iter().enumerate().all(|(i, c)| *c != b'~' || matches!(b.get(i + 1), Some(b'0') | Some(b'1')))
    }
}

fn escape(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

fn is_https_url(s: &str) -> bool {
    s.len() <= 512 && s.strip_prefix("https://").is_some_and(|r| r.contains('/') && !r.starts_with('/')) && !s.contains('#') && !s.chars().any(char::is_whitespace)
}

/// A schema document's `$id` once it is one: a JSON object of dialect 2020-12 whose `$id` is an https URL.
pub fn check_document(doc: &Value) -> Result<String, String> {
    let o = doc.as_object().ok_or("a schema document is a JSON object")?;
    if o.get("$schema").and_then(Value::as_str) != Some(SCHEMA_DIALECT) {
        return Err(format!("a schema document declares \"$schema\": \"{SCHEMA_DIALECT}\""));
    }
    let id = o.get("$id").and_then(Value::as_str).filter(|i| is_https_url(i)).ok_or("a schema document's $id is an https URL without a fragment")?;
    if doc.to_string().len() > MAX_DOCUMENT_BYTES {
        return Err(format!("{id}: a schema document is at most {MAX_DOCUMENT_BYTES} bytes"));
    }
    Ok(id.to_string())
}

/// Every `$ref` of a document resolved against its `$id`, without fragments, other than the document itself.
fn references(id: &str, doc: &Value) -> Result<BTreeSet<String>, String> {
    let base = jsonschema::uri::from_str(id).map_err(|e| format!("{id}: {e}"))?;
    let mut out = BTreeSet::new();
    let mut stack = vec![doc];
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(o) => {
                if let Some(r) = o.get("$ref").and_then(Value::as_str) {
                    let target = jsonschema::uri::resolve_against(&base.borrow(), r).map_err(|e| format!("{id}: $ref {r}: {e}"))?;
                    let target = target.as_str().split('#').next().unwrap_or("").to_string();
                    if target != id {
                        out.insert(target);
                    }
                }
                stack.extend(o.values());
            }
            Value::Array(a) => stack.extend(a.iter()),
            _ => {}
        }
    }
    Ok(out)
}

/// One finding of a validation: where (a JSON Pointer into the data; a missing or unexpected property is named by its
/// own pointer), which keyword, and a message in English. The same normalization as the websdk `sceneProblems`, so
/// both sides answer the same `(pointer, keyword)` pairs for the same data.
pub fn problem(pointer: &str, keyword: &str, message: &str) -> Value {
    json!({ "pointer": pointer, "keyword": keyword, "message": message })
}

/// Schema documents by `$id`: the system's, overlaid by a template's own.
#[derive(Clone, Debug)]
pub struct Schemas {
    docs: BTreeMap<String, Value>,
}

impl Schemas {
    pub fn system() -> Schemas {
        Schemas { docs: system_documents().clone() }
    }

    /// Add documents (a template's or a caller's), each checked; at most 64. A final version the system knows keeps the
    /// system's content: another document under that URL is refused.
    pub fn with(mut self, docs: impl IntoIterator<Item = Value>) -> Result<Schemas, String> {
        let mut added = 0;
        for doc in docs {
            added += 1;
            if added > MAX_DOCUMENTS {
                return Err(format!("at most {MAX_DOCUMENTS} schema documents"));
            }
            let id = check_document(&doc)?;
            if let Some(locked) = locked().get(&id) {
                let got = schema_obj_id(&doc).map_err(|e| e.detail)?;
                if &got != locked {
                    return Err(format!("{id} is a final version whose ObjId is {locked}; this document is {got}"));
                }
            }
            self.docs.insert(id, doc);
        }
        Ok(self)
    }

    /// The documents a template carries (`schemas/<file>.json` of its files) over the system's.
    pub fn of_template(files: &BTreeMap<String, Vec<u8>>) -> Result<Schemas, String> {
        let mut docs = Vec::new();
        for (name, bytes) in files.iter().filter(|(n, _)| n.starts_with(SCHEMAS_DIR)) {
            docs.push(serde_json::from_slice::<Value>(bytes).map_err(|e| format!("{name}: {e}"))?);
        }
        Schemas::system().with(docs)
    }

    pub fn get(&self, url: &str) -> Option<&Value> {
        self.docs.get(url)
    }

    /// The documents `url` uses: itself and what its `$ref`s reach, each present.
    pub fn closure(&self, url: &str) -> Result<BTreeMap<String, Value>, String> {
        let mut out = BTreeMap::new();
        let mut queue = vec![url.to_string()];
        while let Some(u) = queue.pop() {
            if out.contains_key(&u) {
                continue;
            }
            let doc = self.docs.get(&u).ok_or_else(|| format!("the schema document {u} is neither in the package nor the system's"))?;
            queue.extend(references(&u, doc)?);
            out.insert(u, doc.clone());
        }
        Ok(out)
    }

    /// The type name instances of `url` have (`x-buckyos:obj-type`).
    pub fn obj_type(&self, url: &str) -> Result<String, String> {
        let doc = self.docs.get(url).ok_or_else(|| format!("the schema document {url} is neither in the package nor the system's"))?;
        doc.get(OBJ_TYPE_KEY).and_then(Value::as_str).filter(|t| is_obj_type(t)).map(str::to_string)
            .ok_or_else(|| format!("{url} declares no \"{OBJ_TYPE_KEY}\" (lowercase letters, digits and -): only a business schema makes instances"))
    }

    fn compile(&self, url: &str) -> Result<jsonschema::Validator, String> {
        let docs = self.closure(url)?;
        let mut builder = jsonschema::Registry::new();
        for (u, d) in &docs {
            builder = builder.add(u, d).map_err(|e| format!("{u}: {e}"))?;
        }
        let registry = builder.prepare().map_err(|e| format!("{url}: {e}"))?;
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .should_validate_formats(true)
            .with_registry(&registry)
            .build(&json!({ "$ref": url }))
            .map_err(|e| format!("{url} does not compile: {e}"))
    }

    /// Check that `url` and what it uses compile.
    pub fn check(&self, url: &str) -> Result<(), String> {
        self.compile(url).map(|_| ())
    }

    /// The problems of `data` against `url`, sorted by pointer and keyword (empty: valid).
    pub fn validate(&self, url: &str, data: &Value) -> WsResult<Vec<Value>> {
        let validator = self.compile(url).map_err(invalid)?;
        let mut found: BTreeMap<(String, String), String> = BTreeMap::new();
        for e in validator.iter_errors(data) {
            let at = e.instance_path().as_str().to_string();
            let message = e.to_string();
            match e.kind() {
                jsonschema::error::ValidationErrorKind::Required { property } => {
                    let name = property.as_str().map(str::to_string).unwrap_or_else(|| property.to_string());
                    found.entry((format!("{at}/{}", escape(&name)), "required".into())).or_insert(message);
                }
                jsonschema::error::ValidationErrorKind::AdditionalProperties { unexpected } => {
                    for name in unexpected {
                        found.entry((format!("{at}/{}", escape(name)), "additionalProperties".into())).or_insert_with(|| message.clone());
                    }
                }
                kind => {
                    found.entry((at, kind.keyword().to_string())).or_insert(message);
                }
            }
        }
        if let Some(fields) = self.docs[url]["properties"].as_object() {
            for (key, field) in fields {
                if field["$ref"] != "https://ndn.buckyos.org/schemas/date-range/v0.json" { continue; }
                let range = &data[key];
                let (Some(from), Some(to)) = (range["start_date"].as_str(), range["end_date"].as_str()) else { continue };
                let prefix = format!("/{}/", escape(key));
                if to < from && !found.keys().any(|(p, _)| p.starts_with(&prefix)) {
                    found.insert((format!("{prefix}end_date"), "dateOrder".into()), "End date cannot precede start date".into());
                }
            }
        }
        Ok(found.into_iter().map(|((pointer, keyword), message)| problem(&pointer, &keyword, &message)).collect())
    }

    /// `url` with every `$ref` replaced by what it names (a cycle stays a `$ref`): one document to read. A `$ref` with
    /// only annotations beside it (`title`, `description`, …) becomes the document it names with those annotations on
    /// top, rather than `{ allOf: [<document>], title }`.
    pub fn dereferenced(&self, url: &str) -> WsResult<Value> {
        let docs = self.closure(url).map_err(invalid)?;
        let mut builder = jsonschema::Registry::new();
        for (u, d) in &docs {
            builder = builder.add(u, d).map_err(|e| invalid(format!("{u}: {e}")))?;
        }
        let registry = builder.prepare().map_err(|e| invalid(format!("{url}: {e}")))?;
        let mut out = jsonschema::options().with_draft(jsonschema::Draft::Draft202012).with_registry(&registry).dereference(&docs[url]).map_err(|e| invalid(format!("{url}: {e}")))?;
        fold_annotated_refs(&mut out);
        Ok(out)
    }
}

const ANNOTATIONS: &[&str] = &["title", "description", "default", "examples", "$comment", "readOnly", "writeOnly", "deprecated"];

/// `{ allOf: [one], <annotations> }` → `one` with the annotations over it, everywhere.
fn fold_annotated_refs(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for x in o.values_mut() {
                fold_annotated_refs(x);
            }
            let single = o.get("allOf").and_then(Value::as_array).filter(|a| a.len() == 1).and_then(|a| a[0].as_object()).cloned();
            if let Some(mut inner) = single.filter(|_| o.keys().all(|k| k == "allOf" || ANNOTATIONS.contains(&k.as_str()))) {
                for (k, x) in o.iter().filter(|(k, _)| *k != "allOf") {
                    inner.insert(k.clone(), x.clone());
                }
                *o = inner;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(fold_annotated_refs),
        _ => {}
    }
}

/// The file a document goes to in a template: `schemas/<host>_<path with / as _>`.
pub fn document_file(url: &str) -> String {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let name: String = rest.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    let name = if name.ends_with(".json") { name } else { format!("{name}.json") };
    format!("{SCHEMAS_DIR}{name}")
}

/// A file of a template's `schemas/` folder: one level, `[A-Za-z0-9._-]` and `.json`.
pub fn is_document_file(name: &str) -> bool {
    name.strip_prefix(SCHEMAS_DIR).is_some_and(|n| n.len() > 5 && n.len() <= 200 && n.ends_with(".json") && !n.starts_with('.') && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
}

/// A template's `data` (TODO §3.3): `{ schema, schema_obj_id?, wizard?, bindings? }`. `schema` is in `schemas` with
/// what it uses, declares the type of its instances and compiles; `schema_obj_id` is the ObjId of a final version (and
/// only of one); the wizard's steps name fields by JSON Pointer; a group binding names a group of the permission design
/// (`groups`), a table binding maps fields to pointers into each item or to constants.
pub fn check_declaration(decl: &Value, schemas: &Schemas, groups: &BTreeSet<String>) -> Result<(), String> {
    let o = decl.as_object().ok_or("data is an object { schema, schema_obj_id?, wizard?, bindings? }")?;
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "schema" | "schema_obj_id" | "wizard" | "bindings")) {
        return Err(format!("data: unknown key {k} (schema, schema_obj_id, wizard, bindings)"));
    }
    let url = o.get("schema").and_then(Value::as_str).filter(|u| is_https_url(u)).ok_or("data.schema is the https URL of a schema document")?;
    let used = schemas.closure(url)?;
    schemas.obj_type(url)?;
    for (u, doc) in &used {
        if let Some(locked) = locked().get(u) {
            let got = schema_obj_id(doc).map_err(|e| e.detail)?;
            if &got != locked {
                return Err(format!("{u} is a final version whose ObjId is {locked}; the package's is {got}"));
            }
        }
    }
    let root = schema_obj_id(&used[url]).map_err(|e| e.detail)?;
    match (o.get("schema_obj_id"), is_final(url)) {
        (Some(id), true) if id.as_str() == Some(root.as_str()) => {}
        (Some(id), true) => return Err(format!("data.schema_obj_id {id} is not the ObjId of {url} ({root})")),
        (None, true) => return Err(format!("data.schema_obj_id is required for the final version {url} ({root})")),
        (Some(_), false) => return Err(format!("data.schema_obj_id goes with a final version (…/v1.json on); {url} is a draft")),
        (None, false) => {}
    }
    schemas.check(url)?;
    if let Some(w) = o.get("wizard") {
        check_wizard(w)?;
    }
    if let Some(b) = o.get("bindings") {
        let list = b.as_array().filter(|l| l.len() <= MAX_BINDINGS).ok_or_else(|| format!("data.bindings is a list of at most {MAX_BINDINGS}"))?;
        for (i, b) in list.iter().enumerate() {
            check_binding(b, groups).map_err(|e| format!("data.bindings[{i}]: {e}"))?;
        }
    }
    Ok(())
}

fn short_text(v: Option<&Value>, max: usize, required: bool) -> bool {
    match v {
        None => !required,
        Some(t) => t.as_str().is_some_and(|t| (!required || !t.trim().is_empty()) && t.chars().count() <= max),
    }
}

fn check_wizard(w: &Value) -> Result<(), String> {
    let o = w.as_object().filter(|o| o.keys().all(|k| k == "steps")).ok_or("data.wizard is { steps: [{ title, description?, fields }] }")?;
    let steps = o.get("steps").and_then(Value::as_array).filter(|s| !s.is_empty() && s.len() <= MAX_STEPS).ok_or_else(|| format!("data.wizard.steps: 1…{MAX_STEPS} steps"))?;
    for (i, s) in steps.iter().enumerate() {
        let so = s.as_object().ok_or_else(|| format!("data.wizard.steps[{i}] is {{ title, description?, fields }}"))?;
        if let Some(k) = so.keys().find(|k| !matches!(k.as_str(), "title" | "description" | "fields")) {
            return Err(format!("data.wizard.steps[{i}]: unknown key {k}"));
        }
        if !short_text(so.get("title"), 128, true) || !short_text(so.get("description"), 1000, false) {
            return Err(format!("data.wizard.steps[{i}]: title 1…128 characters, description at most 1000"));
        }
        let fields = so.get("fields").and_then(Value::as_array).filter(|f| !f.is_empty() && f.len() <= MAX_STEP_FIELDS).ok_or_else(|| format!("data.wizard.steps[{i}].fields: 1…{MAX_STEP_FIELDS}"))?;
        for f in fields {
            let ok = match f {
                Value::String(p) => is_pointer(p) && !p.is_empty(),
                Value::Object(fo) => {
                    fo.keys().all(|k| matches!(k.as_str(), "field" | "title" | "description"))
                        && fo.get("field").and_then(Value::as_str).is_some_and(|p| is_pointer(p) && !p.is_empty())
                        && short_text(fo.get("title"), 128, false)
                        && short_text(fo.get("description"), 1000, false)
                }
                _ => false,
            };
            if !ok {
                return Err(format!("data.wizard.steps[{i}].fields: a JSON Pointer (/…) or {{ field, title?, description? }}"));
            }
        }
    }
    Ok(())
}

/// `fields { <field id>: <JSON Pointer into the item> | { const } }`: how an item becomes a row of a table.
pub fn check_fields(v: Option<&Value>) -> Result<(), String> {
    let fields = v.and_then(Value::as_object).filter(|f| !f.is_empty() && f.len() <= MAX_BINDING_FIELDS).ok_or_else(|| format!("fields: 1…{MAX_BINDING_FIELDS} {{ <field id>: <JSON Pointer into the item> | {{ const }} }}"))?;
    for (fid, v) in fields {
        let ok = !fid.is_empty()
            && fid.len() <= 64
            && match v {
                Value::String(p) => is_pointer(p),
                Value::Object(c) => c.len() == 1 && c.get("const").is_some_and(|x| !x.is_object() && !x.is_array()),
                _ => false,
            };
        if !ok {
            return Err(format!("fields.{fid}: a JSON Pointer into the item or {{ const: <a text, number, boolean or null> }}"));
        }
    }
    Ok(())
}

fn check_binding(b: &Value, groups: &BTreeSet<String>) -> Result<(), String> {
    let o = b.as_object().ok_or("a binding is { from, to: group, group } or { from, to: table, table, fields }")?;
    if !o.get("from").and_then(Value::as_str).is_some_and(is_pointer) {
        return Err("from is a JSON Pointer into the data".into());
    }
    match o.get("to").and_then(Value::as_str) {
        Some("group") => {
            if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "from" | "to" | "group")) {
                return Err(format!("unknown key {k} (from, to, group)"));
            }
            let g = o.get("group").and_then(Value::as_str).ok_or("group names a group of the template's permission design")?;
            if !groups.contains(g) {
                return Err(format!("group {g} is not a group of the template's permission design"));
            }
        }
        Some("table") => {
            if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "from" | "to" | "table" | "fields")) {
                return Err(format!("unknown key {k} (from, to, table, fields)"));
            }
            if !o.get("table").and_then(Value::as_str).is_some_and(aiworkspace_core::id::is_valid_id) {
                return Err("table is the entity id of a table of the template".into());
            }
            check_fields(o.get("fields"))?;
        }
        _ => return Err("to is group or table".into()),
    }
    Ok(())
}

/// The table bindings' rows (`table.insert_records`, one per binding with rows) and the group bindings' members:
/// `from` names an array (each item a row or a person) or one object; a person is a string, else its `user_id`, else
/// its `did` — one with neither is reported, not added.
pub struct Bound {
    pub inserts: Vec<Value>,
    pub groups: Vec<(String, Vec<String>, Vec<Value>)>,
    pub summary: Vec<Value>,
}

fn items(data: &Value, from: &str) -> Vec<Value> {
    match data.pointer(from) {
        Some(Value::Array(a)) => a.clone(),
        Some(o @ Value::Object(_)) => vec![o.clone()],
        Some(s @ Value::String(_)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

pub fn bind(bindings: &[Value], data: &Value) -> Bound {
    let mut out = Bound { inserts: Vec::new(), groups: Vec::new(), summary: Vec::new() };
    for (bi, b) in bindings.iter().enumerate() {
        let from = b["from"].as_str().unwrap_or("");
        let list = items(data, from);
        match b["to"].as_str() {
            Some("group") => {
                let group = b["group"].as_str().unwrap_or("").to_string();
                let (mut members, mut skipped) = (Vec::new(), Vec::new());
                for (i, item) in list.iter().enumerate() {
                    let who = match item {
                        Value::String(s) => Some(s.clone()),
                        Value::Object(o) => o.get("user_id").or_else(|| o.get("did")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
                        _ => None,
                    };
                    match who {
                        Some(m) if !members.contains(&m) => members.push(m),
                        Some(_) => {}
                        None => skipped.push(json!({ "pointer": format!("{from}/{i}"), "name": item.get("name") })),
                    }
                }
                out.summary.push(json!({ "to": "group", "group": group, "members": members, "skipped": skipped }));
                out.groups.push((group, members, skipped));
            }
            Some("table") => {
                let table = b["table"].as_str().unwrap_or("").to_string();
                let fields = b["fields"].as_object().cloned().unwrap_or_default();
                let mut records = Vec::new();
                for (i, item) in list.iter().enumerate() {
                    let mut values = Map::new();
                    for (fid, how) in &fields {
                        let v = match how {
                            Value::String(p) => item.pointer(p).cloned(),
                            other => other.get("const").cloned(),
                        };
                        if let Some(v) = v.filter(|v| !v.is_null()) {
                            values.insert(fid.clone(), v);
                        }
                    }
                    records.push(json!({ "record_id": format!("b{bi}-{i}"), "values": values }));
                }
                out.summary.push(json!({ "to": "table", "table": table, "records": records.len() }));
                if !records.is_empty() {
                    out.inserts.push(json!({ "op": "table.insert_records", "source_id": table, "records": records }));
                }
            }
            _ => {}
        }
    }
    out
}

/// The instance of the data a Workspace was made from (TODO §3.5): `{ schema, data }` as a NamedObject of the type
/// the schema declares.
pub fn instance(obj_type: &str, schema: &str, data: &Value) -> WsResult<(ObjId, String)> {
    canonical::named_object(obj_type, &json!({ "schema": schema, "data": data }))
}

/// `data` as a creation hands it over: a JSON object of at most `MAX_DATA_BYTES`.
pub fn check_size(data: &Value) -> WsResult<()> {
    if data.to_string().len() > MAX_DATA_BYTES {
        return Err(WsError::limit(format!("data is at most {MAX_DATA_BYTES} bytes of JSON")));
    }
    Ok(())
}

/// The refusal of data that does not conform: every problem with its pointer.
pub fn refused(problems: Vec<Value>) -> WsError {
    let first = problems.first().map(|p| format!("{} ({})", p["pointer"].as_str().unwrap_or(""), p["keyword"].as_str().unwrap_or(""))).unwrap_or_default();
    WsError::sub(Code::InvalidSchema, "TEMPLATE_DATA_INVALID", format!("the data does not fit the template's schema: {} problem(s), first {first}", problems.len()))
        .with_data(json!({ "problems": problems }))
}
