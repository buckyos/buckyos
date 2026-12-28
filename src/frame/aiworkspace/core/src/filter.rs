//! Controlled filter AST and sorting (design doc §2.5.4, §3.5.3): what a filter and a sort mean for one row. Table
//! queries run as SQL on both ends (`sqlview`, Table 内核与扩展 TODO P0.5); the row evaluator here judges single rows
//! (unique checks, a record against a view, the photo index).

use crate::error::{Code, WsError, WsResult};
use crate::model::{FieldRow, JsonMap, ReadCtx};
use crate::reldate::{self, Base, RelCtx, UtcZones};
use crate::value::{self, FieldDef, FieldType, ReferencePurpose};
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

/// The value of a field as conditions, sorts and groups read it: a value of another shape than the field's is empty (a
/// record reference that names no record of the field's table, a person field holding something else): replay and
/// import do not judge, readers do.
pub fn cell_of<'a>(def: &FieldDef, values: &'a JsonMap) -> Option<&'a Value> {
    let v = values.get(&def.field_id).filter(|v| !v.is_null())?;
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
        let va = a.get(&s.def.field_id).filter(|v| !v.is_null());
        let vb = b.get(&s.def.field_id).filter(|v| !v.is_null());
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

pub fn live_fields(ctx: &dyn ReadCtx, source_id: &str) -> WsResult<Vec<FieldRow>> {
    let mut fields: Vec<FieldRow> = ctx.fields(source_id)?.into_iter().filter(|f| f.alive()).collect();
    // a select column a view part computes shows the options `view.options` names (Table 内核与扩展 TODO P0.1)
    if let Some(table) = ctx.entity(source_id)?.filter(|t| t.payload.get(crate::tableview::VIEW_KEY).is_some_and(|v| v.get("options").is_some())) {
        crate::tableview::resolve_options(ctx, &table, &mut fields)?;
    }
    Ok(fields)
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
