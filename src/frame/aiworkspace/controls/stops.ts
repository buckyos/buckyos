export interface StopRow { record_id: string; values: Record<string, unknown>; tree?: { depth?: number; context?: boolean } }
const visitRoles = ['title', 'date', 'time', 'period', 'duration_min', 'order', 'route', 'place', 'location_text', 'choice', 'selected', 'tags', 'timezone'] as const
const roles = [...visitRoles,
  'origin', 'destination', 'exit_lat', 'exit_lon', 'kind', 'segment_kind', 'method', 'path', 'walk', 'walk_asset', 'audience', 'all_value',
  'group_ids', 'members', 'route_color', 'default_color', 'route_param', 'prepare_walks', 'order_label'] as const
export type StopField = typeof roles[number]
export type StopFields = Record<StopField, string> & { view_order?: boolean; method_modes?: Record<string, string>; period_hours?: Record<string, number> }
export const ITEM_FIELDS_SCHEMA = {
  type: 'object', additionalProperties: false,
  properties: {
    ...Object.fromEntries(['place', 'place_title', 'origin', 'destination', 'kind', 'segment_kind', 'stamp', 'date', 'time', 'duration', 'title', 'timezone', 'end_timezone'].map(k => [k, { type: 'string', minLength: 1 }])),
    checkin: { type: 'boolean' }, mine: { type: 'boolean' },
  },
}
export const STOP_FIELDS_SCHEMA = { type: 'object', properties: {
  ...Object.fromEntries(visitRoles.map(k => [k, { type: 'string', minLength: 1 }])),
  period_hours: { type: 'object', additionalProperties: { type: 'number', minimum: 0, maximum: 24 } },
} }

export const MAP_STOP_FIELDS_SCHEMA = { type: 'object', properties: {
  ...Object.fromEntries(roles.map(k => [k, { type: 'string', minLength: 1 }])),
  view_order: { type: 'boolean' },
  method_modes: { type: 'object', additionalProperties: { enum: ['driving', 'walking', 'bicycling', 'transit'] } },
  period_hours: STOP_FIELDS_SCHEMA.properties.period_hours,
} }

export function stopFields(config: unknown): StopFields {
  const field = config as Record<string, unknown> | null
  const result = {} as StopFields
  for (const role of roles) result[role] = textOf(field?.[role])
  if (field?.view_order === true) result.view_order = true
  const modes = field?.method_modes
  if (modes && typeof modes === 'object' && !Array.isArray(modes)) result.method_modes = Object.fromEntries(Object.entries(modes)
    .filter(([, mode]) => typeof mode === 'string'))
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

export function stopOrder(fields: StopFields, day: Day): (a: StopRow, b: StopRow) => number {
  if (fields.view_order) return () => 0
  const index = (row: StopRow) => day(textOf(row.values[fields.date])) ?? Infinity
  const time = (row: StopRow) => stopMinute(row, fields) ?? (fields.period_hours?.[textOf(row.values[fields.period])] ?? 24) * 60
  const order = (row: StopRow) => typeof row.values[fields.order] === 'number' ? Number(row.values[fields.order]) : Infinity
  return (a: StopRow, b: StopRow) => index(a) - index(b) || time(a) - time(b) || order(a) - order(b) ||
    (a.record_id === b.record_id ? 0 : a.record_id < b.record_id ? -1 : 1)
}

export function visibleStops<T extends StopRow>(rows: readonly T[]) {
  const seen = new Set<string>()
  return rows.filter(row => {
    if (row.tree?.context || seen.has(row.record_id)) return false
    seen.add(row.record_id)
    return true
  })
}

export function stopEndpoints(row: StopRow, fields: StopFields) {
  const values = row.values
  const segment = !!fields.segment_kind && values[fields.kind] === fields.segment_kind
  const start = values[fields.origin] ?? (segment ? undefined : values[fields.place])
  const end = values[fields.destination] ?? (segment ? undefined : start)
  return { start, end, segment }
}

export function shareScope(a: StopRow, b: StopRow, fields: StopFields) {
  if (!fields.audience) return true
  if (fields.all_value && (a.values[fields.audience] === fields.all_value || b.values[fields.audience] === fields.all_value)) return true
  return [fields.group_ids, fields.members].some(field => {
    const ids = new Set(strings(a.values[field]))
    return strings(b.values[field]).some(id => ids.has(id))
  })
}
