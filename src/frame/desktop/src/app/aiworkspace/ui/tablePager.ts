/* Rows of one table view, loaded page by page through `session.query` (the replica's evaluator, or the view compiled to
 * SQL and run by the service when this tab holds no replica; best_effort consistency for scrolling, design §2.5.4) and
 * kept fresh from the change stream. Rows are loaded in order: page N
 * needs the cursor of page N-1. Only loading is done here; the DOM side is virtualised by the view.
 *
 * A tree table read as its tree (树形表格 TODO H4) comes in tree order, each row with its depth; what is under a folded
 * row is loaded and left out of the rows the view gets. A filter's context rows (ancestors of a match) are rows of the
 * view that no count includes. */

import { ServiceFailure } from '../api/client'
import { describeError, type WorkspaceSession } from '../api/session'
import type { CommitEvent, Diagnostic, FilterNode, Json, QueryParams, QueryRow, RowOrder, SortSpec, TreeDecl } from '../api/types'
import { aiwsT } from '../i18n'
import { Emitter } from '../state/emitter'
import type { TablePartition } from './table/tree'

const PAGE = 200
const MAX_PAGE = 1000

export interface PagerQuery {
  partition?: TablePartition
  params?: Record<string, Json>
  paused?: boolean
  compare?: (a: QueryRow, b: QueryRow) => number
  fields?: string[]
  viewId?: string; rowOrder?: RowOrder; sourceId: string; filter: FilterNode | null; sorts: SortSpec[] | null; orderDependsOnData: boolean
  /** The tables the table's view part reads: a change of one changes what this table shows. */
  depends?: readonly string[]
  /** Read a tree table as its tree or flat (a table without a Block; a Block's view says so itself). */
  tree?: boolean
  /** The fields a tree is made of (parent, order): a change of one moves rows. */
  treeFields?: readonly string[]
  /** A dated tree view moves each record together with all of its descendants. */
  datedTree?: { decl: TreeDecl; dateField: string; dateBase?: string | null }
  /** A tree view shows the first so many matching records, in tree order, with the path to each. */
  matchLimit?: number | null
}

/** What is folded in a tree view: rows from the level `expandDepth` down (1: only the top level shows), but for the
 * ones this person unfolded; and the ones this person folded. */
export interface Folding { expandDepth: number | null; folded: ReadonlySet<string>; unfolded: ReadonlySet<string> }

export function isFolded(folding: Folding | null, row: QueryRow): boolean {
  if (!folding || !row.tree?.has_children) return false
  if (folding.folded.has(row.record_id)) return true
  return folding.expandDepth !== null && row.tree.depth >= folding.expandDepth - 1 && !folding.unfolded.has(row.record_id)
}

export interface PagerSnapshot {
  /** The rows the view shows, in order (a tree view: without what is under a folded row). */
  rows: readonly QueryRow[]
  /** How many row places the view has (the loaded ones and what is still to load). */
  total: number
  /** The records the view's filter keeps (a tree's context rows are not among them). */
  matched: number
  /** The rows come as a tree: each carries its depth. */
  tree: boolean
  done: boolean
  loading: boolean
  /** A query that failed (e.g. VIEW_BROKEN): shown instead of rows, never as an empty table. */
  error: { code: string; subCode?: string; text: string; data?: Record<string, unknown> } | null
  diagnostics: readonly Diagnostic[]
}

export class TablePager {
  /** Every loaded row, folded or not. */
  private rows: QueryRow[] = []
  private shown: QueryRow[] = []
  private folding: Folding | null = null
  private total = 0
  private cursor: string | null = null
  private done = false
  private loading = false
  private error: PagerSnapshot['error'] = null
  private diagnostics: Diagnostic[] = []
  private generation = 0
  private wanted = 0
  private stale = false
  private disposed = true
  private everStarted = false
  private listeners = 0
  private cached: PagerSnapshot
  private readonly emitter = new Emitter()
  private readonly session: WorkspaceSession
  private readonly query: PagerQuery
  private off: (() => void) | null = null

  constructor(session: WorkspaceSession, query: PagerQuery) {
    this.session = session
    this.query = query
    this.cached = this.build()
  }

  /** The pager works only while something is subscribed (it follows the change stream meanwhile). */
  readonly subscribe = (listener: () => void) => {
    const remove = this.emitter.subscribe(listener)
    this.listeners += 1
    if (this.listeners === 1) this.start()
    return () => {
      remove()
      this.listeners -= 1
      if (this.listeners === 0) this.stop()
    }
  }

  private start() {
    if (this.query.paused) return
    this.disposed = false
    this.off = this.session.subscribeChanges((event) => this.onChange(event))
    // After a pause the stream may have moved on without us: start from a fresh read.
    this.stale = this.everStarted
    this.everStarted = true
    this.wanted = Math.max(this.wanted, PAGE)
    void this.run()
  }

  private stop() {
    this.disposed = true
    this.generation += 1
    this.loading = false
    this.off?.()
    this.off = null
  }

  snapshot = (): PagerSnapshot => this.cached
  get partition() { return this.query.partition }
  get datedTree() { return this.query.datedTree }

  private build(): PagerSnapshot {
    const tree = this.rows[0]?.tree !== undefined
    if (!tree) {
      this.shown = this.rows
      return { rows: this.rows, total: this.total, matched: this.total, tree, done: this.done, loading: this.loading, error: this.error, diagnostics: this.diagnostics }
    }
    const shown: QueryRow[] = []
    let hidden: number | null = null
    let matches = 0
    for (const row of this.rows) {
      const depth = row.tree?.depth ?? 0
      if (!row.tree?.context) matches += 1
      if (hidden !== null && depth > hidden) continue
      hidden = isFolded(this.folding, row) ? depth : null
      shown.push(row)
    }
    this.shown = shown
    const limit = this.query.matchLimit ?? null
    const ahead = Math.max(0, (limit === null ? this.total : Math.min(limit, this.total)) - matches)
    return { rows: shown, total: this.done ? shown.length : shown.length + Math.max(1, ahead), matched: this.total, tree, done: this.done, loading: this.loading, error: this.error, diagnostics: this.diagnostics }
  }

  /** Every loaded row of the view, whatever is folded. */
  loaded(): readonly QueryRow[] { return this.rows }

  /** What is folded (null: nothing). The loaded rows stay; the view gets them without what is folded away. */
  setFolding(folding: Folding | null) {
    this.folding = folding
    this.publish()
    if (!this.loading && !this.disposed) void this.run()
  }

  private publish() {
    this.cached = this.build()
    this.emitter.emit()
  }

  private params(limit: number, cursor: string | null): QueryParams {
    return {
      ...(this.query.viewId ? { view_id: this.query.viewId } : { source_id: this.query.sourceId }),
      ...(this.query.fields ? { fields: this.query.fields } : {}),
      ...(this.query.filter ? { filter: this.query.filter } : {}),
      ...(this.query.params ? { params: this.query.params } : {}),
      ...(this.query.rowOrder ? { row_order: this.query.rowOrder } : {}),
      ...(this.query.sorts ? { sorts: this.query.sorts } : {}),
      ...(this.query.tree !== undefined ? { tree: this.query.tree } : {}),
      limit,
      ...(cursor ? { cursor } : {}),
      consistency: 'best_effort',
    }
  }

  private async page(limit: number, cursor: string | null) {
    const page = await this.session.query(this.params(limit, cursor))
    const partition = this.partition
    if (partition && page.rows.some(row => row.values[partition.field_id] !== partition.value)) throw new Error(aiwsT('aiworkspace.data.table.viewBroken'))
    return page
  }

  /** The rows up to the last match the limit allows; true when the limit ends them here. */
  private limited(rows: QueryRow[]): boolean {
    const limit = this.query.matchLimit ?? null
    if (limit === null || rows[0]?.tree === undefined) return false
    let matches = 0
    for (let i = 0; i < rows.length; i++) {
      if (rows[i].tree?.context) continue
      matches += 1
      if (matches === limit) { rows.length = i + 1; return true }
    }
    return false
  }

  /** Make sure the row at `index` is loaded (or the end is reached). */
  ensure(index: number) {
    this.wanted = Math.max(this.wanted, index + 1)
    if (!this.loading && !this.disposed) void this.run()
  }

  private async run() {
    const generation = this.generation
    this.loading = true
    this.publish()
    try {
      while (!this.disposed && generation === this.generation) {
        if (this.query.compare && (!this.done || this.stale)) {
          this.stale = false
          const result = await this.fetchAll(20_000, generation)
          if (generation !== this.generation) return
          if (result.total !== result.rows.length) throw new Error(aiwsT('aiworkspace.map.incomplete'))
          this.rows = result.rows
          this.total = result.total
          this.done = true
          this.error = null
          continue
        }
        if (this.stale) {
          this.stale = false
          await this.reload(generation)
          continue
        }
        if (this.done || this.shown.length >= this.wanted) break
        const limit = Math.min(MAX_PAGE, Math.max(PAGE, this.wanted - this.shown.length))
        const page = await this.page(limit, this.cursor)
        if (generation !== this.generation) return
        const rows = [...this.rows, ...page.rows]
        const cut = this.limited(rows)
        this.rows = rows
        this.total = page.total
        this.cursor = page.next_cursor ?? null
        this.done = cut || !page.next_cursor || page.rows.length === 0
        this.diagnostics = page.diagnostics ?? []
        this.error = null
        this.publish()
      }
    } catch (error) {
      if (generation !== this.generation) return
      if (this.query.compare || this.query.datedTree || this.partition) { this.rows = []; this.total = 0; this.done = true }
      this.error = error instanceof ServiceFailure
        ? { code: error.code, subCode: error.subCode, text: error.message, data: error.data }
        : { code: 'UNAVAILABLE', text: describeError(error) }
    } finally {
      if (generation === this.generation) {
        this.loading = false
        this.publish()
      }
    }
  }

  /** Load the currently shown range again into a fresh buffer, then swap (no flicker, no empty state). */
  private async reload(generation: number) {
    // a tree view: what is folded away was loaded too
    const target = Math.max(PAGE, this.shown.length < this.rows.length ? this.rows.length : Math.min(this.rows.length, this.wanted))
    const rows: QueryRow[] = []
    let cursor: string | null = null
    let done = false
    let total = 0
    let diagnostics: Diagnostic[] = []
    while (!done && rows.length < target) {
      const page = await this.page(Math.min(MAX_PAGE, Math.max(PAGE, target - rows.length)), cursor)
      if (generation !== this.generation) return
      rows.push(...page.rows)
      const cut = this.limited(rows)
      total = page.total
      cursor = page.next_cursor ?? null
      done = cut || !page.next_cursor || page.rows.length === 0
      diagnostics = page.diagnostics ?? []
    }
    this.rows = rows
    this.total = total
    this.cursor = cursor
    this.done = done
    this.diagnostics = diagnostics
    this.error = null
    this.publish()
  }

  /** Every row of the query in its order, up to `limit` (a fresh pass, apart from what is shown): "copy as table". */
  async fetchAll(limit: number, generation?: number): Promise<{ rows: QueryRow[]; total: number }> {
    if (this.query.paused) return { rows: [], total: 0 }
    const rows: QueryRow[] = []
    let cursor: string | null = null
    let total = 0
    const target = this.query.compare ? 20_000 : limit
    for (;;) {
      const page = await this.page(Math.min(MAX_PAGE, target - rows.length), cursor)
      if (generation !== undefined && generation !== this.generation) return { rows: [], total: 0 }
      rows.push(...page.rows)
      total = page.total
      cursor = page.next_cursor ?? null
      if (!cursor || page.rows.length === 0 || rows.length >= target) break
    }
    if (this.query.compare) {
      if (rows.length !== total) throw new Error(aiwsT('aiworkspace.map.incomplete'))
      rows.sort(this.query.compare)
    }
    return { rows: rows.slice(0, limit), total }
  }

  refresh() {
    this.stale = true
    if (!this.loading && !this.disposed) void this.run()
  }

  /** An accepted write of this session: reflect it at once so the next edit starts from the new rev. */
  patchLocal(recordId: string, fieldId: string, value: Json | undefined, rev: number) {
    const index = this.rows.findIndex((row) => row.record_id === recordId)
    if (index < 0) return
    const row = this.rows[index]
    const values = { ...row.values }
    if (value === undefined) delete values[fieldId]
    else values[fieldId] = value
    const next = [...this.rows]
    next[index] = { ...row, values, revs: { ...row.revs, [fieldId]: rev }, rev }
    this.rows = next
    this.publish()
  }

  private onChange(event: CommitEvent) {
    const depends = this.query.depends
    if (depends?.length && (event.touched ?? []).some((item) => depends.includes(item.entity_id))) { this.refresh(); return }
    const touched = (event.touched ?? []).filter((item) => item.entity_id === this.query.sourceId)
    if (touched.length === 0) return
    const cellsOnly = touched.every((item) => item.selector?.kind === 'table_cell' && item.change === 'value')
    const shape = this.query.treeFields
    const reshaped = Boolean(shape?.length) && touched.some((item) => shape!.includes(String((item.selector as { field_id?: unknown } | undefined)?.field_id)))
    if (!cellsOnly || reshaped || this.query.orderDependsOnData || touched.length > 200) { this.refresh(); return }
    // Plain cell edits in a view whose membership and order cannot depend on them: re-read just those records.
    const loaded = new Set(this.rows.map((row) => row.record_id))
    const ids = [...new Set(touched.map((item) => item.selector?.record_id).filter((id): id is string => typeof id === 'string' && loaded.has(id)))]
    if (ids.length === 0) return
    const generation = this.generation
    void this.session.readMany(ids.map((record_id) => ({ entity_id: this.query.sourceId, selector: { kind: 'table_record', record_id } }))).then((results) => {
      if (generation !== this.generation || this.disposed) return
      const fresh = new Map<string, QueryRow>()
      results.forEach((result, i) => {
        if ('error' in result) return
        const content = result.content as QueryRow
        fresh.set(ids[i], content)
      })
      this.rows = this.rows.map((row) => {
        const update = fresh.get(row.record_id)
        if (!update) return row
        // keep the view's field projection: only fields the row already carries or that changed
        return { ...row, rev: update.rev, revs: update.revs, values: update.values, meta: update.meta }
      })
      this.publish()
    }, () => this.refresh())
  }

}
