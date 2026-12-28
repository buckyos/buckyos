import { createContext, useCallback, useLayoutEffect, useSyncExternalStore } from 'react'
import { viewportFor, type ViewportDevice } from '@controls/placement'
import type { EntityEnvelope } from '../../api/types'
import { useOutlineVersion } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useShell } from '../shell/shellContext'

export const noFullscreenInsets = { top: 0, bottom: 0, left: 0, right: 0, toolbarBottom: 0, bottomLeft: { left: 0, bottom: 0, width: 0 } }
export const FullscreenInsets = createContext(noFullscreenInsets)

interface Selection { id: string | null; previous: string | null }
const states = new WeakMap<WorkspaceStore, Map<string, Selection>>()
const listeners = new Set<() => void>()
function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

function select(store: WorkspaceStore, surface: string, next: Selection) {
  let pages = states.get(store)
  if (!pages) { pages = new Map(); states.set(store, pages) }
  pages.set(surface, next)
  for (const notify of listeners) notify()
}

function readable(e: EntityEnvelope | undefined) {
  return !!e && !e.deleted && !e.path_only && e.capabilities.includes('read')
}

export function canFill(store: WorkspaceStore, e: EntityEnvelope, device: ViewportDevice) {
  return readable(e) && device !== 'print' && Boolean(viewportFor(e.placement?.viewport, device)?.fill)
    && (!e.source_id || readable(store.outline.get(e.source_id)))
}

function current(store: WorkspaceStore, surface: string, device: ViewportDevice) {
  const choice = states.get(store)?.get(surface)
  if (choice?.id === null) return null
  const candidates = store.outline.childrenOf(surface).filter((e) => canFill(store, e, device))
  return candidates.find((e) => e.entity_id === choice?.id)?.entity_id
    ?? candidates.find((e) => e.placement?.viewport?.fill === 'primary')?.entity_id ?? null
}

export function useFullscreen(store: WorkspaceStore, surface: string) {
  const { phone } = useShell()
  useOutlineVersion()
  return useSyncExternalStore(subscribe, () => current(store, surface, phone ? 'phone' : 'desktop'))
}

export function showFullscreen(store: WorkspaceStore, cellId: string, device: ViewportDevice = 'phone') {
  const e = store.outline.get(cellId)
  if (!e?.parent_id) return
  if (!canFill(store, e, device)) return
  const previous = current(store, e.parent_id, device)
  if (previous !== cellId) select(store, e.parent_id, { id: cellId, previous: e.placement?.viewport?.fill === 'primary' ? null : previous })
}

export function exitFullscreen(store: WorkspaceStore, surface: string) {
  select(store, surface, { id: null, previous: null })
}

export function useFullscreenBack(store: WorkspaceStore, surface: string, id: string | null, phoneHome?: string) {
  useLayoutEffect(() => {
    if (phoneHome && states.get(store)?.get(surface)?.id === null) showFullscreen(store, phoneHome)
  }, [store, surface, phoneHome])
  const back = useCallback(() => {
    const choice = states.get(store)?.get(surface)
    const previous = choice?.id === id ? choice.previous : null
    select(store, surface, { id: previous ?? phoneHome ?? null, previous: null })
  }, [store, surface, id, phoneHome])
  return id && id !== phoneHome ? back : undefined
}
