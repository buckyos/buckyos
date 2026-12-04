import { useState, type MouseEvent } from 'react'
import { ago, lang, t } from './i18n'
import useSWR, { type RevalidatorOptions, type SWRConfiguration, type SWRResponse } from 'swr'
import { OpenDanError } from './model'
import { openInSystem } from './pickFile'
import type { AgentProfile, GoalDefinition, GoalSchedule, OpendanGoalExtension, RegistryEntry, UiBinding } from './model'

export const REFRESH_MS = 4000

const retryPoll = (revalidate: (options: RevalidatorOptions) => unknown, options: RevalidatorOptions) => {
  setTimeout(() => document.hidden ? retryPoll(revalidate, options) : void revalidate(options), REFRESH_MS)
}

export const swrConfig: SWRConfiguration = {
  isOnline: () => true,
  onErrorRetry: (_error, _key, _config, revalidate, options) => retryPoll(revalidate, options),
}

export const useQuery = <T>(key: unknown[] | null, fetcher: () => Promise<T>, poll = true): SWRResponse<T, Error> =>
  useSWR<T, Error>(key, fetcher, {
    refreshInterval: poll ? REFRESH_MS : 0,
    revalidateOnFocus: false,
    keepPreviousData: true,
    shouldRetryOnError: (error) => poll && error instanceof OpenDanError && error.kind === 'transport',
  })

export const fmtTime = (ms?: number | null): string => {
  if (!ms) return '–'
  const date = new Date(ms)
  const sameDay = new Date().toDateString() === date.toDateString()
  return date.toLocaleString(lang, { dateStyle: sameDay ? undefined : 'short', timeStyle: 'medium' })
}

export const fmtAgo = (ms?: number | null): string => ms ? ago(ms) : '–'

export const toText = (value: unknown): string =>
  typeof value === 'string' ? value : JSON.stringify(value, null, 2) ?? ''

export const sessionHref = (sid: string) => `#/session/${encodeURIComponent(sid)}`

export const fmtTokens = (n: number): string => {
  const scaled = (value: number, unit: string) => `${value >= 100 ? Math.round(value) : value.toFixed(1).replace(/\.0$/, '')}${unit}`
  if (n >= 1e9) return scaled(n / 1e9, 'B')
  if (n >= 1e6) return scaled(n / 1e6, 'M')
  if (n >= 1e3) return scaled(n / 1e3, 'k')
  return String(n)
}

/** The readable part of a DID: `did:bns:devtest` -> `devtest`, `did:web:a.com:u:b#k` -> `a.com/u/b`. */
export const didName = (did: string): string => {
  const match = /^did:([a-z0-9]+):([^/?#]+)/i.exec(did.trim())
  if (!match) return did
  const [, method, id] = match
  if (method === 'web') return id.split(':').map((part) => { try { return decodeURIComponent(part) } catch { return part } }).join('/')
  if (method === 'key' && id.length > 16) return `${id.slice(0, 8)}…${id.slice(-6)}`
  return id
}

// A UI session's `route_key` is the agent's mailbox address,
// `<agent did>/<conversation session, percent-encoded>`.
const mailboxSession = (routeKey?: string): string | null => {
  const at = routeKey?.indexOf('/') ?? -1
  if (!routeKey || at < 0) return null
  try {
    return decodeURIComponent(routeKey.slice(at + 1))
  } catch {
    return null
  }
}

/** A page of another App: its page (`OpenAppRequest.path`) and the address of its own full page. */
export interface AppLink {
  app: string
  path: string
  href: string
}

/**
 * Where a conversation lives in MessageHub. Without a session: the owner's
 * default session with the agent. The owner's own conversations open in
 * their own view; a conversation the agent has with someone else (or in a
 * group) opens as the agent's, observed. `null`: no message system (outside
 * a zone), or the session is not bound to a conversation. The parameters are
 * in the order MessageHub reports the page it shows, so a window already
 * showing the conversation is only brought to the front.
 */
export const messageHubLink = (profile: AgentProfile, entry?: RegistryEntry, binding?: UiBinding): AppLink | null => {
  if (!profile.desktop_url) return null
  const params = new URLSearchParams()
  if (!entry) {
    params.set('entityId', profile.agent_did)
  } else if (entry.kind !== 'ui' || !binding) {
    return null
  } else if (binding.kind !== 'group_msg' && binding.to === profile.owner_did) {
    params.set('entityId', profile.agent_did)
    params.set('sessionId', binding.to_session ?? `dm:${profile.agent_did}`)
  } else {
    params.set('entityId', binding.to)
    const session = mailboxSession(entry.route_key) ?? binding.to_session
    if (session) params.set('sessionId', session)
    params.set('ownerDid', profile.agent_did)
    params.set('mode', 'observe')
  }
  return { app: 'messagehub', path: `/?${params}`, href: `${profile.desktop_url}/messagehub?${params}` }
}

/** A plain click on a link to another App opens it where this page is ({@link openInSystem}); a click that asks for a
 * new tab or window keeps the link's own way. `error`: the system could not open it (the link opened in a new tab). */
export function useAppLink() {
  const [error, setError] = useState<Error | null>(null)
  const open = (link: AppLink) => (event: MouseEvent<HTMLAnchorElement>) => {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    setError(null)
    void openInSystem(link.app, link.path, link.href).then((code) => setError(code ? new Error(t('openAppFailed', { code })) : null))
  }
  return { error, open }
}

export const goalHref = (goalId: string) => `#/goal/${encodeURIComponent(goalId)}`

/** The host's trusted marks of a Goal (`extensions.opendan`); `null` for an ordinary Goal. */
export const goalExtension = (goal: GoalDefinition): OpendanGoalExtension | null => {
  const ext = goal.extensions?.opendan
  return ext && typeof ext === 'object' ? (ext as OpendanGoalExtension) : null
}

export type Timetable = { every: number } | { cron: string; zone: string }

/** `schedule.json`'s `timetable`: `every:<secs>` | `cron:<expr>@<zone>`. */
export const parseTimetable = (timetable?: string): Timetable | null => {
  if (timetable?.startsWith('every:')) {
    const every = Number(timetable.slice(6))
    return every > 0 ? { every } : null
  }
  if (timetable?.startsWith('cron:')) {
    const body = timetable.slice(5)
    const at = body.lastIndexOf('@')
    return at > 0 ? { cron: body.slice(0, at), zone: body.slice(at + 1) } : { cron: body, zone: 'UTC' }
  }
  return null
}

/**
 * When the schedule offers the next check: the start of the slot after the
 * last one counted, in UTC slots of an `every:<secs>` timetable (a slot
 * already behind us moves on to the next boundary). `null`: no interval
 * timetable (a cron one, or manual and event driven only).
 */
export const nextOpportunityMs = (schedule: GoalSchedule, nowMs = Date.now()): number | null => {
  const table = parseTimetable(schedule.timetable)
  const every = table && 'every' in table ? table.every : 0
  if (!every) return null
  const fromLast = schedule.last_slot != null ? (schedule.last_slot + 1) * every * 1000 : 0
  const fromNow = (Math.floor(nowMs / 1000 / every) + 1) * every * 1000
  return Math.max(fromLast, fromNow)
}

export const fmtDuration = (secs: number): string => {
  if (secs % 86400 === 0) return `${secs / 86400}d`
  if (secs % 3600 === 0) return `${secs / 3600}h`
  if (secs % 60 === 0) return `${secs / 60}m`
  return `${secs}s`
}
