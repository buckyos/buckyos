/* The cards of the table editor (UI 框架 PRD §7.3): one card per record — the first field as its title and at most
 * three more fields that have a value — virtualised like the grid and loaded page by page as it scrolls. A card with
 * a definition (`config.card`) shows the fields it maps in the style and the look it names (Table 内核与扩展 TODO E3.1). A tap opens the record's form;
 * a long press starts selecting (then taps add and remove). Side by side when the editor is wide. A tree's cards
 * (树形表格 TODO H4) are one under the other, each indented by its level behind a fold arrow; on a phone the whole
 * tree moves left for the deepest card on screen, and a long press opens the row's menu. */

import { cardBands, cardLook, plainCardLines, readableLook, type CardBand, type CardFields, type Rgb } from '@controls/cards'
import type { StopFields } from '@controls/stops'
import type { MapRoute } from '@controls/map'
import { useCardRoutes } from '../controls/map/usePreparedWalks'
import { visibleDurations } from './footprints'
import type { ItemStyle } from './appearance'
import { styledItem } from './TableItem'
import { RecordNotes } from '../notes/Targets'
import { useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { ChevronDown, ChevronRight, MoreHorizontal, Plus } from 'lucide-react'
import type { CellPayload, FieldDef, Json, QueryRow } from '../../api/types'
import { useAiwsText } from '../../useAiwsText'
import type { PagerSnapshot, TablePager } from '../tablePager'
import type { RelBase } from '../reldates'
import { formatValue } from '../values'
import { shownValue, type Column } from './model'
import { CellDisplay } from './RecordForm'
import { anchorOf, type AnchorRect } from './TablePop'
import type { GridTree } from './TableGrid'
import { TreeEdge, useTreeShift, type TreeShift } from './treeShift'
import { usePress } from './usePress'
import { CardContent, CardValue } from './CardContent'
import { useCardRenderer, type RenderedCard } from './useCardRenderer'
import { CardRelations } from './RecordRelations'
import { lookStyle } from './cardLook'
import { useCardPhotos } from '../controls/schedule/photos'
import type { PreviewFile } from '../directory/parts'
import { ThemeContext } from '../canvas/theme'
import { optionColor } from '../statusLook'

const CARD_MIN_WIDTH = 260
const GAP = 8
const TITLE_HEIGHT = 24
const LINE_HEIGHT = 24
const PADDING = 22

export interface TableCardsProps {
  onCheckin?: (id: string) => void
  highlight?: string
  picked?: string
  revealKey?: number
  card?: CardFields<FieldDef> | null
  itemFields?: Json
  stopFields?: StopFields
  bindings?: CellPayload['bindings']
  reading?: boolean
  flow?: boolean
  computed?: ReadonlySet<string>
  onField?: (row: QueryRow, field: FieldDef, anchor: AnchorRect) => void
  singleDay?: boolean
  foldedGroups?: string[]
  onFoldGroup?: (key: string, fold: boolean) => void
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
  tree?: Pick<GridTree, 'folded' | 'onFold' | 'onAddChild'> | null
  /** A long press opens the row's menu instead of starting a selection (a tree's rows). */
  onMenu?: (recordId: string, anchor: AnchorRect, withRelations?: boolean) => void
}

export function TableCards(props: TableCardsProps) {
  if (props.card && !props.itemStyle) return <MappedCards {...props} card={props.card} />
  return <StandardCards {...props} />
}

function useCardVirtualizer(options: Parameters<typeof useVirtualizer<HTMLElement, HTMLDivElement>>[0]) {
  // eslint-disable-next-line react-hooks/incompatible-library -- TanStack Virtual returns unstable functions by design; nothing here is memoised on them.
  return useVirtualizer<HTMLElement, HTMLDivElement>(options)
}

function StandardCards(props: TableCardsProps) {
  const { t } = useAiwsText()
  const { tableId, columns, titleField, rows, pager, scrollRef } = props
  // a card shows the first three of the other fields that have a value in its record
  const others = useMemo(() => columns.map((column) => column.field).filter((field) => field.field_id !== titleField?.field_id), [columns, titleField])
  const computeDurations = rows.done && props.itemStyle?.id.startsWith('footprint.') && columns.some(c => c.field.field_id === 'visit_id')
  const durations = useMemo(() => computeDurations ? visibleDurations(rows.rows) : null, [rows.rows, computeDurations])
  const cardHeight = props.itemStyle?.height ?? PADDING + TITLE_HEIGHT + Math.min(3, others.length) * LINE_HEIGHT
  const [width, setWidth] = useState(0)
  useEffect(() => {
    const el = scrollRef.current
    if (!el) return
    const observer = new ResizeObserver(() => setWidth(el.clientWidth))
    observer.observe(el)
    return () => observer.disconnect()
  }, [scrollRef])
  const tree = props.tree ?? null
  // a plain card is as tall as its title and its values; a tree's card and a styled item keep one height
  const plain = !tree && !props.itemStyle
  const lanes = tree || props.itemStyle?.width === 0 ? 1 : Math.max(1, Math.floor(width / ((props.itemStyle?.width ?? CARD_MIN_WIDTH) + GAP)))
  const virtualizer = useCardVirtualizer({ count: rows.total, getScrollElement: () => scrollRef.current, estimateSize: () => cardHeight, gap: GAP, overscan: 6, lanes, paddingStart: GAP, paddingEnd: GAP })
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
          const style = { transform: `translateY(${item.start}px)`, ...(plain ? { minHeight: PADDING + TITLE_HEIGHT } : { height: cardHeight }),
            ...(laneWidth === null ? { left: GAP, right: GAP } : { left: GAP + item.lane * (laneWidth + GAP), width: laneWidth }) }
          return row
            ? <Card key={item.key} {...props} duration={durations?.get(row.record_id)} row={row} lines={plainCardLines(others, row)} style={style} shift={tree ? treeShift : null}
                measure={plain ? { index: item.index, ref: virtualizer.measureElement } : undefined} />
            : <div key={item.key} className="aiws-table-card is-loading" style={style} aria-hidden="true">…</div>
        })}
      </div>
    </div>
  )
}

type CardColors = { theme: { card: Rgb; ink: Rgb; accent: Rgb; primary: Rgb }; of: (color: string) => Rgb | null }

/** The colours the cards have here, and a look's colours as sRGB: what `readableLook` judges a look by. Read from the
 * page (a theme colour is a custom property), again when the theme changes. `on`: a look is in use. */
function useCardColors(scrollRef: RefObject<HTMLDivElement | null>, on: boolean): CardColors | null {
  const [colors, setColors] = useState<(CardColors & { key: string }) | null>(null)
  const theme = useContext(ThemeContext)
  useLayoutEffect(() => {
    const host = scrollRef.current
    if (!on || !host) return
    const probe = document.createElement('span')
    probe.style.display = 'none'
    host.append(probe)
    const read = (value: string): Rgb | null => {
      probe.style.color = ''
      probe.style.color = value
      if (!probe.style.color) return null
      const parts = getComputedStyle(probe).color.match(/-?[\d.]+/g)?.map(Number)
      if (!parts || parts.length < 3) return null
      const unit = getComputedStyle(probe).color.startsWith('color(')
      return [0, 1, 2].map((i) => Math.round(unit ? parts[i] * 255 : parts[i])) as unknown as Rgb
    }
    const theme = { card: read('var(--cards-paper)'), ink: read('inherit'), accent: read('var(--cards-accent)'), primary: read('var(--cards-primary)') }
    probe.remove()
    if (!theme.card || !theme.ink || !theme.accent || !theme.primary) return
    const key = JSON.stringify(theme)
    setColors((old) => {
      if (old?.key === key) return old
      const known = new Map<string, Rgb | null>()
      return { key, theme: theme as CardColors['theme'], of: (color) => {
        const css = optionColor(color)
        if (!css) return null
        if (!known.has(css)) { host.append(probe); known.set(css, read(css)); probe.remove() }
        return known.get(css) ?? null
      } }
    })
  }, [scrollRef, on, theme])
  return on ? colors : null
}

function Card({ onCheckin, computed, onField, stopFields, route, highlight, picked, card: mapped, photo, singleDay, itemStyle, columns, duration, sourceId, row, lines, style, titleField, selection, onToggle, onStartSelect, onOpen, annotatedRecords, phone, base, tree, onMenu, shift, measure, colors, rendered, pager }: TableCardsProps & {
  rendered?: RenderedCard
  duration?: number; route?: MapRoute; photo?: PreviewFile; row: QueryRow; lines: FieldDef[]; style: CSSProperties; shift: TreeShift | null
  measure?: { index: number; ref: (node: HTMLDivElement | null) => void }; colors?: CardColors | null
}) {
  const text = useAiwsText()
  const { t } = text
  const checkin = onCheckin && !selection && !row.tree?.context && <button type="button" className="aiws-link aiws-card-checkin" data-testid="aiws-card-checkin"
    onPointerDown={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); onCheckin(row.record_id) }}>{t('aiworkspace.foot.visitNow')}</button>
  const selected = Boolean(selection?.has(row.record_id))
  const place = tree ? row.tree : undefined
  const current = () => !pager.snapshot().error && pager.snapshot().rows.includes(row)
  const showMenu = (tree || rendered) && onMenu && !selection && !place?.context
    ? (at: AnchorRect) => { if (current()) onMenu(row.record_id, at, !!rendered) } : undefined
  const open = () => { if (current()) onOpen(row.record_id) }
  const [card, bindCard] = useState<HTMLDivElement | null>(null)
  const press = usePress({
    // a card whose start is moved out comes back into view first
    onTap: () => { if (place && shift?.reveal(place.depth)) return; if (selection) onToggle(row.record_id, !selected); else open() },
    onLong: () => { if (tree && showMenu) showMenu(anchorOf(card)); else if (current()) onStartSelect(row.record_id) },
  })
  const title = titleField ? formatValue(titleField, row.values[titleField.field_id], base) : ''
  const folded = Boolean(place?.has_children && tree?.folded(row))
  const fold = place?.has_children && <button type="button" className="aiws-tree-fold" aria-expanded={!folded} data-testid={`aiws-tree-fold-${row.record_id}`}
    aria-label={t(folded ? 'aiworkspace.table.tree.unfold' : 'aiworkspace.table.tree.fold', { name: title || row.record_id })}
    onPointerDown={event => event.stopPropagation()} onClick={event => { event.stopPropagation(); if (current()) tree?.onFold(row) }}><ChevronRight size={14} aria-hidden="true" /></button>
  const menu = mapped?.mode === 'summary' && showMenu &&
    <button type="button" className="aiws-link aiws-card-menu" data-testid="aiws-card-menu" aria-label={t('aiworkspace.table.record.more')} aria-haspopup="menu"
      onPointerDown={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); showMenu(anchorOf(e.currentTarget)) }}><MoreHorizontal size={17} /></button>
  const topMenu = (rendered || mapped?.actions === 'menu') && menu
  const custom = mapped && !itemStyle
    ? <CardContent rendered={rendered} onOpen={selection ? undefined : open} computed={computed}
        onField={onField && mapped.mode === 'summary' && !selection && !place?.context ? (field, at) => { if (current()) onField(row, field, at) } : undefined}
        fold={fold} actionButton={topMenu ? <>{checkin}{topMenu}</> : checkin} row={row} fields={mapped} photo={photo} singleDay={singleDay} base={base} route={route}
        minutes={stopFields?.duration_min && !row.tree?.context ? row.values[stopFields.duration_min] : undefined} />
    : itemStyle && styledItem(itemStyle, row, columns, duration, text)
  // the look of this record: what the card's definition maps from its values, kept readable on this theme
  const shownFields = useMemo(() => columns.map((column) => column.field), [columns])
  const look = useMemo(() => {
    if (!mapped?.appearance || itemStyle) return null
    const own = cardLook(mapped.appearance, row, shownFields)
    return lookStyle(colors ? readableLook(own, colors.theme, colors.of) : own)
  }, [mapped, itemStyle, row, shownFields, colors])
  return (
    <div role="listitem" className={`aiws-table-card-item${measure ? ' is-plain' : ''}`} style={{ ...style, ...look, ...(place ? { '--aiws-tree-depth': place.depth } : {}) } as CSSProperties}
      ref={measure?.ref} data-index={measure?.index} data-tree-depth={place ? place.depth : undefined} aria-level={place ? place.depth + 1 : undefined}>
      <div ref={bindCard} role="button" tabIndex={0} onKeyDown={(e) => { if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); e.currentTarget.click() } }} className={`aiws-table-card${selected || highlight === row.record_id || picked === row.record_id ? ' is-selected' : ''}${place?.context ? ' is-context' : ''}`} data-current-stop={highlight === row.record_id || undefined} data-picked={picked === row.record_id || undefined} data-testid="aiws-table-card" data-record-id={row.record_id}
        data-context={place?.context ? 'true' : undefined} aria-pressed={selection ? selected : undefined} {...press}>
        {custom ? <>
          {selection && <span className="aiws-table-card-check" data-checked={selected} />}{custom}</> : <>
        <span className="aiws-table-card-title">
          {place && (fold || <span className="aiws-tree-fold" aria-hidden="true" />)}
          {selection && <span className="aiws-table-card-check" aria-hidden="true" data-checked={selected ? 'true' : 'false'} />}
          <span className={title ? '' : 'aiws-muted'}>{title || t('aiworkspace.table.record.untitled')}</span>{checkin}
        </span>
        {lines.map((field) => {
          const value = row.values[field.field_id]
          const shown = shownValue(field, value, base, phone)
          return (
            <span key={field.field_id} className="aiws-table-card-line" data-field-id={field.field_id}>
              <span className="aiws-table-card-label">{field.name}</span>
              <span className="aiws-table-card-value"><CellDisplay def={field} value={value} shown={shown} /></span>
            </span>
          )
        })}
        </>}
        {annotatedRecords.has(row.record_id) && <RecordNotes table={sourceId} record={row.record_id} mode="card" />}
      </div>
      {mapped && !itemStyle && !topMenu && !selection && !place?.context && <div className="aiws-card-actions">
        <CardRelations recordId={row.record_id} />
        {mapped.mode === 'summary' && tree?.onAddChild && <button type="button" className="aiws-link" data-testid="aiws-card-child"
          onClick={() => tree.onAddChild?.(row.record_id)}><Plus size={14} />{t('aiworkspace.table.tree.addChild')}</button>}
        {menu}
      </div>}
    </div>
  )
}

function activeCard(bands: CardBand<QueryRow>[], highlight?: string) {
  if (!highlight) return null
  for (const [index, band] of bands.entries()) {
    const group = band.groups.find(g => g.rows.some(row => row.record_id === highlight))
    if (group) return { index, key: group.key }
  }
  return null
}

function MappedCards(props: TableCardsProps & { card: CardFields<FieldDef> }) {
  const { card: configured, tableId, rows, scrollRef, pager, singleDay, highlight, reading, foldedGroups, onFoldGroup } = props
  const tree = !!props.tree
  const outer = reading || props.flow
  const card = useMemo(() => {
    if (tree) return configured.mode === 'grouped' ? { ...configured, mode: 'timeline' as const } : configured
    const group = configured.group?.field_id
    return configured.mode === 'grouped' && group && !rows.rows.some(row => {
      const value = row.values[group]
      return Array.isArray(value) ? value.length : value != null && value !== ''
    }) ? { ...configured, mode: 'timeline' as const } : configured
  }, [configured, rows.rows, tree])
  const { t } = useAiwsText()
  // a compact card is text: no picture is asked for
  const photos = useCardPhotos(props.sourceId, card.style === 'compact' ? undefined : props.bindings, rows.rows, props.itemFields)
  const routes = useCardRoutes(props.sourceId, props.bindings, rows.rows, props.stopFields)
  const colors = useCardColors(scrollRef, Boolean(card.appearance))
  const [layout, setLayout] = useState<{ columns: 1 | 2; margin: number }>({ columns: 1, margin: 0 })
  useLayoutEffect(() => {
    const el = scrollRef.current
    if (!el) return
    const parent = outer && el.closest<HTMLElement>('.aiws-reading, .aiws-flow-host')
    const resize = () => {
      const em = parseFloat(getComputedStyle(el).fontSize)
      const columns = !tree && el.clientWidth >= (card.mode === 'grouped' ? 22 : 33) * em ? 2 : 1
      const margin = parent ? Math.round(el.getBoundingClientRect().top - parent.getBoundingClientRect().top + parent.scrollTop) : 0
      setLayout(old => old.columns === columns && old.margin === margin ? old : { columns, margin })
    }
    const observer = new ResizeObserver(resize)
    observer.observe(el)
    if (parent) {
      observer.observe(parent)
      for (let item: HTMLElement | null = el; item && item !== parent; item = item.parentElement) {
        for (let before = item.previousElementSibling; before; before = before.previousElementSibling) observer.observe(before)
      }
      window.visualViewport?.addEventListener('resize', resize)
    }
    return () => { observer.disconnect(); window.visualViewport?.removeEventListener('resize', resize) }
  }, [scrollRef, outer, card.mode, tree])
  const bands = useMemo(() => cardBands(rows.rows, card, !!singleDay, layout.columns), [rows.rows, card, singleDay, layout.columns])
  const folded = useMemo(() => new Set(foldedGroups), [foldedGroups])
  const active = useMemo(() => activeCard(bands, highlight), [bands, highlight])
  const long = bands.length > 32
  const virtualizer = useCardVirtualizer({
    enabled: long, count: bands.length, estimateSize: index => 40 + bands[index].groups[0].rows.length * 92, overscan: 4,
    getScrollElement: () => outer ? scrollRef.current?.closest<HTMLElement>('.aiws-reading, .aiws-flow-host') ?? null : scrollRef.current,
    getItemKey: index => bands[index].key, scrollMargin: layout.margin,
  })
  const items = long ? virtualizer.getVirtualItems() : null
  const last = items ? items.at(-1)?.index ?? -1 : bands.length - 1
  const visible = card.mode === 'summary' && card.renderer
    ? items ? items.flatMap(item => bands[item.index].groups.flatMap(group => group.rows)) : rows.rows
    : []
  const fields = useMemo(() => props.columns.map(column => column.field), [props.columns])
  const { rendered, styles } = useCardRenderer(card, fields, visible, props.tree?.folded)
  useEffect(() => {
    if (!rows.done && !rows.loading && last >= bands.length - 2) pager.ensure(rows.rows.length)
  }, [rows.done, rows.loading, rows.rows.length, last, bands.length, pager])
  const key = props.revealKey === undefined ? highlight : JSON.stringify([highlight, props.revealKey])
  const revealed = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (!highlight) { revealed.current = undefined; return }
    if (!active || revealed.current === key) return
    if (folded.has(active.key)) { onFoldGroup?.(active.key, false); return }
    if (long) virtualizer.scrollToIndex(active.index, { align: 'auto' })
    const frame = requestAnimationFrame(() => {
      const card = scrollRef.current?.querySelector<HTMLElement>('[data-current-stop=true]')
      if (!card) return
      card.scrollIntoView({ block: 'nearest', inline: 'nearest' })
      revealed.current = key
    })
    return () => cancelAnimationFrame(frame)
  }, [active, folded, highlight, key, onFoldGroup, scrollRef, long, virtualizer, last])
  const bandAt = (index: number, start?: number) => {
    const band = bands[index]
    return <div key={band.key} data-index={index} ref={start === undefined ? undefined : virtualizer.measureElement}
      className="aiws-card-band" data-common={band.common || undefined}
      style={start === undefined ? undefined : { position: 'absolute', top: 0, width: '100%', transform: `translateY(${start - layout.margin}px)` }}>
      {band.date !== undefined && <b className="aiws-card-date"><CardValue row={band.groups[0].rows[0]} field={card.date} base={props.base} fallback={t('aiworkspace.map.unplanned')} /></b>}
      {band.groups.map(group => {
        const grouped = card.mode === 'grouped'
        const expanded = !grouped || !folded.has(group.key)
        if (!expanded && !group.first) return null
        const depth = group.rows[0].tree?.depth
        return <div key={group.key} className="aiws-card-stack"
          style={depth ? { '--aiws-tree-depth': depth } as CSSProperties : undefined}>
          {grouped && group.first && <button className="aiws-card-group" type="button" data-testid="aiws-card-group" aria-expanded={expanded}
            onClick={() => onFoldGroup?.(group.key, expanded)}>
            <span><CardValue field={card.group} row={group.rows[0]} fallback={t('aiworkspace.data.value.notSet')} /></span>
            <span>{group.count}</span>{expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          </button>}
          {expanded && group.rows.map(row => <Card key={row.record_id} {...props} card={card} rendered={rendered.get(row.record_id)} row={row} route={routes.get(row.record_id)} photo={photos?.get(row.record_id)?.[0]} lines={[]} shift={null} style={{}} colors={colors} />)}
        </div>
      })}
    </div>
  }
  return <div ref={scrollRef} className="aiws-table-scroll aiws-mapped-cards" data-mode={card.mode} data-reading={outer || undefined}
    style={outer || props.maxHeight === null ? undefined : { maxHeight: props.maxHeight }} data-testid={`aiws-table-scroll-${tableId}`} role="list" aria-label={t('aiworkspace.table.layout.cards')}>
    {styles}
    {items ? <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>{items.map(item => bandAt(item.index, item.start))}</div> :
      bands.map((_, index) => bandAt(index))}
  </div>
}
