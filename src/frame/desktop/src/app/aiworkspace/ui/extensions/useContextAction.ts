import { useCallback } from 'react'
import { useEntity, useLoad, useStore, useVersion } from '../../state/hooks'
import { surfaceOf } from '../controls/schedule/params'
import { readable } from '../canvas/reading'

type Action = { instance: { entity_id: string }; source: { entity_id: string }; record_id?: string; title?: string }
export type Kind = 'record' | 'calendar' | 'discussion'

/** Resolve an action against the record's own table. A menu never runs the instance itself. */
export function useAction(surface: string | undefined, kind: Kind, source: string, record?: string) {
  const store = useStore()
  const version = useVersion('e:' + surface)
  const load = useCallback(async () => surface ? await store.readBatched<{ payload: { config?: {
    context_actions?: Partial<Record<Kind, Action | Action[]>>
  } } }>(surface) : null, [store, surface])
  const { data: page, error } = useLoad(load, version)
  const configured = page && page.entity_id === surface && !error ? page.content.payload.config?.context_actions?.[kind] : null
  const action = (Array.isArray(configured) ? configured : [configured]).find(a =>
    a?.source?.entity_id === source && (!a.record_id || a.record_id === record))
  const cell = useEntity(action?.instance?.entity_id ?? '')
  const data = useEntity(source)
  return action && readable(data) && readable(cell) && cell.view_type === 'html' ? action : undefined
}

export function useRecordAction(cell: string | undefined, source: string) {
  const store = useStore()
  const title = useAction(surfaceOf(store, cell), 'record', source)?.title
  return typeof title === 'string' ? title : undefined
}
