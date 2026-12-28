/* A name for exactly this content: SHA-256 of its JSON with sorted keys. Written out here because `crypto.subtle` is
 * missing on a page served over plain http, where a Zone on the local network may be used. */

export function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map((v) => canonical(v === undefined ? null : v)).join(',')}]`
  if (value && typeof value === 'object') {
    const entries = Object.entries(value).filter(([, v]) => v !== undefined).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    return `{${entries.map(([k, v]) => `${JSON.stringify(k)}:${canonical(v)}`).join(',')}}`
  }
  return JSON.stringify(value)
}

const K = new Uint32Array(64)
const H0 = new Uint32Array(8)
for (let n = 2, i = 0; i < 64; n++) {
  let prime = true
  for (let d = 2; d * d <= n; d++) if (n % d === 0) { prime = false; break }
  if (!prime) continue
  const frac = (x: number) => Math.floor((x - Math.floor(x)) * 0x100000000)
  if (i < 8) H0[i] = frac(Math.sqrt(n))
  K[i++] = frac(Math.cbrt(n))
}

export function sha256Hex(text: string): string {
  const data = new TextEncoder().encode(text)
  const blocks = new Uint8Array(((data.length + 72) >> 6) * 64)
  blocks.set(data)
  blocks[data.length] = 0x80
  const view = new DataView(blocks.buffer)
  view.setUint32(blocks.length - 8, Math.floor(data.length / 0x20000000))
  view.setUint32(blocks.length - 4, (data.length << 3) >>> 0)
  const h = H0.slice()
  const w = new Uint32Array(64)
  const rot = (x: number, n: number) => (x >>> n) | (x << (32 - n))
  for (let at = 0; at < blocks.length; at += 64) {
    for (let i = 0; i < 16; i++) w[i] = view.getUint32(at + i * 4)
    for (let i = 16; i < 64; i++) {
      const a = w[i - 15], b = w[i - 2]
      w[i] = w[i - 16] + (rot(a, 7) ^ rot(a, 18) ^ (a >>> 3)) + w[i - 7] + (rot(b, 17) ^ rot(b, 19) ^ (b >>> 10))
    }
    const v = h.slice()
    for (let i = 0; i < 64; i++) {
      const t1 = (v[7] + (rot(v[4], 6) ^ rot(v[4], 11) ^ rot(v[4], 25)) + ((v[4] & v[5]) ^ (~v[4] & v[6])) + K[i] + w[i]) | 0
      const t2 = ((rot(v[0], 2) ^ rot(v[0], 13) ^ rot(v[0], 22)) + ((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]))) | 0
      v.copyWithin(1, 0, 7)
      v[4] += t1
      v[0] = t1 + t2
    }
    for (let i = 0; i < 8; i++) h[i] += v[i]
  }
  return Array.from(h, (x) => x.toString(16).padStart(8, '0')).join('')
}

export const digestOf = (value: unknown): string => sha256Hex(canonical(value))
