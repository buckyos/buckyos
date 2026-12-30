/* The address of a document, or of a paragraph in it: it opens over the canvas of the Block it names. */

import type { EntityEnvelope } from '../../api/types'
import { aiwsT } from '../../i18n'
import { targetQuery, workspacePageUrl } from '../../links'
import type { WorkspaceStore } from '../../state/store'
import { surfaceOf } from '../controls/schedule/params'

/** The Blocks that show `id` on canvases the user can open, in the canvases' order. */
export function placesOf(store: WorkspaceStore, id: string): { cell: EntityEnvelope; surface: EntityEnvelope }[] {
  return store.outline.all().flatMap((cell) => {
    if (cell.type_id !== 'buckyos.cell' || cell.source_id !== id || cell.deleted) return []
    const surfaceId = surfaceOf(store, cell.entity_id)
    const surface = surfaceId ? store.outline.get(surfaceId) : undefined
    return surface && !surface.deleted && !surface.path_only ? [{ cell, surface }] : []
  })
}

export function documentLink(store: WorkspaceStore, cell: EntityEnvelope, surface: EntityEnvelope, at?: string | null): string {
  const info = store.session.info()
  const inner = { page: 'document' as const, at }
  const page = workspacePageUrl(info.public_base, info.title, { id: surface.entity_id, title: surface.title ?? surface.name ?? '' }, cell.entity_id, inner)
  if (page) return page
  const url = new URL(window.location.href)
  url.search = targetQuery(surface.entity_id, cell.entity_id, inner).toString()
  return url.toString()
}

export function copyDocumentLink(store: WorkspaceStore, link: string) {
  const refused = () => store.notify('info', aiwsT('aiworkspace.blockui.linkManual', { link }))
  if (!navigator.clipboard) { refused(); return }
  void navigator.clipboard.writeText(link).then(() => store.notify('info', aiwsT('aiworkspace.blockui.linkCopied')), refused)
}
