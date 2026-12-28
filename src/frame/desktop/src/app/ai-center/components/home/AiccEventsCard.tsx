import { useState, useSyncExternalStore } from 'react'
import useSWR from 'swr'
import { useI18n } from '../../../../i18n/provider'
import { useAICCStore } from '../../hooks/use-aicc-store'
import { CommandLabel } from '../routing/RoutingKind'
import type { AiccEvent } from '../../datamodel/routing'

const muted = { color: 'var(--cp-muted)' }
const RECENT_LIMIT = 6

export function AiccEventsCard({ onOpenRouting }: { onOpenRouting?: () => void }) {
  const { t, locale } = useI18n()
  const store = useAICCStore()
  const version = useSyncExternalStore(store.subscribe, store.getSnapshotVersion)
  const [expanded, setExpanded] = useState(false)
  const { data, error } = useSWR(['aicc-events', store, version], () => store.listEvents(50), { refreshInterval: 30000, keepPreviousData: true })
  const active = data?.activeWarnings ?? []
  const events = data?.events ?? []
  const visible = expanded ? events : events.slice(0, RECENT_LIMIT)

  return (
    <section className="aic-card overflow-hidden" aria-label={t('aiCenter.events.title', 'System events')} data-testid="aicc-events">
      <div className="flex min-h-12 items-center justify-between gap-3 px-5 pt-3">
        <h3 className="aic-section-title flex items-center gap-3">
          {t('aiCenter.events.title', 'System events')}
          {active.length > 0 && (
            <span className="inline-flex items-center gap-1.5 text-xs font-normal" style={muted}>
              <span className="aic-dot" data-tone="warning" />
              {t('aiCenter.events.activeCount', '{{count}} need attention', { count: active.length })}
            </span>
          )}
        </h3>
        {active.length > 0 && onOpenRouting && (
          <button type="button" onClick={onOpenRouting} className="aic-btn aic-btn-ghost" data-size="sm">
            {t('aiCenter.events.openRouting', 'Open routing')}
          </button>
        )}
      </div>
      <div className="px-2 pb-2">
        {error && !data && <p className="aic-ink-error px-3 py-2 text-sm">{t('aiCenter.events.loadFailed', 'Could not load AICC events.')}</p>}
        {active.length > 0 && (
          <div className="mb-1 flex flex-col">
            {active.map((event) => <EventRow key={`active-${event.id}`} event={event} locale={locale} highlight />)}
          </div>
        )}
        {data && events.length === 0 && active.length === 0 && (
          <p className="px-3 py-2 text-sm" style={muted}>{t('aiCenter.events.empty', 'No notable events. Routing adjustments and registry problems will show up here.')}</p>
        )}
        {visible.length > 0 && (
          <div className="flex flex-col">
            {visible.map((event) => <EventRow key={event.id} event={event} locale={locale} />)}
          </div>
        )}
        {events.length > RECENT_LIMIT && (
          <button type="button" onClick={() => setExpanded(!expanded)} className="aic-btn aic-btn-ghost mx-1 mt-1" data-size="sm">
            {expanded ? t('aiCenter.events.showLess', 'Show less') : t('aiCenter.events.showAll', 'Show all ({{count}})', { count: events.length })}
          </button>
        )}
      </div>
    </section>
  )
}

function EventRow({ event, locale, highlight = false }: { event: AiccEvent; locale: string; highlight?: boolean }) {
  const { t } = useI18n()
  const tone = event.level === 'error' ? 'error' : event.level === 'warning' ? 'warning' : event.kind.endsWith('recovered') ? 'ok' : 'muted'
  const reason = typeof event.details.reason === 'string' ? event.details.reason : typeof event.details.error === 'string' ? event.details.error : undefined
  return (
    <div
      className="flex items-start gap-3 rounded-lg px-3 py-2 text-[13px] leading-5"
      data-testid="aicc-event"
      data-kind={event.kind}
      style={{ background: highlight ? 'var(--aic-tint-warn)' : undefined }}
    >
      <span className="flex h-5 shrink-0 items-center"><span className="aic-dot" data-tone={tone} /></span>
      <div className="min-w-0 flex-1" style={{ color: 'var(--cp-text)' }}>
        <p className="break-words">{eventTitle(event, t)}</p>
        {event.command && <div className="text-xs" style={muted}><CommandLabel command={event.command} /></div>}
        {reason && <p className="break-words text-xs" style={muted}>{reason}</p>}
      </div>
      <time className="aic-num shrink-0 text-xs leading-5" style={muted} dateTime={new Date(event.createdAtMs).toISOString()}>
        {new Date(event.createdAtMs).toLocaleString(locale, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })}
      </time>
    </div>
  )
}

function eventTitle(event: AiccEvent, t: ReturnType<typeof useI18n>['t']): string {
  switch (event.kind) {
    case 'routing_command_stale':
      return t('aiCenter.events.routingCommandStale', 'A routing adjustment no longer applies')
    case 'routing_command_recovered':
      return t('aiCenter.events.routingCommandRecovered', 'A routing adjustment applies again')
    case 'routing_commands_updated':
      return t('aiCenter.events.routingCommandsUpdated', 'Routing adjustments saved ({{count}} active)', { count: Number(event.details.count ?? 0) })
    case 'registry_build_failed':
      return t('aiCenter.events.registryBuildFailed', 'Model registry rebuild failed')
    case 'registry_recovered':
      return t('aiCenter.events.registryRecovered', 'Model registry rebuilt successfully')
    case 'unavailable_fallback':
      return t('aiCenter.events.unavailableFallback', '{{from}} was unavailable; {{to}} served the request', { from: String(event.details.from ?? ''), to: String(event.details.to ?? '') })
    case 'provider_marked_faulty':
      return t('aiCenter.events.providerMarkedFaulty', '{{provider}} was marked faulty', { provider: String(event.details.provider_instance_name ?? '') })
    case 'provider_fault_cleared':
      return t('aiCenter.events.providerFaultCleared', '{{provider}} is no longer marked faulty', { provider: String(event.details.provider_instance_name ?? '') })
    case 'provider_balance_exhausted':
      return t('aiCenter.events.providerBalanceExhausted', '{{provider}} has no balance left; its AI calls fail until it is topped up', { provider: String(event.details.provider_instance_name ?? '') })
    case 'provider_balance_restored':
      return t('aiCenter.events.providerBalanceRestored', '{{provider}} works again after its balance ran out', { provider: String(event.details.provider_instance_name ?? '') })
    case 'usecase_model_missing':
      return t('aiCenter.events.usecaseModelMissing', 'The model chosen for {{usecase}} is no longer offered', { usecase: String(event.details.usecase ?? '') })
    case 'usecase_model_recovered':
      return t('aiCenter.events.usecaseModelRecovered', 'The model chosen for {{usecase}} is available again', { usecase: String(event.details.usecase ?? '') })
    case 'usecase_removed':
      return t('aiCenter.events.usecaseRemoved', '{{usecase}} is no longer in the logical tree; its settings are kept', { usecase: String(event.details.usecase ?? '') })
    case 'usecase_restored':
      return t('aiCenter.events.usecaseRestored', '{{usecase}} is in the logical tree again', { usecase: String(event.details.usecase ?? '') })
    case 'logical_reference_dangling':
      return t('aiCenter.events.logicalReferenceDangling', 'Default routing entry {{item}} names {{target}}, which no Model Driver declares; it is ignored', { item: String(event.details.item ?? ''), target: String(event.details.target ?? '') })
    case 'logical_reference_recovered':
      return t('aiCenter.events.logicalReferenceRecovered', 'Default routing entry {{item}} applies again', { item: String(event.details.item ?? '') })
    case 'usecase_updated':
      return t('aiCenter.events.usecaseUpdated', 'The Zone default of {{usecase}} changed', { usecase: String(event.details.usecase ?? '') })
    default:
      return event.message
  }
}
