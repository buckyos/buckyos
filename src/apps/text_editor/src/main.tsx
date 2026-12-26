import { createRoot } from 'react-dom/client'
import { buckyos, bucket } from 'buckyos'
import { NfspClient, NfspError } from 'buckyos/nfsp'
import { AppFrameClient, embedderOrigin, originInZone, TransferError, type AppFrameTransferHandlers, type FrameInit, type TransferPoint } from 'buckyos/app-frame'
import { type OpenRequest, type ShareRequest } from 'buckyos/content'
import { EditorView } from '@codemirror/view'
import { App, activeView, handleBack, headerEvent, mobileHeader } from './ui/App.tsx'
import { deliverToEditor, offeredSelection, probeAnswer, type OfferedSelection } from './platform/transfer.ts'
import { Workspace, dirty } from './model/workspace.ts'
import { APP_ID, AppData } from './fs/appData.ts'
import { isMissing, NfspDocumentStore } from './fs/documentStore.ts'
import { BufferStore } from './fs/bufferStore.ts'
import { RecoveryStore } from './fs/recoveryStore.ts'
import { LocalStore } from './fs/localStore.ts'
import { SettingsStore } from './platform/settings.ts'
import { parseLaunch } from './platform/launch.ts'
import { sharedDocuments, shareErrorKey, shareStatus } from './platform/share.ts'
import { browserLocale, matchSupportedLocale } from '../../shared/locale.ts'
import { translate } from './i18n/index.ts'
import './ui/styles.css'
const root = createRoot(document.getElementById('root')!)
let workspace: Workspace | undefined
let initial: FrameInit | undefined
const pending: OpenRequest[] = []
const pendingShares: ShareRequest[] = []
let started = false
let locale = matchSupportedLocale(new URLSearchParams(location.search).get('locale')) ?? browserLocale()
const t = (key: string) => translate(locale, key)
function useLocale(tag: string) {
  locale = matchSupportedLocale(tag) ?? 'en'
  document.documentElement.lang = locale
  document.documentElement.dir = locale === 'ar' ? 'rtl' : 'ltr'
  document.title = t('title')
  if (workspace) { workspace.locale = locale; workspace.emit() }
}
useLocale(locale)
// The system entry is the Zone root (the SDK knows the Zone host). The shell that embeds us is the only window we
// talk to over the App Frame protocol; it is whichever window inside our Zone actually frames us.
function origins(test: boolean): { shell: string; system: string } {
  if (import.meta.env.DEV || test) {
    const shell = import.meta.env.VITE_SHELL_ORIGIN || location.origin
    return { shell, system: import.meta.env.VITE_SYSTEM_ORIGIN || shell }
  }
  const zone = buckyos.getZoneHostName() ?? location.hostname
  const system = `${location.protocol}//${zone}`
  return { shell: embedderOrigin(origin => originInZone(origin, zone)) ?? system, system }
}
// Content to and from other Apps through the desktop Shell (transfer.v1): the selected text, else the open Zone file,
// is offered for the Shell's "Drag to another app"; text dropped here goes in at the point, Zone files open in tabs.
let offered: (OfferedSelection & { offerId: string }) | undefined
let offerTimer: ReturnType<typeof setTimeout> | undefined
function scheduleOffer(): void {
  clearTimeout(offerTimer)
  offerTimer = setTimeout(() => {
    if (!frame?.transferAvailable || !workspace) return
    const selection = activeView && !activeView.state.selection.main.empty ? activeView.state.sliceDoc(activeView.state.selection.main.from, activeView.state.selection.main.to) : undefined
    const next = offeredSelection({ selection, doc: workspace.active })
    if (next?.key === offered?.key) return
    if (offered) frame.withdrawTransfer(offered.offerId)
    offered = undefined
    if (!next) return
    void frame.offerTransfer({ purpose: 'drag', items: [next.item] }).then(reply => { if (reply.ok) offered = { ...next, offerId: reply.offerId } })
  }, 250)
}
/** The editor a drop lands in: the one under the point, or the focused one; only when it can take text. */
function insertionView(at: TransferPoint): EditorView | undefined {
  const element = at === 'focus' ? undefined : document.elementFromPoint(at.x, at.y)?.closest<HTMLElement>('.cm-editor')
  const view = at === 'focus' ? activeView : element ? EditorView.findFromDOM(element) ?? undefined : undefined
  return view && !view.state.readOnly ? view : undefined
}
const transfer: AppFrameTransferHandlers = {
  onAvailable: () => scheduleOffer(),
  onProbe: probe => probeAnswer(probe, { canInsert: !!insertionView(probe.at), phrases: { insert: t('transferInsert'), open: t('transferOpen') } }),
  onDeliver: delivery => deliverToEditor(delivery, {
    insert: text => {
      const view = insertionView(delivery.at)
      if (!view) return false
      const at = delivery.at === 'focus' ? view.state.selection.main.head : view.posAtCoords(delivery.at) ?? view.state.selection.main.head
      view.dispatch({ changes: { from: at, insert: text }, selection: { anchor: at + text.length } })
      view.focus()
      return true
    },
    open: source => workspace ? workspace.open({ requestId: crypto.randomUUID(), source }) : Promise.reject(new Error('not_ready')),
  }),
  onRead: read => {
    if (!offered || read.offerId !== offered.offerId) throw new TransferError('stale')
    const values = offered.values
    return read.items.map(item => item.format in values ? { ...item, value: values[item.format] } : { ...item, error: 'unsupported' as const })
  },
}
document.addEventListener('selectionchange', scheduleOffer)
let frame: AppFrameClient
const connectFrame = (shellOrigin: string, systemOrigin: string) => new AppFrameClient({ shellOrigin, systemOrigin, appId: APP_ID, transfer,
  onInit: init => { initial = init; useLocale(init.locale); if (workspace) { applyFrame(init); if (init.launch) workspace.run(open(init.launch)) } },
  onOpen: async request => { if (!workspace) pending.push(request); else await open(request); return { accepted: true } },
  onShare: share => { if (started) workspace!.run(openShare(share)); else pendingShares.push(share) },
  onTheme: theme => { if (workspace) { workspace.theme = theme.mode; workspace.emit() } },
  onLocale: useLocale,
  onBeforeClose: async reason => {
    if (!workspace) return 'allow'
    if (reason === 'logout') return await workspace.prepareClose(undefined, reason) ? 'allow' : 'deny'
    if (![...workspace.documents.values()].some(dirty)) return 'allow'
    workspace.run(workspace.prepareClose(undefined, reason).then(allow => { if (allow) frame.requestClose() }))
    return 'pending'
  },
  onBack: () => workspace ? handleBack(workspace) : false,
  onHeaderEvent: event => { if (workspace) headerEvent(workspace, event) },
  onFocus: focused => { if (focused && workspace) workspace.run(workspace.checkDisk()) },
})
function applyFrame(init: FrameInit): void {
  if (!workspace) return
  workspace.locale = locale; workspace.theme = init.theme.mode; workspace.origin.windowId = init.windowId
  // A phone host (decided by the host, not by the page width) draws the title row: see `mobileHeader`.
  workspace.mobile = init.formFactor === 'mobile'
  if (workspace.mobile) workspace.sidebar = false
  workspace.emit()
}
async function open(request: OpenRequest): Promise<void> {
  try { await workspace!.open(request) }
  catch (error) { workspace!.notify(String(error instanceof Error ? error.message : error)); throw error }
}
// What the user shared with the editor from another App: unsaved documents. The share is done when they are saved.
async function openShare(share: ShareRequest): Promise<void> {
  const target = workspace!
  let contents: Awaited<ReturnType<typeof sharedDocuments>>
  try { contents = await sharedDocuments(share) }
  catch (error) { target.notify(shareErrorKey(error)); frame.shareResult(share.requestId, 'canceled'); return }
  const documents = contents.map(({ text, name }) => target.newDocument(text, name))
  const saved = documents.map((): boolean | undefined => undefined)
  const stop = target.subscribe(() => {
    documents.forEach((doc, index) => {
      if (doc.source && !dirty(doc)) saved[index] = true
      else if (!target.documents.has(doc.id)) saved[index] ??= false
    })
    const status = shareStatus(saved)
    if (status) { stop(); frame.shareResult(share.requestId, status) }
  })
}
// The SDK renews the browser session by itself (`getAccountInfo()` refreshes the token when it is
// about to expire and keeps a renew timer). The app only has to notice when that fails for good:
// the gateway then clears the SSO cookies, `getAccountInfo()` turns null and nothing short of a new
// sign-in brings the session back.
let leavingForLogin = false
function setSessionLost(lost: boolean): void {
  if (!workspace || workspace.sessionLost === lost) return
  workspace.sessionLost = lost
  if (!lost) workspace.sessionLostMuted = false
  workspace.emit()
}
async function sessionToken(test: boolean): Promise<string | null> {
  if (test) return 'test-token'
  const token = (await buckyos.getAccountInfo())?.session_token ?? null
  setSessionLost(!token)
  return token
}
async function relogin(): Promise<void> {
  if (workspace) for (const doc of workspace.documents.values()) await workspace.persistLocal(doc)
  leavingForLogin = true
  await buckyos.login()
}
function renderLogin(): void {
  root.render(<div className="welcome"><h1>{t('title')}</h1><p>{t('loginNeeded')}</p><button onClick={() => { void buckyos.login().catch(showError) }}>{t('login')}</button><button onClick={() => window.open(location.href, '_blank', 'noopener')}>{t('loginPopup')}</button></div>)
}
async function start(): Promise<void> {
  const test = import.meta.env.MODE === 'test'
  // Do not show the sign-in screen before the session has actually been checked: the SDK may still be
  // refreshing a valid session, and a "Sign in" click at that moment forces a needless full SSO round trip.
  root.render(<div className="welcome"><h1>{t('title')}</h1><p className="muted">{t('connecting')}</p></div>)
  if (!test) await buckyos.initBuckyOS(APP_ID)
  const { shell, system } = origins(test)
  frame ??= connectFrame(shell, system)
  const account = test ? { user_id: 'test-user', session_token: 'test-token' } : await buckyos.getAccountInfo()
  if (!account?.user_id) { if (window.parent !== window) await buckyos.login(); else renderLogin(); return }
  const client = new NfspClient({ baseUrl: location.origin, uploadChunkSize: 4 * 1024 * 1024, sessionToken: () => sessionToken(test) })
  const store = new NfspDocumentStore(client)
  // Buffers and recovery entries live in the editor's own buckets, same origin and session as NFSP; the user's files stay in Files.
  const token = () => sessionToken(test)
  const buckets = new bucket.BucketClient(new buckyos.kRPCClient(`${location.origin}/kapi/nfs-server`, null, null, { sessionTokenProvider: token }), { dataPlaneBase: location.origin, sessionTokenProvider: token })
  const data = new AppData(buckets, account.user_id)
  const local = new LocalStore(account.user_id)
  const config = test ? { get: async (key: string) => { const value = localStorage.getItem(key); if (value === null) throw new Error(`system_config key not found: ${key}`); return { value } }, set: async (key: string, value: string) => { localStorage.setItem(key, value) } } : buckyos.getSystemConfigClient()
  workspace = new Workspace(store, new BufferStore(data, local), new RecoveryStore(data), local, new SettingsStore(config, account.user_id))
  workspace.locale = locale
  // Known before the first render when the host answered already, so a phone never shows the tab strip.
  workspace.mobile = initial?.formFactor === 'mobile'
  workspace.home = `cyfs:///home/${account.user_id}`
  workspace.onLogin = relogin
  workspace.systemOrigin = system
  workspace.onOpenWith = ({ request, hints }) => frame.openContent(request, 'chooser', { hints })
  workspace.selectContent = params => frame.selectContent(params, { theme: workspace!.theme === 'dark' ? 'dark' : 'light', locale: workspace!.locale })
  root.render(<App workspace={workspace} onScroller={element => frame.observeScroll(element)} />)
  workspace.subscribe(scheduleOffer)
  let header = ''
  workspace.subscribe(() => {
    const title = workspace!.active ? `${workspace!.active.name} — ${t('title')}` : t('title')
    const changed = [...workspace!.documents.values()].some(dirty)
    document.title = (changed ? '● ' : '') + title; frame.setTitle(title, changed)
    if (!workspace!.mobile) return
    const next = mobileHeader(workspace!)
    const key = JSON.stringify(next)
    if (key !== header) { header = key; frame.setHeader(next) }
  })
  await workspace.start()
  if (initial) applyFrame(initial)
  if (window.parent !== window && !initial) await new Promise(resolve => setTimeout(resolve, 1500))
  const request = initial?.launch ?? parseLaunch(location.href)
  if (request) workspace.run(open(request))
  for (const request of pending.splice(0)) workspace.run(open(request))
  started = true
  for (const share of pendingShares.splice(0)) workspace.run(openShare(share))
  workspace.run(workspace.recovery.cleanup(workspace.settings.recoveryRetentionDays))
  const recheck = () => { if (document.visibilityState !== 'visible') return; workspace!.run(workspace!.checkDisk()); if (!test) void sessionToken(test).catch(() => {}) }
  document.addEventListener('visibilitychange', recheck)
  window.addEventListener('focus', recheck)
  window.addEventListener('online', () => { for (const doc of workspace!.documents.values()) workspace!.run(workspace!.flush(doc)) })
  window.addEventListener('beforeunload', event => {
    if (!leavingForLogin && [...workspace!.documents.values()].some(dirty)) { for (const doc of workspace!.documents.values()) workspace!.run(workspace!.persistLocal(doc)); event.preventDefault(); event.returnValue = '' }
  })
  window.addEventListener('pagehide', () => { for (const doc of workspace!.documents.values()) workspace!.run(workspace!.persistLocal(doc)) })
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', event => { if (!frame.init) { workspace!.theme = event.matches ? 'dark' : 'light'; workspace!.emit() } })
  setInterval(recheck, 15000)
  let watch: ReturnType<NfspClient['watch']> | undefined; let watchKey = ''; let timer: ReturnType<typeof setTimeout>
  const updateWatch = () => {
    clearTimeout(timer)
    timer = setTimeout(() => workspace!.run((async () => {
      const paths = [...new Set([...workspace!.documents.values()].flatMap(d => d.source?.kind === 'cyfs-path' ? [d.source.path.slice(0, d.source.path.lastIndexOf('/'))] : []))].sort()
      if (paths.join('|') === watchKey) return
      watchKey = paths.join('|'); watch?.close()
      // Without watch the 15-second and focus checks above are what notices changes on disk.
      if (paths.length) await store.connect()
      if (!client.canWatch) return
      const listings = await Promise.all(paths.map(path => client.list(path, { limit: 1 }).catch(error => {
        if (isMissing(error)) return undefined
        throw error
      })))
      const tokens = listings.flatMap(list => list?.watch_token ? [list.watch_token] : [])
      if (!tokens.length) return
      watch = client.watch({ tokens })
      try { for await (const _event of watch) await workspace!.checkDisk() }
      catch (error) {
        if (error instanceof NfspError && error.code === 'UNSUPPORTED') return
        watchKey = ''; setTimeout(updateWatch, 3000)
      }
    })()), 500)
  }
  workspace.subscribe(updateWatch); updateWatch()
  if (test) Object.assign(window, { editorWorkspace: workspace })
}
function showError(error: unknown): void {
  if (workspace) workspace.notify(error instanceof Error ? error.message : String(error))
  else root.render(<div className="welcome"><h1>{t('title')}</h1><p role="alert">{String(error)}</p><button onClick={() => { void start().catch(showError) }}>{t('retry')}</button></div>)
}
void start().catch(showError)
