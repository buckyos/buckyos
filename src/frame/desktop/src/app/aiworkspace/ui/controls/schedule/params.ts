import { useCallback, useSyncExternalStore } from 'react'
import type { Json } from '../../../api/types'
import { Emitter } from '../../../state/emitter'
import { useEntity, useLoad, useStore, useUserState, useVersion } from '../../../state/hooks'
import type { WorkspaceStore } from '../../../state/store'

export type Param = {
  id: string; title?: string; type: 'number' | 'text' | 'date' | 'select' | 'record' | 'person'
  options?: (string | number | { value: string | number; label?: string })[]
  from?: { entity_id?: string; table?: string; field: string }
  default?: Json; expose?: boolean; all_value?: string; empty_value?: string
}
type Values = Record<string, Json>
type Config = { definitions?: Param[]; defaults?: Values; embedded?: boolean }
const keyOf = (id: string) => 'surface:' + id + '/params'
const links = new WeakMap<WorkspaceStore, { initial: URLSearchParams; released: Set<string>; emitter: Emitter; version: number }>()

function release(state: { version: number; emitter: Emitter }) {
  state.version += 1
  state.emitter.emit()
}

function linkState(store: WorkspaceStore) {
  let state = links.get(store)
  if (!state) {
    state = { initial: new URLSearchParams(), released: new Set(), emitter: new Emitter(), version: 0 }
    links.set(store, state)
  }
  return state
}

export function setLinkParams(store: WorkspaceStore, params: URLSearchParams) {
  const state = linkState(store)
  state.initial = params
  state.released.clear()
  release(state)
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
  for (const d of definitions) {
    const link = linkValue(store, id, d.id)
    const chosen = link !== null ? paramValue(d, link) : Object.hasOwn(personal, d.id) ? personal[d.id] : undefined
    if (chosen !== undefined) overrides[d.id] = chosen
    const value = chosen !== undefined ? chosen : config?.defaults && Object.hasOwn(config.defaults, d.id) ? config.defaults[d.id] : d.default ?? null
    values[d.id] = d.type === 'person' && value && typeof value === 'object' && '$viewer' in value && value.$viewer === true ? store.session.principal ?? null : value
  }
  return { definitions, values, overrides, embedded: config?.embedded === true }
}

async function declared(store: WorkspaceStore, id: string) {
  const surface = await store.readBatched<{ payload: { config?: { params?: Config } } }>(id)
  return surface.content.payload.config?.params
}

const updates = new WeakMap<WorkspaceStore, Promise<unknown>>()

function change(store: WorkspaceStore, surfaceId: string, ids: string[], patch?: Values) {
  const key = keyOf(surfaceId)
  const next = { ...store.userState.get<Values>(key) }
  for (const id of ids) {
    if (patch) next[id] = patch[id]
    else delete next[id]
  }
  releaseParams(store, surfaceId, ids)
  store.userState.set(key, Object.keys(next).length ? next : null)
}

export function extensionParams(store: WorkspaceStore, cellId: string, action: 'get' | 'set' | 'reset', arg?: Json) {
  const apply = async () => {
    const id = surfaceOf(store, cellId)
    if (!id || id === cellId) throw new Error('PARAM_SURFACE')
    const [config] = await Promise.all([declared(store, id), store.readBatched(cellId)])
    if (surfaceOf(store, cellId) !== id || !config || store.outline.get(cellId)?.deleted) throw new Error('PARAM_SURFACE')
    const exposed = (config.definitions ?? []).filter(d => d.expose === true)
    const all = exposed.map(d => d.id)
    if (action === 'set' || action === 'reset') {
      let patch: Values | undefined
      let ids: string[]
      if (action === 'set') {
        if (!arg || typeof arg !== 'object' || Array.isArray(arg)) throw new Error('PARAM_TYPE')
        patch = arg
        ids = Object.keys(arg)
      } else {
        if (arg != null && (!Array.isArray(arg) || !arg.every(v => typeof v === 'string'))) throw new Error('PARAM_TYPE')
        ids = (arg as string[] | null) ?? all
      }
      const tested = patch ?? Object.fromEntries(ids.map(k => [k, null]))
      store.core.validate_surface_params(JSON.stringify(config), JSON.stringify(tested))
      change(store, id, ids, patch)
      await store.userState.flush(keyOf(id))
    } else if (action !== 'get') throw new Error('PARAM_ACTION')
    const { values } = resolve(store, id, config, store.userState.get<Values>(keyOf(id)))
    const result: Values = Object.fromEntries(all.map(k => [k, values[k]]))
    store.core.validate_surface_params(JSON.stringify(config), JSON.stringify(result))
    return result
  }
  if (action === 'get') return apply()
  const pending = (updates.get(store) ?? Promise.resolve()).then(apply, apply)
  updates.set(store, pending)
  return pending
}

export function watchParams(store: WorkspaceStore, cellId: string, notify: () => void) {
  const id = surfaceOf(store, cellId)
  if (!id || id === cellId) throw new Error('PARAM_SURFACE')
  const personal = store.userState.subscribeKey(keyOf(id), notify)
  const rev = () => store.versions.get('e:' + id)
  let last = rev()
  const defs = store.versions.subscribe(() => {
    if (rev() !== last) { last = rev(); notify() }
  })
  const acl = store.session.subscribeAcl(notify)
  const link = linkState(store).emitter.subscribe(notify)
  return () => { personal(); defs(); acl(); link() }
}

export async function readParams(store: WorkspaceStore, id: string) {
  return resolve(store, id, await declared(store, id), store.userState.get<Values>(keyOf(id)))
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
    const ids = effective.definitions.filter(d => !id || d.id === id).map(d => d.id)
    change(store, surfaceId, ids, id && value !== undefined ? { [id]: value } : undefined)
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
