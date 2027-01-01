/* The App's state: the user's Agents, the Agent being looked at, the screen of its browser, its browser
 * conversation and its tasks, and the requests the page raised outside itself. One screen channel at a time; while
 * there is none (home shown, browser unavailable) the browser's state comes from `browser.status`, which does not
 * start it. */

import type { LocalFile, SelectedContent, ZoneContent } from 'buckyos/content'
import { parseWorkTree } from '../../../components/conversation/worksessions/model'
import { parseUiConversation } from '../../messagehub/agentpanel/model'
import { getMessageHubStore, type MessageHubStore } from '../../messagehub/store'
import type { MessageHubContext, Session } from '../../messagehub/types'
import { getBrowserBackend, type BrowserAgent, type BrowserBackend } from '../api/backend'
import { ScreenChannel, type ChannelFailure, type ChannelStatus } from '../api/channel'
import { browserErrorCode, DEFAULT_GROUP } from '../api/types'
import type { BrowserGroup, BrowserStatus, PageHint, RequestResult, ScreenFocus, ScreenFrame, ScreenInput, ScreenRequest, ScreenState, ScreenUpstream } from '../api/types'
import { subscribeBrowserSession } from '../conversation/session'
import { agentBrowserExtensions, type ConversationContext } from '../extensions'
import type { AgentBrowserLaunch, BrowserView, HomeLaunch } from '../launch'
import { getHomeServices } from '../home/services'
import { CONTINUE_ANSWER, taskMessage } from '../site/messages'
import { normalizeUrl } from '../site/urls'
import { rememberedQuality, rememberQuality, type QualityChoice, type TierName } from '../screen/quality'
import { viewportFor, type Size } from '../screen/viewport'
import { toNavigableUrl } from '../shell/address'
import { agentFree, browserTasksOf, pausedByOwner, type BrowserTasks } from '../tasks/model'

export type Phase = 'loading' | 'error' | 'empty' | 'pick' | 'agent'
export type PendingAction = 'clear_profile' | 'task'
export interface Notice { id: number; kind: 'agent_in_control' | 'offline' | 'failed' | 'profile_cleared'; code?: string }

export interface AgentBrowserSnapshot {
  phase: Phase
  agents: BrowserAgent[]
  agent: BrowserAgent | null
  /** `browser.status` of the Agent; null until the first answer. */
  browser: BrowserStatus | null
  /** The Agent's service did not answer `browser.status`. */
  browserError: boolean
  /** MessageHub for the browser conversation: `unavailable` when it could not be reached (the browser stays usable). */
  conversations: 'loading' | 'ready' | 'unavailable'
  /** The browser conversation as MessageHub has it: the bound one (`default_session_id`), or the one found for it since. */
  session: Session | null
  /** The browser conversation is open beside the stage (a desktop) or over it (a phone). */
  chatOpen: boolean
  chatUpgrade: string | null
  /** What the stage shows (TODO §3.1): the App's home, or the browser's page. */
  view: BrowserView
  /** The view is decided by the first `browser.status` (the last page, or home without one); the stage waits until then. */
  viewPending: boolean
  /** The browser conversation's tasks; null until read, or while there is no browser conversation. */
  tasks: BrowserTasks | null
  desktopSite: boolean
  /** How clear the screen's frames are: the user's choice, and the tier the screen asks for now (null without one). */
  screenQuality: QualityChoice
  screenTier: TierName | null
  screenStatus: ChannelStatus | 'idle'
  screenFailure: ChannelFailure | null
  screenAttempts: number
  state: ScreenState | null
  /** The current group as the screen last reported it, or `browser.status` while no screen is connected. */
  group: BrowserGroup | null
  /** The last `focus` of the screen: whether the page's focus is on something that takes text. */
  pageFocus: ScreenFocus | null
  /** The browser stopped under the connected screen and `browser.ensure` did not bring it back. */
  restartFailed: boolean
  requests: ScreenRequest[]
  notice: Notice | null
  pending: PendingAction | null
}

type PageRequest = { kind: 'url'; url: string } | { kind: 'tab'; tabId: string } | { kind: 'new_tab' }

const AGENT_KEY = 'buckyos.agent-browser.agent'
const DESKTOP_SITE_KEY = 'buckyos.agent-browser.desktop-site'
const STATUS_POLL_MS = 5000
const TASKS_POLL_MS = 5000
const VIEWPORT_DEBOUNCE_MS = 120
const NOTICE_MS = 2600
/** How long a stopped browser is given to come back by itself (the service restarts one that crashed) before the App starts it. */
const RESTART_MS = 2500
/** How long the conversation side is given to come up after the App opened. */
const CONVERSATION_WAIT_MS = 6000

function sameAddress(a: string, b: string): boolean {
  if (a === b) return true
  try { return normalizeUrl(a).url === normalizeUrl(b).url } catch { return false }
}

function remembered(key: string): string | null {
  try { return window.localStorage.getItem(key) } catch { return null }
}

function remember(key: string, value: string | null) {
  try {
    if (value === null) window.localStorage.removeItem(key)
    else window.localStorage.setItem(key, value)
  } catch { /* no storage */ }
}

export const browserUsable = (snapshot: AgentBrowserSnapshot): boolean => !!snapshot.browser && snapshot.browser.enabled && snapshot.browser.available
/** Whether the user's input reaches the page: not while the Agent is operating the browser. */
export const canOperate = (snapshot: AgentBrowserSnapshot): boolean => snapshot.group?.controller !== 'agent'

export class AgentBrowserStore {
  private snapshot: AgentBrowserSnapshot = {
    phase: 'loading', agents: [], agent: null, browser: null, browserError: false, conversations: 'loading', session: null, chatOpen: false, chatUpgrade: null, view: 'home', viewPending: false, tasks: null,
    desktopSite: remembered(DESKTOP_SITE_KEY) === '1', screenQuality: rememberedQuality(), screenTier: null, screenStatus: 'idle', screenFailure: null, screenAttempts: 0, state: null,
    group: null, pageFocus: null, restartFailed: false, requests: [], notice: null, pending: null,
  }
  private readonly listeners = new Set<() => void>()
  private readonly frameListeners = new Set<(frame: ScreenFrame) => void>()
  private backend: BrowserBackend | null = null
  private channel: ScreenChannel | null = null
  private hub: MessageHubStore | null = null
  private hubContext: MessageHubContext | null = null
  private stopHub: (() => void) | null = null
  /** The browser conversation found (or started) since the Agent was entered. */
  private sessionId: string | null = null
  private screenSize: Size | null = null
  private stageSize: Size | null = null
  private pollTimer = 0
  private tasksTimer = 0
  private tasksKey = ''
  private viewportTimer = 0
  private noticeTimer = 0
  private restartTimer = 0
  private noticeId = 0
  private pressedAt = -Infinity
  /** What the launch asked of home, until home took it. */
  private launch: AgentBrowserLaunch | null = null
  /** What the page was shown for (an address, a tab), until the screen is connected and takes it. */
  private pendingPage: PageRequest | null = null
  private epoch = 0
  private run = 0
  private disposed = false

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  getSnapshot = () => this.snapshot

  private update(patch: Partial<AgentBrowserSnapshot>) {
    if (this.disposed) return
    this.snapshot = { ...this.snapshot, ...patch }
    for (const listener of [...this.listeners]) listener()
  }

  // ── Agents ──

  async start(launch?: AgentBrowserLaunch) {
    const run = ++this.run
    this.disposed = false
    this.launch = launch ?? null
    this.update({ phase: 'loading' })
    try {
      this.backend = await getBrowserBackend()
      const agents = await this.backend.agents()
      if (run !== this.run) return
      if (agents.length === 0) { this.update({ phase: 'empty', agents }); return }
      const wanted = launch?.agent ?? remembered(AGENT_KEY)
      const agent = agents.find((item) => item.agentId === wanted || item.agentDid === wanted) ?? (agents.length === 1 ? agents[0] : null)
      // What home handles shows home first; an address is the browser's; otherwise the first `browser.status` decides.
      const forHome = !!(launch?.upgrade || launch?.source || launch?.garden || launch?.thread)
      const view: BrowserView | null = launch?.mode ?? (forHome ? 'home' : launch?.url ? 'page' : null)
      this.update({ agents, view: view ?? 'home', viewPending: view === null })
      if (agent) this.enter(agent)
      else this.update({ phase: 'pick' })
    } catch {
      if (run === this.run) this.update({ phase: 'error' })
    }
  }

  retry() {
    void this.start(this.launch ?? undefined)
  }

  /** What a launch names for home (`upgrade`, `source`, `garden`, `thread`), once. */
  takeLaunch(): HomeLaunch {
    const launch = this.launch
    this.launch = null
    if (!launch) return {}
    const { upgrade, source, garden, thread } = launch
    return { ...(upgrade ? { upgrade } : {}), ...(source ? { source } : {}), ...(garden ? { garden } : {}), ...(thread ? { thread } : {}) }
  }

  selectAgent(agentId: string) {
    const agent = this.snapshot.agents.find((item) => item.agentId === agentId)
    if (agent) this.enter(agent)
  }

  /** Back to the list of Agents (only offered when there are several). */
  leaveAgent() {
    this.leave()
    remember(AGENT_KEY, null)
    this.update({ phase: 'pick', agent: null })
  }

  private leave() {
    this.epoch += 1
    this.closeChannel()
    window.clearInterval(this.pollTimer)
    this.pollTimer = 0
    window.clearInterval(this.tasksTimer)
    this.tasksTimer = 0
    this.tasksKey = ''
    this.stopHub?.()
    this.stopHub = null
    this.hubContext = null
    this.sessionId = null
    this.pendingPage = null
    this.update({ browser: null, browserError: false, conversations: 'loading', session: null, chatOpen: false, chatUpgrade: null, tasks: null, state: null, group: null, pageFocus: null, restartFailed: false, requests: [], pending: null })
  }

  private enter(agent: BrowserAgent) {
    this.leave()
    remember(AGENT_KEY, agent.agentId)
    this.update({ phase: 'agent', agent })
    // An address of a launch is opened in the browser (a sign-in page a notification links to); `chat` opens the conversation.
    if (this.launch?.url) this.pendingPage = { kind: 'url', url: this.launch.url }
    if (this.launch?.chat) this.update({ chatOpen: true })
    if (this.launch) this.launch = { ...this.launch, url: undefined, chat: undefined }
    void this.refreshStatus()
    void this.enterHub()
    this.tasksTimer = window.setInterval(() => { if (document.visibilityState !== 'hidden') void this.refreshTasks() }, TASKS_POLL_MS)
  }

  // ── The browser conversation ──

  private async enterHub() {
    const epoch = this.epoch
    const hub = getMessageHubStore()
    const retry = this.snapshot.conversations === 'unavailable'
    this.update({ conversations: 'loading' })
    try {
      await hub.initialize()
      const context = hub.defaultContext()
      await hub.ensureOwner(context, retry)
      if (this.disposed || epoch !== this.epoch) return
      if (hub.ownerStatus(context).phase !== 'ready') throw Error('conversations unavailable')
      this.hub = hub
      this.hubContext = context
      const unsubscribe = hub.subscribe(() => this.refreshSession())
      const stopSync = hub.startSync(context, null)
      const stopFound = subscribeBrowserSession((agentId, sessionId) => {
        if (agentId !== this.snapshot.agent?.agentId) return
        this.sessionId = sessionId
        this.refreshSession()
        void this.refreshTasks()
      })
      this.stopHub = () => { unsubscribe(); stopSync(); stopFound() }
      this.update({ conversations: 'ready' })
      this.refreshSession()
      void this.refreshTasks()
    } catch {
      // The browser alone stays usable.
      if (!this.disposed && epoch === this.epoch) this.update({ conversations: 'unavailable' })
    }
  }

  retryConversations() {
    if (this.snapshot.conversations === 'unavailable') void this.enterHub()
  }

  conversationContext(): ConversationContext | null {
    const { agent } = this.snapshot
    return agent && this.hub && this.hubContext ? { agent, hub: this.hub, context: this.hubContext } : null
  }

  /** The conversation side, which comes up a moment after the App opens; null when it does not. */
  whenConversation(): Promise<ConversationContext | null> {
    const started = Date.now()
    return new Promise((resolve) => {
      const look = () => {
        const context = this.conversationContext()
        if (context || this.snapshot.conversations === 'unavailable' || Date.now() - started >= CONVERSATION_WAIT_MS) resolve(context)
        else window.setTimeout(look, 200)
      }
      look()
    })
  }

  private refreshSession() {
    const context = this.conversationContext()
    if (!context) return
    const id = this.sessionId ?? this.snapshot.browser?.default_session_id ?? null
    const session = id ? context.hub.sessions(context.context, context.agent.agentDid, 'active').find((item) => item.id === id) ?? null : null
    const before = this.snapshot.session
    if (before?.id !== session?.id || before?.unreadCount !== session?.unreadCount || before?.lastActiveAt !== session?.lastActiveAt) this.update({ session })
  }

  // ── Browser status ──

  async refreshStatus() {
    const { agent } = this.snapshot
    const backend = this.backend
    if (!agent || !backend) return
    const epoch = this.epoch
    try {
      const browser = await backend.call<BrowserStatus>(agent, 'browser.status', {})
      if (epoch !== this.epoch) return
      const group = browser.groups[0] ?? null
      // Opened without a view: the last page when the browser has one, else home.
      const decided = this.snapshot.viewPending ? { viewPending: false, view: (browser.enabled && browser.available && (group?.tabs.length ?? 0) > 0 ? 'page' : 'home') as BrowserView } : {}
      this.update({ browser, browserError: false, ...decided, ...(this.channel?.status === 'open' ? {} : { group }) })
      this.refreshSession()
    } catch {
      if (epoch !== this.epoch) return
      this.update({ browserError: true, ...(this.snapshot.viewPending ? { viewPending: false, view: 'home' as const } : {}) })
    }
    this.syncChannel()
  }

  // ── Tasks ──

  /**
   * The browser conversation's tasks: its current UI Session (`ui.conversation`) and the work sessions under it
   * (`session.work_tree`, finished ones included, which say whether the queue is stopped). Read while the App is seen.
   */
  async refreshTasks() {
    const { agent, browser } = this.snapshot
    const backend = this.backend
    const context = this.hubContext
    const sessionId = this.sessionId ?? browser?.default_session_id ?? null
    if (!agent || !backend || !context) return
    if (!sessionId) { if (this.snapshot.tasks) this.setTasks(null); return }
    const epoch = this.epoch
    try {
      const conversation = parseUiConversation(await backend.call<unknown>(agent, 'ui.conversation', { peer_did: context.ownerDid, session_id: sessionId }))
      if (epoch !== this.epoch) return
      const uiSid = conversation?.current?.session_id
      if (!uiSid) { this.setTasks(null); return }
      const tree = parseWorkTree(await backend.call<unknown>(agent, 'session.work_tree', { sid: uiSid }))
      if (epoch !== this.epoch || !tree || tree.session_id !== uiSid) return
      this.setTasks(browserTasksOf(uiSid, tree))
    } catch {
      // The tasks keep what was read last.
    }
  }

  private setTasks(tasks: BrowserTasks | null) {
    const key = JSON.stringify(tasks)
    if (key === this.tasksKey) return
    this.tasksKey = key
    this.update({ tasks })
  }

  // ── Screen ──

  /** Home on the stage; the screen is let go (home does not need the browser). */
  showHome() {
    if (this.snapshot.view === 'home' && !this.snapshot.viewPending) return
    this.pendingPage = null
    this.update({ view: 'home', viewPending: false })
    this.syncChannel()
  }

  /** The browser's page on the stage, where it was. */
  showPage() {
    if (this.snapshot.view === 'page' && !this.snapshot.viewPending) return
    this.update({ view: 'page', viewPending: false })
    this.syncChannel()
  }

  /** The page with the browser on `url`: the address is sent once the screen is connected. */
  openInPage(url: string) {
    this.pendingPage = { kind: 'url', url }
    this.showPage()
    this.openPending()
  }

  /** The page with one of the browser's tabs (`tabId`) or a new one: from home it is done once the screen is connected. */
  showTab(tabId?: string) {
    this.pendingPage = tabId ? { kind: 'tab', tabId } : { kind: 'new_tab' }
    this.showPage()
    this.openPending()
  }

  private openPending() {
    const request = this.pendingPage
    const { view, viewPending, screenStatus, state } = this.snapshot
    if (!request || view !== 'page' || viewPending || screenStatus !== 'open' || !state) return
    this.pendingPage = null
    if (request.kind === 'url') { if (!sameAddress(state.url, request.url)) this.navigate(request.url) }
    else if (request.kind === 'new_tab') this.openTab()
    else if (state.active_tab_id !== request.tabId) this.activateTab(request.tabId)
  }

  /** Opens the browser conversation, or puts it away. */
  setChatOpen(chatOpen: boolean, upgrade: string | null = null) {
    if (chatOpen !== this.snapshot.chatOpen || upgrade !== this.snapshot.chatUpgrade) this.update({ chatOpen, chatUpgrade: upgrade })
  }

  setDesktopSite(desktopSite: boolean) {
    if (desktopSite === this.snapshot.desktopSite) return
    remember(DESKTOP_SITE_KEY, desktopSite ? '1' : null)
    this.update({ desktopSite })
    this.syncChannel()
  }

  setScreenQuality(screenQuality: QualityChoice) {
    if (screenQuality === this.snapshot.screenQuality) return
    rememberQuality(screenQuality)
    this.update({ screenQuality })
    this.channel?.setQuality(screenQuality)
  }

  /** The size of the screen view (null when it is not shown) and of the area it would take. */
  setScreenSize(size: Size | null) {
    this.screenSize = size
    this.scheduleViewport()
  }

  setStageSize(size: Size) {
    this.stageSize = size
    if (!this.screenSize) this.scheduleViewport()
  }

  private scheduleViewport() {
    window.clearTimeout(this.viewportTimer)
    if (!this.channel) { this.syncChannel(); return }
    this.viewportTimer = window.setTimeout(() => this.syncChannel(), VIEWPORT_DEBOUNCE_MS)
  }

  private closeChannel() {
    window.clearTimeout(this.viewportTimer)
    window.clearTimeout(this.restartTimer)
    if (!this.channel) return
    this.channel.close()
    this.channel = null
    this.update({ screenStatus: 'idle', screenFailure: null, screenAttempts: 0, screenTier: null, pageFocus: null, restartFailed: false })
  }

  private syncChannel() {
    if (this.disposed) return
    const { phase, agent, view, viewPending, desktopSite } = this.snapshot
    const backend = this.backend
    const size = this.screenSize ?? this.stageSize
    const wanted = phase === 'agent' && !!agent && !!backend && browserUsable(this.snapshot) && view === 'page' && !viewPending && !!size && size.width > 0 && size.height > 0
    if (!wanted || !agent || !backend || !size) {
      this.closeChannel()
      this.syncPolling()
      return
    }
    const viewport = viewportFor(size, desktopSite)
    if (this.channel) {
      this.channel.setViewport(viewport)
      return
    }
    const channel = new ScreenChannel({
      groupId: DEFAULT_GROUP,
      viewport,
      quality: this.snapshot.screenQuality,
      onTier: (tier) => { if (this.channel === channel) this.update({ screenTier: tier.name }) },
      prepare: async () => {
        try {
          await backend.call<BrowserStatus>(agent, 'browser.ensure', {})
        } catch (error) {
          throw Object.assign(new Error(error instanceof Error ? error.message : String(error)), { code: browserErrorCode(error) ?? 'transport' })
        }
        return backend.token(agent)
      },
      open: () => backend.openScreen(agent),
      onStatus: (status, failure, attempts) => {
        if (this.channel !== channel) return
        // A new connection is told again what the pages are waiting for; the notices it is not told again stay.
        const requests = status === 'open' ? this.snapshot.requests.filter((item) => item.kind === 'download') : this.snapshot.requests
        this.update({ screenStatus: status, screenFailure: failure, screenAttempts: attempts, requests })
        this.openPending()
        if (status === 'failed' && failure?.code === 'browser_unavailable') void this.refreshStatus()
      },
      onState: (state) => {
        if (this.channel !== channel) return
        this.update({ state, group: state.group, ...(state.running ? { restartFailed: false } : {}) })
        this.openPending()
        this.watchRunning(state.running)
      },
      onFrame: (frame) => { if (this.channel === channel) for (const listener of [...this.frameListeners]) listener(frame) },
      onRequest: (request) => {
        if (this.channel !== channel) return
        this.update({ requests: [...this.snapshot.requests.filter((item) => item.request_id !== request.request_id), request] })
      },
      onRequestClosed: (requestId) => { if (this.channel === channel) this.removeRequest(requestId) },
      onFocus: (pageFocus) => { if (this.channel === channel) this.update({ pageFocus }) },
      onError: (failure) => {
        if (this.channel !== channel) return
        this.notify(failure.code === 'agent_in_control' ? 'agent_in_control' : 'failed', failure.code)
      },
    })
    this.channel = channel
    this.update({ screenStatus: 'connecting', screenFailure: null, screenAttempts: 0 })
    channel.start()
    this.syncPolling()
  }

  /** `browser.status` keeps the group's state fresh while no channel does, and notices the browser becoming available. */
  private syncPolling() {
    const polling = this.snapshot.phase === 'agent' && !this.channel
    if (polling && !this.pollTimer) this.pollTimer = window.setInterval(() => void this.refreshStatus(), STATUS_POLL_MS)
    if (!polling && this.pollTimer) { window.clearInterval(this.pollTimer); this.pollTimer = 0 }
  }

  retryScreen() {
    if (this.channel?.status === 'failed') this.channel.retry()
    else if (this.channel && this.snapshot.state?.running === false) void this.restartBrowser()
    else void this.refreshStatus()
  }

  /**
   * A browser that stopped under the connected screen (its sign-ins were cleared, it kept crashing) stays stopped
   * until someone asks for it: the screen that is looking does, once the service had the time to restart it itself.
   */
  private watchRunning(running: boolean) {
    window.clearTimeout(this.restartTimer)
    if (!running && !this.snapshot.restartFailed) this.restartTimer = window.setTimeout(() => void this.restartBrowser(), RESTART_MS)
  }

  private async restartBrowser() {
    window.clearTimeout(this.restartTimer)
    const { agent } = this.snapshot
    const backend = this.backend
    const channel = this.channel
    if (!agent || !backend || !channel || this.snapshot.state?.running !== false) return
    this.update({ restartFailed: false })
    try {
      await backend.call<BrowserStatus>(agent, 'browser.ensure', {})
    } catch {
      if (this.channel !== channel || this.snapshot.state?.running !== false) return
      this.update({ restartFailed: true })
      void this.refreshStatus()
    }
  }

  subscribeFrames(listener: (frame: ScreenFrame) => void) {
    this.frameListeners.add(listener)
    return () => { this.frameListeners.delete(listener) }
  }

  lastFrame(): ScreenFrame | null {
    return this.channel?.lastFrame ?? null
  }

  ackFrame(seq: number) {
    this.channel?.ack(seq)
  }

  private notify(kind: Notice['kind'], code?: string) {
    window.clearTimeout(this.noticeTimer)
    const id = ++this.noticeId
    this.update({ notice: { id, kind, ...(code ? { code } : {}) } })
    this.noticeTimer = window.setTimeout(() => { if (this.snapshot.notice?.id === id) this.update({ notice: null }) }, NOTICE_MS)
  }

  /** Sends what the user did to the page; refused (with a notice unless `quiet`) while the Agent operates or the screen is not connected. */
  private operate(message: ScreenUpstream, quiet = false): boolean {
    if (!canOperate(this.snapshot)) { if (!quiet) this.notify('agent_in_control'); return false }
    if (!this.channel?.send(message)) { if (!quiet) this.notify('offline'); return false }
    return true
  }

  /** `quiet` is for what follows a gesture that was already refused or announced (moves, releases). */
  sendInput(input: ScreenInput, quiet = false): boolean {
    const sent = this.operate({ type: 'input', ...input }, quiet)
    if (sent && (input.kind === 'key' || (input.kind === 'mouse' && input.action !== 'move') || (input.kind === 'touch' && input.phase !== 'move'))) this.pressedAt = performance.now()
    return sent
  }

  /** Whether the user pressed the page (pointer or key) within `ms`: what the page asks for right after is the answer to that press. */
  pressedWithin(ms: number): boolean {
    return performance.now() - this.pressedAt <= ms
  }

  /** Whether an address was sent: a blank tab is opened for it when the group has none. */
  navigate(text: string): boolean {
    const url = toNavigableUrl(text)
    if (!url) return false
    return this.operate(this.snapshot.state?.active_tab_id ? { type: 'nav', action: 'url', url } : { type: 'tab', action: 'open', url })
  }

  nav(action: 'back' | 'forward' | 'reload' | 'stop') {
    this.operate({ type: 'nav', action })
  }

  openTab(url?: string) {
    this.operate({ type: 'tab', action: 'open', ...(url ? { url } : {}) })
  }

  closeTab(tabId: string) {
    this.operate({ type: 'tab', action: 'close', tab_id: tabId })
  }

  activateTab(tabId: string) {
    this.operate({ type: 'tab', action: 'activate', tab_id: tabId })
  }

  // ── Requests outside the page ──

  private removeRequest(requestId: string) {
    if (this.snapshot.requests.some((item) => item.request_id === requestId)) this.update({ requests: this.snapshot.requests.filter((item) => item.request_id !== requestId) })
  }

  respond(requestId: string, result: RequestResult) {
    this.channel?.send({ type: 'respond', request_id: requestId, result })
    this.removeRequest(requestId)
  }

  /** A notice-only request (a download) the user has seen. */
  dismissRequest(requestId: string) {
    this.removeRequest(requestId)
  }

  /** Hands the chosen files to a `file_chooser` request: Zone files by path, files of this device by their bytes; the last one carries `done`. */
  async uploadFiles(requestId: string, items: SelectedContent[]) {
    const { agent } = this.snapshot
    const backend = this.backend
    if (!agent || !backend) return
    const files = items.filter((item): item is ZoneContent | LocalFile => item.kind === 'file')
    if (files.length === 0) { this.respond(requestId, { cancel: true }); return }
    try {
      for (const [index, item] of files.entries()) {
        const done = index === files.length - 1
        if (item.origin === 'local') await backend.upload(agent, requestId, item.file, done)
        else {
          if (item.source.kind !== 'cyfs-path') throw Error('Only a Zone path can be uploaded')
          await backend.call(agent, 'browser.upload', { request_id: requestId, zone_path: item.source.path.slice('cyfs://'.length) || '/', ...(done ? { done: true } : {}) })
        }
      }
      this.removeRequest(requestId)
    } catch (error) {
      this.notify('failed', browserErrorCode(error) ?? undefined)
    }
  }

  async exportDownload(downloadId: string): Promise<{ obj_id: string; name: string; size: number }> {
    const { agent } = this.snapshot
    if (!agent || !this.backend) throw Error('no Agent')
    return this.backend.call(agent, 'browser.download_export', { download_id: downloadId })
  }

  reportFailure(error: unknown) {
    this.notify('failed', browserErrorCode(error) ?? undefined)
  }

  // ── Handover ──

  private async groupCall(method: 'take_over' | 'hand_back' | 'hand_to_agent'): Promise<BrowserGroup> {
    const { agent } = this.snapshot
    const backend = this.backend
    if (!agent || !backend) throw Error('no Agent')
    const group = await backend.call<BrowserGroup>(agent, `browser.${method}`, { group_id: DEFAULT_GROUP })
    if (agent === this.snapshot.agent) this.update({ group })
    return group
  }

  // ── Tasks (K10) ──

  private async session(method: 'session.pause' | 'session.resume' | 'session.stop' | 'session.post', params: Record<string, unknown>) {
    const { agent } = this.snapshot
    const backend = this.backend
    if (!agent || !backend) throw Error('no Agent')
    await backend.call(agent, method, params)
  }

  /**
   * Runs one of the owner's operations on the tasks, one at a time, on the tasks as they are now (read again first, so
   * a pause a moment ago is seen); the tasks and the browser are read again after it.
   */
  private async taskAction<T>(run: () => Promise<T>, failed: T): Promise<T> {
    if (!this.snapshot.agent || !this.backend || this.snapshot.pending) return failed
    this.update({ pending: 'task' })
    try {
      await this.refreshTasks()
      return await run()
    } finally {
      this.update({ pending: null })
      void this.refreshTasks()
      if (!this.channel) void this.refreshStatus()
    }
  }

  /** The way to the browser conversation (found or started first); null when it cannot be reached. */
  private async messenger(): Promise<((text: string) => Promise<boolean>) | null> {
    const send = agentBrowserExtensions.askAgent
    const context = await this.whenConversation()
    if (!send || !context) return null
    return async (text) => {
      try {
        await send({ text }, context)
        return true
      } catch {
        return false
      }
    }
  }

  /** A fixed message to the browser conversation (K6), such as the check of a website's sign-in. */
  async askAgent(text: string): Promise<boolean> {
    const send = await this.messenger()
    return send ? send(text) : false
  }

  /**
   * A task for the Agent (K6 "Please do this task in my browser."): sent to the browser conversation, which queues it
   * behind the one being done. When the Agent is free and nothing waits, the page is handed to it first; a task that
   * cannot be sent leaves the page where it is.
   */
  giveTask({ url = '', title = '', note }: { url?: string; title?: string; note: string }): Promise<boolean> {
    return this.taskAction(async () => {
      const send = await this.messenger()
      if (!send) {
        this.notify('failed', 'task_unsent')
        return false
      }
      if (agentFree(this.snapshot) && browserUsable(this.snapshot)) {
        try {
          await this.groupCall('hand_to_agent')
        } catch (error) {
          this.notify('failed', browserErrorCode(error) ?? undefined)
          return false
        }
      }
      if (await send(taskMessage({ url, title, note }))) return true
      this.notify('failed', 'task_unsent')
      return false
    }, false)
  }

  /** Takes a waiting task off the queue (`session.stop`); a task stopped before it started does not stop the queue. */
  removeTask(sid: string): Promise<void> {
    return this.taskAction(async () => {
      try {
        await this.session('session.stop', { sid, scope: 'session' })
      } catch (error) {
        this.notify('failed', browserErrorCode(error) ?? undefined)
      }
    }, undefined)
  }

  /** The queue stopped after a task that failed or was stopped: its first waiting task goes on. */
  continueQueue(): Promise<void> {
    return this.taskAction(async () => {
      const queued = this.snapshot.tasks?.queued ?? []
      const next = queued.find((task) => task.state === 'paused') ?? queued[0]
      if (!next) return
      try {
        await this.session('session.resume', { sid: next.sid })
      } catch (error) {
        this.notify('failed', browserErrorCode(error) ?? undefined)
      }
    }, undefined)
  }

  /**
   * "Pause and take over": the task is paused first (`session.pause`), then the page is taken (`browser.take_over`), so
   * the Agent does not reason one more step about a command cut off under it. When the page cannot be taken the task is
   * resumed again. A task done in the conversation's own Turn (no work session) only has the page taken.
   */
  pauseTask(): Promise<void> {
    return this.taskAction(async () => {
      const current = this.snapshot.tasks?.current
      if (!current) {
        try { await this.groupCall('take_over') } catch (error) { this.notify('failed', browserErrorCode(error) ?? undefined) }
        return
      }
      try {
        await this.session('session.pause', { sid: current.sid })
      } catch (error) {
        this.notify('failed', browserErrorCode(error) ?? undefined)
        return
      }
      try {
        await this.groupCall('take_over')
      } catch {
        try {
          await this.session('session.resume', { sid: current.sid })
          this.notify('failed', 'pause_not_taken')
        } catch {
          this.notify('failed', 'pause_half')
        }
      }
    }, undefined)
  }

  /**
   * "Stop and take over" (and "Stop the task" while the owner holds the page): the task is stopped (`session.stop` of
   * its work session; without one, the Turn of the session holding the browser, or of the conversation — a UI session
   * is only ever stopped by the Turn), then the page is the owner's without a hold: taken from the Agent if it still
   * has it (its lease outlives the stop), and the hold let go.
   */
  stopTask(): Promise<void> {
    return this.taskAction(async () => {
      const { tasks, group } = this.snapshot
      const current = tasks?.current
      const sid = current?.sid ?? group?.lease?.session_id ?? tasks?.uiSid
      if (sid) {
        try {
          await this.session('session.stop', { sid, scope: current ? 'session' : 'turn' })
        } catch (error) {
          this.notify('failed', browserErrorCode(error) ?? undefined)
          return
        }
      }
      try {
        let now = this.snapshot.group
        if (now?.controller === 'agent') now = await this.groupCall('take_over')
        if (now?.user_hold) await this.groupCall('hand_back')
      } catch {
        this.notify('failed', 'stop_half')
      }
    }, undefined)
  }

  /**
   * "Let the Agent continue": the page goes back (`browser.hand_back`); the question the task waits on (`ask_user`, as
   * its manual says while the owner has the page) is answered with what the owner wrote, or `CONTINUE_ANSWER`, and any
   * other open one of it dismissed — without a question, what the owner wrote is posted to the task (`session.post`,
   * before its first step once resumed); and the task the owner paused is resumed (`session.resume`). Without a work
   * session it is the hand back of the conversation's Turn, with the message in the conversation.
   */
  resumeTask(note: string): Promise<void> {
    return this.taskAction(async () => {
      const current = this.snapshot.tasks?.current ?? null
      let group: BrowserGroup
      try {
        group = await this.groupCall('hand_back')
      } catch (error) {
        this.notify('failed', browserErrorCode(error) ?? undefined)
        return
      }
      if (!current) {
        const agent = this.snapshot.agent
        try {
          if (agent) await agentBrowserExtensions.afterHandover?.({ kind: 'hand_back', agent, group, note }, this.conversationContext())
        } catch {
          this.notify('failed', 'message_not_sent')
        }
        return
      }
      // A message that cannot be posted does not keep the task paused: the page is already back.
      let posted = true
      const text = note.trim()
      try {
        const services = await getHomeServices()
        const [asked, ...others] = await services.questions(current.sid)
        if (asked) {
          await services.answer(asked, { text: text || CONTINUE_ANSWER })
          for (const id of others) await services.answer(id, { dismiss: true }).catch(() => undefined)
        } else if (text) await this.session('session.post', { sid: current.sid, text })
      } catch {
        posted = false
      }
      if (pausedByOwner(current)) {
        try {
          await this.session('session.resume', { sid: current.sid })
        } catch {
          try {
            await this.groupCall('take_over')
            this.notify('failed', 'resume_failed')
          } catch {
            this.notify('failed', 'resume_half')
          }
          return
        }
      }
      if (!posted) this.notify('failed', 'message_not_sent')
    }, undefined)
  }

  // ── Settings ──

  async clearProfile(): Promise<boolean> {
    const { agent, pending } = this.snapshot
    const backend = this.backend
    if (!agent || !backend || pending) return false
    this.update({ pending: 'clear_profile' })
    try {
      await backend.call(agent, 'browser.clear_profile', {})
      this.notify('profile_cleared')
      // Clearing stops the browser: the screen that is looking asks for it again, with its tabs.
      if (this.channel) void backend.call<BrowserStatus>(agent, 'browser.ensure', {}).catch(() => undefined)
      return true
    } catch (error) {
      this.notify('failed', browserErrorCode(error) ?? undefined)
      return false
    } finally {
      this.update({ pending: null })
    }
  }

  /** What the page under the "+" looks like (`browser.page_hint`, which starts no browser). */
  async pageHint(): Promise<PageHint['hint']> {
    const { agent } = this.snapshot
    if (!agent || !this.backend) return 'unknown'
    try {
      return (await this.backend.call<PageHint>(agent, 'browser.page_hint', {})).hint
    } catch {
      return 'unknown'
    }
  }

  dispose() {
    this.run += 1
    this.leave()
    window.clearTimeout(this.noticeTimer)
    this.disposed = true
  }
}
