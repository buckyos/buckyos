/* "Manage" of the reading, over home: the maintenance Goal of the sources with its jobs and recent changes, and what
 * is recorded about the owner's reading. The sources and the gardens themselves are on home. */

import { ArrowLeft } from 'lucide-react'
import { useCallback } from 'react'
import { useMobileBackHandler } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { maintainedBy, type ManageTab } from './controller'
import { GoalTab } from './GoalTab'
import { RecordsTab } from './RecordsTab'
import { useSite, useSiteController } from './useSite'

const TABS: ManageTab[] = ['goal', 'records']

/** Why the owner cannot pause, sync or remove sources from here: nobody maintains them yet, or another Agent does. */
export function MaintainerNote() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const agents = useAgentBrowser((snapshot) => snapshot.agents)
  const spider = useSite((snapshot) => snapshot.spider)
  const who = maintainedBy(spider, agent)
  if (who === 'this' || !agent) return null
  const other = agents.find((item) => item.agentDid === spider?.maintainer?.agent)
  return (
    <div className="ab-manage-note" role="note" data-testid="ab-manage-maintainer" data-maintainer={who}>
      <p>
        {who === 'none'
          ? t('agentBrowser.manage.noMaintainerSources', 'No Agent maintains reading sources for you yet. Once {{name}} has added a website, it is managed here.', { name: agent.name })
          : t('agentBrowser.manage.otherMaintainerSources', 'Your sources are maintained by {{maintainer}}. They are paused, synced and removed in that Agent’s browser.', { maintainer: other?.name ?? spider?.maintainer?.agent ?? '' })}
      </p>
      {other ? <button type="button" className="ab-button" data-testid="ab-manage-switch" onClick={() => store.selectAgent(other.agentId)}>{t('agentBrowser.site.switchAgent', 'Switch')}</button> : null}
    </div>
  )
}

/** The pages of "manage"; the phone's Back leaves it. */
export function ManagePanel({ tab }: { tab: ManageTab }) {
  const controller = useSiteController()
  const { t } = useI18n()
  const close = useCallback(() => controller.closeManage(), [controller])
  useMobileBackHandler(close)
  const labels: Record<ManageTab, string> = {
    goal: t('agentBrowser.manage.tab.goal', 'Maintenance'),
    records: t('agentBrowser.manage.tab.records', 'Records'),
  }
  return (
    <section className="ab-manage" aria-label={t('agentBrowser.manage.title', 'Manage my reading')} data-testid="ab-manage" data-tab={tab}>
      <header className="ab-manage-head">
        <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.manage.back', 'Back to reading')} data-testid="ab-manage-back" onClick={close}><ArrowLeft size={18} aria-hidden /></button>
        <div className="ab-modes ab-manage-tabs" role="tablist" aria-label={t('agentBrowser.manage.title', 'Manage my reading')}>
          {TABS.map((item) => (
            <button key={item} type="button" role="tab" aria-selected={tab === item} className="ab-mode" data-testid={`ab-manage-tab-${item}`} onClick={() => controller.openManage(item)}>{labels[item]}</button>
          ))}
        </div>
      </header>
      {tab === 'goal' ? <GoalTab /> : <RecordsTab />}
    </section>
  )
}
