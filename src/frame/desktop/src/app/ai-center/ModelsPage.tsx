import { useId, useMemo, useState, useSyncExternalStore } from 'react'
import { Dialog } from '@mui/material'
import { ChevronDown, Cpu, Download, Layers, Monitor, RefreshCw, Search, X } from 'lucide-react'
import { useForm, useWatch } from 'react-hook-form'
import { zodResolver } from '@hookform/resolvers/zod'
import useSWR from 'swr'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { useAICCStore } from './hooks/use-aicc-store'
import { WeightFactorControl } from './components/routing/WeightFactorControl'
import { UnpricedModelsNotice } from './components/models/UnpricedModelsNotice'
import { CreditPriceBadge, ExactModelLabel, LimitStatusDot, StatusDot } from './components/policy/PolicyWidgets'
import { useMyModelPrices } from './hooks/use-policy-api'
import { isPositiveCredit, modelLimitStatus, type EffectiveModel, type LimitStatus, type PolicyEffectiveResponse } from './datamodel/policy'
import type { AICenterPage } from './components/layout/nav'
import { useOpenPikgInstaller } from '../../sysdlg/app_installer/open'
import { useLocalModels, type LocalModelsView } from './hooks/use-local-models'
import { catalogKey, localPresence, type LmCatalogEntry } from './datamodel/local-models'
import { LocalModelsSection } from './components/models/LocalModelsSection'
import { LocalDeployment } from './components/models/LocalDeployment'
import { HardwarePanel } from './components/models/HardwarePanel'
import {
  defaultModelFilters, filterModelCatalog, isVoiceCloneModel, modelCard, modelFiltersSchema, vendorNames,
  type ModelCardView, type ModelFilters,
} from './datamodel/model-catalog'

const surface = { background: 'var(--cp-surface)', border: '1px solid var(--aic-line)' }
const muted = { color: 'var(--cp-muted)' }

/** What the viewer pays for a catalog model: of its exact models, the most usable price (free, then priced,
 * then unpriced); the worst limit over them; and whether a priced model meets an empty AI Credit balance. */
interface ModelMarks { price?: EffectiveModel['price']; limit?: LimitStatus; lowBalance: boolean }

const PRICE_RANK = { free: 0, priced: 1, unpriced: 2 } as const
const LIMIT_RANK: Record<LimitStatus, number> = { normal: 0, near_limit: 1, exhausted: 2, forbidden: 3 }

function modelMarks(exactModels: string[], models: Map<string, EffectiveModel>, effective: PolicyEffectiveResponse | null): ModelMarks {
  const best = exactModels.flatMap((exact) => models.get(exact) ?? []).sort((a, b) => PRICE_RANK[a.price.state] - PRICE_RANK[b.price.state])[0]
  let limit: LimitStatus | undefined
  for (const exact of exactModels) {
    const status = modelLimitStatus(effective?.limits ?? [], exact)
    if (status && (!limit || LIMIT_RANK[status] > LIMIT_RANK[limit])) limit = status
  }
  return { price: best?.price, limit, lowBalance: best?.price.state === 'priced' && !!effective && !isPositiveCredit(effective.balance) }
}

export function ModelsPage({ navigate, onUseModel }: { navigate?: (page: AICenterPage) => void; onUseModel?: (exactModel: string) => void }) {
  const { t } = useI18n()
  const store = useAICCStore()
  const version = useSyncExternalStore(store.subscribe, store.getSnapshotVersion)
  const { data, error, isLoading, isValidating, mutate } = useSWR(
    ['aicc-model-catalog', store, version], () => store.fetchModelCatalog(),
    { refreshInterval: 30000, keepPreviousData: true },
  )
  const { register, control, reset } = useForm<ModelFilters>({ resolver: zodResolver(modelFiltersSchema), defaultValues: defaultModelFilters })
  const filters = useWatch({ control }) as ModelFilters
  const [selected, setSelected] = useState<{ vendor: string; model: string } | null>(null)
  const [hardwareOpen, setHardwareOpen] = useState(false)
  const lm = useLocalModels()
  const openInstaller = useOpenPikgInstaller()
  const presence = useMemo(() => localPresence(lm.catalog, lm.models), [lm.catalog, lm.models])
  const downloads = useMemo(() => new Map(lm.tasks.flatMap((task) => {
    const entry = lm.catalog?.items.find((item) => item.app_did === task.app_did)
    return entry ? [[catalogKey(entry.catalog), task.percent] as const] : []
  })), [lm.tasks, lm.catalog])
  const vendors = useMemo(() => data ? filterModelCatalog(data, filters, presence) : [], [data, filters, presence])
  const allModels = useMemo(() => data?.vendors.flatMap((vendor) => vendor.models.map((model) => modelCard(model, vendor.id, presence, data.usecaseRequirements))) ?? [], [data, presence])
  const selectedModel = allModels.find((model) => model.vendorId === selected?.vendor && model.id === selected.model)
  const stats = [
    [t('aiCenter.models.known'), allModels.length],
    [t('aiCenter.models.available'), allModels.filter((model) => model.available).length],
    [t('aiCenter.models.deployable'), allModels.filter((model) => model.deployable).length],
    [t('aiCenter.models.local'), allModels.filter((model) => model.local).length],
  ] as const
  const showModel = (vendor: string, model: string) => setSelected({ vendor, model })
  const prices = useMyModelPrices()
  const install = async (launch: Parameters<typeof openInstaller>[0]) => {
    setSelected(null)
    await openInstaller(launch).catch(() => undefined)
    await lm.refresh()
  }
  const deploy = (entry: LmCatalogEntry) => void install({ identifier: entry.app_did })
  const viewTask = (taskId: string) => void install({ taskId })
  const pickModel = onUseModel && ((exactModel: string) => {
    void store.refresh().catch((error) => console.warn('AICC inventory refresh failed', error))
    onUseModel(exactModel)
  })
  const showLocal = lm.isAdmin === true || lm.unavailable || (lm.models?.models.length ?? 0) > 0

  return (
    <div className="flex min-w-0 flex-col gap-5" style={{ color: 'var(--cp-text)' }}>
      <header className="flex items-start justify-between gap-3">
        <div>
          <h2 className="aic-page-title">{t('aiCenter.models.title')}</h2>
          <p className="aic-page-desc">{t('aiCenter.models.subtitle')}</p>
        </div>
        <button type="button" onClick={() => void mutate()} disabled={isValidating} aria-label={t('aiCenter.models.refresh')} title={t('aiCenter.models.refresh')}
          className="aic-icon-btn">
          {isValidating ? <LoadingOrb size={16} decorative /> : <RefreshCw size={16} strokeWidth={1.5} />}
        </button>
      </header>
      <UnpricedModelsNotice onOpenPrices={navigate ? () => navigate('prices') : undefined} />

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        {stats.map(([label, count]) => (
          <div key={label} className="aic-card p-4">
            <div className="text-xs" style={muted}>{label}</div>
            <div className="aic-num mt-1 text-2xl font-medium leading-8">{data ? count : '—'}</div>
          </div>
        ))}
      </div>

      {showLocal && <LocalModelsSection lm={lm} cards={allModels} onOpenHardware={() => setHardwareOpen(true)} onViewTask={viewTask} onUseModel={pickModel} />}
      {hardwareOpen && <HardwarePanel lm={lm} onClose={() => setHardwareOpen(false)} />}

      <form onSubmit={(event) => event.preventDefault()} className="flex flex-col gap-3" role="search">
        <label className="flex min-h-10 items-center gap-3 rounded-lg px-3 transition-colors focus-within:border-[color:var(--cp-accent)]" style={surface}>
          <Search size={16} strokeWidth={1.5} style={muted} />
          <input {...register('query')} aria-label={t('aiCenter.models.search')} placeholder={t('aiCenter.models.search')}
            className="min-w-0 flex-1 bg-transparent py-2 text-sm outline-none" />
        </label>
        <div className="flex flex-wrap gap-2">
          {(['available', 'deployable', 'local'] as const).map((key) => (
            <label key={key} className="flex min-h-10 cursor-pointer items-center gap-2 rounded-lg px-3 text-[13px] transition-colors sm:min-h-8" style={{ ...surface, background: filters[key] ? 'var(--aic-selected)' : 'var(--cp-surface)', borderColor: filters[key] ? 'transparent' : 'var(--aic-line)' }}>
              <input type="checkbox" {...register(key)} style={{ accentColor: 'var(--cp-accent)' }} />
              {t(`aiCenter.models.filter.${key}`)}
            </label>
          ))}
          {(filters.query || filters.available || filters.deployable || filters.local) && (
            <button type="button" onClick={() => reset(defaultModelFilters)} className="aic-btn aic-btn-ghost min-h-10 sm:min-h-8" data-size="sm">{t('aiCenter.models.clear')}</button>
          )}
        </div>
      </form>

      {error && <div role="alert" className="aic-notice flex-wrap justify-between" data-tone="error">
        {t('aiCenter.models.error')}
        <button type="button" className="min-h-11 px-3 underline" onClick={() => void mutate()}>{t('common.retry')}</button>
      </div>}
      {isLoading && !data && <div role="status" className="flex items-center justify-center gap-2 py-16 text-sm" style={muted}>
        <LoadingOrb size={20} decorative />{t('aiCenter.models.loading')}
      </div>}
      {data && <>
        <div className="flex flex-wrap items-center justify-between gap-2 text-xs" style={muted}>
          <span>{t('aiCenter.models.results', undefined, { count: vendors.reduce((sum, vendor) => sum + vendor.models.length, 0), total: allModels.length })}</span>
          <div className="flex flex-wrap items-center gap-4">
            <span className="flex items-center gap-1.5"><span className="aic-dot" data-tone="ok" />{t('aiCenter.models.available')}</span>
            <span className="flex items-center gap-1.5"><span className="aic-dot" data-tone="muted" />{t('aiCenter.models.unavailable')}</span>
            <span className="flex items-center gap-1.5"><Monitor size={14} strokeWidth={1.5} />{t('aiCenter.models.local')}</span>
          </div>
        </div>
        {vendors.length === 0 && <div className="aic-card px-4 py-12 text-center">
          <Cpu size={32} strokeWidth={1.5} className="mx-auto mb-3" style={muted} />
          <p className="font-medium">{t(allModels.length ? 'aiCenter.models.noMatches' : 'aiCenter.models.empty')}</p>
          <p className="mt-2 text-sm" style={muted}>{t(allModels.length ? 'aiCenter.models.noMatchesHint' : 'aiCenter.models.emptyHint')}</p>
        </div>}
        {vendors.map((vendor) => <VendorSection key={vendor.id} vendor={vendor} showModel={showModel} prices={prices} downloads={downloads} />)}
      </>}
      <Dialog open={!!selectedModel} onClose={() => setSelected(null)} maxWidth="md" fullWidth aria-labelledby="model-detail-title"
        slotProps={{ paper: { sx: { bgcolor: 'var(--cp-surface-opaque)', backgroundImage: 'none', color: 'var(--cp-text)', border: '1px solid var(--aic-line)', boxShadow: '0 16px 48px rgba(0,0,0,0.18)', borderRadius: 4, margin: 2, width: 'calc(100% - 32px)' } }, backdrop: { sx: { backgroundColor: 'rgba(0,0,0,0.32)' } } }}>
        {selectedModel && <ModelDetails model={selectedModel} prices={prices.models} lm={lm} onDeploy={deploy} onViewTask={viewTask} onClose={() => setSelected(null)} />}
      </Dialog>
    </div>
  )
}

function VendorSection({ vendor, showModel, prices, downloads }: {
  vendor: ReturnType<typeof filterModelCatalog>[number]
  showModel: (vendor: string, model: string) => void
  prices: ReturnType<typeof useMyModelPrices>
  downloads: Map<string, number | null>
}) {
  const { t } = useI18n()
  const sectionId = useId()
  const [collapsed, setCollapsed] = useState(false)
  const [expandedSpecId, setExpandedSpecId] = useState<string | null>(null)
  const expandedSpec = vendor.specs.find((spec) => spec.id === expandedSpecId)
  const vendorName = vendorNames[vendor.id] ?? vendor.id

  return <section aria-label={vendorName} className="flex min-w-0 flex-col gap-2">
    <header className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1">
      <h3 className="flex shrink-0 items-center gap-2 text-base font-medium">
        {vendorName}
        <span className="aic-num text-xs font-normal" style={muted}>{vendor.models.length}</span>
        <button type="button" onClick={() => setCollapsed(!collapsed)} aria-expanded={!collapsed}
          aria-controls={`${sectionId}-specs ${sectionId}-models`}
          aria-label={t(collapsed ? 'aiCenter.models.expandVendor' : 'aiCenter.models.collapseVendor', undefined, { vendor: vendorName })}
          className="aic-icon-btn !h-10 !w-10 sm:!h-8 sm:!w-8" data-variant="ghost">
          <ChevronDown size={16} strokeWidth={1.5} className={`transition-transform ${collapsed ? '-rotate-90' : ''}`} />
        </button>
      </h3>
      {!collapsed && <WeightFactorControl compact subject={{ kind: 'vendor_factor', vendor: vendor.id, factor: 1 }} label={vendorName} />}
      <div id={`${sectionId}-specs`} hidden={collapsed} role="group" aria-label={t('aiCenter.models.specs')}
        className={collapsed ? 'hidden' : 'flex min-w-0 flex-wrap items-center gap-1.5'}>
        {vendor.specs.map((spec) => (
          <button key={spec.id} id={`${sectionId}-${spec.id}`} type="button" aria-expanded={expandedSpecId === spec.id}
            aria-controls={`${sectionId}-spec-members`} onClick={() => setExpandedSpecId(expandedSpecId === spec.id ? null : spec.id)}
            aria-label={`${spec.id}, ${t('aiCenter.models.memberCount', undefined, { count: spec.members.length })}`}
            className="flex min-h-10 max-w-full items-center gap-1.5 rounded-lg px-2.5 text-xs transition-colors sm:min-h-8"
            style={{ ...surface, color: expandedSpecId === spec.id ? 'var(--cp-text)' : 'var(--cp-muted)', background: expandedSpecId === spec.id ? 'var(--aic-selected)' : 'var(--cp-surface)', borderColor: expandedSpecId === spec.id ? 'transparent' : 'var(--aic-line)' }}>
            <Layers size={12} strokeWidth={1.5} className="shrink-0" />
            <span className="aic-id min-w-0">{spec.id}</span>
            <span className="aic-num shrink-0 text-xs">{spec.members.length}</span>
            <ChevronDown size={12} strokeWidth={1.5} className={`shrink-0 transition-transform ${expandedSpecId === spec.id ? 'rotate-180' : ''}`} />
          </button>
        ))}
      </div>
    </header>
    <div id={`${sectionId}-models`} hidden={collapsed} className={collapsed ? 'hidden' : 'flex min-w-0 flex-col gap-3'}>
      {expandedSpec && <div id={`${sectionId}-spec-members`} role="region" aria-labelledby={`${sectionId}-${expandedSpec.id}`} className="aic-card px-4 py-3">
        <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
          <p className="aic-id text-xs" style={muted}>{expandedSpec.path}{expandedSpec.direct_only ? ` · ${t('aiCenter.models.directOnly')}` : ''}</p>
          <WeightFactorControl compact subject={{ kind: 'spec_factor', spec: expandedSpec.path, factor: 1 }} label={expandedSpec.id} />
        </div>
        {expandedSpec.members.length ? <>
          <div className="mb-1 flex justify-between gap-3 text-xs" style={muted}><span>{t('aiCenter.models.modelName')}</span><span>{t('aiCenter.models.weight')}</span></div>
          {expandedSpec.members.map((member) => (
            <div key={member.model_id} className="flex items-center justify-between gap-3 border-t py-1" style={{ borderColor: 'var(--aic-line)' }}>
              <button type="button" onClick={() => showModel(vendor.id, member.model_id)} className="min-h-11 min-w-0 py-1 text-left text-[13px] hover:underline">
                <span className="block break-words font-medium">{member.model_id}</span>
                <span className="aic-id mt-0.5 block text-xs" style={muted}>{member.target}</span>
              </button>
              <span className="aic-num shrink-0 text-right text-xs">{member.weight}<span className="mt-1 block text-xs" style={muted}>{t(member.active ? 'aiCenter.models.effectiveWeight' : 'aiCenter.models.defaultWeight')}</span></span>
            </div>
          ))}
        </> : <p className="py-2 text-xs" style={muted}>{t('aiCenter.models.emptySpec')}</p>}
      </div>}
      <div className="grid grid-cols-1 gap-3 xl:grid-cols-2 2xl:grid-cols-3">
        {vendor.models.map((model) => <ModelCard key={model.id} model={model} marks={modelMarks(model.providers.flatMap((provider) => provider.exact_models), prices.models, prices.effective)}
          download={downloads.get(catalogKey({ driver: vendor.id, id: model.id }))} onClick={() => showModel(vendor.id, model.id)} />)}
      </div>
    </div>
  </section>
}

function ModelCard({ model, marks, download, onClick }: { model: ModelCardView; marks: ModelMarks; download: number | null | undefined; onClick: () => void }) {
  const { t, locale } = useI18n()
  const context = model.metadata.capabilities?.max_context_tokens
  return <button type="button" onClick={onClick} data-testid="model-card" data-model={model.id} data-available={model.available} data-local={model.local}
    className="aic-card flex min-w-0 flex-col gap-3 p-4 text-left transition-colors hover:bg-[color:var(--cp-surface-2)]">
    <div className="flex w-full items-start justify-between gap-3">
      <span className="aic-id min-w-0 text-sm font-medium">{model.id}</span>
      {(model.deployable || model.local) && <span role="img" className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md" title={t(model.local ? 'aiCenter.models.local' : 'aiCenter.models.deployable')} aria-label={t(model.local ? 'aiCenter.models.local' : 'aiCenter.models.deployable')}
        style={{ color: model.local ? 'var(--cp-text)' : 'var(--cp-muted)', background: 'var(--cp-surface-2)' }}>
        {model.local ? <Monitor size={14} strokeWidth={1.5} /> : <Download size={14} strokeWidth={1.5} />}
      </span>}
    </div>
    <div className="flex flex-wrap items-center gap-2 text-xs" style={muted}>
      {(model.metadata.api_types ?? []).map((api) => <span key={api} className="aic-tag">{api}</span>)}
      {model.metadata.parameter_scale && <span>{model.metadata.parameter_scale}</span>}
      {typeof context === 'number' && <span>{t('aiCenter.models.context', undefined, { count: context.toLocaleString(locale) })}</span>}
    </div>
    <div className="mt-auto flex w-full flex-wrap items-center justify-between gap-2 text-xs">
      <span className="flex items-center gap-1.5" style={{ color: model.available ? 'var(--cp-text)' : 'var(--cp-muted)' }}>
        <span className="aic-dot" data-tone={model.available ? 'ok' : 'muted'} />
        {model.available ? t('aiCenter.models.providerCount', undefined, { count: model.providers.length }) : t('aiCenter.models.unavailable')}
      </span>
      {marks.limit && <LimitStatusDot status={marks.limit} />}
    </div>
    {download !== undefined && <span className="flex items-center gap-1.5 text-xs" data-testid="model-card-download">
      <LoadingOrb size={12} decorative />
      {download === null ? t('aiCenter.local.state.downloading') : t('aiCenter.local.download.percent', undefined, { percent: Math.round(download) })}
    </span>}
    {(marks.price || marks.lowBalance) && <div className="flex w-full flex-wrap items-center gap-x-3 gap-y-1">
      {marks.price && <CreditPriceBadge price={marks.price} />}
      {marks.lowBalance && <StatusDot testId="model-credit-low" tone="error" label={t('aiCenter.models.creditLow', 'Your AI Credit is used up')} />}
    </div>}
  </button>
}

function ModelDetails({ model, prices, lm, onDeploy, onViewTask, onClose }: {
  model: ModelCardView
  prices: Map<string, EffectiveModel>
  lm: LocalModelsView
  onDeploy: (entry: LmCatalogEntry) => void
  onViewTask: (taskId: string) => void
  onClose: () => void
}) {
  const { t } = useI18n()
  const llm = model.metadata.llm
  const facts = [
    [t('aiCenter.models.vendor'), vendorNames[model.vendorId] ?? model.vendorId],
    [t('aiCenter.models.apiTypes'), model.metadata.api_types?.join(', ') ?? '—'],
    [t('aiCenter.models.specs'), llm ? [llm.spec, ...(llm.additional_specs ?? []).map((binding) => binding.spec)].join(', ') : '—'],
    [t('aiCenter.models.effort'), llm ? [llm, ...(llm.additional_specs ?? [])].map((binding) => `${binding.spec}: ${binding.effort}`).join(', ') : '—'],
    [t('aiCenter.models.defaultEffort'), llm?.default_effort ?? '—'],
    [t('aiCenter.models.supportedEfforts'), llm?.supported_efforts.join(', ') ?? '—'],
  ]
  return <div className="min-w-0 p-5 sm:p-6">
    <div className="mb-5 flex items-start justify-between gap-3">
      <div className="min-w-0"><p className="mb-1 text-xs" style={muted}>{t('aiCenter.models.details')}</p><h2 id="model-detail-title" className="aic-id text-lg font-medium">{model.id}</h2></div>
      <button type="button" onClick={onClose} aria-label={t('common.close')} className="aic-icon-btn" data-variant="ghost"><X size={18} strokeWidth={1.5} /></button>
    </div>
    <div className="mb-5">
      <WeightFactorControl subject={{ kind: 'model_factor', vendor: model.vendorId, model: model.id, factor: 1 }} label={model.id} />
    </div>
    {isVoiceCloneModel(model) && <p className="aic-notice mb-5 text-[13px]" data-testid="model-voice-note">{t('aiCenter.models.voiceClone')}</p>}
    <dl className="grid grid-cols-1 gap-4 sm:grid-cols-2">
      {facts.map(([label, value]) => <div key={label}><dt className="text-xs" style={muted}>{label}</dt><dd className="mt-1 break-all text-sm">{value}</dd></div>)}
    </dl>
    <h3 className="mb-2 mt-6 text-sm font-medium">{t('aiCenter.models.providers')}</h3>
    {model.providers.length ? <div className="space-y-2">{model.providers.map((provider) => <div key={provider.id} className="aic-inset p-3">
      <p className="flex items-center gap-2 break-all text-sm"><Monitor size={16} strokeWidth={1.5} className="shrink-0" style={{ color: provider.local ? 'var(--cp-text)' : 'var(--cp-muted)' }} />{provider.id}{provider.local && <span className="text-xs" style={muted}>{t('aiCenter.models.local')}</span>}</p>
      {provider.exact_models.map((exact) => <div key={exact} className="mt-1 flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
        <span className="text-xs"><ExactModelLabel exactModel={exact} /></span>
        {prices.get(exact) && <CreditPriceBadge price={prices.get(exact)!.price} />}
      </div>)}
    </div>)}</div> : <p className="text-sm" style={muted}>{t('aiCenter.models.noProviders')}</p>}
    <LocalDeployment card={model} lm={lm} onDeploy={onDeploy} onViewTask={onViewTask} />
    <details className="mt-5 rounded-lg" style={surface}>
      <summary className="min-h-11 cursor-pointer px-3 py-3 text-sm">{t('aiCenter.models.allMetadata')}</summary>
      <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-all px-3 pb-3 text-xs leading-5" style={muted}>{JSON.stringify(model.metadata, null, 2)}</pre>
    </details>
  </div>
}
