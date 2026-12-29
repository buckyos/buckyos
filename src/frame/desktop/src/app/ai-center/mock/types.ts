import type { OnUnavailable, UsecaseCoverageChange, UsecaseRequirement } from '../datamodel/usecases'

// ========== Enums ==========

export type ProviderType = string

export type ProviderRuntimeType = 'local_inference' | 'cloud_api' | 'proxy_unknown'
export type ProviderOrigin = 'system_config' | 'user_config' | 'builtin' | 'provider_claimed'
export type AuthMode = 'api_key' | 'dynamic_login'
export type AuthStatus = 'ok' | 'expired' | 'invalid' | 'unknown'
export type ModelSyncStatus = 'ok' | 'syncing' | 'failed'
export type AISystemState = 'disabled' | 'single_provider' | 'multi_provider'

export type ApiNamespace =
  | 'llm' | 'embedding' | 'decision' | 'rerank' | 'image' | 'vision' | 'audio' | 'video' | 'agent'

export type ApiType =
  | 'llm'
  | 'embedding.text' | 'embedding.multimodal'
  | 'decision' | 'rerank'
  | 'image.txt2img' | 'image.img2img' | 'image.inpaint' | 'image.upscale' | 'image.bg_remove'
  | 'vision.ocr' | 'vision.caption' | 'vision.detect' | 'vision.segment'
  | 'audio.tts' | 'audio.asr' | 'audio.caption' | 'audio.music' | 'audio.enhance'
  | 'video.generate' | 'video.edit' | 'video.extend' | 'video.upscale'
  | 'agent.computer_use'

export type ModelHealthStatus = 'available' | 'degraded' | 'unavailable'
export type QuotaState = 'normal' | 'near_limit' | 'exhausted' | 'unknown'
export type SchedulerProfile =
  | 'latency_first' | 'quality_first' | 'balanced' | 'local_first' | 'strict_local'
export type PricingMode = 'per_token' | 'subscription' | 'free_quota' | 'unknown'

// ========== Inventory / Models ==========

export interface ModelMetadata {
  provider_model_id: string
  provider_actual_model_id?: string
  provider_options?: unknown
  exact_model: string
  variant?: string
  model_driver: string
  parameter_scale?: string
  api_types: ApiType[]
  logical_mounts: string[]
  capabilities: {
    streaming: boolean
    tool_call: boolean
    json_schema: boolean
    web_search: boolean
    unsupported_feature_combinations?: string[][]
    vision: boolean
    max_context_tokens?: number
    max_output_tokens?: number
  }
  attributes: {
    local: boolean
    privacy: 'local' | 'cloud' | 'private_safe' | 'public_cloud' | 'unknown'
    quality_score?: number
    latency_class: 'fast' | 'normal' | 'slow' | 'unknown'
    cost_class: 'low' | 'medium' | 'high' | 'unknown'
    tier?: 'flagship' | 'mid' | 'nano'
  }
  pricing: {
    input_token_usd?: number
    output_token_usd?: number
    cache_input_token_usd?: number
    estimated_cost_usd?: number
  }
  health: {
    status: ModelHealthStatus
    p50_latency_ms?: number
    p95_latency_ms?: number
    error_rate_5m?: number
    quota_state: QuotaState
  }
}

export interface ProviderInventory {
  provider_instance_name: string
  name?: string
  provider_type: ProviderRuntimeType
  provider_profile_id: string
  protocol_adapter_id: string
  provider_origin: ProviderOrigin
  version?: string
  inventory_revision?: string
  filtered_capabilities?: FilteredProviderCapability[]
  models: ModelMetadata[]
}

// ========== Provider ==========

export interface ProviderConfig {
  discovered_model_ids?: string[]
  rules_catalog?: Record<string, unknown>
  resolved_model_rules?: Record<string, Record<string, unknown>>
  provider_rules_id?: string
  instance_rules?: Record<string, unknown>
  id: string
  name: string
  enabled: boolean
  provider_type: ProviderType
  provider_instance_name: string
  provider_runtime_type: ProviderRuntimeType
  provider_profile_id: string
  protocol_adapter_id: string
  /** A custom instance's protocol clients, the default first; fixed once the instance is added. */
  protocol_adapters?: ProviderProtocolAdapter[]
  provider_origin: ProviderOrigin
  auth_mode?: AuthMode
  credential_configured: boolean
  base_url: string
  auto_sync_models: boolean
  created_at: string
  /** Manually marked faulty: routing is unchanged, calls are not sent to it. */
  marked_faulty?: boolean
}

export interface ProviderStatus {
  provider_id: string
  is_connected: boolean
  auth_status: AuthStatus
  usage_supported: boolean
  balance_supported: boolean
  discovered_models: ModelMetadata[]
  model_sync_status: ModelSyncStatus
  last_verified_at?: string
  last_model_sync_at?: string
}

export interface ProviderAccountStatus {
  provider_instance_name: string
  usage_supported: boolean
  cost_supported: boolean
  balance_supported: boolean
  pricing_mode: PricingMode
  usage_value?: number
  estimated_cost?: number
  balance_unit?: string
  balance_value?: number
  topup_url?: string
}

/** What the SN at a `zone-aicc` instance's configured address last said about this Zone's AI access. */
export interface ProviderUpstream {
  /** `ready`, `pending`, `switching`, `blocked` or `ineligible`; a newer SN may send another. */
  state: string
  /** The AICC that really serves this Zone; only with `ready`. */
  base_url?: string
  recharge_url?: string
  manage_url?: string
  /** The SN's own text for a state that is not ready. */
  message?: string
}

export interface ProviderView {
  config: ProviderConfig
  inventory: ProviderInventory
  status: ProviderStatus
  account: ProviderAccountStatus
  /** Absent unless the instance's configured address is an SN that answered. */
  upstream?: ProviderUpstream
}

// ========== Usage ==========

export interface UsageEvent {
  id: string
  timestamp: string
  provider_instance_name: string
  exact_model: string
  requested_model: string
  api_type: ApiType
  tenant_id: string
  user_id?: string
  app_id?: string
  agent_id?: string
  session_id?: string
  tokens_in?: number
  tokens_out?: number
  token_equivalent?: number
  estimated_cost?: number
  finance_snapshot?: UsageFinanceSnapshot
  /** AI Credit charged (decimal string) and how (`charged`, `free`, `unpriced`, `unknown_usage`). */
  credit?: string
  credit_status?: 'charged' | 'free' | 'unpriced' | 'unknown_usage'
  /** `type:*` / `group:*` of the charged user at the time of the call. */
  subjects?: string[]
  /** The exact model the usecase's "when unavailable" policy replaced. */
  fallback_from?: string
  status: 'success' | 'failed' | 'pending' | 'cancelled' | 'unknown'
}

export interface UsageFinanceSnapshot {
  amount?: number
  currency?: string
  provider_trace_id?: string
  billing?: unknown
}

export interface UsageSummary {
  total_tokens: number
  total_requests: number
  finance_totals: Money[]
  finance_complete: boolean
  /** AI Credit charged (decimal string); not complete when a charge is unpriced or its outcome unknown. */
  credit_total: string
  credit_complete: boolean
  today_tokens: number
  this_month_tokens: number
  by_api_namespace: Record<ApiNamespace, number>
  by_provider: Record<string, number>
  by_model: Record<string, number>
  by_app: Record<string, number>
}

export interface UsageTrendPoint {
  timestamp: string
  tokens: number
  finance_totals: Money[]
}

export interface Money {
  amount: number
  currency: string
}

// ========== Routing ==========

export interface LogicalRouteItem {
  target: string
  weight: number
  default_weight?: number
  source?: string
  weight_source?: string
}

export interface RoutePolicy {
  profile?: SchedulerProfile
  local_only?: boolean
  required_features?: string[]
  allowed_provider_instances?: string[]
  blocked_provider_instances?: string[]
  max_estimated_cost_usd?: number
}

export interface LogicalNode {
  path: string
  label: string
  level: 'L3' | 'L2' | 'L1'
  api_type?: ApiType
  items?: Record<string, LogicalRouteItem>
  exact_model_weights: Record<string, number>
  policy?: RoutePolicy
  locked?: boolean
  children?: LogicalNode[]
  resolved_exact_model?: string
}

export interface GlobalRoutingView {
  logical_tree: LogicalNode[]
  global_exact_model_weights: Record<string, number>
  provider_weights: Record<string, number>
  policy: RoutePolicy
  revision?: string
}

export interface RouteTrace {
  request_id: string
  outcome?: string
  session_id?: string
  api_type: ApiType
  requested_model: string
  requested_model_type: 'exact' | 'logical'
  resolved_logical_path?: string
  selected_exact_model?: string
  selected_provider_instance_name?: string
  selected_provider_model_id?: string
  provider_trace_id?: string
  /** The route's pre-call estimate, in the Provider's own currency. */
  pricing_snapshot?: {
    estimated_cost?: number
    currency?: string
  }
  created_at_ms?: number
  latency_ms?: number
  duration_ms?: number
  ranked_candidates: Array<{
    exact_model: string
    final_score?: number
    selected: boolean
    pricing_snapshot?: RouteTrace['pricing_snapshot']
    exact_model_weight?: number
    provider_weight?: number
    preference_score_inputs?: {
      exact_model_weight: number
      provider_weight: number
      combined_weight: number
      preference_penalty: number
      exact_model_weight_effect: string
      provider_weight_effect: string
    }
    score_inputs?: {
      cost: number
      quality: number
      preference: number
      cache: number
      local: number
    }
  }>
  filtered_candidates: Array<{ exact_model: string; reason: string }>
  /** Set when the answer did not come from the usecase's own model. */
  fallback?: RouteFallback
  session_sticky_hit: boolean
  scheduler_profile: SchedulerProfile
  user_summary?: {
    display_name: string
    model_family: string
    provider_origin: 'cloud' | 'local' | 'proxy_unknown'
    reason_short: string
    was_fallback: boolean
    was_failover: boolean
  }
  warnings: string[]
}

/** `coverage`: the usecase has no model and the fallback LLM served it (`from` the usecase, `to` `llm.fallback`);
 * `unavailable`: its model failed and its "when unavailable" policy served it (`from`/`to` exact models). */
export interface RouteFallback {
  kind: 'coverage' | 'unavailable'
  from: string
  to: string
  policy?: OnUnavailable
  reason?: string
}

// ========== Local Model ==========

export interface LocalModel extends ModelMetadata {
  id: string
  name: string
  size_bytes?: number
  status: 'ready' | 'loading' | 'error'
  last_used_at?: string
}

// ========== System ==========

export interface AIStatus {
  state: AISystemState
  provider_count: number
  model_count: number
  default_routing_ok: boolean
  health_counts: Record<ModelHealthStatus, number>
  quota_warnings: number
  inventory_ok: boolean
}

// ========== Wizard ==========

/** How the instance secret is presented to one protocol client. */
export interface ProviderClientCredential {
  kind: 'bearer' | 'named_header'
  header_name?: string
}

/** One protocol client of a custom instance: `{base}` is the instance base URL, `{origin}` its scheme and host. */
export interface ProviderProtocolAdapter {
  id: string
  base_url?: string
  credential?: ProviderClientCredential
}

export type ProviderProbeStatus = 'present' | 'unauthorized' | 'absent' | 'unknown'

export interface ProviderProbeEvidence {
  method: string
  url: string
  http_status?: number
  error?: string
}

export interface ProviderProbeClient {
  protocol_adapter_id: string
  protocol_family_id: string
  status: ProviderProbeStatus
  evidence: ProviderProbeEvidence
  selected: boolean
  needs_confirmation: boolean
  base_url?: string
  credential?: ProviderClientCredential
}

export interface ProviderProbeFamily {
  protocol_family_id: string
  status: ProviderProbeStatus
  evidence: ProviderProbeEvidence
  credential?: ProviderClientCredential
  models: string[]
}

export interface ProviderProbeSoftware {
  provider_profile_id: string
  display_name: string
  evidence: ProviderProbeEvidence
}

/** `provider.probe`: what an endpoint serves, and the client list it suggests. */
export interface ProviderProbeResult {
  base_url: string
  recognized: ProviderProbeSoftware[]
  families: ProviderProbeFamily[]
  clients: ProviderProbeClient[]
  protocol_adapters: ProviderProtocolAdapter[]
  needs_confirmation: boolean
}

/** A custom endpoint's clients come from a probe, or are listed by hand in advanced mode. */
export type CustomProviderMode = 'probe' | 'advanced'

export interface WizardDraft {
  rules_config_json?: string
  rules_settings_revision?: number
  provider_rules_id?: string
  model_driver_overrides_json?: string
  server_default_routes_json?: string
  provider_instance_name?: string
  provider_profile_id: ProviderType | null
  display_name: string
  base_url: string
  operation_base_urls: Record<string, string>
  /** A custom instance's protocol clients, the default first. */
  protocol_adapters: ProviderProtocolAdapter[]
  custom_mode?: CustomProviderMode
  /** The last probe of `base_url` with `api_key`; editing either clears it. */
  probe?: ProviderProbeResult
  /** The user reviewed the clients the probe could not decide. */
  probe_confirmed?: boolean
  /** Model names for an endpoint without a model list (advanced mode). */
  manual_models?: string[]
  region?: string
  workspace?: string
  account?: string
  policy_region?: string
  auth_mode: AuthMode
  api_key: string
  /** The Provider works without a key: a custom endpoint, or a profile whose credential is optional. */
  credential_optional?: boolean
  auto_sync_models: boolean
  discovery_behavior_id?: string
  /** Complete profile-owned list used to derive exclusions for live discovery. */
  selectable_inventory_models?: string[]
  /** Subset of `selectable_inventory_models`; undefined publishes all of them. */
  selected_inventory_models?: string[]
}

export interface SelectableInventoryModel {
  id: string
  label: string
}

export interface KnownProviderProfile {
  provider_profile_id: ProviderType
  display_name: string
  base_url: string
  region_base_urls: Record<string, string>
  operation_base_urls?: Record<string, string>
  protocol_adapter_id: string
  extra_protocol_adapters: string[]
  discovery_behavior_id: string
  provider_rules_id?: string
  model_driver_overrides?: Record<string, string>
  rules_catalog?: Record<string, unknown>
  ui_hints: Record<string, unknown>
  /** `ui_hints.category`: `gateway` for self-hosted software and gateways. */
  category?: string
  description?: string
  /** `ui_hints.credential.required` is false: the instance may carry no key. */
  credential_optional?: boolean
  endpoint_hints: Record<string, ProviderEndpointHint>
  connection_fields: Partial<Record<'region' | 'workspace' | 'account' | 'policy_region', ProviderConnectionField>>
  setup_group?: ProviderSetupGroup
  /** Models whose account entitlement cannot be inferred from discovery. */
  selectable_inventory_models?: SelectableInventoryModel[]
}

export interface ProviderSetupGroup {
  id: string
  display_name: string
  account_type: string
  account_type_label: string
  default: boolean
}

export interface ProviderEndpointHint {
  label: string
  description?: string
}

export interface ProviderConnectionField {
  mode: 'optional' | 'required'
  default_value?: string
  allowed_values: string[]
}

/** A protocol client a custom instance may list. */
export interface ProtocolClientOption {
  protocol_adapter_id: string
  protocol_family_id: string
  display_name: string
  /** The base URL template the client uses when an item names none. */
  default_base_url: string
}

export interface ProviderSetupCatalog {
  /** The metadata generation the catalog was built from. */
  generation: number
  providers: KnownProviderProfile[]
  protocol_clients: ProtocolClientOption[]
}

export interface FilteredProviderCapability {
  provider_model_id: string
  protocol_adapter_id: string
  api_type: string
  operation_id: string | null
  reason: string
}

export interface ValidationResult {
  filtered_capabilities?: FilteredProviderCapability[]
  models_recognized?: string[]
  unmatched_models?: unknown[]
  unavailable_presets?: unknown[]
  /** Every usecase of the Zone before and after the Provider is added. */
  usecase_coverage?: UsecaseCoverageChange[]
  warnings?: string[]
  base_url_reachable: boolean
  auth_valid: boolean
  models_discovered: string[]
  balance_available: boolean
  errors: string[]
  error_details?: ValidationErrorDetail[]
  resolved_protocol_adapter_id?: string
}

export interface ValidationErrorDetail {
  kind: 'configuration' | 'base_url' | 'authentication' | 'protocol' | 'models' | 'balance'
  message: string
}

// ========== Store Snapshot ==========

export interface StoreSnapshot {
  providers: ProviderView[]
  usageEvents: UsageEvent[]
  routingView: GlobalRoutingView
  routeTraces: RouteTrace[]
  localModels: LocalModel[]
  aiStatus: AIStatus
  settingsRevision: number
  /** Hard requirements of each usecase, from its logical definition. */
  usecaseRequirements: Record<string, UsecaseRequirement>
}
