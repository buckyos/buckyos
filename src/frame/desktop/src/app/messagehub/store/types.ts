import type { ConversationEmbedReceipt } from 'buckyos/app-frame'
import type { AppRequest, AppSessionResult, AppSessionTarget } from '../../../components/conversation/backendTypes'
import type { z } from 'zod'
import type { ComposerAttachmentInput } from '../../../components/conversation/input/attachmentDraft'
import type { OutgoingPayload, OutgoingUpload } from '../../../components/conversation/model/outgoing'

export type { OutgoingPayload, OutgoingUpload }
import type { ConversationMessageReader } from '../../../components/conversation/history/types'
import type { MessageObject } from '../../../components/conversation/model/msgobj'
import type { createSessionSchema } from '../sessionModel'
import type { createGroupSchema } from '../groupModel'
import type { Entity, EntityDetail, GroupInfo, GroupInvitation, GroupProfileInput, GroupInvitationView, GroupSessionInfo, GroupSessionParticipants, MessageHubContext, ReadReceipt, RuntimeState, Session, SessionAccess, SessionBinding, SessionPreferences } from '../types'

export interface ConnectionChoice {
  id: string
  binding: SessionBinding
  label: string
}

/** Load state of one owner's data (self or an observed agent). */
export type OwnerStatus =
  | { phase: 'idle' | 'loading' }
  | { phase: 'ready'; refreshing?: boolean }
  | { phase: 'denied' }
  | { phase: 'error'; message: string }

export interface DefaultSessionOptions {
  /** The viewer is going to write: a native chat when an Agent's default is on a channel, which is read-only here. */
  writable?: boolean
}

export type ManageAction = 'archive' | 'restore' | 'delete'

/** Whether the background refresh of the owner's session list reaches msg-center: `connecting` after a failed refresh until one succeeds. */
export type SyncStatus = 'online' | 'connecting'

/**
 * Data layer consumed by every MessageHub component. Two implementations:
 * the interactive mock (`mock/store.ts`) and the msg-center backed store
 * (`api/store.ts`). Components never import either directly.
 */
export interface MessageHubStore {
  readonly isMock: boolean
  subscribe(listener: () => void): () => void
  getSnapshot(): unknown
  subscribeTime(listener: () => void): () => void
  getTime(): number
  subscribeRuntime(listener: () => void): () => void
  getRuntimeVersion(): number
  tick(): void
  now(): number
  initialize(): Promise<void>
  /** Resolved after `initialize`: the logged-in viewer looking at itself. */
  defaultContext(): MessageHubContext
  canView(context: MessageHubContext): boolean
  ownerStatus(context: MessageHubContext): OwnerStatus
  syncStatus(context: MessageHubContext): SyncStatus
  /** Ensure the owner's data is loaded (idempotent); `refresh` forces a reload. */
  ensureOwner(context: MessageHubContext, refresh?: boolean): Promise<void>
  /** Start / stop background synchronisation for a context (events + polling). */
  startSync(context: MessageHubContext, activeSessionId: string | null, peerDid?: string): () => void
  findEntity(context: MessageHubContext, id: string): Entity | undefined
  /** The identity's own picture as the owner's contacts know it (the owner's own one included). */
  avatarOf(context: MessageHubContext, did: string): string | undefined
  entities(context: MessageHubContext): Entity[]
  hasMoreEntities(context: MessageHubContext): boolean
  loadMoreEntities(context: MessageHubContext): Promise<void>
  entityDetail(context: MessageHubContext, id: string): EntityDetail | null
  /** The entity is an Agent of the viewer looking at their own messages: the Agent panel and the Turn controls are theirs to use. */
  isOwnAgent(context: MessageHubContext, id: string): boolean
  /**
   * Lists a DID the owner has no conversation with yet (a person found by search, a link from another
   * app) as a person or Agent entity, so a conversation with it can open; it stays once a session exists.
   */
  addPeer(context: MessageHubContext, did: string, info?: { name?: string; type?: 'person' | 'agent' }): void
  /**
   * A contact was deleted elsewhere (My Network actions). With `deletedSessions` its conversations
   * went too: it leaves the entity list at once, without waiting for the next poll.
   */
  contactRemoved(context: MessageHubContext, did: string, deletedSessions: boolean): Promise<void>
  openAppSession(context: MessageHubContext, appId: string, target: AppSessionTarget): Promise<AppSessionResult>
  appRequest(context: MessageHubContext, request: AppRequest): Promise<ConversationEmbedReceipt>
  sessions(context: MessageHubContext, entityId?: string, lifecycle?: Session['lifecycle']): Session[]
  /** Where the entity's main entry leads. An Agent's is its stored default, as far as it is known here: null otherwise. */
  defaultSession(context: MessageHubContext, entityId: string): Session | null
  /** An Agent's default, chosen or created by msg-center when none is stored, and listed here; null for any other entity. */
  agentDefaultSession(context: MessageHubContext, entityId: string, options?: DefaultSessionOptions): Promise<Session | null>
  /** The session the main entry opens: restored from the archive, or created when there is none. */
  ensureDefaultSession(context: MessageHubContext, entityId: string, options?: DefaultSessionOptions): Promise<Session | null>
  /** Reads an Agent's stored default and its conversations on channels. */
  loadConversations(context: MessageHubContext, entityId: string): Promise<void>
  /** Makes `session` (the owner's own or one of `channelSessions`) the default of its Agent: its main entry, and where the Agent's notifications go. */
  setDefaultSession(context: MessageHubContext, session: Session): Promise<void>
  /** An Agent's conversations with the owner on channels of other platforms, read from the Agent's mailbox (`readingContext`): read-only. */
  channelSessions(context: MessageHubContext, entityId: string): Session[]
  connections(context: MessageHubContext, entityId: string): ConnectionChoice[]
  reader(context: MessageHubContext, sessionId: string): ConversationMessageReader
  historyStatus(context: MessageHubContext, sessionId: string): 'idle' | 'loading' | 'ready' | 'error'
  hasOlder(context: MessageHubContext, sessionId: string): boolean
  loadOlder(context: MessageHubContext, sessionId: string): Promise<boolean>
  /**
   * Makes sure the message with this ObjId is in the loaded history, loading
   * older pages as needed; resolves to whether it is.
   */
  locateMessage(context: MessageHubContext, sessionId: string, messageId: string): Promise<boolean>
  /**
   * Mark displayed inbound records read, together with the edits folded into them (no-op for observers). The
   * records of notification cards are left alone unless `cards`: a card says itself when its owner has seen it.
   */
  markRead(context: MessageHubContext, sessionId: string, recordIds: string[], cards?: boolean): Promise<void>
  markAllRead(context: MessageHubContext): Promise<void>
  access(context: MessageHubContext, session: Session, confirmed: boolean): SessionAccess
  draft(context: MessageHubContext, sessionId: string): string
  attachments(context: MessageHubContext, sessionId: string): ComposerAttachmentInput[]
  saveDraft(context: MessageHubContext, sessionId: string, value: string): Promise<void>
  saveAttachments(context: MessageHubContext, sessionId: string, attachments: ComposerAttachmentInput[]): Promise<void>
  /** A session created for an entity that is muted as a whole (every session of it is) starts muted. */
  create(context: MessageHubContext, input: z.infer<typeof createSessionSchema>, sessionId?: string): Promise<Session>
  manage(context: MessageHubContext, sessionId: string, action: ManageAction): Promise<void>
  preferences(context: MessageHubContext, sessionId: string): SessionPreferences
  /** Loads the owner's preferences (title, pinned, muted) of these sessions once; `preferences` reads them. */
  loadPreferences(context: MessageHubContext, sessionIds: string[]): Promise<void>
  updatePreferences(context: MessageHubContext, sessionId: string, patch: Partial<SessionPreferences>): Promise<void>
  updateState(context: MessageHubContext, sessionId: string, scope: 'shared' | 'member', input: unknown): Promise<void>
  /**
   * The bubble of a payload with a `localId` shows at once, at `submittedAt`,
   * and stays while its attachments upload.
   */
  send(context: MessageHubContext, sessionId: string, payload: OutgoingPayload, confirmation: string | undefined): Promise<void>
  /** Pending bubbles for the composer's submitted payloads that have not been sent yet; replaces the previous set. */
  stageOutgoing(context: MessageHubContext, sessionId: string, queued: OutgoingPayload[]): void
  /** Post a failed outgoing message again as a new message (same text and attachment refs). */
  resend(context: MessageHubContext, sessionId: string, message: MessageObject, confirmation: string | undefined): Promise<void>
  /** Post a copy of `message` (displayed text and attachment refs) to another session of the owner. */
  forward(context: MessageHubContext, sessionId: string, message: MessageObject, confirmation: string | undefined): Promise<void>
  /** Remove a message from the owner's own view of the session; other participants keep it. */
  deleteMessage(context: MessageHubContext, sessionId: string, message: MessageObject): Promise<void>
  /** Remove every message the session holds now from the owner's own view; the session, its settings and other participants' copies stay. */
  clearHistory(context: MessageHubContext, sessionId: string): Promise<void>
  runtimeFor(context: MessageHubContext, sessionId: string): RuntimeState[]
  clearTransient(ownerDid: string): void
  title(context: MessageHubContext, session: Session): string
  /**
   * Self-host groups (`Self-Host-Groupv2.md`). Group operations reject with
   * the host's reason code (`capability-denied`, `invitation-mismatch`, …).
   */
  group(context: MessageHubContext, groupDid: string): GroupInfo | null
  groupStatus(context: MessageHubContext, groupDid: string): 'idle' | 'loading' | 'ready' | 'error'
  ensureGroup(context: MessageHubContext, groupDid: string, refresh?: boolean): Promise<void>
  /** Creates the group and invites the members; resolves to the group DID (its entity id). */
  createGroup(context: MessageHubContext, input: z.infer<typeof createGroupSchema>): Promise<string>
  /** The full DID a short group id becomes in this Zone and whether it is free (`invalid-group-id` when it breaks the rule). */
  checkGroupId(context: MessageHubContext, groupId: string): Promise<{ did: string; available: boolean }>
  /** `group.apply_config` on `profile` (and `default_session.history_before_join` when given) with the group's current revision. */
  updateGroupProfile(context: MessageHubContext, groupDid: string, profile: GroupProfileInput): Promise<void>
  groupForInvite(context: MessageHubContext, groupDid: string): Promise<GroupInfo>
  /** Invites each DID; resolves to the DIDs whose invitation failed, with the reason. */
  inviteGroupMembers(context: MessageHubContext, groupDid: string, memberDids: string[]): Promise<Array<{ did: string; reason: string }>>
  removeGroupMember(context: MessageHubContext, groupDid: string, memberDid: string): Promise<void>
  revokeGroupInvite(context: MessageHubContext, groupDid: string, memberDid: string): Promise<void>
  approveGroupMember(context: MessageHubContext, groupDid: string, memberDid: string): Promise<void>
  rejectGroupMember(context: MessageHubContext, groupDid: string, memberDid: string): Promise<void>
  updateGroupMemberRole(context: MessageHubContext, groupDid: string, memberDid: string, role: 'admin' | 'member'): Promise<void>
  /** `mutedUntil: null` lifts a mute; `blocked: true` also removes the member. */
  moderateGroupMember(context: MessageHubContext, groupDid: string, memberDid: string, patch: { blocked?: boolean; mutedUntil?: number | null }): Promise<void>
  /** Owner starts a transfer; the target accepts it from its `owner_transfer` notification. */
  transferGroupOwner(context: MessageHubContext, groupDid: string, memberDid: string): Promise<void>
  cancelGroupOwnerTransfer(context: MessageHubContext, groupDid: string): Promise<void>
  acceptGroupOwnerTransfer(context: MessageHubContext, groupDid: string, transferId: string): Promise<void>
  /** Resolves to the link's token; `formatInviteLink` makes the text to share. */
  createGroupInviteLink(context: MessageHubContext, groupDid: string, options: { expiresAt?: number; maxUses?: number; requireApproval?: boolean }): Promise<string>
  revokeGroupInviteLink(context: MessageHubContext, groupDid: string, token: string): Promise<void>
  /** `group.request_join`; resolves to the resulting member state (`active` or `pending_admin_approval`). */
  requestGroupJoin(context: MessageHubContext, groupDid: string, invite?: string): Promise<string>
  leaveGroup(context: MessageHubContext, groupDid: string): Promise<void>
  deleteGroup(context: MessageHubContext, groupDid: string): Promise<void>
  groupInvitation(context: MessageHubContext, invitation: GroupInvitation): GroupInvitationView
  acceptGroupInvitation(context: MessageHubContext, invitation: GroupInvitation): Promise<void>
  /** The Group Session behind a local group session id, once the group is loaded. */
  groupSession(context: MessageHubContext, groupDid: string, sessionId: string): GroupSessionInfo | null
  /** Participants of a Group Session (the default one included) as the viewer may see them; null while unknown or unavailable. */
  groupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string): GroupSessionParticipants | null
  /** Loads `groupSessionMembers` once (`refresh` reloads); hosted groups only. */
  ensureGroupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string, refresh?: boolean): Promise<void>
  manageGroupSession(context: MessageHubContext, groupDid: string, sessionId: string, action: 'archive' | 'delete'): Promise<void>
  addGroupSessionMembers(context: MessageHubContext, groupDid: string, sessionId: string, memberDids: string[]): Promise<void>
  removeGroupSessionMember(context: MessageHubContext, groupDid: string, sessionId: string, memberDid: string): Promise<void>
  leaveGroupSession(context: MessageHubContext, groupDid: string, sessionId: string): Promise<void>
  inviteGroupSessionGuest(context: MessageHubContext, groupDid: string, sessionId: string, memberDid: string): Promise<void>
  acceptGroupSessionInvitation(context: MessageHubContext, groupDid: string, sessionId: string): Promise<void>
  /** Read receipt of an own group message when the session's `receipts` rule shows one; null while unknown or hidden. */
  readReceipt(context: MessageHubContext, sessionId: string, message: MessageObject): ReadReceipt | null
}
