import { useLayoutEffect } from 'react'
import { located, placeItem, type LatLon } from '@controls/map'
import type { QueryRow } from '../../api/types'
import { useWorkspaceSettings } from '../../state/settings'
import { useEntity, useStore } from '../../state/hooks'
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

/** A schema may suggest a look when a note is about one of its records. */
export function useNoteLook(table?: string) {
  const { value } = useWorkspaceSettings()
  const schema = useEntity(table ?? '')?.schema_id
  const theme = value.theme as { note_looks?: Record<string, string>; styles?: Record<string, { for?: string; title?: string }> } | undefined
  const id = schema && theme?.note_looks?.[schema]
  const style = id && theme?.styles?.[id]
  return id && style && style.for === 'note' && typeof style.title === 'string' ? { id, title: style.title } : null
}
