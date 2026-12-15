import { useCallback, useSyncExternalStore } from 'react'
import { boundIds, relativeDayNumber } from 'buckyos'
import { stopOrder, type StopFields } from '@controls/stops'
import type { CellPayload, EntityEnvelope, KeyedContent, TableBase } from '../../../api/types'
import { aiwsT } from '../../../i18n'
import { Emitter } from '../../../state/emitter'
import { useLoad, useStore, useVersion } from '../../../state/hooks'
import type { WorkspaceStore } from '../../../state/store'
import { usePresetFilter } from './presets'
import { paramExpression, readParams, surfaceOf, useSurfaceParams } from './params'

type Choice = { record: string; source: string; from: 'map' | 'table' | 'extension'; params: string }
const sessions = new WeakMap<WorkspaceStore, { events: Emitter; bySurface: Map<string, Choice> }>()
function session(store: WorkspaceStore) {
  let state = sessions.get(store)
  if (!state) {
    state = { events: new Emitter(), bySurface: new Map() }
    sessions.set(store, state)
  }
  return state
}

function focus(store: WorkspaceStore, surfaceId: string, choice: Choice) {
  const state = session(store)
  state.bySurface.set(surfaceId, choice)
  state.events.emit()
}

export function selectedStop(store: WorkspaceStore, surfaceId: string, source?: string) {
  const item = session(store).bySurface.get(surfaceId)
  return !source || item?.source === source ? item?.record : undefined
}

export async function locateRecord(store: WorkspaceStore, surfaceId: string, sourceId: string, recordId: string) {
  const [surface, source, params] = await Promise.all([
    store.session.read<KeyedContent<{ kind?: string }>>(surfaceId),
    store.session.read(sourceId, { kind: 'table_record', record_id: recordId }),
    readParams(store, surfaceId),
  ])
  if (surface.content.payload.kind !== 'surface' || source.type_id !== 'buckyos.table-source') throw new Error(aiwsT('aiworkspace.map.invalidBindings'))
  focus(store, surfaceId, { record: recordId, source: sourceId, from: 'extension', params: JSON.stringify(params.values) })
}

export function chronological(fields: StopFields, base?: TableBase | null) {
  return stopOrder(fields, date => relativeDayNumber('date', date, { base }))
}

export function useLinkedRecord(id?: string, sourceId?: string) {
  const store = useStore()
  const surfaceId = surfaceOf(store, id) ?? ''
  const params = useSurfaceParams(surfaceId)
  const paramKey = JSON.stringify(params.values)
  const state = session(store)
  const selection = useSyncExternalStore(state.events.subscribe, () => state.bySurface.get(surfaceId))
  const enabled = Boolean(sourceId && surfaceId && !params.loading && !params.error)
  return {
    enabled, surfaceId, paramKey, loading: params.loading, error: params.error, params,
    select(record: string, from: Choice['from']) {
      if (enabled && sourceId) focus(store, surfaceId, { record, source: sourceId, from, params: paramKey })
    },
    selected: enabled && selection?.source === sourceId && selection?.params === paramKey ? selection : undefined,
  }
}

export function useMapView(map: EntityEnvelope | undefined, stopsId?: string) {
  const store = useStore()
  const selector = stopsId ? map?.binding_selectors?.[stopsId] : undefined
  const tableId = selector?.kind === 'table_view' ? selector.cell_id : undefined
  const list = map?.config?.list as { entity_id?: string } | undefined
  const listId = selector?.kind === 'table_query' && typeof list?.entity_id === 'string' ? list.entity_id : tableId
  const selection = useLinkedRecord(stopsId ? map?.entity_id : undefined, stopsId)
  const { surfaceId, params } = selection
  const local = !!listId && surfaceOf(store, listId) === surfaceId
  const version = useVersion('e:' + listId)
  const view = useLoad(useCallback(async () => {
    if (!listId) return null
    const { payload } = (await store.readBatched<KeyedContent<CellPayload>>(listId)).content
    const valid = tableId ? payload.view?.type === 'table' : local && payload.view?.type === 'html'
    if (!valid || payload.source_ref?.entity_id !== stopsId) throw new Error(aiwsT('aiworkspace.map.invalidBindings'))
    return { listId, version, refs: payload.bindings, presets: payload.config?.filter_presets }
  }, [store, listId, tableId, local, version, stopsId]))
  const preset = usePresetFilter(local ? view.data?.presets : undefined, params.values)
  const loading = preset.loading || selection.loading || !!(listId && !view.error && (view.data?.listId !== listId || view.data.version !== version))
  const refs = local && !loading && !view.error ? view.data?.refs : undefined
  const day = map?.config?.day
  const dayValue = paramExpression(day) ? params.values[day.$param] : day
  return {
    ...selection, preset, loading, error: selection.error || view.error,
    filtered: params.definitions.some(d => params.values[d.id] != null && params.values[d.id] !== d.all_value),
    day: typeof dayValue === 'string' ? dayValue : undefined,
    refs, itemFields: map?.config?.item_fields, mapId: map?.entity_id, stopsId, placesId: boundIds(map?.bindings?.places)[0],
    tableId: local ? tableId : undefined, listId: local ? listId : undefined,
  }
}
