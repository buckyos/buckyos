import { useEffect, useMemo, useRef, useState } from 'react'
import { ChevronDown, ChevronUp, Filter, Search, X } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { useAICCStore, useRouteTraces } from '../../hooks/use-aicc-store'
import { useDebouncedValue } from '../../hooks/use-debounced-value'
import { StatusBadge } from '../shared/StatusBadge'
import { PagedListFooter } from '../shared/paged-list'
import { LongField } from '../shared/LongField'
import { RouteLine } from '../shared/RouteLine'
import { ExactModelLabel } from '../policy/PolicyWidgets'
import type { RouteTrace } from '../../../../api/aicc_mgr'

type TraceOutcomeFilter = 'all' | 'fallback' | 'failed' | 'warning'
type TraceCandidateSection = 'none' | 'ranked' | 'filtered'
type TraceEmptyStateKind = 'none-yet' | 'load-failed' | 'no-matches'
type TraceFilters = {
  apiType: string
  provider: string
  model: string
  profile: string
}
type TimeRangeFilter = 'all' | '24h' | '7d' | '30d' | 'custom'
type TFn = (key: string, fallback?: string, variables?: Record<string, string | number>) => string

const ROUTE_TRACE_PAGE_SIZE = 20
// Free text is debounced before it reaches trace.query so typing does not issue an RPC per keystroke.
const TRACE_QUERY_DEBOUNCE_MS = 250

type RouteTraceAuditPanelProps = {
  compact: boolean
  logicalPathFilter?: string | null
  activeTraceId?: string | null
  onTraceSelect?: (trace: RouteTrace) => void
  onClearLogicalPathFilter?: () => void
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

function localTrailingDaysRange(days: number, nowMs: number): { startTimeMs: number; endTimeMs: number } {
  const start = new Date(nowMs)
  start.setHours(0, 0, 0, 0)
  start.setDate(start.getDate() - Math.max(0, days - 1))
  return { startTimeMs: start.getTime(), endTimeMs: nowMs }
}

function timeRangeToQuery(value: TimeRangeFilter, customStartDate: string, customEndDate: string, nowMs: number): { startTimeMs: number; endTimeMs: number } | undefined {
  if (value === 'all') return { startTimeMs: 0, endTimeMs: nowMs }
  if (value === 'custom') {
    const fallback = localTrailingDaysRange(30, nowMs)
    return {
      startTimeMs: dateInputStart(customStartDate) ?? fallback.startTimeMs,
      endTimeMs: dateInputEnd(customEndDate) ?? nowMs,
    }
  }
  const duration = value === '24h'
    ? 24 * 60 * 60 * 1000
    : value === '7d'
      ? 7 * 24 * 60 * 60 * 1000
      : 30 * 24 * 60 * 60 * 1000
  return { startTimeMs: nowMs - duration, endTimeMs: nowMs }
}

type TraceQueryFilters = {
  query?: string
  outcome?: 'fallback' | 'failed' | 'warning'
  apiTypes?: string[]
  providerInstanceNames?: string[]
  selectedExactModels?: string[]
  schedulerProfiles?: string[]
}

function buildTraceQueryParams(
  filters: TraceQueryFilters,
  timeRange: TimeRangeFilter,
  customStartDate: string,
  customEndDate: string,
  nowMs: number,
): TraceQueryFilters & { timeRange?: { startTimeMs: number; endTimeMs: number } } {
  return { ...filters, timeRange: timeRangeToQuery(timeRange, customStartDate, customEndDate, nowMs) }
}

export function RouteTraceAuditPanel({
  compact,
  logicalPathFilter = null,
  activeTraceId,
  onTraceSelect,
  onClearLogicalPathFilter,
}: RouteTraceAuditPanelProps) {
  const { t } = useI18n()
  const store = useAICCStore()
  const snapshotTraces = useRouteTraces()
  const [query, setQuery] = useState('')
  const [outcomeFilter, setOutcomeFilter] = useState<TraceOutcomeFilter>('all')
  const [traceFilters, setTraceFilters] = useState<TraceFilters>({ apiType: '', provider: '', model: '', profile: '' })
  const [timeRange, setTimeRange] = useState<TimeRangeFilter>('all')
  const [customStartDate, setCustomStartDate] = useState('')
  const [customEndDate, setCustomEndDate] = useState('')
  const [filtersOpen, setFiltersOpen] = useState(false)
  const [traces, setTraces] = useState<RouteTrace[]>(snapshotTraces)
  const [traceNextCursor, setTraceNextCursor] = useState<string | undefined>()
  const [traceTotalCount, setTraceTotalCount] = useState(snapshotTraces.length)
  const [tracePageIndex, setTracePageIndex] = useState(0)
  const [tracePageCursors, setTracePageCursors] = useState<Array<string | undefined>>([undefined])
  const [traceLoading, setTraceLoading] = useState(false)
  const [traceError, setTraceError] = useState<'initial' | 'more' | null>(null)
  const [traceRetryKey, setTraceRetryKey] = useState(0)
  const [selectedTraceId, setSelectedTraceId] = useState<string | null>(null)
  const debouncedQuery = useDebouncedValue(query, TRACE_QUERY_DEBOUNCE_MS)
  // Upper bound of the query window: refreshed when a new query series starts (filter change, retry),
  // stable while paging within that series.
  const queryEndMsRef = useRef(0)
  // Sequence of the latest trace request; responses from older requests are dropped instead of
  // overwriting a newer result.
  const traceRequestSeqRef = useRef(0)

  const traceQueryFilters = useMemo<TraceQueryFilters>(() => ({
    query: debouncedQuery.trim() || undefined,
    outcome: outcomeFilter === 'all' ? undefined : outcomeFilter,
    apiTypes: traceFilters.apiType ? [traceFilters.apiType] : undefined,
    providerInstanceNames: traceFilters.provider ? [traceFilters.provider] : undefined,
    selectedExactModels: traceFilters.model ? [traceFilters.model] : undefined,
    schedulerProfiles: traceFilters.profile ? [traceFilters.profile] : undefined,
  }), [debouncedQuery, outcomeFilter, traceFilters])
  const timeRangeOptions: Array<[TimeRangeFilter, string]> = useMemo(() => [
    ['all', t('aiCenter.home.allTime', 'All time')],
    ['24h', t('aiCenter.home.last24Hours', 'Last 24 hours')],
    ['7d', t('aiCenter.home.last7Days', 'Last 7 days')],
    ['30d', t('aiCenter.home.last30Days', 'Last 30 days')],
    ['custom', t('aiCenter.home.customRange', 'Custom range')],
  ], [t])

  useEffect(() => {
    const seq = ++traceRequestSeqRef.current
    queryEndMsRef.current = Date.now()
    const params = buildTraceQueryParams(traceQueryFilters, timeRange, customStartDate, customEndDate, queryEndMsRef.current)
    async function loadInitialTraces() {
      setTraceLoading(true)
      try {
        const page = await store.queryRouteTraces({ limit: ROUTE_TRACE_PAGE_SIZE, ...params })
        if (seq === traceRequestSeqRef.current) {
          setTraces(page.traces)
          setTraceNextCursor(page.nextCursor)
          setTraceTotalCount(page.totalCount ?? page.traces.length)
          setTracePageIndex(0)
          setTracePageCursors([undefined, page.nextCursor])
          setTraceError(null)
        }
      } catch (error) {
        console.error('aicc.trace.query usage audit failed', error)
        if (seq === traceRequestSeqRef.current) {
          setTraces(snapshotTraces)
          setTraceNextCursor(snapshotTraces.length >= ROUTE_TRACE_PAGE_SIZE ? String(ROUTE_TRACE_PAGE_SIZE) : undefined)
          setTraceTotalCount(snapshotTraces.length)
          setTracePageIndex(0)
          setTracePageCursors([undefined])
          setTraceError('initial')
        }
      } finally {
        if (seq === traceRequestSeqRef.current) setTraceLoading(false)
      }
    }
    void loadInitialTraces()
  }, [customEndDate, customStartDate, snapshotTraces, store, timeRange, traceQueryFilters, traceRetryKey])

  const visibleTraces = useMemo(
    () => traces.filter((trace) => !logicalPathFilter || traceLogicalPath(trace) === logicalPathFilter),
    [logicalPathFilter, traces],
  )
  const filterOptions = useMemo(() => traceFilterOptions(traces), [traces])
  const traceFiltersActive = Object.values(traceFilters).some(Boolean)
  const emptyState = traceEmptyStateKind(traces.length, visibleTraces.length, traceError, query.trim().length > 0 || timeRange !== 'all' || traceFiltersActive, outcomeFilter)

  const currentTraceQueryParams = () =>
    buildTraceQueryParams(traceQueryFilters, timeRange, customStartDate, customEndDate, queryEndMsRef.current)

  const loadTracePage = async (pageIndex: number) => {
    if (traceLoading) return
    const seq = ++traceRequestSeqRef.current
    const nextPageIndex = Math.max(0, pageIndex)
    const cursor = tracePageCursors[nextPageIndex]
    if (nextPageIndex > 0 && !cursor) return
    setTraceLoading(true)
    setTraceError(null)
    try {
      const page = await store.queryRouteTraces({
        limit: ROUTE_TRACE_PAGE_SIZE,
        cursor,
        ...currentTraceQueryParams(),
      })
      if (seq !== traceRequestSeqRef.current) return
      setTraces(page.traces)
      setTraceNextCursor(page.nextCursor)
      setTraceTotalCount(page.totalCount ?? page.traces.length)
      setTracePageIndex(nextPageIndex)
      setTracePageCursors((current) => {
        const next = current.slice(0, nextPageIndex + 1)
        next[nextPageIndex + 1] = page.nextCursor
        return next
      })
    } catch (error) {
      console.error('aicc.trace.query usage audit page failed', error)
      if (seq !== traceRequestSeqRef.current) return
      setTraceError('initial')
    } finally {
      if (seq === traceRequestSeqRef.current) setTraceLoading(false)
    }
  }

  const loadMoreTraces = async () => {
    if (!traceNextCursor || traceLoading) return
    const seq = ++traceRequestSeqRef.current
    setTraceLoading(true)
    setTraceError(null)
    try {
      const page = await store.queryRouteTraces({
        limit: ROUTE_TRACE_PAGE_SIZE,
        cursor: traceNextCursor,
        ...currentTraceQueryParams(),
      })
      if (seq !== traceRequestSeqRef.current) return
      setTraces((current) => mergeRouteTraces(current, page.traces))
      setTraceNextCursor(page.nextCursor)
      setTraceTotalCount((current) => page.totalCount ?? Math.max(current, traces.length + page.traces.length))
    } catch (error) {
      console.error('aicc.trace.query usage audit more failed', error)
      if (seq !== traceRequestSeqRef.current) return
      setTraceError('more')
    } finally {
      if (seq === traceRequestSeqRef.current) setTraceLoading(false)
    }
  }

  const retryTraceLoad = () => {
    if (traceError === 'initial') {
      setTraceRetryKey((value) => value + 1)
    } else {
      void loadMoreTraces()
    }
  }

  const segmentOptions: Array<{ key: TraceOutcomeFilter; label: string }> = [
    { key: 'all', label: t('aiCenter.routing.traceSegmentAll', 'All') },
    { key: 'fallback', label: t('aiCenter.routing.traceSegmentFallback', 'Fallback') },
    { key: 'failed', label: t('aiCenter.routing.traceSegmentFailed', 'Failed') },
    { key: 'warning', label: t('aiCenter.routing.traceSegmentWarnings', 'Warnings') },
  ]

  const filtersActive = outcomeFilter !== 'all' || timeRange !== 'all' || traceFiltersActive

  return (
    <section className="aic-card min-w-0 overflow-hidden">
      <div className="flex flex-col gap-3 px-4 pb-4 pt-4 md:px-5">
        <div className="flex items-center justify-between gap-3">
          <h3 className="aic-section-title">{t('aiCenter.routing.routeTraceAudit', 'Route trace audit')}</h3>
          <button
            type="button"
            onClick={() => setFiltersOpen((value) => !value)}
            className="aic-btn max-md:!min-h-10"
            data-size="sm"
            aria-pressed={filtersOpen}
            style={filtersOpen || filtersActive ? { background: 'var(--aic-selected)', borderColor: 'transparent' } : undefined}
            aria-label={t('aiCenter.routing.filters', 'Filters')}
          >
            <Filter size={14} strokeWidth={1.5} />
            <span className="aic-num">{traceLoading ? '-' : traceTotalCount}</span>
          </button>
        </div>
        <label className="relative block">
          <Search size={16} strokeWidth={1.5} className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2" style={{ color: 'var(--cp-muted)' }} />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t('aiCenter.routing.traceSearch', 'Search by request, model, Provider or scenario')}
            className="aic-field w-full !pl-9 max-md:!min-h-10"
          />
        </label>
        {filtersOpen && (
          <div className="aic-inset grid grid-cols-1 gap-3 p-3 sm:grid-cols-2 lg:grid-cols-3">
            <TraceTimeRangeFilter
              label={t('aiCenter.home.filterTimeRange', 'Time range')}
              value={timeRange}
              options={timeRangeOptions}
              customStartDate={customStartDate}
              customEndDate={customEndDate}
              customStartLabel={t('aiCenter.home.filterStartDate', 'Start date')}
              customEndLabel={t('aiCenter.home.filterEndDate', 'End date')}
              onChange={setTimeRange}
              onCustomStartDateChange={setCustomStartDate}
              onCustomEndDateChange={setCustomEndDate}
            />
            <TraceSelectFilter
              label={t('aiCenter.routing.outcome', 'Outcome')}
              value={outcomeFilter}
              options={segmentOptions.map((option) => [option.key, option.label])}
              allValue="all"
              onChange={(value) => setOutcomeFilter(value as TraceOutcomeFilter)}
            />
            <TraceSelectFilter label={t('aiCenter.routing.apiType', 'API type')} value={traceFilters.apiType} options={filterOptions.apiType} onChange={(value) => setTraceFilters((current) => ({ ...current, apiType: value }))} />
            <TraceSelectFilter label={t('aiCenter.routing.provider', 'Provider')} value={traceFilters.provider} options={filterOptions.provider} onChange={(value) => setTraceFilters((current) => ({ ...current, provider: value }))} />
            <TraceSelectFilter label={t('aiCenter.routing.model', 'Model')} value={traceFilters.model} options={filterOptions.model} onChange={(value) => setTraceFilters((current) => ({ ...current, model: value }))} />
            <TraceSelectFilter label={t('aiCenter.routing.profile', 'Profile')} value={traceFilters.profile} options={filterOptions.profile} onChange={(value) => setTraceFilters((current) => ({ ...current, profile: value }))} />
          </div>
        )}
        {logicalPathFilter && (
          <button
            type="button"
            onClick={onClearLogicalPathFilter}
            className="aic-btn self-start max-md:!min-h-10"
            data-size="sm"
            title={logicalPathFilter}
          >
            <span className="min-w-0 truncate">{t('aiCenter.routing.traceLinkedScenario', 'Scenario')}: <span className="aic-id">{logicalPathFilter}</span></span>
            <X size={14} strokeWidth={1.5} style={{ color: 'var(--cp-muted)' }} />
          </button>
        )}
      </div>

      <div className="flex flex-col border-t" style={lineStyle}>
        {traceLoading && visibleTraces.length === 0 && <TraceAuditSkeletonRows />}
        {visibleTraces.map((trace) => (
          <TraceAuditCard
            key={trace.request_id}
            trace={trace}
            active={trace.request_id === (activeTraceId ?? selectedTraceId)}
            onSelect={() => {
              setSelectedTraceId(trace.request_id)
              onTraceSelect?.(trace)
            }}
          />
        ))}
        {!traceLoading && visibleTraces.length === 0 && (
          <div className="px-4 py-10 text-center text-[13px] md:px-5" style={{ color: 'var(--cp-muted)' }}>
            {traceEmptyStateLabel(emptyState, t)}
          </div>
        )}
      </div>

      <div className={compact ? 'px-4 pb-1' : undefined}>
        <PagedListFooter
          mode={compact ? 'infinite' : 'pagination'}
          loading={traceLoading}
          error={traceError ? (traceError === 'more'
            ? t('aiCenter.routing.traceLoadMoreFailed', 'Could not load more route traces')
            : t('aiCenter.routing.traceLoadFailed', 'Could not load route traces')) : null}
          hasMore={Boolean(traceNextCursor)}
          onLoadMore={loadMoreTraces}
          onRetry={retryTraceLoad}
          onPreviousPage={() => void loadTracePage(tracePageIndex - 1)}
          onNextPage={() => void loadTracePage(tracePageIndex + 1)}
          canGoPrevious={!compact && tracePageIndex > 0}
          canGoNext={!compact && Boolean(traceNextCursor)}
          pageIndex={tracePageIndex}
          loadedCount={visibleTraces.length}
          totalCount={traceTotalCount}
          labels={{
            previous: t('common.previous', 'Previous'),
            next: t('common.next', 'Next'),
            page: t('aiCenter.home.pageNumber', 'Page {{page}}'),
            loading: t('common.loading', 'Loading...'),
            loadMore: t('common.loadMore', 'Load more'),
            retry: t('common.retry', 'Retry'),
            error: t('aiCenter.routing.traceLoadFailed', 'Could not load route traces'),
            loaded: t('aiCenter.routing.tracePageLoaded', 'Page {{page}} · {{count}} in total', { page: tracePageIndex + 1, count: traceTotalCount }),
          }}
        />
      </div>
    </section>
  )
}

const lineStyle = { borderColor: 'var(--aic-line)' }

/** A status dot centred on the first line of the 16px-high text beside it. */
function DotSlot({ tone }: { tone: 'ok' | 'warning' | 'error' | 'accent' | 'muted' }) {
  return <span className="flex h-4 shrink-0 items-center" aria-hidden><span className="aic-dot" data-tone={tone} /></span>
}

function TraceAuditCard({
  trace,
  active,
  onSelect,
}: {
  trace: RouteTrace
  active: boolean
  onSelect: () => void
}) {
  const { t, locale } = useI18n()
  const [candidateSection, setCandidateSection] = useState<TraceCandidateSection>('none')
  const [scoreExpanded, setScoreExpanded] = useState(false)
  const [titleExpanded, setTitleExpanded] = useState(false)
  const selectedCandidate = selectedTraceCandidate(trace)
  const selectedPricingSnapshot = trace.pricing_snapshot ?? selectedCandidate?.pricing_snapshot
  const status = traceStatus(trace)
  const metaItems = [
    trace.selected_provider_instance_name ? `${t('aiCenter.routing.provider', 'Provider')}: ${trace.selected_provider_instance_name}` : '',
    trace.selected_provider_model_id ? `${t('aiCenter.routing.providerModel', 'Provider model')}: ${trace.selected_provider_model_id}` : '',
    `${t('aiCenter.routing.profile', 'Profile')}: ${trace.scheduler_profile}`,
    trace.created_at_ms ? formatTraceTime(trace.created_at_ms, locale) : '',
    formatTraceDuration(trace),
  ].filter(Boolean)
  const hiddenTraceFields = [
    { key: 'request_id', label: t('aiCenter.routing.requestIdShort', 'ID'), value: trace.request_id },
    { key: 'requested_model', label: t('aiCenter.routing.requestedModelShort', 'Model'), value: trace.requested_model },
    { key: 'selected_exact_model', label: t('aiCenter.routing.selectedExactModelShort', 'Exact model'), value: trace.selected_exact_model },
  ]
  const traceTitle = metaItems.join(' · ')
  const scoreHint = t(
    'aiCenter.routing.scoreHint',
    'Score is the weighted sum of normalized cost, quality penalty, preference, cache, and local factors for the active scheduler profile. Volatile latency and error observations do not affect ranking. Lower scores rank first; ties keep the configured order.',
  )
  const toggleSection = (section: Exclude<TraceCandidateSection, 'none'>) => (event: React.MouseEvent) => {
    event.stopPropagation()
    setCandidateSection((current) => current === section ? 'none' : section)
  }
  const collapseButton = (
    <button
      type="button"
      onClick={(event) => {
        event.stopPropagation()
        setCandidateSection('none')
      }}
      className="aic-btn aic-btn-ghost mt-1 w-full max-md:!min-h-10"
      data-size="sm"
    >
      <ChevronUp size={14} strokeWidth={1.5} />
      {t('common.collapse', 'Collapse')}
    </button>
  )

  return (
    <article
      role="button"
      tabIndex={0}
      onClick={onSelect}
      onKeyDown={(event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault()
          onSelect()
        }
      }}
      className="flex min-w-0 flex-col gap-2 border-t px-4 py-4 text-left transition-colors first:border-t-0 hover:bg-[color:var(--aic-hover)] md:px-5"
      style={{ ...lineStyle, background: active ? 'var(--aic-selected)' : undefined }}
    >
      <div className="flex min-w-0 flex-col gap-1 md:flex-row md:items-start md:justify-between md:gap-3">
        <div className="min-w-0 text-[13px] leading-5">
          {trace.selected_exact_model
            ? <RouteLine from={trace.requested_model} to={trace.selected_exact_model} />
            : <span className="inline-flex flex-wrap items-center gap-x-2"><span className="aic-id">{trace.requested_model}</span><span className="aic-ink-error text-xs">{t('aiCenter.routing.noExactResolved', 'No exact model resolved')}</span></span>}
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 md:justify-end md:pt-0.5">
          {trace.warnings.length > 0 && (
            <StatusBadge status="warning" label={t('aiCenter.routing.traceWarnings', 'Warnings: {{count}}', { count: trace.warnings.length })} />
          )}
          <StatusBadge status={status === 'selected' ? 'ok' : status === 'fallback' ? 'warning' : 'error'} label={traceStatusLabel(status, t)} />
        </div>
      </div>
      <div className="-my-1 flex min-w-0 items-center gap-1 text-xs">
        <span
          title={traceTitle}
          className={`aic-num min-w-0 ${titleExpanded ? 'whitespace-normal [overflow-wrap:anywhere]' : 'truncate'}`}
          style={{ color: 'var(--cp-muted)' }}
        >
          {traceTitle}
        </span>
        <button
          type="button"
          onClick={(event) => {
            event.stopPropagation()
            setTitleExpanded((value) => !value)
          }}
          title={titleExpanded ? t('common.collapse', 'Collapse') : t('common.expand', 'Expand')}
          aria-expanded={titleExpanded}
          className="aic-icon-btn !size-7 max-md:!size-10"
          data-variant="ghost"
        >
          {titleExpanded ? <ChevronUp size={14} strokeWidth={1.5} /> : <ChevronDown size={14} strokeWidth={1.5} />}
        </button>
      </div>
      {titleExpanded && (
        <dl className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] items-center gap-x-4 gap-y-1 text-xs">
          {hiddenTraceFields.map((field) => (
            <div key={field.key} className="contents">
              <dt style={{ color: 'var(--cp-muted)' }}>{field.label}</dt>
              <dd className="min-w-0">
                <LongField
                  value={field.value}
                  fallback={field.key === 'selected_exact_model' ? t('aiCenter.routing.noExactResolved', 'No exact model resolved') : '-'}
                  mono
                  tone={field.key === 'selected_exact_model' && !field.value ? 'danger' : 'default'}
                  expandable
                />
              </dd>
            </div>
          ))}
        </dl>
      )}
      {trace.user_summary?.reason_short && <p className="text-[13px] leading-5" style={{ color: 'var(--cp-text)' }}>{trace.user_summary.reason_short}</p>}
      {trace.fallback && (
        <p className="flex min-w-0 items-start gap-2 text-xs" data-testid="trace-fallback" data-kind={trace.fallback.kind} style={{ color: 'var(--cp-text)' }}>
          <DotSlot tone="warning" />
          <span className="min-w-0 [overflow-wrap:anywhere]">
            {trace.fallback.kind === 'coverage'
              ? t('aiCenter.routing.traceCoverage', '{{usecase}} has no model; the fallback LLM served it.', { usecase: trace.fallback.from })
              : t('aiCenter.routing.traceSwitched', '{{from}} was unavailable; {{to}} served it.', { from: trace.fallback.from, to: trace.fallback.to })}
            {trace.fallback.reason ? <span style={{ color: 'var(--cp-muted)' }}> {trace.fallback.reason}</span> : ''}
          </span>
        </p>
      )}
      {selectedCandidate && (
        <div className="aic-inset px-3 py-2 text-xs" style={{ color: 'var(--cp-muted)' }}>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="aic-num min-w-0">{candidateWeightSummary(selectedCandidate, t)}</span>
            <ScoreButton
              score={selectedCandidate.final_score}
              expanded={scoreExpanded}
              title={scoreHint}
              onClick={() => setScoreExpanded((value) => !value)}
            />
          </div>
          {scoreExpanded && (
            <ScoreDetails
              candidate={selectedCandidate}
              estimatedCost={formatPreCallEstimate(selectedPricingSnapshot)}
              withTooltip
              tooltip={scoreHint}
            />
          )}
        </div>
      )}

      <div className="flex flex-wrap items-center gap-2">
        <button type="button" onClick={toggleSection('ranked')} aria-expanded={candidateSection === 'ranked'} className="aic-btn max-md:!min-h-10" data-size="sm">
          {candidateSection === 'ranked' ? <ChevronUp size={14} strokeWidth={1.5} /> : <ChevronDown size={14} strokeWidth={1.5} />}
          {t('aiCenter.routing.traceShowRankedCandidates', 'Ranked candidates ({{count}})', { count: trace.ranked_candidates.length })}
        </button>
        <button type="button" onClick={toggleSection('filtered')} aria-expanded={candidateSection === 'filtered'} className="aic-btn max-md:!min-h-10" data-size="sm">
          {candidateSection === 'filtered' ? <ChevronUp size={14} strokeWidth={1.5} /> : <ChevronDown size={14} strokeWidth={1.5} />}
          {t('aiCenter.routing.traceShowFilteredCandidates', 'Filtered out ({{count}})', { count: trace.filtered_candidates.length })}
        </button>
      </div>

      {candidateSection === 'ranked' && (
        <div className="aic-inset flex flex-col p-1">
          {trace.ranked_candidates.length > 0 ? (
            trace.ranked_candidates.map((candidate, index) => (
              <TraceCandidateRow
                key={candidate.exact_model}
                candidate={candidate}
                rank={rankedCandidateRank(trace, candidate, index)}
                selected={candidate.selected}
                reason={candidate.selected ? 'selected' : trace.fallback && candidate.exact_model === trace.selected_exact_model ? 'fallback' : 'ranked'}
              />
            ))
          ) : (
            <div className="px-2 py-2 text-xs" style={{ color: 'var(--cp-muted)' }}>
              {t('aiCenter.routing.noRankedCandidates', 'No ranked candidates')}
            </div>
          )}
          {collapseButton}
        </div>
      )}

      {candidateSection === 'filtered' && (
        <div className="aic-inset flex flex-col p-1">
          {trace.filtered_candidates.length > 0 ? (
            <>
              {trace.filtered_candidates.map((candidate) => (
                <TraceFilteredCandidateRow key={candidate.exact_model} candidate={candidate} />
              ))}
              {collapseButton}
            </>
          ) : (
            <div className="px-2 py-2 text-xs" style={{ color: 'var(--cp-muted)' }}>
              {t('aiCenter.routing.noFilteredCandidates', 'No candidates were filtered out.')}
            </div>
          )}
        </div>
      )}

      {trace.warnings.length > 0 && (
        <ul className="flex flex-col gap-1">
          {trace.warnings.map((warning) => (
            <li key={warning} className="flex min-w-0 items-start gap-2 text-xs" style={{ color: 'var(--cp-text)' }}>
              <DotSlot tone="warning" />
              <span className="min-w-0 [overflow-wrap:anywhere]">{warning}</span>
            </li>
          ))}
        </ul>
      )}
    </article>
  )
}

function TraceCandidateRow({
  candidate,
  rank,
  selected,
  reason,
}: {
  candidate: RouteTrace['ranked_candidates'][number]
  rank: number
  selected: boolean
  reason: 'selected' | 'fallback' | 'ranked'
}) {
  const { t } = useI18n()
  const [scoreExpanded, setScoreExpanded] = useState(false)
  return (
    <div className="flex justify-between gap-3 border-t px-2 py-2 text-xs first:border-t-0" style={lineStyle}>
      <div className="min-w-0 flex-1">
        <span className="flex min-w-0 items-center gap-1.5" style={{ color: 'var(--cp-text)' }}>
          <span className="aic-num shrink-0" style={{ color: 'var(--cp-muted)' }}>#{rank}</span>
          <ExactModelLabel exactModel={candidate.exact_model} className="min-w-0 truncate [overflow-wrap:normal]" />
        </span>
        <span className="aic-num mt-0.5 block" style={{ color: 'var(--cp-muted)' }}>
          {candidateWeightSummary(candidate, t)}
        </span>
        {scoreExpanded && (
          <ScoreDetails candidate={candidate} estimatedCost={formatPreCallEstimate(candidate.pricing_snapshot)} />
        )}
      </div>
      <span className="flex shrink-0 flex-col items-end gap-1">
        <ScoreButton
          score={candidate.final_score}
          expanded={scoreExpanded}
          onClick={() => setScoreExpanded((value) => !value)}
        />
        <span className="inline-flex items-center gap-1.5" style={{ color: selected ? 'var(--cp-text)' : 'var(--cp-muted)' }}>
          {selected && <span className="aic-dot" data-tone="accent" />}
          {candidateReasonLabel(reason, t)}
        </span>
      </span>
    </div>
  )
}

function ScoreButton({
  score,
  expanded,
  title,
  onClick,
}: {
  score?: number
  expanded: boolean
  title?: string
  onClick: () => void
}) {
  const { t } = useI18n()
  return (
    <button
      type="button"
      onClick={(event) => {
        event.stopPropagation()
        onClick()
      }}
      className="aic-btn aic-btn-ghost -mr-2 !min-h-7 !gap-1 !px-2 !text-xs max-md:!min-h-10"
      data-size="sm"
      title={title}
      aria-expanded={expanded}
    >
      <span>{t('aiCenter.routing.score', 'Score')}:</span> <span className="aic-num" style={{ color: 'var(--cp-text)' }}>{score != null ? formatPreciseDecimal(score) : '-'}</span>
      {expanded ? <ChevronUp size={12} strokeWidth={1.5} /> : <ChevronDown size={12} strokeWidth={1.5} />}
    </button>
  )
}

function ScoreDetails({
  candidate,
  estimatedCost,
  withTooltip = false,
  tooltip,
}: {
  candidate: RouteTrace['ranked_candidates'][number]
  estimatedCost: string
  withTooltip?: boolean
  tooltip?: string
}) {
  const { t } = useI18n()
  const scoreInputs = candidate.score_inputs
  const rows = [
    [
      t('aiCenter.routing.scoreCost', 'Cost'),
      estimatedCost,
      t('aiCenter.routing.scoreCostHint', 'Estimated pre-call cost for this candidate, shown with currency.'),
    ],
    [
      t('aiCenter.routing.scoreQuality', 'Quality'),
      scoreInputs?.quality,
      t('aiCenter.routing.scoreQualityHint', 'Normalized quality penalty. Lower values mean higher expected model quality.'),
    ],
    [
      t('aiCenter.routing.scorePreference', 'Preference'),
      scoreInputs?.preference,
      t('aiCenter.routing.scorePreferenceHint', 'Normalized routing preference penalty from exact model and provider weights.'),
    ],
    [
      t('aiCenter.routing.scoreCache', 'Cache'),
      scoreInputs?.cache,
      t('aiCenter.routing.scoreCacheHint', 'Normalized cache affinity factor reserved for cache-aware routing.'),
    ],
    [
      t('aiCenter.routing.scoreLocal', 'Local'),
      scoreInputs?.local,
      t('aiCenter.routing.scoreLocalHint', 'Locality penalty. Local runtime is lower; cloud runtime is higher unless the profile ignores locality.'),
    ],
  ] as Array<[string, string | number | undefined, string]>
  return (
    <div className="mt-2 grid grid-cols-2 gap-x-4 gap-y-2 border-t pt-2 sm:grid-cols-5" style={lineStyle} title={withTooltip ? tooltip : undefined}>
      {rows.map(([label, value, hint]) => (
        <div key={label} className="min-w-0">
          <span className="block truncate" style={{ color: 'var(--cp-muted)' }} title={withTooltip ? hint : undefined}>{label}</span>
          <span className="aic-num block truncate" style={{ color: 'var(--cp-text)' }}>
            {typeof value === 'number' ? formatPreciseDecimal(value) : value ?? '-'}
          </span>
        </div>
      ))}
    </div>
  )
}

function TraceFilteredCandidateRow({ candidate }: { candidate: RouteTrace['filtered_candidates'][number] }) {
  const { t } = useI18n()
  return (
    <div className="flex justify-between gap-3 border-t px-2 py-2 text-xs first:border-t-0" style={lineStyle}>
      <span className="min-w-0">
        <ExactModelLabel exactModel={candidate.exact_model} className="block" />
        <span className="mt-0.5 block" style={{ color: 'var(--cp-muted)' }}>{candidate.reason}</span>
      </span>
      <span className="shrink-0" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.routing.candidateFiltered', 'Filtered')}</span>
    </div>
  )
}

function TraceAuditSkeletonRows() {
  return (
    <>
      {[0, 1].map((index) => (
        <div key={index} className="flex animate-pulse flex-col gap-3 border-t px-4 py-4 first:border-t-0 md:px-5" style={lineStyle}>
          <div className="h-4 w-1/2 rounded" style={{ background: 'var(--aic-track)' }} />
          <div className="h-3 w-3/4 rounded" style={{ background: 'var(--aic-track)' }} />
          <div className="h-3 w-2/3 rounded" style={{ background: 'var(--aic-track)' }} />
          <div className="h-12 rounded-lg" style={{ background: 'var(--aic-track)' }} />
        </div>
      ))}
    </>
  )
}

function traceFilterOptions(traces: RouteTrace[]): Record<keyof TraceFilters, Array<[string, string]>> {
  return {
    apiType: uniqueTraceOptions(traces.map((trace) => trace.api_type)),
    provider: uniqueTraceOptions(traces.map((trace) => trace.selected_provider_instance_name)),
    model: uniqueTraceOptions(traces.flatMap((trace) => [trace.requested_model, trace.selected_exact_model])),
    profile: uniqueTraceOptions(traces.map((trace) => trace.scheduler_profile)),
  }
}

function traceLogicalPath(trace: RouteTrace): string | null {
  return trace.resolved_logical_path ?? (trace.requested_model_type === 'logical' ? trace.requested_model : null)
}

function uniqueTraceOptions(values: Array<string | undefined>): Array<[string, string]> {
  return Array.from(new Set(values.filter((value): value is string => Boolean(value))))
    .sort((left, right) => left.localeCompare(right))
    .map((value) => [value, value])
}

function formatCostAmount(amount: number): string {
  if (amount === 0) return '0.0'
  const abs = Math.abs(amount)
  if (abs < 0.0001) return amount < 0 ? '-<0.0001' : '<0.0001'
  if (abs < 0.01) return amount.toFixed(4)
  return amount.toFixed(2)
}

function formatPreCallEstimate(snapshot: RouteTrace['pricing_snapshot']): string {
  if (snapshot?.estimated_cost == null || !snapshot.currency) return '-'
  const amount = formatCostAmount(snapshot.estimated_cost)
  if (snapshot.currency !== 'USD') return `${amount} ${snapshot.currency}`
  return amount.startsWith('-') ? `-$${amount.slice(1)}` : `$${amount}`
}

function TraceTimeRangeFilter({
  label,
  value,
  options,
  customStartDate,
  customEndDate,
  customStartLabel,
  customEndLabel,
  onChange,
  onCustomStartDateChange,
  onCustomEndDateChange,
}: {
  label: string
  value: TimeRangeFilter
  options: Array<[TimeRangeFilter, string]>
  customStartDate: string
  customEndDate: string
  customStartLabel: string
  customEndLabel: string
  onChange: (value: TimeRangeFilter) => void
  onCustomStartDateChange: (value: string) => void
  onCustomEndDateChange: (value: string) => void
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1 text-xs" style={{ color: 'var(--cp-muted)' }}>
      <span className="truncate" title={label}>{label}</span>
      <select
        value={value}
        onChange={(event) => onChange(event.target.value as TimeRangeFilter)}
        className="aic-field w-full max-md:!min-h-10"
      >
        {options.map(([optionValue, optionLabel]) => (
          <option key={optionValue} value={optionValue}>{optionLabel}</option>
        ))}
      </select>
      {value === 'custom' && (
        <div className="grid grid-cols-2 gap-2">
          <input
            type="date"
            value={customStartDate}
            onChange={(event) => onCustomStartDateChange(event.target.value)}
            aria-label={customStartLabel}
            className="aic-field aic-num w-full max-md:!min-h-10"
          />
          <input
            type="date"
            value={customEndDate}
            onChange={(event) => onCustomEndDateChange(event.target.value)}
            aria-label={customEndLabel}
            className="aic-field aic-num w-full max-md:!min-h-10"
          />
        </div>
      )}
    </label>
  )
}

function TraceSelectFilter({
  label,
  value,
  options,
  allValue = '',
  onChange,
}: {
  label: string
  value: string
  options: Array<[string, string]>
  allValue?: string
  onChange: (value: string) => void
}) {
  const { t } = useI18n()
  return (
    <label className="flex min-w-0 flex-col gap-1 text-xs" style={{ color: 'var(--cp-muted)' }}>
      <span className="truncate" title={label}>{label}</span>
      <select
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="aic-field w-full max-md:!min-h-10"
      >
        <option value={allValue}>{t('common.all', 'All')}</option>
        {options
          .filter(([optionValue]) => optionValue !== allValue)
          .map(([optionValue, optionLabel]) => (
            <option key={optionValue} value={optionValue}>{optionLabel}</option>
          ))}
      </select>
    </label>
  )
}

function selectedTraceCandidate(trace: RouteTrace): RouteTrace['ranked_candidates'][number] | undefined {
  return trace.ranked_candidates.find((candidate) => candidate.selected)
    ?? trace.ranked_candidates.find((candidate) => candidate.exact_model === trace.selected_exact_model)
}

function traceStatus(trace: RouteTrace): 'selected' | 'fallback' | 'failed' {
  if (trace.outcome === 'failed' || trace.outcome === 'cancelled') return 'failed'
  if (!trace.selected_exact_model) return 'failed'
  return trace.fallback ? 'fallback' : 'selected'
}

function rankedCandidateRank(trace: RouteTrace, candidate: RouteTrace['ranked_candidates'][number], fallbackIndex: number): number {
  const index = trace.ranked_candidates.findIndex((item) => item.exact_model === candidate.exact_model)
  return (index >= 0 ? index : fallbackIndex) + 1
}

function traceEmptyStateKind(
  loadedCount: number,
  visibleCount: number,
  error: 'initial' | 'more' | null,
  hasSearch: boolean,
  outcomeFilter: TraceOutcomeFilter,
): TraceEmptyStateKind {
  if (loadedCount === 0 && error === 'initial') return 'load-failed'
  if (loadedCount === 0 && (hasSearch || outcomeFilter !== 'all')) return 'no-matches'
  if (loadedCount === 0) return 'none-yet'
  if (visibleCount === 0 && (hasSearch || outcomeFilter !== 'all')) return 'no-matches'
  return 'no-matches'
}

function traceEmptyStateLabel(kind: TraceEmptyStateKind, t: TFn): string {
  if (kind === 'load-failed') return t('aiCenter.routing.traceLoadFailed', 'Could not load route traces')
  if (kind === 'none-yet') return t('aiCenter.routing.traceNoneYet', 'No route traces yet')
  return t('aiCenter.routing.traceNoMatches', 'No traces match the current filters')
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

function formatTraceTime(createdAtMs: number, locale: string): string {
  const date = new Date(createdAtMs)
  if (Number.isNaN(date.getTime())) return ''
  return date.toLocaleString(locale)
}

function formatTraceDuration(trace: RouteTrace): string {
  const value = trace.duration_ms ?? trace.latency_ms
  if (value == null) return ''
  return `${value}ms`
}

function traceStatusLabel(status: 'selected' | 'fallback' | 'failed', t: TFn): string {
  if (status === 'selected') return t('aiCenter.routing.traceStatusSelected', 'Selected')
  if (status === 'fallback') return t('aiCenter.routing.traceStatusFallback', 'Fallback')
  return t('aiCenter.routing.traceStatusFailed', 'Failed')
}

function candidateReasonLabel(reason: 'selected' | 'fallback' | 'ranked', t: TFn): string {
  if (reason === 'selected') return t('aiCenter.routing.candidateSelected', 'Selected')
  if (reason === 'fallback') return t('aiCenter.routing.candidateFallback', 'Fallback')
  return t('aiCenter.routing.candidateRanked', 'Ranked')
}

function weightEffectLabel(effect: string, t: TFn): string {
  if (effect === 'boost') return t('aiCenter.routing.weightEffectBoost', 'boost')
  if (effect === 'down') return t('aiCenter.routing.weightEffectDown', 'down')
  if (effect === 'neutral') return t('aiCenter.routing.weightEffectNeutral', 'neutral')
  return effect
}

function candidateWeightSummary(candidate: RouteTrace['ranked_candidates'][number], t: TFn): string {
  const inputs = candidate.preference_score_inputs
  const exact = inputs?.exact_model_weight ?? candidate.exact_model_weight ?? 1
  const provider = inputs?.provider_weight ?? candidate.provider_weight ?? 1
  const combined = inputs?.combined_weight ?? exact * provider
  const providerEffect = inputs?.provider_weight_effect ?? weightEffect(provider)
  return t('aiCenter.routing.weightSummary', 'Model weight {{exact}} · Provider weight {{provider}} ({{effect}}) · Combined {{combined}}', {
    exact: formatWeight(exact),
    provider: formatWeight(provider),
    effect: weightEffectLabel(providerEffect, t),
    combined: formatWeight(combined),
  })
}

function weightEffect(weight: number): string {
  if (weight > 1) return 'boost'
  if (weight < 1) return 'down'
  return 'neutral'
}

function formatWeight(weight: number): string {
  return weight.toFixed(2).replace(/\.?0+$/, '')
}

function formatPreciseDecimal(value: number): string {
  if (value === 0) return '0.0'
  const abs = Math.abs(value)
  if (abs < 0.0001) return value < 0 ? '>-0.0001' : '<0.0001'
  if (abs < 0.01) return value.toFixed(4)
  return value.toFixed(2)
}
