/* Table definitions a package or an author gives beside the data (Table 内核与扩展 TODO E1–E4): a record form, a
 * display (the fixed filter and order, the layout and the card of a table Block, the form and the values a new record
 * starts with), and the binding of a reusable definition — written against roles — to the fields of one table.
 *
 * The definitions of a table live in its `payload.config` (`forms`, `displays`, `form`: the default form; `layout`,
 * `card`: what a Block shows when it says nothing itself). A table Block is bound to a display explicitly: applying
 * one writes the display's filter, order and configuration into the Block (`displayPatch`), which every reader — the
 * service, a replica, an Agent — then reads as any Block's. Nothing here reads or writes records. */

import { acceptsCardRole, cardRoles, isHex, isRendererRef, type CardRole } from './cards.ts'

export type FieldLike = { field_id: string; type: string; name?: string; ref_purpose?: string; ref_table?: string; required?: boolean; options?: readonly { option_id: string }[] }
/** One entry of a form: a field, a set of fields one editor fills together (`map-point`: a latitude and a longitude),
 * or a titled group of entries. */
export type FormItem = string | { editor: string; fields: Record<string, string>; title?: string } | { group: string; fields: FormItem[] }
/** `fields`: what the form asks, in order; `create` / `edit` / `detail`: the entries of that use, when they differ. */
export interface FormDef {
  id: string; title?: string; schema_id?: string; fields: FormItem[]; create?: FormItem[]; edit?: FormItem[]; detail?: FormItem[]
  /** A record picker can suggest a title when the new record still has none. */
  prefill_title_from?: string
  person_source?: { field: string; source: { entity_id: string }; did: string; name: string }
  /** Optional owner-managed stamp for a place. Only files of the configured stamp directory can be assigned. */
  stamp?: { field: string; directory: { entity_id: string }; prompt?: string }
}
export interface DisplayDef {
  id: string; title?: string; schema_id?: string
  filter?: unknown; sorts?: { field_id: string; direction: 'asc' | 'desc' }[]
  /** What a reader's own choices do not replace: the filter stays (theirs is added to it), the order stays first. */
  fixed?: ('filter' | 'sorts')[]
  config?: { layout?: string; card?: Record<string, unknown>; tree_date_field?: string }
  form?: string
  /** The values a record added through this display starts with. Declared, never derived from the filter. */
  create_defaults?: Record<string, unknown>
}
type LocalRef = { entity_id: string }
export type CheckinPalette = {
  accent?: string; paper?: string; ink?: string
  stamp_inks?: Partial<Record<'classic' | 'ticket' | 'petal', string>>
}
export type CheckinStyle = {
  tz?: string
  notes?: Partial<Record<'arrive' | 'leave', string>>
  palette?: CheckinPalette
  motif?: LocalRef & { tint?: boolean }
  cover?: LocalRef
  media?: LocalRef
  timezone_source?: LocalRef & { selector: { kind: 'table_cell'; record_id: string; field_id: string } }
}
export type CheckinDefaults = CheckinStyle & { by_title?: Record<string, CheckinStyle> }
export interface TableDefs { layout?: string; card?: Record<string, unknown>; form?: string; forms?: FormDef[]; displays?: DisplayDef[]; checkin?: CheckinDefaults }
export type FormUse = 'create' | 'edit' | 'detail'

/** The editors a form may name, and the roles each fills. */
export const FORM_EDITORS: Record<string, { roles: Record<string, string[]> }> = {
  'map-point': { roles: { lat: ['number'], lon: ['number'] } },
}

const defs = (config: unknown): TableDefs => (config && typeof config === 'object' && !Array.isArray(config) ? config as TableDefs : {})
const list = <T>(value: unknown): T[] => (Array.isArray(value) ? value as T[] : [])
function validZone(value: string) {
  try { return new Intl.DateTimeFormat('en', { timeZone: value }).resolvedOptions().timeZone.length > 0 } catch { return false }
}

export function placeCheckin(tableConfig: unknown, title: unknown): CheckinStyle {
  const base = defs(tableConfig).checkin
  const name = typeof title === 'string' ? title.trim() : ''
  const places = base?.by_title
  const specific = name && places && Object.hasOwn(places, name) ? places[name] : undefined
  const style: CheckinStyle = {}
  const id = (v: unknown): v is string => typeof v === 'string' && v.trim().length > 0
  const local = (r?: LocalRef) => r && typeof r === 'object' && !('workspace_id' in r) && id(r.entity_id)
  for (const value of [base, specific]) {
    if (!value || typeof value !== 'object' || Array.isArray(value)) continue
    if (id(value.tz) && validZone(value.tz)) style.tz = value.tz
    const source = value.timezone_source
    const cell = source?.selector
    if (source && local(source) && cell?.kind === 'table_cell' && id(cell.record_id) && id(cell.field_id)) {
      style.timezone_source = { entity_id: source.entity_id, selector: { kind: cell.kind, record_id: cell.record_id, field_id: cell.field_id } }
    }
    for (const role of ['cover', 'media', 'motif'] as const) {
      const ref = value[role]
      if (ref && local(ref) && !('selector' in ref)) {
        style[role] = { entity_id: ref.entity_id, ...(role === 'motif' && value.motif?.tint === true ? { tint: true } : {}) }
      }
    }
    for (const kind of ['arrive', 'leave'] as const) {
      const note = value.notes?.[kind]
      if (typeof note === 'string') (style.notes ??= {})[kind] = note
    }
    for (const key of ['accent', 'paper', 'ink'] as const) {
      const color = value.palette?.[key]
      if (isHex(color)) (style.palette ??= {})[key] = color
    }
    for (const key of ['classic', 'ticket', 'petal'] as const) {
      const color = value.palette?.stamp_inks?.[key]
      if (isHex(color)) ((style.palette ??= {}).stamp_inks ??= {})[key] = color
    }
  }
  return style
}

/** The form of a record (E1's order): the one the entry names, else the Block's (`config.form`), else the table's
 * default; a name that no longer resolves falls through. Null: the generated form of every field. */
export function resolveForm(tableConfig: unknown, blockConfig?: unknown, entry?: string | null): FormDef | null {
  const forms = list<FormDef>(defs(tableConfig).forms)
  for (const id of [entry, defs(blockConfig).form, defs(tableConfig).form]) {
    const form = typeof id === 'string' ? forms.find(f => f.id === id) : undefined
    if (form && Array.isArray(form.fields)) return form
  }
  return null
}

export function resolveDisplay(tableConfig: unknown, id: unknown): DisplayDef | null {
  return typeof id === 'string' ? list<DisplayDef>(defs(tableConfig).displays).find(d => d.id === id) ?? null : null
}

export type FormEntry<F extends FieldLike> =
  | { kind: 'field'; field: F; group?: string }
  | { kind: 'editor'; editor: string; fields: Record<string, F>; title?: string; group?: string }
export interface FormPlan<F extends FieldLike> {
  entries: FormEntry<F>[]
  /** What the definition names that the table does not have (or has as another type): `{ item, reason }`. */
  problems: { item: string; reason: 'missing' | 'type' | 'editor' }[]
}

/** The entries of `form` for one use over the table's fields. A field the form leaves out is not shown — but a new
 * record still needs its required fields: those the form does not ask (and `given` does not provide, and that have no
 * default) are appended as plain inputs, so a form never makes a record impossible to add (E2). Without a form: every
 * field. `skip`: fields that are never asked (computed columns, a submitter, a tree's order key). */
export function formPlan<F extends FieldLike & { default?: unknown }>(form: FormDef | null, fields: readonly F[], use: FormUse, options: { skip?: (field: F) => boolean; given?: Record<string, unknown> } = {}): FormPlan<F> {
  const skip = options.skip ?? (() => false)
  const usable = fields.filter(f => !skip(f))
  if (!form) return { entries: usable.map(field => ({ kind: 'field', field })), problems: [] }
  const byId = new Map(fields.map(f => [f.field_id, f]))
  const entries: FormEntry<F>[] = []
  const problems: FormPlan<F>['problems'] = []
  const used = new Set<string>()
  const add = (items: readonly FormItem[], group?: string) => {
    for (const item of items) {
      if (typeof item === 'string') {
        const field = byId.get(item)
        if (!field) { problems.push({ item, reason: 'missing' }); continue }
        if (skip(field) || used.has(item)) continue
        used.add(item)
        entries.push({ kind: 'field', field, ...(group ? { group } : {}) })
      } else if (item && typeof item === 'object' && 'group' in item) {
        add(list<FormItem>(item.fields), String(item.group))
      } else if (item && typeof item === 'object' && 'editor' in item) {
        const editor = FORM_EDITORS[item.editor]
        const bound: Record<string, F> = {}
        let ok = Boolean(editor)
        if (!editor) problems.push({ item: item.editor, reason: 'editor' })
        for (const [role, types] of Object.entries(editor?.roles ?? {})) {
          const field = byId.get(item.fields?.[role])
          if (!field) { problems.push({ item: `${item.editor}.${role}`, reason: 'missing' }); ok = false }
          else if (!types.includes(field.type)) { problems.push({ item: `${item.editor}.${role}`, reason: 'type' }); ok = false }
          else bound[role] = field
        }
        const ids = Object.values(bound).map(f => f.field_id)
        if (ok && !ids.some(id => used.has(id)) && !Object.values(bound).some(skip)) {
          ids.forEach(id => used.add(id))
          entries.push({ kind: 'editor', editor: item.editor, fields: bound, ...(item.title ? { title: item.title } : {}), ...(group ? { group } : {}) })
        } else if (!ok) {
          // the editor cannot be used: its fields are still asked, one by one
          for (const id of Object.values(item.fields ?? {})) {
            const field = byId.get(id)
            if (field && !skip(field) && !used.has(id)) { used.add(id); entries.push({ kind: 'field', field, ...(group ? { group } : {}) }) }
          }
        }
      }
    }
  }
  add(list<FormItem>(form[use] ?? form.fields))
  if (use === 'create') {
    for (const field of usable) {
      if (field.required && !used.has(field.field_id) && field.default === undefined && !(options.given && field.field_id in options.given)) {
        used.add(field.field_id)
        entries.push({ kind: 'field', field })
      }
    }
  }
  return { entries, problems }
}

/** A reusable definition names roles instead of fields: `roles` says what each must be. */
export interface RoleSpec { types: string[]; required?: boolean; ref_purpose?: string; options?: string[] }
export interface RoleBinding { ok: boolean; fields: Record<string, string>; problems: { role: string; reason: 'unbound' | 'missing' | 'type' | 'options' | 'schema'; field_id?: string }[] }

/** Bind the roles of a definition to the fields of a table: `mapping` (role → field id) where given, a field with the
 * role's own id otherwise. A definition that requires a `schema_id` binds only to a table of it. A missing optional
 * role is left out (its part of the form or card is hidden); a missing required one is a problem naming the role. */
export function bindRoles(roles: Record<string, RoleSpec>, fields: readonly FieldLike[], mapping: Record<string, string> = {}, schema?: { required?: string; table?: string | null }): RoleBinding {
  const out: RoleBinding = { ok: true, fields: {}, problems: [] }
  if (schema?.required && schema.required !== schema.table) {
    out.ok = false
    out.problems.push({ role: '', reason: 'schema' })
  }
  for (const [role, spec] of Object.entries(roles)) {
    const id = mapping[role] ?? role
    const field = fields.find(f => f.field_id === id)
    let reason: RoleBinding['problems'][number]['reason'] | null = null
    if (!field) reason = role in mapping ? 'missing' : 'unbound'
    else if (!spec.types.includes(field.type) || (spec.ref_purpose && field.ref_purpose !== spec.ref_purpose)) reason = 'type'
    else if (spec.options && !spec.options.every(o => field.options?.some(x => x.option_id === o))) reason = 'options'
    if (!reason) { out.fields[role] = id; continue }
    if (spec.required || (field && reason !== 'unbound')) {
      out.problems.push({ role, reason, ...(field ? { field_id: id } : {}) })
      if (spec.required) out.ok = false
    }
  }
  return out
}

/** `value` with every role name that stands for a field replaced by the bound field id: `field_id` properties, the
 * keys of `create_defaults` and of an editor's `fields`, form entries, and the card's field roles. An unbound optional
 * role is dropped with what names it. */
export function bindDefinition<T extends FormDef | DisplayDef>(def: T, bound: Record<string, string>, roles: Record<string, RoleSpec>): T {
  const isRole = (name: unknown): name is string => typeof name === 'string' && Object.hasOwn(roles, name)
  const field = (name: unknown) => (isRole(name) ? bound[name] : typeof name === 'string' ? name : undefined)
  const items = (given: readonly FormItem[]): FormItem[] => given.flatMap((item): FormItem[] => {
    if (typeof item === 'string') { const id = field(item); return id ? [id] : [] }
    if ('group' in item) return [{ group: item.group, fields: items(list<FormItem>(item.fields)) }]
    const mapped = Object.fromEntries(Object.entries(item.fields).map(([role, name]) => [role, field(name)]))
    return Object.values(mapped).every(Boolean) ? [{ ...item, fields: mapped as Record<string, string> }] : []
  })
  const tree = (node: unknown): unknown => {
    if (Array.isArray(node)) return node.map(tree).filter(n => n !== undefined)
    if (!node || typeof node !== 'object') return node
    const o = node as Record<string, unknown>
    if ('field_id' in o) {
      const id = field(o.field_id)
      if (!id) return undefined
      return { ...Object.fromEntries(Object.entries(o).map(([k, v]) => [k, tree(v)])), field_id: id }
    }
    return Object.fromEntries(Object.entries(o).map(([k, v]) => [k, tree(v)]).filter(([, v]) => v !== undefined))
  }
  const out: Record<string, unknown> = { ...def }
  for (const key of ['fields', 'create', 'edit', 'detail'] as const) if (Array.isArray(out[key])) out[key] = items(out[key] as FormItem[])
  if (typeof out.prefill_title_from === 'string') {
    const source = field(out.prefill_title_from)
    if (source) out.prefill_title_from = source
    else delete out.prefill_title_from
  }
  if ('person_source' in def && def.person_source) {
    const target = field(def.person_source.field)
    if (target) out.person_source = { ...def.person_source, field: target }
    else delete out.person_source
  }
  if ('stamp' in def && def.stamp) {
    const target = field(def.stamp.field)
    if (target) out.stamp = { ...def.stamp, field: target }
    else delete out.stamp
  }
  if ('filter' in out) out.filter = tree(out.filter)
  if (Array.isArray(out.sorts)) out.sorts = tree(out.sorts)
  if (out.create_defaults && typeof out.create_defaults === 'object') {
    out.create_defaults = Object.fromEntries(Object.entries(out.create_defaults as Record<string, unknown>).flatMap(([name, v]) => { const id = field(name); return id ? [[id, v]] : [] }))
  }
  let config = out.config as DisplayDef['config'] | undefined
  if (config?.tree_date_field) {
    const id = field(config.tree_date_field)
    config = { ...config }
    if (id) config.tree_date_field = id
    else delete config.tree_date_field
    out.config = config
  }
  if (config?.card) {
    const card: Record<string, unknown> = {}
    for (const [key, v] of Object.entries(config.card)) {
      if (key === 'appearance') card[key] = tree(v)
      else if (key === 'renderer' && isRendererRef(v) && v.fields) {
        const fields = Object.fromEntries(Object.entries(v.fields).flatMap(([role, value]) => {
          const id = field(value)
          return id ? [[role, id]] : []
        }))
        card.renderer = { ...v, fields }
      } else if (!cardRoles.includes(key as CardRole)) card[key] = v
      else { const id = field(v); if (id) card[key] = id }
    }
    out.config = { ...config, card }
  }
  return out as T
}

/** What a display names that `fields` cannot give (E4: checked before the entry is offered): a field of its filter,
 * order, starting values or card that the table does not have, a select option that is not one of the field's. */
export function displayProblems(display: DisplayDef, fields: readonly FieldLike[]): string[] {
  const problems = new Set<string>()
  const field = (id: unknown) => {
    const found = typeof id === 'string' ? fields.find(f => f.field_id === id) : undefined
    if (!found) problems.add(String(id))
    return found
  }
  const option = (f: FieldLike | undefined, value: unknown) => {
    if (f?.type !== 'select') return
    for (const v of Array.isArray(value) ? value : [value]) {
      if (typeof v === 'string' && !v.startsWith('$') && !f.options?.some(o => o.option_id === v)) problems.add(`${f.field_id}=${v}`)
    }
  }
  const walk = (node: unknown) => {
    if (Array.isArray(node)) { node.forEach(walk); return }
    if (!node || typeof node !== 'object') return
    const o = node as Record<string, unknown>
    if (o.op === 'cmp') option(field(o.field_id), o.value)
    for (const key of ['args', 'arg', 'when']) if (key in o) walk(o[key])
  }
  walk(display.filter)
  const day = display.config?.tree_date_field
  if (day && field(day)?.type !== 'date') problems.add(day)
  for (const sort of display.sorts ?? []) field(sort.field_id)
  for (const [id, value] of Object.entries(display.create_defaults ?? {})) option(field(id), value)
  for (const [key, value] of Object.entries(display.config?.card ?? {})) {
    if (key === 'appearance' && value && typeof value === 'object') {
      for (const spec of Object.values(value)) if (spec && typeof spec === 'object' && 'field_id' in spec) field(spec.field_id)
    } else if (key === 'renderer' && isRendererRef(value)) {
      for (const id of Object.values(value.fields ?? {})) field(id)
    } else if (cardRoles.includes(key as CardRole)) {
      const target = field(value)
      if (target && !acceptsCardRole(key as CardRole, target)) problems.add(target.field_id)
    }
  }
  return [...problems]
}

/** What applying a display writes into a table Block: its filter and order, and — in the Block's `config` — the
 * layout and card it gives, its name, what is fixed, the form and the values a new record starts with. The rest of
 * the Block's configuration stays. */
export function displayPatch(display: DisplayDef, blockConfig: Record<string, unknown> = {}): { filter: unknown; sorts: unknown[]; config: Record<string, unknown> } {
  const config: Record<string, unknown> = { ...blockConfig, display: display.id }
  for (const key of ['layout', 'card', 'tree_date_field'] as const) {
    if (display.config?.[key] !== undefined) config[key] = display.config[key]
  }
  for (const [key, value] of [['fixed', display.fixed?.length ? display.fixed : undefined], ['form', display.form], ['create_defaults', display.create_defaults]] as const) {
    if (value === undefined) delete config[key]
    else config[key] = value
  }
  const day = config.tree_date_field
  const sorts = typeof day === 'string' && day ? [{ field_id: day, direction: 'asc' }] : display.sorts ?? []
  return { filter: display.filter ?? null, sorts, config }
}

/** The values a new record starts with (E2): what the caller prefills, over the display's `create_defaults`; the
 * field defaults are the service's. Only fields the table has and that may be written. */
export function createValues(fields: readonly FieldLike[], blockConfig: unknown, prefill: Record<string, unknown> = {}, skip: (field: FieldLike) => boolean = () => false): Record<string, unknown> {
  const declared = (blockConfig as { create_defaults?: Record<string, unknown> } | null)?.create_defaults
  const out: Record<string, unknown> = {}
  for (const source of [declared, prefill]) {
    if (!source || typeof source !== 'object') continue
    for (const [id, value] of Object.entries(source)) {
      const field = fields.find(f => f.field_id === id)
      if (field && !skip(field) && value !== undefined) out[id] = value
    }
  }
  return out
}

/** The reader's own order under a fixed one (E3): the fixed sorts stay first, in their order; the reader's follow,
 * without the fields the fixed ones already order. */
export function effectiveSorts<S extends { field_id: string }>(saved: readonly S[], personal: readonly S[] | null | undefined, fixed: unknown): S[] {
  if (!personal?.length) return [...saved]
  if (!Array.isArray(fixed) || !fixed.includes('sorts')) return [...personal]
  return [...saved, ...personal.filter(s => !saved.some(x => x.field_id === s.field_id))]
}

export interface BoardColumn<R> { key: string | null; rows: R[] }

/** The columns of a board (E3: a display mode that lays the same rows out by a field's value): one per option of the
 * select field, in the options' order, then one for the values that are no option (or none), when there are such
 * rows. The rows keep their order. */
export function boardColumns<R extends { values: Record<string, unknown> }>(rows: readonly R[], field: FieldLike): BoardColumn<R>[] {
  const columns: BoardColumn<R>[] = (field.options ?? []).map(o => ({ key: o.option_id, rows: [] }))
  const rest: R[] = []
  for (const row of rows) {
    const value = row.values[field.field_id]
    const column = typeof value === 'string' ? columns.find(c => c.key === value) : undefined
    if (column) column.rows.push(row)
    else rest.push(row)
  }
  if (rest.length || !columns.length) columns.push({ key: null, rows: rest })
  return columns
}

/** The field a board groups by: the Block's choice (`config.board.field`), else the card's status field, else the
 * first select field shown. */
export function boardField<F extends FieldLike>(config: unknown, visible: readonly F[]): F | undefined {
  const c = (config ?? {}) as { board?: { field?: string }; card?: { status?: string } }
  const select = (id: unknown) => visible.find(f => f.field_id === id && f.type === 'select')
  return select(c.board?.field) ?? select(c.card?.status) ?? visible.find(f => f.type === 'select')
}

/** A latitude and a longitude typed as one value (E5): both or neither, WGS 84 (−90…90, −180…180), zero is a place. */
export type PointInput = { ok: true; point: { lat: number; lon: number } | null } | { ok: false; reason: 'both' | 'number' | 'range' }
export function parsePoint(lat: string, lon: string): PointInput {
  const [a, b] = [lat.trim(), lon.trim()]
  if (!a && !b) return { ok: true, point: null }
  if (!a || !b) return { ok: false, reason: 'both' }
  const [y, x] = [Number(a), Number(b)]
  if (!Number.isFinite(y) || !Number.isFinite(x)) return { ok: false, reason: 'number' }
  if (y < -90 || y > 90 || x < -180 || x > 180) return { ok: false, reason: 'range' }
  return { ok: true, point: { lat: y, lon: x } }
}

export function parsePointPaste(text: string): { lat: number; lon: number } | null | undefined {
  const parts = text.split(/[,，]/, 3).map(value => value.trim())
  if (parts.length > 2 || parts.some(value => !/^[+-]?(?:\d+(?:\.\d*)?|\.\d+)$/.test(value))) return null
  if (parts.length === 1) return undefined
  const parsed = parsePoint(parts[0], parts[1])
  return parsed.ok ? parsed.point : null
}

/** A stored pair as the two inputs show it; one coordinate without the other (older data) is shown as it is, to be
 * completed. Six decimals: about a tenth of a metre. */
export function pointText(lat: unknown, lon: unknown): { lat: string; lon: string; half: boolean } {
  const text = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? String(Math.round(v * 1e6) / 1e6) : '')
  const out = { lat: text(lat), lon: text(lon) }
  return { ...out, half: Boolean(out.lat) !== Boolean(out.lon) }
}

/** A form asks its host for a value some control can give (E5): a point of a map, a record of a table. The answer
 * goes to the draft that asked and to nothing else; `id` tells a late answer from the one awaited. */
export interface ValueRequest {
  id: string
  kind: 'geo-point' | 'record'
  /** The fields the answer fills: `{ lat, lon }` for a point, `{ ref }` for a record. */
  field: { source_id: string; record_id?: string; fields: Record<string, string> }
  /** A record request: the table the record must be of. */
  ref_table?: string
  initial?: unknown
  /** The control asked to answer (a placed Map); absent: the host opens a picker of its own. */
  target?: string
}

/** Whether `answer` is the one `pending` waits for: a closed, replaced or older request takes none. */
export function answers(pending: ValueRequest | null, answer: { id: string }): boolean {
  return pending !== null && pending.id === answer.id
}
