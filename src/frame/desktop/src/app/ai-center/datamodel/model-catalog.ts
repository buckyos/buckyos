import { z } from 'zod'
import { catalogKey, slotWindow, type LocalPresence, type ModelRunDefaults } from './local-models'
import { modelFits, USECASES, type UsecaseRequirement } from './usecases'

export interface CatalogModel {
  id: string
  metadata: {
    api_types?: string[]
    parameter_scale?: string
    local_deployable?: boolean
    capabilities?: Record<string, unknown>
    llm?: {
      spec: string
      effort: string
      additional_specs?: { spec: string; effort: string; weight: number }[]
      default_effort: string
      supported_efforts: string[]
      stability: string
    }
    [key: string]: unknown
  }
  providers: { id: string; local: boolean; exact_models: string[] }[]
}

export interface CatalogSpec {
  id: string
  path: string
  direct_only: boolean
  members: { model_id: string; target: string; weight: number; active: boolean }[]
}

export interface ModelCatalog {
  revision: number
  usecaseRequirements?: Record<string, UsecaseRequirement>
  vendors: { id: string; revision: number; models: CatalogModel[]; specs: CatalogSpec[] }[]
}

export interface ModelCardView extends CatalogModel {
  vendorId: string
  usecaseRequirements?: ModelCatalog['usecaseRequirements']
  available: boolean
  local: boolean
  deployable: boolean
}

export interface LocalUsecaseFit {
  path: string
  required: number
  gap: number
  fit: 'short' | 'fits' | 'unsupported'
}

export function localContextPreview(
  card: ModelCardView | undefined,
  config: ModelRunDefaults,
  unsupported: readonly string[] | undefined,
  requirements = card?.usecaseRequirements ?? {},
) {
  const caps = card?.metadata.capabilities
  const ceiling = typeof caps?.max_context_tokens === 'number' && caps.max_context_tokens > 0 ? caps.max_context_tokens : undefined
  const window = slotWindow(config, ceiling)
  const has = (feature: string) => caps?.[feature] === true && !unsupported?.includes(feature)
  const model = {
    model_driver: card?.vendorId ?? '',
    provider_model_id: card?.id ?? '',
    api_types: card?.metadata.api_types ?? [],
    capabilities: {
      streaming: has('streaming'), tool_call: has('tool_call'), json_schema: has('json_schema'),
      web_search: has('web_search'), vision: has('vision'), max_context_tokens: window,
    },
  }
  const uses = USECASES.flatMap<LocalUsecaseFit>((path) => {
    const requirement = requirements[path]
    if (!path.startsWith('llm.') || !requirement || !caps || !unsupported || !model.api_types.includes('llm')) return []
    const required = requirement.min_context_tokens ?? 0
    const fit = modelFits(model, 'llm', requirement) ? 'fits'
      : modelFits(model, 'llm', { ...requirement, min_context_tokens: undefined }) ? 'short' : 'unsupported'
    return [{ path, required, fit, gap: Math.max(0, required - window) }]
  })
  const vision = uses.find((use) => use.path === 'llm.vision')
  const target = vision?.fit === 'short' && (!ceiling || ceiling >= vision.required) ? vision.required * config.parallel : 0
  return { window, uses, vision, imageInput: model.capabilities.vision, visionTarget: target > 0 && target <= 0xffffffff ? target : null }
}

export const modelFiltersSchema = z.object({
  query: z.string(),
  available: z.boolean(),
  deployable: z.boolean(),
  local: z.boolean(),
})

export type ModelFilters = z.infer<typeof modelFiltersSchema>
export const defaultModelFilters: ModelFilters = { query: '', available: false, deployable: false, local: false }

export const vendorNames: Record<string, string> = {
  openai: 'OpenAI', claude: 'Anthropic', anthropic: 'Anthropic', gemini: 'Google Gemini',
  qwen: 'Qwen', deepseek: 'DeepSeek', glm: 'Z.ai GLM', kimi: 'Moonshot Kimi',
  typesafe: 'TypeSafe', minimax: 'MiniMax', doubao: 'Doubao', cohere: 'Cohere', fal: 'fal',
}

/** `local` and `deployable` come from `local-models` (`model.list`, `catalog.list`), not from AICC metadata. */
/** A voice-cloning TTS model (`audio.tts.voice_clone`): personal voices are made on it, from recordings up to 30 seconds. */
export function isVoiceCloneModel(model: Pick<CatalogModel, 'metadata'>): boolean {
  const mounts = model.metadata.logical_mounts
  return (model.metadata.api_types ?? []).includes('audio.tts') && Array.isArray(mounts) && mounts.includes('audio.tts.voice_clone')
}

export function modelCard(model: CatalogModel, vendorId: string, presence?: LocalPresence, usecaseRequirements?: ModelCatalog['usecaseRequirements']): ModelCardView {
  const key = catalogKey({ driver: vendorId, id: model.id })
  return {
    ...model,
    vendorId,
    usecaseRequirements,
    available: model.providers.length > 0,
    local: presence?.installed.has(key) ?? false,
    deployable: presence?.deployable.has(key) ?? false,
  }
}

export function filterModelCatalog(catalog: ModelCatalog, filters: ModelFilters, presence?: LocalPresence) {
  const query = filters.query.trim().toLocaleLowerCase()
  const hasStatusFilter = filters.available || filters.deployable || filters.local
  return catalog.vendors.map((vendor) => {
    const vendorMatches = `${vendor.id} ${vendorNames[vendor.id] ?? ''}`.toLocaleLowerCase().includes(query)
    const models = vendor.models.map((model) => modelCard(model, vendor.id, presence, catalog.usecaseRequirements)).filter((model) => {
      const matches = vendorMatches || [model.id, model.metadata.llm?.spec,
        ...(model.metadata.llm?.additional_specs ?? []).map((binding) => binding.spec),
        ...(model.metadata.api_types ?? [])]
        .some((value) => value?.toLocaleLowerCase().includes(query))
      return matches && (!filters.available || model.available) && (!filters.local || model.local)
        && (!filters.deployable || model.deployable)
    }).sort((a, b) => a.id.localeCompare(b.id, undefined, { numeric: true }))
    const visible = new Set(models.map((model) => model.id))
    const specs = vendor.specs.map((spec) => ({
      ...spec, members: spec.members.filter((member) => visible.has(member.model_id)),
    })).filter((spec) => spec.members.length > 0 || (!hasStatusFilter && (vendorMatches || spec.id.toLocaleLowerCase().includes(query))))
    return { ...vendor, models, specs }
  }).filter((vendor) => vendor.models.length || vendor.specs.length)
}
