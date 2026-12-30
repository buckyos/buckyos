/* ── The page of one app alone: no desktop around it ──
 *
 * Gives the app what a desktop window gives it — its title, Back, dialogs, opening other apps — in a browser tab or,
 * as the top document of one of the BuckyOS client's windows, through the client.
 */

import { useMediaQuery } from '@mui/material'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'
import { useZoneReachable } from '../../api/useZoneReachable'
import { signOutToLogin } from '../../auth/signOut'
import { AccountAppearanceSync } from '../../desktop/appearance/AccountAppearanceSync'
import { DesktopSessionSync } from '../../desktop/session/DesktopSessionSync'
import { MobileAppHeader } from '../../desktop/MobileAppHeader'
import { MobileTaskbar } from '../../desktop/MobileTaskbar'
import { ShellFailureDialog } from '../../desktop/ShellFailureDialog'
import { useSafeAreaInsets } from '../../desktop/safeArea'
import { mobileHeaderKind } from '../../desktop/shell'
import { MobileNavProvider, MobileWindowScope, useWindowChrome, useWindowChromeStore } from '../../desktop/windows/MobileNavContext'
import { resolveWindowDialogPermissions, WindowDialogProvider } from '../../desktop/windows/dialogs'
import { hasSecondRow, headerModel } from '@buckyos/desktop-shared/appframe/header'
import { headerHeight, headerInsetTop } from '@buckyos/desktop-shared/appframe/metrics'
import { watchScroll, watchScrollWithin } from '@buckyos/desktop-shared/appframe/scrollHide'
import { useI18n } from '../../i18n/provider'
import { useDesktopUISnapshot, desktopUIStore, type OpenWindowRequest } from '../../models/DesktopUIDataModel'
import type { FormFactor, SystemPreferencesInput, WindowLaunch } from '../../models/ui'
import { useAppText } from '../../presentation/appText'
import { useCurrentUser } from '../../presentation/currentUser'
import { useDocumentTitle } from '../../presentation/documentHead'
import { useThemeColor } from '../../presentation/themeColor'
import { useThemeMode } from '../../theme/provider'
import { OpenWithHost } from '../content/OpenWithSheet'
import { AiwsImportHost } from '../../components/AiwsImportHost'
import { LoadBoundary } from '../../components/LoadBoundary'
import { pathOfLaunch } from '../launchPath'
import { AppPathContext } from '../pathContext'
import { PREVIEW_APP_ID } from '../preview/types'
import { AppContentRenderer } from '../registry'
import type { DesktopAppItem } from '../types'
import { systemAppAddress, systemAppPath } from './address'
import { StandalonePageContext } from './context'
import { standaloneFrame } from './frame'
import { closeStandalonePage, openStandaloneWindow } from './host'

export interface StandalonePageProps {
  appId: string
  formFactor?: FormFactor
  launch?: WindowLaunch
  /** The app's pages are routes: another page of it is another address, not another launch. */
  routed?: boolean
  /** Replaces the app's name in the title while the app has not set one. */
  title?: string
  /** Keeps the account's appearance, for an app that edits it. */
  editsAppearance?: boolean
  children: (page: { app: DesktopAppItem; windowId: string; launch?: WindowLaunch }) => ReactNode
}

function usePage() {
  return useSyncExternalStore(standaloneFrame.subscribe, standaloneFrame.getPage)
}

/** Theme and language: the client's where it shows the page, the account's where the page is a tab of its own. */
function PageAppearance({ editsAppearance = false }: { editsAppearance?: boolean }) {
  const user = useCurrentUser()
  return !standaloneFrame.inClient || editsAppearance
    ? user ? <><AccountAppearanceSync key={user.userId} userId={user.userId} /><DesktopSessionSync /></> : null
    : null
}

/** The connection to the client. It answers Back with the page's own, and a client that draws the header of this
 * version (`header.v2`) gets everything the page registered for it and hands its events back. */
function PageFrame({ title, windowId, root, editsAppearance = false }: { title: string; windowId: string; root: HTMLElement | null; editsAppearance?: boolean }) {
  const store = useWindowChromeStore()
  const chrome = useWindowChrome(windowId)
  const drawsHeader = useSyncExternalStore(standaloneFrame.subscribe, standaloneFrame.getDrawsHeader)
  useEffect(() => standaloneFrame.connect({
    beforeClose: (reason) => desktopUIStore.mayCloseAll(reason),
    back: () => store?.goBack(windowId) ?? false,
    ownAppearance: editsAppearance,
    headerEvent: (event) => {
      if (event.kind === 'menu' && event.id) store?.selectMenu(windowId, event.id)
      else store?.dispatch(windowId, event)
    },
  }), [editsAppearance, store, windowId])
  useEffect(() => { standaloneFrame.setTitle(title) }, [title])
  const header = drawsHeader
    ? { title: chrome.header.title ?? title, subtitle: null, title_menu: [], title_panel: null, list: null, search: null, second_row: null, ...chrome.header, menu: chrome.menu, back: chrome.canGoBack }
    : { title: chrome.header.title ?? title, back: chrome.canGoBack }
  const headerKey = JSON.stringify(header)
  useEffect(() => { standaloneFrame.setHeader(JSON.parse(headerKey)) }, [headerKey])
  // The client hides its bars while the page scrolls on: the scroller the app registered, or any it scrolls.
  const scroller = chrome.scroller
  useEffect(() => {
    if (!drawsHeader) return
    if (scroller) return standaloneFrame.observeScroll(scroller)
    if (!root) return
    return watchScrollWithin(root, (sample) => standaloneFrame.reportScroll(sample))
  }, [drawsHeader, root, scroller])
  useDocumentTitle(title)
  return null
}

/** Leaves the page for the desktop: back to it when it opened this page, else to its address. Nothing of the app stays. */
function minimizeToDesktop(navigate: ReturnType<typeof useNavigate>) {
  const state = window.history.state as { idx?: number } | null
  if ((state?.idx ?? 0) > 0) window.history.back()
  else void navigate('/')
}

/** The one title row of a phone-sized page in a browser (the BuckyOS client draws its own); the avatar opens the
 * system taskbar, as on the desktop. */
function PageTitleBar({ app, appTitle, safeArea, windowId }: { app: DesktopAppItem; appTitle: string; safeArea: { top: number; bottom: number; left: number; right: number }; windowId: string }) {
  const navigate = useNavigate()
  const store = useWindowChromeStore()
  const chrome = useWindowChrome(windowId)
  const user = useCurrentUser()
  const connectionState = useZoneReachable() ? 'online' : 'offline'
  const [taskbarOpen, setTaskbarOpen] = useState(false)
  const snap = useDesktopUISnapshot()
  const model = headerModel({ ...chrome.header, menu: chrome.menu }, {
    kind: mobileHeaderKind(app),
    fallbackTitle: appTitle,
    mainWindow: true,
    canGoBack: chrome.canGoBack,
    minimize: true,
  })
  const minimize = () => minimizeToDesktop(navigate)
  const openOnDesktop = (appId: string) => {
    setTaskbarOpen(false)
    void navigate(`/?open-app=${encodeURIComponent(snap.apps.find((item) => item.id === appId)?.logicalAppId ?? appId)}`)
  }
  return (
    <>
      <MobileTaskbar
        apps={snap.apps}
        connectionState={connectionState}
        deadZone={{ top: 0, bottom: 0, left: 0, right: 0 }}
        onClose={() => setTaskbarOpen(false)}
        onCloseAppWindows={() => {}}
        onLogout={() => signOutToLogin()}
        onOpenApp={openOnDesktop}
        onSetAppPinned={(appId, pinned) => desktopUIStore.setTaskbarAppPinned(appId, pinned)}
        onShowDesktop={minimize}
        open={taskbarOpen}
        runtimeContainer={snap.syncData.appearance.runtimeContainer}
        safeArea={safeArea}
        taskbarApps={desktopUIStore.getTaskbarApps()}
        user={user}
      />
      <MobileAppHeader
        connectionState={connectionState}
        model={model}
        onAvatar={() => setTaskbarOpen(true)}
        onBack={() => { if (!store?.goBack(windowId)) minimize() }}
        onEvent={(event) => store?.dispatch(windowId, event)}
        onMenu={(id) => store?.selectMenu(windowId, id)}
        onMinimize={minimize}
        safeTop={safeArea.top}
        scrolled={chrome.scroll.top > 0}
        secondRowHidden={chrome.scroll.hidden}
        systemItems={[]}
        taskbarOpen={taskbarOpen}
        user={user}
      />
    </>
  )
}

/** Follows the page's main scroller for the title row's fade and an immersive second row. */
function PageScroll({ windowId, root }: { windowId: string; root: HTMLElement | null }) {
  const store = useWindowChromeStore()
  const scroller = useWindowChrome(windowId).scroller
  useEffect(() => {
    if (!store || !root) return
    store.scrolled(windowId)
    const report = (sample: Parameters<typeof store.scrolled>[1]) => store.scrolled(windowId, sample)
    return scroller ? watchScroll(scroller, report) : watchScrollWithin(root, report)
  }, [root, scroller, store, windowId])
  return null
}

export function SystemAppContent({ appId, windowId, launch, onClose }: { appId: string; windowId?: string; launch?: WindowLaunch; onClose?: () => void }) {
  const snap = useDesktopUISnapshot()
  const { locale, setLocale } = useI18n()
  const { themeMode, setThemeMode } = useThemeMode()
  const app = snap.apps.find((item) => item.id === appId)
  const { runtimeContainer, windowAppearance } = snap.syncData.appearance
  const saveSettings = (values: SystemPreferencesInput) =>
    desktopUIStore.applySettings(values, { setLocale, setThemeMode, viewportSize: { width: window.innerWidth, height: window.innerHeight } })
  if (!app || !snap.layoutState) return null
  return (
    <LoadBoundary renew={app.loader?.renew} onClose={onClose}>
      <AppContentRenderer
        activityLog={snap.runtime.activityLog}
        app={app}
        windowId={windowId}
        launch={launch}
        layoutState={snap.layoutState}
        locale={locale}
        onSaveSettings={saveSettings}
        runtimeContainer={runtimeContainer}
        themeMode={themeMode}
        windowAppearance={windowAppearance}
        onClose={onClose}
      />
    </LoadBoundary>
  )
}

const keepPagePath = () => {}

export function StandalonePage({ appId, launch, routed = false, title, editsAppearance, children, formFactor }: StandalonePageProps) {
  const page = usePage()
  const navigate = useNavigate()
  const location = useLocation()
  const appText = useAppText()
  const small = useMediaQuery('(max-width: 768px)')
  const narrow = formFactor ? formFactor === 'mobile' : small
  const initial = useRef({ navigate, launch, narrow })
  const [windowId, setWindowId] = useState('')
  const [inPage, setInPage] = useState<{ appId: string; launch: WindowLaunch } | null>(null)
  const closeInPage = useCallback(() => setInPage(null), [])

  // Before the app renders: it asks for the other apps at once.
  useLayoutEffect(() => {
    const { navigate, launch, narrow } = initial.current
    setWindowId(desktopUIStore.startStandalone({
      appId,
      launch,
      openWindow: (app, request) => {
        if (app.id === PREVIEW_APP_ID && request.launch && !pathOfLaunch(app, request.launch)) {
          setInPage({ appId: app.id, launch: request.launch })
          return app.id
        }
        return openStandaloneWindow(app, request)
      },
      close: closeStandalonePage,
      ...(routed ? {
        navigate: (app: DesktopAppItem, request: OpenWindowRequest) => {
          const path = request.path ?? pathOfLaunch(app, request.launch)
          if (path) void navigate(systemAppAddress(appId, path))
        },
      } : {}),
    }, narrow ? 'mobile' : 'desktop'))
  }, [appId, routed])

  const snap = useDesktopUISnapshot()
  const record = snap.runtime.windows.find((w) => w.id === windowId)
  const app = snap.apps.find((item) => item.id === appId)

  // Another address of the app (a link, the browser's Back) is another launch of its window.
  const applied = useRef(location.key)
  useEffect(() => {
    if (applied.current === location.key) return
    applied.current = location.key
    if (!routed && launch) desktopUIStore.openAppWindow(appId, { launch })
  }, [appId, launch, location.key, routed])

  const requestId = record?.launch?.requestId
  const reportPath = useCallback((path: string) => {
    desktopUIStore.updateWindow(windowId, { path })
    // The client tells which page a window shows by its address; in a browser a link such as `?notify=` stays what it is.
    if (routed && !standaloneFrame.inClient) return
    // In place: an app's own navigation makes no history, as in a window.
    const address = systemAppAddress(appId, path)
    if (systemAppPath(appId, window.location) !== path) window.history.replaceState(window.history.state, '', address)
    // eslint-disable-next-line react-hooks/exhaustive-deps -- a new launch asks the app again
  }, [appId, routed, windowId, requestId])
  const value = useMemo(() => ({ container: page.container, presentation: page.presentation }), [page.container, page.presentation])

  if (!windowId || !app) return null
  const appTitle = appText(app).title
  return (
    <StandalonePageContext.Provider value={value}>
      <MobileNavProvider>
        <MobileWindowScope windowId={windowId}>
          <AppPathContext.Provider value={reportPath}>
            <StandaloneBody
              app={app}
              appId={appId}
              appTitle={appTitle}
              editsAppearance={editsAppearance}
              narrow={narrow}
              title={record?.title ?? title ?? appTitle}
              windowId={windowId}
              inPage={inPage}
              closeInPage={closeInPage}
            >
              {children({ app, windowId, launch: record?.launch })}
            </StandaloneBody>
            <OpenWithHost />
            <AiwsImportHost />
            <ShellFailureDialog />
          </AppPathContext.Provider>
        </MobileWindowScope>
      </MobileNavProvider>
    </StandalonePageContext.Provider>
  )
}

/** The page inside its window's scope: the title row (in a phone-sized browser tab), the insets, the app. */
function StandaloneBody({ app, appId, appTitle, children, closeInPage, editsAppearance, inPage, narrow, title, windowId }: {
  app: DesktopAppItem
  appId: string
  appTitle: string
  children: ReactNode
  closeInPage: () => void
  editsAppearance?: boolean
  inPage: { appId: string; launch: WindowLaunch } | null
  narrow: boolean
  title: string
  windowId: string
}) {
  const page = usePage()
  const chrome = useWindowChrome(windowId)
  const safeArea = useSafeAreaInsets()
  const [root, setRoot] = useState<HTMLElement | null>(null)
  // The client's mobile container draws the row itself; a desktop client window shows it only to go back.
  const showBar = narrow && (page.container === 'browser' || (page.container === 'desktop-app' && chrome.canGoBack))
  const kind = mobileHeaderKind(app)
  const second = hasSecondRow(chrome.header)
  const barHeight = showBar ? headerHeight(kind, second, safeArea.top) : 0
  useThemeColor(page.container === 'browser' && narrow ? (showBar && kind === 'standard' ? '--cp-surface-2-opaque' : '--cp-bg') : null)
  const store = useWindowChromeStore()
  const clientInsets = useSyncExternalStore(standaloneFrame.subscribe, standaloneFrame.getInsets)
  const clientDrawsHeader = useSyncExternalStore(standaloneFrame.subscribe, standaloneFrame.getDrawsHeader)
  const titleRow = showBar || (page.container === 'mobile-app' && clientDrawsHeader)
  const insetTop = showBar ? headerInsetTop(kind, second, safeArea.top) : 0
  useLayoutEffect(() => {
    if (!narrow) return
    document.documentElement.toggleAttribute('data-phone-page', true)
    return () => { document.documentElement.toggleAttribute('data-phone-page', false) }
  }, [narrow])
  useLayoutEffect(() => {
    store?.setInsets(windowId, page.container === 'mobile-app' ? clientInsets : { top: insetTop, bottom: 0 })
  }, [clientInsets, insetTop, page.container, store, windowId])
  useLayoutEffect(() => { store?.setTitleRow(windowId, titleRow) }, [store, titleRow, windowId])
  // In the client the insets are the client's, on the document (`AppFrameClient`).
  const insets = page.container === 'mobile-app'
    ? undefined
    : ({ '--buckyos-inset-top': `${insetTop}px`, '--buckyos-inset-bottom': '0px' } as CSSProperties)
  return (
    <main
      ref={setRoot}
      className="relative flex h-dvh min-h-0 w-full flex-col overflow-hidden overscroll-y-contain bg-[color:var(--cp-bg)]"
      data-testid={`standalone-${appId}`}
      data-container={page.container}
      data-presentation={page.presentation}
      data-header-kind={showBar ? kind : undefined}
      // As a phone window does: the content ends above the home indicator (the client covers it with its own insets).
      style={{ ...insets, paddingTop: showBar && kind === 'standard' ? barHeight : undefined, paddingBottom: showBar && page.container === 'browser' ? 'env(safe-area-inset-bottom, 0px)' : undefined }}
    >
      <WindowDialogProvider insets={showBar ? { top: barHeight, right: 0, bottom: 0, left: 0 } : undefined} permissions={resolveWindowDialogPermissions(app)} surface={narrow ? 'mobile' : 'desktop'}>
        <PageFrame title={title} windowId={windowId} root={root} editsAppearance={editsAppearance} />
        <PageAppearance editsAppearance={editsAppearance} />
        {/* The footer tabs and an immersive second row follow the page's scroller on any phone. */}
        {narrow ? <PageScroll windowId={windowId} root={root} /> : null}
        {showBar ? <PageTitleBar app={app} appTitle={appTitle} windowId={windowId} safeArea={safeArea} /> : null}
        {/* The App in a layer of its own under the title row, as in a phone window: a page it lays over itself (a
            viewer, a full-screen dialog) leaves the row and its Back on top, whatever its z-index. */}
        <div className="isolate flex min-h-0 flex-1 flex-col">{children}</div>
        {inPage ? (
          <div className="absolute inset-0 z-40 flex flex-col bg-[color:var(--cp-bg)]" data-testid="standalone-in-page-preview">
            <AppPathContext.Provider value={keepPagePath}>
              <SystemAppContent appId={inPage.appId} launch={inPage.launch} onClose={closeInPage} />
            </AppPathContext.Provider>
          </div>
        ) : null}
      </WindowDialogProvider>
    </main>
  )
}
