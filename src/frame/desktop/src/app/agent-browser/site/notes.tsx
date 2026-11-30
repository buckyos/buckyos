/* What concerns the reading as a whole, at the top of home: websites and gardens being added, upgrade requests about
 * no single source, who maintains the sources and whether this Agent can. */

import { X } from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { sourceOfAdd, type PendingAdd, type PendingGarden } from './controller'
import { openUpgrades, type Upgrade } from './data'
import { useSite, useSiteController } from './useSite'

export function UpgradeNote({ upgrade }: { upgrade: Upgrade }) {
  const site = useSiteController()
  const { t } = useI18n()
  return (
    <div className="ab-site-note" data-tone="attention" data-testid="ab-site-upgrade" data-upgrade={upgrade.id}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{upgrade.title}</p>
        <p className="ab-site-sub ab-site-clamp">{upgrade.summary}</p>
      </div>
      <button type="button" className="ab-button" aria-haspopup="dialog" data-testid="ab-site-upgrade-open" onClick={() => site.openSheet({ kind: 'upgrade', id: upgrade.id })}>{t('agentBrowser.site.upgrade.review', 'Review')}</button>
    </div>
  )
}

function AddNote({ add }: { add: PendingAdd }) {
  const site = useSiteController()
  const { t } = useI18n()
  const agents = useAgentBrowser((snapshot) => snapshot.agents)
  const source = useSite((snapshot) => sourceOfAdd(snapshot.spider, add))
  const name = agents.find((agent) => agent.agentId === add.agentId)?.name ?? add.agentId
  const state = add.failed ? 'unsent' : source ? 'preparing' : add.state
  const main = source
    ? t('agentBrowser.site.add.preparing', '{{name}} is preparing {{site}}', { name, site: source.title })
    : add.state === 'asked'
      ? t('agentBrowser.site.add.asked', 'Asked {{name}} to add {{site}}', { name, site: add.host })
      : t('agentBrowser.site.add.queued', '{{site}} waits for its turn', { site: add.host })
  const sub = add.failed
    ? t('agentBrowser.site.add.unsent', 'The request could not be sent.')
    : add.state === 'asked'
      ? t('agentBrowser.site.add.waitingSource', 'It shows in your sources when the first articles are ready. You can keep reading.')
      : t('agentBrowser.site.add.queuedHint', 'Websites are added one at a time.')
  return (
    <div className="ab-site-note" data-tone={add.failed ? 'failed' : add.state === 'asked' ? 'busy' : 'idle'} role="status" data-testid="ab-site-add" data-key={add.key} data-state={state}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{main}</p>
        <p className="ab-site-sub">{sub}</p>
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

/** What concerns all of the sources: websites being added, upgrade requests about no single source, and who can maintain them. */
export function SiteNotes() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const agents = useAgentBrowser((snapshot) => snapshot.agents)
  const spider = useSite((snapshot) => snapshot.spider)
  const adds = useSite((snapshot) => snapshot.adds)
  if (!agent) return null
  const maintainer = spider?.maintainer && spider.maintainer.agent !== agent.agentDid ? spider.maintainer.agent : null
  const other = maintainer ? agents.find((item) => item.agentDid === maintainer) : undefined
  return (
    <>
      {adds.map((add) => <AddNote key={add.key} add={add} />)}
      {spider ? openUpgrades(spider, null).map((upgrade) => <UpgradeNote key={upgrade.id} upgrade={upgrade} />) : null}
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
