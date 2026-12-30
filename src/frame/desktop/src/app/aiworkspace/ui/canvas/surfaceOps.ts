/* Surface operations and insertion choices (non-component helpers of the canvas tools). */

import { randomId } from '../../api/ids'
import type { EntityEnvelope, Operation } from '../../api/types'
import { aiwsT } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import { orderKeyAfter, SURFACES_ROOT } from '../surfaces/tree'

/** Every canvas the caller may read, through the canvas folders (UI 框架 PRD §4.1.1, Q5) — also the folders it may
 * not read, the outline's path nodes, to the canvases it may — in tree order. */
export const surfacesOf = (store: WorkspaceStore) => surfacesIn(store, SURFACES_ROOT)

export function surfacesIn(store: WorkspaceStore, folderId: string): EntityEnvelope[] {
  const out: EntityEnvelope[] = []
  const walk = (parentId: string) => {
    for (const e of store.outline.treeChildrenOf(parentId)) {
      if (e.type_id !== 'buckyos.container') continue
      if (e.kind === 'surface') { if (!e.path_only) out.push(e) } else if (e.kind === 'folder') walk(e.entity_id)
    }
  }
  walk(folderId)
  return out
}

/** Duplicate a canvas (内核架构改进 D05, T5-4): its Blocks and the data it owns are copied, everything else is
 * referenced; wishes and definitions are shared, and buttons go on reading the Blocks they were copied with. */
export function duplicateSurfaceOps(store: WorkspaceStore, surfaceId: string): { ops: Operation[]; surfaceId: string } {
  const surface = store.outline.get(surfaceId)
  if (!surface) throw new Error(surfaceId)
  const seed = randomId('d')
  const parentId = surface.parent_id ?? SURFACES_ROOT
  return {
    surfaceId: store.core.clone_id(seed, surfaceId),
    ops: [{ op: 'tree.clone', source_id: surfaceId, parent_id: parentId, order_key: orderKeyAfter(store, parentId, surfaceId), id_seed: seed,
      title: aiwsT('aiworkspace.shell.switcher.duplicateTitle', { title: surface.title ?? surface.name ?? surfaceId }) }],
  }
}

/** Create a Surface with its canvas content folder in one commit (§4.1), optionally with a preset icon, at the end of a
 * canvas folder (`parentId`, the top level by default) or right after `afterId` there. Both names follow the title
 * (the core gives `-2`, `-3` … to one already used among the siblings, PRD Q5). */
export function createSurfaceOps(store: WorkspaceStore, title: string, mode: 'free' | 'flow', icon?: string | null, parentId: string = SURFACES_ROOT, afterId: string | null = null): { ops: Operation[]; surfaceId: string } {
  const core = store.core
  const surfaceId = randomId('sf')
  const folderId = `${surfaceId}-content`
  const lastFolder = store.outline.childrenOf('canvas-content').at(-1)?.order_key
  return {
    surfaceId,
    ops: [
      { op: 'entity.create', entity_id: folderId, type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: core.order_key_between(lastFolder, undefined), payload: { kind: 'folder', title, system: 'surface_content', surface_id: surfaceId } },
      { op: 'entity.create', entity_id: surfaceId, type_id: 'buckyos.container', parent_id: parentId, order_key: orderKeyAfter(store, parentId, afterId), payload: { kind: 'surface', layout: { mode }, title, content_folder_id: folderId, ...(icon ? { icon } : {}) } },
    ],
  }
}

