/* The stats of the Agent browser (TODO §3.6 block 6, §3.7): the home's stats block and the desktop status bar read
 * the same numbers. New FeedObjects are counted by when each source's feed fetched them (`items[].fetched_at`; a feed
 * keeps its newest 100), the syncs by each source's last result (its feed's `status.state`), the tokens are the Agent's
 * AICC usage, the storage the Spider library's bucket and the browser's profile and download folders. */

import { useEffect, useMemo, useSyncExternalStore } from 'react'
import type { SiteSnapshot } from '../site/controller'
import { siteControllerOf } from '../site/controller'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { dayStart, homeControllerOf, type HomeSnapshot } from './controller'

export interface BrowserStats {
  feedsToday: number | null
  feeds7d: number | null
  syncOk: number | null
  syncFailed: number | null
  tokensToday: number | null
  tokens7d: number | null
  storage: { spider: number | null; profile: number | null; downloads: number | null } | null
}

/** A source's numbers: the FeedObjects it fetched today and in the last 7 days, and how its last sync went (null: not yet). */
export interface SourceStats {
  id: string
  title: string
  today: number
  week: number
  synced: 'ok' | 'failed' | null
}

/** Each of the Agent's sources with its numbers; null before the library was read. */
export function sourceStats(site: Pick<SiteSnapshot, 'status' | 'spider' | 'feeds'>, now = Date.now()): SourceStats[] | null {
  if (site.status === 'loading' || site.status === 'failed') return null
  const today = dayStart()
  const week = dayStart(6)
  return (site.spider?.sources ?? []).map((source) => {
    const feed = site.feeds[source.id] ?? null
    const fetched = (feed?.fetched ?? []).filter((at) => at <= now)
    const state = feed?.status.state
    return {
      id: source.id,
      title: source.title,
      today: fetched.filter((at) => at >= today).length,
      week: fetched.filter((at) => at >= week).length,
      synced: state === 'ok' ? 'ok' : state === 'failed' || state === 'needs_login' ? 'failed' : null,
    }
  })
}

export function browserStats(site: Pick<SiteSnapshot, 'status' | 'spider' | 'feeds'>, home: HomeSnapshot): BrowserStats {
  const sources = sourceStats(site)
  const sum = (pick: (item: SourceStats) => number) => (sources ? sources.reduce((total, item) => total + pick(item), 0) : null)
  const { storage, library, tokens } = home
  return {
    feedsToday: sum((item) => item.today),
    feeds7d: sum((item) => item.week),
    syncOk: sum((item) => (item.synced === 'ok' ? 1 : 0)),
    syncFailed: sum((item) => (item.synced === 'failed' ? 1 : 0)),
    tokensToday: tokens?.today ?? null,
    tokens7d: tokens?.week ?? null,
    storage: storage || library !== null ? { spider: library, profile: storage?.profile ?? null, downloads: storage?.downloads ?? null } : null,
  }
}

/** The stats of the Agent whose browser is shown; null without one. Read with home, and once for whoever asks first. */
export function useBrowserStats(): BrowserStats | null {
  const store = useAgentBrowserStore()
  const site = siteControllerOf(store)
  const home = homeControllerOf(store)
  const agentId = useAgentBrowser((snapshot) => snapshot.agent?.agentId ?? null)
  const siteSnapshot = useSyncExternalStore(site.subscribe, site.getSnapshot)
  const homeSnapshot = useSyncExternalStore(home.subscribe, home.getSnapshot)
  useEffect(() => { if (agentId) home.wantStats() }, [home, agentId])
  const { status, spider, feeds } = siteSnapshot
  return useMemo(() => (agentId ? browserStats({ status, spider, feeds }, homeSnapshot) : null), [agentId, status, spider, feeds, homeSnapshot])
}
