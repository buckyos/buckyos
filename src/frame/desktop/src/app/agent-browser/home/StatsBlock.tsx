/* Block 6 of home (TODO §3.6, Q10): the task being done, the FeedObjects the sources brought, how their syncs went,
 * the tokens the Agent used and the storage it takes; the same numbers as the desktop's status bar. Nothing to press
 * but the details. */

import { useI18n } from '../../../i18n/provider'
import { formatBytes } from '../../settings/components/shared/format'
import { useSite } from '../site/useSite'
import { useAgentBrowser } from '../store/context'
import { statusLine } from '../tasks/status'
import { Block } from './Block'
import { sourceStats, useBrowserStats } from './stats'

const NONE = '—'

export function StatsBlock() {
  const { t, locale } = useI18n()
  const stats = useBrowserStats()
  const task = useAgentBrowser((snapshot) => statusLine(t, snapshot))
  const status = useSite((snapshot) => snapshot.status)
  const spider = useSite((snapshot) => snapshot.spider)
  const feeds = useSite((snapshot) => snapshot.feeds)
  const sources = sourceStats({ status, spider, feeds }) ?? []
  const count = (value: number | null | undefined) => (value === null || value === undefined ? NONE : value.toLocaleString(locale))
  const compact = (value: number | null | undefined) => (value === null || value === undefined ? NONE : new Intl.NumberFormat(locale, { notation: 'compact', maximumFractionDigits: 1 }).format(value))
  const storage = stats?.storage ?? null
  const total = storage ? [storage.spider, storage.profile, storage.downloads].reduce<number | null>((sum, value) => (value === null ? sum : (sum ?? 0) + value), null) : null
  const rows = [
    { id: 'task', label: t('agentBrowser.home.stats.task', 'Tasks'), value: task, raw: undefined },
    { id: 'feeds', label: t('agentBrowser.home.stats.feeds', 'New articles'), value: t('agentBrowser.home.stats.todayWeek', '{{today}} today · {{week}} in 7 days', { today: count(stats?.feedsToday), week: count(stats?.feeds7d) }), raw: `${stats?.feedsToday ?? ''}/${stats?.feeds7d ?? ''}` },
    { id: 'syncs', label: t('agentBrowser.home.stats.syncs', 'Last syncs'), value: t('agentBrowser.home.stats.okFailed', '{{ok}} fine · {{failed}} failed', { ok: count(stats?.syncOk), failed: count(stats?.syncFailed) }), raw: `${stats?.syncOk ?? ''}/${stats?.syncFailed ?? ''}` },
    { id: 'tokens', label: t('agentBrowser.home.stats.tokens', 'Tokens'), value: t('agentBrowser.home.stats.todayWeek', '{{today}} today · {{week}} in 7 days', { today: compact(stats?.tokensToday), week: compact(stats?.tokens7d) }), raw: `${stats?.tokensToday ?? ''}/${stats?.tokens7d ?? ''}` },
    { id: 'storage', label: t('agentBrowser.home.stats.storage', 'Storage'), value: total === null ? NONE : formatBytes(total, locale), raw: total === null ? '' : String(total) },
  ]
  return (
    <Block name="stats" title={t('agentBrowser.home.stats.title', 'Stats')}>
      <dl className="ab-manage-facts ab-stats">
        {rows.map((row) => (
          <div key={row.id} className="ab-stat" data-testid={`ab-stat-${row.id}`} data-value={row.raw}>
            <dt>{row.label}</dt>
            <dd>{row.value}</dd>
          </div>
        ))}
      </dl>
      <details className="ab-stats-more" data-testid="ab-stats-more">
        <summary>{t('agentBrowser.home.stats.details', 'Details')}</summary>
        <h3 className="ab-list-heading">{t('agentBrowser.home.stats.storage', 'Storage')}</h3>
        <dl className="ab-manage-facts" data-testid="ab-stats-storage">
          <dt>{t('agentBrowser.home.stats.spider', 'Reading library')}</dt><dd>{formatBytes(storage?.spider ?? null, locale)}</dd>
          <dt>{t('agentBrowser.home.stats.profile', 'Browser profile')}</dt><dd>{formatBytes(storage?.profile ?? null, locale)}</dd>
          <dt>{t('agentBrowser.home.stats.downloads', 'Downloads')}</dt><dd>{formatBytes(storage?.downloads ?? null, locale)}</dd>
        </dl>
        {sources.length > 0 ? (
          <>
            <h3 className="ab-list-heading">{t('agentBrowser.home.stats.bySource', 'New articles by source')}</h3>
            <ul className="ab-records-list" data-testid="ab-stats-sources">
              {sources.map((source) => (
                <li key={source.id} data-source={source.id} data-synced={source.synced ?? undefined}>
                  <span className="ab-records-name">{source.title}</span>
                  <span className="ab-records-value">{t('agentBrowser.home.stats.sourceCounts', '{{today}} · {{week}}', { today: source.today, week: source.week })}</span>
                  <span className="ab-records-value">{source.synced === 'ok' ? t('agentBrowser.home.stats.syncOk', 'fine') : source.synced === 'failed' ? t('agentBrowser.home.stats.syncFailed', 'failed') : NONE}</span>
                </li>
              ))}
            </ul>
            <p className="ab-block-intro">{t('agentBrowser.home.stats.bySourceHint', 'Today · last 7 days, and how the last sync went. A source counts its newest 100 articles at most.')}</p>
          </>
        ) : null}
      </details>
    </Block>
  )
}
