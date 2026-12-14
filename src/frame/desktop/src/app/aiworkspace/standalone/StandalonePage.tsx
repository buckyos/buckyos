/* The page of one Workspace on its own origin (T4-8): the host names the workspace, `?id=` the Surface and `?block=`
 * the Block to open. Leaving goes to the Zone host — the list on closing, the Desktop from "home" — and signing out
 * ends this origin's session before the Zone host's login page is shown.
 *
 * There is no Desktop shell here, so the page is the host of the phone's one title row (mobile-app-frame TODO §2,
 * T4.2) as the shared standalone page is elsewhere: what the workspace registers (`useMobileHeader`, Back) is drawn
 * by the page in a phone-sized browser tab (`MobileAppHeader`), and handed to the BuckyOS client, which draws it,
 * where the page is one of its windows. Phone or not is decided once, as the page starts (T4.0). */

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from 'react'
import { buckyos } from 'buckyos'
import type { HeaderEvent, HeaderState } from 'buckyos/app-frame'
import { MobileAppHeader } from '../../../desktop/MobileAppHeader'
import { useSafeAreaInsets } from '../../../desktop/safeArea'
import { MobileNavProvider, MobileWindowScope, useWindowChrome, useWindowChromeStore, type WindowChromeStore } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import type { FormFactor } from '../../../models/ui'
import { useDocumentTitle } from '../../../presentation/documentHead'
import { isMockRuntime } from '../../../runtime'
import { hasSecondRow, headerModel } from '../../../shared/appframe/header'
import { headerInsetTop } from '../../../shared/appframe/metrics'
import { watchScroll, watchScrollWithin } from '../../../shared/appframe/scrollHide'
import { standaloneFrame } from '../../standalone/frame'
import { AIWorkspaceAppPanel, type TabHost } from '../AIWorkspaceAppPanel'
import { AiwsClient } from '../api/client'
import { resolveTransport } from '../api/transport'
import { openWorkspaceById } from '../launch'
import { loginUrl, targetOf, workspaceIdOfHost, WORKSPACE_ROUTE, zoneOrigin } from '../links'
import { IMPORT_PARAM, readPageImport } from '../ui/handover/pageImport'
import { externalImports } from '../ui/import/externalImport'
import { useAiwsText } from '../useAiwsText'
import { SessionPage } from '../session/SessionPage'
import { PageFormFactor } from '../ui/shell/shellContext'

/** The page's one window: what the workspace registers for the title row is kept under this id. */
const PAGE_WINDOW = 'aiws-page'
/** Phone-sized, as the shell decides it (`max-width: 768px`). */
const PHONE_WIDTH = 768

/** This origin's session is ended here (`/sso_logout` of this host), then the Zone host asks to sign in again. */
async function signOut() {
  if (!isMockRuntime()) {
    const response = await fetch('/sso_logout', { method: 'POST', credentials: 'include', cache: 'no-store', headers: { Accept: 'application/json' } })
    if (!response.ok) throw new Error(`Logout failed: ${response.status} ${response.statusText}`)
    buckyos.logout(true)
  }
  window.location.assign(loginUrl())
}

/** Another workspace (a clone, a New dialog's pick): its own origin; the list when the service names no page. */
async function goToWorkspace(workspaceId: string) {
  if (!(await openWorkspaceById(workspaceId))) window.location.assign(`${zoneOrigin()}${WORKSPACE_ROUTE}`)
}

/** Arriving from an entry link (`?entry=<entry id>`): the visitor joins the entry's group before the workspace opens
 * (权限需求 R8) — a guest with this origin's own guest token, which only this page holds. A join that fails (the entry
 * closed, expired or full) leaves the workspace to say what the visitor may do. */
function useEntryJoin(): boolean {
  const [entryId] = useState(() => new URLSearchParams(window.location.search).get('entry'))
  const [joined, setJoined] = useState(!entryId)
  useEffect(() => {
    if (!entryId) return
    const availability = resolveTransport()
    const join = availability.ok ? new AiwsClient(availability.transport).wsJoinEntry(entryId).catch(() => null) : Promise.resolve(null)
    void join.then(() => {
      const url = new URL(window.location.href)
      url.searchParams.delete('entry')
      window.history.replaceState(window.history.state, '', url)
      setJoined(true)
    })
  }, [entryId])
  return joined
}

/** In the BuckyOS client the page is the top document of one of its windows: its one connection to the client. The
 * client asks the workspace before closing the window (`TabHost.guardClose`), Back and the header's events go to what
 * the page registered, and a client that draws the header of this version (`header.v2`) gets all of it and follows the
 * page's scroller. A browser tab has no client: nothing is sent. */
function ClientFrame({ title, root, guard }: { title: string; root: HTMLElement | null; guard: { current: CloseGuard | null } }) {
  const store = useWindowChromeStore()
  const chrome = useWindowChrome(PAGE_WINDOW)
  const drawsHeader = useSyncExternalStore(standaloneFrame.subscribe, standaloneFrame.getDrawsHeader)
  useEffect(() => standaloneFrame.connect({
    beforeClose: (reason) => guard.current?.(reason) ?? Promise.resolve(true),
    back: () => store?.goBack(PAGE_WINDOW) ?? false,
    ownAppearance: false,
    headerEvent: (event) => dispatchHeaderEvent(store, event),
  }), [guard, store])
  useEffect(() => { standaloneFrame.setTitle(title) }, [title])
  const header: HeaderState = drawsHeader
    ? { title: chrome.header.title ?? title, subtitle: null, title_menu: [], title_panel: null, list: null, search: null, second_row: null, ...chrome.header, menu: chrome.menu, back: chrome.canGoBack }
    : { title: chrome.header.title ?? title, back: chrome.canGoBack }
  const headerKey = JSON.stringify(header)
  useEffect(() => { standaloneFrame.setHeader(JSON.parse(headerKey) as HeaderState) }, [headerKey])
  const scroller = chrome.scroller
  useEffect(() => {
    if (!drawsHeader) return
    if (scroller) return standaloneFrame.observeScroll(scroller)
    if (!root) return
    return watchScrollWithin(root, (sample) => standaloneFrame.reportScroll(sample))
  }, [drawsHeader, root, scroller])
  return null
}

type CloseGuard = (reason: 'user' | 'logout' | 'shell') => Promise<boolean>

function dispatchHeaderEvent(store: WindowChromeStore | null, event: HeaderEvent) {
  if (event.kind === 'menu' && event.id) store?.selectMenu(PAGE_WINDOW, event.id)
  else store?.dispatch(PAGE_WINDOW, event)
}

/** The one title row of a phone-sized browser tab, as the shell draws it (immersive, as AI Workspace is declared): Back
 * goes back in the workspace (to the list from the workspace itself), minimize goes to the Desktop. There is no system
 * taskbar on this origin, so the row leads with Back, not the avatar. */
function PageTitleRow({ title, root, safeTop, onHome }: { title: string; root: HTMLElement | null; safeTop: number; onHome: () => void }) {
  const store = useWindowChromeStore()
  const chrome = useWindowChrome(PAGE_WINDOW)
  const scroller = chrome.scroller
  // the fade under the row and an immersive second row follow the page's main scroller
  useEffect(() => {
    if (!store || !root) return
    store.scrolled(PAGE_WINDOW)
    const report = (sample: Parameters<typeof store.scrolled>[1]) => store.scrolled(PAGE_WINDOW, sample)
    return scroller ? watchScroll(scroller, report) : watchScrollWithin(root, report)
  }, [root, scroller, store])
  const model = headerModel({ ...chrome.header, menu: chrome.menu }, { kind: 'immersive', fallbackTitle: title, mainWindow: false, canGoBack: chrome.canGoBack, minimize: true })
  return (
    <MobileAppHeader
      connectionState="online"
      model={model}
      onAvatar={() => undefined}
      onBack={() => { if (!store?.goBack(PAGE_WINDOW)) onHome() }}
      onEvent={(event) => store?.dispatch(PAGE_WINDOW, event)}
      onMenu={(id) => store?.selectMenu(PAGE_WINDOW, id)}
      onMinimize={onHome}
      safeTop={safeTop}
      scrolled={chrome.scroll.top > 0}
      secondRowHidden={chrome.scroll.hidden}
      systemItems={[]}
      user={null}
    />
  )
}

/** The workspace's page inside its window scope: the title row (a phone-sized browser tab), the insets, the workspace. */
function WorkspacePage({ workspaceId, target, joined, phone, title, onShown, children }: {
  workspaceId: string
  target: TabHost['target']
  joined: boolean
  phone: boolean
  title: string
  onShown: TabHost['onShown']
  children?: ReactNode
}) {
  const chrome = useWindowChrome(PAGE_WINDOW)
  const safeArea = useSafeAreaInsets()
  const container = useSyncExternalStore(standaloneFrame.subscribe, () => standaloneFrame.getPage().container)
  const [root, setRoot] = useState<HTMLElement | null>(null)
  const guard = useRef<CloseGuard | null>(null)
  // as the shared standalone page: the client's mobile container draws the row itself; a desktop client window shows it only to go back
  const showRow = phone && (container === 'browser' || (container === 'desktop-app' && chrome.canGoBack))
  const insetTop = showRow ? headerInsetTop('immersive', hasSecondRow(chrome.header), safeArea.top) : 0
  // in the client's mobile container the insets are the client's, on the document (`AppFrameClient`)
  const insets = container === 'mobile-app' ? undefined : ({ '--buckyos-inset-top': `${insetTop}px`, '--buckyos-inset-bottom': '0px' } as CSSProperties)
  const home = useCallback(() => window.location.assign(`${zoneOrigin()}/`), [])

  const tab: TabHost = {
    workspaceId,
    target,
    navigate: (id) => {
      if (id === null) window.location.assign(`${zoneOrigin()}${WORKSPACE_ROUTE}`)
      else if (id !== workspaceId) void goToWorkspace(id)
    },
    // the address keeps naming the workspace; what was asked for has been opened
    consumeTarget: () => {
      const url = new URL(window.location.href)
      url.searchParams.delete('id')
      url.searchParams.delete('block')
      window.history.replaceState(window.history.state, '', url)
    },
    onShown,
    home,
    signOut,
    // in the BuckyOS client this page is the top document of a window of its own, which asks it before closing
    // (through the page's one connection, ClientFrame)
    guardClose: (next) => {
      guard.current = next
      return () => { if (guard.current === next) guard.current = null }
    },
  }

  return (
    <main ref={setRoot} className="relative h-dvh w-full overflow-hidden bg-[color:var(--cp-bg)]" data-testid="aiws-tab" data-header-kind={showRow ? 'immersive' : undefined} style={insets}>
      <ClientFrame title={title} root={root} guard={guard} />
      {showRow ? <PageTitleRow title={title} root={root} safeTop={safeArea.top} onHome={home} /> : null}
      {joined ? <AIWorkspaceAppPanel tab={tab} /> : children}
    </main>
  )
}

export function StandalonePage() {
  const { t } = useI18n()
  const text = useAiwsText()
  const workspaceId = useMemo(() => workspaceIdOfHost(), [])
  const joined = useEntryJoin()
  const [target, setTarget] = useState(() => targetOf(new URLSearchParams(window.location.search)))
  useEffect(() => {
    const navigate = () => setTarget(targetOf(new URLSearchParams(window.location.search)))
    window.addEventListener('popstate', navigate)
    return () => window.removeEventListener('popstate', navigate)
  }, [])
  // files a Preview opened alone in a tab handed over by reference (`?import=`, TODO aiws-import-quick-entry §3.2): for the
  // canvas named, or a new one; taken out of the address at once, so that reloading the page does not import them again
  const offered = useRef(false)
  useEffect(() => {
    if (offered.current || !workspaceId) return
    offered.current = true
    const url = new URL(window.location.href)
    const handed = readPageImport(url.searchParams)
    if (!url.searchParams.has(IMPORT_PARAM)) return
    url.searchParams.delete(IMPORT_PARAM)
    window.history.replaceState(window.history.state, '', url)
    if (!handed) return
    externalImports.offer({
      name: handed.items[0]?.hints.name ?? '',
      items: handed.items,
      // without a canvas the panel asks for one
      target: handed.newSurface ? { workspaceId, surfaceId: null, newSurface: handed.newSurface } : target?.surfaceId ? { workspaceId, surfaceId: target.surfaceId } : null,
    })
  }, [workspaceId, target])
  const appName = t('apps.aiworkspace')
  const [shownTitle, setShownTitle] = useState<string | null>(null)
  useDocumentTitle(shownTitle ? `${shownTitle} · ${appName}` : appName)
  // phone or desktop, once (as the shared standalone page decides it): this origin has no Desktop shell to ask
  const [formFactor] = useState<FormFactor>(() => {
    const { orientation, width, height } = window.screen
    const rotated = orientation?.type.startsWith('landscape') && orientation.angle % 180 !== 0
    const narrow = window.matchMedia?.(`(max-width: ${PHONE_WIDTH}px)`).matches
    return narrow || (rotated && Math.min(width, height) <= PHONE_WIDTH) ? 'mobile' : 'desktop'
  })

  if (!workspaceId) {
    return <main className="h-dvh w-full overflow-hidden bg-[color:var(--cp-bg)]"><div className="aiws-root"><div className="aiws-error" role="alert">{text.t('aiworkspace.core.app.notWorkspaceHost')}</div></div></main>
  }

  // a session of this workspace (第四期规划 §1: its rooms live on the workspace's own host)
  const sessionId = new URLSearchParams(window.location.search).get('session')
  if (sessionId) {
    return <main className="h-dvh w-full overflow-hidden bg-[color:var(--cp-bg)]" data-testid="aiws-session-main"><SessionPage sessionId={sessionId} /></main>
  }

  return (
    <PageFormFactor.Provider value={formFactor}>
      <MobileNavProvider>
        <MobileWindowScope windowId={PAGE_WINDOW}>
          <WorkspacePage workspaceId={workspaceId} target={target} joined={joined} phone={formFactor === 'mobile'} title={shownTitle ?? appName} onShown={(shown) => setShownTitle(shown?.title ?? null)}>
            <div className="aiws-root"><div className="aiws-muted" data-testid="aiws-entry-joining">{text.t('aiworkspace.core.app.joiningEntry')}</div></div>
          </WorkspacePage>
        </MobileWindowScope>
      </MobileNavProvider>
    </PageFormFactor.Provider>
  )
}
