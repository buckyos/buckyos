/* What home says about the reading besides its lists: what needs the owner (upgrade requests, sources waiting for a
 * sign-in), websites and gardens being added, who maintains the sources and whether this Agent can. */

import { X } from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { maintainedBy, sourceOfAdd, type PendingAdd, type PendingGarden } from './controller'
import { displayState, upgradeStage, type Upgrade } from './data'
import { stageText } from './status'
import { useSite, useSiteController } from './useSite'

export function UpgradeNote({ upgrade }: { upgrade: Upgrade }) {
  const site = useSiteController()
  const { t } = useI18n()
  const stage = useSite((snapshot) => (snapshot.spider ? upgradeStage(snapshot.spider, upgrade, !!snapshot.upgradeWorks[upgrade.id]?.upstream) : 'open'))
  return (
    <div className="ab-site-note" data-tone={stage === 'open' || stage === 'waiting_decision' ? 'attention' : stage === 'processing' ? 'busy' : 'idle'} data-testid="ab-site-upgrade" data-upgrade={upgrade.id} data-stage={stage}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{upgrade.title}</p>
        <p className="ab-site-sub ab-site-clamp">{stage === 'open' ? upgrade.summary : stageText(t, stage)}</p>
      </div>
      <button type="button" className="ab-button" aria-haspopup="dialog" data-testid="ab-site-upgrade-open" onClick={() => site.openSheet({ kind: 'upgrade', id: upgrade.id })}>{t('agentBrowser.site.upgrade.review', 'Review')}</button>
    </div>
  )
}

/** A website the Agent was asked to add, until it is a source; one whose request could not be sent is tried again by the owner. */
export function AddNote({ add }: { add: PendingAdd }) {
  const site = useSiteController()
  const { t } = useI18n()
  const agents = useAgentBrowser((snapshot) => snapshot.agents)
  const source = useSite((snapshot) => sourceOfAdd(snapshot.spider, add))
  const name = agents.find((agent) => agent.agentId === add.agentId)?.name ?? add.agentId
  if (source) return null
  return (
    <div className="ab-site-note" data-tone={add.failed ? 'failed' : 'busy'} role="status" data-testid="ab-site-add" data-key={add.key} data-state={add.failed ? 'unsent' : 'asked'}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{t('agentBrowser.site.add.asked', 'Asked {{name}} to add {{site}}', { name, site: add.host })}</p>
        <p className="ab-site-sub">{add.failed ? t('agentBrowser.site.add.unsent', 'The request could not be sent.') : t('agentBrowser.site.add.waitingSource', 'It shows in your sources when the first articles are ready. You can keep reading.')}</p>
      </div>
      {add.failed ? <button type="button" className="ab-button" data-testid="ab-site-add-retry" onClick={() => site.retryAdd(add.key)}>{t('common.retry')}</button> : null}
      <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.site.add.remove', 'Stop waiting for {{site}}', { site: add.host })} data-testid="ab-site-add-remove" onClick={() => site.removeAdd(add.key)}><X size={16} aria-hidden /></button>
    </div>
  )
}

export function GardenNote({ garden }: { garden: PendingGarden }) {
  const site = useSiteController()
  const { t } = useI18n()
  const agents = useAgentBrowser((snapshot) => snapshot.agents)
  const name = agents.find((agent) => agent.agentId === garden.agentId)?.name ?? garden.agentId
  return (
    <div className="ab-site-note" data-tone={garden.failed ? 'failed' : 'busy'} role="status" data-testid="ab-garden-pending" data-name={garden.name} data-state={garden.failed ? 'unsent' : 'asked'}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{t('agentBrowser.site.garden.asked', 'Asked {{name}} to build {{garden}}', { name, garden: garden.title || garden.name })}</p>
        <p className="ab-site-sub">{garden.failed ? t('agentBrowser.site.add.unsent', 'The request could not be sent.') : t('agentBrowser.site.garden.waiting', 'It shows here once its App is installed. {{name}} tells you in the conversation how it goes.', { name })}</p>
      </div>
      {garden.failed ? <button type="button" className="ab-button" data-testid="ab-garden-pending-retry" onClick={() => site.retryGarden(garden.name)}>{t('common.retry')}</button> : null}
      <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.site.add.remove', 'Stop waiting for {{site}}', { site: garden.title || garden.name })} data-testid="ab-garden-pending-remove" onClick={() => site.removePendingGarden(garden.name)}><X size={16} aria-hidden /></button>
    </div>
  )
}

/**
 * What needs the owner: the open upgrade requests of the maintenance Goal, and the sources that wait for the owner's
 * sign-in on the original site (signed in here when this Agent's browser is the one that syncs them).
 */
export function OwnerNotes() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const spider = useSite((snapshot) => snapshot.spider)
  const feeds = useSite((snapshot) => snapshot.feeds)
  if (!spider) return null
  const mine = maintainedBy(spider, agent) === 'this'
  const signIns = spider.sources.filter((source) => displayState(spider, source, feeds[source.id] ?? null) === 'needs_login')
  return (
    <>
      {spider.upgrades.filter((upgrade) => upgrade.state === 'open').map((upgrade) => <UpgradeNote key={upgrade.id} upgrade={upgrade} />)}
      {signIns.map((source) => {
        const login = feeds[source.id]?.status.login_url || source.home_url
        return (
          <div key={source.id} className="ab-site-note" data-tone="attention" data-testid="ab-site-login" data-source={source.id}>
            <span className="ab-site-dot" aria-hidden />
            <div className="ab-site-text">
              <p className="ab-site-main">{source.title}</p>
              <p className="ab-site-sub">{t('agentBrowser.site.needsLogin', 'Needs you to sign in on the original site')}</p>
            </div>
            {mine && login ? <button type="button" className="ab-button" data-testid="ab-site-login-open" onClick={() => store.openInPage(login)}>{t('agentBrowser.home.signIn', 'Sign in')}</button> : null}
          </div>
        )
      })}
    </>
  )
}

/** Who maintains the sources, when it is not this Agent, and whether this Agent can keep any. */
export function SourceNotes() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const agents = useAgentBrowser((snapshot) => snapshot.agents)
  const spider = useSite((snapshot) => snapshot.spider)
  if (!agent) return null
  const maintainer = spider?.maintainer && spider.maintainer.agent !== agent.agentDid ? spider.maintainer.agent : null
  const other = maintainer ? agents.find((item) => item.agentDid === maintainer) : undefined
  return (
    <>
      {maintainer ? (
        <div className="ab-site-note" data-tone="idle" data-testid="ab-site-maintainer">
          <span className="ab-site-dot" aria-hidden />
          <div className="ab-site-text">
            <p className="ab-site-sub">{t('agentBrowser.site.otherMaintainerSources', 'Your sources are maintained by {{maintainer}}, not by {{name}}.', { maintainer: other?.name ?? maintainer, name: agent.name })}</p>
          </div>
          {other ? <button type="button" className="ab-button" data-testid="ab-site-maintainer-switch" onClick={() => store.selectAgent(other.agentId)}>{t('agentBrowser.site.switchAgent', 'Switch')}</button> : null}
        </div>
      ) : null}
      {agent.readOnly ? (
        <div className="ab-site-note" data-tone="idle" data-testid="ab-site-read-only">
          <span className="ab-site-dot" aria-hidden />
          <div className="ab-site-text">
            <p className="ab-site-sub">{t('agentBrowser.site.readOnlySources', '{{name}} has read-only access, so it cannot keep reading sources: it cannot save what it collects.', { name: agent.name })}</p>
          </div>
        </div>
      ) : null}
    </>
  )
}
