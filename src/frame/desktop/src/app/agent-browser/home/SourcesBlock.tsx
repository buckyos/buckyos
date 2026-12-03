/* Block 5 of home (TODO §3.6): the sources. The Agent's, each with what it is doing — one press shows everything it
 * brought in HomeStation, ⋯ opens what can be done about it (sync, pause, remove) — the websites the Agent was asked to
 * add, and the ones HomeStation fetches by itself. Before there is one, the ways to start. The sources are the
 * owner's: they show in any Agent's browser, changed only in the maintaining Agent's. */

import { MoreHorizontal, Plus, Wrench } from 'lucide-react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { jobOf } from '../site/controller'
import { displayState } from '../site/data'
import { AddNote, SourceNotes } from '../site/notes'
import { SiteStart } from '../site/SiteStart'
import { addedText, homeStationText, SOURCE_TONES, sourceText } from '../site/status'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser } from '../store/context'
import { Block } from './Block'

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
          <li key={item.id} className="ab-card-row">
            <button type="button" className="ab-list-item ab-source-row" data-tone={read ? SOURCE_TONES[state] : undefined} data-testid="ab-source" data-source={item.id} data-state={read ? state : undefined} data-doing={doing ? 'true' : undefined} onClick={() => controller.openSourceFeeds(item.id)}>
              <span className="ab-site-dot" aria-hidden />
              <span className="ab-list-text">
                <span className="ab-list-title">{item.title}</span>
                <span className="ab-list-detail">{read ? sourceText(t, locale, state, item, feeds[item.id] ?? null) : '…'}</span>
                {added ? <span className="ab-list-detail" data-testid="ab-source-added">{added}</span> : null}
                {doing ? <span className="ab-list-detail ab-source-doing">{doing}</span> : null}
              </span>
            </button>
            <button type="button" className="ab-icon-button" aria-haspopup="dialog" aria-label={t('agentBrowser.home.sources.more', 'Manage {{site}}', { site: item.title })} data-testid="ab-source-more" data-source={item.id} onClick={() => controller.openSheet({ kind: 'source', id: item.id })}><MoreHorizontal size={18} aria-hidden /></button>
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
      <ul className="ab-list">
        {sources.map((source) => {
          const { tone, text } = homeStationText(t, locale, source)
          return (
            <li key={source.id}>
              <button type="button" className="ab-list-item ab-source-row" data-tone={tone} data-testid="ab-homestation-source" data-source={source.id} onClick={() => controller.openFeeds({ kind: 'homestation', id: source.id, title: source.name })}>
                <span className="ab-site-dot" aria-hidden />
                <span className="ab-list-text">
                  <span className="ab-list-title">{source.name}</span>
                  <span className="ab-list-detail">{source.kind === 'rss' ? t('agentBrowser.site.homestation.rss', 'RSS') : t('agentBrowser.site.homestation.website', 'Website')} · {text}</span>
                </span>
              </button>
            </li>
          )
        })}
      </ul>
    </div>
  )
}

export function SourcesBlock() {
  const controller = useSiteController()
  const { t } = useI18n()
  const status = useSite((snapshot) => snapshot.status)
  const started = useSite((snapshot) => (snapshot.spider?.sources.length ?? 0) > 0)
  const adds = useSite((snapshot) => snapshot.adds)
  return (
    <Block
      name="sources"
      title={t('agentBrowser.site.sources.title', 'Sources')}
      actions={<>
        <button type="button" className="ab-button" data-testid="ab-home-maintenance" onClick={() => controller.openManage('goal')}><Wrench size={16} aria-hidden />{t('agentBrowser.manage.tab.goal', 'Maintenance')}</button>
        {started ? <button type="button" className="ab-button" aria-haspopup="dialog" aria-label={t('agentBrowser.site.start.sheetTitle', 'Add a website')} data-testid="ab-source-add" onClick={() => controller.openSheet({ kind: 'start' })}><Plus size={16} aria-hidden />{t('agentBrowser.home.sources.add', 'Website')}</button> : null}
      </>}
    >
      <div className="ab-block-notes">
        <SourceNotes />
        {adds.map((add) => <AddNote key={add.key} add={add} />)}
      </div>
      {status === 'loading' ? <div className="ab-block-loading" data-testid="ab-site-loading"><LoadingOrb size={28} /></div>
        : status === 'failed' ? (
          <div className="ab-site-note" data-tone="failed" role="alert" data-testid="ab-site-failed">
            <span className="ab-site-dot" aria-hidden />
            <div className="ab-site-text">
              <p className="ab-site-main">{t('agentBrowser.site.failed.titleSources', 'Your reading sources could not be read')}</p>
              <p className="ab-site-sub">{t('agentBrowser.site.failed.hint', 'Check your connection to the Zone, then try again.')}</p>
            </div>
            <button type="button" className="ab-button" data-testid="ab-site-retry" onClick={() => void controller.load()}>{t('common.retry')}</button>
          </div>
        ) : <AgentSources />}
      <HomeStationSources />
    </Block>
  )
}
