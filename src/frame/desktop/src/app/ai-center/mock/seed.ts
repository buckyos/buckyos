import type {
  ApiType,
  LocalModel,
  LogicalNode,
  ModelMetadata,
  ProviderType,
  ProviderUpstream,
  ProviderView,
  RouteTrace,
  SchedulerProfile,
  GlobalRoutingView,
  UsageEvent,
} from './types'

/** The mock Zone's SN (`zone.devices.list` of the mock control panel names the same host). */
export const MOCK_SN_HOST = 'sn.buckyos.ai'

const SN_MESSAGES: Record<string, string> = {
  pending: 'AI service is being set up for your SN account. It will be ready shortly.',
  switching: 'Your SN account is moving to another AI server. Service resumes automatically when it is done.',
  blocked: 'AI service for your SN account is on hold. Check your account on the SN website.',
  ineligible: 'This SN does not provide AI service for your account.',
}

/** What the mock SN says about this Zone's AI access: `ready`, or the state named by `?aiccSnState=`. An SN that
 * does not provide AI names no pages. */
export function mockSnUpstream(): ProviderUpstream {
  const state = new URLSearchParams(globalThis.location?.search ?? '').get('aiccSnState') ?? 'ready'
  return {
    state,
    ...(state === 'ready' ? { base_url: 'https://aicc-1.buckyos.ai/kapi/aicc' } : {}),
    ...(state === 'ineligible' ? {} : { recharge_url: `https://${MOCK_SN_HOST}/account/recharge`, manage_url: `https://${MOCK_SN_HOST}/account` }),
    ...(state === 'ready' ? {} : { message: SN_MESSAGES[state] ?? 'AI service for your SN account is not available right now.' }),
  }
}

function model(
  providerModelId: string,
  providerInstanceName: string,
  mounts: string[],
  apiTypes: ApiType[],
  overrides: Partial<ModelMetadata> = {},
): ModelMetadata {
  const exactModel = `${providerModelId}@${providerInstanceName}`

  return {
    provider_model_id: providerModelId,
    exact_model: exactModel,
    model_driver: providerInstanceName,
    logical_mounts: mounts,
    api_types: apiTypes,
    capabilities: {
      streaming: apiTypes.some((t) => t.startsWith('llm.')),
      tool_call: apiTypes.some((t) => t.startsWith('llm.')),
      json_schema: apiTypes.some((t) => t.startsWith('llm.')),
      web_search: false,
      vision: apiTypes.some((t) => t.startsWith('vision.') || t === 'llm'),
      max_context_tokens: 128000,
      max_output_tokens: 8192,
    },
    attributes: {
      local: providerInstanceName === 'local',
      privacy: providerInstanceName === 'local' ? 'local' : 'public_cloud',
      quality_score: 82,
      latency_class: 'normal',
      cost_class: 'medium',
      tier: 'mid',
    },
    pricing: {
      input_token_usd: 0.000003,
      output_token_usd: 0.000012,
    },
    health: {
      status: 'available',
      p50_latency_ms: 760,
      p95_latency_ms: 2100,
      error_rate_5m: 0.006,
      quota_state: 'normal',
    },
    ...overrides,
  }
}

const snModels = [
  model('sn-router-balanced', 'sn-router', ['llm', 'llm.fallback'], ['llm'], {
    attributes: {
      local: false,
      privacy: 'private_safe',
      quality_score: 78,
      latency_class: 'fast',
      cost_class: 'low',
      tier: 'mid',
    },
    health: {
      status: 'available',
      p50_latency_ms: 420,
      p95_latency_ms: 980,
      error_rate_5m: 0.004,
      quota_state: 'normal',
    },
  }),
  model('sn-router-image', 'sn-router', ['image.txt2img'], ['image.txt2img'], {
    attributes: {
      local: false,
      privacy: 'private_safe',
      quality_score: 74,
      latency_class: 'normal',
      cost_class: 'low',
      tier: 'mid',
    },
  }),
]

const gpt51 = model('gpt-5.1', 'openai-main', ['llm.gpt-standard', 'llm.openai.gpt-5-1'], ['llm'], {
  parameter_scale: 'frontier',
  capabilities: {
    streaming: true,
    tool_call: true,
    json_schema: true,
    web_search: true,
    vision: true,
    max_context_tokens: 256000,
    max_output_tokens: 32768,
  },
  attributes: {
    local: false,
    privacy: 'public_cloud',
    quality_score: 93,
    latency_class: 'normal',
    cost_class: 'high',
    tier: 'flagship',
  },
  pricing: {
    input_token_usd: 0.00001,
    output_token_usd: 0.00004,
    cache_input_token_usd: 0.0000025,
  },
})

const openaiModels = [
  gpt51,
  ...['low', 'high'].map((effort): ModelMetadata => {
    const variant = `reasoning-${effort}`
    const providerModelId = `${gpt51.provider_model_id}:${variant}`
    return {
      ...gpt51,
      provider_model_id: providerModelId,
      provider_actual_model_id: gpt51.provider_model_id,
      exact_model: `${providerModelId}@openai-main`,
      variant,
      provider_options: { reasoning: { effort } },
    }
  }),
  model('gpt-5.1-mini', 'openai-main', ['llm.gpt-mini', 'llm.openai.gpt-5-1-mini'], ['llm'], {
    attributes: {
      local: false,
      privacy: 'public_cloud',
      quality_score: 82,
      latency_class: 'fast',
      cost_class: 'low',
      tier: 'nano',
    },
    pricing: {
      input_token_usd: 0.0000015,
      output_token_usd: 0.000006,
      cache_input_token_usd: 0.0000004,
    },
  }),
  model('text-embedding-3-large', 'openai-main', ['embedding.large'], ['embedding.text'], {
    capabilities: {
      streaming: false,
      tool_call: false,
      json_schema: false,
      web_search: false,
      vision: false,
      max_context_tokens: 8192,
    },
    attributes: {
      local: false,
      privacy: 'public_cloud',
      quality_score: 88,
      latency_class: 'fast',
      cost_class: 'low',
      tier: 'mid',
    },
  }),
]

const anthropicModels = [
  model('claude-opus-4.7', 'anthropic-work', ['llm.opus'], ['llm'], {
    parameter_scale: 'frontier',
    attributes: {
      local: false,
      privacy: 'public_cloud',
      quality_score: 95,
      latency_class: 'slow',
      cost_class: 'high',
      tier: 'flagship',
    },
    health: {
      status: 'degraded',
      p50_latency_ms: 1340,
      p95_latency_ms: 4800,
      error_rate_5m: 0.036,
      quota_state: 'near_limit',
    },
  }),
  model('claude-sonnet-4.5', 'anthropic-work', ['llm.sonnet', 'llm.anthropic.claude-sonnet-4-5'], ['llm'], {
    attributes: {
      local: false,
      privacy: 'public_cloud',
      quality_score: 90,
      latency_class: 'normal',
      cost_class: 'medium',
      tier: 'mid',
    },
    health: {
      status: 'available',
      p50_latency_ms: 920,
      p95_latency_ms: 2400,
      error_rate_5m: 0.01,
      quota_state: 'normal',
    },
  }),
]

const localModels: LocalModel[] = [
  {
    id: 'local-qwen-coder',
    name: 'Qwen Coder 32B',
    size_bytes: 21.6 * 1024 * 1024 * 1024,
    status: 'ready',
    last_used_at: '2026-05-29T18:20:00Z',
    ...model('qwen2.5-coder-32b', 'local', ['llm.qwen-coder', 'llm.local.qwen2-5-coder-32b'], ['llm'], {
      parameter_scale: '32B',
      attributes: {
        local: true,
        privacy: 'local',
        quality_score: 78,
        latency_class: 'fast',
        cost_class: 'low',
        tier: 'mid',
      },
      pricing: {},
      health: {
        status: 'available',
        p50_latency_ms: 180,
        p95_latency_ms: 520,
        error_rate_5m: 0.002,
        quota_state: 'normal',
      },
    }),
  },
  {
    id: 'local-embed',
    name: 'BGE M3 Embedding',
    size_bytes: 2.2 * 1024 * 1024 * 1024,
    status: 'loading',
    ...model('bge-m3', 'local', ['embedding.local'], ['embedding.text'], {
      parameter_scale: '567M',
      capabilities: {
        streaming: false,
        tool_call: false,
        json_schema: false,
        web_search: false,
        vision: false,
        max_context_tokens: 8192,
      },
      attributes: {
        local: true,
        privacy: 'local',
        quality_score: 76,
        latency_class: 'fast',
        cost_class: 'low',
        tier: 'nano',
      },
      pricing: {},
      health: {
        status: 'degraded',
        p50_latency_ms: 210,
        p95_latency_ms: 900,
        error_rate_5m: 0.018,
        quota_state: 'unknown',
      },
    }),
  },
]

function provider(
  id: string,
  name: string,
  providerType: ProviderType,
  instanceName: string,
  driver: string,
  models: ModelMetadata[],
  options: {
    connected?: boolean
    authStatus?: 'ok' | 'expired' | 'invalid' | 'unknown'
    balanceUnit?: 'usd' | 'credit'
    balanceValue?: number
    estimatedCost?: number
    pricingMode?: 'per_token' | 'subscription' | 'free_quota' | 'unknown'
    baseUrl?: string
    syncStatus?: 'ok' | 'syncing' | 'failed'
    upstream?: ProviderUpstream
  } = {},
): ProviderView {
  // The managed SN Provider (a BuckyOS AICC at the SN, or the legacy `sn` protocol): written by the system, no key.
  const managedSn = providerType === 'zone-aicc' || providerType === 'sn'
  const adapter = providerType === 'claude' ? 'claude-messages' : providerType === 'zone-aicc' ? 'aicc-krpc' : 'openai-responses'
  return {
    config: {
      id,
      name,
      enabled: true,
      provider_type: providerType,
      provider_instance_name: instanceName,
      provider_runtime_type: 'cloud_api',
      provider_profile_id: driver,
      protocol_adapter_id: adapter,
      provider_origin: managedSn ? 'system_config' : 'user_config',
      auth_mode: managedSn ? 'dynamic_login' : 'api_key',
      credential_configured: true,
      base_url: options.baseUrl ?? '',
      auto_sync_models: true,
      created_at: '2026-05-20T08:00:00Z',
    },
    inventory: {
      provider_instance_name: instanceName,
      provider_type: 'cloud_api',
      provider_profile_id: driver,
      protocol_adapter_id: adapter,
      provider_origin: managedSn ? 'system_config' : 'user_config',
      inventory_revision: `${instanceName}-rev-20260529`,
      version: '2026.05',
      models,
    },
    status: {
      provider_id: id,
      is_connected: options.connected ?? true,
      auth_status: options.authStatus ?? 'ok',
      usage_supported: true,
      balance_supported: options.balanceValue !== undefined,
      discovered_models: models,
      model_sync_status: options.syncStatus ?? 'ok',
      last_verified_at: '2026-05-30T09:16:00Z',
      last_model_sync_at: '2026-05-30T09:12:00Z',
    },
    account: {
      provider_instance_name: instanceName,
      usage_supported: true,
      cost_supported: options.estimatedCost !== undefined,
      balance_supported: options.balanceValue !== undefined,
      pricing_mode: options.pricingMode ?? 'per_token',
      balance_unit: options.balanceUnit,
      balance_value: options.balanceValue,
      estimated_cost: options.estimatedCost,
      usage_value: 448920,
    },
    ...(options.upstream ? { upstream: options.upstream } : {}),
  }
}

const snUpstream = mockSnUpstream()

const providers = [
  // The SN lists models only once this Zone is served (and keeps them while it moves the account).
  provider('sn-router-1', 'SN Router', 'zone-aicc', 'sn-aicc-provider', 'zone-aicc', ['ready', 'switching'].includes(snUpstream.state) ? snModels : [], {
    baseUrl: `https://${MOCK_SN_HOST}/kapi/aicc`,
    upstream: snUpstream,
  }),
  provider('openai-1', 'OpenAI Main Key', 'openai', 'openai-main', 'openai', openaiModels, {
    balanceUnit: 'usd',
    balanceValue: 38.25,
    estimatedCost: 12.84,
    baseUrl: 'https://api.openai.com/v1',
  }),
  provider('anthropic-1', 'Claude Work', 'claude', 'anthropic-work', 'claude', anthropicModels, {
    connected: true,
    authStatus: 'ok',
    estimatedCost: 18.4,
    baseUrl: 'https://api.anthropic.com/v1',
    syncStatus: 'failed',
  }),
]

function exactNode(path: string, label: string, apiType: ApiType, resolved: boolean): LogicalNode {
  return {
    path,
    label,
    level: 'L1',
    api_type: apiType,
    exact_model_weights: {},
    policy: { profile: 'balanced' },
    resolved_exact_model: resolved ? path : undefined,
  }
}

function mountNode(
  path: string,
  label: string,
  apiType: ApiType,
  resolvedExactModel: string | undefined,
  children: LogicalNode[] = [],
): LogicalNode {
  return {
    path,
    label,
    level: 'L2',
    api_type: apiType,
    exact_model_weights: {},
    policy: { profile: 'balanced' },
    resolved_exact_model: resolvedExactModel,
    children,
  }
}

function buildLogicalTree(withPhysicalModels: boolean): LogicalNode[] {
  const opusExact = 'claude-opus-4.7@anthropic-work'
  const sonnetExact = 'claude-sonnet-4.5@anthropic-work'
  const gptExact = 'gpt-5.1@openai-main'
  const miniExact = 'gpt-5.1-mini@openai-main'
  const localCodeExact = 'qwen2.5-coder-32b@local'
  const embeddingExact = 'text-embedding-3-large@openai-main'
  const localEmbeddingExact = 'bge-m3@local'
  const imageExact = 'sn-router-image@sn-router'

  return [
    {
      path: 'llm',
      label: 'LLM namespace',
      level: 'L3',
      api_type: 'llm',
      exact_model_weights: {},
        policy: { profile: 'balanced' },
      resolved_exact_model: withPhysicalModels ? 'sn-router-balanced@sn-router' : undefined,
      children: [
        {
          path: 'llm.plan',
          label: 'Planning',
          level: 'L3',
          api_type: 'llm',
          items: {
            opus: { target: 'llm.opus', weight: 2.5 },
            gemini: { target: 'llm.gemini-pro', weight: 2.4 },
            gpt: { target: 'llm.gpt-standard', weight: 2.2 },
            local_code: { target: 'llm.qwen-coder', weight: 1.1 },
          },
          exact_model_weights: {},
          policy: { profile: 'quality_first' },
          resolved_exact_model: withPhysicalModels ? opusExact : undefined,
          children: [
            mountNode('llm.opus', 'Provider flagship planning mount', 'llm', withPhysicalModels ? opusExact : undefined, withPhysicalModels ? [
              exactNode(opusExact, 'Anthropic Opus exact model', 'llm', true),
            ] : []),
            mountNode('llm.gemini-pro', 'Gemini planning mount', 'llm', undefined),
            mountNode('llm.gpt-standard', 'OpenAI GPT standard family mount', 'llm', withPhysicalModels ? gptExact : undefined, withPhysicalModels ? [
              exactNode(gptExact, 'OpenAI frontier exact model', 'llm', true),
            ] : []),
            mountNode('llm.qwen-coder', 'Qwen coder family mount', 'llm', withPhysicalModels ? localCodeExact : undefined, withPhysicalModels ? [
              exactNode(localCodeExact, 'Local Qwen coder exact model', 'llm', true),
            ] : []),
          ],
        },
        {
          path: 'llm.code',
          label: 'Code generation',
          level: 'L3',
          api_type: 'llm',
          items: {
            sonnet: { target: 'llm.sonnet', weight: 2.4 },
            gpt: { target: 'llm.gpt-standard', weight: 2.1 },
            local: { target: 'llm.qwen-coder', weight: 1.8 },
          },
          exact_model_weights: withPhysicalModels ? { [localCodeExact]: 1.2 } : {},
          policy: { profile: 'local_first', required_features: ['tool_call'] },
          resolved_exact_model: withPhysicalModels ? sonnetExact : undefined,
          children: [
            mountNode('llm.sonnet', 'Balanced coding mount', 'llm', withPhysicalModels ? sonnetExact : undefined, withPhysicalModels ? [
              exactNode(sonnetExact, 'Anthropic Sonnet exact model', 'llm', true),
            ] : []),
            mountNode('llm.gpt-standard', 'OpenAI GPT standard family mount', 'llm', withPhysicalModels ? gptExact : undefined, withPhysicalModels ? [
              exactNode(gptExact, 'OpenAI frontier exact model', 'llm', true),
            ] : []),
            mountNode('llm.qwen-coder', 'Qwen coder family mount', 'llm', withPhysicalModels ? localCodeExact : undefined, withPhysicalModels ? [
              exactNode(localCodeExact, 'Local Qwen coder exact model', 'llm', true),
            ] : []),
          ],
        },
        {
          path: 'llm.swift',
          label: 'Fast responses',
          level: 'L3',
          api_type: 'llm',
          items: {
            mini: { target: 'llm.gpt-mini', weight: 2 },
            sn: { target: 'llm.sn-balanced', weight: 1.7 },
          },
          exact_model_weights: {},
          policy: { profile: 'latency_first' },
          resolved_exact_model: withPhysicalModels ? miniExact : undefined,
          children: [
            mountNode('llm.gpt-mini', 'OpenAI GPT mini family mount', 'llm', withPhysicalModels ? miniExact : undefined, withPhysicalModels ? [
              exactNode(miniExact, 'OpenAI mini exact model', 'llm', true),
            ] : []),
            mountNode('llm.sn-balanced', 'SN balanced mount', 'llm', withPhysicalModels ? 'sn-router-balanced@sn-router' : undefined, withPhysicalModels ? [
              exactNode('sn-router-balanced@sn-router', 'SN balanced exact model', 'llm', true),
            ] : []),
          ],
        },
        {
          path: 'llm.reason',
          label: 'Deep reasoning',
          level: 'L3',
          api_type: 'llm',
          items: {
            reasoner: { target: 'llm.reasoner', weight: 2.8 },
          },
          exact_model_weights: {},
          policy: { profile: 'quality_first' },
          resolved_exact_model: undefined,
          children: [
            mountNode('llm.reasoner', 'Reasoning mount without inventory match', 'llm', undefined),
          ],
        },
      ],
    },
    {
      path: 'embedding',
      label: 'Embedding namespace',
      level: 'L3',
      api_type: 'embedding.text',
      items: {
        cloud: { target: 'embedding.large', weight: 1.8 },
        local: { target: 'embedding.local', weight: 1.4 },
      },
      exact_model_weights: {},
      policy: { profile: 'balanced' },
      resolved_exact_model: withPhysicalModels ? embeddingExact : undefined,
      children: [
        mountNode('embedding.large', 'Cloud embedding mount', 'embedding.text', withPhysicalModels ? embeddingExact : undefined, withPhysicalModels ? [
          exactNode(embeddingExact, 'OpenAI embedding exact model', 'embedding.text', true),
        ] : []),
        mountNode('embedding.local', 'Local embedding mount', 'embedding.text', withPhysicalModels ? localEmbeddingExact : undefined, withPhysicalModels ? [
          exactNode(localEmbeddingExact, 'Local embedding exact model', 'embedding.text', true),
        ] : []),
      ],
    },
    {
      path: 'image.txt2img',
      label: 'Text to image',
      level: 'L3',
      api_type: 'image.txt2img',
      items: {
        sn: { target: 'image.sn-txt2img', weight: 1 },
        local: { target: 'image.local-txt2img', weight: 0.8 },
      },
      exact_model_weights: {},
      policy: { profile: 'balanced' },
      resolved_exact_model: withPhysicalModels ? imageExact : undefined,
      locked: true,
      children: [
        mountNode('image.sn-txt2img', 'SN image mount', 'image.txt2img', withPhysicalModels ? imageExact : undefined, withPhysicalModels ? [
          exactNode(imageExact, 'SN text-to-image exact model', 'image.txt2img', true),
        ] : []),
        mountNode('image.local-txt2img', 'Local image mount without installed model', 'image.txt2img', undefined),
      ],
    },
    {
      path: 'vision.ocr',
      label: 'OCR',
      level: 'L3',
      api_type: 'vision.ocr',
      items: {
        cloud: { target: 'vision.ocr-cloud', weight: 1 },
      },
      exact_model_weights: {},
        policy: { profile: 'balanced', required_features: ['vision'] },
      resolved_exact_model: undefined,
      children: [
        mountNode('vision.ocr-cloud', 'OCR mount without discovered provider model', 'vision.ocr', undefined),
      ],
    },
    {
      path: 'audio.tts',
      label: 'Text to speech',
      level: 'L3',
      api_type: 'audio.tts',
      items: {
        voice: { target: 'audio.voice', weight: 1 },
      },
      exact_model_weights: {},
        policy: { profile: 'latency_first' },
      resolved_exact_model: undefined,
      children: [
        mountNode('audio.voice', 'TTS mount without discovered provider model', 'audio.tts', undefined),
      ],
    },
  ]
}

function buildGlobalRoutingView(withPhysicalModels: boolean): GlobalRoutingView {
  return {
    revision: withPhysicalModels ? 'mock-aicc-router-v2-with-inventory' : 'mock-aicc-router-v2-directory-only',
    global_exact_model_weights: withPhysicalModels
      ? {
          'qwen2.5-coder-32b@local': 1.2,
        }
      : {},
    provider_weights: {
      'openai-main': 0.3,
    },
    policy: {
      profile: 'balanced',
    },
    logical_tree: buildLogicalTree(withPhysicalModels),
  }
}

function usageTaskId(index: number): string {
  return `aicc-task-${String(index).padStart(3, '0')}`
}

function generateUsageEvents(): UsageEvent[] {
  const events: UsageEvent[] = []
  const now = Date.now()
  const day = 24 * 60 * 60 * 1000
  // `credit`: AI Credit per million input / output tokens for users who pay (see mock/policy.ts); `null` is unpriced.
  const rows = [
    { provider: 'openai-main', exact: 'gpt-5.1@openai-main', requested: 'llm.code', api: 'llm' as ApiType, cost: 0.000028, credit: [10, 40] as const },
    { provider: 'anthropic-work', exact: 'claude-opus-4.7@anthropic-work', requested: 'llm.plan', api: 'llm' as ApiType, cost: 0.000042, credit: [15, 75] as const },
    { provider: 'openai-main', exact: 'text-embedding-3-large@openai-main', requested: 'embedding', api: 'embedding.text' as ApiType, cost: 0.000001, credit: null },
    { provider: 'sn-router', exact: 'sn-router-image@sn-router', requested: 'image.txt2img', api: 'image.txt2img' as ApiType, cost: 0.00005, credit: [0, 0] as const },
    { provider: 'local', exact: 'qwen2.5-coder-32b@local', requested: 'llm.code', api: 'llm' as ApiType, cost: 0, credit: [0, 0] as const },
  ]
  const apps = ['studio', 'codeassistant', 'messagehub', 'jarvis']
  const agents = ['agent-coder', 'agent-planner', 'agent-analyst', 'jarvis-default']

  for (let i = 0; i < 140; i++) {
    const daysAgo = Math.floor((i * 7) % 30)
    const row = rows[i % rows.length]
    const tokensIn = row.api === 'image.txt2img' ? undefined : 220 + ((i * 131) % 3100)
    const tokensOut = row.api === 'image.txt2img' ? undefined : 120 + ((i * 97) % 2400)
    const tokenEquivalent = row.api === 'image.txt2img' ? 1600 + ((i * 71) % 1200) : undefined
    const billableTokens = tokenEquivalent ?? (tokensIn ?? 0) + (tokensOut ?? 0)
    const estimatedCost = Number((billableTokens * row.cost).toFixed(4))
    const user = ['alice', 'bob', 'dave'][i % 3]
    // Only bob (a User) pays; administrators and the historic calls of others were free.
    const pays = user === 'bob'
    const credit = !pays ? 0 : row.credit ? ((tokensIn ?? 0) * row.credit[0] + (tokensOut ?? 0) * row.credit[1]) / 1_000_000 : 0
    const creditStatus = !pays ? 'free' as const : row.credit === null ? 'unpriced' as const : credit > 0 ? 'charged' as const : 'free' as const

    events.push({
      id: `evt-${i.toString().padStart(3, '0')}`,
      timestamp: new Date(now - daysAgo * day - ((i * 37) % 24) * 60 * 60 * 1000).toISOString(),
      provider_instance_name: row.provider,
      exact_model: row.exact,
      requested_model: row.requested,
      api_type: row.api,
      tenant_id: user,
      user_id: user,
      app_id: apps[i % apps.length],
      agent_id: agents[i % agents.length],
      session_id: usageTaskId(i),
      tokens_in: tokensIn,
      tokens_out: tokensOut,
      token_equivalent: tokenEquivalent,
      estimated_cost: estimatedCost,
      finance_snapshot: {
        amount: estimatedCost,
        currency: i % 9 === 0 ? 'CNY' : i % 7 === 0 ? 'EUR' : 'USD',
        provider_trace_id: `trace-${i.toString().padStart(3, '0')}`,
      },
      credit: credit.toFixed(6).replace(/\.?0+$/, ''),
      credit_status: creditStatus,
      subjects: [user === 'alice' ? 'type:admin' : user === 'dave' ? 'type:limited' : 'type:user'],
      // llm.code switches to gpt-5.1 under its "next model" policy when Claude is unavailable.
      fallback_from: i % 20 === 0 ? 'claude-sonnet-4.5@anthropic-work' : undefined,
      status: i % 23 === 0 ? 'failed' : 'success',
    })
  }

  return events.sort((a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime())
}

let usageEvents: UsageEvent[] | undefined

export function getMockUsageEvents(): UsageEvent[] {
  return usageEvents ??= generateUsageEvents()
}

function scoreInputs(cost: number, quality: number, preference: number, local: number) {
  return {
    cost,
    quality,
    preference,
    cache: 0,
    local,
  }
}

const routeTraces: RouteTrace[] = [
  {
    request_id: 'trace-llm-plan-001',
    session_id: usageTaskId(16),
    api_type: 'llm',
    requested_model: 'llm.plan',
    requested_model_type: 'logical',
    resolved_logical_path: 'llm.plan',
    selected_exact_model: 'claude-opus-4.7@anthropic-work',
    selected_provider_instance_name: 'anthropic-work',
    pricing_snapshot: {
      estimated_cost: 0.023,
      currency: 'USD',
    },
    ranked_candidates: [
      {
        exact_model: 'claude-opus-4.7@anthropic-work',
        final_score: 0.94,
        selected: true,
        pricing_snapshot: {
          estimated_cost: 0.023,
          currency: 'USD',
        },
        exact_model_weight: 1,
        provider_weight: 1,
        preference_score_inputs: {
          exact_model_weight: 1,
          provider_weight: 1,
          combined_weight: 1,
          preference_penalty: 1,
          exact_model_weight_effect: 'neutral',
          provider_weight_effect: 'neutral',
        },
        score_inputs: scoreInputs(0.6, 0.02, 0.5, 1),
      },
      {
        exact_model: 'gpt-5.1@openai-main',
        final_score: 0.9,
        selected: false,
        pricing_snapshot: {
          estimated_cost: 0.008,
          currency: 'USD',
        },
        exact_model_weight: 1,
        provider_weight: 0.3,
        preference_score_inputs: {
          exact_model_weight: 1,
          provider_weight: 0.3,
          combined_weight: 0.3,
          preference_penalty: 3.3333333333333335,
          exact_model_weight_effect: 'neutral',
          provider_weight_effect: 'downweighted',
        },
        score_inputs: scoreInputs(0.2, 0.04, 1, 1),
      },
      {
        exact_model: 'qwen2.5-coder-32b@local',
        final_score: 0.62,
        selected: false,
        pricing_snapshot: {
          estimated_cost: 0.0,
          currency: 'USD',
        },
        exact_model_weight: 1.2,
        provider_weight: 1,
        preference_score_inputs: {
          exact_model_weight: 1.2,
          provider_weight: 1,
          combined_weight: 1.2,
          preference_penalty: 0.8333333333333334,
          exact_model_weight_effect: 'upweighted',
          provider_weight_effect: 'neutral',
        },
        score_inputs: scoreInputs(0, 0.18, 0.3, 0),
      },
    ],
    filtered_candidates: [
      { exact_model: 'sn-router-balanced@sn-router', reason: 'quality score below llm.plan policy threshold' },
    ],
    session_sticky_hit: false,
    scheduler_profile: 'quality_first' satisfies SchedulerProfile,
    user_summary: {
      display_name: 'Planning request',
      model_family: 'Claude Opus',
      provider_origin: 'cloud',
      reason_short: 'Selected the high-quality planning role target with no fallback.',
      was_fallback: false,
      was_failover: false,
    },
    warnings: ['Anthropic quota is near limit.'],
  },
  {
    request_id: 'trace-llm-code-018',
    session_id: usageTaskId(74),
    api_type: 'llm',
    requested_model: 'llm.code',
    requested_model_type: 'logical',
    resolved_logical_path: 'llm.code',
    selected_exact_model: 'qwen2.5-coder-32b@local',
    selected_provider_instance_name: 'local',
    ranked_candidates: [
      { exact_model: 'qwen2.5-coder-32b@local', final_score: 0.88, selected: true, score_inputs: scoreInputs(0, 0.12, 0.4, 0) },
      { exact_model: 'claude-sonnet-4.5@anthropic-work', final_score: 0.86, selected: false, score_inputs: scoreInputs(0.7, 0.04, 0.6, 1) },
      { exact_model: 'gpt-5.1@openai-main', final_score: 0.81, selected: false, score_inputs: scoreInputs(0.35, 0.08, 0.6, 1) },
    ],
    filtered_candidates: [],
    session_sticky_hit: true,
    scheduler_profile: 'local_first' satisfies SchedulerProfile,
    user_summary: {
      display_name: 'Code generation',
      model_family: 'Qwen Coder',
      provider_origin: 'local',
      reason_short: 'Local-first policy chose the local coder model for privacy and latency.',
      was_fallback: false,
      was_failover: false,
    },
    warnings: [],
  },
]

const directoryOnlyRouteTraces: RouteTrace[] = [
  {
    request_id: 'trace-directory-only-llm-reason',
    api_type: 'llm',
    requested_model: 'llm.reason',
    requested_model_type: 'logical',
    resolved_logical_path: 'llm.reason',
    ranked_candidates: [],
    filtered_candidates: [
      { exact_model: 'llm.reasoner', reason: 'logical mount exists, but no provider inventory supplies an exact model' },
    ],
    session_sticky_hit: false,
    scheduler_profile: 'quality_first' satisfies SchedulerProfile,
    user_summary: {
      display_name: 'Reasoning request',
      model_family: 'Unresolved logical mount',
      provider_origin: 'proxy_unknown',
      reason_short: 'The logical role exists in the directory, but no physical model is currently mounted under llm.reasoner.',
      was_fallback: false,
      was_failover: false,
    },
    warnings: ['AICC_ROUTE_NO_CANDIDATE'],
  },
]

export interface SeedData {
  providers: ProviderView[]
  usageEvents: UsageEvent[]
  routingView: GlobalRoutingView
  routeTraces: RouteTrace[]
  localModels: LocalModel[]
}

export function getEmptySeed(): SeedData {
  return {
    providers: [],
    usageEvents: [],
    routingView: buildGlobalRoutingView(false),
    routeTraces: directoryOnlyRouteTraces,
    localModels: [],
  }
}

export function getPopulatedSeed(): SeedData {
  return {
    providers,
    usageEvents: getMockUsageEvents(),
    routingView: buildGlobalRoutingView(true),
    routeTraces,
    localModels,
  }
}

export { model }
