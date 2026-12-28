/* What the Block menu asks of other parts of the window (UI 框架 PRD §10.5), and what asks for the Block menu, without
 * depending on them.
 *
 * "Permissions…" (`block.permissions`): the per-entity permissions view (PRD §8.4) belongs to the permissions editor. It
 * registers itself with `onOpenPermissions`; until one is registered, the request falls back to what the canvas offers now
 * (the right panel's collaboration tab, the workspace-level grants). */

import type { WorkspaceStore } from '../../state/store'

export interface PermissionsRequest {
  /** The entity whose permissions are shown: the Block, or the data it shows when `dataId` is given. */
  entityId: string
  /** The data entity the Block shows, if any (the view may offer both). */
  dataId: string | null
  /** The person has no `manage` there: only "my permissions" is shown, read-only. */
  readOnly: boolean
}

type Listener = (request: PermissionsRequest) => void
const listeners = new WeakMap<WorkspaceStore, Listener>()

/** Register the per-entity permissions view; returns the unregister function. The newest registration answers. */
export function onOpenPermissions(store: WorkspaceStore, listener: Listener): () => void {
  listeners.set(store, listener)
  return () => { listeners.delete(store) }
}

/** Ask for the permissions view of an entity; false when no view is registered (the caller falls back). */
export function openPermissions(store: WorkspaceStore, request: PermissionsRequest): boolean {
  const last = listeners.get(store)
  if (!last) return false
  last(request)
  return true
}

// ---- the Block's whole menu asked for by its content (a data control's title row ⋯, PRD §6.2, §10.3)

type MenuListener = (blockId: string, anchor: HTMLElement) => void
const menuListeners = new WeakMap<WorkspaceStore, MenuListener>()

/** Register the host that opens a Block's menu (the canvas); returns the unregister function. The newest one answers. */
export function onOpenBlockMenu(store: WorkspaceStore, listener: MenuListener): () => void {
  menuListeners.set(store, listener)
  return () => { menuListeners.delete(store) }
}

/** Open the menu of Block `blockId` under `anchor`; false when no host shows Block menus here (a control's own page). */
export function openBlockMenu(store: WorkspaceStore, blockId: string, anchor: HTMLElement): boolean {
  const last = menuListeners.get(store)
  if (!last) return false
  last(blockId, anchor)
  return true
}
