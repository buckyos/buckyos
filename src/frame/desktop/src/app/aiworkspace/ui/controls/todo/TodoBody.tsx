/* The official to-do control's body (控件机制 TODO §0.2; 待办与日历 TODO T1–T4): one table of to-dos seen as a list or as
 * a board, both from the same records, projected as label, shape and person Blocks (G2) and laid out by the host's
 * `list` / `columns` layouts (G3).
 *
 *   list    quick add (Enter keeps adding; a pasted indented list becomes a tree), subtasks indented under their parent
 *           with a fold arrow (folding is the person's own), the status icon where the check box is (a press completes,
 *           the status label or a long press on the icon lists every status), the people it is assigned to at the
 *           right, drag to reorder — left and right choose the level, the middle of a row makes it that item's subtask —
 *           Tab / Shift+Tab change the level, completed trees in a section that folds, several selected for one action;
 *           ↑ ↓ move, ← → fold, Space completes, Enter renames, Delete
 *   board   one column per status option in its order, headed by the status's icon and colour; subtasks are cards of
 *           their own carrying the parent's title; a card dragged to another column changes its status (a placeholder
 *           shows where it lands), cards sort inside a column, columns fold, "+ column" adds a status option (needs
 *           `structure`; without it the button says why)
 *
 * Every drop is one Commit with the cells it changes guarded by their versions (two people moving two cards both
 * win; the same card: one wins, the other sees the service's result and a notice) and goes on the undo stack. On a
 * phone a long press starts the drag; lifting without moving opens the item's menu with "Indent", "Add a subtask" and
 * "Move under…". A table made before subtasks or assignees takes its `parent` field and tree declaration (or its
 * `assignee` field) with the first subtask (or assignment) of someone who may change its structure. */

import { useDiscussionRecords } from '../../notes/scope'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react'
import {
  ArrowDownToLine, ArrowUpToLine, Check, ChevronDown, ChevronRight, Columns3, CornerDownLeft, Ellipsis, Expand, FolderInput, IndentDecrease, IndentIncrease, Link2, List, ListPlus, ListTree,
  MessageSquarePlus, PanelLeftClose, PanelLeftOpen, Pencil, Plus, Settings2, Trash2, Undo2, UserPlus, UserRound,
} from 'lucide-react'
import { taskDefaults } from '../../table/relations'
import { columnDropAt, insertionAt, layoutColumns, layoutList, type LaidColumn } from '@controls/datalayout'
import { instantiate, type ProjectedNode, type Rect } from '@controls/projection'
import {
  boundIds, canPlaceUnder, deleteRecordsOp, indentPlace, insertRecordOp, isOrderKey, liftChildrenOps, orderAt, orderKeysBetween, outdentPlace, recordRef, recordRefId, sortTodos, TODO_DONE, TODO_SKIPPED, TODO_TREE,
  todoAddOps, todoCompleteOps, todoMoveOps, todoSkipOps, todoUpdateOps, todoUpgradeOps, topmostOf, treeMoveOps, treePath, type TodoItem, type TreePlace,
} from 'buckyos'
import type { Json, Operation, OptionDef } from '../../../api/types'
import { randomId } from '../../../api/ids'
import { sdkLocale } from '../../../i18n'
import { useEntity, useReadOnlyReason, useStore, useWorkspaceUi } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { PeoplePicker, usePeople } from '../../people'
import { optionColor, StatusIcon, statusScope, useOptionImages, type StatusScope } from '../../statusLook'
import { RecordPicker, RecordRefDisplay } from '../../table/recordRefs'
import { ContextAction } from '../../extensions/ContextAction'
import { ControlMenu, ControlPanel, anchorOf, type AnchorRect, type MenuItem } from '../data/ControlPopover'
import { openBlockMenu } from '../../blockui/bus'
import { PublishActions } from '../../blockui/PublishActions'
import { edgeScroll, localPoint, trackPress, type Point } from '../data/gestures'
import { ProjectedView, projectedAt } from '../data/ProjectedView'
import { useRecords, type RecordSet } from '../data/records'
import { useControlView } from '../data/viewState'
import { useParamConfig } from '../schedule/params'
import { submitData, type DataWrite } from '../data/write'
import { UnboundSource } from '../data/BindDialogs'
import { registerControlKeys } from '../data/keys'
import { annotatedRecords, copyRecordLink, openControlPage, recordAnchor, requestRecordFocus, useRecordFocus } from '../data/focus'
import { controlInputProps, type ControlBodyProps } from '../registry'
import { pickOf, publishPick } from '../../uimacro/instances'
import { StatusSettings } from './StatusSettings'
import { TodoDetail } from './TodoDetail'
import {
  CARD_GAP, CARD_TEMPLATE, cardHeight, COLUMN_COLLAPSED_W, COLUMN_GAP, COLUMN_HEADER, COLUMN_W, FOLD_GUTTER, ITEMS_BINDING, itemScope, itemsOf, lastOrderUnder, LIST_GAP, LIST_INDENT, LIST_ROW_H, LIST_TEMPLATE,
  listDropAt, newStatusOp, outlineCount, outlineNested, outlineRecords, overlayOf, pastedOutline, sectionsOf, subtreeRows, todayLocal, TODO_VIEW_DEFAULTS, TODO_VIEW_KEYS, todoTree, treeDeclOrFlat, unfolded, whoRight,
  type ListDrop, type ScopeOptions, type TodoNode, type TodoView,
} from './model'
import './todo.css'

const DONE_HEADER_H = 34
const MODE_LABEL = { list: 'aiworkspace.todo.mode.list', board: 'aiworkspace.todo.mode.board' } as const
const OVERSCAN = 400
/** The row where a subtask is typed: laid out with the records, no record itself. */
const ADD_ROW = '__add'
/** The most lines one paste adds. */
const PASTE_MAX = 500
const FOLDED_MAX = 2000

type Drag =
  | { kind: 'list'; ids: string[]; all: string[]; closed: boolean; pointer: Point; offset: Point; drop: ListDrop | null }
  | { kind: 'board'; ids: string[]; all: string[]; pointer: Point; offset: Point; target: { column: string; index: number } | null }

type Popover =
  | { kind: 'detail'; id: string; anchor: AnchorRect; subtask?: boolean }
  | { kind: 'menu' | 'status' | 'move' | 'delete'; ids: string[]; anchor: AnchorRect }
  | { kind: 'assign'; id: string; anchor: AnchorRect }
  | { kind: 'settings'; anchor: AnchorRect }

/** What is being typed as a new to-do: in the quick add, in a board column, or as a subtask of `parent`. */
interface Adding { column: string | null; parent?: string; text: string }

const multiline = (text: string) => /\n/.test(text.trim())

/** The write of a table that is not answered yet. What the next gesture writes is worked out after it, from the records
 * as it left them: a second Tab at once would expect the versions from before the first, and a second subtask typed
 * into a table made before subtasks would add the `parent` field again. */
const writing = new WeakMap<RecordSet, Promise<unknown>>()

export function TodoBody({ containerId, mode, active, size, phone, host }: ControlBodyProps) {
  const { t } = useAiwsText()
  const store = useStore()
  const container = useEntity(containerId)
  const sourceId = boundIds(container?.bindings?.[ITEMS_BINDING])[0] ?? null
  const source = useEntity(sourceId ?? '')
  const { set, snapshot } = useRecords(sourceId)
  const scoped = !!(sourceId && container?.binding_selectors?.[sourceId])
  const { snapshot: projection } = useRecords(scoped ? sourceId : null, container)
  const matches = useMemo(() => scoped ? new Set(projection.rows.filter(row => !row.tree?.context).map(row => row.record_id)) : null, [scoped, projection.rows])
  const defaults = taskDefaults(snapshot.fields, useParamConfig(containerId, container?.config?.create_defaults))
  const relations = useMemo(() => snapshot.fields.filter(f => f.ref_purpose === 'record' && f.ref_table && f.ref_table !== sourceId), [snapshot.fields, sourceId])
  const references = useMemo(() => {
    const links = new Map<string, { field: typeof relations[number]; value: Json; id: string }>()
    if (relations.length) for (const row of snapshot.rows) for (const field of relations) {
      const value = row.values[field.field_id]
      const id = recordRefId(value, field.ref_table)
      if (id) { links.set(row.record_id, { field, value, id }); break }
    }
    return links
  }, [snapshot.rows, relations])
  const ctl = useControlView<TodoView>(containerId, TODO_VIEW_DEFAULTS, TODO_VIEW_KEYS)
  const view = ctl.view
  const fit = host === 'flow' && container?.config?.fit_content === true && view.mode === 'list'
  const people = usePeople()
  const readOnlyNow = useReadOnlyReason()
  const caps = source?.capabilities ?? []
  const canWrite = !readOnlyNow && mode !== 'presentation_edit' && caps.includes('update')
  const canAdd = !readOnlyNow && mode !== 'presentation_edit' && (caps.includes('append') || caps.includes('update'))
  const canStructure = !readOnlyNow && caps.includes('structure')
  const noWrite = readOnlyNow ?? (mode === 'presentation_edit' ? t('aiworkspace.datactl.notHere') : t('aiworkspace.datactl.noUpdate'))
  const statusField = snapshot.fields.find((f) => f.field_id === 'status')
  const options = useMemo<OptionDef[]>(() => statusField?.options ?? [{ option_id: 'todo', label: t('aiworkspace.todo.status.todo') }, { option_id: TODO_DONE, label: t('aiworkspace.todo.status.done') }], [statusField, t])
  const firstStatus = options[0]?.option_id ?? 'todo'
  // how each status looks: its option's icon and colour, this control's `config.status_style` for the title (T2)
  const images = useOptionImages(options)
  const statusStyle = container?.config?.status_style
  const styleKey = JSON.stringify(statusStyle ?? null)
  const looks = useMemo(() => {
    const style = JSON.parse(styleKey) as unknown
    return new Map(options.map((o) => [o.option_id, statusScope(o.option_id, o, style, images)]))
  }, [options, styleKey, images])
  const lookOf = useCallback((status: string): StatusScope => looks.get(status) ?? statusScope(status, undefined, JSON.parse(styleKey), images), [looks, styleKey, images])
  const items = useMemo(() => itemsOf(snapshot.rows), [snapshot.rows])
  const byId = useMemo(() => new Map(items.map((i) => [i.record_id, i])), [items])
  // subtasks (T1): the table's tree declaration; a table without one lists flat until someone adds the first subtask
  const tree = snapshot.tree
  const levels = tree !== null
  const hasAssignee = snapshot.fields.some((f) => f.field_id === 'assignee')
  const viewer = store.session.info().principal ?? null
  const mine = view.mine && viewer !== null
  // every to-do in tree order (moves are computed in it); `shown` is what the view lists
  const allNodes = useMemo(() => todoTree(items, tree, sourceId ?? ''), [items, tree, sourceId])
  const shown = useMemo(() => (mine || matches ? todoTree(items, tree, sourceId ?? '', (i) =>
    (!matches || matches.has(i.record_id)) && (!mine || i.assignee.includes(viewer ?? ''))) : allNodes), [matches, mine, items, tree, sourceId, viewer, allNodes])
  useDiscussionRecords(containerId, () => sourceId ? shown.map((n) => [sourceId, n.row.record_id]) : [])
  const nodeOf = useMemo(() => new Map(allNodes.map((n) => [n.row.record_id, n])), [allNodes])
  const sections = useMemo(() => sectionsOf(shown), [shown])
  const closedIds = useMemo(() => new Set(sections.closed.map((n) => n.row.record_id)), [sections])
  const folded = useMemo(() => new Set(view.folded), [view.folded])
  const [rawSelection, setSelection] = useState<string[]>(() => { const pick = pickOf(store, containerId); return pick && pick.sourceId === sourceId ? [...pick.ids] : [] })
  const [anchorSel, setAnchorSel] = useState<string | null>(null)
  const [drag, setDrag] = useState<Drag | null>(null)
  // the drop reads the drag as it was last drawn (the write happens outside any state update)
  const dragRef = useRef<Drag | null>(null)
  useEffect(() => { dragRef.current = drag }, [drag])
  const [editing, setEditing] = useState<{ base: TodoItem; text: string } | null>(null)
  const cancelRename = useRef(false)
  const [rawPopover, setPopover] = useState<Popover | null>(null)
  const [rawAdding, setAdding] = useState<Adding | null>(null)
  // what is open about a record that left (deleted elsewhere) closes
  const popover = rawPopover && ('id' in rawPopover ? byId.has(rawPopover.id) : 'ids' in rawPopover ? rawPopover.ids.some((id) => byId.has(id)) : true) ? rawPopover : null
  const adding = rawAdding && (!rawAdding.parent || byId.has(rawAdding.parent)) ? rawAdding : null
  const cancelAdd = useRef(false)
  // what a paste could not do, said under the quick add
  const [addNote, setAddNote] = useState<string | null>(null)
  const [newColumn, setNewColumn] = useState<string | null>(null)
  // the row under the mouse: an unassigned one offers "assign" there
  const [hover, setHover] = useState<string | null>(null)
  const [scroll, setScroll] = useState({ top: 0, left: 0, h: 600, w: 600 })
  const rootRef = useRef<HTMLDivElement>(null)
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null)
  const ui = useWorkspaceUi()
  const followRecord = (table: string, id: string) => {
    const surface = store.outline.ancestors(containerId).find(key => ui.byId.get(key)?.kind === 'surface')
    const cells = ui.entities.filter(e => e.source_id === table && e.view_type === 'table' && !e.deleted && e.capabilities.includes('read'))
    const here = surface && cells.find(e => store.outline.ancestors(e.entity_id).includes(surface))
    const cell = here || cells[0]
    setPopover(null)
    requestRecordFocus(store, cell?.entity_id ?? 'source:' + table, id, 'card')
    if (!here || host === 'page') ui.openEntity(cell?.entity_id ?? table)
  }
  const noted = useMemo(() => annotatedRecords(ui.annotations, sourceId), [ui.annotations, sourceId])
  const today = todayLocal()
  // a record that left (deleted elsewhere) leaves the selection
  const selection = useMemo(() => rawSelection.filter((id) => byId.has(id)), [rawSelection, byId])
  const selected = useMemo(() => new Set(selection), [selection])

  const contentW = Math.max(120, size.w - (phone ? 16 : 24))
  const base = snapshot.base

  // ---- layout (list): the open trees, then the completed ones; a subtask's row starts further right
  const gutter = shown.some((n) => n.hasChildren) ? FOLD_GUTTER : 0
  const addParent = adding?.parent && view.mode === 'list' ? adding.parent : null
  const list = useMemo(() => {
    // the parent a subtask is being typed under shows its subtasks
    const hidden = addParent && folded.has(addParent) ? new Set([...folded].filter((id) => id !== addParent)) : folded
    const openRows = unfolded(sections.open, hidden)
    const closedRows = view.hide_done ? [] : unfolded(sections.closed, hidden)
    const lay = (rows: TodoNode[], y: number) => {
      const entries: { key: string; depth: number }[] = []
      // the row a subtask is typed in follows what is under its parent
      let under: number | null = null
      for (const n of rows) {
        if (under !== null && n.depth <= under) { entries.push({ key: ADD_ROW, depth: under + 1 }); under = null }
        entries.push({ key: n.row.record_id, depth: n.depth })
        if (n.row.record_id === addParent) under = n.depth
      }
      if (under !== null) entries.push({ key: ADD_ROW, depth: under + 1 })
      const laid = layoutList(entries.map((e) => ({ key: e.key, h: LIST_ROW_H + (references.has(e.key) ? 26 : 0) })), { y, width: contentW, gap: LIST_GAP })
      for (const e of entries) {
        const r = laid.rects.get(e.key)
        const x = gutter + e.depth * LIST_INDENT
        if (r) laid.rects.set(e.key, { ...r, x, w: Math.max(160, contentW - x) })
      }
      return laid
    }
    const top = lay(openRows, 0)
    const doneY = top.height + (top.rects.size ? 10 : 0)
    const bottom = lay(closedRows, doneY + DONE_HEADER_H)
    const rects = new Map([...top.rects, ...bottom.rects])
    let width = contentW
    for (const r of rects.values()) width = Math.max(width, r.x + r.w)
    return {
      rects, openRows, closedRows, doneY, width, height: doneY + (sections.closed.length ? DONE_HEADER_H : 0) + bottom.height + 16,
      keys: [...openRows, ...closedRows].map((n) => n.row.record_id),
    }
  }, [sections, folded, addParent, view.hide_done, contentW, gutter, references])

  // ---- layout (board): every to-do is a card in its status's column, a subtask too
  const cards = useMemo(() => sortTodos(shown.filter(n => !n.context).map(n => n.row)), [shown])
  const columnW = phone ? Math.max(200, size.w - 40) : COLUMN_W
  const board = useMemo(() => {
    const collapsed = new Set(view.collapsed)
    const cols = options.map((o) => ({ id: o.option_id, collapsed: collapsed.has(o.option_id) }))
    let cardItems = cards.map((i) => ({ key: i.record_id, column: options.some((o) => o.option_id === i.status) ? i.status : options[0]?.option_id ?? '', h: cardHeight(i, columnW - 16, nodeOf.get(i.record_id)?.parent?.title) }))
    // while a card is dragged, the board makes room where it would land
    if (drag?.kind === 'board' && drag.target) {
      const moving = new Set(drag.ids)
      const moved = cardItems.filter((c) => moving.has(c.key))
      const rest = cardItems.filter((c) => !moving.has(c.key))
      const inColumn = rest.filter((c) => c.column === drag.target!.column)
      const at = inColumn[drag.target.index]
      const slot = { key: '__slot', column: drag.target.column, h: moved.reduce((h, c) => h + c.h + CARD_GAP, -CARD_GAP) }
      const index = at ? rest.indexOf(at) : rest.length
      cardItems = [...rest.slice(0, index), slot, ...rest.slice(index), ...moved.map((c) => ({ ...c, column: '__dragging' }))]
    }
    const height = Math.max(size.h - 60, 200)
    return layoutColumns(cols, cardItems, { height, columnWidth: columnW, collapsedWidth: COLUMN_COLLAPSED_W, gap: COLUMN_GAP, header: COLUMN_HEADER, padding: 8, cardGap: CARD_GAP })
  }, [cards, nodeOf, options, view.collapsed, columnW, drag, size.h])
  const boardHeight = Math.max(...board.columns.map((c) => COLUMN_HEADER + c.contentHeight + 56), size.h - 60)

  const scopeOf = useCallback((item: TodoItem, extra: Partial<ScopeOptions> = {}) => itemScope(item, {
    selected: false, today, firstStatus, base, narrow: phone, look: lookOf(item.status),
    statusLabel: options.find((o) => o.option_id === item.status)?.label ?? item.status, ...extra,
  }), [today, firstStatus, base, phone, lookOf, options])

  // ---- projection: only what is near the visible part is instantiated (G7)
  const nodes = useMemo(() => {
    const out: ProjectedNode[] = []
    const visible = (r: Rect) => r.y + r.h > scroll.top - OVERSCAN && r.y < scroll.top + scroll.h + OVERSCAN && r.x + r.w > scroll.left - OVERSCAN && r.x < scroll.left + scroll.w + OVERSCAN
    if (view.mode === 'list') {
      for (const n of [...list.openRows, ...list.closedRows]) {
        const id = n.row.record_id
        const rect = list.rects.get(id)
        if (!rect || !visible(rect)) continue
        out.push(...instantiate(containerId, LIST_TEMPLATE, { key: id, scope: scopeOf(n.row, { selected: selected.has(id), noted: noted.has(id), hasChildren: n.hasChildren, folded: folded.has(id), context: n.context }) }, { ...rect, h: LIST_ROW_H }))
      }
      return out
    }
    for (const item of cards) {
      const id = item.record_id
      const rect = board.rects.get(id)
      if (!rect || !visible(rect)) continue
      out.push(...instantiate(containerId, CARD_TEMPLATE, { key: id, scope: scopeOf(item, { selected: selected.has(id), noted: noted.has(id), card: true, parentTitle: nodeOf.get(id)?.parent?.title }) }, rect))
    }
    return out
  }, [cards, list, board, view.mode, scroll, selected, containerId, noted, folded, nodeOf, scopeOf])

  const rectOf = (id: string) => (view.mode === 'list' ? list.rects : board.rects).get(id)
  const rowAnchor = (id: string) => anchorOf(scrollEl, rectOf(id))
  const openDetail = (id: string, subtask?: boolean) => setPopover({ kind: 'detail', id, anchor: rowAnchor(id), ...(subtask ? { subtask } : {}) })
  const openMenu = (ids: string[], at: string) => setPopover({ kind: 'menu', ids, anchor: rowAnchor(at) })

  // ---- writes
  const write = (label: string, operations: Operation[], effects: Pick<DataWrite, 'overlay' | 'created' | 'removed'> = {}) => {
    if (!sourceId) return Promise.resolve(false)
    return submitData(store, set, { editId: `todo:${sourceId}:${randomId()}`, label, operations, ...effects })
  }
  const refuse = () => { if (!canWrite) store.notify('info', noWrite); return !sourceId || !canWrite }
  /** The records as they are now: a write that waited its turn reads the versions the one before it left. */
  const live = () => {
    const now = set?.snapshot() ?? snapshot
    const rows = itemsOf(now.rows)
    return { rows, byId: new Map(rows.map((i) => [i.record_id, i])), nodes: todoTree(rows, now.tree, sourceId ?? ''), tree: now.tree }
  }
  /** Carry out what a gesture writes in its turn: at once when no write of this table is on its way, after it otherwise. */
  const inTurn = (act: () => Promise<unknown> | undefined): Promise<void> => {
    const run = async () => { await act() }
    if (!set) return run()
    const before = writing.get(set)
    const mine = before ? before.then(run) : run()
    const over = mine.then(() => undefined, () => undefined)
    writing.set(set, over)
    void over.then(() => { if (writing.get(set) === over) writing.delete(set) })
    return mine
  }
  const itemsOfIds = (ids: readonly string[]) => { const now = live().byId; return ids.map((id) => now.get(id)).filter((i): i is TodoItem => Boolean(i)) }

  /** What gives the table its `parent` field and tree declaration (nothing when it has them); null: not this person. */
  const upgrade = (want: { subtasks?: boolean; assignee?: boolean }): Operation[] | null => {
    // the table as it is now (this render may be older than an upgrade that just went through)
    const now = set?.snapshot() ?? snapshot
    if (!sourceId || ((!want.subtasks || now.tree !== null) && (!want.assignee || now.fields.some((f) => f.field_id === 'assignee')))) return []
    if (!canStructure) return null
    return todoUpgradeOps(sourceId, { fields: [...now.fields], payload: { tree: now.tree }, key_revs: { ...now.keyRevs } }, want, sdkLocale()) as Operation[]
  }
  /** Read the table again until it shows what a Commit did to its fields (a read overtaken by a newer one shows nothing
   * new). */
  const reread = async (shows: () => boolean) => {
    for (let i = 0; set && i < 6 && !shows(); i += 1) await set.reload()
  }
  /** A write that may begin with the table's upgrade (`pre`, for `want`): its turn lasts until the table is read with it. */
  const writeUpgrading = async (pre: Operation[], want: { subtasks?: boolean; assignee?: boolean }, label: string, ops: Operation[], effects: Pick<DataWrite, 'overlay' | 'created' | 'removed'>) => {
    const ok = await write(label, [...pre, ...ops], effects)
    if (ok && pre.length) await reread(() => upgrade(want)?.length === 0)
    return ok
  }
  // why subtasks / assignees cannot be changed here (false: they can)
  const subtaskWhy: string | false = !canWrite ? noWrite : levels || canStructure ? false : t('aiworkspace.todo.subtask.needStructure')
  const assignWhy: string | false = !canWrite ? noWrite : hasAssignee || canStructure ? false : t('aiworkspace.todo.assignNeedStructure')

  /** Tick: what is open becomes done, what is over goes back to the first status. */
  const toggleDone = (ids: string[], value?: boolean) => {
    if (refuse() || !sourceId) return
    void inTurn(() => {
      const targets = itemsOfIds(ids)
      const to = value ?? !targets.every((i) => i.closed)
      const now = new Date().toISOString()
      const ops: Operation[] = []
      const overlay: Record<string, Record<string, Json | undefined>> = {}
      for (const item of targets) {
        if (item.closed === to) continue
        ops.push(...todoCompleteOps(sourceId, item, to, { now, reopenStatus: firstStatus }) as Operation[])
        overlay[item.record_id] = to ? { status: TODO_DONE, done_at: now } : { status: firstStatus, done_at: undefined }
      }
      return write(t(to ? 'aiworkspace.todo.completeN' : 'aiworkspace.todo.reopenN', { count: Object.keys(overlay).length }), ops, { overlay })
    })
  }

  /** Give items a status where they are (the status picker, the list's menu). */
  const setStatus = (ids: string[], status: string) => {
    if (refuse() || !sourceId) return
    void inTurn(() => {
      const now = new Date().toISOString()
      const ops: Operation[] = []
      const overlay: Record<string, Record<string, Json | undefined>> = {}
      for (const item of itemsOfIds(ids)) {
        if (item.status === status) continue
        ops.push(...todoMoveOps(sourceId, item, { status }, { now }) as Operation[])
        overlay[item.record_id] = { status, ...(status === TODO_DONE ? { done_at: now } : item.done ? { done_at: undefined } : {}) }
      }
      const n = Object.keys(overlay).length
      return n ? write(t('aiworkspace.todo.moveToStatus', { n, status: options.find((o) => o.option_id === status)?.label ?? status }), ops, { overlay }) : undefined
    })
  }

  /** "Not applicable": over without being done (only when the table has the `skipped` status). */
  const skip = (ids: string[]) => {
    if (refuse() || !sourceId) return
    void inTurn(() => {
      const ops: Operation[] = []
      const overlay: Record<string, Record<string, Json | undefined>> = {}
      for (const item of itemsOfIds(ids)) {
        if (item.status === TODO_SKIPPED) continue
        ops.push(...todoSkipOps(sourceId, item) as Operation[])
        overlay[item.record_id] = { status: TODO_SKIPPED, done_at: undefined }
      }
      return ops.length ? write(t('aiworkspace.todo.skip'), ops, { overlay }) : undefined
    })
  }

  /** The key after which a new to-do goes: the last of its siblings (of a board column's cards). */
  const lastKey = (parent: string | null, status?: string): string | null => {
    const now = live()
    const keys = status ? now.rows.filter((i) => i.status === status).map((i) => i.order) : [lastOrderUnder(now.nodes, parent)]
    return keys.filter(isOrderKey).sort().pop() ?? null
  }

  const addItem = async (title: string, where: { status?: string; parent?: string } = {}) => {
    if (!sourceId || !title.trim()) return
    if (!canAdd) { store.notify('info', noWrite); return }
    const parent = where.parent ?? null
    await inTurn(async () => {
      // the first subtask of an older table gives it the field and the declaration
      const want = { subtasks: true }
      const pre = parent ? upgrade(want) : []
      if (pre === null) return
      const column = where.status ?? firstStatus
      const now = new Date().toISOString()
      const values = { title: title.trim(), status: column, ...(column === TODO_DONE ? { done_at: now } : {}) }
      const { record_id, order } = todoAddOps(sourceId, { ...values, ...(parent ? { parent } : {}) }, { after: lastKey(parent, parent ? undefined : where.status) })
      if (parent && folded.has(parent)) ctl.set({ folded: view.folded.filter((id) => id !== parent) })
      const record = { ...defaults, ...values, order, ...(parent ? { parent: recordRef(sourceId, parent) } : {}) }
      await writeUpgrading(pre, want, t('aiworkspace.todo.addOne', { title: values.title }), [insertRecordOp(sourceId, [{ record_id, values: record }]) as Operation], { created: { [record_id]: record } })
      // the new item scrolls into sight
      window.requestAnimationFrame(() => rootRef.current?.querySelector(`[data-item="${record_id}"]`)?.scrollIntoView({ block: 'nearest' }))
    })
  }

  /** Several pasted lines: a Markdown list or indented lines become to-dos with their subtasks, in one Commit. */
  const addOutline = async (text: string, where: { parent?: string } = {}) => {
    if (!sourceId) return
    if (!canAdd) { store.notify('info', noWrite); return }
    const lines = text.replace(/\r\n?/g, '\n').split('\n').filter((l) => l.trim())
    const outline = pastedOutline(lines.slice(0, PASTE_MAX).join('\n'))
    if (!outline.length) return
    const parent = where.parent ?? null
    await inTurn(async () => {
      const want = { subtasks: true }
      const pre = outlineNested(outline) || parent ? upgrade(want) : []
      // without the table's structure the lines still become to-dos, one level
      const flat = pre === null
      setAddNote(flat ? t('aiworkspace.todo.pasteFlat') : lines.length > PASTE_MAX ? t('aiworkspace.todo.pasteTooMany', { max: PASTE_MAX }) : null)
      const records = outlineRecords(sourceId, outline, { parent: flat ? null : parent, after: lastKey(flat ? null : parent), status: firstStatus, flat }).map(r => ({ ...r, values: { ...defaults, ...r.values } }))
      if (parent && folded.has(parent)) ctl.set({ folded: view.folded.filter((id) => id !== parent) })
      await writeUpgrading(pre ?? [], want, t('aiworkspace.todo.addN', { count: outlineCount(outline) }), [insertRecordOp(sourceId, records) as Operation], { created: Object.fromEntries(records.map((r) => [r.record_id, r.values])) })
    })
  }

  /** Delete to-dos, each with everything under it. */
  const deleteTrees = (ids: readonly string[]) => {
    if (!sourceId || !ids.length) return
    void inTurn(() => {
      const { nodes } = live()
      const rows = subtreeRows(nodes, topmostOf(nodes, ids))
      return rows.length ? write(t('aiworkspace.todo.deleteN', { count: rows.length }), [deleteRecordsOp(sourceId, rows) as Operation], { removed: rows.map((r) => r.record_id) }) : undefined
    })
    setSelection([])
  }
  /** "Only this one": its subtasks move up to where it was. */
  const deleteOnly = (id: string) => {
    if (!sourceId) return
    void inTurn(() => {
      const now = live()
      const item = now.byId.get(id)
      if (!item) return undefined
      const lift = liftChildrenOps(sourceId, now.nodes, treeDeclOrFlat(now.tree), id) as Operation[]
      return write(t('aiworkspace.todo.deleteN', { count: 1 }), [...lift, deleteRecordsOp(sourceId, [item]) as Operation], { overlay: overlayOf(lift), removed: [id] })
    })
    setSelection([])
  }
  /** Delete to-dos, each with its subtasks: at once when none has any, after saying how many otherwise. */
  const removeItems = (ids: string[], anchor?: AnchorRect) => {
    if (refuse()) return
    const top = topmostOf(allNodes, ids)
    const rows = subtreeRows(allNodes, top)
    if (rows.length === top.length) { deleteTrees(top.map((n) => n.row.record_id)); return }
    setPopover({ kind: 'delete', ids: top.map((n) => n.row.record_id), anchor: anchor ?? rowAnchor(top[0].row.record_id) })
  }

  /** Put to-dos (each with what is under it) at a place of the tree: the parent and the order of each, one Commit. */
  const moveInTree = (ids: readonly string[], place: TreePlace) => {
    if (refuse() || !sourceId) return
    void inTurn(() => {
      const now = live()
      const top = topmostOf(now.nodes, ids)
      if (!top.length || !top.every((n) => canPlaceUnder(now.nodes, n.row.record_id, place.parent))) return undefined
      // the first subtask of an older table gives it the field and the declaration
      const want = { subtasks: true }
      const pre = place.parent !== null ? upgrade(want) : []
      if (pre === null) return undefined
      let ops: Operation[]
      try {
        ops = treeMoveOps(sourceId, now.nodes, now.tree ?? (place.parent !== null ? TODO_TREE : treeDeclOrFlat(null)), top.map((n) => n.row), place) as Operation[]
      } catch {
        store.notify('error', t('aiworkspace.todo.orderExhausted'))
        return undefined
      }
      if (!ops.length) return undefined
      const level = top.some((n) => (n.parent?.record_id ?? null) !== place.parent)
      if (place.parent !== null && folded.has(place.parent)) ctl.set({ folded: view.folded.filter((id) => id !== place.parent) })
      return writeUpgrading(pre, want, t(level ? 'aiworkspace.todo.levelN' : 'aiworkspace.todo.reorderN', { count: top.length }), ops, { overlay: overlayOf(ops) })
    })
  }

  /** The topmost of `ids` that share the first one's parent: what Tab, "move to the top" and the like act on together. */
  const siblingsOf = (ids: readonly string[]) => {
    const top = topmostOf(allNodes, ids)
    return top.filter((n) => (n.parent?.record_id ?? null) === (top[0].parent?.record_id ?? null))
  }
  /** Tab / Shift+Tab: under the sibling before, or out to follow the parent. */
  const levelPlace = (ids: readonly string[], out: boolean): TreePlace | null => {
    const group = siblingsOf(ids)
    return group.length ? (out ? outdentPlace : indentPlace)(allNodes, group[0].row.record_id) : null
  }
  const shiftLevel = (ids: readonly string[], out: boolean) => {
    const place = levelPlace(ids, out)
    if (place) moveInTree(siblingsOf(ids).map((n) => n.row.record_id), place)
  }
  /** Among its siblings: first, last, or one step (the list's "move to the top", Alt+↑). */
  const moveAmongSiblings = (ids: readonly string[], to: 'top' | 'bottom' | 'up' | 'down') => {
    const group = siblingsOf(ids)
    if (!group.length) return
    const parent = group[0].parent?.record_id ?? null
    const moving = new Set(group.map((n) => n.row.record_id))
    // top-level trees keep to their section (open or completed)
    const closed = closedIds.has(group[0].row.record_id)
    const peers = allNodes.filter((n) => (n.parent?.record_id ?? null) === parent && (parent !== null || closedIds.has(n.row.record_id) === closed))
    const rest = peers.filter((n) => !moving.has(n.row.record_id))
    const at = peers.findIndex((n) => moving.has(n.row.record_id))
    const before = peers.slice(0, at).filter((n) => !moving.has(n.row.record_id)).length
    const index = to === 'top' ? 0 : to === 'bottom' ? rest.length : to === 'up' ? before - 1 : before + 1
    if (index < 0 || index > rest.length || index === before) return
    moveInTree([...moving], { parent, after: index === 0 ? null : rest[index - 1].row.record_id })
  }

  /** Board: move cards to `status` at `index` among the cards of that column (the moved ones excluded). */
  const moveCards = (ids: string[], to: { status: string; index: number }) => {
    if (refuse() || !sourceId) return
    void inTurn(() => {
      const moving = itemsOfIds(ids)
      if (!moving.length) return undefined
      const ids_ = new Set(ids)
      const place = cards.filter((i) => i.status === to.status && !ids_.has(i.record_id))
      const before = to.index > 0 ? place[Math.min(to.index, place.length) - 1]?.order ?? null : null
      const after = to.index < place.length ? place[to.index]?.order ?? null : null
      let keys: string[]
      try {
        keys = moving.length === 1 ? [orderAt(place, Math.min(to.index, place.length))] : orderKeysBetween(before, after && before !== null && after <= before ? null : after, moving.length)
      } catch {
        store.notify('error', t('aiworkspace.todo.orderExhausted'))
        return undefined
      }
      const now = new Date().toISOString()
      const ops: Operation[] = []
      const overlay: Record<string, Record<string, Json | undefined>> = {}
      moving.forEach((item, i) => {
        ops.push(...todoMoveOps(sourceId, item, { status: to.status, order: keys[i] }, { now }) as Operation[])
        overlay[item.record_id] = { order: keys[i], status: to.status, ...(to.status !== item.status ? { done_at: to.status === TODO_DONE ? now : undefined } : {}) }
      })
      const same = moving.every((item) => item.status === to.status)
      const statusLabel = options.find((o) => o.option_id === to.status)?.label ?? to.status
      return write(same ? t('aiworkspace.todo.reorderN', { count: moving.length }) : t('aiworkspace.todo.moveToStatus', { n: moving.length, status: statusLabel }), ops, { overlay })
    })
  }

  /** Who a to-do is assigned to (T3); the first assignment in an older table adds the `assignee` field. */
  const assign = (id: string, who: string[]) => {
    if (refuse() || !sourceId) return
    void inTurn(() => {
      const item = live().byId.get(id)
      const want = { assignee: true }
      const pre = item ? upgrade(want) : null
      if (!item || pre === null) return undefined
      // people kept in `ext.assignee` move to the field with the first change
      const ops = todoUpdateOps(sourceId, item, { assignee: who, ...(item.ext.assignee !== undefined ? { ext_merge: { assignee: null } } : {}) }) as Operation[]
      return ops.length ? writeUpgrading(pre, want, t('aiworkspace.todo.assignEdit', { title: item.title }), ops, { overlay: { [id]: { ...overlayOf(ops)[id], assignee: who.length ? who : undefined } } }) : undefined
    })
  }

  const beginRename = (item: TodoItem | undefined) => {
    if (!canWrite || !item) return
    cancelRename.current = false
    setEditing({ base: item, text: item.title })
  }

  const finishRename = () => {
    setEditing(null)
    if (cancelRename.current || !editing || !canWrite || !sourceId) return
    const { base: from, text } = editing
    const title = text.trim()
    if (!title || title === from.title.trim()) return
    void inTurn(() => write(t('aiworkspace.todo.renameOne'), todoUpdateOps(sourceId, from, { title }) as Operation[], { overlay: { [from.record_id]: { title } } }))
  }

  const addColumn = (label: string) => {
    if (!sourceId || !label.trim()) return
    void inTurn(async () => {
      const status = () => (set?.snapshot() ?? snapshot).fields.find((f) => f.field_id === 'status')
      const rev = status()?.def_rev ?? 0
      const outcome = await store.submit({ editId: `todo:${sourceId}:option`, label: t('aiworkspace.todo.addColumnEdit', { name: label.trim() }), operations: [newStatusOp(sourceId, status()?.options ?? options, label.trim(), rev)] })
      if (outcome.status === 'accepted') await reread(() => (status()?.def_rev ?? 0) > rev)
    })
  }

  /** Folding is the person's own: nothing is written to the document. */
  const toggleFold = (id: string) => {
    const next = folded.has(id) ? view.folded.filter((x) => x !== id) : [...view.folded.filter((x) => byId.has(x)), id].slice(-FOLDED_MAX)
    ctl.set({ folded: next.length ? next : null })
  }

  /** Type a subtask of `id`: in a row under it in the list, in its details on the board. */
  const beginSubtask = (id: string) => {
    if (subtaskWhy) return
    if (view.mode !== 'list') { openDetail(id, true); return }
    setSelection([id])
    setAnchorSel(id)
    setAdding({ column: null, parent: id, text: '' })
  }

  // ---- selection and keys
  const visibleOrder = () => (view.mode === 'list' ? list.keys : board.columns.flatMap((c) => c.keys.filter((k) => !k.startsWith('__'))))
  // what a button on the page reads as picked: only what is seen as picked here
  const seen = visibleOrder()
  const pickedKey = selection.filter((id) => seen.includes(id)).join('\n')
  useEffect(() => {
    if (sourceId && !snapshot.loading && !snapshot.error && !drag) publishPick(store, containerId, sourceId, pickedKey ? pickedKey.split('\n') : [])
  }, [store, containerId, sourceId, snapshot.loading, snapshot.error, drag, pickedKey])

  const select = (id: string, event?: { shiftKey?: boolean; metaKey?: boolean; ctrlKey?: boolean }) => {
    const order = visibleOrder()
    if (event?.shiftKey && anchorSel && order.includes(anchorSel)) {
      const a = order.indexOf(anchorSel), b = order.indexOf(id)
      setSelection(order.slice(Math.min(a, b), Math.max(a, b) + 1))
      return
    }
    if (event?.metaKey || event?.ctrlKey) {
      setSelection((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]))
      setAnchorSel(id)
      return
    }
    setSelection([id])
    setAnchorSel(id)
  }

  const onKey = (event: KeyboardEvent | ReactKeyboardEvent): boolean => {
    if (editing || adding || popover) return false
    const mod = event.metaKey || event.ctrlKey
    const order = visibleOrder()
    const current = selection[selection.length - 1]
    const at = current ? order.indexOf(current) : -1
    if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && !mod) {
      if (event.altKey && current && canWrite) {
        // Alt+↑ / ↓ moves the item: among its siblings in the list, inside its column on the board
        const item = byId.get(current)
        if (!item) return true
        if (view.mode === 'list') { moveAmongSiblings([current], event.key === 'ArrowDown' ? 'down' : 'up'); return true }
        const peers = cards.filter((i) => i.status === item.status)
        const i = peers.findIndex((p) => p.record_id === current)
        const next = event.key === 'ArrowDown' ? Math.min(peers.length - 1, i + 1) : Math.max(0, i - 1)
        if (next !== i) moveCards([current], { status: item.status, index: next })
        return true
      }
      const next = order[Math.max(0, Math.min(order.length - 1, at < 0 ? 0 : at + (event.key === 'ArrowDown' ? 1 : -1)))]
      if (next) {
        select(next, { shiftKey: event.shiftKey })
        scrollEl?.querySelector(`[data-item="${next}"]`)?.scrollIntoView({ block: 'nearest' })
      }
      return true
    }
    if ((event.key === 'ArrowLeft' || event.key === 'ArrowRight') && view.mode === 'board' && current) {
      const item = byId.get(current)
      const ci = options.findIndex((o) => o.option_id === item?.status)
      const target = options[ci + (event.key === 'ArrowRight' ? 1 : -1)]
      if (!item || !target) return true
      if (event.altKey && canWrite) { moveCards([current], { status: target.option_id, index: 0 }); return true }
      const first = board.columns.find((c) => c.id === target.option_id)?.keys.find((k) => !k.startsWith('__'))
      if (first) select(first)
      return true
    }
    if ((event.key === 'ArrowLeft' || event.key === 'ArrowRight') && view.mode === 'list' && current && !mod && !event.altKey) {
      // ← folds a parent (or goes to the parent), → unfolds it
      const node = nodeOf.get(current)
      if (!node) return true
      if (event.key === 'ArrowRight') { if (node.hasChildren && folded.has(current)) toggleFold(current); return true }
      if (node.hasChildren && !folded.has(current)) toggleFold(current)
      else if (node.parent && order.includes(node.parent.record_id)) select(node.parent.record_id)
      return true
    }
    if (event.key === 'Tab' && view.mode === 'list' && selection.length && !mod && !event.altKey) {
      if (!subtaskWhy) shiftLevel(selection, event.shiftKey)
      return true
    }
    if (event.key === ' ' && selection.length) { toggleDone(selection); return true }
    if (event.key === 'Enter' && current && !mod) { beginRename(byId.get(current)); return true }
    if ((event.key === 'Delete' || event.key === 'Backspace') && selection.length) { removeItems(selection); return true }
    if (mod && event.key.toLowerCase() === 'a') { setSelection(order); return true }
    if (event.key === 'Escape' && selection.length) { setSelection([]); return true }
    if (event.key === 'n' && !mod && canAdd) { setAdding({ column: view.mode === 'board' ? options[0]?.option_id ?? null : null, text: '' }); return true }
    return false
  }

  // a link to one of the records (G12): show it (its section and its parents unfolded, its column open) and select it
  useRecordFocus(containerId, (focus) => {
    const item = byId.get(focus.record)
    if (item && view.mode === 'list') {
      const up = new Set(treePath(allNodes, item.record_id).map((p) => p.record_id))
      ctl.set({
        ...(closedIds.has(item.record_id) && view.hide_done ? { hide_done: false } : {}),
        ...(view.folded.some((id) => up.has(id)) ? { folded: view.folded.filter((id) => !up.has(id)) } : {}),
      })
    }
    if (item && view.mode === 'board' && view.collapsed.includes(item.status)) ctl.set({ collapsed: view.collapsed.filter((c) => c !== item.status) })
    setSelection([focus.record])
    setAnchorSel(focus.record)
    window.setTimeout(() => rootRef.current?.querySelector(`[data-item="${focus.record}"]`)?.scrollIntoView({ block: 'center' }), 80)
  })

  // the canvas hands the keys of a selected control to it (the handler of the latest render)
  const keyRef = useRef(onKey)
  useEffect(() => { keyRef.current = onKey })
  useEffect(() => registerControlKeys(containerId, (event) => keyRef.current(event)), [containerId])

  // ---- pointer
  const toLocal = (x: number, y: number) => localPoint(scrollEl, x, y)
  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!active) return
    const hit = projectedAt(event.target, scrollEl)
    if (!hit) {
      if ((event.target as HTMLElement).closest('.aiws-dc-canvas') && !(event.target as HTMLElement).closest('button, input')) setSelection([])
      return
    }
    const id = hit.item
    const item = byId.get(id)
    if (!item) return
    rootRef.current?.focus({ preventScroll: true })
    const acted = selected.has(id) && selection.length > 1 ? selection : [id]
    // the icon and the fold arrow act at every press (a quick second one is no double tap)
    const press = (): boolean => {
      if (hit.role === 'check') { toggleDone(acted); return true }
      if (hit.role === 'fold') { toggleFold(id); return true }
      return false
    }
    trackPress(event.nativeEvent, `${id}:${hit.role}`, toLocal, {
      onTap: (_p, e) => {
        if (press()) return
        if (hit.role === 'status' && canWrite) { setPopover({ kind: 'status', ids: acted, anchor: rowAnchor(id) }); return }
        if (phone && !e.shiftKey) { openDetail(id); return }
        if (hit.role === 'assignee' && !assignWhy) { setPopover({ kind: 'assign', id, anchor: rowAnchor(id) }); return }
        select(id, e)
      },
      onDoubleTap: () => {
        if (press()) return
        if (hit.role === 'title' && canWrite) beginRename(item)
        else openDetail(id)
      },
      // a long press on the status icon lists every status; elsewhere it opens the item's menu
      onLongPress: () => (hit.role === 'check' && canWrite ? setPopover({ kind: 'status', ids: acted, anchor: rowAnchor(id) }) : openMenu(selected.has(id) ? selection : [id], id)),
      onDragStart: canWrite && hit.role !== 'check' && hit.role !== 'fold' ? (start) => {
        const closed = closedIds.has(id)
        const picked = selected.has(id) ? (view.mode === 'board' ? selection : selection.filter((s) => closedIds.has(s) === closed)) : [id]
        if (!selected.has(id)) { setSelection([id]); setAnchorSel(id) }
        const rect = rectOf(id)
        const offset = rect ? { x: start.x - rect.x, y: start.y - rect.y } : { x: 0, y: 0 }
        if (view.mode === 'board') { setDrag({ kind: 'board', ids: picked, all: picked, pointer: start, offset, target: null }); return true }
        // a parent takes what is under it along
        const top = topmostOf(allNodes, picked)
        setDrag({ kind: 'list', ids: top.map((n) => n.row.record_id), all: subtreeRows(allNodes, top).map((r) => r.record_id), closed, pointer: start, offset, drop: null })
        return true
      } : undefined,
      onDragMove: (p) => {
        setDrag((d) => {
          if (!d) return d
          if (d.kind === 'list') {
            const moving = new Set(d.all)
            const rows = (d.closed ? list.closedRows : list.openRows).filter((n) => !moving.has(n.row.record_id))
            const drop = listDropAt(rows, list.rects, allNodes, d.ids, p.y, p.x - d.offset.x, { levels, gutter, emptyY: d.closed ? list.doneY + DONE_HEADER_H : 0 })
            return { ...d, pointer: p, drop }
          }
          const target = columnDropAt(board, p.x, p.y, undefined)
          if (!target) return { ...d, pointer: p }
          const keys = (board.columns.find((c) => c.id === target.column)?.keys ?? []).filter((k) => !k.startsWith('__') && !d.ids.includes(k))
          const at = insertionAt(keys, board.rects, p.y)
          return { ...d, pointer: p, target: board.columns.find((c) => c.id === target.column)?.collapsed ? { column: target.column, index: 0 } : { column: target.column, index: at.index } }
        })
      },
      onDragEnd: (_p, _s, cancelled) => {
        const d = dragRef.current
        setDrag(null)
        if (!d || cancelled) return
        if (d.kind === 'list' && d.drop) moveInTree(d.ids, d.drop.place)
        if (d.kind === 'board' && d.target) moveCards(d.ids, { status: d.target.column, index: d.target.index })
      },
    })
  }
  // a drag near the edge scrolls
  useEffect(() => {
    if (!drag) return
    const onMove = (e: PointerEvent) => edgeScroll((fit && scrollEl?.closest<HTMLElement>('.aiws-flow-host, .aiws-reading')) || scrollEl, e.clientX, e.clientY, view.mode === 'board' ? 'both' : 'y')
    window.addEventListener('pointermove', onMove)
    return () => window.removeEventListener('pointermove', onMove)
  }, [drag, scrollEl, view.mode, fit])

  const onHover = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.pointerType !== 'mouse' || !active) return
    const target = event.target as HTMLElement
    const id = projectedAt(target, scrollEl)?.item ?? target.closest<HTMLElement>('[data-assign]')?.dataset.assign ?? null
    if (id !== hover) setHover(id)
  }

  // keep the visible window for the projection
  useLayoutEffect(() => {
    if (!scrollEl) return
    const outer = fit ? scrollEl.closest<HTMLElement>('.aiws-flow-host, .aiws-reading') : null
    const update = () => {
      const top = outer ? outer.getBoundingClientRect().top - scrollEl.getBoundingClientRect().top : scrollEl.scrollTop
      const left = scrollEl.scrollLeft, h = (outer ?? scrollEl).clientHeight, w = scrollEl.clientWidth
      setScroll(old => old.top === top && old.left === left && old.h === h && old.w === w ? old : { top, left, h, w })
    }
    update()
    scrollEl.addEventListener('scroll', update, { passive: true })
    outer?.addEventListener('scroll', update, { passive: true })
    const resize = new ResizeObserver(update)
    if (outer) {
      resize.observe(outer)
      if (outer.firstElementChild) resize.observe(outer.firstElementChild)
    }
    return () => {
      resize.disconnect()
      outer?.removeEventListener('scroll', update)
      scrollEl.removeEventListener('scroll', update)
    }
  }, [scrollEl, view.mode, size.w, size.h, fit, list.height])

  // the view menu (UI 框架 PRD §10.1): published to the Block's menu — the ⋯ of this title row on a canvas, of the Block's title row on a flow
  // page (§6.2), its toolbar's "more", the phone's context window, the control page's bar; "open as a page" is the Block menu's "expand",
  // so it is not published
  const viewItems: (MenuItem | 'separator')[] = [
    { id: 'hide-done', label: t('aiworkspace.todo.hideDone'), checked: view.hide_done, icon: view.hide_done ? <Check size={14} /> : null, run: () => ctl.set({ hide_done: !view.hide_done }) },
    ...(viewer ? [{ id: 'mine', label: t('aiworkspace.todo.mine'), checked: view.mine, icon: view.mine ? <Check size={14} /> : <UserRound size={14} />, run: () => ctl.set({ mine: !view.mine }) } as MenuItem] : []),
    ...(view.mode === 'list' && levels ? [{ id: 'unfold', label: t('aiworkspace.todo.unfoldAll'), icon: <ListTree size={14} />, disabled: view.folded.length ? false : t('aiworkspace.todo.noneFoldedItems'), run: () => ctl.set({ folded: null }) } as MenuItem] : []),
    ...(view.mode === 'board' ? [{ id: 'expand', label: t('aiworkspace.todo.expandColumns'), icon: <PanelLeftOpen size={14} />, disabled: view.collapsed.length ? false : t('aiworkspace.todo.noneFolded'), run: () => ctl.set({ collapsed: [] }) } as MenuItem] : []),
    { id: 'status-settings', label: t('aiworkspace.todo.statusSettings'), icon: <Settings2 size={14} />, run: () => setPopover({ kind: 'settings', anchor: anchorOf(rootRef.current) }) },
    ...(host !== 'page' ? [{ id: 'page', label: t('aiworkspace.datactl.openAsPage'), icon: <Expand size={14} />, run: () => openControlPage(store, containerId) } as MenuItem] : []),
    'separator',
    { id: 'set-default', label: t('aiworkspace.datactl.setDefault'), icon: <PanelLeftClose size={14} />, disabled: ctl.setDefault ? false : ctl.canChange ? t('aiworkspace.datactl.alreadyDefault') : t('aiworkspace.datactl.noUpdate'), run: () => ctl.setDefault?.() },
    { id: 'reset', label: t('aiworkspace.datactl.resetView'), icon: <Undo2 size={14} />, disabled: Object.keys(ctl.personal).length ? false : t('aiworkspace.datactl.alreadyDefault'), run: () => ctl.reset() },
  ]

  if (!container) return null
  if (!sourceId) return <UnboundSource containerId={containerId} />
  if (snapshot.error) return <div className="aiws-dc-empty aiws-error" role="alert">{t('aiworkspace.datactl.readFailed', { error: snapshot.error })}</div>

  const dragging = drag !== null
  const editingRect = editing ? (() => {
    const rect = rectOf(editing.base.record_id)
    if (!rect) return null
    if (view.mode !== 'list') return { x: rect.x + 34, y: rect.y + 6, w: rect.w - 42, h: Math.max(26, rect.h - 32) }
    const right = (scopeOf(editing.base).item as { title_r: number }).title_r
    return { x: rect.x + 42, y: rect.y + 4, w: Math.max(80, rect.w - 42 - right), h: rect.h - 8 }
  })() : null
  // "assign" on the unassigned row under the mouse, where its people would be
  const assignAt = hover && !phone && active && !dragging && !editing && !assignWhy && byId.get(hover)?.assignee.length === 0 ? (() => {
    const rect = rectOf(hover)
    const item = byId.get(hover)
    if (!rect || !item) return null
    return view.mode === 'list' ? { id: hover, x: rect.x + rect.w - whoRight(item, phone) - 22, y: rect.y + 8 } : { id: hover, x: rect.x + rect.w - 28, y: rect.y + rect.h - 26 }
  })() : null
  const statusCounts = new Map<string, number>()
  for (const i of items) statusCounts.set(i.status, (statusCounts.get(i.status) ?? 0) + 1)
  const openCount = shown.filter((n) => !n.row.closed && !n.context).length

  // ---- menus
  const menuItems = (ids: string[], anchor: AnchorRect): (MenuItem | 'separator')[] => {
    const first = byId.get(ids[0])
    const allClosed = ids.every((id) => byId.get(id)?.closed)
    const off: string | false = canWrite ? false : noWrite
    const one: string | false = ids.length !== 1 ? t('aiworkspace.todo.oneOnly') : false
    const inList = view.mode === 'list'
    const hasSkip = options.some((o) => o.option_id === TODO_SKIPPED)
    return [
      { id: 'detail', label: t('aiworkspace.todo.openDetail'), icon: <Pencil size={14} />, disabled: one, run: () => openDetail(ids[0]) },
      { id: 'toggle', label: allClosed ? t('aiworkspace.todo.reopen') : t('aiworkspace.todo.complete'), icon: allClosed ? <Undo2 size={14} /> : <Check size={14} />, disabled: off, run: () => toggleDone(ids, !allClosed) },
      ...(hasSkip && ids.some((id) => byId.get(id)?.status !== TODO_SKIPPED) ? [{ id: 'skip', label: t('aiworkspace.todo.skip'), icon: <StatusIcon scope={lookOf(TODO_SKIPPED)} size={14} />, disabled: off, run: () => skip(ids) } as MenuItem] : []),
      { id: 'assign', label: t('aiworkspace.people.assign'), icon: <UserPlus size={14} />, disabled: one || assignWhy, run: () => setPopover({ kind: 'assign', id: ids[0], anchor }) },
      'separator',
      { id: 'subtask', label: t('aiworkspace.todo.subtask.add'), icon: <ListPlus size={14} />, disabled: one || subtaskWhy, run: () => beginSubtask(ids[0]) },
      ...(inList && levelPlace(ids, false) ? [{ id: 'indent', label: t('aiworkspace.todo.indent'), icon: <IndentIncrease size={14} />, disabled: subtaskWhy, run: () => shiftLevel(ids, false) } as MenuItem] : []),
      ...(inList && levelPlace(ids, true) ? [{ id: 'outdent', label: t('aiworkspace.todo.outdent'), icon: <IndentDecrease size={14} />, disabled: off, run: () => shiftLevel(ids, true) } as MenuItem] : []),
      { id: 'move-under', label: t('aiworkspace.todo.moveUnder'), icon: <ListTree size={14} />, disabled: subtaskWhy, run: () => setPopover({ kind: 'move', ids, anchor }) },
      'separator',
      { id: 'top', label: t('aiworkspace.todo.moveTop'), icon: <ArrowUpToLine size={14} />, disabled: off, run: () => (inList ? moveAmongSiblings(ids, 'top') : first && moveCards(ids, { status: first.status, index: 0 })) },
      { id: 'bottom', label: t('aiworkspace.todo.moveBottom'), icon: <ArrowDownToLine size={14} />, disabled: off, run: () => (inList ? moveAmongSiblings(ids, 'bottom') : first && moveCards(ids, { status: first.status, index: 1e9 })) },
      ...options.filter((o) => (!hasSkip || o.option_id !== TODO_SKIPPED) && ids.some((id) => byId.get(id)?.status !== o.option_id)).map((o): MenuItem => ({
        id: `status-${o.option_id}`, label: t('aiworkspace.todo.moveToNamed', { status: o.label }), icon: <StatusIcon scope={lookOf(o.option_id)} size={14} />, disabled: off,
        run: () => (inList ? setStatus(ids, o.option_id) : moveCards(ids, { status: o.option_id, index: 1e9 })),
      })),
      'separator',
      { id: 'link', label: t('aiworkspace.datactl.copyLink'), icon: <Link2 size={14} />, disabled: one, run: () => copyRecordLink(store, containerId, ids[0], null, t('aiworkspace.datactl.linkCopied')) },
      ...(ui.annotate && sourceId ? [{ id: 'annotate', label: t('aiworkspace.datactl.annotate'), icon: <MessageSquarePlus size={14} />, disabled: one, run: () => ui.annotate?.(recordAnchor(sourceId, ids[0], byId.get(ids[0])?.title ?? ids[0])) } as MenuItem] : []),
      'separator',
      { id: 'delete', label: t('aiworkspace.todo.deleteLabel', { n: ids.length }), icon: <Trash2 size={14} />, danger: true, disabled: off, run: () => removeItems(ids, anchor) },
    ]
  }

  const header = (
    <div className="aiws-dc-head" data-testid={`aiws-todo-head-${containerId}`}>
      {/* on a flow page the Block's title row (UI 框架 PRD §6.2) carries the title and ⋯ */}
      {host !== 'flow' && <span className="aiws-dc-title" title={container.title ?? undefined}>{container.title || t('aiworkspace.todo.title')}</span>}
      <span className="aiws-dc-count" data-testid={`aiws-todo-count-${containerId}`}>{t('aiworkspace.todo.openCount', { n: openCount })}</span>
      <span className="aiws-dc-spacer" />
      <div className="aiws-dc-seg" role="radiogroup" aria-label={t('aiworkspace.todo.mode')}>
        {(['list', 'board'] as const).map((m) => (
          <button key={m} type="button" role="radio" aria-checked={view.mode === m} className={view.mode === m ? 'is-on' : undefined} data-testid={`aiws-todo-mode-${m}`}
            title={t(MODE_LABEL[m])} {...controlInputProps(active)} onClick={() => ctl.set({ mode: m })}>
            {m === 'list' ? <List size={14} aria-hidden="true" /> : <Columns3 size={14} aria-hidden="true" />}<span>{t(MODE_LABEL[m])}</span>
          </button>
        ))}
      </div>
      {host === 'canvas' && (
        <button type="button" className="aiws-dc-iconbtn" aria-label={t('aiworkspace.blockui.menu')} title={t('aiworkspace.blockui.menu')} {...controlInputProps(active)} data-testid={`aiws-todo-menu-${containerId}`}
          onClick={(e) => openBlockMenu(store, containerId, e.currentTarget)}><Ellipsis size={16} aria-hidden="true" /></button>
      )}
    </div>
  )

  const quickAdd = adding && adding.column === null && !adding.parent ? adding.text : ''
  const addRect = addParent ? list.rects.get(ADD_ROW) : undefined
  const detail = popover?.kind === 'detail' ? byId.get(popover.id) : undefined
  const detailSurface = detail && store.outline.ancestors(containerId).find(id => ui.byId.get(id)?.kind === 'surface')
  const deleting = popover?.kind === 'delete' ? topmostOf(allNodes, popover.ids) : []
  const deletingRows = subtreeRows(allNodes, deleting)

  return (
    <div ref={rootRef} className={`aiws-dc aiws-todo is-${view.mode}${active ? ' is-active' : ''}${dragging ? ' is-dragging' : ''}${phone ? ' is-phone' : ''}`}
      data-testid={`aiws-todo-${containerId}`} data-fit={fit || undefined} data-host={host} data-role={active ? 'editor' : undefined} tabIndex={active ? 0 : -1}
      onKeyDown={(event) => { if (event.target === rootRef.current && onKey(event)) { event.preventDefault(); event.stopPropagation() } }}
      onContextMenu={(event) => {
        const hit = projectedAt(event.target, scrollEl)
        if (!hit || !active) return
        event.preventDefault()
        openMenu(selected.has(hit.item) ? selection : [hit.item], hit.item)
      }}>
      {header}
      {view.mode === 'list' && (
        <div className="aiws-todo-add">
          <Plus size={16} aria-hidden="true" />
          <input value={quickAdd} placeholder={canAdd ? t('aiworkspace.todo.addPlaceholder') : noWrite} {...controlInputProps(active, canAdd)} data-testid={`aiws-todo-add-${containerId}`}
            onFocus={() => { if (!adding) setAdding({ column: null, text: '' }) }}
            onChange={(e) => { setAddNote(null); setAdding({ column: null, text: e.target.value }) }}
            onBlur={() => { if (!quickAdd) setAdding(null) }}
            onPaste={(e) => {
              // an indented list pasted here becomes to-dos with their subtasks
              const text = e.clipboardData.getData('text/plain')
              if (!multiline(text)) return
              e.preventDefault()
              void addOutline(text)
            }}
            onKeyDown={(e) => {
              e.stopPropagation()
              if (e.nativeEvent.isComposing) return
              if (e.key === 'Enter' && quickAdd.trim()) { void addItem(quickAdd); setAdding({ column: null, text: '' }) }
              if (e.key === 'Escape') { setAdding(null); (e.target as HTMLInputElement).blur(); rootRef.current?.focus() }
            }} />
          <CornerDownLeft size={14} className="aiws-todo-add-hint" aria-hidden="true" />
        </div>
      )}
      {view.mode === 'list' && addNote && <div className="aiws-dc-note aiws-todo-addnote" role="status" data-testid={`aiws-todo-addnote-${containerId}`}>{addNote}</div>}
      <div ref={setScrollEl} className={`aiws-dc-scroll${view.mode === 'board' ? ' is-board' : ''}`} onPointerDown={onPointerDown} onPointerMove={onHover} onPointerLeave={() => setHover(null)} data-testid={`aiws-todo-scroll-${containerId}`}>
        <div className="aiws-dc-canvas" style={view.mode === 'list' ? { height: list.height, width: list.width } : { height: boardHeight, width: board.width + (canStructure || caps.length ? 220 : 0) }}>
          {view.mode === 'board' && board.columns.map((c) => {
            const option = options.find((o) => o.option_id === c.id)
            return (
              <BoardColumn key={c.id} column={c} label={option?.label ?? c.id} look={lookOf(c.id)} color={optionColor(option?.color)} count={c.keys.filter((k) => !k.startsWith('__')).length} height={boardHeight}
                dropping={drag?.kind === 'board' && drag.target?.column === c.id} active={active}
                onToggle={() => ctl.set({ collapsed: c.collapsed ? view.collapsed.filter((x) => x !== c.id) : [...view.collapsed, c.id] })}
                adding={adding?.column === c.id ? adding.text : null} canAdd={canAdd} noWrite={noWrite}
                onAddStart={() => setAdding({ column: c.id, text: '' })} onAddText={(text) => setAdding({ column: c.id, text })}
                onAddDone={(commit) => { if (commit && adding?.text.trim()) { void addItem(adding.text, { status: c.id }); setAdding({ column: c.id, text: '' }) } else setAdding(null) }} />
            )
          })}
          {view.mode === 'board' && (
            <div className="aiws-board-newcol" style={{ left: board.width + COLUMN_GAP, width: 200 }}>
              {newColumn === null ? (
                <button type="button" className="aiws-dc-ghostbtn" {...controlInputProps(active, canStructure)} title={canStructure ? undefined : t('aiworkspace.todo.needStructure')} data-testid={`aiws-todo-addcol-${containerId}`}
                  onClick={() => setNewColumn('')}><Plus size={14} aria-hidden="true" /> {t('aiworkspace.todo.addColumn')}</button>
              ) : (
                <input autoFocus value={newColumn} placeholder={t('aiworkspace.todo.columnName')} data-testid={`aiws-todo-colname-${containerId}`}
                  onChange={(e) => setNewColumn(e.target.value)} onBlur={() => setNewColumn(null)}
                  onKeyDown={(e) => { e.stopPropagation(); if (e.key === 'Enter') { addColumn(newColumn); setNewColumn(null) } if (e.key === 'Escape') setNewColumn(null) }} />
              )}
              {!canStructure && <div className="aiws-dc-note">{t('aiworkspace.todo.needStructure')}</div>}
            </div>
          )}
          {view.mode === 'list' && sections.closed.length > 0 && (
            <button type="button" className="aiws-todo-donehead" style={{ top: list.doneY, width: contentW }} {...controlInputProps(active)} data-testid={`aiws-todo-donehead-${containerId}`}
              onClick={() => ctl.set({ hide_done: !view.hide_done })}>
              {view.hide_done ? <ChevronRight size={14} aria-hidden="true" /> : <ChevronDown size={14} aria-hidden="true" />}
              {t('aiworkspace.todo.doneSection', { n: sections.closed.length })}
            </button>
          )}
          {nodes.map((node) => (
            <ProjectedView key={node.id} node={node} className={drag && drag.all.includes(node.item) ? 'is-drag-source' : undefined} />
          ))}
          {view.mode === 'list' && references.size > 0 && [...new Set(nodes.map(node => node.item))].map(key => {
            const ref = references.get(key), rect = list.rects.get(key)
            if (!ref || !rect) return null
            return <button key={key} type="button" className="aiws-todo-relation aiws-link" {...controlInputProps(active)}
              data-testid={'aiws-todo-link-' + key} style={{ left: rect.x + 28, top: rect.y + LIST_ROW_H, maxWidth: rect.w - 32 }}
              onClick={() => followRecord(ref.field.ref_table!, ref.id)}>
              <Link2 size={14} /><RecordRefDisplay field={ref.field} value={ref.value} variant="name" />
            </button>
          })}
          {drag?.kind === 'list' && drag.drop && (() => {
            const into = drag.drop.into ? list.rects.get(drag.drop.into) : undefined
            if (into) return <div className="aiws-todo-into" style={{ left: into.x, top: into.y, width: into.w, height: into.h }} data-testid="aiws-todo-into" />
            const x = gutter + drag.drop.depth * LIST_INDENT
            return <div className="aiws-dc-insert" style={{ top: drag.drop.lineY - 1, left: x, width: Math.max(40, contentW - x) }} data-depth={drag.drop.depth} data-testid="aiws-todo-insert" />
          })()}
          {drag?.kind === 'board' && drag.target && board.rects.get('__slot') && (() => {
            const r = board.rects.get('__slot')!
            return <div className="aiws-dc-slot" style={{ left: r.x, top: r.y, width: r.w, height: r.h }} data-testid="aiws-todo-slot" />
          })()}
          {drag && (() => {
            const first = byId.get(drag.ids[0])
            const from = rectOf(drag.ids[0])
            if (!first) return null
            const w = view.mode === 'list' ? from?.w ?? contentW : columnW - 16
            const parentTitle = view.mode === 'board' ? nodeOf.get(first.record_id)?.parent?.title : null
            const h = view.mode === 'list' ? LIST_ROW_H : cardHeight(first, w, parentTitle)
            const ghost = instantiate(`${containerId}-ghost`, view.mode === 'list' ? LIST_TEMPLATE : CARD_TEMPLATE,
              { key: first.record_id, scope: scopeOf(first, { selected: true, statusLabel: '', card: view.mode === 'board', parentTitle }) },
              { x: drag.pointer.x - drag.offset.x, y: drag.pointer.y - drag.offset.y, w, h })
            return (
              <div className="aiws-dc-ghost" aria-hidden="true">
                {ghost.map((n) => <ProjectedView key={n.id} node={n} />)}
                {drag.all.length > 1 && <span className="aiws-dc-ghost-count" style={{ left: drag.pointer.x - drag.offset.x + w - 12, top: drag.pointer.y - drag.offset.y - 10 }}>{drag.all.length}</span>}
              </div>
            )
          })()}
          {assignAt && (
            <button type="button" className="aiws-todo-assign" style={{ left: assignAt.x, top: assignAt.y }} data-assign={assignAt.id} data-testid={`aiws-todo-assign-${assignAt.id}`}
              aria-label={t('aiworkspace.people.assign')} title={t('aiworkspace.people.assign')} {...controlInputProps(active)}
              onClick={(e) => setPopover({ kind: 'assign', id: assignAt.id, anchor: anchorOf(e.currentTarget) })}><UserPlus size={12} aria-hidden="true" /></button>
          )}
          {editing && editingRect && (
            <input className="aiws-dc-inline-edit" style={{ left: editingRect.x, top: editingRect.y, width: editingRect.w, height: Math.min(editingRect.h, 30) }} autoFocus value={editing.text}
              aria-label={t('aiworkspace.todo.renameOne')} data-testid={`aiws-todo-edit-${containerId}`}
              onChange={(e) => setEditing({ ...editing, text: e.target.value })}
              onBlur={finishRename}
              onKeyDown={(e) => {
                e.stopPropagation()
                if (e.nativeEvent.isComposing) return
                if (e.key === 'Enter' || e.key === 'Escape') {
                  e.preventDefault()
                  cancelRename.current = e.key === 'Escape'
                  rootRef.current?.focus()
                }
              }} />
          )}
          {adding && addParent && addRect && (
            <input className="aiws-dc-inline-edit aiws-todo-subadd" style={{ left: addRect.x + 8, top: addRect.y + 4, width: addRect.w - 16, height: 30 }} autoFocus value={adding.text}
              placeholder={t('aiworkspace.todo.subtask.placeholder')} aria-label={t('aiworkspace.todo.subtask.add')} data-testid={`aiws-todo-subadd-${containerId}`}
              onChange={(e) => setAdding({ column: null, parent: addParent, text: e.target.value })}
              onPaste={(e) => {
                const text = e.clipboardData.getData('text/plain')
                if (!multiline(text)) return
                e.preventDefault()
                void addOutline(text, { parent: addParent })
              }}
              onBlur={() => {
                // leaving the row adds what was typed; Escape drops it
                const text = cancelAdd.current ? '' : adding.text.trim()
                cancelAdd.current = false
                setAdding(null)
                if (text) void addItem(text, { parent: addParent })
              }}
              onKeyDown={(e) => {
                e.stopPropagation()
                if (e.nativeEvent.isComposing) return
                if (e.key === 'Enter' && adding.text.trim()) {
                  e.preventDefault()
                  void addItem(adding.text, { parent: addParent })
                  setAdding({ column: null, parent: addParent, text: '' })
                } else if (e.key === 'Enter' || e.key === 'Escape') {
                  e.preventDefault()
                  cancelAdd.current = true
                  rootRef.current?.focus()
                }
              }} />
          )}
          {(snapshot.loading || projection.loading) && shown.length === 0 && <div className="aiws-dc-empty">{t('aiworkspace.blocks.loading')}</div>}
          {!snapshot.loading && !projection.loading && shown.length === 0 && view.mode === 'list' && <div className="aiws-dc-empty is-hint">{projection.error || t('aiworkspace.todo.empty')}</div>}
        </div>
      </div>
      {selection.length > 1 && (
        <div className="aiws-dc-bulk" role="toolbar" aria-label={t('aiworkspace.todo.bulk', { n: selection.length })} data-testid={`aiws-todo-bulk-${containerId}`}>
          <span>{t('aiworkspace.todo.bulk', { n: selection.length })}</span>
          <button type="button" disabled={!canWrite} title={canWrite ? undefined : noWrite} onClick={() => toggleDone(selection, true)}><Check size={14} aria-hidden="true" /> {t('aiworkspace.todo.complete')}</button>
          <button type="button" disabled={!canWrite} title={canWrite ? undefined : noWrite} onClick={(e) => setPopover({ kind: 'menu', ids: selection, anchor: anchorOf(e.currentTarget) })}><FolderInput size={14} aria-hidden="true" /> {t('aiworkspace.todo.moveTo')}</button>
          <button type="button" disabled={!canWrite} title={canWrite ? undefined : noWrite} onClick={(e) => removeItems(selection, anchorOf(e.currentTarget))}><Trash2 size={14} aria-hidden="true" /> {t('aiworkspace.common.delete')}</button>
          <button type="button" onClick={() => setSelection([])}>{t('aiworkspace.common.cancel')}</button>
        </div>
      )}
      {popover?.kind === 'detail' && detail && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.todo.detail')} testId={`aiws-todo-detail-${containerId}`}>
          {detailSurface && <ContextAction kind="record" surface={detailSurface} source={sourceId} record={detail.record_id} />}
          <TodoDetail key={detail.record_id} sourceId={sourceId} item={detail} options={options} lookOf={lookOf} base={base} nodes={allNodes} people={people} canWrite={canWrite} noWrite={noWrite}
            relations={relations} onFollow={followRecord} fixed={Object.keys(defaults)} subtaskWhy={subtaskWhy} assignWhy={assignWhy} focusSubtask={popover.subtask}
            onOpen={(id) => setPopover({ kind: 'detail', id, anchor: popover.anchor })}
            onToggle={(id) => toggleDone([id])}
            onAddSubtask={(title) => void addItem(title, { parent: detail.record_id })}
            onPasteSubtasks={(text) => void addOutline(text, { parent: detail.record_id })}
            onMoveSubtask={(id, down) => moveAmongSiblings([id], down ? 'down' : 'up')}
            onAssign={(who) => assign(detail.record_id, who)}
            onDelete={() => { setPopover(null); removeItems([popover.id], popover.anchor) }} />
        </ControlPanel>
      )}
      {popover?.kind === 'menu' && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.todo.itemMenu')} width={240} side="below" testId={`aiws-todo-itemmenu-${containerId}`}>
          <ControlMenu items={menuItems(popover.ids, popover.anchor)} onClose={() => setPopover(null)} label={t('aiworkspace.todo.itemMenu')} />
        </ControlPanel>
      )}
      {popover?.kind === 'status' && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.todo.pickStatus')} width={220} side="below" testId={`aiws-todo-statuspick-${containerId}`}>
          <div className="aiws-ctl-menu" role="menu" aria-label={t('aiworkspace.todo.pickStatus')}>
            {options.map((o) => {
              const on = popover.ids.every((id) => byId.get(id)?.status === o.option_id)
              return (
                <button key={o.option_id} type="button" role="menuitemradio" aria-checked={on} className="aiws-ctl-menu-item aiws-todo-status-option" data-testid={`aiws-todo-status-${o.option_id}`}
                  onClick={() => { setPopover(null); setStatus(popover.ids, o.option_id) }}>
                  <span className="aiws-ctl-menu-icon" aria-hidden="true"><StatusIcon scope={lookOf(o.option_id)} size={16} /></span>
                  <span className="aiws-ctl-menu-label" style={{ color: optionColor(o.color) }}>{o.label}</span>
                  {on && <Check size={14} aria-hidden="true" />}
                </button>
              )
            })}
          </div>
        </ControlPanel>
      )}
      {popover?.kind === 'assign' && byId.get(popover.id) && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.todo.field.assignee')} width={260} side="below" testId={`aiws-todo-assignpanel-${containerId}`}>
          <PeoplePicker value={byId.get(popover.id)!.assignee} multiple people={people} onChange={(who) => assign(popover.id, who)} />
        </ControlPanel>
      )}
      {popover?.kind === 'move' && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.todo.moveUnder')} width={300} side="below" testId={`aiws-todo-movepanel-${containerId}`}>
          <RecordPicker tableId={sourceId} value={popover.ids.length === 1 ? nodeOf.get(popover.ids[0])?.parent?.record_id ?? null : undefined} noneLabel={t('aiworkspace.todo.topLevel')} moving={popover.ids}
            onPick={(parent) => { setPopover(null); moveInTree(popover.ids, { parent }) }} />
        </ControlPanel>
      )}
      {popover?.kind === 'delete' && deleting.length > 0 && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.todo.deleteConfirm')} width={300} side="below" testId={`aiws-todo-confirm-${containerId}`}>
          <div className="aiws-todo-confirm">
            <p>{deleting.length === 1 ? t('aiworkspace.todo.deleteWithSubtasks', { title: deleting[0].row.title || t('aiworkspace.todo.untitled'), count: deletingRows.length - 1 }) : t('aiworkspace.todo.deleteManyWithSubtasks', { count: deletingRows.length })}</p>
            <div className="aiws-todo-confirm-actions">
              <button type="button" className="is-danger" data-testid="aiws-todo-delete-all" onClick={() => { setPopover(null); deleteTrees(deleting.map((n) => n.row.record_id)) }}>{t('aiworkspace.todo.deleteAll', { count: deletingRows.length })}</button>
              {deleting.length === 1 && (
                <button type="button" data-testid="aiws-todo-delete-only" onClick={() => { setPopover(null); deleteOnly(deleting[0].row.record_id) }}>
                  <span>{t('aiworkspace.todo.deleteOnlyThis')}</span><small>{t('aiworkspace.todo.deleteOnlyThisHint')}</small>
                </button>
              )}
              <button type="button" onClick={() => setPopover(null)}>{t('aiworkspace.common.cancel')}</button>
            </div>
          </div>
        </ControlPanel>
      )}
      {popover?.kind === 'settings' && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.todo.statusSettings')} width={340} testId={`aiws-todo-statuspanel-${containerId}`}>
          <StatusSettings containerId={containerId} sourceId={sourceId} field={statusField} options={options} style={statusStyle} images={images} counts={statusCounts} canStructure={canStructure} canStyle={ctl.canChange && !readOnlyNow} />
        </ControlPanel>
      )}
      <PublishActions containerId={containerId} items={viewItems} />
    </div>
  )
}

function BoardColumn({ column, label, look, color, count, height, dropping, active, onToggle, adding, canAdd, noWrite, onAddStart, onAddText, onAddDone }: {
  column: LaidColumn; label: string; look: StatusScope; color: string | undefined; count: number; height: number; dropping: boolean; active: boolean; onToggle: () => void
  adding: string | null; canAdd: boolean; noWrite: string; onAddStart: () => void; onAddText: (text: string) => void; onAddDone: (commit: boolean) => void
}) {
  const { t } = useAiwsText()
  const r = column.rect
  const addTop = column.body.y + column.contentHeight + (count ? CARD_GAP : 0)
  return (
    <>
      <div className={`aiws-board-col${column.collapsed ? ' is-collapsed' : ''}${dropping ? ' is-dropping' : ''}`} style={{ left: r.x, top: r.y, width: r.w, height }} data-testid={`aiws-board-col-${column.id}`} />
      <button type="button" className={`aiws-board-colhead${column.collapsed ? ' is-collapsed' : ''}`} style={{ left: r.x, top: r.y, width: r.w, height: column.collapsed ? height : COLUMN_HEADER }} {...controlInputProps(active)}
        title={column.collapsed ? t('aiworkspace.todo.expandColumn', { name: label }) : t('aiworkspace.todo.foldColumn', { name: label })} data-testid={`aiws-board-colhead-${column.id}`} onClick={onToggle}>
        {column.collapsed ? <ChevronRight size={14} aria-hidden="true" /> : <ChevronDown size={14} aria-hidden="true" />}
        <StatusIcon scope={look} size={15} />
        <span className="aiws-board-colname" style={{ color }}>{label}</span>
        <span className="aiws-board-colcount">{count}</span>
      </button>
      {!column.collapsed && (adding === null ? (
        <button type="button" className="aiws-dc-ghostbtn aiws-board-add" style={{ left: column.body.x, top: addTop, width: column.body.w }} {...controlInputProps(active, canAdd)} title={canAdd ? undefined : noWrite}
          data-testid={`aiws-board-add-${column.id}`} onClick={onAddStart}><Plus size={14} aria-hidden="true" /> {t('aiworkspace.todo.addCard')}</button>
      ) : (
        <input className="aiws-board-addinput" style={{ left: column.body.x, top: addTop, width: column.body.w }} autoFocus value={adding} placeholder={t('aiworkspace.todo.addPlaceholder')}
          data-testid={`aiws-board-addinput-${column.id}`}
          onChange={(e) => onAddText(e.target.value)} onBlur={() => onAddDone(false)}
          onKeyDown={(e) => { e.stopPropagation(); if (e.nativeEvent.isComposing) return; if (e.key === 'Enter') onAddDone(true); if (e.key === 'Escape') onAddDone(false) }} />
      ))}
    </>
  )
}
