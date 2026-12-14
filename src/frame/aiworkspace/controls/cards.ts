export const CARD_FIELDS = {
  title: ['text', 'select', 'person', 'object_ref'],
  date: ['date', 'datetime'],
  time: ['text', 'datetime'],
  period: ['text', 'select'],
  place: ['text', 'object_ref'],
  location: ['text'],
  summary: ['text', 'number', 'decimal', 'currency', 'select', 'multi_select', 'person', 'object_ref'],
  group: ['text', 'number', 'date', 'boolean', 'select', 'multi_select', 'person', 'object_ref'],
  status: ['text', 'boolean', 'select', 'multi_select'],
  thumbnail: ['object_ref'],
} as const

export type CardRole = keyof typeof CARD_FIELDS
export type CardMode = 'timeline' | 'grouped' | 'summary'
export type CardConfig = Partial<Record<CardRole, string>> & { mode: CardMode; common?: string; action?: 'open' }
type Field = { field_id: string; type: string; ref_purpose?: string }
export type CardFields<F extends Field> = Partial<Record<CardRole, F>> & { title: F; mode: CardMode; common?: string; action?: 'open' }
type Row = { record_id: string; values: Record<string, unknown> }
export const cardRoles = Object.keys(CARD_FIELDS) as CardRole[]

export function acceptsCardRole(role: CardRole, field: Field) {
  if (!(CARD_FIELDS[role] as readonly string[]).includes(field.type)) return false
  if (field.type !== 'object_ref') return true
  if (role === 'thumbnail') return !field.ref_purpose || field.ref_purpose === 'image'
  return field.ref_purpose === 'record'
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
  return { ...fields, title: fields.title, mode, ...(typeof common === 'string' && common ? { common } : {}), ...(card.action === 'open' ? { action: card.action } : {}) }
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
  const grouped = fields.mode === 'grouped' && fields.group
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
