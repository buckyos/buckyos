/**
 * Opens the app a share was handed to (design §3.10). MessageHub needs its
 * own viewer context in the launch payload; HomeStation takes `compose`.
 * Both apps report the outcome back with `reportShareDelivery`.
 */

import type { ShareHandoff } from '../api/shares'
import type { HomeStationCompose } from '../app/homestation/launch'
import { appPath, systemAppAddress } from '../app/standalone/address'
import { desktopUIStore } from '../models/DesktopUIDataModel'

/** A post handed to HomeStation without a share record (an AI Workspace work): a HomeStation window in the Desktop
 * (`zoneOrigin` null), else HomeStation's page on the Zone host (`zoneOrigin`) in a new tab. */
export function composeInHomeStation(compose: HomeStationCompose, zoneOrigin: string | null) {
  if (zoneOrigin === null) {
    desktopUIStore.openAppWindow('homestation', { launch: { requestId: crypto.randomUUID(), payload: { compose } } })
    return
  }
  window.open(`${zoneOrigin}${systemAppAddress('homestation', appPath('', { compose: JSON.stringify(compose) }))}`, '_blank', 'noopener')
}

export async function openShareTarget(handoff: ShareHandoff) {
  const requestId = crypto.randomUUID()
  if (handoff.launch.appId === 'messagehub') {
    const { getMessageHubStore } = await import('../app/messagehub/store')
    const hub = getMessageHubStore()
    try {
      await hub.initialize()
    } catch {
      // the view reports load errors itself
    }
    const payload = { kind: 'messagehub', entityId: null, context: hub.defaultContext(), share: handoff.launch.payload.share }
    desktopUIStore.openAppWindow('messagehub', { launch: { requestId, payload } })
    return
  }
  desktopUIStore.openAppWindow('homestation', { launch: { requestId, payload: handoff.launch.payload } })
}
