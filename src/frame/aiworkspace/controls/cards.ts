export const CARD_FIELDS = {
  title: ['text', 'select', 'person', 'object_ref'],
  date: ['date', 'datetime'],
  end_date: ['date', 'datetime'],
  time: ['text', 'datetime'],
  period: ['text', 'select'],
  place: ['text', 'object_ref'],
  location: ['text'],
  summary: ['text', 'number', 'decimal', 'currency', 'select', 'multi_select', 'person', 'object_ref'],
  group: ['text', 'number', 'date', 'boolean', 'select', 'multi_select', 'person', 'object_ref'],
  status: ['text', 'boolean', 'select', 'multi_select'],
  thumbnail: ['object_ref'],
  kind: ['select'],
  assignee: ['person'],
  paid: ['number', 'decimal', 'currency'],
  quote: ['number', 'decimal', 'currency'],
  currency: ['text', 'select'],
} as const

export type CardRole = keyof typeof CARD_FIELDS
/** How the records are laid out one after another. */
export type CardMode = 'timeline' | 'grouped' | 'summary'
/** What one record looks like (Table 内核与扩展 TODO E3.1): `compact` — text only, no picture is asked for; `media` — a
 * small 4:3 picture beside the text; `cover` — a 16:9 picture across the top, the text under it. Absent: the card as
 * it was before styles (a picture beside the text when the record has one). */
export const CARD_STYLES = ['compact', 'media', 'cover'] as const
export type CardStyle = (typeof CARD_STYLES)[number]
export type CardFamily = 'sans' | 'serif' | 'mono'
/** A value taken from the record: the case of the field's value (a select's option id, a boolean's `true` / `false`,
 * a text as it is), else `default`, else what the theme says. */
export type ByField<T> = { field_id: string; cases?: Record<string, T>; default?: T }
/** The look of a card, over the theme's: a colour is a `#rrggbb` value or `{ field_id }` — the colour of the option
 * the record has in that select field (a card never writes a colour per option itself); the rest is a fixed value or
 * one by the record's value. */
export type CardAppearance = Partial<Record<(typeof CARD_COLORS)[number], string | { field_id: string }>>
  & Partial<Record<(typeof CARD_FAMILIES)[number], CardFamily | ByField<CardFamily>>>
  & Partial<Record<keyof typeof CARD_NUMBERS, number | ByField<number>>>
export const CARD_COLORS = ['accent', 'primary', 'ink', 'card', 'border'] as const
export const CARD_FAMILIES = ['heading', 'body'] as const
/** The numeric look properties and the range the theme allows each (px). */
export const CARD_NUMBERS = { size: [12, 28], radius: [0, 32], spacing: [4, 32], shadow: [0, 20] } as const
/** One record's look: colours as the option or the configuration gives them (a theme colour name or `#rrggbb`). */
export type CardLook = Partial<Record<(typeof CARD_COLORS)[number], string>> & Partial<Record<(typeof CARD_FAMILIES)[number], CardFamily>>
  & Partial<Record<keyof typeof CARD_NUMBERS, number>>
export type CardRendererRef = { entity_id: string; version: 1; fields?: Record<string, string> }
type CardOptions = {
  renderer?: CardRendererRef
  mode: CardMode; common?: string; action?: 'open'; style?: CardStyle; appearance?: CardAppearance
  actions?: 'menu'; amount_position?: 'status'
}
export type CardConfig = Partial<Record<CardRole, string>> & CardOptions
type Field = { field_id: string; type: string; ref_purpose?: string; options?: readonly { option_id: string; color?: string }[] }
export type CardFields<F extends Field> = Partial<Record<CardRole, F>> & CardOptions & { title: F }
type Row = { record_id: string; values: Record<string, unknown>; tree?: unknown }
export const cardRoles = Object.keys(CARD_FIELDS) as CardRole[]

export function acceptsCardRole(role: CardRole, field: Field) {
  if (!(CARD_FIELDS[role] as readonly string[]).includes(field.type)) return false
  if (field.type !== 'object_ref') return true
  if (role === 'thumbnail') return !field.ref_purpose || field.ref_purpose === 'image'
  return field.ref_purpose === 'record'
}

export function isRendererRef(value: unknown): value is CardRendererRef {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false
  const { entity_id, version, fields } = value as CardRendererRef
  return typeof entity_id === 'string' && /^[a-z0-9][a-z0-9_-]{0,63}$/.test(entity_id) && version === 1 &&
    Object.keys(value).every(k => ['entity_id', 'version', 'fields'].includes(k)) &&
    (fields === undefined || (!!fields && typeof fields === 'object' && !Array.isArray(fields) &&
      Object.keys(fields).length <= 16 && Object.values(fields).every(v => typeof v === 'string' && !!v)))
}

export function cardFields<F extends Field>(config: unknown, visible: readonly F[], group?: { field: string; common: string }): CardFields<F> | null {
  const card = config as CardConfig | null
  if (!card || !['timeline', 'grouped', 'summary'].includes(card.mode)) return null
  const fields: Partial<Record<CardRole, F>> = {}
  for (const key of cardRoles) {
    const id = card[key] ?? (key === 'group' ? group?.field : undefined)
    const field = visible.find(f => f.field_id === id)
    if (field && acceptsCardRole(key, field)) fields[key] = field
  }
  if (!fields.title) return null
  const mode = card.mode === 'grouped' && !fields.group ? 'timeline' : card.mode
  const common = card.common ?? (fields.group?.field_id === group?.field ? group?.common : undefined)
  const appearance = card.appearance && typeof card.appearance === 'object' && !Array.isArray(card.appearance) ? card.appearance : undefined
  return { ...fields, title: fields.title, mode, ...(typeof common === 'string' && common ? { common } : {}), ...(card.action === 'open' ? { action: card.action } : {}),
    ...(mode === 'summary' && isRendererRef(card.renderer) ? { renderer: card.renderer } : {}),
    ...(mode === 'summary' && card.actions === 'menu' ? { actions: card.actions } : {}),
    ...(mode === 'summary' && card.amount_position === 'status' ? { amount_position: card.amount_position } : {}),
    ...((CARD_STYLES as readonly unknown[]).includes(card.style) ? { style: card.style } : {}), ...(appearance ? { appearance } : {}) }
}

const isFamily = (v: unknown): v is CardFamily => v === 'sans' || v === 'serif' || v === 'mono'
export const isHex = (v: unknown): v is string => typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v)

/** The case a record's value selects in a `ByField` mapping, or null: the field must be shown and be a select, a
 * boolean or a text. */
function caseKey(by: { field_id?: unknown }, row: Row, visible: readonly Field[]): string | null | undefined {
  const field = visible.find(f => f.field_id === by.field_id)
  if (!field) return undefined
  const value = row.values[field.field_id]
  if (field.type === 'boolean') return value === true ? 'true' : value === false ? 'false' : null
  if (field.type === 'select' || field.type === 'text') return typeof value === 'string' && value ? value : null
  return undefined
}

/** The look of one record's card (E3.1): each property of `appearance` that holds for this record — a fixed value, or
 * the record's case of a field. A mapping whose field is hidden, gone or of another type gives nothing, and so does a
 * value the property does not allow: the theme shows through. A cell's content is never a style value itself. */
export function cardLook(appearance: unknown, row: Row, visible: readonly Field[]): CardLook {
  const look: CardLook = {}
  if (!appearance || typeof appearance !== 'object' || Array.isArray(appearance)) return look
  const given = appearance as Record<string, unknown>
  const mapped = <T>(spec: unknown, allowed: (v: unknown) => v is T): T | undefined => {
    if (allowed(spec)) return spec
    if (!spec || typeof spec !== 'object' || Array.isArray(spec)) return undefined
    const by = spec as ByField<unknown>
    const key = caseKey(by, row, visible)
    if (key === undefined) return undefined
    const hit = key !== null && by.cases && Object.hasOwn(by.cases, key) ? by.cases[key] : undefined
    return allowed(hit) ? hit : allowed(by.default) ? by.default : undefined
  }
  for (const name of CARD_COLORS) {
    const spec = given[name]
    if (isHex(spec)) look[name] = spec
    else if (spec && typeof spec === 'object' && !Array.isArray(spec)) {
      const field = visible.find(f => f.field_id === (spec as { field_id?: unknown }).field_id)
      const color = field?.type === 'select' ? field.options?.find(o => o.option_id === row.values[field.field_id])?.color : undefined
      if (typeof color === 'string' && color) look[name] = color
    }
  }
  for (const name of CARD_FAMILIES) {
    const value = mapped(given[name], isFamily)
    if (value) look[name] = value
  }
  for (const [name, [min, max]] of Object.entries(CARD_NUMBERS) as [keyof typeof CARD_NUMBERS, readonly [number, number]][]) {
    const value = mapped(given[name], (v): v is number => typeof v === 'number' && Number.isFinite(v))
    if (value !== undefined) look[name] = Math.max(min, Math.min(max, value))
  }
  return look
}

/** The fields a plain card — a table without a card definition — shows under the title: the first three shown fields
 * of the record that have a value (`0` and `false` are values). */
export function plainCardLines<F extends { field_id: string }>(columns: readonly F[], row: Row, title?: string): F[] {
  const lines: F[] = []
  for (const column of columns) {
    if (column.field_id === title) continue
    const value = row.values[column.field_id]
    if (value === undefined || value === null || value === '' || (Array.isArray(value) && value.length === 0)) continue
    lines.push(column)
    if (lines.length === 3) break
  }
  return lines
}

function groupKey(value: unknown) {
  if (Array.isArray(value)) return value.length ? [...value].sort() : null
  if (value && typeof value === 'object') return (value as { selector?: { record_id?: string } }).selector?.record_id ?? null
  return value === '' ? null : value ?? null
}

export type CardBand<R extends Row> = {
  key: string
  date?: string
  common: boolean
  groups: { key: string; count: number; first: boolean; rows: R[] }[]
}

export function cardBands<R extends Row>(rows: readonly R[], fields: CardFields<Field>, singleDay: boolean, columns: 1 | 2): CardBand<R>[] {
  const bands: CardBand<R>[] = []
  const tree = !!rows[0]?.tree
  if (tree) columns = 1
  const grouped = !tree && fields.mode === 'grouped' && fields.group
  const dateId = !singleDay && fields.mode !== 'summary' && fields.date?.field_id
  let index = 0
  let lastDate: string | undefined
  while (index < rows.length) {
    const start = index
    const date = dateId ? String(rows[start].values[dateId] ?? '') : undefined
    const common = !!(grouped && fields.common && rows[start].values[grouped.field_id] === fields.common)
    const groups = new Map<string, R[]>()
    do {
      const row = rows[index]
      if (dateId && date !== String(row.values[dateId] ?? '')) break
      if (grouped && fields.common && common !== (row.values[grouped.field_id] === fields.common)) break
      const key = grouped ? JSON.stringify([grouped.field_id, date, groupKey(row.values[grouped.field_id])]) : row.record_id
      const group = groups.get(key) ?? []
      group.push(row)
      groups.set(key, group)
      index++
    } while (index < rows.length && (grouped || (fields.mode === 'summary' && index - start < columns)))
    const entries = [...groups]
    for (let n = 0; n < entries.length; n += columns) {
      const pair = entries.slice(n, n + columns)
      const size = Math.max(...pair.map(([, group]) => group.length))
      for (let offset = 0; offset < size; offset += 16) {
        const chunk = pair.flatMap(([key, group]) => group.length > offset ?
          [{ key, count: group.length, first: offset === 0, rows: group.slice(offset, offset + 16) }] : [])
        bands.push({ key: chunk[0].rows[0].record_id, date: date !== lastDate ? date : undefined, common, groups: chunk })
        lastDate = date
      }
    }
  }
  return bands
}

export type Rgb = readonly [number, number, number]

/** The WCAG contrast ratio of two sRGB colours (0–255 a channel). */
export function contrast(a: Rgb, b: Rgb): number {
  const luminance = (c: Rgb) => {
    const [r, g, bl] = c.map(v => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4 })
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl
  }
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x)
  return (hi + 0.05) / (lo + 0.05)
}

/** `look` with every colour that would not read replaced (E3.1): body text keeps 4.5∶1 against the card, the accent
 * and the link colour 3∶1. `theme`: the colours the card has without the look; `of`: a colour of the look as sRGB,
 * null when it is no colour. A text colour that fails goes back to the theme's; when that fails too (the look paints
 * the card), to black or white, whichever reads better. A card colour that is no colour is dropped. */
export function readableLook(look: CardLook, theme: { card: Rgb; ink: Rgb; accent: Rgb; primary: Rgb }, of: (color: string) => Rgb | null): CardLook {
  const out: CardLook = { ...look }
  const card = look.card ? of(look.card) : null
  if (look.card && !card) delete out.card
  const paper = card ?? theme.card
  const plain: Rgb = contrast([17, 17, 17], paper) >= contrast([255, 255, 255], paper) ? [17, 17, 17] : [255, 255, 255]
  for (const [name, least] of [['ink', 4.5], ['accent', 3], ['primary', 3]] as const) {
    const own = look[name] ? of(look[name]!) : null
    if (own && contrast(own, paper) >= least) continue
    delete out[name]
    if (contrast(theme[name], paper) < least) out[name] = plain[0] === 17 ? '#111111' : '#ffffff'
  }
  return out
}
