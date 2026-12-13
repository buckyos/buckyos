import { useCallback, useMemo, useState, useSyncExternalStore } from 'react'
import { boundIds, relativeDayNumber, resolveRelTimeMs } from 'buckyos'
import { currentStops, selectedStops, scheduleFilter, stopFields, stopOrder, textOf, type ScheduleParams, type StopFields } from '@controls/stops'
import type { FilterNode, Json, QueryRow, TableBase } from '../../../api/types'
import { aiwsT } from '../../../i18n'
import { Emitter } from '../../../state/emitter'
import { useEntity, useLoad, useStore, useUserState, useVersion } from '../../../state/hooks'
import type { WorkspaceStore } from '../../../state/store'
import { useRecords } from '../data/records'

type Target = { entity_id?: string; record_id?: string }
type Declaration = Partial<Record<'summary' | 'places' | 'choices' | 'stops' | 'table' | 'map' | 'photos' | 'footprints', Target>> & { fields?: unknown }
type Params = Partial<ScheduleParams> & { schedule?: Declaration }
type Choice = { record: string; from: 'map' | 'table' | 'bar'; params: string }
const sessions = new WeakMap<WorkspaceStore, { events: Emitter; bySurface: Map<string, Choice> }>()
function session(store: WorkspaceStore) {
  let state = sessions.get(store)
  if (!state) {
    state = { events: new Emitter(), bySurface: new Map() }
    sessions.set(store, state)
  }
  return state
}

const keyOf = (id: string) => 'surface:' + id + '/params'
const defaults: ScheduleParams = { day: 'all', member: '', route: '', tag: '' }
const paramsOf = (declared: Params, personal: Partial<ScheduleParams>) => {
  const out = { ...defaults }
  for (const k of Object.keys(out) as (keyof ScheduleParams)[]) {
    if (typeof declared[k] !== 'string') continue
    out[k] = typeof personal[k] === 'string' ? personal[k] : declared[k]
  }
  return out
}

export function selectedStop(store: WorkspaceStore, surfaceId: string) {
  return session(store).bySurface.get(surfaceId)?.record
}

export function chronological(fields: StopFields, base?: TableBase | null) {
  return stopOrder(fields, date => relativeDayNumber('date', date, { base }))
}

export function atScheduleTime(rows: readonly QueryRow[], groups: readonly QueryRow[], source: string, choices: string | undefined,
  f: StopFields, base: TableBase | null, now: number, person?: string) {
  const today = relativeDayNumber('datetime', new Date(now).toISOString(), { base })
  const day = (value: string) => relativeDayNumber('date', value, { base })
  const eligible = selectedStops(rows, groups, source, choices ?? '', f.choice, f.selected)
  const status = currentStops(eligible, f, today, day, now, row => {
    const n = day(textOf(row.values[f.date]))
    const time = textOf(row.values[f.time])
    const tz = textOf(row.values[f.timezone])
    return n === null || !time ? null : resolveRelTimeMs('D' + n + 'T' + time, { base: tz && base ? { ...base, tz } : base })
  }, person)
  return { today, status }
}

/** Resolve once when the complete daily view arrives. Subsequent edits and scrolling belong to the reader. */
export function useInitialDayStop(day: number | null, rows: readonly QueryRow[], ready: boolean, source: string,
  choices: string | undefined, fields: StopFields, base: TableBase | null) {
  const store = useStore()
  const [opened] = useState(Date.now)
  const [initial, setInitial] = useState<string | null>()
  const waiting = day !== null && initial === undefined
  const { snapshot: groups } = useRecords(waiting ? choices : undefined)
  if (waiting && ready && !groups.loading && base) {
    const { today, status } = atScheduleTime(rows, groups.rows, source, choices, fields, base, opened, store.session.principal ?? undefined)
    const stop = status.current[0] ?? status.next[0]
    setInitial(today === day && !groups.error ? stop?.record_id ?? null : null)
  }
  return { initial: initial ?? undefined, cancel: () => { if (waiting) setInitial(null) } }
}

export function useSchedule(id: string | undefined, role: 'map' | 'table' | 'bar' | 'photos') {
  const store = useStore()
  const target = useEntity(id ?? '')
  const surfaceId = role === 'bar' ? id ?? '' : target?.parent_id ?? ''
  const ver = useVersion('e:' + surfaceId)
  const read = useCallback(async () => {
    if (!surfaceId) return null
    const surface = await store.readBatched<{ payload: { config?: { params?: Params } } }>(surfaceId)
    return { id: surfaceId, ver, config: surface.content.payload.config?.params }
  }, [surfaceId, store, ver])
  const loaded = useLoad(read)
  const declared = loaded.data?.id === surfaceId && loaded.data.ver === ver ? loaded.data.config : undefined
  const refs = declared?.schedule
  const map = useEntity(textOf(refs?.map?.entity_id))
  const table = useEntity(textOf(refs?.table?.entity_id))
  const stops = useEntity(textOf(refs?.stops?.entity_id))
  const places = useEntity(textOf(refs?.places?.entity_id))
  const choices = useEntity(textOf(refs?.choices?.entity_id))
  const summary = useEntity(textOf(refs?.summary?.entity_id))
  const matching = !!refs && (role === 'bar' || role === 'photos' || (role === 'map' ? refs.map : refs.table)?.entity_id === id)
  const invalid = matching && (!map || !table || !stops || !places || map.kind !== 'map' || table.view_type !== 'table' ||
    map.parent_id !== surfaceId || table.parent_id !== surfaceId || table.source_id !== stops.entity_id ||
    !boundIds(map.bindings?.places).includes(places.entity_id) || !boundIds(map.bindings?.stops).includes(stops.entity_id) ||
    (refs?.choices && (!choices || !boundIds(map.bindings?.choices).includes(choices.entity_id))) || (refs?.summary && !summary))
  const denied = matching && [map, table, stops, places, summary, choices].some(e => e && !e.capabilities.includes('read'))
  const loading = Boolean(id && surfaceId && !loaded.error && (loaded.loading || loaded.data?.ver !== ver || loaded.data?.id !== surfaceId))
  const unavailable = denied ? aiwsT('aiworkspace.blocks.data.unreadable') : invalid || (!matching && role !== 'map') ? aiwsT('aiworkspace.map.invalidBindings') : null
  const error = id ? loaded.error || (!loading && unavailable) || null : null
  const enabled = matching && !error && !loading
  const fields = useMemo(() => stopFields(refs?.fields ?? map?.config?.stop_fields), [refs, map])
  const key = keyOf(surfaceId)
  const personal = useUserState<ScheduleParams>(key)
  const params = paramsOf(enabled && declared ? declared : {}, personal ?? {})
  const { snapshot: tags } = useRecords(enabled && params.tag ? places?.entity_id : undefined)
  const paramKey = JSON.stringify(params)
  const state = session(store)
  const selection = useSyncExternalStore(state.events.subscribe, () => state.bySurface.get(surfaceId))
  const filter: FilterNode | null = enabled ? scheduleFilter(params, fields, tags.rows) : null
  const update = (patch: Partial<ScheduleParams> | null) => {
    if (!enabled || !declared) return
    const previous = paramsOf(declared, store.userState.get<ScheduleParams>(key) ?? {})
    const next = patch ? { ...previous, ...patch } : null
    store.userState.set(key, next as Json)
    state.bySurface.delete(surfaceId)
    state.events.emit()
  }
  const select = (record: string, from: Choice['from'], patch?: Partial<ScheduleParams>) => {
    if (!enabled) return
    if (patch) update(patch)
    state.bySurface.set(surfaceId, { record, from, params: patch ? JSON.stringify({ ...params, ...patch }) : paramKey })
    state.events.emit()
  }
  return {
    enabled, surfaceId, loading: loading || tags.loading, error: error || tags.error, fields, params, paramKey, filter, update, select,
    selected: enabled && selection?.params === paramKey ? selection : undefined,
    mapId: enabled ? map?.entity_id : undefined, tableId: enabled ? table?.entity_id : undefined,
    placesId: enabled ? places?.entity_id : undefined, stopsId: enabled ? stops?.entity_id : undefined,
    choicesId: enabled ? choices?.entity_id : undefined, summaryId: enabled ? summary?.entity_id : undefined, refs,
  }
}
