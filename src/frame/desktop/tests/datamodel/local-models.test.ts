import {
  appsInFormats, bestFit, catalogKey, deployPercent, displayState, engineChoices, engineViews, idleMinutesToSecs, idleSecsToMinutes, initialEngine, installTaskFor, isRoutable,
  limitGbToMb, localPresence, localTtsModels, osVersionAtLeast, parseContext, reservedMb, runsSomewhere, secondsUntil, siblingOf, slotWindow, variantsFor, variantsOnEngine,
  type LmCatalogEntry, type LmDeployOption, type LmModelState, type LmNodeFit, type ModelPool,
} from '../../src/app/ai-center/datamodel/local-models.ts'
import { MockLocalModelsError, MockLocalModelsWorld } from '../../src/app/ai-center/mock/local-models.ts'

function assert(value: unknown, message: string): asserts value {
  if (!value) throw new Error(message)
}

function assertEquals<T>(actual: T, expected: T, message: string) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
}

function throws(work: () => unknown, code: string, message: string) {
  try {
    work()
  } catch (error) {
    assert(error instanceof MockLocalModelsError && error.code === code, `${message}: wrong error ${String(error)}`)
    return
  }
  throw new Error(`${message}: did not throw`)
}

const fit = (node_id: string, f: LmNodeFit['fit']): LmNodeFit => ({ node_id, fit: f, need_mb: 1000 })

function entry(variant: string, size: number, fits: LmNodeFit[], extra: Partial<LmCatalogEntry> = {}): LmCatalogEntry {
  return {
    app_did: `did:bns:m-${variant}.buckyos`, app_id: `m-${variant}.buckyos.bns.did`, show_name: `M ${variant}`, version: '1.0.0',
    catalog: { driver: 'qwen', id: 'm' }, variant, format: 'gguf', mode: 'chat', size_bytes: size,
    license: { name: 'Apache-2.0' }, engines: ['llama.cpp'], fits, origin: 'preinstalled', ...extra,
  }
}

Deno.test('the best fit over the nodes; unknown when no node reported', () => {
  assertEquals(bestFit([]), null, 'no node')
  assertEquals(bestFit([fit('a', 'no_fit'), fit('b', 'partial'), fit('c', 'cpu')]), 'partial', 'GPU partial beats CPU only')
  assertEquals(bestFit([fit('a', 'cpu'), fit('b', 'gpu')]), 'gpu', 'any GPU fit wins')
  assertEquals(runsSomewhere([fit('a', 'no_fit')]), false, 'fits nowhere')
  assertEquals(runsSomewhere([]), null, 'not checked')
})

Deno.test('quantizations list those that run first, largest first, then unchecked, then those that fit nowhere', () => {
  const items = [
    entry('q4', 10, [fit('a', 'gpu')]),
    entry('q8', 30, [fit('a', 'no_fit')]),
    entry('q6', 20, [fit('a', 'partial')]),
    entry('fp16', 60, []),
    entry('other', 99, [fit('a', 'gpu')], { catalog: { driver: 'qwen', id: 'other' } }),
  ]
  assertEquals(variantsFor(items, { driver: 'qwen', id: 'm' }).map((item) => item.variant), ['q6', 'q4', 'fp16', 'q8'], 'order')
})

Deno.test('cards: deployable from catalog.list, local from model.list', () => {
  const presence = localPresence({ items: [entry('q4', 1, [])], feed_generation: 1 }, null)
  assert(presence.deployable.has('qwen/m') && presence.installed.size === 0, 'catalog only')
  assertEquals(catalogKey({ driver: 'qwen', id: 'm' }), 'qwen/m', 'key')
  assertEquals(localPresence(null, null).deployable.size, 0, 'nothing read')
})

Deno.test('every backend state has a display state, downloading comes from the install task', () => {
  const states: LmModelState[] = ['stopped', 'waiting', 'starting', 'ready', 'busy', 'stopping', 'failed']
  assertEquals(states.map(displayState), ['not_loaded', 'waiting', 'loading', 'ready', 'in_use', 'unloading', 'failed'], 'mapping')
  const tasks = [{ task_id: 't1', app_did: 'did:bns:x.buckyos', percent: 40, cancellable: true }]
  assertEquals(installTaskFor(tasks, 'did:bns:x.buckyos')?.task_id, 't1', 'task by DID')
  assertEquals(installTaskFor(tasks, 'did:bns:y.buckyos'), null, 'no task')
})

Deno.test('idle exit is whole minutes, at least one; smaller values are refused, not raised', () => {
  assertEquals(idleMinutesToSecs('5'), 300, 'five minutes')
  assertEquals(idleMinutesToSecs(' 1 '), 60, 'the minimum')
  assertEquals(idleMinutesToSecs('0'), null, 'zero')
  assertEquals(idleMinutesToSecs('0.5'), null, 'fraction')
  assertEquals(idleMinutesToSecs('-3'), null, 'negative')
  assertEquals(idleMinutesToSecs(''), null, 'empty')
  assertEquals(idleSecsToMinutes(90), 2, 'rounded for display')
})

Deno.test('context and concurrency must fit the model settings fields, and each slot is capped by the catalog', () => {
  assertEquals(parseContext('32768', '2'), { ctx_size: 32768, parallel: 2 }, 'valid settings')
  assertEquals(parseContext('1', '2'), null, 'each slot must have at least one token')
  for (const invalid of ['', '0', '-1', '1.5', '4294967296']) {
    assertEquals(parseContext(invalid, '1'), null, 'invalid context')
    assertEquals(parseContext('32768', invalid), null, 'invalid concurrency')
  }
  assertEquals(slotWindow({ ctx_size: 32769, parallel: 2 }), 16384, 'discard remainder')
  assertEquals(slotWindow({ ctx_size: 131072, parallel: 2 }, 32768), 32768, 'cap each slot after division')
})

Deno.test('pool limit field: GB to MiB, empty clears it, beyond the pool is refused', () => {
  const pool: ModelPool = { name: 'gpu0', kind: 'gpu', total_mb: 12288, reserved_mb: 512, capacity_mb: 11776, device: 'gpu0' }
  assertEquals(limitGbToMb('8', pool), 8192, '8 GB')
  assertEquals(limitGbToMb('', pool), undefined, 'no limit')
  assertEquals(limitGbToMb('13', pool), null, 'more than the device has')
  assertEquals(limitGbToMb('abc', pool), null, 'not a number')
  assertEquals(limitGbToMb('0', pool), null, 'zero')
})

Deno.test('reserved memory, ETA, siblings and the model Apps an engine needs', () => {
  assertEquals(reservedMb({ reservations: [] }), null, 'nothing held')
  assertEquals(reservedMb({ reservations: [{ pool: 'gpu0', mb: 11776 }, { pool: 'mem', mb: 6424 }] }), 18200, 'split')
  assertEquals(secondsUntil(1000, 900_000), 100, 'ahead')
  assertEquals(secondsUntil(1000, 2_000_000), 0, 'never negative')
  const items = [entry('q4', 1, []), entry('q8', 2, [], { sibling_installed: 'm-q4.buckyos.bns.did' }), entry('t', 1, [], { format: 'test' })]
  assertEquals(siblingOf(items, items[1])?.variant, 'q4', 'sibling by AppId')
  assertEquals(siblingOf(items, items[0]), null, 'no sibling')
  assertEquals(appsInFormats(items, { driver: 'qwen', id: 'm' }, ['test']).map((item) => item.variant), ['t'], 'format match')
  const engines = { nodes: [{ node_id: 'a', engines: [
    { id: 'test-engine', display_name: 'Test engine', version: '1', formats: ['test'], protocols: [] },
    { id: 'llama.cpp', display_name: 'llama.cpp', version: 'b12774', formats: ['gguf'], protocols: [] },
  ] }, { node_id: 'b', engines: [{ id: 'llama.cpp', display_name: 'llama.cpp', version: 'b12774', formats: ['gguf'], protocols: [] }] }] }
  assertEquals(engineChoices(engines, 'llama.cpp').map((engine) => engine.id), ['llama.cpp', 'test-engine'], 'current first, once each')
})

Deno.test('mock GPU Zone: partial fit, a model waiting with an ETA, keep_loaded, failed with reason', () => {
  const world = new MockLocalModelsWorld('gpu')
  const catalog = world.catalog().items
  const fitOf = (catalogId: string, variant: string) => catalog.find((item) => item.catalog.id === catalogId && item.variant === variant)!.fits[0].fit
  assertEquals([fitOf('qwen3.5-4b', 'q4_k_m'), fitOf('qwen3.5-27b', 'q4_k_m'), fitOf('qwen3.5-27b', 'q8_0')], ['gpu', 'partial', 'no_fit'], 'fits on a 12 GB GPU')
  assert(catalog.find((item) => item.catalog.id === 'qwen2.5-coder-32b' && item.variant === 'q8_0')?.sibling_installed === 'qwen2-5-coder-32b-q4-k-m.buckyos.bns.did', 'one quantization per model')
  const models = world.models().models
  const waiting = models.find((model) => model.state === 'waiting')!
  assert(waiting.waiting?.blockers[0].served_name === 'qwen2.5-coder-32b' && waiting.waiting.eta_at !== undefined, 'blocker and ETA')
  assert(models.some((model) => model.settings.load_policy === 'keep_loaded' && model.state === 'ready'), 'kept loaded')
  assert(models.some((model) => model.state === 'failed' && model.reason?.includes('exited')), 'failed with a reason')
  const busy = models.find((model) => model.state === 'busy')!
  assertEquals(busy.reservations.map((item) => item.pool), ['gpu0', 'mem'], 'partial placement spans GPU and memory')
})

Deno.test('mock GPU Zone: actions', () => {
  const world = new MockLocalModelsWorld('gpu')
  const failed = world.models().models.find((model) => model.state === 'failed')!
  throws(() => world.setModel({ app_id: failed.app_id, idle_exit_secs: 30 }), 'invalid_param', 'idle under a minute')
  assertEquals(world.setModel({ app_id: failed.app_id, engine: 'test-engine' }).needs_format, ['test'], 'an engine that cannot read gguf')
  world.load({ app_id: failed.app_id })
  assertEquals(world.models().models.find((model) => model.app_id === failed.app_id)?.state, 'starting', 'loading')
  const busy = world.models().models.find((model) => model.state === 'busy')!
  world.unload({ app_id: busy.app_id })
  const after = world.models().models
  assertEquals(after.find((model) => model.app_id === busy.app_id)?.state, 'stopped', 'unloaded')
  assert(!after.some((model) => model.state === 'waiting'), 'the waiting model starts once memory is free')
  world.setDevice({ node_id: 'ood1', pool: 'gpu0', limit_mb: 4096 })
  assertEquals(world.hardware().nodes[0].status?.pools.find((pool) => pool.name === 'gpu0')?.capacity_mb, 4096, 'limit caps capacity')
  world.setDevice({ node_id: 'ood1', pool: 'gpu0' })
  assertEquals(world.hardware().nodes[0].status?.pools.find((pool) => pool.name === 'gpu0')?.limit_mb, undefined, 'no limit_mb clears it')
  world.selectEngine({ node_id: 'ood1', engine: 'llama.cpp', backend: 'cpu', detect: false })
  assertEquals(world.hardware().nodes[0].status?.engines['llama.cpp'].selected, 'cpu', 'backend chosen')
  world.setDevice({ node_id: 'ood1', enabled: false })
  assertEquals(world.catalog().items[0].fits, [], 'a disabled node is not a candidate')
  world.uninstall(`${busy.app_id}@alice`)
  assert(!world.models().models.some((model) => model.app_id === busy.app_id), 'uninstalled')
})

Deno.test('mock CPU Zone and an unavailable service', () => {
  const cpu = new MockLocalModelsWorld('cpu')
  assertEquals(cpu.models().models, [], 'nothing installed')
  assertEquals(cpu.hardware().nodes[0].status?.devices, [], 'no GPU')
  const backends = cpu.hardware().nodes[0].status!.engines['llama.cpp'].backends
  assertEquals(backends.find((item) => item.backend === 'cuda')?.reason, 'No NVIDIA driver found', 'reason for an unusable backend')
  assertEquals(cpu.catalog().items.find((item) => item.catalog.id === 'qwen3.5-27b' && item.variant === 'q4_k_m')?.fits[0].fit, 'cpu', 'CPU tier')
  const down = new MockLocalModelsWorld('unavailable')
  throws(() => down.models(), 'transport', 'unreachable')
})

const option = (engine: string, variant: string, extra: Partial<LmDeployOption> = {}): LmDeployOption => ({
  engine, engine_name: engine === 'mlx' ? 'MLX (mlx-serve)' : engine, app_did: `did:bns:m-${variant}.buckyos`, app_id: `m-${variant}.buckyos.bns.did`, variant,
  format: engine === 'mlx' ? 'mlx' : 'gguf', node_id: 'a', fit: 'gpu', need_mb: 1000, size_bytes: 1, engine_download_bytes: 0, available: true, recommended: false, ...extra,
})

Deno.test('OS versions compare part by part; unknown is null', () => {
  assertEquals([osVersionAtLeast('26.2', '26.2'), osVersionAtLeast('26.10', '26.2'), osVersionAtLeast('15.6', '26.2'), osVersionAtLeast('26.2.1', '26.2')], [true, true, false, true], 'compare')
  assertEquals([osVersionAtLeast(undefined, '26.2'), osVersionAtLeast('beta', '26.2')], [null, null], 'unknown')
})

Deno.test('the engine row: recommended first, usable next, unusable with its reason; starts on the installed, else the recommended', () => {
  const options = [
    option('llama.cpp', 'q4', { backend: 'metal' }),
    option('mlx', 'mlx4', { recommended: true, reason: 'faster_here', backend: 'metal', engine_download_bytes: 98 }),
    option('test-engine', 't', { available: false, unavailable: 'engine_unusable', detail: 'gone' }),
  ]
  const views = engineViews(options)
  assertEquals(views.map((view) => [view.engine, view.available, view.recommended]), [['mlx', true, true], ['llama.cpp', true, false], ['test-engine', false, false]], 'order')
  assertEquals(views[0].reason, 'faster_here', 'reason')
  assertEquals(views[2].detail, 'gone', 'why not')
  assertEquals(initialEngine(views), 'mlx', 'recommended')
  assertEquals(initialEngine(views, 'llama.cpp'), 'llama.cpp', 'the installed variant\'s engine')
  const linux = engineViews([option('llama.cpp', 'q4'), option('mlx', 'mlx4', { available: false, unavailable: 'platform', requires: 'darwin-arm64' })])
  assertEquals([linux[1].unavailable, linux[1].requires, initialEngine(linux)], ['platform', 'darwin-arm64', 'llama.cpp'], 'no recommendation: the first usable')
})

Deno.test('variants on an engine: only those it reads, with that engine\'s fits, in the usual order', () => {
  const items = [entry('q4', 10, []), entry('q8', 20, []), entry('mlx4', 9, [], { format: 'mlx' })]
  const options = [
    option('llama.cpp', 'q4', { fit: 'gpu' }), option('llama.cpp', 'q8', { fit: 'no_fit' }),
    option('mlx', 'mlx4', { available: false, unavailable: 'platform', requires: 'darwin-arm64' }),
  ]
  const llama = variantsOnEngine(items, { driver: 'qwen', id: 'm' }, options, 'llama.cpp')
  assertEquals(llama.map(({ entry: item }) => [item.variant, item.fits.map((fit) => fit.fit)]), [['q4', ['gpu']], ['q8', ['no_fit']]], 'llama.cpp variants')
  const mlx = variantsOnEngine(items, { driver: 'qwen', id: 'm' }, options, 'mlx')
  assertEquals(mlx.map(({ entry: item, option: chosen }) => [item.variant, item.fits.length, chosen.available]), [['mlx4', 0, false]], 'unusable engine: the variant with no fit')
})

Deno.test('mock: options per Zone (Linux GPU, Mac, old Mac), prepare, and the engine a new install gets', () => {
  const gpu = new MockLocalModelsWorld('gpu')
  const linux = gpu.deployOptions({ catalog: { driver: 'qwen', id: 'qwen3.5-27b' } }).options
  const mlx = linux.find((item) => item.engine === 'mlx')!
  assertEquals([mlx.available, mlx.unavailable, mlx.requires], [false, 'platform', 'darwin-arm64'], 'MLX needs Apple silicon')
  const best = linux.find((item) => item.recommended)!
  assertEquals([best.engine, best.variant, best.reason], ['llama.cpp', 'q6_k', 'only_choice'], 'llama.cpp recommended on Linux')
  assertEquals(gpu.catalog().items.find((item) => item.variant === 'mlx-4bit' && item.catalog.id === 'qwen3.5-27b')?.options?.length, 1, 'catalog carries the options')

  const mac = new MockLocalModelsWorld('mac')
  const macOptions = mac.deployOptions({ catalog: { driver: 'qwen', id: 'qwen3.5-27b' } }).options
  const recommended = macOptions.find((item) => item.recommended)!
  assertEquals([recommended.engine, recommended.reason, recommended.engine_download_bytes > 0, recommended.backend], ['mlx', 'faster_here', true, 'metal'], 'MLX faster on a Mac')
  assertEquals(mac.hardware().nodes[0].status?.os_version, '26.3', 'macOS version reported')
  assertEquals(mac.engines().nodes[0].engines.map((engine) => engine.id), ['llama.cpp', 'mlx'], 'engine.list lists MLX on a Mac')
  mac.deployPrepare({ app_did: 'did:bns:qwen3-5-27b-q4-k-m.buckyos', engine: 'llama.cpp' })
  assertEquals(mac.preparedEngines(), { 'qwen3-5-27b-q4-k-m.buckyos.bns.did': 'llama.cpp' }, 'prepare remembers the engine')
  throws(() => mac.deployPrepare({ app_did: 'did:bns:qwen3-5-27b-q4-k-m.buckyos', engine: 'mlx' }), 'invalid_param', 'MLX cannot read GGUF')

  const old = new MockLocalModelsWorld('mac-old')
  const oldMlx = old.deployOptions({ catalog: { driver: 'qwen', id: 'qwen3.5-27b' } }).options.find((item) => item.engine === 'mlx')!
  assertEquals([oldMlx.available, oldMlx.unavailable, oldMlx.requires], [false, 'os_version', '26.2'], 'old macOS: MLX needs 26.2')
  assertEquals(old.hardware().nodes[0].status?.engines.mlx.backends[0].probe, 'unusable', 'reported as unusable')

  const tts = localTtsModels(gpu.models().models)
  assertEquals(tts.map((model) => model.exact_model), ['qwen3-tts-12hz-1.7b-base@local'], 'the installed TTS model')
})

Deno.test('a deploy under way: percent of the engine build, unknown without a size; routable once filled and served', () => {
  assertEquals(deployPercent({ build: 'linux-x86_64-cpu', size_bytes: 61_000_000, downloaded_bytes: 24_400_000 }), 40, 'rounded down')
  assertEquals(deployPercent({ build: 'b', size_bytes: 100, downloaded_bytes: 150 }), 100, 'never above 100')
  assertEquals(deployPercent({ build: 'b', size_bytes: 0, downloaded_bytes: 0 }), null, 'size not known')
  assertEquals(deployPercent(undefined), null, 'no progress')
  assertEquals([isRoutable({ exact_model: 'm@local', shadowed: false }), isRoutable({ exact_model: '', shadowed: false }), isRoutable({ exact_model: 'm@local', shadowed: true })], [true, false, false], 'routable')
})

Deno.test('the engine row keeps a package problem: engine_outdated with the version it needs', () => {
  const views = engineViews([option('llama.cpp', 'q4'), option('test-engine', 't', { available: false, unavailable: 'engine_outdated', requires: '1.1.0', detail: 'needs 1.1.0' })])
  assertEquals([views[1].unavailable, views[1].requires], ['engine_outdated', '1.1.0'], 'outdated')
})

Deno.test('mock deploy Zone: the engine downloading for one model, a failed deploy retried, builds the package lacks or is too old for', () => {
  const world = new MockLocalModelsWorld('deploy')
  const models = world.models().models
  const deploying = models.find((model) => model.deploy?.state === 'deploying')!
  assertEquals([deploying.deploy?.node_id, deploying.deploy?.progress?.build, deployPercent(deploying.deploy?.progress)], ['ood1', 'darwin-arm64-metal', 40], 'downloading the engine')
  const failed = models.find((model) => model.deploy?.state === 'failed')!
  assert(failed.deploy?.reason?.includes('HTTP 503'), 'failed with the node\'s reason')
  const engines = world.hardware().nodes[0].status!.engines
  assertEquals([engines.mlx.backends[0].probe, engines.mlx.backends[0].unavailable], ['unusable', 'not_in_package'], 'mlx-serve not in the package')
  assertEquals([engines['test-engine'].backends[0].unavailable, engines['test-engine'].backends[0].requires], ['engine_outdated', '1.1.0'], 'a build that needs a newer package')
  const options = world.deployOptions({ catalog: { driver: 'qwen', id: 'qwen3.5-27b' } }).options
  const mlx = options.find((item) => item.engine === 'mlx')!
  assertEquals([mlx.available, mlx.unavailable], [false, 'not_in_package'], 'MLX greyed for the package')
  assertEquals([options.find((item) => item.recommended)?.engine, options.find((item) => item.recommended)?.reason], ['llama.cpp', 'only_choice'], 'llama.cpp recommended')
  const test = world.deployOptions({ catalog: { driver: 'qwen', id: 'qwen3.5-4b' } }).options.find((item) => item.engine === 'test-engine')!
  assertEquals([test.available, test.unavailable, test.requires], [false, 'engine_outdated', '1.1.0'], 'an engine whose only build is outdated')
  world.selectEngine({ node_id: 'ood1', engine: failed.settings.engine, detect: true })
  assertEquals(world.models().models.find((model) => model.app_id === failed.app_id)?.deploy?.state, 'deploying', 'retry deploys again')
})
