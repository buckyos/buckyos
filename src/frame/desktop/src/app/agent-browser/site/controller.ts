/* Home mode: the owner's reading (Spider–garden split TODO §3.11). Two blocks: the sources — the Agent's, kept in the
 * Spider library (`spider.json` and the feeds, read from HomeStation's bucket), and the ones HomeStation fetches by
 * itself — and the gardens, the owner's garden Apps with the sources each may read. Nothing here starts the browser
 * or writes to the Agent by itself: the Agent is asked only when the owner adds or removes a website, builds a garden,
 * accepts an upgrade or wants a page tidied. What the owner switches (a source paused, synced now, the reading records,
 * a garden's sources) goes to the maintenance Goal's jobs and `spider.json` directly, without the Agent. One
 * controller per App window. It keeps where the owner is (the reading, or a page tidied by itself), the websites and
 * gardens the Agent was asked for until they show, and what is open over home. */

import { getBrowserBackend, type BrowserAgent } from '../api/backend'
import type { PageHint } from '../api/types'
import { agentBrowserExtensions } from '../extensions'
import { readReflowState, reflowControllerOf, type ReflowController } from '../reflow/controller'
import { normalizeUrl, siteOfHost } from '../reflow/library'
import type { AgentBrowserStore } from '../store/store'
import { decideUpgrade, displayState, grantGarden, readFeed, readSpider, setReadingEnabled, setSourcePaused, sourceOf, type Feed, type Spider, type SpiderSource } from './data'
import { callFailure, readJobs, runJob, setJobEnabled, type Job } from './manage'
import { addSourceMessage, createGardenMessage, removeSourceMessage, upgradeMessage } from './messages'
import type { Recommended } from './recommended'
import { getReadingServices, type GardenApp, type HomeStationSource } from './services'

/** Where the owner is in home mode: the reading, or a page tidied by itself. */
export type Place =
  | { kind: 'reading' }
  | { kind: 'page'; url: string; title: string }

/** A website the owner wants added, until `spider.json` has it as a source that is past `preparing`. */
export interface PendingAdd {
  /** The source id it gets: its host with dashes, or the recommended source's id. The same website is not asked for twice. */
  key: string
  /** The Agent that is asked. */
  agentId: string
  /** Empty for a recommended source. */
  url: string
  /** What it is called until it is a source: the host, or the recommended source's title. */
  host: string
  title: string
  note: string
  /** A recommended source, installed as it is. */
  preset?: string
  /** The garden that is to read it. */
  garden?: string
  /** `queued`: waits for its turn (one website is added at a time); `asked`: the request is in the conversation. */
  state: 'queued' | 'asked'
  /** The request could not be sent; it goes out when the owner tries again. */
  failed?: boolean
}

/** What became of a website the owner asked to add: asked for (in turn), a source already, being added already, not a website. */
export type AddOutcome = 'queued' | 'known' | 'pending' | 'invalid'

/** A garden the owner asked for, until its App is installed. */
export interface PendingGarden {
  /** `garden-<name>`. */
  name: string
  title: string
  agentId: string
  sources: string[]
  urls: string[]
  note: string
  asked_at: number
  failed?: boolean
}

export type SiteSheet =
  | { kind: 'start' }
  | { kind: 'upgrade'; id: string }
  | { kind: 'source'; id: string }
  | { kind: 'garden'; id: string }
  | { kind: 'new_garden' }

export interface SiteNotice {
  id: number
  kind: 'add_unsent' | 'add_again' | 'upgrade_unsent' | 'upgrade_unsaved' | 'remove_unsent' | 'garden_unsent' | 'action_failed'
  /** The website, garden or upgrade it is about; for `action_failed` the service's own sentence. */
  detail: string
}

/** The pages of "manage": the maintenance Goal, what is recorded. */
export type ManageTab = 'goal' | 'records'

/** What the owner just asked for a source, while it is under way. */
export type SourceAction = 'sync' | 'pause' | 'resume' | 'remove'

export interface SiteSnapshot {
  /** `absent`: the user has no Spider library yet; `failed`: it could not be read and nothing was read before. */
  status: 'loading' | 'ready' | 'absent' | 'failed'
  spider: Spider | null
  /** The feeds of the sources; null: the source has none yet. */
  feeds: Record<string, Feed | null>
  /** The owner's garden Apps; null: not read (yet), or `apps.list` did not answer. */
  gardens: GardenApp[] | null
  /** HomeStation's own website and RSS sources; null: not read (yet), or HomeStation did not answer. */
  homestation: HomeStationSource[] | null
  recommended: Recommended | null
  place: Place
  canGoBack: boolean
  adds: PendingAdd[]
  pendingGardens: PendingGarden[]
  sheet: SiteSheet | null
  notice: SiteNotice | null
  /** "Manage" covers home, on this page. */
  manage: ManageTab | null
  /** The jobs of the maintenance Goal, read while home is shown; null: not read (yet), or this Agent does not maintain the sources. */
  jobs: Job[] | null
  /** Sources with a request of the owner under way. */
  acting: Record<string, SourceAction>
  /** Sources a sync was asked for, by when: until a run that started after it shows. */
  synced: Record<string, number>
  /** Sources the Agent was asked to remove, until `spider.json` has them no more. */
  removing: string[]
}

/** Whether the Agent whose browser this is maintains the sources: its Goal's jobs are this Agent's service's. */
export function maintainedBy(spider: Spider | null, agent: BrowserAgent | null): 'this' | 'other' | 'none' {
  if (!spider?.maintainer?.agent || !spider.maintainer.goal_id) return 'none'
  return agent && spider.maintainer.agent === agent.agentDid ? 'this' : 'other'
}

/** The job that syncs a source (`src-<source>` unless `spider.json` names another). */
export const jobOf = (source: SpiderSource): string => source.job || `src-${source.id}`

const ADDS_KEY = 'buckyos.agent-browser.site.adds'
const REMOVING_KEY = 'buckyos.agent-browser.site.removing'
const GARDENS_KEY = 'buckyos.agent-browser.site.gardens'
const HISTORY_MAX = 50
const POLL_MS = 30_000
/** While a website or a garden is being added, or a sync the owner asked for is awaited. */
const WAITING_POLL_MS = 5000
/** How long a sync that was asked for is awaited before the row stops saying so. */
const SYNC_WAIT_MS = 120_000

function remembered<T>(key: string, keep: (item: T) => boolean): T[] {
  try {
    const list = JSON.parse(window.localStorage.getItem(key) ?? '[]') as unknown
    return Array.isArray(list) ? (list as T[]).filter((item) => !!item && keep(item)) : []
  } catch {
    return []
  }
}

function remember(key: string, list: unknown[]) {
  try {
    window.localStorage.setItem(key, JSON.stringify(list))
  } catch { /* no storage */ }
}

/** The source `spider.json` has for a website that was asked for: by what it matches, or by the id it gets. */
export function sourceOfAdd(spider: Spider | null, add: PendingAdd): SpiderSource | null {
  return spider ? (add.url ? sourceOf(spider, add.url) : null) ?? spider.sources.find((source) => source.id === add.key) ?? null : null
}

const pageOf = (place: Place): string | null => (place.kind === 'page' ? place.url : null)

export class SiteController {
  private readonly store: AgentBrowserStore
  private readonly reflow: ReflowController
  private snapshot: SiteSnapshot = {
    status: 'loading', spider: null, feeds: {}, gardens: null, homestation: null, recommended: null, place: { kind: 'reading' }, canGoBack: false,
    adds: remembered<PendingAdd>(ADDS_KEY, (item) => typeof item.key === 'string' && typeof item.url === 'string'),
    pendingGardens: remembered<PendingGarden>(GARDENS_KEY, (item) => typeof item.name === 'string' && Array.isArray(item.sources) && Array.isArray(item.urls)),
    sheet: null, notice: null, manage: null, jobs: null, acting: {}, synced: {},
    removing: remembered<string>(REMOVING_KEY, (item) => typeof item === 'string'),
  }
  private readonly listeners = new Set<() => void>()
  private history: Place[] = []
  private agentId = ''
  private stopStore: (() => void) | null = null
  private shown = false
  private timer = 0
  private reading: Promise<void> | null = null
  private again = false
  /** What a launch asked for, until the library was read. */
  private wanted: { url?: string; upgrade?: string } = {}
  private sending = false
  private readonly sentUpgrades = new Set<string>()
  private noticeId = 0

  constructor(store: AgentBrowserStore) {
    this.store = store
    this.reflow = reflowControllerOf(store)
    this.reflow.setOpenLink((url) => void this.openUrl(url))
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  getSnapshot = () => this.snapshot

  private set(patch: Partial<SiteSnapshot>) {
    this.snapshot = { ...this.snapshot, ...patch }
    for (const listener of [...this.listeners]) listener()
  }

  private notify(kind: SiteNotice['kind'], detail: string) {
    this.set({ notice: { id: ++this.noticeId, kind, detail } })
  }

  dismissNotice() {
    if (this.snapshot.notice) this.set({ notice: null })
  }

  // ── The App window ──

  /** The App shows an Agent's browser: the reading is read, and what is being added is followed in every mode. */
  attach() {
    if (this.stopStore) return
    this.stopStore = this.store.subscribe(() => this.follow())
    this.follow()
    this.schedule()
  }

  detach() {
    this.stopStore?.()
    this.stopStore = null
    window.clearTimeout(this.timer)
  }

  /** Home mode is on the stage. */
  setShown(shown: boolean) {
    if (shown === this.shown) return
    this.shown = shown
    if (shown) void this.load()
    else this.schedule()
  }

  private follow() {
    const agentId = this.store.getSnapshot().agent?.agentId ?? ''
    if (agentId === this.agentId) return
    this.agentId = agentId
    if (!agentId) return
    this.wanted = this.store.takeLaunch()
    this.history = []
    this.set({ place: { kind: 'reading' }, canGoBack: false, sheet: null, notice: null, manage: null, jobs: null, acting: {}, synced: {} })
    void this.load()
  }

  // ── What is read ──

  /** Reads everything again; a read under way is followed by one more. */
  load(): Promise<void> {
    if (this.reading) {
      this.again = true
      return this.reading
    }
    this.reading = this.read().finally(() => {
      this.reading = null
      if (this.again) {
        this.again = false
        void this.load()
      } else {
        void this.pump()
        this.schedule()
      }
    })
    return this.reading
  }

  private async read() {
    const first = this.snapshot.status === 'loading' || this.snapshot.status === 'failed'
    const services = await getReadingServices()
    // The gardens and HomeStation's sources are their services' own: one that does not answer leaves the rest.
    const others = Promise.all([
      services.gardens().catch(() => this.snapshot.gardens),
      services.homeStationSources().catch(() => this.snapshot.homestation),
      this.snapshot.recommended ?? services.recommended().catch(() => null),
    ])
    try {
      const library = await services.library()
      const spider = (await readSpider(library))?.spider ?? null
      const feeds: Record<string, Feed | null> = {}
      await Promise.all((spider?.sources ?? []).map(async ({ id }) => { feeds[id] = await readFeed(library, id).catch(() => this.snapshot.feeds[id] ?? null) }))
      const { agent } = this.store.getSnapshot()
      const jobs = spider?.maintainer && agent && maintainedBy(spider, agent) === 'this' && (this.shown || this.snapshot.manage)
        ? await readJobs(agent, spider.maintainer.goal_id).catch(() => null)
        : this.snapshot.jobs
      const [gardens, homestation, recommended] = await others
      this.set({ status: spider ? 'ready' : 'absent', spider, feeds, jobs, gardens, homestation, recommended })
      this.settleAdds()
      this.settleGardens()
      this.settleSources()
      if (first) this.takeWanted()
    } catch {
      const [gardens, homestation, recommended] = await others
      this.set({ gardens, homestation, recommended, ...(first ? { status: 'failed' as const } : {}) })
    }
  }

  private schedule() {
    window.clearTimeout(this.timer)
    if (!this.stopStore) return
    const { adds, pendingGardens, synced } = this.snapshot
    const waiting = adds.some((add) => add.state === 'asked') || pendingGardens.some((garden) => !garden.failed) || Object.keys(synced).length > 0
    if (waiting || this.shown) this.timer = window.setTimeout(() => void this.load(), waiting ? WAITING_POLL_MS : POLL_MS)
  }

  /** The owner wants what is shown read again: the reading, or the tidied page made again. */
  reload() {
    if (this.snapshot.place.kind === 'page') { void this.reflow.redo(); return }
    void this.load()
  }

  private takeWanted() {
    const { url, upgrade } = this.wanted
    this.wanted = {}
    const found = upgrade ? this.snapshot.spider?.upgrades.find((item) => item.id === upgrade) : undefined
    if (found?.state === 'open') this.set({ sheet: { kind: 'upgrade', id: found.id } })
    else if (found?.source) this.set({ sheet: { kind: 'source', id: found.source } })
    else if (url) void this.openUrl(url)
  }

  // ── Where the owner is ──

  /** The reading, with what was open over it closed. */
  showReading() {
    this.moveTo({ kind: 'reading' })
    this.set({ manage: null })
    this.store.setMode('home')
  }

  /** A page tidied by itself, with what the library has for it. */
  showPage(url: string, title = '') {
    this.moveTo({ kind: 'page', url, title })
  }

  back() {
    const place = this.history.pop()
    if (place) this.enter(place)
  }

  private moveTo(place: Place) {
    const before = this.snapshot.place
    if (pageOf(before) !== pageOf(place)) this.history = [...this.history, before].slice(-HISTORY_MAX)
    this.enter(place)
  }

  private enter(place: Place) {
    if (place.kind === 'page') this.reflow.show(place.url, place.title)
    this.set({ place, canGoBack: this.history.length > 0 })
    if (place.kind === 'reading') void this.load()
  }

  /** The source of the reading that collects this address. */
  private sourceFor(url: string): SpiderSource | null {
    return this.snapshot.spider ? sourceOf(this.snapshot.spider, url) : null
  }

  /** Whether a page was tidied for this address before (`browser.reflow_state`, which starts no browser). */
  private async hasPage(url: string): Promise<boolean> {
    const { agent } = this.store.getSnapshot()
    if (!agent) return false
    try {
      return (await readReflowState(agent, url)).view !== null
    } catch {
      return false
    }
  }

  /** An address from a link or a launch: the page tidied for it, the source that collects it, or the original site. The Agent is not asked. */
  async openUrl(url: string) {
    await this.settled()
    if (await this.hasPage(url)) { this.showPage(url); return }
    const source = this.sourceFor(url)
    if (source) { this.showSource(source.id); return }
    this.store.openInPage(url)
  }

  /** The reading, with one source open. */
  private showSource(id: string) {
    this.moveTo({ kind: 'reading' })
    this.set({ manage: null, sheet: { kind: 'source', id } })
    this.store.setMode('home')
  }

  /** The first read is over. */
  private async settled() {
    while (this.snapshot.status === 'loading') await this.load()
  }

  /**
   * The Reflow button of the original page. What the owner already has opens in home mode: the page tidied for the
   * address (or asked of the Agent), the source that collects its website, the website being added. Otherwise the
   * owner chooses, and `browser.page_hint` says what to offer first.
   */
  async reflowPage(url: string, title: string): Promise<'opened' | PageHint['hint']> {
    await this.settled()
    if (this.reflow.waitsFor(url) || await this.hasPage(url)) {
      this.showPage(url, title)
      this.store.setMode('home')
      return 'opened'
    }
    const source = this.sourceFor(url)
    if (source) { this.showSource(source.id); return 'opened' }
    if (this.addOf(url)) { this.showReading(); return 'opened' }
    const { agent } = this.store.getSnapshot()
    if (!agent) return 'unknown'
    try {
      return (await (await getBrowserBackend()).call<PageHint>(agent, 'browser.page_hint', {})).hint
    } catch {
      return 'unknown'
    }
  }

  /** The owner wants this page tidied by itself, maybe with a line for the Agent: it is asked of the Agent and waited for in home mode. */
  tidyPage(url: string, title: string, note: string) {
    this.showPage(url, title)
    this.store.setMode('home')
    void this.reflow.request(note)
  }

  openSheet(sheet: SiteSheet | null) {
    this.set({ sheet })
    // What a source's job did is read with the rest.
    if (sheet?.kind === 'source') void this.load()
  }

  // ── Manage ──

  /** "Manage" over home: the maintenance Goal, what is recorded. */
  openManage(tab: ManageTab) {
    this.set({ manage: tab })
    this.store.setMode('home')
    void this.load()
  }

  closeManage() {
    this.set({ manage: null })
  }

  // ── The Agent's sources ──

  /** The Goal and job of a source, when this Agent maintains the sources. */
  private jobTarget(id: string): { agent: BrowserAgent; goalId: string; jobId: string; source: SpiderSource } | null {
    const { spider } = this.snapshot
    const { agent } = this.store.getSnapshot()
    const source = spider?.sources.find((item) => item.id === id)
    if (!spider?.maintainer || !agent || !source || maintainedBy(spider, agent) !== 'this') return null
    return { agent, goalId: spider.maintainer.goal_id, jobId: jobOf(source), source }
  }

  /** Runs what the owner asked for a source; while it runs the source says so, and a failure shows the service's reason. */
  private async act(id: string, action: SourceAction, run: () => Promise<void>) {
    if (this.snapshot.acting[id]) return
    this.set({ acting: { ...this.snapshot.acting, [id]: action } })
    try {
      await run()
    } catch (error) {
      this.notify('action_failed', callFailure(error))
    }
    this.set({ acting: Object.fromEntries(Object.entries(this.snapshot.acting).filter(([key]) => key !== id)) })
    await this.load()
  }

  /** Sends `text` to the browser conversation, which wakes the Agent; false when the conversation is not there. */
  private async ask(text: string): Promise<boolean> {
    try {
      const send = agentBrowserExtensions.askAgent
      const context = await this.store.whenConversation()
      if (!send || !context) throw Error('the conversation is not available')
      await send({ text }, context)
      return true
    } catch {
      return false
    }
  }

  /** A sync of the source now (after a failure, or once the owner signed in): its job runs out of turn, without the Agent. */
  async syncSource(id: string) {
    const target = this.jobTarget(id)
    if (!target) return
    await this.act(id, 'sync', async () => {
      const asked = Date.now()
      await runJob(target.agent, target.goalId, target.jobId)
      this.set({ synced: { ...this.snapshot.synced, [id]: asked } })
    })
  }

  /** A website that could not be added: the Agent is asked to try again, with the message it was asked with the first time. */
  async retrySource(id: string) {
    const target = this.jobTarget(id)
    if (!target) return
    await this.act(id, 'sync', async () => {
      const { title, home_url: url } = target.source
      this.notify(await this.ask(addSourceMessage({ url, title, note: '' })) ? 'add_again' : 'add_unsent', title)
    })
  }

  /** Pauses a source or resumes it: its job is switched, then `spider.json` says so. */
  async pauseSource(id: string, paused: boolean) {
    const target = this.jobTarget(id)
    if (!target) return
    await this.act(id, paused ? 'pause' : 'resume', async () => {
      await setJobEnabled(target.agent, target.goalId, target.jobId, !paused)
      await setSourcePaused(await (await getReadingServices()).library(), id, paused)
    })
  }

  /** Removing a source takes its program, its job and its place in the Goal with it: the Agent is asked, once. */
  async removeSource(id: string) {
    const target = this.jobTarget(id)
    if (!target || this.snapshot.removing.includes(id)) return
    await this.act(id, 'remove', async () => {
      if (!await this.ask(removeSourceMessage({ id, title: target.source.title, url: target.source.home_url }))) {
        this.notify('remove_unsent', target.source.title)
        return
      }
      this.setRemoving([...this.snapshot.removing, id])
    })
  }

  private setRemoving(removing: string[]) {
    remember(REMOVING_KEY, removing)
    this.set({ removing })
  }

  /** The reading records switched on or off in `spider.json`; false when it was not written. */
  async setReading(enabled: boolean): Promise<boolean> {
    try {
      await setReadingEnabled(await (await getReadingServices()).library(), enabled)
    } catch (error) {
      this.notify('action_failed', callFailure(error))
      return false
    }
    await this.load()
    return true
  }

  /** What was asked for is settled once it shows: a source that is gone, a run that started after the sync was asked for. */
  private settleSources() {
    const { spider, jobs, removing, synced } = this.snapshot
    if (!spider) return
    const left = removing.filter((id) => spider.sources.some((source) => source.id === id))
    if (left.length !== removing.length) this.setRemoving(left)
    const now = Date.now()
    const waiting = Object.fromEntries(Object.entries(synced).filter(([id, asked]) => {
      const source = spider.sources.find((item) => item.id === id)
      const job = source && jobs?.find((item) => item.job_id === jobOf(source))
      return !!source && now - asked < SYNC_WAIT_MS && !(job?.last_run && !job.running && job.last_run.at_ms >= asked)
    }))
    if (Object.keys(waiting).length !== Object.keys(synced).length) this.set({ synced: waiting })
  }

  // ── Adding websites ──

  private addOf(url: string): PendingAdd | null {
    try {
      const key = siteOfHost(normalizeUrl(url).host)
      return this.snapshot.adds.find((add) => add.key === key) ?? null
    } catch {
      return null
    }
  }

  private setAdds(adds: PendingAdd[]) {
    remember(ADDS_KEY, adds.map((add) => ({ ...add, failed: undefined })))
    this.set({ adds })
  }

  /** Puts a website in the queue unless the reading has it or it is waiting already. */
  private enqueue({ url, title, note, garden }: { url: string; title: string; note: string; garden?: string }): AddOutcome {
    let address: { url: string; host: string }
    let key: string
    try {
      address = normalizeUrl(url)
      key = siteOfHost(address.host)
    } catch {
      return 'invalid'
    }
    if (!this.agentId) return 'invalid'
    if (this.sourceFor(address.url)) return 'known'
    if (this.snapshot.adds.some((add) => add.key === key)) return 'pending'
    this.setAdds([...this.snapshot.adds, { key, agentId: this.agentId, url: address.url, host: address.host, title: title.trim(), note: note.trim(), ...(garden ? { garden } : {}), state: 'queued' }])
    return 'queued'
  }

  /**
   * The owner adds a website: the Agent is asked in the conversation (after the ones asked before), and home shows it
   * waiting — or the source, when the reading has it already. One for a garden leaves the owner where they are.
   */
  requestAdd(entry: { url: string; title: string; note: string; garden?: string }): AddOutcome {
    const outcome = this.enqueue(entry)
    if (!entry.garden) {
      const source = outcome === 'known' ? this.sourceFor(entry.url) : null
      if (source) this.showSource(source.id)
      else this.showReading()
    }
    void this.pump()
    return outcome
  }

  /** A recommended source: its sample package is installed as it is. */
  requestPreset(preset: { id: string; title: string }) {
    if (!this.agentId || this.snapshot.spider?.sources.some((source) => source.id === preset.id) || this.snapshot.adds.some((add) => add.key === preset.id)) return
    this.setAdds([...this.snapshot.adds, { key: preset.id, agentId: this.agentId, url: '', host: preset.title, title: preset.title, note: '', preset: preset.id, state: 'queued' }])
    void this.pump()
  }

  /** Websites chosen from a bookmarks file: asked of the Agent one at a time. */
  queueAdds(entries: Array<{ url: string; title: string }>) {
    for (const entry of entries) this.enqueue({ ...entry, note: '' })
    void this.pump()
  }

  /** The owner stops waiting for a website (what the Agent already started goes on). */
  removeAdd(key: string) {
    this.setAdds(this.snapshot.adds.filter((add) => add.key !== key))
    void this.pump()
  }

  retryAdd(key: string) {
    this.setAdds(this.snapshot.adds.map((add) => (add.key === key ? { ...add, failed: false } : add)))
    void this.pump()
  }

  /** A website that was asked for is done once its source is past `preparing`: the next one goes out. */
  private settleAdds() {
    const { spider, feeds, adds } = this.snapshot
    if (!spider) return
    const left = adds.filter((add) => {
      const source = sourceOfAdd(spider, add)
      return !source || (add.state === 'asked' && displayState(spider, source, feeds[source.id] ?? null) === 'preparing')
    })
    if (left.length !== adds.length) this.setAdds(left)
  }

  /** Sends the next request when none is under way; not before the library was read, which may have the website already. */
  private async pump() {
    if (this.sending || this.snapshot.status === 'loading') return
    const { adds } = this.snapshot
    const { agent } = this.store.getSnapshot()
    if (!agent || adds.some((add) => add.state === 'asked')) return
    const next = adds.find((add) => add.state === 'queued' && !add.failed && add.agentId === agent.agentId)
    if (!next) return
    this.sending = true
    const sent = await this.ask(addSourceMessage(next))
    if (!sent) this.notify('add_unsent', next.host)
    this.sending = false
    this.setAdds(this.snapshot.adds.map((add) => (add.key === next.key ? (sent ? { ...add, state: 'asked' } : { ...add, failed: true }) : add)))
    if (sent) this.schedule()
  }

  // ── Gardens ──

  /** Which sources a garden may read, written into `spider.json` by the owner directly; false when it was not written. */
  async grantGarden(garden: GardenApp, title: string, grant: { sources: string[]; login: boolean }): Promise<boolean> {
    try {
      await grantGarden(await (await getReadingServices()).library(), garden.id, { title, ...grant })
    } catch (error) {
      this.notify('action_failed', callFailure(error))
      return false
    }
    await this.load()
    return true
  }

  async openGarden(garden: GardenApp) {
    (await getReadingServices()).openGarden(garden)
  }

  /** Where who can open a garden is changed: its App's settings. */
  async openGardenSettings(garden: GardenApp) {
    (await getReadingServices()).openGardenSettings(garden)
  }

  /** HomeStation, where its own sources are managed. */
  async openHomeStation() {
    (await getReadingServices()).openHomeStation()
  }

  private setPendingGardens(pendingGardens: PendingGarden[]) {
    remember(GARDENS_KEY, pendingGardens.map((garden) => ({ ...garden, failed: undefined })))
    this.set({ pendingGardens })
  }

  /** A new garden: the Agent is asked in the conversation to build it, and home shows it waiting until its App is there. */
  async requestGarden(request: { name: string; title: string; sources: string[]; urls: string[]; note: string }): Promise<boolean> {
    if (!this.agentId) return false
    const name = `garden-${request.name}`
    const pending: PendingGarden = { ...request, name, title: request.title.trim(), note: request.note.trim(), agentId: this.agentId, asked_at: Date.now() }
    this.setPendingGardens([...this.snapshot.pendingGardens.filter((garden) => garden.name !== name), pending])
    this.showReading()
    return this.sendGarden(pending)
  }

  private async sendGarden(garden: PendingGarden): Promise<boolean> {
    const sent = await this.ask(createGardenMessage({ ...garden, name: garden.name.slice('garden-'.length) }))
    if (!sent) this.notify('garden_unsent', garden.title)
    this.setPendingGardens(this.snapshot.pendingGardens.map((item) => (item.name === garden.name ? { ...item, failed: !sent } : item)))
    if (sent) this.schedule()
    return sent
  }

  retryGarden(name: string) {
    const garden = this.snapshot.pendingGardens.find((item) => item.name === name)
    if (garden) void this.sendGarden(garden)
  }

  /** The owner stops waiting for a garden (what the Agent already started goes on). */
  removePendingGarden(name: string) {
    this.setPendingGardens(this.snapshot.pendingGardens.filter((garden) => garden.name !== name))
  }

  /** A garden that was asked for is done once its App is installed. */
  private settleGardens() {
    const { gardens, pendingGardens } = this.snapshot
    if (!gardens) return
    const left = pendingGardens.filter((pending) => !gardens.some((garden) => garden.appId === pending.name))
    if (left.length !== pendingGardens.length) this.setPendingGardens(left)
  }

  // ── Upgrade requests ──

  /**
   * The owner's answer to an upgrade request. "Upgrade" asks the Agent in the conversation (once) and then records
   * `accepted`; "Not now" records `dismissed`. False when it did not work: the request stays open.
   */
  async decide(id: string, decision: 'accepted' | 'dismissed'): Promise<boolean> {
    const upgrade = this.snapshot.spider?.upgrades.find((item) => item.id === id)
    if (!upgrade) return false
    if (decision === 'accepted' && !this.sentUpgrades.has(id)) {
      if (!await this.ask(upgradeMessage({ id, file: upgrade.file, goalId: upgrade.goal_id }))) {
        this.notify('upgrade_unsent', upgrade.title)
        return false
      }
      this.sentUpgrades.add(id)
    }
    try {
      await decideUpgrade(await (await getReadingServices()).library(), id, decision)
    } catch {
      this.notify('upgrade_unsaved', upgrade.title)
      return false
    }
    this.set({ sheet: null })
    await this.load()
    return true
  }
}

const controllers = new WeakMap<AgentBrowserStore, SiteController>()

/** The reading's controller of an App window. */
export function siteControllerOf(store: AgentBrowserStore): SiteController {
  let controller = controllers.get(store)
  if (!controller) {
    controller = new SiteController(store)
    controllers.set(store, controller)
  }
  return controller
}
