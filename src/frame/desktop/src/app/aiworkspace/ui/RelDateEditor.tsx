/* The editor of a date or a datetime in a table with a base date (待办与日历 TODO R4): a switch between a concrete
 * date and a day counted from the base date ("relative to departure"). The relative side is a minus and a plus around
 * the number of days (`D` then `-3`), a clock for a datetime, and under it what the value means — "3 days before
 * departure (Mar 21)". While the base date is not set it can be set right here. A stored value can be turned from one
 * writing into the other: "fix to Mar 21", "make relative to departure". */

import { useState, type FocusEvent, type KeyboardEvent } from 'react'
import { Minus, Plus } from 'lucide-react'
import { REL_MAX, formatRelDate, formatRelTime, isRelative, parseRelDate, parseRelTime, parseRelativeInput, relativeText, toConcrete, toRelative } from 'buckyos'
import { useStore } from '../state/hooks'
import { useAiwsText } from '../useAiwsText'
import { setBaseDate } from './baseDate'
import { baseName, dayText, instantText, relativeMeaning, type RelBase, type RelType } from './reldates'
import './reldate.css'

type Mode = 'concrete' | 'relative'
/** The side the editor opens on for an empty value: the one this person used last. */
const remembered: { mode: Mode } = { mode: 'concrete' }
function remember(mode: Mode) { remembered.mode = mode }

const pad = (n: number) => String(n).padStart(2, '0')
/** A stored concrete value as its native input takes it (a datetime on the reader's clock). */
function inputText(type: RelType, value: string | null): string {
  if (!value || isRelative(value)) return ''
  if (type === 'date') return value
  const at = new Date(value)
  return Number.isNaN(at.getTime()) ? '' : `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}T${pad(at.getHours())}:${pad(at.getMinutes())}`
}
function storedOf(type: RelType, text: string): string | null {
  if (!text) return null
  if (type === 'date') return text
  const at = new Date(text)
  return Number.isNaN(at.getTime()) ? null : at.toISOString()
}

/** The parts of a relative value as the editor holds them: the days as typed, the clock, the offset it was stored with. */
interface Parts { days: string; minute: number | null; offset: number | null }
function partsOf(type: RelType, value: string | null): Parts {
  if (value && type === 'date') { const d = parseRelDate(value); if (d) return { days: String(d.n), minute: null, offset: null } }
  if (value && type === 'datetime') { const t = parseRelTime(value); if (t) return { days: String(t.n), minute: t.minute, offset: t.offset } }
  return { days: '', minute: null, offset: null }
}
/** A whole date typed where the days go (`2027-03-21`, `2027/3/21 9:15`): the concrete value it is, or null. A time
 * without a clock takes the one the editor shows. */
function typedDate(type: RelType, parts: Parts): string | null {
  const m = /^(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})(?:[T\s]+(\d{1,2}):(\d{2}))?$/.exec(parts.days.trim())
  if (!m) return null
  const y = Number(m[1]), month = Number(m[2]), d = Number(m[3])
  const day = new Date(y, month - 1, d)
  if (day.getFullYear() !== y || day.getMonth() !== month - 1 || day.getDate() !== d) return null
  if (type === 'date') return m[4] === undefined ? `${m[1]}-${pad(month)}-${pad(d)}` : null
  const minute = m[4] === undefined ? parts.minute ?? 9 * 60 : Number(m[4]) * 60 + Number(m[5])
  if (minute >= 24 * 60 || Number(m[5] ?? 0) > 59) return null
  return new Date(y, month - 1, d, Math.floor(minute / 60), minute % 60).toISOString()
}
/** The value the parts write: null for nothing typed, undefined when they are not a value yet. */
function valueOf(type: RelType, parts: Parts): string | null | undefined {
  if (parts.days.trim() === '') return null
  const n = Number(parts.days)
  // besides the number, what a person may type into the box: `-3d`, `0 9:15` (the D before it is the box's own), a whole date
  if (!/^[+-]?\d+$/.test(parts.days.trim()) || Math.abs(n) > REL_MAX) return parseRelativeInput(type, parts.days) ?? typedDate(type, parts) ?? undefined
  if (type === 'date') return formatRelDate({ n: n + 0 })
  return formatRelTime({ n: n + 0, minute: parts.minute ?? 9 * 60, offset: parts.offset })
}

/** The form that sets a table's base date where it is kept (a date, OK, cancel; why it could not be saved). */
export function BaseDateForm({ sourceId, base, onDone, onCancel }: { sourceId: string; base: RelBase | null | undefined; onDone?: () => void; onCancel?: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const [date, setDate] = useState(base?.date ?? '')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const save = async () => {
    if (!date || busy) return
    setBusy(true)
    const done = await setBaseDate(store, sourceId, date)
    setBusy(false)
    if (done.ok) { setError(null); onDone?.() } else setError(done.reason)
  }
  return (
    <div className="aiws-basedate-form" data-testid="aiws-basedate-form">
      <div className="aiws-reldate-row">
        <input type="date" aria-label={baseName(base)} value={date} autoFocus data-testid="aiws-basedate-input" onChange={(event) => { setDate(event.target.value); setError(null) }}
          onKeyDown={(event) => { if (event.key === 'Enter') { event.preventDefault(); event.stopPropagation(); void save() } }} />
        <button type="button" className="aiws-reldate-ok" disabled={!date || busy} data-testid="aiws-basedate-save" onClick={() => void save()}>{t('aiworkspace.common.ok')}</button>
        {onCancel && <button type="button" className="aiws-link" onClick={onCancel}>{t('aiworkspace.common.cancel')}</button>}
      </div>
      {error && <div className="aiws-error" role="alert">{error}</div>}
    </div>
  )
}

export interface RelDateEditorProps {
  type: RelType
  /** The stored value. */
  value: string | null
  /** The table's base date as this reader has it (`date: null`: not set). */
  base: RelBase
  /** The table (to set its base date here). */
  sourceId: string
  ariaLabel: string
  disabled?: boolean
  /** Typed into a cell before the editor opened (`-3`, `D0 9:15`): it starts on the relative side with it. */
  initialText?: string
  autoFocus?: boolean
  /** The value to store (null: none), when the editor is left, on Enter, and at once for "fix" / "make relative". */
  onCommit: (value: string | null) => void
  onCancel?: () => void
}

export function RelDateEditor({ type, value, base, sourceId, ariaLabel, disabled, initialText, autoFocus, onCommit, onCancel }: RelDateEditorProps) {
  const { t } = useAiwsText()
  const name = baseName(base)
  const reader = { base }
  const typed = initialText !== undefined ? parseRelativeInput(type, initialText) : null
  const [mode, setModeState] = useState<Mode>(() => (initialText !== undefined || isRelative(value) ? 'relative' : value ? 'concrete' : remembered.mode))
  const [concrete, setConcrete] = useState(() => inputText(type, value))
  const [parts, setParts] = useState<Parts>(() => (initialText !== undefined ? (typed ? partsOf(type, typed) : { days: initialText.trim(), minute: null, offset: null }) : partsOf(type, value)))
  const [error, setError] = useState<string | null>(null)
  const [settingBase, setSettingBase] = useState(false)
  const relative = valueOf(type, parts)

  const commit = () => {
    const next = mode === 'concrete' ? storedOf(type, concrete) : relative
    if (next === undefined) { setError(t(type === 'date' ? 'aiworkspace.reldate.invalid' : 'aiworkspace.reldate.invalidTime')); return }
    remember(next && !isRelative(next) ? 'concrete' : mode)
    onCommit(next)
  }
  const setMode = (next: Mode) => {
    if (next === mode) return
    setError(null)
    // the value goes along when the base date is known: the same day, written the other way
    if (next === 'relative') {
      const stored = storedOf(type, concrete)
      const rel = stored ? toRelative(type, stored, reader) : null
      if (rel) setParts(partsOf(type, rel))
    } else if (relative) {
      const stored = isRelative(relative) ? toConcrete(type, relative, reader) : relative
      if (stored) setConcrete(inputText(type, stored))
    }
    setModeState(next)
  }
  const step = (by: number) => {
    const n = /^[+-]?\d+$/.test(parts.days.trim()) ? Number(parts.days) + by : 0
    if (Math.abs(n) > REL_MAX) return
    setParts({ ...parts, days: String(n) })
    setError(null)
  }
  const setClock = (text: string) => {
    const m = /^(\d{2}):(\d{2})$/.exec(text)
    if (m) setParts({ ...parts, minute: Number(m[1]) * 60 + Number(m[2]) })
  }
  const onBlur = (event: FocusEvent<HTMLDivElement>) => {
    if (event.currentTarget.contains(event.relatedTarget as Node | null) || settingBase) return
    commit()
  }
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Enter' && (event.target as HTMLElement).tagName === 'INPUT') { event.preventDefault(); event.stopPropagation(); commit() }
    if (event.key === 'Escape' && onCancel) { event.preventDefault(); event.stopPropagation(); onCancel() }
  }
  // a stored value written the other way (the base date known): one press, written at once
  const fixed = value && isRelative(value) && base.date ? toConcrete(type, value, reader) : null
  const relativeOfStored = value && !isRelative(value) && base.date ? toRelative(type, value, reader) : null
  const clock = parts.minute ?? (type === 'datetime' && parts.days.trim() !== '' ? 9 * 60 : null)

  return (
    <div className="aiws-reldate" data-testid="aiws-reldate" data-mode={mode} onBlur={onBlur} onKeyDown={onKeyDown}>
      <div className="aiws-reldate-modes" role="radiogroup" aria-label={t('aiworkspace.reldate.mode')}>
        <button type="button" role="radio" aria-checked={mode === 'concrete'} className={mode === 'concrete' ? 'is-on' : undefined} disabled={disabled} data-testid="aiws-reldate-concrete" onClick={() => setMode('concrete')}>{t('aiworkspace.reldate.modeConcrete')}</button>
        <button type="button" role="radio" aria-checked={mode === 'relative'} className={mode === 'relative' ? 'is-on' : undefined} disabled={disabled} data-testid="aiws-reldate-relative" onClick={() => setMode('relative')}>{t('aiworkspace.reldate.modeRelative', { name })}</button>
      </div>
      {mode === 'concrete' ? (
        <input aria-label={ariaLabel} type={type === 'date' ? 'date' : 'datetime-local'} value={concrete} disabled={disabled} autoFocus={autoFocus} data-testid="aiws-reldate-date"
          onChange={(event) => setConcrete(event.target.value)} />
      ) : (
        <div className="aiws-reldate-row">
          <button type="button" className="aiws-reldate-step" disabled={disabled} aria-label={t('aiworkspace.reldate.earlier')} title={t('aiworkspace.reldate.earlier')} data-testid="aiws-reldate-minus" onClick={() => step(-1)}><Minus size={14} aria-hidden="true" /></button>
          <label className="aiws-reldate-days" title={t('aiworkspace.reldate.dayInput', { name })}>
            <span aria-hidden="true">D</span>
            <input aria-label={ariaLabel} type="text" value={parts.days} disabled={disabled} autoFocus={autoFocus} placeholder="-3" data-testid="aiws-reldate-days"
              spellCheck={false} autoComplete="off" onChange={(event) => { setParts({ ...parts, days: event.target.value.replace(/^\s*[dD]/, '') }); setError(null) }} />
          </label>
          <button type="button" className="aiws-reldate-step" disabled={disabled} aria-label={t('aiworkspace.reldate.later')} title={t('aiworkspace.reldate.later')} data-testid="aiws-reldate-plus" onClick={() => step(1)}><Plus size={14} aria-hidden="true" /></button>
          {type === 'datetime' && (
            <input type="time" aria-label={t('aiworkspace.reldate.time')} disabled={disabled} value={clock === null ? '' : `${pad(Math.floor(clock / 60))}:${pad(clock % 60)}`} data-testid="aiws-reldate-clock"
              onChange={(event) => setClock(event.target.value)} />
          )}
        </div>
      )}
      {mode === 'relative' && relative && <div className="aiws-reldate-hint" data-testid="aiws-reldate-meaning">{isRelative(relative) ? relativeMeaning(type, relative, base) : type === 'date' ? dayText(relative) : instantText(relative)}</div>}
      {mode === 'relative' && !base.date && !disabled && (settingBase
        ? <BaseDateForm sourceId={sourceId} base={base} onDone={() => setSettingBase(false)} onCancel={() => setSettingBase(false)} />
        : <button type="button" className="aiws-link" data-testid="aiws-reldate-setbase" onClick={() => setSettingBase(true)}>{t('aiworkspace.reldate.setBase', { name })}</button>)}
      {error && <div className="aiws-error" role="alert">{error}</div>}
      {!disabled && fixed && (
        <button type="button" className="aiws-link" data-testid="aiws-reldate-fix" onClick={() => onCommit(fixed)}>{t('aiworkspace.reldate.fix', { date: type === 'date' ? dayText(fixed) : instantText(fixed) })}</button>
      )}
      {!disabled && relativeOfStored && (
        <button type="button" className="aiws-link" data-testid="aiws-reldate-makerel" onClick={() => onCommit(relativeOfStored)}>{t('aiworkspace.reldate.makeRelative', { name, value: relativeText(relativeOfStored) })}</button>
      )}
    </div>
  )
}
