export interface UpgradeWork {
  sid: string
  title: string
  upstream: string
}

const isRecord = (value: unknown): value is Record<string, unknown> => !!value && typeof value === 'object' && !Array.isArray(value)

export function upgradeWorkOf(read: unknown): { upgrade: string; upstream: string } | null {
  const state = isRecord(read) && isRecord(read.state) ? read.state : null
  const result = state && isRecord(state.result) ? state.result.result : null
  if (!isRecord(result) || typeof result.upgrade !== 'string' || !result.upgrade) return null
  return { upgrade: result.upgrade, upstream: typeof result.upstream === 'string' ? result.upstream.trim() : '' }
}

export function upgradeWorks(read: Array<{ sid: string; title: string; finishedAt: number; work: { upgrade: string; upstream: string } | null }>): Record<string, UpgradeWork> {
  const works: Record<string, UpgradeWork> = {}
  for (const { sid, title, work } of [...read].sort((a, b) => a.finishedAt - b.finishedAt)) {
    if (work) works[work.upgrade] = { sid, title, upstream: work.upstream }
  }
  return works
}
