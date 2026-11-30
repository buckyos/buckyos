/* Home: the owner's reading in two blocks (Spider–garden split TODO §3.11). The sources: the Agent's, each with what
 * it is doing (one press opens it), and the ones HomeStation fetches by itself, shown as they are. The gardens: the
 * owner's garden Apps with the sources each reads, and a new one. Under them, the way to the maintenance and the
 * records. */

import { ChevronRight, History, Plus, Sprout, Wrench } from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import { useAgentBrowser } from '../store/context'
import { jobOf } from './controller'
import { displayState } from './data'
import { GardenNote, SiteNotes } from './notes'
import { gardenName, type GardenApp } from './services'
import { SiteStart } from './SiteStart'
import { addedText, homeStationText, SOURCE_TONES, sourceText } from './status'
import { useSite, useSiteController } from './useSite'

function AgentSources() {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const spider = useSite((snapshot) => snapshot.spider)
  const feeds = useSite((snapshot) => snapshot.feeds)
  const jobs = useSite((snapshot) => snapshot.jobs)
  const acting = useSite((snapshot) => snapshot.acting)
  const synced = useSite((snapshot) => snapshot.synced)
  const removing = useSite((snapshot) => snapshot.removing)
  if (!spider || spider.sources.length === 0) return <SiteStart />
  return (
    <ul className="ab-list" data-testid="ab-source-list">
      {spider.sources.map((item) => {
        // What a website that was added is doing is in its feed: until that was read, the row says nothing about it.
        const read = item.id in feeds || item.state !== 'active'
        const state = displayState(spider, item, feeds[item.id] ?? null)
        const running = jobs?.find((job) => job.job_id === jobOf(item))?.running === true
        const doing = removing.includes(item.id) ? t('agentBrowser.manage.source.removing', '{{name}} was asked to remove it', { name })
          : running || acting[item.id] === 'sync' ? t('agentBrowser.manage.source.syncing', 'Syncing…')
          : item.id in synced ? t('agentBrowser.manage.source.syncAsked', 'A sync was asked for')
          : ''
        const added = addedText(t, item)
        return (
          <li key={item.id}>
            <button type="button" className="ab-list-item ab-source-row" aria-haspopup="dialog" data-tone={read ? SOURCE_TONES[state] : undefined} data-testid="ab-source" data-source={item.id} data-state={read ? state : undefined} data-doing={doing ? 'true' : undefined} onClick={() => controller.openSheet({ kind: 'source', id: item.id })}>
              <span className="ab-site-dot" aria-hidden />
              <span className="ab-list-text">
                <span className="ab-list-title">{item.title}</span>
                <span className="ab-list-detail">{read ? sourceText(t, locale, state, item, feeds[item.id] ?? null) : '…'}</span>
                {added ? <span className="ab-list-detail" data-testid="ab-source-added">{added}</span> : null}
                {doing ? <span className="ab-list-detail ab-source-doing">{doing}</span> : null}
              </span>
            </button>
          </li>
        )
      })}
    </ul>
  )
}

/** What HomeStation fetches by itself: shown here so that the owner sees every source in one place, managed in HomeStation. */
function HomeStationSources() {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const sources = useSite((snapshot) => snapshot.homestation)
  if (!sources || sources.length === 0) return null
  return (
    <div className="ab-reading-sub" data-testid="ab-homestation-sources">
      <div className="ab-reading-subhead">
        <h3 className="ab-list-heading">{t('agentBrowser.site.homestation.title', 'Fetched by HomeStation')}</h3>
        <button type="button" className="ab-link-button" data-testid="ab-homestation-open" onClick={() => void controller.openHomeStation()}>{t('agentBrowser.site.homestation.open', 'Manage in HomeStation')}</button>
      </div>
      <ul className="ab-list ab-manage-rows">
        {sources.map((source) => {
          const { tone, text } = homeStationText(t, locale, source)
          return (
            <li key={source.id} className="ab-manage-row" data-tone={tone} data-testid="ab-homestation-source" data-source={source.id}>
              <span className="ab-site-dot" aria-hidden />
              <span className="ab-list-text">
                <span className="ab-list-title">{source.name}</span>
                <span className="ab-list-detail">{source.kind === 'rss' ? t('agentBrowser.site.homestation.rss', 'RSS') : t('agentBrowser.site.homestation.website', 'Website')} · {text}</span>
              </span>
            </li>
          )
        })}
      </ul>
    </div>
  )
}

function GardenRow({ garden }: { garden: GardenApp }) {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const spider = useSite((snapshot) => snapshot.spider)
  const grant = spider?.gardens[garden.id]
  const reads = (grant?.sources ?? []).map((id) => spider?.sources.find((source) => source.id === id)?.title).filter((title): title is string => !!title)
  return (
    <li>
      <button type="button" className="ab-list-item ab-garden-row" aria-haspopup="dialog" data-testid="ab-garden" data-garden={garden.id} data-sources={reads.length} onClick={() => controller.openSheet({ kind: 'garden', id: garden.id })}>
        {garden.iconUrl ? <img className="ab-garden-icon" src={garden.iconUrl} alt="" /> : <span className="ab-garden-icon" aria-hidden><Sprout size={18} /></span>}
        <span className="ab-list-text">
          <span className="ab-list-title">{gardenName(garden, locale, grant?.title)}</span>
          <span className="ab-list-detail">{reads.length > 0 ? t('agentBrowser.site.garden.reads', 'Reads {{sources}}', { sources: reads.join(t('agentBrowser.site.listSeparator', ', ')) }) : t('agentBrowser.site.garden.readsNothing', 'Reads no source yet')}</span>
        </span>
        <ChevronRight size={18} aria-hidden />
      </button>
    </li>
  )
}

function Gardens() {
  const controller = useSiteController()
  const { t } = useI18n()
  const gardens = useSite((snapshot) => snapshot.gardens)
  const pending = useSite((snapshot) => snapshot.pendingGardens)
  const readOnly = useAgentBrowser((snapshot) => snapshot.agent?.readOnly ?? false)
  return (
    <section className="ab-reading-block" data-testid="ab-home-gardens" aria-labelledby="ab-reading-gardens-title">
      <header className="ab-reading-head">
        <h2 id="ab-reading-gardens-title">{t('agentBrowser.site.gardens.title', 'Gardens')}</h2>
        <button type="button" className="ab-button" disabled={readOnly} aria-haspopup="dialog" data-testid="ab-garden-new" onClick={() => controller.openSheet({ kind: 'new_garden' })}><Plus size={16} aria-hidden />{t('agentBrowser.site.newGarden.title', 'New secret garden')}</button>
      </header>
      {pending.map((garden) => <GardenNote key={garden.name} garden={garden} />)}
      {gardens === null ? <p className="ab-reading-empty" data-testid="ab-gardens-unavailable">{t('agentBrowser.site.gardens.unavailable', 'Your Apps could not be read, so your gardens are not shown.')}</p>
        : gardens.length === 0 ? <p className="ab-reading-empty" data-testid="ab-gardens-empty">{t('agentBrowser.site.gardens.empty', 'A garden is a reading website of your own: the sources you choose, laid out as you like, for you or the people you invite.')}</p>
        : <ul className="ab-list" data-testid="ab-garden-list">{gardens.map((garden) => <GardenRow key={garden.id} garden={garden} />)}</ul>}
    </section>
  )
}

export function ReadingHome() {
  const controller = useSiteController()
  const { t } = useI18n()
  const started = useSite((snapshot) => (snapshot.spider?.sources.length ?? 0) > 0)
  return (
    <div className="ab-reading" data-testid="ab-home-reading">
      <div className="ab-reading-notes"><SiteNotes /></div>
      <section className="ab-reading-block" data-testid="ab-home-sources" aria-labelledby="ab-reading-sources-title">
        <header className="ab-reading-head">
          <h2 id="ab-reading-sources-title">{t('agentBrowser.site.sources.title', 'Sources')}</h2>
          {started ? <button type="button" className="ab-button" aria-haspopup="dialog" data-testid="ab-source-add" onClick={() => controller.openSheet({ kind: 'start' })}><Plus size={16} aria-hidden />{t('agentBrowser.site.start.sheetTitle', 'Add a website')}</button> : null}
        </header>
        <AgentSources />
        <HomeStationSources />
      </section>
      <Gardens />
      <ul className="ab-list ab-reading-more">
        <li>
          <button type="button" className="ab-list-item" data-testid="ab-home-maintenance" onClick={() => controller.openManage('goal')}>
            <Wrench size={18} aria-hidden />
            <span className="ab-list-text">
              <span className="ab-list-title">{t('agentBrowser.manage.tab.goal', 'Maintenance')}</span>
              <span className="ab-list-detail">{t('agentBrowser.site.more.maintenance', 'The Goal that keeps your sources up to date, and its jobs')}</span>
            </span>
            <ChevronRight size={18} aria-hidden />
          </button>
        </li>
        <li>
          <button type="button" className="ab-list-item" data-testid="ab-home-records" onClick={() => controller.openManage('records')}>
            <History size={18} aria-hidden />
            <span className="ab-list-text">
              <span className="ab-list-title">{t('agentBrowser.manage.tab.records', 'Records')}</span>
              <span className="ab-list-detail">{t('agentBrowser.site.more.records', 'What is recorded about your reading')}</span>
            </span>
            <ChevronRight size={18} aria-hidden />
          </button>
        </li>
      </ul>
    </div>
  )
}
