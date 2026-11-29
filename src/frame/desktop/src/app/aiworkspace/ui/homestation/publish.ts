/* “发布到 HomeStation…” (HomeStation UI 改进 P3): this workspace, or the canvas shown, handed to HomeStation's composer
 * as a work card — the address and title now, the summary and cover made by HomeStation from the reference (work.ts).
 * A Desktop window opens a HomeStation window; a workspace page of its own (a tab, a phone) opens HomeStation's page on
 * the Zone host in a new tab. Who may open the address stays as decided here (Q9). */

import type { HomeStationCompose } from '../../../homestation/launch'
import { composeInHomeStation } from '../../../../sysdlg/shareTargets'
import type { EntityEnvelope, WorkspaceInfo } from '../../api/types'
import { workspacePageUrl, zoneOrigin } from '../../links'

/** The post to start, or null when workspaces have no page address here. */
export function homeStationCompose(info: WorkspaceInfo, surface: EntityEnvelope | null): HomeStationCompose | null {
  const title = (surface ? surface.title ?? surface.name : null) || info.title
  const url = workspacePageUrl(info.public_base, info.title, surface ? { id: surface.entity_id, title } : null)
  if (!url) return null
  return { link: { url, title: [...title].slice(0, 120).join('') }, category: 'work', work: { workspaceId: info.workspace_id, ...(surface ? { surfaceId: surface.entity_id } : {}) } }
}

/** `desktop`: this page is a Desktop window (the shell has no home of its own). False when there is no address. */
export function publishToHomeStation(info: WorkspaceInfo, surface: EntityEnvelope | null, desktop: boolean): boolean {
  const compose = homeStationCompose(info, surface)
  if (!compose) return false
  composeInHomeStation(compose, desktop ? null : zoneOrigin())
  return true
}
