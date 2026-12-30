use crate::access::Access;
use crate::filter;
use crate::id::is_valid_id;
use crate::model::{EntityRow, JsonMap, ReadCtx, TablePage, TYPE_CELL, TYPE_TABLE};
use crate::sqlview::ViewDef;
use crate::value::{self, FieldDef, FieldType, ReferencePurpose};
use crate::{read, reldate, types, Code, WsError, WsResult};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Applied {
    pub values: JsonMap,
    pub surface: Option<String>,
}

fn broken(id: &str, code: &str) -> WsError {
    WsError::sub(Code::InvalidOperation, "VIEW_BROKEN", format!("parameter {id}: {code}")).with_data(json!({"code":code,"param":id}))
}

fn valid(ty: &str, v: &Value) -> bool {
    match ty {
        "number" => v.is_number(),
        "text" => v.is_string(),
        "date" => v
            .as_str()
            .is_some_and(|v| value::parse_date(v).is_some() || reldate::RelDate::parse(v).is_some()),
        "select" => v.as_str().is_some_and(|s| !s.is_empty()),
        "person" => v.as_str().is_some_and(value::is_principal_id),
        "record" => v.as_str().is_some_and(is_valid_id),
        _ => false,
    }
}

fn check_value(id: &str, def: &Value, v: &Value) -> WsResult<()> {
    if v.is_null() || def.get("empty_value") == Some(v) || def.get("all_value") == Some(v) {
        return Ok(());
    }
    if !valid(def["type"].as_str().unwrap_or(""), v) {
        return Err(broken(id, "PARAM_TYPE"));
    }
    if def["options"]
        .as_array()
        .is_some_and(|list| !list.iter().any(|item| item.get("value").unwrap_or(item) == v))
    {
        return Err(broken(id, "PARAM_OPTION"));
    }
    Ok(())
}

pub fn definitions(params: &Value) -> WsResult<BTreeMap<&str, &Value>> {
    let mut defs = BTreeMap::new();
    if params.get("embedded").is_some_and(|v| !v.is_boolean()) {
        return Err(broken("", "PARAM_DECLARATION"));
    }
    let Some(raw) = params.get("definitions") else { return Ok(defs) };
    let list = raw
        .as_array()
        .filter(|a| a.len() <= 8)
        .ok_or_else(|| WsError::invalid_op("params.definitions must hold at most 8 items"))?;
    for def in list {
        let id = def["id"]
            .as_str()
            .filter(|id| is_valid_id(id))
            .ok_or_else(|| WsError::invalid_op("params.definitions[].id required"))?;
        let ty = def["type"].as_str().unwrap_or("");
        if defs.insert(id, def).is_some()
            || !matches!(ty, "number" | "text" | "date" | "select" | "record" | "person")
            || def.get("title").is_some_and(|t| !t.is_string())
            || def.get("expose").is_some_and(|v| !v.is_boolean())
            || ["all_value", "empty_value"].iter().any(|key| def.get(key).is_some_and(|v| !v.is_string()))
            || def.get("all_value").is_some_and(|v| Some(v) == def.get("empty_value"))
            || params.get(id).is_some()
        {
            return Err(broken(id, "PARAM_DECLARATION"));
        }
        if let Some(from) = def.get("from") {
            if !from["entity_id"].as_str().or(from["table"].as_str()).is_some_and(is_valid_id)
                || !from["field"].as_str().is_some_and(is_valid_id)
                || def.get("options").is_some()
            {
                return Err(broken(id, "PARAM_SOURCE"));
            }
        }
        if let Some(options) = def.get("options") {
            let mut seen = BTreeSet::new();
            for item in options.as_array().ok_or_else(|| broken(id, "PARAM_OPTION"))? {
                let v = item.get("value").unwrap_or(item);
                if !valid(ty, v) || item.get("label").is_some_and(|l| !l.is_string()) || !seen.insert(v.to_string()) {
                    return Err(broken(id, "PARAM_OPTION"));
                }
            }
        }
        for v in def.get("default").into_iter().chain(params["defaults"].get(id)) {
            if ty != "person" || v != &json!({"$viewer":true}) {
                check_value(id, def, v)?;
            }
        }
    }
    if let Some(defaults) = params.get("defaults") {
        for id in defaults
            .as_object()
            .ok_or_else(|| WsError::invalid_op("params.defaults must be an object"))?
            .keys()
        {
            if !defs.contains_key(id.as_str()) {
                return Err(broken(id, "PARAM_UNKNOWN"));
            }
        }
    }
    Ok(defs)
}

pub fn validate_exposed(config: &Value, patch: &Value) -> WsResult<()> {
    let defs = definitions(config)?;
    let patch = patch.as_object().ok_or_else(|| broken("", "PARAM_TYPE"))?;
    for (id, value) in patch {
        let def = defs.get(id.as_str()).filter(|def| def["expose"] == true).ok_or_else(|| broken(id, "PARAM_UNKNOWN"))?;
        check_value(id, def, value)?;
    }
    Ok(())
}

pub fn dynamic(f: &Value) -> bool {
    f.get("when").is_some()
        || f["value"].get("$param").is_some()
        || f["value"].get("$viewer").is_some()
        || f.get("arg").is_some_and(dynamic)
        || f["args"].as_array().is_some_and(|a| a.iter().any(dynamic))
}

pub fn configurable(e: &EntityRow) -> bool {
    e.payload
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|k| types::is_data_control(k) || k == types::COMPOSITE)
        || e.payload
            .get("view")
            .and_then(|v| v["type"].as_str())
            .is_some_and(|k| matches!(k, "html" | "declarative" | "table"))
}

pub fn requires_format(e: &EntityRow) -> bool {
    if e.payload.get("kind").and_then(Value::as_str) == Some("params") {
        return true;
    }
    fn expression(v: &Value) -> bool {
        match v {
            Value::Object(o) => (o.len() == 1 && o.contains_key("$param")) || o.iter().any(|(k, v)| k != "presets" && expression(v)),
            Value::Array(a) => a.iter().any(expression),
            _ => false,
        }
    }
    if e.payload.get("filter").is_some_and(|f| dynamic(f) || filter::uses_creator(f))
        || e.payload
            .get("config")
            .is_some_and(|c| c["params"].get("definitions").is_some() || (configurable(e) && expression(c)))
        || e.payload.get("inputs").and_then(Value::as_array).is_some_and(|a| {
            a.iter().any(|i| {
                let s = &i["selector"];
                s["kind"] == "table_query" && s.get("filter").is_some_and(dynamic)
                    || matches!(s["kind"].as_str(), Some("table_view" | "table_query")) && s.get("params").is_some()
            })
        })
    {
        return true;
    }
    if !e
        .payload
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|k| types::is_data_control(k) || k == types::COMPOSITE)
    {
        return false;
    }
    e.payload.get("bindings").and_then(Value::as_object).is_some_and(|b| {
        b.values().any(|entry| {
            entry
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(entry))
                .iter()
                .any(|i| matches!(i["selector"]["kind"].as_str(), Some("table_view" | "table_query")))
        })
    })
}

pub fn validate_config(ctx: &dyn ReadCtx, at: &str, config: &Value) -> WsResult<()> {
    fn references<'a>(v: &'a Value, found: &mut BTreeSet<&'a str>) -> WsResult<()> {
        match v {
            Value::Object(o) if o.len() == 1 && o.contains_key("$param") => {
                found.insert(o["$param"].as_str().ok_or_else(|| broken("", "PARAM_EXPRESSION"))?);
            }
            Value::Object(o) => {
                for (key, value) in o {
                    if key != "presets" {
                        references(value, found)?
                    }
                }
            }
            Value::Array(list) => {
                for value in list {
                    references(value, found)?
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut found = BTreeSet::new();
    references(config, &mut found)?;
    if found.is_empty() {
        return Ok(());
    }
    let surface = crate::plan::surface_of(ctx, at)?;
    let declared = surface.as_ref().and_then(|s| s.payload.get("config")?.get("params")).unwrap_or(&Value::Null);
    let defs = definitions(declared)?;
    for id in found {
        if !defs.contains_key(id) {
            return Err(broken(id, "PARAM_UNKNOWN"));
        }
    }
    Ok(())
}

pub fn validate_selector(ctx: &dyn ReadCtx, access: &Access, at: &str, source: &str, selector: &Value) -> WsResult<()> {
    let view = selector["kind"] == "table_view";
    if !view && selector["kind"] != "table_query" {
        return Ok(());
    }
    let table = read::readable_entity(ctx, access, source)?;
    if !table.alive() || table.type_id != TYPE_TABLE {
        return Err(WsError::invalid_op("table selector requires a live table"));
    }
    if view {
        let id = selector["cell_id"].as_str().ok_or_else(|| WsError::invalid_op("table_view.cell_id required"))?;
        let cell = read::readable_entity(ctx, access, id)?;
        if !cell.alive()
            || cell.type_id != TYPE_CELL
            || cell.payload.get("view").and_then(|v| v["type"].as_str()) != Some("table")
            || cell.payload.get("source_ref").and_then(value::reference_entity_id) != Some(source)
        {
            return Err(WsError::invalid_op("cell_id is not a view of this table"));
        }
    }
    if let Some(f) = selector.get("filter").filter(|v| !v.is_null()) {
        let live = filter::live_fields(ctx, source)?.into_iter().map(|f| (f.field_id, f.def)).collect();
        if dynamic(f) {
            bind(
                ctx,
                access,
                selector["cell_id"].as_str().unwrap_or(at),
                &live,
                &mut Some(f.clone()),
                selector.get("params"),
                true,
            )?;
        } else {
            filter::compile(f, &live)?;
        }
    }
    Ok(())
}

fn compatible(ty: &str, field: &FieldDef) -> bool {
    ty == field.ty.as_str() || (ty == "record" && field.ref_purpose == Some(ReferencePurpose::Record)) || (ty == "select" && field.ty == FieldType::MultiSelect)
}

enum Operand {
    Value(Value),
    Empty,
    Omit,
}

fn substitute(f: &mut Value, apply: &mut impl FnMut(&str, &Value, &str) -> WsResult<Operand>) -> WsResult<bool> {
    match f["op"].as_str() {
        Some("and" | "or") => {
            if let Some(when) = f.as_object_mut().and_then(|o| o.remove("when")) {
                if matches!(apply("", &when, "when")?, Operand::Omit) {
                    return Ok(false);
                }
            }
            let Some(args) = f.get_mut("args").and_then(Value::as_array_mut).filter(|a| !a.is_empty()) else {
                return Ok(true);
            };
            let mut kept = Vec::new();
            for mut a in std::mem::take(args) {
                if substitute(&mut a, apply)? {
                    kept.push(a)
                }
            }
            *args = kept;
            Ok(!args.is_empty())
        }
        Some("not") => substitute(&mut f["arg"], apply),
        Some("cmp") if dynamic(f) => {
            match apply(f["field_id"].as_str().unwrap_or(""), &f["value"], f["operator"].as_str().unwrap_or(""))? {
                Operand::Omit => return Ok(false),
                Operand::Empty => {
                    f["operator"] = json!("is_empty");
                    f.as_object_mut().unwrap().remove("value");
                }
                Operand::Value(value) => {
                    f["value"] = if !value.is_array() && matches!(f["operator"].as_str(), Some("in" | "has_any" | "has_all")) {
                        json!([value])
                    } else {
                        value
                    };
                }
            }
            Ok(true)
        }
        _ => Ok(true),
    }
}

pub fn bind(
    ctx: &dyn ReadCtx,
    access: &Access,
    at: &str,
    live: &BTreeMap<String, FieldDef>,
    filter: &mut Option<Value>,
    overrides: Option<&Value>,
    checking: bool,
) -> WsResult<Applied> {
    let mut applied = Applied::default();
    let explicit = overrides
        .map(|v| v.as_object().ok_or_else(|| WsError::invalid_op("params must be an object")))
        .transpose()?;
    if !filter.as_ref().is_some_and(dynamic) && explicit.is_none_or(|p| p.is_empty()) {
        return Ok(applied);
    }
    let surface = crate::plan::surface_of(ctx, at)?;
    let config = match surface.as_ref() {
        Some(s) if s.alive() && access.can_read(ctx, s)? => s.payload.get("config").and_then(|c| c.get("params")).unwrap_or(&Value::Null),
        _ => &Value::Null,
    };
    let defs = definitions(config)?;
    for (id, value) in explicit.into_iter().flatten() {
        let def = defs.get(id.as_str()).ok_or_else(|| broken(id, "PARAM_UNKNOWN"))?;
        check_value(id, def, value)?;
    }
    let Some(f) = filter.as_mut() else { return Ok(applied) };
    let mut sample = f.clone();
    substitute(&mut sample, &mut |field, expr, operator| {
        let system = filter::system_field(field);
        let def = live.get(field).or(system.as_ref());
        if expr == &json!({"$viewer":true}) {
            let def = def.ok_or_else(|| broken(field, "FIELD_DELETED"))?;
            if def.ty != FieldType::Person {
                return Err(broken(field, "PARAM_TYPE"));
            }
            return Ok(Operand::Value(json!("viewer")));
        }
        let id = expr["$param"]
            .as_str()
            .filter(|_| expr.as_object().is_some_and(|o| o.keys().all(|k| k == "$param" || k == "lookup_tokens")))
            .ok_or_else(|| broken(field, "PARAM_EXPRESSION"))?;
        let d = defs.get(id).ok_or_else(|| broken(id, "PARAM_UNKNOWN"))?;
        let ty = d["type"].as_str().unwrap_or("");
        if let Some(from) = d.get("from") {
            let source_id = from["entity_id"].as_str().or(from["table"].as_str()).unwrap();
            let table = read::readable_entity(ctx, access, source_id)?;
            let field = ctx.field(source_id, from["field"].as_str().unwrap())?.filter(|f| f.alive());
            if !table.alive() || table.type_id != TYPE_TABLE || !field.is_some_and(|f| compatible(ty, &f.def)) {
                return Err(broken(id, "PARAM_SOURCE"));
            }
        }
        if operator == "when" && field.is_empty() && expr.get("lookup_tokens").is_none() {
            return Ok(Operand::Value(json!(true)));
        }
        let def = def.ok_or_else(|| broken(field, "FIELD_DELETED"))?;
        if let Some(lookup) = expr.get("lookup_tokens") {
            let key = lookup.as_str().filter(|key| is_valid_id(key)).ok_or_else(|| broken(id, "PARAM_EXPRESSION"))?;
            let source_id = def.ref_table.as_deref().filter(|_| def.ref_purpose == Some(ReferencePurpose::Record))
                .ok_or_else(|| broken(id, "PARAM_TYPE"))?;
            if ty != "text" || operator != "in" || d.get("empty_value").is_some() {
                return Err(broken(id, "PARAM_TYPE"));
            }
            let table = read::readable_entity(ctx, access, source_id)?;
            if !table.alive() || table.type_id != TYPE_TABLE || types::is_url_table(&table)
                || !ctx.field(source_id, key)?.is_some_and(|f| f.alive() && matches!(f.def.ty, FieldType::Text | FieldType::MultiSelect))
            {
                return Err(broken(id, "PARAM_SOURCE"));
            }
            return Ok(Operand::Value(json!([])));
        }
        if !compatible(ty, def) || (d.get("empty_value").is_some() && operator != "eq") {
            return Err(broken(id, "PARAM_TYPE"));
        }
        Ok(Operand::Value(match ty {
            "number" => json!(0),
            "date" => json!("D0"),
            "select" => json!(def.options.as_ref().and_then(|o| o.first()).map(|o| o.option_id.as_str()).unwrap_or("")),
            _ => json!("value"),
        }))
    })?;
    filter::compile(&sample, live)?;
    if checking {
        return Ok(applied);
    }
    if !substitute(f, &mut |field, expr, _| {
        let (id, value) = if let Some(id) = expr["$param"].as_str() {
            let def = defs[id];
            applied.surface = surface.as_ref().map(|s| s.entity_id.clone());
            let v = explicit
                .and_then(|o| o.get(id))
                .or_else(|| config["defaults"].get(id))
                .or_else(|| def.get("default"))
                .unwrap_or(&Value::Null);
            let chosen = if v == &json!({"$viewer":true}) { json!(access.principal) } else { v.clone() };
            check_value(id, def, &chosen)?;
            (id, chosen)
        } else {
            ("$viewer", json!(access.principal))
        };
        applied.values.insert(id.into(), value.clone());
        if let Some(def) = defs.get(id) {
            if value.is_null() || def.get("all_value") == Some(&value) {
                return Ok(Operand::Omit);
            }
            if def.get("empty_value") == Some(&value) {
                return Ok(Operand::Empty);
            }
        }
        if let Some(key) = expr["lookup_tokens"].as_str() {
            let table = live.get(field).and_then(|f| f.ref_table.as_deref()).ok_or_else(|| broken(id, "PARAM_SOURCE"))?;
            let mut matches = Vec::new();
            ctx.scan_records(table, &mut |row| {
                let found = match row.values.get(key) {
                    Some(Value::Array(list)) => list.contains(&value),
                    Some(Value::String(text)) => text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '，' | '、')) // i18n-exempt: separators people type
                        .any(|s| !s.is_empty() && value == s),
                    _ => false,
                };
                if row.alive() && found {
                    matches.push(json!(row.record_id));
                }
                Ok(true)
            })?;
            return Ok(Operand::Value(Value::Array(matches)));
        }
        Ok(Operand::Value(value))
    })? {
        *filter = None
    }
    Ok(applied)
}

pub fn resolve(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, at: &str, view: &mut ViewDef, params: Option<&Value>) -> WsResult<Applied> {
    if params.is_none() && !view.filter.as_ref().is_some_and(dynamic) {
        return Ok(Applied::default());
    }
    let live = filter::live_fields(ctx, &table.entity_id)?.into_iter().map(|f| (f.field_id, f.def)).collect();
    bind(ctx, access, at, &live, &mut view.filter, params, false)
}

/// A table read as its selector asks (`table_view { cell_id }` or `table_query`, with `filter`, `sorts`, `fields`,
/// `group`, `tree`, `row_order`, `params`, `limit`, `cursor`, `consistency`, `group_order`, `group_limit`, `tz`): the
/// view with its parameters bound, and how the page is cut.
pub struct TableRead {
    pub view: ViewDef,
    pub applied: Applied,
    pub limit: usize,
    pub cursor: Option<String>,
    pub best_effort: bool,
    /// `group_order: "count_desc"`: groups by count, most first, ties by key (控件机制 TODO G21).
    pub group_by_count: bool,
    /// `group_limit`: the first N groups after ordering.
    pub group_limit: Option<usize>,
    /// The reader's IANA zone.
    pub tz: Option<String>,
}

pub fn table_read(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, s: &Value) -> WsResult<TableRead> {
    if types::is_url_table(table) {
        return Err(WsError::new(Code::DependencyUnavailable, "a URL table needs a source query"));
    }
    let (at, mut view) = if s["kind"] == "table_view" {
        let id = s["cell_id"].as_str().ok_or_else(|| WsError::invalid_op("table_view.cell_id required"))?;
        let c = read::readable_entity(ctx, access, id)?;
        if !c.alive()
            || c.type_id != TYPE_CELL
            || c.payload.get("view").and_then(|v| v["type"].as_str()) != Some("table")
            || c.payload.get("source_ref").and_then(value::reference_entity_id) != Some(&table.entity_id)
        {
            return Err(WsError::invalid_op("cell_id is not a view of this table"));
        }
        (id, ViewDef::of_cell(&c))
    } else {
        (s["surface_id"].as_str().unwrap_or(""), ViewDef { row_order: s.get("row_order").and_then(Value::as_object).cloned(), ..Default::default() })
    };
    if let Some(extra) = s.get("filter").filter(|v| !v.is_null()) {
        view.filter = Some(match view.filter {
            Some(f) => json!({"op":"and","args":[f,extra]}),
            None => extra.clone(),
        });
    }
    let applied = resolve(ctx, access, table, at, &mut view, s.get("params"))?;
    let limit = s
        .get("limit")
        .map_or(Some(100), Value::as_u64)
        .filter(|n| (1..=1000).contains(n))
        .ok_or_else(|| WsError::invalid_op("limit must be 1..1000"))?;
    if let Some(fields) = s.get("fields") {
        view.fields = Some(serde_json::from_value(fields.clone()).map_err(|_| WsError::invalid_op("fields must be strings"))?);
    }
    if let Some(sorts) = s.get("sorts") {
        view.sorts = sorts.as_array().cloned().ok_or_else(|| WsError::invalid_op("sorts must be an array"))?;
    }
    if let Some(group) = s["group"].as_str() {
        view.group = Some(group.to_string());
    }
    if let Some(tree) = s["tree"].as_bool() {
        view.as_tree = tree;
    }
    let group_by_count = match s.get("group_order") {
        None | Some(Value::Null) => false,
        Some(v) if v == "count_desc" => true,
        Some(_) => return Err(WsError::invalid_op("group_order must be count_desc")),
    };
    let group_limit = match s.get("group_limit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|n| (1..=filter::MAX_GROUP_LIMIT).contains(n))
                .ok_or_else(|| WsError::limit(format!("group_limit must be 1..{}", filter::MAX_GROUP_LIMIT)))? as usize,
        ),
    };
    Ok(TableRead {
        view,
        applied,
        limit: limit as usize,
        cursor: s["cursor"].as_str().map(str::to_string),
        best_effort: s["consistency"] == "best_effort",
        group_by_count,
        group_limit,
        tz: s["tz"].as_str().map(str::to_string),
    })
}

/// The groups of a page in the order asked: by key, or by count (most first, ties by key), the first `limit`.
pub fn order_groups(mut groups: Vec<Value>, by_count: bool, limit: Option<usize>) -> Vec<Value> {
    if by_count {
        groups.sort_by(|a, b| b["count"].as_u64().cmp(&a["count"].as_u64()).then_with(|| a["key"].as_str().cmp(&b["key"].as_str())));
    }
    if let Some(n) = limit {
        groups.truncate(n);
    }
    groups
}

/// `doc.read` of a table with a table selector: one page of the rows the view selects, read through the table's
/// logical table ([`ReadCtx::table_page`]). Pages are cut by offset; the cursor pins the query and, unless the read is
/// `best_effort`, the versions of the table and of the tables its view part reads (`SNAPSHOT_EXPIRED` once one moved).
pub fn read_table(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, s: &Value) -> WsResult<Value> {
    use base64::Engine;
    let q = table_read(ctx, access, table, s)?;
    let mut stamp = vec![table.content_rev, table.meta_rev];
    for (_, id) in crate::tableview::bound_tables(table) {
        if let Some(e) = ctx.entity(&id)? {
            stamp.extend([e.content_rev, e.meta_rev]);
        }
    }
    let types: BTreeMap<String, u64> = filter::live_fields(ctx, &table.entity_id)?.into_iter().map(|f| (f.field_id, f.type_rev)).collect();
    let digest = crate::canonical::sha256_hex(
        crate::canonical::canonical_json(&json!({ "f": q.view.filter, "s": q.view.sorts, "g": q.view.group, "m": q.view.row_order, "c": q.view.fields,
                                                  "t": types, "tree": q.view.as_tree, "tz": q.tz }))?
            .as_bytes(),
    )[..16]
        .to_string();
    let offset = match &q.cursor {
        Some(c) => {
            let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(c)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .ok_or_else(|| WsError::invalid_op("bad cursor"))?;
            if raw["d"] != json!(digest) {
                return Err(WsError::new(Code::SnapshotExpired, "cursor does not match this query or schema"));
            }
            if !q.best_effort && raw["r"] != json!(stamp) {
                return Err(WsError::new(Code::SnapshotExpired, "source changed during consistent paging"));
            }
            raw["o"].as_u64().ok_or_else(|| WsError::invalid_op("bad cursor"))? as usize
        }
        None => 0,
    };
    let mut page = ctx.table_page(access, table, &q.view, &TablePage { limit: q.limit, offset, tz: q.tz.clone() })?;
    let rows = page["rows"].take();
    let count = rows.as_array().map_or(0, Vec::len);
    let total = page["total"].as_u64().unwrap_or(0);
    let as_tree = page["as_tree"] == json!(true);
    let mut out = json!({
        "rows": rows,
        "total": total,
        "content_rev": table.content_rev,
        "consistency": if q.best_effort { "best_effort" } else { "snapshot" },
        "params": Value::Object(q.applied.values),
        "source_id": table.entity_id,
    });
    if as_tree {
        out["tree"] = json!(crate::tree::decl_of(table).as_ref().map(crate::tree::TreeDecl::to_value));
    }
    // a tree's page also holds the ancestors of its matches, which `total` does not count: it goes on while pages
    // come back full
    if if as_tree { count == q.limit } else { ((offset + count) as u64) < total } {
        let raw = json!({ "r": stamp, "d": digest, "o": offset + count });
        out["next_cursor"] = json!(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.to_string()));
    }
    if let Value::Array(groups) = page["groups"].take() {
        out["groups"] = json!(order_groups(groups, q.group_by_count, q.group_limit));
    }
    if page["diagnostics"].as_array().is_some_and(|d| !d.is_empty()) {
        out["diagnostics"] = page["diagnostics"].take();
    }
    Ok(out)
}
