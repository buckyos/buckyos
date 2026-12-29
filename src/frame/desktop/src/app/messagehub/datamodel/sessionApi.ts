import { accessDenialOf, buckyos, type AccessDenial, type EntryDescriptor, type DID, type LookupResult, type NotifyCategory, type NotifyKind, type NotifyStatus, type ndn } from 'buckyos'
import { fetchUserDetail } from '../../../api/user_mgr'
import { CONVERSATION_EMBED_ERROR_CODES, CONVERSATION_EMBED_RECEIPT_ERRORS, type ConversationEmbedErrorCode, type ConversationEmbedReceipt, type ConversationEmbedReceiptError } from 'buckyos/app-frame'
import type { AppRequest, AppSessionTarget, ConversationMemoryMode } from '../../../components/conversation/backendTypes'
import type { NotifyView } from '../notify/model'
import { groupErrorCode } from '../../../components/conversation/model/groupNotice'
import { isSignInLapse } from '../../../components/network/relation'
import { AGENT_OWNER_NOT_MEMBER, isAgentOwnerNotMember } from '../groupModel'
import { accountDidOf } from '@buckyos/desktop-shared/controlPanel/account'
import type {
  Contact,
  DefaultSession,
  GroupDocEnvelope,
  GroupMemberRecord,
  GroupsByMember,
  ListSessionRequest,
  ListSessionsRequest,
  MailboxKind,
  MailboxRecord,
  MailboxRecordPage,
  MailboxRecordWithObject,
  OwnerSessionState,
  PeerConversations,
  PostSendResult,
  RecipientState,
  SessionMessagePage,
  SessionSummaryPage,
  UiSessionStateEntry,
} from '@buckyos/desktop-shared/messagehub/wire'

export type * from '@buckyos/desktop-shared/messagehub/wire'

/**
 * Thin client for the msg-center RPC surface used by MessageHub. The wire
 * shapes MessageHub shares with Activity are in @buckyos/desktop-shared/messagehub/wire;
 * the others mirror the same Rust structs and msg_notify.rs (`notify.*`).
 */

const MSG_CENTER_SERVICE = 'msg-center'

/* ── Errors ── */

export class MessageHubApiError extends Error {
  readonly kind: 'permission_denied' | 'not_found' | 'invalid' | 'unavailable' | 'unknown'
  /** The kRPC failure this was classified from; its `code` / `data` carry a structured denial. */
  readonly source?: unknown

  constructor(message: string, kind: MessageHubApiError['kind'] = 'unknown', source?: unknown) {
    super(message)
    this.name = 'MessageHubApiError'
    this.kind = kind
    this.source = source
  }
}

/** The structured denial (D-4) a failed call carries, whether or not it was classified here. */
export function denialOf(error: unknown): AccessDenial | null {
  return accessDenialOf(error instanceof MessageHubApiError ? error.source : error)
}

function classifyError(error: unknown): MessageHubApiError {
  if (error instanceof MessageHubApiError) return error
  const message = error instanceof Error ? error.message : String(error)
  if (accessDenialOf(error)) return new MessageHubApiError(message, 'permission_denied', error)
  const lower = message.toLowerCase()
  if (isSignInLapse(lower)) return new MessageHubApiError(message, 'unavailable', error)
  if (lower.includes('no permission') || lower.includes('permission')) return new MessageHubApiError(message, 'permission_denied', error)
  if (lower.includes('not found')) return new MessageHubApiError(message, 'not_found', error)
  if (lower.includes('invalid') || lower.includes('parse')) return new MessageHubApiError(message, 'invalid', error)
  if (lower.includes('failed to fetch') || lower.includes('network') || lower.includes('timeout')) return new MessageHubApiError(message, 'unavailable', error)
  return new MessageHubApiError(message, 'unknown', error)
}

/* ── RPC plumbing ── */

function rpc() {
  return buckyos.getServiceRpcClient(MSG_CENTER_SERVICE)
}

async function call<TResult>(method: string, params: Record<string, unknown>): Promise<TResult> {
  try {
    return await rpc().call<TResult, Record<string, unknown>>(method, params)
  } catch (error) {
    throw classifyError(error)
  }
}

export async function fetchOwnerDid(): Promise<string | null> {
  const accountInfo = await buckyos.getAccountInfo()
  const userId = accountInfo?.user_id
  if (!userId) return null
  const { data, error } = await fetchUserDetail({ userId })
  if (error) throw classifyError(error)
  const did = accountDidOf(data)
  if (!did) throw new MessageHubApiError('user profile has no owner DID', 'permission_denied')
  return did
}

/** The logged-in zone username (`user_id` of the account info), or '' when unknown. */
export async function fetchAccountUsername(): Promise<string> {
  const accountInfo = await buckyos.getAccountInfo()
  const userId = accountInfo?.user_id
  return typeof userId === 'string' ? userId.trim() : ''
}

export async function currentSessionToken(): Promise<string | null> {
  const token = rpc().getSessionToken()
  if (token) return token
  const accountInfo = await buckyos.getAccountInfo()
  return accountInfo?.session_token ?? null
}

/** Base URL of the msg-center service (`https://zone/kapi/msg-center`). */
export function msgCenterServiceUrl(): string {
  return buckyos.getZoneServiceURL(MSG_CENTER_SERVICE)
}

/* ── Session projection ── */

export const listSessions = (request: ListSessionsRequest) => call<SessionSummaryPage | null>('msg.list_sessions', request as unknown as Record<string, unknown>).then(page => page ?? {})
export const listSessionMessages = (request: ListSessionRequest) => call<SessionMessagePage | null>('msg.list_session', request as unknown as Record<string, unknown>).then(page => page ?? {})
export const getSessionState = (owner: DID, sessionId: string) => call<OwnerSessionState | null>('msg.get_session_state', { owner, session_id: sessionId })
export const createSession = (input: { owner: DID; peer_did: DID; title?: string; binding?: unknown; session_id?: string; origin?: string; set_default?: boolean; memory_mode?: ConversationMemoryMode }) => call<OwnerSessionState>('msg.create_session', input as unknown as Record<string, unknown>)

function appRpcError(error: unknown): ConversationEmbedErrorCode {
  if (error instanceof MessageHubApiError) {
    if (error.kind === 'permission_denied') return 'denied'
    if (isSignInLapse(error.message.toLowerCase())) return 'login_required'
    if (error.kind === 'not_found') return 'not_found'
    if (error.kind === 'invalid') return 'invalid_params'
  }
  return 'unavailable'
}

type OpenAppSessionResult = { session: OwnerSessionState; created: boolean } | { error: ConversationEmbedErrorCode }

export async function openAppSession(owner: DID, appId: string, target: AppSessionTarget): Promise<OpenAppSessionResult> {
  const params = 'sessionId' in target
    ? { session_id: target.sessionId }
    : { peer_did: target.agentDid, title: target.title, conversation_key: target.conversationKey, memory_mode: target.memoryMode }
  try {
    const result = await call<OpenAppSessionResult>('msg.open_app_session', { owner, app_id: appId, ...params })
    if ('error' in result) return { error: CONVERSATION_EMBED_ERROR_CODES.includes(result.error) ? result.error : 'unavailable' }
    const { session } = result
    if (session.owner !== owner || !session.session_id || !session.registered || session.lifecycle !== 'active' ||
        ('sessionId' in target ? target.sessionId !== session.session_id : session.peer_did !== target.agentDid)) return { error: 'denied' }
    return result
  } catch (error) {
    return { error: appRpcError(error) }
  }
}

interface AppRequestResult {
  request_id?: string
  status?: ConversationEmbedReceipt['status']
  message_id?: string
  error?: ConversationEmbedReceiptError
  retryable?: boolean
}

export async function appRequest(owner: DID, { appId, sessionId, requestId, message }: AppRequest): Promise<ConversationEmbedReceipt> {
  const params = { owner, session_id: sessionId, app_id: appId, request_id: requestId }
  try {
    const { request_id, status, message_id, error, retryable } = message
      ? await call<AppRequestResult>('msg.send_app_request', { ...params, ...message })
      : await call<AppRequestResult>('msg.get_app_request', params)
    if ((request_id !== undefined && request_id !== requestId) || (error && !CONVERSATION_EMBED_RECEIPT_ERRORS.includes(error))) throw Error()
    if (!status && error) return { requestId, sessionId, status: 'failed', error, retryable }
    if (!status || !['accepted', 'not_found', 'failed'].includes(status) || request_id !== requestId || (status === 'accepted' && (typeof message_id !== 'string' || !message_id))) throw Error()
    return { requestId, sessionId, status, messageId: message_id, error, retryable }
  } catch (cause) {
    const error = appRpcError(cause)
    return { requestId, sessionId, status: error === 'unavailable' ? 'unknown' : 'failed', error, retryable: error === 'unavailable' || error === 'login_required' }
  }
}

export const archiveSession = (owner: DID, sessionId: string) => call<OwnerSessionState>('msg.archive_session', { owner, session_id: sessionId })
export const restoreSession = (owner: DID, sessionId: string) => call<OwnerSessionState>('msg.restore_session', { owner, session_id: sessionId })
export const deleteSession = (owner: DID, sessionId: string) => call<OwnerSessionState>('msg.delete_session', { owner, session_id: sessionId })
/** Hides the records the session holds now from the owner; the session itself, its title and UI state stay. */
export const clearSession = (owner: DID, sessionId: string) => call<OwnerSessionState>('msg.clear_session', { owner, session_id: sessionId })

/** The stored default of the owner with an Agent and their conversations with it, most recent first. */
export const listConversations = (owner: DID, peer: DID) => call<Partial<PeerConversations> | null>('msg.list_conversations', { owner, peer_did: peer }).then((result): PeerConversations => ({ ...result, conversations: result?.conversations ?? [] }))
/** The default, chosen or created when none is stored; `native`: a chat of the owner's own when the default is on a channel. */
export const getDefaultSession = (owner: DID, peer: DID, native: boolean) => call<DefaultSession>('msg.get_default_session', { owner, peer_did: peer, ...(native ? { native } : {}) })
export const setDefaultSession = (owner: DID, peer: DID, to: DID, toSession?: string) => call<DefaultSession>('msg.set_default_session', { owner, peer_did: peer, to, ...(toSession !== undefined ? { to_session: toSession } : {}) })

/* ── Records ── */

export const updateRecordState = (recordId: string, newState: RecipientState) => call<MailboxRecord>('msg.update_record_state', { record_id: recordId, new_state: newState })
export const getRecord = (recordId: string, withObject = true) => call<MailboxRecordWithObject | null>('msg.get_record', { record_id: recordId, with_object: withObject })
export const listBoxByTime = (input: { mailbox: string; box_kind: MailboxKind; limit?: number; cursor_sort_key?: number; cursor_record_id?: string; descending?: boolean; with_object?: boolean }) => call<MailboxRecordPage | null>('msg.list_box_by_time', input as unknown as Record<string, unknown>).then(page => page ?? {})

/* ── Send ── */

export async function postSendMessage(msg: ndn.MsgObject, idempotencyKey?: string): Promise<PostSendResult> {
  const request: Record<string, unknown> = { msg }
  if (idempotencyKey) request.idempotency_key = idempotencyKey
  const result = await call<PostSendResult | null>('msg.post_send', request)
  if (!result || typeof result.ok !== 'boolean') throw new MessageHubApiError('post_send returned no result', 'unknown')
  return result
}

/** `msg.collect_attachment`: the attachment's copy in the caller's `collected` bucket. */
export const collectAttachment = (objId: string, contextPath: string) => call<{ bucket_id: string; key: string }>('msg.collect_attachment', { obj_id: objId, context_path: contextPath })
/** `msg.prepare_save_attachment`: hands the attachment (or what `innerPath` names inside a folder attachment) to the caller's own session, to commit into their files. */
export const prepareSaveAttachment = (objId: string, contextPath: string, innerPath?: string) =>
  call<{ obj_id: string; kind: 'file' | 'dir' }>('msg.prepare_save_attachment', { obj_id: objId, context_path: contextPath, ...(innerPath ? { inner_path: innerPath } : {}) })

/* ── UI session state (legacy session-only KV and owner-scoped KV) ── */

export const listUiSessionState = (sessionId: string, owner?: DID) => call<UiSessionStateEntry[] | null>('ui_session.list_state', owner ? { session_id: sessionId, owner } : { session_id: sessionId }).then(list => list ?? [])
export const updateUiSessionState = (sessionId: string, key: string, value: unknown, owner: DID) => call<UiSessionStateEntry>('ui_session.update_state', { session_id: sessionId, key, value, owner })

/* ── Contacts and groups ── */

export const listContacts = (contactMgrOwner?: DID) => call<Contact[] | null>('contact.list_contacts', contactMgrOwner ? { query: {}, contact_mgr_owner: contactMgrOwner } : { query: {} }).then(list => list ?? [])
export const lookupContact = (owner: DID, did: DID) => call<LookupResult>('contact.lookup', { input: did, contact_mgr_owner: owner })
export const getContact = (did: DID, contactMgrOwner?: DID) => call<Contact | null>('contact.get_contact', contactMgrOwner ? { did, contact_mgr_owner: contactMgrOwner } : { did })

/* ── Self-host Group v2 (msg_center/doc/group-v2-backend.md) ── */

/** Shared state of a Group Session (`group.get_shared_state`); text fields are absent when unset. */
export interface GroupSharedState {
  revision: string
  updated_at_ms?: number
  title?: string
  description?: string
  announcement?: string
}

/** A business Hook bound to a Session (`HookBinding`; the host never returns its secret). */
export interface GroupHookBinding {
  point: string
  service: string
  may_grant?: boolean
  on_unavailable?: string
  timeout_ms?: number
  result_ttl_ms?: number
}

/** Display configuration of a group or Session (`DisplayConfig`, EXT-04). */
export interface GroupDisplay {
  announcement?: string | null
  links?: Array<{ title?: string; url?: string }> | null
  files?: Array<{ title?: string; obj_id?: string }> | null
  featured_members?: string[] | null
}

/** An embedded application panel (`PanelDecl`, v2 §7.2); `list_sessions` items carry the effective ones. */
export interface GroupPanelDecl {
  id: string
  title?: string
  entry_url: string
  scope?: 'group' | { sessions: string[] }
}

export interface GroupSessionRules {
  history?: 'all' | 'from_join'
  /** With `from_join`, how many messages from before joining a new participant sees. */
  history_before_join?: number
  receipts?: string
  edit?: { edit_window_ms?: number | null; recall_window_ms?: number | null }
  allow_guests?: boolean
  hooks?: GroupHookBinding[] | null
  panels?: string[] | null
  display?: GroupDisplay | null
}

export interface GroupSessionItem {
  session_id: string | null
  session: string
  shared_state?: Partial<GroupSharedState> | null
  rules?: GroupSessionRules | null
  /** The panels in effect for this Session (scope covers it or its rules name them). */
  panels?: GroupPanelDecl[] | null
  /** The Session's display over the group's. */
  display?: GroupDisplay | null
  lifecycle: string
  revision: string
  has_guests: boolean
  participant_count?: number
}

/** `group.get_config`: the configuration document (`GroupConfiguration`). */
export interface GroupConfig {
  revision: string
  profile?: { name?: unknown; description?: unknown } | null
  default_session?: GroupSessionRules | null
  display?: GroupDisplay | null
  extensions?: { panels?: GroupPanelDecl[] | null } | null
}

export interface GroupInviteLink {
  token: string
  expires_at_ms?: number | null
  max_uses?: number | null
  require_approval: boolean
}

export interface GroupReadMarkers {
  last_read_seq: number
  visibility?: 'hidden'
  count?: number
  readers?: DID[]
}

const key = (idempotencyKey: string) => ({ idempotency_key: idempotencyKey })
const session = (sessionId: string | undefined) => sessionId !== undefined ? { session_id: sessionId } : {}

export const listGroupsByMember = () => call<GroupsByMember | null>('group.list_by_member', {}).then(result => result ?? {})
export const getGroupDoc = (groupDid: DID) => call<GroupDocEnvelope>('group.get_doc', { group_did: groupDid })
export const getGroupConfig = (groupDid: DID) => call<GroupConfig>('group.get_config', { group_did: groupDid })
/** Members of a hosted group plus the owner transfer still waiting for its target (members only; the public doc never carries it). */
export const listGroupMembers = (groupDid: DID) => call<{ items?: GroupMemberRecord[]; pending_owner_transfer?: GroupOwnerTransfer | null } | null>('group.list_members', { group_did: groupDid }).then(result => ({ items: result?.items ?? [], pendingTransfer: result?.pending_owner_transfer ?? null }))
export interface GroupOwnerTransfer { member_did: DID; transfer_id: string; expires_at_ms: number }
export const listGroupSessions = (groupDid: DID) => call<{ items?: GroupSessionItem[] } | null>('group.list_sessions', { group_did: groupDid }).then(result => result?.items ?? [])
/** One participant of a Group Session (`group.list_session_members`); `invited` guests are listed only for callers who may invite guests. */
export interface GroupSessionMemberRecord {
  member_did: DID
  kind: 'group_member' | 'guest'
  role?: GroupMemberRecord['role'] | null
  entity_kind?: string | null
  state: 'included' | 'invited'
}
/** `complete` is false for a guest, or a member the member list is hidden from: only explicit participants and those who posted are listed. */
export const listGroupSessionMembers = (groupDid: DID, sessionId?: string) => call<{ items?: GroupSessionMemberRecord[]; complete?: boolean; revision?: string } | null>('group.list_session_members', { group_did: groupDid, ...session(sessionId) }).then(result => ({ items: result?.items ?? [], complete: result?.complete === true, revision: result?.revision ?? '' }))
/** `allowed: 'hook_dependent'`: a `post` Hook with `may_grant` decides each message; the composer stays enabled. */
export const checkGroupAccess = (groupDid: DID, action: string, sessionId?: string) => call<{ allowed: boolean | 'hook_dependent'; reason?: string | null }>('group.check_access', { group_did: groupDid, action, ...session(sessionId) })
export const createGroup = (input: { idempotency_key: string; group_id?: string; profile: { name: string }; invitations: Array<{ member_did: DID }>; configuration?: { membership: { join_policy: string } }; join_passphrase?: { passphrase: string; expires_at_ms?: number } }) => call<{ group_did: DID; revision: string }>('group.create', input as unknown as Record<string, unknown>)
/** The DID `group.create` would give `group_id` in this Zone, and whether it is still free. */
export const checkGroupId = (groupId: string) => call<{ group_id: string; group_did: DID; available: boolean }>('group.check_id', { group_id: groupId })
/** `patch` is deep-merged into the configuration (`{ profile: { name, description } }` edits the profile). */
export const applyGroupConfig = (groupDid: DID, expectedRevision: string, patch: Record<string, unknown>, idempotencyKey: string) => call<{ revision: string }>('group.apply_config', { group_did: groupDid, expected_revision: expectedRevision, patch, ...key(idempotencyKey) })
export const inviteGroupMember = (groupDid: DID, memberDid: DID, idempotencyKey: string) => call<{ invite_id: string; member_did: DID; expires_at_ms: number; state: 'invited' | 'active' | 'pending_admin_approval' }>('group.invite_member', { group_did: groupDid, member_did: memberDid, ...key(idempotencyKey) })
export const removeGroupMember = (groupDid: DID, memberDid: DID, idempotencyKey: string) => call<unknown>('group.remove_member', { group_did: groupDid, member_did: memberDid, ...key(idempotencyKey) })
export const revokeGroupInvite = (groupDid: DID, memberDid: DID, idempotencyKey: string) => call<{ state: 'revoked' }>('group.revoke_invite', { group_did: groupDid, member_did: memberDid, ...key(idempotencyKey) })
export const approveGroupMember = (groupDid: DID, memberDid: DID, idempotencyKey: string) => call<GroupMemberRecord>('group.approve_member', { group_did: groupDid, member_did: memberDid, ...key(idempotencyKey) })
export const rejectGroupMember = (groupDid: DID, memberDid: DID, idempotencyKey: string) => call<GroupMemberRecord>('group.reject_member', { group_did: groupDid, member_did: memberDid, ...key(idempotencyKey) })
export const updateGroupMemberRole = (groupDid: DID, memberDid: DID, role: 'admin' | 'member', idempotencyKey: string) => call<{ role: string }>('group.update_member_role', { group_did: groupDid, member_did: memberDid, role, ...key(idempotencyKey) })
export const moderateGroupMember = (groupDid: DID, memberDid: DID, patch: { blocked?: boolean; muted_until_ms?: number | null }, idempotencyKey: string) => call<unknown>('group.moderate', { group_did: groupDid, member_did: memberDid, ...patch, ...key(idempotencyKey) })
/** Starts a two-step transfer; the target accepts with `acceptGroupOwnerTransfer`. */
export const transferGroupOwner = (groupDid: DID, memberDid: DID, idempotencyKey: string) => call<{ transfer_id: string; member_did: DID; expires_at_ms: number }>('group.transfer_owner', { group_did: groupDid, member_did: memberDid, ...key(idempotencyKey) })
export const acceptGroupOwnerTransfer = (groupDid: DID, transferId: string) => call<{ owner: DID }>('group.accept_owner_transfer', { group_did: groupDid, transfer_id: transferId })
export const cancelGroupOwnerTransfer = (groupDid: DID, idempotencyKey: string) => call<unknown>('group.cancel_owner_transfer', { group_did: groupDid, ...key(idempotencyKey) })
export const leaveGroup = (groupDid: DID, idempotencyKey: string) => call<unknown>('group.leave', { group_did: groupDid, ...key(idempotencyKey) })
export const deleteGroup = (groupDid: DID, idempotencyKey: string) => call<{ lifecycle: string }>('group.delete', { group_did: groupDid, ...key(idempotencyKey) })
export const createGroupInviteLink = (groupDid: DID, options: { expires_at_ms?: number; max_uses?: number; require_approval?: boolean }, idempotencyKey: string) => call<GroupInviteLink>('group.create_invite_link', { group_did: groupDid, ...options, ...key(idempotencyKey) })
export const revokeGroupInviteLink = (groupDid: DID, token: string, idempotencyKey: string) => call<unknown>('group.revoke_invite_link', { group_did: groupDid, token, ...key(idempotencyKey) })
/** Accepts a direct invitation; `memberDid` only when the viewer accepts on behalf of its agent. */
export const acceptGroupInvitation = (groupDid: DID, invitationId: string, memberDid?: DID) => call<GroupMemberRecord & { sync_pending?: boolean }>('group.accept_invitation', { group_did: groupDid, invitation_id: invitationId, ...(memberDid ? { member_did: memberDid } : {}) })
/** Asks to join (open / request_and_approve policy) or joins through an invite link token. */
export const requestGroupJoin = (groupDid: DID, invite?: string) => call<GroupMemberRecord & { sync_pending?: boolean }>('group.request_join', { group_did: groupDid, ...(invite ? { invite } : {}) })
export const createGroupSession = (groupDid: DID, input: { title?: string; description?: string; idempotency_key: string }) => call<{ group_did: DID; session_id: string; session: string; revision: string }>('group.create_session', { group_did: groupDid, ...input })
export const updateGroupSession = (groupDid: DID, sessionId: string, expectedRevision: string, input: { add_members?: DID[]; membership?: unknown }, idempotencyKey: string) => call<{ revision: string }>('group.update_session', { group_did: groupDid, session_id: sessionId, expected_revision: expectedRevision, ...input, ...key(idempotencyKey) })
export const archiveGroupSession = (groupDid: DID, sessionId: string, expectedRevision: string, idempotencyKey: string) => call<{ revision: string; lifecycle: string }>('group.archive_session', { group_did: groupDid, session_id: sessionId, expected_revision: expectedRevision, ...key(idempotencyKey) })
export const deleteGroupSession = (groupDid: DID, sessionId: string, expectedRevision: string, idempotencyKey: string) => call<{ revision: string; lifecycle: string }>('group.delete_session', { group_did: groupDid, session_id: sessionId, expected_revision: expectedRevision, ...key(idempotencyKey) })
export const removeGroupSessionMember = (groupDid: DID, sessionId: string, memberDid: DID, expectedRevision: string, idempotencyKey: string) => call<{ revision: string }>('group.remove_session_member', { group_did: groupDid, session_id: sessionId, member_did: memberDid, expected_revision: expectedRevision, ...key(idempotencyKey) })
export const leaveGroupSession = (groupDid: DID, sessionId: string, idempotencyKey: string) => call<{ revision: string }>('group.leave_session', { group_did: groupDid, session_id: sessionId, ...key(idempotencyKey) })
export const inviteGroupSessionGuest = (groupDid: DID, sessionId: string, memberDid: DID, idempotencyKey: string) => call<unknown>('group.invite_session_guest', { group_did: groupDid, session_id: sessionId, member_did: memberDid, ...key(idempotencyKey) })
/** With an idempotency key a retry of an accepted invitation returns the original result instead of `not-found`. */
export const acceptGroupSessionInvitation = (groupDid: DID, sessionId: string, idempotencyKey?: string) => call<unknown>('group.accept_session_invitation', { group_did: groupDid, session_id: sessionId, ...(idempotencyKey ? key(idempotencyKey) : {}) })
/** A guest's request through the group's public entry: a new Session from its template with the caller as guest; `request_id` makes it retry-safe. */
export const submitGuestRequest = (groupDid: DID, requestId: string) => call<{ group_did: DID; session_id: string; session: string; revision: string }>('group.submit_guest_request', { group_did: groupDid, request_id: requestId })
/** Public description of the group's Message Hub entry (`EntryDescription`: the resource service's own allowance). */
export const issueGroupShare = (groupDid: DID, requestId: string, recipient: string | null) => {
  const email = recipient?.includes('@') && !recipient.startsWith('did:')
  const audience = recipient === null ? { kind: 'open' } : { kind: 'directed', ...(email ? {} : { did: recipient }) }
  return call<{ url: string }>('group.issue_share', {
    group_did: groupDid, request_id: requestId, audience,
    ...(email ? { recipient_email: { source_id: 'google', email: recipient } } : {}),
  })
}

export const describeGroupEntry = (groupDid: DID) => call<Pick<EntryDescriptor, 'state' | 'resource' | 'methods' | 'expires_at'>>('group.describe_entry', { group_did: groupDid })
/** Message sequence numbers of a session (`seq` ↔ `obj_id`), which read markers are expressed in. */
export const listGroupMessages = (groupDid: DID, sessionId: string | undefined, afterSeq: number, limit: number) => call<{ items?: Array<{ seq: number; obj_id: string; redacted?: boolean }>; next_after_seq?: number; limited?: boolean } | null>('group.list_messages', { group_did: groupDid, ...session(sessionId), after_seq: afterSeq, limit }).then(result => result ?? {})
export const getGroupReadMarkers = (groupDid: DID, sessionId: string | undefined, sessionSeq: number) => call<GroupReadMarkers>('group.get_read_markers', { group_did: groupDid, ...session(sessionId), session_seq: sessionSeq })
export const updateGroupReadMarker = (groupDid: DID, sessionId: string | undefined, lastReadSeq: number) => call<{ last_read_seq: number }>('group.update_read_marker', { group_did: groupDid, ...session(sessionId), last_read_seq: lastReadSeq })
export const getGroupSharedState = (groupDid: DID, sessionId?: string) => call<GroupSharedState>('group.get_shared_state', { group_did: groupDid, ...session(sessionId) })
export const updateGroupSharedState = (groupDid: DID, sessionId: string | undefined, expectedRevision: string, set: Record<string, string>, unset: string[], idempotencyKey: string) => call<GroupSharedState>('group.update_shared_state', { group_did: groupDid, ...session(sessionId), expected_revision: expectedRevision, set, unset, ...key(idempotencyKey) })
export const getGroupMemberState = (groupDid: DID, sessionId?: string) => call<GroupSharedState & { nickname?: string }>('group.get_member_state', { group_did: groupDid, ...session(sessionId) })
export const updateGroupMemberState = (groupDid: DID, sessionId: string | undefined, expectedRevision: string, set: Record<string, string>, unset: string[], idempotencyKey: string) => call<GroupSharedState & { nickname?: string }>('group.update_member_state', { group_did: groupDid, ...session(sessionId), expected_revision: expectedRevision, set, unset, ...key(idempotencyKey) })

/** The host's reason code (`capability-denied`, `invitation-mismatch`, …) carried in an RPC error. */
export function groupErrorReason(error: unknown): string {
  if (isAgentOwnerNotMember(error)) return AGENT_OWNER_NOT_MEMBER
  const reason = groupErrorCode(error)
  if (reason === 'unknown' && error instanceof MessageHubApiError && error.kind === 'unavailable') return 'unavailable'
  return reason
}

/* ── System Notify (`msg_notify.rs`) ── */

/** `NotifyListReq`; only the caller's own notifications are listed. */
export interface NotifyListRequest {
  include_questions?: boolean
  status?: NotifyStatus[]
  kind?: NotifyKind
  category?: NotifyCategory
  agent_did?: DID
  app_id?: string
  session_id?: string
  goal_id?: string
  since_ms?: number
  cursor?: string
  limit?: number
}

export const getNotify = (notifyId: string) => call<NotifyView>('notify.get', { notify_id: notifyId })
export const listNotify = (request: NotifyListRequest) => call<{ items?: NotifyView[]; next_cursor?: string } | null>('notify.list', request as unknown as Record<string, unknown>).then(result => ({ items: result?.items ?? [], next_cursor: result?.next_cursor }))
/** Marks a `notice` read (every record of it). */
export const ackNotify = (notifyId: string) => call<NotifyView>('notify.ack', { notify_id: notifyId })
/** Dismisses a `notice` (archives every record of it). */
export const dismissNotify = (notifyId: string) => call<NotifyView>('notify.dismiss', { notify_id: notifyId })
