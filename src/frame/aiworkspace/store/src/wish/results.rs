//! Result collection and validation (许愿格 §8.4–§8.7, AI Native 第一期 §2.2–§2.5): what a macro run writes
//! becomes `wish.results.v2` results, checked on the spot against the output contract, with a preview the model
//! reads in the same run. Every result comes from the macro; nothing is written directly. The collector resolves
//! the macro's `declare` into its manifest (field names → field ids while coding), checks that a stored macro's HTML
//! code did not change (running), holds the checks, the facts and the final summary, and assembles the candidate.

use aiworkspace_core::canonical::{canonical_json, sha256_hex};
use aiworkspace_core::wish::{check_manifest, is_check_id, is_input_name, is_result_name, RESULTS_SCHEMA};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const MAX_TABLE_ROWS: usize = 50_000;
pub const MAX_TABLE_FIELDS: usize = 100;
/// Longest text a result may hold inline (a slot's text).
pub const MAX_DIRECT_CHARS: usize = 20_000;
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_HTML_BYTES: usize = 256 * 1024;
const PREVIEW_ROWS: usize = 5;

#[derive(Debug, Clone, Default)]
pub struct ProgramRun {
    pub results: Vec<Value>,
    pub facts: Value,
    pub checks: Vec<Value>,
    pub external: Vec<String>,
    /// AI calls of the run (`aiws.js` `aiStats`): `{ complete: { calls, cached, tokens, input_tokens }, map: { calls, items, cached,
    /// tokens, input_tokens }, image, video, models }`.
    pub ai: Value,
    /// The manifest of this macro version (resolved from `declare` while coding; the stored one when running).
    pub manifest: Option<Value>,
    pub source: String,
    /// The macro version: source and manifest (`aiworkspace_core::wish::macro_digest`).
    pub digest: String,
    pub logs: String,
}

impl ProgramRun {
    /// Whether the macro called the model (results then carry model judgement).
    pub fn used_ai(&self) -> bool {
        let n = |a: &str, k: &str| self.ai.get(a).and_then(|x| x.get(k)).and_then(Value::as_u64).unwrap_or(0);
        n("complete", "calls") + n("complete", "cached") + n("map", "items") > 0
    }
}

#[derive(Debug, Clone)]
pub struct InputInfo {
    pub entity_id: String,
    pub type_id: String,
    /// table inputs: record ids present in the snapshot
    pub records: Option<BTreeSet<String>>,
    /// a control or a Block laid out by one (a mind map node): the control's kind
    pub control: Option<String>,
    /// table inputs: the fields in the snapshot, `(field_id, name, type)` (the names a macro declares)
    pub fields: Vec<(String, String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Collector {
    pub contract: Value,
    pub checks_def: Vec<Value>,
    pub program: Option<ProgramRun>,
    pub prev_bindings: BTreeMap<String, Value>,
    pub inputs: BTreeMap<String, InputInfo>,
    pub workdir: PathBuf,
    pub finished: Option<Value>,
    /// Running a stored macro: its manifest (the HTML code it fixed, what it reads).
    pub stored_manifest: Option<Value>,
    /// The composite control definitions of the Workspace by identity: `(entity id, composition)` (扩展控件 P3).
    pub composites: BTreeMap<String, (String, Value)>,
}

fn contract_results(contract: &Value) -> Vec<Value> {
    contract.get("results").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn is_datetime(s: &str) -> bool {
    s.len() >= 16 && is_date(&s[..10]) && matches!(s.as_bytes()[10], b'T' | b' ')
}

/// Field type of a column from its values (declared types win).
pub fn infer_type<'a>(values: impl Iterator<Item = &'a Value>) -> &'static str {
    let (mut n, mut nums, mut bools, mut dates, mut dts, mut arrays, mut money) = (0, 0, 0, 0, 0, 0, 0);
    for v in values {
        match v {
            Value::Null => continue,
            v if is_money(v) => money += 1,
            Value::Number(_) => nums += 1,
            Value::Bool(_) => bools += 1,
            Value::String(s) if is_date(s) => dates += 1,
            Value::String(s) if is_datetime(s) => dts += 1,
            Value::Array(a) if a.iter().all(Value::is_string) => arrays += 1,
            _ => {}
        }
        n += 1;
    }
    if n == 0 {
        return "text";
    }
    if nums == n {
        "number"
    } else if bools == n {
        "boolean"
    } else if dates == n {
        "date"
    } else if dts + dates == n && dts > 0 {
        "datetime"
    } else if arrays == n {
        "multi_select"
    } else if money == n {
        "currency"
    } else {
        "text"
    }
}

const FIELD_TYPES: &[&str] = &["text", "number", "decimal", "currency", "boolean", "date", "datetime", "select", "multi_select"];

/// `{ amount, currency }`: an amount (number or numeric text) with a three-letter code (表格导入 TODO §6).
pub fn is_money(v: &Value) -> bool {
    let Some(o) = v.as_object() else { return false };
    let amount = match o.get("amount") {
        Some(Value::Number(n)) => n.as_f64().is_some_and(f64::is_finite),
        Some(Value::String(s)) => super::profile::numeric_text(s).is_some(),
        _ => false,
    };
    amount && o.len() == 2 && o.get("currency").and_then(Value::as_str).is_some_and(|c| c.len() == 3 && c.chars().all(|c| c.is_ascii_alphabetic()))
}

/// `{ name: type }` or `[{ name, type, options?, scale? }]` → `[{ name, type, options?, scale? }]`.
fn declared_fields(v: Option<&Value>) -> Result<Vec<Value>, String> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, t)| match t {
                Value::String(t) => Ok(json!({ "name": k, "type": t })),
                Value::Object(o) => {
                    let mut f = Value::Object(o.clone());
                    f["name"] = json!(k);
                    Ok(f)
                }
                _ => Err(format!("Field {k} has an invalid type declaration")),
            })
            .collect(),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(_) => Err("fields must be { field name: type } or [{ name, type }]".into()),
    }
}

pub fn check_value(ty: &str, v: &Value) -> bool {
    match (ty, v) {
        (_, Value::Null) => true,
        ("number" | "decimal", Value::Number(n)) => n.as_f64().is_some_and(f64::is_finite),
        ("number" | "decimal", Value::String(s)) => super::profile::numeric_text(s).is_some(),
        ("currency", Value::Number(n)) => n.as_f64().is_some_and(f64::is_finite),
        ("currency", Value::String(s)) => super::profile::numeric_text(s).is_some(),
        ("currency", v @ Value::Object(_)) => is_money(v),
        ("boolean", Value::Bool(_)) => true,
        ("date", Value::String(s)) => is_date(s) || is_datetime(s),
        ("datetime", Value::String(s)) => is_datetime(s) || is_date(s),
        ("select", Value::String(_)) => true,
        ("multi_select", Value::Array(a)) => a.iter().all(Value::is_string),
        ("multi_select", Value::String(_)) => true,
        ("text", _) => true,
        ("object_ref", Value::String(_) | Value::Object(_)) => true,
        ("json", Value::Object(_) | Value::Array(_)) => true,
        ("person", Value::String(_)) => true,
        ("person", Value::Array(a)) => a.iter().all(Value::is_string),
        _ => false,
    }
}

/// Sniff a file's media type and image size from its bytes.
pub fn sniff_file(bytes: &[u8]) -> (String, Option<(u64, u64)>) {
    let media = crate::objects::sniff_media_type(bytes).to_string();
    let dims = match media.as_str() {
        "image/png" if bytes.len() >= 24 => Some((u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as u64, u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as u64)),
        "image/jpeg" => jpeg_dims(bytes),
        "image/webp" => webp_dims(bytes),
        "image/svg+xml" => {
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_string();
            let attr = |n: &str| -> Option<u64> {
                let i = head.find(&format!("{n}=\""))? + n.len() + 2;
                let rest = &head[i..];
                rest[..rest.find('"')?].trim_end_matches("px").parse::<f64>().ok().map(|f| f.round() as u64)
            };
            let viewbox = || -> Option<(u64, u64)> {
                let i = head.find("viewBox=\"")? + 9;
                let rest = &head[i..];
                let parts: Vec<f64> = rest[..rest.find('"')?].split([' ', ',']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
                (parts.len() == 4).then(|| (parts[2].round() as u64, parts[3].round() as u64))
            };
            match (attr("width"), attr("height")) {
                (Some(w), Some(h)) => Some((w, h)),
                _ => viewbox(),
            }
        }
        _ => None,
    };
    (media, dims.filter(|(w, h)| *w > 0 && *h > 0 && *w <= 1 << 20 && *h <= 1 << 20))
}

/// The canvas size of a WebP from its first chunk: `VP8 ` (lossy: the key frame's 14-bit sizes), `VP8L` (lossless: 14-bit
/// sizes minus one after the signature) or `VP8X` (extended: 24-bit sizes minus one).
fn webp_dims(b: &[u8]) -> Option<(u64, u64)> {
    let le16 = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as u64;
    let le24 = |i: usize| b[i] as u64 | ((b[i + 1] as u64) << 8) | ((b[i + 2] as u64) << 16);
    match b.get(12..16)? {
        b"VP8 " if b.len() >= 30 && b[23..26] == [0x9d, 0x01, 0x2a] => Some((le16(26) & 0x3fff, le16(28) & 0x3fff)),
        b"VP8L" if b.len() >= 25 && b[20] == 0x2f => {
            let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]) as u64;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" if b.len() >= 30 => Some((le24(24) + 1, le24(27) + 1)),
        _ => None,
    }
}

/// The size in a JPEG's frame header (SOF0–SOF15 but DHT, JPG and DAC), when the bytes reach it.
fn jpeg_dims(b: &[u8]) -> Option<(u64, u64)> {
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            return None;
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            return Some((u16::from_be_bytes([b[i + 7], b[i + 8]]) as u64, u16::from_be_bytes([b[i + 5], b[i + 6]]) as u64));
        }
        i += 2 + len;
    }
    None
}

/// All numbers written in a text (with separators, decimals, percent).
pub fn numbers_in(text: &str) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '.' || chars[i - 1] == '_' || chars[i - 1] == '-' && i >= 2 && chars[i - 2].is_ascii_alphanumeric())) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == ',' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit() || chars[i] == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) {
                i += 1;
            }
            // dates, versions and identifiers are not quantities
            let next = chars.get(i).copied();
            let raw: String = chars[start..i].iter().collect();
            if matches!(next, Some('-') | Some('/') | Some(':')) && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '-' | '/' | ':')) {
                    i += 1;
                }
                continue;
            }
            if let Ok(n) = raw.replace(',', "").parse::<f64>() {
                out.push((raw, n));
            }
            continue;
        }
        i += 1;
    }
    out
}

fn collect_numbers(v: &Value, out: &mut Vec<f64>) {
    match v {
        Value::Number(n) => out.extend(n.as_f64()),
        Value::String(s) => out.extend(numbers_in(s).into_iter().map(|(_, n)| n)),
        Value::Array(a) => a.iter().for_each(|x| collect_numbers(x, out)),
        Value::Object(o) => o.values().for_each(|x| collect_numbers(x, out)),
        _ => {}
    }
}

/// Whether `n` as written matches a known value (rounded the way it was written, or as a percentage).
fn cited(raw: &str, n: f64, known: &[f64]) -> bool {
    let decimals = raw.split('.').nth(1).map_or(0, str::len) as i32;
    let tol = 0.5 * 10f64.powi(-decimals) + 1e-9;
    known.iter().any(|k| (k - n).abs() <= tol || (k * 100.0 - n).abs() <= tol || ((k / 10_000.0) - n).abs() <= tol || ((k / 1e8) - n).abs() <= tol || ((k / 1000.0) - n).abs() <= tol)
}

impl Collector {
    pub fn contract_for(&self, name: &str) -> Option<Value> {
        contract_results(&self.contract).into_iter().find(|r| r["name"] == json!(name))
    }

    fn dynamic(&self) -> bool {
        self.contract.get("dynamic") == Some(&json!(true))
    }

    /// Resolve a path under `output/` (relative to the work directory); anything else is refused.
    pub fn output_path(&self, p: &str) -> Result<PathBuf, String> {
        let rel = Path::new(p);
        let joined = if rel.is_absolute() { rel.to_path_buf() } else { self.workdir.join(rel) };
        let real = joined.canonicalize().map_err(|_| format!("File {p} does not exist"))?;
        let out = self.workdir.join("output").canonicalize().map_err(|e| e.to_string())?;
        if !real.starts_with(&out) {
            return Err(format!("File {p} is not under output/: only files in output/ can become results"));
        }
        let meta = std::fs::metadata(&real).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err(format!("{p} is not a file"));
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(format!("File {p} exceeds {} MiB", MAX_FILE_BYTES / 1024 / 1024));
        }
        Ok(real)
    }

    /// Normalize one raw result (the macro's) into `wish.results.v2`.
    pub fn normalize(&self, raw: &Value, approach: &str) -> Result<Value, Vec<String>> {
        let mut errs = Vec::new();
        let name = raw["name"].as_str().unwrap_or("").to_string();
        if !is_result_name(&name) {
            return Err(vec![format!("Result name \"{name}\" is invalid: 1–64 characters, without path separators, colons or ..")]);
        }
        let contract = self.contract_for(&name);
        if contract.is_none() && !self.dynamic() {
            let names: Vec<String> = contract_results(&self.contract).iter().filter_map(|r| r["name"].as_str().map(str::to_string)).collect();
            return Err(vec![format!("Result \"{name}\" is not in the output contract (contracted results: {}): do not extend the task; to get a new result, revise the analysis first", names.join(", "))]);
        }
        let kind = raw["type"].as_str().unwrap_or("");
        let ty = match kind {
            "table" => "table",
            "columns" | "table_columns" => "table_columns",
            "rows" | "table_rows" => "table_rows",
            "record" => "record",
            "text" | "richtext" | "markdown" => "richtext",
            "file" | "image" | "asset" => "file",
            "html" => "html",
            "video" => "video",
            "control" => "control",
            other => return Err(vec![format!("Result \"{name}\" has unsupported type {other}")]),
        };
        let contract_ty = contract.as_ref().and_then(|c| c["type"].as_str()).unwrap_or("").to_string();
        let mut out = json!({ "name": name, "approach": approach });
        if let Some(c) = &contract {
            out["title"] = c.get("title").cloned().unwrap_or(json!(name));
            if let Some(v) = c.get("views") {
                out["views"] = v.clone();
            }
        }
        if let Some(t) = raw.get("title").and_then(Value::as_str) {
            out["title"] = json!(t.chars().take(256).collect::<String>());
        }
        if let Some(v) = raw.get("views").filter(|v| v.is_array()) {
            out["views"] = v.clone();
        }
        let final_ty = match ty {
            "table" => {
                let rows = raw["rows"].as_array().cloned().unwrap_or_default();
                if rows.len() > MAX_TABLE_ROWS {
                    errs.push(format!("Result \"{name}\" has {} rows, over the limit of {MAX_TABLE_ROWS} rows: narrow the range or aggregate", rows.len()));
                }
                let mut declared = declared_fields(raw.get("fields")).map_err(|e| vec![e])?;
                let mut order: Vec<String> = declared.iter().filter_map(|f| f["name"].as_str().map(str::to_string)).collect();
                for r in &rows {
                    let Some(o) = r.as_object() else {
                        errs.push(format!("Each row of result \"{name}\" must be a {{ field name: value }} object"));
                        break;
                    };
                    for k in o.keys() {
                        if k != "_id" && !order.contains(k) {
                            order.push(k.clone());
                        }
                    }
                }
                if order.len() > MAX_TABLE_FIELDS {
                    errs.push(format!("Result \"{name}\" has {} fields, over the limit of {MAX_TABLE_FIELDS}", order.len()));
                }
                let mut fields = Vec::new();
                for fname in &order {
                    if fname.is_empty() || fname.chars().count() > 128 {
                        errs.push(format!("Result \"{name}\" has an invalid field name \"{fname}\""));
                        continue;
                    }
                    let mut f = declared.iter().find(|f| f["name"] == json!(fname)).cloned().unwrap_or_else(|| json!({ "name": fname }));
                    let t = match f["type"].as_str() {
                        Some(t) if FIELD_TYPES.contains(&t) => t.to_string(),
                        Some(t) => {
                            errs.push(format!("Field \"{fname}\" of result \"{name}\" has unsupported type {t} ({})", FIELD_TYPES.join("/")));
                            continue;
                        }
                        None => infer_type(rows.iter().filter_map(|r| r.get(fname))).to_string(),
                    };
                    let bad: Vec<String> = rows.iter().filter_map(|r| r.get(fname)).filter(|v| !check_value(&t, v)).take(3).map(|v| v.to_string()).collect();
                    if !bad.is_empty() {
                        errs.push(format!("Field \"{fname}\" of result \"{name}\" is declared as {t}, but some values do not match: {}", bad.join(", ")));
                    }
                    f["type"] = json!(t);
                    fields.push(f);
                }
                declared.clear();
                let key: Vec<String> = match raw.get("key").or_else(|| contract.as_ref().and_then(|c| c.get("key"))) {
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                    Some(Value::String(s)) => vec![s.clone()],
                    _ => Vec::new(),
                };
                if key.is_empty() && approach == "program" {
                    errs.push(format!("Result \"{name}\" needs a key (one or more logical key columns), e.g. aiws.result.table('{name}', rows, {{ key: ['month'] }})"));
                }
                for k in &key {
                    if !order.contains(k) {
                        errs.push(format!("Key field \"{k}\" of result \"{name}\" is not in the rows"));
                    }
                }
                if !key.is_empty() && errs.is_empty() {
                    let mut seen = BTreeSet::new();
                    for r in &rows {
                        let kv: Vec<Value> = key.iter().map(|k| r.get(k).cloned().unwrap_or(Value::Null)).collect();
                        if kv.iter().any(Value::is_null) {
                            errs.push(format!("Result \"{name}\" has a row with an empty key field: {}", r));
                            break;
                        }
                        if !seen.insert(serde_json::to_string(&kv).unwrap_or_default()) {
                            errs.push(format!("Result \"{name}\" has duplicate values for key {}: {}", key.join("+"), serde_json::to_string(&kv).unwrap_or_default()));
                            break;
                        }
                    }
                }
                let clean: Vec<Value> = rows
                    .iter()
                    .filter_map(Value::as_object)
                    .map(|o| Value::Object(o.iter().filter(|(k, _)| *k != "_id").map(|(k, v)| (k.clone(), v.clone())).collect()))
                    .collect();
                out["table"] = json!({ "fields": fields, "key": key, "rows": clean });
                "table"
            }
            "table_columns" => {
                let input = raw["input"].as_str().or_else(|| contract.as_ref().and_then(|c| c["target"].as_str())).unwrap_or("").to_string();
                let Some(info) = self.inputs.get(&input).filter(|i| i.type_id == aiworkspace_core::model::TYPE_TABLE) else {
                    return Err(vec![format!("The target {input} of derived-column result \"{name}\" is not a table input")]);
                };
                if contract.as_ref().and_then(|c| c["target"].as_str()).is_some_and(|t| t != input) {
                    errs.push(format!("Derived-column result \"{name}\" is contracted to write to {}, not {input}", contract.as_ref().unwrap()["target"]));
                }
                let values = raw["values"].as_object().cloned().unwrap_or_default();
                let declared = declared_fields(raw.get("fields")).map_err(|e| vec![e])?;
                let mut order: Vec<String> = declared.iter().filter_map(|f| f["name"].as_str().map(str::to_string)).collect();
                let mut unknown = 0;
                for (rid, v) in &values {
                    if info.records.as_ref().is_some_and(|r| !r.contains(rid)) {
                        unknown += 1;
                    }
                    match v {
                        Value::Object(o) => {
                            for k in o.keys() {
                                if !order.contains(k) {
                                    order.push(k.clone());
                                }
                            }
                        }
                        _ => {
                            errs.push(format!("The values of derived-column result \"{name}\" must be {{ record_id: {{ column name: value }} }}"));
                            break;
                        }
                    }
                }
                if unknown > 0 {
                    errs.push(format!("Derived-column result \"{name}\" has {unknown} record ids that are not in input {input} (a row's _id comes from aiws.input('{input}').rows())"));
                }
                let mut fields = Vec::new();
                for fname in &order {
                    let mut f = declared.iter().find(|f| f["name"] == json!(fname)).cloned().unwrap_or_else(|| json!({ "name": fname }));
                    if f["type"].as_str().is_none() {
                        f["type"] = json!(infer_type(values.values().filter_map(|v| v.get(fname))));
                    }
                    fields.push(f);
                }
                out["columns"] = json!({ "target": input, "target_id": info.entity_id, "fields": fields, "values": values });
                "table_columns"
            }
            "table_rows" => {
                let input = raw["input"].as_str().unwrap_or("").to_string();
                let Some(info) = self.inputs.get(&input).filter(|i| i.type_id == aiworkspace_core::model::TYPE_TABLE) else {
                    return Err(vec![format!("The target {input} of result \"{name}\" is not a table input")]);
                };
                if contract.as_ref().and_then(|c| c["target"].as_str()).is_some_and(|t| t != input) {
                    errs.push(format!("Result \"{name}\" is contracted to write into {}, not {input}", contract.as_ref().unwrap()["target"]));
                }
                let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
                let (key, wanted) = (names(&raw["key"]), names(&raw["fields"]));
                let writable: Vec<(String, String, String)> = match &self.stored_manifest {
                    Some(m) => m["results"][&name]["fields"].as_array().into_iter().flatten()
                        .filter_map(|f| Some((f["field_id"].as_str()?.to_string(), f["name"].as_str()?.to_string(), f["type"].as_str()?.to_string()))).collect(),
                    None => info.fields.clone(),
                };
                let mut fields = Vec::new();
                for w in wanted.iter().chain(key.iter().filter(|k| !wanted.contains(k))) {
                    match writable.iter().find(|(_, n, _)| n == w) {
                        Some((id, n, t)) => fields.push(json!({ "field_id": id, "name": n, "type": t })),
                        None => errs.push(format!("Result \"{name}\" writes field {w}, which {} (fields: {})", if self.stored_manifest.is_some() { "the published macro did not declare" } else { "the table does not have" }, writable.iter().map(|(_, n, _)| n.as_str()).collect::<Vec<_>>().join(", "))),
                    }
                }
                let rows = raw["rows"].as_array().cloned().unwrap_or_default();
                if rows.len() > MAX_TABLE_ROWS {
                    errs.push(format!("Result \"{name}\" has {} rows, over the limit of {MAX_TABLE_ROWS} rows", rows.len()));
                }
                let mut seen = BTreeSet::new();
                for r in &rows {
                    let id = r["_id"].as_str().map(|i| format!("_id:{i}"));
                    let by_key = || (!key.is_empty() && key.iter().all(|k| !r[k].is_null() && r[k] != json!(""))).then(|| serde_json::to_string(&key.iter().map(|k| &r[k]).collect::<Vec<_>>()).unwrap_or_default());
                    match id.or_else(by_key) {
                        None => errs.push(format!("Result \"{name}\" has a row without _id or its key: {r}")),
                        Some(k) if !seen.insert(k.clone()) => errs.push(format!("Result \"{name}\" writes one row twice: {k}")),
                        Some(_) => continue,
                    }
                    break;
                }
                for f in &fields {
                    let (n, t) = (f["name"].as_str().unwrap_or(""), f["type"].as_str().unwrap_or(""));
                    let bad: Vec<String> = rows.iter().filter_map(|r| r.get(n)).filter(|v| !v.is_null() && **v != json!("") && !check_value(t, v)).take(3).map(Value::to_string).collect();
                    if !bad.is_empty() {
                        errs.push(format!("Field \"{n}\" of result \"{name}\" is {t}, but some values do not match: {}", bad.join(", ")));
                    }
                }
                out["rows"] = json!({ "target": input, "target_id": info.entity_id, "key": key, "fields": fields, "rows": rows });
                "table_rows"
            }
            "record" => {
                let props = raw["props"].as_object().cloned().unwrap_or_default();
                if props.len() > 64 {
                    errs.push(format!("Record \"{name}\" has more than 64 properties"));
                }
                let declared = declared_fields(raw.get("schema").or_else(|| raw.get("fields"))).map_err(|e| vec![e])?;
                let properties: Vec<Value> = props
                    .iter()
                    .map(|(k, v)| {
                        let d = declared.iter().find(|f| f["name"] == json!(k)).cloned();
                        let t = d.as_ref().and_then(|d| d["type"].as_str()).map(str::to_string).unwrap_or_else(|| infer_type(std::iter::once(v)).to_string());
                        let mut p = json!({ "name": k, "type": t });
                        if let Some(o) = d.as_ref().and_then(|d| d.get("options")) {
                            p["options"] = o.clone();
                        } else if t == "select" {
                            p["options"] = json!([v]);
                        }
                        p
                    })
                    .collect();
                out["record"] = json!({ "properties": properties, "props": props });
                "record"
            }
            "richtext" => {
                let md = raw["markdown"].as_str().or_else(|| raw["text"].as_str()).unwrap_or("");
                if md.trim().is_empty() {
                    errs.push(format!("Text result \"{name}\" is empty"));
                }
                if approach == "direct" && md.chars().count() > MAX_DIRECT_CHARS {
                    errs.push(format!("Text result \"{name}\" exceeds {MAX_DIRECT_CHARS} characters"));
                }
                out["markdown"] = json!(md);
                "richtext"
            }
            "file" if raw.get("object_id").is_some() => {
                // a generated picture or video (aiws.ai.image / ai.video) or an asset input: already a staged asset of
                // this Workspace, which staging checks (`stage_files`); the macro never held its bytes
                let id = raw["object_id"].as_str().unwrap_or("");
                if !id.starts_with("cyfile:") || id.len() > 128 {
                    errs.push(format!("File result \"{name}\" names no file of this Workspace ({id})"));
                }
                let media = raw["media_type"].as_str().filter(|m| m.contains('/') && m.len() <= 128).unwrap_or("application/octet-stream");
                out["file"] = json!({ "object_id": id, "media_type": media, "size": raw.get("size").and_then(Value::as_u64) });
                if media.starts_with("image/") {
                    "image"
                } else {
                    "asset"
                }
            }
            "file" => {
                let p = raw["path"].as_str().unwrap_or("");
                match self.output_path(p) {
                    Ok(real) => {
                        let bytes = std::fs::read(&real).unwrap_or_default();
                        let (media, dims) = sniff_file(&bytes);
                        let mut f = json!({ "path": real.to_string_lossy(), "media_type": media, "size": bytes.len(),
                                            "file_name": real.file_name().map(|n| n.to_string_lossy().to_string()), "digest": aiworkspace_core::canonical::sha256_hex(&bytes) });
                        if let Some((w, h)) = dims {
                            f["image"] = json!({ "width": w, "height": h });
                        }
                        if let Some(d) = raw.get("media_type").and_then(Value::as_str) {
                            if !media.starts_with("image/") && d.starts_with("image/") {
                                errs.push(format!("File {p} is declared as {d}, but its content is {media}"));
                            }
                        }
                        out["file"] = f;
                    }
                    Err(e) => errs.push(e),
                }
                if out["file"]["media_type"].as_str().is_some_and(|m| m.starts_with("image/")) {
                    "image"
                } else {
                    "asset"
                }
            }
            "html" => {
                let html = raw["html"].as_str().unwrap_or("");
                if html.is_empty() {
                    errs.push(format!("HTML result \"{name}\" needs html"));
                }
                let size = html.len() + raw["css"].as_str().map_or(0, str::len) + raw["js"].as_str().map_or(0, str::len);
                if size > MAX_HTML_BYTES {
                    errs.push(format!("HTML result \"{name}\" exceeds {} KiB", MAX_HTML_BYTES / 1024));
                }
                let mut bindings = Map::new();
                for (k, v) in raw["bindings"].as_object().into_iter().flatten() {
                    let t = v.as_str().unwrap_or("");
                    let ok = match t.split_once(':') {
                        Some(("input", n)) => self.inputs.contains_key(n),
                        Some(("result", n)) => is_result_name(n),
                        _ => false,
                    };
                    if !is_input_name(k) || k == "source" {
                        errs.push(format!("Binding name {k} of HTML result \"{name}\" must be an identifier"));
                    } else if !ok {
                        errs.push(format!("Binding {k} → {t} of HTML result \"{name}\" is invalid (use input:<input name> or result:<result name>)"));
                    } else {
                        bindings.insert(k.clone(), json!(t));
                    }
                }
                out["html"] = json!({ "html": html, "css": raw.get("css").cloned().unwrap_or(json!("")), "js": raw.get("js").cloned().unwrap_or(json!("")), "bindings": bindings });
                "html"
            }
            "control" => {
                self.control(&name, raw, contract.as_ref(), &mut out, &mut errs);
                "control"
            }
            _ => {
                errs.push(format!("Result \"{name}\" has an unknown type (a picture or a clip is a file: aiws.result.file)"));
                "video"
            }
        };
        if !contract_ty.is_empty() && contract_ty != final_ty && !(contract_ty == "asset" && final_ty == "image" || contract_ty == "image" && final_ty == "asset") {
            errs.push(format!("Result \"{name}\" is contracted as {contract_ty}, but it is {final_ty}"));
        }
        out["type"] = json!(final_ty);
        if errs.is_empty() {
            Ok(out)
        } else {
            Err(errs)
        }
    }

    /// A control result (脑图 TODO M3): `{ kind, config?, children: <Markdown outline> | [{ text, children }], under? }`
    /// → `control: { kind, config, nodes: [{ text, children }], under?, under_id? }`. The tree is bounded and its
    /// titles fit the core; `under` names an input that is a control or one of its nodes.
    fn control(&self, name: &str, raw: &Value, contract: Option<&Value>, out: &mut Value, errs: &mut Vec<String>) {
        if raw.get("def").is_some_and(|d| !d.is_null()) || contract.is_some_and(|c| c.get("def").is_some()) {
            return self.composite(name, raw, contract, out, errs);
        }
        let kind = raw["kind"].as_str().unwrap_or("");
        if !aiworkspace_core::types::is_control_kind(kind) {
            errs.push(format!("Control result \"{name}\" needs kind, a control of catalog/controls.json (not {kind:?})"));
            return;
        }
        if let Some(k) = contract.and_then(|c| c["kind"].as_str()).filter(|k| *k != kind) {
            errs.push(format!("Control result \"{name}\" is contracted as a {k}, not a {kind}"));
        }
        let mut config = Map::new();
        match raw.get("config") {
            None | Some(Value::Null) => {}
            Some(Value::Object(c)) => {
                config = c.clone();
                // the attributes a control defines; the core checks their values again
                if kind == "mindmap" {
                    config.retain(|k, _| matches!(k.as_str(), "direction" | "edge" | "spacing" | "branch_colors"));
                }
                let size = aiworkspace_core::canonical::canonical_json(&Value::Object(config.clone())).map_or(usize::MAX, |s| s.len());
                if size > aiworkspace_core::types::MAX_CONFIG_BYTES {
                    errs.push(format!("The config of control result \"{name}\" exceeds {} KiB", aiworkspace_core::types::MAX_CONFIG_BYTES / 1024));
                } else if let Err(e) = aiworkspace_core::types::check_control_config(kind, &config) {
                    errs.push(format!("Control result \"{name}\": {}", e.detail));
                }
            }
            Some(_) => errs.push(format!("The config of control result \"{name}\" must be an object")),
        }
        let tree = match super::outline::result_tree(raw.get("children")) {
            Ok(t) => t,
            Err(e) => {
                errs.push(format!("Control result \"{name}\" {e}"));
                Vec::new()
            }
        };
        let mut c = json!({ "kind": kind, "config": config, "nodes": tree.iter().map(super::outline::OutlineNode::to_json).collect::<Vec<_>>() });
        match raw.get("under").filter(|u| !u.is_null()) {
            None => {}
            Some(u) => match u.as_str().and_then(|n| self.inputs.get(n).map(|i| (n, i))) {
                Some((n, i)) if i.control.as_deref() == Some(kind) => {
                    c["under"] = json!(n);
                    c["under_id"] = json!(i.entity_id);
                }
                Some((n, _)) => errs.push(format!("under: input {n} of control result \"{name}\" is not a {kind} or one of its nodes")),
                None => errs.push(format!("under: {u} of control result \"{name}\" is not an input name")),
            },
        }
        out["control"] = c;
    }

    /// A composite result (扩展控件 P3): `{ def: "<ident>", config?, slots: { <slot>: [ "result:<n>" | "input:<n>" |
    /// { view: "richtext", markdown } ] }, under?: { input, slot } }` → `control: { kind: composite, def, def_id, config,
    /// slots, under?, under_id?, under_slot? }`. The definition must be in the Workspace; the slots its composition's.
    fn composite(&self, name: &str, raw: &Value, contract: Option<&Value>, out: &mut Value, errs: &mut Vec<String>) {
        let ident = raw["def"].as_str().or_else(|| contract.and_then(|c| c["def"].as_str())).unwrap_or("");
        if let Some(d) = contract.and_then(|c| c["def"].as_str()).filter(|d| *d != ident) {
            errs.push(format!("Control result \"{name}\" is contracted as an instance of {d}, not {ident}"));
        }
        let Some((def_id, composition)) = self.composites.get(ident) else {
            errs.push(format!("Control result \"{name}\" names the composite control {ident:?}, which is not in this Workspace: import it first (buckyos aiws ext-import)"));
            return;
        };
        let slots_def = composition.get("slots").and_then(Value::as_object).cloned().unwrap_or_default();
        let mut config = Map::new();
        match raw.get("config") {
            None | Some(Value::Null) => {}
            Some(Value::Object(c)) if aiworkspace_core::canonical::canonical_json(&Value::Object(c.clone())).map_or(usize::MAX, |s| s.len()) <= aiworkspace_core::types::MAX_CONFIG_BYTES => config = c.clone(),
            Some(_) => errs.push(format!("The config of control result \"{name}\" must be an object of at most {} KiB", aiworkspace_core::types::MAX_CONFIG_BYTES / 1024)),
        }
        let mut slots = Map::new();
        let mut items = 0;
        for (slot, list) in raw.get("slots").and_then(Value::as_object).into_iter().flatten() {
            if !slots_def.contains_key(slot) {
                errs.push(format!("Control result \"{name}\": {slot} is not a slot of {ident} ({})", slots_def.keys().cloned().collect::<Vec<_>>().join(", ")));
                continue;
            }
            let Some(list) = list.as_array() else {
                errs.push(format!("Control result \"{name}\": slots.{slot} must be a list"));
                continue;
            };
            for it in list {
                items += 1;
                let ok = match it {
                    Value::String(s) => match s.split_once(':') {
                        Some(("result", r)) => is_result_name(r) && r != name,
                        Some(("input", i)) => self.inputs.contains_key(i),
                        _ => false,
                    },
                    Value::Object(o) => o.get("view").and_then(Value::as_str) == Some("richtext") && o.get("markdown").and_then(Value::as_str).is_some_and(|m| m.chars().count() <= MAX_DIRECT_CHARS),
                    _ => false,
                };
                if !ok {
                    errs.push(format!("Control result \"{name}\": slots.{slot} item {it} must be \"result:<another result>\", \"input:<an input>\" or {{ view: \"richtext\", markdown }}"));
                }
            }
            slots.insert(slot.clone(), list.clone().into());
        }
        if items == 0 {
            errs.push(format!("Control result \"{name}\" puts nothing into the slots of {ident}"));
        }
        if items > 64 {
            errs.push(format!("Control result \"{name}\" puts more than 64 Blocks into {ident}"));
        }
        let mut c = json!({ "kind": aiworkspace_core::types::COMPOSITE, "def": ident, "def_id": def_id, "config": config, "slots": slots });
        if let Some(u) = raw.get("under").filter(|u| !u.is_null()) {
            match (u["input"].as_str().and_then(|n| self.inputs.get(n).map(|i| (n, i))), u["slot"].as_str()) {
                (Some((n, i)), Some(slot)) if i.type_id == aiworkspace_core::model::TYPE_CONTAINER && i.control.as_deref() == Some(aiworkspace_core::types::COMPOSITE) => {
                    c["under"] = json!(n);
                    c["under_id"] = json!(i.entity_id);
                    c["under_slot"] = json!(slot);
                }
                _ => errs.push(format!("under: control result \"{name}\" goes into {{ input, slot }}: an input that is a composite, and one of its slots")),
            }
        }
        out["control"] = c;
    }

    /// The results the macro produced.
    pub fn all(&self) -> Vec<Value> {
        self.program.as_ref().map(|p| p.results.clone()).unwrap_or_default()
    }

    /// One result as the model and the UI see it before application.
    pub fn preview(&self, r: &Value) -> Value {
        let name = r["name"].as_str().unwrap_or("");
        let prev = self.prev_bindings.get(name);
        let mut p = json!({ "name": name, "type": r["type"], "title": r["title"], "approach": r["approach"], "views": r.get("views").cloned().unwrap_or(json!([])) });
        match r["type"].as_str().unwrap_or("") {
            "table" => {
                let t = &r["table"];
                let rows = t["rows"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                p["rows"] = json!(rows.len());
                p["fields"] = json!(t["fields"].as_array().into_iter().flatten().map(|f| format!("{}:{}", f["name"].as_str().unwrap_or(""), f["type"].as_str().unwrap_or(""))).collect::<Vec<_>>());
                p["key"] = t["key"].clone();
                p["first_rows"] = json!(rows.iter().take(PREVIEW_ROWS).collect::<Vec<_>>());
                if let Some(b) = prev {
                    let before: BTreeSet<String> = b["fields"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
                    let after: BTreeSet<String> = t["fields"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str().map(str::to_string)).collect();
                    let added: Vec<&String> = after.difference(&before).collect();
                    let removed: Vec<&String> = before.difference(&after).collect();
                    let mut diff = json!({});
                    if !added.is_empty() {
                        diff["added_fields"] = json!(added);
                    }
                    if !removed.is_empty() {
                        diff["removed_fields"] = json!(removed);
                    }
                    if b.get("key").is_some_and(|k| *k != t["key"]) {
                        diff["key_changed"] = json!({ "from": b["key"], "to": t["key"] });
                    }
                    p["vs_last_run"] = diff;
                }
            }
            "table_columns" => {
                let c = &r["columns"];
                p["target"] = c["target"].clone();
                p["fields"] = json!(c["fields"].as_array().into_iter().flatten().map(|f| format!("{}:{}", f["name"].as_str().unwrap_or(""), f["type"].as_str().unwrap_or(""))).collect::<Vec<_>>());
                p["records"] = json!(c["values"].as_object().map_or(0, Map::len));
                p["first_values"] = json!(c["values"].as_object().into_iter().flatten().take(PREVIEW_ROWS).map(|(k, v)| json!({ "_id": k, "values": v })).collect::<Vec<_>>());
            }
            "table_rows" => {
                let t = &r["rows"];
                p["target"] = t["target"].clone();
                p["fields"] = json!(t["fields"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str()).collect::<Vec<_>>());
                p["key"] = t["key"].clone();
                p["rows"] = json!(t["rows"].as_array().map_or(0, Vec::len));
                p["first_rows"] = json!(t["rows"].as_array().into_iter().flatten().take(PREVIEW_ROWS).collect::<Vec<_>>());
            }
            "record" => p["props"] = r["record"]["props"].clone(),
            "richtext" => {
                let md = r["markdown"].as_str().unwrap_or("");
                p["chars"] = json!(md.chars().count());
                p["excerpt"] = json!(md.chars().take(400).collect::<String>());
            }
            "image" | "asset" => p["file"] = json!({ "media_type": r["file"]["media_type"], "size": r["file"]["size"], "image": r["file"].get("image") }),
            "html" => p["html"] = json!({ "bytes": r["html"]["html"].as_str().map_or(0, str::len), "bindings": r["html"]["bindings"] }),
            "control" if r["control"]["kind"] == aiworkspace_core::types::COMPOSITE => {
                let c = &r["control"];
                p["control"] = json!({ "kind": c["kind"], "def": c["def"], "config": c["config"], "under": c.get("under"),
                                       "slots": c["slots"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), json!(v.as_array().map_or(0, Vec::len)))).collect::<Map<String, Value>>()) });
            }
            "control" => {
                let c = &r["control"];
                let tree = super::outline::tree_of(&c["nodes"]);
                p["control"] = json!({ "kind": c["kind"], "config": c["config"], "nodes": super::outline::count(&tree), "under": c.get("under"),
                                       "outline": super::outline::format_markdown_outline(&tree).chars().take(400).collect::<String>() });
            }
            _ => {}
        }
        if let Some(b) = prev {
            if b["type"].as_str().is_some_and(|t| t != r["type"].as_str().unwrap_or("")) {
                p["type_changed"] = json!({ "from": b["type"], "to": r["type"] });
            }
        }
        p
    }

    /// Checks: program checks as reported, the rest as defined (review / not run).
    pub fn checks(&self) -> Vec<Value> {
        let reported: BTreeMap<String, Value> = self.program.as_ref().map(|p| p.checks.iter().filter_map(|c| c["id"].as_str().map(|id| (id.to_string(), c.clone()))).collect()).unwrap_or_default();
        let review: BTreeMap<String, Value> = self
            .finished
            .as_ref()
            .and_then(|f| f.get("review_notes"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|n| n["id"].as_str().map(|id| (id.to_string(), n.clone()))).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for d in &self.checks_def {
            let id = d["id"].as_str().unwrap_or("");
            let mut c = json!({ "id": id, "kind": d["kind"], "text": d["text"] });
            if let Some(l) = d.get("level").filter(|l| l.is_string()) {
                c["level"] = l.clone();
            }
            match d["kind"].as_str() {
                Some("program") => match reported.get(id) {
                    Some(r) => {
                        c["status"] = json!(if r["passed"] == json!(true) { "passed" } else { "failed" });
                        if let Some(det) = r.get("detail") {
                            c["detail"] = det.clone();
                        }
                    }
                    None => c["status"] = json!("not_run"),
                },
                _ => {
                    c["status"] = json!("review");
                    if let Some(n) = review.get(id) {
                        c["self_assessment"] = n.get("note").or_else(|| n.get("text")).cloned().unwrap_or(n.clone());
                    }
                }
            }
            out.push(c);
        }
        // checks the program reported beyond the contract are shown too
        for (id, r) in &reported {
            if !self.checks_def.iter().any(|d| d["id"] == json!(id)) {
                out.push(json!({ "id": id, "kind": "program", "text": r.get("detail").cloned().unwrap_or(json!(id)), "status": if r["passed"] == json!(true) { "passed" } else { "failed" }, "extra": true }));
            }
        }
        out
    }

    /// Numbers in the macro's text results (rich text, a record's text values) that cannot be found in its facts or
    /// its table results (§8.7, 第一期 §2.4): text the macro had the model write must cite what the macro computed.
    pub fn uncited_numbers(&self, prompt_texts: &[&str]) -> Vec<Value> {
        let Some(p) = &self.program else { return Vec::new() };
        let mut known = Vec::new();
        collect_numbers(&p.facts, &mut known);
        for r in &p.results {
            collect_numbers(&r["table"]["rows"], &mut known);
            collect_numbers(&r["columns"]["values"], &mut known);
            collect_numbers(&r["rows"]["rows"], &mut known);
            for v in r["record"]["props"].as_object().into_iter().flatten().map(|(_, v)| v).filter(|v| v.is_number()) {
                collect_numbers(v, &mut known);
            }
        }
        let mut given = Vec::new();
        for t in prompt_texts {
            given.extend(numbers_in(t).into_iter().map(|(_, n)| n));
        }
        let mut out = Vec::new();
        for r in &p.results {
            let name = r["name"].as_str().unwrap_or("");
            let text = match r["type"].as_str() {
                Some("richtext") => r["markdown"].as_str().unwrap_or("").to_string(),
                Some("record") => r["record"]["props"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("\n"),
                _ => continue,
            };
            let mut missing: Vec<String> = Vec::new();
            for (raw, n) in numbers_in(&text) {
                let trivial = n.fract() == 0.0 && (0.0..=31.0).contains(&n) || (1900.0..=2100.0).contains(&n) && n.fract() == 0.0;
                if trivial || given.iter().any(|g| (g - n).abs() < 1e-9) || cited(&raw, n, &known) {
                    continue;
                }
                if !missing.contains(&raw) {
                    missing.push(raw);
                }
            }
            if !missing.is_empty() {
                out.push(json!({ "result": name, "numbers": missing }));
            }
        }
        out
    }

    /// Host-level problems that block `finish` (§8.4): a contracted result missing, a program check not run, no
    /// successful trial run, no manifest.
    pub fn blocking(&self) -> Vec<String> {
        let mut out = Vec::new();
        let Some(p) = &self.program else { return vec!["The macro has not run successfully yet: call run_program first".into()] };
        if p.manifest.is_none() {
            out.push("The macro declares nothing: call aiws.declare({ inputs: { … } }) at its start".into());
        }
        let have: BTreeSet<String> = self.all().iter().filter_map(|r| r["name"].as_str().map(str::to_string)).collect();
        for c in contract_results(&self.contract) {
            let n = c["name"].as_str().unwrap_or("");
            if !have.contains(n) {
                out.push(format!("Contracted result \"{n}\" has not been produced yet: output it from the macro, then call run_program"));
            }
        }
        for c in self.checks() {
            if c["kind"] == json!("program") && c["status"] == json!("not_run") && c.get("extra").is_none() {
                out.push(format!("Program check \"{}\" was not run: call aiws.check('{}', passed, detail) in the macro", c["id"].as_str().unwrap_or(""), c["id"].as_str().unwrap_or("")));
            }
        }
        out
    }

    /// The candidate (`wish.results.v2`), without the stage evidence the caller adds.
    pub fn candidate(&self) -> Value {
        let results: Vec<Value> = self.all();
        let model_judgment: Vec<Value> = match &self.program {
            Some(p) if p.used_ai() => results.iter().map(|r| r["name"].clone()).collect(),
            _ => Vec::new(),
        };
        let fin = self.finished.clone().unwrap_or(json!({}));
        json!({
            "schema_version": RESULTS_SCHEMA,
            "results": results,
            "facts": self.program.as_ref().map(|p| p.facts.clone()).unwrap_or(json!({})),
            "checks": self.checks(),
            "external_data": self.program.as_ref().map(|p| p.external.clone()).unwrap_or_default(),
            "model_judgment": model_judgment,
            "ai": self.program.as_ref().map(|p| p.ai.clone()).unwrap_or(Value::Null),
            "summary": fin.get("summary").cloned().unwrap_or(json!("")),
            "assumptions": fin.get("assumptions").cloned().unwrap_or(json!([])),
            "warnings": fin.get("warnings").cloned().unwrap_or(json!([])),
            "review_notes": fin.get("review_notes").cloned().unwrap_or(json!([])),
            "placement": self.contract.get("placement").cloned().unwrap_or(Value::Null),
        })
    }
}

/// The digest of an HTML result's code (第一期 §2.5): what a macro version fixes.
pub fn html_code_digest(html: &Value) -> String {
    sha256_hex(canonical_json(&json!({ "html": html["html"], "css": html["css"], "js": html["js"] })).unwrap_or_default().as_bytes())
}

/// What `aiws.declare` said, resolved against the inputs of this stage (coding): field names → field ids, plus what
/// the macro produced (`results`, with each HTML result's code digest).
fn resolve_manifest(c: &Collector, declare: &Value, results: &[Value], errs: &mut Vec<String>) -> Option<Value> {
    let d = declare.as_object()?;
    let mut inputs = Map::new();
    for (name, spec) in d.get("inputs").and_then(Value::as_object).into_iter().flatten() {
        let Some(info) = c.inputs.get(name) else {
            errs.push(format!("aiws.declare: there is no input named {name} (inputs: {})", c.inputs.keys().cloned().collect::<Vec<_>>().join(", ")));
            continue;
        };
        let wanted: Vec<String> = match spec {
            Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Value::Object(o) => o.get("fields").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => Vec::new(),
        };
        let mut v = json!({ "entity_id": info.entity_id, "type_id": info.type_id });
        if info.records.is_some() {
            let mut fields = Vec::new();
            for f in &wanted {
                match info.fields.iter().find(|(_, n, _)| n == f) {
                    Some((id, n, t)) => fields.push(json!({ "field_id": id, "name": n, "type": t })),
                    None => errs.push(format!("aiws.declare: input {name} has no field {f} (fields: {})", info.fields.iter().map(|(_, n, _)| n.as_str()).collect::<Vec<_>>().join(", "))),
                }
            }
            v["fields"] = json!(fields);
        }
        inputs.insert(name.clone(), v);
    }
    let mut produced = Map::new();
    for r in results {
        let mut x = json!({ "type": r["type"] });
        if r["type"] == json!("html") {
            x["code_digest"] = json!(html_code_digest(&r["html"]));
        }
        if r["type"] == json!("table_rows") {
            x["input"] = r["rows"]["target"].clone();
            x["fields"] = r["rows"]["fields"].clone();
        }
        produced.insert(r["name"].as_str().unwrap_or("").to_string(), x);
    }
    let mut m = json!({ "inputs": inputs, "results": produced });
    for k in ["ai", "zone", "params", "resources", "commands", "confirm", "exclusive"] {
        if let Some(x) = d.get(k).filter(|x| !x.is_null()) {
            m[k] = x.clone();
        }
    }
    if let Err(e) = check_manifest(&m) {
        errs.push(format!("aiws.declare: {}", e.detail));
    }
    Some(m)
}

/// HTML results whose code is not the code the stored macro fixed (第一期 §2.5): running cannot change code.
pub fn code_changed(manifest: &Value, results: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for r in results.iter().filter(|r| r["type"] == json!("html")) {
        let name = r["name"].as_str().unwrap_or("");
        if manifest["results"][name]["code_digest"].as_str() != Some(html_code_digest(&r["html"]).as_str()) {
            out.push(name.to_string());
        }
    }
    out
}

/// Validate a macro's `output/.aiws/results.json` into a `ProgramRun` (results normalized, manifest resolved). The
/// caller checks `code_changed` when running a stored macro.
pub fn program_output(c: &Collector, raw: &Value, source: &str, logs: &str) -> Result<ProgramRun, Vec<String>> {
    let mut errs = Vec::new();
    let mut results = Vec::new();
    let mut names = BTreeSet::new();
    for r in raw["results"].as_array().into_iter().flatten() {
        let n = r["name"].as_str().unwrap_or("").to_string();
        if !names.insert(n.clone()) {
            errs.push(format!("The macro output result \"{n}\" twice"));
            continue;
        }
        match c.normalize(r, "program") {
            Ok(v) => results.push(v),
            Err(e) => errs.extend(e),
        }
    }
    let mut checks = Vec::new();
    for ch in raw["checks"].as_array().into_iter().flatten() {
        let id = ch["id"].as_str().unwrap_or("");
        if !is_check_id(id) {
            errs.push(format!("Check id \"{id}\" is invalid"));
            continue;
        }
        checks.push(json!({ "id": id, "passed": ch["passed"] == json!(true), "detail": ch.get("detail").cloned().unwrap_or(Value::Null) }));
    }
    let manifest = match &c.stored_manifest {
        Some(m) => Some(m.clone()),
        None => raw.get("declare").filter(|d| d.is_object()).and_then(|d| resolve_manifest(c, d, &results, &mut errs)),
    };
    if !errs.is_empty() {
        return Err(errs);
    }
    let digest = aiworkspace_core::wish::macro_digest(source, manifest.as_ref().unwrap_or(&Value::Null));
    Ok(ProgramRun {
        results,
        facts: raw.get("facts").cloned().unwrap_or(json!({})),
        checks,
        external: raw["external"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        ai: raw.get("ai").cloned().unwrap_or(Value::Null),
        manifest,
        source: source.to_string(),
        digest,
        logs: logs.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_citations() {
        // i18n-exempt: numbers in Chinese prose (the model's written results) are input
        let n: Vec<String> = numbers_in("本季度销售额 1,234.5 元，环比 12.3%，2026-09-30 截止，v2 版本，第3季度").into_iter().map(|(r, _)| r).collect();
        assert_eq!(n, ["1,234.5", "12.3", "3"]);
        assert!(cited("12.3", 12.3, &[0.1234]));
        assert!(cited("1,234.5", 1234.5, &[1234.49]));
        assert!(!cited("1,300", 1300.0, &[1234.5]));
        assert!(cited("12.3", 12.3, &[123_000.0]), "12.3 × 10,000");
        assert!(!cited("12.4", 12.4, &[123_000.0, 0.5]));
    }

    #[test]
    fn inference() {
        assert_eq!(infer_type([json!(1), json!(2.5), Value::Null].iter()), "number");
        assert_eq!(infer_type([json!("2026-07-01"), json!("2026-08-01")].iter()), "date");
        assert_eq!(infer_type([json!("a"), json!(1)].iter()), "text");
        assert_eq!(infer_type([json!({"amount": 12.5, "currency": "USD"}), json!({"amount": "3", "currency": "CNY"})].iter()), "currency");
        assert_eq!(infer_type([json!({"amount": 12.5, "currency": "USD"}), json!(3)].iter()), "text");
        assert!(check_value("currency", &json!({"amount": "12.50", "currency": "EUR"})));
        assert!(check_value("currency", &json!(12)));
        assert!(!check_value("currency", &json!({"amount": "x", "currency": "EUR"})));
        assert!(!check_value("currency", &json!("twelve")));
        let (m, d) = sniff_file(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360"></svg>"#);
        assert_eq!((m.as_str(), d), ("image/svg+xml", Some((640, 360))));
    }

    #[test]
    fn webp_sizes_from_each_kind_of_first_chunk() {
        // the first 30 bytes of 300×200 files libwebp wrote: lossy, lossless, and extended (with alpha)
        let heads: [(&str, [u8; 30]); 3] = [
            ("VP8 ", [0x52, 0x49, 0x46, 0x46, 0xd8, 0, 0, 0, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x20, 0xcc, 0, 0, 0, 0xd0, 0x10, 0, 0x9d, 0x01, 0x2a, 0x2c, 0x01, 0xc8, 0]),
            ("VP8L", [0x52, 0x49, 0x46, 0x46, 0x24, 0, 0, 0, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x4c, 0x17, 0, 0, 0, 0x2f, 0x2b, 0xc1, 0x31, 0, 0x07, 0x10, 0xf5, 0x8f, 0xfe]),
            ("VP8X", [0x52, 0x49, 0x46, 0x46, 0x04, 0x01, 0, 0, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58, 0x0a, 0, 0, 0, 0x10, 0, 0, 0, 0x2b, 0x01, 0, 0xc7, 0, 0]),
        ];
        for (kind, head) in heads {
            assert_eq!(sniff_file(&head), ("image/webp".to_string(), Some((300, 200))), "{kind}");
            let short = if kind == "VP8L" { 25 } else { 30 };
            assert_eq!(sniff_file(&head[..short - 1]).1, None, "{kind} cut before its size");
        }
        let mut no_start_code = heads[0].1;
        no_start_code[23] = 0;
        assert_eq!(sniff_file(&no_start_code).1, None);
        let mut no_signature = heads[1].1;
        no_signature[20] = 0;
        assert_eq!(sniff_file(&no_signature).1, None);
    }
}
