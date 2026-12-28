//! Table reads of an in-memory workspace (`aiworkspace_core::testkit`), run the way every table read runs: SQL over
//! the table's logical table, on a database holding the store's records (`doc.read` with a `table_query` selector,
//! core `params::read_table`). The read rules of tree tables, relative dates, currencies and votes are checked here.

use aiworkspace_core::access::Access;
use aiworkspace_core::model::*;
use aiworkspace_core::sqlview::ViewDef;
use aiworkspace_core::WsResult;
use rusqlite::Connection;
use serde_json::{json, Value};

#[derive(Debug, Clone, Default)]
pub struct QuerySpec {
    pub filter: Option<Value>,
    pub sorts: Vec<Value>,
    pub fields: Option<Vec<String>>,
    pub group: Option<String>,
    pub row_order: Option<JsonMap>,
    pub limit: usize,
    pub cursor: Option<String>,
    pub best_effort: bool,
    pub group_by_count: bool,
    pub group_limit: Option<usize>,
    pub tree: bool,
    /// The reader's zone.
    pub tz: Option<String>,
}

struct MemSql<'a> {
    m: &'a MemStore,
    conn: Connection,
}

impl ReadCtx for MemSql<'_> {
    fn table_page(&self, access: &Access, table: &EntityRow, view: &ViewDef, page: &TablePage) -> WsResult<Value> {
        let rows = aiworkspace_store::sql::view_page(&self.conn, self, access, table, view, Some(page.limit), page.offset, page.tz.as_deref())?;
        Ok(json!({ "rows": rows.records, "total": rows.total, "as_tree": rows.as_tree, "groups": rows.groups, "diagnostics": rows.diagnostics }))
    }
    fn entity(&self, id: &str) -> WsResult<Option<EntityRow>> { self.m.entity(id) }
    fn edge(&self, child: &str) -> WsResult<Option<TreeEdge>> { self.m.edge(child) }
    fn children(&self, parent: &str) -> WsResult<Vec<TreeEdge>> { self.m.children(parent) }
    fn field(&self, source: &str, field: &str) -> WsResult<Option<FieldRow>> { self.m.field(source, field) }
    fn fields(&self, source: &str) -> WsResult<Vec<FieldRow>> { self.m.fields(source) }
    fn record(&self, source: &str, record: &str) -> WsResult<Option<RecordRow>> { self.m.record(source, record) }
    fn scan_records(&self, source: &str, visit: &mut dyn FnMut(&RecordRow) -> WsResult<bool>) -> WsResult<()> { self.m.scan_records(source, visit) }
    fn richtext(&self, id: &str) -> WsResult<Option<RichTextState>> { self.m.richtext(id) }
    fn refs_to(&self, dst_entity: &str) -> WsResult<Vec<RefEdge>> { self.m.refs_to(dst_entity) }
    fn refs_from(&self, src_entity: &str) -> WsResult<Vec<RefEdge>> { self.m.refs_from(src_entity) }
    fn asset(&self, object_id: &str) -> WsResult<Option<AssetInfo>> { self.m.asset(object_id) }
}

/// A database with the records of `m`, as the document database stores them.
pub fn database(m: &MemStore) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    conn.execute_batch(aiworkspace_store::schema::DOC_DDL).unwrap();
    for r in m.records.values() {
        conn.execute(
            "INSERT INTO table_records (source_id, record_id, values_json, revs_json, meta_json, body_entity_id, created_seq, rev, deleted_seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![r.source_id, r.record_id, Value::Object(r.values.clone()).to_string(), json!(r.revs).to_string(), Value::Object(r.meta.clone()).to_string(), r.body_entity_id, r.created_seq, r.rev, r.deleted_seq],
        )
        .unwrap();
    }
    conn
}

/// One page of `source` as `principal` reads it.
pub fn run_query_as(m: &MemStore, principal: &str, source: &EntityRow, spec: &QuerySpec) -> WsResult<Value> {
    let mut selector = json!({ "kind": "table_query", "sorts": spec.sorts, "tree": spec.tree, "limit": spec.limit.clamp(1, 1000) });
    let s = selector.as_object_mut().unwrap();
    for (key, value) in [
        ("filter", spec.filter.clone()),
        ("fields", spec.fields.as_ref().map(|f| json!(f))),
        ("group", spec.group.as_ref().map(|g| json!(g))),
        ("row_order", spec.row_order.clone().map(Value::Object)),
        ("cursor", spec.cursor.as_ref().map(|c| json!(c))),
        ("consistency", spec.best_effort.then(|| json!("best_effort"))),
        ("group_order", spec.group_by_count.then(|| json!("count_desc"))),
        ("group_limit", spec.group_limit.map(|n| json!(n))),
        ("tz", spec.tz.as_ref().map(|t| json!(t))),
    ] {
        if let Some(v) = value {
            s.insert(key.into(), v);
        }
    }
    read_table(m, principal, source, &selector)
}

/// `doc.read` of an entity of `m` (its content, with a selector or whole), as `principal` reads it.
pub fn read(m: &MemStore, principal: &str, entity_id: &str, selector: Option<&Value>) -> WsResult<Value> {
    aiworkspace_core::read::read(&MemSql { m, conn: database(m) }, &Access::full(principal), entity_id, selector)
}

/// `doc.read` of `source` with a table selector, as `principal` reads it.
pub fn read_table(m: &MemStore, principal: &str, source: &EntityRow, selector: &Value) -> WsResult<Value> {
    aiworkspace_core::params::read_table(&MemSql { m, conn: database(m) }, &Access::full(principal), source, selector)
}

pub fn run_query(m: &MemStore, source: &EntityRow, spec: &QuerySpec) -> WsResult<Value> {
    run_query_as(m, "alice", source, spec)
}

/// The rows recorded for a set of views (`fixtures/vectors/views/<name>.json`): what the compiled SQL gave when it
/// was last checked row for row against the evaluator it replaced. A change of the rows is a change of the read
/// rules; record it on purpose with `AIWS_REGEN=1`.
pub struct Golden {
    path: std::path::PathBuf,
    regen: bool,
    rows: serde_json::Map<String, Value>,
}

impl Golden {
    pub fn open(name: &str) -> Golden {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/vectors/views").join(format!("{name}.json"));
        let regen = std::env::var("AIWS_REGEN").is_ok();
        let rows = if regen { Default::default() } else { serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap() };
        Golden { path, regen, rows }
    }

    /// `got` is what was recorded under `key`; returns the recorded value.
    pub fn check(&mut self, key: &str, got: Value) -> Value {
        if self.regen {
            self.rows.insert(key.to_string(), got.clone());
            return got;
        }
        let want = self.rows.get(key).unwrap_or_else(|| panic!("{}: nothing recorded for {key}", self.path.display())).clone();
        assert_eq!(got, want, "{key}");
        want
    }
}

impl Drop for Golden {
    fn drop(&mut self) {
        if self.regen && !std::thread::panicking() {
            std::fs::create_dir_all(self.path.parent().unwrap()).unwrap();
            // one view a line
            let lines: Vec<String> = self.rows.iter().map(|(k, v)| format!("{}: {v}", json!(k))).collect();
            std::fs::write(&self.path, format!("{{\n{}\n}}\n", lines.join(",\n"))).unwrap();
        }
    }
}
