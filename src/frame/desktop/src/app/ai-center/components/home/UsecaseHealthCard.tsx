import { useSyncExternalStore, type ReactNode } from 'react'
import useSWR from 'swr'
import { ChevronRight, ListChecks, Plug, Shuffle } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { useAICCStore, useProviders } from '../../hooks/use-aicc-store'
import { useUsecaseTable } from '../../hooks/use-routing-api'
import { usecaseHealth } from '../../datamodel/usecases'
import type { toneColor } from '../policy/policy-labels'
import { RouteLine } from '../shared/RouteLine'

const muted = { color: 'var(--cp-muted)' }

function Row({ icon, tone, title, detail, onClick, testId, count, first = false }: {
  icon: ReactNode
  tone: keyof typeof toneColor
  title: string
  detail?: ReactNode
  onClick: () => void
  testId: string
  count: number
  first?: boolean
}) {
  return (
    <button type="button" onClick={onClick} data-testid={testId} data-count={count} className="flex min-h-14 w-full items-center gap-3 px-5 py-3 text-left transition-colors hover:bg-[color:var(--aic-hover)]" style={first ? undefined : { borderTop: '1px solid var(--aic-line)' }}>
      <span className="flex w-4 shrink-0 justify-center" style={muted}>{icon}</span>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex items-center gap-2 text-sm" style={{ color: 'var(--cp-text)' }}>
          <span className="aic-dot" data-tone={tone} />
          {title}
        </span>
        {detail && <span className="min-w-0 truncate pl-3.5 text-xs" style={muted}>{detail}</span>}
      </span>
      <ChevronRight size={16} strokeWidth={1.5} className="shrink-0" style={muted} />
    </button>
  )
}

/** Essential usecases without a model, Providers marked faulty and recent policy switches, each opening its page.
 * Other usecases may stay without a model: they are counted, never warned about. */
export function UsecaseHealthCard({ onOpenUsecases, onOpenProviders, onOpenSwitches }: {
  onOpenUsecases: () => void
  onOpenProviders: () => void
  onOpenSwitches: () => void
}) {
  const { t } = useI18n()
  const store = useAICCStore()
  const version = useSyncExternalStore(store.subscribe, store.getSnapshotVersion)
  const providers = useProviders()
  const { data: table } = useUsecaseTable('self')
  const { data: events } = useSWR(['aicc-events', store, version], () => store.listEvents(50), { refreshInterval: 30000, keepPreviousData: true })
  const { essentialUncovered: uncovered, servedByFallback, optionalUncovered, alarm } = usecaseHealth(table?.rows ?? [])
  const faulty = providers.filter((provider) => provider.config.marked_faulty)
  const switches = (events?.events ?? []).filter((event) => event.kind === 'unavailable_fallback')
  const latest = switches[0]
  const latestText = latest && typeof latest.details.from === 'string' && typeof latest.details.to === 'string'
    ? <RouteLine from={latest.details.from} to={latest.details.to} title={t('aiCenter.home.switchLatest', 'Latest: {{from}} → {{to}}', { from: latest.details.from, to: latest.details.to })} />
    : undefined

  return (
    <section className="aic-card overflow-hidden" aria-label={t('aiCenter.home.usecaseHealth', 'Usecases and Providers')} data-testid="usecase-health">
      <div className="flex flex-col">
        <Row
          first
          testId="home-uncovered"
          count={uncovered}
          icon={<ListChecks size={16} strokeWidth={1.5} />}
          tone={!table ? 'muted' : alarm === 'none' ? 'ok' : alarm}
          title={!table
            ? t('aiCenter.home.uncoveredLoading', 'Checking usecases…')
            : uncovered > 0
              ? t('aiCenter.home.essentialUncovered', 'Essential usecases without a model: {{count}}', { count: uncovered })
              : optionalUncovered > 0
                ? t('aiCenter.home.essentialCovered', 'Every essential usecase has a model')
                : t('aiCenter.home.uncoveredNone', 'Every usecase has a model')}
          detail={uncovered > 0
            ? table?.fallback_llm_enabled
              ? t('aiCenter.home.uncoveredFallback', 'Served by the fallback LLM: {{count}}', { count: servedByFallback })
              : t('aiCenter.home.fallbackOff', 'The fallback LLM is off')
            : optionalUncovered > 0
              ? t('aiCenter.home.optionalUncovered', 'Optional usecases without a model: {{count}}', { count: optionalUncovered })
              : undefined}
          onClick={onOpenUsecases}
        />
        <Row
          testId="home-faulty"
          count={faulty.length}
          icon={<Plug size={16} strokeWidth={1.5} />}
          tone={faulty.length > 0 ? 'warning' : 'ok'}
          title={faulty.length === 0
            ? t('aiCenter.home.faultyNone', 'No Provider is marked faulty')
            : t('aiCenter.home.faulty', 'Providers marked faulty: {{count}}', { count: faulty.length })}
          detail={faulty.length > 0 ? faulty.map((provider) => provider.config.name).join(', ') : undefined}
          onClick={onOpenProviders}
        />
        <Row
          testId="home-switches"
          count={switches.length}
          icon={<Shuffle size={16} strokeWidth={1.5} />}
          tone={switches.length > 0 ? 'warning' : 'ok'}
          title={switches.length === 0
            ? t('aiCenter.home.switchesNone', 'No recent switch by an unavailable policy')
            : t('aiCenter.home.switches', 'Recent switches by an unavailable policy: {{count}}', { count: switches.length })}
          detail={latestText}
          onClick={onOpenSwitches}
        />
      </div>
    </section>
  )
}
