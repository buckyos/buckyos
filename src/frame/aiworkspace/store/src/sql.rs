//! `doc.query { sql }` (核心 API 调整 R3, R12, §3.4; design draft §7): one read-only SELECT run by SQLite itself on
//! the document database, over the logical tables of the local tables the caller may read. Nothing is translated:
//! the only layer is the temporary view of each table (`sqlview::logical`), created on the query's
//! connection the first time the query names it (`"/data/销售"`, `"~<entity_id>"`, an entity id, or an alias of
//! `tables`). An authorizer admits SELECT, reads through those views, functions and recursive CTEs (`WITH RECURSIVE`:
//! the descendants of a record of a tree table, 树形表格 TODO H7); everything else — the kernel tables, writes, ATTACH,
//! PRAGMA — is refused. A progress handler bounds the time; rows and bytes are bounded too (a recursion that never
//! ends runs into the time limit). The live Workspace runs it on a fresh read-only connection, a wish stage on its
//! snapshot's. `tz` (an IANA name) is the caller's zone: relative times without an offset on a table whose base date
//! names none are that zone's wall clock (UTC without `tz`).
//!
//! A table with a view part (Table 内核与扩展 TODO P0.1) brings SQL of its own. It reads the stored rows through
//! private views the engine makes — the table's own body, the body of each table it binds — and every fragment of it
//! is prepared with only those readable before it becomes part of the table's view: what it cannot name it cannot
//! read, whoever queries.

use crate::docdb::db_err;
use aiworkspace_core::access::Access;
use aiworkspace_core::model::*;
use aiworkspace_core::sqlauth::{Action, AuthState, Prepared, Refused, SqlHost};
pub use aiworkspace_core::sqlauth::{GivenView, Names, MAX_MILLIS, MAX_RESULT_BYTES, MAX_SQL_BYTES, MAX_TABLES, ROWS_DEFAULT, ROWS_MAX};
use aiworkspace_core::{Code, WsError, WsResult};
use rusqlite::functions::FunctionFlags;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Statement};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Register the functions and the collation the logical tables and the compiled views use.
pub fn register_functions(conn: &Connection) -> rusqlite::Result<()> {
    let det = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    let text_of = |v: ValueRef<'_>| -> Option<String> {
        match v {
            ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
            ValueRef::Integer(i) => Some(i.to_string()),
            ValueRef::Real(r) => Some(r.to_string()),
            _ => None,
        }
    };
    let map_aux = |ctx: &rusqlite::functions::Context<'_>, arg: i32| -> rusqlite::Result<Arc<Map<String, Value>>> {
        ctx.get_or_create_aux(arg, |v| -> Result<Map<String, Value>, Box<dyn std::error::Error + Send + Sync>> {
            Ok(match v {
                ValueRef::Text(t) => serde_json::from_slice::<Value>(t).ok().and_then(|x| x.as_object().cloned()).unwrap_or_default(),
                _ => Map::new(),
            })
        })
    };
    conn.create_scalar_function("aiws_label", 2, det, move |ctx| {
        let Some(key) = text_of(ctx.get_raw(0)) else { return Ok(None) };
        let map = map_aux(ctx, 1)?;
        Ok(Some(map.get(&key).and_then(Value::as_str).map(str::to_string).unwrap_or(key)))
    })?;
    conn.create_scalar_function("aiws_labels", 2, det, move |ctx| {
        let Some(text) = text_of(ctx.get_raw(0)) else { return Ok(None) };
        let map = map_aux(ctx, 1)?;
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) else { return Ok(None) };
        let labels: Vec<Value> = items
            .iter()
            .map(|x| match x.as_str() {
                Some(id) => json!(map.get(id).and_then(Value::as_str).unwrap_or(id)),
                None => x.clone(),
            })
            .collect();
        Ok(Some(Value::Array(labels).to_string()))
    })?;
    conn.create_scalar_function("aiws_pick", 2, det, move |ctx| {
        let keys = ctx.get_or_create_aux(1, |v| -> Result<BTreeSet<String>, Box<dyn std::error::Error + Send + Sync>> {
            Ok(match v {
                ValueRef::Text(t) => serde_json::from_slice::<Vec<String>>(t).unwrap_or_default().into_iter().collect(),
                _ => BTreeSet::new(),
            })
        })?;
        let Some(text) = text_of(ctx.get_raw(0)) else { return Ok(Some("{}".to_string())) };
        let obj = serde_json::from_str::<Value>(&text).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let kept: Map<String, Value> = obj.into_iter().filter(|(k, _)| keys.contains(k)).collect();
        Ok(Some(Value::Object(kept).to_string()))
    })?;
    conn.create_scalar_function("aiws_dec_cmp", 2, det, move |ctx| {
        match (text_of(ctx.get_raw(0)), text_of(ctx.get_raw(1))) {
            (Some(a), Some(b)) => Ok(Some(match aiworkspace_core::value::cmp_decimal(&a, &b) {
                std::cmp::Ordering::Less => -1i64,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })),
            _ => Ok(None),
        }
    })?;
    conn.create_collation("aiws_dec", |a, b| aiworkspace_core::value::cmp_decimal(a, b))?;
    // what a view part's SQL gave, as the stored value of a field (Table 内核与扩展 TODO P0.1)
    let sql_value = |v: ValueRef<'_>| -> aiworkspace_core::sqlfn::SqlValue {
        use aiworkspace_core::sqlfn::SqlValue;
        match v {
            ValueRef::Integer(i) => SqlValue::Integer(i),
            ValueRef::Real(r) => SqlValue::Real(r),
            ValueRef::Text(t) => SqlValue::Text(String::from_utf8_lossy(t).into_owned()),
            _ => SqlValue::Null,
        }
    };
    let sql_result = |v: aiworkspace_core::sqlfn::SqlValue| -> rusqlite::types::Value {
        use aiworkspace_core::sqlfn::SqlValue;
        match v {
            SqlValue::Null => rusqlite::types::Value::Null,
            SqlValue::Integer(i) => rusqlite::types::Value::Integer(i),
            SqlValue::Real(r) => rusqlite::types::Value::Real(r),
            SqlValue::Text(t) => rusqlite::types::Value::Text(t),
        }
    };
    conn.create_scalar_function("aiws_cast", 3, det, move |ctx| {
        let scale = match ctx.get_raw(2) {
            ValueRef::Integer(i) => Some(i),
            _ => None,
        };
        Ok(sql_result(aiworkspace_core::sqlfn::cast(&sql_value(ctx.get_raw(0)), text_of(ctx.get_raw(1)).as_deref().unwrap_or(""), scale)))
    })?;
    conn.create_scalar_function("aiws_key", 1, det, move |ctx| Ok(aiworkspace_core::sqlfn::key(&sql_value(ctx.get_raw(0)))))?;
    // the records of a tree table in tree order (树形表格 TODO H3), for the compiled tree views
    conn.create_scalar_function("aiws_tree", 1, det, move |ctx| Ok(text_of(ctx.get_raw(0)).and_then(|rows| aiworkspace_core::sqlfn::tree(&rows))))?;
    // relative dates and times (待办与日历 TODO R3, R5), the core's own algorithm:
    // aiws_rel(value, 'date' | 'time', base_day, tz, viewer_tz) — what the value computes to, NULL while it cannot be
    conn.create_scalar_function("aiws_rel", 5, det, move |ctx| {
        use aiworkspace_core::reldate::{resolve_text, Base, RelCtx};
        let Some(value) = text_of(ctx.get_raw(0)) else { return Ok(None) };
        let ty = if text_of(ctx.get_raw(1)).as_deref() == Some("time") { aiworkspace_core::value::FieldType::Datetime } else { aiworkspace_core::value::FieldType::Date };
        let day = match ctx.get_raw(2) {
            ValueRef::Integer(i) => Some(i),
            _ => None,
        };
        let base = Base { day, tz: text_of(ctx.get_raw(3)) };
        let zones = crate::zones::TzZones::of(text_of(ctx.get_raw(4)).as_deref());
        Ok(resolve_text(ty, &value, &RelCtx { base: &base, zones: &zones }))
    })?;
    // aiws_rel_key(value) — the place of a relative form among relative forms; NULL for anything else
    conn.create_scalar_function("aiws_rel_key", 1, det, move |ctx| Ok(text_of(ctx.get_raw(0)).and_then(|v| aiworkspace_core::reldate::rel_key(&v))))?;
    // aiws_rel_cmp(a, b) — -1 / 0 / 1 of two relative forms of one kind; NULL otherwise
    conn.create_scalar_function("aiws_rel_cmp", 2, det, move |ctx| {
        Ok(match (text_of(ctx.get_raw(0)), text_of(ctx.get_raw(1))) {
            (Some(a), Some(b)) => aiworkspace_core::reldate::rel_cmp(&a, &b).map(|o| o as i64),
            _ => None,
        })
    })?;
    Ok(())
}

/// Added to the time-limit error of a query that read more than one logical table (aiws-core-api-design.md §7.3).
const JOIN_HINT: &str = "; to join large tables, put the smaller side in WITH x AS MATERIALIZED (SELECT …) so it can be indexed";

/// Every table and view of the connection's schemas, and the schema tables themselves.
fn stored_tables(conn: &Connection) -> WsResult<BTreeSet<String>> {
    let mut out: BTreeSet<String> = ["sqlite_master", "sqlite_schema", "sqlite_temp_master", "sqlite_temp_schema"].iter().map(|s| s.to_string()).collect();
    let schemas: Vec<String> = conn.prepare("SELECT name FROM pragma_database_list").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).map_err(db_err)?;
    for schema in schemas {
        let names: Vec<String> = conn
            .prepare(&format!("SELECT name FROM {}.sqlite_master WHERE type IN ('table', 'view')", aiworkspace_core::sqlview::ident(&schema)))
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(db_err)?;
        out.extend(names.into_iter().map(|n| n.to_ascii_lowercase()));
    }
    Ok(out)
}

fn authorize(state: &Mutex<AuthState>, a: AuthContext<'_>) -> Authorization {
    let mut s = state.lock().unwrap();
    let action = match a.action {
        AuthAction::Select => Action::Select,
        AuthAction::Read { table_name, column_name } => Action::Read { table: table_name, column: column_name },
        AuthAction::Function { function_name } => Action::Function(function_name),
        AuthAction::Recursive => Action::Recursive,
        _ => Action::Other,
    };
    if aiworkspace_core::sqlauth::authorize(&mut s, action, a.database_name, a.accessor) {
        Authorization::Allow
    } else {
        if s.denied.is_none() {
            s.denied = Some(format!("{:?}", a.action));
        }
        Authorization::Deny
    }
}

/// The connection as the core creates logical tables on it.
struct Host<'a> {
    conn: &'a Connection,
    state: &'a Mutex<AuthState>,
    /// The last statement [`check`](SqlHost::check) prepared: the one admitted is run as it is, not compiled again.
    checked: RefCell<Option<(String, Statement<'a>)>>,
}

impl<'a> Host<'a> {
    fn new(conn: &'a Connection, state: &'a Mutex<AuthState>) -> Self {
        Host { conn, state, checked: RefCell::new(None) }
    }
}

impl SqlHost for Host<'_> {
    fn exec(&self, sql: &str) -> WsResult<()> {
        self.conn.execute_batch(sql).map_err(db_err)
    }
    fn check(&self, sql: &str) -> Result<Prepared, Refused> {
        let st = self.conn.prepare(sql).map_err(|e| Refused { message: sqlite_message(&e), detail: e.to_string() })?;
        let prepared = Prepared { columns: st.column_names().iter().map(|c| c.to_string()).collect(), readonly: st.readonly(), parameters: st.parameter_count() };
        self.checked.replace(Some((sql.to_string(), st)));
        Ok(prepared)
    }
    fn auth(&self, f: &mut dyn FnMut(&mut AuthState)) {
        f(&mut self.state.lock().unwrap())
    }
}

fn json_of(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(r) => serde_json::Number::from_f64(r).map(Value::Number).unwrap_or(Value::Null),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        ValueRef::Blob(b) => json!({ "blob_bytes": b.len() }),
    }
}

fn sql_param(v: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as V;
    match v {
        Value::Null => V::Null,
        Value::Bool(b) => V::Integer(*b as i64),
        Value::Number(n) => match n.as_i64() {
            Some(i) => V::Integer(i),
            None => V::Real(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => V::Text(s.clone()),
        other => V::Text(other.to_string()),
    }
}

/// What SQLite said of a statement it would not prepare, without the statement.
fn sqlite_message(e: &rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqlInputError { msg, .. } => msg.clone(),
        rusqlite::Error::SqliteFailure(_, Some(msg)) => msg.clone(),
        other => other.to_string(),
    }
}

/// Create the logical table `name` of `table` on the connection: `SELECT <projection> FROM <the table> AS b<condition>`.
#[allow(clippy::too_many_arguments)]
fn create_view(conn: &Connection, state: &Mutex<AuthState>, ctx: &dyn ReadCtx, access: &Access, name: &str, table: &EntityRow, tz: Option<&str>, projection: &str, condition: &str) -> WsResult<()> {
    aiworkspace_core::sqlauth::create_view(&Host::new(conn, state), ctx, access, name, table, tz, projection, condition, &crate::workspace::random_id("aiws_"))
}

fn drop_views(conn: &Connection) -> WsResult<()> {
    let names: Vec<String> = {
        let mut st = conn.prepare("SELECT name FROM temp.sqlite_master WHERE type = 'view'").map_err(db_err)?;
        let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(db_err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_err)?
    };
    for n in names {
        conn.execute_batch(&format!("DROP VIEW temp.{}", aiworkspace_core::sqlview::ident(&n))).map_err(db_err)?;
    }
    Ok(())
}

/// Run `params.sql` on `conn` (inside a read transaction the caller opened). `head_seq` is the version the connection
/// sees.
pub fn execute(conn: &Connection, ctx: &dyn ReadCtx, access: &Access, params: &Value, head_seq: u64, names: Names) -> WsResult<Value> {
    run(conn, ctx, access, params, head_seq, names, None)
}

/// Run `params.sql` over exactly the logical tables in `views` (a macro's declared inputs, AI Native 第一期 §2.3); any
/// other table name is unknown.
pub fn execute_views(conn: &Connection, ctx: &dyn ReadCtx, access: &Access, params: &Value, head_seq: u64, views: Vec<GivenView>) -> WsResult<Value> {
    run(conn, ctx, access, params, head_seq, None, Some(views))
}

fn run(conn: &Connection, ctx: &dyn ReadCtx, access: &Access, params: &Value, head_seq: u64, names: Names, prepared: Option<Vec<GivenView>>) -> WsResult<Value> {
    let tz = match params.get("tz") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| WsError::invalid_op("tz must be an IANA time zone name")).and_then(|s| crate::zones::parse_tz(s).map(|_| s))?),
    };
    register_functions(conn).map_err(db_err)?;
    drop_views(conn)?;
    // a double-quoted name is a column or an error, never a string: a renamed or undeclared field must not read as text
    conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DML, false).map_err(db_err)?;
    let state = Arc::new(Mutex::new(AuthState { stored: stored_tables(conn)?, ..Default::default() }));
    let deadline = Instant::now() + Duration::from_millis(MAX_MILLIS);
    let timed_out = Arc::new(Mutex::new(false));
    {
        let st = state.clone();
        conn.authorizer(Some(move |a: AuthContext<'_>| authorize(&st, a)));
        let flag = timed_out.clone();
        conn.progress_handler(
            1000,
            Some(move || {
                let over = Instant::now() > deadline;
                if over {
                    *flag.lock().unwrap() = true;
                }
                over
            }),
        );
    }
    let result = (|| -> WsResult<Value> {
        let host = Host::new(conn, &state);
        let q = aiworkspace_core::sqlauth::prepare(&host, ctx, access, params, tz, names, prepared, &|| crate::workspace::random_id("aiws_"))?;
        let args: Vec<rusqlite::types::Value> = q.args.iter().map(sql_param).collect();
        let n = q.columns.len();
        let enforce = |on: bool| state.lock().unwrap().enforcing = on;
        enforce(true);
        let stepped = (|| -> WsResult<(Vec<Value>, bool)> {
            let failed = |e: rusqlite::Error| WsError::sub(Code::InvalidOperation, "SQL_ERROR", e.to_string());
            let sql = params["sql"].as_str().unwrap_or_default();
            let mut stmt = match host.checked.take() {
                Some((checked, stmt)) if checked == sql => stmt,
                _ => conn.prepare(sql).map_err(failed)?,
            };
            let mut rows = stmt.query(rusqlite::params_from_iter(args.iter())).map_err(failed)?;
            let mut out: Vec<Value> = Vec::new();
            let mut bytes = 0usize;
            let mut truncated = false;
            loop {
                let row = match rows.next() {
                    Ok(Some(r)) => r,
                    Ok(None) => break,
                    Err(e) => {
                        if *timed_out.lock().unwrap() {
                            // a join on a logical table's column compares JSON values row by row; a materialized side can be indexed
                            let hint = if state.lock().unwrap().read.len() > 1 { JOIN_HINT } else { "" };
                            return Err(WsError::limit(format!("the query ran longer than {MAX_MILLIS} ms{hint}")).with_data(json!({ "limit": "time", "max_ms": MAX_MILLIS })));
                        }
                        return Err(failed(e));
                    }
                };
                if out.len() == q.max_rows {
                    truncated = true;
                    break;
                }
                let mut cells = Vec::with_capacity(n);
                for i in 0..n {
                    let v = json_of(row.get_ref(i).map_err(db_err)?);
                    bytes += match &v {
                        Value::String(s) => s.len() + 2,
                        _ => 8,
                    };
                    cells.push(v);
                }
                if bytes > MAX_RESULT_BYTES {
                    return Err(WsError::limit(format!("the result is larger than {} bytes", MAX_RESULT_BYTES)).with_data(json!({ "limit": "bytes", "max_bytes": MAX_RESULT_BYTES })));
                }
                out.push(Value::Array(cells));
            }
            Ok((out, truncated))
        })();
        enforce(false);
        let (out, truncated) = stepped?;
        let (read, diagnostics) = aiworkspace_core::sqlauth::reads(&host, ctx, access);
        let mut result = json!({ "columns": q.columns, "rows": out, "truncated": truncated, "read": read, "head_seq": head_seq });
        if !diagnostics.is_empty() {
            result["diagnostics"] = Value::Array(diagnostics);
        }
        Ok(result)
    })();
    conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    conn.progress_handler(0, None::<fn() -> bool>);
    let _ = conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DML, true);
    let _ = drop_views(conn);
    result
}

/// A page of the native records a view selects ([`view_page`]).
pub struct ViewRows {
    pub records: Vec<Value>,
    /// The rows the view selects (of a tree: the matches, not the ancestors shown with them).
    pub total: u64,
    /// `[{ key, count }]` per value of the view's group field, in key order.
    pub groups: Option<Vec<Value>>,
    /// The rows are a tree's: each has `tree`.
    pub as_tree: bool,
    pub diagnostics: Vec<Value>,
}

/// The native records (`doc.read`'s record form) a saved view or an ad hoc view of `table` selects, in its order,
/// through the compiled view SQL on `conn` (trusted, internal: a wish stage's inputs and table reads). Returns the
/// page from `offset` (all rows without `limit`), the row count and the compiler's diagnostics. A view that shows the
/// table as its tree (`ViewDef::as_tree`) gives the rows in tree order, each with `tree: { depth, has_children,
/// context? }`: the matches and the ancestors of each (the count is of the matches).
pub fn view_records(conn: &Connection, ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, view: &aiworkspace_core::sqlview::ViewDef, limit: Option<usize>, offset: usize) -> WsResult<(Vec<Value>, u64, Vec<Value>)> {
    let page = view_page(conn, ctx, access, table, view, limit, offset, None)?;
    Ok((page.records, page.total, page.diagnostics))
}

/// [`view_records`] for a reader in the zone `tz` (an IANA name), with the counts of the view's groups.
#[allow(clippy::too_many_arguments)]
pub fn view_page(conn: &Connection, ctx: &dyn ReadCtx, access: &Access, table: &EntityRow, view: &aiworkspace_core::sqlview::ViewDef, limit: Option<usize>, offset: usize, tz: Option<&str>) -> WsResult<ViewRows> {
    use aiworkspace_core::sqlview::{compile_view, ident, Projection};
    register_functions(conn).map_err(db_err)?;
    drop_views(conn)?;
    let name = "__view_records";
    let state = Arc::new(Mutex::new(AuthState { stored: stored_tables(conn)?, ..Default::default() }));
    {
        let st = state.clone();
        conn.authorizer(Some(move |a: AuthContext<'_>| authorize(&st, a)));
    }
    let result = (|| -> WsResult<ViewRows> {
        create_view(conn, &state, ctx, access, name, table, tz, "*", "")?;
        let fields = aiworkspace_core::sqlview::table_fields(ctx, table)?;
        let view = &view.clone().of_table(ctx, access, table, tz)?;
        let v = compile_view(&ident(name), &fields, view, Projection::Records)?;
        let total: u64 = conn.query_row(&v.count_sql, [], |r| r.get::<_, i64>(0)).map_err(db_err)? as u64;
        let sql = match limit {
            Some(n) => format!("{} LIMIT {n} OFFSET {offset}", v.sql),
            None => format!("{} LIMIT -1 OFFSET {offset}", v.sql),
        };
        let mut st = conn.prepare(&sql).map_err(db_err)?;
        // a tree view's three columns follow the record
        let tree_columns = st.column_count() >= 4;
        let rows: Vec<(String, Option<(i64, bool, bool)>)> = st
            .query_map(rusqlite::params_from_iter(v.params.iter().map(sql_param)), |r| {
                let tree = if tree_columns { Some((r.get::<_, i64>(1)?, r.get::<_, bool>(2)?, r.get::<_, bool>(3)?)) } else { None };
                Ok((r.get::<_, String>(0)?, tree))
            })
            .map_err(db_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db_err)?;
        let records = rows
            .iter()
            .map(|(t, tree)| {
                let mut rec = serde_json::from_str::<Value>(t).map_err(|e| WsError::io(e.to_string()))?;
                if let Some((depth, has_children, context)) = tree {
                    rec["tree"] = json!({ "depth": depth, "has_children": has_children });
                    if *context {
                        rec["tree"]["context"] = json!(true);
                    }
                }
                Ok(rec)
            })
            .collect::<WsResult<Vec<_>>>()?;
        let groups = match &v.group_sql {
            Some(sql) => {
                let mut st = conn.prepare(sql).map_err(db_err)?;
                let list = st
                    .query_map([], |r| {
                        let key = match r.get_ref(0)? {
                            ValueRef::Null => String::new(),
                            ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                            ValueRef::Integer(i) => i.to_string(),
                            ValueRef::Real(x) => x.to_string(),
                            ValueRef::Blob(_) => String::new(),
                        };
                        Ok(json!({ "key": key, "count": r.get::<_, i64>(1)? }))
                    })
                    .map_err(db_err)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(db_err)?;
                Some(list)
            }
            None => None,
        };
        let mut diagnostics = v.diagnostics;
        diagnostics.extend(state.lock().unwrap().diagnostics.iter().cloned());
        Ok(ViewRows { records, total, groups, as_tree: tree_columns, diagnostics })
    })();
    conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    let _ = drop_views(conn);
    result
}
