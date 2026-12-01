/* ── An `OpenAppRequest` in the desktop: from an App's frame, or from `/?open-app=…` ── */

import type { MouseEvent } from 'react'
import type { AppOpenReply } from 'buckyos/app-frame'
import type { AppOpenRequest } from 'buckyos/open-app'
import { desktopUIStore } from '../models/DesktopUIDataModel'
import { agentGuide } from './agent-setup/guide'
import { AGENT_GUIDE_APP_ID } from './agent-setup/model'
import { launchOfPath } from './launchPath'
import { systemAppOfAddress } from './standalone/address'

export function openAppRequest(request: Omit<AppOpenRequest, 'zone'>): AppOpenReply {
  const { apps } = desktopUIStore.getSnapshot()
  const app = apps.find((item) => item.id === request.app) ?? apps.find((item) => item.logicalAppId === request.app || item.appInstanceId === request.app)
  if (!app) return { ok: false, code: 'not_found' }
  if (app.id === AGENT_GUIDE_APP_ID) {
    void agentGuide.open()
    return { ok: true }
  }
  if (!app.loader) return { ok: false, code: 'unsupported' }
  desktopUIStore.openAppWindow(app.id, {
    path: request.path,
    launch: launchOfPath(app, request.path),
    windowPath: request.window,
    mode: request.mode,
  })
  return { ok: true }
}

/** A system app's own address (`/messagehub?…`, `/app/files?path=…`) opens that app where this page opens apps; false
 * for any other address. */
export function openAppAddress(address: string): boolean {
  const target = systemAppOfAddress(address)
  return target !== null && openAppRequest(target).ok
}

/** A plain click on a link to a system app's address: that app here, not another page. */
export function openAppLink(event: MouseEvent<HTMLAnchorElement>) {
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
  if (openAppAddress(event.currentTarget.getAttribute('href') ?? '')) event.preventDefault()
}
