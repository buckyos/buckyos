import { z } from 'zod'
import { parseProviderAdvancedRules } from '../../../../../api/provider_model_selection'
import type { ProviderProbeResult, WizardDraft } from '../../../../../api/aicc_mgr'

export const wizardDraftSchema = z.object({
  provider_rules_id: z.string().optional(),
  model_driver_overrides_json: z.string().optional(),
  server_default_routes_json: z.string().optional(),
  provider_instance_name: z.string().trim().min(1).max(64).optional(),
  provider_profile_id: z.string().trim().min(1).max(64).nullable(),
  display_name: z.string().trim().max(80),
  base_url: z.string().trim(),
  operation_base_urls: z.record(z.string(), z.string()),
  protocol_adapters: z.array(z.object({
    id: z.string().trim().min(1),
    base_url: z.string().trim().min(1).optional(),
    credential: z.object({
      kind: z.enum(['bearer', 'named_header']),
      header_name: z.string().trim().min(1).optional(),
    }).optional(),
  })),
  custom_mode: z.enum(['probe', 'advanced']).optional(),
  probe: z.custom<ProviderProbeResult>().optional(),
  probe_confirmed: z.boolean().optional(),
  manual_models: z.array(z.string()).optional(),
  region: z.string().optional(),
  workspace: z.string().optional(),
  account: z.string().optional(),
  policy_region: z.string().optional(),
  auth_mode: z.enum(['api_key', 'dynamic_login']),
  api_key: z.string(),
  credential_optional: z.boolean().optional(),
  auto_sync_models: z.boolean(),
  discovery_behavior_id: z.string().optional(),
  selectable_inventory_models: z.array(z.string()).optional(),
  selected_inventory_models: z.array(z.string()).optional(),
}).superRefine((draft, context) => {
  try { parseProviderAdvancedRules(draft) } catch (error) {
    context.addIssue({ code: 'custom', path: ['model_driver_overrides_json'], message: error instanceof Error ? error.message : 'Invalid advanced provider rules' })
  }
  if (!draft.provider_profile_id) return
  if (!draft.base_url) context.addIssue({ code: 'custom', path: ['base_url'], message: 'Base URL is required' })
  for (const [operation, url] of Object.entries(draft.operation_base_urls)) {
    if (!url.trim()) context.addIssue({ code: 'custom', path: ['operation_base_urls', operation], message: 'Operation Base URL is required' })
  }
  if (draft.provider_profile_id === 'custom') {
    if (draft.protocol_adapters.length === 0) {
      context.addIssue({ code: 'custom', path: ['protocol_adapters'], message: 'At least one protocol client is required' })
    }
    const ids = draft.protocol_adapters.map((adapter) => adapter.id)
    if (new Set(ids).size !== ids.length) {
      context.addIssue({ code: 'custom', path: ['protocol_adapters'], message: 'A protocol client is listed twice' })
    }
    if (draft.protocol_adapters.some((adapter) => adapter.credential?.kind === 'named_header' && !adapter.credential.header_name)) {
      context.addIssue({ code: 'custom', path: ['protocol_adapters'], message: 'A header credential needs a header name' })
    }
    if (draft.custom_mode !== 'advanced' && draft.probe?.needs_confirmation && !draft.probe_confirmed) {
      context.addIssue({ code: 'custom', path: ['probe_confirmed'], message: 'Review the clients the probe could not decide' })
    }
  }
  if (draft.auth_mode === 'api_key' && !draft.credential_optional && !draft.api_key.trim()) {
    context.addIssue({ code: 'custom', path: ['api_key'], message: 'API key is required' })
  }
})

export function isConnectionValid(draft: WizardDraft): boolean {
  return wizardDraftSchema.safeParse(draft).success
}
