/* "画布 ▸ 页面设置…" (UI 框架 PRD §4.1.2): the page settings of the canvas (its icon and page background) live in the
 * title zone's icon popover; the menu entry asks that popover to open. */

import type { WorkspaceStore } from '../../state/store'
import { Emitter, perWorkspace } from '../../state/emitter'

const settings = perWorkspace(() => new Emitter())

export function onPageSettings(store: WorkspaceStore, listener: () => void) {
  return settings(store).subscribe(listener)
}

export function requestPageSettings(store: WorkspaceStore) {
  settings(store).emit()
}
