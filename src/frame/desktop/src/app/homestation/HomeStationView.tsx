import { ExternalLink, Link2, PanelRight } from 'lucide-react'
import { type CSSProperties, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { WindowDialogProvider } from '../../desktop/windows/dialogs'
import { useMobileBackHandler, useWindowMenu } from '../../desktop/windows/MobileNavContext'
import { useI18n } from '../../i18n/provider'
import { useFormFactor } from '../../models/DesktopUIDataModel'
import { useStandalonePage } from '../standalone/context'
import { standaloneFrame } from '../standalone/frame'
import { useReceivedShare } from '../standalone/share'
import './homestation.css'
import './styles/feed.css'
import './styles/compose.css'
import './styles/pages.css'
import { FollowedCandidates } from './candidates/FollowedCandidates'
import type { ReadingQuery } from './datamodel/types'
import { ItemDetail } from './detail/ItemDetail'
import { FeedPage } from './feed/FeedPage'
import { ImmersiveMode } from './ImmersiveMode'
import { InfoPanel } from './InfoPanel'
import { COLUMN_GAP, COLUMN_MAX_WIDTH, INFO_PANEL_DEFAULT_WIDTH, INFO_PANEL_HIDE_BELOW, INFO_PANEL_MAX_WIDTH, INFO_PANEL_MIN_WIDTH } from './layout'
import { portalHref, portalShareUrl } from './links'
import { MePage } from './MePage'
import { installHomeStationPreviewSource } from './media'
import { ComposeFab, NavRail } from './NavRail'
import { HsNavContext, useHsNav, type HsNav, type HsPage } from './navContext'
import { awaitsWorkCard, ComposePrefillContext, type HomeStationCompose, type HomeStationLaunch } from './launch'
import { AiwsWorkLaunch } from './publish/aiws/WorkLaunch'
import { PublicProfileView, type PreviewReader } from './PublicProfileView'
import { FeedPreferences } from './prefs/FeedPreferences'
import { MyPublications } from './publish/MyPublications'
import { PublishPage } from './publish/PublishPage'
import { SavedList } from './saved/SavedList'
import { SourceFeedsPage } from './source/SourceFeedsPage'
import { SourceManager } from './source/SourceManager'
import { DraftsPage } from './drafts/DraftsPage'
import { MentionsPage } from './mentions/MentionsPage'
import { TermsGateProvider } from './terms/TermsGate'
import { TermsPage } from './terms/TermsPage'
import { VersionHistory } from './detail/VersionHistory'
import { ThreadPage } from './thread/ThreadPage'
import { ThreadWizard } from './thread/ThreadWizard'
import { useHomeStationStore, useStoreSelector } from './store/context'
import { HomeStationStoreProvider } from './store/HomeStationStoreProvider'
import type { HomeStationStore } from './store/types'
import type { ReadingMode } from './types'
import { ColumnBody, PageHeader, type PageMenuAction } from './ui/primitives'
import { ToastHost } from './ui/ToastHost'
import { useToast } from './ui/toastContext'

installHomeStationPreviewSource()

const OWNER_READER = { kind: 'owner' } as const
const DEFAULT_QUERY: ReadingQuery = { filter: 'all', topicId: null, search: '', showFiltered: false }
const selectTopics = (store: HomeStationStore) => store.peekTopics()
const selectHome = (store: HomeStationStore) => store.peekHome()
const selectTerms = (store: HomeStationStore) => store.peekTerms()

/** Every arrival counts (the app, a tab, the share dialog's composer): asked until the user agrees (L2). */
function AppTermsGate({ isDesktop, children }: { isDesktop: boolean; children: React.ReactNode }) {
  const store = useHomeStationStore()
  const terms = useStoreSelector(selectTerms)
  const accept = useCallback((version: number) => store.acceptTerms(version), [store])
  return <TermsGateProvider acceptance={terms} accept={accept} askOnArrival isDesktop={isDesktop}>{children}</TermsGateProvider>
}

function PageContent({ page, query, onQueryChange, readingMode, onReadingModeChange, isMobile, header, previewReader, onPreviewReaderChange, showSearch, onCloseSearch }: { page: HsPage; query: ReadingQuery; onQueryChange: (patch: Partial<ReadingQuery>) => void; readingMode: ReadingMode; onReadingModeChange: (mode: ReadingMode) => void; isMobile: boolean; header?: React.ReactNode; previewReader: PreviewReader; onPreviewReaderChange: (reader: PreviewReader) => void; showSearch: boolean; onCloseSearch: () => void }) {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const topics = useStoreSelector(selectTopics)
  switch (page.name) {
    case 'feed':
      return <FeedPage query={query} onQueryChange={onQueryChange} readingMode={readingMode} onReadingModeChange={onReadingModeChange} topics={topics} isMobile={isMobile} header={header} showSearch={showSearch} onCloseSearch={onCloseSearch} />
    case 'detail':
      return <ItemDetail key={page.objId} objId={page.objId} />
    case 'profile':
      return (
        <div className="flex h-full min-h-0 flex-col">
          <ProfileHeader />
          <ColumnBody>
            <PublicProfileView owner={store.owner} previewReader={previewReader} onPreviewReaderChange={onPreviewReaderChange} />
            <div className="h-6" />
          </ColumnBody>
        </div>
      )
    case 'published':
      return <MyPublications />
    case 'candidates':
      return <FollowedCandidates />
    case 'saved':
      return <SavedList key={page.kind} kind={page.kind} />
    case 'sources':
      return <SourceManager />
    case 'prefs':
      return <FeedPreferences />
    case 'me':
      return <MePage />
    case 'publish':
      return <PublishPage page={page} />
    case 'drafts':
      return <DraftsPage />
    case 'mentions':
      return <MentionsPage />
    case 'terms':
      return <TermsPage />
    case 'versions':
      return <VersionHistory key={page.objId} objId={page.objId} />
    case 'thread':
      return <ThreadPage key={page.id} id={page.id} />
    case 'thread-wizard':
      return <ThreadWizard key={`${page.threadId ?? ''}:${page.topic ?? ''}`} page={page} />
    case 'source':
      return <SourceFeedsPage key={`${page.source.kind}:${page.source.id}`} source={page.source} />
    default:
      return <p className="p-4 text-sm">{t('homestation.state.unknownPage', 'Unknown page')}</p>
  }
}

function ProfileHeader() {
  const { t } = useI18n()
  const nav = useHsNav()
  const toast = useToast()
  const home = useStoreSelector(selectHome)
  const openLabel = t('homestation.profile.openPublic', 'Open my public page')
  const copyLabel = t('homestation.profile.copyLink', 'Copy link to my page')
  const copyLink = (user: string) => {
    const url = portalShareUrl(user)
    void navigator.clipboard?.writeText(url).then(() => toast({ text: t('homestation.profile.linkCopied', 'Link copied: {{url}}', { url }) }), () => toast({ text: url }))
  }
  const actions = home ? (
    <>
      <a className="hs-icon-btn" href={portalHref(home.user)} target="_blank" rel="noreferrer" title={openLabel} aria-label={openLabel} data-testid="hs-profile-open-public">
        <ExternalLink size={18} />
      </a>
      <button type="button" className="hs-icon-btn" title={copyLabel} aria-label={copyLabel} data-testid="hs-profile-copy-link" onClick={() => copyLink(home.user)}>
        <Link2 size={18} />
      </button>
    </>
  ) : undefined
  const menu: PageMenuAction[] | undefined = home ? [
    { id: 'open-public', label: openLabel, icon: 'open', run: () => { window.open(portalHref(home.user), '_blank', 'noreferrer') } },
    { id: 'copy-link', label: copyLabel, icon: 'link', run: () => copyLink(home.user) },
  ] : undefined
  return <PageHeader title={t('homestation.nav.profile', 'My homepage')} onBack={nav.isDesktop ? undefined : nav.back} backLabel={t('common.back', 'Back')} actions={actions} menu={menu} />
}

/** The pages a launch opens on, over the feed: the composer (once a work card is ready), a source's items, the wizard. */
function launchPages(launch: HomeStationLaunch | undefined): HsPage[] {
  if (!launch || awaitsWorkCard(launch)) return [{ name: 'feed' }]
  if ('draft' in launch) return [{ name: 'feed' }, { name: 'drafts' }, { name: 'publish', draftId: launch.draft }]
  if ('entry' in launch) return [{ name: 'feed' }, { name: 'detail', objId: launch.entry, comment: launch.comment }]
  if ('source' in launch) return [{ name: 'feed' }, { name: 'source', source: launch.source }]
  if ('newThread' in launch) return [{ name: 'feed' }, { name: 'thread-wizard', follow: !!launch.newThread.follow }]
  if ('shareId' in launch) return [{ name: 'feed' }, { name: 'publish', shareId: launch.shareId }]
  return [{ name: 'feed' }, { name: 'publish' }]
}

export function HomeStationView({ launch }: { launch?: HomeStationLaunch } = {}) {
  const { t } = useI18n()
  // Phone or desktop is the shell's call (a phone has the host's title row).
  const isDesktop = useFormFactor() !== 'mobile'
  const standalone = useStandalonePage()
  const inTab = standalone?.presentation === 'tab'
  /** "New post" is a round button at the bottom right; the BuckyOS client's tab has the client's own navigation there. */
  const composeFab = !isDesktop && !inTab
  const [pages, setPages] = useState<HsPage[]>(() => launchPages(launch))
  const share = useReceivedShare()
  const [shownShare, setShownShare] = useState<string | null>(null)
  if (share && share.requestId !== shownShare) {
    setShownShare(share.requestId)
    setPages([{ name: 'feed' }, { name: 'publish', share }])
  }
  // Its composer was left without publishing.
  const shareLeft = share && share.requestId === shownShare && !pages.some(entry => entry.name === 'publish' && entry.share?.requestId === share.requestId) ? share.requestId : null
  useEffect(() => { if (shareLeft) standaloneFrame.settleShare(shareLeft, 'canceled') }, [shareLeft])
  const pendingCompose = useRef<HomeStationCompose | null>(launch && 'compose' in launch ? launch.compose : null)
  const prefill = useMemo(() => ({ peek: () => pendingCompose.current, clear: () => { pendingCompose.current = null } }), [])
  const [query, setQuery] = useState<ReadingQuery>(DEFAULT_QUERY)
  const [readingMode, setReadingMode] = useState<ReadingMode>('standard')
  const [showSearch, setShowSearch] = useState(false)
  const [previewReader, setPreviewReader] = useState<PreviewReader>('owner')
  const [width, setWidth] = useState(1280)
  const [infoOpen, setInfoOpen] = useState(false)
  const [infoWidth, setInfoWidth] = useState(INFO_PANEL_DEFAULT_WIDTH)
  const [resizing, setResizing] = useState(false)
  const resizeRef = useRef<{ pointerId: number; startX: number; startWidth: number } | null>(null)
  const observerRef = useRef<ResizeObserver | null>(null)

  const layoutRef = useCallback((element: HTMLDivElement | null) => {
    observerRef.current?.disconnect()
    if (!element) return
    const observer = new ResizeObserver(entries => setWidth(entries[0]?.contentRect.width ?? 1280))
    observer.observe(element)
    observerRef.current = observer
  }, [])

  const page = pages[pages.length - 1]
  const onQueryChange = useCallback((patch: Partial<ReadingQuery>) => setQuery(current => ({ ...current, ...patch })), [])

  const nav = useMemo<HsNav>(() => ({
    page,
    perspective: 'owner',
    reader: OWNER_READER,
    isDesktop,
    inTab,
    hostHeader: !isDesktop,
    navigate: (next, options) => setPages(current => (options?.reset ? (next.name === 'feed' ? [next] : [{ name: 'feed' }, next]) : [...current, next])),
    back: () => setPages(current => (current.length > 1 ? current.slice(0, -1) : current)),
    openDetail: objId => setPages(current => [...current, { name: 'detail', objId }]),
    showFilteredInFeed: () => {
      setQuery(current => ({ ...current, showFiltered: true }))
      setPages([{ name: 'feed' }])
    },
  }), [inTab, isDesktop, page])
  // Back of the title row on a phone, and of a page of its own (the client's header, the system key).
  useMobileBackHandler((standalone || !isDesktop) && pages.length > 1 ? nav.back : null)
  // A phone has no tab bar: Catch up and Me are in the title row's "more" menu, and so is New post where there is no
  // round button for it (a tab of the BuckyOS client, whose own navigation is at the bottom).
  const places: { id: string; label: string; icon?: string; page: HsPage }[] = [
    { id: 'publish', label: t('homestation.publish.title', 'New post'), icon: 'add', page: { name: 'publish' } },
    { id: 'candidates', label: t('homestation.nav.catchup', 'Catch up'), page: { name: 'candidates' } },
    { id: 'me', label: t('homestation.me.title', 'Me'), page: { name: 'me' } },
  ]
  const placeMenu = isDesktop ? [] : places.filter(place => !(composeFab && place.id === 'publish'))
  useWindowMenu(placeMenu.map(({ id, label, icon }) => ({ id, label, icon })), id => {
    const place = placeMenu.find(entry => entry.id === id)
    if (place) nav.navigate(place.page)
  })

  const searchOpen = showSearch && page.name === 'feed'
  const toggleSearch = () => {
    if (page.name !== 'feed') {
      setPages([{ name: 'feed' }])
      setShowSearch(true)
    } else {
      setShowSearch(value => !value)
    }
  }
  const closeSearch = useCallback(() => setShowSearch(false), [])

  const docked = width >= INFO_PANEL_HIDE_BELOW

  const onSplitterDown = (event: React.PointerEvent<HTMLButtonElement>) => {
    resizeRef.current = { pointerId: event.pointerId, startX: event.clientX, startWidth: infoWidth }
    setResizing(true)
    event.currentTarget.setPointerCapture(event.pointerId)
    event.preventDefault()
  }
  const onSplitterMove = (event: React.PointerEvent<HTMLButtonElement>) => {
    const state = resizeRef.current
    if (!state || state.pointerId !== event.pointerId) return
    setInfoWidth(Math.min(Math.max(state.startWidth - (event.clientX - state.startX), INFO_PANEL_MIN_WIDTH), INFO_PANEL_MAX_WIDTH))
  }
  const onSplitterUp = (event: React.PointerEvent<HTMLButtonElement>) => {
    if (!resizeRef.current || resizeRef.current.pointerId !== event.pointerId) return
    resizeRef.current = null
    setResizing(false)
    event.currentTarget.releasePointerCapture(event.pointerId)
  }

  const feedHeader = isDesktop ? (
    <PageHeader
      title={t('homestation.nav.feed', 'Reading feed')}
      actions={!infoOpen ? (
        <button type="button" className="hs-icon-btn" title={t('homestation.info.show', 'Show context')} aria-label={t('homestation.info.show', 'Show context')} onClick={() => setInfoOpen(true)} data-testid="hs-info-open">
          <PanelRight size={18} />
        </button>
      ) : null}
    />
  ) : undefined

  const content = (
    <PageContent
      page={page}
      query={query}
      onQueryChange={onQueryChange}
      readingMode={readingMode}
      onReadingModeChange={setReadingMode}
      isMobile={!isDesktop}
      previewReader={previewReader}
      onPreviewReaderChange={setPreviewReader}
      header={feedHeader}
      showSearch={searchOpen}
      onCloseSearch={closeSearch}
    />
  )

  const infoColumn = (
    <InfoPanel query={query} readingMode={readingMode} onQueryChange={onQueryChange} onClose={() => setInfoOpen(false)} />
  )

  return (
    <HomeStationStoreProvider>
      <ComposePrefillContext.Provider value={prefill}>
      <HsNavContext.Provider value={nav}>
        <div className={isDesktop ? 'hs-root hs-shell-desktop relative flex h-full w-full overflow-hidden' : 'hs-root hs-shell-mobile relative flex h-full w-full flex-col overflow-hidden'} style={{ background: isDesktop ? 'var(--hs-page)' : 'var(--hs-column)', cursor: resizing ? 'col-resize' : undefined }} data-testid="homestation" ref={layoutRef}>
          <ToastHost bottom={isDesktop ? 'calc(24px + var(--sab))' : 'max(var(--buckyos-inset-bottom, 0px), calc(24px + var(--sab)))'}>
            {/* A system App: full-screen dialogs are allowed (`resolveWindowDialogPermissions`); a phone's media viewer is one. */}
            <WindowDialogProvider surface={isDesktop ? 'desktop' : 'mobile'} permissions={{ fullscreen: true }}>
              <AppTermsGate isDesktop={isDesktop}>
                {isDesktop ? (
                  <>
                    <NavRail searchOpen={searchOpen} onSearch={toggleSearch} />
                    <div className="hs-workspace relative h-full min-w-0 flex-1" style={{
                      '--hs-column-max': `${COLUMN_MAX_WIDTH}px`,
                      '--hs-context-space': `${infoOpen && docked ? COLUMN_GAP + infoWidth : 0}px`,
                    } as CSSProperties}>
                      <main className="flex h-full min-w-0 flex-col">{content}</main>
                      {infoOpen && docked ? (
                        <div className="hs-docked-context absolute inset-y-0 flex">
                          <button
                            type="button"
                            className="group relative h-full flex-shrink-0"
                            style={{ width: COLUMN_GAP, cursor: 'col-resize', touchAction: 'none' }}
                            aria-label={t('homestation.info.resize', 'Resize context panel')}
                            onPointerDown={onSplitterDown}
                            onPointerMove={onSplitterMove}
                            onPointerUp={onSplitterUp}
                            onPointerCancel={onSplitterUp}
                          >
                            <span className="pointer-events-none absolute left-1/2 top-1/2 h-10 w-1 -translate-x-1/2 -translate-y-1/2 rounded-full opacity-0 transition-opacity group-hover:opacity-100" style={{ background: 'var(--hs-line-strong)', opacity: resizing ? 1 : undefined }} />
                          </button>
                          <aside className="flex h-full flex-shrink-0 flex-col" style={{ width: infoWidth }} aria-label={t('homestation.info.title', 'Context')}>{infoColumn}</aside>
                        </div>
                      ) : null}
                    </div>
                    {infoOpen && !docked ? (
                      <aside className="absolute inset-y-0 right-0 z-40 flex flex-col pl-4 pr-4" style={{ width: infoWidth + 32, background: 'var(--hs-page)', boxShadow: 'var(--cp-panel-shadow)' }} aria-label={t('homestation.info.title', 'Context')}>{infoColumn}</aside>
                    ) : null}
                  </>
                ) : (
                  <>
                    <div className="relative min-h-0 flex-1">{content}</div>
                    {/* Only on the feed itself: a detail or any page opened over it has Back and the whole screen. */}
                    {composeFab && pages.length === 1 && page.name === 'feed' ? <ComposeFab /> : null}
                  </>
                )}
                {readingMode === 'immersive' ? <ImmersiveMode query={query} onClose={() => setReadingMode('standard')} /> : null}
                {awaitsWorkCard(launch) ? <AiwsWorkLaunch compose={launch.compose} onReady={compose => { pendingCompose.current = compose; setPages(current => [...current, { name: 'publish' }]) }} /> : null}
              </AppTermsGate>
            </WindowDialogProvider>
          </ToastHost>
        </div>
      </HsNavContext.Provider>
      </ComposePrefillContext.Provider>
    </HomeStationStoreProvider>
  )
}
