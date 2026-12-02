/* Package versions as the library compares them (PIKG rule 4): semantic versions, read leniently — `1`, `1.2` and
 * `v1.2.3` are `1.0.0`, `1.2.0`, `1.2.3` — with prerelease ordering. A newer version is a greater one, never just
 * another one. */

interface Parsed { core: [number, number, number]; pre: string[] }

function parse(version: string): Parsed | null {
  const text = version.trim().replace(/^v/, '').replace(/\+.*$/, '')
  const dash = text.indexOf('-')
  const core = (dash < 0 ? text : text.slice(0, dash)).split('.')
  if (core.length === 0 || core.length > 3 || core.some((p) => !/^\d+$/.test(p))) return null
  const nums = core.map(Number)
  while (nums.length < 3) nums.push(0)
  const pre = dash < 0 ? [] : text.slice(dash + 1).split('.')
  if (pre.some((p) => p === '')) return null
  return { core: [nums[0], nums[1], nums[2]], pre }
}

function comparePre(a: string[], b: string[]): number {
  if (a.length === 0 || b.length === 0) return a.length === b.length ? 0 : a.length === 0 ? 1 : -1
  for (let i = 0; i < Math.max(a.length, b.length); i += 1) {
    if (i >= a.length) return -1
    if (i >= b.length) return 1
    const [x, y] = [a[i], b[i]]
    const [nx, ny] = [/^\d+$/.test(x), /^\d+$/.test(y)]
    if (nx && ny) { if (Number(x) !== Number(y)) return Number(x) < Number(y) ? -1 : 1 } else if (nx !== ny) return nx ? -1 : 1
    else if (x !== y) return x < y ? -1 : 1
  }
  return 0
}

/** `< 0`, `0`, `> 0` as `a` is lower, equal or higher; `null` when either is not a version. */
export function compareVersions(a: string, b: string): number | null {
  const [x, y] = [parse(a), parse(b)]
  if (!x || !y) return null
  for (let i = 0; i < 3; i += 1) if (x.core[i] !== y.core[i]) return x.core[i] < y.core[i] ? -1 : 1
  return comparePre(x.pre, y.pre)
}

/** Whether `candidate` is a newer version than `current` (an unreadable one never is). */
export function isNewerVersion(candidate: string | null | undefined, current: string | null | undefined): boolean {
  if (!candidate || !current) return false
  const c = compareVersions(candidate, current)
  return c !== null && c > 0
}

/** Why the library refused a version (PIKG rule 4: `LIBRARY_PACKAGE_INVALID` with `data.version_rejection`), as a
 * sentence; `null` for any other failure. */
export function versionRefusal(error: unknown, t: (key: string, vars?: Record<string, string | number>) => string): string | null {
  const data = (error as { code?: string; data?: Record<string, unknown> } | null)?.data
  const rejection = data?.version_rejection as { code?: string; version?: string; installed?: string; offered?: string } | undefined
  if (!rejection?.code) return null
  if (rejection.code === 'downgrade') return t('aiworkspace.ext.version.downgrade', { installed: rejection.installed ?? '?', offered: rejection.offered ?? '?' })
  if (rejection.code === 'same_version_different_content') return t('aiworkspace.ext.version.sameVersion', { version: rejection.version ?? '?' })
  return t('aiworkspace.ext.version.invalid', { version: rejection.version ?? '?' })
}
