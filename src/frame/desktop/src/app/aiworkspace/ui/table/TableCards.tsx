/* The cards of the table editor (UI 框架 PRD §7.3): one card per record — the first field as its title and at most
 * three more fields — virtualised like the grid and loaded page by page as it scrolls. A tap opens the record's form;
 * a long press starts selecting (then taps add and remove). Side by side when the editor is wide. A tree's cards
 * (树形表格 TODO H4) are one under the other, each indented by its level behind a fold arrow; on a phone the whole
 * tree moves left for the deepest card on screen, and a long press opens the row's menu. */

import { footprintDurations } from 'buckyos'
import type { ItemStyle } from './appearance'
import { styledItem } from './TableItem'
import { RecordNotes } from '../notes/Targets'
import { useEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { ChevronRight } from 'lucide-react'
import type { FieldDef, QueryRow } from '../../api/types'
import { useAiwsText } from '../../useAiwsText'
import { asFormula, formulaResult } from '../formula'
import type { PagerSnapshot, TablePager } from '../tablePager'
import type { RelBase } from '../reldates'
import { formatValue } from '../values'
import { shownValue, type Column } from './model'
import { CellDisplay } from './RecordForm'
import { anchorOf, type AnchorRect } from './TablePop'
import type { GridTree } from './TableGrid'
import { TreeEdge, useTreeShift, type TreeShift } from './treeShift'
import { usePress } from './usePress'

const CARD_MIN_WIDTH = 260
const GAP = 8
const TITLE_HEIGHT = 24
const LINE_HEIGHT = 24
const PADDING = 22

export interface TableCardsProps {
  highlight?: string
  itemStyle?: ItemStyle
  sourceId: string
  tableId: string
  fields: FieldDef[]
  columns: Column[]
  titleField: FieldDef | undefined
  rows: PagerSnapshot
  pager: TablePager
  scrollRef: RefObject<HTMLDivElement | null>
  maxHeight: number | null
  selection: ReadonlySet<string> | null
  onToggle: (recordId: string, on: boolean) => void
  onStartSelect: (recordId: string) => void
  onOpen: (recordId: string) => void
  annotatedRecords: ReadonlySet<string>
  phone?: boolean
  /** The table's base date as this reader has it; null when it declares none. */
  base?: RelBase | null
  tree?: Pick<GridTree, 'folded' | 'onFold'> | null
  /** A long press opens the row's menu instead of starting a selection (a tree's rows). */
  onMenu?: (recordId: string, anchor: AnchorRect) => void
}

export function TableCards(props: TableCardsProps) {
  const { t } = useAiwsText()
  const { tableId, columns, titleField, rows, pager, scrollRef } = props
  const lines = columns.filter((column) => column.field.field_id !== titleField?.field_id).slice(0, 3)
  const computeDurations = rows.done && props.itemStyle?.id === 'footprint.timeline' && columns.some(c => c.field.field_id === 'visit_id')
  const durations = useMemo(() => computeDurations ? footprintDurations(rows.rows) : null, [rows.rows, computeDurations])
  const cardHeight = props.itemStyle?.height ?? PADDING + TITLE_HEIGHT + lines.length * LINE_HEIGHT
  const [width, setWidth] = useState(0)
  useEffect(() => {
    const el = scrollRef.current
    if (!el) return
    const observer = new ResizeObserver(() => setWidth(el.clientWidth))
    observer.observe(el)
    return () => observer.disconnect()
  }, [scrollRef])
  const tree = props.tree ?? null
  const lanes = tree || props.itemStyle?.width === 0 ? 1 : Math.max(1, Math.floor(width / ((props.itemStyle?.width ?? CARD_MIN_WIDTH) + GAP)))
  // eslint-disable-next-line react-hooks/incompatible-library -- TanStack Virtual returns unstable functions by design; nothing here is memoised on them.
  const virtualizer = useVirtualizer({ count: rows.total, getScrollElement: () => scrollRef.current, estimateSize: () => cardHeight + GAP, overscan: 6, lanes, paddingStart: GAP, paddingEnd: GAP })
  const items = virtualizer.getVirtualItems()
  const highlighted = props.highlight ? rows.rows.findIndex(row => row?.record_id === props.highlight) : -1
  const revealed = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (props.highlight && highlighted < 0) return
    if (revealed.current !== props.highlight && highlighted >= 0) virtualizer.scrollToIndex(highlighted, { align: 'auto' })
    revealed.current = props.highlight
  }, [highlighted, props.highlight, virtualizer])
  const lastIndex = items.length > 0 ? items[items.length - 1].index : 0
  useEffect(() => { pager.ensure(lastIndex) }, [pager, lastIndex])
  const laneWidth = lanes > 1 ? (width - GAP * (lanes + 1)) / lanes : null
  // a phone's tree moves left for the deepest card on screen
  const inView = virtualizer.range
  let deepest = 0
  if (tree && props.phone && inView) for (let i = inView.startIndex; i <= inView.endIndex; i++) deepest = Math.max(deepest, rows.rows[i]?.tree?.depth ?? 0)
  const treeShift = useTreeShift(Boolean(tree && props.phone), deepest, width - GAP * 2)
  return (
    <div ref={scrollRef} className="aiws-table-scroll aiws-table-cards" data-tree={tree ? '' : undefined} data-tree-shifted={treeShift.shift > 0 ? treeShift.shift : undefined} {...(tree && props.phone ? treeShift.swipe : {})}
      style={{ ...(props.maxHeight === null ? {} : { maxHeight: props.maxHeight }), ...treeShift.style }} data-testid={`aiws-table-scroll-${tableId}`} role="list" aria-label={t('aiworkspace.table.layout.cards')}>
      <TreeEdge levels={treeShift.shift} />
      <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
        {items.map((item) => {
          const row = rows.rows[item.index]
          const style = laneWidth === null
            ? { transform: `translateY(${item.start}px)`, height: cardHeight, left: GAP, right: GAP }
            : { transform: `translateY(${item.start}px)`, height: cardHeight, left: GAP + item.lane * (laneWidth + GAP), width: laneWidth }
          return row
            ? <Card key={item.key} {...props} duration={durations?.get(row.record_id)} row={row} lines={lines} style={style} shift={tree ? treeShift : null} />
            : <div key={item.key} className="aiws-table-card is-loading" style={style} aria-hidden="true">…</div>
        })}
      </div>
    </div>
  )
}

function Card({ highlight, itemStyle, columns, duration, sourceId, row, lines, style, fields, titleField, selection, onToggle, onStartSelect, onOpen, annotatedRecords, phone, base, tree, onMenu, shift }: TableCardsProps & { duration?: number; row: QueryRow; lines: Column[]; style: CSSProperties; shift: TreeShift | null }) {
  const text = useAiwsText()
  const { t } = text
  const custom = itemStyle && styledItem(itemStyle, row, columns, duration, text)
  const selected = Boolean(selection?.has(row.record_id))
  const place = tree ? row.tree : undefined
  const [card, bindCard] = useState<HTMLDivElement | null>(null)
  const press = usePress({
    // a card whose start is moved out comes back into view first
    onTap: () => { if (place && shift?.reveal(place.depth)) return; if (selection) onToggle(row.record_id, !selected); else onOpen(row.record_id) },
    onLong: () => { if (onMenu && !selection) onMenu(row.record_id, anchorOf(card)); else onStartSelect(row.record_id) },
  })
  const title = titleField ? formatValue(titleField, row.values[titleField.field_id], base) : ''
  const folded = Boolean(place?.has_children && tree?.folded(row))
  return (
    <div role="listitem" className="aiws-table-card-item" style={place ? { ...style, '--aiws-tree-depth': place.depth } as CSSProperties : style}
      data-tree-depth={place ? place.depth : undefined} aria-level={place ? place.depth + 1 : undefined}>
      <div ref={bindCard} role="button" tabIndex={0} onKeyDown={(e) => { if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); e.currentTarget.click() } }} className={`aiws-table-card${selected || highlight === row.record_id ? ' is-selected' : ''}${place?.context ? ' is-context' : ''}`} data-current-stop={highlight === row.record_id || undefined} data-testid="aiws-table-card" data-record-id={row.record_id}
        data-context={place?.context ? 'true' : undefined} aria-pressed={selection ? selected : undefined} {...press}>
        {custom ? <>{selection && <span className="aiws-table-card-check" data-checked={selected} />}{custom}</> : <>
        <span className="aiws-table-card-title">
          {place && (place.has_children ? (
            <button type="button" className="aiws-tree-fold" aria-expanded={!folded} data-testid={`aiws-tree-fold-${row.record_id}`}
              aria-label={t(folded ? 'aiworkspace.table.tree.unfold' : 'aiworkspace.table.tree.fold', { name: title || row.record_id })}
              onPointerDown={(event) => event.stopPropagation()} onClick={(event) => { event.stopPropagation(); tree?.onFold(row) }}><ChevronRight size={14} aria-hidden="true" /></button>
          ) : <span className="aiws-tree-fold" aria-hidden="true" />)}
          {selection && <span className="aiws-table-card-check" aria-hidden="true" data-checked={selected ? 'true' : 'false'} />}
          <span className={title ? '' : 'aiws-muted'}>{title || t('aiworkspace.table.record.untitled')}</span>
        </span>
        {lines.map(({ field }) => {
          const value = row.values[field.field_id]
          const formula = asFormula(value)
          const result = formula ? formulaResult(formula, row.values, fields) : null
          const shown = formula ? (result === null ? `= ${formula.$formula.expr}` : String(result)) : shownValue(field, value, base, phone)
          return (
            <span key={field.field_id} className="aiws-table-card-line" data-field-id={field.field_id}>
              <span className="aiws-table-card-label">{field.name}</span>
              <span className="aiws-table-card-value"><CellDisplay def={field} value={formula ? undefined : value} shown={shown} /></span>
            </span>
          )
        })}
        </>}
        {annotatedRecords.has(row.record_id) && <RecordNotes table={sourceId} record={row.record_id} mode="card" />}
      </div>
    </div>
  )
}
