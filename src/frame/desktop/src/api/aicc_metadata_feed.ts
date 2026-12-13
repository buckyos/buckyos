/* ── AICC metadata through the configuration subscription (design/arch/config_feed.md) ──
 *
 * `metadata_feed.status`, `metadata_feed.check_now` (admin) and `metadata_items.list`. The feed
 * part is `config_feed::FeedStatus` / `CheckReport` / `ItemSummary` as serialized by Rust
 * (snake_case, timestamps in seconds). The publisher trust table and the source list are system
 * settings edited through Control Panel (`api/config_feed.ts`), not here.
 */

export type FeedSettingOrigin = 'default' | 'system' | 'local_test'

export interface FeedSourceStatus {
  url: string
  origin: FeedSettingOrigin
  enabled: boolean
  channel: string
  interval_secs: number
  last_success_at: number | null
  last_failure_at: number | null
  /** The error recorded at `last_failure_at`. */
  last_error: string | null
  consecutive_failures: number
  next_check_at: number | null
  /** `not_published`, `unchanged`, `accepted`, `rejected`, `merge_rejected`, `fetch_failed`, `store_failed`. */
  last_result: string | null
}

export interface FeedRejection {
  at: number
  url: string | null
  snapshot_iat: number | null
  reason: string
}

export interface FeedPublisherStatus {
  did: string
  /** `null` when the publisher is no longer in the trust table. */
  origin: FeedSettingOrigin | null
  /** Trust per the last-read settings. */
  trust: number
  /** Trust the effective set was composed with; differs until the next pull. */
  trust_in_effect: number | null
  key_ids: string[]
  snapshot: { iat: number; exp: number; obj_id: string; items: number; accepted_at: number | null; fetched_from: string | null } | null
  expired: boolean
  last_rejection: FeedRejection | null
}

export interface FeedTimedError { at: number; message: string }

export interface FeedComposeFailure {
  at: number
  message: string
  publisher: string | null
  snapshot_iat: number | null
}

export interface FeedStatus {
  namespace: string
  /** The compatibility version of the namespace this node follows; 1 is the unversioned address. */
  compat_version: number
  generation: number
  digest: string
  item_count: number
  sources: FeedSourceStatus[]
  publishers: FeedPublisherStatus[]
  conflicts: unknown[]
  unselected: unknown[]
  last_compose_at: number | null
  last_compose_error: FeedComposeFailure | null
  settings_read_at: number | null
  settings_error: FeedTimedError | null
  settings_warnings: string[]
  local_error: FeedTimedError | null
  startup: 'saved_state' | 'recomposed' | 'preinstalled_and_local' | string
  startup_note: string | null
  scheduler_running: boolean
}

export interface MetadataProviderStatus {
  provider_instance_name: string
  metadata_applied_seq: number
  routable: boolean
  last_error?: string
}

export interface MetadataFeedStatus {
  generation: number
  feed: FeedStatus
  providers: MetadataProviderStatus[]
}

export type FeedSourceOutcome =
  | { result: 'not_published' }
  | { result: 'unchanged'; publisher: string; snapshot_iat: number; repaired_items: number }
  | { result: 'accepted'; publisher: string; snapshot_iat: number; new_items: number }
  | { result: 'rejected'; publisher: string | null; snapshot_iat: number | null; reason: string }
  | { result: 'merge_rejected'; publisher: string; snapshot_iat: number; reason: string }
  | { result: 'fetch_failed'; error: string }
  | { result: 'store_failed'; error: string }

export interface FeedCheckReport {
  started_at: number
  sources: { url: string; channel: string; outcome: FeedSourceOutcome }[]
  generation_before: number
  generation: number
  digest_changed: boolean
  compose_error: string | null
}

export interface MetadataFeedCheckNow {
  report: FeedCheckReport
  status: MetadataFeedStatus
}

export type MetadataItemOrigin =
  | { type: 'preinstalled' }
  | { type: 'publisher'; did: string; snapshot_iat: number }
  | { type: 'local'; layer_id: string }

export interface MetadataShadowedCandidate {
  origin: MetadataItemOrigin
  trust: number
  iat: number
  obj_id: string
  schema_version: number
  /** `lower_trust`, `older`, `local_override`, `not_trusted`, … (`message` for `invalid`). */
  reason: { reason: string; message?: string }
}

export interface MetadataItemSummary {
  /** `model_driver`, `provider_rules`, `provider_pricing`, `known_provider`, `logical_tree`. */
  kind: string
  id: string
  obj_id: string
  iat: number
  schema_version: number
  origin: MetadataItemOrigin
  trust: number
  shadowed: MetadataShadowedCandidate[]
}

export interface MetadataItemsList {
  generation: number
  items: MetadataItemSummary[]
}

type Raw = Record<string, unknown>

const record = (value: unknown): Raw => (value && typeof value === 'object' && !Array.isArray(value) ? value as Raw : {})
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const num = (value: unknown, fallback = 0): number => (typeof value === 'number' && Number.isFinite(value) ? value : fallback)
const numOrNull = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) ? value : null)
const strOrNull = (value: unknown): string | null => (typeof value === 'string' ? value : null)
const settingOrigin = (value: unknown): FeedSettingOrigin => (value === 'system' || value === 'local_test' ? value : 'default')

function toTimedError(value: unknown): FeedTimedError | null {
  const raw = record(value)
  return typeof raw.message === 'string' ? { at: num(raw.at), message: raw.message } : null
}

function toFeedStatus(value: unknown): FeedStatus {
  const raw = record(value)
  const compose = record(raw.last_compose_error)
  return {
    namespace: strOrNull(raw.namespace) ?? 'aicc',
    compat_version: Math.max(1, Math.trunc(num(raw.compat_version, 1))),
    generation: num(raw.generation),
    digest: strOrNull(raw.digest) ?? '',
    item_count: num(raw.item_count),
    sources: list(raw.sources).map(record).map((source) => ({
      url: String(source.url ?? ''),
      origin: settingOrigin(source.origin),
      enabled: source.enabled !== false,
      channel: strOrNull(source.channel) ?? 'stable',
      interval_secs: num(source.interval_secs),
      last_success_at: numOrNull(source.last_success_at),
      last_failure_at: numOrNull(source.last_failure_at),
      last_error: strOrNull(source.last_error),
      consecutive_failures: num(source.consecutive_failures),
      next_check_at: numOrNull(source.next_check_at),
      last_result: strOrNull(source.last_result),
    })),
    publishers: list(raw.publishers).map(record).map((publisher) => {
      const snapshot = record(publisher.snapshot)
      const rejection = record(publisher.last_rejection)
      return {
        did: String(publisher.did ?? ''),
        origin: publisher.origin == null ? null : settingOrigin(publisher.origin),
        trust: num(publisher.trust, -1),
        trust_in_effect: numOrNull(publisher.trust_in_effect),
        key_ids: list(publisher.key_ids).filter((kid): kid is string => typeof kid === 'string'),
        snapshot: typeof snapshot.iat === 'number' ? {
          iat: snapshot.iat,
          exp: num(snapshot.exp),
          obj_id: String(snapshot.obj_id ?? ''),
          items: num(snapshot.items),
          accepted_at: numOrNull(snapshot.accepted_at),
          fetched_from: strOrNull(snapshot.fetched_from),
        } : null,
        expired: publisher.expired === true,
        last_rejection: typeof rejection.reason === 'string' ? {
          at: num(rejection.at), url: strOrNull(rejection.url), snapshot_iat: numOrNull(rejection.snapshot_iat), reason: rejection.reason,
        } : null,
      }
    }),
    conflicts: list(raw.conflicts),
    unselected: list(raw.unselected),
    last_compose_at: numOrNull(raw.last_compose_at),
    last_compose_error: typeof compose.message === 'string' ? {
      at: num(compose.at), message: compose.message, publisher: strOrNull(compose.publisher), snapshot_iat: numOrNull(compose.snapshot_iat),
    } : null,
    settings_read_at: numOrNull(raw.settings_read_at),
    settings_error: toTimedError(raw.settings_error),
    settings_warnings: list(raw.settings_warnings).filter((warning): warning is string => typeof warning === 'string'),
    local_error: toTimedError(raw.local_error),
    startup: strOrNull(raw.startup) ?? 'saved_state',
    startup_note: strOrNull(raw.startup_note),
    scheduler_running: raw.scheduler_running === true,
  }
}

export function toMetadataFeedStatus(value: unknown): MetadataFeedStatus {
  const raw = record(value)
  return {
    generation: num(raw.generation),
    feed: toFeedStatus(raw.feed),
    providers: list(raw.providers).map(record).map((provider) => ({
      provider_instance_name: String(provider.provider_instance_name ?? ''),
      metadata_applied_seq: num(provider.metadata_applied_seq),
      routable: provider.routable !== false,
      ...(typeof provider.last_error === 'string' ? { last_error: provider.last_error } : {}),
    })),
  }
}

export function toMetadataFeedCheckNow(value: unknown): MetadataFeedCheckNow {
  const raw = record(value)
  const report = record(raw.report)
  return {
    report: {
      started_at: num(report.started_at),
      sources: list(report.sources).map(record).map((source) => ({
        url: String(source.url ?? ''),
        channel: strOrNull(source.channel) ?? 'stable',
        outcome: record(source.outcome) as unknown as FeedSourceOutcome,
      })),
      generation_before: num(report.generation_before),
      generation: num(report.generation),
      digest_changed: report.digest_changed === true,
      compose_error: strOrNull(report.compose_error),
    },
    status: toMetadataFeedStatus(raw.status),
  }
}

function toOrigin(value: unknown): MetadataItemOrigin {
  const raw = record(value)
  if (raw.type === 'publisher') return { type: 'publisher', did: String(raw.did ?? ''), snapshot_iat: num(raw.snapshot_iat) }
  if (raw.type === 'local') return { type: 'local', layer_id: String(raw.layer_id ?? '') }
  return { type: 'preinstalled' }
}

export function toMetadataItemsList(value: unknown): MetadataItemsList {
  const raw = record(value)
  return {
    generation: num(raw.generation),
    items: list(raw.items).map(record).map((item) => ({
      kind: String(item.kind ?? ''),
      id: String(item.id ?? ''),
      obj_id: String(item.obj_id ?? ''),
      iat: num(item.iat),
      schema_version: num(item.schema_version),
      origin: toOrigin(item.origin),
      trust: num(item.trust),
      shadowed: list(item.shadowed).map(record).map((candidate) => {
        const reason = record(candidate.reason)
        return {
          origin: toOrigin(candidate.origin),
          trust: num(candidate.trust),
          iat: num(candidate.iat),
          obj_id: String(candidate.obj_id ?? ''),
          schema_version: num(candidate.schema_version),
          reason: { reason: String(reason.reason ?? ''), ...(typeof reason.message === 'string' ? { message: reason.message } : {}) },
        }
      }),
    })),
  }
}

/** A local override that hides a published version of the same item. */
export interface ShadowedPublication {
  item: MetadataItemSummary
  /** The newest publisher candidate the override hides. */
  publication: MetadataShadowedCandidate & { origin: { type: 'publisher'; did: string; snapshot_iat: number } }
}

export function shadowedPublications(items: readonly MetadataItemSummary[]): ShadowedPublication[] {
  const found: ShadowedPublication[] = []
  for (const item of items) {
    if (item.origin.type !== 'local') continue
    const published = item.shadowed
      .filter((candidate): candidate is ShadowedPublication['publication'] => candidate.origin.type === 'publisher')
      .sort((left, right) => right.iat - left.iat)[0]
    if (published) found.push({ item, publication: published })
  }
  return found
}

/** A source whose latest attempt failed (enabled sources only). */
export function sourceFailing(source: FeedSourceStatus): boolean {
  return source.enabled && source.last_failure_at !== null
    && (source.last_success_at === null || source.last_failure_at > source.last_success_at)
}

/** Providers whose inventory has not caught up with `generation`, or that are not routable. */
export function providersBehind(status: MetadataFeedStatus): MetadataProviderStatus[] {
  return status.providers.filter((provider) => !provider.routable || provider.metadata_applied_seq < status.generation)
}

/** In-browser stand-in for the mock runtime: one default source, the official publisher, a local override. */
export class MockMetadataFeed {
  private generation = 27
  private lastSuccessAt = Math.floor(Date.now() / 1000) - 3 * 3600
  private readonly publishedAt = Math.floor(Date.UTC(2026, 11, 3) / 1000)
  /** `?feedCompat=2` shows the card of a node on a later compatibility version. */
  private readonly compatVersion = Math.max(1, Math.trunc(Number(new URLSearchParams(globalThis.location?.search ?? '').get('feedCompat')) || 1))

  status(providerNames: readonly string[]): MetadataFeedStatus {
    const now = Math.floor(Date.now() / 1000)
    return {
      generation: this.generation,
      providers: providerNames.map((name) => ({ provider_instance_name: name, metadata_applied_seq: this.generation, routable: true })),
      feed: {
        namespace: 'aicc',
        compat_version: this.compatVersion,
        generation: this.generation,
        digest: 'mock',
        item_count: 42,
        sources: [{
          url: 'https://buckyos.org/config_feed', origin: 'default', enabled: true, channel: 'stable', interval_secs: 21600,
          last_success_at: this.lastSuccessAt, last_failure_at: null, last_error: null, consecutive_failures: 0,
          next_check_at: this.lastSuccessAt + 21600, last_result: 'unchanged',
        }],
        publishers: [{
          did: 'did:web:buckyos.org', origin: 'default', trust: 100, trust_in_effect: 100, key_ids: ['did:web:buckyos.org#feed-1'],
          snapshot: { iat: this.publishedAt, exp: this.publishedAt + 30 * 86400, obj_id: 'cfgfeed:mock', items: 41, accepted_at: this.lastSuccessAt, fetched_from: 'https://buckyos.org/config_feed' },
          expired: false, last_rejection: null,
        }],
        conflicts: [],
        unselected: [],
        last_compose_at: this.lastSuccessAt,
        last_compose_error: null,
        settings_read_at: now,
        settings_error: null,
        settings_warnings: [],
        local_error: null,
        startup: 'saved_state',
        startup_note: null,
        scheduler_running: true,
      },
    }
  }

  checkNow(providerNames: readonly string[]): MetadataFeedCheckNow {
    this.lastSuccessAt = Math.floor(Date.now() / 1000)
    return {
      report: {
        started_at: this.lastSuccessAt,
        sources: [{ url: 'https://buckyos.org/config_feed', channel: 'stable', outcome: { result: 'unchanged', publisher: 'did:web:buckyos.org', snapshot_iat: this.publishedAt, repaired_items: 0 } }],
        generation_before: this.generation,
        generation: this.generation,
        digest_changed: false,
        compose_error: null,
      },
      status: this.status(providerNames),
    }
  }

  items(): MetadataItemsList {
    const published = { type: 'publisher' as const, did: 'did:web:buckyos.org', snapshot_iat: this.publishedAt }
    return {
      generation: this.generation,
      items: [
        {
          kind: 'model_driver', id: 'openai', obj_id: 'cfgitem:local-openai', iat: 0, schema_version: 1,
          origin: { type: 'local', layer_id: 'local' }, trust: 900,
          shadowed: [{ origin: published, trust: 100, iat: this.publishedAt, obj_id: 'cfgitem:openai', schema_version: 1, reason: { reason: 'local_override' } }],
        },
        { kind: 'model_driver', id: 'anthropic', obj_id: 'cfgitem:anthropic', iat: this.publishedAt, schema_version: 1, origin: published, trust: 100, shadowed: [] },
        { kind: 'logical_tree', id: 'default', obj_id: 'cfgitem:tree', iat: this.publishedAt - 86400, schema_version: 1, origin: { type: 'preinstalled' }, trust: 0, shadowed: [] },
      ],
    }
  }
}
