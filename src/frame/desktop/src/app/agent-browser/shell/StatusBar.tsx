/* The desktop's one-line status bar under the stage (TODO §3.7): the task in front, what came in today, the syncs,
 * today's tokens and the storage. It only reports — nothing in it can be pressed. An item not read is not shown. */

import { formatTokens } from '../../../components/conversation/worksessions/model'
import { useI18n } from '../../../i18n/provider'
import { formatBytes } from '../../settings/components/shared/format'
import { useBrowserStats } from '../home/stats'
import { useAgentBrowser } from '../store/context'
import { statusLine } from '../tasks/status'

export function StatusBar() {
  const { t } = useI18n()
  const line = useAgentBrowser((snapshot) => statusLine(t, snapshot))
  const stats = useBrowserStats()
  const items: Array<[string, string]> = []
  if (stats?.feedsToday != null) items.push(['feeds', t('agentBrowser.statusBar.feeds', '{{count}} new today', { count: stats.feedsToday })])
  if (stats?.syncOk != null || stats?.syncFailed != null) {
    const failed = stats.syncFailed ?? 0
    items.push(['sync', failed > 0
      ? t('agentBrowser.statusBar.syncFailed', 'Sources: {{ok}} synced, {{failed}} failed', { ok: stats.syncOk ?? 0, failed })
      : t('agentBrowser.statusBar.syncOk', 'Sources: {{ok}} synced', { ok: stats.syncOk ?? 0 })])
  }
  if (stats?.tokensToday != null) items.push(['tokens', t('agentBrowser.statusBar.tokens', '{{tokens}} tokens today', { tokens: formatTokens(stats.tokensToday) })])
  const storage = stats?.storage
  if (storage && (storage.spider != null || storage.profile != null || storage.downloads != null)) {
    items.push(['storage', t('agentBrowser.statusBar.storage', 'Storage {{size}}', { size: formatBytes((storage.spider ?? 0) + (storage.profile ?? 0) + (storage.downloads ?? 0)) })])
  }
  return (
    <div className="ab-status-bar" role="status" aria-live="off" data-testid="ab-status-bar">
      <span className="ab-status-bar-task" data-testid="ab-status-bar-task">{line}</span>
      {items.map(([key, text]) => <span key={key} className="ab-status-bar-item" data-testid={`ab-status-bar-${key}`}>{text}</span>)}
    </div>
  )
}
