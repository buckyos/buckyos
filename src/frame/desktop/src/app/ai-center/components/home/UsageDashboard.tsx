import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from 'react'
import { Activity, Check, ChevronDown, ChevronUp, Copy, CreditCard, DollarSign, Filter, HelpCircle, Route, ShieldCheck, Wallet } from 'lucide-react'
import { useMediaQuery } from '@mui/material'
import { useI18n } from '../../../../i18n/provider'
import { useAICCStore, useAIStatus, useProviders } from '../../hooks/use-aicc-store'
import { useViewerIsAdmin } from '../../../settings/hooks/use-viewer-is-admin'
import { openAppRequest } from '../../../openApp'
import { appPath, systemAppAddress } from '../../../standalone/address'
import { fetchUserList } from '../../../../api/user_mgr'
import { useDebouncedEffect } from '../../hooks/use-debounced-value'
import { SummaryCard } from '../shared/SummaryCard'
import { PagedListFooter } from '../shared/paged-list'
import { LongField } from '../shared/LongField'
import { RouteTraceAuditPanel } from '../usage/RouteTraceAuditPanel'
import type { RouteTrace, UsageAmount, UsageEvent, UsageEventsPage, UsageScope, UsageSummary, UsageTimeRange } from '../../../../api/aicc_mgr'
import { useUsageBreakdown, useUsageSection, type UsageBreakdownSection } from './usage-sections'
import { exactCredit, formatCredit, formatTokens as formatQuotaTokens, splitExactModel } from '../../datamodel/policy'
import { useSubjectLabel } from '../policy/policy-labels'
import type { PolicyIntent } from '../../PoliciesPage'

function formatTokens(n: number, locale: string): string {
  if (locale !== 'en') return formatQuotaTokens(n, locale)
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

type TFn = (key: string, fallback?: string, variables?: Record<string, string | number>) => string

const usageStatuses = {
  success: { label: 'aiCenter.home.usageStatusSuccess', color: 'var(--cp-success)' },
  failed: { label: 'aiCenter.home.usageStatusFailed', color: 'var(--cp-danger)' },
  pending: { label: 'tray.task.running', color: 'var(--cp-accent)' },
  cancelled: { label: 'taskCenter.status.cancelled', color: 'var(--cp-warning)' },
  unknown: { label: 'aiCenter.playground.status.error', color: 'var(--cp-muted)' },
} satisfies Record<UsageEvent['status'], { label: string; color: string }>

function UsageStatusDot({ status }: { status: UsageEvent['status'] }) {
  const { t } = useI18n()
  const { color, label } = usageStatuses[status]
  const text = t(label)
  return <span role="img" aria-label={text} title={text} className="inline-block h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: color }} />
}

function candidateWeightSummary(candidate: RouteTrace['ranked_candidates'][number], t: TFn, locale: string): string {
  const inputs = candidate.preference_score_inputs
  const exact = inputs?.exact_model_weight ?? candidate.exact_model_weight ?? 1
  const provider = inputs?.provider_weight ?? candidate.provider_weight ?? 1
  const combined = inputs?.combined_weight ?? exact * provider
  return t('aiCenter.home.weightSummary', 'exact {{exact}} · provider {{provider}} · combined {{combined}}', {
    exact: formatWeight(exact, locale),
    provider: formatWeight(provider, locale),
    combined: formatWeight(combined, locale),
  })
}

function formatWeight(weight: number, locale: string): string {
  return weight.toLocaleString(locale, { maximumFractionDigits: 2, useGrouping: false })
}

function usageCredit(event: UsageEvent, locale: string, t: TFn): string {
  if (event.credit_status === 'free') return t('aiCenter.home.creditFree', 'Free')
  if (event.credit_status === 'unpriced') return t('aiCenter.home.creditUnpriced', 'Not priced')
  if (event.credit_status === 'unknown_usage') return t('aiCenter.home.creditUnknown', 'Pending')
  if (event.credit == null) return '—'
  return new Intl.NumberFormat(locale, { minimumFractionDigits: 1, maximumFractionDigits: 6 }).format(event.credit as `${number}`)
}

function usageCharge(event: UsageEvent, locale: string, t: TFn): string {
  const credit = usageCredit(event, locale, t)
  const snapshot = event.finance_snapshot
  const currency = snapshot?.currency?.trim().toUpperCase()
  if (!currency || snapshot?.amount == null) return credit
  const amount = snapshot.amount.toLocaleString(locale, { maximumSignificantDigits: 12 })
  // The Provider cost stays in the Provider's currency; it is never converted.
  if (currency !== 'USD') {
    return t('aiCenter.usage.creditWithCost', '{{credit}} ({{amount}} {{currency}})', { credit, amount, currency })
  }
  return t('aiCenter.usage.creditWithUsd', '{{credit}} ({{usd}} usd)', { credit, usd: amount })
}

function tokenDirections(t: TFn): string {
  return `${t('aiCenter.prices.input')} | ${t('aiCenter.prices.output')}`
}

function usageTokenPair(event: UsageEvent, locale: string): string {
  return `${event.tokens_in?.toLocaleString(locale) ?? '—'} | ${event.tokens_out?.toLocaleString(locale) ?? '—'}`
}

function creditTotalText(total: string, complete: boolean, locale: string, t: TFn): string {
  const amount = formatCredit(total, locale)
  return complete ? amount : `${amount} · ${t('aiCenter.home.creditPartial', 'some calls not priced')}`
}

function usageTokens(event: UsageEvent): number {
  return event.token_equivalent ?? (event.tokens_in ?? 0) + (event.tokens_out ?? 0)
}

async function writeClipboard(value: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(value)
    return
  } catch {
    const textarea = document.createElement('textarea')
    textarea.value = value
    textarea.setAttribute('readonly', '')
    textarea.style.position = 'fixed'
    textarea.style.left = '-9999px'
    document.body.appendChild(textarea)
    textarea.select()
    try {
      document.execCommand('copy')
    } finally {
      document.body.removeChild(textarea)
    }
  }
}

function providerInstanceFromExactModel(model: string): string | undefined {
  const at = model.lastIndexOf('@')
  if (at < 0 || at === model.length - 1) return undefined
  return model.slice(at + 1)
}

function readableUsageProviderIdentifier(event: UsageEvent): string {
  const providerInstanceName = event.provider_instance_name.trim()
  if (providerInstanceName && providerInstanceName !== 'unknown-provider') return providerInstanceName
  const exactModelProvider = providerInstanceFromExactModel(event.exact_model)
  if (exactModelProvider) return exactModelProvider
  return event.exact_model || event.requested_model || providerInstanceName || 'unknown-provider'
}

function usageProviderDisplayName(event: UsageEvent, providerNames: Map<string, string>): string {
  const identifier = readableUsageProviderIdentifier(event)
  return providerNames.get(identifier) ?? identifier
}

function formatMoney(amount: number, currency: string, locale: string): string {
  const abs = Math.abs(amount)
  const digits = abs > 0 && abs < 0.01 ? 4 : 2
  try {
    return new Intl.NumberFormat(locale, { style: 'currency', currency, currencyDisplay: 'code', maximumFractionDigits: digits }).format(amount)
  } catch {
    return `${amount.toLocaleString(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits })} ${currency}`
  }
}

function formatFinanceTotals(totals: UsageSummary['finance_totals'], locale: string, expanded = false): string {
  if (totals.length === 0) return '-'
  const visible = expanded ? totals : totals.slice(0, 1)
  return visible.map((money) => formatMoney(money.amount, money.currency, locale)).join('\n')
}

function formatLocalTime(value: string, locale: string): string {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  return date.toLocaleString(locale, {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  })
}

function dateInputStart(value: string): number | null {
  if (!value) return null
  const date = new Date(`${value}T00:00:00`)
  return Number.isNaN(date.getTime()) ? null : date.getTime()
}

function dateInputEnd(value: string): number | null {
  if (!value) return null
  const date = new Date(`${value}T23:59:59.999`)
  return Number.isNaN(date.getTime()) ? null : date.getTime()
}

function localDayStart(value = new Date()): Date {
  const result = new Date(value)
  result.setHours(0, 0, 0, 0)
  return result
}

function localTrailingDaysRange(days: number, nowMs: number): UsageTimeRange {
  const start = localDayStart(new Date(nowMs))
  start.setDate(start.getDate() - Math.max(0, days - 1))
  return { startTimeMs: start.getTime(), endTimeMs: nowMs }
}

function timeRangeToQuery(
  value: TimeRangeFilter,
  customStartDate: string,
  customEndDate: string,
  nowMs: number,
): UsageTimeRange {
  if (value === 'custom') {
    const start = dateInputStart(customStartDate) ?? localTrailingDaysRange(30, nowMs).startTimeMs
    const end = dateInputEnd(customEndDate) ?? nowMs
    return { startTimeMs: start, endTimeMs: end }
  }
  const duration = value === '24h'
    ? 24 * 60 * 60 * 1000
    : value === '7d'
      ? 7 * 24 * 60 * 60 * 1000
      : value === '30d'
        ? 30 * 24 * 60 * 60 * 1000
        : null
  if (duration != null) {
    return { startTimeMs: nowMs - duration, endTimeMs: nowMs }
  }
  return { startTimeMs: 0, endTimeMs: nowMs }
}

function uniqueSorted(values: Array<string | undefined>): string[] {
  return Array.from(new Set(values.filter((value): value is string => Boolean(value)))).sort((a, b) => a.localeCompare(b))
}

type TimeRangeFilter = 'all' | '24h' | '7d' | '30d' | 'custom'
type BreakdownFilterTarget = 'provider' | 'model' | 'appAgent'
type HomeBreakdownKey = 'provider' | 'model' | 'appAgent' | 'apiType'
type MultiFilter = {
  query: string
  selected: string[]
}
type FilterText = {
  provider: string
  model: string
  app: string
}
type KpiCard = {
  icon: ReactNode
  title: string
  value: string
  subtitle?: string
  onClick?: () => void
  tone?: 'default' | 'ok' | 'warning' | 'accent'
}
const PAGE_SIZE = 10
const HOME_USAGE_LIMIT = 5
/** Rows per page of a home breakdown; more load on demand. */
const BREAKDOWN_PAGE_SIZE = 20
/** Filter options of the Usage page: the most used values; any other is typed into the filter. */
const FILTER_OPTION_LIMIT = 100
/** Users and user groups are few: one page holds them all. */
const ALL_GROUPS = 1000
const EMPTY_MULTI_FILTER: MultiFilter = { query: '', selected: [] }
const EMPTY_FILTER_TEXT: FilterText = { provider: '', model: '', app: '' }
// Free-text filters are debounced before they reach the usage query so typing does not issue an RPC per keystroke.
const FILTER_TEXT_DEBOUNCE_MS = 250

function sameFilterText(left: FilterText, right: FilterText): boolean {
  return left.provider === right.provider && left.model === right.model && left.app === right.app
}

interface UsageDashboardProps {
  mode?: 'home' | 'usage'
  /** Breakdown rows open the policy of the row's user (or App), focused on the row's Provider or model. */
  onSetPolicy?: (intent: PolicyIntent) => void
  /** Start with the usage detail filtered to calls served by an unavailable policy. */
  initialFallbackOnly?: boolean
  onIntentConsumed?: () => void
}

export function UsageDashboard({ mode = 'home', onSetPolicy, initialFallbackOnly = false, onIntentConsumed }: UsageDashboardProps) {
  const { t } = useI18n()
  const [fallbackStart] = useState(initialFallbackOnly)
  useEffect(() => {
    if (fallbackStart) onIntentConsumed?.()
  }, [fallbackStart, onIntentConsumed])
  const isAdmin = useViewerIsAdmin()
  const [selection, setSelection] = useState('system')
  const scopeKey = isAdmin ? selection : 'mine'
  const scope = useMemo<UsageScope>(() => scopeKey === 'mine' ? {} : {
    zoneWide: true,
    userId: scopeKey.startsWith('user:') ? scopeKey.slice(5) : undefined,
  }, [scopeKey])
  const [users, setUsers] = useState<string[]>([])

  useEffect(() => {
    if (!isAdmin) return
    let live = true
    void fetchUserList().then(({ data }) => {
      if (live && data) setUsers((current) => uniqueSorted([...current, ...data.users.map((user) => user.user_id)]))
    }).catch(() => undefined)
    return () => { live = false }
  }, [isAdmin])
  const addUsers = useCallback((seen: string[]) => setUsers((current) => uniqueSorted([...current, ...seen])), [])

  return (
    <div className="flex min-w-0 flex-col gap-4">
      <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl p-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
        <div className="min-w-0">
          <div className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.home.usageScope', 'Usage scope')}</div>
          <p className="mt-1 text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.usageOwnership', 'Usage includes the user’s apps and agents. System calls are attributed to their system account.')}</p>
        </div>
        {isAdmin ? (
          <select
            data-testid="usage-scope"
            aria-label={t('aiCenter.home.usageScope', 'Usage scope')}
            value={scopeKey}
            onChange={(event) => setSelection(event.target.value)}
            className="min-h-10 max-w-full rounded-lg px-3 text-sm"
            style={{ color: 'var(--cp-text)', background: 'var(--cp-bg)', border: '1px solid var(--cp-border)' }}
          >
            <option value="system">{t('aiCenter.home.systemUsage', 'Entire system')}</option>
            <option value="mine">{t('aiCenter.home.myUsage', 'My usage')}</option>
            {users.map((user) => <option key={user} value={`user:${user}`}>{user}</option>)}
          </select>
        ) : <span className="text-sm" style={{ color: 'var(--cp-text)' }}>{isAdmin === null ? t('common.loading', 'Loading...') : t('aiCenter.home.myUsage', 'My usage')}</span>}
      </section>
      {isAdmin === null ? (
        <div role="status" className="p-4 text-sm" style={{ color: 'var(--cp-muted)' }}>{t('common.loading', 'Loading...')}</div>
      ) : (
        // Keyed by scope: every part of the previous scope is dropped, together with its pending responses.
        <div data-testid="usage-scope-content" data-scope={scopeKey}>
          <ScopedUsageDashboard
            key={scopeKey}
            mode={mode}
            scope={scope}
            onSelectUser={isAdmin && scopeKey === 'system' ? (user) => setSelection(`user:${user}`) : undefined}
            onUsersSeen={isAdmin ? addUsers : undefined}
            onSetPolicy={scopeKey === 'system' ? undefined : onSetPolicy}
            policyUser={scopeKey.startsWith('user:') ? scopeKey.slice(5) : undefined}
            initialFallbackOnly={fallbackStart}
          />
        </div>
      )}
    </div>
  )
}

function ScopedUsageDashboard({ mode = 'home', onSetPolicy, policyUser, scope, onSelectUser, onUsersSeen, initialFallbackOnly = false }: UsageDashboardProps & {
  scope: UsageScope
  onSelectUser?: (user: string) => void
  /** Users that have usage in this scope, for the scope picker. */
  onUsersSeen?: (users: string[]) => void
  /** The user a "set policy" row action is for; the viewer when absent. */
  policyUser?: string
}) {
  const { t, locale } = useI18n()
  const store = useAICCStore()
  const version = useSyncExternalStore(store.subscribe, store.getSnapshotVersion)
  const status = useAIStatus()
  const providers = useProviders()
  // Read the width on the first render: it decides which breakdowns are queried.
  const isMobile = useMediaQuery('(max-width: 767px)', { noSsr: true })
  const [timeRange, setTimeRange] = useState<TimeRangeFilter>('all')
  const [providerFilter, setProviderFilter] = useState<MultiFilter>(EMPTY_MULTI_FILTER)
  const [modelFilter, setModelFilter] = useState<MultiFilter>(EMPTY_MULTI_FILTER)
  const [appAgentFilter, setAppAgentFilter] = useState<MultiFilter>(EMPTY_MULTI_FILTER)
  const [fallbackOnly, setFallbackOnly] = useState(initialFallbackOnly)
  const [customStartDate, setCustomStartDate] = useState('')
  const [customEndDate, setCustomEndDate] = useState('')
  // Free-text portion of the filters as last committed to the query (see useDebouncedEffect below).
  const [committedFilterText, setCommittedFilterText] = useState<FilterText>(EMPTY_FILTER_TEXT)
  const [detailPage, setDetailPage] = useState(1)
  // Upper bound of the query window; refreshed whenever a new query series starts (filter change, retry)
  // and kept stable while paging through that series.
  const [nowMs, setNowMs] = useState(() => Date.now())
  const [pageCursors, setPageCursors] = useState<Record<number, string | undefined>>({ 1: undefined })
  const [usagePage, setUsagePage] = useState<UsageEventsPage>({ events: [], totalRequests: 0 })
  const [usageLoading, setUsageLoading] = useState(false)
  const [usageError, setUsageError] = useState<string | null>(null)
  const [usageRetryKey, setUsageRetryKey] = useState(0)
  const [linkedTraceTaskId, setLinkedTraceTaskId] = useState<string | null>(null)
  const [linkedTraces, setLinkedTraces] = useState<RouteTrace[]>([])
  const [linkedTraceCursor, setLinkedTraceCursor] = useState<string | undefined>()
  const [linkedTraceLoading, setLinkedTraceLoading] = useState(false)
  const [linkedTraceError, setLinkedTraceError] = useState<string | null>(null)
  const [filtersSheetOpen, setFiltersSheetOpen] = useState(initialFallbackOnly)
  // Filter options load the first time the filters open and stay for this scope.
  const [filterOptionsWanted, setFilterOptionsWanted] = useState(initialFallbackOnly)
  const [usageTab, setUsageTab] = useState<'usage' | 'trace'>('usage')
  const [homeBreakdownKey, setHomeBreakdownKey] = useState<HomeBreakdownKey>('provider')
  const [costExpanded, setCostExpanded] = useState(false)
  const [seenBreakdowns, setSeenBreakdowns] = useState<ReadonlySet<HomeBreakdownKey>>(() => new Set(['provider']))
  const detailRef = useRef<HTMLElement | null>(null)
  const linkedTraceRef = useRef<HTMLElement | null>(null)
  const isUsagePage = mode === 'usage'
  const pageLimit = isUsagePage ? PAGE_SIZE : HOME_USAGE_LIMIT

  const totalsSection = useUsageSection(useMemo(
    () => isUsagePage ? null : () => store.queryUsageTotals(scope),
    // A snapshot refresh reloads every part.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [isUsagePage, scope, store, version],
  ))
  const totals = totalsSection.data
  // On a phone only the breakdown on screen is queried; the Usage page only needs them as filter options.
  const breakdownEnabled = (key: HomeBreakdownKey) => isUsagePage
    ? filterOptionsWanted && key !== 'apiType'
    : !isMobile || seenBreakdowns.has(key)
  const breakdownPageSize = isUsagePage ? FILTER_OPTION_LIMIT : BREAKDOWN_PAGE_SIZE
  const providerBreakdown = useUsageBreakdown(store, scope, 'provider', breakdownPageSize, breakdownEnabled('provider'), version)
  const modelBreakdown = useUsageBreakdown(store, scope, 'model', breakdownPageSize, breakdownEnabled('model'), version)
  const appBreakdown = useUsageBreakdown(store, scope, 'app', breakdownPageSize, breakdownEnabled('appAgent'), version)
  const apiTypeBreakdown = useUsageBreakdown(store, scope, 'apiType', breakdownPageSize, breakdownEnabled('apiType'), version)
  const usersSection = useUsageBreakdown(store, scope, 'user', ALL_GROUPS, !isUsagePage && onSelectUser != null, version)
  const groupsSection = useUsageBreakdown(store, scope, 'group', ALL_GROUPS, onSelectUser != null, version)
  useEffect(() => {
    if (usersSection.loaded) onUsersSeen?.(usersSection.rows.map((row) => row.key))
  }, [onUsersSeen, usersSection.loaded, usersSection.rows])

  const hasMultipleCurrencies = (totals?.finance_totals.length ?? 0) > 1
  const trendDates = useMemo(() => ({
    axis: new Intl.DateTimeFormat(locale, { day: 'numeric' }),
    tooltip: new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric' }),
  }), [locale])
  const costValue = totals
    ? formatFinanceTotals(totals.finance_totals, locale, costExpanded)
    : totalsSection.failed ? '—' : t('common.loading', 'Loading...')
  const currencyInteraction = hasMultipleCurrencies
    ? costExpanded
      ? t('aiCenter.home.collapseCurrenciesHint', 'Click to collapse currencies')
      : t('aiCenter.home.expandCurrenciesHint', '{{count}} currencies · click to expand', { count: totals?.finance_totals.length ?? 0 })
    : t('aiCenter.home.costEstimated', 'Estimated from usage events')
  const costSubtitle = !totals
    ? totalsSection.failed ? `${t('aiCenter.home.overviewLoadFailed', 'Could not load usage statistics.')} ${t('common.retry', 'Retry')}` : undefined
    : totals.finance_complete
      ? currencyInteraction
      : `${currencyInteraction} · ${t('aiCenter.home.partialFinance', 'Partial financial total')}`

  const snProvider = providers.find((p) => p.config.provider_profile_id === 'sn')
  const snCredit = snProvider?.account.balance_value
  const balanceProviders = providers.filter((p) => p.account.balance_supported && p.account.balance_value != null)
  const usageOnlyProviders = providers.filter((p) => p.account.usage_supported && !p.account.balance_supported)
  const trend = totals?.trend ?? []
  const maxTrendTokens = Math.max(...trend.map((p) => p.tokens), 1)
  const providerNames = useMemo(() => {
    const names = new Map<string, string>()
    for (const provider of providers) {
      const instanceName = provider.config.provider_instance_name.trim()
      const displayName = provider.config.name.trim()
      if (instanceName) {
        names.set(instanceName, displayName || instanceName)
      }
    }
    return names
  }, [providers])
  const providerOptions = useMemo(() => uniqueSorted(providerBreakdown.rows.map((row) => row.key)), [providerBreakdown.rows])
  const modelOptions = useMemo(() => uniqueSorted(modelBreakdown.rows.map((row) => row.key)), [modelBreakdown.rows])
  const appAgentOptions = useMemo(() => uniqueSorted(appBreakdown.rows.map((row) => row.key)), [appBreakdown.rows])
  const usageQueryRange = useMemo(
    () => timeRangeToQuery(timeRange, customStartDate, customEndDate, nowMs),
    [customEndDate, customStartDate, nowMs, timeRange],
  )
  const usageQueryFilters = useMemo(() => ({
    providerInstanceNames: providerFilter.selected,
    providerInstanceQuery: committedFilterText.provider,
    providerModels: modelFilter.selected,
    providerModelQuery: committedFilterText.model,
    appIds: appAgentFilter.selected,
    appQuery: committedFilterText.app,
    fallbackOnly,
  }), [appAgentFilter.selected, committedFilterText, fallbackOnly, modelFilter.selected, providerFilter.selected])
  const currentCursor = pageCursors[detailPage]
  const effectiveDetailPage = detailPage
  const pageStart = (effectiveDetailPage - 1) * pageLimit
  const pagedEvents = usagePage.events
  const recentUsageEvents = useMemo(
    () => [...pagedEvents]
      .sort((left, right) => new Date(right.timestamp).getTime() - new Date(left.timestamp).getTime())
      .slice(0, HOME_USAGE_LIMIT),
    [pagedEvents],
  )
  const detailPageCount = Math.max(1, Math.ceil(usagePage.totalRequests / pageLimit))
  const canGoNext = effectiveDetailPage < detailPageCount && pageCursors[effectiveDetailPage + 1] != null
  const hasUsageMore = Boolean(pageCursors[effectiveDetailPage + 1])
  const timeRangeOptions: Array<[TimeRangeFilter, string]> = useMemo(() => [
    ['all', t('aiCenter.home.allTime', 'All time')],
    ['24h', t('aiCenter.home.last24Hours', 'Last 24 hours')],
    ['7d', t('aiCenter.home.last7Days', 'Last 7 days')],
    ['30d', t('aiCenter.home.last30Days', 'Last 30 days')],
    ['custom', t('aiCenter.home.customRange', 'Custom range')],
  ], [t])
  const activeUsageFilterCount = usageFilterCount(timeRange, providerFilter, modelFilter, appAgentFilter) + (fallbackOnly ? 1 : 0)
  const filteredTotalSection = useUsageSection(useMemo(
    () => isUsagePage && usageTab === 'usage'
      ? () => store.queryUsageFilteredTotal({ scope, timeRange: usageQueryRange, filters: usageQueryFilters })
      : null,
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [isUsagePage, scope, store, usageQueryFilters, usageQueryRange, usageTab, usageRetryKey, version],
  ))

  useEffect(() => {
    let cancelled = false
    async function loadUsagePage() {
      setUsageLoading(true)
      setUsageError(null)
      try {
        const page = await store.queryUsageEvents({
          scope,
          timeRange: usageQueryRange,
          filters: usageQueryFilters,
          cursor: currentCursor,
          limit: pageLimit,
        })
        if (cancelled) return
        setUsagePage((current) => {
          if (isUsagePage && isMobile && detailPage > 1) {
            return {
              ...page,
              events: mergeUsageEvents(current.events, page.events),
              totalRequests: page.totalRequests,
            }
          }
          return page
        })
        setPageCursors((current) => {
          if (current[detailPage + 1] === page.nextCursor) return current
          return {
            ...current,
            [detailPage + 1]: page.nextCursor,
          }
        })
      } catch (error) {
        if (cancelled) return
        console.error('aicc.usage.query events failed', error)
        setUsageError(t('aiCenter.home.usageLoadFailed', 'Could not load usage events.'))
      } finally {
        if (!cancelled) {
          setUsageLoading(false)
        }
      }
    }
    void loadUsagePage()
    return () => {
      cancelled = true
    }
  }, [currentCursor, detailPage, isMobile, isUsagePage, pageLimit, scope, store, t, usageQueryFilters, usageQueryRange, usageRetryKey])

  const resetUsagePaging = () => {
    setDetailPage(1)
    setPageCursors({ 1: undefined })
    setUsageError(null)
    setNowMs(Date.now())
  }

  const retryUsagePage = () => {
    setUsageError(null)
    setNowMs(Date.now())
    setUsageRetryKey((value) => value + 1)
  }

  useDebouncedEffect(
    `${providerFilter.query}\u0000${modelFilter.query}\u0000${appAgentFilter.query}`,
    FILTER_TEXT_DEBOUNCE_MS,
    () => {
      const next: FilterText = { provider: providerFilter.query, model: modelFilter.query, app: appAgentFilter.query }
      if (sameFilterText(next, committedFilterText)) return
      setCommittedFilterText(next)
      resetUsagePaging()
    },
  )

  const updateTimeRange = (value: TimeRangeFilter) => {
    setTimeRange(value)
    resetUsagePaging()
  }

  // Selection changes hit the query immediately; free-text changes are committed by the debounce above.
  const updateProviderFilter = (value: MultiFilter) => {
    setProviderFilter(value)
    if (value.selected !== providerFilter.selected) resetUsagePaging()
  }

  const updateModelFilter = (value: MultiFilter) => {
    setModelFilter(value)
    if (value.selected !== modelFilter.selected) resetUsagePaging()
  }

  const updateAppAgentFilter = (value: MultiFilter) => {
    setAppAgentFilter(value)
    if (value.selected !== appAgentFilter.selected) resetUsagePaging()
  }

  const balanceSubtitle = balanceProviders
    .map((p) => {
      const amount = p.account.balance_unit === 'usd'
        ? `$${p.account.balance_value}`
        : p.account.balance_unit === 'credit'
          ? t('aiCenter.home.creditAmount', '{{amount}} Credit', { amount: String(p.account.balance_value) })
          : String(p.account.balance_value)
      return `${p.config.provider_instance_name}: ${amount}`
    })
    .join(' · ')

  const usageOnlyNote = t(
    'aiCenter.home.usageOnlyProviderNote',
    '{{count}} usage-only provider(s) report usage/cost without balance.',
    { count: usageOnlyProviders.length },
  )
  const balanceOverviewValue = t(
    'aiCenter.home.balanceOverviewValue',
    '{{balanceCount}} balance\n{{usageOnlyCount}} usage-only',
    { balanceCount: balanceProviders.length, usageOnlyCount: usageOnlyProviders.length },
  )
  const balanceOverviewSubtitle = balanceProviders.length > 0
    ? `${balanceSubtitle}. ${usageOnlyNote}`
    : t('aiCenter.home.usageOnlyExplain', 'No provider exposes balance yet. Usage-only providers can still report usage and cost.')

  const applyBreakdownFilter = (target: BreakdownFilterTarget, value: string) => {
    setTimeRange('all')
    setProviderFilter(target === 'provider' ? { query: '', selected: [value] } : EMPTY_MULTI_FILTER)
    setModelFilter(target === 'model' ? { query: '', selected: [value] } : EMPTY_MULTI_FILTER)
    setAppAgentFilter(target === 'appAgent' ? { query: '', selected: [value] } : EMPTY_MULTI_FILTER)
    setCommittedFilterText(EMPTY_FILTER_TEXT)
    resetUsagePaging()
    window.requestAnimationFrame(() => {
      detailRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' })
    })
  }
  const homeBreakdowns: Array<{ key: HomeBreakdownKey; title: string; section: UsageBreakdownSection; activeLabel?: string }> = [
    {
      key: 'provider',
      title: t('aiCenter.home.byProvider', 'By Provider Instance'),
      section: providerBreakdown,
      activeLabel: providerFilter.selected.length === 1 && !providerFilter.query ? providerFilter.selected[0] : undefined,
    },
    {
      key: 'model',
      title: t('aiCenter.home.byModel', 'By Exact Model'),
      section: modelBreakdown,
      activeLabel: modelFilter.selected.length === 1 && !modelFilter.query ? modelFilter.selected[0] : undefined,
    },
    {
      key: 'appAgent',
      title: t('aiCenter.home.byApp', 'By App / Agent'),
      section: appBreakdown,
      activeLabel: appAgentFilter.selected.length === 1 && !appAgentFilter.query ? appAgentFilter.selected[0] : undefined,
    },
    {
      key: 'apiType',
      title: t('aiCenter.home.byApiType', 'By API Type'),
      section: apiTypeBreakdown,
    },
  ]
  const activeHomeBreakdown = homeBreakdowns.find((item) => item.key === homeBreakdownKey) ?? homeBreakdowns[0]
  const selectMobileBreakdown = (key: HomeBreakdownKey) => {
    setHomeBreakdownKey(key)
    setSeenBreakdowns((current) => current.has(key) ? current : new Set([...current, key]))
  }
  const setPolicyFor = (key: HomeBreakdownKey, label: string) => {
    if (key === 'provider') onSetPolicy?.({ userId: policyUser, provider: label })
    if (key === 'model') onSetPolicy?.({ userId: policyUser, model: label, provider: splitExactModel(label).provider })
    if (key === 'appAgent') onSetPolicy?.({ userId: policyUser, appId: label })
  }
  const selectHomeBreakdown = (key: HomeBreakdownKey, label: string) => {
    if (key === 'provider') applyBreakdownFilter('provider', label)
    if (key === 'model') applyBreakdownFilter('model', label)
    if (key === 'appAgent') applyBreakdownFilter('appAgent', label)
  }

  const loadLinkedTraces = async (taskId: string, cursor?: string) => {
    const normalizedTaskId = taskId.trim()
    if (!normalizedTaskId || linkedTraceLoading) return
    setLinkedTraceLoading(true)
    setLinkedTraceError(null)
    try {
      const page = await store.queryRouteTraces({
        limit: 20,
        cursor,
        taskIds: [normalizedTaskId],
        requestIds: [normalizedTaskId],
      })
      setLinkedTraceTaskId(normalizedTaskId)
      setLinkedTraces((current) => cursor ? mergeRouteTraces(current, page.traces) : page.traces)
      setLinkedTraceCursor(page.nextCursor)
      window.requestAnimationFrame(() => {
        linkedTraceRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' })
      })
    } catch (error) {
      console.error('aicc.trace.query linked task failed', error)
      setLinkedTraceTaskId(normalizedTaskId)
      setLinkedTraces([])
      setLinkedTraceCursor(undefined)
      setLinkedTraceError(t('aiCenter.home.linkedTraceLoadFailed', 'Could not load route traces for this task.'))
    } finally {
      setLinkedTraceLoading(false)
    }
  }

  return (
    <div className="flex flex-col gap-6">
      {!isUsagePage && (
        <StatusAndKpiHeader
          cards={[
            {
              icon: <Activity size={18} />,
              title: t('aiCenter.home.status', 'AI Status'),
              value: status.state === 'disabled' ? t('aiCenter.home.disabled', 'Disabled') : t('aiCenter.home.enabled', 'Enabled'),
              subtitle: t('aiCenter.home.statusSummary', '{{providers}} Provider instances / {{models}} Models / {{degraded}} degraded', { providers: status.provider_count, models: status.model_count, degraded: status.health_counts.degraded }),
              tone: status.health_counts.degraded > 0 || status.health_counts.unavailable > 0 || status.quota_warnings > 0 ? 'warning' : 'ok',
            },
            {
              icon: <CreditCard size={18} />,
              title: t('aiCenter.home.credit', 'SN Credit'),
              value: snCredit != null ? t('aiCenter.home.creditAmount', '{{amount}} Credit', { amount: snCredit }) : t('aiCenter.home.unavailable', 'Not available'),
              subtitle: snProvider
                ? t('aiCenter.home.snBalanceUnavailable', 'SN Router does not expose a balance query.')
                : undefined,
              tone: 'accent',
            },
            {
              icon: <DollarSign size={18} />,
              title: t('aiCenter.home.periodCost', 'Est. cost · 30 days'),
              value: costValue,
              subtitle: costSubtitle,
              onClick: totalsSection.failed && !totals
                ? totalsSection.retry
                : hasMultipleCurrencies ? () => setCostExpanded((value) => !value) : undefined,
              tone: totals?.finance_totals.some((money) => money.amount > 0) ? 'warning' : 'default',
            },
            {
              icon: <Wallet size={18} />,
              title: t('aiCenter.home.balanceOverview', 'Balance Overview'),
              value: balanceOverviewValue,
              subtitle: balanceOverviewSubtitle,
              tone: 'accent',
            },
          ]}
        />
      )}

      {!isUsagePage && <div className="grid grid-cols-1 xl:grid-cols-[minmax(0,2fr)_minmax(280px,1fr)] gap-4">
        <section className="rounded-xl p-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
          <div className="flex items-center justify-between mb-4">
            <h3 className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
              {t('aiCenter.home.trendTitle', 'Usage Trend')}
            </h3>
            <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>
              {t('aiCenter.home.last30Days', 'Last 30 days')}
            </span>
          </div>
          {!totals ? (
            <UsageSectionState section={totalsSection} className="h-40 md:h-52" />
          ) : <div className="flex items-end gap-1 h-40 md:h-52">
            {trend.map((point) => {
              // Older fixtures use MM-DD; the service sends YYYY-MM-DD local calendar dates.
              const date = new Date(`${point.timestamp.length === 5 ? '2000-' : ''}${point.timestamp}T00:00:00`)
              const day = Number.isNaN(date.getTime()) ? point.timestamp : trendDates.axis.format(date)
              const dateLabel = Number.isNaN(date.getTime()) ? point.timestamp : trendDates.tooltip.format(date)
              return (
                <div key={point.timestamp} className="flex-1 flex flex-col items-center gap-1 min-w-0">
                  <div
                    className="w-full rounded-t-sm"
                    title={t('aiCenter.home.trendPointTitle', '{{time}}: {{tokens}} tokens / {{cost}}', { time: dateLabel, tokens: formatTokens(point.tokens, locale), cost: formatFinanceTotals(point.finance_totals, locale, true) })}
                    style={{
                      height: `${Math.max(4, (point.tokens / maxTrendTokens) * (isMobile ? 132 : 180))}px`,
                      background: point.tokens > 0 ? 'var(--cp-accent)' : 'var(--cp-border)',
                      opacity: point.tokens > 0 ? 0.78 : 0.4,
                    }}
                  />
                  <span className="text-[10px] hidden sm:block" style={{ color: 'var(--cp-muted)' }}>
                    {day}
                  </span>
                </div>
              )
            })}
          </div>}
        </section>

        <section className="rounded-xl p-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
          <h3 className="text-sm font-medium mb-3" style={{ color: 'var(--cp-text)' }}>
            {t('aiCenter.home.usageSummary', 'Usage Summary')}
          </h3>
          {totals ? (
            <div data-testid="usage-totals" className="grid grid-cols-2 gap-4 items-stretch">
              <Stat label={t('aiCenter.home.today', 'Today')} value={t('aiCenter.home.tokenCount', '{{count}} tokens', { count: formatTokens(totals.today_tokens, locale) })} />
              <Stat label={t('aiCenter.home.thisMonth', 'This Month')} value={t('aiCenter.home.tokenCount', '{{count}} tokens', { count: formatTokens(totals.this_month_tokens, locale) })} />
              <Stat label={t('aiCenter.home.last30Days', 'Last 30 days')} value={t('aiCenter.home.tokenCount', '{{count}} tokens', { count: formatTokens(totals.total_tokens, locale) })} />
              <Stat label={t('aiCenter.home.periodCost', 'Est. cost · 30 days')} value={formatFinanceTotals(totals.finance_totals, locale)} />
              <Stat label={t('aiCenter.home.periodCredit', 'AI Credit · 30 days')} value={creditTotalText(totals.credit_total, totals.credit_complete, locale, t)} />
            </div>
          ) : <UsageSectionState section={totalsSection} className="min-h-32" />}
        </section>
      </div>}

      {!isUsagePage && onSelectUser && <UserUsageTable section={usersSection} onSelect={onSelectUser} />}

      {onSelectUser && <GroupUsageTable section={groupsSection} />}

      {!isUsagePage && (
        <section className="rounded-xl p-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
          <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
            <h3 className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
              {t('aiCenter.home.secondaryBreakdowns', 'AI Spend Breakdown')}
            </h3>
            {isMobile && (
              <label className="relative min-w-[180px]">
                <select
                  data-testid="usage-breakdown-select"
                  aria-label={t('aiCenter.home.secondaryBreakdowns', 'AI Spend Breakdown')}
                  value={homeBreakdownKey}
                  onChange={(event) => selectMobileBreakdown(event.target.value as HomeBreakdownKey)}
                  className="h-9 w-full appearance-none rounded-lg px-3 pr-8 text-xs outline-none"
                  style={{ background: 'var(--cp-bg)', color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }}
                >
                  {homeBreakdowns.map((item) => (
                    <option key={item.key} value={item.key}>{item.title}</option>
                  ))}
                </select>
                <ChevronDown size={14} className="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2" style={{ color: 'var(--cp-muted)' }} />
              </label>
            )}
          </div>
          <div className={isMobile ? '' : 'grid grid-cols-4 gap-4'}>
            {(isMobile ? [activeHomeBreakdown] : homeBreakdowns).map((item) => (
              <Breakdown
                key={item.key}
                testId={`usage-breakdown-${item.key}`}
                title={item.title}
                section={item.section}
                total={totals?.total_tokens}
                activeLabel={item.activeLabel}
                onSelect={item.key === 'apiType' ? undefined : (label) => selectHomeBreakdown(item.key, label)}
                onSetPolicy={item.key === 'apiType' || !onSetPolicy ? undefined : (label) => setPolicyFor(item.key, label)}
                viewAllLabel={t('aiCenter.home.viewAll', 'View all')}
                showLessLabel={t('aiCenter.home.showLess', 'Show less')}
                filterLabel={t('aiCenter.home.filterToDetail', 'Filter Usage Detail')}
                emptyLabel={t('aiCenter.home.noBreakdownData', 'No usage data yet.')}
              />
            ))}
          </div>
        </section>
      )}

      {!isUsagePage && (
        <section className="rounded-xl p-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
          <div className="mb-3 flex items-center justify-between gap-3">
            <h3 className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
              {t('aiCenter.home.recentUsage', 'Recent Usage')}
            </h3>
            <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>
              {recentUsageEvents.length} / 5
            </span>
          </div>
          <div className="grid grid-cols-1 gap-2">
            {usageLoading && <div role="status" className="py-3 text-xs" style={{ color: 'var(--cp-muted)' }}>{t('common.loading', 'Loading...')}</div>}
            {usageError && <div role="alert" className="py-3 text-xs" style={{ color: 'var(--cp-danger)' }}>{usageError} <button type="button" onClick={retryUsagePage} className="min-h-10 underline">{t('common.retry', 'Retry')}</button></div>}
            {recentUsageEvents.map((event) => (
              <RecentUsageRow
                key={event.id}
                event={event}
                providerNames={providerNames}
              />
            ))}
            {!usageLoading && !usageError && recentUsageEvents.length === 0 && (
              <div className="rounded-lg px-3 py-8 text-center text-xs" style={{ color: 'var(--cp-muted)', background: 'var(--cp-bg)' }}>
                {t('aiCenter.home.noUsageEvents', 'No usage events match the current filters.')}
              </div>
            )}
          </div>
        </section>
      )}

      {isUsagePage && (
        <div className="flex min-h-10 flex-wrap items-center gap-1 rounded-xl p-1" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
          {([
            ['usage', t('aiCenter.usage.usageDetail', 'Usage Detail')],
            ['trace', t('aiCenter.usage.routeTraceAudit', 'Route Trace Audit')],
          ] as Array<['usage' | 'trace', string]>).map(([tab, label]) => (
            <button
              key={tab}
              type="button"
              onClick={() => setUsageTab(tab)}
              className="min-h-8 rounded-lg px-3 text-xs font-medium"
              style={{
                background: usageTab === tab ? 'var(--cp-surface-2)' : 'transparent',
                color: usageTab === tab ? 'var(--cp-text)' : 'var(--cp-muted)',
                border: usageTab === tab ? '1px solid var(--cp-border)' : '1px solid transparent',
              }}
            >
              {label}
            </button>
          ))}
        </div>
      )}

      {isUsagePage && usageTab === 'usage' && (
      <section ref={detailRef} className="rounded-xl overflow-hidden scroll-mt-4" style={{ border: '1px solid var(--cp-border)' }}>
        <div className="px-4 py-3 flex flex-col gap-3" style={{ background: 'var(--cp-surface)' }}>
          <div className="flex items-center justify-between gap-3">
            <h3 className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
              {t('aiCenter.home.detailTable', 'Usage Detail')}
            </h3>
            <button
              type="button"
              onClick={() => {
                setFiltersSheetOpen((value) => !value)
                setFilterOptionsWanted(true)
              }}
              className="inline-flex min-h-9 items-center justify-center gap-1.5 rounded-lg px-2.5 text-xs font-medium"
              style={{ color: filtersSheetOpen || activeUsageFilterCount > 0 ? 'var(--cp-accent)' : 'var(--cp-text)', background: 'var(--cp-bg)', border: '1px solid var(--cp-border)' }}
              aria-label={t('aiCenter.home.filters', 'Filters')}
            >
              <Filter size={15} />
              <span>{usageLoading ? '-' : usagePage.totalRequests}</span>
            </button>
          </div>
          <FilteredUsageTotal section={filteredTotalSection} />
          <div className="flex flex-col gap-2">
            {filtersSheetOpen && (
              <div className="grid grid-cols-1 gap-2 rounded-lg p-2 sm:grid-cols-2 xl:grid-cols-4" style={{ background: 'var(--cp-bg)', border: '1px solid var(--cp-border)' }}>
                <TimeRangeFilterControl
                  label={t('aiCenter.home.filterTimeRange', 'Time Range')}
                  value={timeRange}
                  onChange={updateTimeRange}
                  customStartDate={customStartDate}
                  customEndDate={customEndDate}
                  customStartLabel={t('aiCenter.home.filterStartDate', 'Start Date')}
                  customEndLabel={t('aiCenter.home.filterEndDate', 'End Date')}
                  onCustomStartDateChange={(value) => {
                    setCustomStartDate(value)
                    resetUsagePaging()
                  }}
                  onCustomEndDateChange={(value) => {
                    setCustomEndDate(value)
                    resetUsagePaging()
                  }}
                  options={timeRangeOptions}
                />
                <MultiSelectFilter
                  label={t('aiCenter.home.filterProvider', 'Provider')}
                  value={providerFilter}
                  onChange={updateProviderFilter}
                  options={providerOptions}
                  allLabel={t('aiCenter.home.allProviders', 'All providers')}
                />
                <MultiSelectFilter
                  label={t('aiCenter.home.filterModel', 'Model')}
                  value={modelFilter}
                  onChange={updateModelFilter}
                  options={modelOptions}
                  allLabel={t('aiCenter.home.allModels', 'All models')}
                />
                <MultiSelectFilter
                  label={t('aiCenter.home.filterAppAgent', 'App / Agent')}
                  value={appAgentFilter}
                  onChange={updateAppAgentFilter}
                  options={appAgentOptions}
                  allLabel={t('aiCenter.home.allAppsAgents', 'All apps / agents')}
                />
                <label className="flex min-h-10 items-center gap-2 px-1 text-xs sm:col-span-2 xl:col-span-4" style={{ color: 'var(--cp-text)' }}>
                  <input
                    type="checkbox"
                    data-testid="usage-fallback-only"
                    checked={fallbackOnly}
                    onChange={(event) => {
                      setFallbackOnly(event.target.checked)
                      resetUsagePaging()
                    }}
                    style={{ accentColor: 'var(--cp-accent)' }}
                  />
                  {t('aiCenter.home.filterFallbackOnly', 'Only calls served by an unavailable policy')}
                </label>
              </div>
            )}
          </div>
        </div>
        <div className="hidden max-h-[560px] overflow-auto md:block">
          <table className="w-full min-w-[700px] table-fixed">
            <colgroup>
              <col className="w-6" />
              <col className="w-[12%]" />
              <col className="w-[12%]" />
              <col className="w-[18%]" />
              <col className="w-[13%]" />
              <col className="w-[14%]" />
              <col className="w-[14%]" />
              <col />
            </colgroup>
            <thead className="sticky top-0 z-10">
              <tr style={{ background: 'var(--cp-bg)', boxShadow: '0 1px 0 var(--cp-border)' }}>
                <th scope="col"><span className="sr-only">{t('aiCenter.home.colStatus', 'Status')}</span></th>
                {([
                  ['time', t('aiCenter.home.colTime', 'Time')],
                  ['provider', t('aiCenter.home.colProvider', 'Provider')],
                  ['model', t('aiCenter.home.colExactModel', 'Exact Model')],
                  ['appAgent', t('aiCenter.home.colAppAgent', 'App / Agent')],
                  ['taskSession', t('aiCenter.home.taskSession', 'Task / Session')],
                  ['tokens', <span>{t('aiCenter.home.colTokens')} <span className="block">{tokenDirections(t)}</span></span>],
                  ['credit', t('aiCenter.home.colCredit', 'AI Credit')],
                ] as Array<[string, ReactNode]>).map(([key, h]) => (
                  <th key={key} scope="col" className="text-left text-xs font-medium px-2 py-2" style={{ color: 'var(--cp-muted)' }}>
                    <span className="inline-flex items-center gap-1">
                      {h}
                      {key === 'taskSession' && (
                        <span
                          className="inline-flex"
                          title={t('aiCenter.home.taskSessionTooltip', 'Task / Session is the AICC task id or Agent session id that produced this usage event.')}
                        >
                          <HelpCircle size={12} />
                        </span>
                      )}
                    </span>
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {pagedEvents.map((event) => {
                const providerIdentifier = readableUsageProviderIdentifier(event)
                const providerDisplayName = usageProviderDisplayName(event, providerNames)
                return (
                  <tr key={event.id} data-testid="usage-event-row" data-user-id={event.user_id ?? event.tenant_id} style={{ borderTop: '1px solid var(--cp-border)' }}>
                    <td className="pl-2.5 align-middle"><UsageStatusDot status={event.status} /></td>
                    <td className="px-2 py-2 text-xs" style={{ color: 'var(--cp-muted)' }}>{formatLocalTime(event.timestamp, locale)}</td>
                    <td className="px-2 py-2 text-xs" style={{ color: 'var(--cp-text)' }}>
                      <CopyableText
                        value={providerDisplayName}
                        title={providerDisplayName === providerIdentifier ? providerDisplayName : `${providerDisplayName} (${providerIdentifier})`}
                      />
                    </td>
                    <td className="px-2 py-2 text-xs font-mono" style={{ color: 'var(--cp-text)' }}>
                      <CopyableText value={event.exact_model} mono />
                      {event.fallback_from && (
                        <div data-testid="usage-fallback-from" className="mt-1 break-all font-sans" style={{ color: 'var(--cp-warning)' }}>
                          {t('aiCenter.home.fallbackFrom', 'Switched from {{model}}', { model: event.fallback_from })}
                        </div>
                      )}
                    </td>
                    <td className="px-2 py-2 text-xs" style={{ color: 'var(--cp-text)' }}>
                      <CopyableText value={`${event.app_id ?? 'system'}${event.agent_id ? ` / ${event.agent_id}` : ''}`} />
                      <div className="mt-1" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.usageUser', 'User')}: {event.user_id ?? event.tenant_id}</div>
                    </td>
                    <td className="px-2 py-2 text-xs">
                      {event.session_id ? (
                        <UsageTaskLink taskId={event.session_id} onOpenTrace={scope.zoneWide ? undefined : loadLinkedTraces} />
                      ) : '—'}
                    </td>
                    <td className="break-words px-2 py-2 text-xs tabular-nums" style={{ color: 'var(--cp-text)' }}>{usageTokenPair(event, locale)}</td>
                    <td className="break-words px-2 py-2 text-xs tabular-nums" data-testid="usage-event-credit" style={{ color: event.credit_status === 'unpriced' || event.credit_status === 'unknown_usage' ? 'var(--cp-warning)' : 'var(--cp-text)' }}>{usageCharge(event, locale, t)}</td>
                  </tr>
                )
              })}
              {usageLoading && pagedEvents.length === 0 && <UsageTableSkeletonRows />}
              {!usageLoading && pagedEvents.length === 0 && (
                <tr style={{ borderTop: '1px solid var(--cp-border)' }}>
                  <td className="px-4 py-8 text-center text-xs" colSpan={8} style={{ color: 'var(--cp-muted)' }}>
                    {t('aiCenter.home.noUsageEvents', 'No usage events match the current filters.')}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
        {isMobile && (
          <div className="flex flex-col gap-3 p-3" style={{ background: 'var(--cp-bg)' }}>
            {pagedEvents.map((event) => (
              <UsageEventCard
                key={event.id}
                event={event}
                providerNames={providerNames}
                onOpenTrace={scope.zoneWide ? undefined : (taskId) => void loadLinkedTraces(taskId)}
              />
            ))}
            {usageLoading && pagedEvents.length === 0 && <UsageCardSkeletonRows />}
            {!usageLoading && pagedEvents.length === 0 && (
              <div className="rounded-lg px-3 py-8 text-center text-xs" style={{ color: 'var(--cp-muted)', background: 'var(--cp-surface)' }}>
                {t('aiCenter.home.noUsageEvents', 'No usage events match the current filters.')}
              </div>
            )}
          </div>
        )}
        {usageError && !isMobile && (
          <div className="px-4 py-3 text-xs" style={{ color: 'var(--cp-danger)', background: 'var(--cp-surface)', borderTop: '1px solid var(--cp-border)' }}>
            {usageError}
          </div>
        )}
        {(usagePage.totalRequests > 0 || isMobile) && (
          <PagedListFooter
            mode={isMobile ? 'infinite' : 'pagination'}
            loading={usageLoading}
            error={isMobile ? usageError : null}
            hasMore={isMobile ? hasUsageMore : canGoNext}
            onLoadMore={() => {
              if (hasUsageMore) setDetailPage((page) => page + 1)
            }}
            onRetry={retryUsagePage}
            onPreviousPage={() => setDetailPage((page) => Math.max(1, page - 1))}
            onNextPage={() => setDetailPage((page) => Math.min(detailPageCount, page + 1))}
            canGoPrevious={effectiveDetailPage > 1}
            canGoNext={canGoNext}
            pageIndex={effectiveDetailPage - 1}
            loadedCount={isMobile ? pagedEvents.length : Math.min(pageStart + pagedEvents.length, usagePage.totalRequests)}
            totalCount={usagePage.totalRequests}
            labels={{
              previous: t('common.previous', 'Previous'),
              next: t('common.next', 'Next'),
              page: t('aiCenter.home.pageNumber', 'Page {{page}}'),
              loading: t('common.loading', 'Loading...'),
              loadMore: t('common.loadMore', 'Load more'),
              retry: t('common.retry', 'Retry'),
              error: t('aiCenter.home.usageLoadFailed', 'Could not load usage events.'),
              loaded: `${isMobile ? pagedEvents.length : `${pageStart + 1}-${Math.min(pageStart + pagedEvents.length, usagePage.totalRequests)}`} / ${usagePage.totalRequests}`,
            }}
          />
        )}
      </section>
      )}

      {isUsagePage && usageTab === 'usage' && linkedTraceTaskId && (
        <section ref={linkedTraceRef} className="rounded-xl p-4 scroll-mt-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
          <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
            <div className="flex min-w-0 items-center gap-2">
              <Route size={16} style={{ color: 'var(--cp-accent)' }} />
              <h3 className="min-w-0 truncate text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
                {t('aiCenter.home.linkedRouteTraces', 'Route Traces for Task / Session')}
              </h3>
            </div>
            <span className="text-xs font-mono" style={{ color: 'var(--cp-muted)' }}>{linkedTraceTaskId}</span>
          </div>
          <div className="grid grid-cols-1 gap-2">
            {linkedTraces.map((trace) => (
              <RecentTraceCard key={trace.request_id} trace={trace} />
            ))}
            {!linkedTraceLoading && linkedTraces.length === 0 && (
              <div className="rounded-lg px-3 py-8 text-center text-xs" style={{ color: 'var(--cp-muted)', background: 'var(--cp-bg)' }}>
                {t('aiCenter.home.noLinkedRouteTraces', 'No route traces were found for this task/session.')}
              </div>
            )}
          </div>
          {linkedTraceError && (
            <div className="mt-3 rounded-lg px-3 py-2 text-xs" style={{ color: 'var(--cp-warning)', background: 'var(--cp-bg)' }}>
              {linkedTraceError}
            </div>
          )}
          {linkedTraceCursor && (
            <button
              type="button"
              onClick={() => void loadLinkedTraces(linkedTraceTaskId, linkedTraceCursor)}
              disabled={linkedTraceLoading}
              className="mt-3 inline-flex min-h-9 w-full items-center justify-center gap-2 rounded-lg px-3 text-sm font-medium disabled:opacity-60"
              style={{ color: 'var(--cp-accent)', background: 'var(--cp-bg)', border: '1px solid var(--cp-border)' }}
            >
              <ChevronDown size={15} />
              {linkedTraceLoading
                ? t('aiCenter.home.traceLoading', 'Loading...')
                : t('aiCenter.home.traceLoadMore', 'Load more')}
            </button>
          )}
        </section>
      )}

      {isUsagePage && usageTab === 'trace' && (
        <div className="flex flex-col gap-3">
          <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.ownTracesOnly', 'Route traces show your own requests.')}</p>
          <RouteTraceAuditPanel compact={isMobile} />
        </div>
      )}

    </div>
  )
}

function UserUsageTable({ section, onSelect }: { section: UsageBreakdownSection; onSelect: (user: string) => void }) {
  const { t, locale } = useI18n()
  const [page, setPage] = useState(0)
  // Largest first, as AICC returns them.
  const users = section.rows
  const rows = users.slice(page * PAGE_SIZE, (page + 1) * PAGE_SIZE)
  return (
    <section data-testid="usage-by-user" className="min-w-0 overflow-hidden rounded-xl" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
      <div className="flex flex-wrap items-center justify-between gap-2 p-4">
        <h3 className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.home.byUser', 'Usage by user')}</h3>
        <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.last30Days', 'Last 30 days')}</span>
      </div>
      <div className="overflow-x-auto">
        <table className="w-full text-left text-xs" style={{ color: 'var(--cp-text)' }}>
          <thead style={{ background: 'var(--cp-bg)', color: 'var(--cp-muted)' }}>
            <tr>
              {[t('aiCenter.home.usageUser', 'User'), t('aiCenter.home.requests', 'Requests'), 'Tokens', t('aiCenter.home.estimatedCost', 'Est. Cost'), t('aiCenter.home.colCredit', 'AI Credit')].map((label) => <th key={label} className="px-3 py-2 font-medium">{label}</th>)}
            </tr>
          </thead>
          <tbody>
            {rows.map((user) => (
              <tr key={user.key} data-testid="user-usage-row" data-user-id={user.key} style={{ borderTop: '1px solid var(--cp-border)' }}>
                <td className="max-w-48 px-3 py-1"><button type="button" onClick={() => onSelect(user.key)} className="min-h-11 max-w-full break-all text-left underline-offset-2 hover:underline" style={{ color: 'var(--cp-accent)' }}>{user.key}</button></td>
                <td className="px-3 py-2 tabular-nums">{user.total_requests.toLocaleString(locale)}</td>
                <td className="px-3 py-2 tabular-nums" title={user.total_tokens.toLocaleString(locale)}>{formatTokens(user.total_tokens, locale)}</td>
                <td className="px-3 py-2"><span className="whitespace-pre-line">{formatFinanceTotals(user.finance_totals, locale, true)}</span>{!user.finance_complete && <div style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.partialFinance', 'Partial financial total')}</div>}</td>
                <td className="px-3 py-2 tabular-nums" data-testid="user-usage-credit" title={exactCredit(user.credit_total)}>{formatCredit(user.credit_total, locale)}{!user.credit_complete && <div style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.creditPartial', 'some calls not priced')}</div>}</td>
              </tr>
            ))}
            {(users.length === 0 || section.failed) && <tr><td colSpan={5} className="px-3 py-1"><UsageSectionState section={section} className="min-h-20" empty={t('aiCenter.home.noBreakdownData', 'No usage data yet.')} /></td></tr>}
          </tbody>
        </table>
      </div>
      {users.length > PAGE_SIZE && <PagedListFooter
        mode="pagination"
        loading={false}
        hasMore={(page + 1) * PAGE_SIZE < users.length}
        onLoadMore={() => setPage((value) => value + 1)}
        onPreviousPage={() => setPage((value) => Math.max(0, value - 1))}
        onNextPage={() => setPage((value) => value + 1)}
        canGoPrevious={page > 0}
        canGoNext={(page + 1) * PAGE_SIZE < users.length}
        pageIndex={page}
        totalCount={users.length}
        labels={{ previous: t('common.previous', 'Previous'), next: t('common.next', 'Next'), page: t('aiCenter.home.pageNumber', 'Page {{page}}'), loading: t('common.loading', 'Loading...'), loadMore: t('common.loadMore', 'Load more'), retry: t('common.retry', 'Retry'), error: '' }}
      />}
    </section>
  )
}

/** Usage of each user type and system group (the groups each call's user was in at the time). */
function GroupUsageTable({ section }: { section: UsageBreakdownSection }) {
  const { t, locale } = useI18n()
  const subjectLabel = useSubjectLabel()
  const groups = section.rows
  return (
    <section data-testid="usage-by-group" className="min-w-0 overflow-hidden rounded-xl" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
      <div className="flex flex-wrap items-center justify-between gap-2 p-4">
        <h3 className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.home.byGroup', 'Usage by user group')}</h3>
        <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.byGroupHint', 'A user counts in each of their groups · last 30 days')}</span>
      </div>
      <div className="overflow-x-auto">
        <table className="w-full text-left text-xs" style={{ color: 'var(--cp-text)' }}>
          <thead style={{ background: 'var(--cp-bg)', color: 'var(--cp-muted)' }}>
            <tr>
              {[t('aiCenter.home.group', 'Group'), t('aiCenter.home.requests', 'Requests'), 'Tokens', t('aiCenter.home.colCredit', 'AI Credit')].map((label) => <th key={label} className="px-3 py-2 font-medium">{label}</th>)}
            </tr>
          </thead>
          <tbody>
            {groups.map((group) => (
              <tr key={group.key} data-testid="group-usage-row" data-subject={group.key} style={{ borderTop: '1px solid var(--cp-border)' }}>
                <td className="max-w-48 break-all px-3 py-2">{subjectLabel(group.key)}<div style={{ color: 'var(--cp-muted)' }}>{group.key}</div></td>
                <td className="px-3 py-2 tabular-nums">{group.total_requests.toLocaleString(locale)}</td>
                <td className="px-3 py-2 tabular-nums" title={group.total_tokens.toLocaleString(locale)}>{formatTokens(group.total_tokens, locale)}</td>
                <td className="px-3 py-2 tabular-nums" title={exactCredit(group.credit_total)}>{creditTotalText(group.credit_total, group.credit_complete, locale, t)}</td>
              </tr>
            ))}
            {(groups.length === 0 || section.failed) && <tr><td colSpan={4} className="px-3 py-1"><UsageSectionState section={section} className="min-h-20" empty={t('aiCenter.home.noBreakdownData', 'No usage data yet.')} /></td></tr>}
          </tbody>
        </table>
      </div>
    </section>
  )
}

function StatusAndKpiHeader({
  cards,
}: {
  cards: KpiCard[]
}) {
  return (
    <div>
      <div className="md:hidden">
        <KpiCarousel kpis={cards} />
      </div>
      <div className="hidden grid-cols-4 gap-4 md:grid">
        {cards.map((kpi) => (
          <SummaryCard
            key={kpi.title}
            icon={kpi.icon}
            title={kpi.title}
            value={kpi.value}
            subtitle={kpi.subtitle}
            onClick={kpi.onClick}
            tone={kpi.tone}
          />
        ))}
      </div>
    </div>
  )
}

function KpiCarousel({
  kpis,
}: {
  kpis: KpiCard[]
}) {
  const [activeIndex, setActiveIndex] = useState(0)
  if (kpis.length === 0) return null
  if (kpis.length === 1) {
    const kpi = kpis[0]
    return <MobileKpiCard kpi={kpi} index={0} total={1} />
  }
  const previousIndex = () => setActiveIndex((current) => (current - 1 + kpis.length) % kpis.length)
  const nextIndex = () => setActiveIndex((current) => (current + 1) % kpis.length)
  const previous = (activeIndex - 1 + kpis.length) % kpis.length
  const next = (activeIndex + 1) % kpis.length
  const visible = [
    { index: previous, position: 'left' as const },
    { index: activeIndex, position: 'center' as const },
    { index: next, position: 'right' as const },
  ]

  return (
    <div className="overflow-hidden">
      <div className="relative h-[216px]">
        {visible.map(({ index, position }) => (
          <div
            key={`${kpis[index].title}-${position}`}
            className="absolute top-0 h-full w-[92%] max-w-[420px] transition-all duration-200"
            style={{
              left: position === 'left' ? '0%' : position === 'center' ? '50%' : '100%',
              transform: position === 'center'
                ? 'translateX(-50%)'
                : position === 'left'
                  ? 'translateX(-92%) scale(0.9)'
                  : 'translateX(-8%) scale(0.9)',
              opacity: position === 'center' ? 1 : 0.72,
              zIndex: position === 'center' ? 2 : 1,
            }}
          >
            <MobileKpiCard
              kpi={kpis[index]}
              index={index}
              total={kpis.length}
              preview={position !== 'center'}
              onPreviewClick={position === 'left' ? previousIndex : position === 'right' ? nextIndex : undefined}
            />
          </div>
        ))}
      </div>
      <div className="mt-2 flex min-w-0 items-center justify-center gap-1.5">
        {kpis.map((kpi, index) => (
          <button
            key={kpi.title}
            type="button"
            onClick={() => setActiveIndex(index)}
            className="h-2.5 rounded-full transition-all"
            style={{
              width: index === activeIndex ? 22 : 10,
              background: index === activeIndex ? 'var(--cp-accent)' : 'var(--cp-border)',
            }}
            aria-label={kpi.title}
          />
        ))}
      </div>
    </div>
  )
}

function MobileKpiCard({
  kpi,
  index,
  total,
  preview = false,
  onPreviewClick,
}: {
  kpi: KpiCard
  index: number
  total: number
  preview?: boolean
  onPreviewClick?: () => void
}) {
  const toneColor = kpi.tone === 'ok'
    ? 'var(--cp-success)'
    : kpi.tone === 'warning'
      ? 'var(--cp-warning)'
      : kpi.tone === 'accent'
        ? 'var(--cp-accent)'
        : 'var(--cp-text)'

  return (
    <button
      type="button"
      onClick={preview ? onPreviewClick : kpi.onClick}
      disabled={!preview && !kpi.onClick}
      className="h-[208px] w-full rounded-xl p-4 text-left disabled:cursor-default"
      style={{
        background: preview ? 'var(--cp-surface)' : 'linear-gradient(180deg, color-mix(in oklch, var(--cp-accent), transparent 88%), var(--cp-bg))',
        border: `1px solid ${kpi.tone === 'warning' ? 'var(--cp-warning)' : 'var(--cp-border)'}`,
        boxShadow: preview ? 'none' : '0 8px 22px color-mix(in oklch, var(--cp-accent), transparent 88%)',
      }}
    >
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2 text-xs font-medium uppercase" style={{ color: 'var(--cp-muted)' }}>
            <span className="shrink-0" style={{ color: toneColor }}>{kpi.icon}</span>
            <span className="truncate">{kpi.title}</span>
          </div>
          <div className="mt-3 line-clamp-4 whitespace-pre-line break-words text-xl font-semibold leading-tight" style={{ color: toneColor }}>
            {kpi.value}
          </div>
        </div>
        <div className="shrink-0 rounded-full px-2 py-1 text-[11px] tabular-nums" style={{ color: 'var(--cp-muted)', background: 'var(--cp-surface)' }}>
          {index + 1}/{total}
        </div>
      </div>
      <div className="mt-4 line-clamp-4 min-h-16 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
        {kpi.subtitle ?? ''}
      </div>
    </button>
  )
}

function UsageTaskLink({ taskId, onOpenTrace }: { taskId: string; onOpenTrace?: (id: string) => void }) {
  const { t } = useI18n()
  const path = appPath('', { taskid: taskId })
  const traceLabel = t('aiCenter.home.viewTaskRouteTraces', 'View route traces for this task')
  return (
    <span className="inline-flex min-w-0 max-w-full items-center gap-1">
      <a
        href={systemAppAddress('task-center', path)}
        title={`${t('aiCenter.playground.viewTask', 'Open in Task Center')}: ${taskId}`}
        onClick={(event) => {
          event.stopPropagation()
          if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
          if (openAppRequest({ app: 'task-center', path }).ok) event.preventDefault()
        }}
        dir="rtl"
        className="min-w-0 truncate text-left font-mono underline-offset-2 hover:underline focus-visible:underline"
        style={{ color: 'var(--cp-accent)' }}
      >
        <bdi dir="ltr">{taskId}</bdi>
      </a>
      {onOpenTrace && (
        <button
          type="button"
          aria-label={traceLabel}
          title={traceLabel}
          onClick={(event) => {
            event.stopPropagation()
            onOpenTrace(taskId)
          }}
          className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded md:h-6 md:w-6"
          style={{ color: 'var(--cp-muted)' }}
        >
          <Route size={13} aria-hidden />
        </button>
      )}
    </span>
  )
}

function UsageEventCard({
  event,
  providerNames,
  onOpenTrace,
}: {
  event: UsageEvent
  providerNames: Map<string, string>
  onOpenTrace?: (taskId: string) => void
}) {
  const { t, locale } = useI18n()
  const [copied, setCopied] = useState(false)
  const tokens = usageTokenPair(event, locale)
  const tokenLabel = `${t('aiCenter.home.colTokens')} (${tokenDirections(t)})`
  const charge = usageCharge(event, locale, t)
  const providerIdentifier = readableUsageProviderIdentifier(event)
  const providerDisplayName = usageProviderDisplayName(event, providerNames)
  const appAgent = `${event.app_id ?? 'system'}${event.agent_id ? ` / ${event.agent_id}` : ''}`
  const copyValue = [
    `${t('aiCenter.home.usageUser')}: ${event.user_id ?? event.tenant_id}`,
    `${t('aiCenter.home.filterProvider')}: ${providerDisplayName}`,
    `${t('aiCenter.home.filterModel')}: ${event.exact_model}`,
    `${tokenLabel}: ${tokens}`,
    `${t('aiCenter.home.colCredit')}: ${charge}`,
    `${t('aiCenter.home.colTime')}: ${formatLocalTime(event.timestamp, locale)}`,
    `${t('aiCenter.home.colStatus')}: ${t(usageStatuses[event.status].label)}`,
    event.session_id ? `${t('aiCenter.home.taskSession')}: ${event.session_id}` : '',
  ].filter(Boolean).join('\n')

  const copyDetails = async () => {
    try {
      await writeClipboard(copyValue)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1200)
    } catch {
      setCopied(false)
    }
  }

  return (
    <article
      data-testid="usage-event-row"
      data-user-id={event.user_id ?? event.tenant_id}
      role="button"
      tabIndex={0}
      onClick={() => void copyDetails()}
      onKeyDown={(eventKey) => {
        if (eventKey.target !== eventKey.currentTarget) return
        if (eventKey.key === 'Enter' || eventKey.key === ' ') {
          eventKey.preventDefault()
          void copyDetails()
        }
      }}
      className="rounded-lg p-3 text-left"
      style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}
      title={copied ? t('common.copied', 'Copied') : t('common.copy', 'Copy')}
    >
      <div className="flex items-start justify-between gap-3">
        <div className="flex items-center gap-2 text-xs" style={{ color: 'var(--cp-muted)' }}>
          <UsageStatusDot status={event.status} />
          {formatLocalTime(event.timestamp, locale)}
        </div>
        <div className="min-w-0 text-right">
          <div className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.colCredit', 'AI Credit')}</div>
          <div data-testid="usage-event-credit" className="text-sm font-semibold tabular-nums" style={{ color: 'var(--cp-text)' }}>{charge}</div>
        </div>
      </div>
      <div className="mt-3 grid grid-cols-1 gap-2 text-xs">
        <UsageCardRow label={t('aiCenter.home.usageUser', 'User')} value={event.user_id ?? event.tenant_id} />
        <UsageCardRow label={t('aiCenter.home.filterProvider', 'Provider')} value={providerDisplayName} title={providerDisplayName === providerIdentifier ? providerDisplayName : `${providerDisplayName} (${providerIdentifier})`} />
        <UsageCardRow label={t('aiCenter.home.filterModel', 'Model')} value={event.exact_model} mono allowWrap />
        {event.fallback_from && <UsageCardRow label={t('aiCenter.home.switchedFrom', 'Switched from')} value={event.fallback_from} mono allowWrap />}
        <UsageCardRow label={t('aiCenter.home.filterAppAgent', 'App / Agent')} value={appAgent} />
        <UsageCardRow label={tokenLabel} value={tokens} />
        {event.session_id && (
          <div className="flex min-w-0 items-center justify-between gap-2">
            <span className="shrink-0" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.taskSession', 'Task / Session')}</span>
            <UsageTaskLink taskId={event.session_id} onOpenTrace={onOpenTrace} />
          </div>
        )}
      </div>
      <div className="mt-3 flex items-center gap-2">
        <button
          type="button"
          onClick={(clickEvent) => {
            clickEvent.stopPropagation()
            void copyDetails()
          }}
          className="inline-flex min-h-11 flex-1 items-center justify-center gap-1 rounded-lg px-3 text-xs font-medium"
          style={{ color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }}
        >
          {copied ? <Check size={14} /> : <Copy size={14} />}
          {copied ? t('common.copied', 'Copied') : t('common.copy', 'Copy')}
        </button>
      </div>
    </article>
  )
}

function RecentUsageRow({
  event,
  providerNames,
}: {
  event: UsageEvent
  providerNames: Map<string, string>
}) {
  const { t, locale } = useI18n()
  const tokens = usageTokens(event)
  const providerDisplayName = usageProviderDisplayName(event, providerNames)
  return (
    <div data-testid="recent-usage-row" data-user-id={event.user_id ?? event.tenant_id} className="grid grid-cols-1 gap-2 rounded-lg px-3 py-2 text-xs md:grid-cols-[108px_minmax(100px,0.8fr)_minmax(160px,1.2fr)_80px_80px]" style={{ background: 'var(--cp-bg)' }}>
      <span style={{ color: 'var(--cp-muted)' }}>{formatLocalTime(event.timestamp, locale)}</span>
      <span className="truncate" title={providerDisplayName} style={{ color: 'var(--cp-text)' }}>{providerDisplayName}</span>
      <span className="truncate font-mono" title={event.exact_model} style={{ color: 'var(--cp-text)' }}>{event.exact_model}</span>
      <span style={{ color: 'var(--cp-muted)' }}>{formatTokens(tokens, locale)}</span>
      <span style={{ color: usageStatuses[event.status].color }}>{t(usageStatuses[event.status].label)}</span>
      <span className="break-all md:col-span-5" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.usageUser', 'User')}: {event.user_id ?? event.tenant_id}</span>
    </div>
  )
}

function UsageCardRow({ label, value, title, mono, allowWrap }: { label: string; value: string; title?: string; mono?: boolean; allowWrap?: boolean }) {
  return (
    <div className="flex min-w-0 items-center justify-between gap-2">
      <span className="shrink-0" style={{ color: 'var(--cp-muted)' }}>{label}</span>
      <LongField value={value} title={title} mono={mono} expandable={allowWrap} className="justify-end text-right" />
    </div>
  )
}

function UsageTableSkeletonRows() {
  return (
    <>
      {[0, 1, 2, 3].map((index) => (
        <tr key={index} style={{ borderTop: '1px solid var(--cp-border)' }}>
          {Array.from({ length: 8 }).map((_, cellIndex) => (
            <td key={cellIndex} className="px-4 py-3">
              <div className="h-3 animate-pulse rounded" style={{ background: 'var(--cp-border)', width: `${cellIndex === 2 ? 90 : 62}%` }} />
            </td>
          ))}
        </tr>
      ))}
    </>
  )
}

function UsageCardSkeletonRows() {
  return (
    <>
      {[0, 1, 2].map((index) => (
        <div key={index} className="min-h-[172px] animate-pulse rounded-lg p-3" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
          <div className="mb-4 h-4 w-1/2 rounded" style={{ background: 'var(--cp-border)' }} />
          <div className="mb-2 h-3 w-4/5 rounded" style={{ background: 'var(--cp-border)' }} />
          <div className="mb-2 h-3 w-3/5 rounded" style={{ background: 'var(--cp-border)' }} />
          <div className="mt-5 h-10 rounded-lg" style={{ background: 'var(--cp-bg)' }} />
        </div>
      ))}
    </>
  )
}

function RecentTraceCard({ trace }: { trace: RouteTrace }) {
  const { t } = useI18n()
  const [expanded, setExpanded] = useState(false)
  const selectedCandidate = selectedTraceCandidate(trace)
  const visibleCandidates = expanded
    ? trace.ranked_candidates
    : selectedCandidate ? [selectedCandidate] : []
  const hiddenCandidateCount = Math.max(0, trace.ranked_candidates.length - visibleCandidates.length)

  return (
    <article className="rounded-lg p-3" style={{ background: 'var(--cp-bg)' }}>
      <div className="grid grid-cols-1 gap-3 md:grid-cols-[minmax(0,1fr)_minmax(260px,1.2fr)]">
        <div className="min-w-0">
          <div className="truncate text-xs" style={{ color: 'var(--cp-muted)' }}>
            {trace.requested_model}{' -> '}{trace.selected_exact_model ?? t('aiCenter.home.unresolved', 'unresolved')}
          </div>
          <div className="mt-1 text-sm" style={{ color: 'var(--cp-text)' }}>
            {trace.user_summary?.reason_short}
          </div>
        </div>
        <div className="min-w-0 rounded-md p-2" style={{ background: 'var(--cp-surface)' }}>
          <div className="mb-1 text-xs font-medium" style={{ color: 'var(--cp-muted)' }}>
            {t('aiCenter.home.traceFinalSelection', 'Final selection')}
          </div>
          {selectedCandidate ? (
            <RecentTraceCandidate candidate={selectedCandidate} selected />
          ) : (
            <div className="truncate text-xs" style={{ color: trace.selected_exact_model ? 'var(--cp-text)' : 'var(--cp-warning)' }}>
              {trace.selected_exact_model ?? t('aiCenter.home.noExactResolved', 'No exact model resolved')}
            </div>
          )}
        </div>
      </div>
      {expanded && visibleCandidates.length > 0 && (
        <div className="mt-3 flex flex-col gap-1">
          {visibleCandidates.map((candidate) => (
            <RecentTraceCandidate key={candidate.exact_model} candidate={candidate} selected={candidate.selected} />
          ))}
        </div>
      )}
      {expanded && trace.filtered_candidates.length > 0 && (
        <div className="mt-3 flex flex-col gap-1">
          {trace.filtered_candidates.map((candidate) => (
            <div key={candidate.exact_model} className="flex flex-col gap-0.5 text-xs">
              <span style={{ color: 'var(--cp-warning)' }}>{candidate.exact_model}</span>
              <span style={{ color: 'var(--cp-muted)' }}>{candidate.reason}</span>
            </div>
          ))}
        </div>
      )}
      {(trace.ranked_candidates.length > 1 || trace.filtered_candidates.length > 0) && (
        <button
          type="button"
          onClick={() => setExpanded((value) => !value)}
          className="mt-3 inline-flex min-h-8 items-center gap-1 rounded-md px-2 text-xs font-medium"
          style={{ color: 'var(--cp-accent)', border: '1px solid var(--cp-border)' }}
        >
          {expanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
          {expanded
            ? t('aiCenter.home.traceHideCandidates', 'Hide candidates')
            : t('aiCenter.home.traceShowCandidates', 'Show candidates ({{count}})', { count: hiddenCandidateCount + trace.filtered_candidates.length })}
        </button>
      )}
    </article>
  )
}

function RecentTraceCandidate({
  candidate,
  selected,
}: {
  candidate: RouteTrace['ranked_candidates'][number]
  selected: boolean
}) {
  const { t, locale } = useI18n()
  return (
    <div className="flex justify-between gap-3 text-xs">
      <span className="min-w-0" style={{ color: selected ? 'var(--cp-accent)' : 'var(--cp-muted)' }}>
        <span className="block truncate">{candidate.exact_model}</span>
        <span className="block" style={{ color: 'var(--cp-muted)' }}>
          {candidateWeightSummary(candidate, t, locale)}
        </span>
      </span>
      <span className="shrink-0" style={{ color: 'var(--cp-muted)' }}>{candidate.final_score?.toLocaleString(locale, { minimumFractionDigits: 2, maximumFractionDigits: 2 })}</span>
    </div>
  )
}

function selectedTraceCandidate(trace: RouteTrace): RouteTrace['ranked_candidates'][number] | undefined {
  return trace.ranked_candidates.find((candidate) => candidate.selected)
    ?? trace.ranked_candidates.find((candidate) => candidate.exact_model === trace.selected_exact_model)
}

function mergeRouteTraces(current: RouteTrace[], next: RouteTrace[]): RouteTrace[] {
  const seen = new Set(current.map((trace) => trace.request_id))
  const merged = [...current]
  for (const trace of next) {
    if (!seen.has(trace.request_id)) {
      seen.add(trace.request_id)
      merged.push(trace)
    }
  }
  return merged
}

function mergeUsageEvents(current: UsageEvent[], next: UsageEvent[]): UsageEvent[] {
  const seen = new Set(current.map((event) => event.id))
  const merged = [...current]
  for (const event of next) {
    if (!seen.has(event.id)) {
      seen.add(event.id)
      merged.push(event)
    }
  }
  return merged
}

function usageFilterCount(
  timeRange: TimeRangeFilter,
  providerFilter: MultiFilter,
  modelFilter: MultiFilter,
  appAgentFilter: MultiFilter,
): number {
  return (timeRange !== 'all' ? 1 : 0)
    + multiFilterCount(providerFilter)
    + multiFilterCount(modelFilter)
    + multiFilterCount(appAgentFilter)
}

function multiFilterCount(filter: MultiFilter): number {
  return filter.selected.length + (filter.query.trim() ? 1 : 0)
}

function TimeRangeFilterControl({
  label,
  value,
  onChange,
  options,
  customStartDate,
  customEndDate,
  customStartLabel,
  customEndLabel,
  onCustomStartDateChange,
  onCustomEndDateChange,
}: {
  label: string
  value: TimeRangeFilter
  onChange: (value: TimeRangeFilter) => void
  options: Array<[TimeRangeFilter, string]>
  customStartDate: string
  customEndDate: string
  customStartLabel: string
  customEndLabel: string
  onCustomStartDateChange: (value: string) => void
  onCustomEndDateChange: (value: string) => void
}) {
  const activeLabel = options.find(([optionValue]) => optionValue === value)?.[1] ?? label
  const [open, setOpen] = useState(false)
  const rootRef = useRef<HTMLDivElement | null>(null)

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
    <div ref={rootRef} className="relative flex min-w-0 flex-col gap-1 text-xs" style={{ color: 'var(--cp-muted)' }}>
      <span className="truncate" title={label}>{label}</span>
      <button
        type="button"
        onClick={() => setOpen((current) => !current)}
        className="flex h-9 cursor-pointer items-center justify-between gap-2 rounded-md px-2 text-xs"
        style={{ background: 'var(--cp-bg)', border: '1px solid var(--cp-border)', color: 'var(--cp-text)' }}
      >
        <span className="truncate">{activeLabel}</span>
        <ChevronDown size={14} style={{ color: 'var(--cp-muted)' }} />
      </button>
      {open && (
        <div
          className="absolute left-0 top-10 z-20 flex w-full min-w-56 flex-col gap-1 rounded-md p-2 shadow-lg"
          style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}
        >
          {options.map(([optionValue, optionLabel]) => (
            <button
              key={optionValue}
              type="button"
              onClick={() => {
                onChange(optionValue)
                if (optionValue !== 'custom') {
                  setOpen(false)
                }
              }}
              className="rounded px-2 py-1.5 text-left text-xs"
              style={{
                background: optionValue === value ? 'color-mix(in oklch, var(--cp-accent), transparent 86%)' : 'transparent',
                color: optionValue === value ? 'var(--cp-accent)' : 'var(--cp-text)',
              }}
            >
              {optionLabel}
            </button>
          ))}
          {value === 'custom' && (
            <div className="grid grid-cols-1 gap-2 pt-2" style={{ borderTop: '1px solid var(--cp-border)' }}>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--cp-muted)' }}>{customStartLabel}</span>
                <input
                  type="date"
                  value={customStartDate}
                  onChange={(event) => onCustomStartDateChange(event.target.value)}
                  className="h-8 rounded-md px-2 text-xs outline-none"
                  style={{ background: 'var(--cp-bg)', border: '1px solid var(--cp-border)', color: 'var(--cp-text)' }}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span style={{ color: 'var(--cp-muted)' }}>{customEndLabel}</span>
                <input
                  type="date"
                  value={customEndDate}
                  onChange={(event) => onCustomEndDateChange(event.target.value)}
                  className="h-8 rounded-md px-2 text-xs outline-none"
                  style={{ background: 'var(--cp-bg)', border: '1px solid var(--cp-border)', color: 'var(--cp-text)' }}
                />
              </label>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

function MultiSelectFilter({
  label,
  value,
  onChange,
  options,
  allLabel,
}: {
  label: string
  value: MultiFilter
  onChange: (value: MultiFilter) => void
  options: string[]
  allLabel: string
}) {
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
    <div ref={rootRef} className="relative flex min-w-0 flex-col gap-1 text-xs" style={{ color: 'var(--cp-muted)' }}>
      <span className="truncate" title={label}>{label}</span>
      <div
        className="flex h-9 items-center rounded-md"
        style={{ background: 'var(--cp-bg)', border: '1px solid var(--cp-border)' }}
      >
        <input
          value={value.query}
          onChange={(event) => onChange({ ...value, query: event.target.value })}
          placeholder={selectedCount > 0 ? t('aiCenter.home.selectedCount', '{{count}} selected', { count: selectedCount }) : allLabel}
          className="h-full min-w-0 flex-1 rounded-l-md bg-transparent px-2 text-xs outline-none"
          style={{ color: 'var(--cp-text)' }}
        />
        <button
          type="button"
          onClick={() => setOpen((current) => !current)}
          className="flex h-full w-8 shrink-0 items-center justify-center rounded-r-md"
          style={{ color: selectedCount > 0 ? 'var(--cp-accent)' : 'var(--cp-muted)', borderLeft: '1px solid var(--cp-border)' }}
          aria-label={t('aiCenter.home.filterOptions', '{{label}} options', { label })}
        >
          <ChevronDown size={14} />
        </button>
      </div>
      {open && (
        <div
          className="absolute left-0 top-[3.75rem] z-20 flex max-h-56 w-full min-w-48 flex-col gap-1 overflow-auto rounded-md p-2 shadow-lg"
          style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}
        >
          <button
            type="button"
            onClick={() => onChange({ ...value, selected: [] })}
            className="rounded px-2 py-1 text-left text-xs"
            style={{ color: 'var(--cp-accent)' }}
          >
            {allLabel}
          </button>
          {visibleOptions.map((option) => (
            <label key={option} className="flex min-h-7 items-center gap-2 rounded px-2 py-1 text-xs" style={{ color: 'var(--cp-text)' }}>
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
              className="rounded px-2 py-1 text-left text-xs"
              style={{ color: 'var(--cp-accent)' }}
            >
              {t('aiCenter.home.showMoreOptions', 'Show more')} ({hiddenOptionCount})
            </button>
          )}
          {showAllOptions && options.length > 6 && (
            <button
              type="button"
              onClick={() => setShowAllOptions(false)}
              className="rounded px-2 py-1 text-left text-xs"
              style={{ color: 'var(--cp-accent)' }}
            >
              {t('aiCenter.home.showLess', 'Show less')}
            </button>
          )}
        </div>
      )}
    </div>
  )
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="grid h-full min-w-0 grid-rows-[2rem_auto] gap-1 content-start">
      <div className="text-xs leading-4" style={{ color: 'var(--cp-muted)' }}>{label}</div>
      <div className="text-base font-semibold leading-tight" style={{ color: 'var(--cp-text)' }}>{value}</div>
    </div>
  )
}

function MeterRow({
  label,
  value,
  max,
  onClick,
  active,
  actionLabel,
}: {
  label: string
  value: number
  max: number
  onClick?: () => void
  active?: boolean
  actionLabel?: string
}) {
  const { locale } = useI18n()
  const percent = max > 0 ? Math.max(3, (value / max) * 100) : 0
  const content = (
    <>
      <div className="flex items-center justify-between gap-3 text-xs mb-1 min-w-0">
        <TruncatedText value={label} className="flex-1" />
        <span className="shrink-0 tabular-nums" style={{ color: 'var(--cp-muted)' }}>{formatTokens(value, locale)}</span>
      </div>
      <div className="h-2 rounded-full overflow-hidden" style={{ background: 'var(--cp-bg)' }}>
        <div className="h-full rounded-full" style={{ width: `${percent}%`, background: 'var(--cp-accent)' }} />
      </div>
    </>
  )

  if (!onClick) {
    return <div className="min-w-0">{content}</div>
  }

  return (
    <button
      type="button"
      onClick={onClick}
      title={`${actionLabel}: ${label}`}
      aria-label={`${actionLabel}: ${label}`}
      className="w-full min-w-0 rounded-md p-2 text-left outline-none transition hover:bg-[color:color-mix(in_srgb,var(--cp-accent)_8%,transparent)] focus-visible:ring-2 focus-visible:ring-[color:var(--cp-accent)]"
      style={{
        border: active ? '1px solid var(--cp-accent)' : '1px solid transparent',
        background: active ? 'color-mix(in oklch, var(--cp-accent), transparent 90%)' : undefined,
      }}
    >
      {content}
    </button>
  )
}

/** Loading, failure (with retry) or empty state of a dashboard part that has nothing to show yet. */
function UsageSectionState({ section, className = '', empty }: {
  section: { loading: boolean; failed: boolean; retry: () => void }
  className?: string
  empty?: string
}) {
  const { t } = useI18n()
  const box = `flex flex-wrap items-center justify-center gap-x-3 gap-y-1 rounded-md px-2 text-center text-xs ${className}`
  if (section.failed) {
    return (
      <div role="alert" className={box} style={{ color: 'var(--cp-danger)', background: 'var(--cp-bg)' }}>
        <span>{t('aiCenter.home.overviewLoadFailed', 'Could not load usage statistics.')}</span>
        <button type="button" onClick={section.retry} className="min-h-10 underline">{t('common.retry', 'Retry')}</button>
      </div>
    )
  }
  if (section.loading || empty == null) {
    return <div role="status" className={box} style={{ color: 'var(--cp-muted)', background: 'var(--cp-bg)' }}>{t('common.loading', 'Loading...')}</div>
  }
  return <div className={box} style={{ color: 'var(--cp-muted)', background: 'var(--cp-bg)' }}>{empty}</div>
}

/** Requests, tokens and AI Credit of every call matching the usage detail filters. */
function FilteredUsageTotal({ section }: { section: { data?: UsageAmount; loading: boolean; failed: boolean; retry: () => void } }) {
  const { t, locale } = useI18n()
  const total = section.data
  return (
    <section data-testid="usage-filtered-total" aria-label={t('aiCenter.usage.matchingTotal', 'Total of matching calls')} className="flex flex-col gap-1">
      <div className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.usage.matchingTotal', 'Total of matching calls')}</div>
      {total && !section.failed ? (
        <dl className="grid grid-cols-3 gap-2" style={{ opacity: section.loading ? 0.6 : 1 }}>
          {([
            [t('aiCenter.home.requests', 'Requests'), total.total_requests.toLocaleString(locale), undefined],
            [t('aiCenter.home.colTokens', 'Tokens'), formatTokens(total.total_tokens, locale), total.total_tokens.toLocaleString(locale)],
            [t('aiCenter.home.colCredit', 'AI Credit'), formatCredit(total.credit_total, locale), exactCredit(total.credit_total)],
          ] as Array<[string, string, string | undefined]>).map(([label, value, title]) => (
            <div key={label} className="min-w-0 rounded-lg px-2 py-1.5" style={{ background: 'var(--cp-bg)' }}>
              <dt className="truncate text-[11px]" style={{ color: 'var(--cp-muted)' }}>{label}</dt>
              <dd className="truncate text-sm font-medium tabular-nums" title={title} style={{ color: 'var(--cp-text)' }}>{value}</dd>
            </div>
          ))}
          {!total.credit_complete && <div className="col-span-3 text-[11px]" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.home.creditPartial', 'some calls not priced')}</div>}
        </dl>
      ) : <UsageSectionState section={section} className="min-h-12" />}
    </section>
  )
}

function Breakdown({
  title,
  testId,
  section,
  total,
  activeLabel,
  onSelect,
  onSetPolicy,
  viewAllLabel,
  showLessLabel,
  filterLabel,
  emptyLabel,
}: {
  title: string
  testId: string
  section: UsageBreakdownSection
  /** Tokens of the whole scope; until they load, bars compare with the largest row. */
  total?: number
  activeLabel?: string
  onSelect?: (label: string) => void
  onSetPolicy?: (label: string) => void
  viewAllLabel: string
  showLessLabel: string
  filterLabel: string
  emptyLabel: string
}) {
  const { t } = useI18n()
  const [expanded, setExpanded] = useState(false)
  const rows = section.rows
  const hiddenCount = Math.max(0, rows.length - 4)
  const visibleRows = expanded ? rows : rows.slice(0, 4)
  const max = total ?? Math.max(0, ...rows.map((row) => row.total_tokens))
  const more = section.hasMore ? '+' : ''

  return (
    <section data-testid={testId} className="min-w-0 rounded-xl p-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)' }}>
      <div className="mb-3 flex items-center justify-between gap-3">
        <h3 className="min-w-0 truncate text-sm font-medium" title={title} style={{ color: 'var(--cp-text)' }}>
          {title}
        </h3>
        <span data-testid="usage-breakdown-count" className="shrink-0 text-xs tabular-nums" style={{ color: 'var(--cp-muted)' }}>
          {section.loaded ? `${rows.length}${more}` : ''}
        </span>
      </div>
      <div className={`flex flex-col gap-1 ${expanded ? 'max-h-80 overflow-y-auto pr-1' : ''}`}>
        {visibleRows.map((row) => (
          <div key={row.key} data-testid="usage-breakdown-row" className="flex min-w-0 items-center gap-1">
            <div className="min-w-0 flex-1">
              <MeterRow
                label={row.key}
                value={row.total_tokens}
                max={max}
                active={activeLabel === row.key}
                actionLabel={filterLabel}
                onClick={onSelect ? () => onSelect(row.key) : undefined}
              />
            </div>
            {onSetPolicy && (
              <button
                type="button"
                data-testid="usage-set-policy"
                onClick={() => onSetPolicy(row.key)}
                title={`${t('aiCenter.policy.setPolicy', 'Set policy')}: ${row.key}`}
                aria-label={`${t('aiCenter.policy.setPolicy', 'Set policy')}: ${row.key}`}
                className="shrink-0 rounded-md p-2 outline-none focus-visible:ring-2 focus-visible:ring-[color:var(--cp-accent)]"
                style={{ color: 'var(--cp-muted)' }}
              >
                <ShieldCheck size={14} />
              </button>
            )}
          </div>
        ))}
        {expanded && section.hasMore && !section.failed && (
          <button
            type="button"
            data-testid="usage-breakdown-more"
            onClick={section.loadMore}
            disabled={section.loading}
            className="mt-1 min-h-10 w-full shrink-0 rounded-md text-xs font-medium outline-none disabled:opacity-60 focus-visible:ring-2 focus-visible:ring-[color:var(--cp-accent)]"
            style={{ color: 'var(--cp-accent)', border: '1px dashed var(--cp-border)' }}
          >
            {section.loading ? t('common.loading', 'Loading...') : t('common.loadMore', 'Load more')}
          </button>
        )}
        {(rows.length === 0 || section.failed) && (
          <UsageSectionState section={section} className="py-6" empty={emptyLabel} />
        )}
      </div>
      {hiddenCount > 0 && (
        <button
          type="button"
          onClick={() => setExpanded((value) => !value)}
          className="mt-3 min-h-10 w-full rounded-md text-xs font-medium outline-none transition hover:bg-[color:color-mix(in_srgb,var(--cp-accent)_8%,transparent)] focus-visible:ring-2 focus-visible:ring-[color:var(--cp-accent)]"
          style={{
            color: 'var(--cp-accent)',
            border: '1px solid var(--cp-border)',
          }}
        >
          {expanded ? showLessLabel : `${viewAllLabel} (${hiddenCount}${more})`}
        </button>
      )}
    </section>
  )
}

function TruncatedText({ value, title, className = '' }: { value: string; title?: string; className?: string }) {
  return (
    <span title={title ?? value} className={`block min-w-0 truncate ${className}`} style={{ color: 'var(--cp-text)' }}>
      {value}
    </span>
  )
}

function CopyableText({ value, title, mono }: { value: string; title?: string; mono?: boolean }) {
  const { t } = useI18n()
  const [copied, setCopied] = useState(false)
  const copyValue = title ?? value
  const copy = async () => {
    try {
      await writeClipboard(copyValue)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1200)
    } catch {
      setCopied(false)
    }
  }

  return (
    <button
      type="button"
      onClick={() => void copy()}
      title={copied ? t('common.copied', 'Copied') : copyValue}
      className={`group flex max-w-full items-center gap-1 text-left ${mono ? 'font-mono' : ''}`}
      style={{ color: 'var(--cp-text)' }}
    >
      <span className="min-w-0 truncate">{value}</span>
      {copied ? (
        <Check size={12} className="shrink-0" style={{ color: 'var(--cp-success)' }} />
      ) : (
        <Copy size={12} className="shrink-0 opacity-0 transition group-hover:opacity-70 group-focus-visible:opacity-100" style={{ color: 'var(--cp-muted)' }} />
      )}
    </button>
  )
}
