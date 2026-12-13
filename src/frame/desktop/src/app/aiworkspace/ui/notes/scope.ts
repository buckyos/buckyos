import { useLayoutEffect } from 'react'
import { located, placeItem, type LatLon } from '@controls/map'
import type { QueryRow } from '../../api/types'
import { useStore } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'

type Listed = () => [string, string][]
const views = new WeakMap<WorkspaceStore, Map<string, Listed>>()
const position = new WeakMap<WorkspaceStore, LatLon>()

export function useDiscussionRecords(block: string, records: Listed) {
  const store = useStore()
  useLayoutEffect(() => {
    const entries = views.get(store) ?? new Map<string, Listed>()
    views.set(store, entries)
    entries.set(block, records)
    return () => { if (entries.get(block) === records) entries.delete(block) }
  }, [store, block, records])
}

export function discussionRecords(store: WorkspaceStore, surface: string) {
  const visible = new Map<string, Set<string>>()
  for (const block of store.outline.descendants(surface)) {
    const listed = views.get(store)?.get(block.entity_id)
    if (!listed) continue
    for (const [source, id] of listed()) {
      const ids = visible.get(source) ?? new Set<string>()
      ids.add(id)
      visible.set(source, ids)
    }
  }
  return visible
}

export function rememberPosition(store: WorkspaceStore, point: LatLon) {
  position.set(store, point)
}

export function proximity(store: WorkspaceStore) {
  const here = position.get(store)
  if (!here) return
  const rad = Math.PI / 180
  return (row: QueryRow) => {
    const p = placeItem(row.record_id, row.values)
    if (!located(p)) return Infinity
    return Math.sin((p.lat - here.lat) * rad / 2) ** 2 +
      Math.cos(here.lat * rad) * Math.cos(p.lat * rad) * Math.sin((p.lon - here.lon) * rad / 2) ** 2
  }
}
