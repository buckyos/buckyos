import { createCustomRulesDraft, parseProviderRulesFile, ruleObject } from '../../../api/custom_provider_rules'
import { parseProviderAdvancedRules, toProviderInstanceRules } from '../../../api/provider_model_selection'
import type {
  AIStatus,
  ApiNamespace,
  LocalModel,
  ModelMetadata,
  ProviderProbeClient,
  ProviderProbeResult,
  ProviderProbeStatus,
  ProviderView,
  RouteTrace,
  GlobalRoutingView,
  StoreSnapshot,
  UsageEvent,
  UsageSummary,
  UsageTrendPoint,
  ValidationResult,
  WizardDraft,
} from './types'
import { MOCK_SN_HOST, getEmptySeed, getPopulatedSeed, mockSnUpstream, model } from './seed'
import { MOCK_USECASE_REQUIREMENTS } from './usecases'

/** The managed instance of a Zone activated before `sn-aicc-provider`: AICC does not delete it. */
function isLegacySnProvider(provider: ProviderView): boolean {
  return provider.config.provider_profile_id === 'sn'
    && provider.config.auth_mode === 'dynamic_login'
}

function urlHost(url: string): string {
  try { return new URL(url).host } catch { return '' }
}

export function getScenarioFromURL(): 'empty' | 'populated' {
  const params = new URLSearchParams(globalThis.location?.search ?? '')
  return (params.get('aiccScenario') ?? params.get('scenario')) === 'populated' ? 'populated' : 'empty'
}

function namespaceFromApiType(apiType: string): ApiNamespace {
  if (apiType === 'decision') return 'decision'
  if (apiType === 'rerank') return 'rerank'
  const namespace = apiType.split('.')[0]
  if (
    namespace === 'llm' ||
    namespace === 'embedding' ||
    namespace === 'image' ||
    namespace === 'vision' ||
    namespace === 'audio' ||
    namespace === 'video' ||
    namespace === 'agent'
  ) {
    return namespace
  }
  return 'llm'
}

function usageFinanceAmount(event: UsageEvent): number {
  return event.finance_snapshot?.amount ?? 0
}

const discoveredModelsByType: Record<string, string[]> = {
  sn: ['sn-router-balanced@sn-router', 'sn-router-image@sn-router'],
  openai: ['gpt-5.1@openai-main', 'gpt-5.1-mini@openai-main', 'text-embedding-3-large@openai-main'],
  claude: ['claude-opus-4.7@anthropic-work', 'claude-sonnet-4.5@anthropic-work'],
  gemini: ['gemini-2.5-pro@google-main', 'gemini-2.5-flash@google-main'],
  openrouter: ['openrouter-auto@openrouter-main', 'deepseek-r1@openrouter-main'],
  minimax: ['MiniMax-M2.1@minimax-main'],
  kimi: ['kimi-k2@kimi-main'],
  glm: ['glm-5@glm-main'],
  deepseek: ['deepseek-chat@deepseek-main'],
  doubao: ['doubao-seed-2.0@doubao-main'],
  'doubao-speech': ['doubao-seed-tts-2.0@doubao-speech-main', 'doubao-seed-icl-2.0@doubao-speech-main'],
  qwen: ['qwen3-max@qwen-main'],
  fal: ['fal-ai/flux@fal-main'],
  custom: ['custom-chat-model@custom-provider', 'custom-embedding@custom-provider'],
  'zone-aicc': ['openai-main/gpt-5.1@zone-aicc', 'anthropic-work/claude-sonnet-4.5@zone-aicc'],
}

/** `provider.validate` of a BuckyOS AICC: hosts starting `old.` have no Provider view, `closed.` open nothing to us;
 * a token must have the `bkai_` form; the SN serves this Zone only when it says `ready`. */
function zoneAiccValidation(draft: WizardDraft): ValidationResult {
  const host = urlHost(draft.base_url)
  const fail = (kind: NonNullable<ValidationResult['error_details']>[number]['kind'], message: string, authValid = true): ValidationResult => ({
    base_url_reachable: kind !== 'base_url', auth_valid: authValid, models_discovered: [], balance_available: false, errors: [message], error_details: [{ kind, message }],
  })
  if (!host) return fail('base_url', 'the endpoint is not a URL', false)
  if (draft.auth_mode === 'api_key' && !/^bkai_[0-9a-f]{16}_[0-9a-f]{64}$/.test(draft.api_key.trim())) return fail('authentication', 'the upstream AICC refused the API Token', false)
  if (host.startsWith('old.')) return fail('protocol', 'the upstream AICC has no Provider view (models.list view=provider)')
  if (host.startsWith('closed.')) return fail('models', 'the upstream AICC lists no model for this caller')
  const sn = host === MOCK_SN_HOST ? mockSnUpstream() : undefined
  if (sn && sn.state !== 'ready') return fail('models', `the SN has no AICC ready for this Zone (${sn.state})${sn.message ? `: ${sn.message}` : ''}`)
  return { base_url_reachable: true, auth_valid: true, models_discovered: discoveredModelsByType['zone-aicc'], balance_available: false, resolved_protocol_adapter_id: 'aicc-krpc', errors: [], error_details: [] }
}

function draftModelNames(draft: WizardDraft): string[] {
  if (draft.provider_profile_id === 'custom' && draft.manual_models?.length) return draft.manual_models
  return discoveredModelsByType[draft.provider_profile_id ?? 'custom'] ?? []
}

/** The probe paths of the clients a custom instance may list, in default-client preference order. */
const MOCK_PROBED_CLIENTS: Array<[string, string, string, string]> = [
  ['legacy-openai-chat-completions', 'openai', 'POST', '{base}/chat/completions'],
  ['openai-chat-completions', 'openai', 'POST', '{base}/chat/completions'],
  ['openai-responses', 'openai', 'POST', '{base}/responses'],
  ['legacy-claude-messages', 'claude', 'POST', '{origin}/v1/messages'],
  ['claude-messages', 'claude', 'POST', '{origin}/v1/messages'],
  ['gemini-generate-content', 'gemini', 'GET', '{origin}/v1beta/models'],
  ['openai-audio', 'openai', 'POST', '{base}/audio/speech'],
  ['openai-embeddings', 'openai', 'POST', '{base}/embeddings'],
  ['openai-images', 'openai', 'POST', '{base}/images/generations'],
  ['openai-videos', 'openai', 'POST', '{base}/videos'],
]

const MOCK_DERIVED_FROM: Record<string, string> = {
  'legacy-openai-chat-completions': 'openai-chat-completions',
  'legacy-claude-messages': 'claude-messages',
}

/**
 * A deterministic stand-in for `provider.probe`, chosen by the address:
 * `:11434` is an Ollama server, `gateway` also serves Claude Messages with a
 * Bearer token, `responses` serves only Responses, `flaky` leaves Gemini
 * undecided, `down` never answers; the key `wrong` is refused everywhere.
 */
export function mockProbe(baseUrl: string, apiKey: string): ProviderProbeResult {
  let url: URL
  try { url = new URL(baseUrl.trim()) } catch { throw new Error('probe base URL must be an http(s) URL') }
  const origin = url.origin
  const base = url.pathname.replace(/\/+$/, '') ? baseUrl.trim().replace(/\/+$/, '') : `${origin}/v1`
  const text = baseUrl.toLowerCase()
  const present = new Set(text.includes('responses')
    ? ['openai-responses']
    : ['legacy-openai-chat-completions', 'openai-chat-completions', 'openai-embeddings',
      ...(text.includes('gateway') ? ['openai-responses', 'legacy-claude-messages', 'claude-messages'] : [])])
  const status = (id: string): ProviderProbeStatus => {
    if (text.includes('down')) return 'unknown'
    if (apiKey.trim() === 'wrong') return 'unauthorized'
    if (id === 'gemini-generate-content' && text.includes('flaky')) return 'unknown'
    return present.has(id) ? 'present' : 'absent'
  }
  const statusCode = (value: ProviderProbeStatus, method: string) => value === 'present'
    ? method === 'GET' ? 200 : 400
    : value === 'unauthorized' ? 401 : value === 'absent' ? 404 : value === 'unknown' && !text.includes('down') ? 503 : undefined
  const bearerClaude = text.includes('gateway') && apiKey.trim() !== ''
  const clients: ProviderProbeClient[] = MOCK_PROBED_CLIENTS.map(([protocol_adapter_id, protocol_family_id, method, template]) => {
    const value = status(protocol_adapter_id)
    const http_status = statusCode(value, method)
    const clientBase = protocol_family_id === 'claude' ? '{origin}' : protocol_family_id === 'gemini' ? '{origin}/v1beta' : undefined
    return {
      protocol_adapter_id,
      protocol_family_id,
      status: value,
      evidence: {
        method,
        url: template.replace('{base}', base).replace('{origin}', origin),
        ...(http_status ? { http_status } : { error: 'HTTP request timed out after 5s' }),
      },
      selected: false,
      needs_confirmation: value === 'unknown' || value === 'unauthorized',
      ...(clientBase ? { base_url: clientBase } : {}),
      ...(protocol_family_id === 'claude' && bearerClaude && value === 'present' ? { credential: { kind: 'bearer' as const } } : {}),
    }
  })
  const superseded = new Set(clients
    .filter((client) => client.status === 'present' && MOCK_DERIVED_FROM[client.protocol_adapter_id])
    .map((client) => MOCK_DERIVED_FROM[client.protocol_adapter_id]))
  for (const client of clients) client.selected = client.status === 'present' && !superseded.has(client.protocol_adapter_id)
  const family = (protocol_family_id: string, url: string, models: string[]) => {
    const value = protocol_family_id === 'gemini' ? status('gemini-generate-content') : status(protocol_family_id === 'claude' ? 'claude-messages' : 'openai-chat-completions')
    const http_status = statusCode(value, 'GET')
    return {
      protocol_family_id,
      status: value,
      evidence: { method: 'GET', url, ...(http_status ? { http_status } : { error: 'HTTP request timed out after 5s' }) },
      models: value === 'present' ? models : [],
    }
  }
  return {
    base_url: base,
    recognized: url.port === '11434' && !text.includes('down')
      ? [{ provider_profile_id: 'ollama', display_name: 'Ollama', evidence: { method: 'GET', url: `${origin}/api/version`, http_status: 200 } }]
      : [],
    families: [
      family('openai', `${base}/models`, ['custom-chat-model', 'custom-embedding']),
      family('claude', `${origin}/v1/models`, ['claude-sonnet-5']),
      family('gemini', `${origin}/v1beta/models`, []),
    ],
    clients,
    protocol_adapters: clients.filter((client) => client.selected).map((client) => ({
      id: client.protocol_adapter_id,
      ...(client.base_url ? { base_url: client.base_url } : {}),
      ...(client.credential ? { credential: client.credential } : {}),
    })),
    needs_confirmation: clients.some((client) => client.needs_confirmation),
  }
}

function modelsForDraft(draft: WizardDraft, instanceName: string): ModelMetadata[] {
  const selection = draft.selected_inventory_models
  const names = draftModelNames(draft)
    .filter((exactName) => {
      if (!Array.isArray(selection)) return true
      const providerModelId = exactName.split('@')[0] ?? exactName
      return selection.includes(providerModelId)
    })
  return names.map((exactName) => {
    const providerModelId = exactName.split('@')[0] ?? exactName
    const isSpeech = providerModelId.startsWith('doubao-seed-tts') || providerModelId.startsWith('doubao-seed-icl')
    const apiTypes = providerModelId.includes('embedding')
      ? ['embedding.text' as const]
      : isSpeech ? ['audio.tts' as const] : ['llm' as const]
    const mount = providerModelId.includes('embedding')
      ? 'embedding.large'
      : isSpeech ? 'audio.tts.doubao' : `llm.${draft.provider_profile_id ?? 'custom'}`
    return model(providerModelId, instanceName, [mount], apiTypes)
  })
}

export class MockDataStore {
  private providers: Map<string, ProviderView>
  private usageEvents: UsageEvent[]
  private routingView: GlobalRoutingView
  private routeTraces: RouteTrace[]
  private localModels: LocalModel[]
  private snapshot: StoreSnapshot
  private usageSummary: UsageSummary
  private usageTrend: UsageTrendPoint[]
  private listeners: Set<() => void> = new Set()
  private snapshotVersion = 0

  constructor(scenario = getScenarioFromURL()) {
    const seed = scenario === 'populated' ? getPopulatedSeed() : getEmptySeed()

    this.providers = new Map(seed.providers.map((p) => [p.config.id, p]))
    this.usageEvents = seed.usageEvents
    this.routingView = seed.routingView
    this.routeTraces = seed.routeTraces
    this.localModels = seed.localModels
    this.snapshot = this.buildSnapshot()
    this.usageSummary = this.computeUsageSummary()
    this.usageTrend = this.computeUsageTrend()
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  getSnapshot = (): StoreSnapshot => {
    return this.snapshot
  }

  getSnapshotVersion = (): number => this.snapshotVersion

  private notify() {
    this.snapshot = this.buildSnapshot()
    this.usageSummary = this.computeUsageSummary()
    this.usageTrend = this.computeUsageTrend()
    this.snapshotVersion++
    this.listeners.forEach((fn) => fn())
  }

  private buildSnapshot(): StoreSnapshot {
    return {
      providers: Array.from(this.providers.values()),
      usageEvents: this.usageEvents,
      routingView: this.routingView,
      routeTraces: this.routeTraces,
      localModels: this.localModels,
      aiStatus: this.computeAIStatus(),
      settingsRevision: this.snapshotVersion,
      usecaseRequirements: MOCK_USECASE_REQUIREMENTS,
    }
  }

  private allModels(): ModelMetadata[] {
    return [
      ...Array.from(this.providers.values())
        .filter((provider) => provider.config.enabled)
        .flatMap((p) => p.status.discovered_models),
      ...this.localModels,
    ]
  }

  private computeAIStatus(): AIStatus {
    const providers = Array.from(this.providers.values())
    const cloudProviderCount = providers.filter((p) => p.config.enabled && (p.config.provider_runtime_type === 'cloud_api' || p.config.provider_runtime_type === 'proxy_unknown')).length
    const models = this.allModels()
    const hasProviderOrModel = cloudProviderCount > 0 || models.length > 0
    const healthCounts = {
      available: models.filter((m) => m.health.status === 'available').length,
      degraded: models.filter((m) => m.health.status === 'degraded').length,
      unavailable: models.filter((m) => m.health.status === 'unavailable').length,
    }
    const quotaWarnings = models.filter((m) => m.health.quota_state === 'near_limit' || m.health.quota_state === 'exhausted').length

    let state: AIStatus['state'] = 'disabled'
    if (cloudProviderCount === 1) state = 'single_provider'
    else if (cloudProviderCount > 1 || (hasProviderOrModel && models.length > 1)) state = 'multi_provider'

    return {
      state,
      provider_count: cloudProviderCount,
      model_count: models.length,
      default_routing_ok: this.routingView.logical_tree.length > 0,
      health_counts: healthCounts,
      quota_warnings: quotaWarnings,
      inventory_ok: providers.every((p) => p.status.model_sync_status === 'ok'),
    }
  }

  getAIStatus(): AIStatus {
    return this.snapshot.aiStatus
  }

  getProviders(): ProviderView[] {
    return Array.from(this.providers.values())
  }

  getProvider(id: string): ProviderView | undefined {
    return this.providers.get(id)
  }

  addProvider(draft: WizardDraft): ProviderView {
    const view = this.providerForDraft(draft)
    this.providers.set(view.config.id, view)
    this.notify()
    return view
  }

  /** The snapshot as it would be with the Provider of `draft` added (`provider.validate` coverage). */
  previewWithProvider(draft: WizardDraft): StoreSnapshot {
    return { ...this.snapshot, providers: [...this.snapshot.providers, this.providerForDraft(draft)] }
  }

  private providerForDraft(draft: WizardDraft): ProviderView {
    const id = `provider-${Date.now()}`
    const providerType = draft.provider_profile_id ?? 'custom'
    const instanceName = draft.provider_instance_name ?? `${providerType}-${Date.now().toString(36)}`
    const models = modelsForDraft(draft, instanceName)

    const view: ProviderView = {
      config: {
        id,
        name: draft.display_name || providerType,
        enabled: true,
        provider_type: providerType,
        provider_instance_name: instanceName,
        provider_runtime_type: 'cloud_api',
        provider_profile_id: providerType,
        protocol_adapter_id: draft.protocol_adapters[0]?.id ?? 'mock-adapter',
        ...(providerType === 'custom' ? { protocol_adapters: draft.protocol_adapters } : {}),
        provider_origin: 'user_config',
        provider_rules_id: draft.provider_rules_id,
        instance_rules: toProviderInstanceRules(draft),
        discovered_model_ids: [...new Set(models.map((model) => model.provider_model_id))],
        auth_mode: providerType === 'zone-aicc' && draft.auth_mode === 'dynamic_login' ? 'dynamic_login' : draft.api_key ? 'api_key' : undefined,
        credential_configured: Boolean(draft.api_key),
        base_url: draft.base_url,
        auto_sync_models: draft.auto_sync_models,
        created_at: new Date().toISOString(),
      },
      inventory: {
        provider_instance_name: instanceName,
        provider_type: 'cloud_api',
        provider_profile_id: providerType,
        protocol_adapter_id: draft.protocol_adapters[0]?.id ?? 'mock-adapter',
        provider_origin: 'user_config',
        inventory_revision: `${instanceName}-rev-now`,
        version: 'mock',
        models,
      },
      status: {
        provider_id: id,
        is_connected: true,
        auth_status: 'ok',
        usage_supported: true,
        balance_supported: providerType !== 'custom',
        discovered_models: models,
        model_sync_status: 'ok',
        last_verified_at: new Date().toISOString(),
        last_model_sync_at: new Date().toISOString(),
      },
      account: {
        provider_instance_name: instanceName,
        usage_supported: true,
        cost_supported: true,
        balance_supported: providerType !== 'custom',
        pricing_mode: 'per_token',
        balance_unit: 'usd',
      },
      ...(providerType === 'zone-aicc' && urlHost(draft.base_url) === MOCK_SN_HOST ? { upstream: mockSnUpstream() } : {}),
    }
    return view
  }

  deleteProvider(id: string): void {
    const provider = this.providers.get(id)
    if (provider && isLegacySnProvider(provider)) {
      throw new Error('sn_provider_is_system_managed')
    }
    this.providers.delete(id)
    this.notify()
  }

  refreshProviderModels(): void {
    this.notify()
  }

  updateProviderRules(id: string, draft: Partial<WizardDraft>): void {
    const provider = this.providers.get(id)
    if (!provider) return
    const file = draft.rules_config_json ? parseProviderRulesFile(draft.rules_config_json, createCustomRulesDraft(provider.config)) : undefined
    this.providers.set(id, { ...provider, config: { ...provider.config,
      provider_rules_id: file?.provider_rules_id || draft.provider_rules_id || undefined,
      rules_catalog: file ? ruleObject(file.instance_rules.catalog) : provider.config.rules_catalog,
      instance_rules: file?.instance_rules ?? { ...provider.config.instance_rules, ...parseProviderAdvancedRules(draft) },
    } })
    this.notify()
  }

  updateProviderKey(id: string): void {
    const provider = this.providers.get(id)
    if (!provider) return
    this.providers.set(id, {
      ...provider,
      config: {
        ...provider.config,
        auth_mode: 'api_key',
      },
      status: {
        ...provider.status,
        auth_status: 'ok',
        is_connected: true,
        model_sync_status: 'ok',
        last_verified_at: new Date().toISOString(),
        last_model_sync_at: new Date().toISOString(),
      },
    })
    this.notify()
  }

  setProviderEnabled(id: string, enabled: boolean): void {
    const provider = this.providers.get(id)
    if (!provider) {
      throw new Error('provider_not_found')
    }
    this.providers.set(id, {
      ...provider,
      config: { ...provider.config, enabled },
      status: {
        ...provider.status,
        is_connected: enabled,
        auth_status: enabled ? 'ok' : 'unknown',
        model_sync_status: enabled ? 'ok' : 'failed',
      },
    })
    this.notify()
  }

  setProviderMarkedFaulty(id: string, marked: boolean): void {
    const provider = this.providers.get(id)
    if (!provider) throw new Error('provider_not_found')
    this.providers.set(id, { ...provider, config: { ...provider.config, marked_faulty: marked } })
    this.notify()
  }

  setProviderWeight(providerInstanceName: string, weight: number): void {
    const nextWeights = { ...this.routingView.provider_weights }
    if (weight === 1) {
      delete nextWeights[providerInstanceName]
    } else {
      nextWeights[providerInstanceName] = weight
    }
    this.routingView = {
      ...this.routingView,
      provider_weights: nextWeights,
    }
    this.notify()
  }

  probe(baseUrl: string, apiKey: string): ProviderProbeResult {
    return mockProbe(baseUrl, apiKey)
  }

  validateConnection(draft: WizardDraft): ValidationResult {
    if (draft.provider_profile_id === 'zone-aicc') return zoneAiccValidation(draft)
    const errors: string[] = []
    const errorDetails: ValidationResult['error_details'] = []
    let baseUrlReachable = true
    let authValid = true

    if (draft.provider_profile_id === 'custom' && !draft.base_url) {
      baseUrlReachable = false
      const message = 'Base URL is required for custom providers'
      errors.push(message)
      errorDetails.push({ kind: 'base_url', message })
    }

    if (!draft.credential_optional && !draft.api_key) {
      authValid = false
      const message = 'API Key is required'
      errors.push(message)
      errorDetails.push({ kind: 'authentication', message })
    }

    const models = baseUrlReachable && authValid ? draftModelNames(draft) : []

    return {
      base_url_reachable: baseUrlReachable,
      auth_valid: authValid,
      models_discovered: models,
      balance_available: draft.provider_profile_id !== 'custom' && authValid,
      resolved_protocol_adapter_id: draft.protocol_adapters[0]?.id,
      errors,
      error_details: errorDetails,
    }
  }

  getUsageSummary(events?: UsageEvent[]): UsageSummary {
    return events ? this.computeUsageSummary(events) : this.usageSummary
  }

  private computeUsageSummary(events = this.usageEvents): UsageSummary {
    const now = new Date()
    const todayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
    const monthStart = new Date(now.getFullYear(), now.getMonth(), 1).getTime()

    const byApiNamespace: Record<ApiNamespace, number> = {
      llm: 0,
      embedding: 0,
      decision: 0,
    rerank: 0,
      image: 0,
      vision: 0,
      audio: 0,
      video: 0,
      agent: 0,
    }
    const byProvider: Record<string, number> = {}
    const byModel: Record<string, number> = {}
    const byApp: Record<string, number> = {}

    let totalTokens = 0
    let totalRequests = 0
    const financeTotals = new Map<string, number>()
    let todayTokens = 0
    let monthTokens = 0
    let creditMicro = 0
    let creditComplete = true

    for (const evt of events) {
      const tokens = evt.token_equivalent ?? (evt.tokens_in ?? 0) + (evt.tokens_out ?? 0)
      const ts = new Date(evt.timestamp).getTime()
      const namespace = namespaceFromApiType(evt.api_type)

      totalTokens += tokens
      totalRequests++
      const currency = evt.finance_snapshot?.currency?.toUpperCase()
      if (currency) financeTotals.set(currency, (financeTotals.get(currency) ?? 0) + usageFinanceAmount(evt))

      creditMicro += Math.round(Number(evt.credit ?? 0) * 1_000_000)
      if (evt.credit_status === 'unpriced' || evt.credit_status === 'unknown_usage') creditComplete = false
      if (ts >= todayStart) todayTokens += tokens
      if (ts >= monthStart) monthTokens += tokens

      byApiNamespace[namespace] = (byApiNamespace[namespace] ?? 0) + tokens
      byProvider[evt.provider_instance_name] = (byProvider[evt.provider_instance_name] ?? 0) + tokens
      byModel[evt.exact_model] = (byModel[evt.exact_model] ?? 0) + tokens
      byApp[evt.app_id ?? 'system'] = (byApp[evt.app_id ?? 'system'] ?? 0) + tokens
    }

    return {
      total_tokens: totalTokens,
      total_requests: totalRequests,
      finance_totals: Array.from(financeTotals, ([currency, amount]) => ({
        currency,
        amount: Number(amount.toFixed(4)),
      })).sort((left, right) => right.amount - left.amount),
      finance_complete: true,
      credit_total: (creditMicro / 1_000_000).toFixed(6).replace(/\.?0+$/, '') || '0',
      credit_complete: creditComplete,
      today_tokens: todayTokens,
      this_month_tokens: monthTokens,
      by_api_namespace: byApiNamespace,
      by_provider: byProvider,
      by_model: byModel,
      by_app: byApp,
    }
  }

  getUsageTrend(events?: UsageEvent[]): UsageTrendPoint[] {
    return events ? this.computeUsageTrend(events) : this.usageTrend
  }

  private computeUsageTrend(events = this.usageEvents): UsageTrendPoint[] {
    const now = Date.now()
    const day = 24 * 60 * 60 * 1000
    const points: UsageTrendPoint[] = []

    for (let i = 29; i >= 0; i--) {
      const dayStart = now - (i + 1) * day
      const dayEnd = now - i * day
      let tokens = 0
      const financeTotals = new Map<string, number>()

      for (const evt of events) {
        const ts = new Date(evt.timestamp).getTime()
        if (ts >= dayStart && ts < dayEnd) {
          tokens += evt.token_equivalent ?? (evt.tokens_in ?? 0) + (evt.tokens_out ?? 0)
          const currency = evt.finance_snapshot?.currency?.toUpperCase()
          if (currency) financeTotals.set(currency, (financeTotals.get(currency) ?? 0) + usageFinanceAmount(evt))
        }
      }

      points.push({
        timestamp: new Date(dayEnd).toISOString().slice(5, 10),
        tokens,
        finance_totals: Array.from(financeTotals, ([currency, amount]) => ({
          currency,
          amount: Number(amount.toFixed(4)),
        })).sort((left, right) => right.amount - left.amount),
      })
    }
    return points
  }

  getUsageEvents(filters?: { provider_instance_name?: string; model?: string }): UsageEvent[] {
    let events = this.usageEvents
    if (filters?.provider_instance_name) {
      events = events.filter((e) => e.provider_instance_name === filters.provider_instance_name)
    }
    if (filters?.model) {
      events = events.filter((e) => e.exact_model === filters.model)
    }
    return events
  }

  getLocalModels(): LocalModel[] {
    return this.localModels
  }

  getGlobalRoutingView(): GlobalRoutingView {
    return this.routingView
  }

  getRouteTraces(): RouteTrace[] {
    return this.routeTraces
  }
}
