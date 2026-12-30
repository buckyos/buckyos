import { RecordNotes } from '../notes/Targets'
import { useMemo, useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type RefObject } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { GripHorizontal, GripVertical, Menu, Plus } from 'lucide-react'
import type { CapturedAnchor } from '../../anchors/registry'
import type { FieldDef, QueryRow } from '../../api/types'
import { useStore, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useCoarse } from '../datamode/hooks'
import type { PagerSnapshot, TablePager } from '../tablePager'
import type { RelBase } from '../reldates'
import { FIELD_TYPE_LABEL, SORTABLE, emptyInput, formatValue } from '../values'
import { MAX_ROW_HEIGHT, MIN_ROW_HEIGHT, ROW_HEIGHT } from './appearance'
import { fieldIcon } from './fieldIcons'
import { GridFieldName } from './GridFieldName'
import { trackGridDrag } from './gridDrag'
import { MAX_WIDTH, MIN_WIDTH, WIDTHS, cellAnchor, isCopyKey, writeCell, type Column } from './model'
import { visibleDurations } from './footprints'
import { TableCell } from './TableCell'
import { anchorOf, ConfirmPop, TableMenu, type AnchorRect, type MenuItem } from './TablePop'
import { TREE_INDENT, dropDepths, type TreeDrop } from './tree'
import { TreeEdge, useTreeShift } from './treeShift'

const PHONE_ROW_HEIGHT = 44
const TRACK_MENU_GAP = 8
type Axis = 'row' | 'column'
type Side = 'before' | 'after'
type Track = { axis: Axis; id: string }
/** Rows or columns picked by their grips: `id` carries the menu and the size dot, `from` anchors a Shift range. */
type Picked = Track & { ids: string[]; from: string }
type Extend = 'range' | 'toggle' | undefined
function extendOf(event: { shiftKey: boolean; ctrlKey: boolean; metaKey: boolean; pointerType?: string }, tapToToggle = false): Extend {
  if (event.shiftKey) return 'range'
  if (event.ctrlKey || event.metaKey || (tapToToggle && event.pointerType === 'touch')) return 'toggle'
}
/** The row or column whose grip `target` is in, if it is a grip of that kind. */
function gripTrack(target: EventTarget | null, axis: Axis) {
  const grip = target instanceof Element ? target.closest('.aiws-track-grip') : null
  if (!grip) return null
  return (axis === 'column' ? grip.closest<HTMLElement>('[data-col-track]')?.dataset.colTrack
    : grip.closest('.aiws-row-tools') ? grip.closest<HTMLElement>('[data-record-id]')?.dataset.recordId : undefined) ?? null
}
const isDeleteKey = (event: ReactKeyboardEvent) => (event.key === 'Delete' || event.key === 'Backspace') && !event.altKey && !event.ctrlKey && !event.metaKey

export interface CellRef { recordId: string; fieldId: string }

/** The rows are a tree (树形表格 TODO H4, H5): what is folded, and the edits this person may make (absent: not here). */
export interface GridTree {
  folded: (row: QueryRow) => boolean
  onFold: (row: QueryRow) => void
  onAddChild?: (recordId: string) => void
  onIndent?: (recordIds: string[]) => void
  onOutdent?: (recordIds: string[]) => void
  onMoveTo?: (recordIds: string[], anchor: AnchorRect) => void
  onDrop?: (recordIds: string[], drop: TreeDrop) => void
}

// Keep the button in the row's tab order, but paint it outside the grid's scroll clip.
function positionRowMenu(button: HTMLButtonElement | null) {
  const rail = button?.parentElement
  const grip = rail?.querySelector<HTMLButtonElement>('.aiws-track-grip')
  if (!button || !rail || !grip) return
  button.showPopover()
  let frame = 0
  let lastTransform = ''
  const update = () => {
    const handle = grip.getBoundingClientRect()
    const centerX = handle.left + handle.width / 2
    const centerY = handle.top + handle.height / 2
    const halfWidth = grip.offsetWidth / 2
    const hit = document.elementFromPoint(centerX, centerY)
    const visible = halfWidth > 0 && (grip.contains(hit) || button.contains(hit))
    if (visible) {
      // The zero-width rail runs through the grip's left edge. The vector to the
      // grip's center captures both canvas zoom and rotation in viewport coordinates.
      const bounds = rail.getBoundingClientRect()
      const x = bounds.left + bounds.width / 2
      const y = bounds.top + bounds.height / 2
      const a = (centerX - x) / halfWidth
      const b = (centerY - y) / halfWidth
      const transform = `matrix(${a},${b},${-b},${a},${x},${y}) translate(calc(-100% - ${rail.style.left} - var(--track-menu-gap)), -50%)`
      if (transform !== lastTransform) {
        button.style.transform = transform
        lastTransform = transform
      }
    }
    button.style.visibility = visible ? '' : 'hidden'
    frame = requestAnimationFrame(update)
  }
  update()
  return () => {
    cancelAnimationFrame(frame)
    button.hidePopover()
  }
}

export interface TableGridProps {
  footprint?: boolean
  highlight?: string
  /** The row a button on the page would act on. */
  picked?: string
  tableId: string
  sourceId: string
  fields: FieldDef[]
  columns: Column[]
  rows: PagerSnapshot
  pager: TablePager
  scrollRef: RefObject<HTMLDivElement | null>
  viewportRef?: RefObject<{ left: number; top: number }>
  /** A bounded box (px), or null: fill the editor's height. */
  maxHeight: number | null
  compact: boolean
  phone: boolean
  editable: boolean
  allowCell?: (row: QueryRow, fieldId: string) => boolean
  resultTable: boolean
  titleField: FieldDef | undefined
  annotations: AnnotationMark[]
  onAnnotate?: (anchor: CapturedAnchor) => void
  onActivateAnnotation?: (entityId: string | null) => void
  showHandles: boolean
  selection: ReadonlySet<string> | null
  onToggle: (recordId: string, on: boolean) => void
  onToggleAll: (on: boolean) => void
  onOpen: (recordId: string) => void
  rowActions?: (id: string) => MenuItem[]
  annotatedRecords: ReadonlySet<string>
  phoneCell: CellRef | null
  onPhoneCell: (cell: CellRef | null) => void
  onPhoneEdit: (cell: CellRef) => void
  columnsEditable: boolean
  onResize: (fieldId: string, width: number) => void
  onMove: (fieldId: string, to: number) => void
  showHeader?: boolean
  rowHeights?: Record<string, number>
  sorted?: boolean
  limited?: boolean
  canRenameField?: boolean
  activateCells?: boolean
  allowNearRow?: boolean
  onInsertRow?: (anchorId?: string, side?: Side) => void | Promise<void>
  onInsertColumn?: (anchorId?: string, side?: Side) => void | Promise<void>
  onResizeRow?: (recordId: string, height: number) => void
  onMoveRow?: (recordId: string, anchorId: string, side: Side) => void
  onExitGrid?: () => void
  /** The table's title field cannot be deleted. */
  titleFieldId?: string
  onDeleteRows?: (recordIds: string[]) => unknown
  onDeleteColumns?: (fieldIds: string[]) => unknown
  onHideColumns?: (fieldIds: string[]) => void
  onSortColumn?: (fieldId: string, direction: 'asc' | 'desc') => void
  /** Copy as a table: the given records (all of the view when null) and the given fields (all shown when absent). */
  onCopy?: (recordIds: string[] | null, fieldIds?: string[]) => void
  /** Copy one cell: its value alone, without the header. */
  onCopyCell?: (recordId: string, fieldId: string) => void
  focusRequest?: { recordId: string; fieldId?: string; action: 'edit' | 'focus' | 'rename'; seq: number } | null
  /** The table's base date as this reader has it; null when it declares none (待办与日历 TODO R4). */
  base?: RelBase | null
  tree?: GridTree | null
  /** The host asks before records are deleted (a tree table says what goes along); `done` when it goes ahead. */
  onAskDeleteRows?: (recordIds: string[], anchor: AnchorRect, done: () => void) => void
}

export function TableGrid(props: TableGridProps) {
  const { t } = useAiwsText()
  const store = useStore()
  const { tableId, columns, rows, pager, scrollRef, viewportRef, phone, showHandles, selection, rowHeights, focusRequest } = props
  const helpId = useId()
  const menuId = useId()
  const trackControls = useRef<HTMLDivElement>(null)
  const coarsePointer = useCoarse()
  const [touch, setTouch] = useState(coarsePointer)
  const [hoveredField, setHoveredField] = useState<string | null>(null)
  const [picked, setPicked] = useState<Picked | null>(null)
  const track: Track | null = picked && { axis: picked.axis, id: picked.id }
  const isPicked = (axis: Axis, id: string) => picked?.axis === axis && picked.ids.includes(id)
  const [menu, setMenu] = useState<{ track: Track; cell?: CellRef; anchor: AnchorRect; back: HTMLElement | null } | null>(null)
  const [confirm, setConfirm] = useState<{ axis: Axis; ids: string[]; anchor: AnchorRect; back: HTMLElement | null } | null>(null)
  const [preview, setPreview] = useState<(Track & { size: number }) | null>(null)
  const [drop, setDrop] = useState<(Track & { side: Side | 'child'; depth?: number }) | null>(null)
  const tree = props.tree ?? null
  const [destination, setDestination] = useState<{ row: number; col: number } | null>(null)
  const handled = useRef<number | null>(null)
  const inserting = useRef(false)
  const suppressGripClick = useRef(false)
  const moveRow = useRef(props.onMoveRow)
  useLayoutEffect(() => { moveRow.current = props.onMoveRow }, [props.onMoveRow])
  const exitRef = useRef<HTMLSpanElement>(null)
  /** The focus moves to the grip being picked: that blur is not a dismissal. */
  const selecting = useRef(false)
  // Reserve room for touch targets even when a mouse moves over a touchscreen first.
  const touchControls = coarsePointer || navigator.maxTouchPoints > 0 || touch
  const durations = useMemo(() => props.footprint && rows.done ? visibleDurations(rows.rows) : null, [props.footprint, rows.done, rows.rows])
  const defaultHeight = props.footprint ? 64 : touchControls && (showHandles || selection) ? PHONE_ROW_HEIGHT : ROW_HEIGHT
  const controlSize = touchControls ? 44 : 24
  const gripInset = showHandles ? controlSize / 2 : 0
  const checkWidth = selection ? controlSize : 0
  const fieldStart = checkWidth + gripInset
  // In selection mode the checkbox column provides the space to the left of the fields.
  const headWidth = selection ? fieldStart : 0
  const gridInset = selection ? 0 : gripInset
  const rowToolsWidth = controlSize * (props.onResizeRow ? 3 : 2)
  const showColumnHandles = showHandles || Boolean(props.onCopy)
  const tapToToggleColumns = !props.columnsEditable && !props.onDeleteColumns
  const columnMenu = Boolean(props.onCopy || props.onInsertColumn || props.onDeleteColumns)
  const columnToolsHeight = columnMenu ? controlSize * 1.5 + TRACK_MENU_GAP + 2 : (touchControls ? 60 : 28)
  const railHeight = showColumnHandles ? columnToolsHeight : controlSize
  const headerHeight = (showColumnHandles || selection ? railHeight : 0) + (props.showHeader !== false ? 33 : 0)
  const widthOf = (c: Column, i: number) => {
    const width = preview?.axis === 'column' && preview.id === c.field.field_id ? preview.size : c.width
    if (i !== 0 || !showHandles) return width
    const firstWidth = phone ? Math.min(width, WIDTHS.narrow) : width
    return Math.max(firstWidth, MIN_WIDTH + (touchControls ? controlSize : 0), columns.length === 1 ? rowToolsWidth : 0)
  }
  const fieldsWidth = columns.reduce((sum, c, i) => sum + widthOf(c, i), 0)
  const totalWidth = headWidth + (showHandles && !columns.length ? rowToolsWidth : fieldsWidth)
  const frameStyle = {
    maxWidth: gridInset + totalWidth + (props.onInsertColumn ? 20 : 0),
    '--grid-inset': `${gridInset}px`, '--row-grip-inset': `${gripInset}px`,
    '--row-control-size': `${controlSize}px`, '--track-menu-gap': `${TRACK_MENU_GAP}px`, '--aiws-tree-origin': `${fieldStart}px`,
  }
  const rowPreview = preview?.axis === 'row' ? preview : null
  const geometry = useMemo(() => ({
    getItemKey: (i: number) => rows.rows[i]?.record_id ?? i,
    estimateSize: (i: number) => {
      const id = rows.rows[i]?.record_id
      if (!id) return defaultHeight
      const px = rowPreview?.id === id ? rowPreview.size : rowHeights?.[id]
      return px && Number.isFinite(px) ? Math.max(MIN_ROW_HEIGHT, Math.min(MAX_ROW_HEIGHT, px)) : defaultHeight
    },
  }), [rows.rows, defaultHeight, rowHeights, rowPreview])
  // eslint-disable-next-line react-hooks/incompatible-library -- the virtualizer owns viewport measurements
  const virtualizer = useVirtualizer({ count: rows.total, getScrollElement: () => scrollRef.current, ...geometry,
    initialOffset: () => viewportRef?.current.top ?? 0, overscan: 8, scrollMargin: headerHeight, scrollPaddingStart: headerHeight })
  useLayoutEffect(() => {
    const root = scrollRef.current
    if (!root || !viewportRef) return
    root.scrollTo(viewportRef.current)
    root.style.setProperty('--aiws-grid-scroll-y', `${root.scrollTop}px`)
    return () => { viewportRef.current = { left: root.scrollLeft, top: root.scrollTop } }
  }, [scrollRef, viewportRef])
  const items = virtualizer.getVirtualItems()
  const highlighted = props.highlight ? rows.rows.findIndex(row => row?.record_id === props.highlight) : -1
  const revealed = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (props.highlight && highlighted < 0) return
    if (revealed.current !== props.highlight && highlighted >= 0) virtualizer.scrollToIndex(highlighted, { align: 'auto' })
    revealed.current = props.highlight
  }, [highlighted, props.highlight, virtualizer])
  const lastIndex = items.at(-1)?.index ?? 0
  useEffect(() => { pager.ensure(lastIndex) }, [pager, lastIndex])
  const loaded = rows.rows
  // a phone's tree moves left for the deepest row on screen
  const inView = virtualizer.range
  let deepest = 0
  if (tree && phone && inView) for (let i = inView.startIndex; i <= inView.endIndex; i++) deepest = Math.max(deepest, loaded[i]?.tree?.depth ?? 0)
  const treeShift = useTreeShift(Boolean(tree && phone), deepest, columns[0] ? widthOf(columns[0], 0) : 0)
  const allSelected = Boolean(selection && loaded.length && loaded.every((row) => selection.has(row.record_id)))
  const selectedColumn = picked?.axis === 'column' ? picked.id : null

  useEffect(() => {
    if (!picked) return
    const idAttribute = picked.axis === 'column' ? 'data-field-id' : 'data-record-id'
    const owns = (target: EventTarget | null) => {
      if (!(target instanceof Element)) return false
      if (trackControls.current?.contains(target)) return true
      // The track menu and the delete confirmation are portaled, including the close button and the phone sheet's backdrop.
      const dialog = document.getElementById(menuId)?.closest('[role="dialog"]')
      if (dialog?.contains(target) || dialog?.closest('.aiws-sheet-layer') === target) return true
      if (!scrollRef.current?.contains(target)) return false
      if (picked.ids.includes(gripTrack(target, picked.axis) ?? '')) return true
      return target.closest(`.aiws-grid-resize.is-${picked.axis}`)?.closest(`[${idAttribute}]`)?.getAttribute(idAttribute) === picked.id
    }
    // a right click inside the picked rows or columns keeps them for its menu
    const inside = (target: EventTarget | null) => target instanceof Element && Boolean(scrollRef.current?.contains(target))
      && picked.ids.includes(target.closest('[role="gridcell"], [role="columnheader"]')?.getAttribute(idAttribute) ?? '')
    const keeps = (target: EventTarget | null) => owns(target) || inside(target)
    const dismiss = () => { setPicked(null); setMenu(null) }
    // Shift or Ctrl on another grip of the same kind extends the selection rather than leaving it
    const extending = (event: PointerEvent) => extendOf(event, picked.axis === 'column' && tapToToggleColumns) && gripTrack(event.target, picked.axis) !== null
    const workspace = scrollRef.current?.closest('.aiws-root')
    const elsewhere = (target: EventTarget | null) => workspace && target instanceof Node && !workspace.contains(target)
    const onPress = (event: PointerEvent) => {
      if (elsewhere(event.target)) return
      if (event.isPrimary && !owns(event.target) && !extending(event) && !(event.button === 2 && inside(event.target))) dismiss()
    }
    const onBlur = (event: FocusEvent) => {
      if (elsewhere(event.relatedTarget) || selecting.current || !keeps(event.target) || keeps(event.relatedTarget)) return
      // a grip unmounted while its row reloads loses the focus to nothing: that is not leaving the selection
      const target = event.target as Element
      if (event.relatedTarget) dismiss()
      else queueMicrotask(() => { if (target.isConnected) dismiss() })
    }
    document.addEventListener('pointerdown', onPress, true)
    document.addEventListener('focusout', onBlur, true)
    window.addEventListener('blur', dismiss)
    return () => {
      document.removeEventListener('pointerdown', onPress, true)
      document.removeEventListener('focusout', onBlur, true)
      window.removeEventListener('blur', dismiss)
    }
  }, [picked, menuId, scrollRef, tapToToggleColumns])

  useLayoutEffect(() => {
    const request = focusRequest && handled.current !== focusRequest.seq ? focusRequest : null
    if (!request && !destination) return
    const root = scrollRef.current
    if (!root) return
    if (request?.action === 'rename') {
      const button = root.querySelector<HTMLElement>(`[data-field-name="${CSS.escape(request.fieldId ?? '')}"]`)
      if (button) { handled.current = request.seq; button.click() }
      return
    }
    const row = request ? loaded.findIndex((r) => r.record_id === request.recordId) : destination!.row
    if (row < 0 || row >= rows.total) return
    if (!loaded[row]) { pager.ensure(row); return }
    const col = request?.fieldId ? columns.findIndex((c) => c.field.field_id === request.fieldId) : destination?.col
    const targetRow = root.querySelector<HTMLElement>(`[data-row-index="${row}"]`)
    if (!targetRow) {
      if (items.length) virtualizer.scrollToIndex(row, { align: 'auto' })
      return
    }
    const button = col === undefined
      ? targetRow.querySelector<HTMLElement>('[data-editable="true"] [data-col], [data-editable="true"] [data-ref-edit]') ?? targetRow.querySelector<HTMLElement>('[data-col]')
      : targetRow.querySelector<HTMLElement>(`[data-col="${col}"]`)
    if (!button || (request?.action === 'edit' && !props.editable)) return
    if (request) handled.current = request.seq
    if (destination) setDestination(null)
    button.focus({ preventScroll: true })
    if (request?.action !== 'edit') {
      virtualizer.scrollToIndex(row, { align: 'auto' })
      const rect = button.getBoundingClientRect(), bounds = root.getBoundingClientRect()
      const scale = bounds.width / (root.offsetWidth || 1) || 1
      if (rect.right > bounds.right) root.scrollLeft += (rect.right - bounds.right) / scale
      else if (rect.left < bounds.left + fieldStart * scale) root.scrollLeft -= (bounds.left + fieldStart * scale - rect.left) / scale
    }
    if (request?.action === 'edit') button.click()
  }, [destination, focusRequest, loaded, rows.total, columns, items, pager, scrollRef, virtualizer, props.editable, fieldStart])

  const navigate = (row: number, col: number) => {
    if (row >= 0 && row < rows.total && col >= 0 && col < columns.length) setDestination({ row, col })
  }
  const tab = (row: number, col: number, back: boolean) => {
    const next = row * columns.length + col + (back ? -1 : 1)
    if (next < 0) return
    if (next < rows.total * columns.length) { navigate(Math.floor(next / columns.length), next % columns.length); return }
    if (props.limited) { store.notify('info', t('aiworkspace.table.grid.limit')); return }
    if (!rows.done) { pager.ensure(row + 1); return }
    if (!props.onInsertRow) { store.notify('info', t('aiworkspace.table.readOnly.noAppend')); return }
    if (inserting.current) return
    inserting.current = true
    Promise.resolve(props.onInsertRow()).finally(() => { inserting.current = false })
  }

  const select = (target: Track, handle: HTMLElement | null, extend?: Extend) => {
    selecting.current = true
    handle?.focus({ preventScroll: true })
    selecting.current = false
    setPicked((current) => {
      const single = { ...target, ids: [target.id], from: target.id }
      if (!extend || current?.axis !== target.axis) return single
      if (extend === 'toggle') {
        const ids = current.ids.includes(target.id) ? current.ids.filter((id) => id !== target.id) : [...current.ids, target.id]
        return ids.length ? { ...target, id: ids.includes(target.id) ? target.id : ids[ids.length - 1], ids, from: target.id } : null
      }
      const order = target.axis === 'column' ? columns.map((c) => c.field.field_id) : loaded.flatMap((r) => (r ? [r.record_id] : []))
      const from = order.indexOf(current.from), to = order.indexOf(target.id)
      if (from < 0 || to < 0) return single
      return { ...target, ids: order.slice(Math.min(from, to), Math.max(from, to) + 1), from: current.from }
    })
  }
  const resize = (event: ReactPointerEvent<HTMLElement>, target: Track, size: number) => {
    const root = scrollRef.current
    if (!root) return
    const column = target.axis === 'column'
    const rect = root.getBoundingClientRect()
    const scale = (column ? rect.width / root.offsetWidth : rect.height / root.offsetHeight) || 1
    const start = column ? event.clientX : event.clientY
    let value = size
    trackGridDrag(event, (next) => {
      const delta = ((column ? next.clientX : next.clientY) - start) / scale
      value = Math.round(Math.min(column ? MAX_WIDTH : MAX_ROW_HEIGHT, Math.max(column ? MIN_WIDTH : MIN_ROW_HEIGHT, size + delta)))
      setPreview({ ...target, size: value })
    }, (cancelled) => {
      setPreview(null)
      if (cancelled || value === size) return
      if (column) props.onResize(target.id, value)
      else props.onResizeRow?.(target.id, value)
    })
  }
  const move = (event: ReactPointerEvent<HTMLElement>, target: Track) => {
    const root = scrollRef.current
    if (!root) return
    const handle = event.currentTarget
    const column = target.axis === 'column'
    const extend = extendOf(event, column && tapToToggleColumns)
    const start = column ? event.clientX : event.clientY
    const treeDrop = !column && tree?.onDrop ? tree.onDrop : null
    const movable = column ? props.columnsEditable : treeDrop ? true : props.onMoveRow && !props.sorted
    let moved = false
    let position = start
    let across = event.clientX
    let frame = 0
    let result: { id: string; side: Side } | undefined
    let landing: TreeDrop | undefined
    const update = () => {
      const box = root.getBoundingClientRect()
      const scale = column ? box.width / root.offsetWidth : box.height / root.offsetHeight
      const near = column ? box.left : box.top + headerHeight * scale
      const far = column ? box.right : box.bottom
      const step = position < near + 16 ? -12 : position > far - 16 ? 12 : 0
      const previous = column ? root.scrollLeft : root.scrollTop
      if (column) root.scrollLeft += step
      else root.scrollTop += step
      const scrolled = previous !== (column ? root.scrollLeft : root.scrollTop)
      const targets = [...root.querySelectorAll<HTMLElement>(column ? '[data-col-track]' : '[data-row-index][data-record-id]')]
      const found = targets.find((el) => { const r = el.getBoundingClientRect(); return position < (column ? r.right : r.bottom) }) ?? targets.at(-1)
      if (!found) return
      const r = found.getBoundingClientRect()
      const id = column ? found.dataset.colTrack! : found.dataset.recordId!
      if (treeDrop) {
        // the middle of a row: its last sub-item; its edges: between two rows, at the level the pointer is over
        const part = (position - r.top) / (r.height || 1)
        if (part > 0.3 && part < 0.7) {
          landing = { kind: 'child', id }
          setDrop((current) => current?.axis === 'row' && current.id === id && current.side === 'child' ? current : { axis: 'row', id, side: 'child' })
        } else {
          const side: Side = part <= 0.3 ? 'before' : 'after'
          const index = Number(found.dataset.rowIndex) - (side === 'before' ? 1 : 0)
          const { min, max } = dropDepths(loaded[index], loaded[index + 1])
          const cell = found.querySelector<HTMLElement>('[role="gridcell"]')?.getBoundingClientRect()
          const over = cell ? Math.floor((across - cell.left) / (TREE_INDENT * (box.width / root.offsetWidth || 1))) + treeShift.shift : min
          const depth = Math.max(min, Math.min(max, over))
          landing = { kind: 'between', above: loaded[index]?.record_id ?? null, depth, anchor: id }
          setDrop((current) => current?.axis === 'row' && current.id === id && current.side === side && current.depth === depth ? current : { axis: 'row', id, side, depth })
        }
        if (scrolled) frame = requestAnimationFrame(update)
        return
      }
      const side = position < (column ? r.left + r.width / 2 : r.top + r.height / 2) ? 'before' : 'after'
      result = { id, side }
      setDrop((current) => current?.axis === target.axis && current.id === id && current.side === side ? current : { axis: target.axis, id, side })
      if (scrolled) frame = requestAnimationFrame(update)
    }
    trackGridDrag(event, (next) => {
      position = column ? next.clientX : next.clientY
      across = next.clientX
      if (!movable || (!moved && Math.abs(position - start) < 6)) return
      moved = true
      cancelAnimationFrame(frame)
      update()
    }, (cancelled) => {
      cancelAnimationFrame(frame)
      setDrop(null)
      suppressGripClick.current = true
      if (cancelled) return
      if (!moved) { select(target, handle, extend); return }
      if (treeDrop) { if (landing) treeDrop(rowsFor(target.id), landing); return }
      if (!result || result.id === target.id) return
      if (!column) { moveRow.current?.(target.id, result.id, result.side); return }
      const from = columns.findIndex((c) => c.field.field_id === target.id)
      const slot = columns.findIndex((c) => c.field.field_id === result!.id) + (result.side === 'after' ? 1 : 0)
      const to = slot > from ? slot - 1 : slot
      if (to !== from) props.onMove(target.id, to)
    })
  }

  const menuOpen = (target: Track) => !menu?.cell && menu?.track.axis === target.axis && menu.track.id === target.id
  const returnFocus = (back: HTMLElement | null | undefined) => {
    if (!document.getElementById(menuId)?.closest('[role="dialog"]')?.contains(document.activeElement)) return
    const target = back?.isConnected ? back : trackControls.current?.querySelector<HTMLButtonElement>('.aiws-track-grip')
    target?.focus({ preventScroll: true })
  }
  const closeMenu = () => {
    returnFocus(menu?.back)
    setMenu(null)
  }
  const rowTitle = (id: string) => {
    const row = loaded.find((r) => r?.record_id === id)
    return (row && props.titleField ? formatValue(props.titleField, row.values[props.titleField.field_id]) : '') || id
  }
  const fieldName = (id: string) => props.fields.find((f) => f.field_id === id)?.name ?? id
  /** The rows a row command acts on: the picked rows or the ticked ones when `id` is among them, else `id`. */
  const rowsFor = (id: string) => isPicked('row', id) ? picked!.ids : selection?.has(id) ? [...selection] : [id]
  const columnsFor = (id: string) => isPicked('column', id) ? picked!.ids : [id]
  const columnDeleteBlocked = (ids: string[]) => props.titleFieldId && ids.includes(props.titleFieldId) ? t('aiworkspace.table.grid.titleField')
    : ids.length >= props.fields.length ? t('aiworkspace.table.fields.lastField') : null
  const askDelete = (axis: Axis, ids: string[], from: HTMLElement | null) => {
    if (!ids.length || !(axis === 'row' ? props.onDeleteRows : props.onDeleteColumns)) return
    const blocked = axis === 'column' ? columnDeleteBlocked(ids) : null
    if (blocked) { store.notify('info', blocked); return }
    setMenu(null)
    if (axis === 'row' && props.onAskDeleteRows) {
      props.onAskDeleteRows(ids, anchorOf(from), () => { setPicked(null); exitRef.current?.focus({ preventScroll: true }) })
      return
    }
    setConfirm({ axis, ids, anchor: anchorOf(from), back: from })
  }
  const closeConfirm = () => {
    returnFocus(confirm?.back)
    setConfirm(null)
  }
  const runDelete = ({ axis, ids }: { axis: Axis; ids: string[] }) => {
    setPicked(null)
    // keep the keys in the table: the next Delete must not reach the canvas and remove the whole Block
    exitRef.current?.focus({ preventScroll: true })
    void Promise.resolve(axis === 'row' ? props.onDeleteRows?.(ids) : props.onDeleteColumns?.(ids)).catch((error) => store.notify('error', String(error)))
  }
  /** Alt+Shift+→ / ←: indent, outdent (Tab moves between cells here). */
  const treeKey = (recordId: string, action: 'indent' | 'outdent') => {
    const ids = rowsFor(recordId)
    if (action === 'indent') tree?.onIndent?.(ids)
    else tree?.onOutdent?.(ids)
  }
  const onTrackKey = (event: ReactKeyboardEvent<HTMLElement>, axis: Axis) => {
    if (picked?.axis !== axis) return
    if (props.onCopy && isCopyKey(event)) {
      event.preventDefault()
      event.stopPropagation()
      if (!event.repeat) { if (axis === 'row') props.onCopy(picked.ids); else props.onCopy(null, picked.ids) }
      return
    }
    if (axis === 'row' && tree?.onIndent && event.altKey && event.shiftKey && (event.key === 'ArrowRight' || event.key === 'ArrowLeft')) {
      event.preventDefault()
      event.stopPropagation()
      if (!event.repeat) treeKey(picked.id, event.key === 'ArrowRight' ? 'indent' : 'outdent')
      return
    }
    if (!isDeleteKey(event)) return
    event.preventDefault()
    event.stopPropagation()
    askDelete(axis, picked.ids, event.currentTarget)
  }
  /** The keys of the check boxes of picked rows: copy them, delete them. */
  const onCheckKey = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (!selection?.size) return
    if (props.onCopy && isCopyKey(event)) {
      event.preventDefault()
      event.stopPropagation()
      if (!event.repeat) props.onCopy([...selection])
      return
    }
    if (!isDeleteKey(event)) return
    event.preventDefault()
    event.stopPropagation()
    askDelete('row', [...selection], event.currentTarget)
  }
  const trackMenu = (target: Track, name: string) => (
    <button type="button" className="aiws-track-menu" aria-label={t('aiworkspace.table.grid.actions', { name })} aria-haspopup="menu"
      popover={target.axis === 'row' ? 'manual' : undefined} ref={target.axis === 'row' ? positionRowMenu : undefined}
      aria-expanded={menuOpen(target)} aria-controls={menuOpen(target) ? menuId : undefined}
      data-testid={`aiws-${target.axis === 'column' ? 'col' : 'row'}-menu-${target.id}`} onKeyDown={(e) => onTrackKey(e, target.axis)}
      onPointerDown={(e) => e.stopPropagation()}
      onClick={(e) => setMenu({ track: target, anchor: anchorOf(e.currentTarget), back: null })}><Menu size={16} /></button>
  )
  const grip = (target: Track, label: string, active: boolean) => (
    <button type="button" className="aiws-track-grip" aria-pressed={active} aria-label={label} title={label} data-testid={`aiws-${target.axis === 'column' ? 'col' : 'row'}-handle-${target.id}`}
      onClick={(e) => { if (e.detail === 0) select(target, e.currentTarget, extendOf(e)) }} onKeyDown={(e) => onTrackKey(e, target.axis)}
      onPointerDown={(e) => move(e, target)}>{target.axis === 'column' ? <GripHorizontal size={15} /> : <GripVertical size={15} />}</button>
  )
  const insertLabels = {
    row: { before: 'aiworkspace.table.grid.row.before', after: 'aiworkspace.table.grid.row.after' },
    column: { before: 'aiworkspace.table.grid.column.before', after: 'aiworkspace.table.grid.column.after' },
  }
  const insertItems = (axis: Axis, id: string): MenuItem[] => {
    const insert = axis === 'row' ? (props.allowNearRow === false ? undefined : props.onInsertRow) : props.onInsertColumn
    return insert ? (['before', 'after'] as const).map((side) => ({ id: `insert-${axis}-${side}`, label: t(insertLabels[axis][side]), run: () => void insert(id, side) })) : []
  }
  /** Where the open menu came from: its cell, else the picked track's grip. */
  const menuOrigin = () => menu?.back ?? trackControls.current?.querySelector<HTMLElement>('.aiws-track-grip') ?? null
  const deleteRowsItem = (id: string): MenuItem[] => {
    if (!props.onDeleteRows) return []
    const ids = rowsFor(id)
    return [{ id: 'delete-rows', label: ids.length === 1 ? t('aiworkspace.table.grid.deleteRow') : t('aiworkspace.table.grid.deleteRows', { count: ids.length }), danger: true, run: () => askDelete('row', ids, menuOrigin()) }]
  }
  const deleteColumnsItem = (id: string): MenuItem[] => {
    if (!props.onDeleteColumns) return []
    const ids = columnsFor(id)
    return [{ id: 'delete-columns', label: ids.length === 1 ? t('aiworkspace.table.grid.deleteColumn') : t('aiworkspace.table.grid.deleteColumns', { count: ids.length }), danger: true, disabled: columnDeleteBlocked(ids) ?? false, run: () => askDelete('column', ids, menuOrigin()) }]
  }
  const openRecordItem = (id: string): MenuItem => ({ id: 'open-record', label: t('aiworkspace.table.openRecord', { name: rowTitle(id) }), run: () => props.onOpen(id) })
  /** A tree's row: a sub-item, a level in or out, another place. */
  const treeItems = (id: string): MenuItem[] => {
    if (!tree) return []
    const ids = rowsFor(id)
    const at = loaded.findIndex((r) => r?.record_id === id)
    const depth = loaded[at]?.tree?.depth ?? 0
    // one row: is there a row above it at its level to go under, a level to leave
    let above = false
    for (let k = at - 1; k >= 0 && (loaded[k].tree?.depth ?? 0) >= depth; k--) if ((loaded[k].tree?.depth ?? 0) === depth) { above = true; break }
    const single = ids.length === 1
    const origin = menu?.anchor
    return [
      ...(tree.onAddChild && single ? [{ id: 'tree-add-child', label: t('aiworkspace.table.tree.addChild'), run: () => tree.onAddChild?.(id) }] : []),
      ...(tree.onIndent ? [{ id: 'tree-indent', label: t('aiworkspace.table.tree.indent'), disabled: single && !above ? t('aiworkspace.table.tree.noIndent') : false as const, run: () => tree.onIndent?.(ids) }] : []),
      ...(tree.onOutdent ? [{ id: 'tree-outdent', label: t('aiworkspace.table.tree.outdent'), disabled: single && depth === 0 ? t('aiworkspace.table.tree.noOutdent') : false as const, run: () => tree.onOutdent?.(ids) }] : []),
      ...(tree.onMoveTo ? [{ id: 'tree-move-to', label: t('aiworkspace.table.tree.moveTo'), run: () => tree.onMoveTo?.(ids, origin ?? anchorOf(menuOrigin())) }] : []),
    ]
  }
  const rowMenu = (id: string): (MenuItem | 'separator')[] => {
    const ids = rowsFor(id)
    return [
      ...insertItems('row', id),
      ...treeItems(id),
      ...(ids.length === 1 ? [openRecordItem(id), ...props.rowActions?.(id) ?? []] : []),
      ...(props.sorted && !tree ? [{ id: 'move-sorted', label: t('aiworkspace.table.grid.sorted'), disabled: t('aiworkspace.table.grid.sorted'), run: () => {} }] : []),
      ...(props.onCopy ? [{ id: 'copy-rows', label: ids.length === 1 ? t('aiworkspace.table.grid.copyRow') : t('aiworkspace.table.grid.copyRows', { count: ids.length }), run: () => props.onCopy?.(ids) }] : []),
      'separator', ...deleteRowsItem(id),
    ]
  }
  const columnMenuItems = (id: string): (MenuItem | 'separator')[] => {
    const ids = columnsFor(id)
    const field = props.fields.find((f) => f.field_id === id)
    const single = ids.length === 1 && field
    return [
      ...insertItems('column', id),
      ...(single && props.canRenameField && props.showHeader !== false ? [{ id: 'rename-column', label: t('aiworkspace.table.grid.renameColumn'), run: () => scrollRef.current?.querySelector<HTMLElement>(`[data-field-name="${CSS.escape(id)}"]`)?.click() }] : []),
      ...(single && props.onSortColumn && SORTABLE.has(field.type) ? (['asc', 'desc'] as const).map((direction) => ({
        id: `sort-${direction}`, label: direction === 'asc' ? t('aiworkspace.table.grid.sort.asc') : t('aiworkspace.table.grid.sort.desc'), run: () => props.onSortColumn?.(id, direction),
      })) : []),
      ...(props.onHideColumns && ids.length < columns.length ? [{ id: 'hide-columns', label: ids.length === 1 ? t('aiworkspace.table.grid.hideColumn') : t('aiworkspace.table.grid.hideColumns', { count: ids.length }), run: () => props.onHideColumns?.(ids) }] : []),
      ...(props.onCopy ? [{ id: 'copy-columns', label: ids.length === 1 ? t('aiworkspace.table.grid.copyColumn') : t('aiworkspace.table.grid.copyColumns', { count: ids.length }), run: () => props.onCopy?.(null, ids) }] : []),
      'separator', ...deleteColumnsItem(id),
    ]
  }
  const cellMenu = ({ recordId, fieldId }: CellRef): (MenuItem | 'separator')[] => {
    const row = loaded.find((r) => r?.record_id === recordId)
    const field = props.fields.find((f) => f.field_id === fieldId)
    if (!row || !field) return []
    const value = row.values[fieldId]
    const clearable = props.editable && (!props.allowCell || props.allowCell(row,fieldId)) && value !== undefined && !field.submitter && (field.type !== 'object_ref' || Boolean(field.ref_purpose)) && !(field.required && !field.nullable)
    const commented = props.annotations.some((mark) => mark.payload.target?.entity_id === props.sourceId && mark.payload.target.selector?.kind === 'table_cell'
      && mark.payload.target.selector.record_id === recordId && mark.payload.target.selector.field_id === fieldId)
    return [
      ...(props.onCopyCell ? [{ id: 'copy-cell', label: t('aiworkspace.table.grid.copyCell'), run: () => props.onCopyCell?.(recordId, fieldId) }] : []),
      ...(clearable ? [{ id: 'clear-cell', label: t('aiworkspace.table.grid.clearCell'), run: () => { void writeCell(store, pager, props.sourceId, field, recordId, emptyInput(field), row.revs[fieldId] ?? 0) } }] : []),
      ...(props.onAnnotate && !commented && !phone ? [{ id: 'comment-cell', label: t('aiworkspace.table.cell.comment'), run: () => props.onAnnotate?.(cellAnchor(props.sourceId, field, row)) }] : []),
      openRecordItem(recordId), ...props.rowActions?.(recordId) ?? [],
      'separator', ...treeItems(recordId),
      'separator', ...insertItems('row', recordId), ...insertItems('column', fieldId),
      'separator', ...deleteRowsItem(recordId), ...deleteColumnsItem(fieldId),
    ]
  }
  const tidy = (items: (MenuItem | 'separator')[]) => items.filter((item, i) => item !== 'separator' || (i > 0 && items[i - 1] !== 'separator' && items.slice(i + 1).some((next) => next !== 'separator')))
  const menuItems = !menu ? [] : tidy(menu.cell ? cellMenu(menu.cell) : menu.track.axis === 'row' ? rowMenu(menu.track.id) : columnMenuItems(menu.track.id))
  const menuLabel = !menu ? '' : menu.cell ? `${fieldName(menu.cell.fieldId)} · ${rowTitle(menu.cell.recordId)}`
    : menu.track.axis === 'row' ? rowTitle(menu.track.id) : fieldName(menu.track.id)

  /** Right click (or the menu key) on a header, a grip or a cell: the menu of that column, row or cell. */
  const openContextMenu = (event: ReactMouseEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement
    // a finger held on a tree's row opens its menu (add a sub-item, a level in or out, move); elsewhere touch has the grips
    if ((touch && !tree) || !showColumnHandles || target.closest('input:not([type=checkbox]), textarea, select, [contenteditable="true"], a[href]')) return
    const cell = target.closest<HTMLElement>('[role="gridcell"]')
    const columnId = target.closest<HTMLElement>('[role="columnheader"]')?.dataset.fieldId ?? target.closest<HTMLElement>('[data-col-track]')?.dataset.colTrack
    if (!showHandles && !columnId) return
    const rowId = !cell && target.closest('.aiws-row-tools') ? target.closest<HTMLElement>('[data-record-id]')?.dataset.recordId : undefined
    const place = cell ?? target.closest<HTMLElement>('[role="columnheader"], [data-col-track], .aiws-row-tools')
    if (!place || !(cell ? cell.dataset.recordId && cell.dataset.fieldId : columnId ?? rowId)) return
    event.preventDefault()
    event.stopPropagation()
    const anchor = event.clientX || event.clientY ? { left: event.clientX, top: event.clientY, width: 0, height: 0 } : anchorOf(place)
    if (cell) {
      setMenu({ track: { axis: 'row', id: cell.dataset.recordId! }, cell: { recordId: cell.dataset.recordId!, fieldId: cell.dataset.fieldId! }, anchor, back: cell.querySelector<HTMLElement>('[data-col]') ?? cell })
      return
    }
    const hit: Track = columnId ? { axis: 'column', id: columnId } : { axis: 'row', id: rowId! }
    const handle = scrollRef.current?.querySelector<HTMLElement>(`[data-testid="aiws-${hit.axis === 'column' ? 'col' : 'row'}-handle-${CSS.escape(hit.id)}"]`) ?? null
    if (isPicked(hit.axis, hit.id)) setPicked((current) => current && { ...current, id: hit.id })
    else select(hit, null)
    setMenu({ track: hit, anchor, back: handle })
  }
  const headStyle = (col: Column, i: number) => ({ width: widthOf(col, i), ...(phone && showHandles && i === 0 ? { left: fieldStart } : {}) })
  const separator = (target: Track, size: number, label: string, dot: boolean) => (
    <span role="separator" aria-orientation={target.axis === 'column' ? 'vertical' : 'horizontal'} aria-label={label}
      className={`aiws-grid-resize is-${target.axis}${dot ? ' has-dot' : ''}`}
      data-testid={`aiws-${target.axis === 'column' ? 'col' : 'row'}-resize-${target.id}`} onPointerDown={(e) => resize(e, target, size)} />
  )
  const exited = () => {
    if (props.onExitGrid) props.onExitGrid()
    else exitRef.current?.focus({ preventScroll: true })
  }
  return (
    <div className="aiws-grid-frame" data-pointer={touch ? 'touch' : 'mouse'} data-column-selected={selectedColumn || undefined} data-tree={tree ? '' : undefined}
      data-heading-rail={showColumnHandles && !selection ? '' : undefined} style={frameStyle} onContextMenu={openContextMenu}
      onPointerDownCapture={() => { suppressGripClick.current = false }}
      onClickCapture={(e) => {
        if (e.detail && suppressGripClick.current) { e.preventDefault(); e.stopPropagation(); suppressGripClick.current = false }
      }}
      onPointerMove={(e) => {
        if (e.pointerType !== 'mouse' || e.buttons || !scrollRef.current) return
        const viewport = scrollRef.current.getBoundingClientRect()
        const threshold = 16 * (viewport.width / scrollRef.current.offsetWidth || 1)
        const bottom = Math.abs(viewport.bottom - e.clientY), right = Math.abs(viewport.right - e.clientX)
        const near = bottom < threshold && props.onInsertRow && (bottom <= right || !props.onInsertColumn) ? 'row'
          : right < threshold && props.onInsertColumn ? 'column' : ''
        if (e.currentTarget.dataset.near !== near) e.currentTarget.dataset.near = near
      }}
      onPointerOver={(event) => {
        setTouch(event.pointerType === 'touch')
        const cell = (event.target as HTMLElement).closest<HTMLElement>('[role=gridcell], [role=columnheader]')
        if (cell?.dataset.fieldId) setHoveredField(cell.dataset.fieldId)
      }} onPointerLeave={(e) => { delete e.currentTarget.dataset.near; setHoveredField(null) }}>
      <span className="aiws-grid-help" id={helpId}>{t('aiworkspace.table.grid.keys')}</span>
      <div ref={scrollRef} className="aiws-table-scroll" data-tree-shifted={treeShift.shift > 0 ? treeShift.shift : undefined} {...(tree && phone ? treeShift.swipe : {})}
        style={{ maxHeight: props.maxHeight ?? undefined, scrollPaddingInlineStart: phone && columns[0] ? fieldStart + widthOf(columns[0], 0) : checkWidth, ...treeShift.style }}
        onScroll={({ currentTarget }) => {
          const { scrollLeft, scrollTop } = currentTarget
          if (viewportRef) viewportRef.current = { left: scrollLeft, top: scrollTop }
          currentTarget.style.setProperty('--aiws-grid-scroll-y', `${scrollTop}px`)
        }}
        data-testid={`aiws-table-scroll-${tableId}`} role="grid" aria-describedby={helpId}
        aria-rowcount={rows.total + (props.showHeader === false ? 0 : 1)} aria-colcount={columns.length} data-phone={phone ? 'true' : undefined}>
        <TreeEdge levels={treeShift.shift} />
        <div className="aiws-grid-top" style={{ width: totalWidth }}>
          {(showColumnHandles || selection) && (
            <div className="aiws-track-header" style={{ height: railHeight }}>
              {selection && <div className="aiws-track-corner" style={{ width: headWidth }}>
                <input type="checkbox" className="aiws-row-check" aria-label={t('aiworkspace.table.selectAllLoaded')} data-testid={`aiws-row-check-all-${tableId}`}
                  checked={allSelected} onChange={(e) => props.onToggleAll(e.target.checked)} onKeyDown={onCheckKey} />
              </div>}
              {showColumnHandles && columns.map((column, i) => {
                const id = column.field.field_id, name = column.field.name
                const selected = isPicked('column', id)
                const focus = selectedColumn === id
                return <div key={id} ref={focus ? trackControls : undefined} className={`aiws-col-track${selected || hoveredField === id ? ' is-active' : ''}${phone && showHandles && i === 0 ? ' is-sticky' : ''}`} data-col-track={id} style={headStyle(column, i)}>
                  {grip({ axis: 'column', id }, t('aiworkspace.table.grid.selectColumn', { name }), selected)}
                  {focus && columnMenu && trackMenu({ axis: 'column', id }, name)}
                  {props.columnsEditable && separator({ axis: 'column', id }, widthOf(column, i), t('aiworkspace.table.column.resize', { name }), focus)}
                  {drop?.axis === 'column' && drop.id === id && <span className={`aiws-track-drop is-${drop.side}`} data-testid="aiws-col-drop" />}
                </div>
              })}
            </div>
          )}
          {props.showHeader !== false && <div className="aiws-table-head" role="row">
            {selection && <div className="aiws-th-rowhead" style={{ width: headWidth }} />}
            {columns.map((column, i) => {
              const { field } = column, Icon = fieldIcon(field)
              const selected = isPicked('column', field.field_id)
              return <div key={field.field_id} className={`aiws-th${phone && i === 0 && showHandles ? ' is-sticky' : ''}${selected ? ' is-selected-column' : ''}`}
                role="columnheader" tabIndex={selected ? -1 : undefined} aria-selected={selected} aria-label={field.name}
                data-field-id={field.field_id} data-type={field.type} data-testid={`aiws-th-${field.field_id}`}
                title={t('aiworkspace.data.table.columnTitle', { name: field.name, type: FIELD_TYPE_LABEL[field.type] })} style={headStyle(column, i)}>
                <Icon size={13} className="aiws-th-icon" aria-hidden="true" />
                <GridFieldName field={field} fields={props.fields} sourceId={props.sourceId} editable={Boolean(props.canRenameField)} />
                {field.maintained_by === 'program' && <span className="aiws-chip" title={t('aiworkspace.data.table.programTitle')}>{t('aiworkspace.data.table.program')}</span>}
                {props.columnsEditable && <span className="aiws-grid-resize is-column" aria-hidden="true" onPointerDown={(e) => resize(e, { axis: 'column', id: field.field_id }, widthOf(column, i))} />}
              </div>
            })}
          </div>}
        </div>
        <div className="aiws-grid-rows" style={{ height: virtualizer.getTotalSize(), width: totalWidth }}>
          {items.map((item) => {
            const row = rows.rows[item.index]
            const id = row?.record_id ?? ''
            const checked = Boolean(row && selection?.has(id))
            const active = isPicked('row', id)
            const focus = active && track?.id === id
            const title = row && props.titleField ? formatValue(props.titleField, row.values[props.titleField.field_id]) || id : id
            return (
              <div key={item.key} className={`aiws-tr${checked || active || (id && (id === props.highlight || id === props.picked)) ? ' is-selected' : ''}${tree && row?.tree?.context ? ' is-context' : ''}`} role="row" aria-rowindex={item.index + (props.showHeader === false ? 1 : 2)}
                data-current-stop={id === props.highlight || undefined} data-picked={(id && id === props.picked) || undefined} data-row-index={item.index} data-last-row={item.index === rows.total - 1 || undefined} data-stripe={item.index % 2} data-drop={drop?.axis === 'row' && drop.id === id ? drop.side : undefined}
                data-testid="aiws-row" data-record-id={id || undefined} data-row-selected={active || undefined} aria-selected={selection ? checked : showHandles ? active : undefined}
                data-tree-depth={tree && row?.tree ? row.tree.depth : undefined} aria-level={tree && row?.tree ? row.tree.depth + 1 : undefined} data-context={tree && row?.tree?.context ? 'true' : undefined}
                // a tap on a row whose start is moved out brings the tree back for it first
                onClickCapture={row?.tree && row.tree.depth < treeShift.shift ? (event) => { if (treeShift.reveal(row.tree!.depth)) { event.preventDefault(); event.stopPropagation() } } : undefined}
                style={{ transform: `translateY(${item.start - headerHeight}px)`, height: item.size, width: totalWidth, ...(drop?.axis === 'row' && drop.id === id && drop.depth !== undefined ? { '--aiws-drop-depth': Math.max(0, drop.depth - treeShift.shift) } : {}) }}>
                {row ? <>
                  {selection && <div className="aiws-td aiws-td-rowhead" style={{ width: headWidth }}>
                    <label className="aiws-row-check-hit"><input type="checkbox" className="aiws-row-check"
                      aria-label={t('aiworkspace.table.selectRecord', { name: title })} data-testid={`aiws-row-check-${id}`} checked={checked} onChange={(e) => props.onToggle(id, e.target.checked)}
                      onKeyDown={onCheckKey} /></label>
                  </div>}
                  {showHandles && <div className="aiws-row-tools" ref={focus ? trackControls : undefined} style={{ left: checkWidth }}>
                    {grip({ axis: 'row', id }, t('aiworkspace.table.selectRecord', { name: title }), active)}
                    {focus && trackMenu({ axis: 'row', id }, title)}
                    {focus && props.onResizeRow && separator({ axis: 'row', id }, item.size, t('aiworkspace.table.grid.resizeRow', { name: title }), true)}
                  </div>}
                  {columns.map((column, col) => <TableCell duration={durations?.get(id)} key={column.field.field_id} {...props} editable={props.editable && (!props.allowCell || props.allowCell(row,column.field.field_id))} field={column.field} row={row} rowIndex={item.index} colIndex={col}
                    resizeColumn={!touch && props.columnsEditable ? (event) => resize(event, { axis: 'column', id: column.field.field_id }, widthOf(column, col)) : undefined}
                    activeColumn={isPicked('column', column.field.field_id)} onTreeKey={tree?.onIndent ? treeKey : undefined}
                    width={widthOf(column, col)} sticky={phone && col === 0 && showHandles ? fieldStart : null} onNavigate={navigate} onTab={tab} onExit={exited}
                    annotation={props.annotations.find((mark) => mark.payload.target?.entity_id === props.sourceId && mark.payload.target.selector?.kind === 'table_cell'
                      && mark.payload.target.selector.record_id === id && mark.payload.target.selector.field_id === column.field.field_id)} />)}
                  {props.annotatedRecords.has(id) && <RecordNotes table={props.sourceId} record={id} mode="row" />}
                  {!touch && props.onResizeRow && <span className="aiws-grid-resize is-row" style={{ left: headWidth }} aria-hidden="true"
                    onPointerDown={(event) => resize(event, { axis: 'row', id }, item.size)} />}
                </> : <div className="aiws-td aiws-muted" style={{ width: totalWidth }}>…</div>}
              </div>
            )
          })}
        </div>
      </div>
      {props.onInsertColumn && <button type="button" className="aiws-grid-edge is-right" data-testid={`aiws-edge-column-${tableId}`} aria-label={t('aiworkspace.table.grid.addColumn')}
        onClick={() => void props.onInsertColumn?.()}><Plus size={13} aria-hidden="true" /></button>}
      {props.onInsertRow && <button type="button" className="aiws-grid-edge is-bottom" data-testid={`aiws-add-record-${tableId}`} aria-label={t('aiworkspace.table.grid.addRow')}
        onClick={() => void props.onInsertRow?.()}><Plus size={13} aria-hidden="true" /></button>}
      {menu && menuItems.length > 0 && <TableMenu id={menuId} anchor={menu.anchor} label={t('aiworkspace.table.grid.actions', { name: menuLabel })} items={menuItems} onClose={closeMenu}
        testId={`aiws-grid-menu-${menu.cell ? 'cell' : menu.track.axis}`} />}
      {confirm && <ConfirmPop id={menuId} anchor={confirm.anchor} confirm={t('aiworkspace.common.delete')} onClose={closeConfirm} onConfirm={() => runDelete(confirm)}
        title={confirm.axis === 'row' ? t('aiworkspace.table.selection.deleteAsk', { count: confirm.ids.length })
          : confirm.ids.length === 1 ? t('aiworkspace.table.fields.deleteAsk', { name: fieldName(confirm.ids[0]) }) : t('aiworkspace.table.grid.deleteColumnsAsk', { count: confirm.ids.length })}
        detail={confirm.axis === 'row' ? t('aiworkspace.table.undoHint') : t('aiworkspace.table.grid.deleteColumnsDetail')} />}
      <span ref={exitRef} tabIndex={-1} className="aiws-grid-help" aria-label={t('aiworkspace.table.grid.keys')} />
    </div>
  )
}
