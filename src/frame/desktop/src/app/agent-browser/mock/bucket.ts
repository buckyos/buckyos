/* A bucket of the mock runtime, kept in this page: the same `LibraryStore` calls as the websdk's bucket client, with
 * ETags and `If-Match`. The reflow bucket (mock/reflow.ts) and the Spider library (mock/spider.ts) are one each. */

import type { LibraryStore } from '../reflow/library'

export interface MockBucket {
  store: LibraryStore
  put(key: string, body: Uint8Array | string): void
  read(key: string): string | null
  remove(key: string): void
  keys(prefix?: string): string[]
}

const encoder = new TextEncoder()
const decoder = new TextDecoder()
let writes = 0

const contentTypeOf = (key: string) => (key.endsWith('.html') ? 'text/html; charset=utf-8' : key.endsWith('.json') ? 'application/json' : 'application/octet-stream')

/** `ready`: what every call waits for first (what the bucket starts with). */
export function mockBucket(ready: () => Promise<unknown>): MockBucket {
  const objects = new Map<string, { bytes: Uint8Array<ArrayBuffer>; contentType: string; etag: string }>()
  const put = (key: string, body: Uint8Array | string) => {
    objects.set(key, { bytes: typeof body === 'string' ? encoder.encode(body) : new Uint8Array(body), contentType: contentTypeOf(key), etag: `"mock-${++writes}"` })
  }
  const store: LibraryStore = {
    async listObjects(_bucketId, { prefix = '', delimiter, start_after }) {
      await ready()
      const items: { key: string; size: number }[] = []
      const prefixes = new Set<string>()
      for (const key of [...objects.keys()].sort()) {
        if (!key.startsWith(prefix) || (start_after && key <= start_after)) continue
        const rest = key.slice(prefix.length)
        const cut = delimiter ? rest.indexOf(delimiter) : -1
        if (delimiter && cut >= 0) prefixes.add(prefix + rest.slice(0, cut + delimiter.length))
        else items.push({ key, size: objects.get(key)!.bytes.byteLength })
      }
      return { items, common_prefixes: [...prefixes] }
    },
    async fetchObject(_bucketId, key) {
      await ready()
      const object = objects.get(key)
      if (!object) throw Object.assign(new Error(`no such key: ${key}`), { code: 'no_such_key' })
      return new Response(object.bytes, { headers: { 'Content-Type': object.contentType, ETag: object.etag } })
    },
    async putBytes(_bucketId, key, body, options) {
      await ready()
      if (options?.if_match !== undefined && objects.get(key)?.etag !== options.if_match) throw Object.assign(new Error('the current etag differs'), { code: 'precondition_failed' })
      put(key, body)
      return {}
    },
    async delete(_bucketId, key) {
      await ready()
      return { deleted: objects.delete(key) }
    },
  }
  return {
    store,
    put,
    read(key) {
      const object = objects.get(key)
      return object ? decoder.decode(object.bytes) : null
    },
    remove(key) {
      objects.delete(key)
    },
    keys: (prefix = '') => [...objects.keys()].filter((key) => key.startsWith(prefix)).sort(),
  }
}
