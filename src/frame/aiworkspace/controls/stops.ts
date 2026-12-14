export interface StopRow { record_id: string; values: Record<string, unknown> }
export type StopField = 'title' | 'date' | 'time' | 'period' | 'duration_min' | 'order' | 'route' | 'place' | 'location_text' | 'choice' | 'selected' | 'members' | 'audience' | 'tags' | 'timezone'
export type StopFields = Record<StopField, string>
export const STOP_FIELDS: StopFields = {
  title: 'title', date: 'date', time: 'time', period: 'period', duration_min: 'duration_min', order: 'order', route: 'route', place: 'place',
  location_text: 'location_text', choice: 'choice', selected: 'selected', members: 'members', audience: 'audience', tags: 'tags', timezone: 'start_tz',
}
export const STOP_FIELDS_SCHEMA = { type: 'object', properties: Object.fromEntries(Object.keys(STOP_FIELDS).map(k => [k, { type: 'string', minLength: 1 }])) }

export function stopFields(config: unknown): StopFields {
  const field = config as Record<string, unknown> | null
  const result = { ...STOP_FIELDS }
  for (const id of Object.keys(result) as StopField[]) {
    const value = field?.[id]
    if (typeof value === 'string' && value) result[id] = value
  }
  return result
}

export const textOf = (v: unknown) => typeof v === 'string' ? v.trim() : ''
export function recordAt(value: unknown, source: string) {
  const ref = value as { entity_id?: string; selector?: { kind?: string; record_id?: string } } | undefined
  return ref?.entity_id === source && ref?.selector?.kind === 'table_record' ? textOf(ref.selector.record_id) : ''
}

export function selectedStops<T extends StopRow>(rows: readonly T[], groups: readonly StopRow[], planId: string, choicesId: string, choiceField = 'choice', selectedField = 'selected'): T[] {
  const chosen = new Map(groups.map(group => [group.record_id, recordAt(group.values[selectedField], planId)]))
  return rows.filter(row => {
    const choice = row.values[choiceField]
    return choice == null || chosen.get(recordAt(choice, choicesId)) === row.record_id
  })
}

export function strings(value: unknown): string[] {
  return (Array.isArray(value) ? value : [value]).map(textOf).filter(Boolean)
}

export const tagsOf = (value: unknown) => Array.isArray(value) ? strings(value) : textOf(value).split(/[\s,;\uFF0C\u3001]+/).filter(Boolean)

const periods: Record<string, number> = { morning: 6, noon: 12, afternoon: 13, evening: 18, night: 22 }
export function stopMinute(row: StopRow, fields: StopFields) {
  const time = textOf(row.values[fields.time])
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(time)) return null
  return Number(time.slice(0, 2)) * 60 + Number(time.slice(-2))
}

type Day = (date: string) => number | null

export function stopOrder(fields: StopFields, day: Day) {
  const index = (row: StopRow) => day(textOf(row.values[fields.date])) ?? Infinity
  const time = (row: StopRow) => stopMinute(row, fields) ?? (periods[textOf(row.values[fields.period])] ?? 24) * 60
  const order = (row: StopRow) => typeof row.values[fields.order] === 'number' ? Number(row.values[fields.order]) : Infinity
  return (a: StopRow, b: StopRow) => index(a) - index(b) || time(a) - time(b) || order(a) - order(b) ||
    (a.record_id === b.record_id ? 0 : a.record_id < b.record_id ? -1 : 1)
}

export function lastDay(rows: readonly StopRow[], fields: StopFields, day: Day, endDate: string) {
  return rows.reduce((max, row) => Math.max(max, day(textOf(row.values[fields.date])) ?? 0), Math.max(0, day(endDate) ?? 0))
}

export type ScheduleGroup = { field: string; common: string }
export type ScheduleParams = { day: string; group: string; member: string; route: string; tag: string }

export function scheduleGroup(value: unknown): ScheduleGroup | undefined {
  const field = textOf((value as ScheduleGroup | null)?.field)
  const common = textOf((value as ScheduleGroup | null)?.common)
  return field && common ? { field, common } : undefined
}

export function scheduleGroups(rows: readonly StopRow[], group: ScheduleGroup, selected: string) {
  const names = rows.map(row => row.values[group.field]).filter((v): v is string => typeof v === 'string' && !!v.trim())
  return [...new Set([...names, selected])].filter(v => v && v !== group.common)
}

export function scheduleFilter(params: ScheduleParams, fields: StopFields, places: readonly StopRow[], group?: ScheduleGroup) {
  type Compare = { op: 'cmp'; field_id: string; operator: string; value?: string | string[] }
  const cmp = (field_id: string, operator: string, value?: string | string[]): Compare => ({ op: 'cmp', field_id, operator, ...(value === undefined ? {} : { value }) })
  const args: (Compare | { op: 'or'; args: Compare[] })[] = []
  if (params.day === 'none') args.push(cmp(fields.date, 'is_empty'))
  else if (params.day !== 'all') args.push(cmp(fields.date, 'eq', params.day))
  if (params.group) {
    if (!group) throw new Error('Missing schedule.group')
    args.push({ op: 'or', args: [cmp(group.field, 'eq', params.group), cmp(group.field, 'eq', group.common)] })
  }
  if (params.member) args.push({ op: 'or', args: [cmp(fields.audience, 'eq', 'all'), cmp(fields.members, 'eq', params.member)] })
  if (params.route) args.push(cmp(fields.route, 'eq', params.route))
  if (params.tag) args.push(cmp(fields.place, 'in', places.filter(p => tagsOf(p.values[fields.tags]).includes(params.tag)).map(p => p.record_id)))
  return args.length === 0 ? null : args.length === 1 ? args[0] : { op: 'and' as const, args }
}

export function currentStops<T extends StopRow>(rows: readonly T[], fields: StopFields, today: number | null, day: Day, now: number, at: (row: T) => number | null, person?: string) {
  const mine = rows.filter(row => {
    const audience = row.values[fields.audience]
    return !audience || audience === 'all' || (audience === 'members' && !!person && strings(row.values[fields.members]).includes(person))
  })
  const placed = mine.flatMap(row => {
    const n = day(textOf(row.values[fields.date]))
    return n === null ? [] : [{ row, n, time: at(row) }]
  }).sort((a, b) => a.n - b.n || (a.time ?? Infinity) - (b.time ?? Infinity))
  const nearest = placed.find(s => today === null || s.n >= today) ?? placed.at(-1)
  if (today === null || !nearest || nearest.n !== today) return { nearest: nearest?.n, current: [], next: [], vague: [] }
  const todayStops = placed.filter(s => s.n === today)
  const current = todayStops.filter(s => {
    const duration = s.row.values[fields.duration_min]
    return s.time !== null && s.time <= now && typeof duration === 'number' && now < s.time + duration * 60_000
  })
  const next = todayStops.find(s => s.time !== null && s.time > now)
  const last = todayStops.filter(s => s.time !== null && s.time <= now && !s.row.values[fields.duration_min]).at(-1)
  return {
    current: current.map(s => s.row),
    next: next ? todayStops.filter(s => s.time === next.time).map(s => s.row) : [],
    recent: last?.row,
    vague: todayStops.filter(s => s.time === null).map(s => s.row),
    nearest: placed.find(s => s.n > today)?.n,
  }
}
