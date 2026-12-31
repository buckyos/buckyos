import { createCustomRulesDraft, parseProviderRulesFile, toProviderRuleOptions, type ProviderRuleOptions } from './custom_provider_rules'
import { buckyos, getActiveSessionToken } from 'buckyos'
import { isMockRuntime } from '../runtime'
import type { ModelCatalog } from '../app/ai-center/datamodel/model-catalog'
import { mockModelCatalog } from '../app/ai-center/mock/model-catalog'
import { MockDataStore } from '../app/ai-center/mock/store'
import { fetchCurrentAccount } from './account'
import { isPrivilegedUserType } from './user_type'
import { MockRoutingWorld } from '../app/ai-center/mock/routing'
import { mockUsecaseWorld } from '../app/ai-center/mock/usecases'
import type {
  AiccEvent,
  AiccEventFeed,
  DirectoryKind,
  RoutePreview,
  RoutingCommand,
  RoutingDirectory,
  RoutingState,
  RoutingWorkspace,
} from '../app/ai-center/datamodel/routing'
import { normalizeFinanceTotals } from '../app/ai-center/datamodel/transforms'
import { toUsecaseRequirement, type UsecaseCoverageChange } from '../app/ai-center/datamodel/usecases'
import { toAiccRpcCallOptions } from './aicc_rpc_options'
import {
  MockMetadataFeed,
  toMetadataFeedCheckNow,
  toMetadataFeedStatus,
  toMetadataItemsList,
  type MetadataFeedCheckNow,
  type MetadataFeedStatus,
  type MetadataItemsList,
} from './aicc_metadata_feed'
import { parseProviderAdvancedRules, toProviderInstanceRules } from './provider_model_selection'
import type {
  AIStatus,
  FilteredProviderCapability,
  ApiNamespace,
  ApiType,
  KnownProviderProfile,
  LocalModel,
  LogicalNode,
  LogicalRouteItem,
  ModelHealthStatus,
  ModelMetadata,
  PricingMode,
  ProviderConfig,
  ProviderProbeResult,
  ProviderProbeStatus,
  ProviderProtocolAdapter,
  ProviderSetupCatalog,
  ProviderRuntimeType,
  ProviderSetupGroup,
  ProviderStatus,
  ProviderType,
  ProviderUpstream,
  ProviderView,
  RouteFallback,
  RouteTrace,
  SelectableInventoryModel,
  RoutePolicy,
  SchedulerProfile,
  GlobalRoutingView,
  StoreSnapshot,
  UsageSummary,
  UsageTrendPoint,
  ValidationResult,
  WizardDraft,
} from '../app/ai-center/mock/types'

export type {
  AIStatus,
  ApiNamespace,
  ApiType,
  AuthStatus,
  KnownProviderProfile,
  LocalModel,
  LogicalNode,
  ModelMetadata,
  ProviderView,
  ProtocolClientOption,
  ProviderClientCredential,
  ProviderProbeClient,
  ProviderProbeResult,
  ProviderProbeStatus,
  ProviderProtocolAdapter,
  ProviderSetupCatalog,
  ProviderType,
  ProviderUpstream,
  RoutePolicy,
  SelectableInventoryModel,
  RouteTrace,
  GlobalRoutingView,
  StoreSnapshot,
  UsageEvent,
  UsageSummary,
  UsageTrendPoint,
  ValidationResult,
  WizardDraft,
} from '../app/ai-center/mock/types'

const EMPTY_USAGE_SUMMARY: UsageSummary = {
  total_tokens: 0,
  total_requests: 0,
  finance_totals: [],
  finance_complete: true,
  credit_total: '0',
  credit_complete: true,
  today_tokens: 0,
  this_month_tokens: 0,
  by_api_namespace: {
    llm: 0,
    embedding: 0,
    decision: 0,
    rerank: 0,
    image: 0,
    vision: 0,
    audio: 0,
    video: 0,
    agent: 0,
  },
  by_provider: {},
  by_model: {},
  by_app: {},
}

const EMPTY_SNAPSHOT: StoreSnapshot = {
  providers: [],
  usageEvents: [],
  routingView: {
    logical_tree: [],
    global_exact_model_weights: {},
    provider_weights: {},
    policy: {},
  },
  routeTraces: [],
  localModels: [],
  aiStatus: {
    state: 'disabled',
    provider_count: 0,
    model_count: 0,
    default_routing_ok: false,
    health_counts: {
      available: 0,
      degraded: 0,
      unavailable: 0,
    },
    quota_warnings: 0,
    inventory_ok: false,
  },
  settingsRevision: 0,
  usecaseRequirements: {},
}

const BUILTIN_PROVIDER_NAMES: Array<[ProviderType, string, string, string, string[]?]> = [
  ['sn', 'SN Router', 'https://sn.buckyos.ai/api/v1/ai', 'openai-responses', ['openai-chat-completions', 'openai-embeddings', 'openai-images', 'openai-audio', 'openai-videos']],
  ['openai', 'OpenAI', 'https://api.openai.com/v1', 'openai-responses', ['openai-embeddings', 'openai-images', 'openai-audio', 'openai-videos']],
  ['claude', 'Anthropic Claude', 'https://api.anthropic.com/v1', 'claude-messages'],
  ['gemini', 'Google Gemini', 'https://generativelanguage.googleapis.com/v1beta', 'gemini-interactions', ['gemini-generate-content']],
  ['fal', 'fal', 'https://queue.fal.run', 'fal-queue'],
  ['openrouter', 'OpenRouter', 'https://openrouter.ai/api/v1', 'openrouter-responses', ['openai-chat-completions', 'openai-embeddings', 'openai-audio', 'rerank', 'openrouter-native']],
  ['minimax', 'MiniMax', 'https://api.minimax.io/anthropic', 'legacy-claude-messages', ['minimax-media']],
  ['kimi', 'Moonshot Kimi', 'https://api.moonshot.ai/v1', 'legacy-openai-chat-completions'],
  ['glm', 'Z.ai GLM', 'https://api.z.ai/api/paas/v4', 'legacy-openai-chat-completions', ['openai-embeddings', 'openai-images', 'openai-audio', 'glm-video']],
  ['deepseek', 'DeepSeek', 'https://api.deepseek.com', 'openai-responses'],
  ['doubao', 'Doubao (Volcengine Ark Standard Account)', 'https://ark.cn-beijing.volces.com/api/v3', 'openai-responses', ['doubao-media', 'doubao-speech']],
  ['doubao-speech', 'Doubao Speech (Volcengine Doubao Voice)', 'https://openspeech.bytedance.com/api/v3/tts', 'doubao-speech'],
  ['doubao-agent-plan', 'Doubao (Volcengine Ark Agent Plan)', 'https://ark.cn-beijing.volces.com/api/plan/v3', 'openai-responses', ['doubao-media', 'doubao-speech']],
  ['bailian', '阿里云百炼', 'https://{workspace}.{region}.maas.aliyuncs.com/compatible-mode/v1', 'bailian-responses', ['legacy-openai-chat-completions', 'bailian-media']],
  ['zone-aicc', 'BuckyOS AICC', 'https://<zone>/kapi/aicc', 'aicc-krpc'],
  ['buckyos-local', 'BuckyOS local models', 'http://127.0.0.1:3180/kapi/local-models/v1', 'openai-chat-completions', ['openai-embeddings', 'rerank']],
  ['litellm', 'LiteLLM Proxy', 'http://127.0.0.1:4000/v1', 'openai-responses', ['openai-chat-completions', 'claude-messages', 'openai-embeddings', 'openai-images', 'openai-audio']],
  ['cliproxyapi', 'CLIProxyAPI', 'http://127.0.0.1:8317/v1', 'openai-responses', ['legacy-openai-chat-completions', 'claude-messages', 'gemini-generate-content']],
  ['lmstudio', 'LM Studio', 'http://127.0.0.1:1234/v1', 'legacy-openai-chat-completions', ['openai-embeddings']],
  ['ollama', 'Ollama', 'http://127.0.0.1:11434/v1', 'legacy-openai-chat-completions', ['openai-embeddings']],
  ['llama-cpp', 'llama.cpp (llama-server)', 'http://127.0.0.1:8080/v1', 'legacy-openai-chat-completions', ['openai-embeddings']],
  ['vllm', 'vLLM', 'http://127.0.0.1:8000/v1', 'legacy-openai-chat-completions', ['openai-embeddings']],
  ['sglang', 'SGLang', 'http://127.0.0.1:30000/v1', 'legacy-openai-chat-completions', ['openai-embeddings']],
  ['localai', 'LocalAI', 'http://127.0.0.1:8080/v1', 'legacy-openai-chat-completions', ['openai-embeddings']],
  ['xinference', 'Xinference', 'http://127.0.0.1:9997/v1', 'legacy-openai-chat-completions', ['openai-embeddings']],
]

/** Self-hosted software and gateways (`ui_hints.category: "gateway"`); their key is optional. */
const MOCK_GATEWAY_DESCRIPTIONS: Record<string, string> = {
  litellm: 'LiteLLM proxy. Model aliases are matched through /model/info; only prices the administrator configured are used.',
  cliproxyapi: 'CLIProxyAPI. Claude models use Messages and Gemini models use generateContent; other models use Responses.',
  lmstudio: 'LM Studio local server. Models that are not loaded are loaded on demand.',
  ollama: "Ollama. The context window shown is the model's limit; the server actually uses its num_ctx setting.",
  'llama-cpp': 'llama.cpp llama-server. A model file name that does not match the catalog can be mapped in the Provider rules.',
  vllm: 'vLLM OpenAI-compatible server.',
  sglang: 'SGLang OpenAI-compatible server.',
  localai: 'LocalAI OpenAI-compatible server.',
  xinference: 'Xorbits Inference OpenAI-compatible server.',
}

const PROVIDER_INFLUENCE_ORDER = new Map<ProviderType, number>(
  BUILTIN_PROVIDER_NAMES.map(([profile], index) => [profile, index]),
)

const MOCK_DOUBAO_SPEECH_MODELS: SelectableInventoryModel[] = [
  { id: 'doubao-seed-tts-2.0', label: 'Doubao Speech Synthesis 2.0' },
  { id: 'doubao-seed-icl-2.0', label: 'Doubao Voice Clone 2.0' },
]

function doubaoSetupGroup(provider_profile_id: ProviderType): ProviderSetupGroup {
  const account = provider_profile_id === 'doubao-agent-plan'
    ? { account_type: 'agent_plan', account_type_label: 'Agent Plan', default: false }
    : provider_profile_id === 'doubao-speech'
      ? { account_type: 'speech', account_type_label: 'Doubao Speech', default: false }
      : { account_type: 'standard', account_type_label: 'Standard account', default: true }
  return { id: 'doubao', display_name: 'Doubao (Volcengine Ark)', ...account }
}

function isDoubaoProfile(provider_profile_id: ProviderType): boolean {
  return provider_profile_id === 'doubao'
    || provider_profile_id === 'doubao-speech'
    || provider_profile_id === 'doubao-agent-plan'
}

const MOCK_PROVIDER_SETUP_CATALOG: ProviderSetupCatalog = {
  generation: 1,
  providers: BUILTIN_PROVIDER_NAMES.map(([provider_profile_id, display_name, base_url, protocol_adapter_id, extra_protocol_adapters = []]) => ({
    provider_profile_id,
    display_name,
    base_url,
    region_base_urls: provider_profile_id === 'openrouter'
      ? {
        global: 'https://openrouter.ai/api/v1',
        us: 'https://us.openrouter.ai/api/v1',
        eu: 'https://eu.openrouter.ai/api/v1',
      }
      : {} as Record<string, string>,
    operation_base_urls: provider_profile_id === 'doubao-agent-plan'
      ? {
        'ark.images.generate': 'https://ark.cn-beijing.volces.com/api/plan/v3',
        'ark.contents.generate': 'https://ark.cn-beijing.volces.com/api/plan/v3',
        'tts.unidirectional': 'https://openspeech.bytedance.com/api/v3/plan/tts',
      } as Record<string, string>
      : provider_profile_id === 'doubao-speech'
        ? {
          'tts.unidirectional': 'https://openspeech.bytedance.com/api/v3/tts',
        } as Record<string, string>
      : provider_profile_id === 'doubao'
        ? {
          'ark.images.generate': 'https://ark.cn-beijing.volces.com/api/v3',
          'ark.contents.generate': 'https://ark.cn-beijing.volces.com/api/v3',
        } as Record<string, string>
      : undefined,
    protocol_adapter_id,
    extra_protocol_adapters,
    discovery_behavior_id: provider_profile_id === 'doubao-speech' || provider_profile_id === 'fal'
      ? 'catalog-only'
      : provider_profile_id === 'zone-aicc' ? 'aicc-models' : `${provider_profile_id}-models`,
    provider_rules_id: provider_profile_id,
    rules_catalog: {
      format: 'buckyos.aicc.provider-rules-catalog', schema_version: 1, schema_revision: 1,
      provider_profile_id, models: [], patterns: [{ match: '*',
        ...(provider_profile_id === 'openrouter' ? { operations: { llm: 'responses.create' } } : {}),
      }],
      model_driver_overrides: provider_profile_id === 'deepseek'
        ? { 'deepseek-flash': 'deepseek/deepseek-v4.1-flash' } : {},
    },
    model_driver_overrides: provider_profile_id === 'deepseek'
      ? { 'deepseek-flash': 'deepseek/deepseek-v4.1-flash' }
      : {} as Record<string, string>,
    ui_hints: isDoubaoProfile(provider_profile_id)
      ? {
        setup_group: doubaoSetupGroup(provider_profile_id),
        ...(provider_profile_id === 'doubao-speech'
          ? { selectable_inventory_models: MOCK_DOUBAO_SPEECH_MODELS }
          : {}),
      }
      : MOCK_GATEWAY_DESCRIPTIONS[provider_profile_id]
        ? { category: 'gateway', description: MOCK_GATEWAY_DESCRIPTIONS[provider_profile_id], credential: { kind: 'bearer', required: false } }
        : {},
    category: MOCK_GATEWAY_DESCRIPTIONS[provider_profile_id] ? 'gateway' : undefined,
    description: MOCK_GATEWAY_DESCRIPTIONS[provider_profile_id],
    credential_optional: Boolean(MOCK_GATEWAY_DESCRIPTIONS[provider_profile_id]),
    setup_group: isDoubaoProfile(provider_profile_id) ? doubaoSetupGroup(provider_profile_id) : undefined,
    endpoint_hints: provider_profile_id === 'openrouter'
      ? {
        global: { label: 'Global' },
        us: { label: 'United States', description: 'OpenRouter Business or Enterprise plan required.' },
        eu: { label: 'European Union', description: 'OpenRouter Business or Enterprise plan required.' },
      }
      : {} as KnownProviderProfile['endpoint_hints'],
    connection_fields: provider_profile_id === 'bailian'
      ? {
        region: { mode: 'optional', default_value: 'cn-beijing', allowed_values: ['cn-beijing', 'ap-southeast-1', 'us-east-1', 'eu-central-1', 'ap-northeast-1'] },
        workspace: { mode: 'required', allowed_values: [] },
      }
      : provider_profile_id === 'openrouter'
        ? {
          region: { mode: 'optional', default_value: 'global', allowed_values: ['global', 'us', 'eu'] },
          policy_region: { mode: 'optional', default_value: 'unknown', allowed_values: ['unknown', 'cn', 'us', 'eu', 'other'] },
        }
        : provider_profile_id === 'glm' || provider_profile_id === 'minimax'
        ? { region: { mode: 'optional', default_value: 'global', allowed_values: ['global', 'china'] } }
        : provider_profile_id === 'doubao' || provider_profile_id === 'doubao-agent-plan'
          ? { policy_region: { mode: 'optional', default_value: 'unknown', allowed_values: ['unknown', 'cn', 'other'] } }
          : {},
  })),
  protocol_clients: [
    ['openai', 'legacy-openai-chat-completions', '{base}'],
    ['openai', 'openai-chat-completions', '{base}'],
    ['openai', 'openai-responses', '{base}'],
    ['claude', 'legacy-claude-messages', '{base}'],
    ['claude', 'claude-messages', '{base}'],
    ['gemini', 'gemini-generate-content', '{base}'],
    ['openai', 'openai-embeddings', '{base}'],
    ['openai', 'openai-images', '{base}'],
    ['openai', 'openai-audio', '{base}'],
    ['openai', 'openai-videos', '{base}'],
  ].map(([protocol_family_id, protocol_adapter_id, default_base_url]) => ({
    protocol_family_id, protocol_adapter_id, default_base_url, display_name: protocolClientLabel(protocol_adapter_id),
  })),
}

type Listener = () => void

type RawRecord = Record<string, unknown>

interface AiccRpcClient {
  call(
    method: string,
    params: Record<string, unknown>,
    options?: { sessionToken?: string | null },
  ): Promise<unknown>
}

interface AccountInfo {
  session_token?: unknown
}

interface RawModelDirectory {
  models?: RawModelMetadata[]
  directory?: Record<string, RawLogicalRouteItem[]>
  logical_definitions?: RawLogicalDefinition[]
  routing_settings?: RawRoutingSettings
  aliases?: unknown[]
}

interface RawModelMetadata {
  provider_instance_name?: unknown
  provider_profile_id?: unknown
  protocol_adapter_id?: unknown
  model_driver_id?: unknown
  origin_model_id?: unknown
  provider_model_id?: unknown
  provider_options?: unknown
  exact_model?: unknown
  variant?: unknown
  parameter_scale?: unknown
  api_types?: unknown
  logical_mounts?: unknown
  capabilities?: unknown
  attributes?: unknown
  pricing?: unknown
  health?: unknown
}

interface RawLogicalRouteItem {
  name?: unknown
  target?: unknown
  weight?: unknown
  default_weight?: unknown
  source?: unknown
  weight_source?: unknown
}

interface RawLogicalDefinition {
  path?: unknown
  kind?: unknown
  api_type?: unknown
  min_line?: unknown
  only_models?: unknown
  route_policy?: unknown
  scheduler_profile?: unknown
}

interface RawRoutingSettings {
  global_exact_model_weights?: unknown
  provider_weights?: unknown
  policy?: unknown
  revision?: unknown
}

interface RawUsageAggregate {
  total_requests?: unknown
  input_tokens?: unknown
  output_tokens?: unknown
  total_tokens?: unknown
  request_units?: unknown
  finance_amount?: unknown
  finance_totals?: unknown[]
  finance_complete?: unknown
  credit_total?: unknown
  credit_complete?: unknown
}

interface RawProviderInstanceView {
  discovered_model_ids?: unknown
  rules_catalog?: unknown
  resolved_model_rules?: unknown
  provider_rules_id?: unknown
  instance_rules?: unknown
  provider_instance_name?: unknown
  provider_type?: unknown
  provider_profile_id?: unknown
  protocol_adapter_id?: unknown
  protocol_adapters?: unknown
  base_url?: unknown
  enabled?: unknown
  auth?: unknown
  inventory?: unknown
  health?: unknown
  marked_faulty?: unknown
  upstream?: unknown
}

interface RawProviderListResponse {
  providers?: RawProviderInstanceView[]
  settings_revision?: unknown
  inventory_revision?: unknown
}

interface RawProviderCatalogResponse {
  generation?: unknown
  providers?: unknown[]
}

interface RawProtocolAdapterListResponse {
  adapters?: unknown[]
}

interface RawUsageGroupedRow {
  group?: Record<string, unknown>
  aggregate?: RawUsageAggregate
}

interface RawUsageBucketedRow {
  bucket_start_ms?: unknown
  group?: Record<string, unknown>
  aggregate?: RawUsageAggregate
}

interface RawUsageEvent {
  event_id?: unknown
  tenant_id?: unknown
  user_id?: unknown
  caller_app_id?: unknown
  task_id?: unknown
  capability?: unknown
  request_model?: unknown
  provider_instance_name?: unknown
  provider_model?: unknown
  input_tokens?: unknown
  output_tokens?: unknown
  total_tokens?: unknown
  request_units?: unknown
  finance_snapshot_json?: unknown
  credit?: unknown
  credit_status?: unknown
  subjects?: unknown
  fallback_from?: unknown
  created_at_ms?: unknown
}

interface RawUsageQueryResponse {
  total?: RawUsageAggregate
  grouped?: RawUsageGroupedRow[]
  next_group_offset?: unknown
  total_count?: unknown
  buckets?: RawUsageBucketedRow[]
  events?: RawUsageEvent[]
  execution_states?: Record<string, unknown>
  next_cursor?: unknown
}

interface RawTraceQueryResponse {
  traces?: unknown[]
  next_cursor?: unknown
  total_count?: unknown
}

interface AiccDataProvider {
  fetchSnapshot(): Promise<StoreSnapshot>
  fetchProviderSetupCatalog(): Promise<ProviderSetupCatalog>
  fetchProviderRuleOptions(): Promise<ProviderRuleOptions>
  previewProviderRules(provider: ProviderView, catalog: Record<string, unknown>, modelIds: string[]): Promise<Record<string, Record<string, unknown>>>
  fetchModelCatalog(): Promise<ModelCatalog>
  addProvider(draft: WizardDraft): Promise<void>
  deleteProvider(id: string): Promise<void>
  refreshProviderModels(id: string): Promise<void>
  updateProviderKey(provider: ProviderView, apiKey: string): Promise<void>
  updateProviderRules(provider: ProviderView, draft: Partial<WizardDraft>): Promise<void>
  setProviderEnabled(instance: string, enabled: boolean, revision?: number): Promise<void>
  setProviderMarkedFaulty(provider: ProviderView, marked: boolean): Promise<void>
  setProviderWeight(providerInstanceName: string, weight: number): Promise<void>
  validateConnection(draft: WizardDraft): Promise<ValidationResult>
  probeProvider(baseUrl: string, apiKey: string): Promise<ProviderProbeResult>
  getUsageSummary(): UsageSummary
  getUsageTrend(granularity?: string): UsageTrendPoint[]
  queryUsageTotals(scope: UsageScope): Promise<UsageTotals>
  queryUsageBreakdown(scope: UsageScope, dimension: UsageBreakdownDimension, page: UsageBreakdownPageQuery): Promise<UsageBreakdownPage>
  queryUsageFilteredTotal(params: UsageFilteredTotalQuery): Promise<UsageAmount>
  queryUsageEvents(params: UsageEventsQuery): Promise<UsageEventsPage>
  fetchRoutingWorkspace(view?: string): Promise<RoutingWorkspace>
  getRoutingState(): Promise<RoutingState>
  previewRoute(path: string, view?: string): Promise<RoutePreview>
  saveRoutingCommands(commands: RoutingCommand[], expectedRevision: number): Promise<RoutingState>
  listEvents(limit: number): Promise<AiccEventFeed>
  queryRouteTraces(params: RouteTracesQuery): Promise<RouteTracesPage>
  getMetadataFeedStatus(): Promise<MetadataFeedStatus>
  checkMetadataFeedNow(): Promise<MetadataFeedCheckNow>
  listMetadataItems(): Promise<MetadataItemsList>
}

export interface AICCMgr {
  subscribe(listener: Listener): () => void
  getSnapshot(): StoreSnapshot
  getSnapshotVersion(): number
  notifyPolicyChanged(): void
  refresh(): Promise<void>
  fetchProviderSetupCatalog(): Promise<ProviderSetupCatalog>
  fetchProviderRuleOptions(): Promise<ProviderRuleOptions>
  previewProviderRules(provider: ProviderView, catalog: Record<string, unknown>, modelIds: string[]): Promise<Record<string, Record<string, unknown>>>
  fetchModelCatalog(): Promise<ModelCatalog>
  getUsageSummary(): UsageSummary
  getUsageTrend(granularity?: string): UsageTrendPoint[]
  queryUsageTotals(scope: UsageScope): Promise<UsageTotals>
  queryUsageBreakdown(scope: UsageScope, dimension: UsageBreakdownDimension, page: UsageBreakdownPageQuery): Promise<UsageBreakdownPage>
  queryUsageFilteredTotal(params: UsageFilteredTotalQuery): Promise<UsageAmount>
  addProvider(draft: WizardDraft): Promise<ProviderView>
  deleteProvider(id: string): Promise<void>
  refreshProviderModels(id: string): Promise<void>
  updateProviderKey(provider: ProviderView, apiKey: string): Promise<void>
  updateProviderRules(provider: ProviderView, draft: Partial<WizardDraft>): Promise<void>
  setProviderEnabled(provider: ProviderView, enabled: boolean): Promise<void>
  setProviderMarkedFaulty(provider: ProviderView, marked: boolean): Promise<void>
  setProviderRoutingWeight(providerInstanceName: string, weight: number): Promise<void>
  validateConnection(draft: WizardDraft): Promise<ValidationResult>
  /** `provider.probe`: which protocol clients the endpoint serves; nothing is stored. */
  probeProvider(baseUrl: string, apiKey: string): Promise<ProviderProbeResult>
  queryUsageEvents(params: UsageEventsQuery): Promise<UsageEventsPage>
  fetchRoutingWorkspace(view?: string): Promise<RoutingWorkspace>
  getRoutingState(): Promise<RoutingState>
  previewRoute(path: string, view?: string): Promise<RoutePreview>
  saveRoutingCommands(commands: RoutingCommand[], expectedRevision: number): Promise<RoutingState>
  listEvents(limit: number): Promise<AiccEventFeed>
  queryRouteTraces(params: RouteTracesQuery): Promise<RouteTracesPage>
  getMetadataFeedStatus(): Promise<MetadataFeedStatus>
  checkMetadataFeedNow(): Promise<MetadataFeedCheckNow>
  listMetadataItems(): Promise<MetadataItemsList>
}

export type { MetadataFeedCheckNow, MetadataFeedStatus, MetadataItemsList } from './aicc_metadata_feed'

export interface UsageTimeRange {
  startTimeMs: number
  endTimeMs: number
}

export interface UsageScope {
  zoneWide?: boolean
  userId?: string
}

/** Requests, tokens and charges of a set of usage events. */
export interface UsageAmount {
  total_tokens: number
  total_requests: number
  finance_totals: UsageSummary['finance_totals']
  finance_complete: boolean
  credit_total: string
  credit_complete: boolean
}

/** The usage of a scope over the last 30 days, with today, this month and the daily trend. */
export interface UsageTotals extends UsageAmount {
  today_tokens: number
  this_month_tokens: number
  trend: UsageTrendPoint[]
}

/**
 * What a usage breakdown groups by over the last 30 days: Provider instance, exact model, App, API type
 * (namespace), user, and `type:*` / `group:*` subject (the user's groups at the time of each call;
 * Zone-wide, administrators only).
 */
export type UsageBreakdownDimension = 'provider' | 'model' | 'app' | 'apiType' | 'user' | 'group'

export interface UsageBreakdownRow extends UsageAmount {
  key: string
}

/** Rows come largest first; `offset` is the previous page's `nextOffset`. */
export interface UsageBreakdownPageQuery {
  limit: number
  offset?: number
}

export interface UsageBreakdownPage {
  rows: UsageBreakdownRow[]
  /** Absent when no more rows remain. */
  nextOffset?: number
}

export interface UsageFilteredTotalQuery {
  timeRange: UsageTimeRange
  scope?: UsageScope
  filters?: UsageEventsQuery['filters']
}

export interface UsageEventsQuery {
  timeRange: UsageTimeRange
  scope?: UsageScope
  filters?: {
    providerModels?: string[]
    providerModelQuery?: string
    providerInstanceNames?: string[]
    providerInstanceQuery?: string
    appIds?: string[]
    appQuery?: string
    /** Only calls served by a usecase's "when unavailable" policy. */
    fallbackOnly?: boolean
  }
  cursor?: string
  limit: number
}

export interface UsageEventsPage {
  events: StoreSnapshot['usageEvents']
  totalRequests: number
  nextCursor?: string
}

export interface RouteTracesQuery {
  cursor?: string
  limit: number
  taskIds?: string[]
  requestIds?: string[]
  timeRange?: UsageTimeRange
  query?: string
  outcome?: 'fallback' | 'failed' | 'warning'
  apiTypes?: string[]
  providerInstanceNames?: string[]
  selectedExactModels?: string[]
  schedulerProfiles?: string[]
}

export interface RouteTracesPage {
  traces: RouteTrace[]
  nextCursor?: string
  totalCount?: number
}

export class SettingsRevisionConflictError extends Error {
  readonly expectedRevision?: number
  readonly actualRevision?: number

  constructor(expectedRevision?: number, actualRevision?: number) {
    super('settings_revision_conflict')
    this.name = 'SettingsRevisionConflictError'
    this.expectedRevision = expectedRevision
    this.actualRevision = actualRevision
  }
}

export function isSettingsRevisionConflict(error: unknown): error is SettingsRevisionConflictError {
  return error instanceof SettingsRevisionConflictError
    || parseSettingsConflict(error) !== null
    // The mock routing world throws a plain Error.
    || (error instanceof Error && error.message === 'settings_revision_conflict')
}

export class AICCModelStore implements AICCMgr {
  private readonly provider: AiccDataProvider
  private snapshot: StoreSnapshot
  private snapshotVersion = 0
  private refreshSeq = 0
  private listeners = new Set<Listener>()

  constructor(provider: AiccDataProvider, initialSnapshot = EMPTY_SNAPSHOT) {
    this.provider = provider
    this.snapshot = initialSnapshot
  }

  subscribe = (listener: Listener): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  getSnapshot = (): StoreSnapshot => this.snapshot

  getSnapshotVersion = (): number => this.snapshotVersion

  /** Effective policy reads use this revision even when the Provider inventory is unchanged. */
  notifyPolicyChanged() {
    this.snapshotVersion++
    this.emit()
  }

  async refresh(): Promise<void> {
    const seq = ++this.refreshSeq
    const next = await this.provider.fetchSnapshot()
    // A newer refresh started while this one was in flight; drop the stale result.
    if (seq !== this.refreshSeq) return
    this.snapshot = next
    this.snapshotVersion++
    this.emit()
  }

  fetchModelCatalog(): Promise<ModelCatalog> {
    return this.provider.fetchModelCatalog()
  }

  fetchProviderSetupCatalog(): Promise<ProviderSetupCatalog> {
    return this.provider.fetchProviderSetupCatalog()
  }

  previewProviderRules(provider: ProviderView, catalog: Record<string, unknown>, modelIds: string[]): Promise<Record<string, Record<string, unknown>>> {
    return this.provider.previewProviderRules(provider, catalog, modelIds)
  }

  fetchProviderRuleOptions(): Promise<ProviderRuleOptions> {
    return this.provider.fetchProviderRuleOptions()
  }

  getUsageSummary(): UsageSummary {
    return this.provider.getUsageSummary()
  }

  getUsageTrend(granularity = 'day'): UsageTrendPoint[] {
    return this.provider.getUsageTrend(granularity)
  }

  queryUsageTotals(scope: UsageScope): Promise<UsageTotals> {
    return this.provider.queryUsageTotals(scope)
  }

  queryUsageBreakdown(scope: UsageScope, dimension: UsageBreakdownDimension, page: UsageBreakdownPageQuery): Promise<UsageBreakdownPage> {
    return this.provider.queryUsageBreakdown(scope, dimension, page)
  }

  queryUsageFilteredTotal(params: UsageFilteredTotalQuery): Promise<UsageAmount> {
    return this.provider.queryUsageFilteredTotal(params)
  }

  async addProvider(draft: WizardDraft): Promise<ProviderView> {
    const nextDraft = withProviderInstanceName(draft, this.snapshot)
    await this.provider.addProvider(nextDraft)
    const providerInstanceName = nextDraft.provider_instance_name
    for (let attempt = 0; attempt < 5; attempt += 1) {
      await this.refresh()
      const provider = this.snapshot.providers.find((item) =>
        item.config.provider_instance_name === providerInstanceName,
      )
      if (provider) {
        return provider
      }
      await delay(250)
    }
    throw new Error('aicc.provider_add_not_reflected')
  }

  async deleteProvider(id: string): Promise<void> {
    await this.provider.deleteProvider(id)
    await this.refresh()
  }

  async refreshProviderModels(id: string): Promise<void> {
    await this.provider.refreshProviderModels(id)
    await this.refresh()
  }

  async updateProviderRules(provider: ProviderView, draft: Partial<WizardDraft>): Promise<void> {
    try {
      await this.provider.updateProviderRules(provider, draft)
    } catch (error) {
      if (isSettingsRevisionConflict(error)) await this.refresh()
      throw error
    }
    await this.refresh()
  }

  async updateProviderKey(provider: ProviderView, apiKey: string): Promise<void> {
    try {
      await this.provider.updateProviderKey(provider, apiKey)
    } catch (error) {
      if (isSettingsRevisionConflict(error)) await this.refresh()
      throw error
    }
    await this.refresh()
  }

  async setProviderEnabled(provider: ProviderView, enabled: boolean): Promise<void> {
    try {
      await this.provider.setProviderEnabled(provider.config.provider_instance_name, enabled)
    } catch (error) {
      if (isSettingsRevisionConflict(error)) await this.refresh()
      throw error
    }
    await this.refresh()
  }

  async setProviderMarkedFaulty(provider: ProviderView, marked: boolean): Promise<void> {
    try {
      await this.provider.setProviderMarkedFaulty(provider, marked)
    } catch (error) {
      if (isSettingsRevisionConflict(error)) await this.refresh()
      throw error
    }
    await this.refresh()
  }

  async setProviderRoutingWeight(providerInstanceName: string, weight: number): Promise<void> {
    try {
      await this.provider.setProviderWeight(providerInstanceName, weight)
    } catch (error) {
      if (isSettingsRevisionConflict(error)) await this.refresh()
      throw error
    }
    await this.refresh()
  }

  validateConnection(draft: WizardDraft): Promise<ValidationResult> {
    return this.provider.validateConnection(draft)
  }

  probeProvider(baseUrl: string, apiKey: string): Promise<ProviderProbeResult> {
    return this.provider.probeProvider(baseUrl, apiKey)
  }

  queryUsageEvents(params: UsageEventsQuery): Promise<UsageEventsPage> {
    return this.provider.queryUsageEvents(params)
  }

  fetchRoutingWorkspace(view?: string): Promise<RoutingWorkspace> {
    return this.provider.fetchRoutingWorkspace(view)
  }

  getRoutingState(): Promise<RoutingState> {
    return this.provider.getRoutingState()
  }

  previewRoute(path: string, view?: string): Promise<RoutePreview> {
    return this.provider.previewRoute(path, view)
  }

  async saveRoutingCommands(commands: RoutingCommand[], expectedRevision: number): Promise<RoutingState> {
    try {
      const state = await this.provider.saveRoutingCommands(commands, expectedRevision)
      this.snapshotVersion++
      this.emit()
      return state
    } catch (error) {
      if (isSettingsRevisionConflict(error)) await this.refresh()
      throw error
    }
  }

  listEvents(limit: number): Promise<AiccEventFeed> {
    return this.provider.listEvents(limit)
  }

  queryRouteTraces(params: RouteTracesQuery): Promise<RouteTracesPage> {
    return this.provider.queryRouteTraces(params)
  }

  getMetadataFeedStatus(): Promise<MetadataFeedStatus> {
    return this.provider.getMetadataFeedStatus()
  }

  checkMetadataFeedNow(): Promise<MetadataFeedCheckNow> {
    return this.provider.checkMetadataFeedNow()
  }

  listMetadataItems(): Promise<MetadataItemsList> {
    return this.provider.listMetadataItems()
  }

  private emit() {
    this.listeners.forEach((listener) => listener())
  }
}

let desktopMock: MockAiccProvider | undefined

function mockAiccProvider() {
  return desktopMock ??= new MockAiccProvider()
}

export function createAICCMgr(options: { useMock?: boolean } = {}): AICCMgr {
  const useMock = options.useMock ?? isMockRuntime()
  if (useMock) {
    const provider = options.useMock ? new MockAiccProvider() : mockAiccProvider()
    return new AICCModelStore(provider, provider.fetchSnapshotSync())
  }
  return new AICCModelStore(new BuckyOSAiccProvider())
}

class MockAiccProvider implements AiccDataProvider {
  private readonly store = new MockDataStore()
  private readonly routing = new MockRoutingWorld()

  constructor() {
    mockUsecaseWorld().connect(
      (level, kind, message, details) => this.routing.record(level, kind, message, details),
      (snapshot) => this.routing.adjustedUsecaseModels(snapshot),
    )
    if (this.store.getSnapshot().providers.length > 0) {
      this.routing.record('warning', 'unavailable_fallback', 'claude-sonnet-4.5@anthropic-work was unavailable; gpt-5.1@openai-main served the request', {
        from: 'claude-sonnet-4.5@anthropic-work', to: 'gpt-5.1@openai-main', policy: 'next_model', reason: 'upstream returned 503', usecase: 'llm.code',
      })
    }
  }

  private readonly metadataFeed = new MockMetadataFeed()

  fetchSnapshotSync(): StoreSnapshot {
    return this.store.getSnapshot()
  }

  async fetchSnapshot(): Promise<StoreSnapshot> {
    return this.store.getSnapshot()
  }

  async fetchModelCatalog(): Promise<ModelCatalog> {
    const snapshot = this.store.getSnapshot()
    const catalog = await mockModelCatalog(snapshot)
    return { ...catalog, usecaseRequirements: snapshot.usecaseRequirements }
  }

  async previewProviderRules(_provider: ProviderView, catalog: Record<string, unknown>, modelIds: string[]): Promise<Record<string, Record<string, unknown>>> {
    const metadata = await this.fetchProviderRuleOptions()
    const aliases = asRecord(catalog.model_driver_overrides)
    const wildcard = (Array.isArray(catalog.patterns) ? catalog.patterns : []).map(asRecord).find((rule) => rule.match === '*')
    return Object.fromEntries(modelIds.map((id) => {
      const model = metadata.models.find((model) => model.target === (aliases[id] ?? id) || model.id === id)
      const rule = (Array.isArray(catalog.models) ? catalog.models : []).map(asRecord).find((rule) => rule.id === id) ?? wildcard
      return [id, { rule, variants: (Array.isArray(catalog.variants) ? catalog.variants : []).map(asRecord).filter((variant) => asRecord(variant.match).provider_model_id === id),
        model_driver: model?.driver, origin_model_id: model?.id,
        model_metadata: model ? { api_types: model.apiTypes, llm: { supported_efforts: model.efforts }, direct_only: model.directOnly } : undefined,
      }]
    }))
  }

  async fetchProviderRuleOptions(): Promise<ProviderRuleOptions> {
    const [catalog, routing] = await Promise.all([this.fetchModelCatalog(), this.fetchRoutingWorkspace()])
    const adapter = (id: string, defaults: Record<string, string>) => ({
      protocol_adapter_id: id, default_operations: defaults,
      operations: Object.entries(defaults).map(([api_type, operation_id]) => ({ operation_id, api_types: [api_type] })),
    })
    return toProviderRuleOptions(catalog, routing.directories, [
      adapter('openai-responses', { llm: 'responses.create' }),
      adapter('openai-chat-completions', { llm: 'chat.completions.create' }),
      adapter('openai-embeddings', { 'embedding.text': 'embeddings.create' }),
      adapter('openai-images', { 'image.txt2img': 'images.generate' }),
      adapter('claude-messages', { llm: 'messages.create' }),
      adapter('gemini-generate-content', { llm: 'models.generateContent' }),
    ])
  }

  async fetchProviderSetupCatalog(): Promise<ProviderSetupCatalog> {
    return MOCK_PROVIDER_SETUP_CATALOG
  }

  async addProvider(draft: WizardDraft): Promise<void> {
    this.store.addProvider(draft)
  }

  async deleteProvider(id: string): Promise<void> {
    this.store.deleteProvider(id)
  }

  async refreshProviderModels(): Promise<void> {
    this.store.refreshProviderModels()
  }

  async updateProviderRules(provider: ProviderView, draft: Partial<WizardDraft>): Promise<void> {
    this.store.updateProviderRules(provider.config.id, draft)
  }

  async updateProviderKey(provider: ProviderView): Promise<void> {
    this.store.updateProviderKey(provider.config.id)
  }

  async setProviderEnabled(instance: string, enabled: boolean, revision?: number): Promise<void> {
    const snapshot = this.store.getSnapshot()
    if (revision !== undefined && snapshot.settingsRevision !== revision) throw new Error('settings_revision_conflict')
    const provider = snapshot.providers.find(item => item.config.provider_instance_name === instance)
    if (!provider) throw new Error('provider_not_found')
    this.store.setProviderEnabled(provider.config.id, enabled)
  }

  async setProviderMarkedFaulty(provider: ProviderView, marked: boolean): Promise<void> {
    this.store.setProviderMarkedFaulty(provider.config.id, marked)
    const name = provider.config.provider_instance_name
    this.routing.record(marked ? 'warning' : 'info', marked ? 'provider_marked_faulty' : 'provider_fault_cleared',
      marked ? `${name} was marked faulty: its usecases use their unavailable policy` : `${name} is no longer marked faulty`,
      { provider_instance_name: name })
  }

  async setProviderWeight(providerInstanceName: string, weight: number): Promise<void> {
    this.store.setProviderWeight(providerInstanceName, weight)
  }

  async probeProvider(baseUrl: string, apiKey: string): Promise<ProviderProbeResult> {
    await delay(300)
    return this.store.probe(baseUrl, apiKey)
  }

  async validateConnection(draft: WizardDraft): Promise<ValidationResult> {
    const result = this.store.validateConnection(draft)
    if (!result.auth_valid || !result.base_url_reachable) return result
    const before = this.store.getSnapshot()
    const after = this.store.previewWithProvider(withProviderInstanceName(draft, before))
    return { ...result, usecase_coverage: mockUsecaseWorld().coverage(before, after) }
  }

  getUsageSummary(): UsageSummary {
    return this.store.getUsageSummary()
  }

  getUsageTrend(): UsageTrendPoint[] {
    return this.store.getUsageTrend()
  }

  private async scopedUsageEvents(scope: UsageScope): Promise<StoreSnapshot['usageEvents']> {
    const { mockCurrentAccount } = await import('./control_panel_mock')
    const account = mockCurrentAccount()
    if (!account) throw new Error('usage query requires an account')
    if (scope.zoneWide && account.user_type !== 'admin' && account.user_type !== 'root') {
      throw new Error('only an administrator may query usage of the whole Zone')
    }
    return this.store.getSnapshot().usageEvents.filter((event) =>
      (scope.zoneWide || event.tenant_id === account.user_id)
      && (!scope.userId || (event.user_id ?? event.tenant_id) === scope.userId),
    )
  }

  async queryUsageTotals(scope: UsageScope): Promise<UsageTotals> {
    const scopedEvents = await this.scopedUsageEvents(scope)
    const timeRange = localTrailingDaysRange(30)
    const events = scopedEvents.filter((event) => usageEventMatchesQuery(event, { timeRange }))
    const current = this.store.getUsageSummary(scopedEvents)
    return {
      ...this.usageAmount(events),
      today_tokens: current.today_tokens,
      this_month_tokens: current.this_month_tokens,
      trend: this.store.getUsageTrend(events),
    }
  }

  async queryUsageBreakdown(scope: UsageScope, dimension: UsageBreakdownDimension, page: UsageBreakdownPageQuery): Promise<UsageBreakdownPage> {
    const scopedEvents = await this.scopedUsageEvents(scope)
    const timeRange = localTrailingDaysRange(30)
    const events = scopedEvents.filter((event) => usageEventMatchesQuery(event, { timeRange }))
    const keysOf = dimension === 'group' ? await this.subjectsOf() : (event: StoreSnapshot['usageEvents'][number]) => [mockBreakdownKey(event, dimension)]
    const byKey = new Map<string, StoreSnapshot['usageEvents']>()
    for (const event of events) {
      for (const key of keysOf(event)) byKey.set(key, [...(byKey.get(key) ?? []), event])
    }
    const rows = [...byKey.entries()]
      .map(([key, keyEvents]) => ({ key, ...this.usageAmount(keyEvents) }))
      .sort((left, right) => right.total_tokens - left.total_tokens || right.total_requests - left.total_requests || left.key.localeCompare(right.key))
    const offset = page.offset ?? 0
    const end = offset + page.limit
    return { rows: rows.slice(offset, end), nextOffset: end < rows.length ? end : undefined }
  }

  async queryUsageFilteredTotal(params: UsageFilteredTotalQuery): Promise<UsageAmount> {
    const events = await this.scopedUsageEvents(params.scope ?? {})
    return this.usageAmount(events.filter((event) => usageEventMatchesQuery(event, params)))
  }

  private usageAmount(events: StoreSnapshot['usageEvents']): UsageAmount {
    const usage = this.store.getUsageSummary(events)
    return {
      total_tokens: usage.total_tokens,
      total_requests: usage.total_requests,
      finance_totals: usage.finance_totals,
      finance_complete: usage.finance_complete,
      credit_total: usage.credit_total,
      credit_complete: usage.credit_complete,
    }
  }

  /** Each event counts once per `type:*` / `group:*` subject of its user. */
  private async subjectsOf(): Promise<(event: StoreSnapshot['usageEvents'][number]) => string[]> {
    const { fetchUserList } = await import('./user_mgr')
    const users = (await fetchUserList()).data?.users ?? []
    const subjectsOf = new Map(users.map((user) => {
      const type = user.user_type === 'root' || user.user_type === 'admin' ? 'admin' : user.user_type === 'limited' ? 'limited' : 'user'
      return [user.user_id, [`type:${type}`, ...((user as { groups?: string[] }).groups ?? []).map((group) => `group:${group}`)]]
    }))
    return (event) => event.subjects ?? subjectsOf.get(event.user_id ?? event.tenant_id) ?? []
  }

  async queryUsageEvents(params: UsageEventsQuery): Promise<UsageEventsPage> {
    const events = await this.scopedUsageEvents(params.scope ?? {})
    const filtered = events
      .filter((event) => usageEventMatchesQuery(event, params))
      .sort((left, right) => new Date(right.timestamp).getTime() - new Date(left.timestamp).getTime())
    const cursor = Number(params.cursor ?? 0)
    const offset = Number.isFinite(cursor) && cursor > 0 ? cursor : 0
    const page = filtered.slice(offset, offset + params.limit)
    const nextOffset = offset + page.length
    return {
      events: page,
      totalRequests: filtered.length,
      nextCursor: nextOffset < filtered.length ? nextOffset.toString() : undefined,
    }
  }

  async queryRouteTraces(params: RouteTracesQuery): Promise<RouteTracesPage> {
    const traces = this.store.getSnapshot().routeTraces
      .filter((trace) => routeTraceMatchesQuery(trace, params))
    const cursor = Number(params.cursor ?? 0)
    const offset = Number.isFinite(cursor) && cursor > 0 ? cursor : 0
    const page = traces.slice(offset, offset + params.limit)
    const nextOffset = offset + page.length
    return {
      traces: page,
      nextCursor: nextOffset < traces.length ? nextOffset.toString() : undefined,
      totalCount: traces.length,
    }
  }

  private async routingRows(snapshot: StoreSnapshot, view: string) {
    const account = await fetchCurrentAccount()
    const viewer = { user_id: account?.user_id ?? 'alice', admin: account ? isPrivilegedUserType(account.user_type) : true }
    return mockUsecaseWorld().table(snapshot, viewer, { view }).rows
  }

  async fetchRoutingWorkspace(view?: string): Promise<RoutingWorkspace> {
    const snapshot = this.store.getSnapshot()
    const rows = view ? await this.routingRows(snapshot, view) : []
    return this.routing.workspace(snapshot, mockModelCatalog(snapshot), rows)
  }

  async getRoutingState(): Promise<RoutingState> {
    const snapshot = this.store.getSnapshot()
    return this.routing.routingState(snapshot, mockModelCatalog(snapshot))
  }

  async previewRoute(path: string, view?: string): Promise<RoutePreview> {
    const snapshot = this.store.getSnapshot()
    const rows = view ? await this.routingRows(snapshot, view) : []
    return this.routing.preview(snapshot, mockModelCatalog(snapshot), path, rows.find((row) => row.usecase === path))
  }

  async saveRoutingCommands(commands: RoutingCommand[], expectedRevision: number): Promise<RoutingState> {
    const snapshot = this.store.getSnapshot()
    return this.routing.save(snapshot, mockModelCatalog(snapshot), commands, expectedRevision)
  }

  async listEvents(limit: number): Promise<AiccEventFeed> {
    return this.routing.eventFeed(limit)
  }

  private providerNames(): string[] {
    return this.store.getSnapshot().providers.map((provider) => provider.config.provider_instance_name)
  }

  async getMetadataFeedStatus(): Promise<MetadataFeedStatus> {
    return this.metadataFeed.status(this.providerNames())
  }

  async checkMetadataFeedNow(): Promise<MetadataFeedCheckNow> {
    return this.metadataFeed.checkNow(this.providerNames())
  }

  async listMetadataItems(): Promise<MetadataItemsList> {
    return this.metadataFeed.items()
  }
}

class BuckyOSAiccProvider implements AiccDataProvider {
  private client: AiccRpcClient | null = null
  private usageSummary = EMPTY_USAGE_SUMMARY
  private settingsRevision = 0

  async fetchSnapshot(): Promise<StoreSnapshot> {
    // The usage dashboard loads its own parts; the snapshot keeps only the Apps that have used AI (Policies lists them).
    const [directory, providerList, routing, usageByApp, traceQuery] = await Promise.all([
      this.call<RawModelDirectory>('models.list', {}),
      this.call<RawProviderListResponse>('provider.list', {}),
      this.call<Record<string, unknown>>('routing.get', {}),
      this.queryUsageOrEmpty({
        time_range: toRawTimeRange(localTrailingDaysRange(30)),
        filters: {},
        group_by: ['caller_app_id'],
        output_mode: 'groups',
        group_limit: USAGE_GROUP_LIMIT_MAX,
      }),
      this.queryRouteTracesOrEmpty({ limit: 20 }),
    ])
    this.usageSummary = { ...EMPTY_USAGE_SUMMARY, by_app: toUsageByApp(usageByApp) }
    this.settingsRevision = asNumber(providerList.settings_revision, 0)
    directory.routing_settings = asRecord(routing.routing) as RawRoutingSettings
    return toStoreSnapshot(directory, providerList, [], traceQuery.traces)
  }

  async fetchModelCatalog(): Promise<ModelCatalog> {
    const response = await this.call<RawModelDirectory & { catalog: ModelCatalog }>('models.list', {})
    if (!Array.isArray(response.catalog?.vendors)) throw new Error('aicc.model_catalog_missing')
    return { ...response.catalog, usecaseRequirements: usecaseRequirements(response) }
  }

  async previewProviderRules(provider: ProviderView, catalog: Record<string, unknown>, modelIds: string[]): Promise<Record<string, Record<string, unknown>>> {
    const response = await this.call<{ resolved_model_rules: Record<string, Record<string, unknown>> }>('provider.preview_rules', {
      provider_instance_name: provider.config.provider_instance_name, rules_catalog: catalog, model_ids: modelIds,
    }, { requireSession: true })
    return response.resolved_model_rules
  }

  async fetchProviderRuleOptions(): Promise<ProviderRuleOptions> {
    const [models, adapters] = await Promise.all([
      this.call<{ catalog: ModelCatalog; logical_definitions?: unknown[] }>('models.list', {}),
      this.call<RawProtocolAdapterListResponse>('protocol_adapter.list', {}),
    ])
    return toProviderRuleOptions(models.catalog, models.logical_definitions ?? [], adapters.adapters ?? [])
  }

  async fetchProviderSetupCatalog(): Promise<ProviderSetupCatalog> {
    const [catalog, adapters] = await Promise.all([
      this.call<RawProviderCatalogResponse>('provider.catalog', {}),
      this.call<RawProtocolAdapterListResponse>('protocol_adapter.list', {}),
    ])
    return toProviderSetupCatalog(catalog, adapters)
  }

  async addProvider(draft: WizardDraft): Promise<void> {
    const result = await this.call<{
      ok?: unknown
      reason?: unknown
      error?: unknown
      reload?: { ok?: unknown; error?: unknown; reason?: unknown }
    }>('provider.add', toProviderWritePayload(draft), { requireSession: true })
    if (result.ok !== true) {
      throw new Error(asNonEmptyString(result.reason, asNonEmptyString(result.error, 'aicc.provider_add_failed')))
    }
    if (result.reload?.ok === false) {
      throw new Error(asNonEmptyString(
        result.reload.error,
        asNonEmptyString(result.reload.reason, 'aicc.provider_reload_failed'),
      ))
    }
    this.settingsRevision = asNumber((result as RawRecord).settings_revision, this.settingsRevision)
  }

  async deleteProvider(id: string): Promise<void> {
    const result = await this.call<{ ok?: unknown; reason?: unknown }>('provider.delete', {
      provider_instance_name: id,
    }, { requireSession: true })
    if (result.ok === false) {
      throw new Error(asNonEmptyString(result.reason, 'aicc.provider_delete_failed'))
    }
  }

  async refreshProviderModels(id: string): Promise<void> {
    const result = await this.call<{ ok?: unknown; reason?: unknown; error?: unknown }>('provider.refresh_models', {
      provider_instance_name: id,
    }, { requireSession: true })
    if (result.ok !== true) {
      throw new Error(asNonEmptyString(result.reason, asNonEmptyString(result.error, 'aicc.provider_refresh_models_failed')))
    }
  }

  async updateProviderRules(provider: ProviderView, draft: Partial<WizardDraft>): Promise<void> {
    const file = draft.rules_config_json ? parseProviderRulesFile(draft.rules_config_json, createCustomRulesDraft(provider.config)) : undefined
    const result = await this.callProviderUpdate({
      provider_instance_name: provider.config.provider_instance_name,
      settings_revision: draft.rules_settings_revision ?? this.settingsRevision,
      provider_rules_id: file?.provider_rules_id ?? draft.provider_rules_id?.trim() ?? provider.config.provider_rules_id ?? '',
      instance_rules: file?.instance_rules ?? { ...provider.config.instance_rules, ...parseProviderAdvancedRules(draft) },
    })
    if (result.ok !== true) throw new Error('Could not apply provider rules')
    this.settingsRevision = asNumber(result.settings_revision, this.settingsRevision)
  }

  async updateProviderKey(provider: ProviderView, apiKey: string): Promise<void> {
    const result = await this.callProviderUpdate({
      provider_instance_name: provider.config.provider_instance_name,
      settings_revision: this.settingsRevision,
      credential: toCredential(apiKey),
    })
    this.settingsRevision = asNumber(result.settings_revision, this.settingsRevision)
  }

  async setProviderEnabled(instance: string, enabled: boolean, revision = this.settingsRevision): Promise<void> {
    const result = await this.callProviderUpdate({
      provider_instance_name: instance,
      settings_revision: revision,
      enabled,
    })
    if (result.ok !== true) throw new Error('aicc.provider_update_failed')
    this.settingsRevision = asNumber(result.settings_revision, this.settingsRevision)
  }

  async setProviderMarkedFaulty(provider: ProviderView, marked: boolean): Promise<void> {
    const result = await this.callProviderUpdate({
      provider_instance_name: provider.config.provider_instance_name,
      settings_revision: this.settingsRevision,
      marked_faulty: marked,
    })
    this.settingsRevision = asNumber(result.settings_revision, this.settingsRevision)
  }

  async setProviderWeight(providerInstanceName: string, weight: number): Promise<void> {
    const current = await this.call<Record<string, unknown>>('routing.get', {})
    const revision = asNumber(current.settings_revision, this.settingsRevision)
    const routing = asRecord(current.routing)
    const providerWeights = asNumberRecord(routing.provider_weights)
    if (weight === 1) delete providerWeights[providerInstanceName]
    else providerWeights[providerInstanceName] = weight
    const result = await this.callWithConflict<Record<string, unknown>>('routing.update', {
      settings_revision: revision,
      provider_weights: providerWeights,
    })
    this.settingsRevision = asNumber(result.settings_revision, revision)
  }

  async probeProvider(baseUrl: string, apiKey: string): Promise<ProviderProbeResult> {
    const result = await this.call<Record<string, unknown>>('provider.probe', {
      base_url: baseUrl.trim(),
      credentials: toCredential(apiKey),
    }, { requireSession: true })
    return toProbeResult(result)
  }

  async validateConnection(draft: WizardDraft): Promise<ValidationResult> {
    const result = await this.call<Record<string, unknown>>('provider.validate', toProviderWritePayload(draft))
    return {
      base_url_reachable: asBoolean(result.base_url_reachable, false),
      auth_valid: asBoolean(result.auth_valid, false),
      models_discovered: toStringArray(result.models_discovered),
      models_recognized: toStringArray(result.models_recognized),
      filtered_capabilities: toFilteredCapabilities(result.filtered_capabilities),
      unmatched_models: Array.isArray(result.unmatched_models) ? result.unmatched_models : [],
      unavailable_presets: Array.isArray(result.unavailable_presets) ? result.unavailable_presets : [],
      usecase_coverage: toUsecaseCoverage(result.usecase_coverage),
      warnings: toStringArray(result.warnings),
      balance_available: asBoolean(result.balance_available, false),
      errors: toStringArray(result.errors),
      error_details: toValidationErrorDetails(result.error_details, result.errors),
      resolved_protocol_adapter_id: asOptionalString(result.resolved_protocol_adapter_id),
    }
  }

  getUsageSummary(): UsageSummary {
    return this.usageSummary
  }

  /** Only the usage dashboard shows a trend, and it queries its own (`queryUsageTotals`). */
  getUsageTrend(): UsageTrendPoint[] {
    return []
  }

  async queryUsageTotals(scope: UsageScope): Promise<UsageTotals> {
    const query = (timeRange: UsageTimeRange, extra: Record<string, unknown> = {}) => this.queryUsage({
      time_range: toRawTimeRange(timeRange),
      zone_wide: scope.zoneWide === true,
      filters: scopeUsageFilters(scope),
      output_mode: 'summary',
      ...extra,
    })
    const [trailing, today, thisMonth] = await Promise.all([
      query(localTrailingDaysRange(30), { time_bucket: 'day' }),
      query(localTodayRange()),
      query(localCurrentMonthRange()),
    ])
    return {
      ...toUsageAmount(trailing.total),
      today_tokens: aggregateTokens(today.total),
      this_month_tokens: aggregateTokens(thisMonth.total),
      trend: toUsageTrend(trailing),
    }
  }

  async queryUsageBreakdown(scope: UsageScope, dimension: UsageBreakdownDimension, page: UsageBreakdownPageQuery): Promise<UsageBreakdownPage> {
    const group = USAGE_BREAKDOWN_GROUPS[dimension]
    // API types merge capabilities, so every capability is read at once (there are only a few).
    const merged = dimension === 'apiType'
    const response = await this.queryUsage({
      time_range: toRawTimeRange(localTrailingDaysRange(30)),
      zone_wide: scope.zoneWide === true,
      filters: scopeUsageFilters(scope),
      output_mode: 'groups',
      group_by: [group],
      group_limit: merged ? USAGE_GROUP_LIMIT_MAX : page.limit,
      group_offset: merged ? 0 : page.offset ?? 0,
    })
    const rows = groupedRows(response).map((row) => ({
      key: asNonEmptyString(row.group?.[group], group === 'caller_app_id' ? 'system' : ''),
      ...toUsageAmount(row.aggregate),
    })).filter((row) => row.key)
    if (!merged) return { rows, nextOffset: asOptionalNumber(response.next_group_offset) }
    const namespaces = new Map<string, UsageBreakdownRow[]>()
    for (const row of rows) {
      const namespace = capabilityToApiNamespace(row.key)
      namespaces.set(namespace, [...(namespaces.get(namespace) ?? []), row])
    }
    return {
      rows: [...namespaces.entries()]
        .map(([key, parts]) => ({ key, ...sumUsageAmounts(parts) }))
        .sort((left, right) => right.total_tokens - left.total_tokens || left.key.localeCompare(right.key)),
    }
  }

  async queryUsageFilteredTotal(params: UsageFilteredTotalQuery): Promise<UsageAmount> {
    const response = await this.queryUsage({
      time_range: toRawTimeRange(params.timeRange),
      zone_wide: params.scope?.zoneWide === true,
      filters: { ...toRawUsageFilters(params.filters), ...scopeUsageFilters(params.scope ?? {}) },
      output_mode: 'summary',
    })
    return toUsageAmount(response.total)
  }

  async queryUsageEvents(params: UsageEventsQuery): Promise<UsageEventsPage> {
    const response = await this.queryUsage({
      time_range: toRawTimeRange(params.timeRange),
      zone_wide: params.scope?.zoneWide === true,
      filters: { ...toRawUsageFilters(params.filters), ...scopeUsageFilters(params.scope ?? {}) },
      output_mode: 'page',
      limit: params.limit,
      cursor: params.cursor,
    })
    return {
      events: toUsageEvents(response),
      totalRequests: asNumber(response.total_count, 0),
      nextCursor: asOptionalString(response.next_cursor),
    }
  }

  async fetchRoutingWorkspace(view?: string): Promise<RoutingWorkspace> {
    const [directory, routing, preview] = await Promise.all([
      this.call<RawModelDirectory>('models.list', {}),
      !view || view === 'zone' ? this.call<RawRecord>('routing.get', {}) : undefined,
      this.call<RawRecord>('routing.preview', view ? { view } : {}, { requireSession: Boolean(view) }),
    ])
    const state = toRoutingState(routing ?? preview)
    this.settingsRevision = state.settingsRevision
    return { ...state, directories: toRoutingDirectories(directory, preview) }
  }

  async getRoutingState(): Promise<RoutingState> {
    const state = toRoutingState(await this.call<RawRecord>('routing.get', {}))
    this.settingsRevision = state.settingsRevision
    return state
  }

  async previewRoute(path: string, view?: string): Promise<RoutePreview> {
    const result = await this.call<RawRecord>('routing.preview', { paths: [path], explain: true, ...(view ? { view } : {}) }, { requireSession: Boolean(view) })
    const entry = asRecord(Array.isArray(result.entries) ? result.entries[0] : undefined)
    return toRoutePreview(path, entry)
  }

  async saveRoutingCommands(commands: RoutingCommand[], expectedRevision: number): Promise<RoutingState> {
    await this.callWithConflict<RawRecord>('routing.update', {
      settings_revision: expectedRevision,
      routing_commands: commands,
    })
    return this.getRoutingState()
  }

  async listEvents(limit: number): Promise<AiccEventFeed> {
    const result = await this.call<RawRecord>('events.list', { limit })
    return {
      events: toAiccEvents(result.events),
      activeWarnings: toAiccEvents(result.active_warnings),
    }
  }

  async getMetadataFeedStatus(): Promise<MetadataFeedStatus> {
    return toMetadataFeedStatus(await this.call<Record<string, unknown>>('metadata_feed.status', {}, { requireSession: true }))
  }

  /** Pulls every enabled source and recomposes; also how a trust change takes effect at once (admin). */
  async checkMetadataFeedNow(): Promise<MetadataFeedCheckNow> {
    return toMetadataFeedCheckNow(await this.call<Record<string, unknown>>('metadata_feed.check_now', {}, { requireSession: true }))
  }

  async listMetadataItems(): Promise<MetadataItemsList> {
    return toMetadataItemsList(await this.call<Record<string, unknown>>('metadata_items.list', {}, { requireSession: true }))
  }

  private async call<T>(
    method: string,
    params: Record<string, unknown>,
    options: { requireSession?: boolean } = {},
  ): Promise<T> {
    const sessionToken = await prepareSessionToken(options.requireSession === true)
    const result = await this.getClient().call(method, params, toAiccRpcCallOptions(sessionToken))
    if (!isRecord(result)) {
      throw new Error(`Invalid ${method} response`)
    }
    return result as T
  }

  private async callProviderUpdate(params: Record<string, unknown>): Promise<Record<string, unknown>> {
    return this.callWithConflict('provider.update', params)
  }

  private async callWithConflict<T>(method: string, params: Record<string, unknown>): Promise<T> {
    try {
      return await this.call<T>(method, params, { requireSession: true })
    } catch (error) {
      const conflict = parseSettingsConflict(error)
      if (conflict) throw conflict
      throw error
    }
  }

  private queryUsage(params: Record<string, unknown>): Promise<RawUsageQueryResponse> {
    return this.call<RawUsageQueryResponse>('usage.query', params)
  }

  // Dashboard aggregates are best-effort: a failed slice must not block the whole snapshot.
  private async queryUsageOrEmpty(params: Record<string, unknown>): Promise<RawUsageQueryResponse> {
    try {
      return await this.queryUsage(params)
    } catch (error) {
      console.error('aicc.usage.query failed', error)
      return {}
    }
  }

  async queryRouteTraces(params: RouteTracesQuery): Promise<RouteTracesPage> {
    const raw = await this.call<RawTraceQueryResponse>('trace.query', {
      limit: params.limit,
      cursor: params.cursor,
      task_ids: params.taskIds,
      request_ids: params.requestIds,
      start_time_ms: params.timeRange?.startTimeMs,
      end_time_ms: params.timeRange?.endTimeMs,
      query: params.query?.trim() || undefined,
      outcome: params.outcome,
      api_types: params.apiTypes,
      provider_instance_names: params.providerInstanceNames,
      selected_exact_models: params.selectedExactModels,
      scheduler_profiles: params.schedulerProfiles,
    })
    const traces = toRouteTraces(raw)
    return {
      traces,
      nextCursor: asOptionalString(raw.next_cursor),
      totalCount: asOptionalNumber(raw.total_count) ?? traces.length,
    }
  }

  // Same best-effort contract as the dashboard usage slices: a failed trace
  // query must not block the whole snapshot.
  private async queryRouteTracesOrEmpty(params: RouteTracesQuery): Promise<RouteTracesPage> {
    try {
      return await this.queryRouteTraces(params)
    } catch (error) {
      console.error('aicc.trace.query failed', error)
      return { traces: [] }
    }
  }

  private getClient(): AiccRpcClient {
    if (!this.client) {
      this.client = buckyos.getServiceRpcClient('aicc') as unknown as AiccRpcClient
    }
    return this.client
  }

}

export async function prepareSessionToken(requireSession: boolean): Promise<string | null> {
  const accountInfo = await buckyos.getAccountInfo() as AccountInfo | null
  let sessionToken = typeof accountInfo?.session_token === 'string'
    ? accountInfo.session_token.trim()
    : ''
  if (!sessionToken) {
    const refreshedToken = await getActiveSessionToken()
    sessionToken = typeof refreshedToken === 'string' ? refreshedToken.trim() : ''
  }
  if (!sessionToken && requireSession) {
    throw new Error('Current login session expired. Please sign in again.')
  }
  return sessionToken || null
}

function withProviderInstanceName(draft: WizardDraft, snapshot: StoreSnapshot): WizardDraft {
  if (draft.provider_instance_name?.trim()) return draft
  const providerType = draft.provider_profile_id ?? 'custom'
  const base = defaultProviderInstanceName(providerType, draft.display_name)
  const used = new Set(snapshot.providers.map((provider) => provider.config.provider_instance_name))
  let candidate = base
  let suffix = 2
  while (used.has(candidate)) {
    candidate = `${base}-${suffix}`
    suffix += 1
  }
  return { ...draft, provider_instance_name: candidate }
}

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

function defaultProviderInstanceName(providerType: ProviderType, name: string): string {
  switch (providerType) {
    case 'openai': return 'openai-main'
    case 'claude': return 'claude-main'
    case 'gemini': return 'google-gemini-main'
    case 'openrouter': return 'openrouter-main'
    case 'custom': return `custom-${slugify(name || 'provider')}`
    default: return `${slugify(providerType)}-main`
  }
}

function slugify(value: string): string {
  const slug = value
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
  return slug || 'provider'
}

function toProviderWritePayload(draft: WizardDraft): Record<string, unknown> {
  const providerType = draft.provider_profile_id ?? 'custom'
  // A BuckyOS AICC without a key: this Zone signs in to the other Zone with its owner's DID.
  const zoneLogin = providerType === 'zone-aicc' && draft.auth_mode === 'dynamic_login'
  return {
    provider_instance_name: draft.provider_instance_name ?? defaultProviderInstanceName(providerType, draft.display_name),
    provider_type: 'cloud_api',
    provider_rules_id: draft.provider_rules_id?.trim() || undefined,
    provider_profile_id: providerType,
    protocol_adapters: providerType === 'custom' ? draft.protocol_adapters : undefined,
    base_url: draft.base_url.trim(),
    operation_base_urls: Object.fromEntries(
      Object.entries(draft.operation_base_urls)
        .map(([operation, url]) => [operation, url.trim()])
        .filter(([, url]) => url.length > 0),
    ),
    // dynamic_login needs a runtime credential; AICC fills it by signing in across Zones.
    credentials: zoneLogin ? { session: { runtime_ref: 'runtime://zone-aicc-login' } } : toCredential(draft.api_key),
    ...(zoneLogin ? { auth: { mode: 'dynamic_login', login_profile: 'zone-aicc', login_endpoint: urlOrigin(draft.base_url) } } : {}),
    region: draft.region?.trim() || undefined,
    workspace: draft.workspace?.trim() || undefined,
    account: draft.account?.trim() || undefined,
    instance_rules: toProviderInstanceRules(draft),
    discovery: providerType === 'custom' ? manualDiscovery(draft.manual_models) : undefined,
    auto_sync_models: draft.auto_sync_models,
  }
}

/** Typed model names, kept as the instance's inventory for an endpoint that lists none. */
function manualDiscovery(models: string[] | undefined): Record<string, unknown> | undefined {
  const names = [...new Set((models ?? []).map((model) => model.trim()).filter(Boolean))]
  if (names.length === 0) return undefined
  return {
    discovered_at_ms: Date.now(),
    health: 'unknown',
    models: names.map((provider_model_id) => ({ provider_model_id, availability: 'unknown' })),
  }
}

function urlOrigin(url: string): string {
  try { return new URL(url.trim()).origin } catch { return url.trim() }
}

/** No key, no credential: the instance sends no authentication header. */
function toCredential(apiKey: string): Record<string, unknown> {
  const secret = apiKey.trim()
  return secret ? { api_token: { inline_secret: secret } } : {}
}

const PROBE_STATUSES: ProviderProbeStatus[] = ['present', 'unauthorized', 'absent', 'unknown']

function toProbeStatus(value: unknown): ProviderProbeStatus {
  return PROBE_STATUSES.find((status) => status === value) ?? 'unknown'
}

function toProbeEvidence(value: unknown): ProviderProbeResult['clients'][number]['evidence'] {
  const evidence = asRecord(value)
  return {
    method: asNonEmptyString(evidence.method, 'GET'),
    url: asNonEmptyString(evidence.url, ''),
    http_status: asOptionalNumber(evidence.http_status),
    error: asOptionalString(evidence.error),
  }
}

function toClientCredential(value: unknown): ProviderProtocolAdapter['credential'] {
  const credential = asRecord(value)
  if (credential.kind === 'bearer') return { kind: 'bearer' }
  const header = asOptionalString(credential.header_name)
  return credential.kind === 'named_header' && header ? { kind: 'named_header', header_name: header } : undefined
}

function toProtocolAdapters(value: unknown): ProviderProtocolAdapter[] {
  return (Array.isArray(value) ? value : []).map(asRecord).flatMap((item) => {
    const id = asOptionalString(item.id)
    if (!id) return []
    const base_url = asOptionalString(item.base_url)
    const credential = toClientCredential(item.credential)
    return [{ id, ...(base_url ? { base_url } : {}), ...(credential ? { credential } : {}) }]
  })
}

function toProbeResult(raw: Record<string, unknown>): ProviderProbeResult {
  const items = (value: unknown) => (Array.isArray(value) ? value : []).map(asRecord)
  return {
    base_url: asNonEmptyString(raw.base_url, ''),
    recognized: items(raw.recognized).map((item) => ({
      provider_profile_id: asNonEmptyString(item.provider_profile_id, ''),
      display_name: asNonEmptyString(item.display_name, asNonEmptyString(item.provider_profile_id, '')),
      evidence: toProbeEvidence(item.evidence),
    })),
    families: items(raw.families).map((item) => ({
      protocol_family_id: asNonEmptyString(item.protocol_family_id, ''),
      status: toProbeStatus(item.status),
      evidence: toProbeEvidence(item.evidence),
      credential: toClientCredential(item.credential),
      models: toStringArray(item.models),
    })),
    clients: items(raw.clients).map((item) => ({
      protocol_adapter_id: asNonEmptyString(item.protocol_adapter_id, ''),
      protocol_family_id: asNonEmptyString(item.protocol_family_id, ''),
      status: toProbeStatus(item.status),
      evidence: toProbeEvidence(item.evidence),
      selected: item.selected === true,
      needs_confirmation: item.needs_confirmation === true,
      base_url: asOptionalString(item.base_url),
      credential: toClientCredential(item.credential),
    })),
    protocol_adapters: toProtocolAdapters(raw.protocol_adapters),
    needs_confirmation: raw.needs_confirmation === true,
  }
}

function toUsageByApp(raw: RawUsageQueryResponse): Record<string, number> {
  const byApp: Record<string, number> = {}
  for (const row of groupedRows(raw)) {
    const app = asNonEmptyString(row.group?.caller_app_id, 'system')
    byApp[app] = (byApp[app] ?? 0) + aggregateTokens(row.aggregate)
  }
  return byApp
}

/** The AICC `group_by` key of each breakdown. */
const USAGE_BREAKDOWN_GROUPS: Record<UsageBreakdownDimension, string> = {
  provider: 'provider_instance_name',
  model: 'provider_model',
  app: 'caller_app_id',
  apiType: 'capability',
  user: 'user_id',
  group: 'user_group',
}

/** The largest page of groups AICC returns. */
const USAGE_GROUP_LIMIT_MAX = 1000

function scopeUsageFilters(scope: UsageScope): Record<string, unknown> {
  return scope.userId ? { user_ids: [scope.userId] } : {}
}

function toUsageAmount(raw?: RawUsageAggregate): UsageAmount {
  return {
    total_tokens: aggregateTokens(raw),
    total_requests: asNumber(raw?.total_requests, 0),
    finance_totals: normalizeFinanceTotals(raw?.finance_totals),
    finance_complete: asBoolean(raw?.finance_complete, true),
    credit_total: creditTotal(raw),
    credit_complete: asBoolean(raw?.credit_complete, true),
  }
}

/** Credit is a decimal string with at most six places. */
function sumUsageAmounts(parts: UsageAmount[]): UsageAmount {
  const money = new Map<string, number>()
  let creditMicro = 0
  for (const part of parts) {
    for (const item of part.finance_totals) money.set(item.currency, (money.get(item.currency) ?? 0) + item.amount)
    creditMicro += Math.round(Number(part.credit_total) * 1_000_000)
  }
  return {
    total_tokens: parts.reduce((total, part) => total + part.total_tokens, 0),
    total_requests: parts.reduce((total, part) => total + part.total_requests, 0),
    finance_totals: [...money].map(([currency, amount]) => ({ currency, amount })).sort((left, right) => left.currency.localeCompare(right.currency)),
    finance_complete: parts.every((part) => part.finance_complete),
    credit_total: (creditMicro / 1_000_000).toFixed(6).replace(/\.?0+$/, '') || '0',
    credit_complete: parts.every((part) => part.credit_complete),
  }
}

function groupedRows(raw: RawUsageQueryResponse): RawUsageGroupedRow[] {
  return Array.isArray(raw.grouped) ? raw.grouped : []
}

function capabilityToApiNamespace(value: string): ApiNamespace {
  const lower = value.toLowerCase()
  if (lower.startsWith('embedding')) return 'embedding'
  if (lower.startsWith('decision')) return 'decision'
  if (lower.startsWith('rerank')) return 'rerank'
  if (lower.startsWith('image')) return 'image'
  if (lower.startsWith('vision')) return 'vision'
  if (lower.startsWith('audio')) return 'audio'
  if (lower.startsWith('video')) return 'video'
  if (lower.startsWith('agent')) return 'agent'
  return 'llm'
}

function providerInstanceFromExactModel(model: string): string | undefined {
  const at = model.lastIndexOf('@')
  if (at < 0 || at === model.length - 1) return undefined
  return model.slice(at + 1)
}

function toUsageTrend(raw: RawUsageQueryResponse): UsageTrendPoint[] {
  const buckets = Array.isArray(raw.buckets) ? raw.buckets : []
  return buckets.map((bucket) => ({
    timestamp: localDateKey(new Date(asNumber(bucket.bucket_start_ms, 0))),
    tokens: aggregateTokens(bucket.aggregate),
    finance_totals: normalizeFinanceTotals(bucket.aggregate?.finance_totals),
  }))
}

function toUsageEvents(raw: RawUsageQueryResponse): StoreSnapshot['usageEvents'] {
  const events = Array.isArray(raw.events) ? raw.events : []
  return events.map((event) => {
    const providerModel = asNonEmptyString(event.provider_model, '')
    const tokensIn = asOptionalNumber(event.input_tokens)
    const tokensOut = asOptionalNumber(event.output_tokens)
    const tokenEquivalent = asOptionalNumber(event.total_tokens)
      ?? asOptionalNumber(event.request_units)
      ?? ((tokensIn ?? 0) + (tokensOut ?? 0))

    return {
      id: asNonEmptyString(event.event_id, asNonEmptyString(event.task_id, `usage-${asNumber(event.created_at_ms, 0)}`)),
      timestamp: new Date(asNumber(event.created_at_ms, 0)).toISOString(),
      provider_instance_name: asNonEmptyString(event.provider_instance_name, providerInstanceFromExactModel(providerModel) ?? 'unknown-provider'),
      exact_model: providerModel || 'unknown-model',
      requested_model: asNonEmptyString(event.request_model, providerModel || 'unknown-model'),
      api_type: capabilityToApiType(asNonEmptyString(event.capability, 'llm')),
      tenant_id: asNonEmptyString(event.tenant_id, 'default'),
      user_id: asOptionalString(event.user_id),
      app_id: asOptionalString(event.caller_app_id),
      session_id: asOptionalString(event.task_id),
      tokens_in: tokensIn,
      tokens_out: tokensOut,
      token_equivalent: tokenEquivalent,
      estimated_cost: estimatedCost(event.finance_snapshot_json),
      finance_snapshot: toUsageFinanceSnapshot(event.finance_snapshot_json),
      credit: asOptionalString(event.credit),
      credit_status: toCreditStatus(event.credit_status),
      subjects: Array.isArray(event.subjects) ? event.subjects.filter((item): item is string => typeof item === 'string') : undefined,
      fallback_from: asOptionalString(event.fallback_from),
      status: toUsageStatus(typeof event.event_id === 'string' ? raw.execution_states?.[event.event_id] : undefined),
    }
  })
}

function toUsageStatus(state: unknown): StoreSnapshot['usageEvents'][number]['status'] {
  switch (state) {
    case 'succeeded': return 'success'
    case 'failed': return 'failed'
    case 'cancelled': return 'cancelled'
    case 'submitted':
    case 'queued':
    case 'running': return 'pending'
    default: return 'unknown'
  }
}

function creditTotal(raw?: RawUsageAggregate): string {
  return typeof raw?.credit_total === 'string' && raw.credit_total ? raw.credit_total : '0'
}

function toCreditStatus(value: unknown): StoreSnapshot['usageEvents'][number]['credit_status'] {
  return value === 'charged' || value === 'free' || value === 'unpriced' || value === 'unknown_usage' ? value : undefined
}

function capabilityToApiType(value: string): ApiType {
  const inferred = inferApiType(value)
  if (inferred) return inferred
  switch (capabilityToApiNamespace(value)) {
    case 'embedding': return 'embedding.text'
    case 'decision': return 'decision'
    case 'rerank': return 'rerank'
    case 'image': return 'image.txt2img'
    case 'vision': return 'vision.ocr'
    case 'audio': return 'audio.tts'
    case 'video': return 'video.generate'
    case 'agent': return 'agent.computer_use'
    case 'llm':
    default: return 'llm'
  }
}

function estimatedCost(value: unknown): number | undefined {
  return toUsageFinanceSnapshot(value)?.amount
}

function toUsageFinanceSnapshot(value: unknown): StoreSnapshot['usageEvents'][number]['finance_snapshot'] {
  const snapshot = asRecord(value)
  const amount = asOptionalNumber(snapshot.amount)
  const currency = asOptionalString(snapshot.currency)
  const providerTraceId = asOptionalString(snapshot.provider_trace_id)

  if (amount == null && currency == null && providerTraceId == null && snapshot.billing == null) {
    return undefined
  }

  return {
    amount,
    currency,
    provider_trace_id: providerTraceId,
    billing: snapshot.billing,
  }
}

function toRouteTraces(raw: RawTraceQueryResponse): RouteTrace[] {
  const traces = Array.isArray(raw.traces) ? raw.traces : []
  return traces
    .map((trace, index) => toRouteTrace(trace, index))
    .filter((trace): trace is RouteTrace => trace !== null)
}

// `trace.query` returns the flattened routing trace (AICC `RoutingTrace` plus
// the stored event identity columns); see `route_trace_record_to_value`.
function toRouteTrace(value: unknown, index: number): RouteTrace | null {
  const trace = asRecord(value)
  const requestedModel = asOptionalString(trace.requested_model)
  if (!requestedModel) return null
  const selectedExactModel = asOptionalString(trace.selected_exact_model)
  const rankedCandidates = toRankedCandidates(trace.ranked_candidates)
  const selectedPricingSnapshot = toRoutePricingSnapshot(trace.estimated_cost)
  return {
    request_id: asNonEmptyString(trace.request_id, asNonEmptyString(trace.trace_id, `route-trace-${index}`)),
    outcome: asOptionalString(trace.outcome),
    session_id: asOptionalString(trace.session_id ?? trace.task_id),
    api_type: normalizeApiType(trace.api_type),
    requested_model: requestedModel,
    requested_model_type: trace.requested_model_type === 'exact' ? 'exact' : 'logical',
    resolved_logical_path: asOptionalString(trace.resolved_logical_path),
    selected_exact_model: selectedExactModel,
    selected_provider_instance_name: asOptionalString(trace.selected_provider_instance_name)
      ?? (selectedExactModel ? providerInstanceFromExactModel(selectedExactModel) : undefined),
    selected_provider_model_id: asOptionalString(trace.selected_provider_model_id),
    provider_trace_id: asOptionalString(trace.provider_trace_id),
    pricing_snapshot: selectedPricingSnapshot,
    created_at_ms: asOptionalNumber(trace.created_at_ms),
    latency_ms: asOptionalNumber(trace.latency_ms),
    duration_ms: asOptionalNumber(trace.duration_ms),
    ranked_candidates: rankedCandidates,
    filtered_candidates: toFilteredCandidates(trace.filtered_candidates),
    fallback: toRouteFallback(trace.fallback),
    session_sticky_hit: asBoolean(trace.session_sticky_hit, false),
    scheduler_profile: normalizeSchedulerProfile(trace.scheduler_profile) ?? 'balanced',
    user_summary: toRouteUserSummary(trace.user_summary),
    warnings: toStringArray(trace.warnings),
  }
}

// AICC route traces only carry the selected route's pre-call `estimated_cost`
// (`Money { amount, currency }`) in the Provider's currency; it is never
// converted, and per-token pricing is not part of the trace.
function toRoutePricingSnapshot(value: unknown): RouteTrace['pricing_snapshot'] {
  const money = asRecord(value)
  const amount = asOptionalNumber(money.amount)
  const currency = asOptionalString(money.currency)?.toUpperCase()
  if (amount == null || !currency) return undefined
  return { estimated_cost: amount, currency }
}

function toRankedCandidates(value: unknown): RouteTrace['ranked_candidates'] {
  return Array.isArray(value)
    ? value.map((item) => {
      const candidate = asRecord(item)
      return {
        exact_model: asNonEmptyString(candidate.exact_model, 'unknown-model'),
        final_score: asOptionalNumber(candidate.final_score),
        selected: asBoolean(candidate.selected, false),
        exact_model_weight: asOptionalNumber(candidate.exact_model_weight),
        provider_weight: asOptionalNumber(candidate.provider_weight),
        preference_score_inputs: toPreferenceScoreInputs(candidate.preference_score_inputs),
        score_inputs: toScoreInputs(candidate.score_inputs),
      }
    })
    : []
}

function toScoreInputs(value: unknown): RouteTrace['ranked_candidates'][number]['score_inputs'] {
  const inputs = asRecord(value)
  const cost = asOptionalNumber(inputs.cost)
  const quality = asOptionalNumber(inputs.quality)
  const preference = asOptionalNumber(inputs.preference)
  const cache = asOptionalNumber(inputs.cache)
  const local = asOptionalNumber(inputs.local)
  if (
    cost == null ||
    quality == null ||
    preference == null ||
    cache == null ||
    local == null
  ) {
    return undefined
  }
  return {
    cost,
    quality,
    preference,
    cache,
    local,
  }
}

function toPreferenceScoreInputs(value: unknown): RouteTrace['ranked_candidates'][number]['preference_score_inputs'] {
  const inputs = asRecord(value)
  const exactModelWeight = asOptionalNumber(inputs.exact_model_weight)
  const providerWeight = asOptionalNumber(inputs.provider_weight)
  const combinedWeight = asOptionalNumber(inputs.combined_weight)
  const preferencePenalty = asOptionalNumber(inputs.preference_penalty)
  if (
    exactModelWeight == null ||
    providerWeight == null ||
    combinedWeight == null ||
    preferencePenalty == null
  ) {
    return undefined
  }
  return {
    exact_model_weight: exactModelWeight,
    provider_weight: providerWeight,
    combined_weight: combinedWeight,
    preference_penalty: preferencePenalty,
    exact_model_weight_effect: asNonEmptyString(inputs.exact_model_weight_effect, 'neutral'),
    provider_weight_effect: asNonEmptyString(inputs.provider_weight_effect, 'neutral'),
  }
}

function toFilteredCandidates(value: unknown): RouteTrace['filtered_candidates'] {
  return Array.isArray(value)
    ? value.map((item) => {
      const candidate = asRecord(item)
      const reasons = toFilterReasons(candidate.reasons).map((reason) => reason.code)
      return {
        exact_model: asNonEmptyString(candidate.exact_model, 'unknown-model'),
        reason: reasons.length ? reasons.join(', ') : asNonEmptyString(candidate.reason, 'filtered'),
      }
    })
    : []
}

function toFilterReasons(value: unknown): { code: string; summary: string }[] {
  return Array.isArray(value)
    ? value.map((item) => {
      const reason = asRecord(item)
      const code = asNonEmptyString(reason.code, 'filtered')
      return { code, summary: asNonEmptyString(reason.summary, code) }
    })
    : []
}

const DIRECTORY_KINDS: DirectoryKind[] = ['task', 'spec', 'family', 'directory']

function toDirectoryKind(value: unknown): DirectoryKind {
  return DIRECTORY_KINDS.includes(value as DirectoryKind) ? value as DirectoryKind : 'directory'
}

function toRoutingCommand(value: unknown): RoutingCommand | null {
  const raw = asRecord(value)
  const factor = asOptionalNumber(raw.factor)
  switch (raw.kind) {
    case 'vendor_factor':
      return typeof raw.vendor === 'string' && factor != null ? { kind: 'vendor_factor', vendor: raw.vendor, factor } : null
    case 'spec_factor':
      return typeof raw.spec === 'string' && factor != null ? { kind: 'spec_factor', spec: raw.spec, factor } : null
    case 'model_factor':
      return typeof raw.vendor === 'string' && typeof raw.model === 'string' && factor != null
        ? { kind: 'model_factor', vendor: raw.vendor, model: raw.model, factor }
        : null
    case 'item_weight': {
      const weight = asOptionalNumber(raw.weight)
      return typeof raw.path === 'string' && typeof raw.item === 'string' && weight != null
        ? { kind: 'item_weight', path: raw.path, item: raw.item, weight }
        : null
    }
    default:
      return null
  }
}

function toRoutingCommands(value: unknown): RoutingCommand[] {
  return Array.isArray(value)
    ? value.map(toRoutingCommand).filter((command): command is RoutingCommand => command !== null)
    : []
}

function toRoutingState(raw: RawRecord): RoutingState {
  const status = Array.isArray(raw.command_status) ? raw.command_status : []
  return {
    settingsRevision: asNumber(raw.settings_revision, 0),
    commands: toRoutingCommands(asRecord(raw.routing).routing_commands),
    status: status.flatMap((item) => {
      const entry = asRecord(item)
      const command = toRoutingCommand(entry.command)
      return command
        ? [{ command, matchedItems: asNumber(entry.matched_items, 0), staleReason: asOptionalString(entry.stale_reason) }]
        : []
    }),
  }
}

function toRoutingDirectories(directory: RawModelDirectory, preview: RawRecord): RoutingDirectory[] {
  const definitions = new Map((directory.logical_definitions ?? []).map((definition) => [asOptionalString(definition.path) ?? '', asRecord(definition)]))
  const items = directory.directory ?? {}
  const entries = Array.isArray(preview.entries) ? preview.entries.map(asRecord) : []
  return entries.map((entry) => {
    const path = asNonEmptyString(entry.path, '')
    const definition = definitions.get(path) ?? {}
    return {
      path,
      kind: toDirectoryKind(entry.kind ?? definition.kind),
      apiType: asOptionalString(entry.api_type) ?? asOptionalString(definition.api_type),
      profile: asOptionalString(definition.scheduler_profile),
      items: (items[path] ?? []).map((item) => {
        const weight = asNumber(item.weight, 1)
        const source = asNonEmptyString(item.source, 'unknown')
        return {
          name: asNonEmptyString(item.name, asNonEmptyString(item.target, '')),
          target: asNonEmptyString(item.target, ''),
          weight,
          defaultWeight: asNumber(item.default_weight, weight),
          source,
          weightSource: asNonEmptyString(item.weight_source, source),
        }
      }),
      available: asBoolean(entry.available, false),
      selectedExactModel: asOptionalString(entry.selected_exact_model),
      error: asOptionalString(entry.error),
    }
  }).filter((entry) => entry.path)
}

function toRoutePreview(path: string, entry: RawRecord): RoutePreview {
  const trace = asRecord(entry.trace)
  const steps = Array.isArray(trace.logical_expansion) ? trace.logical_expansion.map(asRecord) : []
  const ranked = Array.isArray(trace.ranked_candidates) ? trace.ranked_candidates.map(asRecord) : []
  const filtered = Array.isArray(trace.filtered_candidates) ? trace.filtered_candidates.map(asRecord) : []
  return {
    path,
    available: asBoolean(entry.available, false),
    selectedExactModel: asOptionalString(entry.selected_exact_model),
    error: asOptionalString(entry.error),
    schedulerProfile: asOptionalString(trace.scheduler_profile),
    expansion: steps.map((step) => ({
      path: asNonEmptyString(step.logical_path, ''),
      maxWeight: asOptionalNumber(step.max_weight),
      items: (Array.isArray(step.items) ? step.items.map(asRecord) : []).map((item) => ({
        name: asNonEmptyString(item.name, ''),
        target: asNonEmptyString(item.target, ''),
        weight: asNumber(item.weight, 0),
        weightSource: asNonEmptyString(item.weight_source, 'unknown'),
        state: item.state === 'expanded' || item.state === 'not_expanded' ? item.state : 'unavailable',
      })),
    })),
    ranked: ranked.map((candidate) => ({
      exactModel: asNonEmptyString(candidate.exact_model, ''),
      providerInstanceName: asNonEmptyString(candidate.provider_instance_name, ''),
      defaultOrder: asNumber(candidate.default_order, 0),
      finalScore: asNumber(candidate.final_score, 0),
      selected: asBoolean(candidate.selected, false),
      scoreInputs: toScoreInputs(candidate.score_inputs),
    })),
    filtered: filtered.map((candidate) => ({
      exactModel: asNonEmptyString(candidate.exact_model, ''),
      reasons: toFilterReasons(candidate.reasons),
    })),
    fallback: toRouteFallback(trace.fallback),
    usecaseSource: asOptionalString(asRecord(trace.usecase).usecase_source),
  }
}

function toAiccEvents(value: unknown): AiccEvent[] {
  return Array.isArray(value)
    ? value.map(asRecord).map((event) => ({
      id: asNumber(event.event_id, 0),
      createdAtMs: asNumber(event.created_at_ms, 0),
      level: event.level === 'warning' || event.level === 'error' ? event.level : 'info',
      kind: asNonEmptyString(event.kind, 'unknown'),
      message: asNonEmptyString(event.message, ''),
      details: asRecord(event.details),
      command: toRoutingCommand(asRecord(event.details).command) ?? undefined,
    }))
    : []
}

function toRouteFallback(value: unknown): RouteFallback | undefined {
  const fallback = asRecord(value)
  const from = asOptionalString(fallback.from)
  const to = asOptionalString(fallback.to)
  if (!from || !to || (fallback.kind !== 'coverage' && fallback.kind !== 'unavailable')) return undefined
  const policy = fallback.policy
  return {
    kind: fallback.kind,
    from,
    to,
    policy: policy === 'none' || policy === 'same_model' || policy === 'not_pricier' || policy === 'next_model' ? policy : undefined,
    reason: asOptionalString(fallback.reason),
  }
}

const COVERAGE_STATES = new Set(['covered', 'fallback_llm', 'uncovered'])

function toUsecaseCoverage(value: unknown): UsecaseCoverageChange[] {
  if (!Array.isArray(value)) return []
  return value.map(asRecord).flatMap((change) => {
    const usecase = asOptionalString(change.usecase)
    if (!usecase) return []
    const coverage = (raw: unknown) => (typeof raw === 'string' && COVERAGE_STATES.has(raw) ? raw : 'uncovered') as UsecaseCoverageChange['after_coverage']
    return [{
      usecase,
      before: asOptionalString(change.before),
      before_coverage: coverage(change.before_coverage),
      after: asOptionalString(change.after),
      after_coverage: coverage(change.after_coverage),
      ...(change.essential === true ? { essential: true } : {}),
    }]
  })
}

function toRouteUserSummary(value: unknown): RouteTrace['user_summary'] {
  const summary = asRecord(value)
  const displayName = asOptionalString(summary.display_name)
  const modelFamily = asOptionalString(summary.model_family)
  const reasonShort = asOptionalString(summary.reason_short)
  if (!displayName || !modelFamily || !reasonShort) return undefined
  const providerOrigin = summary.provider_origin === 'local' || summary.provider_origin === 'proxy_unknown'
    ? summary.provider_origin
    : 'cloud'
  return {
    display_name: displayName,
    model_family: modelFamily,
    provider_origin: providerOrigin,
    reason_short: reasonShort,
    was_fallback: asBoolean(summary.was_fallback, false),
    was_failover: asBoolean(summary.was_failover, false),
  }
}

function normalizeApiType(value: unknown): ApiType {
  const apiType = asOptionalString(value)
  return apiType && API_TYPES.includes(apiType as ApiType) ? apiType as ApiType : 'llm'
}

function aggregateTokens(raw?: RawUsageAggregate): number {
  if (!raw) return 0
  return asNumber(raw.total_tokens, 0)
    || asNumber(raw.input_tokens, 0) + asNumber(raw.output_tokens, 0)
    || asNumber(raw.request_units, 0)
}

function localDayStart(value = new Date()): Date {
  const result = new Date(value)
  result.setHours(0, 0, 0, 0)
  return result
}

function localMonthStart(value = new Date()): Date {
  const result = localDayStart(value)
  result.setDate(1)
  return result
}

function localTodayRange(): UsageTimeRange {
  return { startTimeMs: localDayStart().getTime(), endTimeMs: Date.now() }
}

function localCurrentMonthRange(): UsageTimeRange {
  return { startTimeMs: localMonthStart().getTime(), endTimeMs: Date.now() }
}

function localTrailingDaysRange(days: number): UsageTimeRange {
  const start = localDayStart()
  start.setDate(start.getDate() - Math.max(0, days - 1))
  return { startTimeMs: start.getTime(), endTimeMs: Date.now() }
}

function toRawTimeRange(range: UsageTimeRange): Record<string, unknown> {
  return {
    kind: 'explicit',
    start_time_ms: range.startTimeMs,
    end_time_ms: range.endTimeMs,
  }
}

function toRawUsageFilters(filters: UsageEventsQuery['filters'] = {}): Record<string, unknown> {
  const result: Record<string, unknown> = {}
  if (filters.providerModels?.length) {
    result.provider_models = filters.providerModels
  }
  if (filters.providerModelQuery?.trim()) {
    result.provider_model_query = filters.providerModelQuery.trim()
  }
  if (filters.providerInstanceNames?.length) {
    result.provider_instance_names = filters.providerInstanceNames
  }
  if (filters.providerInstanceQuery?.trim()) {
    result.provider_instance_query = filters.providerInstanceQuery.trim()
  }
  if (filters.appIds?.length) {
    result.caller_app_ids = filters.appIds
  }
  if (filters.appQuery?.trim()) {
    result.caller_app_query = filters.appQuery.trim()
  }
  if (filters.fallbackOnly) {
    result.fallback_only = true
  }
  return result
}

function mockBreakdownKey(event: StoreSnapshot['usageEvents'][number], dimension: Exclude<UsageBreakdownDimension, 'group'>): string {
  switch (dimension) {
    case 'provider': return event.provider_instance_name
    case 'model': return event.exact_model
    case 'app': return event.app_id || 'system'
    case 'apiType': return capabilityToApiNamespace(event.api_type)
    case 'user': return event.user_id ?? event.tenant_id
  }
}

function usageEventMatchesQuery(event: StoreSnapshot['usageEvents'][number], params: UsageFilteredTotalQuery): boolean {
  const eventTime = new Date(event.timestamp).getTime()
  if (!Number.isFinite(eventTime)) return false
  if (eventTime < params.timeRange.startTimeMs || eventTime >= params.timeRange.endTimeMs) return false
  const filters = params.filters ?? {}
  if (filters.providerModels?.length && !filters.providerModels.includes(event.exact_model)) return false
  if (filters.providerModelQuery?.trim() && !includesFuzzy(event.exact_model, filters.providerModelQuery)) return false
  if (filters.providerInstanceNames?.length && !filters.providerInstanceNames.includes(event.provider_instance_name)) return false
  if (filters.providerInstanceQuery?.trim() && !includesFuzzy(event.provider_instance_name, filters.providerInstanceQuery)) return false
  const appValue = `${event.app_id ?? 'system'} ${event.agent_id ?? ''}`.trim()
  if (filters.appIds?.length && !filters.appIds.some((id) => id === (event.app_id ?? 'system') || id === event.agent_id)) return false
  if (filters.appQuery?.trim() && !includesFuzzy(appValue, filters.appQuery)) return false
  if (filters.fallbackOnly && !event.fallback_from) return false
  return true
}

function routeTraceMatchesQuery(trace: RouteTrace, params: RouteTracesQuery): boolean {
  const taskIds = params.taskIds?.filter(Boolean) ?? []
  const requestIds = params.requestIds?.filter(Boolean) ?? []
  const inTaskScope = taskIds.length === 0 && requestIds.length === 0 ? true : taskIds.includes(trace.request_id) ||
    (trace.session_id != null && taskIds.includes(trace.session_id)) ||
    requestIds.includes(trace.request_id)
  if (!inTaskScope) return false
  if (params.timeRange) {
    if (trace.created_at_ms == null) return false
    if (trace.created_at_ms < params.timeRange.startTimeMs) return false
    if (trace.created_at_ms > params.timeRange.endTimeMs) return false
  }
  if (params.outcome === 'fallback' && !trace.fallback) return false
  if (params.outcome === 'failed' && trace.selected_exact_model) return false
  if (params.outcome === 'warning' && trace.warnings.length === 0) return false
  if (params.apiTypes?.length && !params.apiTypes.includes(trace.api_type)) return false
  if (
    params.providerInstanceNames?.length &&
    !params.providerInstanceNames.includes(trace.selected_provider_instance_name ?? '')
  ) return false
  if (
    params.selectedExactModels?.length &&
    !params.selectedExactModels.some((model) => model === trace.selected_exact_model || model === trace.requested_model)
  ) return false
  if (params.schedulerProfiles?.length && !params.schedulerProfiles.includes(trace.scheduler_profile)) return false
  if (params.query?.trim() && !routeTraceIncludesQuery(trace, params.query)) return false
  return true
}

function routeTraceIncludesQuery(trace: RouteTrace, query: string): boolean {
  return [
    trace.request_id,
    trace.requested_model,
    trace.resolved_logical_path ?? '',
    trace.selected_exact_model ?? '',
    trace.selected_provider_instance_name ?? '',
    trace.selected_provider_model_id ?? '',
    trace.provider_trace_id ?? '',
    trace.scheduler_profile,
    trace.user_summary?.reason_short ?? '',
    ...trace.warnings,
    ...trace.ranked_candidates.map((candidate) => candidate.exact_model),
    ...trace.filtered_candidates.flatMap((candidate) => [candidate.exact_model, candidate.reason]),
  ].join(' ').toLowerCase().includes(query.trim().toLowerCase())
}

function includesFuzzy(value: string, query: string): boolean {
  return value.toLowerCase().includes(query.trim().toLowerCase())
}

function localDateKey(value: Date): string {
  const year = value.getFullYear()
  const month = String(value.getMonth() + 1).padStart(2, '0')
  const day = String(value.getDate()).padStart(2, '0')
  return `${year}-${month}-${day}`
}

function toStoreSnapshot(
  directory: RawModelDirectory,
  providerList: RawProviderListResponse,
  usageEvents: StoreSnapshot['usageEvents'] = [],
  routeTraces: RouteTrace[] = [],
): StoreSnapshot {
  const familyPaths = new Set((directory.logical_definitions ?? [])
    .filter((definition) => definition.kind === 'family')
    .map((definition) => asOptionalString(definition.path)))
  const familyMounts = new Map<string, string[]>()
  for (const [path, items] of Object.entries(directory.directory ?? {})) {
    if (!familyPaths.has(path)) continue
    for (const item of items) {
      const target = asOptionalString(item.target)
      if (!target?.includes('@')) continue
      const mounts = familyMounts.get(target) ?? []
      if (!mounts.includes(path)) mounts.push(path)
      familyMounts.set(target, mounts)
    }
  }
  const rawModels = (Array.isArray(directory.models) ? directory.models : []).map((model) =>
    toApiTypes(model.api_types).includes('llm')
      ? { ...model, logical_mounts: familyMounts.get(asNonEmptyString(model.exact_model, '')) ?? [] }
      : model,
  )
  const cloudProviders = (Array.isArray(providerList.providers) ? providerList.providers : [])
    .map((provider) => toProviderView(provider, rawModels))
  const localModels: LocalModel[] = []
  const models = [
    ...cloudProviders
      .filter((provider) => provider.config.enabled)
      .flatMap((provider) => provider.status.discovered_models),
    ...localModels,
  ]
  const routingView = toGlobalRoutingView(
    directory.routing_settings,
    directory.directory,
    directory.logical_definitions,
    models,
  )

  return {
    providers: cloudProviders,
    usageEvents,
    routingView,
    routeTraces,
    localModels,
    aiStatus: computeAIStatus(cloudProviders, localModels, routingView),
    settingsRevision: asNumber(providerList.settings_revision, 0),
    usecaseRequirements: usecaseRequirements(directory),
  }
}

function usecaseRequirements(directory: RawModelDirectory) {
  return Object.fromEntries((directory.logical_definitions ?? [])
    .filter((definition) => definition.kind === 'task' && typeof definition.path === 'string')
    .map((definition) => [definition.path as string, toUsecaseRequirement(definition.min_line, definition.only_models)]))
}

function toFilteredCapabilities(raw: unknown): FilteredProviderCapability[] {
  if (!Array.isArray(raw)) return []
  return raw.map((value) => {
    const item = asRecord(value)
    return {
      provider_model_id: asNonEmptyString(item.provider_model_id, ''),
      protocol_adapter_id: asNonEmptyString(item.protocol_adapter_id, ''),
      api_type: asNonEmptyString(item.api_type, ''),
      operation_id: asOptionalString(item.operation_id) ?? null,
      reason: asNonEmptyString(item.reason, ''),
    }
  })
}

function toProviderView(raw: RawProviderInstanceView, allModels: RawModelMetadata[]): ProviderView {
  const providerId = asNonEmptyString(raw.provider_instance_name, 'unknown-provider')
  const profile = normalizeProviderType(raw.provider_profile_id)
  const adapter = asNonEmptyString(raw.protocol_adapter_id, 'unknown')
  const enabled = asBoolean(raw.enabled, false)
  const rawInventory = asRecord(raw.inventory)
  const rawHealth = asRecord(raw.health)
  const inventoryState = asNonEmptyString(rawInventory.state, enabled ? 'not_loaded' : 'disabled')
  const healthState = asNonEmptyString(rawHealth.state, enabled ? 'unknown' : 'disabled')
  const models = allModels
    .filter((model) => asOptionalString(model.provider_instance_name) === providerId)
    .map((model) => toModelMetadata(
      model,
      'cloud_api',
      profile,
      healthState === 'healthy' ? 'available' : healthState === 'degraded' ? 'degraded' : 'unavailable',
    ))
  const costSupported = models.some((model) =>
    model.pricing.input_token_usd != null ||
    model.pricing.output_token_usd != null ||
    model.pricing.cache_input_token_usd != null ||
    model.pricing.estimated_cost_usd != null,
  )

  const config: ProviderConfig = {
    id: providerId,
    name: providerDisplayName(profile, providerId),
    enabled,
    provider_type: profile,
    provider_instance_name: providerId,
    provider_runtime_type: normalizeRuntimeType(raw.provider_type),
    provider_profile_id: profile,
    protocol_adapter_id: adapter,
    protocol_adapters: toProtocolAdapters(raw.protocol_adapters),
    provider_origin: 'system_config',
    provider_rules_id: asOptionalString(raw.provider_rules_id),
    instance_rules: asRecord(raw.instance_rules),
    discovered_model_ids: toStringArray(raw.discovered_model_ids),
    rules_catalog: isRecord(raw.rules_catalog) ? raw.rules_catalog : undefined,
    resolved_model_rules: asRecord(raw.resolved_model_rules) as Record<string, Record<string, unknown>>,
    auth_mode: normalizeAuthMode(asRecord(raw.auth).mode),
    credential_configured: asBoolean(asRecord(raw.auth).configured, false),
    base_url: asNonEmptyString(raw.base_url, ''),
    auto_sync_models: true,
    created_at: new Date(0).toISOString(),
    marked_faulty: raw.marked_faulty === true,
  }

  const status: ProviderStatus = {
    provider_id: providerId,
    is_connected: enabled && (healthState === 'healthy' || healthState === 'degraded'),
    auth_status: !enabled || !config.credential_configured
      ? 'unknown'
      : healthState === 'unavailable'
        ? 'invalid'
        : healthState === 'healthy' || healthState === 'degraded'
          ? 'ok'
          : 'unknown',
    usage_supported: false,
    balance_supported: false,
    discovered_models: models,
    model_sync_status: inventoryState === 'loaded' ? 'ok' : inventoryState === 'not_loaded' ? 'failed' : 'ok',
    last_verified_at: timestampFromMs(asOptionalNumber(rawHealth.checked_at_ms)),
    last_model_sync_at: timestampFromMs(asOptionalNumber(rawInventory.updated_at_ms)),
  }

  return {
    config,
    inventory: {
      provider_instance_name: providerId,
      provider_type: config.provider_runtime_type,
      provider_profile_id: profile,
      protocol_adapter_id: adapter,
      provider_origin: config.provider_origin,
      inventory_revision: asOptionalString(rawInventory.revision),
      filtered_capabilities: toFilteredCapabilities(rawInventory.filtered_capabilities),
      models,
    },
    status,
    account: {
      provider_instance_name: providerId,
      usage_supported: false,
      cost_supported: costSupported,
      balance_supported: false,
      pricing_mode: inferPricingMode(models),
    },
    upstream: toProviderUpstream(raw.upstream),
  }
}

function toProviderUpstream(raw: unknown): ProviderUpstream | undefined {
  const upstream = asRecord(raw)
  const state = asOptionalString(upstream.state)
  if (!state) return undefined
  return {
    state,
    base_url: asOptionalString(upstream.base_url),
    recharge_url: httpsUrl(upstream.recharge_url),
    manage_url: httpsUrl(upstream.manage_url),
    message: asOptionalString(upstream.message),
  }
}

/** A page the SN names is opened as a link: anything but https is dropped. */
function httpsUrl(value: unknown): string | undefined {
  const url = asOptionalString(value)
  return url && /^https:\/\//i.test(url) ? url : undefined
}

function toModelMetadata(
  raw: RawModelMetadata,
  providerRuntimeType: ProviderRuntimeType,
  providerDriver: string,
  providerHealth: ModelHealthStatus,
): ModelMetadata {
  const providerModelId = asNonEmptyString(raw.provider_model_id, 'unknown-model')
  const exactModel = asNonEmptyString(raw.exact_model, providerModelId)
  const apiTypes = toApiTypes(raw.api_types)
  const rawHealth = asRecord(raw.health)
  const status = normalizeHealthStatus(
    typeof raw.health === 'string' ? raw.health : rawHealth.status,
    providerHealth,
  )
  const quotaState = normalizeQuotaState(rawHealth.quota_state)
  const capabilities = asRecord(raw.capabilities)
  const attributes = asRecord(raw.attributes)
  const pricing = asRecord(raw.pricing)
  const isLocal = providerRuntimeType === 'local_inference'

  return {
    provider_model_id: providerModelId,
    provider_actual_model_id: asOptionalString(raw.origin_model_id),
    provider_options: raw.provider_options,
    exact_model: exactModel,
    variant: asOptionalString(raw.variant),
    model_driver: asNonEmptyString(raw.model_driver_id, providerDriver),
    parameter_scale: asOptionalString(raw.parameter_scale),
    api_types: apiTypes,
    logical_mounts: toStringArray(raw.logical_mounts),
    capabilities: {
      streaming: asBoolean(capabilities.streaming, apiTypes.some((type) => type.startsWith('llm.'))),
      tool_call: asBoolean(capabilities.tool_call, false),
      json_schema: asBoolean(capabilities.json_schema, false),
      web_search: asBoolean(capabilities.web_search, false),
      unsupported_feature_combinations: toStringArrayArray(
        capabilities.unsupported_feature_combinations,
      ),
      vision: asBoolean(capabilities.vision, apiTypes.some((type) => type.startsWith('vision.'))),
      max_context_tokens: asOptionalNumber(capabilities.max_context_tokens),
      max_output_tokens: asOptionalNumber(capabilities.max_output_tokens),
    },
    attributes: {
      local: asBoolean(attributes.local, isLocal),
      privacy: normalizePrivacy(attributes.privacy, providerRuntimeType),
      quality_score: asOptionalNumber(attributes.quality_score),
      latency_class: normalizeLatencyClass(attributes.latency_class),
      cost_class: normalizeCostClass(attributes.cost_class),
      tier: normalizeTier(attributes.tier),
    },
    pricing: {
      input_token_usd: asOptionalNumber(pricing.input_token_usd),
      output_token_usd: asOptionalNumber(pricing.output_token_usd),
      cache_input_token_usd: asOptionalNumber(pricing.cache_input_token_usd),
      estimated_cost_usd: asOptionalNumber(pricing.estimated_cost_usd),
    },
    health: {
      status,
      p50_latency_ms: asOptionalNumber(rawHealth.p50_latency_ms),
      p95_latency_ms: asOptionalNumber(rawHealth.p95_latency_ms),
      error_rate_5m: asOptionalNumber(rawHealth.error_rate_5m),
      quota_state: quotaState,
    },
  }
}

function toGlobalRoutingView(
  raw: RawRoutingSettings | undefined,
  directory: RawModelDirectory['directory'],
  logicalDefinitions: RawLogicalDefinition[] | undefined,
  models: ModelMetadata[],
): GlobalRoutingView {
  const modelIndex = buildModelIndex(models)
  const tree = logicalTreeFromDirectory(directory, logicalDefinitions, modelIndex)
  const logicalTree = tree.length > 0 ? tree : logicalTreeFromModels(models)

  return {
    logical_tree: logicalTree,
    global_exact_model_weights: asNumberRecord(raw?.global_exact_model_weights),
    provider_weights: asNumberRecord(raw?.provider_weights),
    policy: toRoutePolicy(raw?.policy),
    revision: asOptionalString(raw?.revision),
  }
}

function logicalTreeFromDirectory(
  directory: RawModelDirectory['directory'],
  logicalDefinitions: RawLogicalDefinition[] | undefined,
  modelIndex: ModelIndex,
): LogicalNode[] {
  if (!directory && !logicalDefinitions?.length) return []
  const rootNodes: LogicalNode[] = []
  const nodesByPath = new Map<string, LogicalNode>()
  const definitionsByPath = buildLogicalDefinitionIndex(logicalDefinitions)

  const ensureDirectoryNode = (path: string): LogicalNode => {
    const existing = nodesByPath.get(path)
    if (existing) return existing

    const parentPath = parentLogicalPath(path)
    const definition = definitionsByPath.get(path)
    const policy = toLogicalDefinitionPolicy(definition)
    const node: LogicalNode = {
      path,
      label: labelFromPath(path),
      level: 'L3',
      api_type: apiTypeFromLogicalDefinition(definition) ?? inferApiType(path),
      exact_model_weights: {},
      policy: {
        profile: 'balanced',
        ...policy,
      },
      resolved_exact_model: resolveModelForPath(path, modelIndex),
      children: [],
    }
    nodesByPath.set(path, node)

    if (parentPath) {
      const parent = ensureDirectoryNode(parentPath)
      parent.children = appendUniqueNode(parent.children ?? [], node)
    } else {
      rootNodes.push(node)
    }

    return node
  }

  const entriesByPath = new Map<string, RawLogicalRouteItem[]>()
  Object.entries(directory ?? {}).forEach(([path, items]) => {
    entriesByPath.set(path, items)
  })
  for (const path of definitionsByPath.keys()) {
    if (!entriesByPath.has(path)) {
      entriesByPath.set(path, [])
    }
  }

  const entries = Array.from(entriesByPath.entries()).sort(([left], [right]) => {
    const depthDiff = left.split('.').length - right.split('.').length
    return depthDiff !== 0 ? depthDiff : left.localeCompare(right)
  })

  for (const [path, items] of entries) {
    const node = ensureDirectoryNode(path)
    const definition = definitionsByPath.get(path)
    node.items = toLogicalItems(items)
    node.api_type = apiTypeFromLogicalDefinition(definition) ?? inferApiType(path)
    node.policy = {
      ...node.policy,
      ...toLogicalDefinitionPolicy(definition),
    }
    node.resolved_exact_model = resolveModelForPath(path, modelIndex)
  }

  for (const [path] of entries) {
    const node = ensureDirectoryNode(path)
    const children = node.children ?? []
    const childPaths = new Set(children.map((child) => child.path))
    const apiType = node.api_type ?? inferApiType(path)

    for (const item of Object.values(node.items ?? {})) {
      if (childPaths.has(item.target)) continue
      children.push(toDirectoryTargetNode(item.target, apiType, modelIndex))
      childPaths.add(item.target)
    }

    for (const model of modelIndex.byMount.get(path) ?? []) {
      if (childPaths.has(model.exact_model)) continue
      children.push(toExactModelNode(model, apiType))
      childPaths.add(model.exact_model)
    }

    node.children = children.sort((left, right) =>
      LOGICAL_LEVEL_RANK[left.level] - LOGICAL_LEVEL_RANK[right.level] || left.path.localeCompare(right.path),
    )
  }

  return rootNodes.sort(compareLogicalRoot)
}

function logicalTreeFromModels(models: ModelMetadata[]): LogicalNode[] {
  const modelIndex = buildModelIndex(models)
  const mountPaths = Array.from(modelIndex.byMount.keys()).sort()
  const nodesByPath = new Map<string, LogicalNode>()
  const rootNodes: LogicalNode[] = []

  const ensureNode = (path: string): LogicalNode => {
    const existing = nodesByPath.get(path)
    if (existing) return existing

    const apiType = inferApiType(path)
    const node: LogicalNode = {
      path,
      label: labelFromPath(path),
      level: path.includes('.') ? 'L3' : 'L2',
      api_type: apiType,
      exact_model_weights: {},
      resolved_exact_model: resolveModelForPath(path, modelIndex),
      children: [],
    }
    nodesByPath.set(path, node)

    const parentPath = parentLogicalPath(path)
    if (parentPath) {
      const parent = ensureNode(parentPath)
      parent.children = appendUniqueNode(parent.children ?? [], node)
    } else {
      rootNodes.push(node)
    }
    return node
  }

  for (const path of mountPaths) {
    const node = ensureNode(path)
    const childPaths = new Set((node.children ?? []).map((child) => child.path))
    for (const model of modelIndex.byMount.get(path) ?? []) {
      if (childPaths.has(model.exact_model)) continue
      node.children = [...(node.children ?? []), toExactModelNode(model, node.api_type)]
      childPaths.add(model.exact_model)
    }
  }

  for (const node of nodesByPath.values()) {
    node.children = (node.children ?? []).sort((left, right) => {
      if (left.level !== right.level) return left.level === 'L1' ? 1 : -1
      return left.path.localeCompare(right.path)
    })
  }

  return rootNodes.sort(compareLogicalRoot)
}

function toMountNode(path: string, apiType: ApiType | undefined, models: ModelMetadata[]): LogicalNode {
  return {
    path,
    label: labelFromPath(path),
    level: 'L2',
    api_type: apiType,
    exact_model_weights: {},
    resolved_exact_model: models[0]?.exact_model,
    children: models.map((model) => toExactModelNode(model, apiType)),
  }
}

function toDirectoryTargetNode(
  target: string,
  apiType: ApiType | undefined,
  modelIndex: ModelIndex,
): LogicalNode {
  const exactModel = modelIndex.byExact.get(target)
  if (exactModel) return toExactModelNode(exactModel, apiType)
  if (target.includes('@')) {
    return {
      path: target,
      label: labelFromPath(target),
      level: 'L1',
      api_type: apiType,
      exact_model_weights: {},
      resolved_exact_model: target,
      locked: true,
    }
  }
  return toMountNode(target, apiType, modelIndex.byMount.get(target) ?? [])
}

function toExactModelNode(model: ModelMetadata, apiType: ApiType | undefined): LogicalNode {
  return {
    path: model.exact_model,
    label: model.provider_model_id,
    level: 'L1',
    api_type: apiType ?? model.api_types[0],
    exact_model_weights: {},
    resolved_exact_model: model.exact_model,
    locked: true,
  }
}

type ModelIndex = {
  byMount: Map<string, ModelMetadata[]>
  byExact: Map<string, ModelMetadata>
}

function buildModelIndex(models: ModelMetadata[]): ModelIndex {
  const byMount = new Map<string, ModelMetadata[]>()
  const byExact = new Map<string, ModelMetadata>()
  for (const model of models) {
    byExact.set(model.exact_model, model)
    for (const mount of model.logical_mounts) {
      const current = byMount.get(mount) ?? []
      current.push(model)
      byMount.set(mount, current)
    }
  }
  return { byMount, byExact }
}

function resolveModelForPath(path: string, modelIndex: ModelIndex): string | undefined {
  return modelIndex.byMount.get(path)?.[0]?.exact_model
}

function buildLogicalDefinitionIndex(
  definitions: RawLogicalDefinition[] | undefined,
): Map<string, RawLogicalDefinition> {
  const result = new Map<string, RawLogicalDefinition>()
  for (const definition of definitions ?? []) {
    const path = asOptionalString(definition.path)
    if (path) {
      result.set(path, definition)
    }
  }
  return result
}

function apiTypeFromLogicalDefinition(definition?: RawLogicalDefinition): ApiType | undefined {
  const value = asOptionalString(definition?.api_type)
  return value && API_TYPES.includes(value as ApiType) ? value as ApiType : undefined
}

function toLogicalDefinitionPolicy(definition?: RawLogicalDefinition): RoutePolicy {
  if (!definition) return {}
  const policy = toRoutePolicy(definition.route_policy)
  const profile = normalizeSchedulerProfile(definition.scheduler_profile) ?? policy.profile
  const required = requiredFeatures(asRecord(definition.min_line))
  return {
    ...policy,
    ...(profile ? { profile } : {}),
    ...(required.length > 0 ? { required_features: required } : {}),
  }
}

function parentLogicalPath(path: string): string | undefined {
  const index = path.lastIndexOf('.')
  return index > 0 ? path.slice(0, index) : undefined
}

function appendUniqueNode(nodes: LogicalNode[], next: LogicalNode): LogicalNode[] {
  if (nodes.some((node) => node.path === next.path)) return nodes
  return [...nodes, next]
}

function compareLogicalRoot(left: LogicalNode, right: LogicalNode): number {
  const leftIndex = LOGICAL_ROOT_ORDER.indexOf(left.path)
  const rightIndex = LOGICAL_ROOT_ORDER.indexOf(right.path)
  if (leftIndex !== rightIndex) {
    if (leftIndex === -1) return 1
    if (rightIndex === -1) return -1
    return leftIndex - rightIndex
  }
  return left.path.localeCompare(right.path)
}

function computeAIStatus(
  providers: ProviderView[],
  localModels: LocalModel[],
  routingView: GlobalRoutingView,
): AIStatus {
  const models = [
    ...providers
      .filter((provider) => provider.config.enabled)
      .flatMap((provider) => provider.status.discovered_models),
    ...localModels,
  ]
  const cloudProviderCount = providers.filter((provider) =>
    provider.config.enabled && (
      provider.config.provider_runtime_type === 'cloud_api' ||
      provider.config.provider_runtime_type === 'proxy_unknown'
    ),
  ).length
  const healthCounts: Record<ModelHealthStatus, number> = {
    available: models.filter((model) => model.health.status === 'available').length,
    degraded: models.filter((model) => model.health.status === 'degraded').length,
    unavailable: models.filter((model) => model.health.status === 'unavailable').length,
  }

  return {
    state: cloudProviderCount === 0 && models.length === 0
      ? 'disabled'
      : cloudProviderCount <= 1
        ? 'single_provider'
        : 'multi_provider',
    provider_count: cloudProviderCount,
    model_count: models.length,
    default_routing_ok: routingView.logical_tree.length > 0,
    health_counts: healthCounts,
    quota_warnings: models.filter((model) =>
      model.health.quota_state === 'near_limit' ||
      model.health.quota_state === 'exhausted',
    ).length,
    inventory_ok: providers.every((provider) => provider.status.model_sync_status === 'ok'),
  }
}

function toLogicalItems(raw: unknown): Record<string, LogicalRouteItem> {
  const items = Array.isArray(raw) ? raw : []
  return Object.fromEntries(items.map((value, index) => {
    const item = asRecord(value)
    const name = asNonEmptyString(item.name, `item-${index}`)
    const weight = asNumber(item.weight, 1)
    return [
      name,
      {
        target: asNonEmptyString(item.target, name),
        weight,
        default_weight: asNumber(item.default_weight, weight),
        source: asOptionalString(item.source),
        weight_source: asOptionalString(item.weight_source),
      },
    ]
  }))
}

function toRoutePolicy(raw: unknown): RoutePolicy {
  const value = asRecord(raw)
  const profileValue = lockedValue(value.profile)
  const required = asRecord(lockedValue(value.required_features))
  return {
    profile: normalizeSchedulerProfile(profileValue),
    local_only: asOptionalBoolean(lockedValue(value.local_only)),
    required_features: requiredFeatures(required),
    allowed_provider_instances: toStringArray(lockedValue(value.allowed_provider_instances)),
    blocked_provider_instances: toStringArray(lockedValue(value.blocked_provider_instances)),
    max_estimated_cost_usd: asOptionalNumber(lockedValue(value.max_estimated_cost_usd)),
  }
}

function requiredFeatures(raw: RawRecord): string[] {
  const features: string[] = []
  if (raw.streaming === true) features.push('streaming')
  if (raw.tool_call === true) features.push('tool_calling')
  if (raw.json_schema === true) features.push('json_output')
  if (raw.web_search === true) features.push('web_search')
  if (raw.vision === true) features.push('vision')
  return features
}

/** The Provider the scheduler writes for a Zone with an SN account: a `zone-aicc` instance whose address is the SN. */
export const MANAGED_SN_PROVIDER = 'sn-aicc-provider'
export const MANAGED_SN_PROVIDER_NAME = 'SN Router'
export const SN_PROVIDER_CHANGED = 'buckyos:sn-provider-changed'

export interface SnProviderStatus {
  state: 'missing' | 'disabled' | 'enabled' | 'conflict'
  settings_revision: number
}

export function validationCanProceed(validation: ValidationResult): boolean {
  const blockingDetails = validation.error_details?.filter((error) => error.kind !== 'balance') ?? []
  const hasBlockingError = blockingDetails.length > 0
    || (!validation.error_details?.length && validation.errors.some((error) => !error.toLowerCase().includes('balance')))
  return !hasBlockingError && validation.base_url_reachable && validation.auth_valid
}

export class SnValidationError extends Error {}

export async function validateSnRouter(api: Pick<AICCMgr, 'validateConnection'>, baseUrl: string): Promise<WizardDraft> {
  const draft: WizardDraft = {
    provider_profile_id: 'zone-aicc',
    provider_instance_name: MANAGED_SN_PROVIDER,
    display_name: MANAGED_SN_PROVIDER_NAME,
    base_url: baseUrl,
    operation_base_urls: {},
    protocol_adapters: [],
    auth_mode: 'dynamic_login',
    api_key: '',
    auto_sync_models: true,
  }
  const checked = await api.validateConnection(draft)
  if (!validationCanProceed(checked)) {
    throw new SnValidationError(checked.error_details?.find(detail => detail.kind !== 'balance')?.message ?? checked.errors[0])
  }
  return draft
}

export function mockSnProviderStatus(): SnProviderStatus {
  const snapshot = mockAiccProvider().fetchSnapshotSync()
  const managed = snapshot.providers.find(item => item.config.provider_instance_name === MANAGED_SN_PROVIDER)
  return {
    state: !managed ? 'missing' : managed.config.enabled ? 'enabled' : 'disabled',
    settings_revision: snapshot.settingsRevision,
  }
}

export async function enableSnProvider(status: SnProviderStatus, baseUrl: string): Promise<void> {
  const api = isMockRuntime() ? mockAiccProvider() : new BuckyOSAiccProvider()
  if (status.state === 'missing') {
    await api.addProvider(await validateSnRouter(api, baseUrl))
  } else if (status.state === 'disabled') {
    await api.setProviderEnabled(MANAGED_SN_PROVIDER, true, status.settings_revision)
  } else {
    return
  }
  window.dispatchEvent(new Event(SN_PROVIDER_CHANGED))
}

/** The SN's own protocol: the managed instance of a Zone activated before `sn-aicc-provider`; no longer added. */
export const LEGACY_SN_PROVIDER_PROFILE = 'sn'

function providerDisplayName(providerType: ProviderType, instanceName: string): string {
  if (instanceName === MANAGED_SN_PROVIDER) return MANAGED_SN_PROVIDER_NAME
  return BUILTIN_PROVIDER_NAMES.find(([profile]) => profile === providerType)?.[1]
    ?? labelFromPath(instanceName)
}

/** The legacy managed instance. Unlike `sn-aicc-provider` it cannot be added back, so it is not offered for deletion. */
export function isLegacySnProvider(provider: ProviderView): boolean {
  return provider.config.provider_profile_id === LEGACY_SN_PROVIDER_PROFILE
    && provider.config.auth_mode === 'dynamic_login'
}

export function isManagedSnProvider(provider: ProviderView): boolean {
  return provider.config.provider_instance_name === MANAGED_SN_PROVIDER || isLegacySnProvider(provider)
}

/** The Known Provider of the Zone's own model Apps: its one instance (`local`) is registered by `local-models`. */
export const LOCAL_MODELS_PROVIDER_PROFILE = 'buckyos-local'

export function isLocalModelsProvider(provider: ProviderView): boolean {
  return provider.config.provider_profile_id === LOCAL_MODELS_PROVIDER_PROFILE
}

function inferPricingMode(models: ModelMetadata[]): PricingMode {
  return models.some((model) =>
    model.pricing.input_token_usd != null ||
    model.pricing.output_token_usd != null ||
    model.pricing.cache_input_token_usd != null ||
    model.pricing.estimated_cost_usd != null,
  ) ? 'per_token' : 'unknown'
}

function inferApiType(path: string): ApiType | undefined {
  const exact = API_TYPES.find((type) => path === type)
  if (exact) return exact
  const known = API_TYPES.find((type) => path.startsWith(`${type}.`))
  if (known) return known
  if (path.startsWith('llm.')) return 'llm'
  if (path.startsWith('embedding.')) return 'embedding.text'
  if (path.startsWith('image.')) return 'image.txt2img'
  if (path.startsWith('vision.')) return 'vision.ocr'
  if (path.startsWith('audio.')) return 'audio.tts'
  if (path.startsWith('video.')) return 'video.generate'
  if (path.startsWith('agent.')) return 'agent.computer_use'
  return undefined
}

function labelFromPath(path: string): string {
  return path
    .split(/[.@_-]/)
    .filter(Boolean)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(' ')
}

function lockedValue(value: unknown): unknown {
  const record = asRecord(value)
  return 'value' in record ? record.value : value
}

function normalizeRuntimeType(value: unknown): ProviderRuntimeType {
  if (value === 'local_inference' || value === 'cloud_api' || value === 'proxy_unknown') {
    return value
  }
  return 'proxy_unknown'
}

function normalizeProviderType(value: unknown): ProviderType {
  return asOptionalString(value) ?? 'custom'
}

function normalizeAuthMode(value: unknown): ProviderConfig['auth_mode'] {
  return value === 'dynamic_login' ? 'dynamic_login' : value === 'api_key' ? 'api_key' : undefined
}

function timestampFromMs(value: number | undefined): string | undefined {
  return value == null ? undefined : new Date(value).toISOString()
}

function toProviderSetupCatalog(
  catalog: RawProviderCatalogResponse,
  adapters: RawProtocolAdapterListResponse,
): ProviderSetupCatalog {
  const providers = (Array.isArray(catalog.providers) ? catalog.providers : [])
    .map((item) => {
      const entry = asRecord(item)
      const provider_profile_id = normalizeProviderType(entry.provider_profile_id)
      if (provider_profile_id === 'custom') return null
      return {
        provider_profile_id,
        display_name: providerDisplayName(
          provider_profile_id,
          asNonEmptyString(entry.display_name, provider_profile_id),
        ),
        base_url: asNonEmptyString(entry.base_url, ''),
        region_base_urls: asStringRecord(entry.region_base_urls),
        operation_base_urls: asStringRecord(entry.operation_base_urls),
        protocol_adapter_id: asNonEmptyString(entry.protocol_adapter_id, ''),
        extra_protocol_adapters: toStringArray(entry.extra_protocol_adapters),
        discovery_behavior_id: asNonEmptyString(entry.discovery_behavior_id, ''),
        provider_rules_id: asOptionalString(entry.provider_rules_id),
        model_driver_overrides: asStringRecord(entry.model_driver_overrides),
        rules_catalog: isRecord(entry.rules_catalog) ? entry.rules_catalog : undefined,
        ui_hints: asRecord(entry.ui_hints),
        category: asOptionalString(asRecord(entry.ui_hints).category),
        description: asOptionalString(asRecord(entry.ui_hints).description),
        credential_optional: asRecord(asRecord(entry.ui_hints).credential).required === false,
        setup_group: toProviderSetupGroup(entry.ui_hints),
        endpoint_hints: toProviderEndpointHints(entry.ui_hints),
        connection_fields: toProviderConnectionFields(entry.ui_hints),
        selectable_inventory_models: toSelectableInventoryModels(entry.ui_hints),
      }
    })
    .filter((item): item is NonNullable<typeof item> => item !== null)
  const protocol_clients = (Array.isArray(adapters.adapters) ? adapters.adapters : [])
    .map(asRecord)
    .filter((adapter) => adapter.custom_provider_selectable === true)
    .map((adapter) => {
      const protocol_adapter_id = asNonEmptyString(adapter.protocol_adapter_id, '')
      return {
        protocol_family_id: asNonEmptyString(adapter.protocol_family_id, ''),
        protocol_adapter_id,
        display_name: protocolClientLabel(protocol_adapter_id),
        default_base_url: asNonEmptyString(adapter.default_base_url, '{base}'),
      }
    })
    .sort((a, b) => a.display_name.localeCompare(b.display_name))
  return {
    generation: asNumber(catalog.generation, 0),
    providers: sortProviderProfiles(providers),
    protocol_clients,
  }
}

/** `legacy-*` clients are the ecosystem-style variants generic endpoints implement. */
function protocolClientLabel(protocolAdapterId: string): string {
  const legacy = protocolAdapterId.startsWith('legacy-')
  const id = legacy ? protocolAdapterId.slice('legacy-'.length) : protocolAdapterId
  const label = id.startsWith('openai-') ? `OpenAI ${labelFromPath(id.slice('openai-'.length))}` : labelFromPath(id)
  return legacy ? `${label} (compatible)` : label
}

function toSelectableInventoryModels(value: unknown): SelectableInventoryModel[] {
  const declared = asRecord(value).selectable_inventory_models
  if (!Array.isArray(declared)) return []
  const result: SelectableInventoryModel[] = []
  const seen = new Set<string>()
  for (const item of declared) {
    const entry = asRecord(item)
    const id = asOptionalString(entry.id)
    if (!id || seen.has(id)) continue
    seen.add(id)
    result.push({ id, label: asOptionalString(entry.label) ?? id })
  }
  return result
}

function toProviderSetupGroup(value: unknown): KnownProviderProfile['setup_group'] {
  const group = asRecord(asRecord(value).setup_group)
  const id = asOptionalString(group.id)
  const displayName = asOptionalString(group.display_name)
  const accountType = asOptionalString(group.account_type)
  const accountTypeLabel = asOptionalString(group.account_type_label)
  if (!id || !displayName || !accountType || !accountTypeLabel) return undefined
  return {
    id,
    display_name: displayName,
    account_type: accountType,
    account_type_label: accountTypeLabel,
    default: group.default === true,
  }
}

function sortProviderProfiles<T extends { provider_profile_id: ProviderType; display_name: string }>(providers: T[]): T[] {
  return [...providers].sort((left, right) => {
    const leftRank = PROVIDER_INFLUENCE_ORDER.get(left.provider_profile_id) ?? Number.MAX_SAFE_INTEGER
    const rightRank = PROVIDER_INFLUENCE_ORDER.get(right.provider_profile_id) ?? Number.MAX_SAFE_INTEGER
    return leftRank - rightRank || left.display_name.localeCompare(right.display_name)
  })
}

function toProviderConnectionFields(value: unknown): KnownProviderProfile['connection_fields'] {
  const instanceFields = asRecord(asRecord(value).instance_fields)
  const result: KnownProviderProfile['connection_fields'] = {}
  for (const name of ['region', 'workspace', 'account', 'policy_region'] as const) {
    const field = asRecord(instanceFields[name])
    const mode = asOptionalString(field.mode)
    if (mode !== 'optional' && mode !== 'required') continue
    result[name] = {
      mode,
      default_value: asOptionalString(field.default_value),
      allowed_values: toStringArray(field.allowed_values),
    }
  }
  return result
}

function toProviderEndpointHints(value: unknown): KnownProviderProfile['endpoint_hints'] {
  const entries = asRecord(asRecord(value).access_endpoints)
  const result: KnownProviderProfile['endpoint_hints'] = {}
  for (const [id, raw] of Object.entries(entries)) {
    const hint = asRecord(raw)
    const label = asOptionalString(hint.label)
    if (!label) continue
    result[id] = { label, description: asOptionalString(hint.description) }
  }
  return result
}

/** A `settings_revision_conflict` of an AICC call. Every AICC error is a detailed kRPC error: its `code` beside the
 * text and the whole `AiccError` as `data` (`details`: expected / actual revision); the text is never parsed. */
export function parseSettingsConflict(error: unknown): SettingsRevisionConflictError | null {
  const record = asRecord(error)
  if (record.code !== 'settings_revision_conflict') return null
  const details = asRecord(asRecord(record.data).details)
  return new SettingsRevisionConflictError(
    asOptionalNumber(details.expected_revision),
    asOptionalNumber(details.actual_revision),
  )
}

function normalizeHealthStatus(value: unknown, fallback: ModelHealthStatus): ModelHealthStatus {
  if (value === 'degraded' || value === 'unavailable') return value
  if (value === 'available' || value === 'healthy') return 'available'
  return fallback
}

function normalizeQuotaState(value: unknown): ModelMetadata['health']['quota_state'] {
  if (value === 'normal' || value === 'near_limit' || value === 'exhausted') return value
  return 'unknown'
}

function normalizePrivacy(value: unknown, runtimeType: ProviderRuntimeType): ModelMetadata['attributes']['privacy'] {
  if (
    value === 'local' ||
    value === 'cloud' ||
    value === 'private_safe' ||
    value === 'public_cloud' ||
    value === 'unknown'
  ) {
    return value
  }
  if (runtimeType === 'local_inference') return 'local'
  if (runtimeType === 'proxy_unknown') return 'private_safe'
  return 'public_cloud'
}

function normalizeLatencyClass(value: unknown): ModelMetadata['attributes']['latency_class'] {
  if (value === 'fast' || value === 'normal' || value === 'slow') return value
  return 'unknown'
}

function normalizeCostClass(value: unknown): ModelMetadata['attributes']['cost_class'] {
  if (value === 'low' || value === 'medium' || value === 'high') return value
  return 'unknown'
}

function normalizeTier(value: unknown): ModelMetadata['attributes']['tier'] {
  if (value === 'flagship' || value === 'mid' || value === 'nano') return value
  return undefined
}

function normalizeSchedulerProfile(value: unknown): SchedulerProfile | undefined {
  if (
    value === 'latency_first' ||
    value === 'quality_first' ||
    value === 'balanced' ||
    value === 'local_first' ||
    value === 'strict_local'
  ) {
    return value
  }
  return undefined
}

function toApiTypes(value: unknown): ApiType[] {
  const apiTypes = toStringArray(value).filter((item): item is ApiType =>
    API_TYPES.includes(item as ApiType),
  )
  return apiTypes.length > 0 ? apiTypes : ['llm']
}

function toStringArray(value: unknown): string[] {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === 'string' && item.trim().length > 0)
    : []
}

function toStringArrayArray(value: unknown): string[][] {
  return Array.isArray(value)
    ? value
        .map(toStringArray)
        .filter((combination) => combination.length >= 2)
    : []
}

function toValidationErrorDetails(
  value: unknown,
  fallbackErrors: unknown,
): ValidationResult['error_details'] {
  if (Array.isArray(value)) {
    const details = value
      .map((item) => {
        const record = asRecord(item)
        const kind = asOptionalString(record.kind)
        const message = asOptionalString(record.message)
        if (
          !message ||
          !['configuration', 'base_url', 'authentication', 'protocol', 'models', 'balance'].includes(kind ?? '')
        ) {
          return null
        }
        return { kind, message }
      })
      .filter((item): item is NonNullable<ValidationResult['error_details']>[number] => item !== null)
    if (details.length > 0) return details
  }

  return toStringArray(fallbackErrors).map((message) => {
    const lower = message.toLowerCase()
    const kind = lower.includes('api_key') || lower.includes('auth') || lower.includes('token')
      ? 'authentication'
      : lower.includes('base_url') || lower.includes('url') || lower.includes('connect')
        ? 'base_url'
        : 'models'
    return { kind, message }
  })
}

function asNumberRecord(value: unknown): Record<string, number> {
  const record = asRecord(value)
  return Object.fromEntries(Object.entries(record)
    .map(([key, item]) => [key, asOptionalNumber(item)])
    .filter((entry): entry is [string, number] => entry[1] != null))
}

function asStringRecord(value: unknown): Record<string, string> {
  return Object.fromEntries(
    Object.entries(asRecord(value))
      .filter((entry): entry is [string, string] => typeof entry[1] === 'string'),
  )
}

function asRecord(value: unknown): RawRecord {
  return isRecord(value) ? value : {}
}

function isRecord(value: unknown): value is RawRecord {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function asNonEmptyString(value: unknown, fallback: string): string {
  return typeof value === 'string' && value.trim() ? value : fallback
}

function asOptionalString(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value : undefined
}

function asNumber(value: unknown, fallback: number): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : fallback
}

function asOptionalNumber(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}

function asBoolean(value: unknown, fallback: boolean): boolean {
  return typeof value === 'boolean' ? value : fallback
}

function asOptionalBoolean(value: unknown): boolean | undefined {
  return typeof value === 'boolean' ? value : undefined
}

const API_TYPES: ApiType[] = [
  'llm',
  'embedding.text',
  'embedding.multimodal',
  'decision',
  'rerank',
  'image.txt2img',
  'image.img2img',
  'image.inpaint',
  'image.upscale',
  'image.bg_remove',
  'vision.ocr',
  'vision.caption',
  'vision.detect',
  'vision.segment',
  'audio.tts',
  'audio.asr',
  'audio.caption',
  'audio.music',
  'audio.enhance',
  'video.generate',
  'video.edit',
  'video.extend',
  'video.upscale',
  'agent.computer_use',
]

const LOGICAL_ROOT_ORDER = ['llm', 'image', 'audio', 'video', 'embedding', 'decision', 'rerank', 'agent', 'agent_runtime', 'multimodal']
// Directory children sort L3 (mount) -> L2 (target) -> L1 (exact model), then by path.
const LOGICAL_LEVEL_RANK: Record<LogicalNode['level'], number> = { L3: 0, L2: 1, L1: 2 }
