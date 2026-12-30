/* The standard table editor's model (UI 框架 PRD §7.3): what a write of one value is, the columns a view shows, the
 * personal presentation, the conditions of a filter and the shape a value takes in an input control. Shared by the
 * grid, the cards, the record form and the field manager. */

import { isRelative, recordRefId } from 'buckyos'
import { datedCellOps, readTreeSnapshot, treeNodes } from './tree'
import type { CapturedAnchor } from '../../anchors/registry'
import type { FieldDef, FilterNode, Json, Operation, QueryRow, SortSpec } from '../../api/types'
import { aiwsT } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import type { TablePager } from '../tablePager'
import { relativeShown, type RelBase } from '../reldates'
import { UNSET, editText, emptyInput, formatValue, operatorsFor, parseInput, SORTABLE, type Input, type ValueDef } from '../values'

/** The display modes of the table editor (Table 内核与扩展 TODO E3): each draws the rows of the same view — the same
 * filter, order, selection and rights — its own way. `needs`: what the shown fields must have for the mode to be
 * offered (a board groups by a select field). A Block that asks for a mode this build does not have, or one its table
 * cannot give, is shown as the grid. */
export const TABLE_LAYOUTS = [
  { id: 'grid', label: 'aiworkspace.table.gridLabel' },
  { id: 'cards', label: 'aiworkspace.table.layout.cards' },
  { id: 'board', label: 'aiworkspace.table.layout.board', needs: 'select' },
] as const
export type TableLayout = (typeof TABLE_LAYOUTS)[number]['id']

export function isTableLayout(value: unknown): value is TableLayout {
  return TABLE_LAYOUTS.some((mode) => mode.id === value)
}

/** The modes a view of these shown fields can take; a tree is not laid out as a board. */
export function layoutsFor(fields: readonly FieldDef[], tree: boolean): TableLayout[] {
  return TABLE_LAYOUTS.filter((mode) => !('needs' in mode) || (!tree && fields.some((field) => field.type === mode.needs))).map((mode) => mode.id)
}
/** Ctrl/⌘C. */
export const isCopyKey = (event: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }): boolean =>
  (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'c'
/** Where the editor sits (§7.1): a Block's box, a data-mode tab, a phone's whole screen. */
export type TableEditorSize = 'embedded' | 'tab' | 'fullscreen'

export const DEFAULT_WIDTH = 150
/** The three column widths a phone chooses from (§7.3, "列宽在字段管理里选窄、中、宽"). */
export const WIDTHS = { narrow: 100, medium: 150, wide: 240 } as const
export type WidthPreset = keyof typeof WIDTHS
export const MIN_WIDTH = 60
export const MAX_WIDTH = 640

export function widthPreset(width: number): WidthPreset | null {
  return (Object.keys(WIDTHS) as WidthPreset[]).find((key) => WIDTHS[key] === width) ?? null
}

export function cellEditId(sourceId: string, recordId: string, fieldId: string) {
  return `cell:${sourceId}:${recordId}:${fieldId}`
}

export function writeOperation(sourceId: string, field: FieldDef, recordId: string, value: Input, rev: number): Operation {
  const input = value === UNSET ? emptyInput(field) : value
  return input === UNSET
    ? { op: 'table.unset_values', source_id: sourceId, values: [{ record_id: recordId, field_id: field.field_id, expect: { rev } }] }
    : { op: 'table.set_values', source_id: sourceId, field_type_revs: { [field.field_id]: field.type_rev }, values: [{ record_id: recordId, field_id: field.field_id, value: input, expect: { rev } }] }
}

/** The field a record is called by: the table's title field, else its first text field, else its first field. */
export function titleFieldOf(fields: readonly FieldDef[], titleFieldId: string | undefined): FieldDef | undefined {
  return fields.find((field) => field.field_id === titleFieldId) ?? fields.find((field) => field.type === 'text') ?? fields[0]
}

/** What a record is called: its title field's value, or `fallback`. */
export function recordTitle(titleField: FieldDef | undefined, row: QueryRow | undefined, fallback: string): string {
  const text = titleField && row ? formatValue(titleField, row.values[titleField.field_id]) : ''
  return text || fallback
}

/** A value as a cell shows it. `base`: the table's base date as this reader has it. `short` (a phone's cell, a card):
 * a relative date shows one of its two halves, the day it computes to when there is one. */
export function shownValue(def: ValueDef, value: Json | undefined, base?: RelBase | null, short = false): string {
  return (short ? relativeShown(def.type, value, base, true) : null) ?? formatValue(def, value, base)
}

/** One value written (or cleared with `UNSET`) from the grid; the loaded row shows it once the service accepts it. */
export async function writeCell(store: WorkspaceStore, pager: TablePager | undefined, sourceId: string, field: FieldDef, recordId: string, input: Input, baseRev: number) {
  const operations = [writeOperation(sourceId, field, recordId, input, baseRev)]
  const dated = pager?.datedTree
  const partition = pager?.partition
  if (partition?.field_id === field.field_id) return false
  const value = input === UNSET ? null : input
  let preconditions: unknown[] | undefined
  try {
    if (dated && (field.field_id === dated.dateField || field.field_id === dated.decl.parent_field)) {
      const snapshot = await readTreeSnapshot(store.session, sourceId, partition)
      preconditions = snapshot.preconditions
      const nodes = treeNodes(snapshot.rows, dated.decl, sourceId)
      operations.push(...datedCellOps({ ...dated, partition, sourceId, nodes }, recordId, field.field_id, value))
    } else if (partition) {
      const ref = field.ref_table === sourceId ? recordRefId(value, sourceId) : null
      const ids = ref && ref !== recordId ? [recordId, ref] : [recordId]
      preconditions = await Promise.all(ids.map(async record_id => {
        const row = pager.loaded().find(r => r.record_id === record_id) ??
          (await store.session.read<QueryRow>(sourceId, { kind: 'table_record', record_id })).content
        const field_id = partition.field_id
        if (row.values[field_id] !== partition.value) throw new Error(aiwsT('aiworkspace.datasource.contacts.changed'))
        return { target: { entity_id: sourceId, selector: { kind: 'table_cell', record_id, field_id } }, expect: { rev: row.revs[field_id] ?? 0 } }
      }))
    }
  } catch (error) {
    store.notify('error', error instanceof Error ? error.message : String(error))
    return false
  }
  const outcome = await store.submit({
    editId: cellEditId(sourceId, recordId, field.field_id), label: `${field.name} · ${recordId}`, mine: input === UNSET ? null : input, hasMine: true,
    operations, preconditions,
  })
  if (outcome.status === 'accepted') pager?.patchLocal(recordId, field.field_id, input === UNSET ? undefined : input, outcome.seq)
  return outcome.status === 'accepted' || outcome.status === 'saved_locally'
}

/** The same day or instant (a concrete instant may be spelled in several ways). */
export function sameDateValue(a: Json | undefined | null, b: Json | undefined | null): boolean {
  if ((a ?? null) === (b ?? null)) return true
  if (typeof a !== 'string' || typeof b !== 'string') return false
  const instant = (text: string) => (text.includes('T') && !isRelative(text) ? new Date(text).getTime() : Number.NaN)
  return instant(a) === instant(b)
}

/** What commenting on one cell anchors to. */
export function cellAnchor(sourceId: string, field: FieldDef, row: QueryRow): CapturedAnchor {
  const label = `${field.name} · ${row.record_id}`
  const exact = Array.from(formatValue(field, row.values[field.field_id])).slice(0, 200).join('')
  return {
    target: { entity_id: sourceId, selector: { kind: 'table_cell', record_id: row.record_id, field_id: field.field_id } },
    context: exact.trim() ? { quote: { exact }, label } : { label },
    label,
  }
}

/** A stable colour per option (eight soft tones). */
export function toneOf(id: string): string {
  let h = 0
  for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) >>> 0
  return String(h % 8)
}

// ---- columns

export interface Column { field: FieldDef; width: number }
/** Every field in the order the view lists them, shown or not (the field manager's list). */
export interface ColumnEntry { field: FieldDef; shown: boolean; width: number }

/** A Block's explicit column list (`payload.fields`): listed = shown, in that order; none listed = every field. */
export function blockColumns(fields: readonly FieldDef[], listed: readonly { field_id: string; width?: number }[] | undefined): ColumnEntry[] {
  if (!listed || listed.length === 0) return fields.map((field) => ({ field, shown: true, width: DEFAULT_WIDTH }))
  const byId = new Map(fields.map((field) => [field.field_id, field]))
  const out: ColumnEntry[] = listed.flatMap((item) => { const field = byId.get(item.field_id); return field ? [{ field, shown: true, width: item.width ?? DEFAULT_WIDTH }] : [] })
  for (const field of fields) if (!listed.some((item) => item.field_id === field.field_id)) out.push({ field, shown: false, width: DEFAULT_WIDTH })
  return out
}

/** The table without a Block: this person's order, hidden fields and widths (user work state); new fields show at the end. */
export interface PersonalColumns { order?: string[]; hidden?: string[]; widths?: Record<string, number> }

export function personalColumns(fields: readonly FieldDef[], view: PersonalColumns): ColumnEntry[] {
  const order = view.order ?? []
  const rank = (id: string) => { const i = order.indexOf(id); return i < 0 ? order.length : i }
  return [...fields]
    .map((field, index) => ({ field, index }))
    .sort((a, b) => rank(a.field.field_id) - rank(b.field.field_id) || a.index - b.index)
    .map(({ field }) => ({ field, shown: !(view.hidden ?? []).includes(field.field_id), width: view.widths?.[field.field_id] ?? DEFAULT_WIDTH }))
}

/** The explicit list a Block stores for these entries. */
export function listedOf(entries: readonly ColumnEntry[]): { field_id: string; width?: number }[] {
  return entries.filter((entry) => entry.shown).map((entry) => (entry.width === DEFAULT_WIDTH ? { field_id: entry.field.field_id } : { field_id: entry.field.field_id, width: entry.width }))
}

export function personalOf(entries: readonly ColumnEntry[]): PersonalColumns {
  const widths: Record<string, number> = {}
  for (const entry of entries) if (entry.width !== DEFAULT_WIDTH) widths[entry.field.field_id] = entry.width
  return { order: entries.map((entry) => entry.field.field_id), hidden: entries.filter((entry) => !entry.shown).map((entry) => entry.field.field_id), widths }
}

export function moveEntry<T>(list: readonly T[], from: number, to: number): T[] {
  const next = [...list]
  const [item] = next.splice(from, 1)
  next.splice(Math.max(0, Math.min(next.length, to)), 0, item)
  return next
}

// ---- conditions

export interface SessionView { filter: FilterNode | null; sorts: SortSpec[] | null }

export function recordSearch(core: WorkspaceStore['core'], fields: readonly FieldDef[], text: string): FilterNode | null {
  const term = text.trim()
  if (!term || !fields.length) return null
  const args: FilterNode[] = []
  for (const field of fields) {
    const { field_id, type } = field
    if (type === 'text') {
      args.push({ op: 'cmp', field_id, operator: 'contains', value: term })
    } else if (type === 'select' || type === 'multi_select') {
      const ids = field.options?.filter(option => option.label.includes(term)).map(option => option.option_id)
      if (ids?.length) args.push({ op: 'cmp', field_id, operator: type === 'select' ? 'in' : 'has_any', value: ids })
    } else {
      let value: Json = term
      if (type === 'boolean') {
        if (term === aiwsT('aiworkspace.common.yes') || term === 'true') value = true
        else if (term === aiwsT('aiworkspace.common.no') || term === 'false') value = false
        else continue
      } else if (type === 'number' || type === 'currency' || type === 'datetime') {
        const parsed = parseInput(field, term)
        if (!parsed.ok || parsed.value === UNSET) continue
        value = parsed.value
      }
      const { name, scale, currency, ref_purpose, ref_table } = field
      const def = { field_id, name, type, scale, currency, ref_purpose, ref_table }
      try { core.normalize_value_in(JSON.stringify(def), JSON.stringify(value), true) } catch { continue }
      args.push({ op: 'cmp', field_id, operator: 'eq', value })
    }
  }
  if (!args.length) return { op: 'and', args: ['is_empty', 'is_not_empty'].map(operator => ({ op: 'cmp', field_id: fields[0].field_id, operator })) }
  return args.length === 1 ? args[0] : { op: 'or', args }
}

export type Condition = Extract<FilterNode, { op: 'cmp' }>

export function personalView(view: SessionView, fields: readonly FieldDef[]): SessionView {
  if (!view.filter && !view.sorts) return view
  const byId = new Map(fields.map(field => [field.field_id, field]))
  function clean(node: FilterNode | null): FilterNode | null {
    if (!node) return null
    if (node.op === 'cmp') {
      const field = byId.get(node.field_id)
      if (!field) return null
      const op = operatorsFor(field.type).find(o => o.id === node.operator)
      if (!op || (op.needsValue && node.value == null)) return null
      if (field.type === 'select' && typeof node.value === 'string' && !field.options?.some(o => o.option_id === node.value)) return null
      return node
    }
    if (node.op === 'not') {
      const arg = clean(node.arg)
      return arg && { op: 'not', arg }
    }
    if (!Array.isArray(node.args) || !['or', 'and'].includes(node.op)) return null
    const args = node.args.map(clean).filter((arg): arg is FilterNode => arg !== null)
    return args.length < 2 ? args[0] ?? null : { op: node.op, args }
  }
  const sorts = Array.isArray(view.sorts) ? view.sorts.filter(sort => {
    const field = byId.get(sort?.field_id)
    return field && SORTABLE.has(field.type) && (sort.direction === 'asc' || sort.direction === 'desc')
  }) : []
  return { filter: clean(view.filter), sorts: sorts.length ? sorts : null }
}

/** The conditions of a filter combined by "and"; a filter of another shape is one opaque condition (null). */
export function conditionsOf(filter: FilterNode | null | undefined): (Condition | null)[] {
  if (!filter) return []
  if (filter.op === 'cmp') return [filter]
  if (filter.op === 'and') return filter.args.flatMap((arg) => (arg.op === 'and' ? conditionsOf(arg) : [arg.op === 'cmp' ? arg : null]))
  return [null]
}

export function filterOf(conditions: readonly FilterNode[]): FilterNode | null {
  if (conditions.length === 0) return null
  return conditions.length === 1 ? conditions[0] : { op: 'and', args: [...conditions] }
}

/** The filter without its `index`-th "and" condition. */
export function withoutCondition(filter: FilterNode, index: number): FilterNode | null {
  if (filter.op !== 'and') return null
  const flat: FilterNode[] = []
  const walk = (node: FilterNode) => { if (node.op === 'and') node.args.forEach(walk); else flat.push(node) }
  walk(filter)
  return filterOf(flat.filter((_, i) => i !== index))
}

// ---- a value in an input control

/** What a control holds: text for the typed kinds and single choices, the chosen ids for a multiple choice. */
export type Raw = string | string[]

export function rawOf(def: ValueDef, value: Json | undefined): Raw {
  if (def.type === 'multi_select') return Array.isArray(value) ? value.map(String) : []
  if (def.type === 'boolean') return value === true ? 'true' : value === false ? 'false' : ''
  if (def.type === 'object_ref') return value == null ? '' : JSON.stringify(value)
  if (def.type === 'select') return typeof value === 'string' ? value : ''
  return editText(def, value)
}

export function sameRaw(a: Raw, b: Raw): boolean {
  if (Array.isArray(a) || Array.isArray(b)) return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((x) => b.includes(x))
  return a === b
}

/** Control → wire value (shape only, the core validates), or the text of an input that cannot even be shaped. */
export function inputOf(def: ValueDef, raw: Raw): { ok: true; value: Input } | { ok: false; error: string } {
  if (raw.length === 0) return { ok: true, value: emptyInput(def) }
  if (Array.isArray(raw)) return { ok: true, value: raw }
  if (def.type === 'object_ref') return { ok: true, value: JSON.parse(raw) as Json }
  if (def.type === 'boolean') return { ok: true, value: raw === '' ? UNSET : raw === 'true' }
  if (def.type === 'select') return { ok: true, value: raw === '' ? UNSET : raw }
  return parseInput(def, raw)
}

export function isEmptyRaw(raw: Raw): boolean {
  return Array.isArray(raw) ? raw.length === 0 : raw.trim() === ''
}

/** One condition in words: `负责人 等于 林`, `预算 为空`. */
export function conditionText(fields: readonly FieldDef[], condition: Condition, base?: RelBase | null): string {
  const field = fields.find((item) => item.field_id === condition.field_id)
  const operator = field ? operatorsFor(field.type).find((item) => item.id === condition.operator) : undefined
  const value = condition.value === undefined ? '' : field
    ? (formatValue(field, condition.value, base))
    : JSON.stringify(condition.value)
  return [field?.name ?? condition.field_id, operator?.label ?? condition.operator, value].filter(Boolean).join(' ')
}

export function sortText(fields: readonly FieldDef[], sort: SortSpec, t: (key: string, vars?: Record<string, string | number>) => string): string {
  const name = fields.find((item) => item.field_id === sort.field_id)?.name ?? sort.field_id
  return t(sort.direction === 'desc' ? 'aiworkspace.table.chip.sortDesc' : 'aiworkspace.table.chip.sortAsc', { field: name })
}
