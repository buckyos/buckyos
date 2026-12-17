/* The records a data control projects (控件机制 TODO G2): every record of a bound table with its fields, kept current
 * from the change stream (a Commit touching the table re-reads the touched records, or all of them when records come
 * or go), shared by every control showing that table. A write the control just sent shows at once as a local overlay
 * (the drop is not undone while the Commit travels) and is dropped once the stream brings the result, or at once when
 * it is refused — the control then shows what the service has. */

import { useMemo, useSyncExternalStore } from 'react'
import { ServiceFailure } from '../../../api/client'
import { describeError } from '../../../api/session'
import type { CommitEvent, EntityEnvelope, FieldDef, FilterNode, Json, QueryRow, Selector, TableBase, TableSourceContent, Touched, TreeDecl } from '../../../api/types'
import { aiwsT } from '../../../i18n'
import { Emitter } from '../../../state/emitter'
import { useStore } from '../../../state/hooks'
import type { WorkspaceStore } from '../../../state/store'
import { readOverrides, surfaceOf } from '../schedule/params'
import { intersectFilters } from '../../../api/tableQuery'

type Projection = { viewId?: string; filter?: FilterNode | null; surfaceId?: string; selector?: Selector }

/** A data control does not page: it lays out all of a table's records (a person's to-dos and events). */
const MAX_ROWS = 20_000
const PAGE = 1000

export interface RecordSnapshot {
  fields: readonly FieldDef[]
  tablePayload?: TableSourceContent['payload']
  titleField: string | null
  rows: readonly QueryRow[]
  /** The table's own envelope fields the control needs. */
  schemaId: string | null
  /** The table's tree declaration (subtasks), its base date as this reader has it (`date: null`: not set; null: the
   * table has none), and the revs of its keys (to declare either). */
  tree: TreeDecl | null
  base: TableBase | null
  /** Where the base date is kept (the same for tables that share one): the reference it names, else the table itself;
   * null without a base date. */
  baseKey: string | null
  keyRevs: Readonly<Record<string, number>>
  loading: boolean
  /** Why the records cannot be shown (the table is gone, not readable …), null otherwise. */
  error: string | null
  /** Bumped at every change, for memo keys. */
  version: number
}

/** `pending`: the writes showing these values that are not answered yet; `until`: the last Commit accepted for them. */
type Overlay = { values: Record<string, Json | undefined>; at: number; pending: number; until: number }

export class RecordSet {
  private fields: FieldDef[] = []
  private tablePayload?: TableSourceContent['payload']
  private schemaId: string | null = null
  private titleField: string | null = null
  private tree: TreeDecl | null = null
  private base: TableBase | null = null
  private keyRevs: Record<string, number> = {}
  /** Where the base date is kept when not on the table itself: a change there changes what relative dates compute to. */
  private baseAt: string | null = null
  private baseKey: string | null = null
  private rows = new Map<string, QueryRow>()
  private order: string[] = []
  private overlays = new Map<string, Overlay>()
  /** The version each row had when it was last read from the service. */
  private served = new Map<string, number>()
  private loading = true
  private error: string | null = null
  private version = 0
  private cached: RecordSnapshot
  private readonly emitter = new Emitter()
  private off: (() => void) | null = null
  private listeners = 0
  private generation = 0
  private followsParams = true
  private depends = new Set<string>()
  private reloadTimer: number | null = null

  private readonly store: WorkspaceStore
  readonly sourceId: string

  private readonly projection?: Projection

  constructor(store: WorkspaceStore, sourceId: string, projection?: Projection) {
    this.projection = projection
    this.store = store
    this.sourceId = sourceId
    this.cached = this.build()
  }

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

  snapshot = (): RecordSnapshot => this.cached

  private build(): RecordSnapshot {
    const rows: QueryRow[] = []
    for (const id of this.order) {
      const row = this.rows.get(id)
      if (!row) continue
      const overlay = this.overlays.get(id)
      if (!overlay) { rows.push(row); continue }
      const values = { ...row.values }
      for (const [k, v] of Object.entries(overlay.values)) if (v === undefined) delete values[k]; else values[k] = v
      rows.push({ ...row, values })
    }
    return { fields: this.fields, tablePayload: this.tablePayload, titleField: this.titleField, tree: this.tree, base: this.base, baseKey: this.baseKey, keyRevs: this.keyRevs, rows, schemaId: this.schemaId, loading: this.loading, error: this.error, version: this.version }
  }

  private publish() {
    this.version += 1
    this.cached = this.build()
    this.emitter.emit()
  }

  private start() {
    const changes = this.store.session.subscribeChanges((event) => this.onChange(event))
    const acl = this.store.session.subscribeAcl(() => {
      this.rows.clear()
      this.overlays.clear()
      this.loading = true
      this.publish()
      void this.reload()
    })
    const id = this.projection?.surfaceId
    const state = id ? this.store.userState.subscribeKey('surface:' + id + '/params', () => {
      if (!this.followsParams) return
      this.rows.clear()
      this.loading = true
      this.publish()
      void this.reload()
    }) : undefined
    this.off = () => { changes(); acl(); state?.() }
    void this.reload()
  }

  private stop() {
    this.off?.()
    this.off = null
    this.generation += 1
    if (this.reloadTimer !== null) { window.clearTimeout(this.reloadTimer); this.reloadTimer = null }
  }

  /** Read the fields and every record again. */
  async reload() {
    const generation = ++this.generation
    try {
      const source = await this.store.session.read<TableSourceContent>(this.sourceId)
      if (generation !== this.generation) return
      this.depends = new Set(Object.values(source.content.payload.view?.tables ?? {}).map(t => t.entity_id))
      const selector = this.projection?.selector
      const view = this.projection?.viewId
      if (selector?.kind === 'table_view' && (!selector.cell_id || selector.cell_id !== view)) throw new Error(aiwsT('aiworkspace.map.invalidBindings'))
      const filter = intersectFilters(this.projection?.filter, selector?.filter)
      const surface = this.projection?.surfaceId
      const overrides = surface ? await readOverrides(this.store, surface) : undefined
      if (generation !== this.generation) return
      this.followsParams = overrides !== undefined
      const rows: QueryRow[] = []
      let cursor: string | null = null
      for (;;) {
        const page = await this.store.session.query({
          source_id: this.sourceId, limit: PAGE, consistency: 'best_effort', ...(cursor ? { cursor } : {}),
          ...(view ? { view_id: view, fields: source.content.fields.map(f => f.field_id) } : {}),
          ...(selector?.kind === 'table_query' ? { tree: selector.tree, sorts: selector.sorts } : {}),
          ...(surface ? { params: { ...overrides, ...selector?.params }, surface_id: surface } : {}),
          ...(filter ? { filter } : {}),
        })
        if (generation !== this.generation) return
        if (view && page.source_id !== this.sourceId) throw new Error(aiwsT('aiworkspace.map.invalidBindings'))
        rows.push(...page.rows)
        cursor = page.next_cursor ?? null
        if (!cursor) break
        if (!page.rows.length || (rows.length >= MAX_ROWS && source.schema_id !== 'buckyos.footprint@1')) throw new Error(aiwsT('aiworkspace.map.incomplete'))
      }
      if (generation !== this.generation) return
      this.fields = source.content.fields
      this.tablePayload = source.content.payload
      this.schemaId = source.schema_id ?? null
      this.titleField = source.content.payload.title_field_id ?? null
      this.tree = source.content.payload.tree ?? null
      this.base = source.content.base ?? null
      this.baseAt = (source.content.payload.base_date?.ref as { entity_id?: string } | undefined)?.entity_id ?? null
      const decl = source.content.payload.base_date
      this.baseKey = decl ? (decl.ref ? JSON.stringify(decl.ref) : this.sourceId) : null
      this.keyRevs = source.content.key_revs
      this.rows = new Map(rows.map((r) => [r.record_id, r]))
      this.order = [...this.rows.keys()]
      this.served = new Map(rows.map((r) => [r.record_id, r.rev]))
      this.settleOverlays()
      this.error = null
    } catch (error) {
      if (generation !== this.generation) return
      this.rows.clear()
      this.error = error instanceof ServiceFailure ? error.message : describeError(error)
    }
    this.loading = false
    this.publish()
  }

  private scheduleReload() {
    if (this.reloadTimer !== null) return
    this.reloadTimer = window.setTimeout(() => { this.reloadTimer = null; void this.reload() }, 30)
  }

  private onChange(event: CommitEvent) {
    if (this.projection && (event.touched ?? []).some(item => item.entity_id === this.sourceId || item.entity_id === this.projection?.viewId || item.entity_id === this.projection?.surfaceId || this.depends.has(item.entity_id))) {
      this.generation += 1
      this.scheduleReload()
      return
    }
    if (this.baseAt && this.baseAt !== this.sourceId && (event.touched ?? []).some((item) => item.entity_id === this.baseAt)) this.scheduleReload()
    const touched = (event.touched ?? []).filter((item) => item.entity_id === this.sourceId)
    if (touched.length === 0) return
    const cellsOnly = touched.every((item) => item.selector?.kind === 'table_cell' && item.change === 'value')
    if (!cellsOnly || touched.length > 200) { this.scheduleReload(); return }
    const ids = [...new Set(touched.map((item) => item.selector?.record_id).filter((id): id is string => typeof id === 'string' && this.rows.has(id)))]
    if (ids.length === 0) return
    const generation = this.generation
    void this.store.session.readMany(ids.map((record_id) => ({ entity_id: this.sourceId, selector: { kind: 'table_record', record_id } }))).then((results) => {
      if (generation !== this.generation) return
      results.forEach((result, i) => {
        if ('error' in result) { this.scheduleReload(); return }
        const row = result.content as QueryRow
        if ((this.served.get(ids[i]) ?? 0) > row.rev) return
        this.rows.set(ids[i], { record_id: ids[i], rev: row.rev, revs: row.revs, values: row.values, meta: row.meta, body_ref: row.body_ref })
        this.served.set(ids[i], row.rev)
      })
      this.settleOverlays()
      this.publish()
    }, () => this.scheduleReload())
  }

  /** An overlay is dropped once the service's values agree with it, once the row was read at or after the Commit that
   * carried it (whatever the row holds by then: an undo may have changed it again), or after a while. */
  private settleOverlays(): boolean {
    const now = Date.now()
    let dropped = false
    for (const [id, overlay] of this.overlays) {
      const row = this.rows.get(id)
      const seen = row !== undefined && overlay.pending === 0 && overlay.until > 0 && (this.served.get(id) ?? 0) >= overlay.until
      if (!row || seen || Object.entries(overlay.values).every(([k, v]) => JSON.stringify(row.values[k]) === JSON.stringify(v)) || now - overlay.at > 15_000) {
        this.overlays.delete(id)
        dropped = true
      }
    }
    return dropped
  }

  /** Show `values` on a record at once (undefined: unset). */
  overlay(recordId: string, values: Record<string, Json | undefined>) {
    const prev = this.overlays.get(recordId)
    this.overlays.set(recordId, { values: { ...prev?.values, ...values }, at: Date.now(), pending: (prev?.pending ?? 0) + 1, until: prev?.until ?? 0 })
    this.publish()
  }

  /** The write these records were overlaid (or hidden) for was accepted as Commit `seq`. The cells it changed are at
   * its version from now on: the next write expects it without waiting for the refresh. */
  accepted(recordIds: string[], seq: number, touched: readonly Touched[]) {
    for (const item of touched) {
      const cell = item.entity_id === this.sourceId && item.selector?.kind === 'table_cell' ? item.selector as { record_id?: string; field_id?: string } : null
      const row = cell?.record_id ? this.rows.get(cell.record_id) : undefined
      if (!row || !cell?.record_id || !cell.field_id) continue
      this.rows.set(cell.record_id, { ...row, rev: Math.max(row.rev, item.rev), revs: { ...row.revs, [cell.field_id]: Math.max(row.revs[cell.field_id] ?? 0, item.rev) } })
    }
    for (const id of recordIds) {
      const overlay = this.overlays.get(id)
      if (!overlay) continue
      overlay.pending = Math.max(0, overlay.pending - 1)
      overlay.until = Math.max(overlay.until, seq)
    }
    this.settleOverlays()
    this.publish()
  }

  inserted(recordId: string, values: Record<string, Json>, rev: number) {
    if (this.rows.has(recordId)) return
    const revs = Object.fromEntries(Object.keys(values).map((field) => [field, rev]))
    this.rows.set(recordId, { record_id: recordId, rev, revs, values })
    this.order.push(recordId)
    this.generation += 1
    if (this.listeners) this.scheduleReload()
    this.publish()
  }

  /** A write was refused: show the service's values again. */
  dropOverlay(recordIds: string[]) {
    let any = false
    for (const id of recordIds) any = this.overlays.delete(id) || any
    if (any) this.publish()
  }

  /** Hide records at once (a delete in flight). */
  hide(recordIds: string[]) {
    for (const id of recordIds) {
      const prev = this.overlays.get(id)
      this.overlays.set(id, { values: { __hidden: true }, at: Date.now(), pending: (prev?.pending ?? 0) + 1, until: prev?.until ?? 0 })
    }
    this.publish()
  }
}

const sets = new WeakMap<WorkspaceStore, Map<string, RecordSet>>()

export function recordSet(store: WorkspaceStore, sourceId: string): RecordSet {
  let byId = sets.get(store)
  if (!byId) { byId = new Map(); sets.set(store, byId) }
  let set = byId.get(sourceId)
  if (!set) { set = new RecordSet(store, sourceId); byId.set(sourceId, set) }
  return set
}

const EMPTY: RecordSnapshot = { fields: [], titleField: null, tree: null, base: null, baseKey: null, keyRevs: {}, rows: [], schemaId: null, loading: false, error: null, version: 0 }

/** The live records of a bound table (none without a binding). */
function project(store: WorkspaceStore, source: string, anchor?: string, selector?: Selector, viewId?: string, filter?: FilterNode | null) {
  const view = viewId || (selector?.kind === 'table_view' ? selector.cell_id : undefined)
  const surfaceId = surfaceOf(store, view || (selector ? anchor : undefined))
  return new RecordSet(store, source, { viewId: view, filter, selector, surfaceId })
}

export function useRecords(sourceId: string | null | undefined, anchor?: EntityEnvelope): { set: RecordSet | null; snapshot: RecordSnapshot } {
  const store = useStore()
  const id = anchor?.entity_id
  const selector = sourceId ? anchor?.binding_selectors?.[sourceId] : undefined
  const set = useMemo(() => sourceId ? selector ? project(store, sourceId, id, selector) : recordSet(store, sourceId) : null, [store, sourceId, id, selector])
  const snapshot = useSyncExternalStore(set?.subscribe ?? noopSubscribe, set?.snapshot ?? emptySnapshot)
  const rows = useMemo(() => snapshot.rows.filter((r) => r.values.__hidden === undefined), [snapshot.rows])
  return { set, snapshot: rows === snapshot.rows ? snapshot : { ...snapshot, rows } }
}

export function useProjectedRecords(sourceId?: string, viewId?: string, filter?: FilterNode | null, anchor?: EntityEnvelope, params?: Record<string, Json>) {
  const store = useStore()
  const id = anchor?.entity_id
  const selector = sourceId ? anchor?.binding_selectors?.[sourceId] : undefined
  const key = JSON.stringify([filter ?? null, params])
  const set = useMemo(() => {
    const [extra, values] = JSON.parse(key)
    const selected = selector && values ? { ...selector, params: { ...selector.params, ...values } } : selector
    return sourceId ? project(store, sourceId, id, selected, viewId, extra) : null
  }, [store, sourceId, key, id, selector, viewId])
  return useSyncExternalStore(set?.subscribe ?? noopSubscribe, set?.snapshot ?? emptySnapshot)
}

const noopSubscribe = () => () => {}
const emptySnapshot = () => EMPTY

/** The live records of several tables at once (a calendar's calendars and its to-do table), by table id. */
export function useRecordSets(sourceIds: readonly string[], anchor?: EntityEnvelope): { sets: Map<string, RecordSet>; snapshots: Map<string, RecordSnapshot>; version: number } {
  const store = useStore()
  const key = sourceIds.join('\n')
  const selectors = anchor?.binding_selectors
  const owner = anchor?.entity_id
  const sets = useMemo(() => new Map(key ? key.split('\n').map((id) => [id, selectors?.[id] ? project(store, id, owner, selectors[id]) : recordSet(store, id)]) : []), [store, key, owner, selectors])
  const subscribe = useMemo(() => (listener: () => void) => {
    const offs = [...sets.values()].map((s) => s.subscribe(listener))
    return () => { for (const off of offs) off() }
  }, [sets])
  // the combined version: changes whenever any of the sets publishes
  const version = useSyncExternalStore(subscribe, () => [...sets.values()].reduce((v, s) => v * 31 + s.snapshot().version, 7))
  const snapshots = useMemo(() => {
    void version
    const out = new Map<string, RecordSnapshot>()
    for (const [id, set] of sets) {
      const snap = set.snapshot()
      out.set(id, { ...snap, rows: snap.rows.filter((r) => r.values.__hidden === undefined) })
    }
    return out
  }, [sets, version])
  return { sets, snapshots, version }
}
