/* eslint-disable react-refresh/only-export-components -- the forms with their draft helpers */
/* The calendar's forms (控件机制 TODO G5, G10): quick create (type a title, Enter), the full event form (title, all
 * day, start / end, repeat, location, colour, reminders, which calendar) and the repeat editor — the choices of a
 * mainstream calendar's "repeat" menu, and "custom": every n days / weeks on given days / months on a day or the n-th
 * (last) weekday / years, ending never, on a date or after n times. The forms only collect; the control turns the
 * result into operations (buckyos-websdk aiws_schedule).
 *
 * In a calendar table with a base date (待办与日历 TODO C3, R4) an event may be written relative to it: one switch
 * for the event — "specific date | relative to departure" — because its two ends are written the same way; the
 * relative side is a day counted from the base date (minus, the number, plus) and a clock for a timed event, with what
 * it means under it, and the base date can be set right there while it is not decided. Switching with a known base
 * date keeps the day: relative to specific is "fix to that date", the other way "make relative". */

import { useMemo, useState } from 'react'
import { ChevronLeft, ChevronRight, Minus, Plus } from 'lucide-react'
import {
  REL_MAX, compareRelative, describeRRule, formatRRule, formatRelDate, formatRelTime, parseRRule, parseRelDate, parseRelTime, recurrencePresets, shiftRelative, toConcrete, toRelative,
  type RRule, type RelBase,
} from 'buckyos'
import { aiwsText, sdkLocale } from '../../../i18n'
import { useAiwsText } from '../../../useAiwsText'
import { BaseDateForm } from '../../RelDateEditor'
import { baseName, relativeMeaning } from '../../reldates'
import { CALENDAR_COLORS, dateOfDay, dayOfDate, localDayOf, localInstant, minuteOf } from './model'

export interface EventDraft {
  title: string
  allDay: boolean
  startDate: string
  endDate: string
  /** Minutes of the day (timed). */
  startMin: number
  endMin: number
  rrule: string | null
  location: string
  color: string | null
  reminders: number[]
  calendar: string
  /** The times as written relative to the table's base date (`D3` / `D5`, `D0T09:15` / `D0T10:15`); null: the
   * concrete ones above. */
  rel: { start: string; end: string } | null
}

const pad = (n: number) => String(n).padStart(2, '0')
export const hhmm = (min: number) => `${pad(Math.floor(min / 60) % 24)}:${pad(min % 60)}`
const parseHHMM = (s: string) => { const m = /^(\d{1,2}):(\d{2})$/.exec(s); return m ? Math.min(23, +m[1]) * 60 + Math.min(59, +m[2]) : null }

/** The language dates are formatted in (the text's, for Intl). */
export const locale = (): string => aiwsText().intl

/** A draft's times as instants (timed) or dates (all-day). */
export function draftTimes(d: EventDraft): { allDay: true; startDate: string; endDate: string } | { allDay: false; start: string; end: string } {
  if (d.rel) return d.allDay ? { allDay: true, startDate: d.rel.start, endDate: d.rel.end } : { allDay: false, start: d.rel.start, end: d.rel.end }
  if (d.allDay) return { allDay: true, startDate: d.startDate, endDate: d.endDate < d.startDate ? d.startDate : d.endDate }
  const s = localInstant(dayOfDate(d.startDate), d.startMin)
  let e = localInstant(dayOfDate(d.endDate), d.endMin)
  if (e < s) e = s + 30 * 60_000
  return { allDay: false, start: new Date(s).toISOString(), end: new Date(e).toISOString() }
}

/** A draft from an event's values. One written relative to its base date keeps that writing (`rel`); its concrete
 * fields are what it computes to, or today while the base date is not known. */
export function draftOf(values: { title: string; allDay: boolean; startMs?: number; endMs?: number; startDate?: string; endDate?: string; relStart?: string; relEnd?: string; ext: Record<string, unknown> }, calendar: string): EventDraft {
  const ext = values.ext
  const reminders = Array.isArray(ext.reminders) ? ext.reminders.map((r) => (r && typeof r === 'object' ? Number((r as { before_min?: unknown }).before_min) : NaN)).filter((n) => Number.isFinite(n)) : []
  const rel = values.relStart ? { start: values.relStart, end: values.relEnd ?? (values.allDay ? values.relStart : shiftRelative(values.relStart, 0, 60) ?? values.relStart) } : null
  const base = { title: values.title, rrule: typeof ext.rrule === 'string' ? ext.rrule : null, location: typeof ext.location === 'string' ? ext.location : '', color: typeof ext.color === 'string' ? ext.color : null, reminders, calendar, rel }
  const today = dateOfDay(localDayOf(Date.now()))
  if (values.allDay) return { ...base, allDay: true, startDate: values.startDate ?? today, endDate: values.endDate ?? values.startDate ?? today, startMin: 9 * 60, endMin: 10 * 60 }
  if (values.startMs === undefined || values.endMs === undefined) return { ...base, allDay: false, startDate: today, endDate: today, startMin: 9 * 60, endMin: 10 * 60 }
  const sd = localDayOf(values.startMs), ed = localDayOf(values.endMs)
  return { ...base, allDay: false, startDate: dateOfDay(sd), endDate: dateOfDay(ed), startMin: minuteOf(values.startMs, sd), endMin: minuteOf(values.endMs, ed) }
}

// ---- an event written relative to its table's base date

type RelKind = 'date' | 'datetime'

/** A relative value's day and clock (a date has no clock); null when it is not one. */
function relParts(value: string): { n: number; minute: number | null; offset: number | null } | null {
  const d = parseRelDate(value)
  if (d) return { n: d.n, minute: null, offset: null }
  const t = parseRelTime(value)
  return t ? { n: t.n, minute: t.minute, offset: t.offset } : null
}
const relValue = (kind: RelKind, n: number, minute: number, offset: number | null) => (kind === 'date' ? formatRelDate({ n }) : formatRelTime({ n, minute, offset }))

/** The pair written the other way for "all day" turned on or off: the days stay. */
function relAs(allDay: boolean, rel: { start: string; end: string }): { start: string; end: string } {
  const s = relParts(rel.start) ?? { n: 0, minute: null, offset: null }, e = relParts(rel.end) ?? s
  return allDay
    ? { start: relValue('date', s.n, 0, null), end: relValue('date', Math.max(s.n, e.n), 0, null) }
    : { start: relValue('datetime', s.n, s.minute ?? 9 * 60, s.offset), end: relValue('datetime', e.n, e.minute ?? (e.n === s.n ? 10 * 60 : 9 * 60), e.offset) }
}

/** The draft's concrete times as the relative pair they are with this base date, or from D0 when it is not known. */
function relFromConcrete(d: EventDraft, base: RelBase): { start: string; end: string } {
  const reader = { base }
  if (d.allDay) {
    const s = toRelative('date', d.startDate, reader), e = toRelative('date', d.endDate, reader)
    if (s && e) return { start: s, end: e }
    return { start: 'D0', end: formatRelDate({ n: Math.min(REL_MAX, Math.max(0, dayOfDate(d.endDate) - dayOfDate(d.startDate))) }) }
  }
  const times = draftTimes({ ...d, rel: null }) as { start: string; end: string }
  const s = toRelative('datetime', times.start, reader), e = toRelative('datetime', times.end, reader)
  if (s && e) return { start: s, end: e }
  const span = Math.min(REL_MAX, Math.max(0, dayOfDate(d.endDate) - dayOfDate(d.startDate)))
  return { start: formatRelTime({ n: 0, minute: d.startMin, offset: null }), end: formatRelTime({ n: span, minute: d.endMin, offset: null }) }
}

/** The relative pair as concrete draft fields (known base date); null when it cannot be computed. */
function concreteFromRel(d: EventDraft, base: RelBase): Partial<EventDraft> | null {
  if (!d.rel) return null
  const reader = { base }
  if (d.allDay) {
    const s = toConcrete('date', d.rel.start, reader), e = toConcrete('date', d.rel.end, reader)
    return s && e ? { startDate: s, endDate: e } : null
  }
  const s = toConcrete('datetime', d.rel.start, reader), e = toConcrete('datetime', d.rel.end, reader)
  if (!s || !e) return null
  const sd = localDayOf(Date.parse(s)), ed = localDayOf(Date.parse(e))
  return { startDate: dateOfDay(sd), endDate: dateOfDay(ed), startMin: minuteOf(Date.parse(s), sd), endMin: minuteOf(Date.parse(e), ed) }
}

/** One end of a relative event: minus, `D` and the number of days, plus, and the clock of a timed one. `onChange`
 * gets the value, or null while what is typed is no day. */
function RelPoint({ kind, value, label, testId, onChange }: { kind: RelKind; value: string; label: string; testId: string; onChange: (value: string | null) => void }) {
  const { t } = useAiwsText()
  const parts = relParts(value) ?? { n: 0, minute: null, offset: null }
  const [days, setDays] = useState(String(parts.n))
  // what is typed stays while it is no number; otherwise the value decides (the other end may have moved this one)
  const typed = /^[+-]?\d+$/.test(days.trim()) && Math.abs(Number(days)) <= REL_MAX ? Number(days) : null
  const shown = typed === null || typed === parts.n ? days : String(parts.n)
  const minute = parts.minute ?? 9 * 60
  const emit = (n: number, m: number) => onChange(relValue(kind, n + 0, m, parts.offset))
  const setN = (text: string) => {
    const clean = text.replace(/^\s*[dD]/, '')
    setDays(clean)
    const n = /^[+-]?\d+$/.test(clean.trim()) ? Number(clean) : NaN
    if (Number.isInteger(n) && Math.abs(n) <= REL_MAX) emit(n, minute); else onChange(null)
  }
  const step = (by: number) => {
    const n = (typed ?? parts.n) + by
    if (Math.abs(n) > REL_MAX) return
    setDays(String(n))
    emit(n, minute)
  }
  const offset = parts.offset === null ? null : parts.offset === 0 ? 'UTC' : `${parts.offset < 0 ? '-' : '+'}${pad(Math.floor(Math.abs(parts.offset) / 60))}:${pad(Math.abs(parts.offset) % 60)}`
  return (
    <span className="aiws-reldate-row aiws-cal-relpoint" data-testid={testId}>
      <button type="button" className="aiws-reldate-step" aria-label={t('aiworkspace.reldate.earlier')} title={t('aiworkspace.reldate.earlier')} data-testid={`${testId}-minus`} onClick={() => step(-1)}><Minus size={14} aria-hidden="true" /></button>
      <label className="aiws-reldate-days">
        <span aria-hidden="true">D</span>
        <input type="text" inputMode="numeric" value={shown} aria-label={label} spellCheck={false} autoComplete="off" data-testid={`${testId}-days`} onChange={(e) => setN(e.target.value)} />
      </label>
      <button type="button" className="aiws-reldate-step" aria-label={t('aiworkspace.reldate.later')} title={t('aiworkspace.reldate.later')} data-testid={`${testId}-plus`} onClick={() => step(1)}><Plus size={14} aria-hidden="true" /></button>
      {kind === 'datetime' && <input type="time" step={300} value={hhmm(minute)} aria-label={t('aiworkspace.reldate.time')} data-testid={`${testId}-time`}
        onChange={(e) => { const m = parseHHMM(e.target.value); if (m !== null) emit(typed ?? parts.n, m) }} />}
      {offset && <span className="aiws-dc-note">{offset}</span>}
    </span>
  )
}

const REMINDER_CHOICES = [0, 5, 10, 15, 30, 60, 120, 1440, 2880, 10080]

export function reminderLabel(min: number): string {
  const { t } = aiwsText()
  if (min === 0) return t('aiworkspace.calendar.reminder.atStart')
  if (min % 10080 === 0) return t('aiworkspace.calendar.reminder.weeks', { count: min / 10080 })
  if (min % 1440 === 0) return t('aiworkspace.calendar.reminder.days', { count: min / 1440 })
  if (min % 60 === 0) return t('aiworkspace.calendar.reminder.hours', { count: min / 60 })
  return t('aiworkspace.calendar.reminder.minutes', { n: min })
}

/** The full form. `calendars`: the bound calendars a new event may go to. `baseOf`: a calendar table's base date as
 * this reader has it (null: the table has none — its events are concrete). */
export function EventForm({ initial, calendars, isNew, disabled, baseOf, onSave, onCancel }: {
  initial: EventDraft; calendars: { id: string; label: string; color: string }[]; isNew: boolean; disabled: string | null
  baseOf: (calendar: string) => { base: RelBase | null; sourceId: string | null }
  onSave: (draft: EventDraft) => void; onCancel: () => void
}) {
  const { intl, t } = useAiwsText()
  const [d, setD] = useState(initial)
  const set = (patch: Partial<EventDraft>) => setD((x) => ({ ...x, ...patch }))
  const [custom, setCustom] = useState(false)
  const [relBad, setRelBad] = useState<{ start?: boolean; end?: boolean }>({})
  const [settingBase, setSettingBase] = useState(false)
  const presets = useMemo(() => recurrencePresets(d.startDate, sdkLocale(intl)), [d.startDate, intl])
  const preset = presets.find((p) => p.rrule === d.rrule)
  const ruleText = useMemo(() => { try { return d.rrule ? describeRRule(parseRRule(d.rrule), sdkLocale(intl)) : null } catch { return null } }, [d.rrule, intl])
  const { base, sourceId: baseSource } = baseOf(d.calendar)
  const rel = base ? d.rel : null
  const kind: RelKind = d.allDay ? 'date' : 'datetime'
  const relOrder = rel ? compareRelative(kind, rel.start, rel.end, { base }) : null
  const valid = d.title.trim() !== '' && (rel
    ? !relBad.start && !relBad.end && relOrder !== null && relOrder <= 0
    : d.allDay ? d.endDate >= d.startDate : `${d.endDate}${hhmm(d.endMin)}` >= `${d.startDate}${hhmm(d.startMin)}`)
  const name = baseName(base)
  const setRelative = (on: boolean) => {
    if (!base || on === Boolean(rel)) return
    setRelBad({})
    // with a known base date the day goes along, written the other way
    if (on) set({ rel: relFromConcrete(d, base), rrule: null })
    else set({ rel: null, ...(base.date ? concreteFromRel(d, base) : null) })
  }
  const setRelStart = (value: string | null) => {
    setRelBad((bad) => ({ ...bad, start: value === null }))
    if (value === null || !rel) return
    // the end moves with the start (the length is kept)
    const a = relParts(rel.start), b = relParts(value)
    const end = a && b ? shiftRelative(rel.end, b.n - a.n, (b.minute ?? 0) - (a.minute ?? 0)) : null
    set({ rel: { start: value, end: end ?? rel.end } })
  }
  const setRelEnd = (value: string | null) => {
    setRelBad((bad) => ({ ...bad, end: value === null }))
    if (value !== null && rel) set({ rel: { start: rel.start, end: value } })
  }
  const save = () => { if (valid && !disabled) onSave({ ...d, rel, rrule: rel ? null : d.rrule }) }
  return (
    <form className="aiws-ctl-form" data-testid="aiws-cal-form" onSubmit={(e) => { e.preventDefault(); save() }}>
      <input className="aiws-ctl-form-title" autoFocus={isNew} value={d.title} placeholder={t('aiworkspace.calendar.titlePlaceholder')} aria-label={t('aiworkspace.calendar.field.title')}
        data-testid="aiws-cal-form-title" onChange={(e) => set({ title: e.target.value })} />
      <label className="aiws-ctl-form-row">
        <span>{t('aiworkspace.calendar.field.allDay')}</span>
        <span><input type="checkbox" checked={d.allDay} data-testid="aiws-cal-form-allday" onChange={(e) => { setRelBad({}); set({ allDay: e.target.checked, ...(rel ? { rel: relAs(e.target.checked, rel) } : null) }) }} /></span>
      </label>
      {base && (
        <div className="aiws-ctl-form-row">
          <span />
          <span className="aiws-reldate-modes" role="radiogroup" aria-label={t('aiworkspace.reldate.mode')}>
            <button type="button" role="radio" aria-checked={!rel} className={rel ? undefined : 'is-on'} data-testid="aiws-cal-form-concrete" onClick={() => setRelative(false)}>{t('aiworkspace.reldate.modeConcrete')}</button>
            <button type="button" role="radio" aria-checked={Boolean(rel)} className={rel ? 'is-on' : undefined} data-testid="aiws-cal-form-relative"
              disabled={Boolean(d.rrule)} title={d.rrule ? t('aiworkspace.calendar.relNoRepeat') : undefined} onClick={() => setRelative(true)}>{t('aiworkspace.reldate.modeRelative', { name })}</button>
          </span>
        </div>
      )}
      {rel && base && <>
        <div className="aiws-ctl-form-row">
          <span>{t('aiworkspace.calendar.field.start')}</span>
          <RelPoint key={`s${kind}`} kind={kind} value={rel.start} label={t('aiworkspace.calendar.field.startDate')} testId="aiws-cal-form-rel-start" onChange={setRelStart} />
        </div>
        <div className="aiws-ctl-form-row">
          <span>{t('aiworkspace.calendar.field.end')}</span>
          <RelPoint key={`e${kind}`} kind={kind} value={rel.end} label={t('aiworkspace.calendar.field.endDate')} testId="aiws-cal-form-rel-end" onChange={setRelEnd} />
        </div>
        <div className="aiws-ctl-form-row">
          <span />
          <span className="aiws-ctl-form-col">
            <span className="aiws-dc-note" data-testid="aiws-cal-form-meaning">{relativeMeaning(kind, rel.start, base)}</span>
            {!base.date && baseSource && !disabled && (settingBase
              ? <BaseDateForm sourceId={baseSource} base={base} onDone={() => setSettingBase(false)} onCancel={() => setSettingBase(false)} />
              : <button type="button" className="aiws-link" data-testid="aiws-cal-form-setbase" onClick={() => setSettingBase(true)}>{t('aiworkspace.reldate.setBase', { name })}</button>)}
          </span>
        </div>
      </>}
      {!rel && <>
      <div className="aiws-ctl-form-row">
        <span>{t('aiworkspace.calendar.field.start')}</span>
        <span className="aiws-ctl-form-pair">
          <input type="date" value={d.startDate} aria-label={t('aiworkspace.calendar.field.startDate')} data-testid="aiws-cal-form-start-date"
            onChange={(e) => {
              if (!e.target.value) return
              // the end moves with the start (the length is kept)
              const shift = dayOfDate(e.target.value) - dayOfDate(d.startDate)
              set({ startDate: e.target.value, endDate: dateOfDay(dayOfDate(d.endDate) + shift) })
            }} />
          {!d.allDay && <input type="time" step={300} value={hhmm(d.startMin)} aria-label={t('aiworkspace.calendar.field.startTime')} data-testid="aiws-cal-form-start-time"
            onChange={(e) => { const m = parseHHMM(e.target.value); if (m !== null) set({ startMin: m, endMin: Math.min(24 * 60 - 1, m + (d.endMin - d.startMin)) }) }} />}
        </span>
      </div>
      <div className="aiws-ctl-form-row">
        <span>{t('aiworkspace.calendar.field.end')}</span>
        <span className="aiws-ctl-form-pair">
          <input type="date" value={d.endDate} min={d.startDate} aria-label={t('aiworkspace.calendar.field.endDate')} onChange={(e) => e.target.value && set({ endDate: e.target.value })} />
          {!d.allDay && <input type="time" step={300} value={hhmm(d.endMin)} aria-label={t('aiworkspace.calendar.field.endTime')} data-testid="aiws-cal-form-end-time"
            onChange={(e) => { const m = parseHHMM(e.target.value); if (m !== null) set({ endMin: m }) }} />}
        </span>
      </div>
      </>}
      {rel ? (
        <div className="aiws-ctl-form-row">
          <span>{t('aiworkspace.calendar.field.repeat')}</span>
          <span className="aiws-dc-note">{t('aiworkspace.calendar.relNoRepeat')}</span>
        </div>
      ) : (
      <div className="aiws-ctl-form-row">
        <span>{t('aiworkspace.calendar.field.repeat')}</span>
        <span className="aiws-ctl-form-col">
          <select value={custom ? '__custom' : preset ? preset.id : d.rrule ? '__current' : 'none'} data-testid="aiws-cal-form-repeat"
            onChange={(e) => {
              if (e.target.value === '__custom') { setCustom(true); if (!d.rrule) set({ rrule: 'FREQ=WEEKLY' }); return }
              setCustom(false)
              if (e.target.value === '__current') return
              set({ rrule: presets.find((p) => p.id === e.target.value)?.rrule ?? null })
            }}>
            {presets.map((p) => <option key={p.id} value={p.id}>{p.label}</option>)}
            {d.rrule && !preset && <option value="__current">{ruleText ?? d.rrule}</option>}
            <option value="__custom">{t('aiworkspace.calendar.repeat.custom')}</option>
          </select>
          {custom && d.rrule && <RecurrenceEditor rrule={d.rrule} startDate={d.startDate} onChange={(rrule) => set({ rrule })} />}
          {d.rrule && ruleText && <span className="aiws-dc-note" data-testid="aiws-cal-form-rule">{ruleText}</span>}
        </span>
      </div>
      )}
      <label className="aiws-ctl-form-row">
        <span>{t('aiworkspace.calendar.field.location')}</span>
        <input value={d.location} onChange={(e) => set({ location: e.target.value })} />
      </label>
      <div className="aiws-ctl-form-row">
        <span>{t('aiworkspace.calendar.field.reminders')}</span>
        <span className="aiws-ctl-form-col">
          {d.reminders.map((r, i) => (
            <span key={i} className="aiws-ctl-form-pair">
              <select value={r} onChange={(e) => set({ reminders: d.reminders.map((x, j) => (j === i ? Number(e.target.value) : x)) })}>
                {[...new Set([...REMINDER_CHOICES, r])].sort((a, b) => a - b).map((m) => <option key={m} value={m}>{reminderLabel(m)}</option>)}
              </select>
              <button type="button" className="aiws-link" onClick={() => set({ reminders: d.reminders.filter((_, j) => j !== i) })}>{t('aiworkspace.calendar.remove')}</button>
            </span>
          ))}
          {d.reminders.length < 16 && <button type="button" className="aiws-link" onClick={() => set({ reminders: [...d.reminders, d.allDay ? 1440 : 10] })}>{t('aiworkspace.calendar.addReminder')}</button>}
        </span>
      </div>
      <div className="aiws-ctl-form-row">
        <span>{t('aiworkspace.calendar.field.color')}</span>
        <span className="aiws-cal-colors" role="radiogroup" aria-label={t('aiworkspace.calendar.field.color')}>
          <button type="button" role="radio" aria-checked={d.color === null} className={`aiws-cal-swatch is-auto${d.color === null ? ' is-on' : ''}`} title={t('aiworkspace.calendar.colorAuto')} onClick={() => set({ color: null })} />
          {CALENDAR_COLORS.map((c) => <button key={c} type="button" role="radio" aria-checked={d.color === c} className={`aiws-cal-swatch${d.color === c ? ' is-on' : ''}`} style={{ background: c }} title={c} onClick={() => set({ color: c })} />)}
        </span>
      </div>
      {isNew && calendars.length > 1 && (
        <label className="aiws-ctl-form-row">
          <span>{t('aiworkspace.calendar.field.calendar')}</span>
          <select value={d.calendar} onChange={(e) => set({ calendar: e.target.value })}>{calendars.map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}</select>
        </label>
      )}
      <div className="aiws-ctl-form-actions">
        {disabled && <span className="aiws-dc-note">{disabled}</span>}
        <button type="button" onClick={onCancel}>{t('aiworkspace.common.cancel')}</button>
        <button type="submit" className="aiws-primary" disabled={!valid || Boolean(disabled)} data-testid="aiws-cal-form-save">{t('aiworkspace.calendar.save')}</button>
      </div>
    </form>
  )
}

const WD_KEYS = ['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU'] as const
const WD_LABEL = [
  'aiworkspace.calendar.wd.mo', 'aiworkspace.calendar.wd.tu', 'aiworkspace.calendar.wd.we', 'aiworkspace.calendar.wd.th',
  'aiworkspace.calendar.wd.fr', 'aiworkspace.calendar.wd.sa', 'aiworkspace.calendar.wd.su',
]
const FREQ_LABEL = { DAILY: 'aiworkspace.calendar.freq.daily', WEEKLY: 'aiworkspace.calendar.freq.weekly', MONTHLY: 'aiworkspace.calendar.freq.monthly', YEARLY: 'aiworkspace.calendar.freq.yearly' } as const

/** "Custom" repeat: what mainstream calendars offer under it, written as an RRULE of the supported subset. */
export function RecurrenceEditor({ rrule, startDate, onChange }: { rrule: string; startDate: string; onChange: (rrule: string) => void }) {
  const { t } = useAiwsText()
  let rule: RRule
  try { rule = parseRRule(rrule) } catch { rule = { freq: 'WEEKLY', interval: 1, wkst: 0 } }
  const day = dayOfDate(startDate)
  const wd = (((day + 3) % 7) + 7) % 7
  const dom = +startDate.slice(8, 10)
  const nth = Math.floor((dom - 1) / 7) + 1
  const emit = (next: RRule) => onChange(formatRRule(next))
  const ends: 'never' | 'until' | 'count' = rule.count !== undefined ? 'count' : rule.until !== undefined ? 'until' : 'never'
  const monthlyMode = rule.byDay?.length ? (rule.byDay[0].ordinal === -1 ? 'last' : 'nth') : 'day'
  return (
    <div className="aiws-cal-rrule" data-testid="aiws-cal-rrule">
      <span className="aiws-ctl-form-pair">
        {t('aiworkspace.calendar.repeat.every')}
        <input type="number" min={1} max={999} value={rule.interval} style={{ width: 56 }} aria-label={t('aiworkspace.calendar.repeat.interval')}
          onChange={(e) => emit({ ...rule, interval: Math.max(1, Math.min(999, Number(e.target.value) || 1)) })} />
        <select value={rule.freq} aria-label={t('aiworkspace.calendar.repeat.unit')}
          onChange={(e) => {
            const freq = e.target.value as RRule['freq']
            const base: RRule = { freq, interval: rule.interval, wkst: rule.wkst, count: rule.count, until: rule.until }
            if (freq === 'WEEKLY') base.byDay = [{ weekday: wd }]
            if (freq === 'MONTHLY') base.byMonthDay = [dom]
            emit(base)
          }}>
          {(['DAILY', 'WEEKLY', 'MONTHLY', 'YEARLY'] as const).map((f) => <option key={f} value={f}>{t(FREQ_LABEL[f])}</option>)}
        </select>
      </span>
      {rule.freq === 'WEEKLY' && (
        <span className="aiws-cal-weekdays" role="group" aria-label={t('aiworkspace.calendar.repeat.on')}>
          {WD_KEYS.map((k, i) => {
            const on = Boolean(rule.byDay?.some((d) => d.weekday === i))
            return <button key={k} type="button" aria-pressed={on} className={on ? 'is-on' : undefined} data-testid={`aiws-cal-wd-${k}`}
              onClick={() => {
                const days = (rule.byDay ?? [{ weekday: wd }]).filter((d) => d.weekday !== i)
                const next = on ? days : [...days, { weekday: i }].sort((a, b) => a.weekday - b.weekday)
                emit({ ...rule, byDay: next.length ? next : [{ weekday: wd }] })
              }}>{t(WD_LABEL[i])}</button>
          })}
        </span>
      )}
      {rule.freq === 'MONTHLY' && (
        <select value={monthlyMode} aria-label={t('aiworkspace.calendar.repeat.on')}
          onChange={(e) => {
            const v = e.target.value
            const { byDay: _d, byMonthDay: _m, bySetPos: _s, ...rest } = rule
            void _d; void _m; void _s
            if (v === 'day') emit({ ...rest, byMonthDay: [dom] })
            else emit({ ...rest, byDay: [{ weekday: wd, ordinal: v === 'last' ? -1 : Math.min(nth, 4) }] })
          }}>
          <option value="day">{t('aiworkspace.calendar.repeat.monthDay', { d: dom })}</option>
          <option value="nth">{t('aiworkspace.calendar.repeat.monthNth', { n: Math.min(nth, 4), wd: t(WD_LABEL[wd]) })}</option>
          <option value="last">{t('aiworkspace.calendar.repeat.monthLast', { wd: t(WD_LABEL[wd]) })}</option>
        </select>
      )}
      <span className="aiws-ctl-form-pair">
        {t('aiworkspace.calendar.repeat.ends')}
        <select value={ends} onChange={(e) => {
          const { count: _c, until: _u, ...rest } = rule
          void _c; void _u
          if (e.target.value === 'count') emit({ ...rest, count: 10 })
          else if (e.target.value === 'until') emit({ ...rest, until: dateOfDay(day + 90) })
          else emit(rest)
        }}>
          <option value="never">{t('aiworkspace.calendar.repeat.never')}</option>
          <option value="until">{t('aiworkspace.calendar.repeat.onDate')}</option>
          <option value="count">{t('aiworkspace.calendar.repeat.afterN')}</option>
        </select>
        {ends === 'until' && <input type="date" value={rule.until!.slice(0, 10)} min={startDate} onChange={(e) => e.target.value && emit({ ...rule, until: e.target.value })} />}
        {ends === 'count' && <input type="number" min={1} max={1000} value={rule.count} style={{ width: 64 }} onChange={(e) => emit({ ...rule, count: Math.max(1, Math.min(1000, Number(e.target.value) || 1)) })} />}
      </span>
    </div>
  )
}

/** Quick create: a title for the time picked on the grid; "More options" opens the full form. */
export function QuickCreate({ summary, onCreate, onMore, disabled }: { summary: string; onCreate: (title: string) => void; onMore: (title: string) => void; disabled: string | null }) {
  const { t } = useAiwsText()
  const [title, setTitle] = useState('')
  return (
    <form className="aiws-ctl-form" data-testid="aiws-cal-quick" onSubmit={(e) => { e.preventDefault(); if (title.trim() && !disabled) onCreate(title.trim()) }}>
      <input className="aiws-ctl-form-title" autoFocus value={title} placeholder={t('aiworkspace.calendar.titlePlaceholder')} disabled={Boolean(disabled)} aria-label={t('aiworkspace.calendar.field.title')}
        data-testid="aiws-cal-quick-title" onChange={(e) => setTitle(e.target.value)} />
      <div className="aiws-dc-note">{summary}</div>
      {disabled && <div className="aiws-dc-note">{disabled}</div>}
      <div className="aiws-ctl-form-actions">
        <button type="button" onClick={() => onMore(title)} data-testid="aiws-cal-quick-more">{t('aiworkspace.calendar.moreOptions')}</button>
        <button type="submit" className="aiws-primary" disabled={!title.trim() || Boolean(disabled)} data-testid="aiws-cal-quick-save">{t('aiworkspace.calendar.save')}</button>
      </div>
    </form>
  )
}

/** "Only this one / this and following / all": asked before a change of a repeating event is written. */
export function ScopeAsk({ onPick, verb }: { onPick: (scope: 'one' | 'following' | 'all') => void; verb: 'edit' | 'delete' }) {
  const { t } = useAiwsText()
  return (
    <div className="aiws-cal-scope" data-testid="aiws-cal-scope">
      <div className="aiws-cal-scope-q">{verb === 'delete' ? t('aiworkspace.calendar.scope.deleteQ') : t('aiworkspace.calendar.scope.editQ')}</div>
      <button type="button" data-testid="aiws-cal-scope-one" onClick={() => onPick('one')}>{t('aiworkspace.calendar.scope.one')}</button>
      <button type="button" data-testid="aiws-cal-scope-following" onClick={() => onPick('following')}>{t('aiworkspace.calendar.scope.following')}</button>
      <button type="button" data-testid="aiws-cal-scope-all" onClick={() => onPick('all')}>{t('aiworkspace.calendar.scope.all')}</button>
    </div>
  )
}

/** A small month to jump to a date (the standard date editor of the control's pop-overs). */
export function MiniMonth({ value, today, weekStart, onPick }: { value: string; today: string; weekStart: number; onPick: (date: string) => void }) {
  const { t } = useAiwsText()
  const [month, setMonth] = useState(value.slice(0, 7))
  const y = +month.slice(0, 4), m = +month.slice(5, 7)
  const first = Math.floor(Date.UTC(y, m - 1, 1) / 86_400_000)
  const start = first - ((((first + 3) % 7) + 7) % 7 - weekStart + 7) % 7
  const title = new Intl.DateTimeFormat(locale(), { year: 'numeric', month: 'long', timeZone: 'UTC' }).format(new Date(first * 86_400_000))
  const shift = (n: number) => { const d = new Date(Date.UTC(y, m - 1 + n, 1)); setMonth(`${d.getUTCFullYear()}-${String(d.getUTCMonth() + 1).padStart(2, '0')}`) }
  return (
    <div className="aiws-cal-mini" data-testid="aiws-cal-mini">
      <div className="aiws-cal-mini-head">
        <button type="button" aria-label={t('aiworkspace.calendar.prev')} onClick={() => shift(-1)}><ChevronLeft size={16} aria-hidden="true" /></button>
        <span>{title}</span>
        <button type="button" aria-label={t('aiworkspace.calendar.next')} onClick={() => shift(1)}><ChevronRight size={16} aria-hidden="true" /></button>
      </div>
      <div className="aiws-cal-mini-grid">
        {Array.from({ length: 7 }, (_, i) => <span key={`h${i}`} className="aiws-cal-mini-wd">{t(WD_LABEL[(weekStart + i) % 7])}</span>)}
        {Array.from({ length: 42 }, (_, i) => {
          const date = dateOfDay(start + i)
          const out = date.slice(0, 7) !== month
          return <button key={date} type="button" className={`${out ? 'is-out' : ''}${date === today ? ' is-today' : ''}${date === value ? ' is-on' : ''}`} data-date={date} onClick={() => onPick(date)}>{+date.slice(8)}</button>
        })}
      </div>
    </div>
  )
}
