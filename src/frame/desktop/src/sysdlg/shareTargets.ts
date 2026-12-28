/**
 * Opens the app a share was handed to (design §3.10) with the share id alone: MessageHub and HomeStation ask nfs-server
 * for the content (`handedOff`) and report the outcome back (`reportShareDelivery`).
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

/** The target app's own page for a share, on this origin. */
export const shareTargetAddress = (handoff: ShareHandoff) => systemAppAddress(handoff.launch.appId, appPath('', { share: handoff.share_id }))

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
    const payload = { kind: 'messagehub', entityId: null, context: hub.defaultContext(), shareId: handoff.share_id }
    desktopUIStore.openAppWindow('messagehub', { launch: { requestId, payload } })
    return
  }
  desktopUIStore.openAppWindow('homestation', { launch: { requestId, payload: { shareId: handoff.share_id } } })
}
