import { createContext, useSyncExternalStore } from 'react'
import { isDataControl } from '@controls/contract'
import type { EntityEnvelope, Json } from '../../api/types'
import { Emitter } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'

type Ref = { entity_id: string }
export type HeaderBinding = Ref & ({ record_id: string; field_id: string } | { aggregate: 'count' }) & {
  prefix?: string; suffix?: string; separator?: string
}
export type ReadingHeader = { title?: string; title_field?: HeaderBinding; details?: HeaderBinding[]; art?: string }
type Link = Ref & { id?: string; icon?: string; label?: string; art?: string; target?: Ref }
type ReadingItem = Ref & { art?: string; phone?: 'separate' }
type Region = { items: ReadingItem[]; layout?: 'single' | 'split' | 'columns' }
type Reading = { nav?: Link[]; header?: ReadingHeader; regions?: Region[] }
export const ReadingContext = createContext(false)
export const readingKey = (id: string) => 'surface:' + id + '/reading'
const windows = new WeakMap<WorkspaceStore, Map<string, string | null>>()
const events = new Emitter()

export function readingTarget(store: WorkspaceStore, surface: string, id: string | null) {
  let targets = windows.get(store)
  if (!targets) windows.set(store, targets = new Map())
  targets.set(surface, id)
  events.emit()
}

export function useReadingTarget(store: WorkspaceStore, surface: string) {
  return useSyncExternalStore(events.subscribe, () => windows.get(store)?.get(surface) ?? null)
}

export function readable(e?: EntityEnvelope): e is EntityEnvelope {
  return !!e && !e.deleted && !e.path_only && e.capabilities.includes('read')
}

export function resolveReading(value: Json | undefined, surface: string, get: (id: string) => EntityEnvelope | undefined) {
  const config = value as Reading | undefined
  const seen = new Set<string>()
  const options = new Map<string, ReadingItem>()
  const child = (ref: Ref, parent: string) => {
    const e = typeof ref?.entity_id === 'string' ? get(ref.entity_id) : undefined
    if (!readable(e) || e.parent_id !== parent || (e.source_id && !readable(get(e.source_id)))) return
    if (e.type_id === 'buckyos.cell' || (e.kind && isDataControl(e.kind))) return e
  }
  const regions = (Array.isArray(config?.regions) ? config.regions : []).flatMap(region => {
    if (!Array.isArray(region?.items)) return []
    const items = region.items.flatMap(ref => {
      const e = child(ref, surface)
      if (!e || seen.has(e.entity_id)) return []
      seen.add(e.entity_id)
      options.set(e.entity_id, ref)
      return [e]
    })
    const layout = region.layout === 'columns' || region.layout === 'split' ? region.layout : 'single'
    return items.length ? [{ items, layout }] : []
  })
  const nav = (Array.isArray(config?.nav) ? config.nav : []).flatMap(link => {
    const page = typeof link?.entity_id === 'string' ? get(link.entity_id) : undefined
    if (!readable(page) || page.kind !== 'surface' || (link.target && !child(link.target, page.entity_id))) return []
    return [{ ...link, label: typeof link.label === 'string' ? link.label : page.title || page.name || page.entity_id }]
  })
  return { regions, nav, header: config?.header, seen, options }
}

export type ReadingLayout = ReturnType<typeof resolveReading>
