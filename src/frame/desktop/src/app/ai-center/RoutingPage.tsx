import { useCallback, useMemo, useState, useSyncExternalStore } from 'react'
import useSWR from 'swr'
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Crown,
  RefreshCw,
  RotateCcw,
  Search,
  SlidersHorizontal,
  Trash2,
} from 'lucide-react'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { useViewerIsAdmin } from '../settings/hooks/use-viewer-is-admin'
import { useFormFactor } from '../../models/DesktopUIDataModel'
import { useMobileBackHandler, useMobileHeader, useWindowMenu } from '../../desktop/windows/MobileNavContext'
import { useAICCStore } from './hooks/use-aicc-store'
import { useInvalidateUsecases, useRoutingApi, useUsecaseTable } from './hooks/use-routing-api'
import { FALLBACK_LLM, USECASES } from './datamodel/usecases'
import { UsecaseEditPanel } from './components/usecases/UsecaseEditPanel'
import { useSourceLabel } from './components/usecases/usecase-labels'
import { LongField } from './components/shared/LongField'
import { ExactModelLabel } from './components/policy/PolicyWidgets'
import { CommandLabel, KindIcon } from './components/routing/RoutingKind'
import { RouteTraceAuditPanel } from './components/usage/RouteTraceAuditPanel'
import {
  candidateTree,
  commandStatus,
  commandSubject,
  commandValue,
  findCommand,
  isExactTarget,
  kindLabel,
  modelOfExact,
  namespaceOf,
  providerOfExact,
  targetBase,
  upsertCommand,
  winReason,
  type CandidateTreeNode,
  type DirectoryKind,
  type ExpansionState,
  type RoutePreview,
  type RoutingCommand,
  type RoutingDirectory,
  type RoutingWorkspace,
} from './datamodel/routing'

type Translate = ReturnType<typeof useI18n>['t']
type ListFilter = 'all' | 'available' | 'spec' | 'task'
type DetailMode = 'candidates' | 'weights'

const surface = { background: 'var(--cp-surface)', border: '1px solid var(--aic-line)' }
const muted = { color: 'var(--cp-muted)' }

function sourceLabel(source: string, t: Translate): string {
  return t(`aiCenter.routing.source.${source}`, source)
}

function stateLabel(state: ExpansionState, t: Translate): string {
  return t(`aiCenter.routing.state.${state}`, state)
}

export function RoutingPage({ view, groupNames }: { view: string; groupNames: Record<string, string> }) {
  const { t } = useI18n()
  const store = useAICCStore()
  const version = useSyncExternalStore(store.subscribe, store.getSnapshotVersion)
  const isMobile = useFormFactor() === 'mobile'
  const isAdmin = useViewerIsAdmin() === true
  const { data, error, isLoading, isValidating, mutate } = useSWR(
    ['aicc-routing-workspace', store, view, version],
    () => store.fetchRoutingWorkspace(view),
    { refreshInterval: 30000, keepPreviousData: true },
  )
  const canEditWeights = isAdmin && view === 'zone'
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<ListFilter>('task')
  const [selectedPath, setSelectedPath] = useState<string | null>(null)
  const [saveError, setSaveError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)

  const directories = useMemo(() => data?.directories ?? [], [data])
  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase()
    return directories
      .filter((directory) => {
        if (filter === 'available' && !directory.available) return false
        if (filter === 'spec' && directory.kind !== 'spec') return false
        if (filter === 'task' && directory.kind !== 'task') return false
        if (!needle) return true
        return [directory.path, directory.selectedExactModel ?? '', ...directory.items.map((item) => item.target)]
          .some((value) => value.toLowerCase().includes(needle))
      })
      .sort((left, right) => Number(right.available) - Number(left.available) || left.path.localeCompare(right.path))
  }, [directories, filter, query])
  const selected = directories.find((directory) => directory.path === selectedPath)
    ?? (isMobile ? undefined : visible[0])
  // A phone shows a directory as its own page: the path and Back are the title row's; Refresh is in its menu.
  const mobileDetail = isMobile && selected !== undefined
  const closeDetail = useCallback(() => setSelectedPath(null), [])
  useMobileHeader(mobileDetail ? { title: selected.path, second_row: null } : null)
  useMobileBackHandler(mobileDetail ? closeDetail : null)
  useWindowMenu(isMobile ? [{ id: 'refresh', icon: 'refresh', label: t('aiCenter.routing.refresh', 'Refresh routing') }] : [], () => { void mutate() })

  const saveCommands = async (commands: RoutingCommand[]) => {
    if (!data || !canEditWeights) return
    setSaving(true)
    setSaveError(null)
    try {
      await store.saveRoutingCommands(commands, data.settingsRevision)
      await mutate()
    } catch (cause) {
      setSaveError(cause instanceof Error ? cause.message : String(cause))
      await mutate()
    } finally {
      setSaving(false)
    }
  }

  const header = (
    <header className="flex items-start justify-between gap-3">
      <div className="min-w-0">
        <h3 className="aic-section-title !text-base">{t('aiCenter.routing.title', 'Routing details')}</h3>
        <p className="mt-1 max-w-3xl text-[13px] leading-5" style={muted}>
          {t('aiCenter.routing.subtitle', 'Inspect the model selected for each directory in this profile and how its candidates were evaluated.')}
        </p>
      </div>
      {!isMobile && (
        <button
          type="button"
          onClick={() => void mutate()}
          disabled={isValidating}
          aria-label={t('aiCenter.routing.refresh', 'Refresh routing')}
          title={t('aiCenter.routing.refresh', 'Refresh routing')}
          className="aic-icon-btn"
        >
          {isValidating ? <LoadingOrb size={16} decorative /> : <RefreshCw size={16} strokeWidth={1.5} />}
        </button>
      )}
    </header>
  )

  if (error && !data) {
    return (
      <div className="flex flex-col gap-4">
        {header}
        <div role="alert" className="flex flex-wrap items-center justify-between gap-2 rounded-lg p-3 text-sm" style={{ ...surface, color: 'var(--aic-ink-error)' }}>
          {t('aiCenter.routing.loadFailed', 'Could not load the routing directory.')}
          <button type="button" className="min-h-11 px-3 underline" onClick={() => void mutate()}>{t('common.retry', 'Retry')}</button>
        </div>
      </div>
    )
  }
  if (isLoading && !data) {
    return (
      <div className="flex flex-col gap-4">
        {header}
        <div role="status" className="flex items-center justify-center gap-2 py-16 text-sm" style={muted}>
          <LoadingOrb size={20} decorative />{t('aiCenter.routing.loading', 'Loading routing directory…')}
        </div>
      </div>
    )
  }

  const detail = selected && data ? (
    <DirectoryDetail
      key={selected.path}
      view={view}
      groupNames={groupNames}
      directory={selected}
      workspace={data}
      directories={directories}
      saving={saving}
      canEdit={canEditWeights}
      onSave={saveCommands}
      onOpen={(path) => setSelectedPath(path)}
    />
  ) : null

  return (
    <div className="flex min-w-0 flex-col gap-4" style={{ color: 'var(--cp-text)' }}>
      {mobileDetail ? null : header}
      {saveError && (
        <div role="alert" className="flex items-start gap-2 rounded-lg p-3 text-sm" style={{ ...surface, color: 'var(--aic-ink-error)' }}>
          <AlertTriangle size={16} className="mt-0.5 shrink-0" />
          <span className="min-w-0 break-words">{t('aiCenter.routing.saveFailed', 'Saving the adjustment failed: {{error}}', { error: saveError })}</span>
        </div>
      )}
      {data && canEditWeights && !mobileDetail && <AdjustmentsPanel workspace={data} saving={saving} canEdit={canEditWeights} onSave={saveCommands} onOpen={setSelectedPath} />}
      {mobileDetail ? detail : (
        <div className={isMobile ? 'flex flex-col gap-4' : 'grid grid-cols-[minmax(260px,340px)_minmax(0,1fr)] items-start gap-4'}>
          <DirectoryList
            directories={visible}
            total={directories.length}
            query={query}
            filter={filter}
            selectedPath={selected?.path}
            onQuery={setQuery}
            onFilter={setFilter}
            onSelect={setSelectedPath}
          />
          {!isMobile && (detail ?? (
            <div className="aic-card p-8 text-center text-sm" style={muted}>
              {t('aiCenter.routing.selectDirectory', 'Select a directory to inspect its routing.')}
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

function DirectoryList({
  directories,
  total,
  query,
  filter,
  selectedPath,
  onQuery,
  onFilter,
  onSelect,
}: {
  directories: RoutingDirectory[]
  total: number
  query: string
  filter: ListFilter
  selectedPath?: string
  onQuery: (value: string) => void
  onFilter: (value: ListFilter) => void
  onSelect: (path: string) => void
}) {
  const { t } = useI18n()
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set())
  const groups = useMemo(() => {
    const map = new Map<string, RoutingDirectory[]>()
    for (const directory of directories) {
      const namespace = namespaceOf(directory.path)
      map.set(namespace, [...(map.get(namespace) ?? []), directory])
    }
    return [...map.entries()].sort(([left], [right]) => (left === 'llm' ? -1 : right === 'llm' ? 1 : left.localeCompare(right)))
  }, [directories])
  const filters: [ListFilter, string][] = [
    ['task', t('aiCenter.routing.filter.task', 'Use cases')],
    ['available', t('aiCenter.routing.filter.available', 'Available')],
    ['spec', t('aiCenter.routing.filter.spec', 'Specifications')],
    ['all', t('aiCenter.routing.filter.all', 'All')],
  ]

  return (
    <section className="aic-card flex min-w-0 flex-col overflow-hidden md:sticky md:top-4 md:max-h-[calc(100dvh-8rem)]" aria-label={t('aiCenter.routing.directories', 'Directories')}>
      <div className="flex flex-col gap-2 p-3" style={{ borderBottom: '1px solid var(--aic-line)' }}>
        <label className="flex min-h-9 items-center gap-2 rounded-lg px-3" style={{ background: 'var(--cp-surface)', border: '1px solid var(--aic-line)' }}>
          <Search size={14} strokeWidth={1.5} style={muted} />
          <input
            value={query}
            onChange={(event) => onQuery(event.target.value)}
            placeholder={t('aiCenter.routing.search', 'Search directory or model')}
            aria-label={t('aiCenter.routing.search', 'Search directory or model')}
            className="min-w-0 flex-1 bg-transparent py-2 text-sm outline-none"
            style={{ color: 'var(--cp-text)' }}
          />
        </label>
        <div role="radiogroup" aria-label={t('aiCenter.routing.filterLabel', 'Directory filter')} className="aic-seg !grid grid-cols-4">
          {filters.map(([value, label]) => (
            <button
              key={value}
              type="button"
              role="radio"
              aria-checked={filter === value}
              onClick={() => onFilter(value)}
              className="truncate !px-1 !text-xs"
            >
              {label}
            </button>
          ))}
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2 text-xs" style={muted}>
          <span>{t('aiCenter.routing.listCount', '{{count}} of {{total}} directories', { count: directories.length, total })}</span>
          <span className="flex items-center gap-2">
            {(['task', 'family', 'spec'] as DirectoryKind[]).map((kind) => (
              <span key={kind} className="inline-flex items-center gap-1">
                <KindIcon kind={kind} size={12} />{kindLabel(kind, t)}
              </span>
            ))}
          </span>
        </div>
      </div>
      <div className="min-h-0 overflow-y-auto p-2">
        {groups.length === 0 && (
          <p className="px-2 py-8 text-center text-sm" style={muted}>{t('aiCenter.routing.noMatches', 'No directory matches the current filter.')}</p>
        )}
        {groups.map(([namespace, entries]) => {
          const isCollapsed = collapsed.has(namespace)
          return (
            <div key={namespace} className="mb-1">
              <button
                type="button"
                aria-expanded={!isCollapsed}
                onClick={() => setCollapsed((current) => {
                  const next = new Set(current)
                  if (next.has(namespace)) next.delete(namespace)
                  else next.add(namespace)
                  return next
                })}
                className="flex min-h-8 w-full items-center gap-1.5 rounded-md px-2 text-left text-xs transition-colors hover:bg-[color:var(--aic-hover)]"
                style={muted}
              >
                {isCollapsed ? <ChevronRight size={13} strokeWidth={1.5} /> : <ChevronDown size={13} strokeWidth={1.5} />}
                <span className="aic-id">{namespace}</span>
                <span className="aic-num ml-auto">{entries.length}</span>
              </button>
              {!isCollapsed && entries.map((directory) => {
                const active = directory.path === selectedPath
                return (
                  <button
                    key={directory.path}
                    type="button"
                    data-testid="routing-directory"
                    data-path={directory.path}
                    data-kind={directory.kind}
                    data-available={directory.available}
                    onClick={() => onSelect(directory.path)}
                    aria-current={active}
                    className="flex min-h-11 w-full min-w-0 items-center gap-2 rounded-lg px-2 py-1.5 text-left transition-colors hover:bg-[color:var(--aic-hover)]"
                    style={{
                      background: active ? 'var(--aic-press)' : undefined,
                      opacity: directory.available ? 1 : 0.6,
                    }}
                  >
                    <KindIcon kind={directory.kind} size={13} />
                    <span className="min-w-0 flex-1">
                      <span className="aic-id block truncate text-xs" style={{ color: 'var(--cp-text)' }}>{directory.path}</span>
                      <span className="block truncate text-xs" style={muted}>
                        {directory.selectedExactModel ?? t('aiCenter.routing.unavailable', 'Unavailable')}
                      </span>
                    </span>
                    <span
                      className="aic-dot"
                      data-tone={directory.available ? 'ok' : 'muted'}
                      title={directory.available ? t('aiCenter.routing.available', 'Available') : t('aiCenter.routing.unavailable', 'Unavailable')}
                    />
                  </button>
                )
              })}
            </div>
          )
        })}
      </div>
    </section>
  )
}

function DirectoryDetail({
  groupNames,
  view,
  directory,
  workspace,
  directories,
  saving,
  canEdit,
  onSave,
  onOpen,
}: {
  groupNames: Record<string, string>
  view: string
  directory: RoutingDirectory
  workspace: RoutingWorkspace
  directories: RoutingDirectory[]
  saving: boolean
  canEdit: boolean
  onSave: (commands: RoutingCommand[]) => Promise<void>
  onOpen: (path: string) => void
}) {
  const { t } = useI18n()
  const store = useAICCStore()
  const api = useRoutingApi()
  const invalidate = useInvalidateUsecases()
  const [edit, setEdit] = useState(false)
  const [notice, setNotice] = useState<'saved' | 'conflict' | null>(null)
  const isUsecase = directory.path === FALLBACK_LLM || (USECASES as readonly string[]).includes(directory.path)
  const { data: table, error: editError, mutate: reloadTable } = useUsecaseTable(edit ? view : null)
  const row = table?.view === view ? table.rows.find((item) => item.usecase === directory.path) : undefined
  const [tab, setTab] = useState<'route' | 'traces'>('route')
  const [mode, setMode] = useState<DetailMode>('candidates')
  const [showSkipped, setShowSkipped] = useState(false)
  const { data: preview, error, isLoading } = useSWR(
    ['aicc-routing-preview', store, view, directory.path, workspace.settingsRevision, workspace.directories],
    () => store.previewRoute(directory.path, view),
    { keepPreviousData: false },
  )
  const kinds = useMemo(() => new Map(directories.map((entry) => [entry.path, entry.kind])), [directories])

  return (
    <section className="flex min-w-0 flex-col gap-4" aria-label={directory.path}>
      <WinnerHeader directory={directory} preview={preview} loading={isLoading} error={error} groupNames={groupNames} />
      {isUsecase && !view.startsWith('app:') && (
        <button type="button" onClick={() => { setNotice(null); setEdit(true) }} data-testid="routing-edit-usecase" className="aic-btn self-start">
          {t('aiCenter.routing.editUsecase', 'Edit usecase')}
        </button>
      )}
      {edit && !row && (editError ? (
        <div role="alert" className="text-sm" style={{ color: 'var(--aic-ink-error)' }}>
          {t('aiCenter.usecases.loadFailed', 'Could not load the usecase table: {{error}}', { error: String(editError) })}
          <button type="button" className="min-h-10 px-3 underline" onClick={() => void reloadTable()}>{t('common.retry', 'Retry')}</button>
        </div>
      ) : <p role="status" className="text-sm" style={muted}>{t('aiCenter.usecases.loading', 'Loading usecases…')}</p>)}
      {edit && table && row && (
        <UsecaseEditPanel key={`${view}:${row.usecase}:${table.revision}:${table.settings_revision}`}
          api={api} row={row} table={table} view={view} groupNames={groupNames} notice={notice}
          onSaved={(kind) => { setNotice(kind); void invalidate() }}
          onClose={() => setEdit(false)} />
      )}
      {(view === 'zone' || view === 'self') && <div className="aic-tabs" role="tablist">
        {([
          ['route', t('aiCenter.routing.tab.route', 'Routing details')],
          ['traces', t('aiCenter.routing.tab.traces', 'Recent traces')],
        ] as const).map(([value, label]) => (
          <button
            key={value}
            type="button"
            role="tab"
            aria-selected={tab === value}
            onClick={() => setTab(value)}
          >
            {label}
          </button>
        ))}
      </div>}
      {tab === 'traces' ? (
        <RouteTraceAuditPanel
          compact={false}
          logicalPathFilter={directory.path}
          activeTraceId={null}
          onTraceSelect={() => undefined}
          onClearLogicalPathFilter={() => undefined}
        />
      ) : (
        <section className="aic-card flex flex-col gap-3 p-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="aic-section-title">
              {mode === 'candidates'
                ? t('aiCenter.routing.candidatesTitle', 'Candidates by path')
                : t('aiCenter.routing.itemsTitle', 'Items in this directory')}
            </h3>
            <div className="flex items-center gap-2">
              {mode === 'candidates' && preview?.expansion.length !== 0 && (
                <label className="flex min-h-8 cursor-pointer items-center gap-1.5 text-xs" style={muted}>
                  <input type="checkbox" checked={showSkipped} onChange={(event) => setShowSkipped(event.target.checked)} style={{ accentColor: 'var(--cp-accent)' }} />
                  {t('aiCenter.routing.showSkipped', 'Show skipped items')}
                </label>
              )}
              <button
                type="button"
                aria-pressed={mode === 'weights'}
                onClick={() => setMode(mode === 'weights' ? 'candidates' : 'weights')}
                className="aic-btn"
                data-size="sm"
                style={mode === 'weights' ? { background: 'var(--aic-selected)', borderColor: 'transparent' } : undefined}
              >
                <SlidersHorizontal size={13} strokeWidth={1.5} />
                {t('aiCenter.routing.directoryWeights', 'Directory weights')}
              </button>
            </div>
          </div>
          {mode === 'weights' ? (
            <ItemsEditor directory={directory} workspace={workspace} preview={preview} kinds={kinds} saving={saving} canEdit={canEdit} onSave={onSave} onOpen={onOpen} />
          ) : preview ? (
            <CandidateTreeView preview={preview} kinds={kinds} showSkipped={showSkipped} onOpen={onOpen} />
          ) : (
            <div className="flex items-center gap-2 py-6 text-sm" style={muted}>
              <LoadingOrb size={16} decorative />{t('aiCenter.routing.previewLoading', 'Resolving route…')}
            </div>
          )}
        </section>
      )}
    </section>
  )
}

function WinnerHeader({
  directory,
  preview,
  loading,
  error,
  groupNames,
}: {
  groupNames: Record<string, string>
  directory: RoutingDirectory
  preview?: RoutePreview
  loading: boolean
  error: unknown
}) {
  const { t } = useI18n()
  const sourceLabel = useSourceLabel(groupNames)
  const winner = preview ? preview.selectedExactModel : directory.selectedExactModel
  const tree = preview ? candidateTree(preview) : undefined
  const winningPath: string[] = []
  let level = tree?.nodes
  while (level) {
    const next: CandidateTreeNode | undefined = level.find((node) => node.winning)
    if (!next) break
    winningPath.push(isExactTarget(next.item.target) ? next.item.target : next.item.name)
    level = next.children
  }
  const profile = preview?.schedulerProfile ?? directory.profile

  return (
    <section className="aic-card p-5" data-testid="routing-winner">
      <div className="flex flex-wrap items-center gap-2">
        <KindIcon kind={directory.kind} />
        <span className="aic-tag">
          {kindLabel(directory.kind, t)}
        </span>
        <LongField value={directory.path} className="text-sm font-medium" mono />
        <span className="ml-auto text-xs" style={muted}>
          {[directory.apiType, profile && t(`aiCenter.routing.profile.${profile}`, profile)].filter(Boolean).join(' · ')}
        </span>
      </div>
      <div className="aic-inset mt-4 p-4">
        {winner ? (
          <>
            <div className="flex items-center gap-2 text-xs" style={muted}>
              <span className="aic-dot" data-tone="accent" />{t('aiCenter.routing.winner', 'Current winner')}
            </div>
            <div className="mt-1 flex flex-wrap items-baseline gap-x-2">
              <span className="aic-id text-base font-medium" data-testid="routing-winner-model">{modelOfExact(winner)}</span>
              <span className="aic-id text-xs" style={muted}>@{providerOfExact(winner)}</span>
            </div>
            {winningPath.length > 0 && (
              <p className="aic-id mt-1 text-xs" style={muted}>{[directory.path, ...winningPath].join(' → ')}</p>
            )}
            <p className="mt-2 text-sm leading-6" data-testid="routing-winner-reason">
              {preview ? winReasonText(preview, t, sourceLabel) : t('aiCenter.routing.previewLoading', 'Resolving route…')}
            </p>
          </>
        ) : (
          <div className="flex items-start gap-2 text-sm">
            {loading ? <LoadingOrb size={16} decorative className="mt-0.5" /> : <AlertTriangle size={16} className="mt-0.5 shrink-0" style={{ color: 'var(--aic-ink-warn)' }} />}
            <div className="min-w-0">
              <p className="font-medium">{loading ? t('aiCenter.routing.previewLoading', 'Resolving route…') : t('aiCenter.routing.noWinner', 'No model can serve this directory right now')}</p>
              {!loading && (preview?.error ?? directory.error ?? (error ? String(error) : undefined)) && (
                <p className="mt-1 break-words font-mono text-xs" style={muted}>{preview?.error ?? directory.error ?? String(error)}</p>
              )}
            </div>
          </div>
        )}
      </div>
    </section>
  )
}

function winReasonText(preview: RoutePreview, t: Translate, sourceLabel: (source: string) => string): string {
  const reason = winReason(preview)
  const count = preview.ranked.length
  const profile = t(`aiCenter.routing.profile.${preview.schedulerProfile ?? 'balanced'}`, preview.schedulerProfile ?? 'balanced')
  if (preview.usecaseSource && preview.usecaseSource !== 'default' && !preview.fallback) {
    return t('aiCenter.routing.reason.usecaseTable', 'The usecase table chose this model ({{source}}).', { source: sourceLabel(preview.usecaseSource) })
  }
  const fallback = preview.fallback?.kind === 'coverage'
    ? `${t('aiCenter.routing.reason.coverage', '{{usecase}} has no model of its own, so the fallback LLM ({{target}}) was routed instead.', { usecase: preview.fallback.from, target: preview.fallback.to })} `
    : ''
  switch (reason.code) {
    case 'only_candidate':
      return fallback + t('aiCenter.routing.reason.only', 'It is the only available candidate left after each level expanded its highest-weight items.')
    case 'best_score':
      return fallback + t('aiCenter.routing.reason.best', 'Best {{factor}} score among {{count}} candidates under the {{profile}} policy; runner-up is {{runnerUp}}.', {
        factor: t(`aiCenter.routing.score.${reason.factor}`, reason.factor),
        count,
        profile,
        runnerUp: reason.runnerUp,
      })
    case 'default_order':
      return fallback + t('aiCenter.routing.reason.order', 'Ties with {{runnerUp}} on every policy score under {{profile}}; it wins by default order.', {
        runnerUp: reason.runnerUp,
        profile,
      })
    default:
      return fallback
  }
}

function CandidateTreeView({
  preview,
  kinds,
  showSkipped,
  onOpen,
}: {
  preview: RoutePreview
  kinds: Map<string, DirectoryKind>
  showSkipped: boolean
  onOpen: (path: string) => void
}) {
  const { t } = useI18n()
  const { root, nodes } = candidateTree(preview)
  if (!root && preview.selectedExactModel && preview.usecaseSource && preview.usecaseSource !== 'default') {
    return <p className="break-all rounded-lg px-3 py-2 font-mono text-xs" style={{ background: 'var(--cp-bg)' }}>
      {[preview.path, ...(preview.fallback?.kind === 'coverage' ? [preview.fallback.to] : []), preview.selectedExactModel].join(' → ')}
    </p>
  }
  if (!root) {
    return <p className="py-4 text-sm" style={muted}>{t('aiCenter.routing.noExpansion', 'No expansion record is available for this directory.')}</p>
  }
  return (
    <div className="flex flex-col gap-1" data-testid="routing-candidate-tree">
      <TreeLevel nodes={nodes} kinds={kinds} depth={0} showSkipped={showSkipped} onOpen={onOpen} />
      {preview.ranked.length > 0 && (
        <p className="mt-2 text-xs" style={muted}>
          {t('aiCenter.routing.stageTwoHint', 'Candidates reached above are compared together by the {{profile}} policy; lower score wins, ties keep default order.', {
            profile: t(`aiCenter.routing.profile.${preview.schedulerProfile ?? 'balanced'}`, preview.schedulerProfile ?? 'balanced'),
          })}
        </p>
      )}
    </div>
  )
}

function TreeLevel({
  nodes,
  kinds,
  depth,
  showSkipped,
  onOpen,
}: {
  nodes: CandidateTreeNode[]
  kinds: Map<string, DirectoryKind>
  depth: number
  showSkipped: boolean
  onOpen: (path: string) => void
}) {
  const { t } = useI18n()
  const shown = showSkipped ? nodes : nodes.filter((node) => node.item.state === 'expanded')
  const hidden = nodes.length - shown.length
  return (
    <div className="flex flex-col gap-1" style={{ paddingLeft: depth ? 14 : 0, borderLeft: depth ? '1px dashed var(--aic-line)' : undefined, marginLeft: depth ? 12 : 0 }}>
      {shown.map((node) => (
        <div key={node.key} className="flex flex-col gap-1">
          <TreeRow node={node} kind={kinds.get(targetBase(node.item.target))} onOpen={onOpen} />
          {node.children.length > 0 && (
            <TreeLevel nodes={node.children} kinds={kinds} depth={depth + 1} showSkipped={showSkipped} onOpen={onOpen} />
          )}
        </div>
      ))}
      {hidden > 0 && (
        <p className="px-2 text-xs" style={muted}>{t('aiCenter.routing.skippedCount', '+{{count}} lower-weight or unavailable items not expanded', { count: hidden })}</p>
      )}
    </div>
  )
}

function TreeRow({ node, kind, onOpen }: { node: CandidateTreeNode; kind?: DirectoryKind; onOpen: (path: string) => void }) {
  const { t } = useI18n()
  const { item, ranked, filtered } = node
  const leaf = isExactTarget(item.target)
  const stateTone = item.state === 'expanded' ? 'ok' : item.state === 'unavailable' ? 'error' : 'muted'
  return (
    <div
      className="flex min-w-0 flex-wrap items-center gap-2 rounded-lg px-2 py-1.5 text-xs"
      data-testid="routing-tree-row"
      data-target={item.target}
      data-state={item.state}
      style={{
        background: node.winning ? 'var(--aic-selected)' : 'var(--cp-surface-2)',
        opacity: item.state === 'expanded' ? 1 : 0.65,
      }}
    >
      {leaf ? <Crown size={13} strokeWidth={1.5} style={{ color: node.winning ? 'var(--cp-accent)' : 'var(--cp-muted)', flexShrink: 0 }} /> : <KindIcon kind={kind ?? 'directory'} size={11} />}
      {leaf ? (
        <span className="min-w-0"><ExactModelLabel exactModel={item.target} /></span>
      ) : (
        <button type="button" onClick={() => onOpen(targetBase(item.target))} className="aic-id aic-link min-w-0 text-left">
          {item.name === targetBase(item.target) ? item.target : `${item.name} → ${item.target}`}
        </button>
      )}
      <span className="ml-auto inline-flex shrink-0 items-center gap-2">
        <span className="aic-num" style={muted} title={sourceLabel(item.weightSource, t)}>
          {t('aiCenter.routing.weightShort', 'w {{weight}}', { weight: formatWeight(item.weight) })}
          {item.weightSource === 'routing_command' && <span style={{ color: 'var(--cp-text)' }}> *</span>}
        </span>
        <span className="inline-flex items-center gap-1.5" style={muted}>
          <span className="aic-dot" data-tone={stateTone} />{stateLabel(item.state, t)}
        </span>
      </span>
      {leaf && ranked && (
        <span className="w-full pl-5 text-xs" style={muted}>
          {t('aiCenter.routing.candidateScore', 'score {{score}} · default order #{{order}}', { score: ranked.finalScore.toFixed(3), order: ranked.defaultOrder + 1 })}
          {ranked.selected && <strong style={{ color: 'var(--aic-ink-warn)' }}> · {t('aiCenter.routing.selected', 'selected')}</strong>}
        </span>
      )}
      {leaf && filtered && (
        <span className="w-full break-words pl-5 text-xs" style={{ color: 'var(--aic-ink-error)' }}>
          {filtered.reasons.map((reason) => reason.summary).join('; ')}
        </span>
      )}
    </div>
  )
}

function ItemsEditor({
  directory,
  workspace,
  preview,
  kinds,
  saving,
  canEdit,
  onSave,
  onOpen,
}: {
  directory: RoutingDirectory
  workspace: RoutingWorkspace
  preview?: RoutePreview
  kinds: Map<string, DirectoryKind>
  saving: boolean
  canEdit: boolean
  onSave: (commands: RoutingCommand[]) => Promise<void>
  onOpen: (path: string) => void
}) {
  const { t } = useI18n()
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  const step = preview?.expansion.find((entry) => entry.path === directory.path)
  const states = new Map(step?.items.map((item) => [item.name, item.state]) ?? [])
  const maxWeight = Math.max(0, ...directory.items.map((item) => item.weight))
  const commandFor = (item: string): RoutingCommand => ({ kind: 'item_weight', path: directory.path, item, weight: 0 })
  const stale = workspace.status.filter((status) => status.staleReason && status.command.kind === 'item_weight' && status.command.path === directory.path)

  const apply = (item: string, weight: number) => {
    setDrafts((current) => ({ ...current, [item]: '' }))
    void onSave(upsertCommand(workspace.commands, { kind: 'item_weight', path: directory.path, item, weight }))
  }

  if (directory.items.length === 0) {
    return <p className="py-4 text-sm" style={muted}>{t('aiCenter.routing.noItems', 'This directory has no child items.')}</p>
  }
  return (
    <div className="flex flex-col gap-2" data-testid="routing-items-editor">
      <p className="text-xs leading-5" style={muted}>
        {t('aiCenter.routing.manualHint', 'Each level only expands its highest-weight available items. Set a child weight here to change which one wins at this level; the value is saved as a command and re-applied after every tree update.')}
      </p>
      {!canEdit && <p className="text-xs leading-5" data-testid="routing-readonly" style={muted}>{t('aiCenter.routing.adminOnly', 'Administrators can adjust the shared directory weights in the Zone default profile.')}</p>}
      {stale.map((status) => (
        <p key={commandSubject(status.command)} className="flex items-start gap-1.5 text-xs" style={{ color: 'var(--aic-ink-warn)' }}>
          <AlertTriangle size={13} className="mt-0.5 shrink-0" />{status.staleReason}
        </p>
      ))}
      <div className="flex flex-col divide-y" style={{ borderColor: 'var(--aic-line)' }}>
        {directory.items.map((item) => {
          const command = findCommand(workspace.commands, commandFor(item.name))
          const state = states.get(item.name)
          const draft = drafts[item.name] ?? ''
          const parsed = Number(draft)
          const valid = draft.trim() !== '' && Number.isFinite(parsed) && parsed >= 0
          return (
            <div key={item.name} className="flex flex-wrap items-center gap-2 py-2" data-testid="routing-item" data-item={item.name} style={{ borderColor: 'var(--aic-line)' }}>
              <span className="flex min-w-0 flex-1 basis-56 items-center gap-2">
                {isExactTarget(item.target) ? <Crown size={13} style={muted} /> : <KindIcon kind={kinds.get(targetBase(item.target)) ?? 'directory'} size={11} />}
                <span className="min-w-0">
                  {isExactTarget(item.target) ? (
                    <span className="block break-all font-mono text-xs">{item.target}</span>
                  ) : (
                    <button type="button" onClick={() => onOpen(targetBase(item.target))} className="block break-all text-left font-mono text-xs hover:underline" style={{ color: 'var(--cp-accent)' }}>
                      {item.name === targetBase(item.target) ? item.target : `${item.name} → ${item.target}`}
                    </button>
                  )}
                  <span className="block text-xs" style={muted}>
                    {t('aiCenter.routing.itemMeta', 'default {{weight}} · {{source}}', { weight: formatWeight(item.defaultWeight), source: sourceLabel(item.weightSource, t) })}
                    {state && ` · ${stateLabel(state, t)}`}
                  </span>
                </span>
              </span>
              <span className="w-14 text-right font-mono text-sm tabular-nums" style={{ color: item.weight === maxWeight && item.weight > 0 ? 'var(--cp-success)' : 'var(--cp-text)' }}>
                {formatWeight(item.weight)}
              </span>
              {canEdit && <form
                className="flex items-center gap-1"
                onSubmit={(event) => {
                  event.preventDefault()
                  if (valid) apply(item.name, parsed)
                }}
              >
                <input
                  type="number"
                  min={0}
                  step="any"
                  value={draft}
                  placeholder={formatWeight(command ? commandValue(command) : item.weight)}
                  onChange={(event) => setDrafts((current) => ({ ...current, [item.name]: event.target.value }))}
                  aria-label={t('aiCenter.routing.weightInput', 'Weight for {{item}}', { item: item.name })}
                  className="aic-field aic-num !min-h-8 w-20 !px-2 text-xs"
                />
                <button type="submit" disabled={!valid || saving} className="aic-btn" data-size="sm">
                  {t('aiCenter.routing.setWeight', 'Set')}
                </button>
                <button
                  type="button"
                  disabled={saving || (item.weight === maxWeight && directory.items.filter((entry) => entry.weight === maxWeight).length === 1)}
                  onClick={() => apply(item.name, Math.floor(maxWeight) + 1)}
                  className="aic-btn"
                  data-size="sm"
                  title={t('aiCenter.routing.makeWinnerHint', 'Set a weight above every sibling so this item wins at this level')}
                >
                  {t('aiCenter.routing.makeWinner', 'Prefer')}
                </button>
                {command && (
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void onSave(upsertCommand(workspace.commands, command, true))}
                    aria-label={t('aiCenter.routing.resetItem', 'Reset {{item}} to default', { item: item.name })}
                    title={t('aiCenter.routing.resetItem', 'Reset {{item}} to default', { item: item.name })}
                    className="aic-icon-btn !h-8 !w-8"
                  >
                    <RotateCcw size={13} strokeWidth={1.5} />
                  </button>
                )}
              </form>}
            </div>
          )
        })}
      </div>
    </div>
  )
}

function AdjustmentsPanel({
  workspace,
  saving,
  canEdit,
  onSave,
  onOpen,
}: {
  workspace: RoutingWorkspace
  saving: boolean
  canEdit: boolean
  onSave: (commands: RoutingCommand[]) => Promise<void>
  onOpen: (path: string) => void
}) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const staleCount = workspace.status.filter((status) => status.staleReason).length
  if (workspace.commands.length === 0) return null
  return (
    <section className="aic-card" data-testid="routing-adjustments">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="flex min-h-12 w-full items-center gap-2 px-5 text-left text-sm">
        {open ? <ChevronDown size={15} strokeWidth={1.5} style={muted} /> : <ChevronRight size={15} strokeWidth={1.5} style={muted} />}
        <span className="font-medium">{t('aiCenter.routing.adjustments', 'Routing adjustments')}</span>
        <span className="aic-num text-xs" style={muted}>{workspace.commands.length}</span>
        {staleCount > 0 && (
          <span className="inline-flex items-center gap-1.5 text-xs" style={muted}>
            <span className="aic-dot" data-tone="warning" />{t('aiCenter.routing.staleCount', '{{count}} no longer apply', { count: staleCount })}
          </span>
        )}
      </button>
      {open && (
        <div className="flex flex-col gap-1 px-3 pb-3">
          {workspace.commands.map((command) => {
            const status = commandStatus(workspace, command)
            return (
              <div key={commandSubject(command)} className="flex flex-wrap items-center gap-2 rounded-lg px-2 py-1.5 text-xs" style={{ background: 'var(--cp-bg)' }}>
                <span className="min-w-0 flex-1 basis-60">
                  <CommandLabel command={command} onOpen={onOpen} />
                  {status?.staleReason ? (
                    <span className="mt-0.5 flex items-center gap-1" style={{ color: 'var(--aic-ink-warn)' }}><AlertTriangle size={12} />{status.staleReason}</span>
                  ) : status ? (
                    <span className="mt-0.5 block" style={muted}>{t('aiCenter.routing.matchedItems', 'affects {{count}} items', { count: status.matchedItems })}</span>
                  ) : null}
                </span>
                <span className="font-mono tabular-nums">{command.kind === 'item_weight' ? `= ${formatWeight(command.weight)}` : `× ${formatWeight(command.factor)}`}</span>
                {canEdit && <button
                  type="button"
                  disabled={saving}
                  onClick={() => void onSave(upsertCommand(workspace.commands, command, true))}
                  aria-label={t('aiCenter.routing.removeAdjustment', 'Remove adjustment')}
                  title={t('aiCenter.routing.removeAdjustment', 'Remove adjustment')}
                  className="flex h-8 w-8 items-center justify-center rounded-md disabled:opacity-40"
                  style={{ color: 'var(--aic-ink-error)' }}
                >
                  <Trash2 size={13} />
                </button>}
              </div>
            )
          })}
        </div>
      )}
    </section>
  )
}

function formatWeight(value: number): string {
  return Number.isInteger(value) ? value.toFixed(1) : String(Number(value.toFixed(4)))
}
