import { isConfigFeedConflict, type PublisherKey, type PublisherTrust } from '../../../../api/config_feed'

export type Translate = (key: string, fallback?: string, variables?: Record<string, string | number>) => string

/** The same rules the services apply (config_feed `validate_name`, `normalize_source_url`). */
export const NAME_PATTERN = /^[a-z0-9][a-z0-9_-]{0,63}$/
export const DID_PATTERN = /^did:[a-z0-9]+:\S+$/

export const ANY_DOMAIN = '*'
/** The domain of package signatures (design/pikg/types.md §7): above 0 makes a publisher's package signatures trusted. */
export const PIKG_DOMAIN = 'pikg'
/** The domain of model Apps: a trusted publisher supplies the weights the local inference engine runs. */
export const LOCAL_MODELS_DOMAIN = 'local-models'
/** Domains the system's own users read; the dialog offers them and says what each one governs. */
export const KNOWN_DOMAINS = [ANY_DOMAIN, 'aicc', LOCAL_MODELS_DOMAIN, PIKG_DOMAIN] as const
/** Domains whose trust reaches beyond configuration; `*` covers them unless they have their own value. */
export const SENSITIVE_DOMAINS = [LOCAL_MODELS_DOMAIN, PIKG_DOMAIN] as const

/** config_feed `trust_for`: the domain's value, else `*`, else -1. */
export function trustFor(trust: Record<string, number>, domain: string): number {
  return trust[domain] ?? trust[ANY_DOMAIN] ?? -1
}

export function validDomain(domain: string): boolean {
  return domain === ANY_DOMAIN || NAME_PATTERN.test(domain)
}

/** A whole number not above `max`; negative values mean "not allowed". */
export function parseTrust(value: string, max: number): number | null {
  const text = value.trim()
  if (!/^-?\d+$/.test(text)) return null
  const number = Number(text)
  return Number.isSafeInteger(number) && number <= max ? number : null
}

export function validSourceUrl(value: string): boolean {
  try {
    const url = new URL(value.trim())
    return (url.protocol === 'http:' || url.protocol === 'https:') && !!url.hostname
      && !url.username && !url.password && !url.search && !url.hash
  } catch {
    return false
  }
}

export function normalizeSourceUrl(value: string): string {
  return new URL(value.trim()).toString().replace(/\/+$/, '')
}

/** An Ed25519 public key in JWK form; anything else is refused by the services. */
export function parseJwk(text: string): Record<string, unknown> | null {
  try {
    const value = JSON.parse(text.trim()) as unknown
    if (!value || typeof value !== 'object' || Array.isArray(value)) return null
    const jwk = value as Record<string, unknown>
    return jwk.kty === 'OKP' && jwk.crv === 'Ed25519' && typeof jwk.x === 'string' && /^[A-Za-z0-9_-]{43}$/.test(jwk.x) ? jwk : null
  } catch {
    return null
  }
}

/** `config-feed keygen` prints a whole entry; pasting it into the key field fills the form. */
export function parsePublisherEntry(text: string): PublisherTrust | null {
  try {
    const value = JSON.parse(text.trim()) as Record<string, unknown>
    if (!value || typeof value.did !== 'string' || !Array.isArray(value.keys)) return null
    const keys = value.keys.flatMap((key): PublisherKey[] => {
      const entry = key as Record<string, unknown>
      const jwk = typeof entry?.kid === 'string' ? parseJwk(JSON.stringify(entry.jwk ?? null)) : null
      return jwk ? [{ kid: entry.kid as string, jwk }] : []
    })
    const trust = value.trust && typeof value.trust === 'object' && !Array.isArray(value.trust)
      ? Object.fromEntries(Object.entries(value.trust as Record<string, unknown>).filter((entry): entry is [string, number] => Number.isInteger(entry[1])))
      : {}
    return keys.length === value.keys.length ? { did: value.did, keys, trust } : null
  } catch {
    return null
  }
}

/** `*` first, then the named domains. */
export function trustEntries(trust: Record<string, number>): [string, number][] {
  return Object.entries(trust).sort(([left], [right]) => (left === ANY_DOMAIN ? -1 : right === ANY_DOMAIN ? 1 : left.localeCompare(right)))
}

/** Not allowed anywhere: every value is below 0, or there is none. */
export function notTrusted(trust: Record<string, number>): boolean {
  return Object.values(trust).every((value) => value < 0)
}

export function trustSummary(t: Translate, trust: Record<string, number>): string {
  const list = trustEntries(trust)
    .map(([domain, value]) => `${domain === ANY_DOMAIN ? t('settings.configFeed.anyDomain', 'all domains') : domain} ${value}`)
    .join(' · ')
  return t('settings.configFeed.trustSummary', 'Trust: {{list}}', { list: list || '—' })
}

export function intervalText(t: Translate, seconds: number, locale: string): string {
  if (seconds < 3600) return t('settings.configFeed.minutes', '{{count}} min', { count: Math.round(seconds / 60).toLocaleString(locale) })
  return t('settings.configFeed.hours', '{{count}} h', { count: (seconds / 3600).toLocaleString(locale, { maximumFractionDigits: 1 }) })
}

export function saveErrorText(t: Translate, error: unknown): string {
  if (isConfigFeedConflict(error)) return t('settings.configFeed.conflict', 'Someone else changed these settings. The list was reloaded; try again.')
  const detail = error instanceof Error ? error.message : String(error ?? '')
  return t('settings.configFeed.saveFailed', 'Not saved: {{detail}}', { detail })
}
