/* Relative dates as a reader sees them (待办与日历 TODO R3, R4): a value counted from a table's base date (`D-3`,
 * `D0T09:15`) shows as written and, once the base date is known, with what it computes to — `D-3 · Mar 21`. The
 * arithmetic is the websdk's one implementation (aiws_reldate), the same vectors as the kernel's. */

import { isRelative, parseRelDate, parseRelTime, relativeText, resolveRelative, type RelBase, type RelType } from 'buckyos'
import { aiwsT, aiwsText } from '../i18n'

export type { RelBase, RelType }

const isDateType = (type: string): type is RelType => type === 'date' || type === 'datetime'

/** A concrete date (`YYYY-MM-DD`) or instant as text: the day, and the year when it is not this one. */
export function dayText(date: string, now = new Date()): string {
  const [y, m, d] = date.split('-').map(Number)
  const at = new Date(y, m - 1, d)
  return new Intl.DateTimeFormat(aiwsText().intl, { month: 'short', day: 'numeric', ...(y === now.getFullYear() ? {} : { year: 'numeric' }) }).format(at)
}

export function instantText(iso: string, now = new Date()): string {
  const at = new Date(iso)
  return new Intl.DateTimeFormat(aiwsText().intl, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23', ...(at.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' }) }).format(at)
}

/** What a relative value computes to for this reader, as text; null while the base date is unknown. */
export function computedText(type: RelType, value: string, base: RelBase | null | undefined): string | null {
  const resolved = resolveRelative(type, value, { base })
  if (resolved === null) return null
  return type === 'date' ? dayText(resolved) : instantText(resolved)
}

/** How a relative value reads: `D-3 · Mar 21`, `D0 09:15 · Mar 24, 09:15`; only the first half while the base date is
 * unknown. `short` (a narrow place) shows one of the two: the computed day when there is one. Null: the value is not
 * relative. */
export function relativeShown(type: string, value: unknown, base: RelBase | null | undefined, short = false): string | null {
  if (!isDateType(type) || !isRelative(value)) return null
  const written = relativeText(value)
  const computed = computedText(type, value, base)
  if (computed === null) return written
  return short ? computed : `${written} · ${computed}`
}

/** What a relative value means in words: "3 days before departure (Mar 21)", "the day of departure", "departure not
 * set yet". `name`: what the base date is called. */
export function relativeMeaning(type: RelType, value: string, base: RelBase | null | undefined): string {
  const n = (type === 'date' ? parseRelDate(value)?.n : parseRelTime(value)?.n) ?? 0
  const name = base?.name || aiwsT('aiworkspace.reldate.baseName')
  const words = n === 0 ? aiwsT('aiworkspace.reldate.onDay', { name }) : n < 0 ? aiwsT('aiworkspace.reldate.before', { count: -n, name }) : aiwsT('aiworkspace.reldate.after', { count: n, name })
  const computed = computedText(type, value, base)
  return computed === null ? aiwsT('aiworkspace.reldate.meaningUnknown', { words, name }) : aiwsT('aiworkspace.reldate.meaning', { words, date: computed })
}

/** The name people call a table's base date by. */
export function baseName(base: RelBase | null | undefined): string {
  return base?.name || aiwsT('aiworkspace.reldate.baseName')
}
