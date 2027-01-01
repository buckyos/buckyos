/* The owner's Spider library as the App reads it: `_data/spider.json`, a source's feed and the reading summary
 * (Personal Site Protocol §2–3; Spider–garden split TODO §3.12 K1, K2), read with the owner's session through the
 * bucket client. What the App writes is the owner's own: into `spider.json` (with `If-Match`) the answer to an upgrade
 * request, a source paused or resumed, the reading records switched on or off, which sources a garden may read; and
 * the reading records cleared. Samples: test/opendan/fixtures/site/. */

import { normalizeUrl, rulesMatch, type Library, type MatchRule } from './urls'

export const SPIDER_KEY = '_data/spider.json'
export const READING_KEY = '_data/reading.json'
/** What the gardens reported, before the hourly job sums it up. */
export const READ_PREFIX = '_read/'
export const feedKey = (source: string) => `_data/feed/${source}.json`
/** A grant of `spider.json` names at most this many gardens (K2). */
export const GARDENS_MAX = 32

export type SourceState = 'preparing' | 'active' | 'paused' | 'failed'
export type FeedState = 'preparing' | 'ok' | 'failed' | 'needs_login'
/** What a source shows as, composed from `spider.json`, its upgrade requests and its feed (§3.1). */
export type DisplayState = FeedState | 'paused' | 'needs_upgrade'

export interface SpiderSource {
  id: string
  title: string
  home_url: string
  match: MatchRule[]
  /** `http`, `browser` or `login`: a source that needs the owner's sign-in is shown to visitors of a garden only when its grant says so. */
  needs: string
  /** The Goal job that syncs it (`src-<source>`). */
  job: string
  state: SourceState
  note: string | null
  /** Who added it: `goal:<goal_id>` when a goal of an Agent did, for what `added_for` says (a topic it follows). */
  added_by: string
  added_for: string | null
}

export interface Upgrade {
  id: string
  source?: string
  title: string
  summary: string
  /** The path of the request's write-up in the maintainer's workspace. */
  file: string
  goal_id: string
  opened_at: number
  state: 'open' | 'accepted' | 'dismissed' | 'closed'
  decided_at?: number
}

/** Which sources a garden may read (`spider.json` `gardens`, by the garden's AppInstanceId). */
export interface GardenGrant {
  title: string
  sources: string[]
  /** Visitors other than the owner may read sources that need the owner's sign-in. */
  login: boolean
  granted_at: number
}

/** `spider.json`, as far as the App looks at it; the rest is kept as it is when the App writes the file. */
export interface Spider {
  owner_did: string
  sources: SpiderSource[]
  upgrades: Upgrade[]
  /** Whether the gardens report what is read (§3.6). */
  reading: boolean
  maintainer: { agent: string; goal_id: string } | null
  gardens: Record<string, GardenGrant>
}

export interface FeedStatus {
  state: FeedState
  /** The last check that passed, new articles or not. */
  checked_at: number | null
  /** The last sync that published new articles. */
  published_at: number | null
  error: { kind: string; message: string; at: number } | null
  /** Articles that were fetched and are not published yet. */
  pending: { count: number; reason: string; message: string } | null
  login_url: string | null
}

export interface Feed {
  status: FeedStatus
  updated_at: number
  /** When each article in the feed was fetched (its newest 100 at most), newest first. */
  fetched: number[]
}

export interface SpiderFile {
  spider: Spider
  etag: string
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value)
}

const text = (value: unknown): string => (typeof value === 'string' ? value : '')
const moment = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) ? value : null)
const texts = (value: unknown): string[] => (Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [])

function parseGardens(value: unknown): Record<string, GardenGrant> {
  if (!isRecord(value)) return {}
  return Object.fromEntries(Object.entries(value).filter((entry): entry is [string, Record<string, unknown>] => isRecord(entry[1])).map(([id, grant]) => [id, {
    title: text(grant.title),
    sources: texts(grant.sources),
    login: grant.login === true,
    granted_at: moment(grant.granted_at) ?? 0,
  }]))
}

function parseSpider(value: unknown): Spider | null {
  if (!isRecord(value) || value.schema !== 'buckyos.spider/1') return null
  const sources = (Array.isArray(value.sources) ? value.sources : []).filter(isRecord).filter((item) => typeof item.id === 'string' && item.id).map((item): SpiderSource => ({
    id: item.id as string,
    title: text(item.title) || (item.id as string),
    home_url: text(item.home_url),
    match: (Array.isArray(item.match) ? item.match : []).filter(isRecord).filter((rule) => typeof rule.host === 'string').map((rule) => ({ host: rule.host as string, ...(typeof rule.path === 'string' ? { path: rule.path } : {}) })),
    needs: text(item.needs) || 'http',
    job: text(item.job),
    state: item.state === 'preparing' || item.state === 'paused' || item.state === 'failed' ? item.state : 'active',
    note: text(item.note) || null,
    added_by: text(item.added_by),
    added_for: text(item.added_for) || null,
  }))
  const upgrades = (Array.isArray(value.upgrades) ? value.upgrades : []).filter(isRecord).filter((item) => typeof item.id === 'string' && item.id).map((item): Upgrade => ({
    id: item.id as string,
    ...(typeof item.source === 'string' && item.source ? { source: item.source } : {}),
    title: text(item.title),
    summary: text(item.summary),
    file: text(item.file),
    goal_id: text(item.goal_id),
    opened_at: moment(item.opened_at) ?? 0,
    state: item.state === 'accepted' || item.state === 'dismissed' || item.state === 'closed' ? item.state : 'open',
    ...(moment(item.decided_at) === null ? {} : { decided_at: item.decided_at as number }),
  }))
  const maintainer = isRecord(value.maintainer) && typeof value.maintainer.agent === 'string' ? { agent: value.maintainer.agent, goal_id: text(value.maintainer.goal_id) } : null
  const reading = !isRecord(value.reading) || value.reading.enabled !== false
  return { owner_did: text(value.owner_did), sources, upgrades, reading, maintainer, gardens: parseGardens(value.gardens) }
}

function parseFeed(value: unknown): Feed | null {
  if (!isRecord(value) || !isRecord(value.status)) return null
  const status = value.status
  const error = isRecord(status.error) ? { kind: text(status.error.kind), message: text(status.error.message), at: moment(status.error.at) ?? 0 } : null
  const pending = isRecord(status.pending) && typeof status.pending.count === 'number' ? { count: status.pending.count, reason: text(status.pending.reason), message: text(status.pending.message) } : null
  return {
    status: {
      state: status.state === 'ok' || status.state === 'failed' || status.state === 'needs_login' ? status.state : 'preparing',
      checked_at: moment(status.checked_at),
      published_at: moment(status.published_at),
      error,
      pending,
      login_url: text(status.login_url) || null,
    },
    updated_at: moment(value.updated_at) ?? 0,
    fetched: (Array.isArray(value.items) ? value.items : []).flatMap((item) => (isRecord(item) && moment(item.fetched_at) !== null ? [item.fetched_at as number] : [])),
  }
}

const errorCode = (error: unknown): unknown => (error as { code?: unknown } | null)?.code

/** The object at `key` with its ETag; undefined when there is none (or no bucket yet: a Zone activated before it was declared). */
async function fetchJson({ store, bucketId }: Library, key: string): Promise<{ value: unknown; etag: string } | undefined> {
  let response: Response
  try {
    response = await store.fetchObject(bucketId, key)
  } catch (error) {
    if (errorCode(error) === 'no_such_key' || errorCode(error) === 'bucket_not_found') return undefined
    throw error
  }
  const body = await response.text()
  try {
    return { value: JSON.parse(body), etag: response.headers.get('ETag') ?? '' }
  } catch {
    return { value: undefined, etag: response.headers.get('ETag') ?? '' }
  }
}

/** `spider.json`; null when the user has no source yet (or what is there is not one). */
export async function readSpider(library: Library): Promise<SpiderFile | null> {
  const file = await fetchJson(library, SPIDER_KEY)
  const spider = file && parseSpider(file.value)
  return file && spider ? { spider, etag: file.etag } : null
}

/** The feed of a source; null before its first sync wrote one. */
export async function readFeed(library: Library, source: string): Promise<Feed | null> {
  return parseFeed((await fetchJson(library, feedKey(source)))?.value)
}

/** The source an address belongs to: the first whose `match` covers it (§3.1). */
export function sourceOf(spider: Spider, url: string): SpiderSource | null {
  try {
    const address = normalizeUrl(url)
    return spider.sources.find((source) => rulesMatch(source.match, address)) ?? null
  } catch {
    return null
  }
}

export const openUpgrades = (spider: Spider, source: string | null): Upgrade[] =>
  spider.upgrades.filter((upgrade) => upgrade.state === 'open' && (upgrade.source ?? null) === source)

export type UpgradeStage = 'open' | 'processing' | 'waiting_decision' | 'waiting_upstream' | 'done' | 'dismissed'

const sameSource = (a: { source?: unknown }, b: { source?: unknown }): boolean => !!a.source && a.source === b.source

export function newerRequest(spider: Spider, upgrade: Upgrade): Upgrade | null {
  if (upgrade.state !== 'accepted') return null
  const at = spider.upgrades.findIndex((item) => item.id === upgrade.id)
  return spider.upgrades.slice(at + 1).find((item) => item.state === 'open' && sameSource(item, upgrade)) ?? null
}

export function earlierRequests(spider: Spider, upgrade: Upgrade): Upgrade[] {
  if (upgrade.state !== 'open') return []
  const at = spider.upgrades.findIndex((item) => item.id === upgrade.id)
  return spider.upgrades.slice(0, Math.max(at, 0)).filter((item) => item.state === 'accepted' && sameSource(item, upgrade))
}

export function upgradeStage(spider: Spider, upgrade: Upgrade, upstream: boolean): UpgradeStage {
  if (upgrade.state === 'open') return 'open'
  if (upgrade.state === 'dismissed') return 'dismissed'
  if (upgrade.state === 'closed') return 'done'
  if (newerRequest(spider, upgrade)) return 'waiting_decision'
  return upstream ? 'waiting_upstream' : 'processing'
}

/** The gardens that may read a source, by AppInstanceId. */
export const gardensOf = (spider: Spider, source: string): string[] =>
  Object.entries(spider.gardens).filter(([, grant]) => grant.sources.includes(source)).map(([id]) => id)

/** §3.1: paused, then an open upgrade request, then `preparing` / `failed` of `spider.json`, then the feed's own state. */
export function displayState(spider: Spider, source: SpiderSource, feed: Feed | null): DisplayState {
  if (source.state === 'paused') return 'paused'
  if (openUpgrades(spider, source.id).length > 0) return 'needs_upgrade'
  if (source.state === 'preparing' || source.state === 'failed') return source.state
  return feed?.status.state ?? 'preparing'
}

const WRITE_ATTEMPTS = 3

/**
 * Changes `spider.json` as it is now: `change` edits the file's own object and says whether there is anything to
 * write. Written with `If-Match`; read again when somebody else wrote in between. False when nothing was written.
 */
async function updateSpider(library: Library, change: (spider: Record<string, unknown>) => boolean, now: number = Date.now()): Promise<boolean> {
  const { store, bucketId } = library
  for (let attempt = 1; ; attempt++) {
    const file = await fetchJson(library, SPIDER_KEY)
    if (!file || !isRecord(file.value) || !change(file.value)) return false
    const next = { ...file.value, updated_at: now, updated_by: text(file.value.owner_did) || file.value.updated_by }
    try {
      await store.putBytes(bucketId, SPIDER_KEY, JSON.stringify(next, null, 2), { contentType: 'application/json', if_match: file.etag })
      return true
    } catch (error) {
      if (errorCode(error) !== 'precondition_failed' || attempt === WRITE_ATTEMPTS) throw error
    }
  }
}

const entryOf = (list: unknown, id: string): Record<string, unknown> | undefined =>
  (Array.isArray(list) ? list : []).find((item: unknown): item is Record<string, unknown> => isRecord(item) && item.id === id)

/**
 * The owner's answer to an upgrade request, with the time. "Not now" is also recorded for the accepted requests of the
 * same source opened before it: the request asked for more than they covered. False when the request is not open any more.
 */
export function decideUpgrade(library: Library, id: string, decision: 'accepted' | 'dismissed', now: number = Date.now()): Promise<boolean> {
  return updateSpider(library, (spider) => {
    const upgrades = (Array.isArray(spider.upgrades) ? spider.upgrades : []).filter(isRecord)
    const at = upgrades.findIndex((item) => item.id === id)
    const upgrade = upgrades[at]
    if (upgrade?.state !== 'open') return false
    const followers = decision === 'dismissed' ? upgrades.slice(0, at).filter((item) => item.state === 'accepted' && sameSource(item, upgrade)) : []
    for (const item of [upgrade, ...followers]) {
      item.state = decision
      item.decided_at = now
    }
    return true
  }, now)
}

/** A source paused by the owner, or resumed. False when it is not there, or cannot change that way (being prepared, not added). */
export function setSourcePaused(library: Library, id: string, paused: boolean): Promise<boolean> {
  return updateSpider(library, (spider) => {
    const source = entryOf(spider.sources, id)
    if (source?.state !== (paused ? 'active' : 'paused')) return false
    source.state = paused ? 'paused' : 'active'
    return true
  })
}

/** The reading records switched on or off (§3.1 `reading.enabled`). */
export function setReadingEnabled(library: Library, enabled: boolean): Promise<boolean> {
  return updateSpider(library, (spider) => {
    spider.reading = { ...(isRecord(spider.reading) ? spider.reading : {}), enabled }
    return true
  })
}

export class GardenLimitError extends Error {
  constructor() {
    super(`at most ${GARDENS_MAX} gardens can be granted sources`)
    this.name = 'GardenLimitError'
  }
}

/**
 * Which sources the garden `id` may read, and whether visitors may read the ones that need the owner's sign-in (K2):
 * only ids `sources[]` has are kept. A garden granted nothing before gets its entry, with `title`.
 */
export function grantGarden(library: Library, id: string, grant: { title: string; sources: string[]; login: boolean }, now: number = Date.now()): Promise<boolean> {
  return updateSpider(library, (spider) => {
    const gardens = isRecord(spider.gardens) ? spider.gardens : {}
    const before = gardens[id]
    if (!isRecord(before) && Object.keys(gardens).length >= GARDENS_MAX) throw new GardenLimitError()
    const known = new Set((Array.isArray(spider.sources) ? spider.sources : []).filter(isRecord).map((source) => source.id))
    gardens[id] = {
      ...(isRecord(before) ? before : {}),
      title: (isRecord(before) && text(before.title)) || grant.title,
      sources: grant.sources.filter((source) => known.has(source)),
      login: grant.login,
      granted_at: now,
      granted_by: text(spider.owner_did),
    }
    spider.gardens = gardens
    return true
  }, now)
}

/** The garden `id` may read nothing of the library any more (M7: its App was uninstalled). False when it had no grant. */
export function revokeGarden(library: Library, id: string, now: number = Date.now()): Promise<boolean> {
  return updateSpider(library, (spider) => {
    if (!isRecord(spider.gardens) || !(id in spider.gardens)) return false
    delete spider.gardens[id]
    return true
  }, now)
}

// ── The reading records (§3.6) ──

export interface ReadingTotal {
  /** A source's id, or a tag. */
  name: string
  opens: number
  dwell_ms: number
}

/** `_data/reading.json`, as far as the App shows it: what was read most in the gardens, by source and by tag. */
export interface ReadingSummary {
  updated_at: number
  since: number
  articles: number
  sources: ReadingTotal[]
  tags: ReadingTotal[]
}

function totals(value: unknown): ReadingTotal[] {
  if (!isRecord(value)) return []
  return Object.entries(value).filter((entry): entry is [string, Record<string, unknown>] => isRecord(entry[1]))
    .map(([name, total]) => ({ name, opens: moment(total.opens) ?? 0, dwell_ms: moment(total.dwell_ms) ?? 0 }))
    .sort((a, b) => b.dwell_ms - a.dwell_ms || b.opens - a.opens)
}

/** The reading summary; null before the hourly job wrote one. */
export async function readReading(library: Library): Promise<ReadingSummary | null> {
  const value = (await fetchJson(library, READING_KEY))?.value
  if (!isRecord(value)) return null
  return { updated_at: moment(value.updated_at) ?? 0, since: moment(value.since) ?? 0, articles: isRecord(value.articles) ? Object.keys(value.articles).length : 0, sources: totals(value.sources), tags: totals(value.tags) }
}

/** Deletes every reading record: what the gardens reported (`_read/**`) and the summary. Resolves to how many objects went. */
export async function clearReading({ store, bucketId }: Library): Promise<number> {
  const keys: string[] = []
  let startAfter: string | undefined
  do {
    const page = await store.listObjects(bucketId, { prefix: READ_PREFIX, ...(startAfter ? { start_after: startAfter } : {}) })
    keys.push(...page.items.map((item) => item.key))
    startAfter = page.next_start_after
  } while (startAfter)
  for (const key of [...keys, READING_KEY]) {
    try {
      await store.delete(bucketId, key)
    } catch (error) {
      if (errorCode(error) !== 'no_such_key') throw error
    }
  }
  return keys.length
}
