/* ── Configuration subscription settings of Control Panel (design/arch/config_feed.md §2–§3) ──
 *
 * `config_feed.publishers.get/set` (`system/publisher_trust`) and `config_feed.sources.get/set`
 * (`system/config_feed/sources`), admin only. `set` writes the whole stored document: an entry
 * replaces the default with the same `did` / `url`, a negative trust stops trusting a publisher,
 * `enabled: false` turns a default source off. `get` gives the effective list (defaults, then the
 * administrator's document, then this node's `etc/config_feed/local.json`) with each entry's origin.
 * Trust changes apply at the next pull, or at once through AICC's `metadata_feed.check_now`.
 * The mock runtime keeps the documents in memory.
 */

import { callRpc, type RpcResult } from './rpc'
import { isMockRuntime } from '../runtime'

export type ConfigFeedOrigin = 'default' | 'system' | 'local_test'

export interface PublisherKey {
  kid: string
  jwk: Record<string, unknown>
}

/** One entry of the trust table: `trust` per domain (namespace) or `*`; below 0 means not allowed. */
export interface PublisherTrust {
  did: string
  keys: PublisherKey[]
  trust: Record<string, number>
}

export interface EffectivePublisher extends PublisherTrust {
  origin: ConfigFeedOrigin
  /** The DID ships in the defaults, so dropping the administrator's entry restores it. */
  is_default: boolean
}

export interface LocalTestFile {
  path: string
  present: boolean
  error: string | null
}

export interface PublishersView {
  publishers: EffectivePublisher[]
  stored: { publishers: PublisherTrust[] } | null
  version: number | null
  local_test: LocalTestFile
  warnings: string[]
  max_trust: number
}

export interface SourceConfig {
  url: string
  enabled: boolean
  interval_secs: number
  channel: string
}

export interface EffectiveSource extends SourceConfig {
  origin: ConfigFeedOrigin
  is_default: boolean
}

export interface SourcesView {
  sources: EffectiveSource[]
  stored: { sources: SourceConfig[] } | null
  version: number | null
  local_test: LocalTestFile
  limits: { min_interval_secs: number; max_interval_secs: number; default_interval_secs: number; default_channel: string }
}

/** Someone else saved the same document first; reload and try again. */
export const isConfigFeedConflict = (error: unknown) =>
  String(error instanceof Error ? error.message : error ?? '').includes('config_feed_settings_conflict')

async function call<T>(method: string, params: Record<string, unknown>): Promise<RpcResult<T>> {
  if (isMockRuntime()) return mockCall<T>(method, params)
  return callRpc<T>(method, params)
}

export const fetchPublishers = () => call<PublishersView>('config_feed.publishers.get', {})
export const savePublishers = (publishers: PublisherTrust[], version: number | null) =>
  call<PublishersView>('config_feed.publishers.set', { publishers, version })
export const fetchSources = () => call<SourcesView>('config_feed.sources.get', {})
export const saveSources = (sources: SourceConfig[], version: number | null) =>
  call<SourcesView>('config_feed.sources.set', { sources, version })

/** The stored entries with `entry` put in place of the one with the same key, or appended. */
export function withEntry<T>(list: readonly T[], entry: T, same: (left: T, right: T) => boolean): T[] {
  const index = list.findIndex((item) => same(item, entry))
  return index < 0 ? [...list, entry] : list.map((item, i) => (i === index ? entry : item))
}

// ── Mock runtime ──

export const OFFICIAL_PUBLISHERS = ['did:web:buckyos.org', 'did:bns:buckyos'] as const
export const MAX_PUBLISHER_TRUST = 899

const mockDefaults = {
  publishers: OFFICIAL_PUBLISHERS.map((did): PublisherTrust => ({ did, keys: [], trust: { '*': 100 } })),
  sources: [{ url: 'https://buckyos.org/config_feed', enabled: true, interval_secs: 21600, channel: 'stable' }] as SourceConfig[],
}
const mockState: {
  publishers: { publishers: PublisherTrust[] } | null
  sources: { sources: SourceConfig[] } | null
  publishersVersion: number | null
  sourcesVersion: number | null
} = { publishers: null, sources: null, publishersVersion: null, sourcesVersion: null }
const mockLocalTest: LocalTestFile = { path: '/opt/buckyos/etc/config_feed/local.json', present: false, error: null }

function mockPublishers(): PublishersView {
  const merged: EffectivePublisher[] = mockDefaults.publishers.map((entry) => ({ ...entry, origin: 'default', is_default: true }))
  for (const entry of mockState.publishers?.publishers ?? []) {
    const row: EffectivePublisher = { ...entry, origin: 'system', is_default: OFFICIAL_PUBLISHERS.some((did) => did === entry.did) }
    const index = merged.findIndex((item) => item.did === entry.did)
    if (index < 0) merged.push(row)
    else merged[index] = row
  }
  return { publishers: merged, stored: mockState.publishers, version: mockState.publishersVersion, local_test: mockLocalTest, warnings: [], max_trust: MAX_PUBLISHER_TRUST }
}

function mockSources(): SourcesView {
  const merged: EffectiveSource[] = mockDefaults.sources.map((entry) => ({ ...entry, origin: 'default', is_default: true }))
  for (const entry of mockState.sources?.sources ?? []) {
    const row: EffectiveSource = { ...entry, origin: 'system', is_default: mockDefaults.sources.some((item) => item.url === entry.url) }
    const index = merged.findIndex((item) => item.url === entry.url)
    if (index < 0) merged.push(row)
    else merged[index] = row
  }
  return {
    sources: merged, stored: mockState.sources, version: mockState.sourcesVersion, local_test: mockLocalTest,
    limits: { min_interval_secs: 60, max_interval_secs: 30 * 86400, default_interval_secs: 21600, default_channel: 'stable' },
  }
}

function mockValidatePublishers(publishers: PublisherTrust[]) {
  const dids = new Set<string>()
  for (const entry of publishers) {
    if (!/^did:[a-z0-9]+:\S+$/.test(entry.did)) throw new Error(`\`${entry.did}\` is not a DID`)
    if (dids.has(entry.did)) throw new Error(`duplicate publisher \`${entry.did}\``)
    dids.add(entry.did)
    for (const [domain, value] of Object.entries(entry.trust)) {
      if (domain !== '*' && !/^[a-z0-9][a-z0-9_-]*$/.test(domain)) throw new Error(`trust domain \`${domain}\` must be [a-z0-9_-]`)
      if (!Number.isInteger(value) || value > MAX_PUBLISHER_TRUST) throw new Error(`${entry.did}: trust ${value} exceeds ${MAX_PUBLISHER_TRUST}`)
    }
    for (const key of entry.keys) {
      if (key.jwk.kty !== 'OKP' || key.jwk.crv !== 'Ed25519' || typeof key.jwk.x !== 'string') throw new Error(`${entry.did} key \`${key.kid}\`: only Ed25519 OKP keys are accepted`)
    }
  }
}

function mockNormalizeSources(sources: SourceConfig[]): SourceConfig[] {
  const urls = new Set<string>()
  return sources.map((source) => {
    const url = new URL(source.url)
    if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new Error(`source url \`${source.url}\` must be http or https`)
    if (url.username || url.password || url.search || url.hash) throw new Error(`source url \`${source.url}\` must not carry credentials, a query or a fragment`)
    const normalized = url.toString().replace(/\/+$/, '')
    if (urls.has(normalized)) throw new Error(`duplicate source \`${normalized}\``)
    urls.add(normalized)
    if (source.interval_secs < 60 || source.interval_secs > 30 * 86400) throw new Error(`${normalized}: interval_secs must be within 60..=2592000`)
    if (!/^[a-z0-9][a-z0-9_-]*$/.test(source.channel)) throw new Error(`channel \`${source.channel}\` must be [a-z0-9_-]`)
    return { ...source, url: normalized }
  })
}

let mockRevision = 0

async function mockCall<T>(method: string, params: Record<string, unknown>): Promise<RpcResult<T>> {
  await new Promise((resolve) => setTimeout(resolve, 80))
  try {
    switch (method) {
      case 'config_feed.publishers.get': return { data: mockPublishers() as T, error: null }
      case 'config_feed.sources.get': return { data: mockSources() as T, error: null }
      case 'config_feed.publishers.set': {
        if (params.version !== undefined && params.version !== mockState.publishersVersion) throw new Error('config_feed_settings_conflict: reload and try again')
        const publishers = params.publishers as PublisherTrust[]
        mockValidatePublishers(publishers)
        mockState.publishers = { publishers }
        mockState.publishersVersion = ++mockRevision
        return { data: mockPublishers() as T, error: null }
      }
      case 'config_feed.sources.set': {
        if (params.version !== undefined && params.version !== mockState.sourcesVersion) throw new Error('config_feed_settings_conflict: reload and try again')
        mockState.sources = { sources: mockNormalizeSources(params.sources as SourceConfig[]) }
        mockState.sourcesVersion = ++mockRevision
        return { data: mockSources() as T, error: null }
      }
      default: throw new Error(`unknown method ${method}`)
    }
  } catch (error) {
    return { data: null, error }
  }
}
