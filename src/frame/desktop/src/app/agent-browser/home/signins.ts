/* Which of the owner's sources use a sign-in of the Agent's browser (TODO §3.6 block 4): a source whose website has the
 * signed-in host, or a host of the same website. The website of a host is told roughly, without the public suffix
 * list: its last two labels, or three under a country code's `co.`, `com.`, … (`news.yahoo.co.jp` → `yahoo.co.jp`). */

import type { Spider, SpiderSource } from '../site/data'
import { normalizeUrl } from '../site/urls'

/** Second-level labels under a two-letter country domain that names are registered beneath (`yahoo.co.jp`). */
const SECOND_LEVEL = new Set(['ac', 'co', 'com', 'edu', 'go', 'gov', 'ne', 'net', 'or', 'org'])

/** The website a host belongs to, roughly: its last two labels, or three under a country's `co.`, `com.`, … */
export function siteDomain(host: string): string {
  const labels = host.toLowerCase().replace(/\.$/, '').split('.')
  const keep = labels.length >= 3 && labels[labels.length - 1].length === 2 && SECOND_LEVEL.has(labels[labels.length - 2]) ? 3 : 2
  return labels.slice(-keep).join('.')
}

function hostsOf(source: SpiderSource): string[] {
  const hosts = source.match.map((rule) => rule.host)
  try {
    if (source.home_url) hosts.push(normalizeUrl(source.home_url).host)
  } catch { /* not an address */ }
  return hosts
}

/** The sources that read a website with this sign-in: the same host, or a host of the same website. */
export function sourcesUsing(spider: Spider | null, host: string): SpiderSource[] {
  const domain = siteDomain(host)
  return (spider?.sources ?? []).filter((source) => hostsOf(source).some((item) => item === host || siteDomain(item) === domain))
}
