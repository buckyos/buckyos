import { Check } from 'lucide-react'
import { useI18n } from '../../../../../i18n/provider'
import { LongField } from '../../shared/LongField'
import type { ValidationResult, WizardDraft } from '../../../../../api/aicc_mgr'
import { ProviderAccessSection } from './ProviderAccessSection'
import type { ProviderAccess } from './providerAccess'

interface StepReviewProps {
  draft: WizardDraft
  validation: ValidationResult | null
  onToggleAutoSync: (value: boolean) => void
  /** null: the defaults (everyone but Limited). */
  access?: ProviderAccess | null
  onAccessChange?: (access: ProviderAccess) => void
  /** The usecase coverage step in numbers; `uncovered` counts essential usecases only. */
  coverage?: { newly: number; changed: number; kept: number; uncovered: number }
}

export function StepReview({ draft, validation, onToggleAutoSync, access = null, onAccessChange, coverage }: StepReviewProps) {
  const { t } = useI18n()
  const providerName = draft.display_name || draft.provider_instance_name || '-'

  const rows = [
    { label: t('aiCenter.providers.profile', 'Profile'), value: draft.provider_profile_id ?? '-' },
    { label: t('aiCenter.wizard.providerName', 'Provider name'), value: providerName },
    { label: t('aiCenter.providers.baseUrl', 'Base URL'), value: draft.base_url || t('aiCenter.providers.default', 'Default') },
    ...Object.entries(draft.operation_base_urls).map(([operation, url]) => ({
      label: `${t('aiCenter.wizard.operationBaseUrl', 'Operation base URL')} · ${operation}`,
      value: url,
    })),
    { label: t('aiCenter.providers.adapter', 'Protocol adapter'), value: draft.protocol_adapters.length > 0 ? draft.protocol_adapters.map((adapter) => adapter.id).join(', ') : validation?.resolved_protocol_adapter_id ?? t('aiCenter.wizard.detectedOnValidation', 'Detected during validation') },
    ...(['region', 'workspace', 'account', 'policy_region'] as const)
      .filter((name) => Boolean(draft[name]) && draft[name] !== 'unknown')
      .map((name) => ({
        label: name === 'region'
          ? t('aiCenter.wizard.accessEndpoint', 'Access endpoint')
          : t(`aiCenter.wizard.${name}`, name),
        value: draft[name] ?? '-',
      })),
    { label: t('aiCenter.providers.auth', 'Authentication'), value: draft.auth_mode !== 'api_key' ? t('aiCenter.providers.dynamicLogin', 'Dynamic login') : draft.api_key.trim() ? t('aiCenter.wizard.apiKey', 'API Key') : t('aiCenter.wizard.noKey', 'No key') },
    {
      label: t('aiCenter.providers.connection', 'Connection'),
      value: (
        <span className="inline-flex items-center gap-1">
          <Check size={14} style={{ color: 'var(--aic-ink-ok)' }} />
          {t('aiCenter.providers.connected', 'Connected')}
        </span>
      ),
    },
    {
      label: t('aiCenter.providers.models', 'Models'),
      value: `${validation?.models_discovered.length ?? 0}`,
    },
    ...(coverage
      ? [{
        label: t('aiCenter.wizard.coverage.reviewLabel', 'Usecases'),
        value: t('aiCenter.wizard.coverage.reviewEssential', 'Newly covered: {{newly}} · Model changes: {{changed}} (kept: {{kept}}) · Essential usecases still without a model: {{uncovered}}', coverage),
      }]
      : []),
    ...(draft.selected_inventory_models
      ? [{
        label: t('aiCenter.wizard.publishedModels', 'Published models'),
        value: draft.selected_inventory_models.length > 0
          ? draft.selected_inventory_models.join(', ')
          : t('aiCenter.wizard.noPublishedModels', 'None'),
      }]
      : []),
  ]

  return (
    <div className="max-w-lg">
      <div
        className="rounded-xl p-4"
        style={{ background: 'var(--cp-surface)', border: '1px solid var(--aic-line)' }}
      >
        <div className="flex flex-col gap-3">
          {rows.map((row) => (
            <div key={row.label} className="grid grid-cols-[minmax(8rem,0.9fr)_minmax(0,1.6fr)] gap-4 text-sm">
              <span className="min-w-0 truncate" title={row.label} style={{ color: 'var(--cp-muted)' }}>{row.label}</span>
              <span className="w-full min-w-0 overflow-hidden text-right font-medium" style={{ color: 'var(--cp-text)' }}>
                {typeof row.value === 'string'
                  ? <LongField value={row.value} expandable className="w-full justify-end" />
                  : row.value}
              </span>
            </div>
          ))}

          <div className="grid grid-cols-[minmax(0,1fr)_auto] gap-4 items-center text-sm pt-2" style={{ borderTop: '1px solid var(--aic-line)' }}>
            <span className="min-w-0 truncate" style={{ color: 'var(--cp-muted)' }}>
              {t('aiCenter.wizard.autoSync', 'Auto-sync model list')}
            </span>
            <button
              type="button"
              onClick={() => onToggleAutoSync(!draft.auto_sync_models)}
              className="relative h-6 w-11 rounded-full transition-colors"
              style={{
                background: draft.auto_sync_models ? 'var(--cp-accent)' : 'var(--aic-line)',
              }}
            >
              <span
                className="absolute left-0.5 top-0.5 h-5 w-5 rounded-full bg-white shadow-sm transition-transform"
                style={{
                  transform: draft.auto_sync_models ? 'translateX(20px)' : 'translateX(0)',
                }}
              />
            </button>
          </div>
        </div>
      </div>
      {onAccessChange && <ProviderAccessSection access={access} onChange={onAccessChange} />}
    </div>
  )
}
