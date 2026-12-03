import { Layers, Newspaper } from 'lucide-react'
import type { ThreadFollow } from '../datamodel/types'

export type FollowInput = Omit<ThreadFollow, 'since'>

/** The pictorial templates offered here: picking one picks the mode, and the kind comes with it (§3.6). */
export const TEMPLATES = {
  morning: { mode: 'issue', kind: 'reading', icon: Newspaper },
  season: { mode: 'living', kind: 'reading', icon: Layers },
} as const
export type TemplateName = keyof typeof TEMPLATES

const pad = (n: number) => String(n).padStart(2, '0')
export const browserZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone

/** Minute and hour of a cron when each is one number, and the other three fields. */
export function cronTime(cron: string): { hour: number; minute: number; rest: string } | null {
  const [minute = '', hour = '', ...rest] = cron.trim().split(/\s+/)
  if (!/^\d{1,2}$/.test(minute) || !/^\d{1,2}$/.test(hour) || rest.length !== 3) return null
  return { hour: Number(hour), minute: Number(minute), rest: rest.join(' ') }
}

export function clock(hour: number, minute: number, locale: string) {
  return new Intl.DateTimeFormat(locale, { hour: 'numeric', minute: '2-digit', timeZone: 'UTC' }).format(Date.UTC(2000, 0, 1, hour, minute))
}

function templateOf(follow: ThreadFollow | null): TemplateName {
  if (follow && follow.template in TEMPLATES) return follow.template as TemplateName
  return follow?.mode === 'living' ? 'season' : 'morning'
}

/** The follow-up choices being edited: a template, the time of day of an issue, a sentence for the Agent. */
export interface FollowDraft {
  template: TemplateName
  time: string
  prefs: string
}

export function followDraft(current: ThreadFollow | null): FollowDraft {
  const parsed = current?.schedule ? cronTime(current.schedule.cron) : null
  return { template: templateOf(current), time: parsed ? `${pad(parsed.hour)}:${pad(parsed.minute)}` : '07:00', prefs: current?.prefs ?? '' }
}

/** The setting the draft makes, keeping where the pictorial is and its latest issue; null while an issue has no time. */
export function followInput(draft: FollowDraft, current: ThreadFollow | null): FollowInput | null {
  const choice = TEMPLATES[draft.template]
  const issue = choice.mode === 'issue'
  const [hour, minute] = draft.time.split(':').map(Number)
  if (issue && !(Number.isInteger(hour) && Number.isInteger(minute))) return null
  const parsed = current?.schedule ? cronTime(current.schedule.cron) : null
  return {
    mode: choice.mode,
    template: draft.template,
    kind: choice.kind,
    ...(issue ? { schedule: { cron: `${minute} ${hour} ${parsed?.rest ?? '* * *'}`, timezone: current?.schedule?.timezone ?? browserZone() } } : {}),
    ...(draft.prefs.trim() ? { prefs: draft.prefs.trim() } : {}),
    ...(current?.paper ? { paper: current.paper } : {}),
    ...(current?.last ? { last: current.last } : {}),
  }
}
