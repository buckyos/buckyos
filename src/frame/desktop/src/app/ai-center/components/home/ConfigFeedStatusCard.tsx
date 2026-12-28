import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { ChevronDown, ChevronUp, CloudDownload, RefreshCw, Settings2 } from 'lucide-react'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import {
  providersBehind,
  shadowedPublications,
  sourceFailing,
  type FeedCheckReport,
  type MetadataFeedStatus,
  type MetadataItemSummary,
} from '../../../../api/aicc_metadata_feed'
import { formatRelative } from '../../../settings/components/shared/format'
import { useViewerIsAdmin } from '../../../settings/hooks/use-viewer-is-admin'
import { openSettings } from '../../../settings/launch'
import { useAICCStore } from '../../hooks/use-aicc-store'
import { toneColor, toneInk } from '../policy/policy-labels'
import { isOfficialPublisher, metadataItemLabel, releaseDate } from './config-feed-labels'

type CardState = 'loading' | 'failed' | 'none' | 'waiting' | 'ok' | 'attention'

const muted = { color: 'var(--cp-muted)' }
const text = { color: 'var(--cp-text)' }

function cardState(status: MetadataFeedStatus): Exclude<CardState, 'loading' | 'failed'> {
  const { feed } = status
  const enabled = feed.sources.filter((source) => source.enabled)
  const composeFailed = feed.last_compose_error !== null && feed.last_compose_error.at >= (feed.last_compose_at ?? 0)
  if (feed.settings_error || feed.local_error || composeFailed || enabled.some(sourceFailing)
    || feed.publishers.some((publisher) => publisher.expired) || providersBehind(status).length > 0) return 'attention'
  if (enabled.length === 0) return 'none'
  if (enabled.every((source) => source.last_success_at === null && source.last_failure_at === null)) return 'waiting'
  return 'ok'
}

const stateTone: Record<CardState, keyof typeof toneColor> = {
  loading: 'muted', failed: 'error', none: 'muted', waiting: 'muted', ok: 'ok', attention: 'warning',
}

function Line({ tone = 'muted', children, testId }: { tone?: 'muted' | 'warning' | 'error'; children: ReactNode; testId?: string }) {
  return (
    <p className="break-words text-xs leading-5" style={{ color: toneInk[tone] }} data-testid={testId}>
      {children}
    </p>
  )
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="mt-3">
      <div className="text-xs font-medium" style={text}>{title}</div>
      <div className="mt-1 space-y-1.5">{children}</div>
    </div>
  )
}

/**
 * AI Center › Providers: where the metadata comes from (`metadata_feed.status`,
 * `metadata_items.list`) and "Check now" for administrators. The trust table and the
 * addresses are edited in Settings › Configuration subscription.
 */
export function ConfigFeedStatusCard() {
  const { t, locale } = useI18n()
  const store = useAICCStore()
  const isAdmin = useViewerIsAdmin()
  const [status, setStatus] = useState<MetadataFeedStatus | null>(null)
  const [items, setItems] = useState<MetadataItemSummary[]>([])
  const [loadFailed, setLoadFailed] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const [checking, setChecking] = useState(false)
  const [checkResult, setCheckResult] = useState<{ report: FeedCheckReport } | { error: string } | null>(null)

  const load = useCallback(async () => {
    try {
      const [nextStatus, nextItems] = await Promise.all([store.getMetadataFeedStatus(), store.listMetadataItems()])
      setStatus(nextStatus)
      setItems(nextItems.items)
      setLoadFailed(false)
    } catch {
      setLoadFailed(true)
    }
  }, [store])

  useEffect(() => {
    let live = true
    void Promise.all([store.getMetadataFeedStatus(), store.listMetadataItems()]).then(([nextStatus, nextItems]) => {
      if (!live) return
      setStatus(nextStatus)
      setItems(nextItems.items)
    }, () => { if (live) setLoadFailed(true) })
    return () => { live = false }
  }, [store])

  const checkNow = async () => {
    setChecking(true)
    setCheckResult(null)
    try {
      const result = await store.checkMetadataFeedNow()
      setStatus(result.status)
      setCheckResult({ report: result.report })
      setItems((await store.listMetadataItems()).items)
      if (result.report.generation !== result.report.generation_before) void store.refresh()
    } catch (error) {
      setCheckResult({ error: error instanceof Error ? error.message : String(error) })
    } finally {
      setChecking(false)
    }
  }

  const state: CardState = loadFailed && !status ? 'failed' : status ? cardState(status) : 'loading'
  const stateLabel = state === 'failed'
    ? t('aiCenter.configFeed.loadFailed', 'Could not read the subscription status.')
    : t(`aiCenter.configFeed.state.${state}`, state)
  const relative = (seconds: number | null) => formatRelative(seconds, locale)

  const enabled = status?.feed.sources.filter((source) => source.enabled) ?? []
  const lastSuccess = enabled.reduce<number | null>((latest, source) => (
    source.last_success_at !== null && (latest === null || source.last_success_at > latest) ? source.last_success_at : latest
  ), null)
  const summary = status ? [
    t('aiCenter.configFeed.revision', 'Config revision {{generation}}', { generation: status.generation }),
    enabled.length === 0
      ? t('aiCenter.configFeed.noSources', 'No subscription address is enabled.')
      : lastSuccess !== null ? t('aiCenter.configFeed.lastSuccess', 'checked {{when}}', { when: relative(lastSuccess) }) : null,
  ].filter(Boolean).join(' · ') : null

  const shadows = shadowedPublications(items).map(({ item, publication }) => {
    const vars = { item: metadataItemLabel(t, item.kind, item.id), date: releaseDate(publication.iat), publisher: publication.origin.did }
    return isOfficialPublisher(publication.origin.did)
      ? t('aiCenter.configFeed.shadowOfficial', 'The local override of {{item}} hides the official version released {{date}}.', vars)
      : t('aiCenter.configFeed.shadowPublisher', 'The local override of {{item}} hides the version {{publisher}} released {{date}}.', vars)
  })

  return (
    <section className="aic-card p-4" aria-labelledby="config-feed-title" data-testid="aicenter-config-feed">
      <div className="flex items-start gap-2">
        <CloudDownload size={16} className="mt-0.5 shrink-0" style={muted} aria-hidden="true" />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-0.5">
            <h3 id="config-feed-title" className="text-sm font-medium" style={text}>
              {t('aiCenter.configFeed.title', 'Configuration subscription')}
            </h3>
            <span className="inline-flex items-center gap-1.5 text-xs" style={text} data-testid="aicenter-config-feed-state" data-state={state}>
              <span className="aic-dot" data-tone={stateTone[state]} />
              {state === 'failed' ? null : stateLabel}
            </span>
          </div>
          {summary && <p className="mt-0.5 text-xs leading-5" style={muted}>{summary}</p>}
          {state === 'failed' && (
            <p className="mt-0.5 text-xs leading-5" style={{ color: 'var(--aic-ink-error)' }}>
              {stateLabel}{' '}
              <button type="button" className="font-medium underline" onClick={() => void load()}>
                {t('aiCenter.configFeed.retry', 'Retry')}
              </button>
            </p>
          )}
        </div>
      </div>

      {shadows.map((notice) => (
        <p key={notice} className="mt-3 rounded-lg px-3 py-2 text-xs leading-5" style={{ color: 'var(--cp-text)', background: 'var(--aic-tint-warn)' }} data-testid="aicenter-config-feed-shadow">
          {notice}
        </p>
      ))}

      {expanded && status && <Details status={status} checkResult={checkResult} relative={relative} />}
      {!expanded && checkResult && 'error' in checkResult && <div className="mt-2"><Line tone="error">{t('aiCenter.configFeed.checkFailed', 'Check failed: {{error}}', { error: checkResult.error })}</Line></div>}

      <div className="-mx-2 mt-2 flex flex-wrap items-center gap-1">
        {status && (
          <button type="button" onClick={() => setExpanded((value) => !value)} aria-expanded={expanded} className="inline-flex min-h-9 items-center gap-1 rounded-md px-2 text-xs transition-colors hover:bg-[color:var(--aic-hover)]" style={muted} data-testid="aicenter-config-feed-details">
            {expanded ? <ChevronUp size={14} aria-hidden="true" /> : <ChevronDown size={14} aria-hidden="true" />}
            {expanded ? t('aiCenter.configFeed.hideDetails', 'Hide details') : t('aiCenter.configFeed.details', 'Details')}
          </button>
        )}
        {isAdmin && status && (
          <button type="button" disabled={checking} onClick={() => void checkNow()} className="inline-flex min-h-9 items-center gap-1 rounded-md px-2 text-xs transition-colors hover:bg-[color:var(--aic-hover)] disabled:opacity-60" style={{ color: 'var(--cp-text)' }} data-testid="aicenter-config-feed-check">
            {checking ? <LoadingOrb size={14} decorative /> : <RefreshCw size={14} aria-hidden="true" />}
            {checking ? t('aiCenter.configFeed.checking', 'Checking…') : t('aiCenter.configFeed.checkNow', 'Check now')}
          </button>
        )}
        {isAdmin && (
          <button type="button" onClick={() => void openSettings('config-feed')} className="inline-flex min-h-9 items-center gap-1 rounded-md px-2 text-xs transition-colors hover:bg-[color:var(--aic-hover)]" style={muted} data-testid="aicenter-config-feed-settings">
            <Settings2 size={14} aria-hidden="true" />
            {t('aiCenter.configFeed.settings', 'Subscription settings')}
          </button>
        )}
      </div>
    </section>
  )
}

function Details({ status, checkResult, relative }: {
  status: MetadataFeedStatus
  checkResult: { report: FeedCheckReport } | { error: string } | null
  relative: (seconds: number | null) => string
}) {
  const { t } = useI18n()
  const { feed } = status
  const behind = providersBehind(status)
  const composeFailed = feed.last_compose_error !== null && feed.last_compose_error.at >= (feed.last_compose_at ?? 0)
  const publishers = feed.publishers.filter((publisher) => publisher.snapshot || publisher.last_rejection
    || (publisher.trust_in_effect !== null && publisher.trust_in_effect !== publisher.trust))

  return (
    <div data-testid="aicenter-config-feed-detail">
      <p className="mt-2 text-xs leading-5" style={muted}>
        {t('aiCenter.configFeed.desc', 'Model metadata, Provider settings, prices and default routes are updated from signed subscriptions.')}
      </p>

      {checkResult && (
        <div className="mt-2">
          {'error' in checkResult ? (
            <Line tone="error">{t('aiCenter.configFeed.checkFailed', 'Check failed: {{error}}', { error: checkResult.error })}</Line>
          ) : checkResult.report.compose_error ? (
            <Line tone="error">{t('aiCenter.configFeed.composeError', 'A release was not used: {{error}}', { error: checkResult.report.compose_error })}</Line>
          ) : (
            <Line testId="aicenter-config-feed-check-result">
              {checkResult.report.generation !== checkResult.report.generation_before
                ? t('aiCenter.configFeed.checkChanged', 'Checked: config revision {{before}} → {{after}}', { before: checkResult.report.generation_before, after: checkResult.report.generation })
                : t('aiCenter.configFeed.checkUnchanged', 'Checked: nothing changed')}
            </Line>
          )}
        </div>
      )}

      {(feed.settings_error || feed.local_error || composeFailed || feed.conflicts.length > 0 || feed.settings_warnings.length > 0) && (
        <div className="mt-2 space-y-1">
          {feed.settings_error && <Line tone="error">{t('aiCenter.configFeed.settingsError', 'Reading the subscription settings failed: {{error}}', { error: feed.settings_error.message })}</Line>}
          {feed.local_error && <Line tone="error">{t('aiCenter.configFeed.localError', 'Reading the local overrides failed: {{error}}', { error: feed.local_error.message })}</Line>}
          {composeFailed && feed.last_compose_error && (
            <Line tone="error">
              {feed.last_compose_error.publisher && feed.last_compose_error.snapshot_iat !== null
                ? t('aiCenter.configFeed.composeErrorBy', 'The release {{publisher}} made on {{date}} was not used: {{error}}', {
                  publisher: feed.last_compose_error.publisher, date: releaseDate(feed.last_compose_error.snapshot_iat), error: feed.last_compose_error.message,
                })
                : t('aiCenter.configFeed.composeError', 'A release was not used: {{error}}', { error: feed.last_compose_error.message })}
            </Line>
          )}
          {feed.conflicts.length > 0 && <Line tone="warning">{t('aiCenter.configFeed.conflicts', '{{count}} items have conflicting releases', { count: feed.conflicts.length })}</Line>}
          {feed.settings_warnings.map((warning) => <Line key={warning} tone="warning">{warning}</Line>)}
        </div>
      )}

      <Group title={t('aiCenter.configFeed.sources', 'Addresses')}>
        {feed.sources.length === 0 ? (
          <Line>{t('aiCenter.configFeed.noSources', 'No subscription address is enabled.')}</Line>
        ) : feed.sources.map((source) => (
          <div key={source.url} data-testid="aicenter-config-feed-source">
            <div className="aic-id text-xs" style={text} dir="ltr">{source.url}</div>
            <div className="flex flex-wrap gap-x-2">
              {!source.enabled ? <Line>{t('aiCenter.configFeed.sourceOff', 'Off')}</Line>
                : sourceFailing(source) ? (
                  <Line tone="error">{t('aiCenter.configFeed.sourceFailed', 'Failed {{when}}: {{error}}', { when: relative(source.last_failure_at), error: source.last_error ?? '' })}</Line>
                ) : source.last_success_at !== null ? (
                  <Line>{source.last_result === 'not_published'
                    ? t('aiCenter.configFeed.notPublished', 'This address publishes nothing for AI Center.')
                    : t('aiCenter.configFeed.sourceOk', 'Succeeded {{when}}', { when: relative(source.last_success_at) })}</Line>
                ) : <Line>{t('aiCenter.configFeed.sourceNever', 'Not checked yet')}</Line>}
              {feed.compat_version >= 2 && (
                <Line testId="aicenter-config-feed-stream">
                  {t('aiCenter.configFeed.stream', 'Channel {{channel}} · format version {{version}}', { channel: source.channel, version: feed.compat_version })}
                </Line>
              )}
              {source.origin === 'local_test' && <Line tone="warning">{t('aiCenter.configFeed.localTest', 'Local test')}</Line>}
            </div>
          </div>
        ))}
      </Group>

      {publishers.length > 0 && (
        <Group title={t('aiCenter.configFeed.publishers', 'Publishers')}>
          {publishers.map((publisher) => (
            <div key={publisher.did}>
              <div className="aic-id text-xs" style={text} dir="ltr">{publisher.did}</div>
              {publisher.snapshot && (
                <Line>{t('aiCenter.configFeed.snapshot', 'Released {{date}} · {{count}} items', { date: releaseDate(publisher.snapshot.iat), count: publisher.snapshot.items })}</Line>
              )}
              {publisher.expired && <Line tone="warning">{t('aiCenter.configFeed.expired', 'Expired: the publisher has stopped updating')}</Line>}
              {publisher.trust_in_effect !== null && publisher.trust_in_effect !== publisher.trust && (
                <Line tone="warning">{t('aiCenter.configFeed.trustPending', 'Trust changed to {{trust}}; takes effect at the next check', { trust: publisher.trust })}</Line>
              )}
              {publisher.last_rejection && (
                <Line tone="error">{t('aiCenter.configFeed.rejected', 'Last rejected: {{reason}}', { reason: publisher.last_rejection.reason })}</Line>
              )}
            </div>
          ))}
        </Group>
      )}

      <Group title={t('aiCenter.configFeed.providers', 'Providers')}>
        {behind.length === 0 ? (
          <Line>{t('aiCenter.configFeed.providersCaughtUp', 'All Providers use config revision {{generation}}.', { generation: status.generation })}</Line>
        ) : (
          <>
            <Line tone="warning">{t('aiCenter.configFeed.providersBehind', '{{count}} Providers have not caught up', { count: behind.length })}</Line>
            {behind.map((provider) => (
              <div key={provider.provider_instance_name} data-testid="aicenter-config-feed-provider-behind">
                <div className="break-all text-xs" style={text}>{provider.provider_instance_name}</div>
                <Line>
                  {[
                    provider.metadata_applied_seq < status.generation ? t('aiCenter.configFeed.providerBehind', 'still on revision {{seq}}', { seq: provider.metadata_applied_seq }) : null,
                    provider.routable ? null : t('aiCenter.configFeed.providerUnroutable', 'not routable'),
                    provider.last_error ?? null,
                  ].filter(Boolean).join(' · ')}
                </Line>
              </div>
            ))}
          </>
        )}
      </Group>
    </div>
  )
}
