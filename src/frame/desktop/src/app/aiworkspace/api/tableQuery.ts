/* The rows of a table view (核心 API 调整 §3.5; Table 内核与扩展 TODO P0.5): a view's saved definition (filter, sorts,
 * group, manual order — plus what the caller adds) is compiled to SQL here by the core's one compiler (WASM `view_sql`,
 * the same the service and the stages use) and run as `doc.query { sql }` — on the service by a session without a
 * replica, on the replica's own SQLite by the Worker of a tab that holds one (the same logical tables, rules and
 * functions, over the working view). URL tables keep their remote query (`doc.source_query`). Paging is by offset
 * (`best_effort`, as the scrolling views always read). A tree table is read as its tree (the compiler's recursive
 * query: `_depth`, `_has_children`, `_context` after the record) unless the view is flat or grouped; a table with a
 * base date is compiled with the date this session read.
 *
 * No imports but types: the session passes its client and the WASM compiler, the Worker its database, tests their own. */

import type { FilterNode, Json, QueryPage, QueryParams, QueryRow, SortSpec, SqlParams, SqlResult } from './types'

export interface ServiceError { code: string; detail?: string; sub_code?: string; data?: Record<string, unknown> }

export interface TableQueryDeps {
  /** `doc.read` of several entities: each result or `{ error }`. */
  read(entityIds: string[]): Promise<({ error?: ServiceError } & Record<string, unknown>)[]>
  sql(params: SqlParams): Promise<SqlResult>
  sourceQuery(params: QueryParams): Promise<QueryPage>
  /** A view whose filter has parameters, read where they can be bound (`doc.read` with a table selector). */
  readView?(sourceId: string, params: QueryParams): Promise<QueryPage>
  /** …or the filter with its parameters bound here (`at`: the view Cell, else the canvas the parameters are read at). */
  bind?(sourceId: string, at: string, filter: FilterNode, params?: Record<string, Json>): Promise<{ filter: FilterNode | null; params: Record<string, Json> }>
  /** The core's `view_sql` (WASM). */
  viewSql(table: string, fieldsJson: string, viewJson: string, projection: 'records' | 'display'): string
  /** The reader's IANA zone: relative times without an offset or a zone of their own are this zone's wall clock. */
  tz?: string
  /** The error to throw for a refusal of this module or of the compiler. */
  fail(error: ServiceError): Error
}

interface TableRead { content_rev: number; type_id: string; content: { payload: Record<string, Json>; fields: Json[]; base?: { date: string | null; tz?: string } } }
interface CellRead { type_id: string; content: { payload: Record<string, Json> } }
interface Compiled { sql: string; params?: Json[]; count_sql: string; group_sql?: string | null; diagnostics: QueryPage['diagnostics'] }

function compile(deps: TableQueryDeps, run: () => string): Compiled {
  try {
    return JSON.parse(run()) as Compiled
  } catch (error) {
    // the compiler throws the JSON of a structured error (`VIEW_BROKEN`, …)
    const message = error instanceof Error ? error.message : String(error)
    let parsed: ServiceError | null = null
    try { parsed = JSON.parse(message) as ServiceError } catch { parsed = null }
    if (parsed && typeof parsed.code === 'string') throw deps.fail(parsed)
    throw error
  }
}

export function intersectFilters(a: FilterNode | null | undefined, b: FilterNode | null | undefined): FilterNode | null {
  if (a && b) return { op: 'and', args: [a, b] }
  return a ?? b ?? null
}

const ALIAS = 't'
/** From this many rows a page is read to show the rows, not only to count them. */
const ONE_PAGE = 50

export function hasParameters(filter?: FilterNode | null): boolean {
  if (!filter) return false
  if (filter.op === 'not') return hasParameters(filter.arg)
  if (filter.op !== 'cmp') return !!filter.when || Array.isArray(filter.args) && filter.args.some(hasParameters)
  const v = filter.value
  return !!v && typeof v === 'object' && ('$param' in v || '$viewer' in v)
}

export async function queryBySql(deps: TableQueryDeps, params: QueryParams): Promise<QueryPage> {
  const ids = [...(params.view_id ? [params.view_id] : []), ...(params.source_id ? [params.source_id] : [])]
  const reads = ids.length ? await deps.read(ids) : []
  for (const r of reads) if (r.error) throw deps.fail(r.error)
  const cell = params.view_id ? (reads[0] as unknown as CellRead) : null
  let table = params.source_id ? (reads[params.view_id ? 1 : 0] as unknown as TableRead) : null
  let sourceId = params.source_id
  if (cell) {
    if (cell.type_id !== 'buckyos.cell' || (cell.content.payload.view as { type?: string } | undefined)?.type !== 'table') {
      throw deps.fail({ code: 'INVALID_OPERATION', detail: 'view_id must name a live table view' })
    }
    const shown = (cell.content.payload.source_ref as { entity_id?: string } | undefined)?.entity_id
    if (shown && shown !== sourceId) {
      sourceId = shown
      table = null
    }
  }
  if (!sourceId) throw deps.fail({ code: 'INVALID_OPERATION', detail: 'source_id or view_id required' })
  if (!table) {
    const [read] = await deps.read([sourceId])
    if (read.error) throw deps.fail(read.error)
    table = read as unknown as TableRead
  }
  if (table.type_id !== 'buckyos.table-source') throw deps.fail({ code: 'INVALID_OPERATION', detail: `${sourceId} is not a table source` })
  const saved = cell?.content.payload ?? {}
  let filter = intersectFilters((saved.filter ?? null) as FilterNode | null, params.filter ?? null)
  let applied: Record<string, Json> | null = null
  if (table.content.payload.data_mode !== 'url_query' && filter && (hasParameters(filter) || params.params)) {
    if (deps.bind) {
      const bound = await deps.bind(sourceId, params.view_id ?? params.surface_id ?? '', filter, params.params)
      filter = bound.filter
      applied = bound.params
    } else if (deps.readView) {
      return deps.readView(sourceId, params)
    } else {
      throw deps.fail({ code: 'INVALID_OPERATION', sub_code: 'VIEW_BROKEN' })
    }
  }
  const sorts = (params.sorts ?? (saved.sorts as unknown as SortSpec[] | undefined) ?? []) as SortSpec[]
  const group = params.group ?? ((saved.group as { field_id?: string } | undefined)?.field_id ?? undefined)
  if (table.content.payload.data_mode === 'url_query') {
    const page = await deps.sourceQuery({ source_id: sourceId, ...(filter ? { filter } : {}), ...(sorts.length ? { sorts } : {}), ...(params.fields ? { fields: params.fields } : {}),
      limit: params.limit ?? 100, ...(params.cursor ? { cursor: params.cursor } : {}), ...(params.consistency ? { consistency: params.consistency } : {}) })
    return { ...page, total: page.total ?? page.rows.length, source_id: sourceId }
  }
  // a manual order counts only without sorts
  // the fields a row carries: the caller's, else the view's (values, revs and meta of the others are left out)
  const shownFields = params.fields ?? (saved.fields as { field_id?: string }[] | undefined)?.map((f) => f.field_id).filter((f): f is string => typeof f === 'string')
  const rowOrder = cell ? saved.row_order : params.row_order
  // a tree table is shown as its tree unless the Block (or the caller) says flat; a grouped view is flat (the compiler says so)
  const decl = table.content.payload.tree
  const asTree = Boolean(decl) && (params.tree ?? (cell ? saved.tree !== false : false))
  const base = table.content.base
  const view = {
    ...(filter ? { filter } : {}), sorts, ...(shownFields ? { fields: shownFields } : {}), ...(group ? { group } : {}), ...(rowOrder ? { row_order: rowOrder } : {}),
    ...(asTree ? { tree: decl } : {}), ...(base ? { base: { date: base.date, ...(base.tz ? { tz: base.tz } : {}), ...(deps.tz ? { viewer_tz: deps.tz } : {}) } } : {}),
  }
  const fields = table.content.fields
  const c = compile(deps, () => deps.viewSql(ALIAS, JSON.stringify(fields), JSON.stringify(view), 'records'))
  const limit = Math.max(1, Math.min(params.limit ?? 100, 1000))
  const offset = params.cursor ? Number.parseInt(params.cursor, 10) || 0 : 0
  const tables = { [ALIAS]: sourceId }
  const zone = deps.tz ? { tz: deps.tz } : {}
  const countAll = () => deps.sql({ sql: c.count_sql, tables, ...zone })
  // a page that asks for a few rows is after the count; a first page usually holds every row and needs none
  const early = offset > 0 || limit < ONE_PAGE ? countAll() : null
  const [page, counted, groups] = await Promise.all([
    deps.sql({ sql: `${c.sql} LIMIT ? OFFSET ?`, params: [...(c.params ?? []), limit, offset], tables, max_rows: limit, ...zone }),
    early,
    c.group_sql ? deps.sql({ sql: c.group_sql, tables, max_rows: 5000, ...zone }) : Promise.resolve(null),
  ])
  // a tree view's three columns follow the record
  const rows = page.rows.map((r) => {
    const row = JSON.parse(String(r[0])) as QueryRow
    // a row of a query's result is no record: it has no versions of its own
    row.revs ??= {}
    if (r.length >= 4) row.tree = { depth: Number(r[1] ?? 0), has_children: Boolean(r[2]), ...(r[3] ? { context: true } : {}) }
    return row
  })
  // the whole view is on the page: its rows are the count, without a tree's context rows (the count leaves them out)
  const whole = offset === 0 && rows.length < limit
  const total = whole ? rows.filter((row) => !row.tree?.context).length : Number((counted ?? await countAll()).rows[0]?.[0] ?? 0)
  const out: QueryPage = {
    rows,
    total,
    // a tree's page also carries context rows, which `total` does not count: it goes on while pages come back full
    next_cursor: (asTree ? rows.length === limit : offset + rows.length < total) ? String(offset + rows.length) : null,
    consistency: 'best_effort',
    content_rev: table.content_rev,
    source_id: sourceId,
    ...(applied ? { params: applied } : {}),
  }
  // what the view could not apply, then what the table's own view part could not compute
  const diagnostics = [...(c.diagnostics ?? []), ...(page.diagnostics ?? [])]
  if (diagnostics.length) out.diagnostics = diagnostics
  if (groups) {
    let list = groups.rows.map((r) => ({ key: String(r[0] ?? ''), count: Number(r[1] ?? 0) }))
    if (params.group_order === 'count_desc') list = [...list].sort((a, b) => b.count - a.count || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0))
    if (params.group_limit) list = list.slice(0, params.group_limit)
    out.groups = list
  }
  return out
}
