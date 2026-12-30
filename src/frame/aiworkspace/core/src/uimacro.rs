//! Front-end macros: a macro whose manifest has a `ui` contract. It runs in the page of the person who clicks, in the
//! program sandbox, reads the Blocks its button binds, asks with the host's dialogs, makes pages from sample canvases and
//! writes rows with the rights of that person, and hands declared values to one published background macro. The contract
//! names what the script may use; a button binds each name to a Block, a canvas, a table, a wish or a preset
//! (`on.click.ui`).

use crate::canonical::canonical_json;
use crate::commands::{check_param, enum_values};
use crate::error::{WsError, WsResult};
use crate::id::is_valid_id;
use crate::wish::is_input_name;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// The `aiws` program API of a macro with a `ui` contract. An older host does not know it and refuses to run it.
pub const UI_API_VERSION: u64 = 5;
pub const MAX_NAMES: usize = 16;
pub const MAX_FIELDS: usize = 32;
pub const MAX_CONTRACT_BYTES: usize = 32 * 1024;
/// What a script may ask of a bound Block: its text, the one selected record, all selected records, the values typed
/// into a form that was not submitted, or an output an extension declares. With `shown: true` a `record` needs no
/// selection where the Block shows a single one, as the page of a task does, and `records` are all the Block shows.
pub const BLOCK_KINDS: &[&str] = &["text", "record", "records", "form", "output"];
pub const FIELD_TYPES: &[&str] = &["text", "line", "enum", "integer", "boolean", "time", "record"];
pub const OUTPUT_TYPES: &[&str] = &["text", "number", "boolean", "record", "json"];
pub const PRESET_TYPES: &[&str] = &["text", "line", "enum", "integer", "boolean"];

fn bad(detail: impl Into<String>) -> WsError {
    WsError::invalid_schema(detail)
}

fn only(o: &Map<String, Value>, keys: &[&str], what: &str) -> WsResult<()> {
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(bad(format!("{what}: unknown key {k}"))),
        None => Ok(()),
    }
}

fn short(v: Option<&Value>, max: usize) -> bool {
    v.is_none_or(|x| x.as_str().is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= max && !s.contains('\0')))
}

fn flag(o: &Map<String, Value>, key: &str) -> bool {
    o.get(key).is_none_or(Value::is_boolean)
}

pub fn is_ui_macro(manifest: &Value) -> bool {
    manifest.get("ui").is_some()
}

/// The named entries of one part of a contract or a binding, each an object.
fn named<'a>(o: &'a Map<String, Value>, part: &str, what: &str) -> WsResult<Vec<(&'a String, &'a Map<String, Value>)>> {
    let Some(v) = o.get(part) else { return Ok(Vec::new()) };
    let map = v.as_object().ok_or_else(|| bad(format!("{what}.{part} must be an object")))?;
    if map.len() > MAX_NAMES {
        return Err(WsError::limit(format!("{what}.{part}: at most {MAX_NAMES} names")));
    }
    map.iter()
        .map(|(name, x)| match x.as_object() {
            Some(x) if is_input_name(name) => Ok((name, x)),
            _ => Err(bad(format!("{what}.{part}.{name}: a name and an object"))),
        })
        .collect()
}

fn check_value_spec(at: &str, name: &str, o: &Map<String, Value>, types: &[&str]) -> WsResult<()> {
    let ty = o.get("type").and_then(Value::as_str).unwrap_or("");
    if !types.contains(&ty) {
        return Err(bad(format!("{at}: type is one of {}", types.join(", "))));
    }
    if !short(o.get("title"), 128) || !short(o.get("description"), 1000) || !short(o.get("placeholder"), 256) || !flag(o, "optional") || !flag(o, "readonly") {
        return Err(bad(format!("{at}: title, description and placeholder are texts, optional and readonly true or false")));
    }
    let spec = Value::Object(o.clone());
    let listed = o.get("values").and_then(Value::as_array).map(Vec::len);
    let values = enum_values(&spec);
    if (ty == "enum") != listed.is_some() || listed.is_some_and(|n| n == 0 || n > 64 || n != values.len() || values.iter().any(|v| v.is_empty() || v.len() > 128)) {
        return Err(bad(format!("{at}: values lists 1 to 64 short texts, with enum only")));
    }
    let whole = |k: &str| o.get(k).is_none_or(|v| v.as_i64().is_some());
    if (o.contains_key("min") || o.contains_key("max")) && !matches!(ty, "integer" | "text") || !whole("min") || !whole("max") {
        return Err(bad(format!("{at}: min and max are integers and go with integer or text")));
    }
    if let Some(d) = o.get("default") {
        if ty == "record" {
            return Err(bad(format!("{at}: record has no default")));
        }
        check_param(name, &spec, d).map_err(|e| bad(format!("{at}: default: {}", e.detail)))?;
    }
    Ok(())
}

/// ```json
/// { "blocks": { "plan": { "kind": "record", "title": "TODO", "optional": false } },
///   "dialogs": { "execute": { "title": "…", "submit": "…", "fields": [{ "name": "hint", "type": "text", "optional": true }] } },
///   "backends": { "run": { "title": "…", "params": ["todo", "hint"] } },
///   "samples": { "task": { "title": "…" } }, "tables": { "tasks": { "title": "…", "optional": false } },
///   "config": { "os": { "type": "enum", "values": ["linux", "macos"], "default": "linux" } } }
/// ```
pub fn check_ui(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("manifest.ui must be an object"))?;
    only(o, &["blocks", "dialogs", "backends", "samples", "tables", "config"], "manifest.ui")?;
    if canonical_json(v)?.len() > MAX_CONTRACT_BYTES {
        return Err(WsError::limit(format!("manifest.ui is limited to {MAX_CONTRACT_BYTES} bytes")));
    }
    for (name, b) in named(o, "blocks", "manifest.ui")? {
        let at = format!("manifest.ui.blocks.{name}");
        only(b, &["kind", "title", "description", "optional", "output", "shown"], &at)?;
        let kind = b.get("kind").and_then(Value::as_str).unwrap_or("");
        if !BLOCK_KINDS.contains(&kind) {
            return Err(bad(format!("{at}: kind is one of {}", BLOCK_KINDS.join(", "))));
        }
        if (kind == "output") != b.contains_key("output") || b.get("output").is_some_and(|x| !x.as_str().is_some_and(is_input_name)) {
            return Err(bad(format!("{at}: output names a declared output of an extension, with kind output only")));
        }
        if b.contains_key("shown") && (!matches!(kind, "record" | "records") || !flag(b, "shown")) {
            return Err(bad(format!("{at}: shown is true or false, with kind record or records only")));
        }
        if !short(b.get("title"), 128) || !short(b.get("description"), 1000) || !flag(b, "optional") {
            return Err(bad(format!("{at}: title and description are texts, optional true or false")));
        }
    }
    for (name, d) in named(o, "dialogs", "manifest.ui")? {
        let at = format!("manifest.ui.dialogs.{name}");
        only(d, &["title", "description", "submit", "fields"], &at)?;
        if !short(d.get("title"), 128) || !short(d.get("description"), 1000) || !short(d.get("submit"), 64) {
            return Err(bad(format!("{at}: title, description and submit are texts")));
        }
        let fields = d.get("fields").and_then(Value::as_array).filter(|a| a.len() <= MAX_FIELDS).ok_or_else(|| bad(format!("{at}: fields lists at most {MAX_FIELDS} fields")))?;
        let mut seen = BTreeSet::new();
        for f in fields {
            let fo = f.as_object().ok_or_else(|| bad(format!("{at}: a field is an object")))?;
            let fname = fo.get("name").and_then(Value::as_str).filter(|n| is_input_name(n)).ok_or_else(|| bad(format!("{at}: a field needs a name")))?;
            let at = format!("{at}.{fname}");
            if !seen.insert(fname) {
                return Err(bad(format!("{at}: named twice")));
            }
            only(fo, &["name", "type", "title", "description", "placeholder", "optional", "readonly", "values", "min", "max", "default"], &at)?;
            check_value_spec(&at, fname, fo, FIELD_TYPES)?;
        }
    }
    for (name, b) in named(o, "backends", "manifest.ui")? {
        let at = format!("manifest.ui.backends.{name}");
        only(b, &["title", "description", "params"], &at)?;
        let params_ok = b.get("params").is_none_or(|p| p.as_array().is_some_and(|a| a.len() <= crate::commands::MAX_PARAMS && a.iter().all(|x| x.as_str().is_some_and(is_input_name))));
        if !short(b.get("title"), 128) || !short(b.get("description"), 1000) || !params_ok {
            return Err(bad(format!("{at}: title and description are texts, params lists parameter names")));
        }
    }
    for part in ["samples", "tables"] {
        for (name, x) in named(o, part, "manifest.ui")? {
            let at = format!("manifest.ui.{part}.{name}");
            only(x, &["title", "description", "optional"], &at)?;
            if !short(x.get("title"), 128) || !short(x.get("description"), 1000) || !flag(x, "optional") {
                return Err(bad(format!("{at}: title and description are texts, optional true or false")));
            }
        }
    }
    for (name, c) in named(o, "config", "manifest.ui")? {
        let at = format!("manifest.ui.config.{name}");
        only(c, &["type", "title", "description", "values", "min", "max", "default"], &at)?;
        check_value_spec(&at, name, c, PRESET_TYPES)?;
    }
    Ok(())
}

/// The outputs an HTML control declares (`component.json` `outputs`): `{ <name>: { type, title?, description?, from? } }`.
/// A front-end macro reads them by name (`kind: "output"`): the running control answers `aiws.on('output')`, one that is
/// not running is read from `from` (`config.<key>`).
pub fn check_outputs(v: &Value) -> WsResult<()> {
    let o = v.as_object().filter(|o| o.len() <= MAX_NAMES).ok_or_else(|| bad(format!("outputs must be an object of at most {MAX_NAMES} names")))?;
    for (name, x) in o {
        let at = format!("outputs.{name}");
        let x = x.as_object().filter(|_| is_input_name(name)).ok_or_else(|| bad(format!("{at}: a name and {{ type, title?, description?, from? }}")))?;
        only(x, &["type", "title", "description", "from"], &at)?;
        if !x.get("type").and_then(Value::as_str).is_some_and(|t| OUTPUT_TYPES.contains(&t)) {
            return Err(bad(format!("{at}: type is one of {}", OUTPUT_TYPES.join(", "))));
        }
        let from_ok = x.get("from").is_none_or(|f| f.as_str().and_then(|f| f.strip_prefix("config.")).is_some_and(|k| !k.is_empty() && k.len() <= 128));
        if !short(x.get("title"), 128) || !short(x.get("description"), 1000) || !from_ok {
            return Err(bad(format!("{at}: title and description are texts, from is config.<key>")));
        }
    }
    Ok(())
}

/// What a button gives a front-end macro (`on.click.ui`): `{ blocks, dialogs: { <name>: { cell_id } }, backends:
/// { <name>: { wish_id } }, samples, tables: { <name>: { entity_id } }, config: { <name>: text | number | boolean } }`. A
/// sample is a canvas or a canvas folder. That the names are declared and the targets
/// exist is judged when the button is used: a macro may be edited under its buttons.
pub fn check_ui_binding(v: &Value) -> WsResult<()> {
    let o = v.as_object().ok_or_else(|| bad("on.ui must be an object"))?;
    only(o, &["blocks", "dialogs", "backends", "samples", "tables", "config"], "on.ui")?;
    for (part, key) in [("blocks", "cell_id"), ("dialogs", "cell_id"), ("backends", "wish_id"), ("samples", "entity_id"), ("tables", "entity_id")] {
        for (name, target) in named(o, part, "on.ui")? {
            if target.len() != 1 || !target.get(key).and_then(Value::as_str).is_some_and(is_valid_id) {
                return Err(bad(format!("on.ui.{part}.{name} must be {{ {key} }}")));
            }
        }
    }
    if let Some(c) = o.get("config") {
        let c = c.as_object().filter(|c| c.len() <= MAX_NAMES).ok_or_else(|| bad(format!("on.ui.config must be an object of at most {MAX_NAMES} names")))?;
        if let Some((name, _)) = c.iter().find(|(name, v)| !is_input_name(name) || !(v.is_string() || v.is_number() || v.is_boolean())) {
            return Err(bad(format!("on.ui.config.{name}: a text, a number or true / false")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn contract() -> Value {
        json!({
            "blocks": { "goal": { "kind": "text", "optional": true }, "plan": { "kind": "record", "title": "TODO", "shown": true }, "pick": { "kind": "output", "output": "choice" } },
            "dialogs": { "execute": { "title": "Run", "fields": [
                { "name": "os", "type": "enum", "values": ["linux", "macos"], "default": "linux" },
                { "name": "hint", "type": "text", "optional": true, "max": 2000 },
                { "name": "todo", "type": "record", "readonly": true },
            ] } },
            "backends": { "run": { "title": "Run", "params": ["todo", "os", "hint"] } },
            "samples": { "task": { "title": "Task page" } }, "tables": { "tasks": { "title": "Tasks", "optional": true } },
            "config": { "os": { "type": "enum", "values": ["linux", "macos"], "default": "macos" }, "deep": { "type": "boolean", "default": false } },
        })
    }

    #[test]
    fn a_contract_names_what_the_script_uses() {
        check_ui(&contract()).unwrap();
        check_ui(&json!({})).unwrap();
        for (path, value) in [
            ("/blocks/goal/kind", json!("dom")),
            ("/blocks/goal/output", json!("x")),
            ("/blocks/goal/shown", json!(true)),
            ("/blocks/plan/shown", json!("yes")),
            ("/blocks/pick/output", json!(1)),
            ("/dialogs/execute/fields/0/values", json!([])),
            ("/dialogs/execute/fields/0/default", json!("bsd")),
            ("/dialogs/execute/fields/1/name", json!("os")),
            ("/dialogs/execute/fields/2/default", json!("r1")),
            ("/backends/run/params", json!(["a b"])),
            ("/backends/run/wish_id", json!("w")),
            ("/samples/task/entity_id", json!("s")),
            ("/tables/tasks/optional", json!(1)),
            ("/config/deep/type", json!("record")),
            ("/config/deep/default", json!("no")),
        ] {
            let mut c = contract();
            let (parent, key) = path.rsplit_once('/').unwrap();
            c.pointer_mut(parent).unwrap()[key] = value;
            assert!(check_ui(&c).is_err(), "{path}");
        }
    }

    #[test]
    fn a_control_declares_its_outputs() {
        check_outputs(&json!({ "choice": { "type": "text", "title": "Choice", "from": "config.choice" }, "row": { "type": "record" } })).unwrap();
        for wrong in [json!([]), json!({ "a b": { "type": "text" } }), json!({ "x": { "type": "dom" } }), json!({ "x": { "type": "text", "from": "choice" } }), json!({ "x": { "type": "text", "value": 1 } })] {
            assert!(check_outputs(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_binding_names_blocks_and_macros() {
        check_ui_binding(&json!({ "blocks": { "plan": { "cell_id": "tasks-view" } }, "dialogs": { "execute": { "cell_id": "form" } }, "backends": { "run": { "wish_id": "w" } }, "samples": { "task": { "entity_id": "page" } }, "tables": { "tasks": { "entity_id": "t" } }, "config": { "os": "linux", "deep": false, "n": 0 } })).unwrap();
        for wrong in [
            json!([]),
            json!({ "wish": {} }),
            json!({ "blocks": { "plan": { "cell_id": "a", "selector": 1 } } }),
            json!({ "blocks": { "plan": { "wish_id": "a" } } }),
            json!({ "backends": { "run": { "wish_id": "" } } }),
            json!({ "samples": { "task": { "cell_id": "a" } } }),
            json!({ "config": { "os": { "a": 1 } } }),
            json!({ "config": { "os": null } }),
        ] {
            assert!(check_ui_binding(&wrong).is_err(), "{wrong}");
        }
    }
}
