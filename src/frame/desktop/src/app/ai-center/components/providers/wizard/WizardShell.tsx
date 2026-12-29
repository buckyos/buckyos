import { useCallback, useEffect, useState, type FocusEvent } from 'react'
import { useForm, useWatch } from 'react-hook-form'
import { zodResolver } from '@hookform/resolvers/zod'
import { ArrowLeft } from 'lucide-react'
import { useI18n } from '../../../../../i18n/provider'
import { useFormFactor } from '../../../../../models/DesktopUIDataModel'
import { useMobileBackHandler, useMobileHeader } from '../../../../../desktop/windows/MobileNavContext'
import { useAICCStore, useProviders } from '../../../hooks/use-aicc-store'
import { MANAGED_SN_PROVIDER, MANAGED_SN_PROVIDER_NAME, type ProviderSetupCatalog, type ProviderType, type ValidationResult, type WizardDraft } from '../../../../../api/aicc_mgr'
import { fetchZoneDevices } from '../../../../../api/settings'
import { Stepper } from '../../shared/Stepper'
import { StepChooseType } from './StepChooseType'
import { StepConnection } from './StepConnection'
import { StepModels } from './StepModels'
import { StepValidation } from './StepValidation'
import { StepReview } from './StepReview'
import { StepCoverage } from './StepCoverage'
import { usePolicyApi } from '../../../hooks/use-policy-api'
import { useRoutingApi } from '../../../hooks/use-routing-api'
import { summarizeCoverage } from '../../../datamodel/usecases'
import { errorText } from '../../policy/policy-labels'
import { useViewerIsAdmin } from '../../../../settings/hooks/use-viewer-is-admin'
import { applyProviderAccess, type ProviderAccess } from './providerAccess'
import { ProviderCreatedPanel } from './ProviderCreatedPanel'
import { isConnectionValid, wizardDraftSchema } from './connectionValidation'
import { ZONE_AICC_PROFILE, zoneAiccBaseUrl, zoneAiccHost } from './zoneAicc'

const INITIAL_DRAFT: WizardDraft = {
  provider_profile_id: null,
  display_name: '',
  base_url: '',
  operation_base_urls: {},
  protocol_adapters: [],
  auth_mode: 'api_key',
  api_key: '',
  auto_sync_models: true,
}

type WizardStepKey = 'chooseType' | 'connection' | 'models' | 'validation' | 'coverage' | 'review'

const STEP_LABELS: Record<WizardStepKey, string> = {
  chooseType: 'Choose Type',
  connection: 'Connection',
  models: 'Models',
  validation: 'Validation',
  coverage: 'Usecases',
  review: 'Review',
}

interface WizardShellProps {
  onBack: () => void
  onCreated: () => void
  onOpenPrices?: () => void
}

export function WizardShell({ onBack, onCreated, onOpenPrices }: WizardShellProps) {
  const { t } = useI18n()
  const store = useAICCStore()
  const providers = useProviders()

  const [step, setStep] = useState(0)
  const form = useForm<WizardDraft>({
    resolver: zodResolver(wizardDraftSchema),
    defaultValues: INITIAL_DRAFT,
    mode: 'onChange',
  })
  const draft = useWatch({ control: form.control }) as WizardDraft
  const [catalog, setCatalog] = useState<ProviderSetupCatalog | null>(null)
  const [catalogLoading, setCatalogLoading] = useState(true)
  const [catalogError, setCatalogError] = useState<string | null>(null)
  const [validation, setValidation] = useState<ValidationResult | null>(null)
  const [creating, setCreating] = useState(false)
  const [createError, setCreateError] = useState<string | null>(null)
  const [snHost, setSnHost] = useState<string | null>(null)
  const [snError, setSnError] = useState<string | null>(null)
  const [keyboardInset, setKeyboardInset] = useState(0)
  // null until the administrator changes it: the defaults, worked out when the Provider is created.
  const [access, setAccess] = useState<ProviderAccess | null>(null)
  const [created, setCreated] = useState<{ provider: string; models: string[]; free: boolean; kept: number; keepError?: string } | null>(null)
  const [keepOld, setKeepOld] = useState<Record<string, string>>({})
  const policyApi = usePolicyApi()
  const routingApi = useRoutingApi()
  const isAdmin = useViewerIsAdmin() === true
  const selectedProfile = catalog?.providers.find((item) => item.provider_profile_id === draft.provider_profile_id)
  // The managed SN Provider is offered while the Zone has an SN and no instance of that name (it was deleted).
  const snBaseUrl = snHost && !providers.some((provider) => provider.config.provider_instance_name === MANAGED_SN_PROVIDER)
    ? zoneAiccBaseUrl(snHost)
    : null

  const selectsInventoryModels = (selectedProfile?.selectable_inventory_models?.length ?? 0) > 0
  const stepKeys = (selectsInventoryModels
    ? ['chooseType', 'connection', 'models', 'validation', 'coverage', 'review']
    : ['chooseType', 'connection', 'validation', 'coverage', 'review']) as WizardStepKey[]
  const coverage = validation?.usecase_coverage ?? []
  const coverageSummary = summarizeCoverage(coverage)
  const currentStep = stepKeys[Math.min(step, stepKeys.length - 1)]
  const steps = stepKeys.map((key) => t(`aiCenter.wizard.step.${key}`, STEP_LABELS[key]))

  const updateDraft = (partial: Partial<WizardDraft>) => {
    setCreateError(null)
    for (const [key, value] of Object.entries(partial)) {
      form.setValue(key as keyof WizardDraft, value as never, { shouldDirty: true, shouldValidate: true })
    }
  }

  const canNext = () => {
    switch (currentStep) {
      case 'chooseType': return draft.provider_profile_id !== null
      case 'connection': return isConnectionValid(draft) && providerConnectionFieldsValid(draft, selectedProfile)
      case 'models': return true
      case 'validation': return validation !== null && validationCanProceed(validation)
      case 'coverage': return true
      case 'review': return true
      default: return false
    }
  }

  const addProvider = async (target: WizardDraft) => {
    const provider = await store.addProvider(target)
    const name = provider.config.provider_instance_name
    let free = false
    let kept = 0
    let keepError: string | undefined
    if (isAdmin) {
      free = await applyProviderAccess(policyApi, name, access).then((applied) => applied.free, (error: unknown) => {
        console.error('aicc.policy.provider_access failed', error)
        return false
      })
      // Usecases unchecked on the coverage step keep their old model in the Zone default.
      const keep = Object.entries(keepOld)
      if (keep.length > 0) {
        try {
          let { revision } = await routingApi.usecases({ view: 'zone' })
          for (const [usecase, model] of keep) {
            revision = (await routingApi.setUsecase({ target: 'zone', usecase, model, revision })).revision
            kept += 1
          }
        } catch (error) {
          console.error('aicc.routing.keep_old_model failed', error)
          keepError = errorText(error)
        }
      }
    }
    // Administrators see how much of the new Provider is priced before leaving.
    if (isAdmin) setCreated({ provider: name, models: provider.inventory.models.map((model) => model.exact_model), free, kept, keepError })
    else onCreated()
  }

  /** `sn-aicc-provider` as the scheduler writes it, with nothing to fill in; validated here since no step does it. */
  const addSnRouter = async () => {
    if (!snBaseUrl) return
    const target: WizardDraft = {
      ...INITIAL_DRAFT,
      provider_profile_id: ZONE_AICC_PROFILE,
      provider_instance_name: MANAGED_SN_PROVIDER,
      display_name: MANAGED_SN_PROVIDER_NAME,
      base_url: snBaseUrl,
      auth_mode: 'dynamic_login',
    }
    setCreating(true)
    setSnError(null)
    try {
      const checked = await store.validateConnection(target)
      if (!validationCanProceed(checked)) throw new Error(checked.error_details?.find((detail) => detail.kind !== 'balance')?.message ?? checked.errors[0])
      await addProvider(target)
    } catch (error) {
      console.error('aicc.add_sn_router failed', error)
      const reason = errorText(error)
      setSnError(reason ? t('aiCenter.wizard.snRouterAddFailed', 'SN Router could not be added: {{reason}}', { reason }) : t('aiCenter.wizard.createFailed', 'Could not create provider.'))
    } finally {
      setCreating(false)
    }
  }

  const handleNext = async () => {
    if (currentStep === 'review') {
      setCreating(true)
      setCreateError(null)
      try {
        await new Promise((r) => setTimeout(r, 300))
        await addProvider(draft)
      } catch (error) {
        const message = error instanceof Error ? error.message : ''
        if (message.includes('provider_validation_required') || message.includes('provider_validation_mismatch')) {
          setCreateError(t('aiCenter.wizard.validationExpired', 'Provider validation expired. Please validate again.'))
          setValidation(null)
          setStep(stepKeys.indexOf('validation'))
        } else {
          setCreateError(message || t('aiCenter.wizard.createFailed', 'Could not create provider.'))
        }
      } finally {
        setCreating(false)
      }
      return
    }
    if (currentStep === 'connection') {
      // Reset validation when leaving the connection step
      setValidation(null)
      setKeepOld({})
      setCreateError(null)
    }
    setStep((s) => s + 1)
  }

  const handlePrev = useCallback(() => {
    if (step === 0) {
      onBack()
    } else {
      if (currentStep === 'validation') setValidation(null)
      setStep((s) => s - 1)
    }
  }, [currentStep, onBack, step])

  // On a phone the wizard's title and Back (a step back, then out) are the title row's.
  const isMobile = useFormFactor() === 'mobile'
  useMobileHeader(isMobile ? { title: t('aiCenter.wizard.title', 'Add Provider'), second_row: null } : null)
  useMobileBackHandler(isMobile ? handlePrev : null)

  /** The probe recognized known software: switch to its profile, keeping the endpoint and key. */
  const switchProfile = (type: ProviderType) => {
    const { base_url, api_key } = draft
    handleTypeSelect(type)
    updateDraft({ base_url, api_key })
  }

  const handleTypeSelect = (type: ProviderType) => {
    const profile = catalog?.providers.find((item) => item.provider_profile_id === type)
    const displayName = profile?.display_name ?? ''
    const regionField = profile?.connection_fields.region
    const defaultRegion = regionField?.default_value
    const requiresExplicitRegion = regionField?.mode === 'required' && !defaultRegion
    updateDraft({
      provider_profile_id: type,
      provider_instance_name: nextProviderInstanceName(type, displayName, providers.map((provider) => provider.config.provider_instance_name)),
      display_name: displayName,
      base_url: requiresExplicitRegion || type === ZONE_AICC_PROFILE
        ? ''
        : defaultRegion
        ? profile?.region_base_urls[defaultRegion] ?? profile?.base_url ?? ''
        : profile?.base_url ?? '',
      operation_base_urls: {},
      provider_rules_id: undefined,
      model_driver_overrides_json: undefined,
      server_default_routes_json: undefined,
      protocol_adapters: [],
      custom_mode: type === 'custom' ? 'probe' : undefined,
      probe: undefined,
      probe_confirmed: false,
      manual_models: undefined,
      region: defaultRegion,
      workspace: profile?.connection_fields.workspace?.default_value,
      account: profile?.connection_fields.account?.default_value,
      policy_region: profile?.connection_fields.policy_region
        ? profile.connection_fields.policy_region.default_value ?? 'unknown'
        : undefined,
      auth_mode: type === ZONE_AICC_PROFILE ? 'dynamic_login' : 'api_key',
      api_key: '',
      credential_optional: type === 'custom' || profile?.credential_optional === true,
      discovery_behavior_id: profile?.discovery_behavior_id,
      selectable_inventory_models: profile?.selectable_inventory_models?.map((model) => model.id),
      selected_inventory_models: profile?.selectable_inventory_models?.length
        ? profile.selectable_inventory_models.map((model) => model.id)
        : undefined,
    })
  }

  const loadCatalog = async () => {
    setCatalogLoading(true)
    setCatalogError(null)
    try {
      setCatalog(await store.fetchProviderSetupCatalog())
    } catch (error) {
      setCatalogError(error instanceof Error ? error.message : 'provider_catalog_failed')
    } finally {
      setCatalogLoading(false)
    }
  }

  const keepFocusedFieldVisible = (event: FocusEvent<HTMLDivElement>) => {
    const target = event.target
    if (!(target instanceof HTMLElement)) return
    if (!target.matches('input, textarea, select')) return
    const scrollFocusedTarget = () => {
      const viewport = window.visualViewport
      const rect = target.getBoundingClientRect()
      const visibleBottom = viewport
        ? viewport.offsetTop + viewport.height - 112
        : window.innerHeight - 112
      if (rect.bottom > visibleBottom) {
        window.scrollBy({ top: rect.bottom - visibleBottom + 24, behavior: 'smooth' })
      }
      target.scrollIntoView({ block: 'center', behavior: 'smooth' })
    }
    window.setTimeout(scrollFocusedTarget, 120)
    window.setTimeout(scrollFocusedTarget, 360)
    window.setTimeout(scrollFocusedTarget, 780)
  }

  useEffect(() => {
    let cancelled = false
    void store.fetchProviderSetupCatalog()
      .then((result) => {
        if (!cancelled) setCatalog(result)
      })
      .catch((error) => {
        if (!cancelled) setCatalogError(error instanceof Error ? error.message : 'provider_catalog_failed')
      })
      .finally(() => {
        if (!cancelled) setCatalogLoading(false)
      })
    return () => { cancelled = true }
  }, [store])

  useEffect(() => {
    let live = true
    void fetchZoneDevices().then(({ data }) => { if (live) setSnHost(zoneAiccHost(data?.sn ?? '')) }).catch(() => undefined)
    return () => { live = false }
  }, [])

  useEffect(() => {
    const viewport = window.visualViewport
    if (!viewport) return
    const updateKeyboardInset = () => {
      const inset = Math.max(0, window.innerHeight - viewport.height - viewport.offsetTop)
      setKeyboardInset(inset)
    }
    updateKeyboardInset()
    viewport.addEventListener('resize', updateKeyboardInset)
    viewport.addEventListener('scroll', updateKeyboardInset)
    return () => {
      viewport.removeEventListener('resize', updateKeyboardInset)
      viewport.removeEventListener('scroll', updateKeyboardInset)
    }
  }, [])

  return (
    <div className="-mx-4 -my-4 flex h-full min-h-0 flex-1 flex-col md:-mx-8 md:-mb-12 md:-mt-6">
      {/* Header */}
      {!isMobile && (
        <div
          className="flex items-center gap-3 px-4 md:px-6 py-3 shrink-0"
          style={{ borderBottom: '1px solid var(--aic-line)' }}
        >
          <button
            type="button"
            onClick={handlePrev}
            className="p-1 rounded-md hover:opacity-70"
            style={{ color: 'var(--cp-muted)' }}
          >
            <ArrowLeft size={18} />
          </button>
          <span className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
            {t('aiCenter.wizard.title', 'Add Provider')}
          </span>
        </div>
      )}

      {/* Stepper: SN Router is added from the first step, which leaves no steps to show */}
      {!(created && currentStep === 'chooseType') && <div className="px-4 md:px-6 py-3 shrink-0" style={{ borderBottom: '1px solid var(--aic-line)' }}>
        <Stepper steps={steps} current={step} />
      </div>}

      {/* Content */}
      <div
        className="min-h-0 flex-1 overflow-y-auto px-4 py-6 pb-52 [scroll-padding-bottom:14rem] md:px-6 md:pb-6"
        style={keyboardInset > 0 ? {
          paddingBottom: `calc(14rem + ${keyboardInset}px)`,
          scrollPaddingBottom: `calc(14rem + ${keyboardInset}px)`,
        } : undefined}
        onFocusCapture={keepFocusedFieldVisible}
      >
        {created && (
          <ProviderCreatedPanel provider={created.provider} models={created.models} free={created.free} kept={created.kept} keepError={created.keepError} onOpenPrices={onOpenPrices} onDone={onCreated} />
        )}
        {!created && currentStep === 'chooseType' && (
          <StepChooseType
            selected={draft.provider_profile_id}
            onSelect={handleTypeSelect}
            providers={providers}
            catalog={catalog}
            loading={catalogLoading}
            error={catalogError}
            onRetry={() => void loadCatalog()}
            snBaseUrl={snBaseUrl}
            addingSn={creating}
            snError={snError}
            onAddSn={() => void addSnRouter()}
          />
        )}
        {!created && currentStep === 'connection' && (
          <StepConnection
            key={draft.provider_profile_id}
            draft={draft}
            catalog={catalog}
            onUpdate={updateDraft}
            onSwitchProfile={switchProfile}
          />
        )}
        {!created && currentStep === 'models' && (
          <StepModels draft={draft} profile={selectedProfile ?? null} onUpdate={updateDraft} />
        )}
        {!created && currentStep === 'validation' && (
          <StepValidation draft={draft} onResult={(result) => { setValidation(result); setKeepOld({}) }} />
        )}
        {!created && currentStep === 'coverage' && (
          <StepCoverage
            coverage={coverage}
            keep={keepOld}
            canKeep={isAdmin}
            onKeepChange={(change, keep) => setKeepOld((current) => {
              const next = { ...current }
              if (keep && change.before) next[change.usecase] = change.before
              else delete next[change.usecase]
              return next
            })}
          />
        )}
        {!created && currentStep === 'review' && (
          <StepReview
            draft={draft}
            validation={validation}
            onToggleAutoSync={(v) => updateDraft({ auto_sync_models: v })}
            access={access}
            onAccessChange={setAccess}
            coverage={coverage.length > 0 ? {
              newly: coverageSummary.newlyCovered.length,
              changed: coverageSummary.changed.length,
              kept: Object.keys(keepOld).length,
              uncovered: coverageSummary.stillUncovered.length,
            } : undefined}
          />
        )}
        {createError && (
          <div
            className="aic-notice mt-4 max-w-lg"
            data-tone="error"
          >
            {createError}
          </div>
        )}
      </div>

      {/* Footer */}
      {!created && <div
        className="sticky bottom-0 z-10 flex shrink-0 items-center justify-between px-4 py-3 md:px-6"
        style={{
          borderTop: '1px solid var(--aic-line)',
          background: 'var(--cp-surface-opaque)',
          bottom: keyboardInset > 0 ? `${keyboardInset}px` : 'env(keyboard-inset-height, 0px)',
          paddingBottom: 'calc(0.75rem + var(--buckyos-inset-bottom, 0px))',
        }}
      >
        <button
          type="button"
          onClick={handlePrev}
          className="aic-btn aic-btn-ghost min-h-10"
        >
          {currentStep === 'chooseType' ? t('aiCenter.wizard.back', 'Back') : t('aiCenter.wizard.prev', 'Previous')}
        </button>

        {currentStep === 'validation' && validation && !validation.auth_valid ? (
          <button
            type="button"
            onClick={() => { setValidation(null); setStep(stepKeys.indexOf('connection')) }}
            className="aic-btn aic-btn-primary min-h-10 px-5"
          >
            {t('aiCenter.wizard.goBackToFix', 'Go back to fix')}
          </button>
        ) : (
          <button
            type="button"
            onClick={handleNext}
            disabled={!canNext() || creating}
            className="aic-btn aic-btn-primary min-h-10 px-5"
          >
            {currentStep === 'review'
              ? creating
                ? t('aiCenter.wizard.creating', 'Creating...')
                : t('aiCenter.wizard.create', 'Create Provider')
              : t('aiCenter.wizard.next', 'Next')}
          </button>
        )}
      </div>}
    </div>
  )
}

function providerConnectionFieldsValid(
  draft: WizardDraft,
  profile: ProviderSetupCatalog['providers'][number] | undefined,
): boolean {
  if (!profile) return draft.provider_profile_id === 'custom'
  return (['region', 'workspace', 'account', 'policy_region'] as const).every((name) => {
    const field = profile.connection_fields[name]
    if (!field) return true
    const placeholder = `{${name}}`
    const usedByEndpoint = draft.base_url.includes(placeholder)
      || Object.values(draft.operation_base_urls).some((url) => url.includes(placeholder))
    return (field.mode !== 'required' && !usedByEndpoint)
      || (Boolean(draft[name]?.trim()) && draft[name] !== 'unknown')
  })
}

function nextProviderInstanceName(providerType: ProviderType, name: string, existing: string[]): string {
  const used = new Set(existing)
  const base = defaultProviderInstanceName(providerType, name)
  if (!used.has(base)) return base
  for (let index = 2; index < 100; index += 1) {
    const candidate = `${base}-${index}`
    if (!used.has(candidate)) return candidate
  }
  return `${base}-${Date.now()}`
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

function validationCanProceed(validation: ValidationResult): boolean {
  const blockingDetails = validation.error_details?.filter((error) => error.kind !== 'balance') ?? []
  const hasBlockingError = blockingDetails.length > 0
    || (!validation.error_details?.length && validation.errors.some((error) => !error.toLowerCase().includes('balance')))
  return !hasBlockingError && validation.base_url_reachable && validation.auth_valid
}
