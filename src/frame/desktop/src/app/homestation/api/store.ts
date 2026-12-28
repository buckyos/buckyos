import type { AttachmentInput } from '../datamodel/inputs'
import type {
  AudienceSpec,
  CandidatePage,
  CardView,
  ContactGroup,
  DraftView,
  FilterRule,
  HomeInfo,
  IdentityView,
  ListRule,
  MentionPage,
  MuteRule,
  PersonalState,
  ProfileView,
  PublishedPage,
  PublishTask,
  ReaderIdentity,
  ReadingPage,
  ReadingQuery,
  RecommendedTopic,
  ResourceState,
  RuleTestResult,
  SavedItem,
  ShareTarget,
  SourceResolution,
  SourceItemsPage,
  SourceView,
  StreamChange,
  SyncStatus,
  TermsAcceptance,
  Thread,
  ThreadDetail,
  ThreadDraft,
  ThreadPage,
  ThreadSummary,
  TopicView,
  VersionInfo,
  WrappedBody,
} from '../datamodel/types'
import type { Did, ObjId } from '../protocol/feed'
import type { CommentList, EntryDebugView, HomeStationStore, LinkPreviewResult, ReadingSummary, StoreDomain, StoreSettings, StoreStatus } from '../store/types'
import { attachmentKindOf, fileMetaOf } from './fileKind'
import { setContentHome, type Transport, type UploadMeta } from './transport'
import { didDisplayName } from '../../../presentation/model'

const READING_PAGE = 8
const PUBLISHED_PAGE = 10
// Changes made elsewhere (an agent, another device) show within a minute; the user can check at once with `refresh`.
const POLL_MS = 60_000
const OWNER: ReaderIdentity = { kind: 'owner' }
const STORE_DOMAINS: StoreDomain[] = ['reading', 'candidates', 'published', 'comments', 'saved', 'sources', 'prefs', 'profile', 'drafts', 'mentions', 'threads']
const THREAD_QUERY: ReadingQuery = { filter: 'all', topicId: null, search: '', showFiltered: false }
const BOOTSTRAP_DOMAINS: StoreDomain[] = ['reading', 'candidates', 'sources', 'prefs']
const CARD_DOMAINS: StoreDomain[] = ['published', 'comments', 'saved']
const EMPTY_SUMMARY: ReadingSummary = { visible: 0, hiddenByRules: 0, hiddenByMute: 0 }
const EMPTY_SYNC: SyncStatus = { candidates: 0, preparing: 0, lastFetchAt: 0, sources: 0, failingSources: 0 }

interface Bootstrap {
  owner: Did
  user: string
  home?: HomeInfo
  settings: StoreSettings & { muteRules: MuteRule[]; filterRules: FilterRule[]; collectors: { did: Did; name: string }[]; terms?: TermsAcceptance | null }
  groups: ContactGroup[]
  friends: Did[]
  followers: Did[]
  following: { did: Did; name: string }[]
  /** People the user interacted with lately (commented on, mentioned, were mentioned by), newest first. */
  recentPeople?: Did[]
  identities: IdentityView[]
  topics: TopicView[]
  syncStatus: SyncStatus
  hiddenSummary: { hiddenByRules: number; hiddenByMute: number }
  versions: Record<string, number>
}

interface Lazy<T> {
  value?: T
  stale: boolean
  pending: boolean
}

function readerKey(reader: ReaderIdentity = OWNER) {
  return reader.kind === 'did' ? `did:${reader.did}` : reader.kind
}

function hueOf(did: string) {
  let hash = 2166136261
  for (const byte of new TextEncoder().encode(did)) hash = Math.imul(hash ^ byte, 16777619) >>> 0
  return hash % 360
}

// A media attachment must be what it claims to be, judged by its bytes.
async function uploadMeta(file: File, kind: AttachmentInput['kind']): Promise<UploadMeta> {
  const fileMeta = await fileMetaOf(file)
  if (kind !== 'file' && kind !== 'dir' && (!file.size || attachmentKindOf(fileMeta.mime) !== kind)) throw new Error(`Expected a non-empty ${kind} file.`)
  return { name: file.name, mime: fileMeta.mime, fileMeta }
}

let storeCounter = 0

export function createApiHomeStationStore(transport: Transport): HomeStationStore {
  const id = `hs-api-${++storeCounter}`
  const listeners = new Set<() => void>()
  const domainListeners = new Set<{ domains: StoreDomain[]; listener: () => void }>()
  const cards = new Map<string, CardView | null>()
  const cardGen = new Map<string, number>()
  const queued = new Map<string, { objId: ObjId; reader: ReaderIdentity }>()
  const watched = new Map<string, { objId: ObjId; reader: ReaderIdentity; count: number }>()
  const summaries = new Map<string, Lazy<ReadingSummary>>()
  const entries: Lazy<EntryDebugView[]> = { stale: true, pending: false }
  let version = 0
  let status: StoreStatus = 'loading'
  let boot: Bootstrap | null = null
  let identities = new Map<Did, IdentityView>()
  let versions: Record<string, number> | null = null
  let booting: Promise<void> | null = null
  let bootAgain = false
  let connections = 0
  let pollTimer = 0
  let polling: Promise<void> | null = null
  let flushTimer = 0

  const call = <T>(method: string, params: Record<string, unknown> = {}) => transport.call<T>(method, params)

  function notify() {
    version += 1
    for (const listener of listeners) listener()
  }

  function emit(domains: StoreDomain[]) {
    notify()
    for (const entry of domainListeners) {
      if (entry.domains.some(domain => domains.includes(domain))) entry.listener()
    }
  }

  function cardKey(objId: ObjId, reader?: ReaderIdentity) {
    return `${readerKey(reader)}|${objId}`
  }

  function putCards(list: CardView[] | undefined, reader?: ReaderIdentity) {
    if (!list?.length) return
    for (const card of list) cards.set(cardKey(card.item.objId, reader), card)
    notify()
  }

  function flushCards() {
    flushTimer = 0
    const groups = new Map<string, { reader: ReaderIdentity; items: { key: string; objId: ObjId; gen: number }[] }>()
    for (const [key, { objId, reader }] of queued) {
      const gen = (cardGen.get(key) ?? 0) + 1
      cardGen.set(key, gen)
      const group = groups.get(readerKey(reader)) ?? { reader, items: [] }
      group.items.push({ key, objId, gen })
      groups.set(readerKey(reader), group)
    }
    queued.clear()
    for (const { reader, items } of groups.values()) {
      call<CardView[]>('item.cards', { objIds: items.map(item => item.objId), reader }).then(list => {
        const found = new Map(list.map(card => [card.item.objId, card]))
        for (const item of items) {
          if (cardGen.get(item.key) === item.gen) cards.set(item.key, found.get(item.objId) ?? null)
        }
        notify()
      }, () => undefined)
    }
  }

  function requestCard(objId: ObjId, reader: ReaderIdentity = OWNER) {
    queued.set(cardKey(objId, reader), { objId, reader })
    if (!flushTimer) flushTimer = window.setTimeout(flushCards, 0)
  }

  function patchPersonal(objId: ObjId, personal: PersonalState) {
    const key = cardKey(objId)
    const card = cards.get(key)
    if (card) cards.set(key, { ...card, personal })
  }

  function loadBootstrap(): Promise<void> {
    if (booting) {
      bootAgain = true
      return booting
    }
    booting = (async () => {
      try {
        do {
          bootAgain = false
          const data = await call<Bootstrap>('ui.bootstrap')
          boot = data
          setContentHome(data.user, 'owner')
          identities = new Map(data.identities.map(identity => [identity.did ?? '', identity]))
          versions ??= data.versions
          status = 'ready'
          notify()
        } while (bootAgain)
      } catch {
        if (!boot) {
          status = 'error'
          notify()
        }
      } finally {
        booting = null
      }
    })()
    return booting
  }

  function lazy<T>(entry: Lazy<T>, load: () => Promise<T>) {
    if (!entry.stale || entry.pending) return
    entry.stale = false
    entry.pending = true
    load()
      .then(value => {
        entry.value = value
      }, () => undefined)
      .finally(() => {
        entry.pending = false
        notify()
      })
  }

  function invalidate(domains: StoreDomain[], bootstrapped = false) {
    if (!bootstrapped && domains.some(domain => BOOTSTRAP_DOMAINS.includes(domain))) void loadBootstrap()
    if (domains.includes('reading') || domains.includes('prefs')) {
      for (const summary of summaries.values()) summary.stale = true
    }
    if (domains.includes('published')) entries.stale = true
    if (domains.some(domain => CARD_DOMAINS.includes(domain))) {
      for (const { objId, reader } of watched.values()) if (reader.kind === 'owner') requestCard(objId)
    }
    emit(domains)
  }

  async function written(domains: StoreDomain[], objIds: ObjId[] = []) {
    for (const objId of objIds) requestCard(objId)
    const bootstrapped = domains.includes('prefs') || domains.includes('sources')
    if (bootstrapped) await loadBootstrap()
    invalidate(domains, bootstrapped)
  }

  /** One check at a time; a caller during a check waits for that one. */
  function poll(): Promise<void> {
    if (!versions) return Promise.resolve()
    polling ??= checkVersions().finally(() => {
      polling = null
    })
    return polling
  }

  async function checkVersions() {
    const next = await call<Record<string, number>>('ui.versions').catch(() => null)
    if (!next || !versions) return
    const previous = versions
    versions = next
    const changed = new Set<StoreDomain>()
    for (const [domain, value] of Object.entries(next)) {
      if (previous[domain] === value) continue
      if (domain === 'evaluation') changed.add('reading')
      else if ((STORE_DOMAINS as string[]).includes(domain)) changed.add(domain as StoreDomain)
    }
    if (changed.size > 0) invalidate([...changed])
  }

  async function settingsWrite(patch: (settings: Bootstrap['settings']) => Bootstrap['settings'], method: string, params: Record<string, unknown>, domains: StoreDomain[]) {
    if (boot) {
      boot = { ...boot, settings: patch(boot.settings) }
      notify()
    }
    try {
      await call(method, params)
    } finally {
      await written(domains)
    }
  }

  function startPolling() {
    if (pollTimer || document.hidden) return
    pollTimer = window.setInterval(() => void poll(), POLL_MS)
  }

  function stopPolling() {
    window.clearInterval(pollTimer)
    pollTimer = 0
  }

  function onVisibility() {
    if (document.hidden) {
      stopPolling()
      return
    }
    void poll()
    startPolling()
  }

  async function personalWrite(method: string, objId: ObjId, params: Record<string, unknown>, domains: StoreDomain[]) {
    const personal = await call<PersonalState>(method, { objId, ...params })
    patchPersonal(objId, personal)
    await written(domains, [objId])
    return personal
  }

  const store: HomeStationStore = {
    id,
    get owner() {
      return boot?.owner ?? ''
    },
    subscribe(listener) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    getVersion: () => version,
    onDomains(domains, listener) {
      const entry = { domains, listener }
      domainListeners.add(entry)
      return () => {
        domainListeners.delete(entry)
      }
    },
    async refresh() {
      if (status === 'error' || !versions) {
        await loadBootstrap()
        return
      }
      // The next automatic check is a whole interval after this one.
      const running = pollTimer !== 0
      stopPolling()
      try {
        await poll()
      } finally {
        if (running && connections > 0) startPolling()
      }
    },
    connect() {
      connections += 1
      if (connections === 1) {
        if (status === 'error') {
          status = 'loading'
          notify()
        }
        if (status !== 'ready' && !booting) void loadBootstrap()
        startPolling()
        document.addEventListener('visibilitychange', onVisibility)
      }
      let open = true
      return () => {
        if (!open) return
        open = false
        connections -= 1
        if (connections === 0) {
          stopPolling()
          document.removeEventListener('visibilitychange', onVisibility)
        }
      }
    },
    watchCard(objId, reader) {
      const key = cardKey(objId, reader)
      const entry = watched.get(key)
      if (entry) entry.count += 1
      else watched.set(key, { objId, reader, count: 1 })
      if (!cards.has(key)) requestCard(objId, reader)
      return () => {
        const current = watched.get(key)
        if (!current) return
        current.count -= 1
        if (current.count <= 0) watched.delete(key)
      }
    },

    peekStatus: () => status,
    peekCard: (objId, reader) => cards.get(cardKey(objId, reader)) ?? null,
    peekIdentity: did => identities.get(did) ?? { did, name: didDisplayName(did), kind: 'person', hue: hueOf(did) },
    peekSettings: () => ({ defaultAudience: boot?.settings.defaultAudience ?? { kind: 'public' }, likeNoticeShown: boot?.settings.likeNoticeShown ?? false }),
    peekGroups: () => boot?.groups ?? [],
    peekMuteRules: () => boot?.settings.muteRules ?? [],
    peekFilterRules: () => boot?.settings.filterRules ?? [],
    peekTopics: () => boot?.topics ?? [],
    peekSyncStatus: () => boot?.syncStatus ?? EMPTY_SYNC,
    peekHiddenSummary: () => boot?.hiddenSummary ?? { hiddenByRules: 0, hiddenByMute: 0 },
    peekReadingSummary(query) {
      const key = JSON.stringify([query.filter, query.topicId, query.search.trim().toLowerCase()])
      let entry = summaries.get(key)
      if (!entry) {
        entry = { stale: true, pending: false }
        summaries.set(key, entry)
        if (summaries.size > 20) summaries.delete(summaries.keys().next().value!)
      }
      const target = entry
      lazy(target, () => call<ReadingSummary>('reading.summary', { query: { ...query, showFiltered: false } }))
      return target.value ?? EMPTY_SUMMARY
    },
    peekEntries() {
      lazy(entries, () => call<EntryDebugView[]>('published.entries'))
      return entries.value ?? []
    },
    peekCollector() {
      const collector = boot?.settings.collectors[0]
      return collector ? { id: collector.did, name: collector.name } : null
    },
    peekPreviewReaders() {
      const friends = boot?.friends ?? []
      const followers = boot?.followers ?? []
      return { follower: followers.find(did => !friends.includes(did)) ?? followers[0], friend: friends[0] }
    },
    peekHome: () => boot?.home ?? null,
    peekTerms: () => boot?.settings.terms ?? null,
    peekPeople() {
      if (!boot) return []
      const order = [...(boot.recentPeople ?? []), ...boot.friends, ...boot.following.map(entry => entry.did)]
      const seen = new Set<Did>([boot.owner])
      const people: IdentityView[] = []
      for (const did of [...order, ...boot.identities.map(identity => identity.did ?? '')]) {
        if (!did || seen.has(did)) continue
        seen.add(did)
        const identity = store.peekIdentity(did)
        if (identity.kind === 'person' || identity.kind === 'agent') people.push(identity)
      }
      return people
    },

    async listReading(query, cursor) {
      const page = await call<ReadingPage & { cards: CardView[] }>('reading.list', { query, cursor: cursor ?? null, limit: READING_PAGE })
      putCards(page.cards)
      return { objIds: page.objIds, nextCursor: page.nextCursor, hiddenByRules: page.hiddenByRules, hiddenByMute: page.hiddenByMute, total: page.total }
    },
    async listFollowedCandidates(cursor, options = {}) {
      const page = await call<CandidatePage & { cards: CardView[] }>('candidates.list', { cursor: cursor ?? null, includeRead: !!options.includeRead, limit: READING_PAGE })
      putCards(page.cards)
      return { entries: page.entries, nextCursor: page.nextCursor, readCount: page.readCount, retentionDays: page.retentionDays, lastFetchAt: page.lastFetchAt }
    },
    async openCandidate(objId) {
      const result = await call<{ ok: boolean; resources: ResourceState }>('candidates.open', { objId })
      await written(['candidates'], [objId])
      return { ok: result.ok }
    },
    async listPublished(owner, { reader, kind, cursor }) {
      const page = await call<PublishedPage & { cards: CardView[] }>('published.list', { owner, reader, ...(kind ? { kind } : {}), cursor: cursor ?? null, limit: PUBLISHED_PAGE })
      putCards(page.cards, reader)
      return { entries: page.entries, nextCursor: page.nextCursor, changeCursor: page.changeCursor, readerApproximated: page.readerApproximated }
    },
    listChanges: (_owner, { reader, after }) => call<StreamChange[]>('published.changes', { reader, after }),
    async getItem(objId, reader = OWNER) {
      const card = await call<CardView | null>('item.get', { objId, reader })
      cards.set(cardKey(objId, reader), card)
      notify()
      return card
    },
    getWrappedBody: objId => call<WrappedBody>('item.wrapped_body', { objId }),
    async retryResources(objId) {
      const state = await call<ResourceState>('item.retry_resources', { objId })
      await written(['reading', 'candidates'], [objId])
      return state
    },
    listComments: (objId, { view, type }) => call<CommentList>('comments.list', { objId, view, type }),
    async listSaved(kind) {
      const rows = await call<SavedItem[]>('saved.list', { kind })
      if (rows.length > 0) putCards(await call<CardView[]>('item.cards', { objIds: rows.map(row => row.objId) }))
      return rows
    },
    listVersions: objId => call<VersionInfo[]>('item.versions', { objId }),
    async listMentions(cursor) {
      const page = await call<MentionPage & { cards: CardView[] }>('mentions.list', { cursor: cursor ?? null, limit: READING_PAGE })
      putCards(page.cards)
      return { items: page.items, nextCursor: page.nextCursor }
    },
    listDrafts: () => call<DraftView[]>('drafts.list'),
    getDraft: id => call<DraftView | null>('drafts.get', { id }),
    async getProfile(did, reader) {
      const profile = await call<ProfileView | null>('profile.get', { did, reader })
      if (profile?.featured.length) putCards(await call<CardView[]>('item.cards', { objIds: profile.featured, reader }), reader)
      return profile
    },

    async setLike(objId, on) {
      const personal = await personalWrite('interact.like', objId, { on }, ['published', 'comments'])
      if (on && boot && personal.like.visibility === 'public') boot.settings.likeNoticeShown = true
      return personal
    },
    setBookmark: (objId, options) => personalWrite('interact.bookmark', objId, { on: options.on, public: options.public }, ['saved', 'published', 'comments']),
    setReadLater: (objId, on) => personalWrite('interact.read_later', objId, { on }, ['saved']),
    setDislike: (objId, on) => personalWrite('interact.dislike', objId, { on }, ['saved']),
    repost: (objId, on) => personalWrite('interact.repost', objId, { on }, ['published', 'comments', 'profile']),
    async quote(objId, text, audience, mentions) {
      const task = await call<PublishTask>('interact.quote', { objId, text, audience, ...(mentions?.length ? { mentions } : {}) })
      await written(['published', 'comments', 'profile'], [objId])
      return task
    },
    async comment(objId, text, mentions) {
      const result = await call<{ task: PublishTask; audience: AudienceSpec }>('interact.comment', { objId, text, ...(mentions?.length ? { mentions } : {}) })
      await written(['published', 'comments', 'profile'], [objId])
      return result
    },
    async withdraw(entry) {
      await call('entry.withdraw', { entry })
      await written(['published', 'profile', 'comments', 'reading', 'saved'])
    },
    async editPost(entry, text) {
      const objId = await call<ObjId | null>('entry.edit', { entry, text })
      await written(['published', 'profile', 'comments', 'reading'])
      return objId
    },
    async editEntry(entry, input, { publicHistory }) {
      const objId = await call<ObjId | null>('entry.edit', { entry, input, history: publicHistory ? 'public' : 'private' })
      await written(['published', 'profile', 'comments', 'reading'])
      return objId
    },
    async setAudience(entry, audience) {
      await call('entry.set_audience', { entry, audience })
      await written(['published', 'profile'])
    },
    async setZoneListing(entry, listed) {
      await call('zone.set_listing', { entry, listed })
      await written(['published'])
    },
    async publish(input, key) {
      const task = await call<PublishTask>('publish.create', { key, input })
      await written(['published', 'profile', 'reading'])
      return task
    },
    async retryPublish(key) {
      const task = await call<PublishTask>('publish.retry', { key })
      await written(['published', 'profile', 'reading'])
      return task
    },
    async retryDelivery(entry) {
      await call('entry.retry_delivery', { entry })
      await written(['published'])
    },
    // Not in the K11 contract yet: without it the full-text switch stays hidden.
    shareTarget: captureId => call<ShareTarget>('publish.share_target', { capture_id: captureId }).catch((): ShareTarget => ({ full_allowed: false, full_bytes: 0 })),
    async shareCapture(captureId, { text, full, audience }) {
      const task = await call<PublishTask>('publish.share_capture', { capture_id: captureId, text, full, audience })
      await written(['published', 'profile', 'reading'], [captureId])
      return task
    },
    async uploadAttachment(file, kind, options) {
      const meta = kind === 'dir' ? { name: (file as readonly File[])[0]?.webkitRelativePath.split('/')[0] || 'folder', mime: 'application/x-directory' } : await uploadMeta(file as File, kind)
      const uploaded = await transport.upload(file, meta, options)
      return uploaded.objId
    },
    async registerObject(objId) {
      await call('object.register', { objId })
    },
    fetchLinkPreview: url => call<LinkPreviewResult>('publish.link_preview', { url }),
    async saveDraft(draft, id) {
      const view = await call<DraftView>('drafts.save', { ...(id ? { id } : {}), draft })
      await written(['drafts'])
      return view
    },
    async deleteDraft(id) {
      await call('drafts.delete', { id })
      await written(['drafts'])
    },
    async publishDraft(id) {
      const task = await call<PublishTask>('drafts.publish', { id })
      await written(['drafts', 'published', 'profile', 'reading'])
      return task
    },
    acceptTerms(version) {
      return settingsWrite(settings => ({ ...settings, terms: { version, acceptedAt: Date.now() } }), 'terms.accept', { version }, ['prefs'])
    },

    resolveSourceInput: (kind, text) => call<SourceResolution>('sources.resolve', { kind, text }),
    async follow(resolution) {
      const added = await call<SourceView[]>('sources.follow', { resolution })
      await written(['sources'])
      return added
    },
    async unfollow(sourceId) {
      const result = await call<'removed' | 'friend_basis'>('sources.unfollow', { sourceId })
      await written(['sources', 'candidates'])
      return result
    },
    async pauseSource(sourceId, paused) {
      await call('sources.pause', { sourceId, paused })
      await written(['sources'])
    },
    async listSources() {
      const { sources } = await call<{ sources: SourceView[] }>('sources.list')
      return { sources }
    },
    async listSourceItems(source, cursor) {
      const page = await call<{ source: { title: string | null }; items: { obj_id: ObjId; at: number; lists: { id: string; name?: string }[] }[]; total: number; nextCursor: string | null; cards: CardView[] }>(
        'sources.items', { source: { kind: source.kind, id: source.id }, cursor: cursor ?? null, limit: READING_PAGE })
      putCards(page.cards)
      return { title: page.source.title, total: page.total, items: page.items.map(item => ({ objId: item.obj_id, at: item.at, lists: item.lists })), nextCursor: page.nextCursor } satisfies SourceItemsPage
    },

    listThreads: () => call<{ threads: ThreadSummary[] }>('threads.list').then(result => result.threads),
    getThread: id => call<ThreadDetail | null>('threads.get', { id }),
    async listThread(id, cursor) {
      const page = await call<ThreadPage & { cards: CardView[] }>('reading.list', { list: id, query: THREAD_QUERY, cursor: cursor ?? null, limit: READING_PAGE })
      putCards(page.cards)
      return { objIds: page.objIds, nextCursor: page.nextCursor, hiddenByRules: page.hiddenByRules ?? 0, hiddenByMute: page.hiddenByMute ?? 0, total: page.total, meta: page.meta ?? {} }
    },
    recommendedTopics: () => call<{ topics: RecommendedTopic[] }>('threads.recommended').then(result => result.topics),
    draftThread: input => call<ThreadDraft>('threads.draft', input),
    testRule: rule => call<RuleTestResult>('rules.test', { rule }),
    async createThread(input) {
      const result = await call<{ thread: Thread; rule: ListRule; backfilled: number }>('threads.create', input)
      await written(['threads', 'reading'])
      return result
    },
    async updateThread(id, patch) {
      await call('threads.update', { id, ...patch })
      await written(['threads'])
    },
    async putRule(rule) {
      const result = await call<{ rule: ListRule; backfilled: number }>('rules.put', { rule })
      await written(['threads', 'reading'])
      return result
    },
    async deleteThread(id) {
      await call('threads.delete', { id })
      await written(['threads', 'reading'])
    },
    async removeThreadItem(id, objId) {
      await call('threads.remove_item', { id, obj_id: objId })
      await written(['threads', 'reading'])
    },
    async setThreadFollow(id, follow) {
      const result = await call<{ thread: Thread }>('threads.set_follow', { id, follow })
      await written(['threads'])
      return result.thread
    },
    async markOpened(objId) {
      await call('reading.opened', { obj_id: objId })
    },

    setMuteRule(rule, on) {
      const same = (candidate: MuteRule) => (candidate.kind === 'person' && rule.kind === 'person' && candidate.did === rule.did) || (candidate.kind === 'group' && rule.kind === 'group' && candidate.groupId === rule.groupId)
      return settingsWrite(settings => ({ ...settings, muteRules: [...settings.muteRules.filter(candidate => !same(candidate)), ...(on ? [rule] : [])] }), 'prefs.set_mute_rule', { rule, on }, ['prefs', 'reading', 'candidates'])
    },
    setFilterRule(rule) {
      return settingsWrite(settings => ({ ...settings, filterRules: settings.filterRules.some(candidate => candidate.id === rule.id) ? settings.filterRules.map(candidate => (candidate.id === rule.id ? rule : candidate)) : [...settings.filterRules, rule] }), 'prefs.set_filter_rule', { rule }, ['prefs', 'reading', 'candidates'])
    },
    async setTagOverride(objId, tag, override) {
      await call('prefs.set_tag_override', { objId, tag, override })
      await written(['prefs', 'reading', 'candidates'], [objId])
    },
    async markLessLike(objId) {
      await call('prefs.mark_less_like', { objId })
    },
    async setFeatured(order) {
      await call('profile.set_featured', { order })
      await written(['profile'])
    },
    setDefaultAudience(audience) {
      return settingsWrite(settings => ({ ...settings, defaultAudience: audience }), 'prefs.set_default_audience', { audience }, ['prefs'])
    },
  }
  return store
}
