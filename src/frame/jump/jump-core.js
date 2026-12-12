import { jumpToInvoke, parseInvokeUrl, invokeToZoneUrl, invokeToJump, formatInvokeUrl, normalizeZoneHostname } from './invoke.js'

export const STORAGE_KEY = 'buckyos.jump'

export function readPreference(storage) {
  try {
    const p = JSON.parse(storage.getItem(STORAGE_KEY))
    const host = normalizeZoneHostname(p.current_zone_hostname)
    if (host) return { current_zone_hostname: host, then: ['browser', 'client'].includes(p.then) ? p.then : 'ask' }
  } catch {}
  return null
}

export function writePreference(storage, hostname, then) {
  try {
    if (!hostname) storage.removeItem(STORAGE_KEY)
    else {
      const host = normalizeZoneHostname(hostname)
      if (!host || !['ask', 'browser', 'client'].includes(then)) return false
      storage.setItem(STORAGE_KEY, JSON.stringify({ current_zone_hostname: host, then }))
    }
    return true
  } catch { return false }
}

export function plan(href, storage, publicBase) {
  const url = new URL(href)
  const isPublic = url.origin === publicBase
  if (isPublic && url.pathname === '/') return { kind: 'settings', preference: readPreference(storage) }
  const raw = jumpToInvoke(href, publicBase)
  const call = parseInvokeUrl(raw)
  if (!isPublic) return { kind: 'bound', raw, browser: invokeToZoneUrl(raw), host: call.targetHost, action: call.action }
  const preference = readPreference(storage)
  const { zone, choose, ...business } = call.params
  return {
    kind: 'choose', raw, action: call.action, candidate: zone, host: preference?.current_zone_hostname,
    then: choose ? 'ask' : preference?.then || 'ask',
    bind(host) {
      const client = formatInvokeUrl(call.action, business, host)
      return { client, browser: invokeToZoneUrl(client), qr: invokeToJump(client) }
    },
  }
}
