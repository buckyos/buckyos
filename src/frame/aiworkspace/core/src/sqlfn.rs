//! The functions the logical tables and the compiled views call in SQLite (`aiws_*`), as plain functions: the
//! service registers them on its connections, a replica on its own SQLite (Table 内核与扩展 TODO P0.5) — one
//! implementation, so both give the same rows, order and counts.

use crate::reldate::{Base, RelCtx, Zones};
use crate::value::FieldType;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// A value SQLite hands to a function or takes back.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
}

impl SqlValue {
    /// The text of a value (a number as SQLite prints it); `None` for NULL.
    pub fn text(&self) -> Option<String> {
        match self {
            SqlValue::Text(t) => Some(t.clone()),
            SqlValue::Integer(i) => Some(i.to_string()),
            SqlValue::Real(r) => Some(r.to_string()),
            SqlValue::Null => None,
        }
    }

    fn of(v: Option<String>) -> SqlValue {
        v.map(SqlValue::Text).unwrap_or(SqlValue::Null)
    }
}

/// `(name, arguments)` of every function; the collation is `aiws_dec` ([`crate::value::cmp_decimal`]).
pub const FUNCTIONS: &[(&str, usize)] = &[
    ("aiws_label", 2),
    ("aiws_labels", 2),
    ("aiws_pick", 2),
    ("aiws_dec_cmp", 2),
    ("aiws_rel", 5),
    ("aiws_rel_key", 1),
    ("aiws_rel_cmp", 2),
    ("aiws_cast", 3),
    ("aiws_key", 1),
    ("aiws_tree", 1),
];

pub fn parse_map(text: Option<&str>) -> Map<String, Value> {
    text.and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

pub fn parse_keys(text: Option<&str>) -> BTreeSet<String> {
    text.and_then(|t| serde_json::from_str::<Vec<String>>(t).ok()).unwrap_or_default().into_iter().collect()
}

/// `aiws_label(key, map)`: what `map` (`{ key: text }`) says of `key`, the key itself otherwise.
pub fn label(map: &Map<String, Value>, key: &str) -> String {
    map.get(key).and_then(Value::as_str).unwrap_or(key).to_string()
}

/// `aiws_labels(list, map)`: the JSON list with every text item replaced by its label; NULL when it is no list.
pub fn labels(map: &Map<String, Value>, text: &str) -> Option<String> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else { return None };
    let labels: Vec<Value> = items
        .iter()
        .map(|x| match x.as_str() {
            Some(id) => json!(label(map, id)),
            None => x.clone(),
        })
        .collect();
    Some(Value::Array(labels).to_string())
}

/// `aiws_pick(object, keys)`: the JSON object with only `keys`.
pub fn pick(keys: &BTreeSet<String>, text: Option<&str>) -> String {
    let obj = text.and_then(|t| serde_json::from_str::<Value>(t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let kept: Map<String, Value> = obj.into_iter().filter(|(k, _)| keys.contains(k)).collect();
    Value::Object(kept).to_string()
}

/// `aiws_dec_cmp(a, b)`: -1 / 0 / 1 of two decimal texts.
pub fn dec_cmp(a: &str, b: &str) -> i64 {
    crate::value::cmp_decimal(a, b) as i64
}

/// `aiws_rel(value, 'date' | 'time', base_day, tz, viewer_tz)`: what a relative date or time computes to.
pub fn rel(value: &str, kind: Option<&str>, day: Option<i64>, tz: Option<String>, zones: &dyn Zones) -> Option<String> {
    let ty = if kind == Some("time") { FieldType::Datetime } else { FieldType::Date };
    let base = Base { day, tz };
    crate::reldate::resolve_text(ty, value, &RelCtx { base: &base, zones })
}

/// `aiws_cast(value, kind, scale)`: the value a view part's SQL gave, when it is of the kind a field stores — `text`;
/// `number`; `decimal` (a decimal text, or a number written with `scale` digits); `bool` (`true` / `false` of 1 / 0);
/// `json` (the text of a JSON object or list) — and NULL when it is not.
pub fn cast(v: &SqlValue, kind: &str, scale: Option<i64>) -> SqlValue {
    match (kind, v) {
        ("text", SqlValue::Text(_)) => v.clone(),
        ("number", SqlValue::Integer(_)) => v.clone(),
        ("number", SqlValue::Real(r)) if r.is_finite() => v.clone(),
        ("decimal", SqlValue::Text(t)) if !t.is_empty() && t.trim_start_matches('-').chars().all(|c| c.is_ascii_digit() || c == '.') => v.clone(),
        ("decimal", SqlValue::Integer(i)) => SqlValue::Text(format!("{:.*}", scale.unwrap_or(0).clamp(0, 18) as usize, *i as f64)),
        ("decimal", SqlValue::Real(r)) if r.is_finite() => SqlValue::Text(format!("{:.*}", scale.unwrap_or(0).clamp(0, 18) as usize, r)),
        ("bool", SqlValue::Integer(0)) => SqlValue::Text("false".into()),
        ("bool", SqlValue::Integer(1)) => SqlValue::Text("true".into()),
        ("json", SqlValue::Text(t)) if serde_json::from_str::<Value>(t).is_ok_and(|x| x.is_object() || x.is_array()) => v.clone(),
        _ => SqlValue::Null,
    }
}

/// `aiws_key(value)`: the text of one column of a row key — of a reference the record (or the entity) it names.
pub fn key(v: &SqlValue) -> String {
    let Some(text) = v.text() else { return String::new() };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(o)) if matches!(v, SqlValue::Text(_)) => {
            let reference = Value::Object(o);
            crate::value::reference_record_id(&reference).or_else(|| crate::value::reference_entity_id(&reference)).map(str::to_string).unwrap_or(text)
        }
        _ => text,
    }
}

/// `aiws_tree(rows)`: the read rules of a tree table ([`crate::tree::arrange`]) over `[[id, parent, matched], …]`, every
/// record in the order of siblings → `[[id, depth, has_children, context], …]`, the records shown in tree order. NULL
/// when `rows` is no such list.
pub fn tree(rows: &str) -> Option<String> {
    let rows: Vec<(String, Value, Value)> = serde_json::from_str(rows).ok()?;
    let ids: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    let parents: Vec<Option<&str>> = rows.iter().map(|r| r.1.as_str()).collect();
    let matched: Vec<bool> = rows.iter().map(|r| r.2.as_f64().is_some_and(|m| m != 0.0)).collect();
    let placed = crate::tree::arrange(&ids, &parents, &matched, &mut |a, b| a.cmp(&b));
    let shown: Vec<Value> = placed.iter().map(|p| json!([ids[p.index], p.depth, p.has_children as u8, p.context as u8])).collect();
    Some(Value::Array(shown).to_string())
}

/// Any of the functions by name (a host without typed bindings). `zones`: the reader's zones for `aiws_rel`.
pub fn call(name: &str, args: &[SqlValue], zones: &dyn Fn(Option<&str>) -> Box<dyn Zones>) -> SqlValue {
    let text = |i: usize| args.get(i).and_then(SqlValue::text);
    match name {
        "aiws_label" => SqlValue::of(text(0).map(|key| label(&parse_map(text(1).as_deref()), &key))),
        "aiws_labels" => SqlValue::of(text(0).and_then(|t| labels(&parse_map(text(1).as_deref()), &t))),
        "aiws_pick" => SqlValue::Text(pick(&parse_keys(text(1).as_deref()), text(0).as_deref())),
        "aiws_dec_cmp" => match (text(0), text(1)) {
            (Some(a), Some(b)) => SqlValue::Integer(dec_cmp(&a, &b)),
            _ => SqlValue::Null,
        },
        "aiws_rel" => {
            let day = match args.get(2) {
                Some(SqlValue::Integer(i)) => Some(*i),
                _ => None,
            };
            let viewer = text(4);
            SqlValue::of(text(0).and_then(|v| rel(&v, text(1).as_deref(), day, text(3), zones(viewer.as_deref()).as_ref())))
        }
        "aiws_rel_key" => text(0).and_then(|v| crate::reldate::rel_key(&v)).map(SqlValue::Integer).unwrap_or(SqlValue::Null),
        "aiws_rel_cmp" => match (text(0), text(1)) {
            (Some(a), Some(b)) => crate::reldate::rel_cmp(&a, &b).map(|o| SqlValue::Integer(o as i64)).unwrap_or(SqlValue::Null),
            _ => SqlValue::Null,
        },
        "aiws_cast" => {
            let scale = match args.get(2) {
                Some(SqlValue::Integer(i)) => Some(*i),
                _ => None,
            };
            cast(args.first().unwrap_or(&SqlValue::Null), text(1).as_deref().unwrap_or(""), scale)
        }
        "aiws_key" => SqlValue::Text(key(args.first().unwrap_or(&SqlValue::Null))),
        "aiws_tree" => SqlValue::of(text(0).and_then(|rows| tree(&rows))),
        _ => SqlValue::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> SqlValue {
        SqlValue::Text(s.into())
    }

    #[test]
    fn casts() {
        assert_eq!(cast(&t("a"), "text", None), t("a"));
        assert_eq!(cast(&SqlValue::Integer(3), "text", None), SqlValue::Null);
        assert_eq!(cast(&SqlValue::Integer(3), "number", None), SqlValue::Integer(3));
        assert_eq!(cast(&t("3"), "number", None), SqlValue::Null);
        assert_eq!(cast(&SqlValue::Real(1200.5), "decimal", Some(2)), t("1200.50"));
        assert_eq!(cast(&SqlValue::Integer(7), "decimal", Some(1)), t("7.0"));
        assert_eq!(cast(&t("12.30"), "decimal", Some(2)), t("12.30"));
        assert_eq!(cast(&t("x"), "decimal", Some(2)), SqlValue::Null);
        assert_eq!(cast(&SqlValue::Integer(1), "bool", None), t("true"));
        assert_eq!(cast(&SqlValue::Integer(2), "bool", None), SqlValue::Null);
        assert_eq!(cast(&t("{\"entity_id\":\"a\"}"), "json", None), t("{\"entity_id\":\"a\"}"));
        assert_eq!(cast(&t("\"a\""), "json", None), SqlValue::Null);
        assert_eq!(cast(&SqlValue::Null, "text", None), SqlValue::Null);
    }

    #[test]
    fn keys() {
        assert_eq!(key(&t(&crate::value::record_reference("places", "east").to_string())), "east");
        assert_eq!(key(&t("{\"entity_id\":\"img\"}")), "img");
        assert_eq!(key(&t("food")), "food");
        assert_eq!(key(&SqlValue::Integer(3)), "3");
        assert_eq!(key(&SqlValue::Null), "");
    }

    #[test]
    fn trees() {
        // b's parent is a (listed after it), c is kept only as the ancestor of d, x names no record
        let rows = r#"[["b","a",1],["a",null,1],["x","gone",1],["c",null,0],["d","c",1],["e","c",null]]"#;
        assert_eq!(tree(rows).unwrap(), r#"[["a",0,1,0],["b",1,0,0],["x",0,0,0],["c",0,1,1],["d",1,0,0]]"#);
        assert_eq!(tree("[]").unwrap(), "[]");
        assert_eq!(tree("{}"), None);
        assert_eq!(tree("[[1,2,3]]"), None);
    }

    #[test]
    fn by_name() {
        let zones = |_: Option<&str>| -> Box<dyn Zones> { Box::new(crate::reldate::UtcZones) };
        assert_eq!(call("aiws_label", &[t("a"), t("{\"a\":\"A\"}")], &zones), t("A"));
        assert_eq!(call("aiws_label", &[t("b"), t("{\"a\":\"A\"}")], &zones), t("b"));
        assert_eq!(call("aiws_labels", &[t("[\"a\",\"b\"]"), t("{\"a\":\"A\"}")], &zones), t("[\"A\",\"b\"]"));
        assert_eq!(call("aiws_pick", &[t("{\"a\":1,\"b\":2}"), t("[\"b\"]")], &zones), t("{\"b\":2}"));
        assert_eq!(call("aiws_dec_cmp", &[t("1.50"), t("1.5")], &zones), SqlValue::Integer(0));
        assert_eq!(call("aiws_rel", &[t("D2"), t("date"), SqlValue::Integer(0), SqlValue::Null, SqlValue::Null], &zones), t("1970-01-03"));
        assert_eq!(call("aiws_rel_key", &[t("D2")], &zones), SqlValue::Integer(2));
        assert_eq!(call("aiws_rel_cmp", &[t("D1"), t("D2")], &zones), SqlValue::Integer(-1));
        assert_eq!(call("aiws_nope", &[], &zones), SqlValue::Null);
    }
}
