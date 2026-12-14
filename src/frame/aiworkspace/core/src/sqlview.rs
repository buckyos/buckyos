//! SQL over tables (核心 API 调整 §3.4, §3.5; design draft §7): the logical table every local table is to a SQL query,
//! and the compiler that turns a saved table view (filter, sorts, group, manual order, fields) into one SELECT on it.
//!
//! The logical table is a temporary view over the shared `table_records` (one JSON of values per record), built per
//! query connection for the tables a caller may read: system columns `_id` (record id), `_created_seq`, `_rev`, `_body` (the path of
//! the record's body), `_record` (the record as `doc.read` gives it: `{ record_id, rev, values, revs, meta, body_ref? }`,
//! live fields only), and per live field a display column `"<name>"` (what `body` shows: a select's label, a
//! reference's path, a currency's amount) and the stored value `"<name>#raw"` (option ids, the reference object, the
//! exact decimal); a currency field also has `"<name>#currency"`. A field whose name is a system column's is
//! `"<name>#field"`.
//!
//! The compiled view SQL must give the rows, the order and the group counts of `filter::run_query` (the evaluator the
//! browser replica keeps, R16); `tests/viewsql.rs` holds them side by side. It uses three functions the executor
//! registers: `aiws_label(x, map)` (map a key through a JSON object, unknown keys stay), `aiws_labels(array, map)` (the
//! same over a JSON array, giving a JSON array), `aiws_pick(object, keys)` (keep the keys of a JSON object), and the
//! collation `aiws_dec` (exact decimal order); `aiws_dec_cmp(a, b)` compares two decimal strings (-1 / 0 / 1).
//!
//! Format 1.2 adds three things:
//!
//! - **Record references and people** (基础控件 TODO B5, B6): the display column of a record reference field is the
//!   `record_id` it names in the field's `ref_table` (joinable: `JOIN "<that table>" t ON t._id = v."<field>"`); of a
//!   person field the principal id, or with `multiple` the JSON array of ids.
//! - **Relative dates** (待办与日历 TODO R5): on a table with a base date, the display column of a date or datetime
//!   field is what the value computes to for the reader — `YYYY-MM-DD` or the canonical RFC 3339 instant, NULL while
//!   it cannot be computed — and `"<name>@rel"` holds the relative form as written (`D-3`), NULL for a concrete value.
//!   The functions: `aiws_rel(value, kind, base_day, tz, viewer_tz)` (the computed text; `kind`: `date` / `time`),
//!   `aiws_rel_key(value)` (the order of a relative form among relative forms) and `aiws_rel_cmp(a, b)` (-1 / 0 / 1,
//!   NULL unless both are relative forms of one kind).
//! - **Trees** (树形表格 TODO H7): the view of a table that declares a tree compiles to a recursive query giving the
//!   rows in tree order with `_depth`, `_has_children` and `_context` (1: shown only as the ancestor of a match).

use crate::access::Access;
use crate::error::{WsError, WsResult};
use crate::filter::{compile, live_fields, Compiled, Operator, MAX_SORTS};
use crate::model::*;
use crate::reldate::{self, Base};
use crate::tree::TreeDecl;
use crate::value::{FieldDef, FieldType, ReferencePurpose};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// System columns of every logical table.
pub const SYSTEM_COLUMNS: &[&str] = &["_id", "_rev", "_created_seq", "_created_by", "_created_at", "_body", "_record"];

/// `"…"`: an SQL identifier.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `'…'`: an SQL string literal.
pub fn lit(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn json_path(field_id: &str) -> String {
    format!("$.\"{}\"", field_id.replace('"', "\\\""))
}

/// The column names of one live field: display, raw, and (currency) the code.
#[derive(Debug, Clone)]
pub struct FieldColumns {
    pub def: FieldDef,
    pub display: String,
    pub raw: String,
    pub currency: Option<String>,
    /// `"<name>@rel"`: the relative form of a date or datetime field of a table with a base date.
    pub rel: Option<String>,
}

/// The columns of a table's live fields, in field order (a table without a base date).
pub fn field_columns(fields: &[FieldRow]) -> Vec<FieldColumns> {
    field_columns_in(fields, false)
}

/// The columns of a table's live fields, in field order; `relative`: the table has a base date.
pub fn field_columns_in(fields: &[FieldRow], relative: bool) -> Vec<FieldColumns> {
    fields
        .iter()
        .filter(|f| f.alive())
        .map(|f| {
            let display = if SYSTEM_COLUMNS.iter().any(|k| k.eq_ignore_ascii_case(&f.def.name)) { format!("{}#field", f.def.name) } else { f.def.name.clone() };
            FieldColumns {
                raw: format!("{display}#raw"),
                currency: (f.def.ty == FieldType::Currency).then(|| format!("{display}#currency")),
                rel: (relative && matches!(f.def.ty, FieldType::Date | FieldType::Datetime)).then(|| format!("{display}@rel")),
                display,
                def: f.def.clone(),
            }
        })
        .collect()
}

/// The base date a query is compiled with: what the reader has of it, and the zone the reader's own clock is in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SqlBase {
    pub base: Base,
    /// The reader's zone (an IANA name), for relative times that carry no offset on a table without `tz`; UTC when
    /// absent.
    pub viewer_tz: Option<String>,
}

fn opt_lit(s: Option<&str>) -> String {
    s.map(lit).unwrap_or_else(|| "NULL".into())
}

impl SqlBase {
    fn kind(ty: FieldType) -> &'static str {
        if ty == FieldType::Datetime { "time" } else { "date" }
    }

    /// `aiws_rel(<x>, …)`: what the value `x` computes to.
    fn resolved(&self, ty: FieldType, x: &str) -> String {
        let day = self.base.day.map(|d| d.to_string()).unwrap_or_else(|| "NULL".into());
        format!("aiws_rel({x}, '{}', {day}, {}, {})", Self::kind(ty), opt_lit(self.base.tz.as_deref()), opt_lit(self.viewer_tz.as_deref()))
    }
}

fn options_map(def: &FieldDef) -> String {
    let m: Map<String, Value> = def.options.iter().flatten().map(|o| (o.option_id.clone(), json!(o.label))).collect();
    Value::Object(m).to_string()
}

/// The display expression of a field over `table_records.values_json` (`v`). Formula values and values of another
/// type are NULL, as they are empty to the evaluator.
fn display_expr(def: &FieldDef, refs: &str, base: Option<&SqlBase>) -> String {
    let p = lit(&json_path(&def.field_id));
    let t = format!("json_type(values_json, {p})");
    let x = format!("json_extract(values_json, {p})");
    match def.ty {
        FieldType::Date | FieldType::Datetime if base.is_some() => format!("CASE WHEN {t} = 'text' THEN {} END", base.unwrap().resolved(def.ty, &x)),
        FieldType::Person if def.multiple => format!("CASE WHEN {t} = 'array' THEN {x} END"),
        FieldType::Person => format!("CASE WHEN {t} = 'text' THEN {x} END"),
        // a record reference: the record it names in the field's table (a value of another shape is empty)
        FieldType::ObjectRef if def.ref_purpose == Some(ReferencePurpose::Record) => {
            let sub = |k: &str| format!("json_extract(values_json, {})", lit(&format!("{}.{k}", json_path(&def.field_id))));
            format!(
                "CASE WHEN {t} = 'object' AND {} = {} AND {} IS NULL AND {} = 'table_record' AND json_type(values_json, {}) = 'text' THEN {} END",
                sub("entity_id"),
                lit(def.ref_table.as_deref().unwrap_or("")),
                sub("workspace_id"),
                sub("selector.kind"),
                lit(&format!("{}.selector.record_id", json_path(&def.field_id))),
                sub("selector.record_id")
            )
        }
        FieldType::Text | FieldType::Date | FieldType::Datetime => format!("CASE WHEN {t} = 'text' THEN {x} END"),
        FieldType::Number => format!("CASE WHEN {t} IN ('integer', 'real') THEN {x} END"),
        FieldType::Decimal => format!("CASE WHEN {t} = 'text' THEN CAST({x} AS REAL) END"),
        FieldType::Boolean => format!("CASE {t} WHEN 'true' THEN 1 WHEN 'false' THEN 0 END"),
        FieldType::Select => format!("CASE WHEN {t} = 'text' THEN aiws_label({x}, {}) END", lit(&options_map(def))),
        FieldType::MultiSelect => format!("CASE WHEN {t} = 'array' THEN aiws_labels({x}, {}) END", lit(&options_map(def))),
        FieldType::ObjectRef => {
            let id = lit(&format!("{}.entity_id", json_path(&def.field_id)));
            let f = lit(&format!("{}.\"$formula\"", json_path(&def.field_id)));
            format!("CASE WHEN {t} = 'object' AND json_type(values_json, {f}) IS NULL THEN aiws_label(json_extract(values_json, {id}), {}) END", lit(refs))
        }
        FieldType::Currency => {
            let a = lit(&format!("{}.amount", json_path(&def.field_id)));
            format!("CASE WHEN json_type(values_json, {a}) = 'text' THEN CAST(json_extract(values_json, {a}) AS REAL) END")
        }
        FieldType::Json => {
            let f = lit(&format!("{}.\"$formula\"", json_path(&def.field_id)));
            format!("CASE WHEN {t} IN ('object','array') AND json_type(values_json, {f}) IS NULL THEN {x} END")
        }
    }
}

/// The base date of `table` for a query by `access` (`None`: the table declares none).
pub fn sql_base(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, viewer_tz: Option<&str>) -> WsResult<Option<SqlBase>> {
    Ok(reldate::resolve_base(ctx, Some(access), table)?.map(|base| SqlBase { base, viewer_tz: viewer_tz.map(str::to_string) }))
}

/// `entity_id → text` of what the records of `table` point at (`value` references for display, `body` references for
/// `_body`): readable targets by their path, the rest as `~<id>`.
fn target_labels(ctx: &dyn ReadCtx, access: &Access, table: &str, kinds: &[&str]) -> WsResult<String> {
    let mut m = Map::new();
    for r in ctx.refs_from(table)? {
        if !kinds.contains(&r.kind.as_str()) || !r.dst_workspace_id.is_empty() || r.dst_entity_id.is_empty() || m.contains_key(&r.dst_entity_id) {
            continue;
        }
        let label = match ctx.entity(&r.dst_entity_id)? {
            Some(e) if e.alive() && access.can_read(ctx, &e)? => crate::path::path_of(ctx, access, &e.entity_id)?,
            _ => format!("~{}", r.dst_entity_id),
        };
        m.insert(r.dst_entity_id.clone(), json!(label));
    }
    Ok(Value::Object(m).to_string())
}

/// The SELECT of the logical table of `table`: every live field under its current name. Relative dates are computed
/// from the base date as `access` may read it, in `viewer_tz`.
fn logical_select(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, viewer_tz: Option<&str>, creation: bool) -> WsResult<String> {
    let fields = live_fields(ctx, &table.entity_id)?;
    let base = sql_base(ctx, access, table, viewer_tz)?;
    let cols = field_columns_in(&fields, base.is_some());
    let refs = if cols.iter().any(|c| c.def.ty == FieldType::ObjectRef) { target_labels(ctx, access, &table.entity_id, &["value", "value_link"])? } else { "{}".into() };
    let bodies = target_labels(ctx, access, &table.entity_id, &["body"])?;
    let ids = lit(&Value::Array(cols.iter().map(|c| json!(c.def.field_id)).collect()).to_string());
    let mut select = vec![
        "record_id AS \"_id\"".to_string(),
        "rev AS \"_rev\"".to_string(),
        "created_seq AS \"_created_seq\"".to_string(),
        format!("CASE WHEN body_entity_id IS NOT NULL THEN aiws_label(body_entity_id, {}) END AS \"_body\"", lit(&bodies)),
    ];
    for c in &cols {
        select.push(format!("{} AS {}", display_expr(&c.def, &refs, base.as_ref()), ident(&c.display)));
        select.push(format!("json_extract(values_json, {}) AS {}", lit(&json_path(&c.def.field_id)), ident(&c.raw)));
        if let Some(rel) = &c.rel {
            let p = lit(&json_path(&c.def.field_id));
            select.push(format!("CASE WHEN json_type(values_json, {p}) = 'text' AND aiws_rel_key(json_extract(values_json, {p})) IS NOT NULL THEN json_extract(values_json, {p}) END AS {}", ident(rel)));
        }
        if let Some(cur) = &c.currency {
            let code = lit(&format!("{}.currency", json_path(&c.def.field_id)));
            let amount = lit(&format!("{}.amount", json_path(&c.def.field_id)));
            select.push(format!("CASE WHEN json_type(values_json, {amount}) = 'text' THEN json_extract(values_json, {code}) END AS {}", ident(cur)));
        }
    }
    select.push(format!(
        "json_object('record_id', record_id, 'created_seq', created_seq, 'rev', rev, 'values', json(aiws_pick(values_json, {ids})), 'revs', json(aiws_pick(revs_json, {ids})), \
         'meta', json(aiws_pick(meta_json, {ids})), 'body_ref', CASE WHEN body_entity_id IS NOT NULL THEN json_object('entity_id', body_entity_id, 'version', json_object('mode', 'live_head')) END) AS \"_record\""
    ));
    if creation {
        select.push(r#"(SELECT coalesce(json_extract(attribution_json, '$.judged_as'), principal) FROM main.commits WHERE seq = created_seq) AS "_created_by""#.to_string());
        select.push(r#"(SELECT accepted_at FROM main.commits WHERE seq = created_seq) AS "_created_at""#.to_string());
    }
    Ok(format!("SELECT {} FROM main.table_records WHERE source_id = {} AND deleted_seq IS NULL", select.join(", "), lit(&table.entity_id)))
}

/// `CREATE TEMP VIEW "<view_name>"` of the logical table of `table` (a live local table the caller may read).
pub fn logical_table_ddl(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, view_name: &str) -> WsResult<String> {
    logical_table_ddl_in(ctx, access, table, view_name, None)
}

/// [`logical_table_ddl`] for a reader in the zone `viewer_tz` (an IANA name; relative times without an offset on a
/// table without `tz` are that zone's wall clock).
pub fn logical_table_ddl_in(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, view_name: &str, viewer_tz: Option<&str>) -> WsResult<String> {
    Ok(format!("CREATE TEMP VIEW {} AS {}", ident(view_name), logical_select(ctx, access, table, viewer_tz, true)?))
}

/// The logical table a macro's `aiws.sql` sees (AI Native 第一期 §2.3, PRD §6.6): `_id` and only the fields of its
/// manifest, each under the name it had when the macro was coded (`columns`: `(field_id, name)`), the values read by
/// field id; with `view` (a table view or table query input), only the rows that view shows. A declared field that is
/// gone has no column (the structure check stops such a macro before it runs).
pub fn manifest_table_ddl(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, view_name: &str, columns: &[(String, String)], view: Option<&ViewDef>) -> WsResult<String> {
    let fields = live_fields(ctx, &table.entity_id)?;
    let base = sql_base(ctx, access, table, None)?;
    let cols = field_columns_in(&fields, base.is_some());
    let by_id: BTreeMap<&str, &FieldColumns> = cols.iter().map(|c| (c.def.field_id.as_str(), c)).collect();
    let mut select = vec!["b.\"_id\" AS \"_id\"".to_string()];
    for (fid, name) in columns {
        let Some(c) = by_id.get(fid.as_str()) else { continue };
        let display = if SYSTEM_COLUMNS.iter().any(|k| k.eq_ignore_ascii_case(name)) { format!("{name}#field") } else { name.clone() };
        select.push(format!("b.{} AS {}", ident(&c.display), ident(&display)));
        select.push(format!("b.{} AS {}", ident(&c.raw), ident(&format!("{display}#raw"))));
        if let Some(cur) = &c.currency {
            select.push(format!("b.{} AS {}", ident(cur), ident(&format!("{display}#currency"))));
        }
        if let Some(rel) = &c.rel {
            select.push(format!("b.{} AS {}", ident(rel), ident(&format!("{display}@rel"))));
        }
    }
    let where_clause = match view {
        Some(v) => filter_where(&cols, &ViewDef { base: base.clone(), ..v.clone() })?,
        None => String::new(),
    };
    let creation = view.and_then(|v| v.filter.as_ref()).is_some_and(crate::filter::uses_creator);
    Ok(format!("CREATE TEMP VIEW {} AS SELECT {} FROM ({}) AS b{where_clause}", ident(view_name), select.join(", "), logical_select(ctx, access, table, None, creation)?))
}

/// A saved table view: what a table Block keeps besides its binding.
#[derive(Debug, Clone, Default)]
pub struct ViewDef {
    pub filter: Option<Value>,
    pub sorts: Vec<Value>,
    pub fields: Option<Vec<String>>,
    pub group: Option<String>,
    pub row_order: Option<JsonMap>,
    /// The view shows a table that declares a tree as that tree (树形表格 TODO H4): a table Block unless it says
    /// `tree: false`, a request that says `tree`. A read of the whole table, or an ad hoc query, is a list.
    pub as_tree: bool,
    /// The tree to show, from the table ([`of_table`](Self::of_table)) or from a client that compiles for itself;
    /// `None`: flat.
    pub tree: Option<TreeDecl>,
    /// The table's base date as the reader has it (待办与日历 TODO R5); `None`: the table declares none.
    pub base: Option<SqlBase>,
}

impl ViewDef {
    /// What the table itself says of a view of it: its tree, when the view shows one, and its base date as `access`
    /// reads it.
    pub fn of_table(mut self, ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, viewer_tz: Option<&str>) -> WsResult<ViewDef> {
        self.tree = if self.as_tree { crate::tree::decl_of(table) } else { None };
        self.base = sql_base(ctx, access, table, viewer_tz)?;
        Ok(self)
    }

    /// The view of a table Block (`view.type: table`); the table's part is added with [`of_table`](Self::of_table).
    pub fn of_cell(cell: &EntityRow) -> ViewDef {
        ViewDef {
            filter: cell.payload.get("filter").filter(|f| !f.is_null()).cloned(),
            sorts: cell.payload.get("sorts").and_then(Value::as_array).cloned().unwrap_or_default(),
            fields: cell.payload.get("fields").and_then(Value::as_array).map(|a| a.iter().filter_map(|f| f["field_id"].as_str()).map(str::to_string).collect()),
            group: cell.payload.get("group").and_then(|g| g["field_id"].as_str()).map(str::to_string),
            row_order: cell.payload.get("row_order").and_then(Value::as_object).cloned(),
            as_tree: cell.payload.get("tree") != Some(&Value::Bool(false)),
            tree: None,
            base: None,
        }
    }

    /// The view parameters of a request (`filter`, `sorts`, `fields`, `group`, `row_order`, and `tree: true` to read a
    /// tree table as its tree), and what a client that compiles for itself read of the table: `tree` (`{ parent_field,
    /// order_field? }`: show it as that tree) and `base` (`{ date, tz?, viewer_tz? }`: its base date; absent: the table
    /// declares none).
    pub fn of_params(p: &Value) -> ViewDef {
        ViewDef {
            as_tree: p.get("tree").is_some_and(|t| t == &Value::Bool(true) || t.is_object()),
            tree: p.get("tree").and_then(TreeDecl::from_value),
            base: p.get("base").filter(|b| b.is_object()).map(|b| SqlBase { base: Base::from_json(b), viewer_tz: b.get("viewer_tz").and_then(Value::as_str).map(str::to_string) }),
            filter: p.get("filter").filter(|f| !f.is_null()).cloned(),
            sorts: p.get("sorts").and_then(Value::as_array).cloned().unwrap_or_default(),
            fields: p.get("fields").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()),
            group: p.get("group").and_then(Value::as_str).map(str::to_string),
            row_order: p.get("row_order").and_then(Value::as_object).cloned(),
        }
    }
}

/// What the compiled SELECT returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Projection {
    /// `_id` and the display columns of the view's fields (all live fields without `fields`): what an Agent reads.
    Display,
    /// `_record` only: the native rows a client renders and edits.
    Records,
}

/// A view compiled to SQL over the logical table `table` (its quoted name in the query).
#[derive(Debug, Clone)]
pub struct CompiledView {
    /// The rows in the view's order (no LIMIT).
    pub sql: String,
    /// `SELECT count(*)` of the rows.
    pub count_sql: String,
    pub params: Vec<Value>,
    /// `SELECT key, count` per value of the group field, in the evaluator's group order (`key` ascending).
    pub group_sql: Option<String>,
    /// Dangling `fields` / `sorts` / `group` entries left out (as `run_query` reports them).
    pub diagnostics: Vec<Value>,
}

fn sql_value(v: &Value) -> String {
    match v {
        Value::String(s) => lit(s),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => (if *b { "1" } else { "0" }).into(),
        Value::Null => "NULL".into(),
        other => lit(&other.to_string()),
    }
}

/// The empty test of the evaluator: unset, null or a formula (display NULL); an empty multi_select.
fn empty_sql(c: &FieldColumns) -> String {
    let d = ident(&c.display);
    if c.def.ty == FieldType::MultiSelect || (c.def.ty == FieldType::Person && c.def.multiple) {
        format!("({d} IS NULL OR {d} = '[]')")
    } else if let Some(rel) = &c.rel {
        // a relative value that cannot be computed is a value all the same
        format!("({d} IS NULL AND {} IS NULL)", ident(rel))
    } else {
        format!("{d} IS NULL")
    }
}

/// A condition on a date or datetime field of a table with a base date (待办与日历 TODO R3). With a known base date
/// both sides are computed; without one, relative forms compare among themselves (`aiws_rel_cmp`), concrete values
/// among themselves, and a relative form against a concrete value never holds.
fn dated_leaf(c: &FieldColumns, rel: &str, op: Operator, value: &Value, base: &SqlBase) -> String {
    let d = ident(&c.display);
    let rel = ident(rel);
    let one = |x: &Value, cmp: &str| -> String {
        let s = x.as_str().unwrap_or("");
        match (reldate::is_relative(s), base.base.day.is_some()) {
            (true, true) => format!("COALESCE({d} {cmp} {}, 0)", base.resolved(c.def.ty, &lit(s))),
            (true, false) => format!("COALESCE(aiws_rel_cmp({rel}, {}) {cmp} 0, 0)", lit(s)),
            (false, _) => format!("COALESCE({d} {cmp} {}, 0)", lit(s)),
        }
    };
    match op {
        Operator::Eq => one(value, "="),
        Operator::Ne => one(value, "!="),
        Operator::Lt => one(value, "<"),
        Operator::Lte => one(value, "<="),
        Operator::Gt => one(value, ">"),
        Operator::Gte => one(value, ">="),
        Operator::In => {
            let parts: Vec<String> = value.as_array().into_iter().flatten().map(|x| one(x, "=")).collect();
            if parts.is_empty() { "0".into() } else { format!("({})", parts.join(" OR ")) }
        }
        Operator::IsEmpty => empty_sql(c),
        Operator::IsNotEmpty => format!("NOT {}", empty_sql(c)),
        _ => "0".into(),
    }
}

/// A condition on a person field: the people it names, as a set.
fn person_leaf(c: &FieldColumns, op: Operator, value: &Value) -> String {
    let d = ident(&c.display);
    let mut want: Vec<&str> = match value {
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        other => other.as_str().into_iter().collect(),
    };
    want.sort();
    want.dedup();
    let list = want.iter().map(|w| lit(w)).collect::<Vec<_>>().join(", ");
    let n = want.len();
    let any = if want.is_empty() {
        "0".to_string()
    } else if c.def.multiple {
        format!("EXISTS (SELECT 1 FROM json_each({d}) j WHERE j.value IN ({list}))")
    } else {
        format!("{d} IN ({list})")
    };
    let test = match op {
        Operator::Eq | Operator::In | Operator::HasAny => any,
        Operator::Ne => format!("NOT ({any})"),
        Operator::HasAll if want.is_empty() => "1".to_string(),
        Operator::HasAll if c.def.multiple => format!("(SELECT count(DISTINCT j.value) FROM json_each({d}) j WHERE j.value IN ({list})) = {n}"),
        Operator::HasAll => if n == 1 { format!("{d} = {list}") } else { "0".to_string() },
        Operator::IsEmpty => return empty_sql(c),
        Operator::IsNotEmpty => return format!("NOT {}", empty_sql(c)),
        _ => "0".to_string(),
    };
    format!("({d} IS NOT NULL AND COALESCE({test}, 0))")
}

fn leaf(c: &FieldColumns, op: Operator, value: &Value, base: Option<&SqlBase>) -> String {
    if let (Some(rel), Some(base)) = (&c.rel, base) {
        return dated_leaf(c, rel, op, value, base);
    }
    if c.def.ty == FieldType::Person {
        return person_leaf(c, op, value);
    }
    let d = ident(&c.display);
    let r = ident(&c.raw);
    let one = |x: &Value| -> String {
        match c.def.ty {
            // the display column of a record reference is the record it names
            FieldType::ObjectRef if c.def.ref_purpose == Some(ReferencePurpose::Record) => format!("{d} = {}", lit(crate::value::reference_record_id(x).unwrap_or(""))),
            FieldType::Select => format!("{r} = {} /* {} */", sql_value(x), x.as_str().and_then(|id| c.def.option_label(id)).unwrap_or("").replace("*/", "* /")),
            FieldType::Decimal => format!("aiws_dec_cmp({r}, {}) = 0", sql_value(x)),
            FieldType::Currency => {
                let (code, amount) = crate::value::currency_parts(x);
                format!("(json_extract({r}, '$.currency') = {} AND aiws_dec_cmp(json_extract({r}, '$.amount'), {}) = 0)", lit(code), lit(amount))
            }
            FieldType::ObjectRef => {
                let ws = match x.get("workspace_id").and_then(Value::as_str) {
                    Some(w) => format!("= {}", lit(w)),
                    None => "IS NULL".into(),
                };
                format!("(json_extract({r}, '$.entity_id') = {} AND json_extract({r}, '$.workspace_id') {ws})", lit(crate::value::reference_entity_id(x).unwrap_or("")))
            }
            FieldType::Boolean => format!("{d} = {}", sql_value(x)),
            _ => format!("{d} = {}", sql_value(x)),
        }
    };
    let ordered = |cmp: &str| -> String {
        match c.def.ty {
            FieldType::Decimal => format!("aiws_dec_cmp({r}, {}) {cmp} 0", sql_value(value)),
            FieldType::Currency => {
                let (code, amount) = crate::value::currency_parts(value);
                format!("(json_extract({r}, '$.currency') = {} AND aiws_dec_cmp(json_extract({r}, '$.amount'), {}) {cmp} 0)", lit(code), lit(amount))
            }
            _ => format!("{d} {cmp} {}", sql_value(value)),
        }
    };
    let test = match op {
        Operator::Eq => one(value),
        Operator::Ne => format!("NOT ({})", one(value)),
        Operator::Lt => ordered("<"),
        Operator::Lte => ordered("<="),
        Operator::Gt => ordered(">"),
        Operator::Gte => ordered(">="),
        Operator::Contains => format!("instr({d}, {}) > 0", sql_value(value)),
        Operator::StartsWith => {
            let s = value.as_str().unwrap_or("");
            format!("substr({d}, 1, {}) = {}", s.chars().count(), lit(s))
        }
        Operator::In => {
            let parts: Vec<String> = value.as_array().into_iter().flatten().map(one).collect();
            if parts.is_empty() {
                "0".into()
            } else {
                format!("({})", parts.join(" OR "))
            }
        }
        Operator::HasAny | Operator::HasAll => {
            let want: Vec<String> = value.as_array().into_iter().flatten().filter_map(Value::as_str).map(lit).collect();
            if want.is_empty() {
                return if op == Operator::HasAll { format!("{d} IS NOT NULL") } else { "0".into() };
            }
            let n = want.len();
            let labels: Vec<String> = value.as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|id| c.def.option_label(id)).map(|l| l.replace("*/", "* /")).collect();
            let count = format!("(SELECT count(DISTINCT j.value) FROM json_each({r}) j WHERE j.value IN ({}) /* {} */)", want.join(", "), labels.join(", "));
            if op == Operator::HasAny {
                format!("{count} > 0")
            } else {
                format!("{count} = {n}")
            }
        }
        Operator::IsEmpty => return empty_sql(c),
        Operator::IsNotEmpty => return format!("NOT {}", empty_sql(c)),
    };
    // unset / null / formula is false for every other operator, `ne` included
    format!("({d} IS NOT NULL AND COALESCE({test}, 0))")
}

fn where_sql(c: &Compiled, cols: &BTreeMap<String, FieldColumns>, base: Option<&SqlBase>) -> String {
    match c {
        Compiled::And(a) => format!("({})", a.iter().map(|x| where_sql(x, cols, base)).collect::<Vec<_>>().join(" AND ")),
        Compiled::Or(a) => format!("({})", a.iter().map(|x| where_sql(x, cols, base)).collect::<Vec<_>>().join(" OR ")),
        Compiled::Not(a) => format!("(NOT {})", where_sql(a, cols, base)),
        Compiled::Cmp { def, op, value } => match cols.get(&def.field_id) {
            Some(col) => leaf(col, *op, value, base),
            None if def.field_id == "_created_by" => person_leaf(&FieldColumns {
                def: def.clone(), display: def.field_id.clone(), raw: def.field_id.clone(), currency: None, rel: None,
            }, *op, value),
            None => "0".into(),
        },
    }
}

/// The ORDER BY terms of one sort key: empties last in both directions.
fn sort_terms(c: &FieldColumns, desc: bool) -> Vec<String> {
    let d = ident(&c.display);
    let r = ident(&c.raw);
    let dir = if desc { " DESC" } else { "" };
    if let Some(rel) = &c.rel {
        // what cannot be computed comes first (last when descending), by day and clock; then the computed values
        let rel = ident(rel);
        return vec![format!("({d} IS NULL AND {rel} IS NULL)"), format!("({d} IS NOT NULL){dir}"), format!("aiws_rel_key(CASE WHEN {d} IS NULL THEN {rel} END){dir}"), format!("{d}{dir}")];
    }
    let empty = format!("({d} IS NULL)");
    match c.def.ty {
        FieldType::Select => {
            let cases: Vec<String> = c.def.options.iter().flatten().enumerate().map(|(i, o)| format!("WHEN {} THEN {i}", lit(&o.option_id))).collect();
            let key = if cases.is_empty() { "0".to_string() } else { format!("CASE {r} {} ELSE 1000000000 END", cases.join(" ")) };
            vec![empty, format!("{key}{dir}")]
        }
        FieldType::Decimal => vec![empty, format!("CASE WHEN {d} IS NOT NULL THEN {r} END COLLATE aiws_dec{dir}")],
        FieldType::Currency => vec![
            empty,
            format!("json_extract({r}, '$.currency'){dir}"),
            format!("json_extract({r}, '$.amount') COLLATE aiws_dec{dir}"),
        ],
        _ => vec![empty, format!("{d}{dir}")],
    }
}

/// ` WHERE …` of a view's filter over the columns of a logical table (empty without a filter).
fn filter_where(cols: &[FieldColumns], view: &ViewDef) -> WsResult<String> {
    let by_id: BTreeMap<String, FieldColumns> = cols.iter().map(|c| (c.def.field_id.clone(), c.clone())).collect();
    let live: BTreeMap<String, FieldDef> = cols.iter().map(|c| (c.def.field_id.clone(), c.def.clone())).collect();
    Ok(match &view.filter {
        Some(f) => format!(" WHERE {}", where_sql(&compile(f, &live)?, &by_id, view.base.as_ref())),
        None => String::new(),
    })
}

pub fn table_view_where(ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, cell: &EntityRow, overrides: Option<&Value>, tz: Option<&str>) -> WsResult<String> {
    let mut view = ViewDef::of_cell(cell).of_table(ctx, access, table, tz)?;
    crate::params::resolve(ctx, access, table, &cell.entity_id, &mut view, overrides)?;
    filter_where(&field_columns_in(&live_fields(ctx, &table.entity_id)?, view.base.is_some()), &view)
}

/// Compile `view` over the logical table named `table` (an SQL identifier, quoted) whose live fields are `fields`.
/// Clauses on deleted fields or options are `VIEW_BROKEN` (as `run_query`); dangling sorts, fields and group are left
/// out and reported in `diagnostics`.
pub fn compile_view(table: &str, fields: &[FieldRow], view: &ViewDef, projection: Projection) -> WsResult<CompiledView> {
    let cols = field_columns_in(fields, view.base.is_some());
    let by_id: BTreeMap<String, FieldColumns> = cols.iter().map(|c| (c.def.field_id.clone(), c.clone())).collect();
    let live: BTreeMap<String, FieldDef> = cols.iter().map(|c| (c.def.field_id.clone(), c.def.clone())).collect();
    let mut diagnostics = Vec::new();
    let filter = match &view.filter {
        Some(f) => Some(compile(f, &live)?),
        None => None,
    };
    if view.sorts.len() > MAX_SORTS {
        return Err(WsError::invalid_op("at most 4 sorts"));
    }
    let mut order: Vec<String> = Vec::new();
    for s in &view.sorts {
        let fid = s.get("field_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("sort needs field_id"))?;
        let desc = match s.get("direction").and_then(Value::as_str).unwrap_or("asc") {
            "asc" => false,
            "desc" => true,
            _ => return Err(WsError::invalid_op("sort direction must be asc or desc")),
        };
        match by_id.get(fid) {
            Some(c) if c.def.ty.sortable() => order.extend(sort_terms(c, desc)),
            Some(_) => return Err(WsError::invalid_op(format!("field {fid} is not sortable"))),
            None => diagnostics.push(json!({ "key": "sorts", "code": "FIELD_DELETED", "field_id": fid })),
        }
    }
    // the tree the view shows: its parent field is a live record reference; a grouped view is flat
    let mut tree = view.tree.as_ref().and_then(|d| Some((by_id.get(&d.parent_field).filter(|c| c.def.ref_purpose == Some(ReferencePurpose::Record))?, d.order_field.as_ref().and_then(|o| by_id.get(o)))));
    if tree.is_some() && view.group.is_some() {
        diagnostics.push(json!({ "key": "tree", "code": "TREE_WITH_GROUP" }));
        tree = None;
    }
    if let Some((_, Some(o))) = &tree {
        // siblings: after the view's sorts, the declared order field (empties last)
        let d = ident(&o.display);
        order.push(format!("({d} IS NULL)"));
        order.push(d);
    }
    let mut params = Vec::new();
    let mut positions = String::new();
    if order.is_empty() || tree.is_some() {
        if let Some(m) = view.row_order.as_ref().filter(|m| !m.is_empty()) {
            params.push(json!(m));
            positions = format!(
                r#"WITH "@row_positions" AS MATERIALIZED (
                    SELECT j.key AS rid, CASE WHEN a._created_seq IS NULL THEN j.value
                        ELSE printf('%016x', a._created_seq) || substr(j.value, 17) END AS position
                    FROM json_each(?) j LEFT JOIN {table} a ON substr(j.value, 1, 16) != '0000000000000000'
                        AND a._id = substr(j.value, 18, instr(substr(j.value, 18), '!') - 1)
                ) "#
            );
            order.push(r#"COALESCE((SELECT position FROM "@row_positions" p WHERE p.rid = v._id), printf('%016x!%s!h', v._created_seq, v._id))"#.into());
        } else {
            order.push("\"_created_seq\"".into());
        }
    }
    order.push("\"_id\"".into());
    // the view's fields that are still live (a dangling entry is reported, as `run_query` does)
    let shown: Option<Vec<&FieldColumns>> = view.fields.as_ref().map(|list| {
        list.iter()
            .filter_map(|f| {
                let c = by_id.get(f);
                if c.is_none() {
                    diagnostics.push(json!({ "key": "fields", "code": "FIELD_DELETED", "field_id": f }));
                }
                c
            })
            .collect()
    });
    let select = match (projection, &shown) {
        (Projection::Records, None) => "\"_record\"".to_string(),
        // values, revs and meta of the view's fields only (`run_query` with `fields`)
        (Projection::Records, Some(list)) => {
            let ids = lit(&Value::Array(list.iter().map(|c| json!(c.def.field_id)).collect()).to_string());
            let part = |k: &str| format!("'$.{k}', json(aiws_pick(json_extract(\"_record\", '$.{k}'), {ids}))");
            format!("json_set(\"_record\", {}, {}, {}) AS \"_record\"", part("values"), part("revs"), part("meta"))
        }
        (Projection::Display, Some(list)) => std::iter::once("\"_id\"".to_string()).chain(list.iter().flat_map(|c| display_columns(c))).collect::<Vec<_>>().join(", "),
        (Projection::Display, None) => std::iter::once("\"_id\"".to_string()).chain(cols.iter().flat_map(display_columns)).collect::<Vec<_>>().join(", "),
    };
    let condition = filter.as_ref().map(|f| where_sql(f, &by_id, view.base.as_ref()));
    let where_clause = condition.as_ref().map(|c| format!(" WHERE {c}")).unwrap_or_default();
    let sql = match &tree {
        Some((parent, _)) => tree_sql(table, &positions, &select, &ident(&parent.display), condition.as_deref(), &order),
        None => format!("{positions}SELECT {select} FROM {table} AS v{where_clause} ORDER BY {}", order.join(", ")),
    };
    let count_sql = format!("SELECT count(*) FROM {table}{where_clause}");
    let group_sql = match &view.group {
        Some(g) => match by_id.get(g) {
            Some(c) if matches!(c.def.ty, FieldType::Select | FieldType::MultiSelect | FieldType::Boolean | FieldType::Date) => {
                let r = ident(&c.raw);
                // a date groups under what it computes to (as written while it cannot be computed)
                if let Some(rel) = &c.rel {
                    return Ok(CompiledView {
                        sql,
                        params,
                        count_sql,
                        group_sql: Some(format!("SELECT COALESCE({}, {}, '') AS key, count(*) AS count FROM {table}{where_clause} GROUP BY 1 ORDER BY 1", ident(&c.display), ident(rel))),
                        diagnostics,
                    });
                }
                Some(match c.def.ty {
                    FieldType::MultiSelect => format!(
                        "SELECT COALESCE(j.value, '') AS key, count(*) AS count FROM {table} LEFT JOIN json_each(CASE WHEN json_valid({r}) THEN {r} END) j{} GROUP BY 1 ORDER BY 1",
                        if where_clause.is_empty() { String::new() } else { where_clause.clone() }
                    ),
                    FieldType::Boolean => format!(
                        "SELECT CASE WHEN {r} IS NULL THEN '' WHEN {r} THEN 'true' ELSE 'false' END AS key, count(*) AS count FROM {table}{where_clause} GROUP BY 1 ORDER BY 1"
                    ),
                    _ => format!("SELECT COALESCE({r}, '') AS key, count(*) AS count FROM {table}{where_clause} GROUP BY 1 ORDER BY 1"),
                })
            }
            Some(_) => return Err(WsError::invalid_op("group supports select, multi_select, boolean and date fields")),
            None => {
                diagnostics.push(json!({ "key": "group", "code": "FIELD_DELETED", "field_id": g }));
                None
            }
        },
        None => None,
    };
    Ok(CompiledView { sql, params, count_sql, group_sql, diagnostics })
}

/// The columns the display projection gives of one field: its display column and, on a table with a base date, the
/// relative form of a date.
fn display_columns(c: &FieldColumns) -> Vec<String> {
    std::iter::once(ident(&c.display)).chain(c.rel.as_ref().map(|r| ident(r))).collect()
}

/// The recursive query of a tree view (树形表格 TODO H3, H7), the read rules in SQL:
///
/// - `@n`: every record with the parent it names among the records (`@p`), whether the filter keeps it (`@m`) and its
///   place among all records by the sibling order (`@o`: siblings are a subset, so one ranking serves every level);
/// - `@r0`: the walk down from the roots, giving each record its depth and its path — the ranks from its root down,
///   eight digits each, which is the tree order. Every 32 levels a record starts a tree of its own: its path starts
///   over;
/// - `@lost` / `@up` / `@cut`: what the roots do not reach hangs on a cycle; a walk up from each such record finds the
///   cycles, and of each the record with the smallest id is where it is cut;
/// - `@c0`: the same walk down from the cuts;
/// - `@t`: every record in tree order. With a filter, `@next` is the path of the first match at or after the record: a
///   record's descendants follow it directly, so it is shown when that path starts with its own — a match or an
///   ancestor of one. A record has children when the next record shown is under it.
///
/// Every join of a recursion looks records up by a column SQLite indexes on its own; the rest is sorting.
fn tree_sql(table: &str, positions: &str, select: &str, parent: &str, condition: Option<&str>, order: &[String]) -> String {
    let with = if positions.is_empty() { "WITH RECURSIVE ".to_string() } else { format!("{}, ", positions.trim_end().replacen("WITH ", "WITH RECURSIVE ", 1)) };
    let levels = crate::tree::MAX_LEVELS;
    let matched = condition.unwrap_or("1");
    // the names of this query's own columns start with `@`: a field's display column never does by accident
    let (next, keep) = match condition {
        Some(_) => (
            r#", min(CASE WHEN "@m" THEN "@path" END) OVER (ORDER BY "@path" ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING) AS "@next""#,
            r#" WHERE substr(t."@next", 1, length(t."@path")) = t."@path""#,
        ),
        None => ("", ""),
    };
    let down = |from: &str, stop: &str| {
        format!(
            r#"UNION ALL SELECT n."@id", r."@d" + 1, CASE WHEN (r."@d" + 1) % {levels} = 0 THEN '' ELSE r."@path" END || printf('%08d', n."@o"), n."@m" FROM "{from}" r JOIN "@n" n ON n."@p" = r."@id"{stop}"#
        )
    };
    format!(
        r#"{with}"@n" AS MATERIALIZED (
            SELECT v."_id" AS "@id", (SELECT x."_id" FROM {table} x WHERE x."_id" = v.{parent}) AS "@p", ({matched}) AS "@m",
                   row_number() OVER (ORDER BY {order}) AS "@o"
            FROM {table} AS v
        ), "@r0"("@id", "@d", "@path", "@m") AS (
            SELECT "@id", 0, printf('%08d', "@o"), "@m" FROM "@n" WHERE "@p" IS NULL
            {from_roots}
        ), "@lost" AS MATERIALIZED (SELECT "@id", "@p" FROM "@n" WHERE "@id" NOT IN (SELECT "@id" FROM "@r0")),
        "@up"("@s", "@c", "@k") AS (
            SELECT "@id", "@p", 1 FROM "@lost"
            UNION ALL SELECT u."@s", l."@p", u."@k" + 1 FROM "@up" u JOIN "@lost" l ON l."@id" = u."@c" WHERE u."@c" != u."@s" AND u."@k" < (SELECT count(*) FROM "@lost")
        ), "@cut" AS MATERIALIZED (SELECT "@s" AS "@id" FROM "@up" GROUP BY "@s" HAVING max("@c" = "@s") = 1 AND min("@c") = "@s"),
        "@c0"("@id", "@d", "@path", "@m") AS (
            SELECT "@id", 0, printf('%08d', "@o"), "@m" FROM "@n" WHERE "@id" IN (SELECT "@id" FROM "@cut")
            {from_cuts}
        ), "@t" AS MATERIALIZED (
            SELECT "@id", "@d" % {levels} AS "@e", "@path", "@m"{next}
            FROM (SELECT * FROM "@r0" UNION ALL SELECT * FROM "@c0")
        )
        SELECT {select}, t."@e" AS "_depth", COALESCE(substr(lead(t."@path") OVER (ORDER BY t."@path"), 1, length(t."@path")) = t."@path", 0) AS "_has_children", NOT t."@m" AS "_context"
        FROM "@t" t JOIN {table} AS v ON v."_id" = t."@id"{keep}
        ORDER BY t."@path""#,
        order = order.join(", "),
        from_roots = down("@r0", ""),
        from_cuts = down("@c0", r#" WHERE n."@id" NOT IN (SELECT "@id" FROM "@cut")"#),
    )
}

/// A table view Block compiled over its table's path (`meta.shows.view_sql`): what the Block shows, as an Agent may
/// run or rewrite it. `None` when the Block is no table view of a readable local table; a view that no longer
/// compiles (`VIEW_BROKEN`) is the error.
pub fn cell_view(ctx: &dyn ReadCtx, access: &Access, cell: &EntityRow, projection: Projection) -> WsResult<Option<CompiledView>> {
    if cell.payload.get("view").and_then(|v| v["type"].as_str()) != Some("table") {
        return Ok(None);
    }
    let Some(source_id) = cell.payload.get("source_ref").and_then(crate::value::reference_entity_id) else { return Ok(None) };
    let Some(table) = ctx.entity(source_id)?.filter(|t| t.alive() && t.type_id == TYPE_TABLE) else { return Ok(None) };
    if !access.can_read(ctx, &table)? || crate::types::is_url_table(&table) {
        return Ok(None);
    }
    let path = crate::path::path_of(ctx, access, &table.entity_id)?;
    let fields = live_fields(ctx, &table.entity_id)?;
    let mut view = ViewDef::of_cell(cell).of_table(ctx, access, &table, None)?;
    crate::params::resolve(ctx, access, &table, &cell.entity_id, &mut view, None)?;
    compile_view(&ident(&path), &fields, &view, projection).map(Some)
}

/// `meta.shows` of a table view Block: `view_sql`, `view_count_sql`, `view_group_sql`, `view_diagnostics`, or
/// `view_error`.
pub fn describe_cell_view(ctx: &dyn ReadCtx, access: &Access, cell: &EntityRow, into: &mut Value) -> WsResult<()> {
    match cell_view(ctx, access, cell, Projection::Display) {
        Ok(Some(v)) => {
            into["view_sql"] = json!(v.sql);
            if !v.params.is_empty() {
                into["view_params"] = json!(v.params);
            }
            into["view_count_sql"] = json!(v.count_sql);
            // the Block shows the first `row_limit` rows of what the SQL gives (B7-3)
            if let Some(n) = cell.payload.get("row_limit").filter(|n| n.is_u64()) {
                into["row_limit"] = n.clone();
            }
            if let Some(g) = v.group_sql {
                into["view_group_sql"] = json!(g);
            }
            if !v.diagnostics.is_empty() {
                into["view_diagnostics"] = json!(v.diagnostics);
            }
        }
        Ok(None) => {}
        Err(e) if e.code.is_conflict() || matches!(e.code, crate::Code::InvalidOperation | crate::Code::InvalidSchema) => into["view_error"] = e.to_json(),
        Err(e) => return Err(e),
    }
    Ok(())
}
