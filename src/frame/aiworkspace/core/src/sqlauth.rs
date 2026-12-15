//! What a query over the logical tables may read, and how a logical table is put on a connection (aiws-core-api-design
//! §7, Table 内核与扩展 TODO P0.1, P0.5). The service runs these on its document database, a replica on its own SQLite:
//! one set of rules, so the same statement is accepted or refused on both ends.
//!
//! The host installs [`authorize`] as the connection's authorizer and gives [`create_view`] a way to run statements
//! ([`SqlHost`]). SQLite reports a read inside a view under the view's name, and a read inside a CTE under the CTE's
//! name: the private views of a logical table carry an unguessable name (`nonce`), so no CTE of a caller can pass for
//! one.

use crate::access::Access;
use crate::model::{EntityRow, ReadCtx, TYPE_CELL, TYPE_TABLE};
use crate::sqlview::{ident, logical, Stored};
use crate::tableview::is_alias;
use crate::{Code, WsError, WsResult};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_SQL_BYTES: usize = 16 * 1024;
pub const ROWS_DEFAULT: usize = 1000;
pub const ROWS_MAX: usize = 5000;
pub const MAX_RESULT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_MILLIS: u64 = 2000;
/// Logical tables one query may name.
pub const MAX_TABLES: usize = 64;

/// Functions a query may not call (the bundled SQLite has no file functions; these are the rest of the risky ones).
pub const DENIED_FUNCTIONS: &[&str] = &["load_extension", "readfile", "writefile", "edit", "fts3_tokenizer", "sqlite_offset"];

/// The overlay of a replica's pending edits (`temp`): the records they wrote, columns as `table_records`.
pub const OVERLAY_TABLE: &str = "aiws_overlay";

#[derive(Default)]
pub struct AuthState {
    /// The caller's statement is being prepared or run: only then the rules apply (the host's own reads on the same
    /// connection — resolving tables, creating the logical tables — are not the caller's).
    pub enforcing: bool,
    /// Logical tables created on this connection: view name → entity id.
    pub views: BTreeMap<String, String>,
    /// Private views: name → the one view (or alias of a table's view part) that reads it.
    pub sources: BTreeMap<String, String>,
    /// Private views: name → the logical table they are part of.
    pub owner: BTreeMap<String, String>,
    /// The private views the engine made over the stored tables: only these read them.
    pub raw: BTreeSet<String>,
    /// A fragment of a table's view part is being prepared: that table's private views, all it may read.
    pub probing: Option<BTreeSet<String>>,
    /// view name → the tables its rows depend on besides its own.
    pub depends: BTreeMap<String, Vec<String>>,
    /// What the view parts could not do (a derived column left empty, and why).
    pub diagnostics: Vec<Value>,
    /// Views the query read through.
    pub read: BTreeSet<String>,
    /// The first thing refused, as the host describes it.
    pub denied: Option<String>,
    /// The tables and views this connection really has (every schema, lower case): what a name without a schema must
    /// not turn out to be.
    pub stored: BTreeSet<String>,
    /// Where the stored rows are.
    pub layer: Stored,
}

/// What SQLite asks leave for.
#[derive(Debug, Clone, Copy)]
pub enum Action<'a> {
    Select,
    Read { table: &'a str, column: &'a str },
    Function(&'a str),
    Recursive,
    Other,
}

/// May the statement being prepared do `action`? `database`: the schema of the table read; `accessor`: the innermost
/// view (or CTE) the read happens in.
pub fn authorize(s: &mut AuthState, action: Action<'_>, database: Option<&str>, accessor: Option<&str>) -> bool {
    if !s.enforcing {
        return true;
    }
    match action {
        Action::Select => true,
        Action::Read { table, column } => {
            let raw = accessor.is_some_and(|name| s.raw.contains(name));
            // the logical table the read is part of: the accessor, or what reads it
            let part_of = |name: &str| if s.views.contains_key(name) { Some(name.to_string()) } else { s.owner.get(name).cloned() };
            let via = accessor.and_then(part_of).or_else(|| if database == Some("temp") { part_of(table) } else { None });
            // while a fragment is probed, a read through any other logical table of the connection is not its own
            let own = |name: &str| s.probing.as_ref().is_none_or(|allowed| allowed.contains(name));
            let raw = raw && accessor.is_some_and(own);
            let ok = match (database, table) {
                (Some("main"), "table_records") => raw,
                (Some("main"), "commits") => raw && s.layer == Stored::DOCUMENT && matches!(column, "seq" | "principal" | "accepted_at" | "attribution_json"),
                (Some("temp"), OVERLAY_TABLE) => raw && s.layer == Stored::REPLICA,
                // a logical table is read from anywhere in the caller's query (a CTE of it reads as the CTE); a private
                // view by its one reader; a probed fragment reads its table's private views only
                (Some("temp"), t) => match (accessor, &s.probing) {
                    (None, Some(allowed)) => allowed.contains(t),
                    (Some(by), Some(allowed)) => allowed.contains(t) && s.sources.get(t).is_some_and(|name| name == by),
                    (by, None) => s.views.contains_key(t) || by.is_some_and(|by| s.sources.get(t).is_some_and(|name| name == by)),
                },
                // table-valued functions (json_each, json_tree) over values the query already has
                (_, "json_each" | "json_tree") => true,
                // a table named without a schema of which no column is read (`SELECT count(*) FROM x`): a CTE or a
                // named subquery of the query itself — it holds what the query read, and that was authorized where it
                // was read. A table the database really has is not one (a CTE that takes such a name is refused too)
                (None, t) if column.is_empty() => !s.stored.contains(&t.to_ascii_lowercase()),
                _ => false,
            };
            if let Some(v) = via.filter(|_| ok) {
                s.read.insert(v);
            }
            ok
        }
        Action::Function(name) => !DENIED_FUNCTIONS.contains(&name.to_ascii_lowercase().as_str()),
        // WITH RECURSIVE reads what the query may read anyway; the time, row and byte limits bound it
        Action::Recursive => true,
        Action::Other => false,
    }
}

/// A statement SQLite prepared.
pub struct Prepared {
    pub columns: Vec<String>,
    pub readonly: bool,
    pub parameters: usize,
}

/// A statement SQLite would not prepare.
pub struct Refused {
    /// What SQLite said, without the statement.
    pub message: String,
    /// The host's full text of the error.
    pub detail: String,
}

/// The connection the logical tables are created on.
pub trait SqlHost {
    /// Run statements that return nothing (`CREATE TEMP VIEW …`).
    fn exec(&self, sql: &str) -> WsResult<()>;
    /// Prepare one statement without running it.
    fn check(&self, sql: &str) -> Result<Prepared, Refused>;
    /// The rules of the connection, between two statements.
    fn auth(&self, f: &mut dyn FnMut(&mut AuthState));
}

/// Create the logical table `name` of `table` on the connection: `SELECT <projection> FROM <the table> AS b<condition>`.
/// `nonce`: an unguessable name no other view of the connection starts with.
#[allow(clippy::too_many_arguments)]
pub fn create_view(host: &dyn SqlHost, ctx: &dyn ReadCtx, access: &Access, name: &str, table: &EntityRow, tz: Option<&str>, projection: &str, condition: &str, nonce: &str) -> WsResult<()> {
    let mut layer = Stored::DOCUMENT;
    host.auth(&mut |auth| layer = auth.layer);
    let logical = logical(ctx, access, table, tz, layer == Stored::DOCUMENT, layer, nonce)?;
    let private = format!("{nonce}_v");
    for s in &logical.sources {
        host.exec(&format!("CREATE TEMP VIEW {} AS {}", ident(&s.name), s.select))?;
    }
    host.auth(&mut |auth| {
        for s in &logical.sources {
            auth.raw.insert(s.name.clone());
            auth.sources.insert(s.name.clone(), s.reader.clone().unwrap_or_else(|| private.clone()));
            auth.owner.insert(s.name.clone(), name.to_string());
        }
        if !logical.probes.is_empty() {
            auth.probing = Some(logical.sources.iter().map(|s| s.name.clone()).collect());
        }
    });
    let mut failed = BTreeMap::new();
    for (key, sql) in &logical.probes {
        host.auth(&mut |auth| {
            auth.denied = None;
            auth.enforcing = true;
        });
        let prepared = host.check(sql);
        let mut denied = false;
        host.auth(&mut |auth| {
            auth.enforcing = false;
            denied = auth.denied.take().is_some();
        });
        match prepared {
            Ok(Prepared { columns, readonly: true, .. }) if !key.is_empty() && columns.len() != 1 => failed.insert(key.clone(), format!("the expression gives {} columns, not one", columns.len())),
            Ok(Prepared { readonly: true, .. }) => None,
            Ok(Prepared { readonly: false, .. }) => failed.insert(key.clone(), "only a SELECT is allowed".to_string()),
            Err(_) if denied => failed.insert(key.clone(), "only the tables of view.tables can be read".to_string()),
            Err(e) => failed.insert(key.clone(), e.message),
        };
    }
    host.auth(&mut |auth| auth.probing = None);
    let (select, diagnostics) = logical.select(&failed)?;
    host.exec(&format!("CREATE TEMP VIEW {} AS {select}; CREATE TEMP VIEW {} AS SELECT {projection} FROM temp.{} AS b{condition}", ident(&private), ident(name), ident(&private)))?;
    host.auth(&mut |auth| {
        if logical.sources.is_empty() {
            auth.raw.insert(private.clone());
        }
        auth.owner.insert(private.clone(), name.to_string());
        auth.sources.insert(private.clone(), name.to_string());
        auth.views.insert(name.to_string(), table.entity_id.clone());
        auth.depends.insert(name.to_string(), logical.depends.clone());
        auth.diagnostics.extend(diagnostics.iter().cloned());
    });
    Ok(())
}

/// The name SQLite could not find, from its message.
fn missing_table(message: &str) -> Option<String> {
    let i = message.find("no such table: ")?;
    let name = message[i + "no such table: ".len()..].trim();
    Some(name.strip_prefix("main.").unwrap_or(name).to_string())
}

/// Is `sql` one statement (a `;` only at its end)? Quotes (`'…'`, `"…"`, `` `…` ``, `[…]`) and comments are skipped.
pub fn single_statement(sql: &str) -> bool {
    let b = sql.as_bytes();
    let mut i = 0;
    let mut ended = false;
    while i < b.len() {
        let c = b[i];
        if ended && !c.is_ascii_whitespace() && c != b';' {
            if c == b'-' && b.get(i + 1) == Some(&b'-') {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if c == b'/' && b.get(i + 1) == Some(&b'*') {
                i = sql[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
                continue;
            }
            return false;
        }
        match c {
            b'\'' | b'"' | b'`' => {
                let close = c;
                i += 1;
                while i < b.len() {
                    if b[i] == close {
                        if b.get(i + 1) == Some(&close) {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            b'[' => {
                while i < b.len() && b[i] != b']' {
                    i += 1;
                }
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = sql[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 1);
            }
            b';' => ended = true,
            _ => {}
        }
        i += 1;
    }
    true
}

/// Names a caller adds to paths and ids (a wish stage's handles, `@T1`).
pub type Names<'a> = Option<&'a dyn Fn(&str) -> Option<String>>;

/// A local table the caller may read, for a name the query used.
pub fn table_for(ctx: &dyn ReadCtx, access: &Access, name: &str, names: Names) -> WsResult<EntityRow> {
    let id = match names.and_then(|f| f(name)) {
        Some(id) => crate::path::resolve(ctx, access, &id),
        None => crate::path::resolve(ctx, access, name),
    }
    .map_err(|_| WsError::not_found(format!("no table {name:?}")))?;
    let e = ctx.entity(&id)?.filter(|e| e.alive() && e.type_id == TYPE_TABLE && e.degraded().is_none()).ok_or_else(|| WsError::not_found(format!("no table {name:?}")))?;
    if crate::types::is_url_table(&e) {
        return Err(WsError::sub(Code::InvalidOperation, "NOT_MATERIALIZED", format!("{name} is a URL table: its rows are remote (doc.source_query)")));
    }
    if crate::types::data_pending(&e) {
        return Err(WsError::sub(Code::InvalidOperation, "DATA_PENDING", format!("{name} is a data source without valid data yet: its first sync has not succeeded"))
            .with_data(json!({ "entity_id": e.entity_id })));
    }
    Ok(e)
}

/// One logical table a caller gives a query: `SELECT <projection> FROM <the table> AS b<condition>` under `name`.
#[derive(Debug, Clone)]
pub struct GivenView {
    pub name: String,
    pub table: EntityRow,
    pub projection: String,
    pub condition: String,
}

/// A statement the rules admit, with its logical tables on the connection.
pub struct Query {
    pub max_rows: usize,
    /// The positional parameters.
    pub args: Vec<Value>,
    pub columns: Vec<String>,
}

/// Admit `params.sql` (`doc.query { sql, params?, tables?, max_rows? }`): one read-only SELECT over the logical tables
/// of the local tables the caller may read, each created on the connection the first time the statement names it
/// (`"/data/销售"`, `"~<entity_id>"`, an entity id) — or over exactly the aliases of `params.tables`, or over `given`.
/// The host has the authorizer in place and runs the statement itself, with the rules on ([`AuthState::enforcing`]).
/// `tz`: the reader's zone, already checked. `nonce`: a new unguessable name at each call.
#[allow(clippy::too_many_arguments)]
pub fn prepare(host: &dyn SqlHost, ctx: &dyn ReadCtx, access: &Access, params: &Value, tz: Option<&str>, names: Names, given: Option<Vec<GivenView>>, nonce: &dyn Fn() -> String) -> WsResult<Query> {
    let sql = params.get("sql").and_then(Value::as_str).ok_or_else(|| WsError::invalid_op("sql must be a string"))?;
    if sql.len() > MAX_SQL_BYTES {
        return Err(WsError::limit(format!("sql is longer than {MAX_SQL_BYTES} bytes")));
    }
    if !single_statement(sql) {
        return Err(WsError::sub(Code::InvalidOperation, "SQL_NOT_ALLOWED", "one statement only"));
    }
    let max_rows = match params.get("max_rows") {
        None | Some(Value::Null) => ROWS_DEFAULT,
        Some(v) => v.as_u64().filter(|n| *n >= 1 && *n as usize <= ROWS_MAX).ok_or_else(|| WsError::limit(format!("max_rows must be 1..{ROWS_MAX}")))? as usize,
    };
    let args: Vec<Value> = match params.get("params") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(WsError::invalid_op("params must be an array (positional)")),
    };
    let restricted = given.is_some() || params.get("tables").is_some_and(|t| !t.is_null());
    if let Some(views) = given {
        for v in views {
            create_view(host, ctx, access, &v.name, &v.table, tz, &v.projection, &v.condition, &nonce())?;
        }
    } else if let Some(tables) = params.get("tables").filter(|t| !t.is_null()) {
        // aliases first: only these tables then, under these names
        let tables = tables.as_object().ok_or_else(|| WsError::invalid_op("tables must be { alias: path or entity_id }"))?;
        if tables.len() > MAX_TABLES {
            return Err(WsError::limit(format!("at most {MAX_TABLES} tables")));
        }
        for (alias, target) in tables {
            if !is_alias(alias) {
                return Err(WsError::invalid_op(format!("table alias {alias:?} must match ^[A-Za-z_][A-Za-z0-9_]{{0,63}}$")));
            }
            let (t, condition) = if let Some(id) = target["cell_id"].as_str() {
                let cell = crate::read::readable_entity(ctx, access, id)?;
                if !cell.alive() || cell.type_id != TYPE_CELL || cell.payload.get("view").and_then(|v| v["type"].as_str()) != Some("table") {
                    return Err(WsError::invalid_op("tables.cell_id must refer to a table view"));
                }
                let source = cell.payload.get("source_ref").and_then(crate::value::reference_entity_id).ok_or_else(|| WsError::invalid_op("missing table binding"))?;
                let table = table_for(ctx, access, source, None)?;
                let condition = crate::sqlview::table_view_where(ctx, access, &table, &cell, target.get("params"), tz)?;
                (table, condition)
            } else {
                let name = target.as_str().ok_or_else(|| WsError::invalid_op("tables values are paths, entity ids or table views"))?;
                (table_for(ctx, access, name, names)?, String::new())
            };
            create_view(host, ctx, access, alias, &t, tz, "*", &condition, &nonce())?;
        }
    }
    let mut created = 0usize;
    let checked = loop {
        host.auth(&mut |auth| {
            auth.denied = None;
            auth.enforcing = true;
        });
        let prepared = host.check(sql);
        host.auth(&mut |auth| auth.enforcing = false);
        match prepared {
            Ok(p) => break p,
            Err(e) => {
                if let Some(name) = missing_table(&e.message).filter(|_| !restricted) {
                    created += 1;
                    if created > MAX_TABLES {
                        return Err(WsError::limit(format!("a query names at most {MAX_TABLES} tables")));
                    }
                    let t = table_for(ctx, access, &name, names)?;
                    create_view(host, ctx, access, &name, &t, tz, "*", "", &nonce())?;
                    continue;
                }
                if let Some(name) = missing_table(&e.message) {
                    return Err(WsError::not_found(format!("no table {name:?}")));
                }
                let mut denied = None;
                host.auth(&mut |auth| denied = auth.denied.take());
                return Err(match denied {
                    Some(what) => WsError::sub(Code::InvalidOperation, "SQL_NOT_ALLOWED", format!("only reading the logical tables is allowed ({what})")),
                    None => WsError::sub(Code::InvalidOperation, "SQL_ERROR", e.detail),
                });
            }
        }
    };
    if !checked.readonly {
        return Err(WsError::sub(Code::InvalidOperation, "SQL_NOT_ALLOWED", "only a SELECT is allowed"));
    }
    if checked.parameters != args.len() {
        return Err(WsError::invalid_op(format!("the query has {} parameters, {} given", checked.parameters, args.len())));
    }
    Ok(Query { max_rows, args, columns: checked.columns })
}

/// What the statement that just ran read (`read` of the result: each logical table, and through it the tables its
/// view part reads — a table with a view part is as new as its definition and the tables it reads), and what the view
/// parts could not do.
pub fn reads(host: &dyn SqlHost, ctx: &dyn ReadCtx, access: &Access) -> (Vec<Value>, Vec<Value>) {
    let mut views: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut diagnostics = Vec::new();
    host.auth(&mut |s| {
        views = s.read.iter().filter_map(|v| s.views.get(v).map(|id| (v.clone(), id.clone(), s.depends.get(v).cloned().unwrap_or_default()))).collect();
        diagnostics = s.diagnostics.clone();
    });
    let mut read: Vec<Value> = Vec::new();
    for (name, id, depends) in views {
        let e = ctx.entity(&id).ok().flatten();
        let mut entry = json!({ "table": name, "entity_id": id, "path": crate::path::path_of(ctx, access, &id).unwrap_or_default(),
                                "content_rev": e.as_ref().map(|e| e.content_rev) });
        if e.as_ref().is_some_and(|e| e.payload.contains_key(crate::tableview::VIEW_KEY)) {
            entry["meta_rev"] = json!(e.as_ref().map(|e| e.meta_rev));
        }
        read.push(entry);
        for dep in depends {
            let d = ctx.entity(&dep).ok().flatten();
            read.push(json!({ "through": name, "entity_id": dep, "content_rev": d.map(|d| d.content_rev) }));
        }
    }
    (read, diagnostics)
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_statement() {
        assert!(super::single_statement("SELECT 1"));
        assert!(super::single_statement("SELECT 1; "));
        assert!(super::single_statement("SELECT ';' FROM \"a;b\" -- x; y\n"));
        assert!(super::single_statement("SELECT 1; -- done"));
        assert!(!super::single_statement("SELECT 1; SELECT 2"));
        assert!(!super::single_statement("SELECT 1;/* */DELETE FROM x"));
    }
}
