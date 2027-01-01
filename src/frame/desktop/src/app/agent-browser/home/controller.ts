/* What home shows besides the reading (Agent browser product upgrade TODO §3.6): the owner's notifications of the
 * Agent browser, the websites the Agent's browser is signed in to, and what the stats add to the reading — the tokens
 * the Agent used and the storage its browser takes. All of it is read without starting the browser (`browser.sign_ins`
 * and `browser.storage` do not start it); signing out of a website may, as the owner pressed for it. Read while home
 * is shown; the tokens and the storage at most once a minute, and once for the desktop's status bar. One controller per
 * App window. */

import type { ActivityNotifyItem } from '@buckyos/desktop-shared/activity/model'
import { getBrowserBackend } from '../api/backend'
import { agentBrowserLaunchFromParams, openAgentBrowserLink } from '../launch'
import { siteControllerOf } from '../site/controller'
import { callFailure } from '../site/manage'
import { checkSignInMessage } from '../site/messages'
import { getReadingServices } from '../site/services'
import type { AgentBrowserStore } from '../store/store'
import { getHomeServices } from './services'

/** A website the Agent's browser is signed in to (K2): noticed by a fixed rule, checked by the Agent on request. */
export interface SignIn {
  host: string
  /** `pending`: noticed, not checked; `signed_in`: the Agent saw who is signed in; `signed_out`: the sign-in is gone. */
  state: 'pending' | 'signed_in' | 'signed_out'
  account: string | null
  signedInAt: number
  checkedAt: number | null
  /** `form`: a password form was sent; `handover`: the owner handed the page back after the Agent asked for a sign-in. */
  via: 'form' | 'handover'
  /** The page the tab showed when the sign-in was noticed: where a check looks. */
  url: string | null
}

export interface HomeSnapshot {
  /** The owner's notifications of the Agent browser, newest first; null: not read (yet), or msg-center did not answer. */
  notifies: ActivityNotifyItem[] | null
  /** null: not read (yet), or the Agent's service did not answer. */
  signIns: SignIn[] | null
  /** The browser's profile and download folders (`browser.storage`); null: not read (yet). */
  storage: { profile: number; downloads: number } | null
  /** The Spider library in its bucket; null: not read (yet). */
  library: number | null
  /** The tokens the Agent used today and in the last 7 days (today included); null: not read (yet). */
  tokens: { today: number; week: number } | null
  /** Websites the Agent was asked to check, by when: until the check shows. */
  checking: Record<string, number>
  /** The website being signed out of. */
  signingOut: string | null
}

const POLL_MS = 30_000
/** The tokens and the storage are read again at most this often. */
const STATS_MS = 60_000
/** How long a check that was asked for is awaited before the row stops saying so. */
const CHECK_WAIT_MS = 10 * 60_000
/** How often the sign-ins are read while a check is under way. */
const CHECK_POLL_MS = 5000

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value)
}

const moment = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : null)

/** `browser.sign_ins`, newest sign-in first. */
export function parseSignIns(value: unknown): SignIn[] {
  const rows = isRecord(value) && Array.isArray(value.sign_ins) ? value.sign_ins : []
  return rows.filter(isRecord).flatMap((row): SignIn[] => {
    if (typeof row.host !== 'string' || !row.host) return []
    return [{
      host: row.host,
      state: row.state === 'signed_in' || row.state === 'signed_out' ? row.state : 'pending',
      account: typeof row.account === 'string' && row.account ? row.account : null,
      signedInAt: moment(row.signed_in_at_ms) ?? 0,
      checkedAt: moment(row.checked_at_ms),
      via: row.via === 'handover' ? 'handover' : 'form',
      url: typeof row.url === 'string' && row.url ? row.url : null,
    }]
  }).sort((a, b) => b.signedInAt - a.signedInAt)
}

/** The start of the local day `days` days before today. */
export function dayStart(days = 0): number {
  const start = new Date()
  start.setHours(0, 0, 0, 0)
  start.setDate(start.getDate() - days)
  return start.getTime()
}

export class HomeController {
  private readonly store: AgentBrowserStore
  private snapshot: HomeSnapshot = { notifies: null, signIns: null, storage: null, library: null, tokens: null, checking: {}, signingOut: null }
  private readonly listeners = new Set<() => void>()
  private agentId = ''
  private stopStore: (() => void) | null = null
  private shown = false
  private timer = 0
  private checkTimer = 0
  private statsAt = 0
  private statsReading = false

  constructor(store: AgentBrowserStore) {
    this.store = store
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    if (!this.stopStore) {
      this.stopStore = this.store.subscribe(() => this.follow())
      this.follow()
    }
    return () => {
      this.listeners.delete(listener)
      if (this.listeners.size === 0) {
        this.stopStore?.()
        this.stopStore = null
        window.clearInterval(this.timer)
        window.clearTimeout(this.checkTimer)
        this.timer = 0
      }
    }
  }

  getSnapshot = () => this.snapshot

  private set(patch: Partial<HomeSnapshot>) {
    this.snapshot = { ...this.snapshot, ...patch }
    for (const listener of [...this.listeners]) listener()
  }

  private follow() {
    const agentId = this.store.getSnapshot().agent?.agentId ?? ''
    if (agentId === this.agentId) return
    this.agentId = agentId
    this.statsAt = 0
    this.set({ signIns: null, storage: null, tokens: null, checking: {}, signingOut: null })
    if (agentId) void this.refresh()
  }

  /** Home is on the stage: everything is read now and again while it stays. */
  setShown(shown: boolean) {
    if (shown === this.shown) return
    this.shown = shown
    window.clearInterval(this.timer)
    window.clearTimeout(this.checkTimer)
    this.timer = 0
    if (!shown) return
    void this.refresh()
    this.timer = window.setInterval(() => { if (document.visibilityState !== 'hidden') void this.refresh() }, POLL_MS)
  }

  /** Reads what home shows; the stats only when they are a minute old. Without home the stats are read once. */
  async refresh() {
    if (!this.agentId) return
    if (this.shown) await Promise.all([this.readNotifies(), this.readSignIns(), this.readStats()])
    else if (!this.statsAt) await this.readStats()
  }

  /** While the Agent is asked to check a sign-in, the sign-ins are read often, so its answer shows soon. */
  private followChecks() {
    window.clearTimeout(this.checkTimer)
    if (!this.shown || Object.keys(this.snapshot.checking).length === 0) return
    this.checkTimer = window.setTimeout(() => void this.readSignIns(), CHECK_POLL_MS)
  }

  private async readNotifies() {
    try {
      this.set({ notifies: (await (await getHomeServices()).notifies()) })
    } catch {
      // What was read last stays.
    }
  }

  async readSignIns() {
    const { agent } = this.store.getSnapshot()
    if (!agent) return
    try {
      const signIns = parseSignIns(await (await getBrowserBackend()).call<unknown>(agent, 'browser.sign_ins', {}))
      if (agent.agentId !== this.agentId) return
      // A check is done once the website was checked after it was asked for, or it is gone.
      const now = Date.now()
      const checking = Object.fromEntries(Object.entries(this.snapshot.checking).filter(([host, asked]) => {
        const row = signIns.find((item) => item.host === host)
        return !!row && row.state === 'pending' && now - asked < CHECK_WAIT_MS && !((row.checkedAt ?? 0) >= asked)
      }))
      this.set({ signIns, checking })
    } catch {
      if (!this.snapshot.signIns) this.set({ signIns: null })
    }
    this.followChecks()
  }

  private async readStats() {
    const { agent } = this.store.getSnapshot()
    if (!agent || this.statsReading || (this.statsAt && Date.now() - this.statsAt < STATS_MS)) return
    this.statsReading = true
    try {
      const backend = await getBrowserBackend()
      const services = await getHomeServices()
      const reading = getReadingServices()
      const [storage, library, today, week] = await Promise.all([
        backend.call<{ profile_bytes?: unknown; downloads_bytes?: unknown }>(agent, 'browser.storage', {}).then((value) => ({ profile: Number(value.profile_bytes) || 0, downloads: Number(value.downloads_bytes) || 0 }), () => this.snapshot.storage),
        reading.then((value) => value.libraryBytes()).catch(() => this.snapshot.library),
        services.tokens(agent.agentId, dayStart()).catch(() => null),
        services.tokens(agent.agentId, dayStart(6)).catch(() => null),
      ])
      if (agent.agentId !== this.agentId) return
      this.statsAt = Date.now()
      this.set({ storage, library, tokens: today !== null && week !== null ? { today, week } : this.snapshot.tokens })
    } finally {
      this.statsReading = false
    }
  }

  /** The desktop's status bar shows the stats: they are read once if home did not read them yet. */
  wantStats() {
    if (!this.statsAt && this.agentId) void this.readStats()
  }

  // ── Notifications ──

  private launchOf(item: ActivityNotifyItem) {
    if (!item.link) return null
    try {
      return agentBrowserLaunchFromParams(new URL(item.link, window.location.origin).searchParams)
    } catch {
      return null
    }
  }

  private otherAgent(launch: { agent?: string }): boolean {
    const { agent } = this.store.getSnapshot()
    return !!launch.agent && !!agent && launch.agent !== agent.agentId && launch.agent !== agent.agentDid
  }

  /** Whether a notification's link opens something: another Agent's browser, or what it names here. */
  notifyOpens(item: ActivityNotifyItem): boolean {
    const launch = this.launchOf(item)
    return !!launch && (this.otherAgent(launch) || !!(launch.upgrade || launch.source || launch.garden || launch.thread || launch.url || launch.chat))
  }

  /**
   * The owner opens a notification: it is marked seen, and its link is followed — what it names on home (an upgrade
   * request, a source's feeds, a garden, a paper), an address in the browser, the conversation. A link to another
   * Agent's browser opens that one.
   */
  openNotify(item: ActivityNotifyItem) {
    if (item.status === 'open') {
      this.set({ notifies: this.snapshot.notifies?.map((row) => (row.notifyId === item.notifyId ? { ...row, status: 'read' } : row)) ?? null })
      void getHomeServices().then((services) => services.ackNotify(item.notifyId)).catch(() => undefined)
    }
    const launch = this.launchOf(item)
    if (!launch || !item.link) return
    if (this.otherAgent(launch)) {
      openAgentBrowserLink(item.link)
      return
    }
    const { upgrade, source, garden, thread } = launch
    if (upgrade || source || garden || thread) siteControllerOf(this.store).openLaunch({ upgrade, source, garden, thread })
    if (launch.url) this.store.openInPage(launch.url)
    if (launch.chat) this.store.setChatOpen(true)
  }

  async seenUpgrades(ids: string[]) {
    try {
      const services = await getHomeServices()
      const seen = (await services.notifies()).filter((item) => item.status === 'open' && ids.includes(this.launchOf(item)?.upgrade ?? '')).map((item) => item.notifyId)
      if (seen.length === 0) return
      this.set({ notifies: this.snapshot.notifies?.map((row) => (seen.includes(row.notifyId) ? { ...row, status: 'read' } : row)) ?? null })
      await Promise.all(seen.map((notifyId) => services.ackNotify(notifyId).catch(() => undefined)))
    } catch {
      return
    }
  }

  /** "Got it": the notification is dismissed (`notify.dismiss`, archived for MessageHub too) and leaves the list. */
  async dismissNotify(item: ActivityNotifyItem) {
    this.set({ notifies: this.snapshot.notifies?.filter((row) => row.notifyId !== item.notifyId) ?? null })
    try {
      await (await getHomeServices()).dismissNotify(item.notifyId)
    } catch (error) {
      siteControllerOf(this.store).showNotice('action_failed', callFailure(error))
      await this.readNotifies()
    }
  }

  // ── Websites signed in to ──

  /** The Agent is asked in the conversation which account the browser is signed in with on a website. */
  async checkSignIn({ host, url }: Pick<SignIn, 'host' | 'url'>): Promise<boolean> {
    const sent = await this.store.askAgent(checkSignInMessage({ host, url })).catch(() => false)
    if (sent) {
      this.set({ checking: { ...this.snapshot.checking, [host]: Date.now() } })
      this.followChecks()
    } else siteControllerOf(this.store).showNotice('check_unsent', host)
    return sent
  }

  /** Clears what the browser keeps for a website (its cookies and storage), which signs it out there. */
  async signOut(host: string): Promise<boolean> {
    const { agent } = this.store.getSnapshot()
    if (!agent || this.snapshot.signingOut) return false
    this.set({ signingOut: host })
    try {
      await (await getBrowserBackend()).call(agent, 'browser.sign_out_site', { host })
      this.set({ signIns: this.snapshot.signIns?.filter((row) => row.host !== host) ?? null })
      return true
    } catch (error) {
      siteControllerOf(this.store).showNotice('action_failed', callFailure(error))
      return false
    } finally {
      this.set({ signingOut: null })
      void this.readSignIns()
    }
  }

  /** Every sign-in cleared (`browser.clear_profile`, which clears the record too). */
  async clearSignIns(): Promise<boolean> {
    const cleared = await this.store.clearProfile()
    await this.readSignIns()
    return cleared
  }
}

const controllers = new WeakMap<AgentBrowserStore, HomeController>()

/** Home's controller of an App window. */
export function homeControllerOf(store: AgentBrowserStore): HomeController {
  let controller = controllers.get(store)
  if (!controller) {
    controller = new HomeController(store)
    controllers.set(store, controller)
  }
  return controller
}
