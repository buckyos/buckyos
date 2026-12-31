import { LoadingOrb } from '../../../../components/LoadingOrb'
import { ProviderRulesPanel } from './ProviderRulesPanel'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ChevronDown, ChevronRight, ExternalLink, Filter, MoreHorizontal, Power, RefreshCw, Save, Search, ShieldCheck, Trash2 } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { useFormFactor } from '../../../../models/DesktopUIDataModel'
import { useMobileBackHandler, useMobileHeader, useWindowMenu } from '../../../../desktop/windows/MobileNavContext'
import { useAICCStore } from '../../hooks/use-aicc-store'
import { useViewerIsAdmin } from '../../../settings/hooks/use-viewer-is-admin'
import { StatusBadge } from '../shared/StatusBadge'
import { ConfirmDialog } from '../shared/ConfirmDialog'
import { Switch } from '../shared/Switch'
import { ProviderImpactList } from './ProviderImpactList'
import { LongField } from '../shared/LongField'
import { isLegacySnProvider, isLocalModelsProvider, isManagedSnProvider, isSettingsRevisionConflict, type AuthStatus, type ModelMetadata, type ProviderSetupCatalog, type ProviderView } from '../../../../api/aicc_mgr'
import { providerProtocolClients } from '../../../../api/custom_provider_rules'
import { openSnAccount, useHasSnAccount } from '../../../my-sn-account/account'
import { openInAppShell } from '../../../../components/conversation/history/messageLinks'
import { baseUrlHost } from './wizard/zoneAicc'

type TFn = (key: string, fallback?: string, variables?: Record<string, string | number>) => string
type FilterKey = 'apiType' | 'logicalMount' | 'health' | 'costClass' | 'latencyClass' | 'tier'
type ProviderDetailSection = 'overview' | 'routing' | 'inventory' | 'rules'
type ProviderAction = 'refresh' | 'toggle' | 'key' | 'delete'
type MultiFilter = {
  query: string
  selected: string[]
}
type InventoryFilters = Record<FilterKey, MultiFilter>
type ProviderMetric = {
  label: string
  value: string
  detail?: string
  tone?: 'default' | 'ok' | 'warning' | 'accent'
}

function emptyMultiFilter(): MultiFilter {
  return { query: '', selected: [] }
}

function emptyInventoryFilters(): InventoryFilters {
  return {
    apiType: emptyMultiFilter(),
    logicalMount: emptyMultiFilter(),
    health: emptyMultiFilter(),
    costClass: emptyMultiFilter(),
    latencyClass: emptyMultiFilter(),
    tier: emptyMultiFilter(),
  }
}

function authStatusLabel(s: AuthStatus, t: TFn): string {
  switch (s) {
    case 'ok': return t('aiCenter.providers.authOk', 'Valid')
    case 'expired': return t('aiCenter.providers.authExpired', 'Expired')
    case 'invalid': return t('aiCenter.providers.authInvalid', 'Invalid')
    default: return t('aiCenter.providers.authUnknown', 'Unknown')
  }
}

function authStatusVariant(s: AuthStatus): 'ok' | 'warning' | 'error' | 'unknown' {
  switch (s) {
    case 'ok': return 'ok'
    case 'expired': return 'warning'
    case 'invalid': return 'error'
    default: return 'unknown'
  }
}

function modelHealthVariant(status: ModelMetadata['health']['status']): 'ok' | 'warning' | 'error' {
  if (status === 'available') return 'ok'
  if (status === 'degraded') return 'warning'
  return 'error'
}

interface ProviderDetailPanelProps {
  provider: ProviderView
  routingWeight: number
  onDeleted: () => void
  onBack?: () => void
  /** The `local` Provider of the Zone's model Apps: where they are managed. */
  onOpenLocalModels?: () => void
}

export function ProviderDetailPanel({ provider, routingWeight, onDeleted, onBack, onOpenLocalModels }: ProviderDetailPanelProps) {
  return (
    <ProviderDetailPanelBody
      key={provider.config.provider_instance_name}
      provider={provider}
      routingWeight={routingWeight}
      onDeleted={onDeleted}
      onBack={onBack}
      onOpenLocalModels={onOpenLocalModels}
    />
  )
}

function ProviderDetailPanelBody({ provider, routingWeight, onDeleted, onBack, onOpenLocalModels }: ProviderDetailPanelProps) {
  const { t, locale } = useI18n()
  const store = useAICCStore()
  const isMobile = useFormFactor() === 'mobile'
  const [activeSection, setActiveSection] = useState<ProviderDetailSection>('overview')
  const visibleSection = isMobile && activeSection === 'rules' ? 'overview' : activeSection
  const [confirmDelete, setConfirmDelete] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [deleteError, setDeleteError] = useState<string | null>(null)
  const [confirmDisable, setConfirmDisable] = useState(false)
  const [updatingFaulty, setUpdatingFaulty] = useState(false)
  const [faultyError, setFaultyError] = useState<string | null>(null)
  const isAdmin = useViewerIsAdmin() === true
  const [updatingEnabled, setUpdatingEnabled] = useState(false)
  const [enabledError, setEnabledError] = useState<string | null>(null)
  const [enabledFeedback, setEnabledFeedback] = useState<string | null>(null)
  const [showKeyDialog, setShowKeyDialog] = useState(false)
  const [apiKeyDraft, setApiKeyDraft] = useState('')
  const [updatingKey, setUpdatingKey] = useState(false)
  const [keyError, setKeyError] = useState<string | null>(null)
  const [keyFeedback, setKeyFeedback] = useState<string | null>(null)
  const [refreshingModels, setRefreshingModels] = useState(false)
  const [refreshFeedback, setRefreshFeedback] = useState<{ message: string; at: Date } | null>(null)
  const [refreshError, setRefreshError] = useState<string | null>(null)
  const [weightDraft, setWeightDraft] = useState(() => formatWeight(routingWeight))
  const [savingWeight, setSavingWeight] = useState(false)
  const [weightError, setWeightError] = useState<string | null>(null)
  const [actionsOpen, setActionsOpen] = useState(false)
  const [searchQuery, setSearchQuery] = useState('')
  const [filters, setFilters] = useState<InventoryFilters>(() => emptyInventoryFilters())
  const [inventoryFiltersOpen, setInventoryFiltersOpen] = useState(false)
  const [expandedGroups, setExpandedGroups] = useState<Set<string>>(() => new Set())
  const [setupCatalog, setSetupCatalog] = useState<ProviderSetupCatalog | null>(null)
  const actionsRef = useRef<HTMLDivElement | null>(null)

  const { config, status, account, inventory, upstream } = provider
  const managedSn = isManagedSnProvider(provider)
  const hasSnAccount = useHasSnAccount()
  const legacySn = isLegacySnProvider(provider)
  const localModels = isLocalModelsProvider(provider)
  // Registered by the system (SN activation, `local-models`): no key to change.
  const managed = managedSn || localModels
  // `sn-aicc-provider` can be deleted: Add Provider offers it again.
  const deletable = !legacySn && !localModels
  const upstreamNotice = upstream && upstreamStateNotice(upstream.state, t)
  const models = status.discovered_models
  const degradedCount = models.filter((m) => m.health.status === 'degraded').length
  const quotaWarningCount = models.filter((m) => m.health.quota_state === 'near_limit' || m.health.quota_state === 'exhausted').length
  const groupedModels = useMemo(
    () => groupInventoryModels(models, searchQuery, filters),
    [models, searchQuery, filters],
  )
  const filterOptions = useMemo(() => buildInventoryFilterOptions(models), [models])
  const protocolClients = providerProtocolClients(config, setupCatalog)

  useEffect(() => {
    if (visibleSection !== 'overview' || setupCatalog) return
    let cancelled = false
    void store.fetchProviderSetupCatalog()
      .then((catalog) => { if (!cancelled) setSetupCatalog(catalog) })
      .catch((error) => console.error('aicc.fetchProviderSetupCatalog failed', error))
    return () => { cancelled = true }
  }, [visibleSection, setupCatalog, store])

  const parsedWeight = Number(weightDraft)
  const weightValid = Number.isFinite(parsedWeight) && parsedWeight >= 0
  const clampedSliderWeight = weightValid ? Math.min(parsedWeight, 5) : 1
  const weightChanged = weightValid && Math.abs(parsedWeight - routingWeight) > 0.0001

  const updateWeightDraft = (value: string) => {
    setWeightDraft(value)
    setWeightError(null)
  }

  useEffect(() => {
    if (!actionsOpen) return
    const handlePointerDown = (event: PointerEvent) => {
      if (!actionsRef.current?.contains(event.target as Node)) {
        setActionsOpen(false)
      }
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setActionsOpen(false)
      }
    }
    document.addEventListener('pointerdown', handlePointerDown)
    document.addEventListener('keydown', handleKeyDown)
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown)
      document.removeEventListener('keydown', handleKeyDown)
    }
  }, [actionsOpen])

  const handleSaveWeight = () => {
    if (!weightValid) {
      setWeightError(t('aiCenter.providers.routingWeightInvalid', 'Use a non-negative number.'))
      return
    }
    setSavingWeight(true)
    void store.setProviderRoutingWeight(config.provider_instance_name, parsedWeight)
      .catch((error) => {
        console.error('aicc.setProviderRoutingWeight failed', error)
        setWeightError(isSettingsRevisionConflict(error)
          ? t('aiCenter.providers.settingsConflict', 'Settings changed elsewhere. The latest values have been loaded; please try again.')
          : t('aiCenter.providers.routingWeightSaveFailed', 'Could not save routing weight.'))
      })
      .finally(() => setSavingWeight(false))
  }

  const handleUpdateKey = async () => {
    const nextKey = apiKeyDraft.trim()
    if (!nextKey) {
      setKeyError(t('aiCenter.providers.apiKeyRequired', 'Enter an API key.'))
      return
    }
    setUpdatingKey(true)
    setKeyError(null)
    try {
      await store.updateProviderKey(provider, nextKey)
      setApiKeyDraft('')
      setShowKeyDialog(false)
      setKeyFeedback(t('aiCenter.providers.updateKeySuccess', 'API key updated and AICC reloaded.'))
      setRefreshFeedback({ message: t('aiCenter.providers.modelsRefreshedNow', 'Provider models refreshed just now.'), at: new Date() })
    } catch (error) {
      console.error('aicc.updateProviderKey failed', error)
      setKeyError(isSettingsRevisionConflict(error) ? t('aiCenter.providers.settingsConflict', 'Settings changed elsewhere. The latest values have been loaded; please try again.') : errorMessage(error, t('aiCenter.providers.updateKeyFailed', 'Could not update API key.')))
    } finally {
      setUpdatingKey(false)
    }
  }

  const handleRefreshModels = async () => {
    setRefreshingModels(true)
    setRefreshError(null)
    setRefreshFeedback(null)
    try {
      await store.refreshProviderModels(config.id)
      setRefreshFeedback({ message: t('aiCenter.providers.refreshModelsSuccess', 'Provider models refreshed.'), at: new Date() })
    } catch (error) {
      console.error('aicc.refreshProviderModels failed', error)
      setRefreshError(errorMessage(error, t('aiCenter.providers.refreshModelsFailed', 'Could not refresh provider models.')))
    } finally {
      setRefreshingModels(false)
    }
  }

  const handleSetProviderEnabled = async (enabled: boolean) => {
    setUpdatingEnabled(true)
    setEnabledError(null)
    setEnabledFeedback(null)
    try {
      await store.setProviderEnabled(provider, enabled)
      setConfirmDisable(false)
      setEnabledFeedback(enabled
        ? t('aiCenter.providers.enabledSuccess', 'Provider enabled and AICC reloaded.')
        : t('aiCenter.providers.disabledSuccess', 'Provider disabled and removed from routing.'))
    } catch (error) {
      console.error('aicc.setProviderEnabled failed', error)
      setEnabledError(isSettingsRevisionConflict(error) ? t('aiCenter.providers.settingsConflict', 'Settings changed elsewhere. The latest values have been loaded; please try again.') : errorMessage(error, t('aiCenter.providers.toggleFailed', 'Could not update Provider status.')))
    } finally {
      setUpdatingEnabled(false)
    }
  }

  const handleMarkFaulty = async (marked: boolean) => {
    setUpdatingFaulty(true)
    setFaultyError(null)
    try {
      await store.setProviderMarkedFaulty(provider, marked)
    } catch (error) {
      console.error('aicc.setProviderMarkedFaulty failed', error)
      setFaultyError(isSettingsRevisionConflict(error) ? t('aiCenter.providers.settingsConflict', 'Settings changed elsewhere. The latest values have been loaded; please try again.') : errorMessage(error, t('aiCenter.providers.faultyFailed', 'Could not change the faulty mark.')))
    } finally {
      setUpdatingFaulty(false)
    }
  }

  const handleDelete = async () => {
    setDeleting(true)
    setDeleteError(null)
    try {
      await store.deleteProvider(config.id)
      setConfirmDelete(false)
      onDeleted()
    } catch (error) {
      console.error('aicc.deleteProvider failed', error)
      setDeleteError(errorMessage(error, t('aiCenter.providers.deleteFailed', 'Could not delete provider.')))
    } finally {
      setDeleting(false)
    }
  }

  const setFilter = (key: FilterKey, value: MultiFilter) => {
    setFilters((current) => ({ ...current, [key]: value }))
  }

  const toggleGroup = (groupKey: string) => {
    setExpandedGroups((current) => {
      const next = new Set(current)
      if (next.has(groupKey)) next.delete(groupKey)
      else next.add(groupKey)
      return next
    })
  }

  const balanceDisplay = account.balance_supported && account.balance_value != null
    ? `${account.balance_unit === 'usd' ? '$' : ''}${account.balance_value}${account.balance_unit === 'credit' ? ' Credit' : ''}`
    : account.usage_supported
      ? t('aiCenter.providers.usageOnly', 'Usage only')
      : t('aiCenter.providers.balanceUnavailable', 'Not available')
  const routingWeightLabel = routingWeight === 0
    ? t('aiCenter.providers.routingDisabled', 'Disabled for routing')
    : routingWeight < 1
      ? t('aiCenter.providers.routingDownweighted', 'Downweighted')
      : routingWeight > 1
        ? t('aiCenter.providers.routingUpweighted', 'Upweighted')
        : t('aiCenter.providers.routingDefault', 'Default')
  // A phone shows the detail as its own page: its name and Back are the title row's, its actions are the window's menu.
  const runAction = (action: ProviderAction) => {
    setActionsOpen(false)
    switch (action) {
      case 'refresh':
        if (!refreshingModels && config.enabled) void handleRefreshModels()
        return
      case 'toggle':
        if (updatingEnabled) return
        if (config.enabled) setConfirmDisable(true)
        else void handleSetProviderEnabled(true)
        return
      case 'key':
        setShowKeyDialog(true)
        setKeyError(null)
        setKeyFeedback(null)
        return
      case 'delete':
        setConfirmDelete(true)
        setDeleteError(null)
    }
  }
  useMobileHeader(isMobile ? { title: config.name, second_row: null } : null)
  useMobileBackHandler(isMobile && onBack ? onBack : null)
  useWindowMenu(isMobile ? [
    ...(config.enabled ? [{ id: 'refresh', icon: 'refresh', label: refreshingModels ? t('aiCenter.providers.refreshingModels', 'Refreshing Models') : t('aiCenter.providers.refreshModels', 'Refresh Models') }] : []),
    { id: 'toggle', label: config.enabled ? t('aiCenter.providers.disable', 'Disable Provider') : t('aiCenter.providers.enable', 'Enable Provider') },
    ...(managed ? [] : [{ id: 'key', icon: 'edit', label: t('aiCenter.providers.updateKey', 'Update Key') }]),
    ...(deletable ? [{ id: 'delete', icon: 'delete', label: t('aiCenter.providers.delete', 'Delete'), danger: true }] : []),
  ] : [], (id) => runAction(id as ProviderAction))

  const desktopMetrics = [
    { label: t('aiCenter.providers.inventoryModels', 'Inventory models'), value: models.length.toString(), detail: inventory.inventory_revision, tone: 'accent' as const },
    { label: t('aiCenter.providers.health', 'Health'), value: `${models.length - degradedCount}/${models.length}`, detail: t('aiCenter.providers.availableModels', 'available models'), tone: degradedCount > 0 ? 'warning' as const : 'ok' as const },
    { label: t('aiCenter.providers.quota', 'Quota'), value: quotaWarningCount ? `${quotaWarningCount}` : '0', detail: quotaWarningCount ? t('aiCenter.providers.quotaWarning', 'needs attention') : t('aiCenter.providers.quotaNormal', 'normal'), tone: quotaWarningCount ? 'warning' as const : 'ok' as const },
    { label: t('aiCenter.providers.routingWeight', 'Routing weight'), value: formatWeight(routingWeight), detail: routingWeightLabel, tone: routingWeight === 0 ? 'warning' as const : 'accent' as const },
  ]

  return (
    <div className="flex flex-col gap-4">
      {!isMobile && (
        <div className="flex items-center justify-between gap-3">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <h2 className="aic-page-title min-w-0 flex-1 truncate">
              {config.name}
            </h2>
          </div>
          <div ref={actionsRef} className="relative shrink-0">
            <button
              type="button"
              onClick={() => setActionsOpen((value) => !value)}
              className="aic-icon-btn"
              aria-label={t('aiCenter.providers.actions', 'Provider actions')}
            >
              <MoreHorizontal size={18} strokeWidth={1.5} />
            </button>
            {actionsOpen && (
              <div
                className="absolute right-0 top-11 z-10 flex w-52 flex-col rounded-lg p-1"
                style={{ background: 'var(--cp-surface-opaque)', border: '1px solid var(--aic-line)', boxShadow: '0 8px 24px rgba(0,0,0,0.12)' }}
              >
                <MenuAction
                  icon={refreshingModels ? <LoadingOrb size={14} decorative /> : <RefreshCw size={14} />}
                  label={refreshingModels ? t('aiCenter.providers.refreshingModels', 'Refreshing Models') : t('aiCenter.providers.refreshModels', 'Refresh Models')}
                  onClick={() => runAction('refresh')}
                  disabled={refreshingModels || !config.enabled}
                />
                <MenuAction
                  icon={<Power size={14} />}
                  label={config.enabled
                    ? t('aiCenter.providers.disable', 'Disable Provider')
                    : t('aiCenter.providers.enable', 'Enable Provider')}
                  onClick={() => runAction('toggle')}
                  disabled={updatingEnabled}
                />
                {!managed && <MenuAction
                  icon={<ShieldCheck size={14} />}
                  label={t('aiCenter.providers.updateKey', 'Update Key')}
                  onClick={() => runAction('key')}
                />}
                {deletable && <MenuAction
                  icon={<Trash2 size={14} />}
                  label={t('aiCenter.providers.delete', 'Delete')}
                  onClick={() => runAction('delete')}
                  danger
                />}
              </div>
            )}
          </div>
        </div>
      )}
      <LongField
        value={`${config.provider_instance_name} / ${config.provider_runtime_type} / ${config.provider_origin}`}
        className={isMobile ? 'text-left text-xs' : '-mt-3 text-xs'}
        tone="muted"
        mono
        copyable
      />

      <div className="aic-tabs">
        {([
          ['overview', t('aiCenter.providers.overview', 'Overview')],
          ['routing', t('aiCenter.providers.routing', 'Routing')],
          ['inventory', t('aiCenter.providers.inventory', 'Inventory')],
          ...(!isMobile && config.provider_profile_id === 'custom'
            ? [['rules', t('aiCenter.rules.title', 'Provider rules')]] as Array<[ProviderDetailSection, string]>
            : []),
        ] as Array<[ProviderDetailSection, string]>).map(([section, label]) => (
          <button
            key={section}
            type="button"
            onClick={() => setActiveSection(section)}
            aria-pressed={visibleSection === section}
          >
            {label}
          </button>
        ))}
      </div>

      {!isMobile && config.provider_profile_id === 'custom' && (
        <div hidden={visibleSection !== 'rules'}>
          <ProviderRulesPanel provider={provider} active={visibleSection === 'rules'} />
        </div>
      )}

      {visibleSection === 'overview' && (
      <>
      <InlineNotice tone={config.enabled ? upstreamNotice?.tone ?? 'info' : 'warning'}>
        <span className={upstream ? 'basis-full' : undefined} data-testid="provider-notice" data-upstream-state={upstream?.state}>
          {config.enabled
            ? upstreamNotice
              ? upstreamNotice.text
              : managedSn
              ? t('aiCenter.providers.snManaged', 'SN Router is managed automatically from this Zone SN activation and configuration.')
              : localModels
              ? t('aiCenter.providers.localManaged')
              : t('aiCenter.providers.enabledNotice', 'This Provider participates in model routing.')
            : t('aiCenter.providers.disabledNotice', 'This Provider is disabled and does not participate in model routing.')}
        </span>
        {upstream?.message && <span className="basis-full" data-testid="provider-upstream-message" style={{ color: 'var(--cp-muted)' }}>
          {t('aiCenter.providers.upstream.message', 'Message from the SN: {{message}}', { message: upstream.message })}
        </span>}
        {upstream && (!managedSn || hasSnAccount) && (['recharge', 'manage'] as const).map(target => {
          const href = upstream[`${target}_url`]
          if (!href) return null
          const label = target === 'recharge' ? t('aiCenter.sn.topUp') : t('aiCenter.sn.manage')
          const content = <><ExternalLink size={14} strokeWidth={1.5} />{label}</>
          const props = { className: 'aic-btn', 'data-size': 'sm', 'data-testid': target === 'recharge' ? 'provider-top-up' : 'provider-manage' }
          return managedSn
            ? <button key={target} type="button" {...props} onClick={() => void openSnAccount(target)}>{content}</button>
            : <a key={target} {...props} href={href} target="_blank" rel="noopener noreferrer" onClick={openInAppShell}>{content}</a>
        })}
        {localModels && onOpenLocalModels && <button type="button" className="aic-link" onClick={onOpenLocalModels} data-testid="provider-open-local-models">
          {t('aiCenter.providers.openLocalModels')}
        </button>}
      </InlineNotice>
      {config.marked_faulty && (
        <InlineNotice tone="warning">
          <span data-testid="provider-faulty-notice">{t('aiCenter.providers.faultyNotice', 'Marked faulty: no call is sent to it. Usecases with an unavailable policy use their backup; the others fail at once.')}</span>
        </InlineNotice>
      )}
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        {desktopMetrics.map((metric) => (
          <Metric key={metric.label} label={metric.label} value={metric.value} detail={metric.detail} tone={metric.tone} />
        ))}
      </div>

      <dl className="aic-card flex flex-col px-5 py-1">
        <Row label={t('aiCenter.providers.profile', 'Profile')} value={config.provider_profile_id} copyValue={config.provider_profile_id} />
        {config.provider_profile_id === 'custom' ? (
          <Row
            label={t('aiCenter.providers.protocolClients', 'Protocol clients')}
            value={
              <div className="flex min-w-0 flex-col items-end gap-1" data-testid="provider-protocol-clients">
                {(config.protocol_adapters ?? []).map((adapter, index) => (
                  <span key={adapter.id} className="aic-id text-xs">
                    {adapter.id}{index === 0 ? ` (${t('aiCenter.rules.default', 'default')})` : ''}
                    {adapter.base_url ? ` · ${adapter.base_url}` : ''}
                    {adapter.credential ? ` · ${adapter.credential.kind === 'bearer' ? 'Bearer' : adapter.credential.header_name}` : ''}
                  </span>
                ))}
                <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>
                  {t('aiCenter.providers.clientsFixed', 'To change the protocol clients, delete this Provider and add it again.')}
                </span>
              </div>
            }
          />
        ) : (
          <Row
            label={t('aiCenter.providers.protocolClients', 'Protocol clients')}
            value={[`${protocolClients[0]} (${t('aiCenter.rules.default', 'default')})`, ...protocolClients.slice(1)].join(', ')}
            expandable
          />
        )}
        <Row label={t('aiCenter.providers.enabled', 'Enabled')} value={config.enabled ? t('common.on', 'On') : t('common.off', 'Off')} />
        <Row label={t('aiCenter.providers.routingWeight', 'Routing weight')} value={`${formatWeight(routingWeight)} / ${routingWeightLabel}`} />
        <Row label={t('aiCenter.providers.runtimeType', 'Runtime type')} value={config.provider_runtime_type} copyValue={config.provider_runtime_type} />
        {!legacySn && <Row label={t('aiCenter.providers.baseUrl', 'Base URL')} value={config.base_url || t('aiCenter.providers.default', 'Default')} copyValue={config.base_url} expandable />}
        {upstream?.base_url && <Row label={t('aiCenter.providers.upstream.server', 'AI server')} value={baseUrlHost(upstream.base_url) || upstream.base_url} />}
        <Row
          label={t('aiCenter.providers.auth', 'Authentication')}
          value={
            <span className="inline-flex items-center gap-2">
              {legacySn
                ? t('aiCenter.providers.snDeviceSessionAuth', 'SN SSO via device login')
                : config.auth_mode ?? '-'}
              <StatusBadge status={authStatusVariant(status.auth_status)} label={authStatusLabel(status.auth_status, t)} />
            </span>
          }
        />
        <Row label={t('aiCenter.providers.pricingMode', 'Pricing mode')} value={account.pricing_mode} />
        <Row label={t('aiCenter.providers.balance', 'Balance')} value={balanceDisplay} />
        <Row label={t('aiCenter.providers.lastSync', 'Last sync')} value={formatTimestamp(status.last_model_sync_at)} />
        <Row
          label={t('aiCenter.providers.autoSync', 'Auto sync')}
          value={config.auto_sync_models ? t('common.on', 'On') : t('common.off', 'Off')}
        />
      </dl>
      </>
      )}

      {visibleSection === 'routing' && (
      <>
      <div
        className="aic-card flex flex-col gap-2 p-5"
        data-testid="provider-faulty"
        data-marked={config.marked_faulty === true}
      >
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <div className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.providers.markFaulty', 'Mark as faulty')}</div>
            <div className="mt-1 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
              {t('aiCenter.providers.markFaultyHint', 'Routing does not change. Usecases with an unavailable policy switch to their backup at once; the others fail immediately. For a long outage, disable the Provider instead.')}
            </div>
          </div>
          <Switch
            checked={config.marked_faulty === true}
            disabled={!isAdmin || updatingFaulty}
            onChange={(marked) => void handleMarkFaulty(marked)}
            label={t('aiCenter.providers.markFaulty', 'Mark as faulty')}
            testId="provider-faulty-switch"
          />
        </div>
        {!isAdmin && <div className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.providers.markFaultyAdmin', 'Only an administrator can change it.')}</div>}
        {faultyError && <div className="text-xs" style={{ color: 'var(--aic-ink-error)' }}>{faultyError}</div>}
      </div>
      <div className="aic-card flex flex-col gap-3 p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
              {t('aiCenter.providers.routingWeight', 'Routing weight')}
            </div>
            <div className="text-xs" style={{ color: 'var(--cp-muted)' }}>
              {routingWeightLabel}
            </div>
          </div>
          <button
            type="button"
            onClick={handleSaveWeight}
            disabled={!weightChanged || savingWeight}
            className="aic-btn"
            data-size="sm"
          >
            <Save size={14} strokeWidth={1.5} />
            {savingWeight ? t('common.saving', 'Saving...') : t('common.save', 'Save')}
          </button>
        </div>
        <div className="grid grid-cols-[1fr_5rem] gap-3 items-center">
          <input
            type="range"
            min="0"
            max="5"
            step="0.1"
            value={clampedSliderWeight}
            onChange={(event) => updateWeightDraft(event.target.value)}
            aria-label={t('aiCenter.providers.routingWeight', 'Routing weight')}
            style={{ accentColor: 'var(--cp-accent)' }}
          />
          <input
            type="number"
            min="0"
            step="0.1"
            value={weightDraft}
            onChange={(event) => updateWeightDraft(event.target.value)}
            className="aic-field aic-num w-20 !px-2"
            aria-label={t('aiCenter.providers.routingWeightValue', 'Routing weight value')}
          />
        </div>
        <div className="text-xs" style={{ color: weightError ? 'var(--aic-ink-error)' : 'var(--cp-muted)' }}>
          {weightError ?? t('aiCenter.providers.routingWeightHint', '0 disables routing, 1 keeps the default, values above 1 prefer this provider.')}
        </div>
      </div>

      {config.enabled && status.model_sync_status !== 'ok' && (
        <InlineNotice tone="warning">
          <span>{t('aiCenter.providers.syncFailedNotice', 'Last inventory sync failed. Existing models remain usable, but refresh is recommended.')}</span>
        </InlineNotice>
      )}
      {keyFeedback && <InlineNotice tone="success">{keyFeedback}</InlineNotice>}
      {refreshFeedback && (
        <InlineNotice tone="success">
          {refreshFeedback.message} {t('aiCenter.providers.updatedAt', 'Updated at')} {refreshFeedback.at.toLocaleTimeString(locale)}
        </InlineNotice>
      )}
      {refreshError && <InlineNotice tone="error">{refreshError}</InlineNotice>}
      {enabledFeedback && <InlineNotice tone="success">{enabledFeedback}</InlineNotice>}
      {enabledError && <InlineNotice tone="error">{enabledError}</InlineNotice>}
      </>
      )}

      {visibleSection === 'inventory' && (
        <div className="flex flex-col gap-3">
          {(inventory.filtered_capabilities?.length ?? 0) > 0 && (
            <details className="aic-card px-4 py-3 text-xs">
              <summary className="flex cursor-pointer items-center gap-2 text-[13px]" style={{ color: 'var(--cp-text)' }}>
                <span className="aic-dot" data-tone="warning" />
                {t('aiCenter.providers.filteredCapabilities', 'Unsupported capabilities filtered out')}: {inventory.filtered_capabilities?.length}
              </summary>
              <div className="mt-2 max-h-64 overflow-auto">
                {inventory.filtered_capabilities?.map((item, index) => (
                  <div key={index} className="border-t py-2 break-words" style={{ borderColor: 'var(--aic-line)' }}>
                    <p className="aic-id">{item.provider_model_id} · {item.api_type}</p>
                    <p className="aic-id" style={{ color: 'var(--cp-muted)' }}>{item.protocol_adapter_id}{item.operation_id ? ` · ${item.operation_id}` : ''}</p>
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
          <InventoryToolbar
            t={t}
            searchQuery={searchQuery}
            onSearchChange={setSearchQuery}
            filters={filters}
            filterOptions={filterOptions}
            resultCount={groupedModels.reduce((count, group) => count + 1 + group.variants.length, 0)}
            onFilterChange={setFilter}
            filtersOpen={inventoryFiltersOpen}
            onToggleFilters={() => setInventoryFiltersOpen((value) => !value)}
          />
          {groupedModels.length > 0 ? (
            <div className="aic-card overflow-hidden">
              {groupedModels.map((group) => (
                <ModelInventoryGroup
                  key={group.key}
                  group={group}
                  expanded={expandedGroups.has(group.key)}
                  onToggle={() => toggleGroup(group.key)}
                  t={t}
                />
              ))}
            </div>
          ) : (
            <div className="aic-card p-5 text-sm" style={{ color: 'var(--cp-muted)' }}>
              {t('aiCenter.providers.noModelsMatch', 'No models match the current search and filters.')}
            </div>
          )}
        </div>
      )}

      {!managed && <UpdateKeyDialog
        open={showKeyDialog}
        apiKey={apiKeyDraft}
        error={keyError}
        loading={updatingKey}
        t={t}
        onChange={(value) => {
          setApiKeyDraft(value)
          setKeyError(null)
        }}
        onConfirm={handleUpdateKey}
        onCancel={() => {
          if (!updatingKey) {
            setShowKeyDialog(false)
            setApiKeyDraft('')
            setKeyError(null)
          }
        }}
      />}

      {deletable && <ConfirmDialog
        open={confirmDelete}
        title={t('aiCenter.providers.deleteTitle', 'Delete Provider')}
        message={managedSn
          ? t('aiCenter.providers.deleteSnConfirm', 'This Zone will stop using AI from your SN account. The Zone owner can restore SN Router in My SN or add it again from Add Provider.')
          : t('aiCenter.providers.deleteConfirm', 'Are you sure you want to delete this provider? This action cannot be undone.')}
        confirmLabel={t('aiCenter.providers.delete', 'Delete')}
        confirming={deleting}
        error={deleteError}
        onConfirm={() => { void handleDelete() }}
        onCancel={() => {
          if (!deleting) setConfirmDelete(false)
        }}
      >
        {isAdmin && confirmDelete && <ProviderImpactList provider={config.provider_instance_name} />}
      </ConfirmDialog>}
      <ConfirmDialog
        open={confirmDisable}
        title={t('aiCenter.providers.disableTitle', 'Disable Provider')}
        message={t('aiCenter.providers.disableConfirm', 'This Provider will be removed from model routing until you enable it again.')}
        confirmLabel={t('aiCenter.providers.disable', 'Disable Provider')}
        confirmingLabel={t('aiCenter.providers.disabling', 'Disabling')}
        confirming={updatingEnabled}
        error={enabledError}
        onConfirm={() => { void handleSetProviderEnabled(false) }}
        onCancel={() => {
          if (!updatingEnabled) setConfirmDisable(false)
        }}
      >
        {isAdmin && confirmDisable && <ProviderImpactList provider={config.provider_instance_name} />}
      </ConfirmDialog>
    </div>
  )
}

/** What a state of the SN's AI access means for the owner, and whether there is anything to do. */
function upstreamStateNotice(state: string, t: TFn): { tone: 'info' | 'warning' | 'error'; text: string } {
  switch (state) {
    case 'ready': return { tone: 'info', text: t('aiCenter.providers.upstream.ready', 'Your SN account provides AI for this Zone. Nothing needs to be set up.') }
    case 'pending': return { tone: 'info', text: t('aiCenter.providers.upstream.pending', 'The SN is still setting up AI for your account. You don’t need to do anything: it starts working on its own once that is done.') }
    case 'switching': return { tone: 'warning', text: t('aiCenter.providers.upstream.switching', 'The SN is moving your account to another AI server. Requests may fail for a short while and then recover on their own; you don’t need to do anything.') }
    case 'blocked': return { tone: 'error', text: t('aiCenter.providers.upstream.blocked', 'AI for your SN account is on hold and has to be sorted out by the SN operator. Check your SN account page or contact SN support.') }
    case 'ineligible': return { tone: 'warning', text: t('aiCenter.providers.upstream.ineligible', 'This SN does not provide AI for your account. To use AI in this Zone, add another Provider.') }
    default: return { tone: 'warning', text: t('aiCenter.providers.upstream.unknown', 'The SN reported a status this version of BuckyOS does not know: {{state}}.', { state }) }
  }
}

function Metric({ label, value, detail, tone = 'default' }: { label: string; value: string; detail?: string; tone?: ProviderMetric['tone'] }) {
  return (
    <div className="aic-card flex min-w-0 flex-col p-4">
      <div className="flex items-center gap-2 text-xs leading-4" style={{ color: 'var(--cp-muted)' }}>
        {tone === 'warning' && <span className="aic-dot" data-tone="warning" />}
        <span className="truncate">{label}</span>
      </div>
      <div className="aic-num mt-2 text-xl font-medium leading-7" style={{ color: 'var(--cp-text)' }}>{value}</div>
      <div className="mt-1 truncate text-xs" title={detail} style={{ color: 'var(--cp-muted)' }}>{detail ?? ''}</div>
    </div>
  )
}

function InventoryToolbar({
  t,
  searchQuery,
  onSearchChange,
  filters,
  filterOptions,
  resultCount,
  onFilterChange,
  filtersOpen,
  onToggleFilters,
}: {
  t: TFn
  searchQuery: string
  onSearchChange: (value: string) => void
  filters: InventoryFilters
  filterOptions: Record<FilterKey, string[]>
  resultCount: number
  onFilterChange: (key: FilterKey, value: MultiFilter) => void
  filtersOpen: boolean
  onToggleFilters: () => void
}) {
  const activeFilterCount = Object.values(filters).reduce((count, filter) => count + filter.selected.length + (filter.query.trim() ? 1 : 0), 0)
  return (
    <div className="flex flex-col gap-3">
      <label className="relative block">
        <Search size={14} strokeWidth={1.5} className="absolute left-3 top-1/2 -translate-y-1/2" style={{ color: 'var(--cp-muted)' }} />
        <input
          value={searchQuery}
          onChange={(event) => onSearchChange(event.target.value)}
          placeholder={t('aiCenter.providers.searchModels', 'Search models')}
          className="aic-field w-full !pl-9 !pr-16"
        />
        <button
          type="button"
          onClick={onToggleFilters}
          className="absolute right-1 top-1/2 flex h-7 min-w-7 -translate-y-1/2 items-center justify-center gap-1 rounded-md px-2 text-xs"
          aria-pressed={filtersOpen}
          style={{
            color: filtersOpen || activeFilterCount > 0 ? 'var(--cp-text)' : 'var(--cp-muted)',
            background: filtersOpen || activeFilterCount > 0 ? 'var(--aic-selected)' : 'transparent',
          }}
          aria-label={t('aiCenter.providers.filters', 'Filters')}
        >
          <Filter size={14} strokeWidth={1.5} />
          <span className="aic-num">{resultCount}</span>
        </button>
      </label>
      {filtersOpen && <div className="aic-inset grid grid-cols-1 gap-3 p-3 sm:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-6">
        <MultiSelectFilter label={t('aiCenter.providers.apiType', 'API type')} value={filters.apiType} options={filterOptions.apiType} onChange={(value) => onFilterChange('apiType', value)} />
        <MultiSelectFilter label={t('aiCenter.providers.logicalMount', 'Logical mount')} value={filters.logicalMount} options={filterOptions.logicalMount} onChange={(value) => onFilterChange('logicalMount', value)} />
        <MultiSelectFilter label={t('aiCenter.providers.health', 'Health')} value={filters.health} options={filterOptions.health} onChange={(value) => onFilterChange('health', value)} />
        <MultiSelectFilter label={t('aiCenter.providers.costClass', 'Cost class')} value={filters.costClass} options={filterOptions.costClass} onChange={(value) => onFilterChange('costClass', value)} />
        <MultiSelectFilter label={t('aiCenter.providers.latencyClass', 'Latency class')} value={filters.latencyClass} options={filterOptions.latencyClass} onChange={(value) => onFilterChange('latencyClass', value)} />
        <MultiSelectFilter label={t('aiCenter.providers.tier', 'Tier')} value={filters.tier} options={filterOptions.tier} onChange={(value) => onFilterChange('tier', value)} />
      </div>}
    </div>
  )
}

function MultiSelectFilter({ label, value, options, onChange }: { label: string; value: MultiFilter; options: string[]; onChange: (value: MultiFilter) => void }) {
  const { t } = useI18n()
  const selectedCount = value.selected.length
  const [open, setOpen] = useState(false)
  const [showAllOptions, setShowAllOptions] = useState(false)
  const rootRef = useRef<HTMLDivElement | null>(null)
  const visibleOptions = showAllOptions
    ? options
    : Array.from(new Set([...options.slice(0, 6), ...value.selected]))
  const hiddenOptionCount = Math.max(0, options.length - visibleOptions.length)
  const toggleOption = (option: string) => {
    const selected = value.selected.includes(option)
      ? value.selected.filter((item) => item !== option)
      : [...value.selected, option]
    onChange({ ...value, selected })
  }

  useEffect(() => {
    if (!open) return
    const handlePointerDown = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) {
        setOpen(false)
      }
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setOpen(false)
      }
    }
    document.addEventListener('pointerdown', handlePointerDown)
    document.addEventListener('keydown', handleKeyDown)
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown)
      document.removeEventListener('keydown', handleKeyDown)
    }
  }, [open])

  return (
    <div ref={rootRef} className="relative flex flex-col gap-1 min-w-0">
      <span className="truncate text-xs" title={label} style={{ color: 'var(--cp-muted)' }}>{label}</span>
      <div
        className="flex min-h-9 items-center rounded-lg"
        style={{ background: 'var(--cp-surface)', border: '1px solid var(--aic-line)' }}
      >
        <input
          value={value.query}
          onChange={(event) => onChange({ ...value, query: event.target.value })}
          placeholder={selectedCount > 0 ? t('aiCenter.providers.selectedCount', '{{count}} selected', { count: selectedCount }) : t('common.all', 'All')}
          className="min-w-0 flex-1 rounded-l-lg bg-transparent px-3 py-1.5 text-[13px] outline-none"
          style={{ color: 'var(--cp-text)' }}
        />
        <button
          type="button"
          onClick={() => setOpen((current) => !current)}
          className="flex h-9 w-8 shrink-0 items-center justify-center rounded-r-lg"
          style={{ color: selectedCount > 0 ? 'var(--cp-text)' : 'var(--cp-muted)', borderLeft: '1px solid var(--aic-line)' }}
          aria-label={t('aiCenter.providers.filterOptions', '{{label}} options', { label })}
        >
          <ChevronDown size={14} />
        </button>
      </div>
      {open && (
        <div
          className="absolute left-0 top-[3.6rem] z-20 flex max-h-56 w-full min-w-48 flex-col gap-0.5 overflow-auto rounded-lg p-1"
          style={{ background: 'var(--cp-surface-opaque)', border: '1px solid var(--aic-line)', boxShadow: '0 8px 24px rgba(0,0,0,0.12)' }}
        >
          <button
            type="button"
            onClick={() => onChange({ ...value, selected: [] })}
            className="min-h-8 rounded-md px-2 text-left text-[13px] hover:bg-[color:var(--aic-hover)]"
            style={{ color: 'var(--cp-muted)' }}
          >
            {t('common.all', 'All')}
          </button>
          {visibleOptions.map((option) => (
            <label key={option} className="flex min-h-8 items-center gap-2 rounded-md px-2 text-[13px] hover:bg-[color:var(--aic-hover)]" style={{ color: 'var(--cp-text)' }}>
              <input
                type="checkbox"
                checked={value.selected.includes(option)}
                onChange={() => toggleOption(option)}
              />
              <span className="truncate" title={option}>{option}</span>
            </label>
          ))}
          {hiddenOptionCount > 0 && (
            <button
              type="button"
              onClick={() => setShowAllOptions(true)}
              className="min-h-8 rounded-md px-2 text-left text-[13px] hover:bg-[color:var(--aic-hover)]"
              style={{ color: 'var(--cp-muted)' }}
            >
              {t('aiCenter.providers.showMoreOptions', 'Show more')} ({hiddenOptionCount})
            </button>
          )}
          {showAllOptions && options.length > 6 && (
            <button
              type="button"
              onClick={() => setShowAllOptions(false)}
              className="min-h-8 rounded-md px-2 text-left text-[13px] hover:bg-[color:var(--aic-hover)]"
              style={{ color: 'var(--cp-muted)' }}
            >
              {t('aiCenter.providers.showLessOptions', 'Show less')}
            </button>
          )}
        </div>
      )}
    </div>
  )
}

type ModelGroup = {
  key: string
  label: string
  primary: ModelMetadata
  variants: ModelMetadata[]
}

function ModelInventoryGroup({ group, expanded, onToggle, t }: { group: ModelGroup; expanded: boolean; onToggle: () => void; t: TFn }) {
  const hasVariants = group.variants.length > 0
  return (
    <div className="border-t first:border-t-0" style={{ borderColor: 'var(--aic-line)' }}>
      <ModelInventoryRow model={group.primary} t={t} groupLabel={group.label} />
      {hasVariants && (
        <button
          type="button"
          onClick={onToggle}
          className="flex min-h-9 w-full items-center gap-1.5 px-5 text-xs transition-colors hover:bg-[color:var(--aic-hover)]"
          style={{ color: 'var(--cp-muted)' }}
          aria-expanded={expanded}
        >
          {expanded ? <ChevronDown size={14} strokeWidth={1.5} /> : <ChevronRight size={14} strokeWidth={1.5} />}
          <span>{t('aiCenter.providers.variantCount', '{{count}} variants', { count: group.variants.length })}</span>
        </button>
      )}
      {hasVariants && expanded && (
        <div className="mx-5 mb-4 flex flex-col overflow-hidden rounded-lg" style={{ border: '1px solid var(--aic-line)' }}>
          {group.variants.map((model) => (
            <ModelInventoryRow key={model.exact_model} model={model} t={t} compact />
          ))}
        </div>
      )}
    </div>
  )
}

function ModelInventoryRow({ model, t, compact = false, groupLabel }: { model: ModelMetadata; t: TFn; compact?: boolean; groupLabel?: string }) {
  return (
    <div className={compact ? 'border-t px-4 py-3 first:border-t-0' : 'px-5 py-4'} style={compact ? { borderColor: 'var(--aic-line)', background: 'var(--cp-surface-2)' } : undefined}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0">
          <LongField value={model.provider_model_id} className="text-sm font-medium" mono />
          <LongField
            value={[
              model.model_driver,
              model.provider_actual_model_id !== model.provider_model_id ? model.provider_actual_model_id : undefined,
              groupLabel,
              model.logical_mounts.join(', '),
              model.api_types.join(', '),
            ].filter(Boolean).join(' / ')}
            className="text-xs"
            tone="muted"
            copyable={false}
            expandable
          />
        </div>
        <StatusBadge status={modelHealthVariant(model.health.status)} label={model.health.status} />
      </div>
      <div className="mt-3 grid grid-cols-2 gap-x-4 gap-y-1 text-xs md:grid-cols-5">
        <Chip label={t('aiCenter.providers.quality', 'Quality')} value={model.attributes.quality_score?.toString() ?? '-'} />
        <Chip label={t('aiCenter.providers.tier', 'Tier')} value={model.attributes.tier ?? '-'} />
        <Chip label={t('aiCenter.providers.latency', 'Latency')} value={`${model.attributes.latency_class}${model.health.p95_latency_ms ? ` p95 ${model.health.p95_latency_ms}ms` : ''}`} />
        <Chip label={t('aiCenter.providers.cost', 'Cost')} value={formatModelPricing(model, t)} />
        <Chip label={t('aiCenter.providers.quota', 'Quota')} value={model.health.quota_state} />
      </div>
    </div>
  )
}

function UpdateKeyDialog({
  open,
  apiKey,
  error,
  loading,
  t,
  onChange,
  onConfirm,
  onCancel,
}: {
  open: boolean
  apiKey: string
  error: string | null
  loading: boolean
  t: TFn
  onChange: (value: string) => void
  onConfirm: () => void
  onCancel: () => void
}) {
  if (!open) return null
  return (
    <div className="fixed inset-0 z-50 flex items-end justify-center md:items-center">
      <div className="absolute inset-0" style={{ background: 'rgba(0,0,0,0.32)' }} onClick={onCancel} />
      <div
        className="relative flex max-h-[calc(100dvh-1rem)] w-full flex-col overflow-hidden rounded-t-2xl md:mx-4 md:max-w-md md:rounded-2xl"
        style={{ background: 'var(--cp-surface-opaque)', border: '1px solid var(--aic-line)', boxShadow: '0 16px 48px rgba(0,0,0,0.18)' }}
      >
        <div className="overflow-y-auto p-6 pb-4">
        <h3 className="text-base font-medium mb-2" style={{ color: 'var(--cp-text)' }}>
          {t('aiCenter.providers.updateKey', 'Update key')}
        </h3>
        <p className="text-sm mb-4" style={{ color: 'var(--cp-muted)' }}>
          {t('aiCenter.providers.updateKeyHint', 'The key is written through the current provider configuration path, then AICC is reloaded.')}
        </p>
        <label className="flex flex-col gap-1 text-sm">
          <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.providers.apiKey', 'API Key')}</span>
          <input
            type="password"
            value={apiKey}
            onChange={(event) => onChange(event.target.value)}
            autoFocus
            className="aic-field"
          />
        </label>
        {error && <div className="mt-3 text-xs" style={{ color: 'var(--aic-ink-error)' }}>{error}</div>}
        </div>
        <div
          className="sticky bottom-0 flex flex-col-reverse gap-2 p-4 sm:flex-row sm:justify-end sm:gap-3"
          style={{
            background: 'var(--cp-surface-opaque)',
            borderTop: '1px solid var(--aic-line)',
            paddingBottom: 'calc(1rem + env(safe-area-inset-bottom))',
          }}
        >
          <button type="button" onClick={onCancel} disabled={loading} className="aic-btn aic-btn-ghost min-h-10">
            {t('common.cancel', 'Cancel')}
          </button>
          <button
            type="button"
            onClick={onConfirm}
            disabled={loading}
            className="aic-btn aic-btn-primary min-h-10"
          >
            {loading && <LoadingOrb size={14} decorative monochrome />}
            {loading ? t('common.saving', 'Saving...') : t('common.save', 'Save')}
          </button>
        </div>
      </div>
    </div>
  )
}

function InlineNotice({ tone, children }: { tone: 'info' | 'success' | 'warning' | 'error'; children: ReactNode }) {
  return (
    <div className="aic-notice !items-start !text-[13px]" data-tone={tone === 'warning' || tone === 'error' ? tone : undefined}>
      {tone !== 'info' && <span className="flex h-5 shrink-0 items-center"><span className="aic-dot" data-tone={tone === 'success' ? 'ok' : tone} /></span>}
      <div className="flex min-w-0 flex-1 flex-wrap items-start gap-2">{children}</div>
    </div>
  )
}

function Chip({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex min-w-0 items-baseline gap-1.5">
      <span className="shrink-0" style={{ color: 'var(--cp-muted)' }}>{label}</span>
      <LongField value={value} copyable={false} className="aic-num" />
    </div>
  )
}

function Row({
  label,
  value,
  copyValue,
  expandable,
}: {
  label: string
  value: ReactNode
  copyValue?: string
  expandable?: boolean
}) {
  return (
    <div className="grid min-h-11 grid-cols-[minmax(6rem,0.4fr)_minmax(0,1fr)] items-center gap-4 border-t py-2 text-[13px] leading-5 first:border-t-0" style={{ borderColor: 'var(--aic-line)' }}>
      <dt className="truncate" title={label} style={{ color: 'var(--cp-muted)' }}>{label}</dt>
      <dd className="flex min-w-0 justify-end text-right" style={{ color: 'var(--cp-text)' }}>
        {typeof value === 'string' ? (
          <LongField value={copyValue ?? value} title={value} expandable={expandable} />
        ) : value}
      </dd>
    </div>
  )
}

function MenuAction({ icon, label, onClick, danger, disabled }: { icon: ReactNode; label: string; onClick: () => void; danger?: boolean; disabled?: boolean }) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className="flex min-h-11 w-full items-center gap-2.5 rounded-md px-3 py-2 text-left text-sm transition-colors hover:bg-[color:var(--aic-hover)] disabled:opacity-50 md:min-h-8 md:text-[13px]"
      style={{
        color: danger ? 'var(--aic-ink-error)' : 'var(--cp-text)',
      }}
    >
      {icon}
      {label}
    </button>
  )
}

function groupInventoryModels(models: ModelMetadata[], query: string, filters: InventoryFilters): ModelGroup[] {
  const normalizedQuery = query.trim().toLowerCase()
  const filtered = models
    .filter((model) => modelMatchesQuery(model, normalizedQuery))
    .filter((model) => modelMatchesFilters(model, filters))
    .sort(compareModelPriority)

  const groups = new Map<string, ModelMetadata[]>()
  for (const model of filtered) {
    const key = baseModelKey(model)
    groups.set(key, [...(groups.get(key) ?? []), model])
  }

  return Array.from(groups.entries())
    .map(([key, items]) => {
      const sorted = [...items].sort(compareModelPriority)
      const [primary, ...variants] = sorted
      if (!primary) return null
      return {
        key,
        label: key,
        primary,
        variants,
      }
    })
    .filter((group): group is ModelGroup => group != null)
    .sort((left, right) => compareModelPriority(left.primary, right.primary))
}

function modelMatchesQuery(model: ModelMetadata, query: string): boolean {
  if (!query) return true
  const haystack = [
    model.provider_model_id,
    model.exact_model,
    model.model_driver,
    ...model.api_types,
    ...model.logical_mounts,
    model.attributes.tier ?? '',
    model.attributes.cost_class,
    model.attributes.latency_class,
    model.health.status,
    model.health.quota_state,
  ].join(' ').toLowerCase()
  return query.split(/\s+/).some((item) => item && haystack.includes(item))
}

function modelMatchesFilters(model: ModelMetadata, filters: InventoryFilters): boolean {
  return multiFilterMatches(filters.apiType, model.api_types)
    && multiFilterMatches(filters.logicalMount, model.logical_mounts)
    && multiFilterMatches(filters.health, [model.health.status])
    && multiFilterMatches(filters.costClass, [model.attributes.cost_class])
    && multiFilterMatches(filters.latencyClass, [model.attributes.latency_class])
    && multiFilterMatches(filters.tier, [model.attributes.tier ?? '-'])
}

function multiFilterMatches(filter: MultiFilter, values: string[]): boolean {
  if (filter.selected.length > 0 && !values.some((value) => filter.selected.includes(value))) return false
  const query = filter.query.trim().toLowerCase()
  if (query && !values.some((value) => value.toLowerCase().includes(query))) return false
  return true
}

function buildInventoryFilterOptions(models: ModelMetadata[]): Record<FilterKey, string[]> {
  return {
    apiType: uniqueSorted(models.flatMap((model) => model.api_types)),
    logicalMount: uniqueSorted(models.flatMap((model) => model.logical_mounts)),
    health: uniqueSorted(models.map((model) => model.health.status)),
    costClass: uniqueSorted(models.map((model) => model.attributes.cost_class)),
    latencyClass: uniqueSorted(models.map((model) => model.attributes.latency_class)),
    tier: uniqueSorted(models.map((model) => model.attributes.tier ?? '-')),
  }
}

function uniqueSorted(values: string[]): string[] {
  return Array.from(new Set(values.filter(Boolean))).sort((left, right) => left.localeCompare(right))
}

function compareModelPriority(left: ModelMetadata, right: ModelMetadata): number {
  return mainModelScore(right) - mainModelScore(left)
    || (right.attributes.quality_score ?? 0) - (left.attributes.quality_score ?? 0)
    || tierScore(right.attributes.tier) - tierScore(left.attributes.tier)
    || versionScore(right.provider_model_id) - versionScore(left.provider_model_id)
    || left.provider_model_id.localeCompare(right.provider_model_id)
}

function mainModelScore(model: ModelMetadata): number {
  let score = 0
  if (model.logical_mounts.some((mount) => mount === 'llm' || mount.endsWith('.standard') || mount.endsWith('.balanced'))) score += 4
  if (model.attributes.tier === 'flagship') score += 3
  if (variantKind(model) === 'base') score += 2
  if (model.health.status === 'available') score += 1
  return score
}

function tierScore(tier?: ModelMetadata['attributes']['tier']): number {
  if (tier === 'flagship') return 3
  if (tier === 'mid') return 2
  if (tier === 'nano') return 1
  return 0
}

function versionScore(value: string): number {
  const matches = value.match(/\d+(?:\.\d+)?/g) ?? []
  return matches.reduce((score, item, index) => score + Number(item) / (index + 1), 0)
}

function baseModelKey(model: ModelMetadata): string {
  return (model.provider_actual_model_id ?? model.provider_model_id)
    .replace(/@(.*)$/, '')
    .replace(/[-_.](reasoning|thinking|think|mini|nano|small|flash|lite|preview|latest|turbo|fast)$/i, '')
}

function variantKind(model: ModelMetadata): 'base' | 'variant' {
  if (model.provider_actual_model_id && model.provider_actual_model_id !== model.provider_model_id) return 'variant'
  return baseModelKey(model).toLowerCase() === model.provider_model_id.replace(/@(.*)$/, '').toLowerCase() ? 'base' : 'variant'
}

function formatWeight(weight: number): string {
  return weight.toFixed(2).replace(/\.?0+$/, '')
}

function formatModelPricing(model: ModelMetadata, t: TFn): string {
  if (model.pricing.estimated_cost_usd != null) {
    return t('aiCenter.providers.estimatedPrice', '{{cost}} est.', { cost: `$${model.pricing.estimated_cost_usd.toFixed(4)}` })
  }
  if (model.pricing.input_token_usd != null || model.pricing.output_token_usd != null) {
    const input = model.pricing.input_token_usd != null ? `$${model.pricing.input_token_usd}` : '-'
    const output = model.pricing.output_token_usd != null ? `$${model.pricing.output_token_usd}` : '-'
    return `${input} / ${output}`
  }
  return model.attributes.cost_class
}

function formatTimestamp(value?: string): string {
  if (!value) return '-'
  return value.slice(0, 16).replace('T', ' ')
}

function errorMessage(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback
}
