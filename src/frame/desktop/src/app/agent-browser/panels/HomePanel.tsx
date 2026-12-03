/* Home (Agent browser product upgrade TODO §3.6): drawn by the App, not a tab of the browser, and showing it neither
 * starts the browser nor connects the screen. Six blocks — news and status, the Agent's to-dos, papers and gardens,
 * websites signed in to, sources, stats. On a wide window the state (news and status, stats) is a narrow column beside
 * the entries; on a narrow one, one column in that order. */

import { X } from 'lucide-react'
import { useEffect } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useHomeController } from '../home/useHome'
import { CardsBlock } from '../home/CardsBlock'
import { SignInsBlock } from '../home/SignInsBlock'
import { SourcesBlock } from '../home/SourcesBlock'
import { StatsBlock } from '../home/StatsBlock'
import { StatusBlock } from '../home/StatusBlock'
import { TasksBlock } from '../home/TasksBlock'
import type { SiteNotice } from '../site/controller'
import { GardenSheet } from '../site/GardenSheet'
import { ManagePanel } from '../site/ManagePanel'
import { NewGardenSheet } from '../site/NewGardenSheet'
import { StartSheet } from '../site/SiteStart'
import { SourceSheet } from '../site/SourceSheet'
import { UpgradeSheet } from '../site/UpgradeSheet'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser } from '../store/context'
import '../site/site.css'
import '../home/home.css'

type Translate = ReturnType<typeof useI18n>['t']

function noticeText(t: Translate, notice: SiteNotice, name: string): string {
  const variables = { name, detail: notice.detail }
  switch (notice.kind) {
    case 'add_unsent':
      return t('agentBrowser.site.notice.addUnsent', '{{name}} could not be asked to add {{detail}}: the conversation is not available right now.', variables)
    case 'upgrade_unsent':
      return t('agentBrowser.site.notice.upgradeUnsent', '{{name}} could not be asked for the upgrade: the conversation is not available right now.', variables)
    case 'upgrade_unsaved':
      return t('agentBrowser.site.notice.upgradeUnsaved', 'Your answer could not be saved. Try again.')
    case 'add_again':
      return t('agentBrowser.site.notice.addAgain', '{{name}} was asked to try adding {{detail}} again.', variables)
    case 'remove_unsent':
      return t('agentBrowser.site.notice.removeUnsent', '{{name}} could not be asked to remove {{detail}}: the conversation is not available right now.', variables)
    case 'garden_unsent':
      return t('agentBrowser.site.notice.gardenUnsent', '{{name}} could not be asked to build {{detail}}: the conversation is not available right now.', variables)
    case 'check_unsent':
      return t('agentBrowser.home.notice.checkUnsent', '{{name}} could not be asked to check {{detail}}: the conversation is not available right now.', variables)
    case 'action_failed':
      return notice.detail ? t('agentBrowser.site.notice.actionFailed', 'That did not work: {{detail}}', variables) : t('agentBrowser.site.notice.actionFailedPlain', 'That did not work. Try again.')
  }
}

function Notice() {
  const site = useSiteController()
  const { t } = useI18n()
  const notice = useSite((snapshot) => snapshot.notice)
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  if (!notice) return null
  return (
    <div className="ab-notes">
      <div key={notice.id} className="ab-note" role={notice.kind === 'add_again' ? 'status' : 'alert'} data-testid="ab-site-notice" data-kind={notice.kind}>
        <p className="ab-note-text">{noticeText(t, notice, name)}</p>
        <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.dismiss', 'Dismiss')} data-testid="ab-site-notice-dismiss" onClick={() => site.dismissNotice()}><X size={16} aria-hidden /></button>
      </div>
    </div>
  )
}

/** `hidden`: the page is on the stage; home stays where it was for the way back. */
export function HomePanel({ hidden }: { hidden: boolean }) {
  const site = useSiteController()
  const home = useHomeController()
  const status = useSite((snapshot) => snapshot.status)
  const sheet = useSite((snapshot) => snapshot.sheet)
  const manage = useSite((snapshot) => snapshot.manage)
  // Home's own reads follow it being shown; subscribing keeps its controller following the Agent.
  useEffect(() => home.subscribe(() => undefined), [home])
  useEffect(() => {
    site.setShown(!hidden)
    home.setShown(!hidden)
    return () => {
      site.setShown(false)
      home.setShown(false)
    }
  }, [site, home, hidden])
  const closeSheet = () => site.openSheet(null)
  return (
    <div className="ab-home" hidden={hidden} data-testid="ab-home" data-status={status}>
      <div className="ab-homeview" data-testid="ab-home-view">
        <div className="ab-home-columns">
          <div className="ab-home-narrow">
            <StatusBlock />
            <StatsBlock />
          </div>
          <div className="ab-home-wide">
            <TasksBlock />
            <CardsBlock />
            <SignInsBlock />
            <SourcesBlock />
          </div>
        </div>
      </div>
      {manage ? <ManagePanel tab={manage} /> : null}
      <Notice />
      {sheet?.kind === 'start' ? <StartSheet onClose={closeSheet} />
        : sheet?.kind === 'upgrade' ? <UpgradeSheet id={sheet.id} onClose={closeSheet} />
        : sheet?.kind === 'source' ? <SourceSheet key={sheet.id} id={sheet.id} onClose={closeSheet} />
        : sheet?.kind === 'garden' ? <GardenSheet key={sheet.id} id={sheet.id} onClose={closeSheet} />
        : sheet?.kind === 'new_garden' ? <NewGardenSheet onClose={closeSheet} />
        : null}
    </div>
  )
}
