/* The address and match rules of the owner's Spider library as the App applies them: the normalized URL and site
 * name of an address (Agent Browser Protocol §5), the match rules a reading source states (Personal Site Protocol
 * §3.1), and the handle of the bucket the library is read from. They are the rules of the `site` command and of the
 * Agent Service; all three are checked against doc/opendan/protocol/fixtures/reflow_vectors.json. */

export class UrlError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'UrlError'
  }
}

/** `www.example.com` → `www-example-com`; a name without a dash gets `-host`. */
export function siteOfHost(host: string): string {
  const name = host.toLowerCase().replace(/\.$/, '')
  if (!/^[a-z0-9._-]+$/.test(name)) throw new UrlError(`unsupported host name: ${host}`)
  const site = name.replaceAll('.', '-')
  return site.includes('-') ? site : `${site}-host`
}

/** WHATWG serialization without fragment and credentials; http(s) only. */
export function normalizeUrl(input: string): { url: string; host: string; path: string } {
  let url: URL
  try {
    url = new URL(input.trim())
  } catch {
    throw new UrlError(`not a URL: ${input}`)
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new UrlError(`only http(s) addresses are taken: ${input}`)
  url.hash = ''
  url.username = ''
  url.password = ''
  return { url: url.href, host: url.hostname.replace(/\.$/, ''), path: url.pathname }
}

// ── Match rules ──

export interface MatchRule {
  host: string
  path?: string
}

/** `*` matches any run of characters, `/` included; the rest is literal. */
export function pathMatches(pattern: string, path: string): boolean {
  const parts = pattern.split('*')
  if (parts.length === 1) return pattern === path
  if (!path.startsWith(parts[0])) return false
  let at = parts[0].length
  for (const part of parts.slice(1, -1)) {
    const found = path.indexOf(part, at)
    if (found < 0) return false
    at = found + part.length
  }
  const last = parts[parts.length - 1]
  return path.length - at >= last.length && path.endsWith(last)
}

export function rulesMatch(rules: MatchRule[], address: { host: string; path: string }): boolean {
  return rules.some((rule) => rule.host === address.host && pathMatches(rule.path ?? '/*', address.path))
}

// ── The bucket ──

/** The part of the websdk `BucketClient` the App uses. */
export interface LibraryStore {
  listObjects(bucketId: string, req: { prefix?: string; delimiter?: string; start_after?: string }): Promise<{
    items: { key: string; size: number }[]
    common_prefixes: string[]
    next_start_after?: string
  }>
  fetchObject(bucketId: string, key: string): Promise<Response>
  putBytes(bucketId: string, key: string, body: Uint8Array | string, options?: { contentType?: string; if_match?: string }): Promise<unknown>
  delete(bucketId: string, key: string): Promise<unknown>
}

/** A bucket the App reads (the owner's Spider library): where it is and who is looking at it. */
export interface Library {
  store: LibraryStore
  bucketId: string
  userId: string
}
