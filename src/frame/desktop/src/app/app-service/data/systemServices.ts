import type { SystemServiceSetting } from './types'

export function systemServiceSettings(rows: unknown): SystemServiceSetting[] {
  if (!Array.isArray(rows)) throw new Error('Missing system services')
  const seen = new Set<string>()
  return rows.map((row) => {
    const id = row?.service_id
    if (typeof id !== 'string' || !/^[a-z][a-z0-9-]*$/.test(id) || seen.has(id) || typeof row.enabled !== 'boolean') {
      throw new Error('Invalid system service setting')
    }
    seen.add(id)
    return { serviceId: id, enabled: row.enabled }
  })
}
