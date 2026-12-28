/* eslint-disable react-refresh/only-export-components -- a Block definition with its renderers and formatter */
/* The `label` Block (05 标准库 “基础呈现”, 控件机制 TODO G1): one line (or a few) of text showing a constant — its title —
 * or a bound value, formatted for the reader (date, time, relative time, number …). It owns no second copy of the
 * value: bound to a Record (`config.prop`) or to a table cell (`config.record_id` + `config.field_id`), it reads the
 * data and shows what is there now. Its size is its text's within a width (a text view: `"auto"` inside a control).
 *
 * `LabelArt` is the same drawing without a Block around it: what data controls use for the labels they project from
 * records (G2, G7), without mounting a BlockHost for each one.
 *
 * A constant label of a PDF Frame's header or footer, or of a printed page, may hold page context values (打印 TODO §3.3):
 * `{page}`, `{pages}`, `{title}`, `{date}` are the page's (`PageContextValue`), samples while the frame is edited. */

import { useCallback, useContext, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type Ref } from 'react'
import { labelBackgroundImage, labelFontFamily, labelIcon, readLabelLook, type LabelLook } from '@controls/label'
import { recordRefId } from 'buckyos'
import { placeItem, PLACE_SCHEMA_ID, type NavStop } from '@controls/map'
import { PlaceLink, RecordRefDisplay, travelMode } from '../table/recordRefs'
import { Baseline, Hash, Tag, WrapText } from 'lucide-react'
import { fillPageContext } from '@print/page.ts'
import type { Json, RecordContent } from '../../api/types'
import { aiwsT, aiwsText } from '../../i18n'
import { useLoad, useStore, useVersion } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { PAGE_VALUES, PageContextValue, samplePageContext } from '../controls/pdfframe/context'
import { frameOfBlock, surfaceOf } from '../controls/pdfframe/model'
import { PAGE_VALUE_LABEL } from '../controls/pdfframe/labels'
import { relativeShown, type RelBase } from '../reldates'
import { consumeIntent, useIntent } from './editorToolbar'
import { labelAppearanceFields } from './labelFields'
import type { BlockDefinition, ConfigField, RenderContext } from './registry'

export const LABEL_VIEW = 'label'

export type LabelFormat = 'place' | 'text' | 'date' | 'date_short' | 'weekday' | 'weekday_short' | 'day' | 'month' | 'time' | 'datetime' | 'relative' | 'relative_day' | 'number' | 'percent' | 'duration' | 'countdown'

export type { LabelLook } from '@controls/label'

const FORMAT_LABEL: Partial<Record<LabelFormat, string>> = {
  place: 'aiworkspace.map.detail', text: 'aiworkspace.label.fmt.text', date: 'aiworkspace.label.fmt.date', date_short: 'aiworkspace.label.fmt.date_short', weekday: 'aiworkspace.label.fmt.weekday',
  day: 'aiworkspace.label.fmt.day', month: 'aiworkspace.label.fmt.month', time: 'aiworkspace.label.fmt.time', datetime: 'aiworkspace.label.fmt.datetime',
  relative: 'aiworkspace.label.fmt.relative', number: 'aiworkspace.label.fmt.number', percent: 'aiworkspace.label.fmt.percent', duration: 'aiworkspace.label.fmt.duration',
}
const FORMATS = Object.keys(FORMAT_LABEL) as LabelFormat[]

const dateOnly = (s: string) => /^\d{4}-\d{2}-\d{2}$/.test(s)
/** A date (`YYYY-MM-DD`) is a day on the reader's calendar, not an instant: shown without shifting it. */
function toDate(value: Json | undefined): { date: Date; dayOnly: boolean } | null {
  if (typeof value === 'number') return { date: new Date(value), dayOnly: false }
  if (typeof value !== 'string' || !value) return null
  if (dateOnly(value)) {
    const [y, m, d] = value.split('-').map(Number)
    return { date: new Date(y, m - 1, d), dayOnly: true }
  }
  const t = Date.parse(value)
  return Number.isFinite(t) ? { date: new Date(t), dayOnly: false } : null
}

const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()

/** A value as the reader reads it, in the app's language and the device's time zone. */
/** `relative_day` (a projected label of a data control): a day counted from a table's base date reads `D-3 · Mar 21`
 * with `opts.base` known and `D-3` without; `opts.short` shows one of the two. A concrete value reads as `relative`. */
export function formatLabelValue(value: Json | undefined, format: LabelFormat | string | undefined, now: number = Date.now(), opts?: { base?: RelBase | null; short?: boolean }): string {
  if (value === undefined || value === null) return ''
  const text = aiwsText()
  const locale = text.intl
  let f = (format ?? 'text') as LabelFormat
  if (f === 'relative_day') {
    const type = typeof value === 'string' && /T/.test(value.replace(/^D[+-]?\d+/, '')) ? 'datetime' : 'date'
    const shown = relativeShown(type, value, opts?.base, opts?.short)
    if (shown !== null) return shown
    f = 'relative'
  }
  if (f === 'number' || f === 'percent') {
    const n = typeof value === 'number' ? value : Number(value)
    if (!Number.isFinite(n)) return String(value)
    return f === 'percent' ? new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 }).format(n) : text.num(n)
  }
  if (f === 'duration') {
    const ms = typeof value === 'number' ? value : Number(value)
    if (!Number.isFinite(ms)) return String(value)
    const m = Math.round(Math.abs(ms) / 60_000)
    const h = Math.floor(m / 60)
    return h ? aiwsT('aiworkspace.label.durationHM', { h, m: m % 60 }) : aiwsT('aiworkspace.label.durationM', { m })
  }
  if (f === 'countdown') {
    // a remaining time to the second: m:ss, h:mm:ss
    const ms = typeof value === 'number' ? value : Number(value)
    if (!Number.isFinite(ms)) return String(value)
    const total = Math.max(0, Math.ceil(ms / 1000))
    const two = (n: number) => String(n).padStart(2, '0')
    const h = Math.floor(total / 3600)
    return h ? `${h}:${two(Math.floor(total / 60) % 60)}:${two(total % 60)}` : `${Math.floor(total / 60)}:${two(total % 60)}`
  }
  if (f === 'text' || f === 'place') return typeof value === 'object' ? JSON.stringify(value) : String(value)
  const at = toDate(value)
  if (!at) return String(value)
  const d = at.date
  switch (f) {
    case 'date': return new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'short', day: 'numeric' }).format(d)
    case 'date_short': return new Intl.DateTimeFormat(locale, { month: 'numeric', day: 'numeric' }).format(d)
    case 'weekday': return new Intl.DateTimeFormat(locale, { weekday: 'long' }).format(d)
    case 'weekday_short': return new Intl.DateTimeFormat(locale, { weekday: 'short' }).format(d)
    case 'day': return String(d.getDate())
    case 'month': return new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'long' }).format(d)
    case 'time': return at.dayOnly ? '' : new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' }).format(d)
    case 'datetime': return at.dayOnly ? new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'short', day: 'numeric' }).format(d) : new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }).format(d)
    case 'relative': {
      const days = Math.round((startOfDay(d) - startOfDay(new Date(now))) / 86_400_000)
      const rtf = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' })
      if (at.dayOnly || Math.abs(d.getTime() - now) >= 86_400_000) {
        if (Math.abs(days) < 7) return rtf.format(days, 'day')
        if (Math.abs(days) < 31) return rtf.format(Math.round(days / 7), 'week')
        return new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric' }).format(d)
      }
      const minutes = Math.round((d.getTime() - now) / 60_000)
      return Math.abs(minutes) < 60 ? rtf.format(minutes, 'minute') : rtf.format(Math.round(minutes / 60), 'hour')
    }
    default: return String(value)
  }
}

/** The CSS of a label's look. */
export function labelStyle(look: LabelLook): CSSProperties {
  const image = labelBackgroundImage(look.background_image)
  return {
    fontSize: look.font_size ?? 14,
    color: look.font_color && look.font_color !== 'auto' ? look.font_color : look.muted ? 'var(--cp-muted)' : undefined,
    fontWeight: look.weight === 'bold' ? 700 : look.weight === 'medium' ? 500 : look.weight === 'normal' ? 400 : undefined,
    fontStyle: look.italic ? 'italic' : undefined,
    textAlign: look.align ?? 'left',
    justifyContent: look.align === 'right' ? 'flex-end' : look.align === 'center' ? 'center' : 'flex-start',
    alignItems: look.valign === 'top' ? 'flex-start' : look.valign === 'bottom' ? 'flex-end' : 'center',
    fontFamily: labelFontFamily(look),
    backgroundColor: look.background_color === 'auto' || look.background_color === 'none' ? undefined : look.background_color,
    ...(image && { backgroundImage: `url(${JSON.stringify(image)})`, backgroundPosition: 'center', backgroundSize: 'cover', backgroundRepeat: 'no-repeat' }),
  }
}

interface LabelArtProps {
  text: ReactNode
  look: LabelLook
  className?: string
  style?: CSSProperties
  testId?: string
  title?: string
  ref?: Ref<HTMLSpanElement>
}

/** Shared display for a constant, a projected value, or a control's own formatted text. */
export function LabelArt({ text, look, className, style, testId, ref, ...attributes }: LabelArtProps) {
  const glyph = labelIcon(look)
  const icon = glyph && <span aria-hidden="true" className="aiws-label-icon">{glyph}</span>
  return (
    <span {...attributes} ref={ref} className={`aiws-label${look.wrap ? ' is-wrap' : ''}${className ? ` ${className}` : ''}`} style={{ ...labelStyle(look), ...style }} data-testid={testId}>
      {look.icon_position !== 'right' && icon}
      <span className="aiws-label-text" style={{ textDecoration: look.strike ? 'line-through' : undefined, WebkitLineClamp: look.wrap ? look.max_lines : undefined }}>{text}</span>
      {look.icon_position === 'right' && icon}
    </span>
  )
}

/** The value a bound label shows: a Record property, or a cell of a table record. */
function useBoundValue(context: RenderContext) {
  const store = useStore()
  const source = context.source
  const { prop, record_id, field_id } = context.payload.config ?? {}
  const version = useVersion(source ? `e:${source.entity_id}` : '')
  const key = JSON.stringify([version, source?.entity_id, source?.content_rev, prop, record_id, field_id])
  const load = useCallback(async (): Promise<{ key: string; value?: Json; place?: NavStop } | undefined> => {
    if (!source?.capabilities.includes('read') || source.deleted) return undefined
    if (source.type_id === 'buckyos.record' && typeof prop === 'string') {
      const read = await store.session.read<RecordContent>(source.entity_id)
      return { key, value: read.content.props[prop] }
    }
    if (source.type_id === 'buckyos.table-source' && typeof record_id === 'string' && typeof field_id === 'string') {
      const read = await store.session.read<{ values?: Record<string, Json> }>(source.entity_id, { kind: 'table_record', record_id })
      const values = read.content.values
      const place = source.schema_id === PLACE_SCHEMA_ID && values ? placeItem(record_id, values) : undefined
      return { key, value: values?.[field_id], place }
    }
    return undefined
  }, [store, source, prop, record_id, field_id, key])
  const loaded = useLoad(load)
  const data = source?.capabilities.includes('read') && !source.deleted && !loaded.error && loaded.data?.key === key ? loaded.data : undefined
  return { value: data?.value, place: data?.place, bound: Boolean(source) }
}

/** A constant text with its page context values filled: the printed page's, or samples in an edited PDF Frame. */
function usePageText(context: RenderContext, text: string): string {
  const store = useStore()
  const page = useContext(PageContextValue)
  if (!text.includes('{')) return text
  if (page) return fillPageContext(text, page)
  if (!frameOfBlock(store.outline, context.cell.entity_id)) return text
  return fillPageContext(text, samplePageContext(surfaceOf(store.outline, context.cell.entity_id)?.title))
}

function LabelStatic(context: RenderContext) {
  const { t } = useAiwsText()
  const config = context.payload.config ?? {}
  const { value, bound, place } = useBoundValue(context)
  const constant = usePageText(context, context.payload.title ?? '')
  const text = bound ? formatLabelValue(value, config.format as string | undefined) : constant
  const table = (value as { entity_id?: unknown })?.entity_id
  const mode = travelMode(config.travel_mode)
  const content = typeof table === 'string' && recordRefId(value, table)
    ? <RecordRefDisplay field={{ type: 'object_ref', ref_purpose: 'record', ref_table: table }} value={value} mode={mode} />
    : config.format === 'place' && text && (!bound || typeof value === 'string')
      ? <PlaceLink place={place ?? { address: text }} text={text} mode={mode} /> : text
  const empty = !content && context.mode === 'edit'
  return (
    <div className="aiws-label-block" data-testid={`aiws-label-${context.cell.entity_id}`}>
      <LabelArt text={empty ? t('aiworkspace.label.empty') : content} look={readLabelLook(config)} className={empty ? 'is-empty' : undefined} />
    </div>
  )
}

function saveTitle(context: RenderContext, store: ReturnType<typeof useStore>, next: string) {
  const before = context.payload.title ?? ''
  if (next === before) return
  const id = context.cell.entity_id
  const expect = { rev: context.keyRevs.title ?? 0 }
  const label = aiwsT('aiworkspace.blocks.edit.change', { label: aiwsT('aiworkspace.label.title'), value: next || aiwsT('aiworkspace.blocks.edit.cleared') })
  void store.submit({ editId: `key:${id}:title`, label, operations: [next
    ? { op: 'entity.set_keys', entity_id: id, keys: [{ key: 'title', value: [...next].slice(0, 256).join(''), expect }] }
    : { op: 'entity.unset_keys', entity_id: id, keys: [{ key: 'title', expect }] }] })
}

/** Typing replaces the constant text (a bound label shows its data: edit the data instead). */
function LabelEditor(context: RenderContext) {
  const { t } = useAiwsText()
  const store = useStore()
  const ref = useRef<HTMLSpanElement>(null)
  const closed = useRef(false)
  const intent = useIntent(context.cell.entity_id)
  const [started] = useState(() => (intent?.value.startsWith('type:') ? intent.value.slice(5) : null))
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    el.textContent = started ?? context.payload.title ?? ''
    el.focus()
    const range = document.createRange()
    range.selectNodeContents(el)
    range.collapse(false)
    window.getSelection()?.removeAllRanges()
    window.getSelection()?.addRange(range)
    if (intent) consumeIntent(store, context.cell.entity_id, intent)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  if (context.source) return <LabelStatic {...context} />
  const done = (save: boolean) => {
    if (closed.current) return
    closed.current = true
    if (save && ref.current) saveTitle(context, store, (ref.current.innerText ?? '').replace(/\n$/, ''))
    context.deactivateEditor()
  }
  const look = readLabelLook(context.payload.config)
  const input = (
    <span ref={ref} className="aiws-label-input" contentEditable="plaintext-only" suppressContentEditableWarning role="textbox"
      aria-label={t('aiworkspace.label.title')} aria-multiline="true" data-role="editor" data-testid={`aiws-label-edit-${context.cell.entity_id}`} data-placeholder={t('aiworkspace.label.empty')}
      onBlur={() => done(true)}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return
        if (event.key === 'Enter' && !event.shiftKey) { event.preventDefault(); done(true) }
        else if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); done(false) }
      }} />
  )
  return (
    <div className="aiws-label-block">
      <LabelArt look={look} className="is-editing" text={input} />
    </div>
  )
}

/** The label's look (its Cell configuration): the properties panel includes the full set and the toolbar offers quick edits. */
const labelFields = (): ConfigField[] => [
  ...labelAppearanceFields(),
  { key: 'wrap', id: 'label-wrap', label: aiwsT('aiworkspace.label.wrap'), kind: 'boolean', quick: true, icon: WrapText },
  { key: 'format', id: 'label-format', label: aiwsT('aiworkspace.label.format'), kind: 'select', quick: true, icon: Baseline, default: 'text', when: (context) => Boolean(context.source),
    options: FORMATS.map((f) => ({ value: f, label: aiwsT(FORMAT_LABEL[f]!) })) },
  // in a PDF Frame's header or footer: a page context value added at the end of the text
  { key: 'page_value', id: 'label-page-value', label: aiwsT('aiworkspace.pdfframe.insertValue'), kind: 'select', quick: true, icon: Hash,
    when: (context, store) => !context.source && frameOfBlock(store.outline, context.cell.entity_id) !== null, get: () => '',
    options: PAGE_VALUES.map((v) => ({ value: v, label: PAGE_VALUE_LABEL[v] })),
    ops: async (context, _store, value) => {
      if (!PAGE_VALUES.includes(value as never)) return []
      const before = context.payload.title ?? ''
      const gap = before && !/[\s\u3000-\u9fff\uff00-\uffef]$/.test(before) ? ' ' : ''
      const next = [...`${before}${gap}{${value as string}}`].slice(0, 256).join('')
      return [{ op: 'entity.set_keys', entity_id: context.cell.entity_id, keys: [{ key: 'title', value: next, expect: { rev: context.keyRevs.title ?? 0 } }] }]
    },
    editLabel: (value) => aiwsT('aiworkspace.pdfframe.inserted', { value: PAGE_VALUE_LABEL[value as keyof typeof PAGE_VALUE_LABEL] ?? String(value) }) },
]

export const labelDefinition: BlockDefinition = {
  type: LABEL_VIEW, version: 1, get title() { return aiwsT('aiworkspace.label.blockTitle') }, accepts: ['buckyos.record', 'buckyos.table-source'], allowNoSource: true, pureUi: true,
  defaultSize: { w: 160, h: 32 }, cost: { editor: false, html: false }, chrome: 'none', icon: Tag,
  Static: LabelStatic, Editor: LabelEditor,
  shape: 'rect',
  catalog: { group: 'text', get description() { return aiwsT('aiworkspace.label.description') }, needs: 'none', editAfterInsert: true },
  hover: () => [],
  get configFields() { return labelFields() },
  create: (args) => [{
    op: 'entity.create', entity_id: args.cellId, type_id: 'buckyos.cell', parent_id: args.parentId, order_key: args.orderKey, placement: args.placement,
    payload: { view: { type: LABEL_VIEW }, ...(args.title ? { title: args.title } : {}), ...(args.config ? { config: args.config } : {}) },
  }],
}
