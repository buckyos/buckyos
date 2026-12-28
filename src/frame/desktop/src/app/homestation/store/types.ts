import type { AttachmentInput, EditInput, PublishInput } from '../datamodel/inputs'
import type {
  AudienceSpec,
  CandidatePage,
  CardView,
  CommentView,
  ContactGroup,
  DraftInput,
  DraftView,
  FilterRule,
  HomeInfo,
  IdentityView,
  InteractionStats,
  ListRule,
  MentionPage,
  MuteRule,
  PersonalState,
  ProfileView,
  PublishedEntryView,
  PublishedKindFilter,
  PublishedPage,
  PublishTask,
  QuoteShareInput,
  ReaderIdentity,
  ReadingPage,
  ReadingQuery,
  RecommendedTopic,
  ResourceState,
  RuleDraft,
  RuleTestResult,
  SavedItem,
  SourceResolution,
  ShareTarget,
  SourceItemsPage,
  SourceView,
  StatsViewKey,
  StreamChange,
  SyncStatus,
  TermsAcceptance,
  Thread,
  ThreadDetail,
  ThreadFollow,
  ThreadDraft,
  ThreadPage,
  ThreadSummary,
  TopicView,
  VersionInfo,
  WrappedBody,
} from '../datamodel/types'
import type { Did, EntryUrl, ObjId } from '../protocol/feed'

export type StoreDomain = 'reading' | 'candidates' | 'published' | 'comments' | 'saved' | 'sources' | 'prefs' | 'profile' | 'drafts' | 'mentions' | 'threads'

export type StoreStatus = 'loading' | 'ready' | 'error'

export type CommentTypeFilter = 'text' | 'like' | 'repost' | 'quote'

export type TagOverride = 'remove' | 'confirm' | 'to_assisted'

export interface CommentList {
  comments: CommentView[]
  stats: InteractionStats
  targetVersion: number
  versionCount: number
}

export interface EntryDebugView {
  entry: EntryUrl
  kind: PublishedEntryView['kind'] | 'follow'
  audience: AudienceSpec
  heads: { seq: number; state: string; current?: ObjId; at: number }[]
}

export interface StoreSettings {
  defaultAudience: AudienceSpec
  likeNoticeShown: boolean
}

export interface CollectorView {
  id: string
  name: string
}

export interface PreviewReaders {
  follower?: Did
  friend?: Did
}

/** What `publish.link_preview` read from the page: title, summary and its preview picture as a `cyfile`. */
export interface LinkPreviewResult {
  title: string
  summary: string
  cover?: ObjId
}

export interface ReadingSummary {
  visible: number
  hiddenByRules: number
  hiddenByMute: number
}

export interface HomeStationStore {
  readonly id: string
  readonly owner: Did
  subscribe(listener: () => void): () => void
  getVersion(): number
  onDomains(domains: StoreDomain[], listener: () => void): () => void
  connect(): () => void
  /** Checks for changes now instead of at the next automatic check (once a minute while shown). */
  refresh?(): Promise<void>
  watchCard(objId: ObjId, reader: ReaderIdentity): () => void

  peekStatus(): StoreStatus
  peekCard(objId: ObjId, reader?: ReaderIdentity): CardView | null
  peekIdentity(did: Did): IdentityView
  peekSettings(): StoreSettings
  peekGroups(): ContactGroup[]
  peekMuteRules(): MuteRule[]
  peekFilterRules(): FilterRule[]
  peekTopics(): TopicView[]
  peekSyncStatus(): SyncStatus
  peekHiddenSummary(): { hiddenByRules: number; hiddenByMute: number }
  peekReadingSummary(query: ReadingQuery): ReadingSummary
  peekEntries(): EntryDebugView[]
  peekCollector(): CollectorView | null
  peekPreviewReaders(): PreviewReaders
  /** The signed-in user's home and zone-feed rights; null on portal pages and before boot. */
  peekHome(): HomeInfo | null
  /** Which version of the publishing agreement the user accepted (L3); null until they do. */
  peekTerms(): TermsAcceptance | null
  /** People to @-mention (P10): contacts, people you follow and people you interacted with recently, best first. */
  peekPeople(): IdentityView[]

  listReading(query: ReadingQuery, cursor?: string | null): Promise<ReadingPage>
  listFollowedCandidates(cursor?: string | null, options?: { includeRead?: boolean }): Promise<CandidatePage>
  openCandidate(objId: ObjId): Promise<{ ok: boolean }>
  listPublished(owner: Did, options: { reader: ReaderIdentity; kind?: PublishedKindFilter; cursor?: string | null }): Promise<PublishedPage>
  listChanges(owner: Did, options: { reader: ReaderIdentity; after: number }): Promise<StreamChange[]>
  getItem(objId: ObjId, reader?: ReaderIdentity): Promise<CardView | null>
  getWrappedBody(objId: ObjId): Promise<WrappedBody>
  retryResources(objId: ObjId): Promise<ResourceState>
  listComments(objId: ObjId, options: { view: StatsViewKey; type: CommentTypeFilter }): Promise<CommentList>
  listSaved(kind: 'bookmark' | 'read_later'): Promise<SavedItem[]>
  /** Versions of the entry `objId` belongs to, as far as this reader knows them (E4). */
  listVersions(objId: ObjId): Promise<VersionInfo[]>
  listMentions(cursor?: string | null): Promise<MentionPage>
  listDrafts(): Promise<DraftView[]>
  getDraft(id: string): Promise<DraftView | null>
  getProfile(did: Did, reader: ReaderIdentity): Promise<ProfileView | null>

  setLike(objId: ObjId, on: boolean): Promise<PersonalState>
  setBookmark(objId: ObjId, options: { on: boolean; public: boolean }): Promise<PersonalState>
  setReadLater(objId: ObjId, on: boolean): Promise<PersonalState>
  setDislike(objId: ObjId, on: boolean): Promise<PersonalState>
  repost(objId: ObjId, on: boolean): Promise<PersonalState>
  quote(objId: ObjId, text: string, audience: AudienceSpec, mentions?: Did[]): Promise<PublishTask>
  comment(objId: ObjId, text: string, mentions?: Did[]): Promise<{ task: PublishTask; audience: AudienceSpec }>
  withdraw(entry: EntryUrl): Promise<void>
  /** New text of a comment or quote. */
  editPost(entry: EntryUrl, text: string): Promise<ObjId | null>
  /** A new version of an own post with all of its content (E2); `publicHistory: false` stops providing the replaced version to others (E4). */
  editEntry(entry: EntryUrl, input: EditInput, options: { publicHistory: boolean }): Promise<ObjId | null>
  setAudience(entry: EntryUrl, audience: AudienceSpec): Promise<void>
  setZoneListing(entry: EntryUrl, listed: boolean): Promise<void>
  publish(input: PublishInput, key: string): Promise<PublishTask>
  retryPublish(key: string): Promise<PublishTask>
  retryDelivery(entry: EntryUrl): Promise<void>
  /** Whether a quote-share of the capture may carry its full text, and the space it would take (SH2). */
  shareTarget(captureId: ObjId): Promise<ShareTarget>
  /** Quote-shares a private capture: the user's words plus a card of it (K11). */
  shareCapture(captureId: ObjId, input: QuoteShareInput): Promise<PublishTask>
  uploadAttachment(file: File | readonly File[], kind: AttachmentInput['kind'], options?: import('../api/transport').UploadOptions): Promise<ObjId>
  /** Makes an object of this Zone that the user may read an attachment; posts and drafts refuse one HomeStation has not seen. */
  registerObject(objId: ObjId): Promise<void>
  fetchLinkPreview(url: string): Promise<LinkPreviewResult>
  /** Saves a draft (new when `id` is absent); attachments it references stay bound while it exists (P4). */
  saveDraft(draft: DraftInput, id?: string): Promise<DraftView>
  deleteDraft(id: string): Promise<void>
  /** Publishes a draft now with its own publish key; the draft is removed once published (P5). */
  publishDraft(id: string): Promise<PublishTask>
  acceptTerms(version: number): Promise<void>

  resolveSourceInput(kind: SourceResolution['inputKind'], text: string): Promise<SourceResolution>
  follow(resolution: SourceResolution): Promise<SourceView[]>
  unfollow(sourceId: string): Promise<'removed' | 'friend_basis'>
  pauseSource(sourceId: string, paused: boolean): Promise<void>
  listSources(): Promise<{ sources: SourceView[] }>
  /** Everything one source brought in (`sources.items`): the Inbox and every reading list, newest arrival first. */
  listSourceItems(source: { kind: 'spider' | 'homestation'; id: string }, cursor?: string | null): Promise<SourceItemsPage>

  listThreads(): Promise<ThreadSummary[]>
  getThread(id: string): Promise<ThreadDetail | null>
  /** The Thread's list, newest first, with why each item is there (K7). */
  listThread(id: string, cursor?: string | null): Promise<ThreadPage>
  recommendedTopics(): Promise<RecommendedTopic[]>
  /** `lang`: the language of the name (and of a topic's title). */
  draftThread(input: ({ query: string } | { topic: string }) & { lang?: string }): Promise<ThreadDraft>
  /** A dry run: what the rule would take in now; writes nothing. */
  testRule(rule: RuleDraft): Promise<RuleTestResult>
  createThread(input: { query: string; name?: string; rule: RuleDraft }): Promise<{ thread: Thread; rule: ListRule; backfilled: number }>
  updateThread(id: string, patch: { name?: string; query?: string }): Promise<void>
  putRule(rule: RuleDraft & { list: string }): Promise<{ rule: ListRule; backfilled: number }>
  /** Removes the Thread with its rules and list; the default feed is unchanged. */
  deleteThread(id: string): Promise<void>
  /** “Not relevant”: out of the list, and a negative example for its rules. */
  removeThreadItem(id: string, objId: ObjId): Promise<void>
  /** Hands the Thread to the Agent (`threads.set_follow`), replacing the whole setting; null stops following. */
  setThreadFollow(id: string, follow: Omit<ThreadFollow, 'since'> | null): Promise<Thread>
  /** The owner opened an item (its detail): HomeStation keeps the first time, so the Agent knows what is unread. */
  markOpened(objId: ObjId): Promise<void>

  setMuteRule(rule: MuteRule, on: boolean): Promise<void>
  setFilterRule(rule: FilterRule): Promise<void>
  setTagOverride(objId: ObjId, tag: string, override: TagOverride | null): Promise<void>
  markLessLike(objId: ObjId): Promise<void>
  setFeatured(order: ObjId[]): Promise<void>
  setDefaultAudience(audience: AudienceSpec): Promise<void>
}
