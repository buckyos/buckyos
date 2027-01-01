import { attachmentSize, type AttachmentDirectory, type ComposerAttachmentInput } from '../../../components/conversation/input/attachmentDraft'
import type { z } from 'zod'
import { createCodeAssistantMockReaders } from '../../codeassistant/mockHistory'
import { InMemoryConversationMessageReader } from '../../../components/conversation/history/data-source'
import { registerObjectAccess, rememberLocalObject } from '../../../components/conversation/history/objectAccess'
import { setImageDimensionViewer } from '../../../components/conversation/media/imageDimensions'
import type { ConversationMessageReader } from '../../../components/conversation/history/types'
import { notifyCategoryFromSessionId } from 'buckyos'
import { getMessageStableId, messageAgentTaskId, messageNotify, messageVoice, type MessageObject, type MessageDeliveryStatus } from '../../../components/conversation/model/msgobj'
import { effectiveContent, foldMessageRelations, messageObjId, messageRelation, messageSummaryText } from '../../../components/conversation/history/relations'
import { createSessionSchema, creationReason, defaultPreferences, groupSharedStateSchema, sharedStateSchema, memberStateSchema, NATIVE_CONNECTION_LABEL, presentationSchema, selectDefaultSession, sessionAccess, sessionKey, sessionTitle, sortSessions, viewerSessionKey } from '../sessionModel'
import { isMessageActivity } from '../../../components/conversation/model/activity'
import { createGroupSchema, DEFAULT_HISTORY_BEFORE_JOIN, groupIdSchema, groupSessionId, groupSessionKey, inviteBlocked, MAX_HISTORY_BEFORE_JOIN, participating } from '../groupModel'
import { GROUP_INVITATION_INTENT, withinWindow } from '../../../components/conversation/model/groupNotice'
import type { ConversationEmbedReceipt } from 'buckyos/app-frame'
import type { AppRequest, AppSessionResult, AppSessionTarget } from '../../../components/conversation/backendTypes'
import { mockSource, storeMockSource } from '../../../components/conversation/sessionSources'
import { ensureDefaultSession } from '../store/defaultSession'
import { noGroupCapabilities, type Entity, type EntityDetail, type GroupInfo, type GroupInvitation, type GroupMemberState, type GroupProfileInput, type GroupRole, type GroupSessionInfo, type GroupSessionParticipant, type GroupSessionParticipants, type MessageHubContext, type ReadReceipt, type RuntimeState, type Session, type SessionAccess, type SessionBinding, type SessionPreferences } from '../types'
import { createOutgoingMockMessage, getMockEntityDid, mockEntities, mockEntityDetails, mockMessageReaders, mockMessageSeeds, mockSessions } from './data'
import { MOCK_SELF_DID } from '../../../components/conversation/mock/ids'
import { friendlyDidName, isHiddenAccount, peerDisplayName } from '../api/projection'
import { mockObjectAccess, registerMockUpload, registerMockDirectory } from './objects'
import { mockAgentGroupAllowed } from '../../../api/control_panel_mock'
import { getMockNotifyBackend, MOCK_NOTIFY_SENDER, mockNotifyEntity, mockNotifyMessages, mockNotifySessions } from './notify'
import { recordMeta } from '../api/reader'
import { translate } from '../translate'
import { mockAgentPanel } from './agentpanel'
import type { ConnectionChoice, DefaultSessionOptions, MessageHubStore, OwnerStatus, SyncStatus } from '../store/types'
import type { OutgoingPayload, OutgoingUpload } from '../../../components/conversation/model/outgoing'
import type { UnverifiedGroupMessage } from '@buckyos/desktop-shared/messagehub/wire'
import { registerNetworkMockHost, type NetworkMockGroup } from '../../../components/network/mock/hosts'
import { canStage, pendingBubble } from '../store/outgoing'
import { emptyDisplay, type GroupDisplayInfo, type GroupHookInfo, type GroupPanelRef } from '../extensions/model'

/** The group's Zone in mock data; its panels come from this dev server (`mockPanelOrigins`). */
export const MOCK_GROUP_HOST = 'did:web:zone.example'
/** A group DID of the mock Zone, as the host derives it from a short id. */
const mockGroupDid = (groupId: string) => `did:web:${groupId}.zone.example`
const MOCK_PANEL_URL = `${typeof window !== 'undefined' ? window.location.origin : 'http://localhost'}/messagehub/mock-panel.html`

interface MockGroupSession {
  sessionId: string
  title: string
  description: string
  announcement: string
  lifecycle: 'active' | 'archived' | 'deleted'
  revision: string
  receipts: 'hidden' | 'count' | 'readers'
  /** `SessionRules.allow_guests`. */
  allowGuests: boolean
  /** Explicit participants beyond inherited members: group members added by hand and guests. */
  participants: Record<string, 'member' | 'guest' | 'invited_guest' | 'removed'>
  /** `SessionRules.panels`: declared panel ids this session shows besides those whose scope covers it. */
  panels?: string[]
  /** `SessionRules.display`, over the group's. */
  display?: Partial<GroupDisplayInfo>
  /** `SessionRules.hooks` of the named session. */
  hooks?: GroupHookInfo[]
}

/** `extensions.panels[]` of the mock group; `sessions` is the `{ sessions }` scope, absent means `group`. */
interface MockPanelDecl extends GroupPanelRef { sessions?: string[] }

interface MockGroup {
  did: string
  name: string
  description: string
  ownerDid: string
  /** The group Doc's `host`. */
  hostDid: string
  lifecycle: GroupInfo['lifecycle']
  createdAt: number
  revision: string
  members: Record<string, { role: GroupRole; state: GroupMemberState; inviteId?: string; expiresAt?: number; invitedBy?: string; mutedUntil?: number; blocked?: boolean }>
  sessions: Record<string, MockGroupSession>
  inviteLinks: Record<string, { requireApproval: boolean; revoked: boolean }>
  pendingTransfer?: { memberDid: string; transferId: string; expiresAt: number }
  /** `default_session.history_before_join`; absent means the host's default. */
  historyBeforeJoin?: number
  panels?: MockPanelDecl[]
  display?: GroupDisplayInfo
  /** `default_session.hooks`. */
  hooks?: GroupHookInfo[]
  /** `membership.join_policy` when it is not `invite_only`, with the passphrase it admits by. */
  joinPolicy?: 'passphrase'
  passphrase?: { value: string; expiresAt?: number }
  /** Messages a joined group's sync could not verify (`joined[].unverified`). */
  unverified?: UnverifiedGroupMessage[]
}

type Snapshot = {
  revision?: number
  groups: Record<string, MockGroup>
  appSessions?: Record<string, { appId: string; businessKey?: string; sessionId: string }>
  appRequests?: Record<string, { input: string; messageId: string }>
  sessions: Record<string, Session>
  deleted: Record<string, { at: number; session: Session }>
  withoutSeed: Record<string, boolean>
  /** Stable ids of the messages an owner deleted from their own view, by session key. */
  hidden: Record<string, string[]>
  messages: Record<string, MessageObject[]>
  delivery: Record<string, Record<string, MessageDeliveryStatus>>
  preferences: Record<string, SessionPreferences>
  drafts: Record<string, string>
  draftAttachments: Record<string, ComposerAttachmentInput[]>
  uploads: Record<string, { name: string; blob: Blob; directory?: AttachmentDirectory }>
  /** The seed's pinned / muted entities; a flag holds until pin or mute is written for that entity, then its sessions' preferences decide as in the real store. */
  seedFlags?: Record<string, { isPinned?: boolean; isMuted?: boolean }>
  /** The stored default with an Agent, by owner and Agent: the session's key, null once that session was deleted. */
  defaults?: Record<string, { session: string | null }>
}
const allEntities = (entities: Entity[]): Entity[] => entities.flatMap(entity => [entity, ...allEntities(entity.children ?? [])])
export const findEntity = (id: string) => allEntities(mockEntities).find(entity => entity.id === id)
export const MOCK_AGENT_OWNER = getMockEntityDid('agent-coder')
/** The viewer's Telegram conversation with that Agent, in the Agent's mailbox. */
export const MOCK_TELEGRAM_SESSION = 'tg:agent-bot:4201'
const MOCK_TELEGRAM_USER = 'did:msgtunnel:4201.user.tg-agent-bot'
export const MOCK_PRODUCT_TEAM = getMockEntityDid('group-team')
export const MOCK_HIKING_GROUP = 'did:buckyos:group:weekend-hiking'
export const MOCK_BOOK_CLUB = 'did:buckyos:group:book-club'
const INVITE_TTL_MS = 7 * 86400_000
/** Mock edit / recall windows (the host's `EditRule`). */
const EDIT_WINDOW_MS = 24 * 3600_000
const RECALL_WINDOW_MS = 2 * 3600_000
export const defaultContext: MessageHubContext = { viewerDid: MOCK_SELF_DID, ownerDid: MOCK_SELF_DID, mode: 'self' }

function seedSnapshot(now: number): Snapshot {
  const sessions = Object.fromEntries(Object.values(mockSessions).flat().map(session => [sessionKey(session.ownerDid, session.id), structuredClone(session)]))
  const alice = getMockEntityDid('person-alice')
  for (const [id, name, remote] of [['telegram-personal', 'Telegram · Personal', 'general'], ['telegram-work', 'Telegram · Work', 'general'], ['telegram-work', 'Telegram · Work', 'design']]) {
    const session: Session = {
      id: `${id}-${remote}`, ownerDid: MOCK_SELF_DID, entityId: alice, title: remote === 'general' ? 'General' : 'Design', type: 'chat', source: 'telegram',
      binding: { kind: 'tunnel', tunnelInstanceId: id, endpointDid: `did:telegram:${id}:alice`, remoteContextId: remote, connectionName: name, supportsMultipleSessions: id === 'telegram-work', canCreateRemoteSession: id === 'telegram-work', canSend: true, connected: true },
      origin: 'connection', lifecycle: 'active', createdAt: now - 86400000, lastActiveAt: now - 4 * 3600000, unreadCount: 0,
      shared: { title: '', description: '', updatedAt: now - 86400000 }, members: { [MOCK_SELF_DID]: { nickname: 'Me', updatedAt: now }, [alice]: { nickname: 'Alice', updatedAt: now } },
    }
    sessions[sessionKey(session.ownerDid, session.id)] = session
  }
  for (const ownerDid of [MOCK_AGENT_OWNER, 'did:bns:assistant.alice']) {
    const original = sessions[sessionKey(MOCK_SELF_DID, 'session-coder-1')]
    const observed = { ...structuredClone(original), ownerDid, entityId: alice, title: 'Agent inbox', shared: { title: 'Agent inbox', description: '', updatedAt: now }, members: { [ownerDid]: { nickname: 'Agent', updatedAt: now }, [alice]: { nickname: 'Alice', updatedAt: now } }, binding: { kind: 'native' as const, targetDid: alice }, unreadCount: 7 }
    sessions[sessionKey(ownerDid, observed.id)] = observed
  }
  const bob = getMockEntityDid('person-bob'), carol = getMockEntityDid('person-carol'), dave = getMockEntityDid('person-dave')
  const erin = 'did:buckyos:person:erin'
  const groups: Record<string, MockGroup> = {
    [MOCK_PRODUCT_TEAM]: { did: MOCK_PRODUCT_TEAM, name: 'Product Team', description: 'Everything about the product.', ownerDid: alice, hostDid: MOCK_GROUP_HOST, lifecycle: 'active', createdAt: now - 90 * 86400000, revision: 'rev-team-1', members: {
      [alice]: { role: 'owner', state: 'active' }, [MOCK_SELF_DID]: { role: 'admin', state: 'active' }, [bob]: { role: 'member', state: 'active' },
      [dave]: { role: 'member', state: 'active' }, [MOCK_AGENT_OWNER]: { role: 'member', state: 'active' },
      [getMockEntityDid('agent-writer')]: { role: 'member', state: 'invited', inviteId: 'invite-writer', expiresAt: now + INVITE_TTL_MS },
      [erin]: { role: 'member', state: 'pending_admin_approval', invitedBy: bob },
    }, sessions: {
      'design-review': { sessionId: 'design-review', title: 'Design review', description: '', announcement: 'Review every Thursday.', lifecycle: 'active', revision: 'rev-design-1', receipts: 'readers', allowGuests: true, participants: { 'did:buckyos:person:frank': 'guest' },
        display: { links: [{ title: 'Design system', url: 'https://design.zone.example/' }] }, hooks: [{ point: 'post', service: 'https://crm.zone.example/hooks/post', mayGrant: true }] },
    }, inviteLinks: {}, pendingTransfer: { memberDid: MOCK_SELF_DID, transferId: 'transfer-team', expiresAt: now + INVITE_TTL_MS },
      panels: [{ id: 'crm', title: 'CRM', entryUrl: MOCK_PANEL_URL }, { id: 'evil', title: 'Untrusted', entryUrl: 'https://evil.example/panel', sessions: ['design-review'] }],
      display: { announcement: 'Welcome to the product team.', links: [{ title: 'Roadmap', url: 'https://roadmap.zone.example/' }], files: [{ title: 'Product brief', objId: 'cyfile:mock-doc-brief' }], featuredMembers: [alice] },
      hooks: [{ point: 'join', service: 'https://crm.zone.example/hooks/join', mayGrant: false }] },
    [MOCK_HIKING_GROUP]: { did: MOCK_HIKING_GROUP, name: 'Weekend Hiking', description: '', ownerDid: bob, hostDid: MOCK_GROUP_HOST, lifecycle: 'active', createdAt: now - 86400000, revision: 'rev-hiking-1', members: {
      [bob]: { role: 'owner', state: 'active' }, [alice]: { role: 'member', state: 'active' },
      [MOCK_SELF_DID]: { role: 'member', state: 'invited', inviteId: 'invite-hiking', expiresAt: now + INVITE_TTL_MS },
    }, sessions: {}, inviteLinks: {} },
    [MOCK_BOOK_CLUB]: { did: MOCK_BOOK_CLUB, name: 'Book Club', description: 'One book a month.', ownerDid: carol, hostDid: MOCK_GROUP_HOST, lifecycle: 'active', createdAt: now - 10 * 86400000, revision: 'rev-book-1', members: {
      [carol]: { role: 'owner', state: 'active' }, [dave]: { role: 'member', state: 'active' },
      [MOCK_AGENT_OWNER]: { role: 'member', state: 'invited', inviteId: 'invite-book-agent', expiresAt: now + INVITE_TTL_MS, invitedBy: carol },
    }, sessions: {
      reading: { sessionId: 'reading', title: 'Reading list', description: '', announcement: '', lifecycle: 'active', revision: 'rev-reading-1', receipts: 'count', allowGuests: true, participants: { [MOCK_SELF_DID]: 'invited_guest' } },
    }, inviteLinks: { 'book-club-token': { requireApproval: false, revoked: false } } },
  }
  const notice = (id: string, from: string, sessionId: string, at: number, groupDid: string, action: string, data: Record<string, unknown>, by?: string): MessageObject => ({
    from, to: [MOCK_SELF_DID], kind: 'operation', created_at_ms: at, ui_message_id: id, ui_session_id: sessionId,
    content: { format: 'text/plain', content: action, machine: { intent: GROUP_INVITATION_INTENT, data: { group_did: groupDid, action, ...(by ? { by } : {}), data: data as Record<string, never> } } },
  })
  sessions[sessionKey(MOCK_SELF_DID, 'session-carol-1')] = {
    id: 'session-carol-1', ownerDid: MOCK_SELF_DID, entityId: carol, title: 'Telegram', type: 'chat', source: 'telegram', binding: { kind: 'tunnel', tunnelInstanceId: 'telegram-personal', endpointDid: 'did:telegram:telegram-personal:carol', connectionName: 'Telegram · Personal', supportsMultipleSessions: false, canCreateRemoteSession: false, canSend: true, connected: true }, origin: 'connection', lifecycle: 'active',
    createdAt: now - 2 * 86400000, lastActiveAt: now - 40 * 60000, unreadCount: 0, shared: { title: '', description: '', updatedAt: now - 2 * 86400000 }, members: {},
  }
  sessions[sessionKey(MOCK_SELF_DID, groupSessionKey(MOCK_PRODUCT_TEAM, 'design-review'))] = {
    id: groupSessionKey(MOCK_PRODUCT_TEAM, 'design-review'), ownerDid: MOCK_SELF_DID, entityId: MOCK_PRODUCT_TEAM, title: 'Design review', type: 'chat', source: 'buckyos', binding: { kind: 'native', targetDid: MOCK_PRODUCT_TEAM }, origin: 'remote_context', lifecycle: 'active',
    createdAt: now - 5 * 86400000, lastActiveAt: now - 3 * 3600000, unreadCount: 0, shared: { title: 'Design review', description: '', updatedAt: now - 5 * 86400000 }, members: {},
  }
  const messages: Record<string, MessageObject[]> = {
    [sessionKey(MOCK_SELF_DID, 'session-bob-1')]: [notice('msg-invite-hiking', bob, 'session-bob-1', now - 50 * 60000, MOCK_HIKING_GROUP, 'invite', { invite_id: 'invite-hiking', role: 'member', expires_at_ms: now + INVITE_TTL_MS, state: 'invited' })],
    [sessionKey(MOCK_SELF_DID, 'session-alice-1')]: [
      notice('msg-invite-team-active', alice, 'session-alice-1', now - 12 * 60000, MOCK_PRODUCT_TEAM, 'invite', { invite_id: 'invite-team-self', role: 'admin', expires_at_ms: now + INVITE_TTL_MS, state: 'active' }),
    ],
    [sessionKey(MOCK_SELF_DID, 'session-team-1')]: [
      notice('msg-pending-erin', MOCK_PRODUCT_TEAM, 'session-team-1', now - 11 * 60000, MOCK_PRODUCT_TEAM, 'pending_approval', { member_did: erin, invited_by: bob }, erin),
      notice('msg-transfer-team', MOCK_PRODUCT_TEAM, 'session-team-1', now - 10 * 60000, MOCK_PRODUCT_TEAM, 'owner_transfer', { transfer_id: 'transfer-team', expires_at_ms: now + INVITE_TTL_MS }, alice),
    ],
    [sessionKey(MOCK_SELF_DID, 'session-carol-1')]: [
      notice('msg-invite-book-agent', carol, 'session-carol-1', now - 42 * 60000, MOCK_BOOK_CLUB, 'invite', { invite_id: 'invite-book-agent', role: 'member', expires_at_ms: now + INVITE_TTL_MS, state: 'invited', member_did: MOCK_AGENT_OWNER }),
      notice('msg-session-invite-reading', carol, 'session-carol-1', now - 40 * 60000, MOCK_BOOK_CLUB, 'session_invite', { session_id: 'reading', title: 'Reading list' }),
    ],
  }
  sessions[sessionKey(MOCK_AGENT_OWNER, MOCK_TELEGRAM_SESSION)] = {
    id: MOCK_TELEGRAM_SESSION, ownerDid: MOCK_AGENT_OWNER, entityId: MOCK_TELEGRAM_USER, title: 'Telegram', type: 'chat', source: 'telegram',
    binding: { kind: 'tunnel', tunnelInstanceId: 'tg-agent-bot', endpointDid: MOCK_TELEGRAM_USER, remoteContextId: MOCK_TELEGRAM_SESSION, connectionName: 'Telegram', supportsMultipleSessions: false, canCreateRemoteSession: false, canSend: true, connected: true },
    origin: 'connection', lifecycle: 'active', createdAt: now - 60 * 86400000, lastActiveAt: now - 26 * 3600000, unreadCount: 0, shared: { title: '', description: '', updatedAt: now - 60 * 86400000 }, members: {},
  }
  const telegram = (id: string, from: string, to: string, at: number, content: string): MessageObject => ({ from, to: [to], kind: 'chat', to_session: MOCK_TELEGRAM_SESSION, created_at_ms: at, ui_message_id: id, ui_session_id: MOCK_TELEGRAM_SESSION, content: { format: 'text/plain', content } })
  messages[sessionKey(MOCK_AGENT_OWNER, MOCK_TELEGRAM_SESSION)] = [
    telegram('msg-tg-1', MOCK_TELEGRAM_USER, MOCK_AGENT_OWNER, now - 26 * 3600000 - 60000, 'Remind me about the release on Friday.'),
    telegram('msg-tg-2', MOCK_AGENT_OWNER, MOCK_TELEGRAM_USER, now - 26 * 3600000, 'I will remind you here on **Friday at 9:00**.'),
  ]
  // System Notify: the three category sessions and a CodeAssistant conversation with copies.
  for (const session of mockNotifySessions(now)) sessions[sessionKey(session.ownerDid, session.id)] = session
  Object.assign(messages, mockNotifyMessages(now))
  return { groups, sessions, deleted: {}, withoutSeed: {}, hidden: {}, messages, delivery: {}, preferences: {}, seedFlags: Object.fromEntries(mockEntities.filter(entity => entity.isPinned || entity.isMuted).map(entity => [entity.id, { isPinned: !!entity.isPinned, isMuted: !!entity.isMuted }])), drafts: {}, draftAttachments: {}, uploads: {} }
}

function groupEvent(group: MockGroup, action: string, actorDid: string, at: number, subjectDid?: string): MessageObject {
  const eventId = crypto.randomUUID()
  return { kind: 'event', from: group.did, to: [group.did], created_at_ms: at, ui_message_id: eventId, ui_session_id: group.did, content: { format: 'text/plain', content: action, machine: { intent: 'buckyos.action_log', data: { schema_version: 1, event_id: eventId, action, actor_did: actorDid, ...(subjectDid ? { subject_did: subjectDid } : {}), target: { kind: 'entity', entity_did: group.did }, occurred_at_ms: at, changes: [], source: { kind: 'native', producer_did: group.did } } } } }
}

function openDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open('messagehub-prototype-v1', 1)
    request.onupgradeneeded = () => request.result.createObjectStore('state')
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}

/** The order msg-center takes an Agent's native sessions in while no default is stored: active and registered first, then the earliest created. */
function mainSessionOrder(sessions: Session[]): Session[] {
  return sessions.filter(session => session.binding.kind === 'native').sort((a, b) => Number(a.lifecycle === 'archived') - Number(b.lifecycle === 'archived') || Number(!a.createdAt) - Number(!b.createdAt) || a.createdAt - b.createdAt || a.id.localeCompare(b.id))
}

export class MessageHubMockStore implements MessageHubStore {
  readonly isMock = true
  private snapshot = seedSnapshot(Date.now())
  private listeners = new Set<() => void>()
  private readers = new Map<string, ConversationMessageReader>()
  private seedIds = new Map<string, Set<string>>()
  private seeds: Record<string, ConversationMessageReader> = mockMessageReaders
  private db?: IDBDatabase
  private queue = Promise.resolve()
  private initializePromise?: Promise<void>
  private runtime = new Map<string, RuntimeState[]>()
  private runtimeListeners = new Set<() => void>()
  private timeListeners = new Set<() => void>()
  private clockOverride?: number
  private clockValue = Date.now()
  private runtimeVersion = 0
  private delayMs = 0
  private uploadMs = 0
  private failure?: string
  private pending = new Map<string, MessageObject[]>()
  private pendingRevision = 0
  private sendingLocalIds = new Set<string>()
  private revokedOwners = new Set<string>()
  private sync: SyncStatus = 'online'
  /** `groupSessionMembers` results per snapshot, so components see stable values between changes. */
  private sessionMemberLists = new WeakMap<Snapshot, Map<string, GroupSessionParticipants | null>>()
  /** DIDs opened without a seeded entity (`addPeer`). */
  private peers = new Map<string, { name?: string; type?: 'person' | 'agent' }>()
  /** Seeded people whose contact and conversations were deleted (`contactRemoved`). */
  private removed = new Set<string>()
  constructor() {
    // msg-center reads the records of a notice when it is acknowledged or closed.
    getMockNotifyBackend().onChange(notifyId => {
      let settled = false
      try { const view = getMockNotifyBackend().view(notifyId); settled = view.kind === 'notice' && view.status !== 'open' } catch { return }
      if (settled) void this.mutate(next => this.readCards(next, message => messageNotify(message)?.notify_id === notifyId), false).catch(() => undefined)
    })
    if (import.meta.env.DEV && typeof window !== 'undefined') Object.assign(window, { __messageHubMock: this })
    mockAgentPanel.onTurnEnded = (sessionId, taskId, text) => this.agentTurnEnded(sessionId, taskId, text)
    registerNetworkMockHost({
      people: () => this.entities(defaultContext)
        .flatMap(entity => [entity, ...(entity.children ?? [])])
        .filter(entity => (entity.type === 'person' || entity.type === 'agent') && entity.id.startsWith('did:') && !entity.systemNotify && !(entity.tags ?? []).includes('zone_user'))
        .map((entity) => {
          const native = this.connections(defaultContext, entity.id).some(choice => choice.binding.kind === 'native')
          return { did: entity.id, name: entity.name, kind: entity.type === 'agent' ? 'agent' as const : native ? 'user' as const : 'msgtunnel' as const, reachability: native ? 'local' as const : 'tunnel' as const, avatar: entity.avatar, friend: entity.type === 'agent' || (entity.tags ?? []).includes('friend') }
        }),
      group: (did) => {
        const group = this.snapshot.groups[did]
        return group && group.lifecycle !== 'deleted' ? this.networkGroup(group) : null
      },
      groups: () => Object.values(this.snapshot.groups).filter(group => group.lifecycle !== 'deleted' && group.members[MOCK_SELF_DID]?.state === 'active').map(group => this.networkGroup(group)),
      requestJoin: async (did, invite, passphrase) => (await this.requestGroupJoin(defaultContext, did, invite, passphrase)) === 'pending_admin_approval' ? 'pending_admin_approval' : 'active',
    })
  }
  private networkGroup(group: MockGroup): NetworkMockGroup {
    const me = group.members[MOCK_SELF_DID]
    return {
      did: group.did,
      name: group.name,
      description: group.description,
      owner: group.ownerDid,
      joinPolicy: group.joinPolicy ?? 'invite_only',
      memberCount: Object.values(group.members).filter(member => member.state === 'active').length,
      ...(me ? { myState: me.state, ...(me.state === 'active' ? { myRole: me.role } : {}) } : {}),
    }
  }
  defaultContext() { return defaultContext }
  ownerStatus(context: MessageHubContext): OwnerStatus { return this.canView(context) ? { phase: 'ready' } : { phase: 'denied' } }
  syncStatus(): SyncStatus { return this.sync }
  ensureOwner() { return this.initialize() }
  startSync() { return () => {} }
  findEntity(_context: MessageHubContext, id: string) { return this.lookup(id) }
  avatarOf(_context: MessageHubContext, did: string) { return this.lookup(did)?.avatar }
  /** Seeded entities, plus self-host groups created or joined in this mock. */
  private lookup(id: string): Entity | undefined {
    if (id === MOCK_NOTIFY_SENDER) return mockNotifyEntity(translate('messagehub.notify.entity', 'System notifications'))
    const seeded = findEntity(id)
    const group = this.snapshot.groups[id]
    if (seeded) return group ? { ...seeded, name: group.name } : seeded
    if (!group) {
      const peer = this.peers.get(id)
      const session = peer ? undefined : Object.values(this.snapshot.sessions).find(item => item.entityId === id && item.binding.kind === 'native')
      if (!peer && !session) return undefined
      const type = peer?.type ?? 'person'
      return { id, type, name: peerDisplayName(id, peer?.name) || peerDisplayName(id, session?.members[id]?.nickname) || friendlyDidName(id, type === 'agent'), tags: [], unreadCount: 0, lastActiveAt: 0, source: 'buckyos', sources: ['buckyos'], domain: 'managed' }
    }
    if (group.members[MOCK_SELF_DID]?.state !== 'active' && !Object.values(this.snapshot.sessions).some(session => session.entityId === id)) return undefined
    return { id, type: 'group', name: group.name, tags: ['group'], unreadCount: 0, lastActiveAt: group.createdAt, source: 'buckyos', sources: ['buckyos'], domain: 'managed' }
  }
  hasMoreEntities() { return false }
  async loadMoreEntities() {}
  entityDetail(context: MessageHubContext, id: string): EntityDetail | null {
    const entity = this.entities(context).flatMap(item => [item, ...(item.children ?? [])]).find(item => item.id === id)
    return entity ? { ...mockEntityDetails[id], ...entity } : null
  }
  async contactRemoved(context: MessageHubContext, did: string, deletedSessions: boolean) {
    if (!deletedSessions) return
    await this.mutate(next => {
      for (const [key, session] of Object.entries(next.sessions)) if (session.ownerDid === context.ownerDid && session.entityId === did) delete next.sessions[key]
    })
    this.peers.delete(did)
    this.removed.add(did)
    this.snapshot = { ...this.snapshot }
    this.listeners.forEach(listener => listener())
  }
  addPeer(context: MessageHubContext, did: string, info: { name?: string; type?: 'person' | 'agent' } = {}) {
    if (!this.canView(context) || this.lookup(did)) return
    this.peers.set(did, info)
    this.snapshot = { ...this.snapshot }
    this.listeners.forEach(listener => listener())
  }
  historyStatus(): 'ready' { return 'ready' }
  hasOlder() { return false }
  async loadOlder() { return false }
  /** Marks the unread records of the matching notification cards read and takes them off their sessions' counts. */
  private readCards(next: Snapshot, matches: (message: MessageObject) => boolean) {
    for (const [key, messages] of Object.entries(next.messages)) {
      let read = 0
      const updated = messages.map(message => {
        const record = recordMeta(message)
        if (message.kind !== 'notify' || record?.recipientState !== 'UNREAD' || !matches(message)) return message
        read++
        return { ...message, ui_record: { ...record, recipientState: 'READ' } } as MessageObject
      })
      if (!read) continue
      next.messages[key] = updated
      const session = next.sessions[key]
      if (session) session.unreadCount = Math.max(0, session.unreadCount - read)
    }
  }
  /** Only the cards: the mock does not track which chat messages were displayed. */
  async markRead(context: MessageHubContext, _sessionId: string, recordIds: string[], cards = false) {
    if (!cards || context.mode !== 'self' || context.ownerDid !== context.viewerDid) return
    const ids = new Set(recordIds)
    await this.mutate(next => this.readCards(next, message => ids.has(recordMeta(message)?.recordId ?? '')), false)
  }
  async markAllRead(context: MessageHubContext) {
    this.requireOwn(context)
    const unreadCards = (messages: MessageObject[] | undefined) => (messages ?? []).filter(message => message.kind === 'notify' && messageNotify(message) && recordMeta(message)?.recipientState === 'UNREAD')
    const notices = new Set<string>()
    await this.mutate(next => {
      this.requireOwn(context)
      for (const [key, session] of Object.entries(next.sessions)) {
        if (session.ownerDid !== context.ownerDid) continue
        const cards = unreadCards(next.messages[key])
        for (const message of cards) if (messageNotify(message)!.kind === 'notice') notices.add(messageNotify(message)!.notify_id)
        session.unreadCount = cards.length
      }
    })
    // The notices are acknowledged, which reads their records; a question keeps its unread record until it is seen.
    for (const notifyId of notices) await getMockNotifyBackend().ack(notifyId)
    await this.mutate(() => undefined, false, true)
  }
  async locateMessage() { return false }
  access(context: MessageHubContext, session: Session, confirmed: boolean): SessionAccess {
    const access = sessionAccess(context, session, confirmed)
    const group = this.snapshot.groups[session.entityId]
    if (!group || access.mode !== 'read_write') return access
    const sid = groupSessionId(group.did, session.id)
    const member = group.members[context.ownerDid]?.state === 'active'
    const guest = sid !== undefined && group.sessions[sid]?.participants[context.ownerDid] === 'guest'
    const info = this.groupInfo(group, context.ownerDid)
    const reason = group.lifecycle === 'archived' ? 'group_archived' : group.lifecycle !== 'active' || !(member || guest) ? 'group_not_member'
      : sid !== undefined && group.sessions[sid]?.lifecycle !== 'active' ? 'group_archived'
      : (group.members[context.ownerDid]?.mutedUntil ?? 0) > this.now() ? 'group_post_denied' : undefined
    return reason ? { ...access, mode: 'read_only', canEditSharedState: false, canEditOwnMemberState: false, readOnlyReason: reason } : { ...access, canEditSharedState: info.can.updateSharedState, canEditOwnMemberState: member }
  }
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener) } }
  getSnapshot = () => this.snapshot
  subscribeTime = (listener: () => void) => { this.timeListeners.add(listener); return () => { this.timeListeners.delete(listener) } }
  getTime = () => this.clockValue
  subscribeRuntime = (listener: () => void) => { this.runtimeListeners.add(listener); return () => { this.runtimeListeners.delete(listener) } }
  getRuntimeVersion = () => this.runtimeVersion
  now = () => this.clockOverride ?? Date.now()
  tick = () => {
    const now = this.now()
    if (Math.floor(now / 60_000) !== Math.floor(this.clockValue / 60_000)) { this.clockValue = now; this.timeListeners.forEach(listener => listener()) }
    if ([...this.runtime.values()].some(states => states.some(state => state.expiresAt <= this.now()))) {
      for (const [key, states] of this.runtime) this.runtime.set(key, states.filter(state => state.expiresAt > this.now()))
      this.emitRuntime()
    }
  }
  private emitRuntime() { this.runtimeVersion++; this.runtimeListeners.forEach(listener => listener()) }
  initialize = () => {
    this.initializePromise ??= this.load().catch(error => { this.initializePromise = undefined; throw error })
    return this.initializePromise
  }
  private async load() {
    setImageDimensionViewer(`mock:${MOCK_SELF_DID}`)
    registerObjectAccess(mockObjectAccess)
    this.db = await openDatabase()
    this.seeds = { ...mockMessageReaders, ...await createCodeAssistantMockReaders() }
    for (const [id, reader] of Object.entries(this.seeds)) {
      const ids = new Set<string>()
      const session = this.snapshot.sessions[sessionKey(MOCK_SELF_DID, id)]
      const seeded: MessageObject[] = []
      for (let start = 0; start < reader.totalCount; start += 128) {
        const messages = await reader.readRange(start, 128)
        messages.forEach((message, offset) => ids.add(getMessageStableId(message, start + offset)))
        seeded.push(...messages)
      }
      // The preview is the effective content: an edited message shows its latest edit.
      if (session) for (const message of foldMessageRelations(seeded)) {
        if (isMessageActivity(message) && (!session.lastMessage || message.created_at_ms >= session.lastMessage.timestamp)) session.lastMessage = { text: messageSummaryText(message), timestamp: message.created_at_ms }
      }
      this.seedIds.set(id, ids)
    }
    const { next } = await this.transaction(stored => {
      if (!stored.groups || Object.values(stored.groups).some(group => !group.sessions)) {
        const seeded = seedSnapshot(this.now())
        stored.groups = seeded.groups
        Object.assign(stored.messages, seeded.messages, stored.messages)
        Object.assign(stored.sessions, seeded.sessions, stored.sessions)
      }
      // Demo sessions added after a browser stored its snapshot.
      for (const id of ['session-coder-task', 'session-coder-ask', 'session-coder-qa', 'session-coder-work', ...mockNotifySessions(this.now()).map(session => session.id)]) {
        const demoKey = sessionKey(MOCK_SELF_DID, id)
        if (!stored.sessions[demoKey] && !stored.deleted[demoKey]) {
          stored.sessions[demoKey] = this.snapshot.sessions[demoKey]
          if (this.snapshot.messages[demoKey]) stored.messages[demoKey] ??= this.snapshot.messages[demoKey]
        }
      }
      const telegramKey = sessionKey(MOCK_AGENT_OWNER, MOCK_TELEGRAM_SESSION)
      if (!stored.sessions[telegramKey]) {
        stored.sessions[telegramKey] = this.snapshot.sessions[telegramKey]
        stored.messages[telegramKey] = this.snapshot.messages[telegramKey]
      }
      stored.hidden ??= {}
      stored.uploads ??= {}
    })
    this.snapshot = next
    for (const [objId, upload] of Object.entries(this.snapshot.uploads)) { if (upload.directory) registerMockDirectory(objId, upload.directory); else registerMockUpload(objId, upload.name, upload.blob) }
    this.listeners.forEach(listener => listener())
  }
  private transaction<T>(operation: (next: Snapshot) => T, readOnly = false) {
    return new Promise<{ next: Snapshot; value: T }>((resolve, reject) => {
      if (!this.db) {
        const next = structuredClone(this.snapshot)
        resolve({ next, value: operation(next) })
        return
      }
      const transaction = this.db.transaction('state', readOnly ? 'readonly' : 'readwrite')
      const store = transaction.objectStore('state')
      const request = store.get('snapshot')
      request.onsuccess = () => {
        try {
          const stored: Snapshot | undefined = request.result
          const next = !stored || (stored.revision && stored.revision === this.snapshot.revision) ? structuredClone(this.snapshot) : stored
          const value = operation(next)
          if (!readOnly) {
            next.revision = (next.revision ?? 0) + 1
            store.put(next, 'snapshot')
          }
          transaction.oncomplete = () => resolve({ next, value })
        } catch (error) {
          transaction.abort()
          reject(error)
        }
      }
      transaction.onabort = () => reject(transaction.error ?? Error('storage_failed'))
      transaction.onerror = () => reject(transaction.error ?? Error('storage_failed'))
    })
  }
  private mutate<T>(operation: (next: Snapshot) => T, controlled = true, readOnly = false): Promise<T> {
    const result = this.queue.then(async () => {
      if (controlled && this.delayMs) await new Promise(resolve => setTimeout(resolve, this.delayMs))
      if (controlled && this.failure) { const error = this.failure; this.failure = undefined; throw Error(error) }
      const { next, value } = await this.transaction(operation, readOnly)
      const old = this.snapshot
      this.snapshot = next
      for (const key of this.readers.keys()) {
        const [viewer, owner, sessionId] = JSON.parse(key) as string[]
        void viewer
        const ref = sessionKey(owner, sessionId)
        if (!next.sessions[ref] || JSON.stringify(next.messages[ref]) !== JSON.stringify(old.messages[ref]) || next.withoutSeed[ref] !== old.withoutSeed[ref] || (next.hidden[ref]?.length ?? 0) !== (old.hidden[ref]?.length ?? 0) || next.deleted[ref]?.at !== old.deleted[ref]?.at || JSON.stringify(next.delivery[ref]) !== JSON.stringify(old.delivery[ref])) this.readers.delete(key)
      }
      this.listeners.forEach(listener => listener())
      return value
    })
    this.queue = result.then(() => undefined, () => undefined)
    return result
  }
  canView(context: MessageHubContext) {
    return context.viewerDid === MOCK_SELF_DID && !this.revokedOwners.has(context.ownerDid) && ((context.mode === 'self' && context.ownerDid === MOCK_SELF_DID) || (context.mode === 'observe' && [MOCK_AGENT_OWNER, 'did:bns:assistant.alice'].includes(context.ownerDid)))
  }
  private requireOwn(context: MessageHubContext) {
    if (!this.canView(context) || context.mode !== 'self' || context.ownerDid !== context.viewerDid) throw Error('agent_observer')
  }
  private requireSession(next: Snapshot, context: MessageHubContext, id: string) {
    if (!this.canView(context)) throw Error('permission_denied')
    const session = next.sessions[sessionKey(context.ownerDid, id)]
    if (!session) throw Error('session_missing')
    return session
  }
  preferences(context: MessageHubContext, id: string) { return this.snapshot.preferences[viewerSessionKey(context, id)] ?? defaultPreferences }
  /** Mock preferences are local and always loaded. */
  async loadPreferences() {}
  sessions(context: MessageHubContext, entityId?: string, lifecycle?: Session['lifecycle']) {
    if (!this.canView(context)) return []
    return sortSessions(Object.values(this.snapshot.sessions).filter(session => session.ownerDid === context.ownerDid && (!entityId || session.entityId === entityId) && (!lifecycle || session.lifecycle === lifecycle)), id => this.preferences(context, id))
  }
  entities(context: MessageHubContext): Entity[] {
    const project = (entity: Entity): Entity => {
      const sessions = this.sessions(context, entity.id)
      const latest = [...sessions].sort((a, b) => b.lastActiveAt - a.lastActiveAt || a.id.localeCompare(b.id))[0]
      const choices = this.connections(context, entity.id)
      const reason = choices.some(choice => !creationReason(context, entity, choice.binding)) ? undefined : creationReason(context, entity, choices[0]?.binding)
      const prefs = sessions.map(session => this.preferences(context, session.id))
      const seed = this.snapshot.seedFlags?.[entity.id]
      const flags = { isPinned: seed?.isPinned ?? prefs.some(item => item.pinned), isMuted: seed?.isMuted ?? (prefs.length > 0 && prefs.every(item => item.muted)) }
      return { ...entity, ...flags, unreadCount: sessions.reduce((sum, session) => sum + session.unreadCount, 0), lastActiveAt: latest?.lastActiveAt ?? 0, lastMessage: latest?.lastMessage, sessionCreation: { canCreate: !reason, unavailableReason: reason }, children: entity.children?.map(project) }
    }
    const sessionPeers = Object.values(this.snapshot.sessions).filter(session => session.ownerDid === context.ownerDid).map(session => session.entityId)
    const dynamic = [...new Set([...Object.keys(this.snapshot.groups), ...this.peers.keys(), ...sessionPeers])].filter(id => id !== MOCK_NOTIFY_SENDER && !findEntity(id)).concat(MOCK_NOTIFY_SENDER).map(id => this.lookup(id)).filter((entity): entity is Entity => Boolean(entity))
    return [...mockEntities.map(entity => this.lookup(entity.id) ?? entity), ...dynamic].filter(entity => !this.removed.has(entity.id)).filter(entity => !isHiddenAccount({ did: entity.id, name: entity.name, tags: entity.tags }, context.ownerDid, { dids: [MOCK_SELF_DID] })).map(project).sort((a, b) => Number(!!b.isPinned) - Number(!!a.isPinned) || b.lastActiveAt - a.lastActiveAt || a.id.localeCompare(b.id))
  }
  defaultSession(context: MessageHubContext, entityId: string) {
    const entity = this.findEntity(context, entityId)
    if (!entity) return null
    return this.isAgentOf(context, entity) ? this.storedDefault(context, entityId) : selectDefaultSession(entity, this.sessions(context, entityId, 'active'))
  }
  private isAgentOf(context: MessageHubContext, entity: Entity | undefined) { return entity?.type === 'agent' && context.mode === 'self' }
  private storedDefault(context: MessageHubContext, entityId: string): Session | null {
    const key = this.snapshot.defaults?.[sessionKey(context.ownerDid, entityId)]?.session
    if (!key) return null
    const [owner, id] = JSON.parse(key) as [string, string]
    return (owner === context.ownerDid ? this.sessions(context, entityId) : this.channelSessions(context, entityId)).find(session => session.id === id) ?? null
  }
  /** `msg.get_default_session`. */
  async agentDefaultSession(context: MessageHubContext, entityId: string, options: DefaultSessionOptions = {}): Promise<Session | null> {
    const entity = this.lookup(entityId)
    if (!entity || !this.isAgentOf(context, entity)) return null
    const current = this.storedDefault(context, entityId)
    if (current && !(options.writable && current.ownerDid !== context.ownerDid)) return current
    const stored = this.snapshot.defaults?.[sessionKey(context.ownerDid, entityId)]
    const inheritMute = this.entities(context).find(item => item.id === entityId)?.isMuted === true
    const earliest = stored && !current ? undefined : mainSessionOrder(this.sessions(context, entityId)).find(session => mockSource(context.ownerDid, session.id) === null)
    return this.mutate(next => {
      this.requireOwn(context)
      const session = earliest ?? this.addSession(next, context, entity, { kind: 'native', targetDid: entityId }, '', '')
      if (!earliest && inheritMute) next.preferences[viewerSessionKey(context, session.id)] = { ...defaultPreferences, muted: true }
      if (!current) next.defaults = { ...next.defaults, [sessionKey(context.ownerDid, entityId)]: { session: sessionKey(context.ownerDid, session.id) } }
      return session
    })
  }
  ensureDefaultSession(context: MessageHubContext, entityId: string, options?: DefaultSessionOptions) { return ensureDefaultSession(this, context, entityId, options) }
  async loadConversations() {}
  setDefaultSession(context: MessageHubContext, session: Session) {
    return this.mutate(next => {
      this.requireOwn(context)
      next.defaults = { ...next.defaults, [sessionKey(context.ownerDid, session.entityId)]: { session: sessionKey(session.ownerDid, session.id) } }
    })
  }
  channelSessions(context: MessageHubContext, entityId: string): Session[] {
    if (!this.canView(context) || context.mode !== 'self' || this.lookup(entityId)?.type !== 'agent') return []
    return Object.values(this.snapshot.sessions).filter(session => session.ownerDid === entityId && session.binding.kind === 'tunnel').map(session => ({ ...session, entityId, unreadCount: 0 }))
  }
  isOwnAgent(context: MessageHubContext, id: string): boolean {
    return context.mode === 'self' && context.ownerDid === context.viewerDid && context.ownerDid === MOCK_SELF_DID && id === MOCK_AGENT_OWNER
  }
  connections(context: MessageHubContext, entityId: string): ConnectionChoice[] {
    const entity = this.lookup(entityId)
    const choices = new Map<string, ConnectionChoice>()
    const known = [...Object.values(this.snapshot.sessions), ...Object.values(this.snapshot.deleted).map(deleted => deleted.session)].filter(session => session.ownerDid === context.ownerDid && session.entityId === entityId)
    if (entity && (entity.type === 'agent' || entity.source === 'buckyos' || entity.domain === 'managed' || known.some(session => session.binding.kind === 'native'))) choices.set('native', { id: 'native', binding: { kind: 'native', targetDid: entityId }, label: NATIVE_CONNECTION_LABEL })
    for (const session of known) {
      if (session.binding.kind === 'tunnel') choices.set(session.binding.tunnelInstanceId, { id: session.binding.tunnelInstanceId, binding: session.binding, label: session.binding.connectionName })
    }
    return [...choices.values()]
  }
  reader(context: MessageHubContext, id: string): ConversationMessageReader {
    if (!this.canView(context)) return InMemoryConversationMessageReader.empty()
    const cacheKey = viewerSessionKey(context, id)
    const cached = this.readers.get(cacheKey)
    if (cached) return cached
    const key = sessionKey(context.ownerDid, id)
    const withoutSeed = this.snapshot.withoutSeed[key]
    const deletedAt = this.snapshot.deleted[key]?.at
    const delivery = this.snapshot.delivery[key] ?? {}
    const exists = this.snapshot.sessions[key]
    const base = exists && context.ownerDid === MOCK_SELF_DID && !this.snapshot.withoutSeed[key] ? this.seeds[id] : undefined
    const raw = this.snapshot.messages[key] ?? []
    // Relations in the appended messages may target seeded ones (a reaction to
    // Bob's seeded message), so seeds from `mockMessageSeeds` fold with them.
    const seedMessages = base && base === mockMessageReaders[id] ? mockMessageSeeds[id] : undefined
    const folded = foldMessageRelations([...(seedMessages ?? []), ...raw])
    const hidden = new Set(this.snapshot.hidden[key] ?? [])
    const visible = (rows: MessageObject[]) => hidden.size ? rows.filter(message => !hidden.has(getMessageStableId(message, 0))) : rows
    // A seeded message may be folded away (an edit, an Agent Q/A), so seeded rows are told apart by id.
    const seedIds = new Set(seedMessages?.map(message => getMessageStableId(message, 0)))
    const seededRows = seedMessages ? visible(folded.filter(message => seedIds.has(getMessageStableId(message, 0)))) : undefined
    const delta = visible(seedMessages ? folded.filter(message => !seedIds.has(getMessageStableId(message, 0))) : folded)
    const baseCount = seededRows?.length ?? base?.totalCount ?? 0
    const tail = [...delta, ...(exists ? [...(this.pending.get(key) ?? [])].sort((a, b) => a.created_at_ms - b.created_at_ms) : [])]
    // Folded relations change rows without changing the row count, so the
    // raw message count serves as the reader revision the history pane watches.
    const reader: ConversationMessageReader & { revision: number } = {
      readerKey: `mock:${cacheKey}:${this.snapshot.withoutSeed[key] ? `fresh:${deletedAt}` : 'seed'}:${JSON.stringify(delivery)}`,
      revision: raw.length + hidden.size + this.pendingRevision,
      totalCount: exists ? baseCount + tail.length : 0,
      // A lazily generated seed history is not in memory: only what was appended to it counts.
      timeline: exists ? visible([...(seedMessages ?? []), ...raw]) : [],
      readRange: async (start, count) => {
        if (!this.canView(context) || !this.snapshot.sessions[key] || this.snapshot.withoutSeed[key] !== withoutSeed || this.snapshot.deleted[key]?.at !== deletedAt) return []
        const from = Math.max(0, start)
        const seeded = base && from < baseCount ? (seededRows ? seededRows.slice(from, from + Math.min(count, baseCount - from)) : await base.readRange(from, Math.min(count, baseCount - from))) : []
        return [...seeded, ...tail.slice(Math.max(0, from - baseCount), Math.max(0, from + count - baseCount))].map((message, offset) => { const status = delivery[getMessageStableId(message, from + offset)]; return status ? { ...message, ui_delivery_status: status } : message })
      },
    }
    this.readers.set(cacheKey, reader)
    return reader
  }
  draft(context: MessageHubContext, id: string) { return context.mode === 'self' ? this.snapshot.drafts[viewerSessionKey(context, id)] ?? '' : '' }
  attachments(context: MessageHubContext, id: string) { return context.mode === 'self' ? this.snapshot.draftAttachments[viewerSessionKey(context, id)] ?? [] : [] }
  saveAttachments(context: MessageHubContext, id: string, attachments: ComposerAttachmentInput[]) {
    return this.mutate(next => { this.requireOwn(context); this.requireSession(next, context, id); next.draftAttachments[viewerSessionKey(context, id)] = attachments }, false)
  }
  saveDraft(context: MessageHubContext, id: string, value: string) {
    return this.mutate(next => { this.requireOwn(context); this.requireSession(next, context, id); next.drafts[viewerSessionKey(context, id)] = value }, false)
  }
  async openAppSession(context: MessageHubContext, appId: string, target: AppSessionTarget): Promise<AppSessionResult> {
    this.requireOwn(context)
    const owner = context.ownerDid
    const result = await this.mutate<AppSessionResult>(next => {
      const businessKey = 'agentDid' in target && target.conversationKey
        ? JSON.stringify([owner, appId, target.agentDid, target.conversationKey])
        : undefined
      const sessionId = 'sessionId' in target ? target.sessionId
        : businessKey && Object.values(next.appSessions ?? {}).find(entry => entry.businessKey === businessKey)?.sessionId
      if (sessionId) {
        const key = sessionKey(owner, sessionId)
        if (!next.sessions[key] && !next.deleted[key]) return { error: 'not_found' }
        if ((next.appSessions?.[key]?.appId ?? mockSource(owner, sessionId)) !== appId) return { error: 'denied' }
        if (!next.sessions[key]) return { error: 'deleted' }
        const session = next.sessions[key]
        if (session.lifecycle === 'archived') return { error: 'archived' }
        if ('agentDid' in target && target.memoryMode && target.memoryMode !== (session.memoryMode ?? 'normal')) return { error: 'memory_mode_conflict' }
        return { sessionId, created: false }
      }
      if (!('agentDid' in target)) return { error: 'not_found' }
      const entity = this.lookup(target.agentDid)
      if (!entity) return { error: 'not_found' }
      const binding = this.connections(context, entity.id).find(choice => choice.id === 'native')?.binding
      if (!binding || entity.type !== 'agent' || creationReason(context, entity, binding)) return { error: 'denied' }
      const session = this.addSession(next, context, entity, binding, target.title ?? '', '')
      session.memoryMode = target.memoryMode ?? 'normal'
      next.appSessions ??= {}
      next.appSessions[sessionKey(owner, session.id)] = { appId, businessKey, sessionId: session.id }
      return { sessionId: session.id, created: true }
    })
    if ('sessionId' in result && result.created) storeMockSource(owner, result.sessionId, appId)
    return result
  }
  appRequest(context: MessageHubContext, { appId, sessionId, requestId, message }: AppRequest) {
    this.requireOwn(context)
    return this.mutate<ConversationEmbedReceipt>(next => {
      const key = sessionKey(context.ownerDid, sessionId)
      const session = next.sessions[key]
      if ((next.appSessions?.[key]?.appId ?? mockSource(context.ownerDid, sessionId)) !== appId) return { requestId, status: 'failed', error: 'denied', retryable: false }
      if (!session || session.lifecycle === 'archived') return { requestId, status: 'failed', error: session ? 'archived' : 'deleted', retryable: false }
      const id = JSON.stringify([context.ownerDid, appId, sessionId, requestId])
      const existing = next.appRequests?.[id]
      if (existing) {
        if (message && JSON.stringify(message) !== existing.input) return { requestId, sessionId, status: 'failed', error: 'conflict', retryable: false }
        return { requestId, sessionId, status: 'accepted', messageId: existing.messageId }
      }
      if (!message) return { requestId, sessionId, status: 'not_found' }
      if (this.access(context, session, false).mode !== 'read_write') return { requestId, sessionId, status: 'failed', error: 'denied', retryable: false }
      const msg = createOutgoingMockMessage({ sessionId, entityId: session.entityId, content: message.text, createdAtMs: this.now() })
      if (message.attachments.length) msg.content.refs = message.attachments.map(obj_id => ({ role: 'input', target: { type: 'data_obj', obj_id, uri_hint: `cyfs://${obj_id}` } }))
      this.append(next, session, msg, false)
      const messageId = getMessageStableId(msg, 0)
      next.appRequests ??= {}
      next.appRequests[id] = { input: JSON.stringify(message), messageId }
      return { requestId, sessionId, status: 'accepted', messageId }
    }, true, !message)
  }
  create(context: MessageHubContext, input: z.infer<typeof createSessionSchema>, sessionId?: string) {
    const inheritMute = this.entities(context).find(item => item.id === input.entityId)?.isMuted === true
    return this.mutate(next => {
      this.requireOwn(context)
      const values = createSessionSchema.parse(input)
      const entity = this.lookup(values.entityId)
      if (!entity) throw Error('binding_unknown')
      const group = next.groups[entity.id]
      if (group && !this.groupInfo(group, context.ownerDid).can.createSession) throw Error('rejected: capability-denied')
      const binding = this.connections(context, entity.id).find(choice => choice.id === values.connection)?.binding
      const reason = creationReason(context, entity, binding)
      if (reason || !binding) throw Error(reason)
      const session = this.addSession(next, context, entity, binding, values.title, values.description ?? '', sessionId)
      if (entity.type === 'agent') {
        if (values.memoryMode && values.memoryMode !== 'normal') session.memoryMode = values.memoryMode
        if (values.setDefault) next.defaults = { ...next.defaults, [sessionKey(context.ownerDid, entity.id)]: { session: sessionKey(context.ownerDid, session.id) } }
      }
      if (inheritMute) next.preferences[viewerSessionKey(context, session.id)] = { ...defaultPreferences, ...next.preferences[viewerSessionKey(context, session.id)], muted: true }
      return session
    })
  }
  private addSession(next: Snapshot, context: MessageHubContext, entity: Entity, binding: SessionBinding, title: string, description: string, id: string = crypto.randomUUID()): Session {
    const now = this.now()
    const session: Session = { id, ownerDid: context.ownerDid, entityId: entity.id, title: entity.name, type: 'chat', binding: binding.kind === 'tunnel' ? { ...binding, remoteContextId: id } : binding, source: binding.kind === 'tunnel' ? binding.connectionName.split(' · ')[0].toLowerCase() : 'buckyos', origin: 'manual', lifecycle: 'active', createdAt: now, lastActiveAt: now, unreadCount: 0, shared: { title, description, updatedAt: now }, members: { [context.ownerDid]: { nickname: 'Me', updatedAt: now }, [entity.id]: { nickname: entity.name, updatedAt: now } } }
    next.sessions[sessionKey(context.ownerDid, id)] = session
    return session
  }
  manage(context: MessageHubContext, id: string, action: 'archive' | 'restore' | 'delete') {
    return this.mutate(next => {
      this.requireOwn(context)
      const session = this.requireSession(next, context, id), key = sessionKey(context.ownerDid, id)
      if (action !== 'delete') { session.lifecycle = action === 'archive' ? 'archived' : 'active'; return }
      next.deleted[key] = { at: this.now(), session: { ...session, title: this.lookup(session.entityId)?.name ?? '', shared: { title: '', description: '', updatedAt: this.now() }, members: {}, lastMessage: undefined, unreadCount: 0 } }
      next.withoutSeed[key] = true
      delete next.sessions[key]; delete next.messages[key]; delete next.delivery[key]
      const stored = next.defaults?.[sessionKey(context.ownerDid, session.entityId)]
      if (stored?.session === key) stored.session = null
      for (const collection of [next.preferences, next.drafts, next.draftAttachments]) for (const prefKey of Object.keys(collection)) {
        const [, owner, sessionId] = JSON.parse(prefKey) as string[]
        if (owner === context.ownerDid && sessionId === id) delete collection[prefKey]
      }
      this.runtime.delete(key)
    })
  }
  updatePreferences(context: MessageHubContext, id: string, patch: Partial<SessionPreferences>) {
    return this.mutate(next => {
      const session = this.requireSession(next, context, id)
      if (Object.keys(patch).some(key => !['title', 'description', 'pinned', 'muted', 'showActions', 'pinnedMessage'].includes(key))) throw Error('permission_denied')
      if (Object.keys(patch).some(key => key !== 'showActions')) this.requireOwn(context)
      const seed = next.seedFlags?.[session.entityId]
      if (seed && ('pinned' in patch || 'muted' in patch)) next.seedFlags = { ...next.seedFlags, [session.entityId]: { ...seed, ...('pinned' in patch ? { isPinned: undefined } : {}), ...('muted' in patch ? { isMuted: undefined } : {}) } }
      const key = viewerSessionKey(context, id)
      const preferences = { ...defaultPreferences, ...next.preferences[key], ...patch }
      presentationSchema.parse(preferences)
      if (typeof preferences.showActions !== 'boolean') throw Error('invalid_input')
      next.preferences[key] = preferences
    })
  }
  updateState(context: MessageHubContext, id: string, scope: 'shared' | 'member', input: unknown) {
    return this.mutate(next => {
      this.requireOwn(context)
      const session = this.requireSession(next, context, id)
      if (session.binding.kind !== 'native') throw Error('platform_read_only')
      const values = scope === 'shared' ? groupSharedStateSchema.strict().parse(input) : memberStateSchema.strict().parse(input)
      const group = next.groups[session.entityId]
      const groupSession = group ? group.sessions[groupSessionId(group.did, id) ?? ''] : undefined
      if (group && scope === 'shared') {
        if (!this.groupInfo(group, context.ownerDid).can.updateSharedState) throw Error('rejected: state-write-denied')
        const shared = values as { title: string; description: string; announcement?: string }
        if (groupSession) Object.assign(groupSession, { title: shared.title, description: shared.description, announcement: shared.announcement ?? groupSession.announcement, revision: crypto.randomUUID() })
      }
      const previous = scope === 'shared' ? session.shared : session.members[context.ownerDid]
      const changes = Object.entries(values).filter(([field, value]) => (previous as unknown as Record<string, unknown>)?.[field] !== value).map(([field, after]) => ({ field, before: (previous as unknown as Record<string, string>)?.[field] ?? '', after }))
      if (!changes.length) return
      if (scope === 'shared') session.shared = { ...session.shared, ...values, updatedAt: this.now() }
      else session.members[context.ownerDid] = { ...session.members[context.ownerDid], ...values, updatedAt: this.now() }
      const action = scope === 'member' ? 'session.member_state_changed' : changes.length === 1 && changes[0].field === 'title' ? 'session.title_changed' : 'session.shared_state_changed'
      const eventId = crypto.randomUUID()
      this.append(next, session, { kind: 'event', from: context.ownerDid, to: [session.entityId], created_at_ms: this.now(), ui_message_id: eventId, ui_session_id: id, content: { content: action, machine: { intent: 'buckyos.action_log', data: { schema_version: 1, event_id: eventId, action, actor_did: context.viewerDid, ...(scope === 'member' ? { subject_did: context.ownerDid } : {}), target: { kind: 'session', session_id: id, owner_did: context.ownerDid }, occurred_at_ms: this.now(), changes, source: { kind: 'native', producer_did: context.ownerDid } } } } }, false)
    })
  }
  private append(next: Snapshot, session: Session, message: MessageObject, incoming: boolean) {
    const key = sessionKey(session.ownerDid, session.id)
    const messages = next.messages[key] ?? []
    if (session.ownerDid === MOCK_SELF_DID && !next.withoutSeed[key] && this.seedIds.get(session.id)?.has(getMessageStableId(message, 0))) return
    if (messages.some(item => getMessageStableId(item, 0) === getMessageStableId(message, 0))) return
    next.messages[key] = [...messages, message]
    const relation = messageRelation(message)
    if (relation?.rel === 'edit') {
      // The edit replaces the preview of the message it edits; it is neither a new activity nor a new unread message.
      const seeded = session.ownerDid === MOCK_SELF_DID && !next.withoutSeed[key] && this.seeds[session.id] === mockMessageReaders[session.id] ? mockMessageSeeds[session.id] ?? [] : []
      const target = [...seeded, ...messages].find(item => messageObjId(item) === relation.target)
      if (target && target.from === message.from && session.lastMessage?.timestamp === target.created_at_ms) session.lastMessage = { ...session.lastMessage, text: messageSummaryText(message) }
    }
    if (!isMessageActivity(message)) return
    if (message.created_at_ms >= session.lastActiveAt) session.lastMessage = { text: messageNotify(message)?.prompt.title ?? (messageVoice(message) ? messageSummaryText(message) : message.content.content ?? ''), timestamp: message.created_at_ms }
    session.lastActiveAt = Math.max(session.lastActiveAt, message.created_at_ms)
    session.lifecycle = 'active'
    if (incoming && recordMeta(message)?.recipientState !== 'READ') session.unreadCount++
  }
  send(context: MessageHubContext, id: string, payload: OutgoingPayload, confirmation: string | undefined) {
    const session = this.snapshot.sessions[sessionKey(context.ownerDid, id)]
    const message = createOutgoingMockMessage({ sessionId: id, entityId: session?.entityId ?? '', content: payload.content.trim(), createdAtMs: this.submittedAt(payload) })
    if (payload.machine) message.content = { ...message.content, machine: payload.machine }
    if (payload.voice && payload.attachments.length === 1) message.voice = payload.voice
    if (payload.relatesTo) {
      const { rel, target: targetId, key } = payload.relatesTo
      const group = session ? this.snapshot.groups[session.entityId] : undefined
      const timeline = this.timeline(context.ownerDid, id)
      const target = timeline.find(item => messageObjId(item) === targetId)
      if (!target) throw Error('rejected: relation-target-not-found')
      const own = target.from === context.ownerDid
      // Edits and group redacts follow the group rules (`Self-Host-Groupv2.md` §2.6);
      // reactions, replies and delete requests outside a group work in any session.
      if (rel === 'edit' && (!group || !own || !withinWindow(EDIT_WINDOW_MS, target.created_at_ms, this.now()))) throw Error('rejected: edit-window-expired')
      if (rel === 'redact' && group && !(own ? withinWindow(RECALL_WINDOW_MS, target.created_at_ms, this.now()) : this.groupInfo(group, context.ownerDid).can.redactAny)) throw Error('rejected: capability-denied')
      if (rel === 'reaction') {
        // The same (from, target, key) counts once: the host answers a repeat with the existing message.
        const redacted = new Set(timeline.filter(item => item.relates_to?.rel === 'redact').map(item => item.relates_to!.target))
        if (timeline.some(item => item.from === context.ownerDid && item.relates_to?.rel === 'reaction' && item.relates_to.target === targetId && item.relates_to.key === key && !redacted.has(messageObjId(item) ?? ''))) return Promise.resolve()
      }
      message.relates_to = payload.relatesTo
    }
    if (payload.mentions && (payload.mentions.all || payload.mentions.dids?.length)) {
      const group = session ? this.snapshot.groups[session.entityId] : undefined
      if (payload.mentions.all && !(group && this.groupInfo(group, context.ownerDid).can.mentionAll)) throw Error('rejected: capability-denied')
      message.mentions = payload.mentions
    }
    // The seeded Agent takes the owner's redact of an input as its retraction and stops the Turn that handles it.
    if (payload.relatesTo?.rel === 'redact' && session?.entityId === MOCK_AGENT_OWNER && context.ownerDid === MOCK_SELF_DID) mockAgentPanel.retract(id)
    if (payload.attachments.length > 0) return this.sendWithUploads(context, id, message, payload, confirmation)
    if (session && this.hookDenies(session, payload)) return this.rejectByHook(context, session, payload)
    return this.sendMessage(context, id, message, confirmation, canStage(payload) ? payload.localId : undefined)
  }
  /** The mock business Hook: a `post` Hook of the session refuses any message starting with `#deny`. */
  private hookDenies(session: Session, payload: OutgoingPayload): boolean {
    const group = this.snapshot.groups[session.entityId]
    const sid = group ? groupSessionId(group.did, session.id) : undefined
    const hooks = !group ? [] : sid === undefined ? group.hooks ?? [] : group.sessions[sid]?.hooks ?? []
    return hooks.some(hook => hook.point === 'post') && /^#deny\b/i.test(payload.content.trim())
  }
  /** `hook-denied` (EXT-06): the host answers `ok: false`; the bubble stays, marked with the refusal. */
  private async rejectByHook(context: MessageHubContext, session: Session, payload: OutgoingPayload) {
    this.requireOwn(context)
    if (this.delayMs) await new Promise(resolve => setTimeout(resolve, this.delayMs))
    const localId = canStage(payload) ? payload.localId : crypto.randomUUID()
    const bubble = this.pendingBubble(context, session, { ...payload, localId }, false)
    delete bubble.ui_upload
    this.setPending(sessionKey(context.ownerDid, session.id), rows => [...rows.filter(row => row.ui_local_id !== localId), { ...bubble, ui_delivery_status: 'failed', ui_delivery_reason: 'hook-denied' }])
  }
  private submittedAt(payload: OutgoingPayload) { return this.clockOverride ?? payload.submittedAt ?? this.now() }
  private async sendWithUploads(context: MessageHubContext, id: string, message: MessageObject, payload: OutgoingPayload, confirmation: string | undefined) {
    this.requireOwn(context)
    const key = sessionKey(context.ownerDid, id)
    const session = this.snapshot.sessions[key]
    if (!session) throw Error('session_missing')
    const localId = canStage(payload) ? payload.localId : crypto.randomUUID()
    const bubble = this.pendingBubble(context, session, { ...payload, localId }, false)
    const show = (upload: OutgoingUpload) => this.setPending(key, rows => [...rows.filter(row => row.ui_local_id !== localId), { ...bubble, ui_upload: upload }])
    this.sendingLocalIds.add(localId)
    try {
      show({ phase: 'preparing' })
      const files = payload.attachments.map(item => item.file)
      const total = payload.attachments.reduce((sum, item) => sum + attachmentSize(item), 0)
      const steps = 4
      for (let step = 0; step <= steps; step++) {
        show({ phase: 'uploading', loaded: Math.round((total * step) / steps), total })
        payload.signal?.throwIfAborted()
        if (step < steps && this.uploadMs) await new Promise(resolve => setTimeout(resolve, this.uploadMs / steps))
      }
      payload.signal?.throwIfAborted()
      const uploads = files.map((file, index) => {
        const label = payload.attachments[index].relativePath || payload.attachments[index].file.name
        return { objId: `${payload.attachments[index].directory ? 'cydir' : 'cyfile'}:mock-upload-${crypto.randomUUID()}`, name: label, file, directory: payload.attachments[index].directory }
      })
      message.content = { ...message.content, refs: uploads.map(upload => ({ role: 'input', target: { type: 'data_obj', obj_id: upload.objId, uri_hint: `cyfs://${upload.objId}` }, label: upload.name })) }
      await this.sendMessage(context, id, message, confirmation, localId, next => {
        for (const upload of uploads) next.uploads[upload.objId] = { name: upload.name, blob: upload.file, directory: upload.directory }
      })
      for (const upload of uploads) {
        if (upload.directory) registerMockDirectory(upload.objId, upload.directory)
        else { registerMockUpload(upload.objId, upload.name, upload.file); rememberLocalObject(upload.objId, upload.file, upload.name) }
      }
    } finally {
      this.sendingLocalIds.delete(localId)
      if (this.pending.get(key)?.some(row => row.ui_local_id === localId)) this.setPending(key, rows => rows.filter(row => row.ui_local_id !== localId))
    }
  }
  stageOutgoing(context: MessageHubContext, id: string, queued: OutgoingPayload[]) {
    if (context.mode !== 'self' || context.ownerDid !== context.viewerDid) return
    const key = sessionKey(context.ownerDid, id)
    const session = this.snapshot.sessions[key]
    const stageable = queued.filter(canStage)
    const keep = new Set(stageable.map(payload => payload.localId))
    const current = this.pending.get(key) ?? []
    const kept = current.filter(row => row.ui_staged !== true || keep.has(row.ui_local_id as string))
    const present = new Set(kept.map(row => row.ui_local_id))
    const added = session ? stageable.filter(payload => !this.sendingLocalIds.has(payload.localId) && !present.has(payload.localId)).map(payload => this.pendingBubble(context, session, payload, true)) : []
    if (added.length === 0 && kept.length === current.length) return
    this.setPending(key, () => [...kept, ...added])
  }
  private pendingBubble(context: MessageHubContext, session: Session, payload: OutgoingPayload & { localId: string }, staged: boolean): MessageObject {
    const group = this.lookup(session.entityId)?.type === 'group' && session.binding.kind === 'native'
    const to = session.binding.kind === 'native' ? session.binding.targetDid : session.binding.kind === 'tunnel' ? session.binding.endpointDid : ''
    return pendingBubble({ ...payload, submittedAt: this.submittedAt(payload) }, { from: context.ownerDid, to: [to], kind: group ? 'group_msg' : 'chat', sessionId: session.id, senderName: 'You', now: this.now() }, staged ? { phase: 'queued' } : { phase: 'preparing' }, staged)
  }
  private dropPending(key: string, localId: string) {
    const rows = this.pending.get(key)
    if (!rows?.some(row => row.ui_local_id === localId)) return
    const rest = rows.filter(row => row.ui_local_id !== localId)
    if (rest.length) this.pending.set(key, rest)
    else this.pending.delete(key)
    this.pendingRevision++
  }
  private setPending(key: string, update: (rows: MessageObject[]) => MessageObject[]) {
    const rows = update(this.pending.get(key) ?? [])
    if (rows.length) this.pending.set(key, rows)
    else this.pending.delete(key)
    this.pendingRevision++
    for (const cacheKey of this.readers.keys()) {
      const [, owner, sessionId] = JSON.parse(cacheKey) as string[]
      if (sessionKey(owner, sessionId) === key) this.readers.delete(cacheKey)
    }
    this.snapshot = { ...this.snapshot }
    this.listeners.forEach(listener => listener())
  }
  /** Seeded plus appended raw messages of a session (relation targets may be seeded). */
  private timeline(ownerDid: string, id: string): MessageObject[] {
    const key = sessionKey(ownerDid, id)
    const seeded = ownerDid === MOCK_SELF_DID && !this.snapshot.withoutSeed[key] && this.seeds[id] === mockMessageReaders[id] ? mockMessageSeeds[id] ?? [] : []
    return [...seeded, ...(this.snapshot.messages[key] ?? [])]
  }
  resend(context: MessageHubContext, id: string, message: MessageObject, confirmation: string | undefined) {
    const session = this.snapshot.sessions[sessionKey(context.ownerDid, id)]
    const outgoing = createOutgoingMockMessage({ sessionId: id, entityId: session?.entityId ?? '', content: message.content.content ?? '', createdAtMs: this.now() })
    const voice = messageVoice(message)
    return this.sendMessage(context, id, { ...outgoing, content: { ...message.content }, ...(voice ? { voice } : {}) }, confirmation)
  }
  forward(context: MessageHubContext, id: string, message: MessageObject, confirmation: string | undefined) {
    const session = this.snapshot.sessions[sessionKey(context.ownerDid, id)]
    const effective = effectiveContent(message)
    const outgoing = createOutgoingMockMessage({ sessionId: id, entityId: session?.entityId ?? '', content: effective.content ?? '', createdAtMs: this.now() })
    const refs = (effective.refs ?? []).filter(ref => ref.target.type === 'data_obj')
    const voice = messageVoice(message)
    return this.sendMessage(context, id, { ...outgoing, content: { ...outgoing.content, format: effective.format ?? outgoing.content.format, ...(refs.length ? { refs } : {}) }, ...(voice && refs.length === 1 ? { voice } : {}) }, confirmation)
  }
  deleteMessage(context: MessageHubContext, id: string, message: MessageObject) {
    return this.mutate(next => {
      this.requireOwn(context)
      this.requireSession(next, context, id)
      const key = sessionKey(context.ownerDid, id)
      // Lazily generated seed histories are read by range and cannot drop a row.
      if (context.ownerDid === MOCK_SELF_DID && !next.withoutSeed[key] && this.seeds[id] && this.seeds[id] !== mockMessageReaders[id]) throw Error('backend_unavailable')
      next.hidden[key] = [...(next.hidden[key] ?? []), getMessageStableId(message, 0)]
      const prefsKey = viewerSessionKey(context, id)
      if (next.preferences[prefsKey]?.pinnedMessage?.id === messageObjId(message)) next.preferences[prefsKey] = { ...next.preferences[prefsKey], pinnedMessage: null }
    })
  }
  clearHistory(context: MessageHubContext, id: string) {
    return this.mutate(next => {
      this.requireOwn(context)
      const session = this.requireSession(next, context, id), key = sessionKey(context.ownerDid, id)
      next.withoutSeed[key] = true
      delete next.messages[key]; delete next.delivery[key]; delete next.hidden[key]
      session.lastMessage = undefined
      session.unreadCount = 0
      const prefsKey = viewerSessionKey(context, id)
      if (next.preferences[prefsKey]?.pinnedMessage) next.preferences[prefsKey] = { ...next.preferences[prefsKey], pinnedMessage: null }
    })
  }
  sendMessage(context: MessageHubContext, id: string, message: MessageObject, confirmation: string | undefined, localId?: string, extra?: (next: Snapshot) => void) {
    return this.mutate(next => {
      this.requireOwn(context)
      const session = this.requireSession(next, context, id)
      if (this.access(context, session, confirmation === JSON.stringify(session.binding)).mode !== 'read_write') throw Error('permission_denied')
      const to = session.binding.kind === 'native' ? session.binding.targetDid : session.binding.kind === 'tunnel' ? session.binding.endpointDid : ''
      this.append(next, session, { ...message, ...(this.lookup(session.entityId)?.type === 'group' && session.binding.kind === 'native' ? { kind: 'group_msg' as const } : {}), from: context.ownerDid, to: [to], ui_session_id: id, ui_binding: session.binding }, false)
      extra?.(next)
      if (localId) this.dropPending(sessionKey(context.ownerDid, id), localId)
    })
  }
  runtimeFor(context: MessageHubContext, id: string) { return (this.runtime.get(sessionKey(context.ownerDid, id)) ?? []).filter(state => state.expiresAt > this.now()) }
  clearTransient(ownerDid: string) {
    for (const key of this.runtime.keys()) if ((JSON.parse(key) as string[])[0] === ownerDid) this.runtime.delete(key)
    this.emitRuntime()
  }
  configure = (options: { delayMs?: number; uploadMs?: number; failNext?: string; now?: number; sync?: SyncStatus }) => {
    if (options.sync !== undefined) { this.sync = options.sync; this.snapshot = { ...this.snapshot }; this.listeners.forEach(listener => listener()) }
    if (options.delayMs !== undefined) this.delayMs = options.delayMs
    if (options.uploadMs !== undefined) this.uploadMs = options.uploadMs
    if (options.failNext !== undefined) this.failure = options.failNext
    if (options.now !== undefined) { this.clockOverride = options.now; this.tick() }
  }
  injectRuntime = (owner: string, id: string, state: RuntimeState) => {
    const key = sessionKey(owner, id), session = this.snapshot.sessions[key]
    if (!session || !session.members[state.memberDid]) return
    this.runtime.set(key, [...(this.runtime.get(key) ?? []).filter(item => item.memberDid !== state.memberDid), state])
    this.emitRuntime()
  }
  injectDelivery = (owner: string, id: string, messageId: string, status: MessageDeliveryStatus) => this.mutate(next => {
    const key = sessionKey(owner, id)
    if (!next.sessions[key]) return
    next.delivery[key] = { ...next.delivery[key], [messageId]: status }
  })
  injectState = (owner: string, id: string, input: { shared?: z.infer<typeof sharedStateSchema>; member?: { did: string; nickname: string }; actorDid?: string }) => this.mutate(next => {
    const session = next.sessions[sessionKey(owner, id)]
    if (!session) return
    const changes: Array<{ field: string; before: string; after: string }> = []
    if (input.shared) {
      const values = sharedStateSchema.strict().parse(input.shared)
      for (const field of ['title', 'description'] as const) if (session.shared[field] !== values[field]) changes.push({ field, before: session.shared[field], after: values[field] })
      if (changes.length) session.shared = { ...values, updatedAt: this.now() }
    }
    if (input.member && session.members[input.member.did]) {
      const { nickname } = memberStateSchema.parse(input.member)
      const before = session.members[input.member.did].nickname
      if (before !== nickname) { changes.push({ field: 'nickname', before, after: nickname }); session.members[input.member.did] = { nickname, updatedAt: this.now() } }
    }
    if (!changes.length) return
    const eventId = crypto.randomUUID(), action = input.member ? 'session.member_state_changed' : changes.length === 1 && changes[0].field === 'title' ? 'session.title_changed' : 'session.shared_state_changed'
    this.append(next, session, { kind: 'event', from: owner, to: [session.entityId], created_at_ms: this.now(), ui_message_id: eventId, content: { content: action, machine: { intent: 'buckyos.action_log', data: { schema_version: 1, event_id: eventId, action, ...(input.actorDid ? { actor_did: input.actorDid } : {}), ...(input.member ? { subject_did: input.member.did } : {}), changes, occurred_at_ms: this.now(), target: { kind: 'session', session_id: id }, source: { kind: session.binding.kind, producer_did: owner } } } } }, false)
  })
  injectMessage = (owner: string, id: string, message: MessageObject) => this.mutate(next => {
    const key = sessionKey(owner, id), deleted = next.deleted[key]
    let session = next.sessions[key]
    if (!session && deleted && isMessageActivity(message) && message.created_at_ms > deleted.at && deleted.session.binding.kind === 'tunnel' && deleted.session.binding.connected) {
      session = { ...deleted.session, shared: { title: '', description: '', updatedAt: message.created_at_ms }, members: {}, lastActiveAt: message.created_at_ms, createdAt: message.created_at_ms, unreadCount: 0, lastMessage: undefined, lifecycle: 'active' }
      next.sessions[key] = session
    }
    if (!session || (deleted && message.created_at_ms <= deleted.at)) return
    this.append(next, session, message, true)
  })
  discoverConnection = (owner: string, entityId: string, binding: SessionBinding) => this.mutate(next => {
    if (binding.kind !== 'tunnel') throw Error('binding_unknown')
    const id = `connection:${binding.tunnelInstanceId}:${binding.endpointDid}:${binding.remoteContextId ?? ''}`, key = sessionKey(owner, id)
    if (next.sessions[key] || next.deleted[key]) return id
    const now = this.now()
    next.sessions[key] = { id, ownerDid: owner, entityId, title: this.lookup(entityId)?.name ?? binding.connectionName, type: 'chat', source: binding.connectionName.split(' · ')[0].toLowerCase(), binding, origin: 'connection', lifecycle: 'active', createdAt: now, lastActiveAt: now, unreadCount: 0, shared: { title: '', description: '', updatedAt: now }, members: {} }
    return id
  })
  setConnection = (owner: string, id: string, patch: { connected?: boolean; canSend?: boolean }) => this.mutate(next => {
    const session = next.sessions[sessionKey(owner, id)]
    if (session?.binding.kind === 'tunnel') session.binding = { ...session.binding, ...patch, revision: (session.binding.revision ?? 0) + 1 }
  })
  denyOwner = (owner: string) => { this.revokedOwners.add(owner); this.snapshot = { ...this.snapshot }; this.listeners.forEach(listener => listener()) }
  title(context: MessageHubContext, session: Session) {
    const preferences = this.preferences(context, session.id)
    const category = notifyCategoryFromSessionId(session.id)
    return category && !preferences.title ? translate(`messagehub.notify.category.${category}`, session.title) : sessionTitle(session, preferences)
  }

  /** The host's `list_sessions` extension fields: panels whose scope covers the session or its rules name, display over the group's, hooks. */
  private sessionExtensions(group: MockGroup, session: MockGroupSession | null) {
    const sid = session?.sessionId ?? null
    const panels: GroupPanelRef[] = (group.panels ?? []).filter(panel => !panel.sessions || (sid !== null && panel.sessions.includes(sid)) || (sid !== null && session?.panels?.includes(panel.id))).map(({ id, title, entryUrl }) => ({ id, title, entryUrl }))
    const base = group.display ?? emptyDisplay, over = session?.display ?? {}
    const display: GroupDisplayInfo = {
      ...(over.announcement ?? base.announcement ? { announcement: over.announcement ?? base.announcement } : {}),
      links: over.links?.length ? over.links : base.links,
      files: over.files?.length ? over.files : base.files,
      featuredMembers: over.featuredMembers?.length ? over.featuredMembers : base.featuredMembers,
    }
    return { panels, display, hooks: session ? session.hooks ?? [] : group.hooks ?? [] }
  }
  private groupSessions(group: MockGroup): GroupSessionInfo[] {
    const named = Object.values(group.sessions).filter(session => session.lifecycle !== 'deleted').map(session => ({ key: groupSessionKey(group.did, session.sessionId), sessionId: session.sessionId, title: session.title, description: session.description, announcement: session.announcement, sharedRevision: session.revision, lifecycle: session.lifecycle, revision: session.revision, hasGuests: Object.values(session.participants).includes('guest'), allowGuests: session.allowGuests === true, receipts: session.receipts, ...this.sessionExtensions(group, session) }))
    return [{ key: group.did, sessionId: null, title: '', description: '', announcement: '', sharedRevision: group.revision, lifecycle: group.lifecycle, revision: group.revision, hasGuests: false, allowGuests: false, receipts: group.did === MOCK_PRODUCT_TEAM ? 'readers' : 'hidden', ...this.sessionExtensions(group, null) }, ...named]
  }
  private groupInfo(group: MockGroup, viewerDid: string): GroupInfo {
    const me = group.members[viewerDid]
    const myRole = me?.state === 'active' && group.lifecycle !== 'deleted' ? me.role : undefined
    const manager = myRole === 'owner' || myRole === 'admin'
    const active = manager && group.lifecycle === 'active'
    const members = group.lifecycle === 'deleted' || !myRole ? null : Object.entries(group.members).map(([did, member]) => ({ did, role: member.role, state: member.state, expiresAt: member.expiresAt, invitedBy: member.invitedBy }))
    return {
      did: group.did, name: group.name, description: group.description, ownerDid: group.ownerDid, hostDid: group.hostDid, hosted: true, lifecycle: group.lifecycle, revision: group.revision, myRole, members, sessions: this.groupSessions(group),
      can: { ...noGroupCapabilities, invite: active, remove: active, createSession: active, approve: active, updateRole: myRole === 'owner' && group.lifecycle === 'active', moderate: active, updateConfig: active, manageSession: active, inviteGuest: active, updateSharedState: active, redactAny: active, mentionAll: active, transferOwner: myRole === 'owner' && group.lifecycle === 'active' },
      messageRules: { editWindowMs: EDIT_WINDOW_MS, recallWindowMs: RECALL_WINDOW_MS },
      historyBeforeJoin: group.historyBeforeJoin ?? DEFAULT_HISTORY_BEFORE_JOIN,
      pendingTransfer: group.pendingTransfer,
      unverifiedMessages: group.unverified,
    }
  }
  group(context: MessageHubContext, groupDid: string) {
    const group = this.snapshot.groups[groupDid]
    return group && this.canView(context) && context.mode === 'self' ? this.groupInfo(group, context.ownerDid) : null
  }
  groupStatus(context: MessageHubContext, groupDid: string) { return this.group(context, groupDid) ? 'ready' as const : 'error' as const }
  ensureGroup() { return this.initialize() }
  groupSession(context: MessageHubContext, groupDid: string, sessionId: string) {
    return this.group(context, groupDid)?.sessions.find(session => session.key === sessionId) ?? null
  }
  groupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string): GroupSessionParticipants | null {
    const snapshot = this.snapshot
    let lists = this.sessionMemberLists.get(snapshot)
    if (!lists) { lists = new Map(); this.sessionMemberLists.set(snapshot, lists) }
    const key = `${context.ownerDid}\n${groupDid}\n${sessionId}`
    if (!lists.has(key)) lists.set(key, this.listSessionMembers(snapshot, context, groupDid, sessionId))
    return lists.get(key) ?? null
  }
  ensureGroupSessionMembers() { return this.initialize() }
  /**
   * Mock named sessions inherit the group's members plus their explicit
   * participants. A guest sees only explicit participants and those who
   * posted (`complete: false`), like the host.
   */
  private listSessionMembers(snapshot: Snapshot, context: MessageHubContext, groupDid: string, sessionId: string): GroupSessionParticipants | null {
    const group = snapshot.groups[groupDid]
    if (!group || group.lifecycle === 'deleted' || !this.canView(context) || context.mode !== 'self') return null
    const sid = groupSessionId(groupDid, sessionId), session = sid === undefined ? undefined : group.sessions[sid]
    if (sid !== undefined && (!session || session.lifecycle === 'deleted')) return null
    const participants = session?.participants ?? {}
    const roleOf = (did: string) => group.members[did]?.state === 'active' && !group.members[did].blocked ? group.members[did].role : undefined
    const effective = (did: string) => participants[did] !== 'removed' && (roleOf(did) !== undefined || participants[did] === 'guest')
    if (!effective(context.ownerDid)) return null
    const complete = roleOf(context.ownerDid) !== undefined
    const posters = (snapshot.messages[sessionKey(context.ownerDid, sessionId)] ?? []).map(message => message.from)
    const candidates = complete ? [...Object.keys(group.members), ...Object.keys(participants)] : [...Object.keys(participants).filter(did => participants[did] === 'member' || participants[did] === 'guest'), ...posters, context.ownerDid]
    const items: GroupSessionParticipant[] = [...new Set(candidates)].filter(effective).map(did => {
      const role = roleOf(did)
      return role ? { did, kind: 'group_member', role, state: 'included' } : { did, kind: 'guest', state: 'included' }
    })
    if (sid !== undefined && this.groupInfo(group, context.ownerDid).can.inviteGuest) for (const did of Object.keys(participants)) if (participants[did] === 'invited_guest') items.push({ did, kind: 'guest', state: 'invited' })
    return { items, complete }
  }
  private requireGroup(next: Snapshot, context: MessageHubContext, groupDid: string) {
    this.requireOwn(context)
    const group = next.groups[groupDid]
    if (!group || group.lifecycle === 'deleted') throw Error('not-found')
    return group
  }
  private requireCapability(group: MockGroup, viewerDid: string, capability: keyof GroupInfo['can']) {
    if (!this.groupInfo(group, viewerDid).can[capability]) throw Error('capability-denied')
  }
  private requireNamedSession(group: MockGroup, sessionId: string) {
    const sid = groupSessionId(group.did, sessionId), session = sid === undefined ? undefined : group.sessions[sid]
    if (!sid || !session || session.lifecycle === 'deleted') throw Error('not-found')
    return session
  }
  private mainSession(next: Snapshot, group: MockGroup, at: number): Session {
    return next.sessions[sessionKey(MOCK_SELF_DID, group.did)] ??= { id: group.did, ownerDid: MOCK_SELF_DID, entityId: group.did, title: 'Group chat', type: 'chat', source: 'buckyos', binding: { kind: 'native', targetDid: group.did }, origin: 'remote_context', lifecycle: 'active', createdAt: at, lastActiveAt: at, unreadCount: 0, shared: { title: '', description: '', updatedAt: at }, members: {} }
  }
  /** Group events go to the group's main session (the seeded Product Team keeps its legacy session ids). */
  private groupLog(next: Snapshot, group: MockGroup, action: string, actorDid: string, subjectDid?: string) {
    const sessions = Object.values(next.sessions).filter(item => item.ownerDid === MOCK_SELF_DID && item.entityId === group.did)
    const session = sessions.find(item => item.id === group.did) ?? sessions[0]
    if (session) this.append(next, session, { ...groupEvent(group, action, actorDid, this.now(), subjectDid), ui_session_id: session.id }, false)
  }
  private activate(next: Snapshot, group: MockGroup, memberDid: string) {
    group.members[memberDid].state = 'active'
    if (memberDid === MOCK_SELF_DID) this.mainSession(next, group, this.now())
    this.groupLog(next, group, 'entity.member_joined', memberDid, memberDid)
  }
  checkGroupId(context: MessageHubContext, groupId: string) {
    this.requireOwn(context)
    if (!groupIdSchema.safeParse(groupId).success) return Promise.reject(Error('rejected: invalid-group-id'))
    const did = mockGroupDid(groupId)
    return Promise.resolve({ did, available: !this.snapshot.groups[did] })
  }
  createGroup(context: MessageHubContext, input: z.infer<typeof createGroupSchema>) {
    return this.mutate(next => {
      this.requireOwn(context)
      const values = createGroupSchema.parse(input)
      if (!values.name) throw Error('invalid-group-name')
      if (values.joinPolicy === 'passphrase' && !values.passphrase?.trim()) throw Error('rejected: passphrase-required')
      if (values.groupId && next.groups[mockGroupDid(values.groupId)]) throw Error('rejected: group-did-already-used')
      const members = [...new Set(values.members)].filter(did => did !== context.ownerDid)
      for (const did of members) {
        const entity = this.lookup(did)
        if (!entity || (entity.type !== 'person' && entity.type !== 'agent')) throw Error('member-must-be-single-entity')
        if (entity.type === 'agent' && mockAgentGroupAllowed(did) === false) throw Error('agent-group-disabled')
      }
      const now = this.now(), did = values.groupId ? mockGroupDid(values.groupId) : `did:buckyos:group:${crypto.randomUUID().slice(0, 8)}`
      const group: MockGroup = { did, name: values.name, description: '', ownerDid: context.ownerDid, hostDid: MOCK_GROUP_HOST, lifecycle: 'active', createdAt: now, revision: crypto.randomUUID(), members: { [context.ownerDid]: { role: 'owner', state: 'active' } }, sessions: {}, inviteLinks: {} }
      for (const member of members) group.members[member] = { role: 'member', state: 'invited', inviteId: crypto.randomUUID(), expiresAt: now + INVITE_TTL_MS, invitedBy: context.ownerDid }
      if (values.joinPolicy === 'passphrase') { group.joinPolicy = 'passphrase'; group.passphrase = { value: values.passphrase ?? '', ...(values.passphraseExpiresAt ? { expiresAt: values.passphraseExpiresAt } : {}) } }
      next.groups[did] = group
      this.mainSession(next, group, now)
      this.groupLog(next, group, 'entity.group_created', context.ownerDid)
      for (const member of members) this.groupLog(next, group, 'entity.member_invited', context.ownerDid, member)
      return did
    })
  }
  updateGroupProfile(context: MessageHubContext, groupDid: string, profile: GroupProfileInput) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'updateConfig')
      const name = profile.name.trim(), description = profile.description.trim()
      const history = profile.historyBeforeJoin ?? group.historyBeforeJoin ?? DEFAULT_HISTORY_BEFORE_JOIN
      if (!name || name.length > 64) throw Error('invalid-group-name')
      if (!Number.isInteger(history) || history < 0 || history > MAX_HISTORY_BEFORE_JOIN) throw Error('invalid-session-rules')
      if (group.name === name && group.description === description && history === (group.historyBeforeJoin ?? DEFAULT_HISTORY_BEFORE_JOIN)) return
      group.name = name; group.description = description; group.historyBeforeJoin = history; group.revision = crypto.randomUUID()
      this.groupLog(next, group, 'entity.config_changed', context.ownerDid)
    })
  }
  async groupForInvite(context: MessageHubContext, groupDid: string) {
    await this.ensureGroup()
    const group = this.requireGroup(this.snapshot, context, groupDid)
    this.requireCapability(group, context.ownerDid, 'invite')
    return this.groupInfo(group, context.ownerDid)
  }
  inviteGroupMembers(context: MessageHubContext, groupDid: string, memberDids: string[]) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      if (!this.groupInfo(group, context.ownerDid).can.invite) throw Error('capability-denied')
      const failed: Array<{ did: string; reason: string }> = []
      for (const did of [...new Set(memberDids)]) {
        const entity = this.lookup(did)
        if (!entity || (entity.type !== 'person' && entity.type !== 'agent')) { failed.push({ did, reason: 'member-must-be-single-entity' }); continue }
        if (entity.type === 'agent' && mockAgentGroupAllowed(did) === false) { failed.push({ did, reason: 'agent-group-disabled' }); continue }
        const current = group.members[did]
        if (current && inviteBlocked({ did, ...current })) { failed.push({ did, reason: 'member-already-participating' }); continue }
        group.members[did] = { role: 'member', state: 'invited', inviteId: crypto.randomUUID(), expiresAt: this.now() + INVITE_TTL_MS, invitedBy: context.ownerDid }
        this.groupLog(next, group, 'entity.member_invited', context.ownerDid, did)
      }
      return failed
    })
  }
  removeGroupMember(context: MessageHubContext, groupDid: string, memberDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      if (!this.groupInfo(group, context.ownerDid).can.remove) throw Error('capability-denied')
      const member = group.members[memberDid]
      if (member?.state !== 'active') throw Error('not-found')
      if (member.role === 'owner' || memberDid === context.ownerDid) throw Error('role-not-allowed')
      member.state = 'removed'
      this.groupLog(next, group, 'entity.member_removed', context.ownerDid, memberDid)
    })
  }
  revokeGroupInvite(context: MessageHubContext, groupDid: string, memberDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      if (!this.groupInfo(group, context.ownerDid).can.invite) throw Error('capability-denied')
      const member = group.members[memberDid]
      if (member?.state !== 'invited') throw Error('not-found')
      member.state = 'revoked'
      this.groupLog(next, group, 'entity.invite_revoked', context.ownerDid, memberDid)
    })
  }
  private decideMember(context: MessageHubContext, groupDid: string, memberDid: string, approve: boolean) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'approve')
      const member = group.members[memberDid]
      if (member?.state !== 'pending_admin_approval') throw Error('member-not-pending')
      if (approve) this.activate(next, group, memberDid)
      else { member.state = 'rejected'; this.groupLog(next, group, 'entity.member_rejected', context.ownerDid, memberDid) }
    })
  }
  approveGroupMember(context: MessageHubContext, groupDid: string, memberDid: string) { return this.decideMember(context, groupDid, memberDid, true) }
  rejectGroupMember(context: MessageHubContext, groupDid: string, memberDid: string) { return this.decideMember(context, groupDid, memberDid, false) }
  updateGroupMemberRole(context: MessageHubContext, groupDid: string, memberDid: string, role: 'admin' | 'member') {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'updateRole')
      const member = group.members[memberDid]
      if (member?.state !== 'active') throw Error('not-found')
      if (member.role === 'owner') throw Error('use-transfer-owner')
      member.role = role
      this.groupLog(next, group, 'entity.member_role_changed', context.ownerDid, memberDid)
    })
  }
  moderateGroupMember(context: MessageHubContext, groupDid: string, memberDid: string, patch: { blocked?: boolean; mutedUntil?: number | null }) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'moderate')
      const member = group.members[memberDid]
      if (!member) throw Error('not-found')
      if (member.role === 'owner') throw Error('cannot-moderate-owner')
      if (patch.mutedUntil !== undefined) member.mutedUntil = patch.mutedUntil ?? undefined
      if (patch.blocked !== undefined) member.blocked = patch.blocked
      if (patch.blocked && member.state === 'active') { member.state = 'removed'; this.groupLog(next, group, 'entity.member_removed', context.ownerDid, memberDid) }
      this.groupLog(next, group, 'entity.moderation_changed', context.ownerDid, memberDid)
    })
  }
  transferGroupOwner(context: MessageHubContext, groupDid: string, memberDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      if (group.ownerDid !== context.ownerDid) throw Error('controller-required')
      if (group.members[memberDid]?.state !== 'active' || memberDid === context.ownerDid) throw Error('not-found')
      group.pendingTransfer = { memberDid, transferId: crypto.randomUUID(), expiresAt: this.now() + INVITE_TTL_MS }
    })
  }
  cancelGroupOwnerTransfer(context: MessageHubContext, groupDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      if (group.ownerDid !== context.ownerDid) throw Error('controller-required')
      group.pendingTransfer = undefined
    })
  }
  acceptGroupOwnerTransfer(context: MessageHubContext, groupDid: string, transferId: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      const transfer = group.pendingTransfer
      if (!transfer || transfer.transferId !== transferId || transfer.memberDid !== context.ownerDid || transfer.expiresAt <= this.now()) throw Error('transfer-mismatch')
      group.members[group.ownerDid].role = 'admin'
      group.members[context.ownerDid].role = 'owner'
      group.ownerDid = context.ownerDid
      group.pendingTransfer = undefined
      this.groupLog(next, group, 'entity.owner_changed', context.ownerDid, context.ownerDid)
    })
  }
  createGroupInviteLink(context: MessageHubContext, groupDid: string, options: { expiresAt?: number; maxUses?: number; requireApproval?: boolean }) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'invite')
      if ((options.expiresAt !== undefined && options.expiresAt <= this.now()) || options.maxUses === 0) throw Error('invalid-invite-link')
      const token = crypto.randomUUID().replace(/-/g, '')
      group.inviteLinks[token] = { requireApproval: options.requireApproval ?? false, revoked: false }
      return token
    })
  }
  revokeGroupInviteLink(context: MessageHubContext, groupDid: string, token: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'invite')
      const link = group.inviteLinks[token]
      if (!link) throw Error('not-found')
      link.revoked = true
    })
  }
  requestGroupJoin(context: MessageHubContext, groupDid: string, invite?: string, passphrase?: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      const me = group.members[context.ownerDid]
      if (me?.blocked) throw Error('blocked')
      if (me && (me.state === 'active' || me.state === 'pending_admin_approval')) throw Error('member-already-participating')
      const link = invite ? group.inviteLinks[invite] : undefined
      if (invite && (!link || link.revoked)) throw Error('invalid-invite-link')
      if (!invite && group.joinPolicy === 'passphrase' && group.passphrase) {
        if (!passphrase?.trim()) throw Error('passphrase-required')
        if (group.passphrase.expiresAt !== undefined && group.passphrase.expiresAt <= this.now()) throw Error('passphrase-expired')
        if (passphrase !== group.passphrase.value) throw Error('passphrase-mismatch')
        group.members[context.ownerDid] = { role: 'member', state: 'active' }
        this.activate(next, group, context.ownerDid)
        return group.members[context.ownerDid].state
      }
      if (!invite) throw Error('invite-required')
      group.members[context.ownerDid] = { role: 'member', state: link!.requireApproval ? 'pending_admin_approval' : 'active' }
      if (link!.requireApproval) this.groupLog(next, group, 'entity.member_requested', context.ownerDid, context.ownerDid)
      else this.activate(next, group, context.ownerDid)
      return group.members[context.ownerDid].state
    })
  }
  leaveGroup(context: MessageHubContext, groupDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      const me = group.members[context.ownerDid]
      if (me?.state !== 'active') throw Error('not-found')
      if (me.role === 'owner') throw Error('owner-must-transfer-first')
      this.groupLog(next, group, 'entity.member_left', context.ownerDid, context.ownerDid)
      me.state = 'left'
    })
  }
  deleteGroup(context: MessageHubContext, groupDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      if (group.ownerDid !== context.ownerDid) throw Error('owner-required')
      this.groupLog(next, group, 'entity.group_deleted', context.ownerDid)
      group.lifecycle = 'deleted'
    })
  }
  groupInvitation(context: MessageHubContext, invitation: GroupInvitation) {
    const group = this.snapshot.groups[invitation.groupDid]
    const subject = group?.members[invitation.memberDid ?? context.ownerDid]
    const state = subject?.state === 'active' || invitation.state === 'active' ? 'joined' as const
      : subject?.state === 'pending_admin_approval' || invitation.state === 'pending_admin_approval' ? 'approval' as const
      : (invitation.expiresAt !== undefined && invitation.expiresAt <= this.now()) || group?.lifecycle !== 'active' || subject?.inviteId !== invitation.inviteId ? 'expired' as const : 'pending' as const
    return { groupName: group?.name ?? invitation.groupDid, state }
  }
  /** Accepts for the viewer, or for the viewer's agent when the invitation names one (`member_did`). */
  acceptGroupInvitation(context: MessageHubContext, invitation: GroupInvitation) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, invitation.groupDid)
      const memberDid = invitation.memberDid ?? context.ownerDid
      if (memberDid !== context.ownerDid && this.lookup(memberDid)?.type !== 'agent') throw Error('agent-owner-required')
      if (memberDid !== context.ownerDid && mockAgentGroupAllowed(memberDid) === false) throw Error('agent-group-disabled')
      const member = group.members[memberDid]
      if (member?.state === 'active') throw Error('member-already-participating')
      if (member?.state !== 'invited' || member.inviteId !== invitation.inviteId) throw Error('invitation-mismatch')
      if (member.expiresAt !== undefined && member.expiresAt <= this.now()) throw Error('invite-expired')
      const inviter = member.invitedBy ? group.members[member.invitedBy] : undefined
      if (inviter && inviter.role === 'member') { member.state = 'pending_admin_approval'; this.groupLog(next, group, 'entity.member_requested', memberDid, memberDid); return }
      this.activate(next, group, memberDid)
    })
  }
  manageGroupSession(context: MessageHubContext, groupDid: string, sessionId: string, action: 'archive' | 'delete') {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'manageSession')
      const session = this.requireNamedSession(group, sessionId)
      session.lifecycle = action === 'archive' ? 'archived' : 'deleted'
      session.revision = crypto.randomUUID()
      const local = next.sessions[sessionKey(context.ownerDid, sessionId)]
      if (local) { if (action === 'archive') local.lifecycle = 'archived'; else { delete next.sessions[sessionKey(context.ownerDid, sessionId)]; delete next.messages[sessionKey(context.ownerDid, sessionId)] } }
      if (local && action === 'archive') this.append(next, local, { ...groupEvent(group, 'session.archived', context.ownerDid, this.now()), ui_session_id: local.id }, false)
    })
  }
  addGroupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string, memberDids: string[]) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'manageSession')
      const session = this.requireNamedSession(group, sessionId)
      for (const did of memberDids) { if (group.members[did]?.state !== 'active') throw Error('not-found'); session.participants[did] = 'member' }
      session.revision = crypto.randomUUID()
    })
  }
  removeGroupSessionMember(context: MessageHubContext, groupDid: string, sessionId: string, memberDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      const session = this.requireNamedSession(group, sessionId)
      this.requireCapability(group, context.ownerDid, group.members[memberDid] ? 'manageSession' : 'inviteGuest')
      const state = session.participants[memberDid]
      if (state === 'removed' || state === 'invited_guest' || (!state && group.members[memberDid]?.state !== 'active')) throw Error('not-found')
      session.participants[memberDid] = 'removed'
      session.revision = crypto.randomUUID()
      const local = next.sessions[sessionKey(context.ownerDid, sessionId)]
      if (local) this.append(next, local, { ...groupEvent(group, 'session.member_removed', context.ownerDid, this.now(), memberDid), ui_session_id: local.id }, false)
    })
  }
  leaveGroupSession(context: MessageHubContext, groupDid: string, sessionId: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      const session = this.requireNamedSession(group, sessionId)
      session.participants[context.ownerDid] = 'removed'
      session.revision = crypto.randomUUID()
      const key = sessionKey(context.ownerDid, sessionId)
      if (next.sessions[key]) next.sessions[key].lifecycle = 'archived'
    })
  }
  inviteGroupSessionGuest(context: MessageHubContext, groupDid: string, sessionId: string, memberDid: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      this.requireCapability(group, context.ownerDid, 'inviteGuest')
      const session = this.requireNamedSession(group, sessionId)
      if (group.members[memberDid] && participating({ did: memberDid, role: 'member', state: group.members[memberDid].state })) throw Error('not-a-session-guest')
      session.participants[memberDid] = 'invited_guest'
      session.revision = crypto.randomUUID()
      this.append(next, next.sessions[sessionKey(context.ownerDid, sessionId)] ?? this.mainSession(next, group, this.now()), { ...groupEvent(group, 'session.guest_invited', context.ownerDid, this.now(), memberDid), ui_session_id: sessionId }, false)
    })
  }
  acceptGroupSessionInvitation(context: MessageHubContext, groupDid: string, sessionId: string) {
    return this.mutate(next => {
      const group = this.requireGroup(next, context, groupDid)
      const session = group.sessions[sessionId]
      if (!session || session.participants[context.ownerDid] !== 'invited_guest') throw Error('not-found')
      session.participants[context.ownerDid] = 'guest'
      session.revision = crypto.randomUUID()
      const now = this.now(), key = groupSessionKey(group.did, sessionId)
      next.sessions[sessionKey(context.ownerDid, key)] ??= { id: key, ownerDid: context.ownerDid, entityId: group.did, title: session.title || 'Session', type: 'chat', source: 'buckyos', binding: { kind: 'native', targetDid: group.did }, origin: 'remote_context', lifecycle: 'active', createdAt: now, lastActiveAt: now, unreadCount: 0, shared: { title: session.title, description: session.description, updatedAt: now }, members: {} }
      this.append(next, next.sessions[sessionKey(context.ownerDid, key)], { ...groupEvent(group, 'session.member_added', context.ownerDid, now, context.ownerDid), ui_session_id: key }, false)
    })
  }
  /** The seeded Product Team shows readers for the latest own message; every other session hides receipts. */
  readReceipt(context: MessageHubContext, sessionId: string, message: MessageObject): ReadReceipt | null {
    const session = this.snapshot.sessions[sessionKey(context.ownerDid, sessionId)]
    const group = session ? this.snapshot.groups[session.entityId] : undefined
    if (!group || message.from !== context.ownerDid || this.groupSession(context, group.did, sessionId)?.receipts === 'hidden') return null
    const own = (this.snapshot.messages[sessionKey(context.ownerDid, sessionId)] ?? []).filter(item => item.from === context.ownerDid && !item.relates_to)
    if (own.at(-1) !== undefined && messageObjId(own.at(-1)!) !== messageObjId(message)) return null
    const readers = Object.entries(group.members).filter(([did, member]) => did !== context.ownerDid && member.state === 'active').map(([did]) => did).slice(0, 2)
    return { count: readers.length, readers }
  }
  /** Test hook: an invited member accepts. */
  /** A message arrives from the session's peer (an Agent's placeholder, its final edit, …). */
  /** The seeded Agent replaces the placeholder of a Turn it stopped, as the final edit of any Turn does. */
  private agentTurnEnded = (sessionId: string, taskId: string, text: string) => {
    const anchor = this.timeline(MOCK_SELF_DID, sessionId).find(message => messageAgentTaskId(message) === taskId)
    const target = anchor && messageObjId(anchor)
    if (target) void this.simulateIncoming(sessionId, { content: { format: 'text/plain', content: text }, relates_to: { rel: 'edit', target } })
  }
  simulateIncoming = (sessionId: string, message: Pick<MessageObject, 'content'> & Partial<MessageObject>) => this.mutate(next => {
    const session = next.sessions[sessionKey(MOCK_SELF_DID, sessionId)]
    if (!session) throw Error('not-found')
    this.append(next, session, { from: session.entityId, to: [MOCK_SELF_DID], kind: 'chat', created_at_ms: this.now(), ui_message_id: `msg-in-${crypto.randomUUID()}`, ui_session_id: sessionId, ui_sender_name: this.lookup(session.entityId)?.name ?? session.entityId, ...message }, true)
  })
  simulateJoin = (groupDid: string, memberDid: string) => this.mutate(next => {
    const group = next.groups[groupDid], member = group?.members[memberDid]
    if (!group || member?.state !== 'invited') return
    member.state = 'active'
    this.groupLog(next, group, 'entity.member_joined', memberDid, memberDid)
  })
  /** Test hook: this Zone's sync of the group skipped messages that did not verify. */
  simulateUnverified = (groupDid: string, messages: UnverifiedGroupMessage[]) => this.mutate(next => {
    const group = next.groups[groupDid]
    if (group) group.unverified = messages
  })
  /** Test hook: another member posts a relation (edit / redact / reaction / reply) into a group session. */
  injectRelation = (owner: string, id: string, from: string, target: string, relation: { rel: string; key?: string }, content = '') => this.mutate(next => {
    const session = next.sessions[sessionKey(owner, id)]
    if (!session) return
    const message: MessageObject = { from, to: [session.entityId], kind: 'group_msg', created_at_ms: this.now(), ui_message_id: `msg-rel-${crypto.randomUUID()}`, ui_session_id: id, ui_sender_name: this.lookup(from)?.name ?? from, relates_to: { rel: relation.rel, target, ...(relation.key ? { key: relation.key } : {}) }, content: { format: 'text/plain', content } }
    this.append(next, session, message, true)
  })
}
