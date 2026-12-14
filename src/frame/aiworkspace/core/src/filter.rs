//! Controlled filter AST, sorting and table queries (design doc §2.5.4, §3.5.3).
//! This Rust evaluator is the semantic authority; any SQL pushdown must be
//! proven row-for-row equal to it.

use crate::canonical::{canonical_json, sha256_hex};
use crate::error::{Code, WsError, WsResult};
use crate::model::{EntityRow, FieldRow, JsonMap, ReadCtx, RecordRow};
use crate::reldate::{self, Base, RelCtx, UtcZones, Zones};
use crate::value::{self, FieldDef, FieldType, ReferencePurpose};
use base64::Engine;
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub const MAX_DEPTH: usize = 5;
pub const MAX_NODES: usize = 64;
pub const MAX_ARGS: usize = 32;
pub const MAX_SORTS: usize = 4;
pub const MAX_GROUP_LIMIT: u64 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
    Contains,
    StartsWith,
    In,
    HasAny,
    HasAll,
    IsEmpty,
    IsNotEmpty,
}

impl Operator {
    fn parse(s: &str) -> Option<Operator> {
        Some(match s {
            "eq" => Operator::Eq,
            "ne" => Operator::Ne,
            "lt" => Operator::Lt,
            "lte" => Operator::Lte,
            "gt" => Operator::Gt,
            "gte" => Operator::Gte,
            "contains" => Operator::Contains,
            "starts_with" => Operator::StartsWith,
            "in" => Operator::In,
            "has_any" => Operator::HasAny,
            "has_all" => Operator::HasAll,
            "is_empty" => Operator::IsEmpty,
            "is_not_empty" => Operator::IsNotEmpty,
            _ => return None,
        })
    }

    /// The operator × type matrix of §3.5.3.
    fn allowed(&self, t: FieldType) -> bool {
        use FieldType::*;
        match self {
            Operator::Eq | Operator::Ne => !matches!(t, MultiSelect | Json),
            Operator::Lt | Operator::Lte | Operator::Gt | Operator::Gte => {
                matches!(t, Number | Decimal | Date | Datetime | Currency)
            }
            Operator::Contains | Operator::StartsWith => matches!(t, Text),
            // a person field is read as the set of people it names: `eq x` is “x is one of them”
            Operator::In => matches!(t, Text | Number | Decimal | Date | Datetime | Select | Currency | ObjectRef | Person),
            Operator::HasAny | Operator::HasAll => matches!(t, MultiSelect | Person),
            Operator::IsEmpty | Operator::IsNotEmpty => true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Compiled {
    And(Vec<Compiled>),
    Or(Vec<Compiled>),
    Not(Box<Compiled>),
    Cmp { def: FieldDef, op: Operator, value: Value },
}

fn view_broken(detail: String, field_id: &str, code: &str) -> WsError {
    WsError::sub(Code::InvalidOperation, "VIEW_BROKEN", detail)
        .with_data(json!({ "code": code, "field_id": field_id }))
}

fn norm_operand(def: &FieldDef, v: &Value) -> WsResult<Value> {
    if v.is_null() {
        return Err(WsError::invalid_op("filter value must not be null; use is_empty"));
    }
    match def.ty {
        // a record reference compares by the record: its id, or the reference
        FieldType::ObjectRef if def.ref_purpose == Some(ReferencePurpose::Record) => {
            let mut d = def.clone();
            d.nullable = false;
            d.normalize(v).map_err(|e| WsError::invalid_op(e.detail))
        }
        FieldType::ObjectRef => match v {
            Value::String(s) => Ok(json!({ "entity_id": s })),
            _ => value::normalize_reference(v).map_err(|e| WsError::invalid_op(e.detail)),
        },
        FieldType::Person => match v.as_str() {
            Some(s) if value::is_principal_id(s) => Ok(v.clone()),
            _ => Err(WsError::invalid_op("filter value must be a principal id")),
        },
        // a date or a time may be given relative to the table's base date (`D-3`, `D0T09:15`); on a table without one
        // such a condition never holds
        FieldType::Date | FieldType::Datetime => {
            let mut d = def.clone();
            d.nullable = false;
            d.normalize_in(v, true).map_err(|e| WsError::invalid_op(e.detail))
        }
        FieldType::Select => match v.as_str() {
            Some(s) if def.has_option(s) => Ok(v.clone()),
            Some(s) => Err(view_broken(format!("filter references deleted option {s}"), &def.field_id, "OPTION_DELETED")),
            None => Err(WsError::invalid_op("filter value must be an option id")),
        },
        _ => {
            let mut d = def.clone();
            d.nullable = false;
            d.normalize(v).map_err(|e| WsError::invalid_op(e.detail))
        }
    }
}

pub fn system_field(id: &str) -> Option<FieldDef> {
    (id == "_created_by").then(|| serde_json::from_value(json!({"field_id":id,"name":id,"type":"person"})).unwrap())
}

pub fn uses_creator(f: &Value) -> bool {
    f["field_id"] == "_created_by" || f.get("arg").is_some_and(uses_creator) || f["args"].as_array().is_some_and(|a| a.iter().any(uses_creator))
}

/// Validate structure, operator/type matrix and operand types against the live
/// fields. A clause on a deleted/unknown field or option is `VIEW_BROKEN`:
/// silently dropping a filter condition would show more rows.
pub fn compile(filter: &Value, fields: &BTreeMap<String, FieldDef>) -> WsResult<Compiled> {
    let mut nodes = 0;
    compile_node(filter, fields, 1, &mut nodes)
}

fn compile_node(v: &Value, fields: &BTreeMap<String, FieldDef>, depth: usize, nodes: &mut usize) -> WsResult<Compiled> {
    *nodes += 1;
    if depth > MAX_DEPTH || *nodes > MAX_NODES {
        return Err(WsError::invalid_op("filter too deep or too large"));
    }
    let o = v.as_object().ok_or_else(|| WsError::invalid_op("filter node must be an object"))?;
    let op = o.get("op").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("filter node needs op"))?;
    match op {
        "and" | "or" => {
            let args = o.get("args").and_then(Value::as_array).ok_or_else(|| WsError::invalid_op("args required"))?;
            if args.is_empty() || args.len() > MAX_ARGS || o.len() != 2 {
                return Err(WsError::invalid_op("and/or takes 1..32 args"));
            }
            let c = args.iter().map(|a| compile_node(a, fields, depth + 1, nodes)).collect::<WsResult<Vec<_>>>()?;
            Ok(if op == "and" { Compiled::And(c) } else { Compiled::Or(c) })
        }
        "not" => {
            let arg = o.get("arg").filter(|_| o.len() == 2).ok_or_else(|| WsError::invalid_op("not takes arg"))?;
            Ok(Compiled::Not(Box::new(compile_node(arg, fields, depth + 1, nodes)?)))
        }
        "cmp" => {
            for k in o.keys() {
                if !matches!(k.as_str(), "op" | "field_id" | "operator" | "value") {
                    return Err(WsError::invalid_op(format!("unknown filter key {k}")));
                }
            }
            let field_id = o.get("field_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("field_id required"))?;
            let operator = o
                .get("operator")
                .and_then(Value::as_str)
                .and_then(Operator::parse)
                .ok_or_else(|| WsError::invalid_op("unknown operator"))?;
            let system = system_field(field_id);
            let def = fields.get(field_id).or(system.as_ref()).ok_or_else(|| {
                view_broken(format!("filter references missing field {field_id}"), field_id, "FIELD_DELETED")
            })?;
            if !operator.allowed(def.ty) {
                return Err(WsError::invalid_op(format!(
                    "operator {} not allowed on {}",
                    o["operator"].as_str().unwrap_or(""),
                    def.ty.as_str()
                )));
            }
            let raw = o.get("value");
            let value = match operator {
                Operator::IsEmpty | Operator::IsNotEmpty => {
                    if raw.is_some() {
                        return Err(WsError::invalid_op("is_empty takes no value"));
                    }
                    Value::Null
                }
                Operator::In => {
                    let a = raw.and_then(Value::as_array).ok_or_else(|| WsError::invalid_op("in takes an array"))?;
                    Value::Array(a.iter().map(|x| norm_operand(def, x)).collect::<WsResult<_>>()?)
                }
                Operator::HasAny | Operator::HasAll => {
                    let a = raw.and_then(Value::as_array).ok_or_else(|| WsError::invalid_op("expected array"))?;
                    if def.ty == FieldType::Person {
                        return Ok(Compiled::Cmp { def: def.clone(), op: operator, value: Value::Array(a.iter().map(|x| norm_operand(def, x)).collect::<WsResult<_>>()?) });
                    }
                    for x in a {
                        match x.as_str() {
                            Some(s) if def.has_option(s) => {}
                            Some(s) => {
                                return Err(view_broken(
                                    format!("filter references deleted option {s}"),
                                    field_id,
                                    "OPTION_DELETED",
                                ))
                            }
                            None => return Err(WsError::invalid_op("expected option ids")),
                        }
                    }
                    Value::Array(a.clone())
                }
                Operator::Contains | Operator::StartsWith => {
                    raw.filter(|x| x.is_string()).cloned().ok_or_else(|| WsError::invalid_op("expected string"))?
                }
                _ => norm_operand(def, raw.ok_or_else(|| WsError::invalid_op("value required"))?)?,
            };
            Ok(Compiled::Cmp { def: def.clone(), op: operator, value })
        }
        _ => Err(WsError::invalid_op(format!("unknown filter op {op}"))),
    }
}

fn is_empty_value(def: &FieldDef, v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => matches!(def.ty, FieldType::MultiSelect | FieldType::Person) && a.is_empty(),
        _ => false,
    }
}

/// The value of a field as conditions, sorts and groups read it: a formula (D18) is empty — the backend never
/// evaluates it — and so is a value of another shape than the field's (a record reference that names no record of the
/// field's table, a person field holding something else): replay and import do not judge, readers do.
pub fn cell_of<'a>(def: &FieldDef, values: &'a JsonMap) -> Option<&'a Value> {
    let v = values.get(&def.field_id).filter(|v| !v.is_null() && !value::is_formula(v))?;
    let ok = match def.ty {
        FieldType::ObjectRef if def.ref_purpose == Some(ReferencePurpose::Record) => record_of(def, v).is_some(),
        FieldType::Person if def.multiple => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        FieldType::Person => v.is_string(),
        _ => true,
    };
    ok.then_some(v)
}

/// The record a record reference field's value names: one of the field's `ref_table`.
pub fn record_of<'a>(def: &FieldDef, v: &'a Value) -> Option<&'a str> {
    (value::reference_entity_id(v) == def.ref_table.as_deref() && v.get("workspace_id").is_none()).then(|| value::reference_record_id(v)).flatten()
}

fn people(v: &Value) -> Vec<&str> {
    match v {
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        other => other.as_str().into_iter().collect(),
    }
}

/// A comparison of two values of a date or datetime field of a table with a base date; `None` where the plain rules
/// apply (neither is relative).
fn dated(def: &FieldDef, op: Operator, cell: &Value, value: &Value, rel: &RelCtx) -> Option<bool> {
    let strs = |v: &Value| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_else(|| v.as_str().map(str::to_string).into_iter().collect()) };
    let a = cell.as_str()?;
    let operands = strs(value);
    if !reldate::is_relative(a) && !operands.iter().any(|b| reldate::is_relative(b)) {
        return None;
    }
    let cmp = |b: &str| reldate::compare(def.ty, a, b, rel);
    let first = operands.first().map(|b| cmp(b));
    Some(match (op, first) {
        (Operator::In, _) => operands.iter().any(|b| cmp(b) == Some(Ordering::Equal)),
        // a relative value against a concrete one with no base date to compute it: no condition holds, `ne` included
        (_, None | Some(None)) => false,
        (Operator::Eq, Some(Some(o))) => o == Ordering::Equal,
        (Operator::Ne, Some(Some(o))) => o != Ordering::Equal,
        (Operator::Lt, Some(Some(o))) => o == Ordering::Less,
        (Operator::Lte, Some(Some(o))) => o != Ordering::Greater,
        (Operator::Gt, Some(Some(o))) => o == Ordering::Greater,
        (Operator::Gte, Some(Some(o))) => o != Ordering::Less,
        _ => false,
    })
}

/// [`eval_in`] for a table without a base date.
pub fn eval(c: &Compiled, values: &JsonMap) -> bool {
    eval_in(c, values, None)
}

/// Does the record with `values` pass the filter? `rel`: the table's base date as the reader has it (`None`: the table
/// declares none).
pub fn eval_in(c: &Compiled, values: &JsonMap, rel: Option<&RelCtx>) -> bool {
    match c {
        Compiled::And(a) => a.iter().all(|x| eval_in(x, values, rel)),
        Compiled::Or(a) => a.iter().any(|x| eval_in(x, values, rel)),
        Compiled::Not(a) => !eval_in(a, values, rel),
        Compiled::Cmp { def, op, value } => {
            let cell = cell_of(def, values);
            match op {
                Operator::IsEmpty => return is_empty_value(def, cell),
                Operator::IsNotEmpty => return !is_empty_value(def, cell),
                _ => {}
            }
            // unset / null is false for every other operator, `ne` included
            let cell = match cell {
                None | Some(Value::Null) => return false,
                Some(v) => v,
            };
            // an amount is only ordered against amounts of its own currency (no conversion, 表格导入 TODO §6.1)
            if def.ty == FieldType::Currency
                && matches!(op, Operator::Lt | Operator::Lte | Operator::Gt | Operator::Gte)
                && value::currency_parts(cell).0 != value::currency_parts(value).0
            {
                return false;
            }
            if matches!(def.ty, FieldType::Date | FieldType::Datetime) {
                let unknown = Base::default();
                let ctx = rel.copied().unwrap_or(RelCtx { base: &unknown, zones: &UtcZones });
                if let Some(verdict) = dated(def, *op, cell, value, &ctx) {
                    return verdict;
                }
            }
            if def.ty == FieldType::Person {
                let have = people(cell);
                let want = people(value);
                return match op {
                    Operator::Eq | Operator::In | Operator::HasAny => want.iter().any(|w| have.contains(w)),
                    Operator::Ne => !want.iter().any(|w| have.contains(w)),
                    Operator::HasAll => want.iter().all(|w| have.contains(w)),
                    _ => false,
                };
            }
            match op {
                Operator::Eq => value::values_equal(def, cell, value),
                Operator::Ne => !value::values_equal(def, cell, value),
                Operator::Lt => value::compare(def, cell, value) == Ordering::Less,
                Operator::Lte => value::compare(def, cell, value) != Ordering::Greater,
                Operator::Gt => value::compare(def, cell, value) == Ordering::Greater,
                Operator::Gte => value::compare(def, cell, value) != Ordering::Less,
                Operator::Contains => cell.as_str().is_some_and(|s| s.contains(value.as_str().unwrap_or(""))),
                Operator::StartsWith => cell.as_str().is_some_and(|s| s.starts_with(value.as_str().unwrap_or(""))),
                Operator::In => value.as_array().is_some_and(|a| a.iter().any(|x| value::values_equal(def, cell, x))),
                Operator::HasAny | Operator::HasAll => {
                    let have: Vec<&str> = cell.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                    let mut want = value.as_array().map(|a| a.iter().filter_map(Value::as_str)).into_iter().flatten();
                    if *op == Operator::HasAny {
                        want.any(|w| have.contains(&w))
                    } else {
                        want.all(|w| have.contains(&w))
                    }
                }
                Operator::IsEmpty | Operator::IsNotEmpty => unreachable!(),
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SortKey {
    pub def: FieldDef,
    pub desc: bool,
}

/// Empty values sort last in both directions; `record_id` is the final tiebreak.
pub fn compare_rows(sorts: &[SortKey], a: (&JsonMap, &str), b: (&JsonMap, &str)) -> Ordering {
    compare_sorts(sorts, a.0, b.0, None).then_with(|| a.1.cmp(b.1))
}

/// The order of two records by the sort keys alone. With `rel` (the table has a base date) dates and times order by
/// what they compute to; those that cannot be computed come first, by day and clock (待办与日历 TODO R3).
pub fn compare_sorts(sorts: &[SortKey], a: &JsonMap, b: &JsonMap, rel: Option<&RelCtx>) -> Ordering {
    for s in sorts {
        let va = a.get(&s.def.field_id).filter(|v| !v.is_null() && !value::is_formula(v));
        let vb = b.get(&s.def.field_id).filter(|v| !v.is_null() && !value::is_formula(v));
        let o = match (va, vb) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(x), Some(y)) => {
                let o = match (rel, x.as_str(), y.as_str()) {
                    (Some(rel), Some(x), Some(y)) if matches!(s.def.ty, FieldType::Date | FieldType::Datetime) => reldate::sort_key(s.def.ty, x, rel).cmp(&reldate::sort_key(s.def.ty, y, rel)),
                    _ => value::compare(&s.def, x, y),
                };
                if s.desc {
                    o.reverse()
                } else {
                    o
                }
            }
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

#[derive(Debug, Clone, Default)]
pub struct QuerySpec {
    pub filter: Option<Value>,
    /// `[{ field_id, direction }]`
    pub sorts: Vec<Value>,
    pub fields: Option<Vec<String>>,
    pub group: Option<String>,
    pub row_order: Option<JsonMap>,
    pub limit: usize,
    pub cursor: Option<String>,
    pub best_effort: bool,
    pub with_meta: bool,
    /// `group_order: "count_desc"`: groups by count, most first, ties by key (控件机制 TODO G21).
    pub group_by_count: bool,
    /// `group_limit`: the first N groups after ordering.
    pub group_limit: Option<usize>,
    /// Read a table that declares a tree as that tree (树形表格 TODO H3, H4): what a tree view shows. Without it the
    /// rows are a list.
    pub tree: bool,
    /// The table's base date as the reader has it (待办与日历 TODO R3); `None`: read here, with every reference followed
    /// (a replica holds what its reader may read).
    pub base: Option<Base>,
}

/// `group_order` / `group_limit` of `doc.query` (G21).
pub fn group_params(params: &Value, spec: &mut QuerySpec) -> WsResult<()> {
    spec.group_by_count = match params.get("group_order") {
        None | Some(Value::Null) => false,
        Some(v) if v == "count_desc" => true,
        Some(_) => return Err(WsError::invalid_op("group_order must be count_desc")),
    };
    spec.group_limit = match params.get("group_limit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|n| (1..=MAX_GROUP_LIMIT).contains(n))
                .ok_or_else(|| WsError::limit(format!("group_limit must be 1..{MAX_GROUP_LIMIT}")))? as usize,
        ),
    };
    Ok(())
}

pub fn live_fields(ctx: &dyn ReadCtx, source_id: &str) -> WsResult<Vec<FieldRow>> {
    Ok(ctx.fields(source_id)?.into_iter().filter(|f| f.alive()).collect())
}

fn row_json(r: &RecordRow, live: &BTreeMap<String, FieldDef>, proj: Option<&Vec<String>>, with_meta: bool) -> Value {
    let keep = |k: &String| live.contains_key(k) && proj.map_or(true, |p| p.contains(k));
    let values: JsonMap = r.values.iter().filter(|(k, _)| keep(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let revs: JsonMap = r.revs.iter().filter(|(k, _)| keep(k)).map(|(k, v)| (k.clone(), json!(v))).collect();
    let mut out = json!({ "record_id": r.record_id, "created_seq": r.created_seq, "rev": r.rev, "values": values, "revs": revs });
    let m = out.as_object_mut().unwrap();
    if with_meta {
        let meta: JsonMap = r.meta.iter().filter(|(k, _)| keep(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !meta.is_empty() {
            m.insert("meta".into(), Value::Object(meta));
        }
    }
    if let Some(b) = &r.body_entity_id {
        m.insert("body_ref".into(), json!({ "entity_id": b, "version": { "mode": "live_head" } }));
    }
    out
}

/// [`run_query_in`] where every zone is UTC.
pub fn run_query(ctx: &dyn ReadCtx, source: &EntityRow, spec: &QuerySpec) -> WsResult<Value> {
    run_query_in(ctx, source, spec, &UtcZones)
}

/// Baseline query: scan the source, filter and sort in Rust, keyset-paginate.
/// Snapshot consistency: the cursor pins `content_rev`; if the source moved the
/// call fails with `SNAPSHOT_EXPIRED` instead of pretending offsets are stable.
///
/// With `spec.tree` a table that declares a tree is read as one (unless the query groups): the rows that pass
/// the filter and the ancestors of each, in tree order, every row with `tree: { depth, has_children, context? }`;
/// `total` counts the rows that pass, pages are cut by offset. `zones` turns the wall clocks of relative times into
/// instants.
pub fn run_query_in(ctx: &dyn ReadCtx, source: &EntityRow, spec: &QuerySpec, zones: &dyn Zones) -> WsResult<Value> {
    let fields = live_fields(ctx, &source.entity_id)?;
    let live: BTreeMap<String, FieldDef> = fields.iter().map(|f| (f.field_id.clone(), f.def.clone())).collect();
    let mut diagnostics = Vec::new();
    let compiled = match &spec.filter {
        Some(f) if !f.is_null() => Some(compile(f, &live)?),
        _ => None,
    };
    if spec.sorts.len() > MAX_SORTS {
        return Err(WsError::invalid_op("at most 4 sorts"));
    }
    let mut sorts = Vec::new();
    for s in &spec.sorts {
        let fid = s.get("field_id").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("sort needs field_id"))?;
        let desc = match s.get("direction").and_then(Value::as_str).unwrap_or("asc") {
            "asc" => false,
            "desc" => true,
            _ => return Err(WsError::invalid_op("sort direction must be asc or desc")),
        };
        match live.get(fid) {
            Some(def) if def.ty.sortable() => sorts.push(SortKey { def: def.clone(), desc }),
            Some(_) => return Err(WsError::invalid_op(format!("field {fid} is not sortable"))),
            // dangling sort entries do not change the row set: skip and report
            None => diagnostics.push(json!({ "key": "sorts", "code": "FIELD_DELETED", "field_id": fid })),
        }
    }
    let proj: Option<Vec<String>> = spec.fields.as_ref().map(|p| {
        p.iter()
            .filter(|f| {
                let ok = live.contains_key(*f);
                if !ok {
                    diagnostics.push(json!({ "key": "fields", "code": "FIELD_DELETED", "field_id": f }));
                }
                ok
            })
            .cloned()
            .collect()
    });
    let base = match (&spec.base, reldate::has_base(source)) {
        (_, false) => None,
        (Some(b), true) => Some(b.clone()),
        (None, true) => reldate::resolve_base(ctx, None, source)?,
    };
    let rel = base.as_ref().map(|base| RelCtx { base, zones });
    let mut tree = crate::tree::decl_of(source).filter(|d| spec.tree && live.get(&d.parent_field).is_some_and(|f| crate::tree::is_parent_field(f, &source.entity_id)));
    if tree.is_some() && spec.group.is_some() {
        // a grouped view is flat: tree and groups are not shown together
        diagnostics.push(json!({ "key": "tree", "code": "TREE_WITH_GROUP" }));
        tree = None;
    }
    let group_def = match &spec.group {
        Some(g) => match live.get(g) {
            Some(d) if matches!(d.ty, FieldType::Select | FieldType::MultiSelect | FieldType::Boolean | FieldType::Date) => Some(d.clone()),
            Some(_) => return Err(WsError::invalid_op("group supports select, multi_select, boolean and date fields")),
            None => {
                diagnostics.push(json!({ "key": "group", "code": "FIELD_DELETED", "field_id": g }));
                None
            }
        },
        None => None,
    };

    let type_revs: BTreeMap<&str, u64> = fields.iter().map(|f| (f.field_id.as_str(), f.type_rev)).collect();
    let digest = sha256_hex(
        canonical_json(&json!({ "f": spec.filter, "s": spec.sorts, "g": spec.group, "m": spec.row_order, "t": type_revs,
                                "tree": tree.as_ref().map(crate::tree::TreeDecl::to_value), "base": base.as_ref().map(Base::to_json) }))?
            .as_bytes(),
    )[..16]
        .to_string();
    let cursor = match &spec.cursor {
        Some(c) => {
            let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(c)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .ok_or_else(|| WsError::invalid_op("bad cursor"))?;
            if raw["d"] != json!(digest) {
                return Err(WsError::new(Code::SnapshotExpired, "cursor does not match this query or schema"));
            }
            if !spec.best_effort && raw["r"] != json!(source.content_rev) {
                return Err(WsError::new(Code::SnapshotExpired, "source changed during consistent paging"));
            }
            Some(raw)
        }
        None => None,
    };

    // among siblings of a tree the manual order breaks the ties the sorts and the order field leave
    let manual = if sorts.is_empty() || tree.is_some() { spec.row_order.as_ref() } else { None };
    let mut rows: Vec<RecordRow> = Vec::new();
    let mut matched: Vec<bool> = Vec::new();
    let by_creator = spec.filter.as_ref().is_some_and(uses_creator);
    let mut creators = BTreeMap::new();
    ctx.scan_records(&source.entity_id, &mut |r| {
        if r.alive() {
            let mut with_creator;
            let values = if by_creator {
                let creator = match creators.entry(r.created_seq) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => entry.insert(ctx.record_creator(r.created_seq)?
                        .ok_or_else(|| WsError::new(Code::DependencyUnavailable, "record creation history unavailable"))?),
                };
                with_creator = r.values.clone();
                with_creator.insert("_created_by".into(), json!(creator));
                &with_creator
            } else { &r.values };
            let hit = compiled.as_ref().map_or(true, |c| eval_in(c, values, rel.as_ref()));
            // a tree needs every record: the ancestors of a match are shown with it
            if hit || tree.is_some() {
                rows.push(r.clone());
                matched.push(hit);
            }
        }
        Ok(true)
    })?;
    let mut positions = BTreeMap::new();
    for (id, v) in manual.into_iter().flatten() {
        let Some(rank) = v.as_str() else { continue };
        let mut parts = rank.split('!');
        let (Some(seq), Some(anchor), Some(fraction)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let anchor = if seq == "0000000000000000" { None } else { ctx.record(&source.entity_id, anchor)?.filter(RecordRow::alive) };
        let rank = match anchor {
            Some(r) => format!("{:016x}!{}!{fraction}", r.created_seq, r.record_id),
            None => rank.to_owned(),
        };
        positions.insert(id.as_str(), rank);
    }
    let key = |seq: u64, id: &str| positions.get(id).cloned().unwrap_or_else(|| crate::order_key::base_row_key(seq, id));
    let mut placed: Option<Vec<crate::tree::Placed>> = None;
    if let Some(decl) = &tree {
        let ids: Vec<&str> = rows.iter().map(|r| r.record_id.as_str()).collect();
        let parents: Vec<Option<&str>> = rows.iter().map(|r| crate::tree::parent_id(r.values.get(&decl.parent_field).filter(|v| !value::is_formula(v)), &source.entity_id)).collect();
        let keys: Vec<String> = rows.iter().map(|r| key(r.created_seq, &r.record_id)).collect();
        let order_of = |r: &RecordRow| decl.order_field.as_ref().and_then(|f| r.values.get(f)).and_then(Value::as_str).map(str::to_string);
        let orders: Vec<Option<String>> = rows.iter().map(order_of).collect();
        // siblings: the view's sorts, the declared order field (empties last), the manual order, creation
        let mut before = |a: usize, b: usize| {
            compare_sorts(&sorts, &rows[a].values, &rows[b].values, rel.as_ref())
                .then_with(|| match (&orders[a], &orders[b]) {
                    (Some(x), Some(y)) => x.cmp(y),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                })
                .then_with(|| keys[a].cmp(&keys[b]))
                .then_with(|| ids[a].cmp(ids[b]))
        };
        placed = Some(crate::tree::arrange(&ids, &parents, &matched, &mut before));
    } else if !sorts.is_empty() {
        rows.sort_by(|a, b| compare_sorts(&sorts, &a.values, &b.values, rel.as_ref()).then_with(|| a.record_id.cmp(&b.record_id)));
    } else if !positions.is_empty() {
        rows.sort_by_cached_key(|r| (key(r.created_seq, &r.record_id), r.record_id.clone()));
    } else {
        rows.sort_by(|a, b| a.created_seq.cmp(&b.created_seq).then_with(|| a.record_id.cmp(&b.record_id)));
    }
    let total = matched.iter().filter(|m| **m).count();
    if let Some(placed) = placed {
        // pages of a tree are cut by offset (a row's place depends on its ancestors, not on its own values)
        let start = match &cursor {
            Some(c) => c["o"].as_u64().ok_or_else(|| WsError::invalid_op("bad cursor"))? as usize,
            None => 0,
        }
        .min(placed.len());
        let end = (start + spec.limit.max(1)).min(placed.len());
        let page: Vec<Value> = placed[start..end]
            .iter()
            .map(|p| {
                let mut row = row_json(&rows[p.index], &live, proj.as_ref(), spec.with_meta);
                row["tree"] = json!({ "depth": p.depth, "has_children": p.has_children });
                if p.context {
                    row["tree"]["context"] = json!(true);
                }
                row
            })
            .collect();
        let mut out = json!({
            "rows": page,
            "total": total,
            "content_rev": source.content_rev,
            "consistency": if spec.best_effort { "best_effort" } else { "snapshot" },
            "tree": tree.as_ref().map(crate::tree::TreeDecl::to_value),
        });
        if end < placed.len() {
            let raw = json!({ "r": source.content_rev, "d": digest, "o": end });
            out["next_cursor"] = json!(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.to_string()));
        }
        if !diagnostics.is_empty() {
            out["diagnostics"] = json!(diagnostics);
        }
        return Ok(out);
    }

    let mut groups = None;
    if let Some(gd) = &group_def {
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        // a date groups under what it computes to (as written while it cannot be computed)
        let dated = |s: &str| match (&rel, gd.ty) {
            (Some(rel), FieldType::Date) => reldate::group_key(FieldType::Date, s, rel),
            _ => s.to_string(),
        };
        let key = |v: Option<&Value>| match v {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => dated(s),
            Some(v) => v.to_string(),
        };
        for r in &rows {
            match r.values.get(&gd.field_id) {
                // a list counts once under each of its elements, an empty one under ""
                Some(Value::Array(a)) if !a.is_empty() => {
                    for x in a {
                        *counts.entry(key(Some(x))).or_default() += 1;
                    }
                }
                Some(Value::Array(_)) => *counts.entry(String::new()).or_default() += 1,
                v => *counts.entry(key(v)).or_default() += 1,
            }
        }
        let mut list: Vec<(String, u64)> = counts.into_iter().collect();
        if spec.group_by_count {
            list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        }
        if let Some(n) = spec.group_limit {
            list.truncate(n);
        }
        groups = Some(list.into_iter().map(|(k, n)| json!({ "key": k, "count": n })).collect::<Vec<_>>());
    }

    let start = match &cursor {
        Some(c) => {
            let last_vals = c["k"].as_object().cloned().unwrap_or_default();
            let last_id = c["id"].as_str().unwrap_or("").to_string();
            if sorts.is_empty() {
                let last = key(c["seq"].as_u64().unwrap_or_default(), &last_id);
                rows.partition_point(|r| key(r.created_seq, &r.record_id).cmp(&last).then_with(|| r.record_id.cmp(&last_id)) != Ordering::Greater)
            } else {
                rows.partition_point(|r| compare_sorts(&sorts, &r.values, &last_vals, rel.as_ref()).then_with(|| r.record_id.cmp(&last_id)) != Ordering::Greater)
            }
        }
        None => 0,
    };
    let limit = spec.limit.max(1);
    let end = (start + limit).min(total);
    let page = &rows[start..end];
    let mut out = json!({
        "rows": page.iter().map(|r| row_json(r, &live, proj.as_ref(), spec.with_meta)).collect::<Vec<_>>(),
        "total": total,
        "content_rev": source.content_rev,
        "consistency": if spec.best_effort { "best_effort" } else { "snapshot" },
    });
    let m = out.as_object_mut().unwrap();
    if end < total {
        let last = &page[page.len() - 1];
        let k: JsonMap = sorts
            .iter()
            .filter_map(|s| last.values.get(&s.def.field_id).map(|v| (s.def.field_id.clone(), v.clone())))
            .collect();
        let raw = json!({ "r": source.content_rev, "d": digest, "k": k, "id": last.record_id, "seq": last.created_seq });
        m.insert(
            "next_cursor".into(),
            json!(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.to_string())),
        );
    }
    if let Some(g) = groups {
        m.insert("groups".into(), json!(g));
    }
    if !diagnostics.is_empty() {
        m.insert("diagnostics".into(), json!(diagnostics));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs() -> BTreeMap<String, FieldDef> {
        let v = json!([
            {"field_id":"title","name":"t","type":"text"},
            {"field_id":"n","name":"n","type":"number"},
            {"field_id":"budget","name":"b","type":"decimal","scale":2},
            {"field_id":"due","name":"d","type":"date"},
            {"field_id":"done","name":"x","type":"boolean"},
            {"field_id":"status","name":"s","type":"select","options":[
                {"option_id":"open","label":"O"},{"option_id":"done","label":"D"}]},
            {"field_id":"tags","name":"g","type":"multi_select","options":[
                {"option_id":"a","label":"A"},{"option_id":"b","label":"B"}]},
            {"field_id":"ref","name":"r","type":"object_ref"},
            {"field_id":"who","name":"w","type":"person","multiple":true}
        ]);
        v.as_array().unwrap().iter().map(|d| {
            let d = FieldDef::from_value(d).unwrap();
            (d.field_id.clone(), d)
        }).collect()
    }

    fn row(v: Value) -> JsonMap {
        v.as_object().unwrap().clone()
    }

    fn check(filter: Value, values: Value) -> bool {
        eval(&compile(&filter, &defs()).unwrap(), &row(values))
    }

    #[test]
    fn matrix() {
        let d = defs();
        let ops = ["eq", "ne", "lt", "lte", "gt", "gte", "contains", "starts_with", "in", "has_any", "has_all", "is_empty", "is_not_empty"];
        let sample = |f: &str, op: &str| -> Value {
            let single = match f {
                "title" => json!("x"),
                "n" => json!(1),
                "budget" => json!("1.00"),
                "due" => json!("2026-01-01"),
                "done" => json!(true),
                "status" => json!("open"),
                "tags" => json!("a"),
                "who" => json!("alice"),
                _ => json!("tasks"),
            };
            match op {
                "in" | "has_any" | "has_all" => json!({"op":"cmp","field_id":f,"operator":op,"value":[single]}),
                "is_empty" | "is_not_empty" => json!({"op":"cmp","field_id":f,"operator":op}),
                _ => json!({"op":"cmp","field_id":f,"operator":op,"value":single}),
            }
        };
        let expect = |f: &str, op: &str| -> bool {
            match op {
                "eq" | "ne" => f != "tags",
                "lt" | "lte" | "gt" | "gte" => matches!(f, "n" | "budget" | "due"),
                "contains" | "starts_with" => f == "title",
                "in" => matches!(f, "title" | "n" | "budget" | "due" | "status" | "ref" | "who"),
                "has_any" | "has_all" => matches!(f, "tags" | "who"),
                _ => true,
            }
        };
        for f in d.keys() {
            for op in ops {
                assert_eq!(compile(&sample(f, op), &d).is_ok(), expect(f, op), "{f} {op}");
            }
        }
    }

    #[test]
    fn semantics() {
        // empty: unset or null; "" is not empty; ne is false on empty cells
        assert!(check(json!({"op":"cmp","field_id":"title","operator":"is_empty"}), json!({})));
        assert!(check(json!({"op":"cmp","field_id":"title","operator":"is_empty"}), json!({"title":null})));
        assert!(!check(json!({"op":"cmp","field_id":"title","operator":"is_empty"}), json!({"title":""})));
        assert!(check(json!({"op":"cmp","field_id":"tags","operator":"is_empty"}), json!({"tags":[]})));
        assert!(!check(json!({"op":"cmp","field_id":"status","operator":"ne","value":"done"}), json!({})));
        assert!(check(json!({"op":"not","arg":{"op":"cmp","field_id":"status","operator":"eq","value":"done"}}), json!({})));
        // decimals compare numerically, operands are normalized like writes
        assert!(check(json!({"op":"cmp","field_id":"budget","operator":"gt","value":"9.5"}), json!({"budget":"10.00"})));
        assert!(check(json!({"op":"cmp","field_id":"budget","operator":"eq","value":"10"}), json!({"budget":"10.00"})));
        // i18n-exempt: Chinese cell text is input
        assert!(check(json!({"op":"cmp","field_id":"title","operator":"contains","value":"验收"}), json!({"title":"写验收用例"})));
        assert!(!check(json!({"op":"cmp","field_id":"title","operator":"starts_with","value":"A"}), json!({"title":"abc"})));
        assert!(check(json!({"op":"cmp","field_id":"tags","operator":"has_all","value":["a","b"]}), json!({"tags":["a","b"]})));
        assert!(!check(json!({"op":"cmp","field_id":"tags","operator":"has_all","value":["a","b"]}), json!({"tags":["a"]})));
        assert!(check(json!({"op":"cmp","field_id":"ref","operator":"eq","value":"tasks"}),
            json!({"ref":{"entity_id":"tasks","version":{"mode":"live_head"}}})));
        // dangling references are VIEW_BROKEN, not ignored
        let e = compile(&json!({"op":"cmp","field_id":"gone","operator":"is_empty"}), &defs()).unwrap_err();
        assert_eq!(e.sub, Some("VIEW_BROKEN"));
        let e = compile(&json!({"op":"cmp","field_id":"status","operator":"eq","value":"zzz"}), &defs()).unwrap_err();
        assert_eq!(e.sub, Some("VIEW_BROKEN"));
        // limits
        let mut deep = json!({"op":"cmp","field_id":"title","operator":"is_empty"});
        for _ in 0..5 {
            deep = json!({"op":"not","arg":deep});
        }
        assert!(compile(&deep, &defs()).is_err());
    }

    #[test]
    fn ordering() {
        let d = defs();
        let sorts = vec![SortKey { def: d["budget"].clone(), desc: false }];
        let a = row(json!({"budget":"10.00"}));
        let b = row(json!({"budget":"9.50"}));
        let e = row(json!({}));
        assert_eq!(compare_rows(&sorts, (&a, "a"), (&b, "b")), Ordering::Greater);
        assert_eq!(compare_rows(&sorts, (&e, "a"), (&b, "b")), Ordering::Greater);
        let desc = vec![SortKey { def: d["budget"].clone(), desc: true }];
        assert_eq!(compare_rows(&desc, (&a, "a"), (&b, "b")), Ordering::Less);
        assert_eq!(compare_rows(&desc, (&e, "a"), (&b, "b")), Ordering::Greater, "empties last in both directions");
        assert_eq!(compare_rows(&desc, (&a, "a"), (&a, "b")), Ordering::Less);
    }
}
