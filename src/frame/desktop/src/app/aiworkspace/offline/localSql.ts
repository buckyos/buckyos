/* Table queries on a replica's own SQLite (Table 内核与扩展 TODO P0.5): `doc.query { sql }` and the rows of a table
 * view, over the working view, as the service answers them. The logical tables, the rules of what a statement may
 * read and the `aiws_*` functions are the service's own code (the core, WASM); this module gives them a connection.
 *
 * The connection holds the confirmed records in `main.table_records` and, in the temporary table `aiws_overlay`, the
 * records the pending submissions wrote: a logical table reads the confirmed rows under them. The Replica Worker
 * runs it on the replica database, a print and a replay on a database in memory (`memoryTables.ts`). */

import type { Database, Sqlite3Static, SqlValue } from '@sqlite.org/sqlite-wasm'
import { queryBySql, type ServiceError, type TableQueryDeps } from '../api/tableQuery'
import type { FilterNode, Json, QueryPage, QueryParams, SqlParams, SqlResult } from '../api/types'
import type * as Core from '../wasm/aiworkspace_wasm.js'

export type SqlCore = Pick<typeof Core, 'SqlSession' | 'sql_call' | 'sql_collate_dec' | 'sql_functions' | 'view_sql'>

export interface LocalSqlEnv {
  sqlite3: Sqlite3Static
  db: Database
  core: SqlCore
  replica: Core.Replica
  /** The error to throw for a refusal. */
  fail(error: ServiceError): Error
  /** What to say when a statement asks who created a record (the Commit log is not in a replica). */
  creationUnavailable(): string
}

/** The columns of `table_records` a logical table reads; `aiws_overlay` has the same. */
export const RECORD_COLUMNS = ['source_id', 'record_id', 'values_json', 'revs_json', 'meta_json', 'body_entity_id', 'created_seq', 'rev', 'deleted_seq'] as const
const RECORD_DDL = `(
  source_id TEXT NOT NULL, record_id TEXT NOT NULL, values_json TEXT NOT NULL, revs_json TEXT NOT NULL, meta_json TEXT NOT NULL,
  body_entity_id TEXT, created_seq INTEGER NOT NULL, rev INTEGER NOT NULL, deleted_seq INTEGER,
  PRIMARY KEY (source_id, record_id)
) WITHOUT ROWID`
/** The query budgets of the service (`aiworkspace_core::sqlauth`). */
const MAX_MS = 2000
const MAX_BYTES = 4 * 1024 * 1024

/** A database in memory with an empty `table_records`. */
export function memoryDatabase(sqlite3: Sqlite3Static): Database {
  const db = new sqlite3.oo1.DB(':memory:')
  db.exec(`CREATE TABLE table_records ${RECORD_DDL}`)
  return db
}

/** The service's SQL functions and collation, and the overlay table, on a connection just opened. */
export function installLocalSql(sqlite3: Sqlite3Static, db: Database, core: SqlCore) {
  const { capi, wasm } = sqlite3
  for (const [name, arity] of JSON.parse(core.sql_functions()) as [string, number][]) {
    db.createFunction({
      name, arity, deterministic: true,
      // SQLite's INTEGER arrives as a number: the core takes a bigint for one
      xFunc: (_context: number, ...args: SqlValue[]) => core.sql_call(name, args.map((value) => (typeof value === 'number' && Number.isInteger(value) ? BigInt(value) : value))) as SqlValue,
    })
  }
  const decoder = new TextDecoder()
  const text = (pointer: number, length: number) => decoder.decode(wasm.heap8u().slice(pointer, pointer + length))
  const compare = (_context: number, n1: number, p1: number, n2: number, p2: number) => core.sql_collate_dec(text(p1, n1), text(p2, n2))
  capi.sqlite3_create_collation_v2(db.pointer as number, 'aiws_dec', capi.SQLITE_UTF8, 0, compare as never, 0)
  db.exec('PRAGMA temp_store = MEMORY')
  db.exec(`CREATE TEMP TABLE IF NOT EXISTS aiws_overlay ${RECORD_DDL}`)
}

/** Make `table` (`main.table_records` or `temp.aiws_overlay`) hold exactly `rows`. */
export function writeRecords(db: Database, table: 'main.table_records' | 'temp.aiws_overlay', rows: Record<string, SqlValue>[]) {
  db.exec(`DELETE FROM ${table}`)
  if (rows.length === 0) return
  const statement = db.prepare(`INSERT INTO ${table}(${RECORD_COLUMNS.join(', ')}) VALUES (${RECORD_COLUMNS.map(() => '?').join(', ')})`)
  try {
    for (const row of rows) {
      statement.bind(RECORD_COLUMNS.map((column) => row[column] ?? null))
      statement.stepReset()
    }
  } finally { statement.finalize() }
}

function names(db: Database, sql: string): string[] {
  return (db.exec({ sql, rowMode: 'array', returnValue: 'resultRows' }) as SqlValue[][]).map((row) => String(row[0]))
}

function dropLogicalTables(db: Database) {
  for (const view of names(db, "SELECT name FROM temp.sqlite_master WHERE type = 'view'")) db.exec(`DROP VIEW temp."${view.replace(/"/g, '""')}"`)
}

function sqliteMessage(error: unknown): string {
  return (error instanceof Error ? error.message : String(error)).replace(/^SQLITE_[A-Z_]+: sqlite3 result code \d+: /, '')
}

/** The structured error the core threw (its message is the JSON of one). */
function coreError(error: unknown): (ServiceError & { retryable?: boolean }) | null {
  try {
    const parsed = JSON.parse(error instanceof Error ? error.message : String(error)) as ServiceError
    return parsed && typeof parsed.code === 'string' ? parsed : null
  } catch { return null }
}

/** `doc.query { sql }` on the working view: the service's rules, budgets and result. */
export function localSql(env: LocalSqlEnv, params: SqlParams): SqlResult {
  const { sqlite3, db, core, replica } = env
  const { capi } = sqlite3
  const pointer = db.pointer as number
  dropLogicalTables(db)
  const stored = [
    ...names(db, "SELECT name FROM main.sqlite_master WHERE type IN ('table', 'view') UNION SELECT name FROM temp.sqlite_master WHERE type IN ('table', 'view')"),
    'sqlite_master', 'sqlite_schema', 'sqlite_temp_master', 'sqlite_temp_schema',
  ]
  const session = new core.SqlSession(
    JSON.stringify(stored),
    crypto.randomUUID().replace(/-/g, ''),
    (sql: string) => { try { db.exec(sql) } catch (error) { throw new Error(sqliteMessage(error)) } },
    (sql: string) => {
      let statement
      try { statement = db.prepare(sql) } catch (error) { throw new Error(sqliteMessage(error)) }
      try { return [statement.getColumnNames(), capi.sqlite3_stmt_readonly(statement.pointer as number) !== 0, statement.parameterCount] } finally { statement.finalize() }
    },
  )
  const authorize = (_arg: number, code: number, a: string | 0, b: string | 0, schema: string | 0, accessor: string | 0) =>
    (session.authorize(code, a || null, b || null, schema || null, accessor || null) ? capi.SQLITE_OK : capi.SQLITE_DENY)
  const deadline = performance.now() + MAX_MS
  let timedOut = false
  // a double-quoted name is a column or an error, never a string
  capi.sqlite3_db_config(pointer, capi.SQLITE_DBCONFIG_DQS_DML, 0, 0)
  capi.sqlite3_set_authorizer(pointer, authorize as never, 0)
  capi.sqlite3_progress_handler(pointer, 1000, (() => { timedOut = timedOut || performance.now() > deadline; return timedOut ? 1 : 0 }) as never, 0)
  try {
    let admitted: { max_rows: number; args: Json[]; columns: string[] }
    try {
      admitted = JSON.parse(replica.sql_prepare(session, JSON.stringify(params)))
    } catch (error) {
      const refused = coreError(error)
      if (!refused) throw error
      // who created a record, and when, is in the service's Commit log, which a replica does not hold
      if (refused.sub_code === 'SQL_ERROR' && /no such column: .*_created_(by|at)/.test(refused.detail ?? '')) {
        throw env.fail({ code: 'DEPENDENCY_UNAVAILABLE', sub_code: 'CREATION_UNAVAILABLE', detail: env.creationUnavailable() })
      }
      throw env.fail(refused)
    }
    const rows: Json[][] = []
    let truncated = false
    let bytes = 0
    let refusal: Error | null = null
    session.enforce(true)
    try {
      const statement = db.prepare(params.sql)
      try {
        if (admitted.args.length > 0) statement.bind(admitted.args.map((value): SqlValue => (value === null || typeof value === 'string' || typeof value === 'number' ? value : typeof value === 'boolean' ? (value ? 1 : 0) : JSON.stringify(value))))
        while (statement.step()) {
          if (rows.length === admitted.max_rows) { truncated = true; break }
          const cells = (statement.get([]) as SqlValue[]).map((value): Json => {
            if (typeof value === 'bigint') return Number(value)
            if (value instanceof Uint8Array || value instanceof ArrayBuffer) return { blob_bytes: value.byteLength }
            return value as Json
          })
          for (const cell of cells) bytes += typeof cell === 'string' ? cell.length + 2 : 8
          if (bytes > MAX_BYTES) {
            refusal = env.fail({ code: 'LIMIT_EXCEEDED', detail: `the result is larger than ${MAX_BYTES} bytes`, data: { limit: 'bytes', max_bytes: MAX_BYTES } })
            break
          }
          rows.push(cells)
        }
      } finally { statement.finalize() }
    } catch (error) {
      refusal = timedOut
        ? env.fail({ code: 'LIMIT_EXCEEDED', detail: `the query ran longer than ${MAX_MS} ms`, data: { limit: 'time', max_ms: MAX_MS } })
        : env.fail({ code: 'INVALID_OPERATION', sub_code: 'SQL_ERROR', detail: sqliteMessage(error) })
    } finally {
      session.enforce(false)
    }
    if (refusal) throw refusal
    const { read, diagnostics } = JSON.parse(replica.sql_reads(session)) as { read: SqlResult['read']; diagnostics: NonNullable<SqlResult['diagnostics']> }
    return { columns: admitted.columns, rows, truncated, read, head_seq: replica.confirmed_seq, ...(diagnostics.length > 0 ? { diagnostics } : {}) }
  } finally {
    capi.sqlite3_set_authorizer(pointer, 0 as never, 0)
    capi.sqlite3_progress_handler(pointer, 0, 0 as never, 0)
    capi.sqlite3_db_config(pointer, capi.SQLITE_DBCONFIG_DQS_DML, 1, 0)
    try { dropLogicalTables(db) } finally { session.free() }
  }
}

/** A table view's rows, by the module the sessions without a replica use (`api/tableQuery`): compiled by the core,
 * run here. `read`: the replica's `doc.read` of several entities. */
export function localQuery(env: LocalSqlEnv, read: TableQueryDeps['read'], params: QueryParams): Promise<QueryPage> {
  return queryBySql({
    read,
    sql: async (p) => localSql(env, p),
    sourceQuery: async () => { throw env.fail({ code: 'DEPENDENCY_UNAVAILABLE', detail: 'the rows of a URL query table are at its data source' }) },
    bind: async (sourceId, at, filter, values) => {
      try {
        return JSON.parse(env.replica.bind_filter(sourceId, at, JSON.stringify(filter), values ? JSON.stringify(values) : undefined)) as { filter: FilterNode | null; params: Record<string, Json> }
      } catch (error) {
        const refused = coreError(error)
        throw refused ? env.fail(refused) : error
      }
    },
    viewSql: (table, fields, view, projection) => env.core.view_sql(table, fields, view, projection),
    tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
    fail: env.fail,
  }, params)
}
