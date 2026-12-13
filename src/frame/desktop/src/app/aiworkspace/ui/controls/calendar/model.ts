/* The official calendar control's model (控件机制 TODO §0.1, G2, G3, G6, G10): its view (day, week, month, agenda —
 * the instance's default and each person's own choice and date), the reader's calendar arithmetic (days on the
 * device's calendar, minutes of the day), the colours of the bound calendars and the templates events are projected
 * with (shape + label; Q1). Occurrences come from buckyos-websdk `calendarOccurrences` (one expansion for the control
 * and the Agent commands). An item written relative to its table's base date (`D-3`, `D0T09:15`; 待办与日历 TODO C1)
 * is placed where it computes to and carries the day as a tag; while the base date is unknown it is not placed but
 * listed apart (`Placed.pending`). */

import { AGENDA_TEMPLATE, BAR_TEMPLATE, BLOCK_TEMPLATE } from '@controls/schedule'
import { personStackWidth } from '@controls/projection'
import { selectedStops, stopFields, stopMinute, textOf } from '@controls/stops'
import type { RecordSnapshot } from '../data/records'
import { isTimeZone, resolveRelDate, resolveRelTimeMs, parseRelDate, parseRelTime, relativeText, type EventOccurrence } from 'buckyos'
import type { Json } from '../../../api/types'
import type { StatusScope } from '../../statusLook'

export { AGENDA_TEMPLATE, BAR_TEMPLATE, BLOCK_TEMPLATE }

export const CALENDAR_KIND = 'calendar'
/** The calendar tables it shows (a list binding), and the to-do tables whose due dates it shows (a list binding). */
export const EVENTS_BINDING = 'events'
export const TODO_BINDING = 'todo'
export const PLANS_BINDING = 'plans'

export type CalView = 'day' | 'week' | 'month' | 'agenda'
export const CAL_VIEWS: CalView[] = ['day', 'week', 'month', 'agenda']

export interface CalendarView extends Record<string, Json | undefined> {
  view: CalView
  /** The date the view shows (`YYYY-MM-DD`); absent: today. Personal only. */
  date?: string
  /** First day of the week, 0 Monday … 6 Sunday. */
  week_start: number
  /** The hour the time grid scrolls to. */
  day_start: number
  show_todo: boolean
  hidden?: string[]
}

export const CAL_VIEW_KEYS = ['view', 'date', 'week_start', 'day_start', 'show_todo', 'hidden'] as const

/** Languages whose calendars usually start the week on Sunday (the others: Monday). */
const SUNDAY_FIRST = new Set(['en', 'ja', 'ko', 'zh-TW'])

export function calendarDefaults(locale: string, phone: boolean): CalendarView {
  return { view: phone ? 'agenda' : 'week', week_start: SUNDAY_FIRST.has(locale) ? 6 : 0, day_start: 8, show_todo: true }
}

// ---- the reader's calendar (the device's time zone)

export const DAY_MS = 86_400_000
const pad = (n: number) => String(n).padStart(2, '0')

/** `YYYY-MM-DD` ↔ day number (days since 1970-01-01). */
export const dayOfDate = (date: string) => Math.floor(Date.UTC(+date.slice(0, 4), +date.slice(5, 7) - 1, +date.slice(8, 10)) / DAY_MS)
export function dateOfDay(day: number): string {
  const t = new Date(day * DAY_MS)
  return `${t.getUTCFullYear()}-${pad(t.getUTCMonth() + 1)}-${pad(t.getUTCDate())}`
}
/** The local day an instant falls on. */
export function localDayOf(ms: number): number {
  const d = new Date(ms)
  return Math.floor(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()) / DAY_MS)
}
/** Minutes since local midnight of `day` (may exceed 1440 or be negative). */
export function minuteOf(ms: number, day: number): number {
  return Math.round((ms - localMidnight(day)) / 60_000)
}
export function localMidnight(day: number): number {
  const t = new Date(day * DAY_MS)
  return new Date(t.getUTCFullYear(), t.getUTCMonth(), t.getUTCDate()).getTime()
}
/** The instant of a local wall clock. */
export function localInstant(day: number, minute: number): number {
  const t = new Date(day * DAY_MS)
  return new Date(t.getUTCFullYear(), t.getUTCMonth(), t.getUTCDate(), Math.floor(minute / 60), minute % 60).getTime()
}
export const todayDay = () => localDayOf(Date.now())
/** Weekday of a day number, 0 Monday. */
export const weekdayOf = (day: number) => (((day + 3) % 7) + 7) % 7
export function weekStartOf(day: number, weekStart: number): number {
  return day - ((weekdayOf(day) - weekStart + 7) % 7)
}

export interface CalRange {
  /** First and last day shown (inclusive). */
  first: number
  last: number
  /** Month view: weeks of the grid; the month the anchor is in. */
  weeks: number
  month?: { y: number; m: number }
}

export function rangeOf(view: CalView, anchor: number, weekStart: number): CalRange {
  switch (view) {
    case 'day': return { first: anchor, last: anchor, weeks: 1 }
    case 'week': { const first = weekStartOf(anchor, weekStart); return { first, last: first + 6, weeks: 1 } }
    case 'month': {
      const t = new Date(anchor * DAY_MS)
      const y = t.getUTCFullYear(), m = t.getUTCMonth() + 1
      const firstOfMonth = Math.floor(Date.UTC(y, m - 1, 1) / DAY_MS)
      const lastOfMonth = Math.floor(Date.UTC(y, m, 0) / DAY_MS)
      const first = weekStartOf(firstOfMonth, weekStart)
      const weeks = Math.ceil((lastOfMonth - first + 1) / 7)
      return { first, last: first + weeks * 7 - 1, weeks, month: { y, m } }
    }
    case 'agenda': return { first: anchor, last: anchor + 29, weeks: 1 }
  }
}

/** One step back / forward in a view. */
export function stepAnchor(view: CalView, anchor: number, dir: -1 | 1): number {
  if (view === 'day') return anchor + dir
  if (view === 'week') return anchor + dir * 7
  if (view === 'agenda') return anchor + dir * 30
  const t = new Date(anchor * DAY_MS)
  const y = t.getUTCFullYear(), m = t.getUTCMonth() + dir
  const days = new Date(Date.UTC(y, m + 1, 0)).getUTCDate()
  return Math.floor(Date.UTC(y, m, Math.min(t.getUTCDate(), days)) / DAY_MS)
}

// ---- occurrences on the reader's calendar

/** Where an occurrence sits: its local days (end inclusive) and, timed, minutes of its first and last day. */
export interface Placed {
  occ: EventOccurrence
  /** The calendar it belongs to (binding name). */
  calendar: string
  color: string
  startDay: number
  endDay: number
  allDay: boolean
  startMin: number
  endMin: number
  /** A to-do shown on its due date. */
  todo?: PlacedTodo
  plan?: { period: string; unscheduled: boolean }
  /** Placed by a value counted from its table's base date: the day as written (`D-3`). */
  rel?: string
  /** Not placed — its base date is not known: the day and the clock it is written for (all-day: −1), and the base
   * date it waits for (`RecordSnapshot.baseKey`). */
  pending?: { n: number; minute: number; base: string }
}

export interface PlacedTodo {
  recordId: string
  sourceId: string
  status: string
  statusLabel: string
  /** Done or not applicable: over. */
  closed: boolean
  /** The due date as stored (`2027-03-21`, `D-3`). */
  due: string
  assignee: string[]
  /** A subtask: its parent's title. */
  parentTitle: string | null
  look: StatusScope
}

/** `D<n>` of a relative date or time value (`D-3`, `D0T09:15+09:00`), or undefined. */
export function relDayTag(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined
  const n = parseRelDate(value)?.n ?? parseRelTime(value)?.n
  return n === undefined ? undefined : `D${n}`
}

/** An event that waits for its base date, as the list shows it: where it would sit is unknown. */
export function placePending(occ: EventOccurrence, calendar: string, color: string, base: string): Placed {
  const day = parseRelDate(occ.relStart!)?.n ?? parseRelTime(occ.relStart!)?.n ?? 0
  return { occ, calendar, color, startDay: 0, endDay: 0, allDay: occ.allDay, startMin: 0, endMin: 0, pending: { n: day, minute: occ.allDay ? -1 : parseRelTime(occ.relStart!)?.minute ?? 0, base } }
}

/** The waiting items in the order they are listed: by day, all-day first, then the clock as written. */
export function comparePending(a: Placed, b: Placed): number {
  return a.pending!.n - b.pending!.n || a.pending!.minute - b.pending!.minute || a.occ.id.localeCompare(b.occ.id)
}

/** When a waiting item is, as written: `D-3`, `D3 – D5`, `D0 09:15 – D0 10:15` (`short`, a list's time column: a
 * timed one by its start only). */
export function pendingWhen(p: Placed, short = false): string {
  if (p.plan?.unscheduled) return ''
  const start = relativeText(p.occ.relStart ?? '')
  const end = p.occ.relEnd && p.occ.relEnd !== p.occ.relStart ? relativeText(p.occ.relEnd) : null
  return end && (p.allDay || !short) ? `${start} – ${end}` : start
}

/** Timed events of a day or longer are drawn as bars with the all-day ones (as mainstream calendars do). */
export function place(occ: EventOccurrence, calendar: string, color: string): Placed {
  if (occ.allDay) {
    const s = dayOfDate(occ.startDate!), e = dayOfDate(occ.endDate!)
    return { occ, calendar, color, startDay: s, endDay: Math.max(s, e), allDay: true, startMin: 0, endMin: 1440 }
  }
  const s = localDayOf(occ.startMs!)
  const endMs = Math.max(occ.endMs!, occ.startMs!)
  // an event ending at midnight ends on the day before
  const e = Math.max(s, localDayOf(endMs - (endMs > occ.startMs! ? 1 : 0)))
  return { occ, calendar, color, startDay: s, endDay: e, allDay: false, startMin: minuteOf(occ.startMs!, s), endMin: minuteOf(endMs, e) }
}

export const isLong = (p: Placed) => p.allDay || p.endDay > p.startDay

// ---- colours

export const CALENDAR_COLORS = ['#2563eb', '#16a34a', '#d97706', '#db2777', '#7c3aed', '#0891b2', '#dc2626', '#4b5563']

/** Below these widths a bar keeps to the title (no faces, no parent's title) and a list row drops the parent's title. */
export const BAR_ROOMY = 132
const ROW_ROOMY = 420

/** How an item is painted: tentative events paler, cancelled ones struck, a selected one outlined. A due to-do is a
 * pale strip of its list's colour with its status icon (the status's own colour), its title as the status has it
 * (struck when done, dimmed when not applicable) and the people it is assigned to. `width` / `height`: of the box it
 * is drawn in (what fits depends on them). */
export function eventScope(p: Placed, opts: { selected: boolean; dragging: boolean; text: string; time: string; mode: 'bar' | 'block' | 'agenda'; height?: number; width?: number }) {
  const tentative = p.occ.status === 'tentative'
  const cancelled = p.occ.status === 'cancelled'
  const todo = p.todo
  const solid = !todo && opts.mode === 'bar' && (p.allDay || p.endDay > p.startDay)
  const h = opts.height ?? 0
  const w = opts.width ?? 0
  const bar = opts.mode === 'bar'
  // the day tag of a relative item, before the title
  const rel = p.rel ?? null
  const relW = rel ? Math.round(rel.length * (opts.mode === 'agenda' ? 6.6 : 6)) + 8 : 0
  const lead = todo ? 19 : !solid && bar ? 16 : bar ? 5 : 8
  const faces = todo && todo.assignee.length > 0 && (!bar || w >= BAR_ROOMY) ? todo.assignee : null
  const whoW = faces ? personStackWidth(faces.length, bar ? 16 : 20, 3) : 0
  const struck = todo ? todo.look.title_strike : cancelled
  const quiet = todo ? todo.look.title_color !== 'text' : cancelled
  // a subtask is named after its parent where there is room
  const under = todo?.parentTitle && w >= (bar ? BAR_ROOMY : ROW_ROOMY) ? `${todo.parentTitle} › ` : ''
  return {
    item: {
      color: p.color, title: p.occ.title ? `${under}${p.occ.title}` : null, text: `${under}${opts.text}`, time: (p.allDay && !p.pending && p.plan?.period) || opts.time,
      fill: todo ? `${todo.closed ? 'muted' : p.color}/0.14`
        : solid ? `${p.color}/${tentative ? '0.45' : '0.88'}` : opts.mode === 'block' ? `${p.color}/${tentative ? '0.10' : '0.16'}` : opts.selected ? `${p.color}/0.16` : 'none',
      stroke: opts.selected ? p.color : opts.mode === 'block' && tentative ? `${p.color}/0.5` : 'none',
      ink: solid ? '#ffffff' : quiet ? 'muted' : 'text', ink2: 'muted',
      opacity: opts.dragging ? 0.4 : cancelled ? 0.55 : 1,
      dot: !solid && bar && !todo ? true : null, pad: lead + (rel ? relW + 4 : 0),
      cancelled: struck,
      wrap: h > 34, title_h: h > 34 ? Math.max(16, h - 20) : h - 2, show_time: h > 34 ? true : null, time_y: Math.max(18, h - 18),
      resizable: opts.mode === 'block' && !todo && !p.plan ? true : null,
      row_fill: opts.selected ? 'selected' : 'none', title_ink: quiet ? 'muted' : 'text',
      rel, rel_w: relW, rel_x: lead, rel_y: Math.round((h - 16) / 2), rel_ink: solid ? '#ffffff' : p.color, rel_fill: solid ? '#ffffff/0.24' : `${p.color}/0.14`,
      title_x: (opts.mode === 'agenda' ? 126 : 8) + (rel ? relW + (opts.mode === 'agenda' ? 6 : 4) : 0),
      title_r: faces ? whoW + (bar ? 6 : 14) : bar ? 4 : 8,
      todo: todo ? true : null, status_svg: todo?.look.status_svg ?? null, status_image: todo?.look.status_image ?? null, status_color: todo?.look.status_color ?? null,
      icon_y: Math.round((h - 16) / 2), who_y: Math.round((h - 20) / 2), who_w: whoW, assignee: faces,
    },
  }
}

export function projectPlans(
  source: string, snap: RecordSnapshot, choices: readonly string[], snapshots: ReadonlyMap<string, RecordSnapshot>,
  config: Json | undefined, color: string, viewerTz: string,
): Placed[] {
  if (snap.loading || snap.error) return []
  const f = stopFields(config)
  const field = (id: string) => snap.fields.find(x => x.field_id === id)
  const choiceId = field(f.choice)?.ref_table
  const groups = choiceId && choices.includes(choiceId) ? snapshots.get(choiceId) : undefined
  const entries = selectedStops(snap.rows, groups && !groups.error && !groups.loading ? groups.rows : [], source, choiceId ?? '', f.choice, f.selected)
  const periods = new Map(field(f.period)?.options?.map(o => [o.option_id, o.label]))
  const result: Placed[] = []
  for (const row of entries) {
    const v = row.values
    const date = textOf(v[f.date])
    const periodId = textOf(v[f.period])
    const period = periods.get(periodId) ?? periodId
    const clock = stopMinute(row, f) === null ? '' : textOf(v[f.time])
    const title = textOf(v[f.title]) || row.record_id
    const resolved = resolveRelDate(date, { base: snap.base, viewerTz })
    const rel = relDayTag(date)
    const occ: EventOccurrence = {
      id: `plan:${row.record_id}@${source}`, row, title: !clock && period ? `${period} · ${title}` : title,
      status: null, allDay: !clock, ext: {}, recurring: false, override: false, agentWritten: false,
      relStart: rel && clock ? `${rel}T${clock}` : rel,
    }
    const plan = { period, unscheduled: !resolved && !rel }
    if (!resolved) {
      result.push({ ...placePending(occ, source, color, plan.unscheduled ? 'unscheduled' : snap.baseKey ?? source), plan })
      continue
    }
    if (clock) {
      const zone = textOf(v[f.timezone])
      const tz = zone && isTimeZone(zone) ? zone : snap.base?.tz
      const start = resolveRelTimeMs(`D0T${clock}`, { base: { date: resolved, tz }, viewerTz })
      if (start === null) continue
      const duration = v[f.duration_min]
      occ.startMs = start
      occ.endMs = start + (typeof duration === 'number' && duration > 0 && duration <= 525600 ? duration * 60_000 : 0)
      if (tz && tz !== viewerTz) occ.title = `${title} · ${clock} ${tz}`
    } else {
      occ.startDate = occ.endDate = resolved
    }
    result.push({ ...place(occ, source, color), plan, rel })
  }
  return result
}
