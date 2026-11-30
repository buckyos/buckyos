/* Home mode: the owner's reading — the sources and the gardens — and a page tidied by itself when the owner opened
 * one. Nothing here needs the browser: the reading is read from the owner's Spider library and the Zone's services. */

import { X } from 'lucide-react'
import { useEffect } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import type { SiteNotice } from '../site/controller'
import { GardenSheet } from '../site/GardenSheet'
import { ManagePanel } from '../site/ManagePanel'
import { NewGardenSheet } from '../site/NewGardenSheet'
import { ReadingHome } from '../site/ReadingHome'
import { StartSheet } from '../site/SiteStart'
import { SourceSheet } from '../site/SourceSheet'
import { UpgradeSheet } from '../site/UpgradeSheet'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser } from '../store/context'
import { ReflowPanel } from './ReflowPanel'
import '../site/site.css'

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

/** `hidden`: another mode is on the stage; what was being read stays where it was for the way back. */
export function HomePanel({ hidden }: { hidden: boolean }) {
  const site = useSiteController()
  const { t } = useI18n()
  const status = useSite((snapshot) => snapshot.status)
  const place = useSite((snapshot) => snapshot.place)
  const sheet = useSite((snapshot) => snapshot.sheet)
  const manage = useSite((snapshot) => snapshot.manage)
  useEffect(() => {
    site.setShown(!hidden)
    return () => site.setShown(false)
  }, [site, hidden])
  const tidied = place.kind === 'page'
  const closeSheet = () => site.openSheet(null)
  return (
    <div className="ab-home" hidden={hidden} data-testid="ab-home" data-status={status} data-place={place.kind}>
      {tidied ? <ReflowPanel /> : null}
      <div className="ab-home-site" hidden={tidied}>
        {status === 'loading' ? <div className="ab-message" data-testid="ab-site-loading"><LoadingOrb size={36} /></div>
          : status === 'failed' ? (
            <div className="ab-message" role="alert" data-testid="ab-site-failed">
              <p className="ab-message-title">{t('agentBrowser.site.failed.titleSources', 'Your reading sources could not be read')}</p>
              <p className="ab-message-detail">{t('agentBrowser.site.failed.hint', 'Check your connection to the Zone, then try again.')}</p>
              <button type="button" className="ab-button" data-testid="ab-site-retry" onClick={() => void site.load()}>{t('common.retry')}</button>
            </div>
          ) : <ReadingHome />}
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
