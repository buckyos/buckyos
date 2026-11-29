import { useEffect, useState } from 'react'
import { Check, X, AlertTriangle, Loader2 } from 'lucide-react'
import { useI18n } from '../../../../../i18n/provider'
import { useAICCStore } from '../../../hooks/use-aicc-store'
import type { ValidationResult, WizardDraft } from '../../../../../api/aicc_mgr'
import { ZONE_AICC_PROFILE, zoneAiccHintKind, type ZoneAiccHintKind } from './zoneAicc'

interface StepValidationProps {
  draft: WizardDraft
  onResult: (result: ValidationResult) => void
}

type CheckItem = {
  key: string
  label: string
  status: 'pending' | 'checking' | 'ok' | 'warning' | 'error'
  detail?: string
}

export function StepValidation({ draft, onResult }: StepValidationProps) {
  const { t } = useI18n()
  const store = useAICCStore()
  const [checks, setChecks] = useState<CheckItem[]>([
    { key: 'base_url', label: t('aiCenter.wizard.checkBaseUrl', 'Checking base URL connectivity...'), status: 'checking' },
    { key: 'auth', label: t('aiCenter.wizard.checkAuth', 'Verifying authentication...'), status: 'pending' },
    { key: 'models', label: t('aiCenter.wizard.checkModels', 'Discovering available models...'), status: 'pending' },
    { key: 'balance', label: t('aiCenter.wizard.checkBalance', 'Checking balance capability...'), status: 'pending' },
  ])
  const [models, setModels] = useState<string[]>([])
  const [readiness, setReadiness] = useState<ValidationResult | null>(null)

  const detailFor = (result: ValidationResult, ...kinds: NonNullable<ValidationResult['error_details']>[number]['kind'][]) =>
    result.error_details?.find((item) => kinds.includes(item.kind))?.message

  useEffect(() => {
    let cancelled = false
    const timers: number[] = []

    void store.validateConnection(draft).then((result) => {
      if (cancelled) return
      setReadiness(result)
      const steps = [
        {
          key: 'base_url',
          delay: 400,
          update: (): CheckItem => ({
            key: 'base_url',
            label: result.base_url_reachable
              ? t('aiCenter.wizard.baseUrlOk', 'Base URL reachable')
              : t('aiCenter.wizard.baseUrlFail', 'Base URL not reachable'),
            status: result.base_url_reachable ? 'ok' as const : 'error' as const,
            detail: detailFor(result, 'base_url'),
          }),
        },
        {
          key: 'auth',
          delay: 800,
          update: (): CheckItem => ({
            key: 'auth',
            label: result.auth_valid
              ? t('aiCenter.wizard.authOk', 'Authentication valid')
              : t('aiCenter.wizard.authFail', 'Authentication failed'),
            status: result.auth_valid ? 'ok' as const : 'error' as const,
            detail: detailFor(result, 'authentication'),
          }),
        },
        {
          key: 'models',
          delay: 1200,
          update: (): CheckItem => ({
            key: 'models',
            label: t('aiCenter.wizard.modelsFound', '{{count}} models discovered', { count: result.models_discovered.length }),
            status: detailFor(result, 'configuration', 'protocol', 'models') ? 'error' as const : result.models_discovered.length > 0 ? 'ok' as const : 'warning' as const,
            detail: detailFor(result, 'configuration', 'protocol', 'models'),
          }),
        },
        {
          key: 'balance',
          delay: 1500,
          update: (): CheckItem => ({
            key: 'balance',
            label: result.balance_available
              ? t('aiCenter.wizard.balanceOk', 'Balance query available')
              : t('aiCenter.wizard.balanceUnavailable', 'Balance query not available'),
            status: result.balance_available ? 'ok' as const : 'warning' as const,
          }),
        },
      ]

      steps.forEach((step, i) => {
        const timer = window.setTimeout(() => {
          if (cancelled) return
          setChecks((prev) => {
            const next = [...prev]
            next[i] = step.update()
            if (i + 1 < next.length && next[i + 1].status === 'pending') {
              next[i + 1] = { ...next[i + 1], status: 'checking' }
            }
            return next
          })
          if (step.key === 'models') {
            setModels(result.models_discovered)
          }
          if (i === steps.length - 1) {
            onResult(result)
          }
        }, step.delay)
        timers.push(timer)
      })
    }).catch((error) => {
      if (cancelled) return
      const result: ValidationResult = {
        base_url_reachable: false,
        auth_valid: false,
        models_discovered: [],
        balance_available: false,
        errors: [error instanceof Error ? error.message : t('aiCenter.wizard.validationFailed', 'Validation failed')],
        error_details: [{
          kind: 'base_url',
          message: error instanceof Error ? error.message : t('aiCenter.wizard.validationFailed', 'Validation failed'),
        }],
      }
      setChecks((prev) => prev.map((item) => ({ ...item, status: 'error' as const })))
      onResult(result)
    })

    return () => {
      cancelled = true
      timers.forEach((timer) => window.clearTimeout(timer))
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const zoneHint = draft.provider_profile_id === ZONE_AICC_PROFILE && readiness ? zoneAiccHintKind(readiness) : undefined
  const zoneHintText = (kind: ZoneAiccHintKind) => {
    switch (kind) {
      case 'models': return t('aiCenter.wizard.zoneAicc.hintModels', 'The other Zone hasn’t opened AI access for you yet. Ask its administrator to allow use from outside for your account, or to issue you an API token with a quota policy.')
      case 'authentication': return t('aiCenter.wizard.zoneAicc.hintAuth', 'The token is invalid or was revoked. Ask the other Zone’s administrator for a new one.')
      case 'protocol': return t('aiCenter.wizard.zoneAicc.hintProtocol', 'The other Zone’s BuckyOS is too old to be added: it has no Provider view. It needs to be upgraded first.')
    }
  }

  const statusIcon = (status: CheckItem['status']) => {
    switch (status) {
      case 'pending': return <div className="w-4 h-4 rounded-full" style={{ border: '2px solid var(--cp-border)' }} />
      case 'checking': return <Loader2 size={16} className="animate-spin" style={{ color: 'var(--cp-accent)' }} />
      case 'ok': return <Check size={16} style={{ color: 'var(--cp-success)' }} />
      case 'warning': return <AlertTriangle size={16} style={{ color: 'var(--cp-warning)' }} />
      case 'error': return <X size={16} style={{ color: 'var(--cp-danger)' }} />
    }
  }

  return (
    <div className="flex flex-col gap-4 max-w-lg">
      {zoneHint && (
        <div role="alert" data-testid="zone-aicc-hint" data-kind={zoneHint} className="rounded-lg px-3 py-2 text-sm" style={{ background: 'color-mix(in oklch, var(--cp-danger), transparent 90%)', color: 'var(--cp-text)', border: '1px solid color-mix(in oklch, var(--cp-danger), transparent 60%)' }}>
          {zoneHintText(zoneHint)}
        </div>
      )}
      {readiness && (
        <div className="rounded-lg border p-3 text-xs" style={{ borderColor: 'var(--cp-border)' }}>
          <p>{t('aiCenter.wizard.recognizedModels', 'Recognized models')}: {readiness.models_recognized?.length ?? 0}</p>
          <p>{t('aiCenter.wizard.coveredUsecases', 'Usecases with a model after adding it')}: {readiness.usecase_coverage?.filter((change) => change.after_coverage === 'covered').length ?? 0}</p>
          <p>{t('aiCenter.wizard.unmappedPresets', 'Presets without channel mapping')}: {readiness.unavailable_presets?.length ?? 0}</p>
          <p>{t('aiCenter.wizard.unknownModels', 'Models needing an identity mapping')}: {readiness.unmatched_models?.length ?? 0}</p>
          {(readiness.filtered_capabilities?.length ?? 0) > 0 && (
            <details className="rounded-lg border p-3 text-xs" style={{ borderColor: 'var(--cp-border)' }}>
              <summary className="cursor-pointer" style={{ color: 'var(--cp-warning)' }}>
                {t('aiCenter.providers.filteredCapabilities', 'Unsupported capabilities filtered out')}: {readiness.filtered_capabilities?.length}
              </summary>
              <div className="mt-2 max-h-64 overflow-auto">
                {readiness.filtered_capabilities?.map((item, index) => (
                  <div key={index} className="border-t py-2 break-words" style={{ borderColor: 'var(--cp-border)' }}>
                    <p className="font-mono">{item.provider_model_id} · {item.api_type}</p>
                    <p className="font-mono">{item.protocol_adapter_id}{item.operation_id ? ` · ${item.operation_id}` : ''}</p>
                    <p>{item.reason === 'unregistered_binding'
                      ? t('aiCenter.providers.unregisteredBinding', 'No protocol binding for this capability and operation')
                      : item.reason === 'unsupported_api_type'
                        ? t('aiCenter.providers.unsupportedApiType', 'The selected protocol or discovery does not support this capability')
                        : item.reason}</p>
                  </div>
                ))}
              </div>
            </details>
          )}
          {(readiness.warnings ?? []).map((warning) => <p key={warning} style={{ color: 'var(--cp-warning)' }}>{warning}</p>)}
          <p>{t('aiCenter.wizard.readinessScope', 'These checks validate configuration only. Access policies and a real model call are required to confirm conversation readiness.')}</p>
        </div>
      )}
      {checks.map((check) => (
        <div key={check.key} className="flex items-start gap-3">
          <div className="pt-0.5">{statusIcon(check.status)}</div>
          <div className="flex min-w-0 flex-col gap-1">
            <span
              className="text-sm"
              style={{ color: check.status === 'pending' ? 'var(--cp-muted)' : 'var(--cp-text)' }}
            >
              {check.label}
            </span>
            {check.detail && (
              <span className="text-xs leading-5" style={{ color: 'var(--cp-danger)' }}>
                {check.detail}
              </span>
            )}
          </div>
        </div>
      ))}

      {models.length > 0 && (
        <div
          className="rounded-lg p-3 mt-2 max-h-48 overflow-y-auto"
          style={{ background: 'var(--cp-bg)', border: '1px solid var(--cp-border)' }}
        >
          <div className="text-xs font-medium mb-2" style={{ color: 'var(--cp-muted)' }}>
            {t('aiCenter.providers.models', 'Models')}
          </div>
          {models.slice(0, 10).map((m) => (
            <div key={m} className="text-xs py-0.5 font-mono" style={{ color: 'var(--cp-text)' }}>
              {m}
            </div>
          ))}
          {models.length > 10 && (
            <div className="text-xs pt-1" style={{ color: 'var(--cp-muted)' }}>
              {t('aiCenter.wizard.moreModels', '+{{count}} more', { count: models.length - 10 })}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
