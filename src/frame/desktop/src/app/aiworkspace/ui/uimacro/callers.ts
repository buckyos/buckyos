/* Who uses a macro: the buttons and event handlers that run it, and those whose front-end macro calls it. Shown before a
 * shared macro is edited. */

import { useCallback } from 'react'
import type { EntityEnvelope, EventBindings, KeyedContent, UiBinding } from '../../api/types'
import { useLoad, useOutlineVersion, useStore } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { readable } from '../canvas/reading'

export interface MacroCaller { block: EntityEnvelope; surface: EntityEnvelope | undefined; event: string; binding: UiBinding | null; how: 'runs' | 'calls' }

export async function callersOf(store: WorkspaceStore, wishId: string): Promise<MacroCaller[]> {
  const blocks = store.outline.all().filter((e) => !e.deleted && readable(e) && (e.on_events?.length ?? 0) > 0)
  const found = await Promise.all(blocks.map(async (block): Promise<MacroCaller[]> => {
    const read = await store.readBatched<KeyedContent<{ on?: EventBindings }>>(block.entity_id).catch(() => null)
    const out: MacroCaller[] = []
    for (const [event, bound] of Object.entries(read?.content.payload.on ?? {})) {
      for (const handler of Array.isArray(bound) ? bound : [bound]) {
        if (handler?.kind !== 'wish') continue
        const how = handler.wish_id === wishId ? 'runs' : Object.values(handler.ui?.backends ?? {}).some((b) => b.wish_id === wishId) ? 'calls' : null
        const surface = store.outline.ancestors(block.entity_id).map((id) => store.outline.get(id)).find((e) => e?.kind === 'surface')
        if (how) out.push({ block, surface, event, binding: handler.ui ?? null, how })
      }
    }
    return out
  }))
  return found.flat()
}

export function useMacroCallers(wishId: string): MacroCaller[] | undefined {
  const store = useStore()
  const version = useOutlineVersion()
  return useLoad(useCallback(() => callersOf(store, wishId), [store, wishId]), version).data
}
