//! A table's view part (Table 内核与扩展 TODO P0.1, P0.2): `payload.view`, read-only SQL beside the table's own fields
//! and records. A table with records adds derived columns (`view.columns`: `field_id → expression`, a scalar per own
//! row, the row under the reserved alias `self`); a table without records (`data_mode: "view"`) takes all its rows
//! from one SELECT (`view.sql`, the result columns named by the `field_id` of the table's fields; `view.row_key`: the
//! fields that tell rows apart for the interface). `view.tables` binds the local aliases the SQL may name to tables
//! with local records — their own fields and records only, never another table's view part, a URL table or a table
//! without records (one layer). An alias's `columns` (`SQL name → field_id`) names the columns; without it every
//! field is under its `field_id`. `view.options` (`field_id → { table: alias, field_id }`) lets a select column show
//! the options of a field of a bound table.
//!
//! The SQL is checked as text here (one fragment: balanced, no `;`, no comments, no parameters) and by SQLite where
//! it runs (`sqlview::Logical`: each fragment is prepared over the bound tables alone before it becomes part of the
//! logical table).

use crate::error::{Code, WsError, WsResult};
use crate::id::is_valid_id;
use crate::model::*;
use crate::plan::Planner;
use crate::value::{FieldDef, FieldType, OptionDef};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const VIEW_KEY: &str = "view";
/// `data_mode` of a table without records.
pub const MODE_VIEW: &str = "view";
/// The alias of the table's own row in a derived column's expression.
pub const SELF_ALIAS: &str = "self";
pub const MAX_TABLES: usize = 16;
pub const MAX_COLUMNS: usize = 64;
pub const MAX_EXPR_BYTES: usize = 4096;
pub const MAX_SQL_BYTES: usize = 16 * 1024;
pub const MAX_ROW_KEY: usize = 8;

/// One table a view part binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    pub alias: String,
    pub entity_id: String,
    /// `SQL column name → field_id`; `None`: every field under its `field_id`.
    pub columns: Option<Vec<(String, String)>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableView {
    pub tables: Vec<Bound>,
    /// Derived columns of a table with records: `(field_id, expression)`.
    pub columns: Vec<(String, String)>,
    /// The SELECT of a table without records.
    pub sql: Option<String>,
    pub row_key: Vec<String>,
    /// `field_id → (alias, field_id)`: whose options a select column shows.
    pub options: BTreeMap<String, (String, String)>,
}

fn bad(m: impl Into<String>) -> WsError {
    WsError::invalid_schema(m)
}

/// A table without records: its rows are the result of `view.sql`.
pub fn is_view_table(e: &EntityRow) -> bool {
    e.payload.get("data_mode").and_then(Value::as_str) == Some(MODE_VIEW)
}

/// A table whose rows are its own records (what a view part may bind).
pub fn has_records(e: &EntityRow) -> bool {
    e.type_id == TYPE_TABLE && !is_view_table(e) && !crate::types::is_url_table(e)
}

/// `^[A-Za-z_][A-Za-z0-9_]{0,63}$`, not an SQLite name.
pub fn is_alias(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 64 && (b[0].is_ascii_alphabetic() || b[0] == b'_') && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_') && !s.to_ascii_lowercase().starts_with("sqlite_")
}

/// The view part of `e` as stored (`None`: none, or not an object).
pub fn view_of(e: &EntityRow) -> Option<TableView> {
    let v = e.payload.get(VIEW_KEY)?.as_object()?;
    let text = |x: &Value| x.as_str().map(str::to_string);
    Some(TableView {
        tables: v.get("tables").and_then(Value::as_object).into_iter().flatten().filter_map(|(alias, t)| {
            Some(Bound {
                alias: alias.clone(),
                entity_id: t.get("entity_id").and_then(Value::as_str)?.to_string(),
                columns: t.get("columns").and_then(Value::as_object).map(|c| c.iter().filter_map(|(k, f)| Some((k.clone(), text(f)?))).collect()),
            })
        }).collect(),
        columns: v.get("columns").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, x)| Some((k.clone(), text(x)?))).collect(),
        sql: v.get("sql").and_then(text),
        row_key: v.get("row_key").and_then(Value::as_array).into_iter().flatten().filter_map(text).collect(),
        options: v.get("options").and_then(Value::as_object).into_iter().flatten()
            .filter_map(|(k, x)| Some((k.clone(), (text(x.get("table")?)?, text(x.get("field_id")?)?)))).collect(),
    })
}

/// The derived columns of `e` (fields no write names).
pub fn derived_ids(e: &EntityRow) -> BTreeSet<String> {
    if is_view_table(e) {
        return BTreeSet::new();
    }
    e.payload.get(VIEW_KEY).and_then(|v| v.get("columns")).and_then(Value::as_object).map(|c| c.keys().cloned().collect()).unwrap_or_default()
}

/// The tables the view part of `e` binds: `(alias, entity_id)`.
pub fn bound_tables(e: &EntityRow) -> Vec<(String, String)> {
    view_of(e).map(|v| v.tables.into_iter().map(|b| (b.alias, b.entity_id)).collect()).unwrap_or_default()
}

/// One SQL fragment that can stand inside parentheses: quotes closed, parentheses balanced, no `;`, no comment, no
/// parameter.
pub fn check_fragment(sql: &str, max: usize) -> Result<(), String> {
    if sql.trim().is_empty() {
        return Err("empty".into());
    }
    if sql.len() > max {
        return Err(format!("longer than {max} bytes"));
    }
    let b = sql.as_bytes();
    let (mut i, mut depth) = (0usize, 0i64);
    while i < b.len() {
        let c = b[i];
        match c {
            b'\'' | b'"' | b'`' => {
                let start = i;
                i += 1;
                loop {
                    match b.get(i) {
                        None => return Err(format!("unterminated quote at byte {start}")),
                        Some(x) if *x == c && b.get(i + 1) == Some(&c) => i += 2,
                        Some(x) if *x == c => break,
                        Some(_) => i += 1,
                    }
                }
            }
            b'[' => match sql[i..].find(']') {
                Some(n) => i += n,
                None => return Err(format!("unterminated [ at byte {i}")),
            },
            b'-' if b.get(i + 1) == Some(&b'-') => return Err(format!("comment at byte {i}")),
            b'/' if b.get(i + 1) == Some(&b'*') => return Err(format!("comment at byte {i}")),
            b';' => return Err(format!("a second statement at byte {i}")),
            b'?' => return Err(format!("parameter at byte {i}")),
            b':' | b'@' | b'$' if b.get(i + 1).is_some_and(|x| x.is_ascii_alphanumeric() || *x == b'_') => return Err(format!("parameter at byte {i}")),
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth < 0 {
                    return Err(format!("unbalanced ) at byte {i}"));
                }
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return Err("unbalanced (".into());
    }
    Ok(())
}

fn starts_with_word(sql: &str, word: &str) -> bool {
    let t = sql.trim_start();
    t.len() > word.len() && t[..word.len()].eq_ignore_ascii_case(word) && !t.as_bytes()[word.len()].is_ascii_alphanumeric() && t.as_bytes()[word.len()] != b'_'
}

fn only(o: &Map<String, Value>, allowed: &[&str], what: &str) -> WsResult<()> {
    match o.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(bad(format!("{what}: unknown key {k:?}")).at(format!("/payload/view/{k}"))),
        None => Ok(()),
    }
}

/// The shape of `payload.view` of a table in `mode` (`embedded` or `view`), as stored. What it names — the bound
/// tables, the fields — is judged at the end of the Commit ([`check_views`]).
pub fn normalize(v: &Value, mode: &str) -> WsResult<Value> {
    let o = v.as_object().ok_or_else(|| bad("view must be an object"))?;
    only(o, &["tables", "columns", "sql", "row_key", "options"], "view")?;
    let mut out = Map::new();
    let mut aliases = BTreeSet::new();
    if let Some(tables) = o.get("tables").filter(|t| !t.is_null()) {
        let tables = tables.as_object().ok_or_else(|| bad("view.tables must be { alias: { entity_id } }"))?;
        if tables.len() > MAX_TABLES {
            return Err(WsError::limit(format!("view.tables: at most {MAX_TABLES} tables")));
        }
        let mut norm = Map::new();
        for (alias, t) in tables {
            let at = format!("/payload/view/tables/{alias}");
            if !is_alias(alias) || alias.eq_ignore_ascii_case(SELF_ALIAS) {
                return Err(bad(format!("view.tables: alias {alias:?} must match ^[A-Za-z_][A-Za-z0-9_]{{0,63}}$ and not be {SELF_ALIAS:?}")).at(at));
            }
            if !aliases.insert(alias.to_ascii_lowercase()) {
                return Err(bad(format!("view.tables: alias {alias:?} is given twice (names do not differ by case)")).at(at));
            }
            let t = t.as_object().ok_or_else(|| bad(format!("view.tables.{alias} must be {{ entity_id, columns? }}")).at(at.clone()))?;
            only(t, &["entity_id", "columns"], &format!("view.tables.{alias}"))?;
            let id = t.get("entity_id").and_then(Value::as_str).filter(|id| is_valid_id(id)).ok_or_else(|| bad(format!("view.tables.{alias}.entity_id must be a table of this Workspace")).at(at.clone()))?;
            let mut b = Map::new();
            b.insert("entity_id".into(), json!(id));
            if let Some(cols) = t.get("columns").filter(|c| !c.is_null()) {
                let cols = cols.as_object().ok_or_else(|| bad(format!("view.tables.{alias}.columns must be {{ name: field_id }}")).at(at.clone()))?;
                if cols.is_empty() || cols.len() > 256 {
                    return Err(bad(format!("view.tables.{alias}.columns: 1 to 256 columns")).at(at));
                }
                let mut seen = BTreeSet::new();
                for (name, fid) in cols {
                    let plain = !name.is_empty() && name.chars().count() <= 64 && !name.starts_with('_') && !name.chars().any(|c| matches!(c, '"' | '#' | '@' | '~') || c.is_control());
                    if !plain || !seen.insert(name.to_lowercase()) {
                        return Err(bad(format!("view.tables.{alias}.columns: {name:?} is not a column name (1-64 chars, no leading _, none of \" # @ ~, once)")).at(at));
                    }
                    if !fid.as_str().is_some_and(is_valid_id) {
                        return Err(bad(format!("view.tables.{alias}.columns.{name} must be a field_id")).at(at));
                    }
                }
                b.insert("columns".into(), Value::Object(cols.clone()));
            }
            norm.insert(alias.clone(), Value::Object(b));
        }
        if !norm.is_empty() {
            out.insert("tables".into(), Value::Object(norm));
        }
    }
    let fragment = |what: &str, sql: &Value, max: usize, at: String| -> WsResult<String> {
        let sql = sql.as_str().ok_or_else(|| bad(format!("{what} must be SQL text")).at(at.clone()))?;
        check_fragment(sql, max).map_err(|m| bad(format!("{what}: {m}")).at(at))?;
        Ok(sql.to_string())
    };
    match mode {
        MODE_VIEW => {
            if o.get("columns").is_some_and(|c| !c.is_null()) {
                return Err(bad("view.columns adds derived columns to a table with records; a table without records gives view.sql").at("/payload/view/columns"));
            }
            let sql = fragment("view.sql", o.get("sql").ok_or_else(|| bad("a table without records needs view.sql").at("/payload/view/sql"))?, MAX_SQL_BYTES, "/payload/view/sql".into())?;
            if !starts_with_word(&sql, "SELECT") && !starts_with_word(&sql, "WITH") {
                return Err(bad("view.sql must be one SELECT").at("/payload/view/sql"));
            }
            out.insert("sql".into(), json!(sql));
            if let Some(k) = o.get("row_key").filter(|k| !k.is_null()) {
                let k = k.as_array().filter(|a| a.len() <= MAX_ROW_KEY && a.iter().all(|f| f.as_str().is_some_and(is_valid_id)))
                    .ok_or_else(|| bad(format!("view.row_key must be at most {MAX_ROW_KEY} field ids")).at("/payload/view/row_key"))?;
                if !k.is_empty() {
                    out.insert("row_key".into(), Value::Array(k.clone()));
                }
            }
        }
        _ => {
            for k in ["sql", "row_key"] {
                if o.get(k).is_some_and(|x| !x.is_null()) {
                    return Err(bad(format!("view.{k} belongs to a table without records (data_mode view)")).at(format!("/payload/view/{k}")));
                }
            }
            let cols = o.get("columns").and_then(Value::as_object).filter(|c| !c.is_empty()).ok_or_else(|| bad("view.columns must be { field_id: expression }").at("/payload/view/columns"))?;
            if cols.len() > MAX_COLUMNS {
                return Err(WsError::limit(format!("view.columns: at most {MAX_COLUMNS} derived columns")));
            }
            let mut norm = Map::new();
            for (fid, expr) in cols {
                let at = format!("/payload/view/columns/{fid}");
                if !is_valid_id(fid) {
                    return Err(bad(format!("view.columns: {fid:?} is not a field_id")).at(at));
                }
                norm.insert(fid.clone(), json!(fragment(&format!("view.columns.{fid}"), expr, MAX_EXPR_BYTES, at)?));
            }
            out.insert("columns".into(), Value::Object(norm));
        }
    }
    if let Some(opts) = o.get("options").filter(|x| !x.is_null()) {
        let opts = opts.as_object().ok_or_else(|| bad("view.options must be { field_id: { table, field_id } }"))?;
        let mut norm = Map::new();
        for (fid, from) in opts {
            let at = format!("/payload/view/options/{fid}");
            let f = from.as_object().filter(|f| f.keys().all(|k| matches!(k.as_str(), "table" | "field_id")));
            let (table, field) = f.and_then(|f| Some((f.get("table")?.as_str()?, f.get("field_id")?.as_str()?)))
                .ok_or_else(|| bad(format!("view.options.{fid} must be {{ table: alias, field_id }}")).at(at.clone()))?;
            if !aliases.contains(&table.to_ascii_lowercase()) || !is_valid_id(field) || !is_valid_id(fid) {
                return Err(bad(format!("view.options.{fid}: {table:?} must be an alias of view.tables, field_id a field of it")).at(at));
            }
            norm.insert(fid.clone(), json!({ "table": table, "field_id": field }));
        }
        if !norm.is_empty() {
            out.insert("options".into(), Value::Object(norm));
        }
    }
    Ok(Value::Object(out))
}

/// A field a view part computes: nothing writes it, so nothing a write would have to keep can be asked of it.
fn check_computed(table: &str, def: &FieldDef, what: &str) -> WsResult<()> {
    let refuse = |m: &str| Err(bad(format!("field {} of table {table} is {what}: {m}", def.field_id)).with_data(json!({ "entity_id": table, "field_id": def.field_id })));
    if def.required {
        return refuse("it cannot be required");
    }
    if def.unique {
        return refuse("it cannot be unique");
    }
    if def.submitter {
        return refuse("it cannot be the submitter field");
    }
    if def.default.is_some() {
        return refuse("it has no default");
    }
    Ok(())
}

/// The view parts this Commit touched, judged against the state it leaves: the tables they bind exist and hold their
/// own records (one layer: no table without records, no URL table), the derived columns and the row key name live
/// fields, a derived column is not what a write would have to maintain. A table another view part binds stays a table
/// with records because `data_mode` never changes.
pub(crate) fn check_views(p: &Planner) -> WsResult<()> {
    let mut tables: BTreeSet<&str> = p.ov.entities.iter().filter(|(_, e)| e.type_id == TYPE_TABLE && e.alive()).map(|(id, _)| id.as_str()).collect();
    tables.extend(p.ov.fields.keys().map(|(sid, _)| sid.as_str()));
    for id in tables {
        let Some(e) = p.ov.entity(id)?.filter(|e| e.alive() && e.type_id == TYPE_TABLE) else { continue };
        let Some(view) = view_of(&e) else { continue };
        let fields: BTreeMap<String, FieldDef> = p.ov.fields(id)?.into_iter().filter(|f| f.alive()).map(|f| (f.field_id.clone(), f.def)).collect();
        let at = |e: WsError| e.with_data(json!({ "entity_id": id }));
        for b in &view.tables {
            if b.entity_id == id {
                return Err(at(bad(format!("table {id}: view.tables.{} binds the table itself (its own row is {SELF_ALIAS:?})", b.alias))));
            }
            match p.ov.entity(&b.entity_id)? {
                Some(t) if t.alive() && has_records(&t) => {
                    for (name, fid) in b.columns.iter().flatten() {
                        if !p.ov.field(&b.entity_id, fid)?.is_some_and(|f| f.alive()) {
                            return Err(bad(format!("table {id}: view.tables.{}.columns.{name} names field {fid}, which table {} does not have", b.alias, b.entity_id))
                                .with_data(json!({ "entity_id": id, "alias": b.alias, "column": name, "target": { "entity_id": b.entity_id, "field_id": fid } })));
                        }
                    }
                }
                Some(t) if t.alive() => {
                    let why = if t.type_id != TYPE_TABLE { "is not a table" } else if is_view_table(&t) { "has no records of its own (a view reads tables with records only)" } else { "is a URL table (its rows are remote)" };
                    return Err(WsError::sub(Code::InvalidSchema, "VIEW_DEPENDENCY", format!("table {id}: view.tables.{} binds {}, which {why}", b.alias, b.entity_id))
                        .with_data(json!({ "entity_id": id, "alias": b.alias, "target": { "entity_id": b.entity_id } })));
                }
                _ if p.env.import || p.env.replay => {}
                _ => {
                    return Err(WsError::new(Code::ReferenceBroken, format!("table {id}: view.tables.{} binds {}, which is not a table of this Workspace", b.alias, b.entity_id))
                        .with_data(json!({ "entity_id": id, "alias": b.alias, "target": { "entity_id": b.entity_id } })));
                }
            }
        }
        if is_view_table(&e) {
            for f in fields.values() {
                check_computed(id, f, "a result column")?;
            }
            for k in &view.row_key {
                if !fields.contains_key(k) {
                    return Err(at(bad(format!("table {id}: view.row_key names field {k}, which the table does not have"))));
                }
            }
        } else {
            let title = e.payload.get("title_field_id").and_then(Value::as_str);
            let tree = crate::tree::decl_of(&e);
            for (fid, _) in &view.columns {
                let def = fields.get(fid).ok_or_else(|| at(bad(format!("table {id}: view.columns names field {fid}, which the table does not have (declare the field in the same Commit)"))))?;
                check_computed(id, def, "a derived column")?;
                if title == Some(fid.as_str()) || tree.as_ref().is_some_and(|t| &t.parent_field == fid || t.order_field.as_deref() == Some(fid)) {
                    return Err(at(bad(format!("table {id}: derived column {fid} cannot be the title field or a field of the tree declaration"))));
                }
            }
        }
        for (fid, (alias, _)) in &view.options {
            let ok = fields.get(fid).is_some_and(|d| matches!(d.ty, FieldType::Select | FieldType::MultiSelect)) && (is_view_table(&e) || view.columns.iter().any(|(c, _)| c == fid));
            if !ok || !view.tables.iter().any(|b| &b.alias == alias) {
                return Err(at(bad(format!("table {id}: view.options.{fid} must name a select column the view computes and an alias of view.tables"))));
            }
        }
    }
    Ok(())
}

/// The options a select column of `table` shows: those of the bound field `view.options` names (while it is a select
/// field of a table with records), its own otherwise.
pub fn resolve_options(ctx: &dyn ReadCtx, table: &EntityRow, fields: &mut [FieldRow]) -> WsResult<()> {
    let Some(view) = view_of(table).filter(|v| !v.options.is_empty()) else { return Ok(()) };
    for f in fields.iter_mut() {
        let Some((alias, from)) = view.options.get(&f.field_id) else { continue };
        let Some(bound) = view.tables.iter().find(|b| &b.alias == alias) else { continue };
        if !ctx.entity(&bound.entity_id)?.is_some_and(|t| t.alive() && has_records(&t)) {
            continue;
        }
        let options: Option<Vec<OptionDef>> = ctx.fields(&bound.entity_id)?.into_iter().find(|x| x.alive() && &x.field_id == from).and_then(|x| x.def.options);
        if let Some(options) = options {
            f.def.options = Some(options);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragments() {
        for ok in ["(SELECT l.address FROM places AS l WHERE l._id = self.place)", "upper(self.title) || ' ;?'", "self.\"a;b\" + [c?d]", "'$.x' || json_extract(self.\"x#raw\", '$.entity_id')"] {
            assert_eq!(check_fragment(ok, MAX_EXPR_BYTES), Ok(()), "{ok}");
        }
        for bad in ["", "1) , (2", "(1", "1; SELECT 2", "1 -- x", "1 /* x */", "self.a = ?", "self.a = ?1", "self.a = :x", "self.a = @x", "self.a = $x", "'open", "\"open"] {
            assert!(check_fragment(bad, MAX_EXPR_BYTES).is_err(), "{bad}");
        }
        assert!(check_fragment(&"x".repeat(MAX_EXPR_BYTES + 1), MAX_EXPR_BYTES).is_err());
    }

    #[test]
    fn shapes() {
        let body = json!({ "tables": { "places": { "entity_id": "places" } }, "columns": { "addr": "(SELECT 1)" } });
        assert_eq!(normalize(&body, "embedded").unwrap(), body);
        assert!(normalize(&body, MODE_VIEW).is_err(), "a table without records has no derived columns");
        let rows = json!({ "tables": { "stops": { "entity_id": "plan", "columns": { "where": "place" } } }, "row_key": ["place"], "sql": "SELECT 1 AS place" });
        assert_eq!(normalize(&rows, MODE_VIEW).unwrap(), rows);
        assert!(normalize(&rows, "embedded").is_err());
        for bad in [
            json!({ "columns": {} }),
            json!({ "columns": { "a": "1" }, "tables": { "self": { "entity_id": "t" } } }),
            json!({ "columns": { "a": "1" }, "tables": { "a b": { "entity_id": "t" } } }),
            json!({ "columns": { "a": "1" }, "tables": { "t": { "entity_id": "t", "workspace_id": "w" } } }),
            json!({ "columns": { "a": "1; DROP TABLE x" } }),
            json!({ "columns": { "a": "1" }, "options": { "a": { "table": "nope", "field_id": "f" } } }),
            json!({ "columns": { "a": "1" }, "more": 1 }),
        ] {
            assert!(normalize(&bad, "embedded").is_err(), "{bad}");
        }
        assert!(normalize(&json!({ "sql": "DELETE FROM x" }), MODE_VIEW).is_err());
        assert!(normalize(&json!({ "sql": "SELECT 1", "row_key": ["a", 2] }), MODE_VIEW).is_err());
    }
}
