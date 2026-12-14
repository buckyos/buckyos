export interface StopRow { record_id: string; values: Record<string, unknown> }
const roles = ['title', 'date', 'time', 'period', 'duration_min', 'order', 'route', 'place', 'location_text', 'choice', 'selected', 'tags', 'timezone'] as const
export type StopField = typeof roles[number]
export type StopFields = Record<StopField, string> & { period_hours?: Record<string, number> }
export const ITEM_FIELDS_SCHEMA = {
  type: 'object', additionalProperties: false,
  properties: Object.fromEntries(['place', 'date', 'time', 'duration', 'title', 'timezone'].map(k => [k, { type: 'string', minLength: 1 }])),
}
export const STOP_FIELDS_SCHEMA = { type: 'object', properties: {
  ...Object.fromEntries(roles.map(k => [k, { type: 'string', minLength: 1 }])),
  period_hours: { type: 'object', additionalProperties: { type: 'number', minimum: 0, maximum: 24 } },
} }

export function stopFields(config: unknown): StopFields {
  const field = config as Record<string, unknown> | null
  const result = {} as StopFields
  for (const role of roles) result[role] = textOf(field?.[role])
  const times = field?.period_hours
  if (times && typeof times === 'object') result.period_hours = Object.fromEntries(Object.entries(times)
    .filter(([, h]) => typeof h === 'number' && h >= 0 && h <= 24))
  return result
}

export const textOf = (v: unknown) => typeof v === 'string' ? v.trim() : ''
export function recordAt(value: unknown, source: string) {
  const ref = value as { entity_id?: string; selector?: { kind?: string; record_id?: string } } | undefined
  return ref?.entity_id === source && ref?.selector?.kind === 'table_record' ? textOf(ref.selector.record_id) : ''
}

export function selectedStops<T extends StopRow>(rows: readonly T[], groups: readonly StopRow[], sourceId: string, choicesId: string, choiceField: string, selectedField: string): T[] {
  const chosen = new Map(groups.map(group => [group.record_id, recordAt(group.values[selectedField], sourceId)]))
  return rows.filter(row => {
    const choice = row.values[choiceField]
    return choice == null || chosen.get(recordAt(choice, choicesId)) === row.record_id
  })
}

export function strings(value: unknown): string[] {
  return (Array.isArray(value) ? value : [value]).map(textOf).filter(Boolean)
}

export const tagsOf = (value: unknown) => Array.isArray(value) ? strings(value) : textOf(value).split(/[\s,;\uFF0C\u3001]+/).filter(Boolean)

export function stopMinute(row: StopRow, fields: StopFields) {
  const time = textOf(row.values[fields.time])
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(time)) return null
  return Number(time.slice(0, 2)) * 60 + Number(time.slice(-2))
}

type Day = (date: string) => number | null

export function stopOrder(fields: StopFields, day: Day) {
  const index = (row: StopRow) => day(textOf(row.values[fields.date])) ?? Infinity
  const time = (row: StopRow) => stopMinute(row, fields) ?? (fields.period_hours?.[textOf(row.values[fields.period])] ?? 24) * 60
  const order = (row: StopRow) => typeof row.values[fields.order] === 'number' ? Number(row.values[fields.order]) : Infinity
  return (a: StopRow, b: StopRow) => index(a) - index(b) || time(a) - time(b) || order(a) - order(b) ||
    (a.record_id === b.record_id ? 0 : a.record_id < b.record_id ? -1 : 1)
}
