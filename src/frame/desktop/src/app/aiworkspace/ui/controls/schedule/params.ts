import { useCallback, useSyncExternalStore } from 'react'
import type { Json } from '../../../api/types'
import { Emitter } from '../../../state/emitter'
import { useEntity, useLoad, useStore, useUserState, useVersion } from '../../../state/hooks'
import type { WorkspaceStore } from '../../../state/store'

export type Param = {
  id: string; title?: string; type: 'number' | 'text' | 'date' | 'select' | 'record' | 'person'
  options?: (string | number | { value: string | number; label?: string })[]
  from?: { entity_id?: string; table?: string; field: string }
  default?: Json
}
type Values = Record<string, Json>
type Config = { definitions?: Param[]; defaults?: Values; schedule?: unknown }
const keyOf = (id: string) => 'surface:' + id + '/params'
const links = new WeakMap<WorkspaceStore, { initial: URLSearchParams; released: Set<string>; emitter: Emitter; version: number }>()
const locationParams = () => new URLSearchParams(typeof window === 'undefined' ? '' : window.location.search)
const initial = locationParams()

function release(state: { version: number; emitter: Emitter }) {
  state.version += 1
  state.emitter.emit()
}

function linkState(store: WorkspaceStore) {
  let state = links.get(store)
  if (!state) {
    const now = locationParams()
    state = { initial: [...now.keys()].some(k => k.startsWith('p.')) ? now : initial, released: new Set(), emitter: new Emitter(), version: 0 }
    links.set(store, state)
  }
  return state
}

export function surfaceOf(store: WorkspaceStore, id?: string) {
  return id ? store.outline.ancestors(id).find(i => store.outline.get(i)?.kind === 'surface') : undefined
}

export function linkValue(store: WorkspaceStore, id: string, key: string) {
  const state = linkState(store)
  const target = state.initial.get('id')
  const value = state.initial.get('p.' + key)
  if (value === null || state.released.has(id + '/' + key)) return null
  return !target || target === id || surfaceOf(store, target) === id ? value : null
}

export function releaseParams(store: WorkspaceStore, id: string, keys: string[]) {
  const state = linkState(store)
  for (const key of keys) state.released.add(id + '/' + key)
  release(state)
}

export function paramValue(d: Param, value: string) {
  if (!value) return null
  if (d.type === 'number' && value.trim() && Number.isFinite(Number(value))) return Number(value)
  return value
}

function resolve(store: WorkspaceStore, id: string, config: Config | undefined, personal: Values = {}) {
  const definitions = Array.isArray(config?.definitions) ? config.definitions.filter(d => d && typeof d.id === 'string') : []
  const values: Values = Object.create(null)
  const overrides: Values = Object.create(null)
  if (config?.schedule) {
    for (const [key, v] of Object.entries(config)) {
      if (typeof v !== 'string' || !['day', 'group', 'tag', 'member', 'route'].includes(key)) continue
      const link = linkValue(store, id, key)
      values[key] = key === 'day' && link === '' ? 'all' : link ?? personal[key] ?? v
    }
  }
  for (const d of definitions) {
    const link = linkValue(store, id, d.id)
    const chosen = link !== null ? paramValue(d, link) : Object.hasOwn(personal, d.id) ? personal[d.id] : undefined
    if (chosen !== undefined) overrides[d.id] = chosen
    const value = chosen !== undefined ? chosen : config?.defaults && Object.hasOwn(config.defaults, d.id) ? config.defaults[d.id] : d.default ?? null
    values[d.id] = d.type === 'person' && value && typeof value === 'object' && '$viewer' in value && value.$viewer === true ? store.session.principal ?? null : value
  }
  return { definitions, values, overrides }
}

async function declared(store: WorkspaceStore, id: string) {
  const surface = await store.readBatched<{ payload: { config?: { params?: Config } } }>(id)
  return surface.content.payload.config?.params
}

export async function readOverrides(store: WorkspaceStore, surfaceId?: string) {
  if (!surfaceId) return undefined
  const config = await declared(store, surfaceId)
  if (!config?.definitions?.length) return undefined
  return resolve(store, surfaceId, config, store.userState.get<Values>(keyOf(surfaceId))).overrides
}

export function useSurfaceParams(surfaceId = '') {
  const store = useStore()
  const key = keyOf(surfaceId)
  const personal = useUserState<Values>(key)
  const version = useVersion('e:' + surfaceId)
  const state = linkState(store)
  useSyncExternalStore(state.emitter.subscribe, () => state.version)
  const load = useCallback(async () => ({ surfaceId, version, config: surfaceId ? await declared(store, surfaceId) : undefined }), [store, surfaceId, version])
  const { data, error } = useLoad(load)
  const loading = Boolean(surfaceId && !error && (data?.surfaceId !== surfaceId || data.version !== version))
  const effective = resolve(store, surfaceId, loading || error ? undefined : data?.config, personal)
  const set = (id?: string, value?: Json) => {
    const next = { ...store.userState.get<Values>(key) }
    for (const d of effective.definitions) {
      if (id && d.id !== id) continue
      if (value === undefined) delete next[d.id]
      else next[d.id] = value
      state.released.add(surfaceId + '/' + d.id)
    }
    store.userState.set(key, Object.keys(next).length ? next : null)
    release(state)
  }
  return { ...effective, surfaceId, version, loading, error, set }
}

export function useViewParams(cellId?: string) {
  const store = useStore()
  const target = useEntity(cellId ?? '')
  return useSurfaceParams(surfaceOf(store, target?.entity_id))
}

export function paramExpression(value: unknown): value is { $param: string } {
  return !!value && typeof value === 'object' && '$param' in value && Object.keys(value).length === 1 && typeof value.$param === 'string'
}

function dynamic(value: unknown): boolean {
  return paramExpression(value) || !!value && typeof value === 'object' && Object.values(value).some(dynamic)
}

export function resolveConfig(value: unknown, params: Values): unknown {
  if (paramExpression(value)) return params[value.$param] ?? null
  if (Array.isArray(value)) return value.map(v => resolveConfig(v, params))
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).flatMap(([k, v]) => {
    const resolved = resolveConfig(v, params)
    return resolved === null && paramExpression(v) ? [] : [[k, resolved]]
  }))
  return value
}

export function useParamConfig<T>(id: string, config: T): T {
  const bound = dynamic(config)
  const { values } = useViewParams(bound ? id : undefined)
  return bound ? resolveConfig(config, values) as T : config
}
