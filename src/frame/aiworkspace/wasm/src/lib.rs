//! Browser facade of `aiworkspace-core`: the same validation, planning,
//! encoding and rich text code the backend runs, exposed to the Replica Worker.
//! JSON travels as strings; binary data as `Uint8Array`.
//!
//! Failures throw a JS `Error` whose message is the JSON of the structured
//! error (`{ code, retryable, detail, ... }`).

use aiworkspace_core::access::Access;
use aiworkspace_core::canonical;
use aiworkspace_core::model::BlockIndex;
use aiworkspace_core::replica::{dump_rows, load_rows, Replica as CoreReplica};
use aiworkspace_core::richtext;
use aiworkspace_core::value::FieldDef;
use aiworkspace_core::{read, WsError};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn protocol_version() -> String {
    aiworkspace_core::model::PROTOCOL_VERSION.to_owned()
}

fn fail(e: WsError) -> JsError {
    JsError::new(&e.to_json().to_string())
}

fn parse(text: &str) -> Result<Value, JsError> {
    canonical::parse_strict(text).map_err(fail)
}

fn live_field_defs(fields_json: &str) -> Result<Vec<FieldDef>, JsError> {
    let mut fields = parse(fields_json)?;
    let fields = fields.as_array_mut().ok_or_else(|| fail(WsError::invalid_op("fields must be an array")))?;
    fields.iter_mut().map(|field| {
        if let Some(o) = field.as_object_mut() {
            for k in ["order_key", "def_rev", "type_rev", "values_rev"] { o.remove(k); }
        }
        FieldDef::from_value(field).map_err(fail)
    }).collect()
}

#[wasm_bindgen]
pub fn validate_surface_params(config_json: &str, patch_json: &str) -> Result<(), JsError> {
    aiworkspace_core::params::validate_exposed(&parse(config_json)?, &parse(patch_json)?).map_err(fail)
}

#[wasm_bindgen]
pub fn missing_record_fields(fields_json: &str, schema_id: Option<String>, draft_json: &str) -> Result<String, JsError> {
    let fields = live_field_defs(fields_json)?;
    let draft = parse(draft_json)?;
    let values = draft.as_object().ok_or_else(|| fail(WsError::invalid_op("draft must be an object")))?;
    Ok(json!(aiworkspace_core::standard::missing_record_fields(&fields, schema_id.as_deref(), values)).to_string())
}

/// A table view compiled to SQL over the logical table named `table` (a path or an alias, quoted here) — core
/// `sqlview::compile_view`, the one compiler the service uses too (核心 API 调整 §3.5). For sessions without a replica,
/// which read a view with `doc.query { sql }`. `fields_json`: the table's live fields as `doc.read` gives them;
/// `view_json`: `{ filter?, sorts?, fields?, group?, row_order?, tree?, base? }`; `projection`: `records` (`_record`,
/// the native rows) or `display` (`_id` and the display columns). → `{ sql, count_sql, group_sql?, diagnostics }`.
/// `tree` (`{ parent_field, order_field? }`, the table's declaration): compile the tree view — the rows in tree order
/// with `_depth`, `_has_children`, `_context` after the projection's columns. `base` (`{ date | null, tz?, viewer_tz?
/// }`, the table's base date as the caller read it): the table holds relative dates; conditions and sorts on dates
/// follow them.
#[wasm_bindgen]
pub fn view_sql(table: &str, fields_json: &str, view_json: &str, projection: &str) -> Result<String, JsError> {
    use aiworkspace_core::model::FieldRow;
    use aiworkspace_core::sqlview::{compile_view, ident, Projection, ViewDef};
    let rows: Vec<FieldRow> = live_field_defs(fields_json)?.into_iter().map(|def| FieldRow {
        source_id: String::new(), field_id: def.field_id.clone(), def,
        order_key: String::new(), def_rev: 0, type_rev: 0, values_rev: 0, deleted_seq: None,
    }).collect();
    let projection = match projection {
        "records" => Projection::Records,
        "display" => Projection::Display,
        other => return Err(fail(WsError::invalid_op(format!("projection must be records or display, not {other}")))),
    };
    let v = compile_view(&ident(table), &rows, &ViewDef::of_params(&parse(view_json)?), projection).map_err(fail)?;
    Ok(json!({ "sql": v.sql, "params": v.params, "count_sql": v.count_sql, "group_sql": v.group_sql, "diagnostics": v.diagnostics }).to_string())
}

#[wasm_bindgen]
pub fn core_version() -> String {
    format!("{} (loro {})", env!("CARGO_PKG_VERSION"), richtext::engine_version())
}

/// RFC 8785 text of a JSON value, after the strict pre-checks (V01).
#[wasm_bindgen]
pub fn canonical_json(json_text: &str) -> Result<String, JsError> {
    canonical::canonical_json(&parse(json_text)?).map_err(fail)
}

/// `type:hex` ObjectId of a JSON NamedObject.
#[wasm_bindgen]
pub fn object_id(obj_type: &str, json_text: &str) -> Result<String, JsError> {
    canonical::named_object(obj_type, &parse(json_text)?).map(|(id, _)| id).map_err(fail)
}

#[wasm_bindgen]
pub fn verify_object(id: &str, canonical_text: &str) -> Result<(), JsError> {
    canonical::verify_named_object(id, canonical_text).map(|_| ()).map_err(fail)
}

#[wasm_bindgen]
pub fn chunk_id(data: &[u8]) -> String {
    canonical::chunk_id(data)
}

/// FileObject id of a single-chunk file with these bytes.
#[wasm_bindgen]
pub fn file_object_id(data: &[u8]) -> Result<String, JsError> {
    canonical::file_object(data.len() as u64, &canonical::chunk_id(data)).map(|(id, _)| id).map_err(fail)
}

#[wasm_bindgen]
pub fn order_key_between(a: Option<String>, b: Option<String>) -> Result<String, JsError> {
    aiworkspace_core::order_key::order_key_between(a.as_deref(), b.as_deref()).map_err(fail)
}

/// The id a `tree.clone` seeded with `seed` gives the copy of `old` (the same on the service and in a replica).
#[wasm_bindgen]
pub fn clone_id(seed: &str, old: &str) -> String {
    aiworkspace_core::plan::clone_id(seed, old)
}

/// Normalize a value for a field definition (same rules as a write).
#[wasm_bindgen]
pub fn normalize_value(field_def_json: &str, value_json: &str) -> Result<String, JsError> {
    let def = FieldDef::from_value(&parse(field_def_json)?).map_err(fail)?;
    def.normalize(&parse(value_json)?).map(|v| v.to_string()).map_err(fail)
}

/// [`normalize_value`] for a field of a table with a base date when `relative`: its dates and times also take `D<n>` and
/// `D<n>T<HH:MM>`.
#[wasm_bindgen]
pub fn normalize_value_in(field_def_json: &str, value_json: &str, relative: bool) -> Result<String, JsError> {
    let def = FieldDef::from_value(&parse(field_def_json)?).map_err(fail)?;
    def.normalize_in(&parse(value_json)?, relative).map(|v| v.to_string()).map_err(fail)
}

/// Wall clocks to instants in the browser: the reader's own zone by `Date`, a named zone by `Intl` (a name the browser
/// does not know is the reader's own zone). Natively (tests) every zone is UTC.
struct JsZones;

#[cfg(target_arch = "wasm32")]
impl JsZones {
    /// What the clocks of `tz` show at `ms`, as if that reading were UTC.
    fn wall(tz: &str, ms: f64) -> Option<f64> {
        use js_sys::{Array, Function, Object, Reflect};
        use wasm_bindgen::JsCast;
        let get = |o: &JsValue, k: &str| Reflect::get(o, &JsValue::from_str(k)).ok();
        let ctor: Function = get(&get(&js_sys::global(), "Intl")?, "DateTimeFormat")?.dyn_into().ok()?;
        let options = Object::new();
        for (k, v) in [("timeZone", tz), ("hourCycle", "h23"), ("year", "numeric"), ("month", "numeric"), ("day", "numeric"), ("hour", "numeric"), ("minute", "numeric"), ("second", "numeric")] {
            Reflect::set(&options, &JsValue::from_str(k), &JsValue::from_str(v)).ok()?;
        }
        let format = Reflect::construct(&ctor, &Array::of2(&JsValue::from_str("en-US"), &options)).ok()?;
        let parts: Function = get(&format, "formatToParts")?.dyn_into().ok()?;
        let parts: Array = parts.call1(&format, &js_sys::Date::new(&JsValue::from_f64(ms))).ok()?.dyn_into().ok()?;
        let mut n = [0f64; 6];
        for p in parts.iter() {
            let (kind, value) = (get(&p, "type")?.as_string()?, get(&p, "value")?.as_string()?);
            if let Some(i) = ["year", "month", "day", "hour", "minute", "second"].iter().position(|k| *k == kind) {
                n[i] = value.parse().ok()?;
            }
        }
        Some(js_sys::Date::utc(n[0], n[1] - 1.0).max(f64::MIN) + (n[2] - 1.0) * 86_400_000.0 + n[3] * 3_600_000.0 + n[4] * 60_000.0 + n[5] * 1000.0)
    }
}

impl aiworkspace_core::reldate::Zones for JsZones {
    #[cfg(target_arch = "wasm32")]
    fn instant_ms(&self, tz: Option<&str>, day: i64, minute: i64) -> i64 {
        let wall = (day * 86_400_000 + minute * 60_000) as f64;
        if let Some(tz) = tz {
            // the zone's offset a day before and a day after bracket any clock change near the wall clock; an offset
            // that holds at the instant it gives is the answer. Of two (the clocks went back) the first; when neither
            // holds (the clocks skipped it) the time moves forward by the change — the service's rule (`zones.rs`) and
            // the websdk's (`aiws_reldate.ts`)
            let offset = |at: f64| Self::wall(tz, at).map(|w| w - at);
            if let (Some(before), Some(after)) = (offset(wall - 86_400_000.0), offset(wall + 86_400_000.0)) {
                let holds = |o: f64| offset(wall - o) == Some(o);
                return match (holds(before), holds(after)) {
                    (true, true) => (wall - before).min(wall - after),
                    (false, true) => wall - after,
                    _ => wall - before,
                } as i64;
            }
        }
        let (y, m, d) = aiworkspace_core::value::civil_from_days(day);
        js_sys::Date::new_with_year_month_day_hr_min(y as u32, m as i32 - 1, d as i32, (minute / 60) as i32, (minute % 60) as i32).get_time() as i64
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn instant_ms(&self, tz: Option<&str>, day: i64, minute: i64) -> i64 {
        aiworkspace_core::reldate::UtcZones.instant_ms(tz, day, minute)
    }
}

/// The rich text schema definition both sides are generated from.
#[wasm_bindgen]
pub fn richtext_schema() -> String {
    richtext::SCHEMA_JSON.to_string()
}

#[wasm_bindgen]
pub fn richtext_canonicalize(ast_json: &str) -> Result<String, JsError> {
    richtext::canonicalize(&parse(ast_json)?).map(|v| v.to_string()).map_err(fail)
}

/// Decode a Loro snapshot (optionally followed by updates) into the canonical AST.
#[wasm_bindgen]
pub fn richtext_decode(snapshot: &[u8]) -> Result<String, JsError> {
    let doc = richtext::load_doc(snapshot, std::iter::empty()).map_err(fail)?;
    richtext::decode_ast(&doc).map(|v| v.to_string()).map_err(fail)
}

/// Build a new-lineage document from an AST (offline creation); returns the snapshot bytes.
#[wasm_bindgen]
pub fn richtext_build(ast_json: &str, peer: f64) -> Result<Vec<u8>, JsError> {
    let ast = richtext::canonicalize(&parse(ast_json)?).map_err(fail)?;
    let doc = richtext::build_doc(&ast, peer as u64).map_err(fail)?;
    richtext::export_snapshot(&doc).map_err(fail)
}

/// Block index (`{ block_id: { parent, node_type, hash, struct_rev } }`) of a canonical AST.
#[wasm_bindgen]
pub fn richtext_block_index(ast_json: &str) -> Result<String, JsError> {
    let ast = richtext::canonicalize(&parse(ast_json)?).map_err(fail)?;
    let v = richtext::validate_ast(&ast, &richtext::Limits::default()).map_err(fail)?;
    Ok(serde_json::to_string(&richtext::initial_block_index(&v, 0)).unwrap())
}

/// Block-level operations turning `base` into `target` (explicit draft commit).
/// `block_index_json` is the base's `{ block_id: { hash, struct_rev } }` as read from the backend.
#[wasm_bindgen]
pub fn richtext_diff(entity_id: &str, base_ast_json: &str, target_ast_json: &str, block_index_json: &str) -> Result<String, JsError> {
    let raw = parse(block_index_json)?;
    let mut index = BlockIndex::new();
    for (k, v) in raw.as_object().into_iter().flatten() {
        index.insert(k.clone(), aiworkspace_core::model::BlockInfo {
            parent: String::new(),
            node_type: String::new(),
            hash: v["hash"].as_str().unwrap_or("").to_string(),
            struct_rev: v["struct_rev"].as_u64().unwrap_or(0),
        });
    }
    let base = richtext::canonicalize(&parse(base_ast_json)?).map_err(fail)?;
    let target = richtext::canonicalize(&parse(target_ast_json)?).map_err(fail)?;
    richtext::diff_blocks(entity_id, &base, &target, &index).map(|ops| json!(ops).to_string()).map_err(fail)
}

/// Markdown → canonical rich text AST (the same conversion the service applies to written wish
/// results). `links_json` maps `scheme:target` link destinations (e.g. `input:orders`) to references.
#[wasm_bindgen]
pub fn markdown_to_richtext(markdown: &str, prefix: &str, links_json: Option<String>) -> Result<String, JsError> {
    let links = match links_json {
        Some(t) => parse(&t)?,
        None => json!({}),
    };
    let resolve = |s: &str| links.get(s).cloned();
    aiworkspace_core::markdown::to_richtext(markdown, prefix, &resolve).map(|v| v.to_string()).map_err(fail)
}

/// Rich text AST → Markdown (what programs and models read back).
#[wasm_bindgen]
pub fn richtext_to_markdown(ast_json: &str) -> Result<String, JsError> {
    Ok(aiworkspace_core::markdown::from_richtext(&parse(ast_json)?))
}

/// Configuration digest of a wish payload (results record it; §4.3).
#[wasm_bindgen]
pub fn wish_config_digest(payload_json: &str) -> Result<String, JsError> {
    let p = parse(payload_json)?;
    Ok(aiworkspace_core::wish::config_digest(p.as_object().ok_or_else(|| JsError::new("payload must be an object"))?))
}

/// Whether a wish payload must be analysed before it can execute (§4.1).
/// The main state and next action of a wish (PRD §5.8, 许愿格交互升级 §2.6): `freshness_json` is its freshness, `runs_json`
/// what the page knows of its runs (`{ active?: { stage, state }, last_failed?: { stage, error } }`).
#[wasm_bindgen]
pub fn wish_main_status(freshness_json: &str, runs_json: &str) -> Result<String, JsError> {
    let f: serde_json::Value = serde_json::from_str(freshness_json).map_err(|e| JsError::new(&e.to_string()))?;
    let r: serde_json::Value = serde_json::from_str(runs_json).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(aiworkspace_core::freshness::main_status(&f, &r).to_string())
}

#[wasm_bindgen]
pub fn wish_needs_analysis(payload_json: &str) -> Result<bool, JsError> {
    let p = parse(payload_json)?;
    Ok(aiworkspace_core::wish::needs_analysis(p.as_object().ok_or_else(|| JsError::new("payload must be an object"))?))
}

/// The reader's zones: a time without a zone of its own is the wall clock of the zone the query names, the browser's
/// own without one.
struct ViewerZones(Option<String>);

impl aiworkspace_core::reldate::Zones for ViewerZones {
    fn instant_ms(&self, tz: Option<&str>, day: i64, minute: i64) -> i64 {
        JsZones.instant_ms(tz.or(self.0.as_deref()), day, minute)
    }
}

/// The functions a replica registers on its SQLite, `[[name, arguments]]`; each is [`sql_call`]. The collation is
/// `aiws_dec` ([`sql_collate_dec`]).
#[wasm_bindgen]
pub fn sql_functions() -> String {
    json!(aiworkspace_core::sqlfn::FUNCTIONS).to_string()
}

/// One of the `aiws_*` SQL functions — the service's implementation (`aiworkspace_core::sqlfn`). Arguments and
/// result: `null`, a `bigint` (INTEGER), a `number` (REAL), a `string` (TEXT).
#[wasm_bindgen]
pub fn sql_call(name: &str, args: Vec<JsValue>) -> JsValue {
    use aiworkspace_core::sqlfn::SqlValue;
    let args: Vec<SqlValue> = args
        .into_iter()
        .map(|v| {
            if let Some(text) = v.as_string() {
                SqlValue::Text(text)
            } else if v.is_bigint() {
                i64::try_from(v).map(SqlValue::Integer).unwrap_or(SqlValue::Null)
            } else {
                v.as_f64().map(SqlValue::Real).unwrap_or(SqlValue::Null)
            }
        })
        .collect();
    match aiworkspace_core::sqlfn::call(name, &args, &|viewer| Box::new(ViewerZones(viewer.map(str::to_string)))) {
        SqlValue::Null => JsValue::NULL,
        SqlValue::Integer(i) => JsValue::from(i),
        SqlValue::Real(r) => JsValue::from_f64(r),
        SqlValue::Text(t) => JsValue::from_str(&t),
    }
}

/// The collation `aiws_dec`: decimal texts by value.
#[wasm_bindgen]
pub fn sql_collate_dec(a: &str, b: &str) -> i32 {
    aiworkspace_core::value::cmp_decimal(a, b) as i32
}

/// The rules of one connection of a replica's SQLite (`aiworkspace_core::sqlauth`, the service's own): the host
/// installs [`authorize`](SqlSession::authorize) as the connection's authorizer and lets the session run statements.
#[wasm_bindgen]
pub struct SqlSession {
    state: std::cell::RefCell<aiworkspace_core::sqlauth::AuthState>,
    exec: js_sys::Function,
    check: js_sys::Function,
    nonce: String,
    made: std::cell::Cell<u32>,
}

fn js_message(e: &JsValue) -> String {
    js_sys::Reflect::get(e, &JsValue::from_str("message")).ok().and_then(|m| m.as_string()).or_else(|| e.as_string()).unwrap_or_else(|| "SQLite error".to_string())
}

#[wasm_bindgen]
impl SqlSession {
    /// `stored_json`: the names of the tables and views the database really has; `nonce`: an unguessable text;
    /// `exec(sql)` runs statements that return nothing; `check(sql)` prepares one statement and returns `[columns,
    /// readonly, parameters]` or throws what SQLite said.
    #[wasm_bindgen(constructor)]
    pub fn new(stored_json: &str, nonce: &str, exec: js_sys::Function, check: js_sys::Function) -> Result<SqlSession, JsError> {
        let stored = parse(stored_json)?.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect();
        let state = aiworkspace_core::sqlauth::AuthState { stored, layer: aiworkspace_core::sqlview::Stored::REPLICA, ..Default::default() };
        Ok(SqlSession { state: std::cell::RefCell::new(state), exec, check, nonce: nonce.to_string(), made: std::cell::Cell::new(0) })
    }

    /// SQLite's authorizer callback: its action code and four texts → may the statement do it?
    pub fn authorize(&self, code: i32, a: Option<String>, b: Option<String>, database: Option<String>, accessor: Option<String>) -> bool {
        use aiworkspace_core::sqlauth::Action;
        let action = match code {
            21 => Action::Select,
            20 => Action::Read { table: a.as_deref().unwrap_or(""), column: b.as_deref().unwrap_or("") },
            31 => Action::Function(b.as_deref().unwrap_or("")),
            33 => Action::Recursive,
            _ => Action::Other,
        };
        let mut state = self.state.borrow_mut();
        let ok = aiworkspace_core::sqlauth::authorize(&mut state, action, database.as_deref(), accessor.as_deref());
        if !ok && state.denied.is_none() {
            state.denied = Some(format!("{action:?}"));
        }
        ok
    }

    /// Turn the rules on while the caller's statement runs.
    pub fn enforce(&self, on: bool) {
        self.state.borrow_mut().enforcing = on;
    }

    fn next_nonce(&self) -> String {
        self.made.set(self.made.get() + 1);
        format!("aiws_{}_{}", self.nonce, self.made.get())
    }
}

impl aiworkspace_core::sqlauth::SqlHost for SqlSession {
    fn exec(&self, sql: &str) -> aiworkspace_core::WsResult<()> {
        self.exec.call1(&JsValue::NULL, &JsValue::from_str(sql)).map(|_| ()).map_err(|e| WsError::io(js_message(&e)))
    }
    fn check(&self, sql: &str) -> Result<aiworkspace_core::sqlauth::Prepared, aiworkspace_core::sqlauth::Refused> {
        use aiworkspace_core::sqlauth::{Prepared, Refused};
        let out = self.check.call1(&JsValue::NULL, &JsValue::from_str(sql)).map_err(|e| {
            let message = js_message(&e);
            Refused { detail: message.clone(), message }
        })?;
        let out = js_sys::Array::from(&out);
        Ok(Prepared {
            columns: js_sys::Array::from(&out.get(0)).iter().filter_map(|c| c.as_string()).collect(),
            readonly: out.get(1).as_bool().unwrap_or(false),
            parameters: out.get(2).as_f64().unwrap_or(0.0) as usize,
        })
    }
    fn auth(&self, f: &mut dyn FnMut(&mut aiworkspace_core::sqlauth::AuthState)) {
        f(&mut self.state.borrow_mut())
    }
}

/// The offline replica: confirmed layer + pending submissions (design §6.3).
#[wasm_bindgen]
pub struct Replica {
    inner: CoreReplica,
}

#[wasm_bindgen]
impl Replica {
    /// `tables_json`: `{ entities, tree_edges, table_fields, table_records, richtext_states, refs, assets }`
    /// as rows of the replica database (BLOBs as base64).
    #[wasm_bindgen(constructor)]
    pub fn new(principal: &str, workspace_id: &str, epoch: &str, tables_json: &str, confirmed_seq: f64, peer: f64) -> Result<Replica, JsError> {
        let confirmed = load_rows(&parse(tables_json)?).map_err(fail)?;
        Ok(Replica { inner: CoreReplica::new(principal, workspace_id, epoch, confirmed, confirmed_seq as u64, peer as u64) })
    }

    #[wasm_bindgen(getter)]
    pub fn confirmed_seq(&self) -> f64 {
        self.inner.confirmed_seq as f64
    }

    /// Restore persisted pending submissions: `[{ idempotency_key, request, state, result? }]`.
    pub fn restore_pending(&mut self, rows_json: &str) -> Result<(), JsError> {
        let rows = parse(rows_json)?;
        self.inner.restore_pending(rows.as_array().map(Vec::as_slice).unwrap_or(&[]));
        Ok(())
    }

    /// Plan a local Commit on the working view. Returns `{ status: "saved_locally", ... }`
    /// or the same conflict/rejected result the backend would give.
    pub fn submit_local(&mut self, request_json: &str) -> Result<String, JsError> {
        Ok(self.inner.submit_local(&parse(request_json)?).to_string())
    }

    /// Apply change-stream events to the confirmed layer and rebase.
    pub fn apply_remote(&mut self, events_json: &str) -> Result<String, JsError> {
        let events = parse(events_json)?;
        self.inner.apply_remote(events.as_array().map(Vec::as_slice).unwrap_or(&[])).map(|v| v.to_string()).map_err(fail)
    }

    /// The next queued request ready to send, or `null`.
    pub fn next_to_send(&self) -> Result<String, JsError> {
        self.inner.next_to_send().map(|v| v.unwrap_or(Value::Null).to_string()).map_err(fail)
    }

    pub fn mark(&mut self, key: &str, state: &str, result_json: Option<String>) -> Result<(), JsError> {
        let result = match result_json {
            Some(t) => Some(parse(&t)?),
            None => None,
        };
        self.inner.mark(key, state, result).map_err(fail)
    }

    pub fn discard(&mut self, key: &str) -> bool {
        self.inner.discard(key).is_some()
    }

    /// An asset the service staged after the replica was made (an upload from this window): local plans know it.
    pub fn note_asset(&mut self, object_id: &str, media_type: &str, size: f64) {
        self.inner.note_asset(aiworkspace_core::model::AssetInfo { object_id: object_id.to_string(), media_type: media_type.to_string(), size: size as u64 })
    }

    /// The history was replaced: live submissions become conflicts to resend (D07).
    pub fn epoch_mismatch(&mut self, detail: &str) {
        self.inner.epoch_mismatch(detail)
    }

    pub fn pending(&self) -> String {
        self.inner.pending_json().to_string()
    }

    /// Rows of the confirmed layer, to persist after it advanced.
    pub fn confirmed_rows(&self) -> Result<String, JsError> {
        dump_rows(&self.inner.confirmed).map(|v| v.to_string()).map_err(fail)
    }

    /// Rows of the confirmed layer changed by `apply_remote` since the last call (upserts by
    /// primary key, plus `refs_deleted`): what the replica database writes in the same
    /// transaction as the new `confirmed_seq` and the pending rows.
    pub fn take_confirmed_delta(&mut self) -> Result<String, JsError> {
        self.inner.take_confirmed_delta().map(|v| v.to_string()).map_err(fail)
    }

    /// Rich text updates of still-undecided pending submissions for one entity, in order
    /// (base64): confirmed snapshot + these = the working document.
    pub fn pending_richtext_updates(&self, entity_id: &str) -> String {
        let mut out = Vec::new();
        for p in &self.inner.pending {
            if p.provisional_seq.is_none() {
                continue;
            }
            for op in p.request.get("operations").and_then(Value::as_array).into_iter().flatten() {
                if op["op"] == "richtext.apply_update" && op["entity_id"] == entity_id {
                    if let Some(u) = op["update"].as_str() {
                        out.push(json!({ "idempotency_key": p.key, "update": u }));
                    }
                }
            }
        }
        json!(out).to_string()
    }

    // ---- reads on the working view (same shapes as the backend's doc.* results) ----

    pub fn outline(&self) -> Result<String, JsError> {
        let access = Access::full(&self.inner.principal);
        let out = read::outline(&self.inner.working, &access).map_err(fail)?;
        Ok(json!({ "ok": true, "epoch": self.inner.epoch, "head_seq": self.inner.confirmed_seq, "entities": out }).to_string())
    }

    /// `doc.freshness` on the working view: `{ entity_ids }` → `{ items }` (same shape as the backend).
    pub fn freshness(&self, params_json: &str) -> Result<String, JsError> {
        let p = parse(params_json)?;
        let ids: Vec<String> = p.get("entity_ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let access = Access::full(&self.inner.principal);
        let items = aiworkspace_core::freshness::freshness_many(&self.inner.working, &access, &ids).map_err(fail)?;
        Ok(json!({ "ok": true, "head_seq": self.inner.confirmed_seq, "items": items }).to_string())
    }

    /// `doc.relations` on the working view.
    pub fn relations(&self, entity_id: &str) -> Result<String, JsError> {
        let access = Access::full(&self.inner.principal);
        let mut v = aiworkspace_core::freshness::relations(&self.inner.working, &access, entity_id).map_err(fail)?;
        v["ok"] = json!(true);
        v["head_seq"] = json!(self.inner.confirmed_seq);
        Ok(v.to_string())
    }

    pub fn read(&self, entity_id: &str, selector_json: Option<String>) -> Result<String, JsError> {
        let selector = match selector_json {
            Some(t) => Some(parse(&t)?),
            None => None,
        };
        let access = Access::full(&self.inner.principal);
        read::read(&self.inner.working, &access, entity_id, selector.as_ref()).map(|v| v.to_string()).map_err(fail)
    }

    /// `doc.list_annotations` on the working view: `{ target_ids?, parent_id? }`.
    pub fn list_annotations(&self, params_json: &str) -> Result<String, JsError> {
        let p = parse(params_json)?;
        let targets: Vec<String> = p.get("target_ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let access = Access::full(&self.inner.principal);
        let annotations = read::list_annotations(&self.inner.working, &access, &targets, p.get("parent_id").and_then(Value::as_str)).map_err(fail)?;
        Ok(json!({ "ok": true, "annotations": annotations, "head_seq": self.inner.confirmed_seq }).to_string())
    }

    // ---- table queries: SQL on the replica's own SQLite (Table 内核与扩展 TODO P0.5) ----

    /// The records the pending submissions wrote, as rows of `table_records` (JSON array): the replica keeps them in
    /// `temp.aiws_overlay`, and every logical table reads the confirmed rows under them.
    pub fn overlay(&self) -> String {
        Value::Array(self.inner.overlay_rows()).to_string()
    }

    /// Every record of the working view, as rows of `table_records` (JSON array): for a replica without a database
    /// of its own (a print, a replay), which loads them into an in-memory SQLite to query its tables.
    pub fn record_rows(&self) -> String {
        Value::Array(self.inner.record_rows()).to_string()
    }

    /// Admit `doc.query { sql, params?, tables?, max_rows?, tz? }` on the session's connection: the logical tables
    /// the statement names are created there from the working view, the statement is prepared under the rules.
    /// → `{ max_rows, args, columns }`; the caller runs the statement with the rules on, then asks [`sql_reads`].
    pub fn sql_prepare(&self, session: &SqlSession, params_json: &str) -> Result<String, JsError> {
        let p = parse(params_json)?;
        let access = Access::full(&self.inner.principal);
        let tz = p.get("tz").and_then(Value::as_str).map(str::to_string);
        let q = aiworkspace_core::sqlauth::prepare(session, &self.inner.working, &access, &p, tz.as_deref(), None, None, &|| session.next_nonce()).map_err(fail)?;
        Ok(json!({ "max_rows": q.max_rows, "args": q.args, "columns": q.columns }).to_string())
    }

    /// What the statement read and what its tables' view parts could not do: `{ read, diagnostics }`.
    pub fn sql_reads(&self, session: &SqlSession) -> String {
        let access = Access::full(&self.inner.principal);
        let (read, diagnostics) = aiworkspace_core::sqlauth::reads(session, &self.inner.working, &access);
        json!({ "read": read, "diagnostics": diagnostics }).to_string()
    }

    /// The filter of a view with its parameters bound (`$param`, `$viewer`, `when`), as `doc.read` with a table
    /// selector binds it: `at` is the table Block (or the canvas) the parameters are read at. → `{ filter, params }`.
    pub fn bind_filter(&self, source_id: &str, at: &str, filter_json: &str, params_json: Option<String>) -> Result<String, JsError> {
        use aiworkspace_core::model::ReadCtx;
        let access = Access::full(&self.inner.principal);
        let m = &self.inner.working;
        m.entity(source_id).map_err(fail)?.filter(|e| e.alive()).ok_or_else(|| fail(WsError::not_found("table not found")))?;
        let live = aiworkspace_core::filter::live_fields(m, source_id).map_err(fail)?.into_iter().map(|f| (f.field_id, f.def)).collect();
        let mut filter = Some(parse(filter_json)?).filter(|f| !f.is_null());
        let overrides = match params_json {
            Some(t) => Some(parse(&t)?),
            None => None,
        };
        let applied = aiworkspace_core::params::bind(m, &access, at, &live, &mut filter, overrides.as_ref(), false).map_err(fail)?;
        Ok(json!({ "filter": filter, "params": applied.values }).to_string())
    }

    /// Full-history snapshot of a rich text in the *confirmed* layer (the editor's confirmed document).
    pub fn collab_snapshot(&self, entity_id: &str) -> Result<Vec<u8>, JsError> {
        let st = self.inner.confirmed.richtexts.get(entity_id).ok_or_else(|| fail(WsError::not_found("not a rich text")))?;
        richtext::export_snapshot(&st.doc).map_err(fail)
    }

    pub fn lineage_id(&self, entity_id: &str) -> Option<String> {
        self.inner.confirmed.richtexts.get(entity_id).map(|s| s.meta.lineage_id.clone())
    }
}
