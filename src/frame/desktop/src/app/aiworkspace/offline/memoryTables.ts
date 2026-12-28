/* The tables of a replica that has no database of its own — a print (the package's rows), a replay (the session's
 * baseline and its Commits) — in a SQLite in memory, so that their views are queried as everywhere else: SQL over
 * the logical tables (`localSql.ts`). The database is loaded from the replica when a table is first queried, and
 * again whenever the replica has moved since. */

import sqlite3InitModule, { type Database, type Sqlite3Static, type SqlValue } from '@sqlite.org/sqlite-wasm'
import sqliteWasmUrl from '@sqlite.org/sqlite-wasm/sqlite3.wasm?url'
import { ServiceFailure } from '../api/client'
import type { TableQueryDeps } from '../api/tableQuery'
import type { QueryPage, QueryParams } from '../api/types'
import type { AiwsCore } from '../api/wasm'
import { aiwsT } from '../i18n'
import { installLocalSql, localQuery, memoryDatabase, writeRecords } from './localSql'

type Replica = InstanceType<AiwsCore['Replica']>

let loading: Promise<Sqlite3Static> | null = null

function loadSqlite(): Promise<Sqlite3Static> {
  const start = sqlite3InitModule as unknown as (options: { locateFile: () => string; print: (text: string) => void; printErr: (text: string) => void }) => Promise<Sqlite3Static>
  loading ??= start({ locateFile: () => sqliteWasmUrl, print: () => undefined, printErr: (text) => console.warn('[aiworkspace tables]', text) })
  return loading
}

export class MemoryTables {
  private readonly core: AiwsCore
  private opening: Promise<{ sqlite3: Sqlite3Static; db: Database }> | null = null
  /** The replica, and the state of it, the database was loaded from. */
  private loaded: { replica: Replica; stamp: unknown } | null = null

  constructor(core: AiwsCore) { this.core = core }

  private open() {
    this.opening ??= loadSqlite().then((sqlite3) => {
      const db = memoryDatabase(sqlite3)
      installLocalSql(sqlite3, db, this.core)
      return { sqlite3, db }
    })
    return this.opening
  }

  /** The rows of a table view of `replica`. `stamp`: a value that changes whenever the replica's records may have. */
  async query(replica: Replica, stamp: unknown, read: TableQueryDeps['read'], params: QueryParams): Promise<QueryPage> {
    const { sqlite3, db } = await this.open()
    if (this.loaded?.replica !== replica || this.loaded.stamp !== stamp) {
      writeRecords(db, 'main.table_records', JSON.parse(replica.record_rows()) as Record<string, SqlValue>[])
      this.loaded = { replica, stamp }
    }
    return localQuery({
      sqlite3, db, core: this.core, replica,
      fail: (error) => new ServiceFailure(error),
      creationUnavailable: () => aiwsT('aiworkspace.core.replica.creationUnavailable'),
    }, read, params)
  }
}
