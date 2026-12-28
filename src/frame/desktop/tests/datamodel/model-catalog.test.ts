import { defaultModelFilters, filterModelCatalog, localContextPreview, modelCard, type ModelCatalog } from '../../src/app/ai-center/datamodel/model-catalog.ts'
import { contextMemoryMb, type LocalPresence } from '../../src/app/ai-center/datamodel/local-models.ts'
import qwenApp from '../../../local_models/model_apps/apps/qwen3-5-4b-q4-k-m.model_app.json' with { type: 'json' }
import qwenCatalog from '../../../aicc/driver_metadata/models/qwen.model.json' with { type: 'json' }
import tree from '../../../aicc/driver_metadata/logical-tree/default.logical-tree.json' with { type: 'json' }

function assert(value: unknown, message: string): asserts value {
  if (!value) throw new Error(message)
}

const catalog: ModelCatalog = {
  revision: 1,
  vendors: [{
    id: 'future-vendor', revision: 1,
    models: [
      { id: 'cloud', metadata: { api_types: ['image.txt2img'] }, providers: [{ id: 'remote', local: false, exact_models: ['aliased@remote'] }] },
      { id: 'local', metadata: { local_deployable: true }, providers: [{ id: 'engine', local: true, exact_models: ['aliased@engine', 'aliased:high@engine'] }] },
      { id: 'unconnected', metadata: { local_deployable: true }, providers: [] },
    ],
    specs: [{ id: 'empty-spec', path: 'llm.empty-spec', direct_only: true, members: [] }],
  }],
}

// `local-models`: the catalog of model Apps says what can be deployed, `model.list` what is installed.
const presence: LocalPresence = {
  deployable: new Set(['future-vendor/local', 'future-vendor/unconnected']),
  installed: new Set(['future-vendor/local']),
}

Deno.test('availability comes from providers, local and deployable from local-models, not from AICC metadata', () => {
  const models = catalog.vendors[0].models.map((model) => modelCard(model, 'future-vendor', presence))
  assert(models[0].available && !models[0].local && !models[0].deployable, 'remote presence must not imply local support')
  assert(models[1].available && models[1].local && models[1].deployable, 'an installed model App lights both indicators')
  assert(!models[2].available && !models[2].local && models[2].deployable, 'deployable is independent of availability')
  const unread = catalog.vendors[0].models.map((model) => modelCard(model, 'future-vendor'))
  assert(unread.every((model) => !model.local && !model.deployable), 'without local-models nothing is local or deployable, whatever the metadata says')
})

Deno.test('the shipped Qwen3.5 4B variant and default usecases agree on memory and per-slot limits', () => {
  const { catalog, defaults, mem_mb } = qwenApp.package_meta.model
  const model = qwenCatalog.models.find((item) => item.id === catalog.id)
  assert(catalog.driver === qwenCatalog.model_driver_id && model?.capabilities?.vision, 'the package matches a vision model')
  const card = modelCard({ id: model.id, metadata: model, providers: [] }, catalog.driver)
  const requirements = Object.fromEntries(tree.tasks.filter((task) => task.usecase).map((task) => [task.path, task.min_line ?? {}]))
  for (const [settings, expected, memory, fit, target] of [
    [defaults, 16384, 4825, 'short', 32768],
    [{ ctx_size: 32768, parallel: 1 }, 32768, 5349, 'fits', null],
    [{ ctx_size: 32768, parallel: 2 }, 16384, 5349, 'short', 65536],
    [{ ctx_size: 65536, parallel: 2 }, 32768, 6398, 'fits', null],
  ] as const) {
    const { window, vision, visionTarget, uses } = localContextPreview(card, settings, ['web_search'], requirements)
    assert(window === expected && vision?.fit === fit, 'use the per-slot window')
    assert(vision.required === 32768 && vision.gap === 32768 - window, 'the gap is per slot')
    assert(visionTarget === target, 'the suggested total preserves concurrency')
    assert(uses.some((use) => use.path === 'llm.summarize' && use.fit === 'fits'), 'summarizing fits even at 16K')
    assert(contextMemoryMb(mem_mb, settings.ctx_size) === memory, 'memory follows total context')
  }
})

Deno.test('vision suggestions respect the active tree, catalog ceiling, engine features and API type', () => {
  const config = { ctx_size: 32768, parallel: 2 }
  const requirements = { 'llm.vision': { vision: true, min_context_tokens: 24576 } }
  const card = modelCard({ id: 'm', metadata: { api_types: ['llm'], capabilities: { vision: true, max_context_tokens: 32768 } }, providers: [] }, 'vendor')
  const preview = localContextPreview(card, config, [], requirements)
  assert(preview.vision?.gap === 8192 && preview.visionTarget === 49152, 'use the custom minimum')
  const blocked = localContextPreview(card, config, ['vision'], requirements)
  assert(blocked.vision?.fit === 'unsupported' && blocked.visionTarget === null, 'no vision projection')
  const capped = localContextPreview(card, { ctx_size: 131072, parallel: 1 }, [], { 'llm.vision': { vision: true, min_context_tokens: 65536 } })
  assert(capped.window === 32768 && capped.vision?.fit === 'short' && capped.visionTarget === null, 'the catalog prevents a larger window')
  assert(!localContextPreview(card, config, [], {}).vision, 'missing requirements')
  assert(!localContextPreview(card, config, undefined, requirements).vision, 'missing engine capabilities')
  const caption = { ...card, metadata: { ...card.metadata, api_types: ['vision.caption'] } }
  assert(!localContextPreview(caption, config, [], requirements).vision, 'a caption API alone cannot serve llm.vision')
})

Deno.test('filters intersect, search is case insensitive and empty specs survive without status filters', () => {
  const query = (filters: Partial<typeof defaultModelFilters>) => filterModelCatalog(catalog, { ...defaultModelFilters, ...filters }, presence)
  assert(query({ query: '  FUTURE-VENDOR  ' })[0].models.length === 3, 'unknown vendors stay searchable')
  assert(query({ query: 'image' })[0].models[0].id === 'cloud', 'capability search')
  assert(query({ available: true })[0].models.length === 2, 'available inventory')
  assert(query({ deployable: true })[0].models.length === 2, 'catalog of model Apps')
  assert(query({ local: true })[0].models.length === 1, 'installed model Apps')
  assert(query({ available: true, deployable: true, local: true })[0].models[0].id === 'local', 'combined filters')
  assert(query({ query: 'empty-spec' })[0].specs.length === 1, 'empty specification search')
  assert(query({ available: true })[0].specs.length === 0, 'status filters hide empty specifications')
  assert(query({ query: 'missing' }).length === 0, 'unmatched search')
})

Deno.test('decision catalog is discoverable with zero inventory and filters by API independently of LLM', () => {
  const decisionCatalog: ModelCatalog = { revision: 2, vendors: [{ id: 'typesafe', revision: 1, specs: [], models: [{ id: 'jev-1.13.0', metadata: { api_types: ['decision'], capabilities: { 'decision.probabilities': true } }, providers: [] }] }] }
  const filters = { ...defaultModelFilters, query: 'decision' }
  const empty = filterModelCatalog(decisionCatalog, filters)
  assert(empty.length === 1 && empty[0].models[0].metadata.api_types?.[0] === 'decision', 'decision remains visible and keeps its type')
  assert(filterModelCatalog(decisionCatalog, { ...filters, available: true }).length === 0, 'catalog metadata does not create inventory')
  decisionCatalog.vendors[0].models[0].providers.push({ id: 'typesafe-main', local: false, exact_models: ['jev-1.13.0@typesafe-main'] })
  assert(filterModelCatalog(decisionCatalog, { ...filters, available: true })[0].models[0].available, 'real inventory activates decision')
  assert(filterModelCatalog(decisionCatalog, { ...filters, query: 'llm' }).length === 0, 'decision does not match the LLM filter')
})

Deno.test('additional specifications remain searchable and retain their model members', () => {
  const multiSpecCatalog: ModelCatalog = {
    revision: 6,
    vendors: [{
      id: 'openai', revision: 6,
      models: [{
        id: 'gpt-6-sol', providers: [],
        metadata: { api_types: ['llm'], llm: {
          spec: 'gpt-pro', effort: 'high', default_effort: 'medium',
          supported_efforts: ['none', 'low', 'medium', 'high', 'xhigh', 'max'], stability: 'stable',
          additional_specs: [{ spec: 'gpt-codex', effort: 'xhigh', weight: 60 }],
        } },
      }],
      specs: [{ id: 'gpt-codex', path: 'llm.gpt-codex', direct_only: false,
        members: [{ model_id: 'gpt-6-sol', target: 'llm.gpt-6-sol:xhigh', weight: 60, active: false }],
      }],
    }],
  }
  const filtered = filterModelCatalog(multiSpecCatalog, { ...defaultModelFilters, query: 'GPT-CODEX' })
  assert(filtered[0].models.length === 1 && filtered[0].models[0].id === 'gpt-6-sol', 'additional spec matches model')
  assert(filtered[0].specs[0].members.length === 1, 'matching model stays in the spec')
  assert(filtered[0].specs[0].members[0].target === 'llm.gpt-6-sol:xhigh', 'spec preserves its effort')
})
