/* "Insert an instance of this control" from places that are not the canvas (the Workspace controls dialog): the open
 * canvas listens and opens its insert catalog at the definition. */

import type { WorkspaceStore } from '../../state/store'
import { perWorkspace } from '../../state/emitter'

type Listener = (defEntityId: string) => void
const listenersOf = perWorkspace(() => new Set<Listener>())

/** Ask the open canvas to insert an instance; false when no canvas listens. */
export function requestInsertDefinition(store: WorkspaceStore, defEntityId: string): boolean {
  const listeners = listenersOf(store)
  for (const listener of listeners) listener(defEntityId)
  return listeners.size > 0
}

export function onInsertDefinition(store: WorkspaceStore, listener: Listener): () => void {
  const listeners = listenersOf(store)
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}
