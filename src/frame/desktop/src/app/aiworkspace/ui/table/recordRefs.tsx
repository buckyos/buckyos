/* eslint-disable react-refresh/only-export-components -- record references: how one reads, the picker, the title hook */
/* A field that names a record of a table (树形表格 TODO H1: `object_ref` with `ref_purpose: "record"`; the parent of
 * a tree table's record is one). A cell shows the title of the record it names — read a few at a time for the cells on
 * screen and kept current from the change stream — and the picker lists the table's records to choose from, as a tree
 * when the table is one. Placing records (`moving`) greys what they cannot go under: themselves, their own sub-items,
 * and a place that would make the tree deeper than it may be. */

import { createContext, useContext, useMemo, useState, useSyncExternalStore } from 'react'
import { Navigation } from 'lucide-react'
import { navigateHere, placeItem, PLACE_SCHEMA_ID, TRAVEL_MODES, type NavStop, type TravelMode } from '@controls/map'
import { TREE_MAX_LEVELS, canPlaceUnder, recordRef, recordRefId, treeOf, type TreeNode } from 'buckyos'
import type { CommitEvent, FieldDef, Json, QueryRow, TableSourceContent } from '../../api/types'
import { Emitter } from '../../state/emitter'
import { useEntity, useStore, useWriteAccess } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { randomId } from '../../api/ids'
import { describeError } from '../../api/session'
import { DraftRecordForm, useDraftRecord } from './RecordForm'
import { insertRecordOp, missingRecordFields } from './insert'
import type { TablePartition } from './tree'
import { useRecords, type RecordSnapshot } from '../controls/data/records'
import { formatValue, type ValueDef } from '../values'
import './recordRefs.css'

/** The titles of a table's records, read on demand. `null`: the record is gone or may not be read. */
type RecordSummary = { title: string; place?: NavStop }
class Titles {
  private field: Promise<FieldDef | null> | null = null
  private readonly titles = new Map<string, RecordSummary | null>()
  private generation = 0
  private readonly wanted = new Set<string>()
  private timer: number | null = null
  private readonly emitter = new Emitter()
  private off: (() => void) | null = null
  private listeners = 0
  private version = 0
  private readonly store: WorkspaceStore
  private readonly tableId: string

  constructor(store: WorkspaceStore, tableId: string) {
    this.store = store
    this.tableId = tableId
  }

  readonly subscribe = (listener: () => void) => {
    const remove = this.emitter.subscribe(listener)
    this.listeners += 1
    if (this.listeners === 1) {
      const changes = this.store.session.subscribeChanges((event) => this.onChange(event))
      const acl = this.store.session.subscribeAcl(() => {
        this.generation++
        this.titles.clear()
        this.field = null
        this.version++
        this.emitter.emit()
      })
      this.off = () => { changes(); acl() }
    }
    return () => {
      remove()
      this.listeners -= 1
      if (this.listeners === 0) { this.generation++; this.off?.(); this.off = null; this.titles.clear(); this.field = null }
    }
  }

  readonly snapshot = () => this.version

  /** The title, `null` when the record cannot be read, `undefined` while it is being read. */
  get(recordId: string): RecordSummary | null | undefined {
    if (this.titles.has(recordId)) return this.titles.get(recordId)
    this.wanted.add(recordId)
    if (this.timer === null) this.timer = window.setTimeout(() => { this.timer = null; void this.load() }, 0)
    return undefined
  }

  private onChange(event: CommitEvent) {
    const touched = (event.touched ?? []).filter((item) => item.entity_id === this.tableId)
    if (touched.length === 0) return
    this.generation++
    if (touched.every((item) => item.selector?.kind === 'table_cell' && typeof item.selector.record_id === 'string')) {
      for (const item of touched) this.titles.delete(item.selector!.record_id as string)
    } else {
      this.titles.clear()
      this.field = null
    }
    this.version += 1
    this.emitter.emit()
  }

  private async load() {
    const ids = [...this.wanted].filter((id) => !this.titles.has(id))
    this.wanted.clear()
    if (ids.length === 0) return
    const generation = this.generation
    try {
      this.field ??= this.store.session.read<TableSourceContent>(this.tableId).then((t) => t.content.fields.find((f) => f.field_id === t.content.payload.title_field_id) ?? t.content.fields[0] ?? null)
      const field = await this.field
      const places = this.store.outline.get(this.tableId)?.schema_id === PLACE_SCHEMA_ID
      for (let i = 0; i < ids.length; i += 64) {
        if (generation !== this.generation) return
        const batch = ids.slice(i, i + 64)
        const results = await this.store.session.readMany(batch.map((record_id) => ({ entity_id: this.tableId, selector: { kind: 'table_record', record_id } })))
        if (generation !== this.generation) return
        results.forEach((result, j) => {
          const id = batch[j]
          if ('error' in result) { this.titles.set(id, null); return }
          const row = result.content as QueryRow
          const title = field ? formatValue(field, row.values[field.field_id]) : ''
          this.titles.set(id, places ? { title, place: placeItem(id, row.values) } : { title })
        })
      }
    } catch {
      if (generation !== this.generation) return
      this.field = null
      for (const id of ids) this.titles.set(id, null)
    }
    this.version += 1
    this.emitter.emit()
  }
}

const caches = new WeakMap<WorkspaceStore, Map<string, Titles>>()
function titlesOf(store: WorkspaceStore, tableId: string): Titles {
  let byTable = caches.get(store)
  if (!byTable) { byTable = new Map(); caches.set(store, byTable) }
  let titles = byTable.get(tableId)
  if (!titles) { titles = new Titles(store, tableId); byTable.set(tableId, titles) }
  return titles
}

/** The title of a record of `tableId` (`undefined` while reading, `null` when it cannot be read). */
export function useRecordTitle(tableId: string | null | undefined, recordId: string | null | undefined): string | null | undefined {
  const entry = useRecordSummary(tableId, recordId)
  return entry && entry.title
}

function useRecordSummary(tableId: string | null | undefined, recordId: string | null | undefined) {
  const store = useStore()
  const table = useEntity(tableId ?? '')
  const titles = useMemo(() => (tableId ? titlesOf(store, tableId) : null), [store, tableId])
  useSyncExternalStore(titles?.subscribe ?? noSubscribe, titles?.snapshot ?? zero)
  if (!table || table.deleted || !table.capabilities.includes('read')) return null
  return titles && recordId ? titles.get(recordId) : undefined
}
const noSubscribe = () => () => {}
const zero = () => 0

export const RecordPartitionContext = createContext<TablePartition | undefined>(undefined)
export const TravelContext = createContext<TravelMode | undefined>(undefined)
export const travelMode = (value: unknown) => TRAVEL_MODES.find(mode => mode === value)

export function PlaceLink({ place, mode, text }: { place: NavStop; mode?: TravelMode; text?: string }) {
  const { t } = useAiwsText()
  const current = useContext(TravelContext)
  const url = navigateHere(place, { mode: mode ?? current })
  if (!url) return null
  return <a className="aiws-place-link" data-testid="aiws-place-link" target="_blank" rel="noreferrer" href={url}
    aria-label={t('aiworkspace.map.navigateHere')} title={t('aiworkspace.map.navigateHere')}
    onClick={e => e.stopPropagation()} onPointerDown={e => e.stopPropagation()}>
    {text || <Navigation size={14} aria-hidden="true" />}
  </a>
}

export function RecordRefDisplay({ field, value, mode, variant, shownTitle }: { field: ValueDef; shownTitle?: string; value: Json | undefined; mode?: TravelMode; variant?: 'name' | 'link' }) {
  const { t } = useAiwsText()
  const id = recordRefId(value, field.ref_table)
  const entry = useRecordSummary(field.ref_table, id)
  if (!id) return null
  if (variant === 'link') return entry?.place ? <PlaceLink place={entry.place} mode={mode} /> : null
  if (entry === undefined) return <span className="aiws-muted">&nbsp;</span>
  if (entry === null) return <span className="aiws-muted">{t('aiworkspace.table.ref.unavailable')}</span>
  if (entry.place && shownTitle && entry.title?.trim() === shownTitle) return <PlaceLink place={entry.place} mode={mode} text={t('aiworkspace.map.navigateHere')} />
  return <span className="aiws-cell-reference" data-record={id}>
    {entry.title || t('aiworkspace.table.record.untitled')}
    {variant !== 'name' && entry.place && <PlaceLink place={entry.place} mode={mode} />}
  </span>
}

/** The editor of a record reference: the list to choose from, right where the value is. Choosing writes at once. */
export function RecordRefInput({ field, value, recordId, onChange, onCancel, disabled }: {
  field: ValueDef; value: Json | undefined; onChange: (value: Json | undefined) => void; onCancel?: () => void; disabled?: boolean
  /** The record the value belongs to, when the field names its own table: it cannot name itself, nor — as the tree's
   * parent — its sub-items. */
  recordId?: string
}) {
  const { t } = useAiwsText()
  const table = field.ref_table
  if (!table) return null
  const current = recordRefId(value, table)
  if (disabled) return <RecordRefDisplay field={field} value={value} />
  return (
    <span className="aiws-record-input" onKeyDown={(event) => { if (event.key === 'Escape' && onCancel) { event.stopPropagation(); onCancel() } }}>
      <RecordPicker create tableId={table} value={current} noneLabel={t('aiworkspace.data.value.notSet')} moving={recordId ? [recordId] : undefined}
        movingField={'field_id' in field && typeof field.field_id === 'string' ? field.field_id : undefined}
        onPick={(id) => onChange(id ? recordRef(table, id) as unknown as Json : undefined)} />
    </span>
  )
}

export interface RecordPickerProps {
  /** The table whose records are chosen from. */
  tableId: string
  /** The record chosen now (ticked). */
  value?: string | null
  /** Offer "top level" / "none" first, with this text. */
  noneLabel?: string
  /** Records being placed under the one chosen (a tree's "move to…"): they and their sub-items cannot be chosen. */
  moving?: readonly string[]
  /** The field the choice is written to, when `moving` comes from editing a field: it places records only when it is
   * the table's parent field — any other field may name any record but its own. */
  movingField?: string
  create?: boolean
  allowed?: ReadonlySet<string>
  rank?: (row: QueryRow) => number
  onPick: (recordId: string | null, title?: string) => void
}

/** The records of a table to choose one from: a search box, and the records in the table's order — indented when the
 * table is a tree. */
export function RecordPicker({ tableId, create, allowed, rank, value, noneLabel, moving: placed, movingField, onPick }: RecordPickerProps) {
  const { t } = useAiwsText()
  const target = useEntity(tableId)
  const access = useWriteAccess(target, target?.capabilities.includes('append') ? 'append' : 'update')
  const { snapshot } = useRecords(tableId)
  const [adding, setAdding] = useState(false)
  const scope = useContext(RecordPartitionContext)
  const partition = scope && snapshot.fields.some(f => f.field_id === scope.field_id) ? scope : undefined
  const canAdd = create && !(partition && snapshot.tree) && !allowed && target && !target.deleted && target.capabilities.includes('read') && access.editable &&
    !snapshot.error && !snapshot.loading && snapshot.schemaId !== 'buckyos.footprint@1'
  const placing = movingField === undefined || snapshot.tree?.parent_field === movingField
  const moving = placing ? placed : undefined
  const [query, setQuery] = useState('')
  const titleField = snapshot.fields.find((f) => f.field_id === snapshot.titleField) ?? snapshot.fields[0]
  const nodes: TreeNode<QueryRow>[] = useMemo(
    () => (snapshot.tree ? treeOf(snapshot.rows, snapshot.tree, { tableId }) : snapshot.rows.map((row) => ({ row, depth: 0, hasChildren: false, context: false, parent: null }))),
    [snapshot.rows, snapshot.tree, tableId],
  )
  const titleOf = (row: QueryRow) => (titleField ? formatValue(titleField, row.values[titleField.field_id]) : '') || t('aiworkspace.table.record.untitled')
  const blocked = (id: string): string | null => {
    if (!placing) return placed?.includes(id) ? t('aiworkspace.table.ref.itself') : null
    if (!moving?.length || !snapshot.tree) return moving?.includes(id) ? t('aiworkspace.table.ref.underSelf') : null
    for (const m of moving) {
      if (canPlaceUnder(nodes, m, id)) continue
      const node = nodes.find((n) => n.row.record_id === id)
      let up: QueryRow | null = node?.row ?? null
      for (let hops = 0; up && hops <= TREE_MAX_LEVELS; hops += 1) {
        if (up.record_id === m) return t('aiworkspace.table.ref.underSelf')
        up = nodes.find((n) => n.row.record_id === up!.record_id)?.parent ?? null
      }
      return t('aiworkspace.table.ref.tooDeep', { max: TREE_MAX_LEVELS })
    }
    return null
  }
  const q = query.trim().toLowerCase()
  const listed = nodes.filter((n) => (!partition || n.row.values[partition.field_id] === partition.value) && (!allowed || allowed.has(n.row.record_id)) && (!q || titleOf(n.row).toLowerCase().includes(q)))
  if (rank) listed.sort((a, b) => rank(a.row) - rank(b.row))
  if (adding && canAdd) return <CreateReference partition={partition} tableId={tableId} source={snapshot} onPick={onPick} close={() => setAdding(false)} />
  return (
    <div className="aiws-record-picker" data-testid="aiws-record-picker">
      {nodes.length > 8 && <input type="search" className="aiws-record-search" value={query} placeholder={t('aiworkspace.table.ref.search')} aria-label={t('aiworkspace.table.ref.search')} onChange={(event) => setQuery(event.target.value)} />}
      <ul role="listbox" aria-label={t('aiworkspace.table.ref.pick')}>
        {noneLabel && !q && (
          <li><button type="button" role="option" aria-selected={!value} className={`aiws-record-option is-none${!value ? ' is-on' : ''}`} data-testid="aiws-record-none" onClick={() => onPick(null)}>{noneLabel}</button></li>
        )}
        {listed.map((n) => {
          const id = n.row.record_id
          const why = blocked(id)
          return (
            <li key={id}>
              <button type="button" role="option" aria-selected={value === id} aria-disabled={why ? true : undefined} title={why ?? undefined} data-testid="aiws-record-option" data-record={id}
                className={`aiws-record-option${value === id ? ' is-on' : ''}${why ? ' is-blocked' : ''}`} style={{ paddingInlineStart: 8 + (q ? 0 : n.depth) * 16 }}
                onClick={() => { if (!why) onPick(id, titleField && formatValue(titleField, n.row.values[titleField.field_id])) }}>
                {titleOf(n.row)}
              </button>
            </li>
          )
        })}
      </ul>
      {canAdd && <button type="button" data-testid="aiws-ref-new" onClick={() => setAdding(true)}>{t('aiworkspace.table.newRecord')}</button>}
      {snapshot.loading && <div className="aiws-muted aiws-record-empty">{t('aiworkspace.table.ref.loading')}</div>}
      {!snapshot.loading && listed.length === 0 && <div className="aiws-muted aiws-record-empty">{snapshot.error ?? t('aiworkspace.table.ref.noRecords')}</div>}
    </div>
  )
}

function CreateReference({ partition, tableId, source, onPick, close }: { partition?: TablePartition; tableId: string; source: RecordSnapshot; onPick: (id: string, title?: string) => void; close: () => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [record] = useState(() => randomId('r'))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const asked = source.fields.filter(f => !f.submitter && f.field_id !== source.tree?.order_field && f.field_id !== partition?.field_id)
    .map(f => ({ id: f.field_id, name: f.name, def: f, fallback: f.default, sourceId: tableId, base: source.base, testId: 'aiws-ref-field-' + f.field_id }))
  const draft = useDraftRecord(asked)
  const submit = async () => {
    const fields = [...source.fields]
    const values = partition ? { ...draft.values, [partition.field_id]: partition.value } : draft.values
    const missing = missingRecordFields(store.core, fields, source.schemaId, values)
    const errors = { ...draft.invalid }
    for (const id of missing) errors[id] ??= t('aiworkspace.data.record.required', { name: fields.find(f => f.field_id === id)?.name ?? id })
    draft.setErrors(errors)
    if (busy || Object.keys(errors).length) return
    setBusy(true)
    setError('')
    try {
      const outcome = await store.submit({ editId: 'record:' + tableId + ':' + record, label: t('aiworkspace.data.record.add'),
        operations: [insertRecordOp(tableId, fields, record, values)] })
      if (outcome.status === 'accepted' || outcome.status === 'saved_locally') {
        const title = source.titleField && draft.values[source.titleField]
        onPick(record, typeof title === 'string' ? title : undefined)
      }
      else setError(outcome.status === 'conflict' ? t('aiworkspace.datactl.conflict') : outcome.detail || t('aiworkspace.data.record.addFailed'))
    } catch (e) { setError(describeError(e)) } finally { setBusy(false) }
  }
  return <div className="aiws-ref-create" onKeyDown={e => {
    if (e.key === 'Escape') { e.stopPropagation(); close() }
    if (e.key === 'Enter' && e.target instanceof HTMLInputElement) { e.preventDefault(); e.stopPropagation(); void submit() }
  }}>
    <DraftRecordForm fields={asked} draft={draft} ariaLabel={name => t('aiworkspace.data.record.newAria', { name })} />
    {error && <div className="aiws-error" role="alert">{error}</div>}
    <div className="aiws-table-pop-actions">
      <button type="button" disabled={busy} onClick={close}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" disabled={busy} className="is-primary" data-testid="aiws-ref-create" onClick={() => void submit()}>{t('aiworkspace.table.record.add')}</button>
    </div>
  </div>
}
