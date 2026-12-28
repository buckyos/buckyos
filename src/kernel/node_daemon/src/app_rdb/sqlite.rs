use std::path::Path;
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::{Value as SqlValue, ValueRef},
    Batch, Connection, ErrorCode, OpenFlags, Statement, Transaction, TransactionBehavior,
};
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, &'static str>;

const MAX_SQL: usize = 64 * 1024;
const MAX_RESULT: usize = 1024 * 1024;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct Database {
    db: Connection,
    read_only: bool,
}

impl Database {
    pub(super) fn open_source(path: &Path, version: u32) -> Result<Self> {
        buckyos_api::validate_app_sqlite_files(path).map_err(|_| "partition_path_escape")?;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let db = Connection::open_with_flags(path, flags).map_err(code)?;
        configure(&db).map_err(code)?;
        db.pragma_update(None, "query_only", true).map_err(code)?;
        let tx = db.unchecked_transaction().map_err(code)?;
        if version == 0 || !initialized(&tx, version)? {
            return Err("schema_mismatch");
        }
        tx.commit().map_err(code)?;
        Ok(Self {
            db,
            read_only: true,
        })
    }

    pub(super) fn open(path: &Path, version: u32, ddl: Option<&str>) -> Result<Self> {
        if !(1..=i32::MAX as u32).contains(&version) {
            return Err("schema_mismatch");
        }
        let ddl = ddl.filter(|s| !s.trim().is_empty());
        buckyos_api::validate_app_sqlite_files(path).map_err(|_| "partition_path_escape")?;
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        if ddl.is_some() {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        } else if !path.try_exists().map_err(|_| "partition_path_escape")? {
            return Err("schema_required");
        }
        let db = Connection::open_with_flags(path, flags).map_err(code)?;
        configure(&db).map_err(code)?;

        // An existing database is checked under a read lock, so opening it does not wait for another
        // connection's write transaction. Creation takes the write lock and checks again under it.
        let tx = Transaction::new_unchecked(&db, TransactionBehavior::Deferred).map_err(code)?;
        let ready = initialized(&tx, version)?;
        tx.commit().map_err(code)?;
        if ready {
            return Ok(Self {
                db,
                read_only: false,
            });
        }

        let tx = Transaction::new_unchecked(&db, TransactionBehavior::Immediate).map_err(code)?;
        if !initialized(&tx, version)? {
            let ddl = ddl.ok_or("schema_required")?;
            restricted(&tx, ddl, true, || {
                for statement in Batch::new(&tx, ddl) {
                    let mut statement = statement.map_err(code)?;
                    if statement.readonly()
                        || statement.column_count() != 0
                        || statement.parameter_count() != 0
                    {
                        return Err("invalid_sql");
                    }
                    statement.raw_execute().map_err(code)?;
                }
                Ok(())
            })?;
            let has_tables: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table')",
                    [],
                    |r| r.get(0),
                )
                .map_err(code)?;
            if !has_tables {
                return Err("schema_required");
            }
            tx.pragma_update(None, "user_version", version)
                .map_err(code)?;
        }
        tx.commit().map_err(code)?;
        Ok(Self {
            db,
            read_only: false,
        })
    }

    pub(super) fn begin(&self) -> Result<()> {
        self.db
            .execute_batch(if self.read_only {
                "BEGIN"
            } else {
                "BEGIN IMMEDIATE"
            })
            .map_err(code)
    }

    pub(super) fn commit(&self) -> Result<()> {
        self.db.execute_batch("COMMIT").map_err(code)
    }

    pub(super) fn rollback(&self) -> Result<()> {
        if !self.db.is_autocommit() {
            self.db.execute_batch("ROLLBACK").map_err(code)?;
        }
        Ok(())
    }

    pub(super) fn statement(&self, query: bool, sql: &str, params: &[Value]) -> Result<Value> {
        if self.read_only && !query {
            return Err("read_only");
        }
        let standalone = if !query && self.db.is_autocommit() {
            Some(
                Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)
                    .map_err(code)?,
            )
        } else {
            None
        };
        let result = restricted(&self.db, sql, false, || {
            let mut batch = Batch::new(&self.db, sql);
            let mut stmt = batch.next().map_err(code)?.ok_or("invalid_sql")?;
            if batch.next().map_err(code)?.is_some()
                || stmt.readonly() != query
                || (stmt.column_count() > 0) != query
            {
                return Err("invalid_sql");
            }
            bind(&mut stmt, sql, params)?;
            if query {
                read_rows(&mut stmt)
            } else {
                Ok(json!({ "rowsAffected": stmt.raw_execute().map_err(code)? }))
            }
        })?;
        if let Some(tx) = standalone {
            tx.commit().map_err(code)?;
        }
        Ok(result)
    }
}

/// False for a database nobody has created yet. Anything other than the expected version is refused.
fn initialized(db: &Connection, version: u32) -> Result<bool> {
    let marker: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(code)?;
    let generation: i64 = db
        .pragma_query_value(None, "schema_version", |r| r.get(0))
        .map_err(code)?;
    let populated: bool = db
        .query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_schema)", [], |r| {
            r.get(0)
        })
        .map_err(code)?;
    if marker == 0 && generation == 0 && !populated {
        Ok(false)
    } else if marker != i64::from(version) || !populated {
        Err("schema_mismatch")
    } else {
        Ok(true)
    }
}

fn configure(db: &Connection) -> rusqlite::Result<()> {
    use DbConfig::*;
    use Limit::*;
    db.busy_timeout(TIMEOUT)?;
    db.set_db_config(SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_db_config(SQLITE_DBCONFIG_ENABLE_FTS3_TOKENIZER, false)?;
    db.set_db_config(SQLITE_DBCONFIG_ENABLE_FKEY, true)?;
    db.execute_batch("PRAGMA temp_store=MEMORY")?;
    for (category, value) in [
        (SQLITE_LIMIT_ATTACHED, 0),
        (SQLITE_LIMIT_LENGTH, MAX_RESULT as i32),
        (SQLITE_LIMIT_SQL_LENGTH, MAX_SQL as i32),
        (SQLITE_LIMIT_COLUMN, 128),
        (SQLITE_LIMIT_VARIABLE_NUMBER, 512),
        (SQLITE_LIMIT_EXPR_DEPTH, 64),
        (SQLITE_LIMIT_COMPOUND_SELECT, 16),
        (SQLITE_LIMIT_VDBE_OP, 100_000),
        (SQLITE_LIMIT_TRIGGER_DEPTH, 8),
        (SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 1024),
        (SQLITE_LIMIT_WORKER_THREADS, 0),
    ] {
        db.set_limit(category, value);
    }
    Ok(())
}

fn restricted<T>(
    db: &Connection,
    sql: &str,
    creating: bool,
    run: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if sql.len() > MAX_SQL {
        return Err("resource_limit");
    }
    if sql.contains('\0') {
        return Err("invalid_sql");
    }
    let start = Instant::now();
    db.progress_handler(1000, Some(move || start.elapsed() >= TIMEOUT));
    db.authorizer(Some(move |ctx: AuthContext<'_>| authorize(ctx, creating)));
    let result = run();
    db.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.progress_handler(0, None::<fn() -> bool>);
    result
}

fn authorize(ctx: AuthContext<'_>, creating: bool) -> Authorization {
    use AuthAction::*;
    if ctx.database_name.is_some_and(|name| name != "main") {
        return Authorization::Deny;
    }
    let allowed = match ctx.action {
        Select | Recursive => true,
        Read { table_name, .. } => !table_name.to_ascii_lowercase().starts_with("pragma_"),
        Insert { table_name } | Update { table_name, .. } | Delete { table_name } => {
            if creating {
                table_name == "sqlite_master"
            } else {
                !table_name.to_ascii_lowercase().starts_with("sqlite_")
            }
        }
        CreateIndex { .. }
        | CreateTable { .. }
        | CreateView { .. }
        | CreateTrigger { .. }
        | Reindex { .. } => creating,
        Function { function_name } => allowed_function(function_name),
        _ => false,
    };
    if allowed {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}

fn allowed_function(name: &str) -> bool {
    const FUNCTIONS: &str = "
        abs avg changes char coalesce concat concat_ws count current_date current_time
        current_timestamp date datetime dense_rank first_value format glob group_concat
        hex ifnull iif instr julianday lag last_value lead length like likelihood likely
        lower ltrim max min nth_value ntile nullif octet_length percent_rank printf quote
        random randomblob rank replace round row_number rtrim sign soundex strftime
        string_agg substr substring sum time timediff total trim typeof unhex unixepoch
        unlikely upper zeroblob cume_dist
        json json_array json_array_length json_error_position json_extract json_group_array
        json_group_object json_insert json_object json_patch json_quote json_remove
        json_replace json_set json_type json_valid -> ->>";
    FUNCTIONS
        .split_ascii_whitespace()
        .any(|item| item.eq_ignore_ascii_case(name))
}

fn bind(stmt: &mut Statement<'_>, sql: &str, params: &[Value]) -> Result<()> {
    if stmt.parameter_count() != params.len() || positional_alias(sql) {
        return Err("invalid_parameter");
    }
    for (i, value) in params.iter().enumerate() {
        let slot = stmt
            .parameter_index(&format!("${}", i + 1))
            .map_err(code)?
            .ok_or("invalid_parameter")?;
        stmt.raw_bind_parameter(slot, decode(value)?)
            .map_err(code)?;
    }
    Ok(())
}

fn positional_alias(sql: &str) -> bool {
    if !sql.contains('?') {
        return false;
    }
    let mut bytes = sql.bytes().peekable();
    while let Some(c) = bytes.next() {
        match c {
            b'?' => return true,
            b'\'' | b'"' | b'`' | b'[' => {
                let end = if c == b'[' { b']' } else { c };
                bytes.by_ref().find(|b| *b == end);
            }
            b'-' if bytes.peek() == Some(&b'-') => {
                bytes.by_ref().find(|b| *b == b'\n');
            }
            b'/' if bytes.peek() == Some(&b'*') => {
                bytes.next();
                while let Some(b) = bytes.next() {
                    if b == b'*' && bytes.peek() == Some(&b'/') {
                        bytes.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn valid_number(n: f64) -> bool {
    n.is_finite() && n.abs() <= MAX_SAFE_INTEGER
}

fn decode(value: &Value) -> Result<SqlValue> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::String(s) => Ok(SqlValue::Text(s.clone())),
        Value::Number(n) => n
            .as_f64()
            .filter(|n| valid_number(*n))
            .map(SqlValue::Real)
            .ok_or("invalid_parameter"),
        Value::Object(obj) if obj.len() == 2 => {
            let data = value["value"].as_str().ok_or("invalid_parameter")?;
            match value["type"].as_str() {
                Some("i64") => data
                    .parse::<i64>()
                    .ok()
                    .filter(|n| n.to_string() == data)
                    .map(SqlValue::Integer)
                    .ok_or("invalid_parameter"),
                Some("bytes") => STANDARD
                    .decode(data)
                    .map(SqlValue::Blob)
                    .map_err(|_| "invalid_parameter"),
                _ => Err("invalid_parameter"),
            }
        }
        _ => Err("invalid_parameter"),
    }
}

fn encode(value: ValueRef<'_>) -> Result<Value> {
    Ok(match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) => json!({"type":"i64", "value": n.to_string()}),
        ValueRef::Real(n) if valid_number(n) => json!(n),
        ValueRef::Text(s) => Value::String(
            std::str::from_utf8(s)
                .map_err(|_| "unsupported_value")?
                .to_owned(),
        ),
        ValueRef::Blob(bytes) => json!({"type":"bytes", "value": STANDARD.encode(bytes)}),
        _ => return Err("unsupported_value"),
    })
}

fn read_rows(stmt: &mut Statement<'_>) -> Result<Value> {
    let names: Vec<_> = stmt.column_names().into_iter().map(str::to_owned).collect();
    let mut remaining = MAX_RESULT - 16;
    let mut data = Vec::new();
    let mut rows = stmt.raw_query();
    while let Some(row) = rows.next().map_err(code)? {
        if data.len() >= 4096 {
            return Err("result_too_large");
        }
        let mut object = serde_json::Map::new();
        for (i, name) in names.iter().enumerate() {
            let value = encode(row.get_ref(i).map_err(code)?)?;
            let size = serde_json::to_vec(&(name, &value))
                .map_err(|_| "unsupported_value")?
                .len();
            remaining = remaining.checked_sub(size + 2).ok_or("result_too_large")?;
            if object.insert(name.clone(), value).is_some() {
                return Err("duplicate_column");
            }
        }
        data.push(Value::Object(object));
    }
    Ok(Value::Object(
        [("rows".to_owned(), Value::Array(data))]
            .into_iter()
            .collect(),
    ))
}

fn code(err: rusqlite::Error) -> &'static str {
    match err.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "busy",
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => "schema_mismatch",
        Some(ErrorCode::AuthorizationForStatementDenied | ErrorCode::PermissionDenied) => {
            "sql_denied"
        }
        Some(
            ErrorCode::OperationInterrupted
            | ErrorCode::TooBig
            | ErrorCode::OutOfMemory
            | ErrorCode::DiskFull,
        ) => "resource_limit",
        _ => "statement_failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const DDL: &str = "CREATE TABLE claims(game_id TEXT, revision BIGINT, request_id TEXT UNIQUE,
                         PRIMARY KEY (game_id,revision));
                       CREATE INDEX claims_revision ON claims(revision)";
    const INSERT: &str = "INSERT INTO claims VALUES ('game', 1, $1)
                          ON CONFLICT (game_id,revision) DO NOTHING";

    #[test]
    fn sources_require_the_exact_initialized_copy_and_cannot_write() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("source.db");
        assert!(Database::open_source(&path, 1).is_err());
        assert!(!path.exists());
        std::fs::File::create(&path).unwrap();
        assert_eq!(
            Database::open_source(&path, 1).err(),
            Some("schema_mismatch")
        );
        let writer = Database::open(&path, 1, Some(DDL)).unwrap();
        writer.statement(false, INSERT, &[json!("saved")]).unwrap();
        drop(writer);
        assert_eq!(
            Database::open_source(&path, 2).err(),
            Some("schema_mismatch")
        );
        let source = Database::open_source(&path, 1).unwrap();
        assert!(source.db.execute("DELETE FROM claims", []).is_err());
        source.begin().unwrap();
        assert_eq!(
            source.statement(false, "DELETE FROM claims", &[]),
            Err("read_only")
        );
        assert!(source
            .statement(true, "DELETE FROM claims RETURNING request_id", &[])
            .is_err());
        assert_eq!(
            source
                .statement(true, "SELECT request_id FROM claims", &[])
                .unwrap(),
            json!({"rows":[{"request_id":"saved"}]})
        );
        source.commit().unwrap();
    }

    #[test]
    fn concurrent_creation_and_claim_survive_reopening() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("games.db");
        let barrier = std::sync::Barrier::new(2);
        let claim = |id: &str| {
            barrier.wait();
            let db = Database::open(&path, 1, Some(DDL)).unwrap();
            db.begin().unwrap();
            let written = db.statement(false, INSERT, &[json!(id)]).unwrap();
            let rows = db
                .statement(true, "SELECT request_id FROM claims", &[])
                .unwrap();
            db.commit().unwrap();
            (written, rows)
        };
        let (a, b) = std::thread::scope(|s| {
            let first = s.spawn(|| claim("a"));
            let second = s.spawn(|| claim("b"));
            (first.join().unwrap(), second.join().unwrap())
        });
        let winner = match (a.0["rowsAffected"].as_u64(), b.0["rowsAffected"].as_u64()) {
            (Some(1), Some(0)) => "a",
            (Some(0), Some(1)) => "b",
            result => panic!("expected one successful claim, got {result:?}"),
        };
        assert_eq!(a.1, b.1);
        assert_eq!(a.1["rows"][0]["request_id"], winner);
        assert_eq!(
            Database::open(&path, 2, Some("bad SQL")).err(),
            Some("schema_mismatch")
        );
        let reopened = Database::open(&path, 1, Some("bad SQL")).unwrap();
        assert_eq!(
            reopened
                .statement(true, "SELECT request_id FROM claims", &[])
                .unwrap(),
            a.1
        );
    }

    #[test]
    fn creation_is_atomic_and_never_adopts_an_unknown_schema() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("games.db");
        assert_eq!(
            Database::open(&path, 1, None).err(),
            Some("schema_required")
        );
        assert!(!path.exists());
        for bad in [
            "COMMIT",
            "PRAGMA user_version = 2",
            "ATTACH ':memory:' AS x",
            "CREATE VIRTUAL TABLE x USING fts3(t)",
            "CREATE TABLE t AS SELECT load_extension('x')",
            "broken",
        ] {
            let sql = format!("{DDL}; {bad}");
            assert!(Database::open(&path, 1, Some(&sql)).is_err(), "{bad}");
            assert_eq!(
                Database::open(&path, 1, None).err(),
                Some("schema_required")
            );
        }
        let foreign = Connection::open(&path).unwrap();
        foreign.execute_batch("CREATE TABLE existing(t)").unwrap();
        assert_eq!(
            Database::open(&path, 1, Some(DDL)).err(),
            Some("schema_mismatch")
        );
        foreign.execute_batch("DROP TABLE existing").unwrap();
        assert_eq!(
            Database::open(&path, 1, Some(DDL)).err(),
            Some("schema_mismatch")
        );
    }

    #[test]
    fn wal_store_keeps_version_and_enforces_constraints() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("games.db");
        let ddl = "CREATE TABLE users(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE);
                   CREATE TABLE games(owner INTEGER REFERENCES users(id), created DEFAULT CURRENT_TIMESTAMP)";
        drop(Database::open(&path, 1, Some(ddl)).unwrap());
        let owner = Connection::open(&path).unwrap();
        owner
            .pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))
            .unwrap();
        owner
            .execute_batch("INSERT INTO users(name) VALUES ('a')")
            .unwrap();
        let db = Database::open(&path, 1, None).unwrap();
        assert_eq!(
            db.statement(false, "INSERT INTO games(owner) VALUES (3)", &[]),
            Err("statement_failed")
        );
        db.begin().unwrap();
        db.statement(false, "INSERT INTO users(name) VALUES ('b')", &[])
            .unwrap();
        db.statement(false, "INSERT INTO games(owner) VALUES (2)", &[])
            .unwrap();
        db.commit().unwrap();
        assert_eq!(
            owner
                .query_row("SELECT name FROM users JOIN games ON owner=id", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            "b"
        );
        assert_eq!(
            owner
                .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn typed_binding_and_statement_boundaries() {
        let dir = tempdir().unwrap();
        let db = Database::open(&dir.path().join("games.db"), 1, Some(DDL)).unwrap();
        let params = [
            json!("a'; -- $2"),
            json!({"type":"bytes","value":"AP8="}),
            Value::Null,
            json!({"type":"i64","value":i64::MIN.to_string()}),
            json!(0.25),
            json!({"type":"i64","value":i64::MAX.to_string()}),
        ];
        let rows = db
            .statement(
                true,
                "SELECT $2 b,$1 a,$2 c,';''$7 ?1' d,$3 e,$4 f,$5 g,$6 h /* $7 ?2 */; -- ?3",
                &params,
            )
            .unwrap();
        assert_eq!(
            rows,
            json!({"rows":[{"a":params[0],"b":params[1],"c":params[1],
            "d":";'$7 ?1","e":null,"f":params[3],"g":params[4],"h":params[5]}]})
        );
        for sql in [
            "SELECT $0",
            "SELECT $2",
            "SELECT $01",
            "SELECT $1,?1",
            "SELECT :1",
            "SELECT $1,$2",
            "SELECT 1",
        ] {
            assert_eq!(
                db.statement(true, sql, &params[..1]),
                Err("invalid_parameter"),
                "{sql}"
            );
        }
        for invalid in [
            json!(true),
            json!(9_007_199_254_740_992_u64),
            json!({"type":"bytes","value":"!!"}),
            json!({"type":"i64","value":"9223372036854775808"}),
        ] {
            assert_eq!(
                db.statement(true, "SELECT $1", &[invalid]),
                Err("invalid_parameter")
            );
        }
        for sql in [
            "SELECT 1; SELECT 2",
            "SELECT 1; /* trailing */ broken",
            "SELECT 1\0; SELECT 2",
            "SELECT 1e999",
            "/* empty */",
            "SELECT 1 a,2 a",
            "INSERT INTO claims VALUES(1,2,3) RETURNING *",
        ] {
            assert!(db.statement(true, sql, &[]).is_err(), "{sql}");
        }
        assert_eq!(
            db.statement(true, "SELECT zeroblob(900000)", &[]),
            Err("result_too_large")
        );
        assert_eq!(
            db.statement(true, "SELECT zeroblob(2000000)", &[]),
            Err("resource_limit")
        );
    }

    #[test]
    fn rollback_and_sql_authorization_hold_for_the_full_statement() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("games.db");
        let db = Database::open(&path, 1, Some(DDL)).unwrap();
        db.begin().unwrap();
        db.statement(false, INSERT, &[json!("gone")]).unwrap();
        db.rollback().unwrap();
        for sql in [
            "BEGIN",
            "COMMIT",
            "ROLLBACK",
            "SAVEPOINT s",
            "PRAGMA writable_schema=1",
            "PRAGMA user_version=3",
            "ATTACH ':memory:' AS x",
            "CREATE TABLE x(a)",
            "DROP TABLE claims",
            "CREATE TEMP TABLE t(k)",
            "INSERT INTO claims VALUES(1,2,3);DELETE FROM claims",
            "INSERT OR FAIL INTO claims VALUES(1,2,3),(1,2,4)",
        ] {
            assert!(db.statement(false, sql, &[]).is_err(), "{sql}");
        }
        for sql in [
            "PRAGMA database_list",
            "SELECT file FROM pragma_database_list",
            "SELECT load_extension('x')",
            "SELECT fts3_tokenizer('simple')",
            "SELECT readfile('x')",
        ] {
            assert!(db.statement(true, sql, &[]).is_err(), "{sql}");
        }
        let other = dir.path().join("other");
        let vacuum = format!("VACUUM INTO '{}'", other.display());
        assert!(db.statement(false, &vacuum, &[]).is_err());
        assert!(!other.exists());
        assert_eq!(
            db.statement(true, "SELECT * FROM claims", &[]).unwrap(),
            json!({"rows":[]})
        );
        Database::open(&path, 1, None).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn rejects_linked_files_including_sidecars() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("games.db");
        let other = dir.path().join("other.db");
        std::fs::write(&other, b"untouched").unwrap();
        std::os::unix::fs::symlink(&other, dir.path().join("games.db-journal")).unwrap();
        assert_eq!(
            Database::open(&path, 1, Some(DDL)).err(),
            Some("partition_path_escape")
        );
        let alias = dir.path().join("alias.db");
        std::fs::hard_link(&other, &alias).unwrap();
        assert_eq!(
            Database::open(&alias, 1, Some(DDL)).err(),
            Some("partition_path_escape")
        );
        assert_eq!(&std::fs::read(other).unwrap(), b"untouched");
    }

    #[test]
    fn existing_databases_open_while_another_connection_writes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("games.db");
        drop(Database::open(&path, 1, Some(DDL)).unwrap());
        for mode in ["DELETE", "WAL"] {
            Connection::open(&path)
                .unwrap()
                .pragma_update_and_check(None, "journal_mode", mode, |_| Ok(()))
                .unwrap();
            let writer = Database::open(&path, 1, None).unwrap();
            writer.begin().unwrap();
            writer
                .statement(false, INSERT, &[json!("pending")])
                .unwrap();
            for ddl in [None, Some(DDL)] {
                let reader = Database::open(&path, 1, ddl).unwrap();
                assert_eq!(
                    reader.statement(true, "SELECT * FROM claims", &[]).unwrap(),
                    json!({"rows":[]})
                );
                assert_eq!(Database::open(&path, 2, ddl).err(), Some("schema_mismatch"));
            }
            writer.rollback().unwrap();
        }
    }

    #[test]
    fn opening_waits_for_an_unfinished_creation() {
        for ddl in [None, Some("bad SQL")] {
            let dir = tempdir().unwrap();
            let path = dir.path().join("games.db");
            let creator = Connection::open(&path).unwrap();
            // A slow disk must not turn the wait into a timeout.
            creator.execute_batch("PRAGMA synchronous=OFF").unwrap();
            creator
                .execute_batch(&format!("BEGIN IMMEDIATE; {DDL}; PRAGMA user_version=1"))
                .unwrap();
            std::thread::scope(|s| {
                let opened = s.spawn(|| Database::open(&path, 1, ddl).map(|_| ()));
                std::thread::sleep(Duration::from_millis(200));
                assert!(!opened.is_finished());
                creator.execute_batch("COMMIT").unwrap();
                assert_eq!(opened.join().unwrap(), Ok(()));
            });
        }
    }
}
