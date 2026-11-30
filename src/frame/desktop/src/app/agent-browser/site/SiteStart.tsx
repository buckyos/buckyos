/* Where the reading starts (and what "add a website" offers later): a recommended source with one press, importing
 * the bookmarks of another browser, opening a website to add it from there, or telling the Agent in the conversation
 * what to read. */

import { BookmarkPlus, Globe, MessageSquare, Plus } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { usePickFiles } from '../../../sysdlg/select/pickFiles'
import { Sheet } from '../shell/Sheet'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { bookmarkSites, type BookmarkSite } from './bookmarks'
import { sourceOf } from './data'
import { useSite, useSiteController } from './useSite'

const PICKER_ID = 'agent-browser-bookmarks'

/** The websites of a bookmarks file: the owner ticks the ones to read (none to begin with); they are added one at a time. */
function BookmarkSheet({ sites, onClose }: { sites: BookmarkSite[]; onClose: () => void }) {
  const controller = useSiteController()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const spider = useSite((snapshot) => snapshot.spider)
  const adds = useSite((snapshot) => snapshot.adds)
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const taken = (item: BookmarkSite) => (spider && sourceOf(spider, item.url) ? 'added' : adds.some((add) => add.host === item.host) ? 'pending' : null)
  const toggle = (host: string) => setChosen((before) => {
    const next = new Set(before)
    if (!next.delete(host)) next.add(host)
    return next
  })
  const add = () => {
    controller.queueAdds(sites.filter((item) => chosen.has(item.host)).map(({ url, title }) => ({ url, title })))
    onClose()
  }
  return (
    <Sheet
      testId="ab-bookmarks-sheet"
      title={t('agentBrowser.site.bookmarks.title', 'Websites in your bookmarks')}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-bookmarks-cancel" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="ab-button ab-button-primary" disabled={chosen.size === 0} data-testid="ab-bookmarks-add" onClick={add}>{t('agentBrowser.site.bookmarks.add', 'Add selected: {{count}}', { count: chosen.size })}</button>
      </>}
    >
      {sites.length === 0 ? <p className="ab-sheet-empty" data-testid="ab-bookmarks-empty">{t('agentBrowser.site.bookmarks.empty', 'This file has no bookmarks of websites. Export your bookmarks from a browser as an HTML file and choose that.')}</p> : (
        <>
          <p className="ab-dialog-message">{t('agentBrowser.site.bookmarks.hint', 'Tick the websites you want to read here. {{name}} adds them one at a time; each takes a few minutes.', { name })}</p>
          <ul className="ab-list" data-testid="ab-bookmarks-list">
            {sites.map((item) => {
              const state = taken(item)
              return (
                <li key={item.host}>
                  <button type="button" role="checkbox" aria-checked={chosen.has(item.host)} disabled={state !== null} className="ab-list-item" data-testid="ab-bookmark" data-host={item.host} data-taken={state ?? undefined} onClick={() => toggle(item.host)}>
                    <span className="ab-check" aria-hidden />
                    <span className="ab-list-text">
                      <span className="ab-list-title">{item.host}</span>
                      <span className="ab-list-detail">
                        {state === 'added' ? t('agentBrowser.site.bookmarks.added', 'Already in your reading')
                          : state === 'pending' ? t('agentBrowser.site.bookmarks.pending', 'Being added')
                          : item.count > 1 ? t('agentBrowser.site.bookmarks.count', 'Bookmarks: {{count}}', { count: item.count }) : item.title}
                      </span>
                    </span>
                  </button>
                </li>
              )
            })}
          </ul>
        </>
      )}
    </Sheet>
  )
}

/**
 * The three starting points: `list` shows them, `over` is what one of them put over the App (the bookmarks of the
 * file that was chosen; null with nothing), `away` is true while the system file picker is up. `onChosen` runs when
 * the owner is done here.
 */
function useStartPoints(onChosen?: () => void): { list: ReactNode; over: ReactNode; away: boolean } {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const pickFiles = usePickFiles(PICKER_ID)
  const [bookmarks, setBookmarks] = useState<BookmarkSite[] | null>(null)
  const [picking, setPicking] = useState(false)
  const importBookmarks = async () => {
    setPicking(true)
    try {
      const picked = await pickFiles({ accept: '.html,.htm,text/html', title: t('agentBrowser.site.start.pickBookmarks', 'Choose a bookmarks file (HTML)') })
      if (picked?.length) setBookmarks(bookmarkSites(await picked[0].text()))
    } catch {
      setBookmarks([])
    } finally {
      setPicking(false)
    }
  }
  // Reflow is beside the address on a desktop, in the title row's "more" menu on a phone.
  const openHint = useFormFactor() === 'mobile'
    ? t('agentBrowser.site.start.openHintPhone', 'Go to a website you read, then choose Reflow in the ⋯ menu.')
    : t('agentBrowser.site.start.openHint', 'Go to a website you read, then press Reflow beside its address.')
  const points = [
    { id: 'bookmarks', icon: <BookmarkPlus size={20} aria-hidden />, title: t('agentBrowser.site.start.bookmarks', 'Import bookmarks'), detail: t('agentBrowser.site.start.bookmarksHint', 'Pick the websites to read from the bookmarks file of another browser.'), run: () => void importBookmarks() },
    { id: 'open', icon: <Globe size={20} aria-hidden />, title: t('agentBrowser.site.start.open', 'Open a website'), detail: openHint, run: () => { onChosen?.(); store.setMode('page') } },
    { id: 'chat', icon: <MessageSquare size={20} aria-hidden />, title: t('agentBrowser.site.start.chat', 'Tell {{name}}', { name }), detail: t('agentBrowser.site.start.chatHint', 'Say in the conversation which websites you want to read.'), run: () => { onChosen?.(); store.setChatOpen(true) } },
  ]
  const list = (
    <ul className="ab-list ab-start-points" data-testid="ab-start-points">
      {points.map((point) => (
        <li key={point.id}>
          <button type="button" className="ab-list-item ab-start-point" disabled={picking} data-testid={`ab-start-${point.id}`} onClick={point.run}>
            {point.icon}
            <span className="ab-list-text">
              <span className="ab-list-title">{point.title}</span>
              <span className="ab-list-detail">{point.detail}</span>
            </span>
          </button>
        </li>
      ))}
    </ul>
  )
  const over = bookmarks && !picking ? <BookmarkSheet sites={bookmarks} onClose={() => { setBookmarks(null); onChosen?.() }} /> : null
  return { list, over, away: picking }
}

/** The recommended sources, by topic: one press asks the Agent to install the sample package as it is. */
export function RecommendedSources() {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const recommended = useSite((snapshot) => snapshot.recommended)
  const spider = useSite((snapshot) => snapshot.spider)
  const adds = useSite((snapshot) => snapshot.adds)
  const readOnly = useAgentBrowser((snapshot) => snapshot.agent?.readOnly ?? false)
  if (!recommended || recommended.sources.length === 0) return null
  const topic = (id: string) => {
    const title = recommended.topics.find((item) => item.id === id)?.title ?? {}
    return title[locale] ?? title[locale.split('-')[0]] ?? title.en ?? id
  }
  return (
    <section className="ab-recommended" data-testid="ab-recommended">
      <h3 className="ab-list-heading">{t('agentBrowser.site.recommended.title', 'Recommended to start with')}</h3>
      <ul className="ab-list">
        {recommended.sources.map((source) => {
          const state = spider?.sources.some((item) => item.id === source.id) ? 'added' : adds.some((add) => add.key === source.id) ? 'pending' : null
          return (
            <li key={source.id} className="ab-recommended-row" data-testid="ab-recommended-source" data-source={source.id} data-taken={state ?? undefined}>
              <span className="ab-list-text">
                <span className="ab-list-title">{source.title}</span>
                <span className="ab-list-detail">
                  {state === 'added' ? t('agentBrowser.site.bookmarks.added', 'Already in your reading')
                    : state === 'pending' ? t('agentBrowser.site.bookmarks.pending', 'Being added')
                    : source.topics.map(topic).join(t('agentBrowser.site.listSeparator', ', '))}
                </span>
              </span>
              <button type="button" className="ab-button" disabled={state !== null || readOnly} aria-label={t('agentBrowser.site.recommended.add', 'Add {{site}}', { site: source.title })} data-testid="ab-recommended-add" onClick={() => controller.requestPreset(source)}>
                <Plus size={16} aria-hidden />{t('agentBrowser.site.add.confirm', 'Add')}
              </button>
            </li>
          )
        })}
      </ul>
    </section>
  )
}

/** The sources before there is one: what they are for, the recommended ones, and the three other ways to start. */
export function SiteStart() {
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const { list, over } = useStartPoints()
  return (
    <div className="ab-start" data-testid="ab-site-start">
      <p className="ab-start-hint">{t('agentBrowser.site.start.hintSources', '{{name}} reads the websites you choose, in your language. Their articles go to your HomeStation and into the gardens you make. Start with a few websites:', { name })}</p>
      <RecommendedSources />
      <h3 className="ab-list-heading">{t('agentBrowser.site.start.other', 'Or')}</h3>
      {list}
      {over}
    </div>
  )
}

/** "Add a website": the recommended sources and the three ways. The file picker and the bookmarks show instead of this panel, not over it. */
export function StartSheet({ onClose }: { onClose: () => void }) {
  const { t } = useI18n()
  const { list, over, away } = useStartPoints(onClose)
  if (away) return null
  return over ?? <Sheet testId="ab-start-sheet" title={t('agentBrowser.site.start.sheetTitle', 'Add a website')} onClose={onClose}><RecommendedSources />{list}</Sheet>
}
