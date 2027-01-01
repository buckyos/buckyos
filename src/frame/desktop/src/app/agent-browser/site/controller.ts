/* The owner's reading as home shows it (Spider–garden split TODO §3.11, Agent browser product upgrade TODO §3.6): the
 * sources — the Agent's, kept in the Spider library (`spider.json` and the feeds, read from HomeStation's bucket), and
 * the ones HomeStation fetches by itself — the gardens, the owner's garden Apps with the sources each may read, and
 * the papers, HomeStation threads handed to the Agent. Nothing here starts the browser or writes to the Agent by
 * itself: the Agent is asked only when the owner adds or removes a website, builds a garden or accepts an upgrade.
 * What the owner switches (a source paused, synced now, the reading records, a garden's sources) goes to the
 * maintenance Goal's jobs and `spider.json` directly, without the Agent. One controller per App window. It keeps the
 * websites and gardens the Agent was asked for until they show, and what is open over home. */

import { getBrowserBackend, type BrowserAgent } from '../api/backend'
import { homeControllerOf } from '../home/controller'
import type { HomeLaunch } from '../launch'
import { normalizeUrl, siteOfHost } from './urls'
import type { AgentBrowserStore } from '../store/store'
import { decideUpgrade, earlierRequests, grantGarden, readFeed, readSpider, setReadingEnabled, setSourcePaused, sourceOf, type Feed, type Spider, type SpiderSource } from './data'
import { callFailure, readJobs, runJob, setJobEnabled, type Job } from './manage'
import { addSourceMessage, createGardenMessage, removeSourceMessage, upgradeMessage } from './messages'
import type { Recommended } from './recommended'
import { getReadingServices, type FeedSource, type GardenApp, type HomeStationSource, type Paper } from './services'
import { upgradeWorkOf, upgradeWorks, type UpgradeWork } from './upgradeWork'

/**
 * A website the owner asked the Agent to add, until `spider.json` has it as a source. The request goes out at once;
 * the Agent Service queues it with the browser's other tasks.
 */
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
  asked_at: number
  /** The request could not be sent; it goes out when the owner tries again. */
  failed?: boolean
}

/** What became of a website the owner asked to add: asked for, a source already, being added already, not a website. */
export type AddOutcome = 'queued' | 'known' | 'pending' | 'invalid'

/** What the owner has for a website (K8): nothing, a request to add it under way, or a source. */
export type SourceStateOf = { state: 'none' } | { state: 'adding' } | { state: 'source'; sourceId: string; title: string }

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
  kind: 'add_unsent' | 'add_again' | 'upgrade_unsent' | 'upgrade_unsaved' | 'remove_unsent' | 'garden_unsent' | 'check_unsent' | 'action_failed'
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
  /** The owner's papers; null: not read (yet), or HomeStation did not answer. */
  papers: Paper[] | null
  recommended: Recommended | null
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
  upgradeWorks: Record<string, UpgradeWork>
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

/** The key a website is asked for by: its host with dashes; null when the address is not a website. */
function addKey(url: string): { url: string; host: string; key: string } | null {
  try {
    const address = normalizeUrl(url)
    return { url: address.url, host: address.host, key: siteOfHost(address.host) }
  } catch {
    return null
  }
}

export class SiteController {
  private readonly store: AgentBrowserStore
  private snapshot: SiteSnapshot = {
    status: 'loading', spider: null, feeds: {}, gardens: null, homestation: null, papers: null, recommended: null,
    adds: remembered<PendingAdd>(ADDS_KEY, (item) => typeof item.key === 'string' && typeof item.url === 'string' && typeof item.asked_at === 'number'),
    pendingGardens: remembered<PendingGarden>(GARDENS_KEY, (item) => typeof item.name === 'string' && Array.isArray(item.sources) && Array.isArray(item.urls)),
    sheet: null, notice: null, manage: null, jobs: null, acting: {}, synced: {},
    removing: remembered<string>(REMOVING_KEY, (item) => typeof item === 'string'),
    upgradeWorks: {},
  }
  private readonly listeners = new Set<() => void>()
  private agentId = ''
  private stopStore: (() => void) | null = null
  private shown = false
  private timer = 0
  private reading: Promise<void> | null = null
  private again = false
  /** What a launch asked of home, until the library was read. */
  private wanted: HomeLaunch = {}
  private readonly sentUpgrades = new Set<string>()
  private readonly deciding = new Set<string>()
  private finished = 0
  private readonly workResults = new Map<string, ReturnType<typeof upgradeWorkOf>>()
  private noticeId = 0

  constructor(store: AgentBrowserStore) {
    this.store = store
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

  /** A notice over home about what the owner just did elsewhere on it. */
  showNotice(kind: SiteNotice['kind'], detail: string) {
    this.notify(kind, detail)
  }

  dismissNotice() {
    if (this.snapshot.notice) this.set({ notice: null })
  }

  // ── The App window ──

  /** The App shows an Agent's browser: the reading is read, and what is being added is followed whatever is on the stage. */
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

  /** Home is on the stage. */
  setShown(shown: boolean) {
    if (shown === this.shown) return
    this.shown = shown
    if (shown) void this.load()
    else this.schedule()
  }

  private follow() {
    const { agent, tasks } = this.store.getSnapshot()
    const agentId = agent?.agentId ?? ''
    const finished = tasks?.finished.length ?? 0
    const ended = finished !== this.finished
    this.finished = finished
    if (agentId === this.agentId) {
      if (ended && this.snapshot.spider?.upgrades.some((item) => item.state === 'accepted')) void this.load()
      return
    }
    this.agentId = agentId
    if (!agentId) return
    this.wanted = this.store.takeLaunch()
    this.set({ sheet: null, notice: null, manage: null, jobs: null, acting: {}, synced: {} })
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
      } else this.schedule()
    })
    return this.reading
  }

  /** The owner wants what home shows read again: the reading, and home's own (news, sign-ins, stats). */
  reload() {
    void this.load()
    void homeControllerOf(this.store).refresh()
  }

  private async read() {
    const first = this.snapshot.status === 'loading' || this.snapshot.status === 'failed'
    const services = await getReadingServices()
    // The gardens, HomeStation's sources and the papers are their services' own: one that does not answer leaves the rest.
    const others = Promise.all([
      services.gardens().catch(() => this.snapshot.gardens),
      services.homeStationSources().catch(() => this.snapshot.homestation),
      services.papers().catch(() => this.snapshot.papers),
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
      const [gardens, homestation, papers, recommended] = await others
      const works = await this.readUpgradeWorks(spider).catch(() => this.snapshot.upgradeWorks)
      this.set({ status: spider ? 'ready' : 'absent', spider, feeds, jobs, gardens, homestation, papers, recommended, upgradeWorks: works })
      this.settleAdds()
      this.settleGardens()
      this.settleSources()
      if (first) this.takeWanted()
    } catch {
      const [gardens, homestation, papers, recommended] = await others
      this.set({ gardens, homestation, papers, recommended, ...(first ? { status: 'failed' as const } : {}) })
      if (first) this.takeWanted()
    }
  }

  private async readUpgradeWorks(spider: Spider | null): Promise<Record<string, UpgradeWork>> {
    const { sheet } = this.snapshot
    const asked = (spider?.upgrades ?? []).filter((item) => item.state === 'accepted' || (item.state === 'closed' && sheet?.kind === 'upgrade' && sheet.id === item.id))
    const { agent } = this.store.getSnapshot()
    if (!agent || asked.length === 0) return {}
    await this.store.refreshTasks()
    const since = Math.min(...asked.map((item) => item.decided_at ?? 0))
    const backend = await getBrowserBackend()
    return upgradeWorks(await Promise.all((this.store.getSnapshot().tasks?.finished ?? []).filter((task) => (task.finishedAt ?? 0) >= since).map(async (task) => {
      const key = `${task.sid}:${task.finishedAt}`
      if (!this.workResults.has(key)) {
        const read = await backend.call<unknown>(agent, 'session.read', { sid: task.sid, report: false, worklog: 0 }).then(upgradeWorkOf, () => undefined)
        if (read !== undefined) this.workResults.set(key, read)
      }
      return { sid: task.sid, title: task.title, finishedAt: task.finishedAt ?? 0, work: this.workResults.get(key) ?? null }
    })))
  }

  private schedule() {
    window.clearTimeout(this.timer)
    if (!this.stopStore) return
    const { adds, pendingGardens, synced } = this.snapshot
    const waiting = adds.some((add) => !add.failed) || pendingGardens.some((garden) => !garden.failed) || Object.keys(synced).length > 0
    if (waiting || this.shown) this.timer = window.setTimeout(() => void this.load(), waiting ? WAITING_POLL_MS : POLL_MS)
  }

  /**
   * What a launch (a notification's link) asked of home, once what it names was read: an upgrade request opens; a
   * source's feeds, a garden and a paper's latest issue open where they are (HomeStation, the garden's App, AI
   * Workspace). One that is not there (yet) leaves home as it is.
   */
  private takeWanted() {
    const { upgrade, source, garden, thread } = this.wanted
    this.wanted = {}
    const { spider, gardens, papers } = this.snapshot
    const found = upgrade ? spider?.upgrades.find((item) => item.id === upgrade) : undefined
    if (found) this.openSheet({ kind: 'upgrade', id: found.id })
    if (source) this.openSourceFeeds(source)
    const app = garden ? gardens?.find((item) => item.name === garden || item.appId === garden || item.id === garden) : undefined
    if (app) void this.openGarden(app)
    const paper = thread ? papers?.find((item) => item.id === thread) : undefined
    if (paper?.last?.url) void this.openPaper(paper)
  }

  /** What a notification's link names on home, once it was read again (a garden that was just built is there). */
  openLaunch(launch: HomeLaunch) {
    this.wanted = launch
    void this.load().then(() => this.takeWanted())
  }

  // ── What the owner has for a website (K8) ──

  /** The owner's source for a website, or a request to add it that is under way; `none` before the library was read. */
  sourceStateOf(url: string): SourceStateOf {
    const { status, spider } = this.snapshot
    if (status === 'loading' || status === 'failed') return { state: 'none' }
    const source = spider ? sourceOf(spider, url) : null
    if (source) return { state: 'source', sourceId: source.id, title: source.title }
    return this.addOf(url) ? { state: 'adding' } : { state: 'none' }
  }

  /** HomeStation with every feed of a source of the Agent's. */
  openSourceFeeds(sourceId: string) {
    const title = this.snapshot.spider?.sources.find((source) => source.id === sourceId)?.title
    this.openFeeds({ kind: 'spider', id: sourceId, ...(title ? { title } : {}) })
  }

  /** HomeStation with every feed of a source, the Agent's or its own. */
  openFeeds(source: FeedSource) {
    void getReadingServices().then((services) => services.openSource(source))
  }

  openSheet(sheet: SiteSheet | null) {
    this.set({ sheet })
    // What a source's job did, and what became of a request's work, is read with the rest.
    if (sheet?.kind === 'source' || sheet?.kind === 'upgrade') void this.load()
  }

  // ── Manage ──

  /** "Manage" over home: the maintenance Goal, what is recorded. */
  openManage(tab: ManageTab) {
    this.set({ manage: tab })
    this.store.showHome()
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
  private ask(text: string): Promise<boolean> {
    return this.store.askAgent(text).catch(() => false)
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
    const key = addKey(url)?.key
    return key ? this.snapshot.adds.find((add) => add.key === key) ?? null : null
  }

  private setAdds(adds: PendingAdd[]) {
    remember(ADDS_KEY, adds.map((add) => ({ ...add, failed: undefined })))
    this.set({ adds })
  }

  /** Asks the Agent for a website in the conversation; one that cannot be sent waits for the owner to try again. */
  private async sendAdd(add: PendingAdd) {
    const sent = await this.ask(addSourceMessage(add))
    if (!sent) this.notify('add_unsent', add.host)
    this.setAdds(this.snapshot.adds.map((item) => (item.key === add.key ? { ...item, failed: !sent } : item)))
    if (sent) this.schedule()
  }

  /** Records a website as asked for unless the reading has it or it was asked for already; the request is sent by the caller. */
  private enqueue({ url, title, note, garden }: { url: string; title: string; note: string; garden?: string }): [AddOutcome, PendingAdd | null] {
    const address = addKey(url)
    if (!address || !this.agentId) return ['invalid', null]
    if (this.snapshot.spider && sourceOf(this.snapshot.spider, address.url)) return ['known', null]
    if (this.snapshot.adds.some((add) => add.key === address.key)) return ['pending', null]
    const add: PendingAdd = { key: address.key, agentId: this.agentId, url: address.url, host: address.host, title: title.trim(), note: note.trim(), ...(garden ? { garden } : {}), asked_at: Date.now() }
    this.setAdds([...this.snapshot.adds, add])
    return ['queued', add]
  }

  /**
   * The owner adds a website (the "+" of a page, a garden, the bookmarks): the Agent is asked in the conversation at
   * once, and the Agent Service queues it with the browser's other tasks. Until the source shows in `spider.json` the
   * website is being added.
   */
  requestAdd(entry: { url: string; title: string; note: string; garden?: string }): AddOutcome {
    const [outcome, add] = this.enqueue(entry)
    if (add) void this.sendAdd(add)
    return outcome
  }

  /** A recommended source: its sample package is installed as it is. */
  requestPreset(preset: { id: string; title: string }) {
    if (!this.agentId || this.snapshot.spider?.sources.some((source) => source.id === preset.id) || this.snapshot.adds.some((add) => add.key === preset.id)) return
    const add: PendingAdd = { key: preset.id, agentId: this.agentId, url: '', host: preset.title, title: preset.title, note: '', preset: preset.id, asked_at: Date.now() }
    this.setAdds([...this.snapshot.adds, add])
    void this.sendAdd(add)
  }

  /** Websites chosen from a bookmarks file: each is asked for, in the order chosen. */
  async queueAdds(entries: Array<{ url: string; title: string }>) {
    for (const entry of entries) {
      const [, add] = this.enqueue({ ...entry, note: '' })
      if (add) await this.sendAdd(add)
    }
  }

  /** The owner stops waiting for a website (what the Agent already started goes on). */
  removeAdd(key: string) {
    this.setAdds(this.snapshot.adds.filter((add) => add.key !== key))
  }

  retryAdd(key: string) {
    const add = this.snapshot.adds.find((item) => item.key === key)
    if (add) void this.sendAdd(add)
  }

  /** A website that was asked for is done once `spider.json` has its source (being prepared, or not added after all). */
  private settleAdds() {
    const { spider, adds } = this.snapshot
    if (!spider) return
    const left = adds.filter((add) => !sourceOfAdd(spider, add))
    if (left.length !== adds.length) this.setAdds(left)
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

  /** The canvas of a paper's latest issue. */
  async openPaper(paper: Paper) {
    (await getReadingServices()).openPaper(paper)
  }

  /** HomeStation's thread wizard, to hand a new paper to the Agent. */
  async newPaper() {
    (await getReadingServices()).newPaper()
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
    const left = pendingGardens.filter((pending) => !gardens.some((garden) => garden.name === pending.name))
    if (left.length !== pendingGardens.length) this.setPendingGardens(left)
  }

  // ── Upgrade requests ──

  /**
   * The owner's answer to an upgrade request. "Upgrade" asks the Agent in the conversation (once) and then records
   * `accepted`: the request stays shown, with where its work goes. "Not now" records `dismissed`, also for the accepted
   * requests it asked more than. The notifications about them are marked seen. False when it did not work: the request
   * stays open.
   */
  async decide(id: string, decision: 'accepted' | 'dismissed'): Promise<boolean> {
    const { spider } = this.snapshot
    const upgrade = spider?.upgrades.find((item) => item.id === id)
    if (!spider || !upgrade || this.deciding.has(id)) return false
    this.deciding.add(id)
    try {
      const earlier = earlierRequests(spider, upgrade).map((item) => item.id)
      if (decision === 'accepted' && !this.sentUpgrades.has(id)) {
        if (!await this.ask(upgradeMessage({ id, widens: earlier, file: upgrade.file, goalId: upgrade.goal_id }))) {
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
      void homeControllerOf(this.store).seenUpgrades([id, ...earlier])
      if (decision === 'dismissed') this.set({ sheet: null })
      await this.load()
      return true
    } finally {
      this.deciding.delete(id)
    }
  }

  showUpgradeProgress(id: string) {
    this.set({ sheet: null })
    this.store.setChatOpen(true, id)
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
