import { z } from 'zod'
import { catalogKey, type LocalPresence } from './local-models'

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
  vendors: { id: string; revision: number; models: CatalogModel[]; specs: CatalogSpec[] }[]
}

export interface ModelCardView extends CatalogModel {
  vendorId: string
  available: boolean
  local: boolean
  deployable: boolean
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

export function modelCard(model: CatalogModel, vendorId: string, presence?: LocalPresence): ModelCardView {
  const key = catalogKey({ driver: vendorId, id: model.id })
  return {
    ...model,
    vendorId,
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
    const models = vendor.models.map((model) => modelCard(model, vendor.id, presence)).filter((model) => {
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
