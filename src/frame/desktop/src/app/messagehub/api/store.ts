import { getAttachmentKey } from '../../../components/conversation/input/attachmentDraft'
/**
 * MessageHub data layer backed by the msg-center service. Implements
 * `MessageHubStore` on top of the real RPC surface:
 *
 * - session list / timeline projection with owner-scoped lifecycle,
 *   activity ordering and delete watermarks (server side),
 * - record-level read marking, `PostSendResult` handling, attachment
 *   upload / access, request-box admission actions,
 * - viewer → owner isolation: caches, drafts, readers and late responses are
 *   keyed by `(viewerDid, ownerDid, sessionId)`; observers never write.
 */
import { buckyos, identityKey, objectUrl, ndn, notifyCategoryFromSessionId, parseCurrentIdentity } from 'buckyos'
import type { ConversationEmbedReceipt } from 'buckyos/app-frame'
import type { AppRequest, AppSessionResult, AppSessionTarget } from '../../../components/conversation/backendTypes'
import { agentServiceClient } from '../../../components/conversation/worklog/source'
import type { z } from 'zod'
import { fetchAgentList } from '../../../api/user_mgr'
import { onZoneRecovered, subscribeZoneEvents } from '../../../api/zone_link'
import { onAgentsChanged, onOwnProfileChanged } from '../../agent-setup/events'
import type { ComposerAttachmentInput } from '../../../components/conversation/input/attachmentDraft'
import { InMemoryConversationMessageReader } from '../../../components/conversation/history/data-source'
import { registerObjectAccess, rememberLocalObject, resetObjectCaches } from '../../../components/conversation/history/objectAccess'
import type { ConversationMessageReader } from '../../../components/conversation/history/types'
import {
  ackNotify, appRequest, openAppSession, acceptGroupInvitation, acceptGroupOwnerTransfer, acceptGroupSessionInvitation, applyGroupConfig, approveGroupMember, archiveGroupSession, archiveSession, cancelGroupOwnerTransfer, checkGroupAccess, checkGroupId, clearSession, createGroup, createGroupInviteLink, createGroupSession, createSession, deleteGroup, deleteGroupSession, deleteSession, fetchAccountUsername, fetchOwnerDid, getDefaultSession, getGroupConfig, getGroupDoc, getGroupMemberState, getGroupReadMarkers, getGroupSharedState, getSessionState, groupErrorReason, inviteGroupMember, inviteGroupSessionGuest, leaveGroup, leaveGroupSession, listContacts, listConversations, listGroupMembers, listGroupMessages, listGroupsByMember, listGroupSessionMembers, listGroupSessions, listSessionMessages, listSessions, listUiSessionState, lookupContact, MessageHubApiError, moderateGroupMember, postSendMessage, rejectGroupMember, removeGroupMember, removeGroupSessionMember, requestGroupJoin, restoreSession, revokeGroupInvite, revokeGroupInviteLink, setDefaultSession, transferGroupOwner, updateGroupMemberRole, updateGroupMemberState, updateGroupReadMarker, updateGroupSession, updateGroupSharedState, updateRecordState, updateUiSessionState,
  type Contact, type DefaultSession, type GroupDoc, type GroupMemberRecord, type GroupSessionItem, type MailboxRecord, type OwnerSessionState, type PeerConversations, type SessionMessageItem, type SessionSummary, type UiSessionStateEntry,
} from '../datamodel/sessionApi'
import { createGroupSchema, DEFAULT_HISTORY_BEFORE_JOIN, groupSessionId, MAX_HISTORY_BEFORE_JOIN } from '../groupModel'
import { editsOf, effectiveContent, messageObjId, threadMessagesOf } from '../../../components/conversation/history/relations'
import { messageVoice, type MessageObject } from '../../../components/conversation/model/msgobj'
import { isActionMessage } from '../../../components/conversation/model/activity'
import { agentDidsOf } from '@buckyos/desktop-shared/controlPanel/account'
import { applySessionPref, groupName, participatedGroups } from '@buckyos/desktop-shared/messagehub/session'
import type { UnverifiedGroupMessage } from '@buckyos/desktop-shared/messagehub/wire'
import { ackNotices, collectUnreadRecords, markRecordsRead } from '@buckyos/desktop-shared/messagehub/unread'
import { createSessionSchema, creationReason, defaultPreferences, groupSharedStateSchema, memberStateSchema, NATIVE_CONNECTION_LABEL, pinnedMessageSchema, presentationSchema, selectDefaultSession, sessionKey, sessionTitle, sharedStateSchema, sortSessions, viewerSessionKey } from '../sessionModel'
import { ensureDefaultSession } from '../store/defaultSession'
import { sessionExtensions } from '../extensions/model'
import { noGroupCapabilities, type Entity, type EntityDetail, type GroupCapabilities, type GroupInfo, type GroupInvitation, type GroupInvitationView, type GroupProfileInput, type GroupSessionInfo, type GroupSessionParticipants, type MessageHubContext, type PinnedMessage, type ReadReceipt, type RuntimeState, type Session, type SessionAccess, type SessionBinding, type SessionPreferences } from '../types'
import type { ConnectionChoice, DefaultSessionOptions, ManageAction, MessageHubStore, OwnerStatus, SyncStatus } from '../store/types'
import type { OutgoingPayload, OutgoingUpload } from '../../../components/conversation/model/outgoing'
import { canStage, pendingBubble, pendingBubbleId } from '../store/outgoing'
import { LocalStateStore } from './local'
import { apiObjectAccess, setObjectViewer } from './objects'
import { channelSession, parseTunnelDid, peerDisplayName, projectOwner, shortDid, UNASSIGNED_ENTITY_ID, type ProjectedOwner, type ProjectionLabels } from './projection'
import { emptyHistory, itemToMessage, messageId as messageIdOf, newestRecord, recordMeta, removeMessage, SessionApiReader, upsertMessages, type SessionHistory } from './reader'
import { releaseAttachmentUploads, uploadAttachments } from './upload'
import { translate } from '../translate'

const SESSION_PAGE_SIZE = 50
const HISTORY_PAGE_SIZE = 64
const SUMMARY_POLL_MS = 20_000
/** Contact names and pictures (other users' profile changes) are re-read at this pace. */
const CONTACT_POLL_MS = 60_000
/** Older pages a message lookup may load before giving up. */
const LOCATE_MAX_PAGES = 50
const RUNTIME_POLL_MS = 5_000
const TAIL_PAGE_SIZE = 32
const TAIL_MAX_PAGES = 8
const DELIVERY_FOLLOW_DELAYS_MS = [300, 700, 1_500, 3_000, 5_000, 8_000]
const TYPING_TTL_MS = 30_000
const STATUS_LINE_TTL_MS = 10 * 60_000

interface GroupSummaryEntry {
  name: string
  description: string
  ownerDid: string
  /** The group Doc's `host`: the Zone whose Apps may serve its panels (D-2). */
  hostDid: string
  lifecycle: GroupInfo['lifecycle']
  /** false: joined on a remote host, which this zone only syncs. */
  hosted: boolean
  unverified?: UnverifiedGroupMessage[]
}

interface OwnerData {
  status: OwnerStatus
  summaries: SessionSummary[]
  nextCursor?: { value: number; sessionId: string }
  contacts: Contact[]
  agentDids: string[]
  /** Groups the viewer participates in (`group.list_by_member`, self only). */
  groups: Record<string, GroupSummaryEntry>
  /** DIDs opened without a conversation yet (`addPeer`). */
  peers: Map<string, { name?: string; type?: 'person' | 'agent' }>
  peerProfiles: Map<string, { name?: string; avatar?: string; checkedAt: number }>
  groupInfo: Map<string, { status: 'loading' | 'ready' | 'error'; value?: GroupInfo; loading?: Promise<void> }>
  groupSessionTitles: Record<string, string>
  /** `group.check_access(session.post)` per local group session key; a `stale` answer holds until its recheck returns. */
  postAccess: Map<string, { allowed: boolean; reason?: string; stale?: boolean }>
  /** Session keys whose `session.post` check is in flight. */
  postChecks: Set<string>
  /** Counts invalidations, so a check that an invalidation overtook is taken as stale. */
  postGeneration: number
  /** Read receipts of own group messages per local group session key. */
  receipts: Map<string, ReceiptState>
  /** `group.list_session_members` per local group session key; `value` stays undefined when the host refuses. */
  sessionMembers: Map<string, { groupDid: string; loaded: boolean; value?: GroupSessionParticipants; loading?: Promise<void> }>
  invitationNames: Map<string, string | null>
  invitationStates: Map<string, GroupInvitationView['state']>
  /** Group DIDs of local group sessions already looked up in `group.list_by_member`. */
  groupLookups: Set<string>
  prefs: Record<string, { title: string; description: string; pinned: boolean; muted: boolean; pinnedMessage?: PinnedMessage | null }>
  prefsLoaded: Set<string>
  /** Per Agent: the stored default and the conversations with it (`msg.list_conversations`); `set` counts the defaults learned otherwise. */
  agentConversations: Map<string, PeerConversations & { set: number; loading?: Promise<void> }>
  version: number
  projected?: { version: number; value: ProjectedOwner }
  /** Enriched `entities()` per `(viewerDid, mode)`, keyed on owner + local state versions. */
  entitiesCache: Map<string, { version: number; localVersion: number; value: Entity[] }>
  histories: Map<string, SessionHistory>
  historyStatus: Map<string, 'idle' | 'loading' | 'ready' | 'error'>
  runtime: Map<string, RuntimeState[]>
  epoch: number
  loading?: Promise<void>
  /** The last session list refresh failed. */
  syncFailed?: boolean
}

/** `seq` ↔ `msg_id` of a group session plus the receipt of the latest own message. */
interface ReceiptState {
  seqs: Map<string, number>
  nextAfterSeq: number
  hidden: boolean
  result?: { msgId: string } & ReadReceipt
  loading?: Promise<void>
}

const RECEIPT_PAGE = 256

/** Message-level fields an outgoing message may carry besides its content. */
type OutgoingMeta = Pick<MessageObject, 'relates_to' | 'mentions' | 'voice'>

function labels(): ProjectionLabels {
  return {
    direct: translate('messagehub.session.direct', 'Direct Message'),
    groupMain: translate('messagehub.session.groupMain', 'Group chat'),
    untitled: translate('messagehub.session.untitled', 'Untitled session'),
    unassigned: translate('messagehub.unassigned', 'Unassigned sessions'),
    unassignedDescription: translate('messagehub.unassignedDescription', ''),
    you: translate('messagehub.you', 'You'),
    previewImage: translate('messagehub.preview.image', '[Image]'),
    previewAttachment: translate('messagehub.preview.attachment', '[Attachment]'),
    previewVoice: translate('messagehub.preview.voice', '[Voice message]'),
    previewUnavailable: translate('messagehub.preview.unavailable', 'Message unavailable'),
    systemNotify: translate('messagehub.notify.entity', 'System notifications'),
    notifyCategories: { todo: translate('messagehub.notify.category.todo', 'To-do'), agent: translate('messagehub.notify.category.agent', 'Agent'), app: translate('messagehub.notify.category.app', 'App notifications') },
  }
}

function isUuid(value: string): boolean {
  return /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value)
}

function groupEntry(doc: GroupDoc, hosted: boolean): GroupSummaryEntry {
  const text = (value: unknown) => typeof value === 'string' ? value.trim() : ''
  return { name: groupName(doc), description: text(doc.profile?.description), ownerDid: doc.owner, hostDid: typeof doc.host === 'string' ? doc.host : '', lifecycle: doc.lifecycle ?? 'active', hosted }
}

function groupMemberInfo(member: GroupMemberRecord): NonNullable<GroupInfo['members']>[number] {
  return { did: member.member_did, role: member.role, state: member.state, expiresAt: member.expires_at_ms ?? undefined, invitedBy: member.invited_by ?? undefined }
}

/** A rejection the host gives for a group operation, as a reason code the UI translates. */
function groupFailure(error: unknown): Error {
  return new Error(groupErrorReason(error))
}

/** The host's post Hook refused the message or could not be reached (`run_group_hooks`). */
function isHookRejection(reason: string | undefined): reason is string {
  return reason === 'hook-denied' || reason === 'hook-unavailable'
}

function readOnlyGroupReason(reason: string | undefined): string {
  if (reason?.includes('archived')) return 'group_archived'
  if (reason?.includes('post-not-allowed') || reason?.includes('muted')) return 'group_post_denied'
  return 'group_not_member'
}

async function hashKey(input: string): Promise<string> {
  const bytes = new TextEncoder().encode(input)
  if (typeof crypto !== 'undefined' && crypto.subtle) {
    const digest = await crypto.subtle.digest('SHA-256', bytes)
    return [...new Uint8Array(digest)].map(byte => byte.toString(16).padStart(2, '0')).join('')
  }
  let hash = 0
  for (const byte of bytes) hash = (hash * 31 + byte) >>> 0
  return hash.toString(16)
}

/** The identity the SDK keeps for this browser, readable without the Zone. */
function storedIdentityKey(): string | null {
  try {
    const identity = parseCurrentIdentity(JSON.parse(window.localStorage.getItem('buckyos.identity') ?? 'null'))
    return identity && identityKey(identity)
  } catch {
    return null
  }
}

export class MessageHubApiStore implements MessageHubStore {
  readonly isMock = false
  /** `identityKey` of the subject this store was loaded for; every cache below belongs to it. */
  private identity = ''
  private selfDid = ''
  private selfUsername = ''
  private owners = new Map<string, OwnerData>()
  private listeners = new Set<() => void>()
  private timeListeners = new Set<() => void>()
  private runtimeListeners = new Set<() => void>()
  private snapshotVersion = 0
  private runtimeVersion = 0
  private clockValue = Date.now()
  private initializePromise?: Promise<void>
  private readonly local = new LocalStateStore()
  private readers = new Map<string, { revision: number; reader: ConversationMessageReader }>()
  private tailReads = new Map<string, { again: boolean; done: Promise<void> }>()
  private groupReloads = new Map<string, { again: boolean; done: Promise<void> }>()
  private pendingSendKeys = new Map<string, string>()
  private sendingLocalIds = new Set<string>()
  private deliveryFollowers = new Map<string, ReturnType<typeof setTimeout>>()
  private runtimeDenied = new Set<string>()
  private writeConfirmations = new Set<string>()

  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener) } }
  getSnapshot = () => this.snapshotVersion
  subscribeTime = (listener: () => void) => { this.timeListeners.add(listener); return () => { this.timeListeners.delete(listener) } }
  getTime = () => this.clockValue
  subscribeRuntime = (listener: () => void) => { this.runtimeListeners.add(listener); return () => { this.runtimeListeners.delete(listener) } }
  getRuntimeVersion = () => this.runtimeVersion
  now = () => Date.now()
  tick = () => {
    const now = this.now()
    if (Math.floor(now / 60_000) !== Math.floor(this.clockValue / 60_000)) { this.clockValue = now; this.timeListeners.forEach(listener => listener()) }
    let expired = false
    for (const owner of this.owners.values()) {
      for (const [key, states] of owner.runtime) {
        if (states.some(state => state.expiresAt <= now)) { owner.runtime.set(key, states.filter(state => state.expiresAt > now)); expired = true }
      }
    }
    if (expired) this.emitRuntime()
  }

  private notify() { this.snapshotVersion++; this.listeners.forEach(listener => listener()) }
  private emitRuntime() { this.runtimeVersion++; this.runtimeListeners.forEach(listener => listener()) }

  initialize = () => {
    this.initializePromise ??= this.load().catch(error => { this.initializePromise = undefined; throw error })
    return this.initializePromise
  }

  private async load() {
    await this.local.load()
    const identity = await buckyos.getCurrentIdentity()
    const selfDid = await fetchOwnerDid()
    if (!selfDid) throw new MessageHubApiError('not logged in', 'permission_denied')
    // A session the SDK has no identity for yet is not followed (nothing to compare with).
    this.identity = identity.kind === 'anonymous' ? '' : identityKey(identity)
    this.selfDid = selfDid
    this.selfUsername = await fetchAccountUsername().catch(() => '')
    setObjectViewer(this.identity || selfDid)
    registerObjectAccess(apiObjectAccess)
    await this.ensureOwner(this.defaultContext())
    this.notify()
  }

  defaultContext(): MessageHubContext {
    return { viewerDid: this.selfDid, ownerDid: this.selfDid, mode: 'self' }
  }

  /**
   * The browser session may change subject behind this page (a sign-in or
   * sign-out in another tab rewrites the shared Cookie and identity). The
   * store and every cache belong to the subject it was loaded for, so a
   * different one drops the attachments and reloads instead of showing the
   * previous subject's data. A session that cannot be read because the Zone
   * does not answer is not a sign-out: only a sign-out or a refusal clears
   * the identity the SDK keeps.
   */
  private async checkIdentity() {
    if (!this.identity) return
    const identity = await buckyos.getCurrentIdentity()
    if (!this.identity || identityKey(identity) === this.identity) return
    if (identity.kind === 'anonymous' && storedIdentityKey() === this.identity) return
    this.identity = ''
    resetObjectCaches()
    window.location.reload()
  }

  private owner(ownerDid: string): OwnerData {
    let data = this.owners.get(ownerDid)
    if (!data) {
      data = { status: { phase: 'idle' }, summaries: [], contacts: [], agentDids: [], groups: {}, peers: new Map(), peerProfiles: new Map(), groupInfo: new Map(), groupSessionTitles: {}, postAccess: new Map(), postChecks: new Set(), postGeneration: 0, receipts: new Map(), sessionMembers: new Map(), invitationNames: new Map(), invitationStates: new Map(), groupLookups: new Set(), prefs: {}, prefsLoaded: new Set(), agentConversations: new Map(), version: 0, entitiesCache: new Map(), histories: new Map(), historyStatus: new Map(), runtime: new Map(), epoch: 0 }
      this.owners.set(ownerDid, data)
    }
    return data
  }

  private bump(data: OwnerData) { data.version++; this.notify() }

  canView(context: MessageHubContext) {
    if (!this.selfDid || context.viewerDid !== this.selfDid) return false
    if (context.mode === 'self' && context.ownerDid !== this.selfDid) return false
    if (context.mode === 'observe' && context.ownerDid === this.selfDid) return false
    return this.owner(context.ownerDid).status.phase !== 'denied'
  }

  ownerStatus(context: MessageHubContext): OwnerStatus { return this.owner(context.ownerDid).status }

  syncStatus(context: MessageHubContext): SyncStatus { return this.owner(context.ownerDid).syncFailed ? 'connecting' : 'online' }

  private requireOwn(context: MessageHubContext) {
    if (!this.selfDid || context.viewerDid !== this.selfDid || context.mode !== 'self' || context.ownerDid !== this.selfDid) throw new Error('agent_observer')
  }

  ensureOwner(context: MessageHubContext, refresh = false): Promise<void> {
    const data = this.owner(context.ownerDid)
    if (data.loading) return data.loading
    if (data.status.phase === 'ready' && !refresh) return Promise.resolve()
    if (data.status.phase === 'denied' && !refresh) return Promise.resolve()
    const epoch = ++data.epoch
    // A failed timeline load is retried once the owner is refreshed (idle
    // histories are loaded again on the next read).
    for (const [sessionId, status] of data.historyStatus) if (status === 'error') data.historyStatus.set(sessionId, 'idle')
    data.status = data.status.phase === 'ready' ? { phase: 'ready', refreshing: true } : { phase: 'loading' }
    this.notify()
    data.loading = (async () => {
      try {
        const ownerDid = context.ownerDid
        const [page, people, groups] = await Promise.all([
          listSessions({ owner: ownerDid, limit: SESSION_PAGE_SIZE, with_object: true, lifecycle: 'all', order_by: 'activity' }),
          this.fetchPeople(ownerDid),
          ownerDid === this.selfDid ? this.fetchGroups().catch(() => ({})) : Promise.resolve({}),
        ])
        if (data.epoch !== epoch) return
        data.groups = groups
        data.contacts = people.contacts
        data.agentDids = people.agentDids
        const pending = new Set(data.summaries.filter(item => item.request_count > 0).map(item => item.session_id))
        data.summaries = page.items ?? []
        this.reconcileGroupInvitations(data, context.ownerDid)
        data.nextCursor = page.next_cursor_updated_at_ms !== undefined && page.next_cursor_session_id !== undefined ? { value: page.next_cursor_updated_at_ms, sessionId: page.next_cursor_session_id } : undefined
        data.status = { phase: 'ready' }
        this.bump(data)
        for (const summary of data.summaries) {
          if (summary.request_count === 0 && pending.has(summary.session_id)) void this.reconcileTail(context, summary.session_id)
        }
      } catch (error) {
        if (data.epoch !== epoch) return
        const apiError = error instanceof MessageHubApiError ? error : new MessageHubApiError(error instanceof Error ? error.message : String(error))
        data.status = apiError.kind === 'permission_denied' ? { phase: 'denied' } : { phase: 'error', message: apiError.message }
        this.bump(data)
      } finally {
        data.loading = undefined
      }
    })()
    return data.loading
  }

  /** The owner's address book (msg-center merges in the Zone's projection) and the owner's Agents. */
  private async fetchPeople(ownerDid: string) {
    const [contacts, agents] = await Promise.all([
      listContacts(ownerDid).catch(() => [] as Contact[]),
      ownerDid === this.selfDid ? fetchAgentList().then(result => result.data?.agents ?? []).catch(() => []) : Promise.resolve([]),
    ])
    return {
      contacts,
      agentDids: agentDidsOf(agents),
    }
  }

  /** Re-reads names and pictures; a profile saved elsewhere shows without reloading the page. */
  private async refreshPeople(context: MessageHubContext) {
    const data = this.owner(context.ownerDid)
    if (data.status.phase !== 'ready' || data.loading) return
    const epoch = data.epoch
    const people = await this.fetchPeople(context.ownerDid)
    if (data.epoch !== epoch) return
    if (JSON.stringify(people) === JSON.stringify({ contacts: data.contacts, agentDids: data.agentDids })) return
    data.contacts = people.contacts
    data.agentDids = people.agentDids
    this.bump(data)
  }

  hasMoreEntities(context: MessageHubContext) { return Boolean(this.owner(context.ownerDid).nextCursor) }

  async loadMoreEntities(context: MessageHubContext) {
    const data = this.owner(context.ownerDid)
    const cursor = data.nextCursor
    if (!cursor || data.status.phase !== 'ready') return
    const epoch = data.epoch
    const page = await listSessions({ owner: context.ownerDid, limit: SESSION_PAGE_SIZE, with_object: true, lifecycle: 'all', order_by: 'activity', cursor_updated_at_ms: cursor.value, cursor_session_id: cursor.sessionId })
    if (data.epoch !== epoch) return
    this.mergeSummaries(data, page.items ?? [])
    data.nextCursor = page.next_cursor_updated_at_ms !== undefined && page.next_cursor_session_id !== undefined ? { value: page.next_cursor_updated_at_ms, sessionId: page.next_cursor_session_id } : undefined
    this.bump(data)
  }

  private mergeSummaries(data: OwnerData, incoming: SessionSummary[]) {
    const byId = new Map(data.summaries.map(summary => [summary.session_id, summary]))
    for (const summary of incoming) byId.set(summary.session_id, summary)
    data.summaries = [...byId.values()]
  }

  private async refreshSummaries(context: MessageHubContext, required = false) {
    const data = this.owner(context.ownerDid)
    if (data.status.phase !== 'ready') {
      if (required) throw new Error('group-sync-pending')
      return
    }
    const epoch = data.epoch
    try {
      const page = await listSessions({ owner: context.ownerDid, limit: SESSION_PAGE_SIZE, with_object: true, lifecycle: 'all', order_by: 'activity' })
      if (data.epoch !== epoch) return
      const before = JSON.stringify(data.summaries)
      const previous = new Map(data.summaries.map(summary => [summary.session_id, summary.updated_at_ms]))
      this.mergeSummaries(data, page.items ?? [])
      // A group projection changed (`box_changed`, including the member-removed
      // event projected to the removed member): the cached post permission of
      // that group's sessions may be stale, so the next send asks the host again.
      const projected = this.projected(context)
      for (const summary of data.summaries) {
        if (previous.get(summary.session_id) === summary.updated_at_ms) continue
        const session = projected.sessions.find(item => item.id === summary.session_id)
        const groupDid = session && projected.entityById.get(session.entityId)?.type === 'group' ? session.entityId : undefined
        if (!groupDid) continue
        this.invalidatePostAccess(data, groupDid)
        if (summary.last_record?.msg && isActionMessage(summary.last_record.msg)) void this.reloadGroup(context, groupDid)
      }
      const unknownGroups = context.ownerDid === this.selfDid ? [...new Set(data.summaries.map(summary => summary.state?.origin === 'group' ? summary.state.peer_did : undefined).filter((did): did is string => Boolean(did) && !data.groups[did!] && !data.groupLookups.has(did!)))] : []
      const unknownGroup = unknownGroups.length > 0
      const pendingInvitations = context.ownerDid === this.selfDid && [...data.invitationStates.values()].some(state => state === 'syncing' || state === 'approval')
      let groupsRefreshed = false
      if (unknownGroup || pendingInvitations) {
        unknownGroups.forEach(did => data.groupLookups.add(did))
        try {
          data.groups = await this.fetchGroups()
          groupsRefreshed = true
        } catch { groupsRefreshed = false }
      }
      if (data.epoch !== epoch) return
      if (groupsRefreshed) this.reconcileGroupInvitations(data, context.ownerDid)
      const reconnected = data.syncFailed
      data.syncFailed = false
      if (reconnected || unknownGroup || pendingInvitations || JSON.stringify(data.summaries) !== before) this.bump(data)
    } catch (error) {
      console.warn('MessageHub summary refresh failed.', error)
      if (data.epoch === epoch && !data.syncFailed) {
        data.syncFailed = true
        this.bump(data)
      }
      if (required) throw error
    }
  }

  /** Reloads a group already shown after its Action Log moved (members, roles, rules); a request during a reload runs once more after it. */
  private reloadGroup(context: MessageHubContext, groupDid: string): Promise<void> {
    if (!this.owner(context.ownerDid).groupInfo.has(groupDid)) return Promise.resolve()
    const key = sessionKey(context.ownerDid, groupDid)
    const running = this.groupReloads.get(key)
    if (running) { running.again = true; return running.done }
    const entry = { again: false, done: Promise.resolve() }
    this.groupReloads.set(key, entry)
    entry.done = (async () => {
      try {
        do { entry.again = false; await this.ensureGroup(context, groupDid, true) } while (entry.again)
      } finally {
        this.groupReloads.delete(key)
      }
    })()
    return entry.done
  }

  private invalidatePostAccess(data: OwnerData, groupDid: string) {
    data.postGeneration++
    for (const [key, value] of data.postAccess) if (key === groupDid || key.startsWith(`${groupDid}/`)) data.postAccess.set(key, { ...value, stale: true })
  }

  /** Resolve only the open peer, in the address book whose conversation is being shown. */
  private async refreshPeerProfile(context: MessageHubContext, did: string) {
    const data = this.owner(context.ownerDid)
    const entity = this.findEntity(context, did)
    if (!entity || (entity.type !== 'person' && entity.type !== 'agent') || !did.startsWith('did:') || did.startsWith('did:msgtunnel:')) return
    if (data.contacts.some(contact => contact.did === did && peerDisplayName(did, contact.name))) return
    const cached = data.peerProfiles.get(did)
    const now = Date.now()
    if (cached && now - cached.checkedAt < CONTACT_POLL_MS) return
    const request = { ...cached, checkedAt: now }
    data.peerProfiles.set(did, request)
    const identity = this.identity
    const result = await lookupContact(context.ownerDid, did).catch(() => undefined)
    if (this.identity !== identity || !this.canView(context) || data.peerProfiles.get(did) !== request) return
    const peer = result?.candidates.find(item => item.did === did && (item.kind === 'user' || item.kind === 'agent'))
    const name = peerDisplayName(did, peer?.name)
    const avatar = peer?.avatar || undefined
    if (request.name === name && request.avatar === avatar) return
    data.peerProfiles.set(did, { name, avatar, checkedAt: now })
    this.bump(data)
  }

  startSync(context: MessageHubContext, activeSessionId: string | null, peerDid?: string) {
    if (!this.canView(context)) return () => {}
    let stopped = false
    const data = this.owner(context.ownerDid)
    const summaryTimer = setInterval(() => { void this.refreshSummaries(context) }, SUMMARY_POLL_MS)
    const refreshPeople = async () => {
      await this.refreshPeople(context)
      if (peerDid && !stopped) await this.refreshPeerProfile(context, peerDid)
    }
    if (peerDid) void this.refreshPeerProfile(context, peerDid)
    const peopleTimer = setInterval(() => {
      void refreshPeople()
      for (const agentDid of data.agentConversations.keys()) void this.loadConversations(context, agentDid)
    }, CONTACT_POLL_MS)
    const refresh = () => {
      if (stopped || data.epoch === -1) return
      void this.refreshSummaries(context)
      if (activeSessionId) void this.reconcileTail(context, activeSessionId)
    }
    const checkIdentity = () => { void this.checkIdentity().catch(() => undefined) }
    const identityTimer = setInterval(checkIdentity, SUMMARY_POLL_MS)
    const stopRecoveredListener = onZoneRecovered(refresh)
    window.addEventListener('storage', checkIdentity)
    const stopProfileListener = onOwnProfileChanged(refreshPeople)
    const stopAgentsListener = onAgentsChanged(refreshPeople)
    const tailTimer = activeSessionId ? setInterval(() => { void this.reconcileTail(context, activeSessionId) }, SUMMARY_POLL_MS) : null
    const runtimeTimer = activeSessionId ? setInterval(() => { void this.refreshRuntime(context, activeSessionId) }, RUNTIME_POLL_MS) : null
    if (activeSessionId) {
      // (Re)selecting a session whose timeline failed to load retries it once.
      if (data.historyStatus.get(activeSessionId) === 'error') void this.loadLatest(context, activeSessionId)
      else void this.reconcileTail(context, activeSessionId)
      void this.refreshRuntime(context, activeSessionId); void this.ensureSessionPrefs(context, activeSessionId)
    }
    const stopEvents = subscribeZoneEvents([objectUrl.objEventPattern('msg-center', ['owners', context.ownerDid, 'sessions'])], refresh)
    return () => {
      stopped = true
      stopRecoveredListener()
      window.removeEventListener('storage', checkIdentity)
      clearInterval(identityTimer)
      clearInterval(summaryTimer)
      clearInterval(peopleTimer)
      stopProfileListener()
      stopAgentsListener()
      if (tailTimer) clearInterval(tailTimer)
      if (runtimeTimer) clearInterval(runtimeTimer)
      stopEvents()
    }
  }

  private projected(context: MessageHubContext): ProjectedOwner {
    const data = this.owner(context.ownerDid)
    if (data.projected?.version === data.version) return data.projected.value
    const value = projectOwner({
      ownerDid: context.ownerDid,
      summaries: data.summaries,
      contacts: data.contacts,
      peerProfiles: data.peerProfiles,
      agentDids: data.agentDids,
      personalTitles: Object.fromEntries(Object.entries(data.prefs).map(([id, prefs]) => [id, prefs.title])),
      groups: Object.fromEntries(Object.entries(data.groups).map(([did, group]) => [did, { name: group.name }])),
      groupSessionTitles: data.groupSessionTitles,
      labels: labels(),
      hiddenAccounts: { dids: [this.selfDid], usernames: [this.selfUsername] },
      peers: [...data.peers].map(([did, info]) => ({ did, ...info })),
    })
    data.projected = { version: data.version, value }
    return value
  }

  findEntity(context: MessageHubContext, id: string) { return this.projected(context).entityById.get(id) }

  avatarOf(context: MessageHubContext, did: string) { return this.projected(context).avatars[did] }

  entities(context: MessageHubContext): Entity[] {
    if (!this.canView(context)) return []
    const data = this.owner(context.ownerDid)
    const cacheKey = `${context.viewerDid}\n${context.mode}`
    const cached = data.entitiesCache.get(cacheKey)
    if (cached && cached.version === data.version && cached.localVersion === this.local.version) return cached.value
    const { entities } = this.projected(context)
    const value = entities.map(entity => {
      const choices = this.connections(context, entity.id)
      const reason = entity.id === UNASSIGNED_ENTITY_ID ? 'binding_unknown' : choices.some(choice => !creationReason(context, entity, choice.binding)) ? undefined : creationReason(context, entity, choices[0]?.binding)
      const sessionPrefs = this.sessions(context, entity.id).map(session => this.preferences(context, session.id))
      return { ...entity, isPinned: sessionPrefs.some(prefs => prefs.pinned), isMuted: sessionPrefs.length > 0 && sessionPrefs.every(prefs => prefs.muted), sessionCreation: { canCreate: !reason, unavailableReason: reason } }
    }).sort((a, b) => Number(!!b.isPinned) - Number(!!a.isPinned) || b.lastActiveAt - a.lastActiveAt || a.name.localeCompare(b.name))
    data.entitiesCache.set(cacheKey, { version: data.version, localVersion: this.local.version, value })
    return value
  }

  entityDetail(context: MessageHubContext, id: string): EntityDetail | null {
    const entity = this.entities(context).find(item => item.id === id)
    const detail = this.projected(context).details[id]
    return entity && detail ? { ...detail, ...entity } : null
  }

  isOwnAgent(context: MessageHubContext, id: string): boolean {
    return context.mode === 'self' && context.ownerDid === context.viewerDid && context.ownerDid === this.selfDid && this.owner(context.ownerDid).agentDids.includes(id)
  }

  async contactRemoved(context: MessageHubContext, did: string, deletedSessions: boolean) {
    const data = this.owner(context.ownerDid)
    if (deletedSessions) {
      data.peers.delete(did)
      const gone = new Set(this.projected(context).sessionsByEntity.get(did)?.map(session => session.id) ?? [])
      data.summaries = data.summaries.filter(summary => !gone.has(summary.session_id))
      this.bump(data)
    }
    await this.ensureOwner(context, true)
  }

  addPeer(context: MessageHubContext, did: string, info: { name?: string; type?: 'person' | 'agent' } = {}) {
    if (!this.canView(context) || this.findEntity(context, did)) return
    const data = this.owner(context.ownerDid)
    data.peers.set(did, info)
    this.bump(data)
  }

  sessions(context: MessageHubContext, entityId?: string, lifecycle?: Session['lifecycle']): Session[] {
    if (!this.canView(context)) return []
    const projected = this.projected(context)
    const source = entityId ? projected.sessionsByEntity.get(entityId) ?? [] : projected.sessions
    const filtered = lifecycle ? source.filter(session => session.lifecycle === lifecycle) : source
    // Preferences are resolved once per session, not once per comparison.
    const prefs = new Map(filtered.map(session => [session.id, this.preferences(context, session.id)]))
    return sortSessions(filtered, id => prefs.get(id) ?? this.preferences(context, id))
  }

  /** The owner's own view of an Agent: its default can be set, and its conversations on channels are listed. */
  private isAgentOf(context: MessageHubContext, entity: Entity | undefined): boolean {
    return entity?.type === 'agent' && context.mode === 'self' && context.ownerDid === this.selfDid
  }

  /** The session behind a stored default, when it is listed here. */
  private sessionOfDefault(context: MessageHubContext, entityId: string, value: DefaultSession | undefined): Session | null {
    if (!value) return null
    if (value.platform !== 'native') return this.channelSessions(context, entityId).find(session => session.id === value.session_id) ?? channelSession(entityId, { ...value, last_active_at_ms: value.set_at_ms })
    return this.sessions(context, entityId).find(session => session.id === value.session_id) ?? null
  }

  defaultSession(context: MessageHubContext, entityId: string) {
    const entity = this.findEntity(context, entityId)
    if (!entity) return null
    if (!this.isAgentOf(context, entity)) return selectDefaultSession(entity, this.sessions(context, entityId, 'active'))
    return this.sessionOfDefault(context, entityId, this.owner(context.ownerDid).agentConversations.get(entityId)?.default)
  }

  async agentDefaultSession(context: MessageHubContext, entityId: string, options: DefaultSessionOptions = {}) {
    if (!this.isAgentOf(context, this.findEntity(context, entityId))) return null
    const data = this.owner(context.ownerDid)
    const muted = this.entities(context).find(item => item.id === entityId)?.isMuted === true
    const value = await getDefaultSession(context.ownerDid, entityId, options.writable === true)
    const listed = data.summaries.some(summary => summary.session_id === value.session_id)
    if (value.platform === 'native') await this.listSession(context, value.session_id)
    // What a writing caller gets is the default only unless that is on a channel.
    if (!options.writable) this.rememberDefault(data, entityId, value)
    this.bump(data)
    const session = this.sessionOfDefault(context, entityId, value)
    if (!session) throw new Error('session_missing')
    // Created just now (msg-center stores a new default as it creates it): it inherits the Agent's mute like any new session.
    if (muted && !listed && value.platform === 'native' && Math.abs(value.set_at_ms - session.createdAt) < 1_000) await this.updatePreferences(context, session.id, { muted: true }).catch(error => console.warn('MessageHub session mute not inherited.', error))
    return session
  }

  /** Makes sure a session of the owner is listed: one that was just created, or that is on a page not loaded yet. */
  private async listSession(context: MessageHubContext, sessionId: string) {
    const data = this.owner(context.ownerDid)
    const listed = () => data.summaries.some(summary => summary.session_id === sessionId)
    if (listed()) return
    const state = await getSessionState(context.ownerDid, sessionId)
    if (state?.registered && !listed()) {
      this.includeSession(data, state)
      return
    }
    // A session known only from its records has no state to list it by.
    while (!listed() && this.hasMoreEntities(context)) await this.loadMoreEntities(context)
  }

  ensureDefaultSession(context: MessageHubContext, entityId: string, options?: DefaultSessionOptions) { return ensureDefaultSession(this, context, entityId, options) }

  channelSessions(context: MessageHubContext, entityId: string): Session[] {
    if (!this.canView(context) || !this.isAgentOf(context, this.findEntity(context, entityId))) return []
    const conversations = this.owner(context.ownerDid).agentConversations.get(entityId)?.conversations ?? []
    return conversations.filter(conversation => conversation.platform !== 'native').map(conversation => channelSession(entityId, conversation))
  }

  async setDefaultSession(context: MessageHubContext, session: Session) {
    this.requireOwn(context)
    const { to, toSession } = session.ownerDid === context.ownerDid ? { to: context.ownerDid, toSession: this.sendTarget(session).toSession }
      : session.binding.kind === 'tunnel' ? { to: session.binding.endpointDid, toSession: session.binding.remoteContextId }
      : { to: '', toSession: undefined }
    if (!to) throw new Error('binding_unknown')
    const data = this.owner(context.ownerDid)
    this.rememberDefault(data, session.entityId, await setDefaultSession(context.ownerDid, session.entityId, to, toSession))
    this.bump(data)
  }

  private conversationsEntry(data: OwnerData, entityId: string) {
    let entry = data.agentConversations.get(entityId)
    if (!entry) { entry = { conversations: [], set: 0 }; data.agentConversations.set(entityId, entry) }
    return entry
  }

  /** The default as it was just set, answered or deleted: a read under way is older and leaves it. */
  private rememberDefault(data: OwnerData, entityId: string, value: DefaultSession | undefined) {
    const entry = this.conversationsEntry(data, entityId)
    entry.default = value
    entry.set++
  }

  /** A failed read leaves what was known (nothing at first) and is tried again with the next one. */
  loadConversations(context: MessageHubContext, entityId: string): Promise<void> {
    if (!this.isAgentOf(context, this.findEntity(context, entityId))) return Promise.resolve()
    const data = this.owner(context.ownerDid)
    const entry = this.conversationsEntry(data, entityId)
    entry.loading ??= (async () => {
      const { set } = entry, before = JSON.stringify([entry.conversations, entry.default])
      try {
        const value = await listConversations(context.ownerDid, entityId)
        entry.conversations = value.conversations
        if (entry.set === set) entry.default = value.default
      } catch (error) {
        console.warn('MessageHub conversations of the Agent unavailable.', error)
      }
      entry.loading = undefined
      if (JSON.stringify([entry.conversations, entry.default]) !== before) this.bump(data)
    })()
    return entry.loading
  }

  connections(context: MessageHubContext, entityId: string): ConnectionChoice[] {
    const entity = this.findEntity(context, entityId)
    const choices = new Map<string, ConnectionChoice>()
    if (!entity || entityId === UNASSIGNED_ENTITY_ID) return []
    const known = this.projected(context).sessionsByEntity.get(entityId) ?? []
    if (entity.domain !== 'external' || known.some(session => session.binding.kind === 'native')) choices.set('native', { id: 'native', binding: { kind: 'native', targetDid: entityId }, label: NATIVE_CONNECTION_LABEL })
    for (const session of known) {
      if (session.binding.kind === 'tunnel') choices.set(session.binding.tunnelInstanceId, { id: session.binding.tunnelInstanceId, binding: session.binding, label: session.binding.connectionName })
    }
    return [...choices.values()]
  }

  historyStatus(context: MessageHubContext, sessionId: string) {
    return this.owner(context.ownerDid).historyStatus.get(sessionId) ?? 'idle'
  }

  reader(context: MessageHubContext, sessionId: string): ConversationMessageReader {
    if (!this.canView(context)) return InMemoryConversationMessageReader.empty()
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const history = data.histories.get(key) ?? emptyHistory
    if (!history.loaded && (data.historyStatus.get(sessionId) ?? 'idle') === 'idle') void this.loadLatest(context, sessionId)
    const cached = this.readers.get(key)
    if (cached && cached.revision === history.revision) return cached.reader
    const reader = new SessionApiReader(`msg-center:${encodeURIComponent(context.viewerDid)}:${encodeURIComponent(context.ownerDid)}:${encodeURIComponent(sessionId)}`, history)
    this.readers.set(key, { revision: history.revision, reader })
    return reader
  }

  private senderName(context: MessageHubContext, did: string): string | undefined {
    if (did === context.ownerDid) return labels().you
    return this.projected(context).names[did]
  }

  /**
   * Timeline messages of a `msg.list_session` page. Those of a hosted group
   * session name it (`ui_group_session`), so their attachments are read with a
   * `context_path`; a group joined on a remote host keeps no local copy to
   * check one against.
   */
  private pageMessages(context: MessageHubContext, sessionId: string, items: readonly SessionMessageItem[]): MessageObject[] {
    const groupDid = this.groupOfSession(context, sessionId)
    const hosted = groupDid !== undefined && this.owner(context.ownerDid).groups[groupDid]?.hosted === true
    const unavailable = translate('messagehub.messageUnavailable', 'Message unavailable')
    // A page requested before the history was cleared may still arrive: what the watermark hides is dropped here too.
    const state = this.owner(context.ownerDid).summaries.find(summary => summary.session_id === sessionId)?.state
    const hiddenTo = state?.delete_watermark_sort_key
    const visible = hiddenTo === undefined ? items : items.filter(item => item.sort_key > hiddenTo || (item.sort_key === hiddenTo && item.record_id > (state?.delete_watermark_record_id ?? '')))
    return visible.map(item => {
      const message = itemToMessage(item, context.ownerDid, sessionId, this.senderName(context, item.from), unavailable)
      if (hosted) message.ui_group_session = sessionId
      return message
    })
  }

  private async loadLatest(context: MessageHubContext, sessionId: string) {
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const epoch = data.epoch
    data.historyStatus.set(sessionId, 'loading')
    // `reader()` kicks this off during render; listeners must not run inside
    // another component's render, so the first notification is deferred.
    queueMicrotask(() => this.notify())
    try {
      const page = await listSessionMessages({ owner: context.ownerDid, session_id: sessionId, limit: HISTORY_PAGE_SIZE, descending: true, with_object: true })
      if (data.epoch !== epoch) { data.historyStatus.set(sessionId, 'idle'); this.notify(); return }
      const messages = this.pageMessages(context, sessionId, page.items ?? [])
      const previous = data.histories.get(key) ?? emptyHistory
      const next = upsertMessages(previous, messages, { loaded: true, hasOlder: page.next_cursor_sort_key !== undefined && page.next_cursor_record_id !== undefined, oldestCursor: page.next_cursor_sort_key !== undefined && page.next_cursor_record_id !== undefined ? { sortKey: page.next_cursor_sort_key, recordId: page.next_cursor_record_id } : previous.oldestCursor, error: undefined })
      data.histories.set(key, next)
      data.historyStatus.set(sessionId, 'ready')
      void this.refreshReceipts(context, sessionId)
    } catch (error) {
      if (data.epoch !== epoch) { data.historyStatus.set(sessionId, 'idle'); this.notify(); return }
      data.historyStatus.set(sessionId, 'error')
      data.histories.set(key, { ...(data.histories.get(key) ?? emptyHistory), error: error instanceof Error ? error.message : String(error) })
    }
    this.notify()
  }

  private reconcileTail(context: MessageHubContext, sessionId: string): Promise<void> {
    const key = viewerSessionKey(context, sessionId)
    const running = this.tailReads.get(key)
    if (running) { running.again = true; return running.done }
    const entry = { again: false, done: Promise.resolve() }
    this.tailReads.set(key, entry)
    entry.done = (async () => {
      try {
        do { entry.again = false; await this.readTail(context, sessionId) } while (entry.again)
      } finally {
        this.tailReads.delete(key)
      }
    })()
    return entry.done
  }

  private async readTail(context: MessageHubContext, sessionId: string) {
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const history = data.histories.get(key)
    if (!history?.loaded) return
    const epoch = data.epoch
    const newest = newestRecord(history)
    const settled = data.summaries.find(summary => summary.session_id === sessionId)?.request_count === 0
      ? history.messages.find(message => recordMeta(message)?.boxKind === 'REQUEST_BOX')
      : undefined
    const oldestRequest = settled && recordMeta(settled)
    const reached = (item: SessionMessageItem) => newest !== undefined && (item.sort_key < newest.sortKey || (item.sort_key === newest.sortKey && item.record_id <= newest.recordId))
    const caughtUp = oldestRequest ? (item: SessionMessageItem) => item.sort_key < oldestRequest.sortKey || item.msg_id === oldestRequest.msgId : reached
    try {
      const items: SessionMessageItem[] = []
      let cursor: { sortKey: number; recordId: string } | undefined
      let joined = false
      for (let page = 0; page < TAIL_MAX_PAGES; page++) {
        const result = await listSessionMessages({ owner: context.ownerDid, session_id: sessionId, limit: TAIL_PAGE_SIZE, descending: true, with_object: true, cursor_sort_key: cursor?.sortKey, cursor_record_id: cursor?.recordId })
        if (data.epoch !== epoch) return
        const pageItems = result.items ?? []
        items.push(...pageItems)
        cursor = result.next_cursor_sort_key !== undefined && result.next_cursor_record_id !== undefined ? { sortKey: result.next_cursor_sort_key, recordId: result.next_cursor_record_id } : undefined
        if (!cursor || pageItems.some(caughtUp)) { joined = true; break }
        if (!newest) break
      }
      const messages = this.pageMessages(context, sessionId, items)
      const groupDid = this.groupOfSession(context, sessionId)
      if (groupDid && items.some(item => !reached(item) && item.msg && isActionMessage(item.msg))) void this.reloadGroup(context, groupDid)
      const current = data.histories.get(key) ?? history
      const next = joined
        ? upsertMessages(current, messages)
        : upsertMessages({ ...current, messages: current.messages.filter(message => !recordMeta(message)) }, messages, { hasOlder: true, oldestCursor: cursor })
      if (next !== current) { data.histories.set(key, next); this.notify(); void this.refreshReceipts(context, sessionId) }
    } catch (error) {
      console.warn('MessageHub timeline reconcile failed.', error)
    }
  }

  /**
   * Delivery finishes asynchronously after `post_send`. While an own message
   * of the session is still sending, its tail is re-read on a short backoff
   * so the delivered state does not wait for the next summary poll.
   */
  private followDelivery(context: MessageHubContext, sessionId: string, attempt = 0) {
    const key = viewerSessionKey(context, sessionId)
    const pending = this.deliveryFollowers.get(key)
    if (pending) clearTimeout(pending)
    this.deliveryFollowers.delete(key)
    if (attempt >= DELIVERY_FOLLOW_DELAYS_MS.length) return
    this.deliveryFollowers.set(key, setTimeout(() => {
      this.deliveryFollowers.delete(key)
      const history = this.owner(context.ownerDid).histories.get(key)
      const sending = history?.messages.some(message => message.from === context.ownerDid && message.ui_delivery_status === 'sending')
      if (!sending) return
      void this.reconcileTail(context, sessionId).finally(() => this.followDelivery(context, sessionId, attempt + 1))
    }, DELIVERY_FOLLOW_DELAYS_MS[attempt]))
  }

  hasOlder(context: MessageHubContext, sessionId: string) {
    return this.owner(context.ownerDid).histories.get(viewerSessionKey(context, sessionId))?.hasOlder ?? false
  }

  async loadOlder(context: MessageHubContext, sessionId: string) {
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const history = data.histories.get(key)
    if (!history?.hasOlder || !history.oldestCursor || data.historyStatus.get(sessionId) === 'loading') return false
    const epoch = data.epoch
    data.historyStatus.set(sessionId, 'loading')
    try {
      const page = await listSessionMessages({ owner: context.ownerDid, session_id: sessionId, limit: HISTORY_PAGE_SIZE, descending: true, with_object: true, cursor_sort_key: history.oldestCursor.sortKey, cursor_record_id: history.oldestCursor.recordId })
      if (data.epoch !== epoch) { data.historyStatus.set(sessionId, 'ready'); this.notify(); return false }
      const messages = this.pageMessages(context, sessionId, page.items ?? [])
      const current = data.histories.get(key) ?? history
      const more = page.next_cursor_sort_key !== undefined && page.next_cursor_record_id !== undefined
      data.histories.set(key, upsertMessages(current, messages, { hasOlder: more, oldestCursor: more ? { sortKey: page.next_cursor_sort_key!, recordId: page.next_cursor_record_id! } : current.oldestCursor }))
      data.historyStatus.set(sessionId, 'ready')
      this.notify()
      return messages.length > 0
    } catch (error) {
      if (data.epoch === epoch) data.historyStatus.set(sessionId, 'ready')
      console.warn('MessageHub load older failed.', error)
      return false
    }
  }

  async locateMessage(context: MessageHubContext, sessionId: string, messageId: string) {
    if (!this.canView(context)) return false
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const loaded = () => (data.histories.get(key)?.messages ?? []).some(message => messageObjId(message) === messageId)
    this.reader(context, sessionId)
    for (let wait = 0; wait < 100 && data.historyStatus.get(sessionId) === 'loading'; wait++) await new Promise(resolve => setTimeout(resolve, 100))
    for (let page = 0; page < LOCATE_MAX_PAGES && !loaded(); page++) if (!await this.loadOlder(context, sessionId)) break
    return loaded()
  }

  async markRead(context: MessageHubContext, sessionId: string, recordIds: string[], cards = false) {
    if (context.mode !== 'self' || context.ownerDid !== this.selfDid || context.viewerDid !== this.selfDid) return
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const history = data.histories.get(key)
    if (!history) return
    const wanted = new Set(recordIds)
    // An edit has no row of its own: its record is read with the bubble that
    // shows it, so a placeholder and its final edit count as one unread message.
    // The questions and answers folded under an Agent bubble are read with it too.
    const shown = history.messages.filter(message => wanted.has(recordMeta(message)?.recordId ?? ''))
    const targets = [...shown, ...editsOf(history.messages, shown), ...threadMessagesOf(history.messages, shown)].filter(message => {
      const meta = recordMeta(message)
      return (cards || message.kind !== 'notify') && meta && meta.direction === 'in' && meta.recipientState === 'UNREAD'
    })
    if (targets.length === 0) return
    // Records are marked in parallel and merged in one revision so the
    // history pane rebuilds once per batch instead of once per record.
    const results = await Promise.allSettled(targets.map(async message => {
      const meta = recordMeta(message)!
      const record = await updateRecordState(meta.recordId, 'READ')
      return { ...message, ui_record: { ...meta, recipientState: record.state } }
    }))
    const updated: MessageObject[] = []
    for (const result of results) {
      if (result.status === 'fulfilled') updated.push(result.value)
      else console.warn('MessageHub mark read failed.', result.reason)
    }
    if (updated.length === 0) return
    const current = data.histories.get(key)
    if (!current) return
    data.histories.set(key, upsertMessages(current, updated))
    const summary = data.summaries.find(item => item.session_id === sessionId)
    if (summary) summary.unread_count = Math.max(0, summary.unread_count - updated.length)
    this.bump(data)
    void this.refreshSummaries(context)
    // The host also advances the marker from the READ state; this only covers
    // messages whose sequence number is already known from a receipt lookup.
    const groupDid = this.groupOfSession(context, sessionId)
    const receipts = groupDid ? data.receipts.get(sessionId) : undefined
    if (groupDid && receipts) {
      const seq = Math.max(0, ...updated.map(message => receipts.seqs.get(recordMeta(message)?.msgId ?? '') ?? 0))
      if (seq > 0) void updateGroupReadMarker(groupDid, groupSessionId(groupDid, sessionId), seq).catch(() => undefined)
    }
  }

  async markAllRead(context: MessageHubContext): Promise<void> {
    this.requireOwn(context)
    const data = this.owner(context.ownerDid)
    const epoch = data.epoch
    const readSummaries = async () => {
      const summaries: SessionSummary[] = []
      let cursor: OwnerData['nextCursor']
      do {
        const page = await listSessions({ owner: context.ownerDid, limit: SESSION_PAGE_SIZE, with_object: true, lifecycle: 'all', order_by: 'activity', cursor_updated_at_ms: cursor?.value, cursor_session_id: cursor?.sessionId })
        if (data.epoch !== epoch) throw new Error('context_changed')
        summaries.push(...page.items ?? [])
        cursor = page.next_cursor_updated_at_ms !== undefined && page.next_cursor_session_id !== undefined ? { value: page.next_cursor_updated_at_ms, sessionId: page.next_cursor_session_id } : undefined
      } while (cursor)
      return summaries
    }
    const summaries = await readSummaries()
    const failures: unknown[] = []
    const unread = new Map<string, SessionMessageItem[]>()
    const notices = new Set<string>()
    for (const summary of summaries.filter(item => item.unread_count > 0)) {
      try {
        const targets: SessionMessageItem[] = []
        unread.set(summary.session_id, targets)
        await collectUnreadRecords(listSessionMessages, { owner: context.ownerDid, sessionId: summary.session_id, boundary: summary.last_record?.record }, targets, () => {
          if (data.epoch !== epoch) throw new Error('context_changed')
        }, notices)
      } catch (error) {
        if (data.epoch !== epoch) throw error
        failures.push(error)
      }
    }
    for (const [sessionId, targets] of unread) {
      await markRecordsRead(updateRecordState, targets, results => {
        if (data.epoch !== epoch) throw new Error('context_changed')
        const records = new Map<string, MailboxRecord>()
        for (const result of results) {
          if (result.status === 'fulfilled') records.set(result.value.record_id, result.value)
          else failures.push(result.reason)
        }
        const key = viewerSessionKey(context, sessionId)
        const history = data.histories.get(key)
        if (!history || records.size === 0) return
        const updated = history.messages.flatMap(message => {
          const meta = recordMeta(message)
          const record = meta && records.get(meta.recordId)
          return record ? [{ ...message, ui_record: { ...meta, recipientState: record.state } }] : []
        })
        data.histories.set(key, upsertMessages(history, updated))
        this.bump(data)
      })
    }
    await ackNotices(ackNotify, notices, results => {
      if (data.epoch !== epoch) throw new Error('context_changed')
      for (const result of results) if (result.status === 'rejected') failures.push(result.reason)
    })
    try {
      this.mergeSummaries(data, await readSummaries())
      data.nextCursor = undefined
      this.bump(data)
    } catch (error) {
      failures.push(error)
    }
    if (failures.length > 0) throw failures[0]
  }

  /** The group DID of a local group session, or undefined for any other session. */
  private groupOfSession(context: MessageHubContext, sessionId: string): string | undefined {
    const session = this.projected(context).sessions.find(item => item.id === sessionId)
    return session && this.findEntity(context, session.entityId)?.type === 'group' && session.binding.kind === 'native' ? session.entityId : undefined
  }

  access(context: MessageHubContext, session: Session, confirmed: boolean): SessionAccess {
    const own = context.mode === 'self' && context.ownerDid === this.selfDid && context.viewerDid === this.selfDid
    const base: SessionAccess = { mode: 'read_only', canManage: own, canEnableWrite: false, canEditPresentation: own, canEditSharedState: false, canEditOwnMemberState: false }
    if (!own) return { ...base, canManage: false, canEditPresentation: false, readOnlyReason: 'agent_observer' }
    if (notifyCategoryFromSessionId(session.id)) return { ...base, readOnlyReason: 'system_notify' }
    if (session.binding.kind === 'unknown') return { ...base, readOnlyReason: 'binding_unknown' }
    if (session.binding.kind === 'tunnel') {
      if (!session.binding.connected || !session.binding.canSend) return { ...base, readOnlyReason: 'transport_unavailable' }
      return confirmed ? { ...base, mode: 'read_write' } : { ...base, canEnableWrite: true, readOnlyReason: 'tunnel_default' }
    }
    const entity = this.findEntity(context, session.entityId)
    if (entity?.type === 'group') {
      const data = this.owner(context.ownerDid)
      const group = data.groups[entity.id]
      if (!group) return { ...base, readOnlyReason: 'group_not_member' }
      if (session.id !== entity.id && groupSessionId(entity.id, session.id) === undefined) return { ...base, readOnlyReason: 'binding_unknown' }
      if (!group.hosted) return { ...base, mode: 'read_write' }
      const info = data.groupInfo.get(entity.id)?.value
      const stateAccess = { canEditSharedState: info?.can.updateSharedState ?? false, canEditOwnMemberState: Boolean(info?.myRole) }
      const post = data.postAccess.get(session.id)
      if ((!post || post.stale) && !data.postChecks.has(session.id)) void this.loadPostAccess(context, entity.id, session.id)
      if (!post) return { ...base, ...stateAccess, readOnlyReason: 'permission_pending' }
      return post.allowed ? { ...base, ...stateAccess, mode: 'read_write' } : { ...base, ...stateAccess, readOnlyReason: readOnlyGroupReason(post.reason) }
    }
    return { ...base, mode: 'read_write' }
  }

  private async loadPostAccess(context: MessageHubContext, groupDid: string, sessionId: string) {
    const data = this.owner(context.ownerDid)
    const generation = data.postGeneration
    data.postChecks.add(sessionId)
    let value: { allowed: boolean; reason?: string }
    try {
      const result = await checkGroupAccess(groupDid, 'session.post', groupSessionId(groupDid, sessionId))
      // `hook_dependent`: the Session's post Hook decides per message, so the composer stays open.
      value = { allowed: result.allowed === true || result.allowed === 'hook_dependent', reason: result.reason ?? undefined }
    } catch (error) {
      const reason = groupErrorReason(error)
      const previous = data.postAccess.get(sessionId)
      value = previous && (reason === 'unknown' || reason === 'unavailable') ? { allowed: previous.allowed, reason: previous.reason } : { allowed: false, reason }
    } finally {
      data.postChecks.delete(sessionId)
    }
    data.postAccess.set(sessionId, data.postGeneration === generation ? value : { ...value, stale: true })
    this.bump(data)
  }

  draft(context: MessageHubContext, sessionId: string) { return context.mode === 'self' ? this.local.get().drafts[viewerSessionKey(context, sessionId)] ?? '' : '' }
  attachments(context: MessageHubContext, sessionId: string) { return context.mode === 'self' ? this.local.get().draftAttachments[viewerSessionKey(context, sessionId)] ?? [] : [] }
  saveDraft(context: MessageHubContext, sessionId: string, value: string) { this.requireOwn(context); return this.local.update(next => { next.drafts[viewerSessionKey(context, sessionId)] = value }) }
  saveAttachments(context: MessageHubContext, sessionId: string, attachments: ComposerAttachmentInput[]) { this.requireOwn(context); return this.local.update(next => { next.draftAttachments[viewerSessionKey(context, sessionId)] = attachments }) }

  private includeSession(data: OwnerData, state: OwnerSessionState) {
    const existing = data.summaries.find(summary => summary.session_id === state.session_id)
    this.mergeSummaries(data, [{ session_id: state.session_id, unread_count: 0, last_activity_ms: state.created_at_ms, request_count: 0, ...existing, updated_at_ms: state.updated_at_ms, lifecycle: state.lifecycle, state }])
  }

  async openAppSession(context: MessageHubContext, appId: string, target: AppSessionTarget): Promise<AppSessionResult> {
    this.requireOwn(context)
    const data = this.owner(context.ownerDid)
    const epoch = data.epoch
    const result = await openAppSession(context.ownerDid, appId, target)
    if ('error' in result) return result
    if (data.epoch !== epoch) return { error: 'unavailable' }
    const { session: state, created } = result
    this.includeSession(data, state)
    this.bump(data)
    return { sessionId: state.session_id, created }
  }

  async appRequest(context: MessageHubContext, request: AppRequest): Promise<ConversationEmbedReceipt> {
    this.requireOwn(context)
    const { sessionId, requestId, message } = request
    const session = this.projected(context).sessions.find(item => item.id === sessionId)
    if (!session || session.binding.kind !== 'native') return { requestId, status: 'failed', error: 'not_found', retryable: false }
    const receipt = await appRequest(context.ownerDid, request)
    if (message && receipt.messageId) {
      void this.reconcileTail(context, sessionId).then(() => this.followDelivery(context, sessionId))
      void this.refreshSummaries(context)
    }
    if (!message && receipt.status === 'accepted' && receipt.messageId && this.isOwnAgent(context, session.entityId)) {
      const check = async (): Promise<ConversationEmbedReceipt> => {
        const client = await agentServiceClient(session.entityId)
        const result = await client.call<{ status: string }, Record<string, unknown>>('ui.message_status', { peer_did: context.ownerDid, session_id: sessionId, msg_id: receipt.messageId })
        switch (result.status) {
          case 'running': case 'waiting_user': case 'completed': return { ...receipt, status: result.status }
          case 'failed': return { ...receipt, status: 'failed', error: 'execution_failed', retryable: false }
          default: return receipt
        }
      }
      let timer: ReturnType<typeof setTimeout> | undefined
      const fallback = new Promise<ConversationEmbedReceipt>(resolve => { timer = setTimeout(() => resolve(receipt), 4000) })
      return Promise.race([check().catch(() => receipt), fallback]).finally(() => clearTimeout(timer))
    }
    return receipt
  }

  async create(context: MessageHubContext, input: z.infer<typeof createSessionSchema>, sessionId?: string): Promise<Session> {
    this.requireOwn(context)
    const values = createSessionSchema.parse(input)
    const entity = this.findEntity(context, values.entityId)
    if (!entity) throw new Error('binding_unknown')
    const binding = this.connections(context, entity.id).find(choice => choice.id === values.connection)?.binding
    const reason = creationReason(context, entity, binding)
    if (reason || !binding) throw new Error(reason ?? 'binding_unknown')
    if (binding.kind !== 'native') throw new Error('platform_read_only')
    const data = this.owner(context.ownerDid)
    if (entity.type === 'group') return this.createGroupSessionFor(context, entity.id, values.title, values.description ?? '')
    const inheritMute = this.entities(context).find(item => item.id === entity.id)?.isMuted === true
    const epoch = data.epoch
    const agent = this.isAgentOf(context, entity)
    const setDefault = agent && values.setDefault === true
    const memoryMode = agent && values.memoryMode && values.memoryMode !== 'normal' ? values.memoryMode : undefined
    const state = await createSession({ owner: context.ownerDid, peer_did: entity.id, session_id: sessionId, title: values.title || undefined, binding: { kind: 'native', targetDid: binding.targetDid }, origin: 'manual', ...(setDefault ? { set_default: true } : {}), ...(memoryMode ? { memory_mode: memoryMode } : {}) })
    if (data.epoch !== epoch) throw new Error('context_changed')
    if (setDefault) this.rememberDefault(data, entity.id, { session_id: state.session_id, platform: 'native', to: context.ownerDid, to_session: state.session_id, set_at_ms: state.created_at_ms })
    this.includeSession(data, state)
    if (!sessionId) {
      data.histories.set(viewerSessionKey(context, state.session_id), { ...emptyHistory, loaded: true })
      data.historyStatus.set(state.session_id, 'ready')
    }
    this.bump(data)
    // The session exists from here on: a description that could not be saved is not a failed creation (it can be set in the session details).
    if (values.description) await this.updatePreferences(context, state.session_id, { description: values.description }).catch(error => console.warn('MessageHub session description not saved.', error))
    if (inheritMute) await this.updatePreferences(context, state.session_id, { muted: true }).catch(error => console.warn('MessageHub session mute not inherited.', error))
    const session = this.projected(context).sessions.find(item => item.id === state.session_id)
    if (!session) throw new Error('session_missing')
    return session
  }

  /** A new session of a hosted group is a named Group Session (`group.create_session`), visible to its members. */
  private async createGroupSessionFor(context: MessageHubContext, groupDid: string, title: string, description: string): Promise<Session> {
    const data = this.owner(context.ownerDid)
    if (!data.groups[groupDid]?.hosted) throw new Error('platform_read_only')
    let result
    try {
      result = await createGroupSession(groupDid, { ...(title ? { title } : {}), ...(description ? { description } : {}), idempotency_key: crypto.randomUUID() })
    } catch (error) {
      throw new Error(`rejected: ${groupErrorReason(error)}`)
    }
    if (title) data.groupSessionTitles[result.session] = title
    await this.refreshSummaries(context)
    this.bump(data)
    const session = this.projected(context).sessions.find(item => item.id === result.session)
    if (!session) throw new Error('session_missing')
    return session
  }

  async manage(context: MessageHubContext, sessionId: string, action: ManageAction) {
    this.requireOwn(context)
    const data = this.owner(context.ownerDid)
    const summary = data.summaries.find(item => item.session_id === sessionId)
    if (!summary) throw new Error('session_missing')
    const epoch = data.epoch
    const state = action === 'archive' ? await archiveSession(context.ownerDid, sessionId) : action === 'restore' ? await restoreSession(context.ownerDid, sessionId) : await deleteSession(context.ownerDid, sessionId)
    if (data.epoch !== epoch) return
    if (action === 'delete') {
      data.summaries = data.summaries.filter(item => item.session_id !== sessionId)
      data.histories.delete(viewerSessionKey(context, sessionId))
      this.readers.delete(viewerSessionKey(context, sessionId))
      data.historyStatus.delete(sessionId)
      data.runtime.delete(sessionId)
      delete data.prefs[sessionId]
      data.prefsLoaded.delete(sessionId)
      for (const [agentDid, entry] of data.agentConversations) {
        if (entry.default?.platform === 'native' && entry.default.session_id === sessionId) this.rememberDefault(data, agentDid, undefined)
      }
      await this.local.update(next => {
        const key = viewerSessionKey(context, sessionId)
        delete next.drafts[key]; delete next.draftAttachments[key]; delete next.showActions[key]
      })
    } else {
      summary.lifecycle = state.lifecycle
      summary.state = state
    }
    this.bump(data)
  }

  private async ensureSessionPrefs(context: MessageHubContext, sessionId: string) {
    const data = this.owner(context.ownerDid)
    if (data.prefsLoaded.has(sessionId) || !this.canView(context)) return
    data.prefsLoaded.add(sessionId)
    try {
      const entries = await listUiSessionState(sessionId, context.ownerDid)
      const prefs = { ...defaultPreferences }
      for (const entry of entries) this.applyPref(prefs, entry)
      data.prefs[sessionId] = { title: prefs.title, description: prefs.description, pinned: prefs.pinned, muted: prefs.muted, pinnedMessage: prefs.pinnedMessage }
      this.bump(data)
    } catch (error) {
      data.prefsLoaded.delete(sessionId)
      console.warn('MessageHub session preferences unavailable.', error)
    }
  }

  private applyPref(prefs: SessionPreferences, entry: UiSessionStateEntry) {
    applySessionPref(prefs, entry)
    if (entry.key === 'ui.pinned_message') { const pin = pinnedMessageSchema.safeParse(entry.value); prefs.pinnedMessage = pin.success ? pin.data : null }
  }

  async loadPreferences(context: MessageHubContext, sessionIds: string[]) {
    await Promise.all(sessionIds.map(sessionId => this.ensureSessionPrefs(context, sessionId)))
  }

  preferences(context: MessageHubContext, sessionId: string): SessionPreferences {
    const data = this.owner(context.ownerDid)
    const stored = data.prefs[sessionId]
    const showActions = this.local.get().showActions[viewerSessionKey(context, sessionId)]
    return { ...defaultPreferences, ...stored, showActions: showActions ?? true }
  }

  async updatePreferences(context: MessageHubContext, sessionId: string, patch: Partial<SessionPreferences>) {
    if (Object.keys(patch).some(key => !['title', 'description', 'pinned', 'muted', 'showActions', 'pinnedMessage'].includes(key))) throw new Error('permission_denied')
    const data = this.owner(context.ownerDid)
    if (patch.showActions !== undefined) {
      if (typeof patch.showActions !== 'boolean') throw new Error('invalid_input')
      await this.local.update(next => { next.showActions[viewerSessionKey(context, sessionId)] = patch.showActions as boolean })
    }
    const ownerPatch = { ...patch }
    delete ownerPatch.showActions
    if (Object.keys(ownerPatch).length > 0) {
      this.requireOwn(context)
      await this.ensureSessionPrefs(context, sessionId)
      const merged = { ...this.preferences(context, sessionId), ...ownerPatch }
      presentationSchema.parse(merged)
      if (merged.pinnedMessage) pinnedMessageSchema.parse(merged.pinnedMessage)
      for (const [key, value] of Object.entries(ownerPatch)) await updateUiSessionState(sessionId, key === 'pinnedMessage' ? 'ui.pinned_message' : `ui.${key}`, value ?? null, context.ownerDid)
      data.prefs[sessionId] = { title: merged.title, description: merged.description, pinned: merged.pinned, muted: merged.muted, pinnedMessage: merged.pinnedMessage ?? null }
      data.prefsLoaded.add(sessionId)
    }
    this.bump(data)
  }

  /**
   * Group Sessions keep their shared state and member states on the host
   * (`group.update_shared_state` / `group.update_member_state`, revisioned).
   * Other sessions have no authoritative state contract yet (`Session State
   * and Action Log.md` §6), so their editors stay disabled.
   */
  async updateState(context: MessageHubContext, sessionId: string, scope: 'shared' | 'member', input: unknown) {
    this.requireOwn(context)
    const values = scope === 'shared' ? groupSharedStateSchema.strict().parse(input) : memberStateSchema.strict().parse(input)
    const groupDid = this.groupOfSession(context, sessionId)
    if (!groupDid || !this.owner(context.ownerDid).groups[groupDid]?.hosted) {
      if (scope === 'shared') sharedStateSchema.parse(input)
      throw new Error('backend_unavailable')
    }
    const sid = groupSessionId(groupDid, sessionId)
    const set: Record<string, string> = {}, unset: string[] = []
    for (const [field, value] of Object.entries(values)) { if (typeof value !== 'string') continue; if (value.trim()) set[field] = value.trim(); else unset.push(field) }
    try {
      if (scope === 'shared') {
        const current = await getGroupSharedState(groupDid, sid)
        await updateGroupSharedState(groupDid, sid, current.revision, set, unset.filter(field => current[field as keyof typeof current] !== undefined), crypto.randomUUID())
      } else {
        const current = await getGroupMemberState(groupDid, sid)
        await updateGroupMemberState(groupDid, sid, current.revision, set, current.nickname !== undefined ? unset : [], crypto.randomUUID())
      }
    } catch (error) { throw groupFailure(error) }
    await this.ensureGroup(context, groupDid, true)
  }

  /**
   * Native named sessions are addressed by `to_session` (ndn.MsgObject v2); the
   * default session (`dm:*`, or the session named after the entity) omits it.
   * `thread.topic` is a semantic hint only and never carries the session id.
   */
  private sendTarget(session: Session): { to: string; toSession?: string; kind: ndn.MsgObject['kind'] } {
    const binding = session.binding as SessionBinding
    if (binding.kind === 'tunnel') return { to: binding.endpointDid, kind: 'chat' }
    if (binding.kind !== 'native') throw new Error('binding_unknown')
    const isGroup = this.projected({ viewerDid: this.selfDid, ownerDid: session.ownerDid, mode: 'self' }).entityById.get(session.entityId)?.type === 'group'
    if (isGroup) {
      const toSession = groupSessionId(binding.targetDid, session.id)
      if (toSession !== undefined && !ndn.isValidMsgSessionId(toSession)) throw new Error('rejected: invalid-to-session')
      return { to: binding.targetDid, kind: 'group_msg', toSession }
    }
    const isNamedSession = !session.id.startsWith('dm:') && session.id !== session.entityId
    const toSession = isNamedSession || isUuid(session.id) ? session.id : undefined
    // The backend rejects an invalid `to_session`; fail before the optimistic bubble.
    if (toSession !== undefined && !ndn.isValidMsgSessionId(toSession)) throw new Error('rejected: invalid-to-session')
    return { to: binding.targetDid, kind: isGroup ? 'group_msg' : 'chat', toSession }
  }

  private writableSession(context: MessageHubContext, sessionId: string, confirmation: string | undefined): Session {
    this.requireOwn(context)
    const session = this.projected(context).sessions.find(item => item.id === sessionId)
    if (!session) throw new Error('session_missing')
    if (this.access(context, session, confirmation === JSON.stringify(session.binding)).mode !== 'read_write') throw new Error('permission_denied')
    return session
  }

  async send(context: MessageHubContext, sessionId: string, payload: OutgoingPayload, confirmation: string | undefined) {
    const session = this.writableSession(context, sessionId, confirmation)
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const localId = canStage(payload) ? payload.localId : undefined
    const placeholder = localId && payload.attachments.length > 0 ? this.pendingBubble(context, session, { ...payload, localId }, false) : undefined
    const showUpload = (upload: OutgoingUpload) => {
      if (!placeholder) return
      data.histories.set(key, upsertMessages(data.histories.get(key) ?? { ...emptyHistory, loaded: true }, [{ ...placeholder, ui_upload: upload }]))
      this.notify()
    }
    if (localId) this.sendingLocalIds.add(localId)
    try {
      showUpload({ phase: 'preparing' })
      const text = payload.content.trim()
      const attachmentSignature = payload.attachments.map(getAttachmentKey).join('|')
      const relationSignature = JSON.stringify([payload.relatesTo ?? null, payload.mentions ?? null, payload.machine ?? null, payload.voice ?? null])
      const pendingKey = `${sessionKey(context.ownerDid, sessionId)}:${await hashKey(`${text}\n${attachmentSignature}\n${relationSignature}`)}`
      // The idempotency key is reused when the composer retries the same payload,
      // so an unknown result (timeout) can never produce a second message.
      const idempotencyKey = payload.idempotencyKey ?? this.pendingSendKeys.get(pendingKey) ?? crypto.randomUUID()
      this.pendingSendKeys.set(pendingKey, idempotencyKey)
      let uploads
      try {
        uploads = await uploadAttachments(payload.attachments, showUpload, payload.signal)
      } catch (error) {
        if (placeholder && localId) { data.histories.set(key, removeMessage(data.histories.get(key) ?? emptyHistory, pendingBubbleId(localId))); this.notify() }
        throw error
      }
      uploads.forEach(upload => { if (upload.file) rememberLocalObject(upload.objId, upload.file, upload.name) })
      payload.signal?.throwIfAborted()
      const refs: ndn.RefItem[] = uploads.map(upload => ({ role: 'input', target: { type: 'data_obj', obj_id: upload.objId, uri_hint: `cyfs://${upload.objId}` }, label: upload.name }))
      const meta: OutgoingMeta = { ...(payload.relatesTo ? { relates_to: payload.relatesTo } : {}), ...(payload.mentions && (payload.mentions.all || payload.mentions.dids?.length) ? { mentions: payload.mentions } : {}), ...(payload.voice && refs.length === 1 ? { voice: payload.voice } : {}) }
      await this.postOutgoing(context, session, { format: 'text/plain', content: text, ...(payload.machine ? { machine: payload.machine } : {}), ...(refs.length ? { refs } : {}) }, pendingKey, idempotencyKey, meta, { requireAcceptance: !!payload.idempotencyKey, createdAtMs: payload.submittedAt, replaces: localId && pendingBubbleId(localId) })
      releaseAttachmentUploads(payload.attachments)
    } finally {
      if (localId) this.sendingLocalIds.delete(localId)
    }
  }

  stageOutgoing(context: MessageHubContext, sessionId: string, queued: OutgoingPayload[]) {
    if (context.mode !== 'self' || context.ownerDid !== context.viewerDid) return
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const session = this.projected(context).sessions.find(item => item.id === sessionId)
    const stageable = queued.filter(canStage)
    const keep = new Set(stageable.map(payload => payload.localId))
    const staged = stageable.filter(payload => !this.sendingLocalIds.has(payload.localId))
    const current = data.histories.get(key) ?? { ...emptyHistory, loaded: true }
    let next = current
    for (const message of current.messages) {
      if (message.ui_staged === true && !keep.has(message.ui_local_id as string)) next = removeMessage(next, message.ui_message_id as string)
    }
    if (session) {
      const bubbles = staged.flatMap(payload => { try { return [this.pendingBubble(context, session, payload, true)] } catch { return [] } })
      next = upsertMessages(next, bubbles)
    }
    if (next === current) return
    data.histories.set(key, next)
    this.notify()
  }

  private pendingBubble(context: MessageHubContext, session: Session, payload: OutgoingPayload & { localId: string }, staged: boolean): MessageObject {
    const target = this.sendTarget(session)
    return pendingBubble(payload, { from: context.ownerDid, to: [target.to], kind: target.kind, to_session: target.toSession, sessionId: session.id, senderName: labels().you, now: this.now() }, staged ? { phase: 'queued' } : { phase: 'preparing' }, staged)
  }

  /** A failed outgoing message is posted again as a new message with the same content and attachment refs. */
  async resend(context: MessageHubContext, sessionId: string, message: MessageObject, confirmation: string | undefined) {
    const session = this.writableSession(context, sessionId, confirmation)
    const content: ndn.MsgObject['content'] = { format: message.content.format ?? 'text/plain', content: message.content.content ?? '', ...(message.content.refs?.length ? { refs: message.content.refs } : {}) }
    const pendingKey = `${sessionKey(context.ownerDid, sessionId)}:resend:${messageIdOf(message)}`
    const idempotencyKey = this.pendingSendKeys.get(pendingKey) ?? crypto.randomUUID()
    this.pendingSendKeys.set(pendingKey, idempotencyKey)
    const voice = messageVoice(message)
    await this.postOutgoing(context, session, content, pendingKey, idempotencyKey, voice ? { voice } : {})
  }

  async forward(context: MessageHubContext, sessionId: string, message: MessageObject, confirmation: string | undefined) {
    const session = this.writableSession(context, sessionId, confirmation)
    const effective = effectiveContent(message)
    const refs = (effective.refs ?? []).filter(ref => ref.target.type === 'data_obj')
    const content: ndn.MsgObject['content'] = { format: effective.format ?? 'text/plain', content: effective.content ?? '', ...(refs.length ? { refs } : {}) }
    const pendingKey = `${sessionKey(context.ownerDid, sessionId)}:forward:${messageIdOf(message)}`
    const idempotencyKey = this.pendingSendKeys.get(pendingKey) ?? crypto.randomUUID()
    this.pendingSendKeys.set(pendingKey, idempotencyKey)
    const voice = messageVoice(message)
    await this.postOutgoing(context, session, content, pendingKey, idempotencyKey, voice && refs.length === 1 ? { voice } : {})
  }

  /**
   * Deleting is local to the owner: the mailbox record becomes `DELETED`
   * (hidden from `msg.list_session`), the message object and the other
   * participants' records stay. A message that never reached the mailbox (a
   * failed send) only leaves the timeline.
   */
  async deleteMessage(context: MessageHubContext, sessionId: string, message: MessageObject) {
    this.requireOwn(context)
    const data = this.owner(context.ownerDid)
    const key = viewerSessionKey(context, sessionId)
    const meta = recordMeta(message)
    if (meta) await updateRecordState(meta.recordId, 'DELETED')
    data.histories.set(key, removeMessage(data.histories.get(key) ?? emptyHistory, messageIdOf(message)))
    if (this.preferences(context, sessionId).pinnedMessage?.id === messageObjId(message)) await this.updatePreferences(context, sessionId, { pinnedMessage: null })
    this.bump(data)
  }

  /**
   * `msg.clear_session` moves the owner's visibility watermark past the
   * records the session holds now. An empty session is listed only while it
   * is registered, so one known from its records alone is registered first,
   * with the peer and origin those records gave it.
   */
  async clearHistory(context: MessageHubContext, sessionId: string) {
    this.requireOwn(context)
    const data = this.owner(context.ownerDid)
    const summary = data.summaries.find(item => item.session_id === sessionId)
    const session = this.projected(context).sessions.find(item => item.id === sessionId)
    if (!summary || !session) throw new Error('session_missing')
    const epoch = data.epoch
    const peer = session.binding.kind === 'native' ? session.binding.targetDid : session.binding.kind === 'tunnel' ? session.binding.endpointDid : undefined
    if (!summary.state?.registered && peer) {
      const origin = this.findEntity(context, session.entityId)?.type === 'group' ? 'group' : session.origin === 'unknown' ? undefined : session.origin
      await createSession({ owner: context.ownerDid, peer_did: peer, session_id: sessionId, ...(origin ? { origin } : {}) })
    }
    const state = await clearSession(context.ownerDid, sessionId)
    if (data.epoch !== epoch) return
    const current = data.summaries.find(item => item.session_id === sessionId)
    if (current) Object.assign(current, { state, last_record: undefined, unread_count: 0, request_count: 0 })
    const key = viewerSessionKey(context, sessionId)
    data.histories.set(key, { ...emptyHistory, loaded: true, revision: (data.histories.get(key)?.revision ?? 0) + 1 })
    data.historyStatus.set(sessionId, 'ready')
    if (this.preferences(context, sessionId).pinnedMessage) await this.updatePreferences(context, sessionId, { pinnedMessage: null }).catch(error => console.warn('MessageHub pinned message not cleared.', error))
    this.bump(data)
  }

  private async postOutgoing(context: MessageHubContext, session: Session, content: ndn.MsgObject['content'], pendingKey: string, idempotencyKey: string, meta: OutgoingMeta = {}, placement: { requireAcceptance?: boolean; createdAtMs?: number; replaces?: string } = {}) {
    const data = this.owner(context.ownerDid)
    const sessionId = session.id
    const target = this.sendTarget(session)
    // A resend is a new message: fresh created_at_ms and nonce. A retry of an
    // unknown outcome reuses the idempotency key, which the backend dedupes on.
    const message: ndn.MsgObject = {
      from: context.ownerDid,
      to: [target.to],
      kind: target.kind,
      ...(target.toSession !== undefined ? { to_session: target.toSession } : {}),
      ...meta,
      created_at_ms: placement.createdAtMs ?? this.now(),
      nonce: ndn.randomMsgNonce(),
      content,
    }
    const key = viewerSessionKey(context, sessionId)
    const optimisticId = `local:${idempotencyKey}`
    const optimistic: MessageObject = { ...message, ui_message_id: optimisticId, ui_session_id: sessionId, ui_delivery_status: 'sending', ui_sender_name: labels().you }
    const withOptimistic = upsertMessages(data.histories.get(key) ?? { ...emptyHistory, loaded: true }, [optimistic])
    data.histories.set(key, placement.replaces ? removeMessage(withOptimistic, placement.replaces) : withOptimistic)
    this.notify()
    // Histories survive an owner refresh (epoch bump), so the outcome is always
    // applied: otherwise the optimistic bubble and its pending key would leak.
    let result
    try {
      result = await postSendMessage(message, idempotencyKey)
    } catch (error) {
      // Unknown outcome: keep the optimistic item marked failed; the same
      // idempotency key is reused on retry and the tail reconcile resolves it.
      data.histories.set(key, upsertMessages(data.histories.get(key) ?? emptyHistory, [{ ...optimistic, ui_delivery_status: 'failed' }]))
      this.notify()
      void this.reconcileTail(context, sessionId)
      throw new Error(`result_unknown: ${error instanceof Error ? error.message : String(error)}`)
    }
    if (!result.ok) {
      this.pendingSendKeys.delete(pendingKey)
      if (isHookRejection(result.reason)) {
        // A business Hook refused the message (EXT-06): the bubble stays, marked
        // with the refusal, instead of the text bouncing back into the composer.
        data.histories.set(key, upsertMessages(data.histories.get(key) ?? emptyHistory, [{ ...optimistic, ui_delivery_status: 'failed', ui_delivery_reason: result.reason }]))
        this.notify()
        if (placement.requireAcceptance) throw new Error('rejected: ' + result.reason)
        return
      }
      data.histories.set(key, removeMessage(data.histories.get(key) ?? emptyHistory, optimisticId))
      this.notify()
      throw new Error(`rejected: ${result.reason ?? 'unknown'}`)
    }
    this.pendingSendKeys.delete(pendingKey)
    // The composer owns the draft (it may already hold the next message), so
    // only the timeline changes here. The optimistic bubble stays until a
    // reconcile brings in the stored record with the same msg_id.
    data.histories.set(key, upsertMessages(data.histories.get(key) ?? emptyHistory, [{ ...optimistic, ui_sent_msg_id: result.msg_id }]))
    this.notify()
    await this.reconcileTail(context, sessionId)
    this.followDelivery(context, sessionId)
    const summary = data.summaries.find(item => item.session_id === sessionId)
    if (summary) { summary.last_activity_ms = Math.max(summary.last_activity_ms, message.created_at_ms); summary.lifecycle = 'active' }
    this.bump(data)
    void this.refreshSummaries(context)
  }

  /**
   * Where the runtime state (typing / processing line) of a session lives.
   * Only agents publish it, into their own owner-scoped UI state under their
   * side of the session id; human conversations have none and are not polled.
   */
  private runtimeSource(context: MessageHubContext, sessionId: string): { owner: string; sessionId: string } | null {
    if (context.mode === 'observe') return { owner: context.ownerDid, sessionId }
    const session = this.projected(context).sessions.find(item => item.id === sessionId)
    if (!session || session.binding.kind !== 'native') return null
    const entity = this.findEntity(context, session.entityId)
    const isAgent = entity?.type === 'agent' || this.owner(context.ownerDid).agentDids.includes(session.entityId)
    if (!isAgent) return null
    return { owner: session.entityId, sessionId: sessionId.startsWith('dm:') ? `dm:${context.ownerDid}` : sessionId }
  }

  private async refreshRuntime(context: MessageHubContext, sessionId: string) {
    const data = this.owner(context.ownerDid)
    if (!this.canView(context)) return
    const source = this.runtimeSource(context, sessionId)
    const blockedKey = `${context.ownerDid}\n${sessionId}`
    if (!source || this.runtimeDenied.has(blockedKey)) return
    try {
      const entries = await listUiSessionState(source.sessionId, source.owner)
      const now = this.now()
      const states: RuntimeState[] = []
      const typing = entries.find(entry => entry.key === 'typing')
      if (typing?.value === true && typing.updated_at_ms + TYPING_TTL_MS > now) states.push({ memberDid: source.owner, status: 'typing', expiresAt: typing.updated_at_ms + TYPING_TTL_MS })
      const active = entries.find(entry => entry.key === 'active')
      const statusLine = entries.find(entry => entry.key === 'status_line')
      const line = statusLine && typeof statusLine.value === 'object' && statusLine.value ? (statusLine.value as { value?: unknown }).value : statusLine?.value
      if (typeof line === 'string' && line.trim() && (statusLine!.updated_at_ms + STATUS_LINE_TTL_MS > now) && (active?.value === true || typing?.value === true)) {
        states.push({ memberDid: source.owner, status: 'processing', statusLine: line.trim(), expiresAt: statusLine!.updated_at_ms + STATUS_LINE_TTL_MS })
      }
      const previous = data.runtime.get(sessionId) ?? []
      if (JSON.stringify(previous) !== JSON.stringify(states)) { data.runtime.set(sessionId, states); this.emitRuntime() }
    } catch (error) {
      // Runtime state is best effort; a session whose state may not be read
      // is not asked again every few seconds.
      if (error instanceof MessageHubApiError && error.kind === 'permission_denied') this.runtimeDenied.add(blockedKey)
    }
  }

  runtimeFor(context: MessageHubContext, sessionId: string) {
    return (this.owner(context.ownerDid).runtime.get(sessionId) ?? []).filter(state => state.expiresAt > this.now())
  }

  /**
   * Leaving a context drops its runtime state and write confirmations. Loaded
   * data stays keyed by owner (no cross-owner reuse is possible) and in-flight
   * loads keep their epoch: React StrictMode mounts twice in development.
   */
  clearTransient(ownerDid: string) {
    const data = this.owner(ownerDid)
    data.runtime.clear()
    this.runtimeDenied.clear()
    this.writeConfirmations.clear()
    this.emitRuntime()
  }

  title(context: MessageHubContext, session: Session) { return sessionTitle(session, this.preferences(context, session.id)) }

  private async fetchGroups(): Promise<Record<string, GroupSummaryEntry>> {
    const result = await listGroupsByMember()
    const groups: Record<string, GroupSummaryEntry> = {}
    for (const { did, doc, hosted, unverified } of participatedGroups(result)) groups[did] = { ...(doc ? groupEntry(doc, hosted) : { name: '', description: '', ownerDid: '', hostDid: '', lifecycle: 'active', hosted }), unverified }
    const data = this.owner(this.selfDid)
    for (const invitation of result.invitations ?? []) {
      const groupDid = invitation.group_did ?? invitation.doc?.id
      const member = invitation.member
      if (!groupDid || !member?.invitation_id || member.state !== 'pending_admin_approval') continue
      data.invitationStates.set(JSON.stringify([groupDid, member.invitation_id, member.member_did ?? this.selfDid]), 'approval')
      if (invitation.doc) data.invitationNames.set(groupDid, groupEntry(invitation.doc, false).name)
    }
    return groups
  }

  private reconcileGroupInvitations(data: OwnerData, ownerDid: string) {
    for (const [key, state] of data.invitationStates) {
      if (state !== 'syncing' && state !== 'approval') continue
      const [groupDid, , memberDid] = JSON.parse(key) as string[]
      if (memberDid === ownerDid && data.groups[groupDid]) data.invitationStates.set(key, 'joined')
    }
  }

  private async reloadGroups(context: MessageHubContext) {
    const data = this.owner(context.ownerDid)
    data.groups = await this.fetchGroups()
    this.bump(data)
  }

  private own(context: MessageHubContext) {
    return context.mode === 'self' && context.ownerDid === this.selfDid && context.viewerDid === this.selfDid
  }

  group(context: MessageHubContext, groupDid: string): GroupInfo | null {
    if (!this.own(context)) return null
    return this.owner(context.ownerDid).groupInfo.get(groupDid)?.value ?? null
  }

  groupStatus(context: MessageHubContext, groupDid: string) {
    if (!this.own(context)) return 'error' as const
    return this.owner(context.ownerDid).groupInfo.get(groupDid)?.status ?? 'idle'
  }

  ensureGroup(context: MessageHubContext, groupDid: string, refresh = false): Promise<void> {
    if (!this.own(context)) return Promise.resolve()
    const data = this.owner(context.ownerDid)
    const current = data.groupInfo.get(groupDid)
    if (current?.loading) return refresh ? current.loading.then(() => this.ensureGroup(context, groupDid, true)) : current.loading
    if (current?.status === 'ready' && !refresh) return Promise.resolve()
    const loading = Promise.resolve().then(() => this.loadGroup(context, groupDid)).finally(() => {
      const entry = data.groupInfo.get(groupDid)
      if (entry) entry.loading = undefined
    })
    data.groupInfo.set(groupDid, { ...current, status: current?.value ? current.status : 'loading', loading })
    return loading
  }

  private async loadGroup(context: MessageHubContext, groupDid: string) {
    const data = this.owner(context.ownerDid)
    const summary = data.groups[groupDid]
    if (parseTunnelDid(groupDid)) {
      data.groupInfo.set(groupDid, { status: 'error' })
      this.bump(data)
      return
    }
    this.invalidatePostAccess(data, groupDid)
    const allowed = (action: string) => checkGroupAccess(groupDid, action).then(result => result.allowed === true, () => false)
    if (summary && !summary.hosted) {
      const [membership, invite] = await Promise.all([
        listGroupMembers(groupDid).catch(() => null),
        allowed('group.invite_member'),
      ])
      const members = membership?.items.map(groupMemberInfo) ?? null
      const myRole = members?.find(member => member.did === this.selfDid && member.state === 'active')?.role
      data.groupInfo.set(groupDid, { status: 'ready', value: { did: groupDid, name: summary.name, description: summary.description, ownerDid: summary.ownerDid, hostDid: summary.hostDid, hosted: false, lifecycle: summary.lifecycle, revision: '', myRole, members, sessions: [], can: { ...noGroupCapabilities, invite }, messageRules: {}, unverifiedMessages: summary.unverified ?? [] } })
      this.refreshLoadedSessionMembers(context, groupDid)
      this.bump(data)
      return
    }
    const capabilityActions: Array<[keyof GroupCapabilities, string]> = [['invite', 'group.invite_member'], ['remove', 'group.remove_member'], ['createSession', 'session.create'], ['approve', 'group.approve_member'], ['updateRole', 'group.update_role'], ['moderate', 'group.moderate'], ['updateConfig', 'group.update_config'], ['manageSession', 'session.manage'], ['inviteGuest', 'session.invite_guest'], ['updateSharedState', 'session.update_shared_state'], ['redactAny', 'message.redact_any'], ['mentionAll', 'session.mention_all']]
    try {
      const [envelope, config, membership, sessions, ...granted] = await Promise.all([
        getGroupDoc(groupDid),
        getGroupConfig(groupDid).catch(() => null),
        listGroupMembers(groupDid).catch(() => null),
        listGroupSessions(groupDid).catch(() => [] as GroupSessionItem[]),
        ...capabilityActions.map(([, action]) => allowed(action)),
      ])
      const entry = groupEntry(envelope.doc, true)
      const members = membership?.items ?? null
      const mine = members?.find(member => member.member_did === this.selfDid && member.state === 'active')
      const can = { ...noGroupCapabilities, transferOwner: envelope.doc.controller === this.selfDid }
      capabilityActions.forEach(([name], index) => { can[name] = granted[index] })
      const defaultRules = config?.default_session ?? undefined
      const sessionInfos: GroupSessionInfo[] = sessions.map(session => {
        const shared = session.shared_state ?? {}
        const receipts = session.rules?.receipts ?? defaultRules?.receipts
        return {
          key: session.session, sessionId: session.session_id, title: typeof shared.title === 'string' ? shared.title : '', description: typeof shared.description === 'string' ? shared.description : '', announcement: typeof shared.announcement === 'string' ? shared.announcement : '',
          sharedRevision: typeof shared.revision === 'string' ? shared.revision : '', lifecycle: session.lifecycle, revision: session.revision, hasGuests: session.has_guests === true, allowGuests: session.rules?.allow_guests === true,
          receipts: receipts === 'count' || receipts === 'readers' ? receipts : 'hidden',
          ...sessionExtensions(session),
        }
      })
      for (const session of sessionInfos) if (session.sessionId !== null && session.title) data.groupSessionTitles[session.key] = session.title
      const transfer = membership?.pendingTransfer
      const previous = data.groupInfo.get(groupDid)?.value
      data.groupInfo.set(groupDid, {
        status: 'ready',
        value: {
          did: groupDid, name: entry.name, description: entry.description, ownerDid: entry.ownerDid, hostDid: entry.hostDid, hosted: true, lifecycle: entry.lifecycle, revision: config?.revision ?? envelope.doc.revision,
          myRole: mine?.role ?? (data.groups[groupDid] && entry.ownerDid === this.selfDid ? 'owner' : undefined),
          members: members ? members.map(groupMemberInfo) : null,
          sessions: sessionInfos,
          can,
          messageRules: { editWindowMs: defaultRules?.edit?.edit_window_ms ?? undefined, recallWindowMs: defaultRules?.edit?.recall_window_ms ?? undefined },
          historyBeforeJoin: config && defaultRules?.history !== 'all' ? defaultRules?.history_before_join ?? DEFAULT_HISTORY_BEFORE_JOIN : undefined,
          pendingTransfer: transfer ? { memberDid: transfer.member_did, transferId: transfer.transfer_id, expiresAt: transfer.expires_at_ms } : previous?.pendingTransfer && previous.ownerDid === entry.ownerDid ? previous.pendingTransfer : undefined,
        },
      })
      this.refreshLoadedSessionMembers(context, groupDid)
    } catch (error) {
      const reason = groupErrorReason(error)
      const previous = data.groupInfo.get(groupDid)?.value
      data.groupInfo.set(groupDid, previous && reason === 'unknown' ? { status: 'ready', value: previous } : { status: 'error', value: previous ? { ...previous, lifecycle: 'deleted', members: null, myRole: undefined, can: noGroupCapabilities, pendingTransfer: undefined } : undefined })
    }
    this.bump(data)
  }

  /** Membership may have changed with whatever made the group reload. */
  private refreshLoadedSessionMembers(context: MessageHubContext, groupDid: string) {
    for (const [sessionId, entry] of this.owner(context.ownerDid).sessionMembers) if (entry.groupDid === groupDid && entry.loaded) void this.ensureGroupSessionMembers(context, groupDid, sessionId, true)
  }

  private groupInfoOf(context: MessageHubContext, groupDid: string): GroupInfo {
    const info = this.owner(context.ownerDid).groupInfo.get(groupDid)?.value
    if (!info) throw new Error('not-found')
    return info
  }

  /** Runs a group RPC, maps its failure to the host's reason code and reloads the group afterwards. */
  private async groupOperation(context: MessageHubContext, groupDid: string, operation: () => Promise<unknown>) {
    this.requireOwn(context)
    try { await operation() } catch (error) { throw groupFailure(error) }
    await this.ensureGroup(context, groupDid, true)
  }

  async createGroup(context: MessageHubContext, input: z.infer<typeof createGroupSchema>): Promise<string> {
    this.requireOwn(context)
    const values = createGroupSchema.parse(input)
    if (!values.name) throw new Error('invalid-group-name')
    let result
    try {
      result = await createGroup({
        idempotency_key: crypto.randomUUID(),
        ...(values.groupId ? { group_id: values.groupId } : {}),
        profile: { name: values.name },
        invitations: [...new Set(values.members)].filter(did => did !== this.selfDid).map(did => ({ member_did: did })),
        ...(values.joinPolicy === 'passphrase' ? {
          configuration: { membership: { join_policy: 'passphrase' } },
          join_passphrase: { passphrase: values.passphrase ?? '', ...(values.passphraseExpiresAt ? { expires_at_ms: values.passphraseExpiresAt } : {}) },
        } : {}),
      })
    } catch (error) {
      throw groupFailure(error)
    }
    const data = this.owner(context.ownerDid)
    data.groups[result.group_did] = { name: values.name, description: '', ownerDid: this.selfDid, hostDid: '', lifecycle: 'active', hosted: true }
    this.bump(data)
    await Promise.all([this.reloadGroups(context).catch(() => undefined), this.refreshSummaries(context)])
    return result.group_did
  }

  async checkGroupId(context: MessageHubContext, groupId: string) {
    this.requireOwn(context)
    try {
      const result = await checkGroupId(groupId)
      return { did: result.group_did, available: result.available }
    } catch (error) {
      throw groupFailure(error)
    }
  }

  async updateGroupProfile(context: MessageHubContext, groupDid: string, profile: GroupProfileInput) {
    const name = profile.name.trim(), description = profile.description.trim(), history = profile.historyBeforeJoin
    if (!name) throw new Error('invalid-group-name')
    if (history !== undefined && !(Number.isInteger(history) && history >= 0 && history <= MAX_HISTORY_BEFORE_JOIN)) throw new Error('invalid-session-rules')
    const info = this.groupInfoOf(context, groupDid)
    const patch: Record<string, unknown> = { profile: { name, description } }
    if (history !== undefined && history !== info.historyBeforeJoin) patch.default_session = { history_before_join: history }
    await this.groupOperation(context, groupDid, () => applyGroupConfig(groupDid, info.revision, patch, crypto.randomUUID()))
    const data = this.owner(context.ownerDid)
    if (data.groups[groupDid]) data.groups[groupDid] = { ...data.groups[groupDid], name, description }
    this.bump(data)
    await this.reloadGroups(context).catch(() => undefined)
  }

  async groupForInvite(context: MessageHubContext, groupDid: string) {
    this.requireOwn(context)
    await this.ensureGroup(context, groupDid)
    const data = this.owner(context.ownerDid)
    const entry = data.groupInfo.get(groupDid)
    if (!entry?.value) throw new Error('unavailable')
    if (entry.value.lifecycle === 'deleted') throw new Error('not-found')
    let result
    try { result = await checkGroupAccess(groupDid, 'group.invite_member') } catch (error) { throw groupFailure(error) }
    if (typeof result?.allowed !== 'boolean') throw new Error('unavailable')
    if (data.groupInfo.get(groupDid) === entry && entry.value.can.invite !== result.allowed) {
      entry.value = { ...entry.value, can: { ...entry.value.can, invite: result.allowed } }
      this.bump(data)
    }
    if (!result.allowed) throw groupFailure(result.reason || 'capability-denied')
    return this.groupInfoOf(context, groupDid)
  }

  async inviteGroupMembers(context: MessageHubContext, groupDid: string, memberDids: string[]) {
    this.requireOwn(context)
    const failed: Array<{ did: string; reason: string }> = []
    for (const did of [...new Set(memberDids)]) {
      try { await inviteGroupMember(groupDid, did, crypto.randomUUID()) } catch (error) { failed.push({ did, reason: groupErrorReason(error) }) }
    }
    await this.ensureGroup(context, groupDid, true)
    return failed
  }

  removeGroupMember(context: MessageHubContext, groupDid: string, memberDid: string) {
    return this.groupOperation(context, groupDid, () => removeGroupMember(groupDid, memberDid, crypto.randomUUID()))
  }

  revokeGroupInvite(context: MessageHubContext, groupDid: string, memberDid: string) {
    return this.groupOperation(context, groupDid, () => revokeGroupInvite(groupDid, memberDid, crypto.randomUUID()))
  }

  approveGroupMember(context: MessageHubContext, groupDid: string, memberDid: string) {
    return this.groupOperation(context, groupDid, () => approveGroupMember(groupDid, memberDid, crypto.randomUUID()))
  }

  rejectGroupMember(context: MessageHubContext, groupDid: string, memberDid: string) {
    return this.groupOperation(context, groupDid, () => rejectGroupMember(groupDid, memberDid, crypto.randomUUID()))
  }

  updateGroupMemberRole(context: MessageHubContext, groupDid: string, memberDid: string, role: 'admin' | 'member') {
    return this.groupOperation(context, groupDid, () => updateGroupMemberRole(groupDid, memberDid, role, crypto.randomUUID()))
  }

  moderateGroupMember(context: MessageHubContext, groupDid: string, memberDid: string, patch: { blocked?: boolean; mutedUntil?: number | null }) {
    return this.groupOperation(context, groupDid, () => moderateGroupMember(groupDid, memberDid, { ...(patch.blocked !== undefined ? { blocked: patch.blocked } : {}), ...(patch.mutedUntil !== undefined ? { muted_until_ms: patch.mutedUntil } : {}) }, crypto.randomUUID()))
  }

  async transferGroupOwner(context: MessageHubContext, groupDid: string, memberDid: string) {
    this.requireOwn(context)
    let result
    try { result = await transferGroupOwner(groupDid, memberDid, crypto.randomUUID()) } catch (error) { throw groupFailure(error) }
    const data = this.owner(context.ownerDid)
    const entry = data.groupInfo.get(groupDid)
    if (entry?.value) entry.value = { ...entry.value, pendingTransfer: { memberDid: result.member_did, transferId: result.transfer_id, expiresAt: result.expires_at_ms } }
    this.bump(data)
    await this.ensureGroup(context, groupDid, true)
  }

  async cancelGroupOwnerTransfer(context: MessageHubContext, groupDid: string) {
    this.requireOwn(context)
    try { await cancelGroupOwnerTransfer(groupDid, crypto.randomUUID()) } catch (error) { throw groupFailure(error) }
    const data = this.owner(context.ownerDid)
    const entry = data.groupInfo.get(groupDid)
    if (entry?.value) entry.value = { ...entry.value, pendingTransfer: undefined }
    this.bump(data)
    await this.ensureGroup(context, groupDid, true)
  }

  async acceptGroupOwnerTransfer(context: MessageHubContext, groupDid: string, transferId: string) {
    this.requireOwn(context)
    try { await acceptGroupOwnerTransfer(groupDid, transferId) } catch (error) { throw groupFailure(error) }
    await this.reloadGroups(context).catch(() => undefined)
    await this.ensureGroup(context, groupDid, true)
  }

  async createGroupInviteLink(context: MessageHubContext, groupDid: string, options: { expiresAt?: number; maxUses?: number; requireApproval?: boolean }) {
    this.requireOwn(context)
    try {
      const link = await createGroupInviteLink(groupDid, { ...(options.expiresAt !== undefined ? { expires_at_ms: options.expiresAt } : {}), ...(options.maxUses !== undefined ? { max_uses: options.maxUses } : {}), ...(options.requireApproval !== undefined ? { require_approval: options.requireApproval } : {}) }, crypto.randomUUID())
      return link.token
    } catch (error) { throw groupFailure(error) }
  }

  async revokeGroupInviteLink(context: MessageHubContext, groupDid: string, token: string) {
    this.requireOwn(context)
    try { await revokeGroupInviteLink(groupDid, token, crypto.randomUUID()) } catch (error) { throw groupFailure(error) }
  }

  async requestGroupJoin(context: MessageHubContext, groupDid: string, invite?: string) {
    this.requireOwn(context)
    let record
    try { record = await requestGroupJoin(groupDid, invite) } catch (error) { throw groupFailure(error) }
    await Promise.all([this.reloadGroups(context).catch(() => undefined), this.refreshSummaries(context)])
    // Joined, but this Zone has not finished its first sync of the group.
    if (record.sync_pending && record.state === 'active') throw new Error('group-join-sync-pending')
    return record.state
  }

  async leaveGroup(context: MessageHubContext, groupDid: string) {
    this.requireOwn(context)
    try { await leaveGroup(groupDid, crypto.randomUUID()) } catch (error) { throw groupFailure(error) }
    await this.reloadGroups(context).catch(() => undefined)
    await this.ensureGroup(context, groupDid, true)
  }

  async deleteGroup(context: MessageHubContext, groupDid: string) {
    this.requireOwn(context)
    try { await deleteGroup(groupDid, crypto.randomUUID()) } catch (error) { throw groupFailure(error) }
    const data = this.owner(context.ownerDid)
    delete data.groups[groupDid]
    const previous = data.groupInfo.get(groupDid)?.value
    if (previous) data.groupInfo.set(groupDid, { status: 'ready', value: { ...previous, lifecycle: 'deleted', members: null, myRole: undefined, can: noGroupCapabilities, pendingTransfer: undefined } })
    for (const key of [...data.postAccess.keys()]) if (key === groupDid || key.startsWith(`${groupDid}/`)) data.postAccess.set(key, { allowed: false, reason: 'group-deleted' })
    this.bump(data)
    await this.reloadGroups(context).catch(() => undefined)
  }

  groupInvitation(context: MessageHubContext, invitation: GroupInvitation): GroupInvitationView {
    const data = this.owner(context.ownerDid)
    const accepted = data.invitationStates.get(JSON.stringify([invitation.groupDid, invitation.inviteId, invitation.memberDid ?? context.ownerDid]))
    if (this.own(context) && !data.invitationNames.has(invitation.groupDid) && !data.groups[invitation.groupDid]) {
      data.invitationNames.set(invitation.groupDid, null)
      void getGroupDoc(invitation.groupDid).then(envelope => {
        data.invitationNames.set(invitation.groupDid, groupEntry(envelope.doc, true).name)
        this.notify()
      }, () => undefined)
    }
    // An invitation for the viewer's agent is only known to be accepted from
    // its own state; the viewer's group directory says nothing about the agent.
    const joined = invitation.state === 'active' || (!invitation.memberDid && Boolean(data.groups[invitation.groupDid]))
    const groupName = data.groups[invitation.groupDid]?.name || data.invitationNames.get(invitation.groupDid) || shortDid(invitation.groupDid)
    const state = accepted === 'syncing' ? accepted : joined ? 'joined' : accepted ?? (invitation.state === 'pending_admin_approval' ? 'approval' : invitation.expiresAt !== undefined && invitation.expiresAt <= this.now() ? 'expired' : 'pending')
    return { groupName, state }
  }

  /** Accepts a direct invitation (`invitation_id` guards against a re-issued one); `memberDid` is the viewer's agent when accepting for it. */
  async acceptGroupInvitation(context: MessageHubContext, invitation: GroupInvitation) {
    this.requireOwn(context)
    const data = this.owner(context.ownerDid)
    const key = JSON.stringify([invitation.groupDid, invitation.inviteId, invitation.memberDid ?? context.ownerDid])
    let record
    try { record = await acceptGroupInvitation(invitation.groupDid, invitation.inviteId, invitation.memberDid) } catch (error) {
      if (groupErrorReason(error) === 'group-sync-pending') {
        data.invitationStates.set(key, 'syncing')
        this.notify()
      }
      throw groupFailure(error)
    }
    if (record.state !== 'active' && record.state !== 'pending_admin_approval') throw new Error('invitation-mismatch')
    data.invitationStates.set(key, record.state === 'pending_admin_approval' ? 'approval' : 'syncing')
    this.notify()
    if (record.sync_pending && record.state === 'active') throw new Error('group-sync-pending')
    try {
      await Promise.all([this.reloadGroups(context), this.refreshSummaries(context, true)])
      if (record.state === 'active' && !invitation.memberDid && !data.groups[invitation.groupDid]) throw new Error('group-refresh-pending')
    } catch {
      if (record.state === 'active') data.invitationStates.set(key, 'syncing')
      throw new Error('group-refresh-pending')
    }
    data.invitationStates.set(key, record.state === 'pending_admin_approval' ? 'approval' : 'joined')
    this.notify()
  }

  groupSession(context: MessageHubContext, groupDid: string, sessionId: string): GroupSessionInfo | null {
    if (!this.own(context)) return null
    return this.owner(context.ownerDid).groupInfo.get(groupDid)?.value?.sessions.find(session => session.key === sessionId) ?? null
  }

  groupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string): GroupSessionParticipants | null {
    if (!this.own(context)) return null
    const entry = this.owner(context.ownerDid).sessionMembers.get(sessionId)
    return entry?.groupDid === groupDid ? entry.value ?? null : null
  }

  ensureGroupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string, refresh = false): Promise<void> {
    if (!this.own(context)) return Promise.resolve()
    const data = this.owner(context.ownerDid)
    if (!data.groups[groupDid]) return Promise.resolve()
    const current = data.sessionMembers.get(sessionId)
    // A refresh asked for while a load is in flight may follow a change that load predates.
    if (current?.loading) return refresh ? current.loading.then(() => this.ensureGroupSessionMembers(context, groupDid, sessionId, true)) : current.loading
    if (current?.loaded && !refresh) return Promise.resolve()
    const loading = listGroupSessionMembers(groupDid, groupSessionId(groupDid, sessionId)).then(
      result => ({ items: result.items.map(item => ({ did: item.member_did, kind: item.kind === 'guest' ? 'guest' as const : 'group_member' as const, ...(item.role ? { role: item.role } : {}), state: item.state === 'invited' ? 'invited' as const : 'included' as const })), complete: result.complete }),
      () => undefined,
    ).then(value => {
      data.sessionMembers.set(sessionId, { groupDid, loaded: true, value })
      this.bump(data)
    })
    data.sessionMembers.set(sessionId, { groupDid, loaded: current?.loaded ?? false, value: current?.value, loading })
    return loading
  }

  private namedSession(context: MessageHubContext, groupDid: string, sessionId: string): { sid: string; revision: string } {
    const sid = groupSessionId(groupDid, sessionId)
    const info = this.groupSession(context, groupDid, sessionId)
    if (sid === undefined || !info) throw new Error('not-found')
    return { sid, revision: info.revision }
  }

  async manageGroupSession(context: MessageHubContext, groupDid: string, sessionId: string, action: 'archive' | 'delete') {
    const { sid, revision } = this.namedSession(context, groupDid, sessionId)
    await this.groupOperation(context, groupDid, () => action === 'archive' ? archiveGroupSession(groupDid, sid, revision, crypto.randomUUID()) : deleteGroupSession(groupDid, sid, revision, crypto.randomUUID()))
    await this.refreshSummaries(context)
  }

  async addGroupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string, memberDids: string[]) {
    const { sid, revision } = this.namedSession(context, groupDid, sessionId)
    await this.groupOperation(context, groupDid, () => updateGroupSession(groupDid, sid, revision, { add_members: [...new Set(memberDids)] }, crypto.randomUUID()))
  }

  async removeGroupSessionMember(context: MessageHubContext, groupDid: string, sessionId: string, memberDid: string) {
    const { sid, revision } = this.namedSession(context, groupDid, sessionId)
    await this.groupOperation(context, groupDid, () => removeGroupSessionMember(groupDid, sid, memberDid, revision, crypto.randomUUID()))
  }

  async leaveGroupSession(context: MessageHubContext, groupDid: string, sessionId: string) {
    const { sid } = this.namedSession(context, groupDid, sessionId)
    await this.groupOperation(context, groupDid, () => leaveGroupSession(groupDid, sid, crypto.randomUUID()))
    await this.refreshSummaries(context)
  }

  async inviteGroupSessionGuest(context: MessageHubContext, groupDid: string, sessionId: string, memberDid: string) {
    const { sid } = this.namedSession(context, groupDid, sessionId)
    await this.groupOperation(context, groupDid, () => inviteGroupSessionGuest(groupDid, sid, memberDid, crypto.randomUUID()))
  }

  async acceptGroupSessionInvitation(context: MessageHubContext, groupDid: string, sessionId: string) {
    this.requireOwn(context)
    try { await acceptGroupSessionInvitation(groupDid, sessionId) } catch (error) { throw groupFailure(error) }
    await Promise.all([this.reloadGroups(context).catch(() => undefined), this.refreshSummaries(context)])
    await this.ensureGroup(context, groupDid, true)
  }

  readReceipt(context: MessageHubContext, sessionId: string, message: MessageObject): ReadReceipt | null {
    if (!this.own(context)) return null
    const result = this.owner(context.ownerDid).receipts.get(sessionId)?.result
    if (!result) return null
    const id = messageObjId(message)
    return id && (id === result.msgId || message.ui_sent_msg_id === result.msgId) ? { count: result.count, readers: result.readers } : null
  }

  /**
   * Receipt of the latest own message of a group session: sequence numbers
   * come from `group.list_messages`, the readers from `group.get_read_markers`.
   * A session whose `receipts` rule is `hidden` is asked once and then left alone.
   */
  private async refreshReceipts(context: MessageHubContext, sessionId: string) {
    if (!this.own(context)) return
    const data = this.owner(context.ownerDid)
    const groupDid = this.groupOfSession(context, sessionId)
    if (!groupDid || !data.groups[groupDid]?.hosted) return
    const rule = this.groupSession(context, groupDid, sessionId)?.receipts
    if (rule === 'hidden') return
    const state = data.receipts.get(sessionId) ?? { seqs: new Map<string, number>(), nextAfterSeq: 0, hidden: false }
    data.receipts.set(sessionId, state)
    if (state.hidden || state.loading) return
    const history = data.histories.get(viewerSessionKey(context, sessionId))
    const own = [...(history?.messages ?? [])].reverse().find(message => message.from === context.ownerDid && recordMeta(message)?.direction === 'out' && !message.relates_to)
    const msgId = own ? recordMeta(own)?.msgId : undefined
    if (!msgId || state.result?.msgId === msgId) return
    state.loading = (async () => {
      try {
        const sid = groupSessionId(groupDid, sessionId)
        for (let page = 0; page < 8 && !state.seqs.has(msgId); page++) {
          const result = await listGroupMessages(groupDid, sid, state.nextAfterSeq, RECEIPT_PAGE)
          for (const item of result.items ?? []) state.seqs.set(item.obj_id, item.seq)
          state.nextAfterSeq = result.next_after_seq ?? state.nextAfterSeq
          if (!result.limited) break
        }
        const seq = state.seqs.get(msgId)
        if (seq === undefined) return
        const markers = await getGroupReadMarkers(groupDid, sid, seq)
        if (markers.visibility === 'hidden') { state.hidden = true; state.result = undefined }
        else state.result = { msgId, count: markers.count ?? 0, readers: markers.readers }
        this.bump(data)
      } catch (error) {
        console.warn('MessageHub read receipts unavailable.', error)
      } finally {
        state.loading = undefined
      }
    })()
  }
}
