// The `local-models` service of the prototype runtime. `?lmScenario=` picks the Zone:
//   gpu (default)  one node with an RTX 3060 (12 GB) and 32 GB of memory: a model in use, one waiting for it with an
//                  ETA, one kept loaded, one failed with a reason; the 27B fits partly on the GPU, its Q8 nowhere.
//   cpu            one node without a GPU (32 GB): nothing installed yet; CUDA and Vulkan unusable with reasons.
//   unavailable    the service does not answer.
// Model App installs and uninstalls are mocked here too, so the page, its list and its cards stay consistent.
import type {
  BackendStatus,
  EngineNodeStatus,
  FitClass,
  LmCatalogEntry,
  LmCatalogResult,
  LmDeviceSetRequest,
  LmEngineListResult,
  LmEngineSelectRequest,
  LmEngineView,
  LmHardwareResult,
  LmModelEntry,
  LmModelListResult,
  LmModelRef,
  LmModelSetRequest,
  LmModelSetResult,
  LmNodeHardware,
  LocalInstallTask,
  ModelPool,
  PoolKind,
  PoolReservation,
} from '../datamodel/local-models'

export type LocalModelsScenario = 'gpu' | 'cpu' | 'unavailable'

export class MockLocalModelsError extends Error {
  readonly code: string
  constructor(code: string, message: string) {
    super(message)
    this.name = 'MockLocalModelsError'
    this.code = code
  }
}

const GB = 1024 ** 3
const NODE = 'ood1'
const LICENSE = { name: 'Apache-2.0', url: 'https://www.apache.org/licenses/LICENSE-2.0' }

function pool(name: string, kind: PoolKind, total: number, device?: string, limit?: number): ModelPool {
  const reserved = kind === 'mem' ? Math.min(total, Math.max(2048, Math.floor(total / 4))) : Math.min(512, total)
  const capacity = Math.min(total - reserved, limit ?? Number.MAX_SAFE_INTEGER)
  return { name, kind, total_mb: total, reserved_mb: reserved, ...(limit !== undefined ? { limit_mb: limit } : {}), capacity_mb: capacity, ...(device ? { device } : {}) }
}

function fitOn(pools: ModelPool[], need: number): FitClass {
  const mem = pools.find((item) => item.kind === 'mem')
  const gpus = pools.filter((item) => item.kind === 'gpu')
  if (gpus.some((gpu) => need <= gpu.capacity_mb)) return 'gpu'
  const largest = gpus.reduce<ModelPool | null>((best, gpu) => (!best || gpu.capacity_mb > best.capacity_mb ? gpu : best), null)
  if (largest && largest.capacity_mb > 0 && mem && need <= largest.capacity_mb + mem.capacity_mb) return 'partial'
  if (mem && need <= mem.capacity_mb) return 'cpu'
  return 'no_fit'
}

function place(pools: ModelPool[], need: number): PoolReservation[] {
  const mem = pools.find((item) => item.kind === 'mem')!
  const gpu = pools.filter((item) => item.kind === 'gpu').sort((a, b) => b.capacity_mb - a.capacity_mb)[0]
  if (gpu && need <= gpu.capacity_mb) return [{ pool: gpu.name, mb: need }]
  if (gpu && gpu.capacity_mb > 0) return [{ pool: gpu.name, mb: gpu.capacity_mb }, { pool: mem.name, mb: need - gpu.capacity_mb }]
  return [{ pool: mem.name, mb: need }]
}

interface Variant { catalog: string; variant: string; show: string; size: number; need: number; format?: string; mode?: LmCatalogEntry['mode'] }

const VARIANTS: Variant[] = [
  { catalog: 'qwen3.5-27b', variant: 'q4_k_m', show: 'Qwen3.5 27B · Q4_K_M', size: 16.7 * GB, need: 18200 },
  { catalog: 'qwen3.5-27b', variant: 'q6_k', show: 'Qwen3.5 27B · Q6_K', size: 22.4 * GB, need: 25000 },
  { catalog: 'qwen3.5-27b', variant: 'q8_0', show: 'Qwen3.5 27B · Q8_0', size: 28.7 * GB, need: 37500 },
  { catalog: 'qwen2.5-coder-32b', variant: 'q4_k_m', show: 'Qwen2.5 Coder 32B · Q4_K_M', size: 19.9 * GB, need: 21500 },
  { catalog: 'qwen2.5-coder-32b', variant: 'q8_0', show: 'Qwen2.5 Coder 32B · Q8_0', size: 34.8 * GB, need: 42000 },
  { catalog: 'qwen3.5-4b', variant: 'q4_k_m', show: 'Qwen3.5 4B · Q4_K_M', size: 2.7 * GB, need: 3900 },
  { catalog: 'qwen3.5-4b', variant: 'q8_0', show: 'Qwen3.5 4B · Q8_0', size: 4.5 * GB, need: 6100 },
  { catalog: 'qwen3.5-4b', variant: 'test', show: 'Qwen3.5 4B · test format', size: 0.1 * GB, need: 600, format: 'test' },
  { catalog: 'qwen3.6-35b-a3b', variant: 'q4_k_m', show: 'Qwen3.6 35B-A3B · Q4_K_M', size: 21.4 * GB, need: 23000 },
  { catalog: 'qwen3-embedding-4b', variant: 'q8_0', show: 'Qwen3 Embedding 4B · Q8_0', size: 4.3 * GB, need: 5200, mode: 'embedding' },
]

const appName = (v: Variant) => `${v.catalog}-${v.variant}`.toLowerCase().replace(/[^a-z0-9]/g, '-')
const appDid = (v: Variant) => `did:bns:${appName(v)}.buckyos`
const appId = (v: Variant) => `${appName(v)}.buckyos.bns.did`
const variantOf = (id: string) => VARIANTS.find((v) => appId(v) === id || appDid(v) === id)!

interface Installed {
  variant: Variant
  state: LmModelEntry['state']
  reason?: string
  engine: string
  backend?: string
  idle: number
  policy: LmModelEntry['settings']['load_policy']
  lastUsed?: number
  inFlight: number
  waitingFor?: string
  startedAt?: number
}

interface Download { variant: Variant; task: string; startedAt: number; canceled: boolean }

const backend = (name: string, state: BackendStatus['build_state'], probe: BackendStatus['probe'], reason?: string, devices?: string[]): BackendStatus => ({
  backend: name,
  build: `llama.cpp-b12774-${name}-linux-x86_64`,
  build_state: state,
  probe,
  ...(reason ? { reason } : {}),
  ...(devices ? { engine_devices: devices } : {}),
})

const LLAMA: Omit<LmEngineView, 'node'> = {
  id: 'llama.cpp', display_name: 'llama.cpp', version: 'b12774', formats: ['gguf'],
  protocols: [
    { client: 'legacy-openai-chat-completions', api_type: 'llm', path: '/chat/completions', mode: 'chat' },
    { client: 'openai-embeddings', api_type: 'embedding', path: '/embeddings', mode: 'embedding' },
    { client: 'openai-rerank', api_type: 'rerank', path: '/rerank', mode: 'rerank' },
  ],
}
const TEST_ENGINE: Omit<LmEngineView, 'node'> = {
  id: 'test-engine', display_name: 'Test engine', version: '1', formats: ['test'],
  protocols: [{ client: 'legacy-openai-chat-completions', api_type: 'llm', path: '/chat/completions', mode: 'chat' }],
}

export class MockLocalModelsWorld {
  readonly scenario: LocalModelsScenario
  private enabled = true
  private limits: Record<string, number | undefined> = {}
  private backendChoice: Record<string, string> = {}
  private detectSeq = 0
  private vulkanDownloadedAt: number | null = null
  private installed: Installed[] = []
  private downloads: Download[] = []
  private generation = 3
  private taskSeq = 0

  constructor(scenario: LocalModelsScenario) {
    this.scenario = scenario
    if (scenario !== 'gpu') return
    const now = Date.now() / 1000
    const find = (catalog: string, variant: string) => VARIANTS.find((v) => v.catalog === catalog && v.variant === variant)!
    this.installed = [
      { variant: find('qwen2.5-coder-32b', 'q4_k_m'), state: 'busy', engine: 'llama.cpp', backend: 'cuda', idle: 300, policy: 'on_demand', lastUsed: now - 120, inFlight: 1 },
      { variant: find('qwen3.6-35b-a3b', 'q4_k_m'), state: 'waiting', engine: 'llama.cpp', idle: 300, policy: 'on_demand', lastUsed: now - 86400, inFlight: 0, waitingFor: appId(find('qwen2.5-coder-32b', 'q4_k_m')) },
      { variant: find('qwen3.5-4b', 'q4_k_m'), state: 'ready', engine: 'llama.cpp', backend: 'cuda', idle: 600, policy: 'keep_loaded', lastUsed: now - 3600, inFlight: 0 },
      { variant: find('qwen3-embedding-4b', 'q8_0'), state: 'failed', reason: 'llama-server exited with code 1: unknown model architecture \'qwen3emb\'', engine: 'llama.cpp', idle: 300, policy: 'on_demand', inFlight: 0 },
    ]
  }

  private check() {
    if (this.scenario === 'unavailable') throw new MockLocalModelsError('transport', 'RPC call failed: Failed to fetch')
  }

  private pools(): ModelPool[] {
    const memTotal = 32768
    return this.scenario === 'gpu'
      ? [pool('gpu0', 'gpu', 12288, 'gpu0', this.limits.gpu0), pool('mem', 'mem', memTotal, undefined, this.limits.mem)]
      : [pool('mem', 'mem', memTotal, undefined, this.limits.mem)]
  }

  private engineStatus(engine: string): EngineNodeStatus {
    const requested = this.backendChoice[engine] ?? 'auto'
    if (engine === TEST_ENGINE.id) return { requested, selected: 'cpu', backends: [{ backend: 'cpu', build: 'test-engine-1', build_state: 'ready', probe: 'usable' }] }
    const vulkanReady = this.vulkanDownloadedAt !== null && Date.now() - this.vulkanDownloadedAt > 1200
    const backends = this.scenario === 'gpu'
      ? [
          backend('cuda', 'ready', 'usable', undefined, ['CUDA0']),
          backend('vulkan', this.vulkanDownloadedAt === null ? 'not_downloaded' : vulkanReady ? 'ready' : 'downloading', vulkanReady ? 'usable' : 'candidate', undefined, vulkanReady ? ['Vulkan0'] : undefined),
          backend('cpu', 'ready', 'usable'),
        ]
      : [
          backend('cuda', 'not_downloaded', 'unusable', 'No NVIDIA driver found'),
          backend('vulkan', 'not_downloaded', 'unusable', 'No Vulkan device found'),
          backend('cpu', 'ready', 'usable'),
        ]
    const usable = backends.filter((item) => item.probe === 'usable').map((item) => item.backend)
    if (requested !== 'auto' && !usable.includes(requested)) {
      return { requested, reason: `${requested} is not usable on this device`, backends }
    }
    return { requested, selected: requested === 'auto' ? usable[0] : requested, backends }
  }

  private fits(v: Variant) {
    if (!this.enabled) return []
    return [{ node_id: NODE, fit: fitOn(this.pools(), v.need), need_mb: v.need }]
  }

  private entryOf(item: Installed, nowMs = Date.now()): LmModelEntry {
    const v = item.variant
    let state = item.state
    if (state === 'starting' && item.startedAt && nowMs - item.startedAt > 1500) {
      item.state = state = 'ready'
      item.backend = this.scenario === 'gpu' ? 'cuda' : 'cpu'
    }
    const loaded = state === 'starting' || state === 'ready' || state === 'busy'
    const pools = this.pools()
    const blocker = item.waitingFor ? this.installed.find((other) => appId(other.variant) === item.waitingFor) : undefined
    const releaseAt = blocker && blocker.policy !== 'keep_loaded' ? Math.round((blocker.lastUsed ?? nowMs / 1000) + blocker.idle) : undefined
    return {
      app_id: appId(v),
      app_instance_id: `${appId(v)}@alice`,
      owner_user_id: 'alice',
      app_did: appDid(v),
      show_name: v.show,
      served_name: v.catalog,
      exact_model: `${v.catalog}@local`,
      catalog: { driver: 'qwen', id: v.catalog },
      variant: v.variant,
      mode: v.mode ?? 'chat',
      size_bytes: v.size,
      state,
      ...(item.reason && state === 'failed' ? { reason: item.reason } : {}),
      node_id: NODE,
      ...(loaded && item.backend ? { backend: item.backend } : {}),
      reservations: loaded ? place(pools, v.need) : [],
      need_mb: v.need,
      ...(item.backend ? { measured_mb: v.need - 140 } : {}),
      ...(item.lastUsed ? { last_used_at: Math.round(item.lastUsed) } : {}),
      in_flight: state === 'busy' ? item.inFlight : 0,
      settings: { engine: item.engine, device: 'auto', ctx_size: 16384, parallel: 1, idle_exit_secs: item.idle, load_policy: item.policy },
      ...(state === 'waiting' && blocker ? { waiting: { blockers: [{ served_name: blocker.variant.catalog, app_id: appId(blocker.variant), ...(releaseAt ? { release_at: releaseAt } : {}) }], ...(releaseAt ? { eta_at: releaseAt } : {}) } } : {}),
      shadowed: false,
    }
  }

  private finishDownloads() {
    const now = Date.now()
    for (const download of this.downloads.filter((item) => !item.canceled && now - item.startedAt > 4000)) {
      if (!this.installed.some((item) => item.variant === download.variant)) {
        this.installed.push({ variant: download.variant, state: 'stopped', engine: download.variant.format === 'test' ? 'test-engine' : 'llama.cpp', idle: 300, policy: 'on_demand', inFlight: 0 })
      }
    }
    this.downloads = this.downloads.filter((item) => !item.canceled && now - item.startedAt <= 4000)
  }

  hardware(): LmHardwareResult {
    this.check()
    const node: LmNodeHardware = {
      node_id: NODE,
      status: {
        schema: 'buckyos.model_runtime.status/1',
        platform: 'linux-x86_64',
        devices: this.scenario === 'gpu' ? [{ id: 'gpu0', vendor: 'nvidia', name: 'NVIDIA GeForce RTX 3060', vram_mb: 12288, unified: false, driver_version: '580.95' }] : [],
        pools: this.pools(),
        engines: { 'llama.cpp': this.engineStatus('llama.cpp'), ...(this.scenario === 'gpu' ? { 'test-engine': this.engineStatus('test-engine') } : {}) },
        detect_seq: this.detectSeq,
        enabled: this.enabled,
      },
      settings: {
        enabled: this.enabled,
        backends: { ...this.backendChoice },
        pool_limits_mb: Object.fromEntries(Object.entries(this.limits).filter((entry): entry is [string, number] => entry[1] !== undefined)),
        detect_seq: this.detectSeq,
      },
    }
    return { nodes: [node] }
  }

  engines(): LmEngineListResult {
    this.check()
    const engines = [LLAMA, ...(this.scenario === 'gpu' ? [TEST_ENGINE] : [])]
    return { nodes: [{ node_id: NODE, engines: engines.map((engine) => ({ ...engine, node: this.engineStatus(engine.id) })) }] }
  }

  selectEngine(request: LmEngineSelectRequest) {
    this.check()
    if (request.backend) {
      if (request.backend === 'auto') delete this.backendChoice[request.engine]
      else this.backendChoice[request.engine] = request.backend
    }
    if (request.detect) {
      this.detectSeq += 1
      if (this.scenario === 'gpu' && this.vulkanDownloadedAt === null) this.vulkanDownloadedAt = Date.now()
    }
    return { ok: true }
  }

  setDevice(request: LmDeviceSetRequest) {
    this.check()
    if (request.enabled !== undefined) this.enabled = request.enabled
    if (request.pool) {
      const target = this.pools().find((item) => item.name === request.pool)
      if (!target) throw new MockLocalModelsError('invalid_param', `unknown pool ${request.pool}`)
      if (request.limit_mb !== undefined && (request.limit_mb <= 0 || request.limit_mb > target.total_mb)) {
        throw new MockLocalModelsError('invalid_param', `limit_mb must be between 1 and ${target.total_mb}`)
      }
      this.limits[request.pool] = request.limit_mb
    }
    return { ok: true }
  }

  catalog(): LmCatalogResult {
    this.check()
    this.finishDownloads()
    const items = VARIANTS.map((v): LmCatalogEntry => {
      const installed = this.installed.some((item) => item.variant === v)
      const sibling = this.installed.find((item) => item.variant !== v && item.variant.catalog === v.catalog)
      return {
        app_did: appDid(v),
        app_id: appId(v),
        show_name: v.show,
        version: '1.0.0',
        catalog: { driver: 'qwen', id: v.catalog },
        variant: v.variant,
        format: v.format ?? 'gguf',
        mode: v.mode ?? 'chat',
        size_bytes: v.size,
        license: LICENSE,
        engines: v.format === 'test' ? ['test-engine'] : ['llama.cpp'],
        fits: this.fits(v),
        ...(installed ? { installed_app_instances: [`${appId(v)}@alice`] } : {}),
        ...(sibling ? { sibling_installed: appId(sibling.variant) } : {}),
        origin: 'preinstalled',
      }
    })
    return { items, feed_generation: this.generation }
  }

  models(): LmModelListResult {
    this.check()
    this.finishDownloads()
    const now = Date.now()
    return { models: this.installed.map((item) => this.entryOf(item, now)) }
  }

  private find(ref: LmModelRef) {
    const item = this.installed.find((entry) => appId(entry.variant) === ref.app_id)
    if (!item) throw new MockLocalModelsError('model_not_installed', `${ref.app_id} is not installed`)
    return item
  }

  setModel(request: LmModelSetRequest): LmModelSetResult {
    this.check()
    const item = this.find(request)
    if (request.idle_exit_secs !== undefined && request.idle_exit_secs < 60) {
      throw new MockLocalModelsError('invalid_param', 'idle_exit_secs must be at least 60')
    }
    if (request.engine !== undefined) {
      const engine = [LLAMA, TEST_ENGINE].find((candidate) => candidate.id === request.engine)
      if (!engine) throw new MockLocalModelsError('invalid_param', `unknown engine ${request.engine}`)
      const format = item.variant.format ?? 'gguf'
      if (!engine.formats.includes(format)) return { ok: false, needs_format: [...engine.formats], model: this.entryOf(item) }
      item.engine = engine.id
    }
    if (request.idle_exit_secs !== undefined) item.idle = request.idle_exit_secs
    if (request.load_policy !== undefined) {
      item.policy = request.load_policy
      if (item.policy === 'keep_loaded' && (item.state === 'stopped' || item.state === 'failed')) this.load(request)
    }
    return { ok: true, model: this.entryOf(item) }
  }

  load(ref: LmModelRef) {
    this.check()
    const item = this.find(ref)
    if (item.state === 'stopped' || item.state === 'failed') {
      item.state = 'starting'
      item.reason = undefined
      item.startedAt = Date.now()
      item.lastUsed = Date.now() / 1000
    }
    return { ok: true }
  }

  unload(ref: LmModelRef) {
    this.check()
    const item = this.find(ref)
    item.state = 'stopped'
    item.backend = undefined
    item.waitingFor = undefined
    item.inFlight = 0
    for (const other of this.installed) {
      if (other.waitingFor === ref.app_id) {
        other.waitingFor = undefined
        other.state = 'starting'
        other.startedAt = Date.now()
      }
    }
    return { ok: true }
  }

  /** The install the system installer dialog would start (the prototype installer does not install model Apps). */
  startInstall(did: string): string {
    this.check()
    const task = `t-model-${++this.taskSeq}`
    this.downloads.push({ variant: variantOf(did), task, startedAt: Date.now(), canceled: false })
    return task
  }

  installTasks(): LocalInstallTask[] {
    this.check()
    this.finishDownloads()
    const now = Date.now()
    return this.downloads.map((download) => {
      const percent = Math.min(99, Math.round(((now - download.startedAt) / 4000) * 100))
      const total = download.variant.size / GB
      return {
        task_id: download.task,
        app_did: appDid(download.variant),
        app_name: download.variant.show,
        percent,
        stage: 'acquire',
        message: `Downloading weights: ${((total * percent) / 100).toFixed(1)} of ${total.toFixed(1)} GB`,
        cancellable: true,
      }
    })
  }

  uninstall(appInstanceId: string) {
    this.check()
    const id = appInstanceId.split('@')[0]
    this.installed = this.installed.filter((item) => appId(item.variant) !== id)
    for (const other of this.installed) if (other.waitingFor === id) {
      other.waitingFor = undefined
      other.state = 'starting'
      other.startedAt = Date.now()
    }
    return { taskId: null }
  }
}

let world: MockLocalModelsWorld | null = null

export function mockLocalModelsWorld(): MockLocalModelsWorld {
  const raw = new URLSearchParams(globalThis.location?.search ?? '').get('lmScenario')
  const scenario: LocalModelsScenario = raw === 'cpu' || raw === 'unavailable' ? raw : 'gpu'
  if (!world || world.scenario !== scenario) world = new MockLocalModelsWorld(scenario)
  return world
}
