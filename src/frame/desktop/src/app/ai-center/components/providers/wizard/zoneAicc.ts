// "BuckyOS AICC": another Zone's AICC added as a Provider (notepads/aicc-zone-aicc-provider-todo.md §4.6).
import type { ValidationResult } from '../../../../../api/aicc_mgr'

export const ZONE_AICC_PROFILE = 'zone-aicc'

/** The host of another Zone typed as `zone-b.example.com`, `did:web:zone-b.example.com` or an https URL; `null`
 * when it is not one. */
export function zoneAiccHost(input: string): string | null {
  let text = input.trim().toLowerCase()
  if (!text) return null
  if (text.startsWith('did:web:')) {
    text = decodeURIComponent(text.slice('did:web:'.length).split(':')[0] ?? '')
  } else if (/^https?:\/\//.test(text)) {
    try { text = new URL(text).host } catch { return null }
  }
  return /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)*(?::\d{1,5})?$/.test(text) ? text : null
}

/** The kRPC endpoint of a Zone's AICC. */
export function zoneAiccBaseUrl(host: string): string {
  return `https://${host}/kapi/aicc`
}

/** The host of a Provider base URL, for the `credit:<host>` currency its cost is reported in. */
export function baseUrlHost(baseUrl: string): string {
  try { return new URL(baseUrl).host } catch { return '' }
}

export type ZoneAiccHintKind = 'models' | 'authentication' | 'protocol'

/** The first `provider.validate` failure a BuckyOS AICC explains in its own words. */
export function zoneAiccHintKind(result: ValidationResult): ZoneAiccHintKind | undefined {
  const kinds = new Set((result.error_details ?? []).map((detail) => detail.kind))
  return (['authentication', 'protocol', 'models'] as const).find((kind) => kinds.has(kind))
}
