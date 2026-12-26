import type { ndn } from 'buckyos'
import type { Did, EntryUrl, ObjId } from '../protocol/feed'

export type IdentityKind = 'person' | 'site' | 'agent' | 'self'

export interface IdentityView {
  did?: Did
  name: string
  kind: IdentityKind
  hue: number
  /** The identity's own picture (from the owner's contacts); the initial on `hue` otherwise. */
  avatar?: string
}

export type Verification = 'verified' | 'unverified' | 'wrapper_only'

export type AudienceSpec =
  | { kind: 'public' }
  | { kind: 'followers' }
  | { kind: 'friends' }
  | { kind: 'group'; groupId: string }
  | { kind: 'dids'; dids: Did[] }

export interface AudienceView {
  spec: AudienceSpec
  restricted: boolean
}

export type EntryHeadState = 'active' | 'withdrawn' | 'conflict'

export interface EntryState {
  entry: EntryUrl
  seq: number
  state: EntryHeadState
  currentObjId?: ObjId
  isLatest: boolean
  version: number
  versionCount: number
}

/** `unavailable`: nobody answered or the bytes are gone, trying again may help. `denied`: its publisher does not share it with the owner. */
export type ResourceState = 'local' | 'reachable' | 'preparing' | 'unavailable' | 'denied'

export interface ResolvedMedia {
  object: ObjId
  alt?: string
  file?: ndn.FileObjectJson
}

export type InnerVisibility = 'visible' | 'not_visible' | 'withdrawn' | 'missing'

export interface EmbeddedView {
  relation: 'repost' | 'quote' | 'comment_on' | 'wraps'
  visibility: InnerVisibility
  item?: FeedItemView
}

export interface FeedItemView {
  objId: ObjId
  object: ndn.FeedObject
  contentType: ndn.FeedContentType | 'comment' | 'reaction'
  publisher: IdentityView
  originalAuthor?: string
  capturedFrom?: string
  isCapture: boolean
  isPrivateCapture: boolean
  verification: Verification
  entry?: EntryState
  audience: AudienceView
  media: ResolvedMedia[]
  cover?: ResolvedMedia
  wrappedFile?: ndn.FileObjectJson
  embedded?: EmbeddedView
  category?: ndn.FeedPublicationCategory
  createdAt: number
  isOwn: boolean
}

/** `own`: one of your own posts, reposts or quotes, merged into your reading feed (F1). */
export type ReasonCode = 'followed' | 'friend' | 'topic' | 'subscription' | 'collector' | 'rule' | 'own'

export interface ReasonRef {
  kind: 'source' | 'topic' | 'rule' | 'collector' | 'thread'
  id: string
  label: string
}

export interface ReadingReason {
  code: ReasonCode
  text: string
  refs: ReasonRef[]
}

export type TagSource = 'author' | 'model' | 'user'
export type TagStatus = 'declared' | 'inferred' | 'confirmed'
export type TagScope = 'whole_content' | 'part'
export type GenerationTag = 'ai_full' | 'ai_assisted' | 'low_quality'

export interface EffectiveTag {
  tag: string
  label: string
  source: TagSource
  status: TagStatus
  scope: TagScope
  confidence?: number
  basis?: string
  classifierRevision?: string
}

export interface ReadingEntry {
  objId: ObjId
  admittedAt: number
  reason: ReadingReason
  effectiveTags: EffectiveTag[]
  resources: ResourceState
  filteredBy: string[]
  topics: string[]
}

export type InteractionVisibility = 'public' | 'author_only' | 'private'
export type DeliveryState = 'none' | 'delivering' | 'delivered' | 'partially_failed'

export interface InteractionFlag {
  on: boolean
  visibility: InteractionVisibility
  delivery: DeliveryState
  entry?: EntryUrl
  seq?: number
}

export interface PersonalState {
  like: InteractionFlag
  bookmark: InteractionFlag
  repost: InteractionFlag
  readLater: boolean
  dislike: boolean
}

export type StatsViewKey = 'local' | 'author' | `collector:${string}`

export interface InteractionStats {
  view: StatsViewKey
  asOf: number
  sync: 'synced' | 'syncing' | 'partial'
  textComments: number
  likes: number
  reposts: number
  quotes: number
  claimed?: { likes?: number; source: string }
}

export interface CardView {
  item: FeedItemView
  reading?: ReadingEntry
  personal?: PersonalState
  stats?: InteractionStats
  resources: ResourceState
  canRepost: boolean
  repostBlockedReason?: 'restricted' | 'private_capture' | 'withdrawn' | 'not_visible' | 'reaction'
  sharedAs?: ObjId
}

export type CandidateSelection = 'unscreened' | 'not_selected' | 'preparing'

export interface SourcePath {
  transport: 'pull' | 'push'
  label: string
}

export interface CandidateEntry {
  objId: ObjId
  selection: CandidateSelection
  sourcePaths: SourcePath[]
  arrivedAt: number
  firstAdmittedAt: number | null
  openedAt: number | null
  resources: ResourceState
}

export type CommentSourceKind = 'author_list' | 'collector' | 'push' | 'participant'

export interface CommentSourcePath {
  kind: CommentSourceKind
  label: string
}

export interface CommentView {
  objId: ObjId
  item: FeedItemView
  commentType: ndn.FeedCommentType
  targetObjId: ObjId
  onOldVersion: boolean
  targetVersion: number
  sourcePaths: CommentSourcePath[]
  listedByAuthor: boolean
  listedByCollector: boolean
}

export type PublishStage = 'uploading' | 'failed' | 'published'

export interface DeliveryProgress {
  state: 'delivering' | 'delivered' | 'partially_failed'
  delivered: number
  total: number
}

export interface PublishTask {
  key: string
  stage: PublishStage
  entry?: EntryUrl
  objId?: ObjId
  delivery?: DeliveryProgress
  error?: string
  createdAt: number
  /** A scheduled draft's planned time (P5). */
  scheduledAt?: number
  /** Published noticeably later than scheduled (the HomeStation was offline at the time). */
  delayed?: boolean
}

export type FollowBasis = 'active' | 'friend'
export type NotifyState = 'acknowledged' | 'unsupported' | 'retrying' | 'pending'
export type SourceKind = 'person' | 'rss' | 'website'

export interface SourceView {
  id: string
  name: string
  kind: SourceKind
  did?: Did
  url?: string
  description?: string
  basis: FollowBasis[]
  notify: NotifyState
  lastSuccessAt?: number
  lastError?: { at: number; reason: string }
  paused: boolean
  credibility?: 'verified_did' | 'known_site' | 'unknown'
  updateMode?: string
}

export type MuteRule =
  | { kind: 'person'; did: Did; name: string }
  | { kind: 'group'; groupId: string; name: string }

export interface FilterRule {
  id: string
  enabled: boolean
  conditions: GenerationTag[]
  acceptInferred: boolean
  minConfidence: number
  unknown: 'show' | 'hide'
}

export interface ContactGroup {
  id: string
  name: string
  members: Did[]
}

export interface TopicView {
  id: string
  name: string
  tags: string[]
  subscribed: boolean
  recentCount: number
}

export type FeedFilter = 'all' | 'following' | 'images' | 'videos' | 'longform' | 'news'

export interface ReadingQuery {
  filter: FeedFilter
  topicId: string | null
  search: string
  showFiltered: boolean
}

export interface ReadingPage {
  objIds: ObjId[]
  nextCursor: string | null
  hiddenByRules: number
  hiddenByMute: number
  total: number
}

/** `reading.list` `meta[objId]` (§3.12 K7): why the item is in the list and the version it replaced. */
export interface ReadingMeta {
  why?: string
  rule?: string
  corrected_from?: ObjId
  /** The source's display name (Spider `source_title` or the HomeStation source); the card's own byline otherwise. */
  source?: string
  /** When it joined this list (ms). */
  admitted_at?: number
  /** When the owner first opened it (ms). */
  opened_at?: number
}

/** One page of a Thread's list (`reading.list {list: 'th-…'}`). */
export interface ThreadPage extends ReadingPage {
  meta: Record<ObjId, ReadingMeta>
}

/** An item of `sources.items` (BK3): when it reached HomeStation and the reading lists it is in now (none: only the Inbox). */
export interface SourceItem {
  objId: ObjId
  at: number
  lists: { id: string; name?: string }[]
}

/** One page of everything a source brought in, newest arrival first; `title` is the source's name as HomeStation knows it. */
export interface SourceItemsPage {
  title: string | null
  total: number
  items: SourceItem[]
  nextCursor: string | null
}

export interface CandidatePage {
  entries: CandidateEntry[]
  nextCursor: string | null
  readCount: number
  retentionDays: number
  lastFetchAt: number
}

export type ReaderIdentity = { kind: 'owner' } | { kind: 'anonymous' } | { kind: 'did'; did: Did }

export type PublishedKindFilter = 'all' | 'posts' | 'comments' | 'reposts' | 'reactions' | ndn.FeedPublicationCategory

export interface PublishedEntryView {
  entry: EntryUrl
  objId?: ObjId
  head: EntryState
  audience: AudienceView
  task?: PublishTask
  kind: 'post' | 'comment' | 'repost' | 'quote' | 'like' | 'dislike' | 'bookmark'
  publishedAt: number
  /** Listed in the zone feed (§4.6). */
  zoneFeed?: boolean
  /** Publisher's username, on zone-feed pages. */
  user?: string
}

export interface PublishedPage {
  entries: PublishedEntryView[]
  nextCursor: string | null
  changeCursor: number
  readerApproximated?: boolean
}

export interface StreamChange {
  cursor: number
  entry: EntryUrl
  seq: number
  state: EntryHeadState
  current?: ObjId
  kind: 'head' | 'audience'
  at: number
}

export interface ProfileView {
  did: Did
  /** Username of this home (`/homestation/<user>`); `~zone` for the zone feed. */
  user?: string
  kind?: 'user' | 'zone'
  name: string
  bio: string
  hue: number
  avatar?: string
  followers: number
  following: number
  posts: number
  featured: ObjId[]
}

/** Where the signed-in user's HomeStation lives and what the zone offers (§4.4, §4.6). */
export interface HomeInfo {
  zone: string
  user: string
  defaultFeed: string
  zoneFeed: { feed: string; name: string; writer: boolean }
}

/** `portal.home`: the zone's default feed and who is looking. */
export interface PortalHome {
  zone: string
  zoneName: string
  /** The Zone's icon from its display settings. */
  zoneIcon?: string | null
  defaultFeed: string
  zoneFeed: string
  /** `terms`: a signed-in zone user's acceptance of the publishing agreement (L2), null until they agree. */
  viewer: { did: Did; user?: string; name?: string; zoneFeedWriter?: boolean; terms?: TermsAcceptance | null } | null
}

export interface SyncStatus {
  candidates: number
  preparing: number
  lastFetchAt: number
  sources: number
  failingSources: number
  /** Spider objects in the Inbox; the first ones start the AI Thread wizard from recommended topics (SR6). */
  spider?: number
}

export interface SavedItem {
  objId: ObjId
  savedAt: number
  visibility: InteractionVisibility
  targetState: 'active' | 'withdrawn' | 'updated'
}

/** A long read's picture: a file of its `cydir`, referenced from the body as `images/<name>`. */
export interface ArticleImageRef {
  object: ObjId
  file?: ndn.FileObjectJson
}

export type WrappedBody =
  | { state: 'ready'; markdown: string; file: ndn.FileObjectJson; images?: Record<string, ArticleImageRef> }
  | { state: 'preparing' }
  | { state: 'unavailable'; reason: string }

export interface SourceResolution {
  inputKind: 'follow' | 'url'
  input: string
  candidates: SourceView[]
  notifyHint: NotifyState
}

export const EMPTY_PERSONAL: PersonalState = {
  like: { on: false, visibility: 'public', delivery: 'none' },
  bookmark: { on: false, visibility: 'private', delivery: 'none' },
  repost: { on: false, visibility: 'public', delivery: 'none' },
  readLater: false,
  dislike: false,
}

/** One version of an entry as this reader can know it (E4), oldest first. */
export interface VersionInfo {
  objId: ObjId
  /** 1-based position among the entry's known versions. */
  version: number
  /** Publication time (ms). */
  iat: number
  /** This HomeStation holds the version (readers always keep what they fetched). */
  held: boolean
  current: boolean
  /** Owner only: the author's HomeStation no longer provides it to others (an edit chose “don’t publish history”). */
  hidden?: boolean
}

/** Acceptance of the BuckyOS HomeStation publishing agreement (L3). */
export interface TermsAcceptance {
  version: number
  acceptedAt: number
}

export type DraftMode = 'post' | 'article'
export type DraftState = 'draft' | 'scheduled' | 'failed'

/** What a draft keeps: the composer's input (may be incomplete), its mode and an optional publish time. */
export interface DraftInput {
  mode: DraftMode
  input: import('./inputs').PublishInput
  scheduleAt?: number | null
}

export interface DraftView {
  id: string
  mode: DraftMode
  input: import('./inputs').PublishInput
  createdAt: number
  updatedAt: number
  scheduleAt?: number
  state: DraftState
  error?: string
  /** The intent key the draft publishes with: the same key never makes a second post (P5). */
  publishKey: string
}

/** A post that @-mentions you (P10): delivered to your HomeStation, not to your feed. */
export interface MentionItem {
  objId: ObjId
  at: number
  from: Did
}

export interface MentionPage {
  items: MentionItem[]
  nextCursor: string | null
}

/* ── Selection rules and AI Threads (spider-garden-split-todo §3.12 K6–K8, K11; wire shapes as is) ── */

export interface RuleWhen {
  sources?: string[]
  publishers?: Did[]
  tags_all?: string[]
  tags_any?: string[]
  keywords_any?: string[]
  exclude_keywords?: string[]
  within_days?: number
}

export interface RuleScan {
  criterion: string
}

/** A mechanical condition (plus an optional model check) that puts Inbox objects into a list. */
export interface ListRule {
  id: string
  /** `feed` or a Thread's id (`th-…`), which is its list. */
  list: string
  when: RuleWhen
  scan?: RuleScan | null
  by: 'wizard' | 'agent' | 'user'
  rev: number
  updated_at: number
}

/** What `rules.test` and the wizard send: a rule without the fields HomeStation assigns. */
export interface RuleDraft {
  id?: string
  list?: string
  when: RuleWhen
  scan?: RuleScan | null
}

export interface RuleHit {
  obj_id: ObjId
  title: string
  source: string
  why: string
  /** Meets `when` and waits for the Agent's scan. */
  pending?: boolean
}

export interface RuleTestResult {
  hits: RuleHit[]
  total: number
  need_scan: number
}

export interface Thread {
  id: string
  name: string
  /** The user's own sentence. */
  query: string
  created_at: number
  updated_at: number
  /** Handed to the HomeStation Goal (the Topic pictorial); null when nobody follows it up. */
  follow: ThreadFollow | null
}

/** `thread.follow` (pictorial TODO §3.2, contract C3). */
export interface ThreadFollow {
  /** `issue`: a new canvas per issue on `schedule`; `living`: one canvas updated as news comes. */
  mode: 'issue' | 'living'
  /** A pictorial template's name (`morning`, `season`); it decides `mode` and `kind`. */
  template: string
  kind: 'reading' | 'work' | 'private'
  /** Only with `issue`: five numeric cron fields and an IANA time zone. */
  schedule?: { cron: string; timezone: string }
  /** The user's extra words for the Agent, at most 500 characters. */
  prefs?: string
  /** Where the Goal keeps the pictorial; written back on its first issue. */
  paper?: { workspace_id: string; folder: string }
  /** The latest issue or update. */
  last?: { at: number; key: string; canvas_id: string; url?: string; title?: string }
  /** When following started; HomeStation sets it. */
  since: number
}

export interface ThreadCounts {
  items: number
  pending_scan: number
}

export interface ThreadSummary extends Thread {
  counts: ThreadCounts
  /** The owner has no Agent: rules only match keywords, nothing is scanned. */
  keyword_only: boolean
}

export interface ThreadDetail {
  thread: Thread
  rules: ListRule[]
  counts: ThreadCounts
  keyword_only: boolean
}

export interface ThreadDraftSource {
  id: string
  title: string
  from: 'spider' | 'homestation'
}

/** `threads.draft`: the wizard's recommendation; nothing is written. */
export interface ThreadDraft {
  name: string
  query: string
  keywords: string[]
  exclude_keywords: string[]
  sources: ThreadDraftSource[]
  /** Null without an Agent (`keyword_only`): the wizard adds no `scan`. */
  criterion: string | null
  model: boolean
  preview: RuleTestResult
}

/** `threads.recommended`: topics of the recommended list (K15); titles and keywords may come per language. */
export interface RecommendedTopic {
  id: string
  title: string | Record<string, string>
  lang: string
  keywords: string[] | Record<string, string[]>
  sources: (string | { id: string; title: string })[]
}

/** What quote-sharing a capture may carry (K11): its full text only when the storage settings allow it. */
export interface ShareTarget {
  full_allowed: boolean
  /** Bytes of published space the full text would take. */
  full_bytes: number
}

export interface QuoteShareInput {
  text: string
  full: boolean
  audience: AudienceSpec
}
