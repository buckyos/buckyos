// The usecase table, its layers, routing groups and App bindings (`routing.usecases`, `routing.usecase.set`,
// `routing.groups.*`, `routing.bindings.*`); the wire shapes are `buckyos-api/src/aicc_routing.rs`.
import type { ModelMetadata, SchedulerProfile } from '../mock/types'
import { splitExactModel } from './policy'

export type OnUnavailable = 'none' | 'same_model' | 'not_pricier' | 'next_model'
export const ON_UNAVAILABLE: OnUnavailable[] = ['none', 'same_model', 'not_pricier', 'next_model']

export type UsecaseCoverage = 'covered' | 'fallback_llm' | 'uncovered'
export type UsecaseModelState = 'available' | 'missing' | 'not_permitted' | 'unsuitable'
export type UsecaseField = 'model' | 'on_unavailable' | 'profile'

/** The scheduler profiles a usecase's default route can use (`AiccSchedulerProfile`). */
export const SCHEDULER_PROFILES: SchedulerProfile[] = ['latency_first', 'quality_first', 'balanced', 'local_first', 'strict_local']

/** The fallback LLM: off by default; an administrator turns it on so LLM usecases without a model still work. */
export const FALLBACK_LLM = 'llm.fallback'

/** The usecases of the preinstalled default logical tree, in its order. Which of them are essential comes with each
 * row (`essential`), because the tree is updated by subscription. */
export const USECASES = [
  'decision',
  'llm.chat', 'llm.plan', 'llm.code', 'llm.write', 'llm.find', 'llm.research', 'llm.explore',
  'llm.translate', 'llm.summarize', 'llm.swift', 'llm.vision', 'llm.media', 'llm.compose',
  'embedding.text', 'embedding.multimodal', 'rerank',
  'image.txt2img', 'image.img2img', 'image.inpaint', 'image.upscale', 'image.bg_remove',
  'vision.ocr', 'vision.caption', 'vision.detect', 'vision.segment',
  'audio.tts', 'audio.asr', 'audio.caption', 'audio.music', 'audio.enhance',
  'video.generate', 'video.edit', 'video.extend', 'video.upscale',
  'agent_runtime.computer_use',
] as const

/** The LLM usecases the fallback LLM serves when they have no model. */
export const LLM_USECASES = [
  'llm.chat', 'llm.plan', 'llm.code', 'llm.write', 'llm.find', 'llm.research', 'llm.explore',
  'llm.translate', 'llm.summarize', 'llm.swift', 'llm.vision', 'llm.media',
]

export interface LockedValue<T> { value: T; locked?: boolean }

export interface UsecaseRoute {
  model?: LockedValue<string>
  on_unavailable?: LockedValue<OnUnavailable>
  /** Only `llm.fallback`, only the administrator layer. */
  enabled?: boolean
}

export type UsecaseRoutes = Record<string, UsecaseRoute>

export interface UsecaseLayerValue {
  /** `zone`, `user`, `group:<id>`. */
  layer: string
  model?: string
  model_locked?: boolean
  model_state?: UsecaseModelState
  on_unavailable?: OnUnavailable
  on_unavailable_locked?: boolean
  enabled?: boolean
}

export interface UsecaseRow {
  usecase: string
  api_type: string
  model?: string
  /** `default`, `zone`, `user`, `group:<id>` or `fallback_llm`. */
  model_source?: string
  on_unavailable: OnUnavailable
  on_unavailable_source: string
  model_locked?: boolean
  on_unavailable_locked?: boolean
  /** The scheduler profile of the usecase's default route, used only when no layer chose a model. */
  profile: SchedulerProfile
  /** `default` (the logical tree) or `zone` (the administrator). */
  profile_source: string
  /** Requests cannot pick another profile. */
  profile_locked?: boolean
  layers?: UsecaseLayerValue[]
  /** What the policy would use if the Provider of `model` were unavailable. */
  fallback_to?: string
  /** Why `fallback_to` is empty under a policy other than `none`. */
  fallback_note?: string
  coverage: UsecaseCoverage
  /** `no_model_for_api_type` or `requirements_unmet` when uncovered; `usecase_removed` on a `removed` row. */
  coverage_reason?: string
  /** The routing error, for administrators. */
  detail?: string
  /** The `llm.fallback` row: whether the fallback LLM is on. */
  enabled?: boolean
  /** A logical tree update removed this usecase: the settings in `layers` are kept but not used, and can only be cleared. */
  removed?: boolean
  /** The logical tree marks this usecase essential: AI Center warns only while an essential usecase has no model. */
  essential?: boolean
}

/** `self`, `zone` (administrators), `group:<id>`, `app:<app_id>`. */
export type UsecaseView = string

export interface RoutingUsecasesResponse {
  view: UsecaseView
  /** What `routing.usecase.set` of this view's layer passes. */
  revision: number
  settings_revision: number
  fallback_llm_enabled: boolean
  can_edit: boolean
  rows: UsecaseRow[]
  /** Where the default layer (the logical tree) of these rows came from. */
  default_tree?: DefaultTreeSource
}

/** The origin of the effective default usecase tree in the configuration subscription. */
export interface DefaultTreeSource {
  kind: 'preinstalled' | 'publisher' | 'local'
  /** The publisher DID, for `publisher`. */
  publisher?: string
  /** `local` or `system_config`, for `local`. */
  layer?: string
  /** Release time (`iat`, seconds); 0 for a local override. */
  iat: number
}

export interface UsecaseSetRequest {
  /** `zone`, `user` or `group:<id>`. */
  target: string
  usecase: string
  model?: string | LockedValue<string>
  on_unavailable?: OnUnavailable | LockedValue<OnUnavailable>
  enabled?: boolean
  /** Only the `zone` target. */
  profile?: SchedulerProfile | LockedValue<SchedulerProfile>
  clear?: UsecaseField[]
  revision: number
}

export interface RoutingGroup {
  group_id: string
  name: string
  usecases?: UsecaseRoutes
  version: number
  updated_at_ms: number
  app_ids?: string[]
}

export interface RoutingBinding { app_id: string; group_id: string }
export type RoutingBindingTarget = { app_id: string } | { user_id: string }
export interface RoutingUserBinding { user_id: string; group_id: string; group_name: string }
export interface RoutingBindings { bindings: RoutingBinding[]; user_bindings: RoutingUserBinding[] }

/** One usecase before and after a Provider is added (`provider.validate`). */
export interface UsecaseCoverageChange {
  usecase: string
  before?: string
  before_coverage: UsecaseCoverage
  after?: string
  after_coverage: UsecaseCoverage
  /** An essential usecase (see `UsecaseRow.essential`). */
  essential?: boolean
}

/** Hard requirements of a usecase (`min_line` and `only_models` of its logical definition) that the model picker checks. */
export interface UsecaseRequirement {
  streaming?: boolean
  tool_call?: boolean
  json_schema?: boolean
  web_search?: boolean
  vision?: boolean
  min_context_tokens?: number
  /** No other model can serve it, whatever it is capable of. */
  only_models?: { model_driver_id: string; origin_model_id: string }[]
}

/** An App or Agent a routing group can be bound to (an Agent's app id is its agent id). */
export interface RoutingApp { app_id: string; label: string; agent: boolean }

/** The layer a view writes: `zone`, `user`, `group:<id>`; an App view is read-only. */
export function targetOfView(view: UsecaseView): string | null {
  if (view === 'zone') return 'zone'
  if (view === 'self') return 'user'
  if (view.startsWith('group:')) return view
  return null
}

/** The value the view's own layer holds for a row, if any. */
export function ownLayer(row: UsecaseRow, view: UsecaseView): UsecaseLayerValue | undefined {
  const target = targetOfView(view)
  return target ? row.layers?.find((layer) => layer.layer === target) : undefined
}

/** A layer model that is set but skipped (missing, hidden or unsuitable), so the row follows a lower layer. */
export function skippedLayers(row: UsecaseRow): UsecaseLayerValue[] {
  return (row.layers ?? []).filter((layer) => layer.model && layer.model_state && layer.model_state !== 'available')
}

/** An essential usecase without a model of its own (uncovered, or only served by the fallback LLM): the one case
 * AI Center warns about. A usecase that is not essential may stay without a model. */
export function essentialUncovered(row: UsecaseRow): boolean {
  return row.essential === true && !row.removed && row.usecase !== FALLBACK_LLM && row.coverage !== 'covered'
}

/** A row needs the viewer's attention: an essential usecase without its own model, a layer's choice is skipped, or
 * the usecase was removed and its settings can be cleared. */
export function needsAttention(row: UsecaseRow): boolean {
  if (row.usecase === FALLBACK_LLM) return false
  return row.removed === true || essentialUncovered(row) || skippedLayers(row).length > 0
}

export interface UsecaseHealth {
  /** Essential usecases without a model of their own: what AI Center warns about. */
  essentialUncovered: number
  /** Of those, the ones the fallback LLM serves. */
  servedByFallback: number
  /** Other usecases without a model: counted, never warned about. */
  optionalUncovered: number
  /** `error` while an essential usecase has no model at all, `warning` while the fallback LLM serves them all. */
  alarm: 'error' | 'warning' | 'none'
}

/** The usecase line of the AI Center home page; removed usecases and the fallback LLM row are left out. */
export function usecaseHealth(rows: UsecaseRow[]): UsecaseHealth {
  const live = rows.filter((row) => row.usecase !== FALLBACK_LLM && !row.removed)
  const missing = live.filter(essentialUncovered)
  const servedByFallback = missing.filter((row) => row.coverage === 'fallback_llm').length
  return {
    essentialUncovered: missing.length,
    servedByFallback,
    optionalUncovered: live.filter((row) => !row.essential && row.coverage !== 'covered').length,
    alarm: missing.length > servedByFallback ? 'error' : missing.length > 0 ? 'warning' : 'none',
  }
}

export interface CoverageSummary {
  newlyCovered: UsecaseCoverageChange[]
  changed: UsecaseCoverageChange[]
  /** Essential usecases still without a model of their own. */
  stillUncovered: UsecaseCoverageChange[]
  /** Other usecases without a model: shown, not warned about. */
  optionalUncovered: UsecaseCoverageChange[]
  unchanged: number
}

/** What adding a Provider does to each usecase: newly covered, a different default model, still without one. */
export function summarizeCoverage(changes: UsecaseCoverageChange[]): CoverageSummary {
  const summary: CoverageSummary = { newlyCovered: [], changed: [], stillUncovered: [], optionalUncovered: [], unchanged: 0 }
  for (const change of changes) {
    if (change.after_coverage !== 'covered') (change.essential ? summary.stillUncovered : summary.optionalUncovered).push(change)
    else if (change.before_coverage !== 'covered') summary.newlyCovered.push(change)
    else if (change.before && change.after && change.before !== change.after) summary.changed.push(change)
    else summary.unchanged += 1
  }
  return summary
}

export interface UsecaseImpact {
  usecase: string
  before?: string
  after?: string
  coverage: UsecaseCoverage
  essential?: boolean
}

/** Usecases whose model or coverage differs between two tables (a Provider deleted or disabled). */
export function usecaseImpact(current: UsecaseRow[], without: UsecaseRow[]): UsecaseImpact[] {
  const next = new Map(without.map((row) => [row.usecase, row]))
  return current.flatMap((row) => {
    const after = next.get(row.usecase)
    if (!after || row.usecase === FALLBACK_LLM) return []
    if (after.model === row.model && after.coverage === row.coverage) return []
    return [{ usecase: row.usecase, before: row.model, after: after.model, coverage: after.coverage, ...(after.essential ? { essential: true } : {}) }]
  })
}

type UsecaseModel = Pick<ModelMetadata, 'model_driver' | 'provider_model_id' | 'provider_actual_model_id' | 'capabilities'> & { api_types: readonly string[] }

/** Whether a model can serve a usecase: its API type and the usecase's hard requirements. */
export function modelFits(model: UsecaseModel, apiType: string, requirement: UsecaseRequirement = {}): boolean {
  if (!model.api_types.includes(apiType)) return false
  const capabilities = model.capabilities
  if (requirement.streaming && !capabilities.streaming) return false
  if (requirement.tool_call && !capabilities.tool_call) return false
  if (requirement.json_schema && !capabilities.json_schema) return false
  if (requirement.web_search && !capabilities.web_search) return false
  if (requirement.vision && !capabilities.vision) return false
  if (requirement.min_context_tokens && (capabilities.max_context_tokens ?? 0) < requirement.min_context_tokens) return false
  if (requirement.only_models && !requirement.only_models.some((only) => only.model_driver_id === model.model_driver
    && only.origin_model_id === (model.provider_actual_model_id ?? model.provider_model_id))) return false
  return true
}

/** Whether the model picker offers `exactModel` for a usecase (the fallback LLM has no requirements there). */
export function modelServesUsecase(models: readonly ModelMetadata[], exactModel: string, row: Pick<UsecaseRow, 'usecase' | 'api_type'>, requirements: Record<string, UsecaseRequirement>): boolean {
  const requirement = row.usecase === FALLBACK_LLM ? undefined : requirements[row.usecase]
  return models.some((model) => model.exact_model === exactModel && modelFits(model, row.api_type, requirement))
}

const reasoningLevels = ['native', 'none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'thinking'] as const
export type ReasoningLevel = typeof reasoningLevels[number]

export interface UsecaseModelChoice {
  name: string
  provider: string
  driver: string
  variants: { model: ModelMetadata; level?: ReasoningLevel }[]
}

export function usecaseModelParts(exactModel: string) {
  const { model, provider, variant } = splitExactModel(exactModel)
  const level = variant
    ? reasoningLevels.find((value) => value !== 'native' && variant === `reasoning-${value}`)
    : 'native'
  return { name: variant && !level ? `${model}:${variant}` : model, provider, level }
}

export function modelChoices(models: ModelMetadata[], apiType: string, requirement?: UsecaseRequirement): UsecaseModelChoice[] {
  const choices = new Map<string, UsecaseModelChoice>()
  const seen = new Set<string>()
  for (const model of models) {
    if (seen.has(model.exact_model) || !modelFits(model, apiType, requirement)) continue
    seen.add(model.exact_model)
    const { name, provider, level } = usecaseModelParts(model.exact_model)
    const key = JSON.stringify([model.model_driver, name, provider])
    let choice = choices.get(key)
    if (!choice) {
      choice = { name, provider, driver: model.model_driver, variants: [] }
      choices.set(key, choice)
    }
    choice.variants.push({ model, level })
  }
  for (const choice of choices.values()) {
    choice.variants.sort((a, b) => reasoningLevels.indexOf(a.level ?? 'native') - reasoningLevels.indexOf(b.level ?? 'native'))
  }
  return [...choices.values()].sort((a, b) => a.driver.localeCompare(b.driver)
    || a.name.localeCompare(b.name, undefined, { numeric: true }) || a.provider.localeCompare(b.provider))
}

/** `min_line` and `only_models` of a logical definition as the picker checks them. */
export function toUsecaseRequirement(value: unknown, onlyModels?: unknown): UsecaseRequirement {
  const raw = (value && typeof value === 'object' ? value : {}) as Record<string, unknown>
  const flag = (key: string) => (raw[key] === true ? { [key]: true } : {})
  return {
    ...flag('streaming'),
    ...flag('tool_call'),
    ...flag('json_schema'),
    ...flag('web_search'),
    ...flag('vision'),
    ...(typeof raw.min_context_tokens === 'number' ? { min_context_tokens: raw.min_context_tokens } : {}),
    ...(Array.isArray(onlyModels) ? { only_models: onlyModels as UsecaseRequirement['only_models'] } : {}),
  }
}
