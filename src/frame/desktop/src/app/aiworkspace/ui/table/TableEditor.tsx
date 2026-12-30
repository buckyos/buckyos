/* The standard table editor (UI 框架 PRD §7.1–§7.3): one editor for a TableSource, used by a table Block (on a
 * canvas or a page), by a data-mode tab and by a phone's full screen. Its title row has the filter, the fields and ⋯;
 * the conditions in force are chips under it; the content is a grid or cards (a phone starts with cards, a computer
 * with the grid, the choice is each person's); the footer counts the loaded records. A
 * record opens in its form (a side panel, or the whole phone screen); records are selected by ticking (computer) or
 * a long press (phone) and the bar at the bottom deletes or copies them. Every write keeps the rules of the grid:
 * capability, the read-only reason, undo, the save state.
 *
 * A tree table (树形表格 TODO H4–H6) shows as its tree unless the view says flat: the first column indented behind fold
 * arrows, what is folded being each person's own; its edits are in `TableTree`. A table with a base date
 * (待办与日历 TODO R4) shows and edits its dates as days counted from it. */

import { usePresetFilter } from '../controls/schedule/presets'
import { stopFields } from '@controls/stops'
import { cardFields } from '@controls/cards'
import { boardField, createValues, displayPatch, displayProblems, effectiveSorts, resolveDisplay, resolveForm, type DisplayDef } from '@controls/tabledefs'
import { footprintFields } from 'buckyos'
import { useDiscussionRecords } from '../notes/scope'
import { createPortal } from 'react-dom'
import { LiveField, type FormField } from './RecordForm'
import { RecordRelations } from './RecordRelations'
import { relationsOf } from './relations'
import { useContext, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from 'react'
import { CalendarClock, ClipboardCopy, Columns3, IndentDecrease, IndentIncrease, Kanban, LayoutGrid, ListChecks, ListFilter, ListTree, Lock, MoreHorizontal, Plus, Rows3, Search, X } from 'lucide-react'
import { LockScope } from '../blocks/editors'
import { BlockTitle } from '../blocks/BlockTitle'
import { useFlowBlock } from '../blocks/flowContext'
import { publishPick, usePick } from '../uimacro/instances'
import { TableBlockContext } from './TableBlockContext'
import { useRecordAction } from '../extensions/useContextAction'
import { FootprintFilters } from './FootprintFilters'
import { FootprintActions } from './FootprintActions'
import type { VisitFields } from './FootprintPanel'
import { TableHeading } from './TableHeading'
import { tableAppearance, cleanRowHeights, inheritedConfig, itemStyles } from './appearance'
import { placeRow, rowOrderOp } from './rowOrder'
import { insertRecordOp, missingRecordFields } from './insert'
import { randomId } from '../../api/ids'
import { describeError, type ReadOk } from '../../api/session'
import type { CellPayload, CommitOutcome, EntityEnvelope, RowOrder, FilterNode, Json, KeyedContent, Operation, QueryRow, SortSpec, TableSourceContent } from '../../api/types'
import type { SubmitOptions } from '../../state/store'
import type { CapturedAnchor } from '../../anchors/registry'
import { useEntity, useLoad, useReadOnlyReason, useStore, useUserState, useVersion, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { consumeIntent, requestIntent, useEditorToolbar, useIntent, type TableIntent } from '../blocks/editorToolbar'
import type { ToolbarItem } from '../blocks/registry'
import { annotatedRecords, requestRecordFocus, useRecordFocus } from '../controls/data/focus'
import { hasParameters, intersectFilters } from '../../api/tableQuery'
import { paramExpression, resolveConfig, useViewParams } from '../controls/schedule/params'
import { useLinkedRecord, chronological } from '../controls/schedule/state'
import { viewKey } from '../controls/data/viewState'
import { useTableBase } from '../baseDate'
import { FieldManager, FloatingFields } from '../FieldManager'
import { quickColumnOps, insertColumnId } from '../fieldOps'
import { copyText } from '../../../../components/delivery'
import { cancelDeferredCopy, copyDeferredWithCommand } from '../canvas/transfer'
import { cellText, COPY_LIMIT, tableClipboard, tableCopiesOf, tableCopyNotice, type TableCopy } from '../import/copyTable'
import { usePhone } from '../shell/shellContext'
import { useAclRev } from '../permissions/aclData'
import { TablePager, isFolded, type Folding, type PagerQuery } from '../tablePager'
import { PhoneEditBar } from './EditBar'
import { FilterSortPanel } from './FilterPanel'
import {
  blockColumns, cellEditId, writeCell, conditionText, conditionsOf, layoutsFor, listedOf, personalColumns, personalOf, personalView, recordSearch, recordTitle, sortText, titleFieldOf, withoutCondition,
  type Column, type ColumnEntry, type PersonalColumns, type SessionView, type TableEditorSize, type TableLayout,
} from './model'
import { publishTableCurrent } from './current'
import { TableRecordPanel, type RecordPanelState } from './RecordPanel'
import { ReadingContext } from '../canvas/reading'
import { TableCards } from './TableCards'
import { CardSetup } from './CardContent'
import { TableBoard } from './TableBoard'
import { RecordPartitionContext, TravelContext, travelMode } from './recordRefs'
import { TableGrid, type CellRef, type TableGridProps } from './TableGrid'
import { ConfirmPop, TableMenu, TablePop, anchorOf, usePop, type AnchorRect, type MenuItem } from './TablePop'
import { BaseDatePanel, treeOffOp, treeOnOps } from './TableSetup'
import { outcomeReason, useTableTree } from './TableTree'
import { orderedInsert, readTreeSnapshot, rowsOutline, tablePartition, treeNodes } from './tree'
import './table.css'
import './tree.css'

export type CellRead = ReadOk<KeyedContent<CellPayload>>
/** "Show the first N rows" of a table view (PRD §4.3, §6 Q9). */
const DEFAULT_ROW_LIMIT = 100
/** What a resting canvas table hands to its editor to write once the editor holds the lock. */
const footprintColumns = new Set(footprintFields().map(f => f.field_id))
const WRITE_INTENTS: ReadonlySet<TableIntent['action']> = new Set(['insertRow', 'insertColumn', 'deleteRows', 'deleteColumns'])

export interface TableEditorBodyProps {
  /** The table-view Block, or the table's synthetic view (`sourceMode`). */
  cell: CellRead
  lockSource?: EntityEnvelope
  sourceMode?: boolean
  size: TableEditorSize
  awaitingLock?: boolean
  readOnly: boolean
  readOnlyReason?: string | null
  compact?: boolean
  annotations: AnnotationMark[]
  onAnnotate?: (anchor: CapturedAnchor) => void
  onActivateAnnotation?: (entityId: string | null) => void
}

interface TablePref extends PersonalColumns {
  row_order?: RowOrder
  config?: Record<string, Json>
  layout?: { phone?: TableLayout; desktop?: TableLayout }
  readingLayout?: { phone?: TableLayout; desktop?: TableLayout }
  foldedGroups?: string[]
  filter?: FilterNode | null
  sorts?: SortSpec[] | null
  /** `false`: this person lists a tree table flat (a table without a Block). */
  tree?: boolean
  /** The rows this person folded, and the ones unfolded against `expand_depth` (a table without a Block). */
  folded?: string[]
  unfolded?: string[]
}

type Panel = 'none' | 'filter' | 'fields'

function useTableSource(sourceId: string, version: number, acl: number) {
  const store = useStore()
  const load = useMemo(() => async () => ({ acl, table: await store.session.read<TableSourceContent>(sourceId) }), [store, sourceId, acl])
  const read = useLoad(load, version)
  return { ...read, data: read.data?.acl === acl && read.data.table.entity_id === sourceId ? read.data.table : undefined }
}

function useTableData({ cell, sourceMode }: TableEditorBodyProps) {
  const store = useStore()
  const cellId = cell.entity_id
  const payload = cell.content.payload
  const sourceId = payload.source_ref?.entity_id ?? ''
  const sourceVersion = useVersion(`e:${sourceId}`)
  const acl = useAclRev()
  const source = useTableSource(sourceId, sourceVersion, acl)

  // ---- personal state: a Block's `block:<id>/table`; the table itself keeps its old `tableview:<id>` entry (phase two §6.1)
  const prefKey = sourceMode ? `tableview:${sourceId}` : `block:${cellId}/table`
  const pref = useUserState<Json>(prefKey) as TablePref | undefined
  const writePref = (change: Partial<TablePref>) => {
    const next: Record<string, unknown> = { ...((store.userState.get<Json>(prefKey) as TablePref | undefined) ?? {}), ...change }
    for (const key of Object.keys(next)) if (next[key] === null || next[key] === undefined) delete next[key]
    store.userState.set(prefKey, Object.keys(next).length > 0 ? (next as Json) : null)
  }
  const previous: SessionView = { filter: pref?.filter ?? null, sorts: pref?.sorts ?? null }
  const schema = source.data?.entity_id === sourceId && !source.error ? source.data.content.fields : undefined
  const sessionView = schema ? personalView(previous, schema) : previous
  const setSessionView = (view: SessionView) => writePref({ filter: view.filter, sorts: view.sorts })
  const obsolete = schema && JSON.stringify(previous) !== JSON.stringify(sessionView)
  const repair = useEffectEvent(() => {
    if (obsolete && store.userState.get<Json>(prefKey) === pref) setSessionView(sessionView)
  })
  useEffect(() => { repair() }, [obsolete, pref, schema])

  // ---- rows
  const rowOrder = sourceMode ? pref?.row_order : payload.row_order
  // a tree table shows as its tree unless the view says flat (a Block's `tree: false`; without a Block this person's
  // choice); a grouped view is flat
  const decl = source.data?.content.payload.tree ?? null
  const flat = sourceMode ? pref?.tree === false : payload.tree === false
  const asTree = Boolean(decl) && !flat && !payload.group
  const tableConfig = source.data?.content.payload.config
  const ownConfig = sourceMode ? pref?.config : payload.config
  const config = useMemo(() => inheritedConfig(tableConfig, ownConfig), [tableConfig, ownConfig])
  const fields = source.data?.content.fields
  const partition = sourceMode ? undefined : tablePartition(payload.config)
  const invalidPartition = partition === null || Boolean(partition && schema && !schema.some(f => f.field_id === partition.field_id && !f.submitter))
  const footprint = source.data?.schema_id === 'buckyos.footprint@1'
  const entries: ColumnEntry[] = useMemo(() => {
    if (!fields) return []
    if (footprint && (sourceMode ? !pref?.order : !payload.fields?.length)) {
      const order = ['place_name', 'kind', 'occurred_at', 'stamp', 'note', 'actor', 'added_by']
      return personalColumns(fields, { ...(sourceMode ? pref : {}), order })
    }
    return sourceMode ? personalColumns(fields, pref ?? {}) : blockColumns(fields, payload.fields)
  }, [fields, footprint, sourceMode, pref, payload.fields])
  const card = useMemo(() => cardFields(config?.card, entries.filter(entry => entry.shown).map(entry => entry.field), (payload.group ? { field: payload.group.field_id, common: '' } : undefined)),
    [config?.card, entries, payload.group])
  const summaryTree = asTree && card?.mode === 'summary'
  const [query, setQuery] = useState('')
  const [fieldId, setFieldId] = useState('')
  const searchFields = useMemo(() => summaryTree
    ? [...new Set([card.title, card.summary].flatMap(f => f?.type === 'text' ? [f] : []))]
    : entries.filter(({ field, shown }) => shown && field.type !== 'json' && (field.type !== 'object_ref' || field.ref_purpose === 'record')).map(e => e.field),
  [summaryTree, card, entries])
  const searchField = searchFields.length > 32 ? searchFields.find(f => f.field_id === fieldId) ?? searchFields[0] : undefined
  const search = useMemo(() => recordSearch(store.core, searchField ? [searchField] : searchFields, query), [store, searchFields, searchField, query])
  const searching = Boolean(search || (summaryTree && (sessionView.filter || payload.filter)))
  const parentId = summaryTree && !searching && !partition ? decl?.parent_field : undefined
  const countRoots = useMemo(() => async () => parentId ? (await store.session.query({ source_id: sourceId, tree: false, limit: 1, fields: [parentId],
    filter: { op: 'cmp', field_id: parentId, operator: 'is_empty' } })).total : undefined, [store, sourceId, parentId])
  const rootCount = useLoad(countRoots, sourceVersion)
  const treeKey = decl ? `${decl.parent_field}/${decl.order_field ?? ''}` : ''
  const dateField = asTree && decl?.order_field ? schema?.find(field => field.field_id === payload.config?.tree_date_field && field.type === 'date')?.field_id : undefined
  const tableBase = useTableBase(sourceId).base
  const dateBase = dateField ? tableBase?.date : null
  // a Block may show only the first rows of its view (B7-3): a display limit, the data keeps every row
  const savedLimit = (payload as { row_limit?: unknown }).row_limit
  const rowLimit = !sourceMode && typeof savedLimit === 'number' ? savedLimit : null
  const savedKey = JSON.stringify([payload.filter ?? null, payload.sorts ?? null, payload.fields ?? null, rowOrder ?? null, payload.tree ?? null, payload.group ?? null])
  const fixedDay = !sourceMode && typeof payload.config?.fixed_day === 'number' && Number.isInteger(payload.config.fixed_day) ? payload.config.fixed_day : null
  const stopConfig = payload.config?.stop_fields ?? payload.config?.card
  const mapped = useMemo(() => stopFields(stopConfig), [stopConfig])
  const routeFields = partition && schema ? JSON.stringify(schema.map(f => f.field_id)) : mapped.view_order && payload.fields?.length && schema ? JSON.stringify([...new Set([
    ...payload.fields.map(f => f.field_id),
    ...[mapped.kind, mapped.choice, mapped.origin, mapped.destination, mapped.method, mapped.path, mapped.walk,
      mapped.walk_asset, mapped.duration_min].filter(id => id && schema.some(f => f.field_id === id)),
  ])]) : ''
  const schedule = useLinkedRecord(!sourceMode && (payload.config?.stop_fields || hasParameters(payload.filter)) ? cellId : undefined, sourceId)
  const day = fixedDay === null ? null : { op: 'cmp' as const, field_id: mapped.date, operator: 'eq', value: 'D' + fixedDay }
  const fixed = intersectFilters(day, partition)
  const same = (a: FilterNode | null, b: FilterNode | null) => a?.op === 'cmp' && b?.op === 'cmp' && a.field_id === b.field_id && a.operator === b.operator && a.value === b.value
  const isFixed = (term: FilterNode | null) => conditionsOf(fixed).some(f => same(term, f))
  const hasFixed = conditionsOf(fixed).every(f => conditionsOf(payload.filter).some(term => same(term, f)))
  const dynamic = !sourceMode && (hasParameters(payload.filter) || hasParameters(sessionView.filter) || !!payload.config?.filter_presets)
  const bound = useViewParams(dynamic ? cellId : undefined)
  const preset = usePresetFilter(sourceMode ? null : payload.config?.filter_presets, bound.values)
  const paused = invalidPartition || (partition && !schema) || preset.loading || schedule.loading || Boolean(schedule.error) || bound.loading || (!schema && !!(previous.filter || previous.sorts))
  // a display may fix its order (`config.fixed`): the reader's own sorts then order what the fixed ones leave equal
  const fixedSorts = !sourceMode && sessionView.sorts?.length && Array.isArray(payload.config?.fixed) && payload.config.fixed.includes('sorts')
    ? effectiveSorts(payload.sorts ?? [], sessionView.sorts, payload.config.fixed) : sessionView.sorts
  const sessionKey = JSON.stringify({ acl, partition, ...sessionView, sorts: dateField ? [{ field_id: dateField, direction: 'asc' }] : fixedSorts, ...(dynamic ? { params: { ...bound.overrides, ...preset.params }, version: bound.version } : {}), filter: intersectFilters(search, intersectFilters(preset.filter, intersectFilters(sessionView.filter, hasFixed ? null : fixed))) })
  const ordered = (payload.config?.stop_order === true && !!mapped.date) && !sessionView.sorts?.length && !payload.sorts?.length && !asTree && !payload.group && !rowOrder
  const orderSpec = ordered && source.data ? JSON.stringify([mapped, source.data.content.base, source.data.content.fields.map(f => f.field_id)]) : ''
  // a table with a view part shows what its bound tables hold: their changes re-read it, and so does every change of
  // its own (a computed column is not in the record a single re-read returns)
  const viewPart = source.data?.content.payload.view
  const dependsKey = viewPart ? Object.values(viewPart.tables ?? {}).map((bound) => bound.entity_id).sort().join('\n') : null
  const { pager, viewportRef } = useMemo(() => {
    const saved = JSON.parse(savedKey) as [FilterNode | null, SortSpec[] | null, unknown, RowOrder | null]
    const session = JSON.parse(sessionKey) as SessionView & Pick<PagerQuery, 'params' | 'partition'>
    const [fields, base, allFields] = orderSpec ? JSON.parse(orderSpec) : []
    const [parent_field, order_field] = treeKey.split('/')
    const query: PagerQuery = {
      ...(dateField ? { datedTree: { decl: { parent_field, order_field }, dateField, dateBase } } : {}),
      paused,
      params: session.params,
      partition: session.partition,
      ...(routeFields ? { fields: JSON.parse(routeFields) as string[] } : {}),
      ...(orderSpec ? { compare: chronological(fields, base), fields: allFields } : {}),
      viewId: sourceMode ? undefined : cellId, sourceId, rowOrder: sourceMode ? saved[3] ?? undefined : undefined, filter: session.filter, sorts: session.sorts,
      orderDependsOnData: Boolean(dependsKey !== null || orderSpec || saved[0] || (saved[1] && saved[1].length > 0) || session.filter || (session.sorts && session.sorts.length > 0)),
      ...(dependsKey ? { depends: dependsKey.split('\n') } : {}),
      ...(sourceMode && treeKey ? { tree: !flat } : {}),
      // a tree's rows move when a parent or an order key changes; its limit counts the matches, not the path to them
      ...(asTree ? { treeFields: treeKey.split('/').filter(Boolean), matchLimit: rowLimit } : {}),
    }
    return { pager: new TablePager(store.session, query), viewportRef: { current: { left: 0, top: 0 } } }
  }, [store, cellId, sourceId, savedKey, sessionKey, sourceMode, treeKey, dateField, dateBase, flat, asTree, rowLimit, paused, orderSpec, dependsKey, routeFields])
  const rows = useSyncExternalStore(pager.subscribe, pager.snapshot)
  const limited = rowLimit !== null && rows.matched > rowLimit
  const shown = limited && !rows.tree ? { ...rows, rows: rows.rows.slice(0, rowLimit), total: rowLimit, done: rows.done || rows.rows.length >= rowLimit } : rows
  useDiscussionRecords(cellId, () => sourceMode ? [] : shown.rows.flatMap((row): [string, string][] => row ? [[sourceId, row.record_id]] : []))

  // ---- what is folded: each person's own (a Block: `block:<id>/view`; without one: this person's preference of the table)
  const foldKey = sourceMode ? prefKey : viewKey(cellId)
  const foldState = useUserState<Json>(foldKey) as { folded?: string[]; unfolded?: string[] } | undefined
  const savedDepth = (sourceMode ? pref?.config : payload.config)?.expand_depth
  const expandDepth = typeof savedDepth === 'number' && savedDepth >= 1 ? Math.floor(savedDepth) : null
  const [temporary, setTemporary] = useState<{ key: string; folded: string[] }>()
  const temporarilyFolded = temporary?.key === sessionKey ? temporary.folded : []
  const foldedKey = JSON.stringify(searching ? [temporarilyFolded, []] : [foldState?.folded ?? [], foldState?.unfolded ?? []])
  const folding = useMemo<Folding | null>(() => {
    if (!asTree) return null
    const [folded, unfolded] = JSON.parse(foldedKey) as [string[], string[]]
    return { expandDepth: searching ? null : expandDepth, folded: new Set(folded), unfolded: new Set(unfolded) }
  }, [asTree, foldedKey, expandDepth, searching])
  useLayoutEffect(() => { pager.setFolding(folding) }, [pager, folding])
  /** Fold or unfold rows for this person; only what differs from the view's own depth is kept. */
  const setFolded = (changes: readonly { id: string; depth: number; fold: boolean }[]) => {
    if (changes.length === 0) return
    if (searching) {
      setTemporary(current => {
        const next = new Set(current?.key === sessionKey ? current.folded : [])
        for (const { id, fold } of changes) { if (fold) next.add(id); else next.delete(id) }
        return { key: sessionKey, folded: [...next] }
      })
      return
    }
    const current = (store.userState.get<Json>(foldKey) as Record<string, Json> | undefined) ?? {}
    const folded = new Set((current.folded as string[] | undefined) ?? [])
    const unfolded = new Set((current.unfolded as string[] | undefined) ?? [])
    for (const { id, depth, fold } of changes) {
      const byDefault = expandDepth !== null && depth >= expandDepth - 1
      folded.delete(id)
      unfolded.delete(id)
      if (fold && !byDefault) folded.add(id)
      if (!fold && byDefault) unfolded.add(id)
    }
    const next: Record<string, Json> = { ...current, folded: [...folded], unfolded: [...unfolded] }
    if (folded.size === 0) delete next.folded
    if (unfolded.size === 0) delete next.unfolded
    store.userState.set(foldKey, Object.keys(next).length > 0 ? next : null)
  }
  // A schema change (field added, renamed, deleted, migrated) changes what a row means: read again.
  const schemaKey = (source.data?.content.fields ?? []).map((field) => `${field.field_id}:${field.def_rev}`).join(',')
  const lastSchema = useRef<string | null>(null)
  useEffect(() => {
    if (lastSchema.current !== null && lastSchema.current !== schemaKey) pager.refresh()
    lastSchema.current = schemaKey
  }, [schemaKey, pager])

  return {
    invalidPartition, tableConfig, ownConfig, config, entries, fields, card, summaryTree, searchFields, searchField, setFieldId, searching,
    query, setQuery, topCount: parentId && !rootCount.error ? rootCount.data : undefined,
    tableBase, parameterValues: bound.values, stopFields: mapped.view_order ? mapped : undefined,
    schedule, fixedDay, fixed, isFixed, cellId, payload, sourceId, source, prefKey, pref, writePref, sessionView, setSessionView, sessionKey,
    rowOrder, pager, paused, viewportRef, rows, rowLimit, limited, shown, decl, flat, asTree, folding, setFolded,
  }
}

export function TableEditorBody(props: TableEditorBodyProps) {
  const data = useTableData(props)
  const session = <TableEditorSession key={JSON.stringify(data.pager.partition)} {...props} data={data} />
  return props.compact ? session : <LockScope entity={props.lockSource} intentKey={props.cell.entity_id}>{session}</LockScope>
}

function TableEditorSession({ cell, sourceMode, size, awaitingLock, readOnly, readOnlyReason, compact, data, annotations, onAnnotate, onActivateAnnotation }: TableEditorBodyProps & { data: ReturnType<typeof useTableData> }) {
  const { t } = useAiwsText()
  const store = useStore()
  const phone = usePhone()
  const block = useContext(TableBlockContext)
  const reading = useContext(ReadingContext)
  const flow = useFlowBlock()
  const titleRelease = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(titleRelease.current), [])
  const interactiveStatic = Boolean(compact && block?.mode === 'edit' && block.depth === 0)
  const showHandles = !compact || interactiveStatic
  const canCopy = showHandles || (block?.mode === 'view' && block.depth === 0)
  const activeBlock = (action: TableIntent | 'add') => {
    if (!interactiveStatic || !block) return
    requestIntent(store, block.cell.entity_id, action)
    block.activateEditor()
  }
  const {
    tableConfig, ownConfig, config, entries, fields, card, summaryTree, searchFields, searchField, setFieldId, searching, query, setQuery, topCount,
    schedule, fixedDay, fixed, isFixed, cellId, payload, sourceId, source, prefKey, pref, writePref, sessionView, setSessionView, sessionKey,
    rowOrder, pager, viewportRef, rows, rowLimit, limited, shown, decl, flat, asTree, folding, setFolded,
  } = data
  const entity = useEntity(sourceId)
  // the table's base date as this reader has it (null: it declares none); a change of it moves what dates compute to
  const base = data.tableBase
  const baseKey = base ? `${base.date ?? ''}/${base.tz ?? ''}` : null
  const lastBase = useRef<string | null | undefined>(undefined)
  useEffect(() => {
    if (lastBase.current !== undefined && lastBase.current !== baseKey) pager.refresh()
    lastBase.current = baseKey
  }, [baseKey, pager])
  const directReason = useReadOnlyReason()
  const device = phone ? 'phone' : 'desktop'
  // the table's own defaults (its layout, its card) under what this Block — or, at the table itself, this person — says
  const appearance = useMemo(() => tableAppearance(config), [config])
  const layoutKey = reading && config?.card ? 'readingLayout' : 'layout'
  const askedLayout: TableLayout = pref?.[layoutKey]?.[device] ?? (layoutKey === 'readingLayout' ? 'cards' : appearance.layout ?? (phone ? 'cards' : 'grid'))
  const setLayout = (next: TableLayout) => writePref({ [layoutKey]: { ...pref?.[layoutKey], [device]: next } })

  // ---- what is open
  const [root, bindRoot] = useState<HTMLDivElement | null>(null)
  const [panel, setPanel] = useState<Panel>('none')
  const [record, setRecord] = useState<RecordPanelState | null>(null)
  const [selection, setSelection] = useState<Set<string> | null>(null)
  const [searchGroups, setSearchGroups] = useState<{ key: string; folded: string[] }>()
  const foldedGroups = searching ? (searchGroups?.key === sessionKey ? searchGroups.folded : undefined) : pref?.foldedGroups
  const [phoneCell, setPhoneCell] = useState<CellRef | null>(null)
  const [editBar, setEditBar] = useState<CellRef | null>(null)
  const [quickEdit, setQuickEdit] = useState<{ row: QueryRow; id: string; at: AnchorRect } | null>(null)
  if (quickEdit && !shown.rows.some(row => row.record_id === quickEdit.row.record_id && !row.tree?.context)) setQuickEdit(null)
  const [reveal, setReveal] = useState<{ record: string; nonce: number }>()
  const pops = usePop<'menu' | 'delete-selected' | 'base-date' | 'cards' | 'find'>()
  // a toolbar button pressed while the Block was only selected names what to open (标准对象的交互改进 §5.2)
  const intentKey = compact && !reading ? '' : cellId
  const intent = useIntent(intentKey)
  const [intentSeen, setIntentSeen] = useState(0)
  const [askedCopy, setAskedCopy] = useState(0)
  if (intent && !intent.table && intent.value !== 'add' && intent.seq !== intentSeen) {
    setIntentSeen(intent.seq)
    if (intent.value === 'copy') setAskedCopy(intent.seq)
    else if (intent.value === 'select') setSelection(new Set())
    else if (intent.value === 'filter' || intent.value === 'fields') setPanel(intent.value)
  }

  // a record's link (控件机制 G12) opens its form
  useRecordFocus(cellId, ({ record, occurrence, nonce }) => {
    flow?.reveal?.()
    if (asTree || occurrence === 'card') setReveal({ record, nonce })
    if (searching) {
      setQuery('')
      if (summaryTree && sessionView.filter) setSessionView({ ...sessionView, filter: null })
    }
    if (occurrence === 'card') { setRecord(null); return }
    if (interactiveStatic) activeBlock({ action: 'openRecord', recordId: record })
    else setRecord({ kind: 'edit', recordId: record })
  })

  // ---- columns: a Block's view lists them; the table itself, this person
  const columns: Column[] = entries.filter((entry) => entry.shown).map(({ field, width }) => ({ field, width }))
  const titleField = fields ? titleFieldOf(fields, source.data?.content.payload.title_field_id) : undefined
  // a mode the shown fields cannot give (a board without a select field, a tree) is the grid: the same rows
  const shownFields = useMemo(() => entries.filter((entry) => entry.shown).map((entry) => entry.field), [entries])
  const layouts = useMemo(() => layoutsFor(shownFields, asTree), [shownFields, asTree])
  const boardBy = useMemo(() => (layouts.includes('board') ? boardField(config, shownFields) : undefined), [layouts, config, shownFields])
  const layout: TableLayout = layouts.includes(askedLayout) && (askedLayout !== 'board' || boardBy) ? askedLayout : 'grid'
  // the record form and what a new record starts with: this Block's (a display names them), else the table's default
  const form = useMemo(() => resolveForm(tableConfig, sourceMode ? undefined : payload.config, null), [tableConfig, sourceMode, payload.config])

  // ---- what may be done here, and why not
  const caps = source.data?.capabilities ?? []
  // rows that are not this table's own records — at a data source, or the result of the table's query — are not edited here
  const queryTable = source.data?.content.payload.data_mode === 'view'
  const external = Boolean(entity?.source ?? source.data?.source) || queryTable
  const partition = pager.partition
  const computedKey = [...Object.keys(source.data?.content.payload.view?.columns ?? {}), ...(partition ? [partition.field_id] : [])].join('\n')
  const computed = useMemo(() => new Set(computedKey ? computedKey.split('\n') : []), [computedKey])
  const canWriteContent = !data.invalidPartition && !external && !readOnly
  const schemaId = source.data?.schema_id ?? entity?.schema_id
  const isFootprint = schemaId === 'buckyos.footprint@1'
  const supportsFootprints = store.session.info().footprint_version === 1
  const styles = itemStyles(schemaId, columns, Boolean(decl))
  const itemStyle = appearance.itemStyle === 'auto' || (isFootprint && !config?.item_style && !card) ? styles[0] : styles.find(s => s.id === appearance.itemStyle)
  const canUpdate = canWriteContent && caps.includes('update')
  const canAppend = canWriteContent && (!isFootprint || supportsFootprints) && caps.some((capability) => capability === 'append' || capability === 'update')
  const canDelete = canWriteContent && (!isFootprint || supportsFootprints) && caps.includes('delete')
  const allowCell = isFootprint ? (row: QueryRow, fieldId: string) => !footprintColumns.has(fieldId) && row.values.attribution === 'self'
    && row.values.added_by === store.session.principal && row.values.actor === store.session.info().did
    : computed.size > 0 ? (_row: QueryRow, fieldId: string) => !computed.has(fieldId) : undefined
  const canStructure = !partition && canWriteContent && caps.includes('structure')
  const canEditView = (interactiveStatic ? block?.readOnlyReason === null : !readOnly) && !sourceMode && cell.capabilities.includes('update')
  const reason = readOnlyReason ?? directReason ?? (queryTable ? t('aiworkspace.table.readOnly.query') : external ? t('aiworkspace.table.readOnly.external')
    : source.data && !caps.some((capability) => capability === 'update' || capability === 'append') ? t('aiworkspace.table.readOnly.noPermission') : null)
  const columnsReason = sourceMode ? null : canEditView ? null : t('aiworkspace.table.readOnly.noView')
  const structureReason = canStructure ? null : reason ?? t('aiworkspace.table.readOnly.noStructure')
  const accepted = (outcome: CommitOutcome) => outcome.status === 'accepted' || outcome.status === 'saved_locally'
  const saveAppearance = async (patch: Record<string, Json>, height?: { id: string; px: number }) => {
    if (!sourceMode && !canEditView) return
    const visible = new Set(rows.rows.map((r) => r.record_id))
    let current = cell
    for (let attempt = 0; attempt < 2; attempt++) {
      const config = sourceMode ? (store.userState.get<Json>(prefKey) as TablePref | undefined)?.config : current.content.payload.config
      const next = { ...config, ...patch }
      if (patch.layout === null) delete next.layout
      if (patch.card === null) delete next.card
      const heights = tableAppearance(next).rowHeights
      if (height) heights[height.id] = height.px
      if (Object.keys(heights).length) next.row_heights = await cleanRowHeights(store.session, sourceId, heights, visible)
      if (sourceMode) { writePref({ config: next }); return }
      const result = await store.submit({ editId: `view:${cellId}:config`, label: t('aiworkspace.table.properties'), operations: [
        { op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'config', value: next, expect: { rev: current.content.key_revs.config ?? 0 } }] },
      ] })
      if ('card' in patch && !accepted(result)) throw new Error(outcomeReason(result))
      if (result.status !== 'conflict') return
      current = await store.session.read<KeyedContent<CellPayload>>(cellId)
    }
  }
  const saveColumns = (next: ColumnEntry[]) => {
    if (sourceMode) { writePref(personalOf(next)); return }
    if (!canEditView) { store.notify('info', columnsReason ?? ''); return }
    void store.submit({ editId: `view:${cellId}`, label: t('aiworkspace.data.view.columnsEdit'), operations: [{ op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'fields', value: listedOf(next) as unknown as Json, expect: { rev: cell.content.key_revs.fields ?? 0 } }] }] })
      .then((result) => { if (result.status === 'conflict') store.versions.bump([`e:${cellId}`]) })
  }

  /** "Copy as table" (表格数据导入 TODO §4.1): the shown columns (or the given ones), every row of the view's filter and
   * order (≤ 20 000), or the selected rows. The clipboard item is written at once (the click's user activation) with its data still being read. */
  const readCopy = ({ only, fieldIds, wholeBlock }: { only?: ReadonlySet<string> | null; fieldIds?: readonly string[]; wholeBlock?: boolean }): TableCopy | Promise<TableCopy> => {
    const shown = fieldIds ? shownFields.filter((field) => fieldIds.includes(field.field_id)) : shownFields
    // whole rows of a tree view: the text is the indented list of their titles (树形表格 TODO H5); the typed table stays
    const copied = (picked: QueryRow[], total = picked.length) => {
      const typed = tableClipboard(shown, picked, base)
      const text = !wholeBlock && asTree && !fieldIds && titleField ? rowsOutline(picked, (row) => recordTitle(titleField, row, '')) : typed.text
      return { html: typed.html, text, fields: shown, rows: picked, total, base: base ?? null }
    }
    if (only) return copied(rows.rows.filter((row) => row && only.has(row.record_id)))
    const view = (all: readonly QueryRow[], total: number) => copied(all.filter((row) => !row.tree?.context), total)
    const current = pager.snapshot()
    if (wholeBlock && current.done && !current.loading && !current.error && !(current.tree && rowLimit !== null)) {
      return view(pager.loaded().slice(0, COPY_LIMIT), current.matched)
    }
    return pager.fetchAll(COPY_LIMIT).then(({ rows, total }) => view(rows, total))
  }
  useLayoutEffect(() => {
    if (!block || block.depth !== 0 || data.paused || !shownFields.length || source.error) return
    const copies = tableCopiesOf(store)
    const read = () => readCopy({ wholeBlock: true })
    copies.set(cellId, read)
    return () => { if (copies.get(cellId) === read) copies.delete(cellId) }
  })
  const copyRows = (only: ReadonlySet<string> | null, fieldIds?: readonly string[]) => {
    const data = Promise.resolve().then(() => readCopy({ only, fieldIds }))
    // the BuckyOS typed table (HTML) and its TSV, one clipboard item (剪贴板规范 §2.2, §3.1)
    const written = copyDeferredWithCommand(['text/plain', 'text/html'], data.then((d) => ({ 'text/plain': d.text, 'text/html': d.html })))
    void Promise.all([written, data]).then(([result, copied]) => {
      if (result.cancelled) return
      if (!result.ok) throw new Error(t('aiworkspace.data.table.clipboardRefused'))
      store.notify('info', tableCopyNotice(copied))
    }).catch((error: unknown) => store.notify('error', t('aiworkspace.data.table.copyFailed', { reason: describeError(error) })))
  }
  const copyCell = (recordId: string, fieldId: string) => {
    const row = rows.rows.find((r) => r?.record_id === recordId)
    const field = fields?.find((f) => f.field_id === fieldId)
    if (!row || !field) return
    // a large table still being copied must not land on top of this
    cancelDeferredCopy()
    copyText(cellText(field, row.values[fieldId], base)).then(() => store.notify('info', t('aiworkspace.data.table.copiedCell')),
      (error: unknown) => store.notify('error', t('aiworkspace.data.table.copyFailed', { reason: describeError(error) })))
  }
  // the Block toolbar's "copy as table" reaches the editor as an intent (once per request: effects run twice on a development mount)
  const copyRef = useRef(copyRows)
  useEffect(() => { copyRef.current = copyRows })
  const copiedFor = useRef(0)
  const columnsReady = columns.length > 0
  useEffect(() => { if (askedCopy && columnsReady && copiedFor.current !== askedCopy) { copiedFor.current = askedCopy; copyRef.current(null) } }, [askedCopy, columnsReady])

  // ---- selection
  const toggle = (id: string, on: boolean) => setSelection((current) => { const next = new Set(current ?? []); if (on) next.add(id); else next.delete(id); return next })
  const toggleAll = (on: boolean) => setSelection(on ? new Set(rows.rows.filter(Boolean).map((row) => row.record_id)) : new Set())
  const deleteSelected = async () => {
    if (!selection || selection.size === 0) return
    const outcome = await deleteRecords([...selection])
    if (outcome && accepted(outcome)) setSelection(null)
  }

  const setRowLimit = (limit: number | null) => store.submit({
    editId: `view:${cellId}`, label: t('aiworkspace.datasource.rows.edit'),
    operations: [limit === null
      ? { op: 'entity.unset_keys', entity_id: cellId, keys: [{ key: 'row_limit', expect: { rev: cell.content.key_revs.row_limit ?? 0 } }] }
      : { op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'row_limit', value: limit, expect: { rev: cell.content.key_revs.row_limit ?? 0 } }] }],
  })

  // ---- the table's displays (Table 内核与扩展 TODO E1, E3): a Block is bound to one by writing what it says into the Block
  const displayKey = JSON.stringify(tableConfig?.displays ?? [])
  const displays = useMemo(() => {
    const list = JSON.parse(displayKey) as DisplayDef[]
    return list.filter((d) => d && typeof d.id === 'string').map((d) => ({ id: d.id, title: d.title ?? d.id, problem: fields ? displayProblems(d, fields).join(', ') : '' }))
  }, [displayKey, fields])
  const applyDisplay = async (id: string) => {
    const display = resolveDisplay(tableConfig, id)
    if (!display || sourceMode || !canEditView) return
    const current = await store.session.read<KeyedContent<CellPayload>>(cellId)
    const revs = current.content.key_revs
    const patch = displayPatch(display, (current.content.payload.config ?? {}) as Record<string, unknown>)
    const keys = [{ key: 'config', value: patch.config as Json, expect: { rev: revs.config ?? 0 } }, { key: 'sorts', value: patch.sorts as Json, expect: { rev: revs.sorts ?? 0 } },
      ...(patch.filter ? [{ key: 'filter', value: patch.filter as Json, expect: { rev: revs.filter ?? 0 } }] : [])]
    const outcome = await store.submit({ editId: `view:${cellId}`, label: t('aiworkspace.table.display.apply', { name: display.title ?? display.id }), operations: [
      { op: 'entity.set_keys', entity_id: cellId, keys },
      ...(!patch.filter && current.content.payload.filter ? [{ op: 'entity.unset_keys' as const, entity_id: cellId, keys: [{ key: 'filter', expect: { rev: revs.filter ?? 0 } }] }] : []),
    ] })
    if (!accepted(outcome)) store.notify('error', outcomeReason(outcome))
  }
  /** Write the table's `config` (its displays, its defaults): a change of the table's definition. */
  const saveTableConfig = async (change: (config: Record<string, Json>) => Record<string, Json>, more: Operation[] = []) => {
    const current = await store.session.read<TableSourceContent>(sourceId)
    const next = change({ ...current.content.payload.config })
    const outcome = await store.submit({ editId: `table:${sourceId}:config`, label: t('aiworkspace.table.properties'), operations: [
      { op: 'entity.set_keys', entity_id: sourceId, keys: [{ key: 'config', value: next, expect: { rev: current.content.key_revs.config ?? 0 } }] }, ...more,
    ] })
    if (!accepted(outcome)) throw new Error(outcomeReason(outcome))
  }
  /** This Block's filter, order, layout and card as a display of the table; the Block is bound to it. */
  const saveDisplay = async (title: string) => {
    const id = randomId('d')
    const own = (payload.config ?? {}) as Record<string, Json>
    const display = {
      id, title, ...(payload.filter ? { filter: payload.filter } : {}), ...(payload.sorts?.length ? { sorts: payload.sorts } : {}),
      config: { layout, ...(config?.card ? { card: config.card } : {}), ...(pager.datedTree ? { tree_date_field: pager.datedTree.dateField } : {}) },
      ...(own.fixed ? { fixed: own.fixed } : {}), ...(own.form ? { form: own.form } : {}), ...(own.create_defaults ? { create_defaults: own.create_defaults } : {}),
    } as unknown as Json
    await saveTableConfig((table) => ({ ...table, displays: [...(Array.isArray(table.displays) ? table.displays : []), display] }),
      [{ op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'config', value: { ...own, display: id }, expect: { rev: cell.content.key_revs.config ?? 0 } }] }])
  }
  // what a record added here starts with: the display's declared values, never read back out of the filter
  const starts = useMemo(() => (fields && !sourceMode ? createValues(fields, resolveConfig(payload.config, data.parameterValues) as Record<string, Json>, {}, (field) => computed.has(field.field_id) && field.field_id !== partition?.field_id) as Record<string, Json> : {}), [fields, sourceMode, payload.config, data.parameterValues, computed, partition])

  type Side = 'before' | 'after'
  const sorted = Boolean((sessionView.sorts?.length ?? 0) || payload.sorts?.length || payload.config?.stop_order)
  const staticWrite = interactiveStatic && block?.readOnlyReason === null && !external
  const allowRow = canAppend || ((!isFootprint || supportsFootprints) && staticWrite && caps.some((cap) => cap === 'append' || cap === 'update'))
  const canChangeFields = canStructure || (!partition && staticWrite && caps.includes('structure'))
  const allowColumn = canChangeFields && (!payload.fields?.length || canEditView || sourceMode)
  const allowMove = (!compact && !readOnly || staticWrite) && !external && (sourceMode || canEditView) && !sorted
  const [focusRequest, setFocusRequest] = useState<TableGridProps['focusRequest']>()
  const [addedOutside, setAddedOutside] = useState<string | null>(null)
  const anchor = useRef<{ id: string; side: Side; index?: number } | null>(null)
  const inserting = useRef(false)
  type PendingInsert = { id: string; submission: SubmitOptions; expectedIndex: number; personalRank?: string }
  const unresolved = useRef<(PendingInsert & { key: string }) | null>(null)
  const [pendingRow, setPendingRow] = useState<{ id: string; before: typeof rows.rows; expectedIndex: number } | null>(null)
  useEffect(() => {
    if (pendingRow) pager.ensure(Math.min(pendingRow.expectedIndex, rowLimit === null ? Infinity : rowLimit - 1))
  }, [pager, pendingRow, rowLimit])
  if (pendingRow && !rows.loading && (shown.done || shown.rows.length > pendingRow.expectedIndex) && pendingRow.before !== rows.rows) {
    setPendingRow(null)
    const actual = shown.rows.findIndex((r) => r.record_id === pendingRow.id)
    if (actual >= 0 && (!sorted || actual === pendingRow.expectedIndex)) setFocusRequest((f) => ({ recordId: pendingRow.id, action: 'focus', seq: (f?.seq ?? 0) + 1 }))
    else setAddedOutside(pendingRow.id)
  }
  const prepareInsert = async (recordId: string, values: Record<string, Json>, definitions: NonNullable<typeof fields>): Promise<PendingInsert> => {
    const ordered = pager.datedTree ?? (decl && (partition || (summaryTree && decl.order_field)) ? { decl } : null)
    const snapshot = ordered || partition ? await readTreeSnapshot(store.session, sourceId, partition) : null
    if (ordered && snapshot) values = orderedInsert({ ...ordered, partition, sourceId, nodes: treeNodes(snapshot.rows, ordered.decl, sourceId) }, values)
    else if (partition) values = { ...values, [partition.field_id]: partition.value }
    const ops = [insertRecordOp(sourceId, definitions, recordId, values)]
    const target = anchor.current
    let personalRank: string | undefined
    if (target && !sorted) {
      if (!sourceMode && !canEditView) throw new Error(t('aiworkspace.table.readOnly.noView'))
      const row = rows.rows.find((r) => r.record_id === target.id) ?? (await store.session.read<QueryRow>(sourceId, { kind: 'table_record', record_id: target.id })).content
      const next = placeRow(store.core, rowOrder, recordId, row, target.side)
      if (sourceMode) personalRank = next[recordId]
      else ops.push(rowOrderOp(cell, next))
    }
    const submission = { editId: `record:${sourceId}:${recordId}`, label: t('aiworkspace.data.record.add'), operations: ops, preconditions: snapshot?.preconditions, mine: values, hasMine: true }
    const expectedIndex = target ? (target.index ?? rows.rows.findIndex((r) => r.record_id === target.id)) + Number(target.side === 'after')
      : rows.rows.length || rows.done ? rows.total : source.data?.content.record_count ?? 0
    return { id: recordId, submission, personalRank, expectedIndex }
  }
  const insert = async (recordId: string, values: Record<string, Json>) => {
    if (!fields || !canAppend) throw new Error(reason ?? t('aiworkspace.blocks.noPermission'))
    const prior = unresolved.current
    const request = prior ?? await prepareInsert(recordId, values, fields)
    const outcome = prior ? await store.retry(prior.submission, prior.key) : await store.submit(request.submission)
    if (outcome.status === 'unknown') {
      unresolved.current = { ...request, key: outcome.idempotency_key }
      store.notify('error', outcome.detail)
      return outcome
    }
    unresolved.current = null
    if (accepted(outcome)) {
      if (request.personalRank) {
        const current = store.userState.get<Json>(prefKey) as TablePref | undefined
        writePref({ row_order: { ...current?.row_order, [request.id]: request.personalRank } })
      }
      setAddedOutside(null)
      setPendingRow({ id: request.id, before: pager.snapshot().rows, expectedIndex: request.expectedIndex })
      pager.refresh()
    } else if (outcome.status === 'conflict') store.versions.bump([`e:${cellId}`])
    return outcome
  }
  // ---- the record this editor is on (§5.5): the one open in the form, else the row of the current cell
  const [focusedRecord, setFocusedRecord] = useState<string | null>(null)
  const [lastParams, setLastParams] = useState(schedule.paramKey)
  if (schedule.enabled && lastParams !== schedule.paramKey) {
    setLastParams(schedule.paramKey)
    setSelection(null)
    setFocusedRecord(null)
    setPhoneCell(null)
    setFocusRequest(undefined)
  }
  const located = schedule.selected ?? reveal
  const highlight = located?.record
  const highlightIndex = highlight ? shown.rows.findIndex(row => row?.record_id === highlight) : -1
  const notified = useRef<typeof located>(undefined)
  const unfold = (ids: readonly string[]) => {
    const loaded = pager.loaded()
    setFolded(ids.flatMap((id) => {
      const row = loaded.find((r) => r.record_id === id)
      // a row that gets its first sub-item folds by the view's depth like any other
      return row?.tree && isFolded(folding, { ...row, tree: { ...row.tree, has_children: true } }) ? [{ id, depth: row.tree.depth, fold: false }] : []
    }))
  }
  const expandPath = useEffectEvent((ids: string[]) => unfold(ids))
  useEffect(() => {
    if (!located || schedule.loading || rows.error || highlightIndex !== -1 || rows.loading) return
    if (asTree && located === reveal) {
      const loaded = pager.loaded()
      const index = loaded.findIndex(row => row.record_id === located.record)
      if (index >= 0) {
        let depth = loaded[index].tree?.depth ?? 0
        const ids: string[] = []
        for (let i = index - 1; i >= 0 && depth; i--) {
          if ((loaded[i].tree?.depth ?? 0) >= depth) continue
          ids.push(loaded[i].record_id)
          depth--
        }
        expandPath(ids)
        return
      }
    }
    if (!shown.done) { pager.ensure(shown.rows.length); return }
    if (located === reveal) return
    if (notified.current !== located) store.notify('info', t('aiworkspace.map.hiddenStop'))
    notified.current = located
  }, [located, reveal, asTree, schedule.loading, rows.error, rows.loading, shown.done, shown.rows.length, highlightIndex, pager, store, t])
  // the form's record stays current once the form is closed (its previous / next move the table along)
  const openRecord = record?.kind === 'edit' ? record.recordId : null
  if (openRecord && openRecord !== focusedRecord) setFocusedRecord(openRecord)
  const rowOf = (id: string | null | undefined) => (id ? rows.rows.findIndex((row) => row?.record_id === id) : -1)
  const currentId = [openRecord, phoneCell?.recordId, focusedRecord].find((id) => rowOf(id) >= 0) ?? null
  const currentIndex = rowOf(currentId)
  const currentTitle = currentIndex >= 0 ? recordTitle(titleField, rows.rows[currentIndex], '') || null : null

  // ---- the tree (树形表格 TODO H5, H6)
  /** A sub-item with the values that put it under its parent; why it was not added, or null. */
  const insertChild = async (values: Record<string, Json>, parentId: string): Promise<string | null> => {
    if (!canAppend || !fields || inserting.current || record?.kind === 'new') return null
    anchor.current = null
    unfold([parentId])
    if (form || missingRecordFields(store.core, fields, schemaId, { ...starts, ...values }).length) { setRecord({ kind: 'new', preset: values }); return null }
    inserting.current = true
    const failed = await insert(unresolved.current?.id ?? randomId('r'), { ...starts, ...values }).then((outcome) => (accepted(outcome) ? null : outcomeReason(outcome)), describeError)
    inserting.current = false
    return failed
  }
  const [visit, setVisit] = useState<string>()
  const itemFields = payload.config?.item_fields as VisitFields | undefined
  const checkin = itemFields?.checkin === true && payload.bindings?.footprints?.entity_id ? (id: string) => setVisit(id) : undefined
  const actionTitle = useRecordAction(!sourceMode && block ? cellId : undefined, sourceId)
  const rowActions = (id: string): MenuItem[] => {
    const row = rows.rows.find(r => r?.record_id === id)
    if (!row || row.tree?.context) return []
    return [
      ...(checkin ? [{ id: 'checkin', label: t('aiworkspace.foot.visitNow'), run: () => checkin(id) }] : []),
      ...(actionTitle ? [{ id: 'record-action', label: actionTitle, run: () => {
        if (interactiveStatic) activeBlock({ action: 'openRecord', recordId: id })
        else setRecord({ kind: 'edit', recordId: id })
      } }] : []),
    ]
  }
  const tree = useTableTree({
    rowActions, tableConfig,
    cardActionsInMenu: layout === 'cards' && summaryTree && card?.actions === 'menu' && !compact,
    pager, cell, sourceId, sourceMode: Boolean(sourceMode), decl, shown: asTree, fields, titleField, rowOrder, sorted,
    canUpdate, canAppend, canDelete, canEditView, currentId,
    folded: (row) => isFolded(folding, row),
    onFold: (row) => {
      setReveal(undefined)
      setFolded([{ id: row.record_id, depth: row.tree?.depth ?? 0, fold: !isFolded(folding, row) }])
    },
    onUnfold: unfold,
    writeRowOrder: (order) => writePref({ row_order: order }),
    onInsertChild: insertChild,
    onStartSelect: (id) => setSelection(new Set([id])),
    onDeleted: (ids) => {
      setSelection((current) => (current && ids.some((id) => current.has(id)) ? null : current))
      setRecord((current) => (current?.kind === 'edit' && ids.includes(current.recordId) ? null : current))
    },
  })
  const newRecord = () => {
    if (interactiveStatic) { activeBlock('add'); return }
    if (!canAppend || inserting.current || record?.kind === 'new') return
    anchor.current = null
    setPanel('none')
    setRecord({ kind: 'new' })
  }
  const insertRow = async (anchorId?: string, side: Side = 'after', rowIndex?: number) => {
    const index = rowIndex ?? (anchorId ? rows.rows.findIndex((r) => r.record_id === anchorId) : undefined)
    if (interactiveStatic) { activeBlock({ action: 'insertRow', recordId: anchorId, side, rowIndex: index }); return }
    if (!canAppend || !fields || inserting.current || record?.kind === 'new') return
    if (isFootprint) { newRecord(); return }
    inserting.current = true
    try {
      // next to a row of a tree: its sibling, by the table's own order where it has one
      const beside = anchorId && asTree ? await tree.siblingValues(anchorId, side) : {}
      anchor.current = anchorId && !(asTree && decl?.order_field) ? { id: anchorId, side, index } : null
      // a table with a record form adds through it; without one a row is added at once, with what the display declares
      if (form || missingRecordFields(store.core, fields, schemaId, { ...starts, ...beside }).length) { setRecord({ kind: 'new', preset: beside }); return }
      await insert(unresolved.current?.id ?? randomId('r'), { ...starts, ...beside })
    }
    catch (e) { store.notify('error', String(e)) }
    finally { inserting.current = false }
  }
  const insertColumn = async (anchorId?: string, side: Side = 'after') => {
    if (interactiveStatic) { activeBlock({ action: 'insertColumn', fieldId: anchorId, side }); return }
    if (!allowColumn || !fields) return
    const { fieldId, operations } = quickColumnOps(store.core, sourceId, cell, fields, anchorId, side)
    const result = await store.submit({ editId: `schema:${sourceId}:${fieldId}`, label: t('aiworkspace.data.field.addColumn'), operations })
    if (accepted(result) && sourceMode) writePref({ order: insertColumnId(entries.map((e) => e.field.field_id), fieldId, anchorId, side) })
    if (result.status === 'conflict') store.versions.bump([`e:${cellId}`, `e:${sourceId}`])
  }
  const moveRow = async (id: string, targetId: string, side: Side) => {
    const row = pager.snapshot().rows.find((r) => r.record_id === targetId)
    if (!row || !allowMove) return
    const next = placeRow(store.core, rowOrder, id, row, side)
    if (sourceMode) writePref({ row_order: next })
    else {
      const result = await store.submit({ editId: `view:${cellId}:row_order`, label: t('aiworkspace.table.moveRow'), operations: [rowOrderOp(cell, next)] })
      if (result.status === 'conflict') store.versions.bump([`e:${cellId}`])
    }
  }
  /** Records deleted in one commit (the grid asked first); on a resting canvas table the editor takes over to do it. */
  const deleteRecords = async (ids: string[]) => {
    if (interactiveStatic) { activeBlock({ action: 'deleteRows', ids }); return }
    if (!canDelete || !ids.length) return
    if (tree.askDelete) { tree.askDelete(ids, anchorOf(root)); return }
    const records = await Promise.all(ids.map(async (id) => {
      const row = rows.rows.find((r) => r?.record_id === id) ?? (await store.session.read<QueryRow>(sourceId, { kind: 'table_record', record_id: id })).content
      if (partition && row.values[partition.field_id] !== partition.value) throw new Error(t('aiworkspace.datasource.contacts.changed'))
      return { record_id: id, expect: { rev: row.rev } }
    }))
    const outcome = await store.submit({
      editId: `records:${sourceId}:${randomId().slice(0, 6)}`, label: t('aiworkspace.table.selection.deleteEdit', { count: records.length }),
      operations: [{ op: 'table.delete_records', source_id: sourceId, records }],
    })
    if (accepted(outcome)) setSelection((current) => current && new Set([...current].filter((id) => !ids.includes(id))))
    return outcome
  }
  /** Fields deleted from the table in one commit; this view's own column list drops them in the same commit. */
  const deleteFields = async (ids: string[]) => {
    if (interactiveStatic) { activeBlock({ action: 'deleteColumns', ids }); return }
    const doomed = fields?.filter((field) => ids.includes(field.field_id)) ?? []
    if (!canChangeFields || !doomed.length) return
    // the view's list first: undo runs the inverses backwards, and a view may only list live fields
    const operations: Operation[] = []
    const listed = payload.fields
    if (!sourceMode && canEditView && listed?.some((entry) => ids.includes(entry.field_id))) {
      operations.push({ op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'fields', value: listed.filter((entry) => !ids.includes(entry.field_id)) as unknown as Json, expect: { rev: cell.content.key_revs.fields ?? 0 } }] })
    }
    for (const field of doomed) operations.push({ op: 'table.delete_field', source_id: sourceId, field_id: field.field_id, expect: { rev: field.def_rev } })
    const label = doomed.length === 1 ? t('aiworkspace.data.field.deleteEdit', { name: doomed[0].name }) : t('aiworkspace.table.grid.deleteColumnsEdit', { count: doomed.length })
    const outcome = await store.submit({ editId: `schema:${sourceId}:${randomId().slice(0, 6)}`, label, operations })
    if (outcome.status === 'conflict') store.versions.bump([`e:${cellId}`, `e:${sourceId}`])
    return outcome
  }
  const readyIntent = fields && (!readOnly || (!intent?.table && intent?.value !== 'add')) ? intent : undefined
  if (readyIntent?.table && readyIntent.seq !== intentSeen) {
    const task = readyIntent.table
    setIntentSeen(readyIntent.seq)
    if (task.action === 'edit' || task.action === 'rename') {
      setFocusRequest({ action: task.action, recordId: task.recordId ?? '', fieldId: task.fieldId, seq: (focusRequest?.seq ?? 0) + 1 })
    }
    if (task.action === 'openRecord' && task.recordId) setRecord({ kind: 'edit', recordId: task.recordId })
  }
  const writeByIntent = useEffectEvent(async (task: TableIntent | 'add') => {
    if (task === 'add') newRecord()
    else if (task.action === 'insertColumn') await insertColumn(task.fieldId, task.side)
    else if (task.action === 'deleteRows') await deleteRecords(task.ids ?? [])
    else if (task.action === 'deleteColumns') await deleteFields(task.ids ?? [])
    else await insertRow(task.recordId, task.side, task.rowIndex)
  })
  const consumed = useRef(0)
  useEffect(() => {
    if (!readyIntent || consumed.current === readyIntent.seq) return
    consumed.current = readyIntent.seq
    consumeIntent(store, intentKey, readyIntent)
    const task = readyIntent.table
    if (task?.rowIndex !== undefined) pager.ensure(task.rowIndex)
    // eslint-disable-next-line react-hooks/set-state-in-effect -- deliver the pending canvas click once the editor holds its lock
    if (readyIntent.value === 'add' || (task && WRITE_INTENTS.has(task.action))) void writeByIntent(task ?? 'add').catch((e) => store.notify('error', String(e)))
  }, [readyIntent, intentKey, pager, store])
  /** This view lists the tree table flat, or as its tree again. */
  const setFlat = async (next: boolean) => {
    if (sourceMode) { writePref({ tree: next ? false : undefined }); return }
    const expect = { rev: cell.content.key_revs.tree ?? 0 }
    const outcome = await store.submit({
      editId: `view:${cellId}:tree`, label: next ? t('aiworkspace.table.tree.showFlat') : t('aiworkspace.table.tree.showTree'),
      operations: [next ? { op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'tree', value: false, expect }] } : { op: 'entity.unset_keys', entity_id: cellId, keys: [{ key: 'tree', expect }] }],
    })
    if (outcome.status === 'conflict') store.versions.bump([`e:${cellId}`])
    tree.say(accepted(outcome) ? null : outcomeReason(outcome))
  }
  /** The table's records form a tree from now on (a parent field and an order field are added), or no longer. */
  const declareTree = async (on: boolean) => {
    if (!source.data || !canStructure) return
    const made = on ? treeOnOps(source.data, !sourceMode && canEditView ? cell : null, { parent: t('aiworkspace.table.tree.parentField'), order: t('aiworkspace.table.tree.orderField') }) : null
    const outcome = await store.submit({
      editId: `schema:${sourceId}:tree`, label: on ? t('aiworkspace.table.tree.turnOn') : t('aiworkspace.table.tree.turnOff'),
      operations: made ? made.operations : [treeOffOp(source.data)],
    })
    if (outcome.status === 'conflict') store.versions.bump([`e:${cellId}`, `e:${sourceId}`])
    // without a Block the columns are this person's: the two new fields stay out of them
    if (made && accepted(outcome) && sourceMode) writePref({ hidden: [...new Set([...(pref?.hidden ?? []), ...made.added])] })
    tree.say(accepted(outcome) ? null : outcomeReason(outcome))
  }
  // ---- the title row's tools: in the near toolbar on a free canvas, drawn here elsewhere
  const togglePanel = (next: Panel) => setPanel(panel === next ? 'none' : next)
  const filtered = Boolean(sessionView.filter || sessionView.sorts)
  const canFields = canStructure || columnsReason === null
  const searchEnabled = searchFields.length > 0
  const showSearch = searchEnabled && (typeof config?.show_search === 'boolean' ? config.show_search : summaryTree)
  const canShareHeading = showSearch && !phone && !summaryTree && !searchField && !isFootprint && (!flow || !!flow.tableHeading)
  const [wide, setWide] = useState(false)
  useLayoutEffect(() => {
    if (!root || !canShareHeading) return
    const observer = new ResizeObserver(([entry]) => setWide(entry.contentRect.width >= 560))
    observer.observe(root)
    return () => observer.disconnect()
  }, [root, canShareHeading])
  const searchInHeading = canShareHeading && wide
  const changeQuery = (value: string) => {
    setReveal(undefined)
    setSelection(null)
    setQuery(value)
  }
  const findRecords = () => pops.openAt('find', pops.pop?.anchor ?? anchorOf(root))
  const filterLabel = filtered ? t('aiworkspace.data.table.filterSortSession') : payload.filter || payload.sorts?.length ? t('aiworkspace.data.table.filterSortSaved') : t('aiworkspace.data.table.filterSort')
  // what the table is: a tree, a table whose dates count from a base date
  const setupItems: (MenuItem | 'separator')[] = compact || !source.data ? [] : [
    'separator',
    ...(decl && (sourceMode || canEditView) ? [flat
      ? { id: 'table-tree-show', label: t('aiworkspace.table.tree.showTree'), icon: <ListTree size={14} />, run: () => { void setFlat(false) } }
      : { id: 'table-tree-flat', label: t('aiworkspace.table.tree.showFlat'), icon: <Rows3 size={14} />, run: () => { void setFlat(true) } }] : []),
    decl
      ? { id: 'table-tree-off', label: t('aiworkspace.table.tree.turnOff'), icon: <ListTree size={14} />, disabled: structureReason ?? false, run: () => { void declareTree(false) } }
      : { id: 'table-tree-on', label: t('aiworkspace.table.tree.turnOn'), icon: <ListTree size={14} />, disabled: structureReason ?? false, run: () => { void declareTree(true) } },
    { id: 'table-base-date', label: t('aiworkspace.table.base.menu'), icon: <CalendarClock size={14} />, run: () => pops.openAt('base-date', pops.pop?.anchor ?? anchorOf(root)) },
  ]
  const menuItems: (MenuItem | 'separator')[] = [
    layout === 'grid'
      ? { id: 'table-layout-cards', label: t('aiworkspace.table.layout.showCards'), icon: <LayoutGrid size={14} />, run: () => setLayout('cards') }
      : { id: 'table-layout-grid', label: t('aiworkspace.table.layout.showGrid'), icon: <Rows3 size={14} />, run: () => setLayout('grid') },
    ...(layout !== 'board' && boardBy ? [{ id: 'table-layout-board', label: t('aiworkspace.table.layout.showBoard'), icon: <Kanban size={14} />, run: () => setLayout('board') }] : []),
    ...(allowRow ? [{ id: 'table-add', label: t('aiworkspace.table.newRecord'), icon: <Plus size={14} />, run: newRecord }] : []),
    ...(searchEnabled ? [{ id: 'table-find', label: t('aiworkspace.table.find'), icon: <Search size={14} />, run: findRecords }] : []),
    ...(phone && canFields ? [{ id: 'table-fields', label: t('aiworkspace.data.table.fields'), icon: <Columns3 size={14} />, run: () => togglePanel('fields') }] : []),
    { id: 'table-select', label: t('aiworkspace.table.selection.start'), icon: <ListChecks size={14} />, run: () => setSelection(new Set()) },
    { id: 'table-copy', label: t('aiworkspace.data.table.copyAsTable'), icon: <ClipboardCopy size={14} />, run: () => copyRows(null) },
    ...(canEditView ? [{ id: 'table-rows', label: rowLimit ? t('aiworkspace.datasource.rows.all') : t('aiworkspace.datasource.rows.first', { count: DEFAULT_ROW_LIMIT }), icon: <Rows3 size={14} />, run: () => { void setRowLimit(rowLimit ? null : DEFAULT_ROW_LIMIT) } }] : []),
    ...setupItems,
  ]
  const tools: ToolbarItem[] | null = compact || !source.data ? null : [
    { kind: 'button', id: 'table-filter', icon: ListFilter, label: filterLabel, active: panel === 'filter' || filtered, run: () => togglePanel('filter') },
    ...(canFields ? [{ kind: 'button' as const, id: 'table-fields', icon: Columns3, label: t('aiworkspace.data.table.fields'), active: panel === 'fields', run: () => togglePanel('fields') }] : []),
    ...(canAppend ? [{ kind: 'button' as const, id: 'table-add', icon: Plus, label: t('aiworkspace.data.record.add'), active: record?.kind === 'new', run: newRecord }] : []),
    { kind: 'button', id: 'table-copy', icon: ClipboardCopy, label: t('aiworkspace.data.table.copyAsTable'), run: () => copyRows(null) },
    { kind: 'menu', id: 'table-more', icon: MoreHorizontal, label: t('aiworkspace.table.more'), onPick: (value) => (menuItems.find((item) => item !== 'separator' && item.id === value) as MenuItem | undefined)?.run(),
      items: menuItems.flatMap((item) => (item === 'separator' || item.id === 'table-copy' || item.id === 'table-fields' || item.disabled ? [] : [{ value: item.id, label: item.label }])) },
  ]
  const inNearToolbar = useEditorToolbar('table', tools)

  const scrollRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!highlight) return
    const frame = requestAnimationFrame(() => {
      const card = scrollRef.current?.querySelector<HTMLElement>('[data-current-stop=true]')
      if (card && card.getBoundingClientRect().bottom > window.innerHeight - 96) card.scrollIntoView({ block: 'center', inline: 'nearest' })
    })
    return () => cancelAnimationFrame(frame)
  }, [highlight, highlightIndex, reveal])
  const host = (root?.closest('.aiws-root') as HTMLElement | null) ?? null
  const annotatedSet = useMemo(() => annotatedRecords(annotations, sourceId), [annotations, sourceId])
  // an open record follows its row (a refused write keeps it; a deleted record closes it once it is gone from the view)
  const editBarRow = editBar ? rows.rows.find((row) => row?.record_id === editBar.recordId) : undefined
  const editBarField = editBar ? fields?.find((field) => field.field_id === editBar.fieldId) : undefined

  // ---- what this view has picked, for the buttons that read it: the ticked rows, else the one last clicked or opened
  const picks = Boolean(block) && !sourceMode
  const ticking = selection !== null
  const pick = usePick(picks ? cellId : '')
  const picked = !ticking && pick?.sourceId === sourceId ? pick.ids[0] : undefined
  const pickRow = (id: string | undefined) => { if (picks && !ticking) publishPick(store, cellId, sourceId, id ? [id] : []) }
  useEffect(() => { if (picks && selection) publishPick(store, cellId, sourceId, [...selection]) }, [picks, selection, store, cellId, sourceId])
  useEffect(() => (picks && ticking ? () => publishPick(store, cellId, sourceId, []) : undefined), [picks, ticking, store, cellId, sourceId])
  useEffect(() => { if (picks && !ticking && openRecord) publishPick(store, cellId, sourceId, [openRecord]) }, [picks, ticking, openRecord, store, cellId, sourceId])
  const pickedAway = picked !== undefined && shown.done && !shown.loading && !shown.error && !shown.rows.some((row) => row.record_id === picked)
  useEffect(() => { if (pickedAway) publishPick(store, cellId, sourceId, []) }, [pickedAway, store, cellId, sourceId])

  const publishes = size === 'tab' && !compact
  useEffect(() => {
    if (!publishes) return
    publishTableCurrent(store, sourceId, currentId ? { recordId: currentId, index: currentIndex + 1, total: rows.total, title: currentTitle } : null)
  }, [publishes, store, sourceId, currentId, currentIndex, currentTitle, rows.total])
  useEffect(() => (publishes ? () => publishTableCurrent(store, sourceId, null) : undefined), [publishes, store, sourceId])

  if (source.error && !source.data) return <div className="aiws-error" role="alert">{t('aiworkspace.data.table.sourceReadError', { error: source.error })}</div>
  if (data.invalidPartition) return <div className="aiws-error" role="alert">{t('aiworkspace.data.table.viewBroken')}</div>
  if (schedule.error) return <div className="aiws-error" role="alert">{schedule.error}</div>
  if (schedule.loading || !source.data || !fields) return <div className="aiws-muted">{t('aiworkspace.data.table.sourceLoading')}</div>
  // a data source defined but not synced yet (B0-3) is no empty table
  const sourcePayload = source.data.content.payload as { source?: { kind?: string } | null; data_version?: unknown }
  const pending = Boolean(sourcePayload.source) && sourcePayload.source?.kind !== 'session' && !sourcePayload.data_version

  const brokenFilter = rows.error?.subCode === 'VIEW_BROKEN'
  const diagnostics = [...(cell.content.diagnostics ?? [])]
  for (const item of rows.diagnostics) if (!diagnostics.some((known) => known.key === item.key && known.field_id === item.field_id && known.code === item.code)) diagnostics.push(item)

  const saveView = async () => {
    const keys: { key: string; value: Json; expect: { rev: number } }[] = []
    if (sessionView.filter) {
      const merged: FilterNode = payload.filter ? { op: 'and', args: [payload.filter, sessionView.filter] } : sessionView.filter
      keys.push({ key: 'filter', value: merged as unknown as Json, expect: { rev: cell.content.key_revs.filter ?? 0 } })
    }
    if (!pager.datedTree && sessionView.sorts) keys.push({ key: 'sorts', value: sessionView.sorts as unknown as Json, expect: { rev: cell.content.key_revs.sorts ?? 0 } })
    if (keys.length === 0) return
    const outcome = await store.submit({ editId: `view:${cellId}`, label: t('aiworkspace.data.view.saveEdit', { name: payload.title ?? cellId }), operations: [{ op: 'entity.set_keys', entity_id: cellId, keys }] })
    if (outcome.status === 'accepted') setSessionView({ filter: null, sorts: null })
  }
  const clearSaved = (key: 'filter' | 'sorts') => store.submit({
    editId: `view:${cellId}`, label: key === 'filter' ? t('aiworkspace.data.view.removeFilterEdit') : t('aiworkspace.data.view.removeSortEdit'),
    operations: [key === 'filter' && fixed
      ? { op: 'entity.set_keys', entity_id: cellId, keys: [{ key, value: fixed, expect: { rev: cell.content.key_revs[key] ?? 0 } }] }
      : { op: 'entity.unset_keys', entity_id: cellId, keys: [{ key, expect: { rev: cell.content.key_revs[key] ?? 0 } }] }],
  })
  /** One "and" condition of the saved filter removed (the rest stays saved). */
  const removeSavedCondition = (index: number) => {
    const rest = payload.filter ? withoutCondition(payload.filter, index) : null
    if (!rest) { void clearSaved('filter'); return }
    void store.submit({ editId: `view:${cellId}`, label: t('aiworkspace.data.view.removeFilterEdit'), operations: [{ op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'filter', value: rest as unknown as Json, expect: { rev: cell.content.key_revs.filter ?? 0 } }] }] })
  }

  const chips: { key: string; text: string; kind: 'saved' | 'session'; remove: (() => void) | null }[] = []
  const displayCondition = (c: Extract<FilterNode, { op: 'cmp' }>) => {
    if (!hasParameters(c)) return conditionText(fields, c, base)
    const name = c.field_id === '_created_by' ? t('aiworkspace.canvas.reading.creator') : fields.find(f => f.field_id === c.field_id)?.name ?? c.field_id
    const selected = paramExpression(c.value) ? data.parameterValues[c.value.$param] : store.session.principal
    if (selected === undefined) return name
    if (selected === null) return name + ' · ' + t('aiworkspace.map.allDays')
    if (c.field_id === '_created_by') return name + ' · ' + String(selected)
    const value = ['in', 'has_all', 'has_any'].includes(c.operator) ? [selected] : selected
    return conditionText(fields, { ...c, value }, base)
  }
  const embeddedFilter = (reading || (phone && size === 'fullscreen')) && schedule.params.embedded && hasParameters(payload.filter)
  const inlineTools = reading || embeddedFilter
  if (!embeddedFilter) conditionsOf(payload.filter).forEach((condition, index) => chips.push({ key: `sf${index}`, kind: 'saved', text: condition ? displayCondition(condition) : t('aiworkspace.data.table.savedFilter'), remove: canEditView && !isFixed(condition) ? () => removeSavedCondition(index) : null }))
  if (!pager.datedTree) for (const [index, sort] of (payload.sorts ?? []).entries()) chips.push({ key: `ss${index}`, kind: 'saved', text: sortText(fields, sort, t), remove: canEditView ? () => { void clearSaved('sorts') } : null })
  conditionsOf(sessionView.filter).forEach((condition, index) => chips.push({ key: `tf${index}`, kind: 'session', text: condition ? displayCondition(condition) : t('aiworkspace.data.table.sessionConditions'),
    remove: () => setSessionView({ filter: sessionView.filter && sessionView.filter.op === 'and' ? withoutCondition(sessionView.filter, index) : null, sorts: sessionView.sorts }) }))
  if (!pager.datedTree) for (const [index, sort] of (sessionView.sorts ?? []).entries()) chips.push({ key: `ts${index}`, kind: 'session', text: sortText(fields, sort, t), remove: () => setSessionView({ filter: sessionView.filter, sorts: null }) })
  const noEditing = !canUpdate && !canAppend
  const showReason = !compact && reason !== null && noEditing

  const canvasGrid = inNearToolbar && block?.depth === 0 && layout === 'grid'
  const maxHeight = size !== 'embedded' || canvasGrid ? null : compact ? 220 : phone ? 520 : 420
  const filterPanel = (
    <FilterSortPanel
      key={JSON.stringify(sessionView)}
      fields={fields}
      session={sessionView}
      base={base}
      sourceId={sourceId}
      hasSavedFilter={conditionsOf(payload.filter).some(c => !isFixed(c))}
      hasSavedSorts={Boolean(!pager.datedTree && payload.sorts && payload.sorts.length > 0)}
      manualOrder={Boolean(pager.datedTree)}
      canSave={canEditView}
      onApply={(view) => { setReveal(undefined); setSessionView(view); if (phone) setPanel('none') }}
      onSave={() => { void saveView() }}
      onClearSaved={(key) => { void clearSaved(key) }}
    />
  )
  const fieldManager = <FieldManager source={source.data} cell={cell} entries={entries} columnsReason={columnsReason} onColumns={saveColumns} structureReason={structureReason} />
  const inSheet = phone && !compact
  const tableId = cellId

  const title = cell.title ?? payload.title ?? entity?.title ?? entity?.name ?? t('aiworkspace.blocks.table.title')
  const leave = () => {
    if (flow) flow.select()
    else if (block?.selectBlock) { block.deactivateEditor(); block.selectBlock() }
    else root?.focus()
    const owner = document.activeElement
    if (!(owner instanceof HTMLElement) || owner === document.body) return
    const controller = new AbortController()
    owner.addEventListener('blur', () => controller.abort(), { once: true })
    owner.addEventListener('keydown', (event) => {
      if (event.key !== 'Tab' || event.target !== owner) return
      const children = Array.from(owner.children).filter((el): el is HTMLElement => el instanceof HTMLElement && !el.inert)
      for (const child of children) child.inert = true
      requestAnimationFrame(() => { for (const child of children) child.inert = false })
      controller.abort()
    }, { signal: controller.signal })
  }
  const canRename = Boolean(block?.mode === 'edit' && block.depth === 0 && directReason === null && block.cell.capabilities.includes('update'))
  const selectTitle = (clickCount: number) => {
    if (!block) return
    block.selectBlock?.()
    if (!block.editorActive) {
      if (root?.dataset.pointer === 'touch') block.activateEditor()
      return
    }
    if (root?.dataset.pointer === 'touch' || !canRename || clickCount === 0) {
      block.deactivateEditor()
      return
    }
    // Selection and cell blur happen on the first click. Keep the title mounted long enough to receive a double click.
    if (clickCount === 1) {
      titleRelease.current = window.setTimeout(() => {
        if (!root?.contains(document.activeElement)) block.deactivateEditor()
      }, 500)
    }
  }
  const tableTools = !compact && !inNearToolbar && (
    <div className="aiws-table-bar" data-testid={`aiws-table-bar-${tableId}`}>
      <button type="button" className="aiws-table-tool" aria-label={t('aiworkspace.data.table.filterSort')} title={filterLabel} aria-pressed={panel === 'filter' || filtered} data-testid={`aiws-filter-open-${tableId}`}
        onClick={() => togglePanel('filter')}><ListFilter size={15} aria-hidden="true" /></button>
      {canFields && !phone && <button type="button" className="aiws-table-tool" aria-label={t('aiworkspace.data.table.fields')} title={t('aiworkspace.data.table.fieldsTitle')} aria-pressed={panel === 'fields'} data-testid={`aiws-fields-${tableId}`}
        onClick={() => togglePanel('fields')}><Columns3 size={15} aria-hidden="true" /></button>}
      <button type="button" className="aiws-table-tool" aria-label={t('aiworkspace.table.more')} title={t('aiworkspace.table.more')} aria-haspopup="menu" data-testid={`aiws-table-menu-${tableId}`}
        onClick={(event) => pops.open('menu', event.currentTarget)}><MoreHorizontal size={15} aria-hidden="true" /></button>
    </div>
  )
  const quickField = quickEdit && shownFields.find(f => f.field_id === quickEdit.id)
  const editableField = quickField && !quickField.submitter && !computed.has(quickField.field_id) && canUpdate
  const quickDef = quickField && form?.person_source?.field === quickField.field_id ? { ...quickField, person_source: form.person_source } : quickField
  const quick: FormField | null = editableField && quickDef && quickField && quickEdit ? {
    id: quickField.field_id, name: quickField.name, value: quickEdit.row.values[quickEdit.id], rev: quickEdit.row.revs?.[quickEdit.id] ?? 0,
    def: quickDef,
    editId: cellEditId(sourceId, quickEdit.row.record_id, quickField.field_id), testId: 'aiws-card-quick-field',
    locked: null, sourceId, recordId: quickEdit.row.record_id, base,
  } : null
  const summaryTools = summaryTree && (flow || !compact)
  const showTopCount = summaryTools && (searching || topCount !== undefined)
  const mobileActions = summaryTools && layout === 'cards' && flow && phone && !inlineTools
  const countLabel = searching ? t('aiworkspace.table.card.matches', { count: rows.matched }) : t('aiworkspace.table.card.roots', { count: topCount ?? 0 })
  const activeSearch = searchEnabled && !!query.trim()
  const searchLabel = t(summaryTree ? 'aiworkspace.table.card.search' : 'aiworkspace.table.search')
  const searchInput = (dialog: boolean) => (
    <div className="aiws-table-search" onKeyDown={event => event.stopPropagation()} onPaste={event => event.stopPropagation()}>
      {searchField && <select aria-label={t('aiworkspace.table.searchField')} value={searchField.field_id}
        onChange={e => { setFieldId(e.target.value); changeQuery(query) }}>
        {searchFields.map(f => <option key={f.field_id} value={f.field_id}>{f.name}</option>)}
      </select>}
      <div className="aiws-table-search-box">
        <Search size={15} aria-hidden="true" />
        <input type="search" autoFocus={dialog} aria-label={searchLabel} placeholder={searchLabel}
          data-testid={dialog ? 'aiws-table-find-input' : summaryTree ? 'aiws-card-search' : `aiws-table-search-${tableId}`}
          value={query} onChange={e => changeQuery(e.target.value)}
          onKeyDown={e => {
            if (e.nativeEvent.isComposing) return
            if (e.key === 'Escape') { e.preventDefault(); changeQuery('') }
            if (e.key === 'Enter' && dialog) { e.preventDefault(); pops.close() }
          }} />
        {query && <button type="button" className="aiws-table-btn" aria-label={t('aiworkspace.table.clearSearch')} title={t('aiworkspace.table.clearSearch')}
          onClick={e => { e.currentTarget.parentElement?.querySelector('input')?.focus(); changeQuery('') }}><X size={15} aria-hidden="true" /></button>}
      </div>
      {activeSearch && !rows.error && !rows.loading && (dialog || !summaryTools) && <span role="status" className="aiws-muted">{countLabel}</span>}
    </div>
  )
  const focusTarget = (payload.config?.focus_target as { entity_id?: string } | undefined)?.entity_id
  const heading = <TableHeading setupCards={(canEditView || sourceMode) ? at => pops.openAt('cards', at) : undefined} layout={layout} setLayout={setLayout} layouts={boardBy ? layouts : layouts.filter((mode) => mode !== 'board')}
    displays={sourceMode ? undefined : displays} display={typeof payload.config?.display === 'string' ? payload.config.display : undefined}
    applyDisplay={canEditView && !partition ? (id) => { void applyDisplay(id).catch((e) => store.notify('error', describeError(e))) } : undefined}
    saveDisplay={canEditView && canStructure && !sourceMode ? saveDisplay : undefined} fields={fields.length} records={source.data.content.record_count} source={entity?.title ?? entity?.name ?? sourceId}
    styles={styles} itemStyle={appearance.itemStyle} defaultLayout={appearance.layout} reason={reason} showHeader={appearance.showHeader} showSearch={searchEnabled ? showSearch : undefined} style={appearance.style}
    setAppearance={canEditView || sourceMode ? (patch) => { void saveAppearance(patch).catch((e) => store.notify('error', String(e))) } : undefined}
    title={block ? <BlockTitle cell={block.cell} title={title} canRename={canRename}
      select={flow ? undefined : selectTitle} finishRename={!flow && block.editorActive ? block.deactivateEditor : undefined} /> : <strong>{title}</strong>}>
    {mobileActions && showTopCount && <span className="aiws-card-badge" data-testid="aiws-card-count" aria-label={countLabel} title={countLabel}>
      {searching ? rows.matched : topCount}
    </span>}
    {itemFields && payload.bindings?.footprints && (itemFields.mine || checkin) &&
      <FootprintActions cellId={cellId} bindings={payload.bindings} source={sourceId} fields={itemFields} item={visit} close={() => setVisit(undefined)} />}
    {isFootprint && allowRow && <button type="button" className="aiws-table-btn aiws-foot-shortcut" data-testid="aiws-add-footprint" onClick={newRecord}><Plus size={14} />{t('aiworkspace.foot.add')}</button>}
    {searchInHeading && searchInput(false)}
    {inlineTools && tableTools}
    {(compact || layout === 'cards' || !rows.total) && (!inlineTools || !tableTools) && (!flow || (compact && searchEnabled && block?.mode === 'view')) &&
      <button type="button" className="aiws-table-tool" aria-label={t('aiworkspace.table.more')} data-testid={`aiws-table-heading-menu-${tableId}`}
        onClick={(e) => pops.open('menu', e.currentTarget)}><MoreHorizontal size={16} /></button>}
  </TableHeading>
  return (
    <RecordPartitionContext.Provider value={partition}>
    <TravelContext.Provider value={travelMode(config?.travel_mode)}>
    <RecordRelations config={tableConfig} sourceId={sourceId} writable={canUpdate}>
    <div ref={bindRoot} tabIndex={-1} data-grid-style={appearance.style} data-table-interactive={block?.mode === 'edit' && block.depth === 0 ? '' : undefined}
      onPointerDownCapture={(e) => {
        window.clearTimeout(titleRelease.current)
        e.currentTarget.dataset.pointer = e.pointerType
      }}
      onClickCapture={picks || interactiveStatic || awaitingLock || schedule.enabled || focusTarget ? (e) => {
        const target = e.target as HTMLElement
        const record = target.closest<HTMLElement>('.aiws-tr[data-record-id],.aiws-table-card[data-record-id]')?.dataset.recordId
        const at = record ?? target.closest<HTMLElement>('.aiws-board-card[data-record-id]')?.dataset.recordId
        if (at || target.matches('.aiws-table-scroll, .aiws-grid-rows')) pickRow(at)
        if (record && isFootprint && target.closest('.aiws-foot-cell')) return
        if (record && focusTarget) {
          const dest = store.outline.get(focusTarget)
          if (dest?.kind === 'map' && dest.parent_id === store.outline.get(cellId)?.parent_id && dest.capabilities.includes('read') &&
            [dest.bindings?.places].flat().includes(sourceId)) requestRecordFocus(store, focusTarget, record, 'place:' + sourceId)
        }
        if (record && schedule.enabled) schedule.select(record, 'table')
        if (!interactiveStatic && !awaitingLock) return
        if (target.closest('a[href], .aiws-cell-reference button, .aiws-tree-fold')) return
        const td = target.closest<HTMLElement>('[role="gridcell"], [role="columnheader"]')
        if (!td?.dataset.fieldId) return
        e.stopPropagation()
        const dispatch = interactiveStatic ? activeBlock : (action: TableIntent) => requestIntent(store, intentKey, action)
        const row = td.closest<HTMLElement>('[data-row-index]')
        dispatch({ action: td.getAttribute('role') === 'columnheader' ? 'rename' : 'edit', fieldId: td.dataset.fieldId,
          recordId: td.dataset.recordId ?? row?.dataset.recordId, rowIndex: row ? Number(row.dataset.rowIndex) : undefined })
      } : undefined} className="aiws-table" data-testid={`aiws-table-${tableId}`} data-total={rows.total} data-loaded={rows.rows.length} data-compact={compact ? 'true' : 'false'}
      data-tree={asTree ? 'true' : decl ? 'flat' : undefined} data-matched={rows.matched} onPaste={compact ? undefined : tree.onPaste}
      data-layout={layout} data-interactive-cards={layout === 'cards' && block?.depth === 0 && (interactiveStatic || block.mode === 'view') ? '' : undefined} data-size={canvasGrid ? 'canvas' : size} data-phone={phone ? 'true' : undefined} data-selecting={selection ? 'true' : undefined}
      onFocusCapture={publishes || picks ? (event) => {
        const id = (event.target as HTMLElement).closest<HTMLElement>('.aiws-tr[data-record-id]')?.dataset.recordId
        if (!id) return
        if (publishes) setFocusedRecord(id)
        pickRow(id)
      } : undefined}>
      {flow ? flow.tableHeading && createPortal(heading, flow.tableHeading) : heading}
      {isFootprint && styles.length > 0 && <FootprintFilters source={sourceId} view={sourceMode ? undefined : cellId}
        roster={payload.bindings?.roster?.entity_id} filter={sessionView.filter} set={filter => setSessionView({ ...sessionView, filter })} />}
      {addedOutside && <div role="status">{t('aiworkspace.table.insertedElsewhere')} <button type="button" onClick={() => setRecord({ kind: 'edit', recordId: addedOutside })}>{t('aiworkspace.table.openInserted')}</button></div>}
      {!inlineTools && !mobileActions && tableTools}
      {showSearch && !summaryTools && !searchInHeading && searchInput(false)}
      {summaryTools && <div className="aiws-card-tools">
        {showSearch && searchInput(false)}
        {mobileActions && tableTools}
        {allowRow && <button type="button" className="aiws-link" data-testid="aiws-card-add" onClick={newRecord}>
          <Plus size={15} />{typeof config?.add_label === 'string' ? config.add_label : t('aiworkspace.table.newRecord')}
        </button>}
        {!mobileActions && !rows.loading && showTopCount && <span className="aiws-muted" data-testid="aiws-card-count">{countLabel}</span>}
      </div>}
      {((!showSearch && activeSearch) || (!compact && (showReason || chips.length > 0)) || (compact && filtered)) && (
        <div className="aiws-table-chips" data-testid={`aiws-table-chips-${tableId}`}>
          {!showSearch && activeSearch && <span className="aiws-chip aiws-table-chip aiws-search-chip">
            <button type="button" className="aiws-link" onClick={e => pops.open('find', e.currentTarget)} title={t('aiworkspace.table.find')}>
              <Search size={13} aria-hidden="true" /><span>{searchField ? searchField.name + ' · ' : ''}{query.trim()}</span>
            </button>
            <button type="button" className="aiws-table-chip-remove" aria-label={t('aiworkspace.table.clearSearch')} onClick={() => changeQuery('')}><X size={12} aria-hidden="true" /></button>
          </span>}
          {showReason && <span className="aiws-chip aiws-table-reason" data-testid={`aiws-table-readonly-${tableId}`} title={reason ?? undefined}><Lock size={12} aria-hidden="true" />{reason}</span>}
          {chips.filter(chip => !compact || chip.kind === 'session').map((chip) => (
            <span key={chip.key} className={`aiws-chip aiws-table-chip${chip.kind === 'session' ? ' aiws-chip-warn' : ''}`} data-testid="aiws-table-chip" data-kind={chip.kind} title={chip.kind === 'session' ? t('aiworkspace.data.table.sessionConditions') : t('aiworkspace.table.chip.saved')}>
              <span>{chip.text}</span>
              {chip.remove && <button type="button" className="aiws-table-chip-remove" aria-label={t('aiworkspace.table.chip.remove', { text: chip.text })} title={t('aiworkspace.table.chip.remove', { text: chip.text })} data-testid="aiws-table-chip-remove" onClick={chip.remove}><X size={12} aria-hidden="true" /></button>}
            </span>
          ))}
        </div>
      )}
      {diagnostics.length > 0 && (
        <div className="aiws-warning" role="status" data-testid={`aiws-diagnostics-${tableId}`}>
          {diagnostics.map((item, index) => (
            <div key={index}>{(() => {
              if (item.code === 'TREE_WITH_GROUP') return t('aiworkspace.table.tree.groupedFlat')
              const part = item.key === 'filter' ? t('aiworkspace.data.table.diagnosticFilter') : item.key === 'sorts' ? t('aiworkspace.data.table.diagnosticSorts')
                : item.key === 'group' ? t('aiworkspace.data.table.diagnosticGroup') : t('aiworkspace.data.table.diagnosticColumns')
              const what = item.code === 'FIELD_DELETED' ? t('aiworkspace.data.table.diagnosticFieldDeleted') : item.code === 'OPTION_DELETED' ? t('aiworkspace.data.table.diagnosticOptionDeleted') : item.code
              return item.field_id ? t('aiworkspace.data.table.diagnosticField', { part, what, field: item.field_id }) : t('aiworkspace.data.table.diagnostic', { part, what })
            })()}</div>
          ))}
        </div>
      )}
      {tree.note}
      {panel === 'filter' && !inSheet && filterPanel}
      {panel === 'fields' && !inSheet && (
        <FloatingFields table={root} label={t('aiworkspace.data.table.fields')} onClose={() => setPanel('none')}>{fieldManager}</FloatingFields>
      )}
      {panel !== 'none' && inSheet && (
        <SheetPanel label={panel === 'filter' ? t('aiworkspace.data.table.filterSort') : t('aiworkspace.data.table.fields')} testId={`aiws-table-sheet-${panel}`} onClose={() => setPanel('none')}>
          {panel === 'filter' ? filterPanel : fieldManager}
        </SheetPanel>
      )}
      {quick && quickEdit && quickField && <TablePop anchor={quickEdit.at} onClose={() => setQuickEdit(null)} label={quick.name} testId="aiws-card-quick">
        <div className="aiws-card-quick">
          <LiveField inline onUnchanged={() => setQuickEdit(null)} field={quick} key={quick.editId} write={async (_, input, rev) => {
            if (await writeCell(store, pager, sourceId, quickField, quickEdit.row.record_id, input, rev)) setQuickEdit(current => current === quickEdit ? null : current)
          }} />
        </div>
      </TablePop>}
      {pending ? (
        <div className="aiws-muted aiws-table-empty" role="status" data-testid={`aiws-table-pending-${tableId}`}>{t('aiworkspace.datasource.pendingTable')}</div>
      ) : rows.error ? (
        <div className="aiws-error" role="alert" data-testid={`aiws-table-error-${tableId}`}>
          {brokenFilter ? t('aiworkspace.data.table.viewBroken') : t('aiworkspace.data.table.queryFailed', { error: rows.error.text })}
          {brokenFilter && canEditView && <button type="button" onClick={() => { void clearSaved('filter') }}>{t('aiworkspace.data.table.removeBrokenFilter')}</button>}
          {!brokenFilter && <button type="button" onClick={() => pager.refresh()}>{t('aiworkspace.common.retry')}</button>}
        </div>
      ) : layout === 'board' && boardBy ? (
        <TableBoard tableId={tableId} by={boardBy} columns={columns} titleField={columns.some(c => c.field.field_id === titleField?.field_id) ? titleField : undefined} card={card} rows={shown} pager={pager}
          scrollRef={scrollRef} maxHeight={maxHeight} highlight={highlight} picked={picked} base={base}
          onOpen={(id) => { if (interactiveStatic && !reading) activeBlock({ action: 'openRecord', recordId: id }); else setRecord({ kind: 'edit', recordId: id }) }} />
      ) : layout === 'cards' ? (
        <TableCards computed={computed} flow={Boolean(flow && size === 'embedded')} onField={canUpdate && !isFootprint ? (row, field, at) => {
          if (field.submitter || computed.has(field.field_id) || !shownFields.includes(field)) return
          if (field.type === 'person' || field.type === 'select') setQuickEdit({ row, id: field.field_id, at })
          else setRecord({ kind: 'edit', recordId: row.record_id, focusField: field.field_id })
        } : undefined} stopFields={data.stopFields} onCheckin={checkin} card={card} reading={reading} singleDay={fixedDay !== null || schedule.params.definitions.some(d => d.type === 'date' && schedule.params.values[d.id] != null && schedule.params.values[d.id] !== d.all_value)}
          bindings={payload.bindings} itemFields={payload.config?.item_fields}
          foldedGroups={foldedGroups} onFoldGroup={(id, fold) => {
            const next = new Set(foldedGroups)
            if (fold) next.add(id)
            else next.delete(id)
            if (searching) setSearchGroups({ key: sessionKey, folded: [...next] })
            else writePref({ foldedGroups: next.size ? [...next] : undefined })
          }}
          highlight={highlight} picked={picked} revealKey={reveal?.nonce} key={itemStyle?.id} itemStyle={itemStyle} sourceId={sourceId} tableId={tableId} fields={fields} columns={columns} titleField={columns.some(c => c.field.field_id === titleField?.field_id) ? titleField : undefined} rows={shown} pager={pager} scrollRef={scrollRef} maxHeight={maxHeight}
          selection={selection} onToggle={toggle} onStartSelect={(id) => setSelection(new Set([id]))} onOpen={(id) => { if (interactiveStatic && !reading) activeBlock({ action: 'openRecord', recordId: id }); else setRecord({ kind: 'edit', recordId: id }) }} annotatedRecords={annotatedSet}
          phone={phone} base={base} tree={tree.grid} onMenu={compact ? undefined : tree.openMenu} />
      ) : (
        <TableGrid footprint={isFootprint} rowActions={rowActions} highlight={highlight} picked={picked} tableId={tableId} sourceId={sourceId} fields={fields} columns={columns} rows={shown} pager={pager} scrollRef={scrollRef} maxHeight={maxHeight} compact={Boolean(compact)} phone={phone}
          editable={isFootprint ? canAppend : canUpdate} allowCell={allowCell} resultTable={Boolean(source.data.derived)} titleField={titleField} annotations={annotations} onAnnotate={onAnnotate} onActivateAnnotation={onActivateAnnotation}
          viewportRef={canvasGrid ? viewportRef : undefined} showHandles={showHandles} selection={selection} onToggle={toggle} onToggleAll={toggleAll}
          onOpen={(id) => { if (interactiveStatic) activeBlock({ action: 'openRecord', recordId: id }); else setRecord({ kind: 'edit', recordId: id }) }}
          annotatedRecords={annotatedSet} phoneCell={phoneCell} onPhoneCell={setPhoneCell} onPhoneEdit={(c) => { setPhoneCell(c); setEditBar(c) }}
          columnsEditable={showHandles && columnsReason === null}
          onResize={(fieldId, width) => saveColumns(entries.map((entry) => (entry.field.field_id === fieldId ? { ...entry, width } : entry)))}
          onMove={(fieldId, to) => {
            // `to` counts shown columns: place it before the shown column now at that index
            const shown = entries.filter((entry) => entry.shown)
            const moving = entries.find((entry) => entry.field.field_id === fieldId)
            if (!moving) return
            const rest = entries.filter((entry) => entry.field.field_id !== fieldId)
            const before = shown.filter((entry) => entry.field.field_id !== fieldId)[to]
            const at = before ? rest.indexOf(before) : rest.length
            saveColumns([...rest.slice(0, at), moving, ...rest.slice(at)])
          }}
          onInsertRow={allowRow ? insertRow : undefined} onInsertColumn={allowColumn ? insertColumn : undefined}
          activateCells={Boolean(!isFootprint && (interactiveStatic && !block?.readOnlyReason || awaitingLock) && !external && caps.includes('update'))} allowNearRow={Boolean(sourceMode || canEditView || sorted)}
          onMoveRow={allowMove ? moveRow : undefined} sorted={sorted} limited={limited}
          rowHeights={appearance.rowHeights} showHeader={appearance.showHeader} canRenameField={showHandles && canChangeFields}
          onResizeRow={(canEditView || sourceMode) ? (id, px) => { void saveAppearance({}, { id, px }).catch((e) => store.notify('error', String(e))) } : undefined}
          onExitGrid={leave} focusRequest={focusRequest} titleFieldId={source.data.content.payload.title_field_id}
          onDeleteRows={canDelete || (staticWrite && caps.includes('delete')) ? deleteRecords : undefined} onDeleteColumns={canChangeFields ? deleteFields : undefined}
          onHideColumns={showHandles && columnsReason === null ? (ids) => saveColumns(entries.map((entry) => (ids.includes(entry.field.field_id) ? { ...entry, shown: false } : entry))) : undefined}
          onSortColumn={compact ? undefined : (fieldId, direction) => setSessionView({ filter: sessionView.filter, sorts: [{ field_id: fieldId, direction }] })}
          onCopy={canCopy ? (recordIds, fieldIds) => copyRows(recordIds ? new Set(recordIds) : null, fieldIds) : undefined} onCopyCell={canCopy ? copyCell : undefined}
          base={base} tree={tree.grid} onAskDeleteRows={!interactiveStatic && tree.askDelete ? tree.askDelete : undefined} />
      )}
      {(!compact || reading || activeSearch || typeof payload.config?.empty_text === 'string') && !rows.error && !pending && rows.done && rows.total === 0 &&
        <div className="aiws-muted aiws-table-empty" data-testid={`aiws-table-empty-${tableId}`}>
          {isFootprint && itemStyle?.id === 'footprint.passport' && <b data-testid="aiws-passport-empty">{t('aiworkspace.foot.stamp')} · 0 </b>}
          {activeSearch ? t('aiworkspace.table.noMatches') : typeof payload.config?.empty_text === 'string' ? payload.config.empty_text :
            canAppend ? t('aiworkspace.table.emptyAdd') : t('aiworkspace.table.empty')}
        </div>}
      {selection ? (
        <div className="aiws-table-foot aiws-table-selection" role="toolbar" aria-label={t('aiworkspace.table.selection.label')} data-testid={`aiws-table-selection-${tableId}`}>
          <span data-testid="aiws-table-selection-count">{t('aiworkspace.table.selection.count', { count: selection.size })}</span>
          <span className="aiws-grow" />
          {tree.indent && <button type="button" className="aiws-table-foot-btn" data-testid="aiws-table-selection-outdent" disabled={selection.size === 0} aria-label={t('aiworkspace.table.tree.outdent')} title={t('aiworkspace.table.tree.outdent')} onClick={() => tree.outdent?.([...selection])}><IndentDecrease size={15} aria-hidden="true" /></button>}
          {tree.indent && <button type="button" className="aiws-table-foot-btn" data-testid="aiws-table-selection-indent" disabled={selection.size === 0} aria-label={t('aiworkspace.table.tree.indent')} title={t('aiworkspace.table.tree.indent')} onClick={() => tree.indent?.([...selection])}><IndentIncrease size={15} aria-hidden="true" /></button>}
          {tree.moveTo && <button type="button" className="aiws-table-foot-btn" data-testid="aiws-table-selection-move" disabled={selection.size === 0} onClick={(event) => tree.moveTo?.([...selection], anchorOf(event.currentTarget))}>{t('aiworkspace.table.tree.moveTo')}</button>}
          <button type="button" className="aiws-table-foot-btn" data-testid="aiws-table-selection-copy" disabled={selection.size === 0} onClick={() => copyRows(selection)}><ClipboardCopy size={15} aria-hidden="true" />{t('aiworkspace.data.table.copyAsTable')}</button>
          {canDelete && <button type="button" className="aiws-table-foot-btn is-danger" data-testid="aiws-table-selection-delete" disabled={selection.size === 0}
            onClick={(event) => { if (tree.askDelete) tree.askDelete([...selection], anchorOf(event.currentTarget)); else pops.open('delete-selected', event.currentTarget) }}>{t('aiworkspace.common.delete')}</button>}
          <button type="button" className="aiws-table-foot-btn" data-testid="aiws-table-selection-cancel" aria-label={t('aiworkspace.table.selection.cancel')} onClick={() => setSelection(null)}><X size={15} aria-hidden="true" />{t('aiworkspace.table.selection.cancel')}</button>
        </div>
      ) : !showTopCount && (!compact || (canvasGrid && interactiveStatic)) && (
        <div className="aiws-table-foot">
          <span className="aiws-grow" />
          <span className="aiws-table-count" data-testid={`aiws-table-count-${tableId}`} data-limited={limited ? 'true' : undefined}>{pending ? '' : topCount !== undefined ? t('aiworkspace.table.card.roots', { count: topCount }) : limited
            ? t('aiworkspace.datasource.rows.limited', { count: rowLimit ?? 0, total: rows.matched })
            // a tree's rows are not its records: the path to a match is a row, what is folded away is none
            : !rows.tree && rows.rows.length < rows.total
            ? t('aiworkspace.table.countLoaded', { loaded: rows.rows.length, count: rows.total })
            : rows.loading ? t('aiworkspace.data.table.countLoading', { count: rows.matched }) : t('aiworkspace.data.table.count', { count: rows.matched })}</span>
        </div>
      )}
      {pops.pop?.kind === 'menu' && <TableMenu anchor={pops.pop.anchor} onClose={pops.close} label={t('aiworkspace.table.more')} items={menuItems} testId={`aiws-table-menu-pop-${tableId}`} />}
      {pops.pop?.kind === 'find' && searchEnabled && (
        <TablePop anchor={pops.pop.anchor} onClose={pops.close} label={t('aiworkspace.table.find')} testId="aiws-table-find-dialog" width={368}>
          {searchInput(true)}
          <div className="aiws-table-pop-actions">
            <button type="button" className="is-primary" onClick={pops.close}>{t('aiworkspace.table.viewMatches')}</button>
          </div>
        </TablePop>
      )}
      {pops.pop?.kind === 'delete-selected' && selection && (
        <ConfirmPop anchor={pops.pop.anchor} title={t('aiworkspace.table.selection.deleteAsk', { count: selection.size })} detail={t('aiworkspace.table.undoHint')} confirm={t('aiworkspace.common.delete')}
          onConfirm={() => { void deleteSelected() }} onClose={pops.close} />
      )}
      {pops.pop?.kind === 'cards' && (
        <TablePop anchor={pops.pop.anchor} onClose={pops.close} label={t('aiworkspace.table.card.fields')} testId="aiws-card-setup-panel" width={370}>
          <CardSetup tree={asTree} folded={tree.grid?.folded} current={config?.card} own={ownConfig?.card !== undefined} rows={shown.rows} fields={columns.map(c => c.field)} base={base}
            scopes={[sourceMode ? 'personal' : 'block', ...(canStructure ? ['table' as const] : [])]} save={async (value, scope) => {
              if (scope === 'table') {
                // the table's default card: every Block of the table that names no card of its own shows it
                await saveTableConfig((table) => { const next = { ...table }; if (value) next.card = value as unknown as Json; else delete next.card; return next })
              } else await saveAppearance(value ? { card: value as unknown as Json, ...(!asTree ? { item_style: 'default' } : {}) } : { card: null })
              if (value) setLayout('cards')
              pops.close()
            }} />
        </TablePop>
      )}
      {pops.pop?.kind === 'base-date' && (
        <TablePop anchor={pops.pop.anchor} onClose={pops.close} label={t('aiworkspace.table.base.title')} testId={`aiws-table-base-${tableId}`} width={340}>
          <BaseDatePanel key={source.data.content.key_revs.base_date ?? 0} source={source.data} base={base} structureReason={structureReason} onClose={pops.close} />
        </TablePop>
      )}
      {tree.overlays}
      {record && (
        <TableRecordPanel visitFields={payload.config?.visit_fields as VisitFields | undefined} onCheckin={checkin} bindings={payload.bindings} itemFields={payload.config?.item_fields} host={host} sourceId={sourceId} schemaId={schemaId} onInsert={insert} cellId={sourceMode ? null : cellId} fields={fields} titleField={titleField} state={record} rows={rows.rows} pager={pager}
          canUpdate={canUpdate} canAppend={canAppend} canDelete={canDelete} readOnlyReason={noEditing ? reason : null} base={base} computed={computed} queryTable={queryTable} form={form} starts={starts}
          tree={decl ? { decl, notice: relationsOf(tableConfig).notice, onMove: tree.place ? (recordId, parent) => tree.place?.([recordId], { parent }) : undefined } : null}
          onAskDelete={tree.askDelete ? (recordId, at) => tree.askDelete?.([recordId], at) : undefined}
          onOpen={(recordId) => setRecord({ kind: 'edit', recordId })} onClose={() => setRecord(null)} />
      )}
      {editBar && editBarRow && editBarField && (
        <PhoneEditBar key={`${editBar.recordId}/${editBar.fieldId}`} host={host} sourceId={sourceId} field={editBarField} row={editBarRow} pager={pager} base={base} onClose={() => setEditBar(null)} onAnnotate={onAnnotate} />
      )}
    </div>
    </RecordRelations>
    </TravelContext.Provider>
    </RecordPartitionContext.Provider>
  )
}

/** A phone's sheet for the filter and the fields: up from the bottom, over the page. */
function SheetPanel({ label, testId, onClose, children }: { label: string; testId: string; onClose: () => void; children: ReactNode }) {
  const anchor = anchorOf(null)
  return <TablePop anchor={anchor} onClose={onClose} label={label} testId={testId}>{children}</TablePop>
}
