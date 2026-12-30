// `local-models` kRPC (`POST /kapi/local-models`): request and result types mirrored field for field from
// `buckyos_api::local_models` (snake_case JSON; a Rust `Option` skipped when None is an optional field here), plus the
// pure helpers the Models page, the installed list, the hardware panel and the installer dialog share.

export type ModelMode = 'chat' | 'embedding' | 'rerank' | 'tts'
export type FitClass = 'gpu' | 'unified' | 'partial' | 'cpu' | 'no_fit'
export type LoadPolicy = 'on_demand' | 'keep_loaded'
export type GpuVendor = 'nvidia' | 'amd' | 'intel' | 'apple' | 'other'
export type PoolKind = 'mem' | 'gpu'
export type BuildState = 'not_downloaded' | 'downloading' | 'ready' | 'failed'
export type ProbeState = 'candidate' | 'usable' | 'unusable'
export type LmModelState = 'stopped' | 'waiting' | 'starting' | 'ready' | 'busy' | 'stopping' | 'failed'
export type LmUnavailable = 'platform' | 'os_version' | 'node_disabled' | 'not_detected' | 'engine_unusable' | 'engine_outdated' | 'not_in_package'
export type LmDeployState = 'deploying' | 'failed'
export type LmRecommendReason = 'only_choice' | 'better_fit' | 'faster_here' | 'more_features' | 'default'

export const LM_METHOD_HARDWARE_GET = 'hardware.get'
export const LM_METHOD_ENGINE_LIST = 'engine.list'
export const LM_METHOD_ENGINE_SELECT = 'engine.select'
export const LM_METHOD_DEVICE_SET = 'device.set'
export const LM_METHOD_CATALOG_LIST = 'catalog.list'
export const LM_METHOD_MODEL_LIST = 'model.list'
export const LM_METHOD_MODEL_SET = 'model.set'
export const LM_METHOD_MODEL_LOAD = 'model.load'
export const LM_METHOD_MODEL_UNLOAD = 'model.unload'
export const LM_METHOD_DEPLOY_OPTIONS = 'deploy.options'
export const LM_METHOD_DEPLOY_PREPARE = 'deploy.prepare'

export const MODEL_IDLE_EXIT_MIN_SECS = 60
export const POOL_MEM = 'mem'
export const DEVICE_AUTO = 'auto'
export const ENGINE_LLAMA_CPP = 'llama.cpp'
export const ENGINE_MLX = 'mlx'
/** Display names and the lowest OS a build loads on, from the engine table (`buckyos_api::ENGINES`), for views without a node report. */
export const ENGINE_NAMES: Record<string, string> = { [ENGINE_LLAMA_CPP]: 'llama.cpp', [ENGINE_MLX]: 'MLX (mlx-serve)' }
export const ENGINE_MIN_OS: Record<string, string> = { [ENGINE_MLX]: '26.2' }
export const BACKEND_LABELS: Record<string, string> = { cuda: 'CUDA', rocm: 'ROCm', vulkan: 'Vulkan', metal: 'Metal', cpu: 'CPU' }

export interface ModelCatalogRef { driver: string; id: string }
export interface ModelLicense { name: string; url?: string }
export interface PoolReservation { pool: string; mb: number }

export interface ModelDevice {
  id: string
  vendor: GpuVendor
  name: string
  vram_mb?: number
  unified: boolean
  usable_mb?: number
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
  /** Bytes the build still needs to download here; 0 once ready. */
  download_bytes?: number
  /** Why the build cannot be had here whatever the hardware (`engine_outdated`, `not_in_package`); probe is `unusable` then. */
  unavailable?: LmUnavailable
  /** With `engine_outdated`: the ext-model-loader version the build needs. */
  requires?: string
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
  /** macOS `26.2`; absent where unknown. */
  os_version?: string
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
  /** The engine the last `detect_seq` bump was for; absent: every engine. */
  detect_engine?: string
}

export interface LmNodeQuery { node_id?: string }

export interface LmNodeHardware {
  node_id: string
  status?: ModelRuntimeStatus
  settings: ModelRuntimeSettings
}

export interface LmHardwareResult {
  nodes: LmNodeHardware[]
  /** The node local-models runs on: model Apps run only there, `engine.select` and `device.set` refuse other nodes. */
  model_node: string
}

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

export interface ModelRunDefaults { ctx_size: number; parallel: number }
export interface ModelMemEstimate { base: number; per_1k_ctx: number }

export interface LmCatalogEntry {
  app_did: string
  app_id: string
  show_name: string
  version: string
  catalog: ModelCatalogRef
  variant: string
  format: string
  mode: ModelMode
  defaults?: ModelRunDefaults
  size_bytes: number
  license: ModelLicense
  engines: string[]
  fits: LmNodeFit[]
  installed_app_instances?: string[]
  sibling_installed?: string
  origin: string
  /** One per engine × node for this model App (`deploy_options`). */
  options?: LmDeployOption[]
}

export interface LmCatalogResult { items: LmCatalogEntry[]; feed_generation: number }

/** One engine × variant × node of a catalog model (§4.8); exactly one per catalog model is `recommended`. */
export interface LmDeployOption {
  engine: string
  engine_name: string
  app_did: string
  app_id: string
  variant: string
  format: string
  node_id: string
  backend?: string
  fit: FitClass
  need_mb: number
  size_bytes: number
  /** Engine bytes still to download on this node before the first start; 0 when present. */
  engine_download_bytes: number
  unsupported_features?: string[]
  available: boolean
  unavailable?: LmUnavailable
  /** Platforms (`platform`), the OS version (`os_version`) or the ext-model-loader version (`engine_outdated`) the option needs. */
  requires?: string
  detail?: string
  recommended: boolean
  reason?: LmRecommendReason
}

export interface LmDeployOptionsRequest { catalog: ModelCatalogRef }
export interface LmDeployOptionsResult { options: LmDeployOption[] }
export interface LmDeployPrepareRequest { app_did: string; engine: string }
export interface LmDeployPrepareResult { app_did: string; app_id: string; engine: string }

export interface LmBlocker { served_name: string; app_id: string; release_at?: number }
export interface LmWaitInfo { blockers: LmBlocker[]; eta_at?: number }

export interface LmModelSettingsView extends ModelRunDefaults {
  engine: string
  device: string
  idle_exit_secs: number
  load_policy: LoadPolicy
}

/** A deploy under way: the engine build it downloads. */
export interface ModelDeployProgress { build: string; size_bytes: number; downloaded_bytes: number }

/** The node's deploy of a model while it is under way (`progress`) or after it failed (`reason`). */
export interface LmDeployView {
  node_id: string
  state: LmDeployState
  progress?: ModelDeployProgress
  reason?: string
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
  mem_mb?: ModelMemEstimate
  unsupported_features?: string[]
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
  /** The node's deploy of this model, while it is under way or after it failed, whatever the model's state. */
  deploy?: LmDeployView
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
  defaults?: ModelRunDefaults
  size_bytes: number
  /** Bytes of the weights not on this Zone's disk yet: what the disk check compares. */
  download_bytes: number
  /** The engine it will run on: chosen in the model page, else the recommended one. */
  engine?: LmEngineChoice
  disk_free_bytes?: number
  catalog: ModelCatalogRef
  variant: string
  license: ModelLicense
  need_mb: number
  fits: LmNodeFit[]
  /** Every engine and node and why none can run this variant; set exactly when the blocker `no_engine` is there. */
  no_engine?: LmDeployOption[]
  /** Another variant of the same catalog model is installed; set exactly when the blocker `model_variant_installed` is there. */
  variant_installed?: LmInstalledVariant
}

/** A model App installed in the Zone that another variant of its catalog model may not be installed beside. */
export interface LmInstalledVariant {
  catalog_id: string
  app_id: string
  variant: string
}

export interface LmEngineChoice {
  engine: string
  unsupported_features?: string[]
  display_name: string
  backend?: string
  /** Chosen in the model page (`deploy.prepare`) rather than recommended. */
  chosen: boolean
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

/**
 * A model App install that failed (`apps.install.model_failures`, control panel): the App's newest install task,
 * listed until it is retried or abandoned. The weights downloaded so far stay for a retry.
 */
export interface LocalInstallFailure {
  task_id: string
  app_did: string
  app_id?: string | null
  /** The AppDoc's `show_name`. */
  app_name?: string | null
  app_version?: string | null
  owner_user_id: string
  error: { stage?: string; code: string; retryable?: boolean; message: string } | null
  /** Unix seconds. */
  failed_at: number
  /** The weights' size, 0 when unknown. */
  size_bytes: number
  downloaded_bytes: number
  retryable: boolean
}

/** How a task the page started (an uninstall) stands; `error` when it failed. */
export interface LocalTaskResult {
  state: 'running' | 'succeeded' | 'failed' | 'canceled'
  error?: string
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

export const catalogKey = (ref: ModelCatalogRef) => `${ref.driver}/${ref.id}`

const FIT_RANK: Record<FitClass, number> = { gpu: 0, unified: 1, partial: 2, cpu: 3, no_fit: 4 }

/** The GPU that runs models booked in system memory: a unified one, on a node without a GPU that has a pool. */
export function unifiedGpu(devices: readonly ModelDevice[]): ModelDevice | undefined {
  return devices.some((device) => !device.unified && device.vram_mb !== undefined) ? undefined : devices.find((device) => device.unified)
}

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

/** Percent of the engine build downloaded (0–100, rounded down); null when the size is not known. */
export function deployPercent(progress: ModelDeployProgress | undefined): number | null {
  if (!progress || progress.size_bytes <= 0) return null
  return Math.min(100, Math.max(0, Math.floor((progress.downloaded_bytes / progress.size_bytes) * 100)))
}

/** The model has its AICC name (installed and filled in) and is the copy that is served: it can be routed to. */
export const isRoutable = (entry: Pick<LmModelEntry, 'exact_model' | 'shadowed'>) => entry.exact_model !== '' && !entry.shadowed

/** Idle exit is set in whole minutes, at least one (`idle_exit_secs` ≥ 60); a smaller value is refused, not raised. */
export function idleMinutesToSecs(input: string): number | null {
  const text = input.trim()
  if (!/^\d+$/.test(text)) return null
  const minutes = Number(text)
  return minutes >= MODEL_IDLE_EXIT_MIN_SECS / 60 ? minutes * 60 : null
}

export const idleSecsToMinutes = (secs: number) => Math.max(1, Math.round(secs / 60))

export function parseContext(ctx: string, slots: string): ModelRunDefaults | null {
  const ctx_size = Number(ctx)
  const parallel = Number(slots)
  if (![ctx, slots].every((s) => /^\d+$/.test(s.trim())) || parallel < 1 || parallel > ctx_size || ctx_size > 0xffffffff) return null
  return { ctx_size, parallel }
}

export function slotWindow(config: ModelRunDefaults, ceiling?: number): number {
  const window = Math.floor(config.ctx_size / Math.max(1, config.parallel))
  return ceiling && ceiling > 0 ? Math.min(window, ceiling) : window
}

export function contextMemoryMb(mem: ModelMemEstimate, ctxSize: number): number {
  return mem.base + Math.ceil(mem.per_1k_ctx * ctxSize / 1000)
}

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

/** Dotted versions compared part by part (`26.10` ≥ `26.2`); null when either is missing or not a version. */
export function osVersionAtLeast(version: string | undefined, min: string): boolean | null {
  const parse = (text: string | undefined) => (text && /^\d+(\.\d+)*$/.test(text.trim()) ? text.trim().split('.').map(Number) : null)
  const have = parse(version)
  const need = parse(min)
  if (!have || !need) return null
  for (let i = 0; i < Math.max(have.length, need.length); i += 1) {
    const diff = (have[i] ?? 0) - (need[i] ?? 0)
    if (diff !== 0) return diff > 0
  }
  return true
}

/** One engine of a catalog model as the engine row shows it, summed over its variants and nodes. */
export interface EngineChoiceView {
  engine: string
  engine_name: string
  available: boolean
  /** The recommended option is on this engine. */
  recommended: boolean
  reason?: LmRecommendReason
  /** Why it cannot be used, from its first option, when none is available. */
  unavailable?: LmUnavailable
  requires?: string
  detail?: string
  node_id: string
  backend?: string
}

/** Engines of a catalog model's options: the recommended one first, then the usable ones, then the rest, in option order. */
export function engineViews(options: readonly LmDeployOption[]): EngineChoiceView[] {
  const views = new Map<string, EngineChoiceView>()
  for (const option of options) {
    const view = views.get(option.engine)
    if (!view) {
      views.set(option.engine, {
        engine: option.engine, engine_name: option.engine_name, available: option.available, recommended: option.recommended, reason: option.reason,
        unavailable: option.available ? undefined : option.unavailable, requires: option.requires, detail: option.detail, node_id: option.node_id, backend: option.backend,
      })
      continue
    }
    if (option.recommended) Object.assign(view, { recommended: true, reason: option.reason })
    if (option.available && !view.available) {
      Object.assign(view, { available: true, unavailable: undefined, requires: undefined, detail: undefined, node_id: option.node_id, backend: option.backend })
    }
    if (option.recommended) Object.assign(view, { node_id: option.node_id, backend: option.backend })
  }
  const rank = (view: EngineChoiceView) => (view.recommended ? 0 : view.available ? 1 : 2)
  return [...views.values()].map((view, index) => ({ view, index })).sort((a, b) => rank(a.view) - rank(b.view) || a.index - b.index).map(({ view }) => view)
}

/** The engine the row starts on: the installed variant's, else the recommended one, else the first usable, else the first. */
export function initialEngine(views: readonly EngineChoiceView[], installedEngine?: string): string | null {
  if (installedEngine && views.some((view) => view.engine === installedEngine)) return installedEngine
  return (views.find((view) => view.recommended) ?? views.find((view) => view.available) ?? views[0])?.engine ?? null
}

/** A variant on one engine: its catalog entry with the fits of that engine's options, and the option to deploy with. */
export interface EngineVariant {
  entry: LmCatalogEntry
  /** The available option on the best node, else the first one. */
  option: LmDeployOption
}

/** The variants an engine reads, ordered as `variantsFor` orders them, with that engine's per-node fits. */
export function variantsOnEngine(items: readonly LmCatalogEntry[], ref: ModelCatalogRef, options: readonly LmDeployOption[], engine: string): EngineVariant[] {
  const mine = options.filter((option) => option.engine === engine)
  const byDid = new Map<string, LmDeployOption[]>()
  for (const option of mine) byDid.set(option.app_did, [...(byDid.get(option.app_did) ?? []), option])
  const entries = items
    .filter((entry) => byDid.has(entry.app_did))
    .map((entry) => ({
      ...entry,
      fits: byDid.get(entry.app_did)!.filter((option) => option.available).map((option) => ({ node_id: option.node_id, fit: option.fit, need_mb: option.need_mb })),
    }))
  return variantsFor(entries, ref).map((entry) => {
    const list = byDid.get(entry.app_did)!
    const usable = list.filter((option) => option.available).sort((a, b) => FIT_RANK[a.fit] - FIT_RANK[b.fit])
    return { entry, option: usable.find((option) => option.recommended) ?? usable[0] ?? list[0] }
  })
}

/** Local TTS models a personal voice can be registered on: not shadowed, the larger first. */
export function localTtsModels(models: readonly LmModelEntry[]): LmModelEntry[] {
  return models.filter((model) => model.mode === 'tts' && !model.shadowed).sort((a, b) => b.size_bytes - a.size_bytes || a.served_name.localeCompare(b.served_name))
}
