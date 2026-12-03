// `local-models` kRPC (`POST /kapi/local-models`): request and result types mirrored field for field from
// `buckyos_api::local_models` (snake_case JSON; a Rust `Option` skipped when None is an optional field here), plus the
// pure helpers the Models page, the installed list, the hardware panel and the installer dialog share.

export type ModelMode = 'chat' | 'embedding' | 'rerank'
export type FitClass = 'gpu' | 'partial' | 'cpu' | 'no_fit'
export type LoadPolicy = 'on_demand' | 'keep_loaded'
export type GpuVendor = 'nvidia' | 'amd' | 'intel' | 'apple' | 'other'
export type PoolKind = 'mem' | 'gpu'
export type BuildState = 'not_downloaded' | 'downloading' | 'ready' | 'failed'
export type ProbeState = 'candidate' | 'usable' | 'unusable'
export type LmModelState = 'stopped' | 'waiting' | 'starting' | 'ready' | 'busy' | 'stopping' | 'failed'

export const LM_METHOD_HARDWARE_GET = 'hardware.get'
export const LM_METHOD_ENGINE_LIST = 'engine.list'
export const LM_METHOD_ENGINE_SELECT = 'engine.select'
export const LM_METHOD_DEVICE_SET = 'device.set'
export const LM_METHOD_CATALOG_LIST = 'catalog.list'
export const LM_METHOD_MODEL_LIST = 'model.list'
export const LM_METHOD_MODEL_SET = 'model.set'
export const LM_METHOD_MODEL_LOAD = 'model.load'
export const LM_METHOD_MODEL_UNLOAD = 'model.unload'

export const MODEL_IDLE_EXIT_MIN_SECS = 60
export const POOL_MEM = 'mem'
export const DEVICE_AUTO = 'auto'

export interface ModelCatalogRef { driver: string; id: string }
export interface ModelLicense { name: string; url?: string }
export interface PoolReservation { pool: string; mb: number }

export interface ModelDevice {
  id: string
  vendor: GpuVendor
  name: string
  vram_mb?: number
  unified: boolean
  driver_version?: string
}

export interface ModelPool {
  name: string
  kind: PoolKind
  total_mb: number
  reserved_mb: number
  limit_mb?: number
  capacity_mb: number
  device?: string
}

export interface BackendStatus {
  backend: string
  build: string
  build_state: BuildState
  probe: ProbeState
  reason?: string
  engine_devices?: string[]
}

export interface EngineNodeStatus {
  requested: string
  selected?: string
  reason?: string
  backends: BackendStatus[]
}

export interface ModelRuntimeStatus {
  schema: string
  platform: string
  devices: ModelDevice[]
  pools: ModelPool[]
  engines: Record<string, EngineNodeStatus>
  detect_seq: number
  enabled: boolean
}

export interface ModelRuntimeSettings {
  enabled: boolean
  backends: Record<string, string>
  pool_limits_mb: Record<string, number>
  detect_seq: number
}

export interface LmNodeQuery { node_id?: string }

export interface LmNodeHardware {
  node_id: string
  status?: ModelRuntimeStatus
  settings: ModelRuntimeSettings
}

export interface LmHardwareResult { nodes: LmNodeHardware[] }

export interface LmEngineProtocolView { client: string; api_type: string; path: string; mode: ModelMode }

export interface LmEngineView {
  id: string
  display_name: string
  version: string
  formats: string[]
  protocols: LmEngineProtocolView[]
  node?: EngineNodeStatus
}

export interface LmNodeEngines { node_id: string; engines: LmEngineView[] }
export interface LmEngineListResult { nodes: LmNodeEngines[] }

export interface LmEngineSelectRequest { node_id: string; engine: string; backend?: string; detect: boolean }

export interface LmDeviceSetRequest { node_id: string; pool?: string; limit_mb?: number; enabled?: boolean }

export interface LmNodeFit { node_id: string; fit: FitClass; need_mb: number }

export interface LmCatalogEntry {
  app_did: string
  app_id: string
  show_name: string
  version: string
  catalog: ModelCatalogRef
  variant: string
  format: string
  mode: ModelMode
  size_bytes: number
  license: ModelLicense
  engines: string[]
  fits: LmNodeFit[]
  installed_app_instances?: string[]
  sibling_installed?: string
  origin: string
}

export interface LmCatalogResult { items: LmCatalogEntry[]; feed_generation: number }

export interface LmBlocker { served_name: string; app_id: string; release_at?: number }
export interface LmWaitInfo { blockers: LmBlocker[]; eta_at?: number }

export interface LmModelSettingsView {
  engine: string
  device: string
  ctx_size: number
  parallel: number
  idle_exit_secs: number
  load_policy: LoadPolicy
}

export interface LmModelEntry {
  app_id: string
  app_instance_id: string
  owner_user_id: string
  app_did: string
  show_name: string
  served_name: string
  exact_model: string
  catalog: ModelCatalogRef
  variant: string
  mode: ModelMode
  size_bytes: number
  state: LmModelState
  reason?: string
  node_id?: string
  backend?: string
  reservations: PoolReservation[]
  need_mb: number
  measured_mb?: number
  last_used_at?: number
  in_flight: number
  settings: LmModelSettingsView
  waiting?: LmWaitInfo
  shadowed: boolean
}

export interface LmModelListResult { models: LmModelEntry[] }

export interface LmModelSetRequest {
  app_id: string
  engine?: string
  idle_exit_secs?: number
  load_policy?: LoadPolicy
  device?: string
  ctx_size?: number
  parallel?: number
}

export interface LmModelSetResult { ok: boolean; needs_format?: string[]; model: LmModelEntry | null }

export interface LmModelRef { app_id: string }

/** `apps.inspect` `status.model` of a model App (Control Panel). */
export interface ModelInspectInfo {
  size_bytes: number
  disk_free_bytes?: number
  catalog: ModelCatalogRef
  variant: string
  license: ModelLicense
  need_mb: number
  fits: LmNodeFit[]
}

/** A running install of a model App, read from TaskMgr and `apps.install.status` (not a `local-models` type). */
export interface LocalInstallTask {
  task_id: string
  app_did: string
  app_name?: string
  percent: number | null
  stage?: string
  message?: string
  /** `cancel` is among the task's available actions (before the commit point). */
  cancellable: boolean
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

export const catalogKey = (ref: ModelCatalogRef) => `${ref.driver}/${ref.id}`

const FIT_RANK: Record<FitClass, number> = { gpu: 0, partial: 1, cpu: 2, no_fit: 3 }

/** The best fit over the nodes; null when no node has reported its hardware yet. */
export function bestFit(fits: readonly LmNodeFit[]): FitClass | null {
  return fits.reduce<FitClass | null>((best, item) => (best === null || FIT_RANK[item.fit] < FIT_RANK[best] ? item.fit : best), null)
}

/** Fits somewhere (any tier but `no_fit`); null when unknown. */
export function runsSomewhere(fits: readonly LmNodeFit[]): boolean | null {
  const best = bestFit(fits)
  return best === null ? null : best !== 'no_fit'
}

/**
 * The variants of one catalog model as the deployment list shows them (§4.12): those that fit somewhere first, then the
 * ones not checked yet, then those that fit nowhere; largest first inside each group.
 */
export function variantsFor(items: readonly LmCatalogEntry[], ref: ModelCatalogRef): LmCatalogEntry[] {
  const group = (entry: LmCatalogEntry) => {
    const runs = runsSomewhere(entry.fits)
    return runs === true ? 0 : runs === null ? 1 : 2
  }
  return items
    .filter((entry) => entry.catalog.driver === ref.driver && entry.catalog.id === ref.id)
    .sort((a, b) => group(a) - group(b) || b.size_bytes - a.size_bytes || a.variant.localeCompare(b.variant))
}

/** Which catalog models can be deployed (`catalog.list`) and which are installed (`model.list`). */
export interface LocalPresence {
  deployable: Set<string>
  installed: Set<string>
}

export function localPresence(catalog: LmCatalogResult | null | undefined, models: LmModelListResult | null | undefined): LocalPresence {
  return {
    deployable: new Set((catalog?.items ?? []).map((entry) => catalogKey(entry.catalog))),
    installed: new Set((models?.models ?? []).map((entry) => catalogKey(entry.catalog))),
  }
}

export type LocalModelDisplayState = 'downloading' | 'not_loaded' | 'waiting' | 'loading' | 'ready' | 'in_use' | 'unloading' | 'failed'

const DISPLAY_STATE: Record<LmModelState, LocalModelDisplayState> = {
  stopped: 'not_loaded',
  waiting: 'waiting',
  starting: 'loading',
  ready: 'ready',
  busy: 'in_use',
  stopping: 'unloading',
  failed: 'failed',
}

export const displayState = (state: LmModelState): LocalModelDisplayState => DISPLAY_STATE[state]

export const STATE_TONE: Record<LocalModelDisplayState, 'ok' | 'accent' | 'warning' | 'error' | 'muted'> = {
  downloading: 'accent',
  not_loaded: 'muted',
  waiting: 'warning',
  loading: 'accent',
  ready: 'ok',
  in_use: 'ok',
  unloading: 'muted',
  failed: 'error',
}

/** The model is loaded or on its way (an unload makes sense). */
export const isLoadedOrPending = (state: LmModelState) => state === 'waiting' || state === 'starting' || state === 'ready' || state === 'busy'

/** Idle exit is set in whole minutes, at least one (`idle_exit_secs` ≥ 60); a smaller value is refused, not raised. */
export function idleMinutesToSecs(input: string): number | null {
  const text = input.trim()
  if (!/^\d+$/.test(text)) return null
  const minutes = Number(text)
  return minutes >= MODEL_IDLE_EXIT_MIN_SECS / 60 ? minutes * 60 : null
}

export const idleSecsToMinutes = (secs: number) => Math.max(1, Math.round(secs / 60))

/** Memory the model holds now (its reservations), or null when it holds none. */
export function reservedMb(entry: Pick<LmModelEntry, 'reservations'>): number | null {
  const total = entry.reservations.reduce((sum, item) => sum + item.mb, 0)
  return total > 0 ? total : null
}

/** Seconds from now to a unix time, never negative; null without a time. */
export function secondsUntil(at: number | undefined, nowMs: number): number | null {
  return at === undefined ? null : Math.max(0, Math.round(at - nowMs / 1000))
}

/** The installed sibling variant named by `sibling_installed` (an AppId), from the catalog. */
export function siblingOf(items: readonly LmCatalogEntry[], entry: LmCatalogEntry): LmCatalogEntry | null {
  if (!entry.sibling_installed) return null
  return items.find((item) => item.app_id === entry.sibling_installed) ?? null
}

/** Model Apps of the same catalog model in one of the formats an engine needs (`model.set` `needs_format`). */
export function appsInFormats(items: readonly LmCatalogEntry[], ref: ModelCatalogRef, formats: readonly string[]): LmCatalogEntry[] {
  return items.filter((item) => item.catalog.driver === ref.driver && item.catalog.id === ref.id && formats.includes(item.format))
}

/** The install task of a model App, if one is under way. */
export function installTaskFor(tasks: readonly LocalInstallTask[], appDid: string): LocalInstallTask | null {
  return tasks.find((task) => task.app_did === appDid) ?? null
}

/** Engines offered for a model: every engine some node reports, the current one first. */
export function engineChoices(engines: LmEngineListResult | null | undefined, current: string): LmEngineView[] {
  const seen = new Map<string, LmEngineView>()
  for (const node of engines?.nodes ?? []) for (const engine of node.engines) if (!seen.has(engine.id)) seen.set(engine.id, engine)
  return [...seen.values()].sort((a, b) => Number(b.id === current) - Number(a.id === current) || a.display_name.localeCompare(b.display_name))
}

/** Validates the "max for local models" field (GB, empty = no limit): MiB, `undefined` for no limit, null when invalid. */
export function limitGbToMb(input: string, pool: ModelPool): number | undefined | null {
  const text = input.trim()
  if (!text) return undefined
  if (!/^\d+(\.\d+)?$/.test(text)) return null
  const mb = Math.round(Number(text) * 1024)
  return mb > 0 && mb <= pool.total_mb ? mb : null
}

export const mbToGb = (mb: number) => Math.round((mb / 1024) * 10) / 10
