// The `local-models` service of the prototype runtime. `?lmScenario=` picks the Zone:
//   gpu (default)  one node with an RTX 3060 (12 GB) and 32 GB of memory: a model in use, one waiting for it with an
//                  ETA, one kept loaded, one failed with a reason; the 27B fits partly on the GPU, its Q8 nowhere.
//   cpu            one node without a GPU (32 GB): nothing installed yet; CUDA and Vulkan unusable with reasons.
//   igpu           a Windows PC with a Radeon 890M that shares its 32 GB: a model runs on it with Vulkan.
//   mac            a Mac with an M4 Pro (48 GB unified memory) on macOS 26.3: MLX is recommended (faster here) and its
//                  engine is not downloaded yet; llama.cpp runs on Metal.
//   mac-old        the same Mac on macOS 15.6: MLX needs 26.2, so only llama.cpp can be used.
//   deploy         the Mac of `mac` with an old ext-model-loader (1.0.0): it does not carry mlx-serve, and the test
//                  engine's only build needs 1.1.0; llama.cpp's Metal build is still downloading for one model (40 %),
//                  another model's deploy failed (retry asks the node to deploy again).
//   unavailable    the service does not answer.
// The gpu Zone also has Qwen3-TTS 1.7B installed (personal voices), and MLX shown as needing Apple silicon.
// Model App installs and uninstalls are mocked here too, so the page, its list and its cards stay consistent.
import type {
  BackendStatus,
  EngineNodeStatus,
  FitClass,
  LmCatalogEntry,
  LmCatalogResult,
  LmDeployOption,
  LmDeployOptionsRequest,
  LmDeployOptionsResult,
  LmDeployPrepareRequest,
  LmDeployPrepareResult,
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
  LocalInstallFailure,
  LocalInstallTask,
  LocalTaskResult,
  ModelMode,
  ModelDevice,
  ModelPool,
  ModelRuntimeStatus,
  PoolKind,
  PoolReservation,
} from '../datamodel/local-models'
import { contextMemoryMb, osVersionAtLeast, POOL_MEM, unifiedGpu } from '../datamodel/local-models'

export type LocalModelsScenario = 'gpu' | 'cpu' | 'igpu' | 'mac' | 'mac-old' | 'deploy' | 'unavailable'
const SCENARIOS: readonly LocalModelsScenario[] = ['gpu', 'cpu', 'igpu', 'mac', 'mac-old', 'deploy', 'unavailable']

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

function nodeFit(status: Pick<ModelRuntimeStatus, 'pools' | 'devices'>, need: number, backend: string | undefined): FitClass {
  const fit = fitOn(status.pools, need)
  const gpu = unifiedGpu(status.devices)
  if (fit !== 'cpu' || !gpu || !backend || backend === 'cpu') return fit
  return gpu.usable_mb === undefined || need <= gpu.usable_mb ? 'unified' : 'partial'
}

function place(pools: ModelPool[], need: number): PoolReservation[] {
  const mem = pools.find((item) => item.kind === 'mem')!
  const gpu = pools.filter((item) => item.kind === 'gpu').sort((a, b) => b.capacity_mb - a.capacity_mb)[0]
  if (gpu && need <= gpu.capacity_mb) return [{ pool: gpu.name, mb: need }]
  if (gpu && gpu.capacity_mb > 0) return [{ pool: gpu.name, mb: gpu.capacity_mb }, { pool: mem.name, mb: need - gpu.capacity_mb }]
  return [{ pool: mem.name, mb: need }]
}

interface Variant { catalog: string; variant: string; show: string; size: number; need: number; format?: string; mode?: LmCatalogEntry['mode']; mem?: LmModelEntry['mem_mb'] }

const VARIANTS: Variant[] = [
  { catalog: 'qwen3.5-27b', variant: 'q4_k_m', show: 'Qwen3.5 27B · Q4_K_M', size: 16.7 * GB, need: 18200 },
  { catalog: 'qwen3.5-27b', variant: 'q6_k', show: 'Qwen3.5 27B · Q6_K', size: 22.4 * GB, need: 25000 },
  { catalog: 'qwen3.5-27b', variant: 'q8_0', show: 'Qwen3.5 27B · Q8_0', size: 28.7 * GB, need: 37500 },
  { catalog: 'qwen2.5-coder-32b', variant: 'q4_k_m', show: 'Qwen2.5 Coder 32B · Q4_K_M', size: 19.9 * GB, need: 21500 },
  { catalog: 'qwen2.5-coder-32b', variant: 'q8_0', show: 'Qwen2.5 Coder 32B · Q8_0', size: 34.8 * GB, need: 42000 },
  { catalog: 'qwen3.5-4b', variant: 'q4_k_m', show: 'Qwen3.5 4B · Q4_K_M', size: 2.7 * GB, need: 4825, mem: { base: 4300, per_1k_ctx: 32 } },
  { catalog: 'qwen3.5-4b', variant: 'q8_0', show: 'Qwen3.5 4B · Q8_0', size: 4.5 * GB, need: 6100 },
  { catalog: 'qwen3.5-4b', variant: 'test', show: 'Qwen3.5 4B · test format', size: 0.1 * GB, need: 600, format: 'test' },
  { catalog: 'qwen3.6-35b-a3b', variant: 'q4_k_m', show: 'Qwen3.6 35B-A3B · Q4_K_M', size: 21.4 * GB, need: 23000 },
  { catalog: 'qwen3-embedding-4b', variant: 'q8_0', show: 'Qwen3 Embedding 4B · Q8_0', size: 4.3 * GB, need: 5200, mode: 'embedding' },
  { catalog: 'qwen3.5-27b', variant: 'mlx-4bit', show: 'Qwen3.5 27B · MLX 4-bit', size: 15.1 * GB, need: 17000, format: 'mlx' },
  { catalog: 'qwen3.5-4b', variant: 'mlx-4bit', show: 'Qwen3.5 4B · MLX 4-bit', size: 2.5 * GB, need: 3100, format: 'mlx' },
  { catalog: 'qwen3-tts-12hz-1.7b-base', variant: 'bf16', show: 'Qwen3-TTS 1.7B Base · BF16', size: 4.3 * GB, need: 7100, mode: 'tts' },
  { catalog: 'qwen3-tts-12hz-0.6b-base', variant: 'bf16', show: 'Qwen3-TTS 0.6B Base · BF16', size: 1.9 * GB, need: 4400, mode: 'tts' },
]

/** The engine table (`buckyos_api::ENGINES`) as far as the mock needs it. */
interface MockEngine {
  view: Omit<LmEngineView, 'node'>
  modes: ModelMode[]
  platforms: string[]
  minOs?: string
  preferredOn: string[]
  /** Bytes of its build to download where it is not downloaded yet. */
  downloadBytes: number
}

const appName = (v: Variant) => `${v.catalog}-${v.variant}`.toLowerCase().replace(/[^a-z0-9]/g, '-')
const appDid = (v: Variant) => `did:bns:${appName(v)}.buckyos`
const appId = (v: Variant) => `${appName(v)}.buckyos.bns.did`
const variantOf = (id: string) => VARIANTS.find((v) => appId(v) === id || appDid(v) === id)!
const serves = (engine: MockEngine, v: Variant) => engine.view.formats.includes(v.format ?? 'gguf') && engine.modes.includes(v.mode ?? 'chat')

interface Installed {
  variant: Variant
  ctx_size?: number
  parallel?: number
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
  /** The node's deploy: downloading the engine build (`downloaded` of `ENGINE_BUILD_SIZE`) or failed with a reason. */
  deploy?: { state: 'deploying'; downloaded: number } | { state: 'failed'; reason: string }
}

interface Download { variant: Variant; task: string; startedAt: number; canceled: boolean }
/** A failed install: `fraction` of the weights downloaded before it failed. */
interface Failure { variant: Variant; task: string; message: string; fraction: number; at: number }
/** An uninstall task: it ends `UNINSTALL_MS` after it started, failed when `error` is set. */
interface Uninstall { startedAt: number; error?: string }

const backend = (name: string, state: BackendStatus['build_state'], probe: BackendStatus['probe'], reason?: string, devices?: string[], build = `linux-x86_64-${name}`, downloadBytes = 0): BackendStatus => ({
  backend: name,
  build,
  build_state: state,
  probe,
  ...(reason ? { reason } : {}),
  ...(devices ? { engine_devices: devices } : {}),
  download_bytes: state === 'ready' ? 0 : downloadBytes,
})

const LLAMA: Omit<LmEngineView, 'node'> = {
  id: 'llama.cpp', display_name: 'llama.cpp', version: 'b12774', formats: ['gguf'],
  protocols: [
    { client: 'legacy-openai-chat-completions', api_type: 'llm', path: '/chat/completions', mode: 'chat' },
    { client: 'openai-embeddings', api_type: 'embedding', path: '/embeddings', mode: 'embedding' },
    { client: 'rerank', api_type: 'rerank', path: '/rerank', mode: 'rerank' },
    { client: 'llama-server-tts', api_type: 'audio.tts', path: '/audio/speech', mode: 'tts' },
  ],
}
const MLX: Omit<LmEngineView, 'node'> = {
  id: 'mlx', display_name: 'MLX (mlx-serve)', version: 'v26.11.4', formats: ['mlx'],
  protocols: [{ client: 'legacy-openai-chat-completions', api_type: 'llm', path: '/chat/completions', mode: 'chat' }],
}
const TEST_ENGINE: Omit<LmEngineView, 'node'> = {
  id: 'test-engine', display_name: 'Test engine', version: '1', formats: ['test'],
  protocols: [{ client: 'legacy-openai-chat-completions', api_type: 'llm', path: '/chat/completions', mode: 'chat' }],
}
/** A Server node of the `cpu` Zone that reports hardware but does not run model Apps (local-models is on NODE). */
const OTHER_NODE = 'node2'
const OTHER_ENGINE: EngineNodeStatus = {
  backends: [backend('metal', 'ready', 'usable', undefined, ['MTL0'], 'darwin-arm64-metal')],
  requested: 'auto',
  selected: 'metal',
}
const MLX_DOWNLOAD = 98_362_127
const MLX_MIN_OS = '26.2'
const ENGINE_BUILD = 'darwin-arm64-metal'
const ENGINE_BUILD_SIZE = 61_000_000
/** The ext-model-loader version the deploy Zone's test build needs. */
const PACKAGE_NEEDED = '1.1.0'
const ENGINE_TABLE: MockEngine[] = [
  { view: LLAMA, modes: ['chat', 'embedding', 'rerank', 'tts'], platforms: ['linux-x86_64', 'linux-aarch64', 'windows-x86_64', 'darwin-arm64', 'darwin-x86_64'], preferredOn: [], downloadBytes: 61_000_000 },
  { view: MLX, modes: ['chat'], platforms: ['darwin-arm64'], minOs: MLX_MIN_OS, preferredOn: ['darwin-arm64'], downloadBytes: MLX_DOWNLOAD },
  { view: TEST_ENGINE, modes: ['chat'], platforms: ['*'], preferredOn: [], downloadBytes: 0 },
]
const FIT_ORDER: Record<FitClass, number> = { gpu: 0, unified: 1, partial: 2, cpu: 3, no_fit: 4 }
const DOWNLOAD_MS = 4000
const UNINSTALL_MS = 800

export class MockLocalModelsWorld {
  readonly scenario: LocalModelsScenario
  private enabled = true
  private limits: Record<string, number | undefined> = {}
  private backendChoice: Record<string, string> = {}
  private detectSeq = 0
  private vulkanDownloadedAt: number | null = null
  private installed: Installed[] = []
  private downloads: Download[] = []
  private failures: Failure[] = []
  private uninstalls = new Map<string, Uninstall>()
  /** Uninstalls armed to fail, by AppId. */
  private uninstallFailures: Record<string, string> = {}
  private generation = 3
  private taskSeq = 0
  private mlxDownloadedAt: number | null = null
  /** Engines remembered by `deploy.prepare`, by AppId. */
  private prepared: Record<string, string> = {}

  constructor(scenario: LocalModelsScenario) {
    this.scenario = scenario
    const now = Date.now() / 1000
    const find = (catalog: string, variant: string) => VARIANTS.find((v) => v.catalog === catalog && v.variant === variant)!
    if (scenario === 'deploy') {
      this.installed = [
        { variant: find('qwen3.5-4b', 'q4_k_m'), state: 'stopped', engine: 'llama.cpp', idle: 300, policy: 'on_demand', inFlight: 0, deploy: { state: 'deploying', downloaded: ENGINE_BUILD_SIZE * 0.4 } },
        { variant: find('qwen3-embedding-4b', 'q8_0'), state: 'stopped', engine: 'llama.cpp', idle: 300, policy: 'on_demand', inFlight: 0, deploy: { state: 'failed', reason: `downloading the engine build ${ENGINE_BUILD} failed: HTTP 503 from the download server` } },
      ]
      return
    }
    if (scenario === 'igpu') {
      this.installed = [{ variant: find('qwen3.5-4b', 'q4_k_m'), state: 'ready', engine: 'llama.cpp', backend: 'vulkan', idle: 300, policy: 'on_demand', lastUsed: now - 60, inFlight: 0 }]
      return
    }
    if (scenario !== 'gpu') return
    this.installed = [
      { variant: find('qwen2.5-coder-32b', 'q4_k_m'), state: 'busy', engine: 'llama.cpp', backend: 'cuda', idle: 300, policy: 'on_demand', lastUsed: now - 120, inFlight: 1 },
      { variant: find('qwen3.6-35b-a3b', 'q4_k_m'), state: 'waiting', engine: 'llama.cpp', idle: 300, policy: 'on_demand', lastUsed: now - 86400, inFlight: 0, waitingFor: appId(find('qwen2.5-coder-32b', 'q4_k_m')) },
      { variant: find('qwen3.5-4b', 'q4_k_m'), state: 'ready', engine: 'llama.cpp', backend: 'cuda', idle: 600, policy: 'keep_loaded', lastUsed: now - 3600, inFlight: 0 },
      { variant: find('qwen3-embedding-4b', 'q8_0'), state: 'failed', reason: 'llama-server exited with code 1: unknown model architecture \'qwen3emb\'', engine: 'llama.cpp', idle: 300, policy: 'on_demand', inFlight: 0 },
      { variant: find('qwen3-tts-12hz-1.7b-base', 'bf16'), state: 'stopped', engine: 'llama.cpp', idle: 300, policy: 'on_demand', lastUsed: now - 7200, inFlight: 0 },
    ]
  }

  private get mac() { return this.scenario === 'mac' || this.scenario === 'mac-old' || this.scenario === 'deploy' }
  private get platform() { return this.mac ? 'darwin-arm64' : this.scenario === 'igpu' ? 'windows-x86_64' : 'linux-x86_64' }
  private get osVersion() { return this.scenario === 'mac' || this.scenario === 'deploy' ? '26.3' : this.scenario === 'mac-old' ? '15.6' : undefined }
  /** The test engine is reported on the gpu and deploy Zones. */
  private get testEngine() { return this.scenario === 'gpu' || this.scenario === 'deploy' }
  /** Engines this node reports: those with a build for its platform (`engine.list`), and the test engine. */
  private nodeEngines(): MockEngine[] {
    return ENGINE_TABLE.filter((engine) => (engine.view.id === TEST_ENGINE.id ? this.testEngine : engine.platforms.includes(this.platform)))
  }

  private check() {
    if (this.scenario === 'unavailable') throw new MockLocalModelsError('transport', 'RPC call failed: Failed to fetch')
  }

  private devices(): ModelDevice[] {
    if (this.scenario === 'gpu') return [{ id: 'gpu0', vendor: 'nvidia', name: 'NVIDIA GeForce RTX 3060', vram_mb: 12288, unified: false, driver_version: '580.95' }]
    if (this.scenario === 'igpu') return [{ id: 'gpu0', vendor: 'amd', name: 'AMD Radeon(TM) 890M Graphics', unified: true, usable_mb: 16700 }]
    return this.mac ? [{ id: 'gpu0', vendor: 'apple', name: 'Apple M4 Pro', unified: true }] : []
  }

  private pools(): ModelPool[] {
    if (this.mac) return [pool('mem', 'mem', 49152, undefined, this.limits.mem)]
    const memTotal = 32768
    return this.scenario === 'gpu'
      ? [pool('gpu0', 'gpu', 12288, 'gpu0', this.limits.gpu0), pool('mem', 'mem', memTotal, undefined, this.limits.mem)]
      : [pool('mem', 'mem', memTotal, undefined, this.limits.mem)]
  }

  private engineStatus(engine: string): EngineNodeStatus {
    const requested = this.backendChoice[engine] ?? 'auto'
    const outdated = (build: string) => `${build} needs ext-model-loader ${PACKAGE_NEEDED} or later; this node has 1.0.0`
    if (engine === TEST_ENGINE.id && this.scenario === 'deploy') {
      const cpu: BackendStatus = { ...backend('cpu', 'not_downloaded', 'unusable', outdated('test-cpu'), undefined, 'test-cpu'), unavailable: 'engine_outdated', requires: PACKAGE_NEEDED }
      return { requested, reason: `no build of test-engine works on this node: ${cpu.reason}`, backends: [cpu] }
    }
    if (engine === TEST_ENGINE.id) return { requested, selected: 'cpu', backends: [{ backend: 'cpu', build: 'test-cpu', build_state: 'ready', probe: 'usable', download_bytes: 0 }] }
    if (engine === MLX.id && this.scenario === 'deploy') {
      const metal: BackendStatus = { ...backend('metal', 'not_downloaded', 'unusable', 'ext-model-loader 1.0.0 does not carry mlx-serve', undefined, 'darwin-arm64-metal', MLX_DOWNLOAD), unavailable: 'not_in_package' }
      return { requested, reason: `no build of mlx works on this node: ${metal.reason}`, backends: [metal] }
    }
    if (engine === MLX.id) {
      const tooOld = osVersionAtLeast(this.osVersion, MLX_MIN_OS) === false
      const state: BackendStatus['build_state'] = this.mlxDownloadedAt === null ? 'not_downloaded' : Date.now() - this.mlxDownloadedAt > 1200 ? 'ready' : 'downloading'
      const metal = tooOld
        ? backend('metal', 'not_downloaded', 'unusable', `darwin-arm64-metal: the OS is ${this.osVersion}, it needs ${MLX_MIN_OS} or later`, undefined, 'darwin-arm64-metal', MLX_DOWNLOAD)
        : backend('metal', state, state === 'ready' ? 'usable' : 'candidate', undefined, state === 'ready' ? ['Apple M4 Pro'] : undefined, 'darwin-arm64-metal', MLX_DOWNLOAD)
      return { requested, ...(tooOld ? { reason: `no build of mlx works on this node: ${metal.reason}` } : { selected: 'metal' }), backends: [metal] }
    }
    if (this.scenario === 'deploy') {
      const downloading = this.installed.some((item) => item.deploy?.state === 'deploying')
      return { requested, selected: 'metal', backends: [backend('metal', downloading ? 'downloading' : 'ready', downloading ? 'candidate' : 'usable', undefined, undefined, ENGINE_BUILD, ENGINE_BUILD_SIZE)] }
    }
    if (this.mac) return { requested, selected: 'metal', backends: [backend('metal', 'ready', 'usable', undefined, ['MTL0'], 'darwin-arm64-metal')] }
    if (this.scenario === 'igpu') {
      const backends = [
        backend('vulkan', 'ready', 'usable', undefined, ['Vulkan0'], 'windows-x86_64-vulkan'),
        backend('cpu', 'not_downloaded', 'candidate', undefined, undefined, 'windows-x86_64-cpu', 25_288_075),
      ]
      return { requested, selected: requested === 'auto' ? 'vulkan' : requested, backends }
    }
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
    return [{ node_id: NODE, fit: nodeFit({ pools: this.pools(), devices: this.devices() }, v.need, this.engineStatus(v.format === 'mlx' ? MLX.id : LLAMA.id).selected), need_mb: v.need }]
  }

  private entryOf(item: Installed, nowMs = Date.now()): LmModelEntry {
    const v = item.variant
    const ctx_size = item.ctx_size ?? 16384
    const need = v.mem ? contextMemoryMb(v.mem, ctx_size) : v.need
    let state = item.state
    if (state === 'starting' && item.startedAt && nowMs - item.startedAt > 1500) {
      item.state = state = 'ready'
      item.backend = this.engineStatus(item.engine).selected ?? 'cpu'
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
      reservations: loaded ? place(pools, need) : [],
      need_mb: need,
      mem_mb: v.mem,
      unsupported_features: ['web_search'],
      ...(item.backend ? { measured_mb: need - 140 } : {}),
      ...(item.lastUsed ? { last_used_at: Math.round(item.lastUsed) } : {}),
      in_flight: state === 'busy' ? item.inFlight : 0,
      settings: { engine: item.engine, device: 'auto', ctx_size, parallel: item.parallel ?? 1, idle_exit_secs: item.idle, load_policy: item.policy },
      ...(state === 'waiting' && blocker ? { waiting: { blockers: [{ served_name: blocker.variant.catalog, app_id: appId(blocker.variant), ...(releaseAt ? { release_at: releaseAt } : {}) }], ...(releaseAt ? { eta_at: releaseAt } : {}) } } : {}),
      shadowed: false,
      ...(item.deploy ? {
        deploy: item.deploy.state === 'deploying'
          ? { node_id: NODE, state: 'deploying', progress: { build: ENGINE_BUILD, size_bytes: ENGINE_BUILD_SIZE, downloaded_bytes: Math.round(item.deploy.downloaded) } }
          : { node_id: NODE, state: 'failed', reason: item.deploy.reason },
      } : {}),
    }
  }

  private finishDownloads() {
    const now = Date.now()
    for (const download of this.downloads.filter((item) => !item.canceled && now - item.startedAt > DOWNLOAD_MS)) {
      if (!this.installed.some((item) => item.variant === download.variant)) {
        this.installed.push({ variant: download.variant, state: 'stopped', engine: this.engineFor(download.variant), idle: 300, policy: 'on_demand', inFlight: 0 })
      }
    }
    this.downloads = this.downloads.filter((item) => !item.canceled && now - item.startedAt <= DOWNLOAD_MS)
  }

  hardware(): LmHardwareResult {
    this.check()
    const node: LmNodeHardware = {
      node_id: NODE,
      status: {
        schema: 'buckyos.model_runtime.status/1',
        platform: this.platform,
        ...(this.osVersion ? { os_version: this.osVersion } : {}),
        devices: this.devices(),
        pools: this.pools(),
        engines: Object.fromEntries(this.nodeEngines().map((engine) => [engine.view.id, this.engineStatus(engine.view.id)])),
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
    return { nodes: this.scenario === 'cpu' ? [node, this.otherNode()] : [node], model_node: NODE }
  }

  private otherNode(): LmNodeHardware {
    return {
      node_id: OTHER_NODE,
      status: {
        schema: 'buckyos.model_runtime.status/1',
        platform: 'darwin-arm64',
        os_version: '26.3',
        devices: [{ id: 'gpu0', vendor: 'apple', name: 'Apple M2', unified: true }],
        pools: [{ name: POOL_MEM, kind: 'mem', total_mb: 16384, reserved_mb: 4096, capacity_mb: 12288 }],
        engines: { 'llama.cpp': OTHER_ENGINE },
        detect_seq: 0,
        enabled: true,
      },
      settings: { enabled: true, backends: {}, pool_limits_mb: {}, detect_seq: 0 },
    }
  }

  engines(): LmEngineListResult {
    this.check()
    const own = { node_id: NODE, engines: this.nodeEngines().map(({ view }) => ({ ...view, node: this.engineStatus(view.id) })) }
    return { nodes: this.scenario === 'cpu' ? [own, { node_id: OTHER_NODE, engines: [{ ...LLAMA, node: OTHER_ENGINE }] }] : [own] }
  }

  /** local-models changes only the node it runs on. */
  private ownNode(nodeId: string) {
    if (nodeId !== NODE) throw new MockLocalModelsError(`local models run only on ${NODE}, not on ${nodeId}`, 'invalid')
  }

  selectEngine(request: LmEngineSelectRequest) {
    this.check()
    this.ownNode(request.node_id)
    if (request.backend) {
      if (request.backend === 'auto') delete this.backendChoice[request.engine]
      else this.backendChoice[request.engine] = request.backend
    }
    if (request.detect) {
      this.detectSeq += 1
      for (const item of this.installed) if (item.deploy?.state === 'failed' && item.engine === request.engine) item.deploy = { state: 'deploying', downloaded: 0 }
      if (this.scenario === 'gpu' && this.vulkanDownloadedAt === null) this.vulkanDownloadedAt = Date.now()
      if (this.scenario === 'mac' && this.mlxDownloadedAt === null) this.mlxDownloadedAt = Date.now()
    }
    return { ok: true }
  }

  setDevice(request: LmDeviceSetRequest) {
    this.check()
    this.ownNode(request.node_id)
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
    const options = new Map<string, LmDeployOption[]>()
    for (const catalogId of new Set(VARIANTS.map((v) => v.catalog))) {
      for (const option of this.optionsFor(catalogId)) options.set(option.app_did, [...(options.get(option.app_did) ?? []), option])
    }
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
        defaults: { ctx_size: 16384, parallel: 1 },
        size_bytes: v.size,
        license: LICENSE,
        engines: ENGINE_TABLE.filter((engine) => serves(engine, v)).map((engine) => engine.view.id),
        fits: this.fits(v),
        ...(installed ? { installed_app_instances: [`${appId(v)}@alice`] } : {}),
        ...(sibling ? { sibling_installed: appId(sibling.variant) } : {}),
        origin: 'preinstalled',
        options: options.get(appDid(v)) ?? [],
      }
    })
    return { items, feed_generation: this.generation }
  }

  private status(): ModelRuntimeStatus {
    return this.hardware().nodes[0].status!
  }

  /** `deploy_options` (§4.8): each variant × engine that reads it × node, why not when unusable, one recommended. */
  private optionsFor(catalogId: string): LmDeployOption[] {
    const status = this.status()
    const options: LmDeployOption[] = []
    for (const v of VARIANTS.filter((item) => item.catalog === catalogId)) {
      for (const engine of ENGINE_TABLE.filter((item) => serves(item, v) && (item.view.id !== TEST_ENGINE.id || this.testEngine))) {
        const option: LmDeployOption = {
          engine: engine.view.id, engine_name: engine.view.display_name, app_did: appDid(v), app_id: appId(v), variant: v.variant, format: v.format ?? 'gguf',
          node_id: NODE, fit: nodeFit(status, v.need, status.engines[engine.view.id]?.selected), need_mb: v.need, size_bytes: v.size, engine_download_bytes: 0, unsupported_features: ['web_search'],
          available: false, recommended: false,
        }
        const engineStatus = status.engines[engine.view.id]
        const selected = engineStatus?.backends.find((item) => item.backend === engineStatus.selected)
        if (!engine.platforms.includes('*') && !engine.platforms.includes(status.platform)) Object.assign(option, { unavailable: 'platform', requires: engine.platforms.join(',') })
        else if (engine.minOs && osVersionAtLeast(status.os_version, engine.minOs) === false) Object.assign(option, { unavailable: 'os_version', requires: engine.minOs })
        else if (!status.enabled) option.unavailable = 'node_disabled'
        else if (!engineStatus) option.unavailable = 'not_detected'
        else if (!selected) {
          const lacking = engineStatus.backends.find((item) => item.unavailable)
          Object.assign(option, { unavailable: lacking?.unavailable ?? 'engine_unusable', ...(lacking?.requires ? { requires: lacking.requires } : {}),
            detail: lacking?.reason ?? engineStatus.reason ?? engineStatus.backends.find((item) => item.reason)?.reason })
        }
        else Object.assign(option, { available: true, backend: selected.backend, engine_download_bytes: selected.build_state === 'ready' ? 0 : selected.download_bytes ?? 0 })
        options.push(option)
      }
    }
    const preferred = (option: LmDeployOption) => ENGINE_TABLE.find((engine) => engine.view.id === option.engine)!.preferredOn.includes(status.platform)
    const order = (option: LmDeployOption) => ENGINE_TABLE.findIndex((engine) => engine.view.id === option.engine)
    const compare = (a: LmDeployOption, b: LmDeployOption) => Number(b.available) - Number(a.available) || FIT_ORDER[a.fit] - FIT_ORDER[b.fit]
      || Number(preferred(b)) - Number(preferred(a)) || order(a) - order(b) || b.size_bytes - a.size_bytes
    const usable = options.filter((option) => option.available).sort(compare)
    const best = usable[0]
    if (best) {
      const rival = usable.find((option) => option.engine !== best.engine)
      best.recommended = true
      best.reason = !rival ? 'only_choice' : FIT_ORDER[best.fit] !== FIT_ORDER[rival.fit] ? 'better_fit' : preferred(best) !== preferred(rival) ? 'faster_here' : 'default'
    }
    return options
  }

  /** The engine a newly installed model gets (§4.8): the one `deploy.prepare` remembered, else the recommended one, else the first that reads it. */
  private engineFor(v: Variant): string {
    const remembered = this.prepared[appId(v)]
    if (remembered) return remembered
    const mine = this.optionsFor(v.catalog).filter((option) => option.app_did === appDid(v))
    return (mine.find((option) => option.recommended) ?? mine.find((option) => option.available) ?? mine[0])?.engine ?? LLAMA.id
  }

  deployOptions(request: LmDeployOptionsRequest): LmDeployOptionsResult {
    this.check()
    if (request.catalog.driver !== 'qwen') return { options: [] }
    return { options: this.optionsFor(request.catalog.id) }
  }

  deployPrepare(request: LmDeployPrepareRequest): LmDeployPrepareResult {
    this.check()
    const v = VARIANTS.find((item) => appDid(item) === request.app_did)
    if (!v) throw new MockLocalModelsError('not_found', `${request.app_did} is not in the local-models catalog`)
    const engine = ENGINE_TABLE.find((item) => item.view.id === request.engine)
    if (!engine) throw new MockLocalModelsError('invalid_param', `unknown engine \`${request.engine}\``)
    if (!serves(engine, v)) throw new MockLocalModelsError('invalid_param', `${engine.view.display_name} cannot run ${request.app_did}`)
    this.prepared[appId(v)] = engine.view.id
    return { app_did: request.app_did, app_id: appId(v), engine: engine.view.id }
  }

  /** Engines `deploy.prepare` remembered, by AppId (for the e2e tests). */
  preparedEngines(): Record<string, string> {
    return { ...this.prepared }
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
      const engine = [LLAMA, MLX, TEST_ENGINE].find((candidate) => candidate.id === request.engine)
      if (!engine) throw new MockLocalModelsError('invalid_param', `unknown engine ${request.engine}`)
      const format = item.variant.format ?? 'gguf'
      if (!engine.formats.includes(format)) return { ok: false, needs_format: [...engine.formats], model: this.entryOf(item) }
      item.engine = engine.id
    }
    if (request.idle_exit_secs !== undefined) item.idle = request.idle_exit_secs
    if (request.ctx_size !== undefined) item.ctx_size = request.ctx_size
    if (request.parallel !== undefined) item.parallel = request.parallel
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
      const percent = Math.min(99, Math.round(((now - download.startedAt) / DOWNLOAD_MS) * 100))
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

  /** The download of `did` fails with `message`, keeping what it downloaded for a retry (`apps.install.model_failures`). */
  failInstall(did: string, message: string) {
    const download = this.downloads.find((item) => !item.canceled && item.variant === variantOf(did))
    if (!download) return
    this.downloads = this.downloads.filter((item) => item !== download)
    const fraction = Math.min(0.99, (Date.now() - download.startedAt) / DOWNLOAD_MS)
    this.failures = [{ variant: download.variant, task: download.task, message, fraction, at: Date.now() }, ...this.failures.filter((item) => item.variant !== download.variant)]
  }

  installFailures(): LocalInstallFailure[] {
    this.check()
    return this.failures.map((failure) => ({
      task_id: failure.task,
      app_did: appDid(failure.variant),
      app_id: appName(failure.variant),
      app_name: failure.variant.show,
      app_version: '1.0.0',
      owner_user_id: 'devtest',
      error: { stage: 'acquire', code: 'ACQUISITION_FAILED', retryable: true, message: failure.message },
      failed_at: Math.floor(failure.at / 1000),
      size_bytes: failure.variant.size,
      downloaded_bytes: Math.round(failure.variant.size * failure.fraction),
      retryable: true,
    }))
  }

  /** `apps.install.retry`: a new task that resumes the download. */
  retryInstall(taskId: string) {
    this.check()
    const failure = this.failures.find((item) => item.task === taskId)
    if (!failure) throw new MockLocalModelsError(`task ${taskId} is not a failed model install`, 'NOT_FOUND')
    this.failures = this.failures.filter((item) => item !== failure)
    const task = `t-model-${++this.taskSeq}`
    this.downloads.push({ variant: failure.variant, task, startedAt: Date.now() - failure.fraction * DOWNLOAD_MS, canceled: false })
    return { taskId: task }
  }

  /** `apps.install.abandon`: the failure goes, with the weights it downloaded. */
  abandonInstall(taskId: string) {
    this.check()
    this.failures = this.failures.filter((item) => item.task !== taskId)
  }

  /** The next uninstall of `id` (an AppId) fails with `message` and leaves the model installed. */
  failUninstall(id: string, message: string) {
    this.uninstallFailures[id] = message
  }

  uninstall(appInstanceId: string) {
    this.check()
    const id = appInstanceId.split('@')[0]
    const taskId = `t-uninstall-${++this.taskSeq}`
    const error = this.uninstallFailures[id]
    delete this.uninstallFailures[id]
    this.uninstalls.set(taskId, { startedAt: Date.now(), ...(error ? { error } : {}) })
    if (error) return { taskId }
    this.installed = this.installed.filter((item) => appId(item.variant) !== id)
    for (const other of this.installed) if (other.waitingFor === id) {
      other.waitingFor = undefined
      other.state = 'starting'
      other.startedAt = Date.now()
    }
    return { taskId }
  }

  taskResult(taskId: string): LocalTaskResult {
    const task = this.uninstalls.get(taskId)
    if (!task) throw new MockLocalModelsError(`task ${taskId} not found`, 'NOT_FOUND')
    if (Date.now() - task.startedAt < UNINSTALL_MS) return { state: 'running' }
    return task.error ? { state: 'failed', error: task.error } : { state: 'succeeded' }
  }
}

let world: MockLocalModelsWorld | null = null

export function mockLocalModelsWorld(): MockLocalModelsWorld {
  const raw = new URLSearchParams(globalThis.location?.search ?? '').get('lmScenario')
  const scenario: LocalModelsScenario = SCENARIOS.find((item) => item === raw) ?? 'gpu'
  if (!world || world.scenario !== scenario) world = new MockLocalModelsWorld(scenario)
  return world
}
