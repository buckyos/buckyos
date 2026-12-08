import { z } from 'zod'
import { groupErrorText } from '../../components/conversation/model/groupNotice'
import type { GroupMember, GroupRole, GroupSessionParticipant } from './types'

/** The host's `agent_owner_not_member`: an Agent joins only a group its owner is in. */
export const AGENT_OWNER_NOT_MEMBER = 'agent-owner-not-member'

export const isAgentOwnerNotMember = (error: unknown) => /agent[-_]owner[-_]not[-_]member/.test(error instanceof Error ? error.message : String(error))

/** `groupErrorText` that also explains `agent-owner-not-member`. */
export function groupFailureText(t: Parameters<typeof groupErrorText>[0], error: unknown): string {
  return isAgentOwnerNotMember(error) ? t(`messagehub.groupError.${AGENT_OWNER_NOT_MEMBER}`) : groupErrorText(t, error)
}

export const GROUP_MEMBER_LIMIT = 100
/** `SessionRules.history_before_join` when the stored configuration predates it (the host's default). */
export const DEFAULT_HISTORY_BEFORE_JOIN = 32
/** Largest value the group editor offers; beyond that the whole history (`history: all`) is the better rule. */
export const MAX_HISTORY_BEFORE_JOIN = 10_000
/** A group holds single native identities: people and Agents, never another group or an external account. */
export const GROUP_MEMBER_KINDS: Array<'user' | 'agent'> = ['user', 'agent']

/** The host's rule for the label of a group DID (`validate_zone_child_label`): 1–63 of a–z, 0–9 and '-', not at either end. */
export const GROUP_ID_MAX = 63
export const groupIdSchema = z.string().max(GROUP_ID_MAX).regex(/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/)

/**
 * The short DID a group name suggests: its ASCII letters and digits in lower case, every other run
 * as one '-'. A name with none of them (周末读书会) suggests nothing and the host picks one.
 */
export function suggestGroupId(name: string): string {
  return name.normalize('NFKD').replace(/[\u0300-\u036f]/g, '').toLowerCase()
    .replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '')
    .slice(0, GROUP_ID_MAX).replace(/-+$/, '')
}

/** How someone outside the group gets in: invited by an admin (the default), or with a passphrase the owner hands out. */
export const CREATE_JOIN_POLICIES = ['invite_only', 'passphrase'] as const
export type CreateJoinPolicy = typeof CREATE_JOIN_POLICIES[number]
/** The host's limit (`MAX_JOIN_PASSPHRASE_CHARS`). */
export const MAX_JOIN_PASSPHRASE = 128

export const createGroupSchema = z.object({
  name: z.string().trim().max(64),
  members: z.array(z.string().min(1)).max(GROUP_MEMBER_LIMIT),
  /** The label of the group DID in this Zone; without it the host assigns one. */
  groupId: groupIdSchema.optional(),
  joinPolicy: z.enum(CREATE_JOIN_POLICIES).optional(),
  passphrase: z.string().max(MAX_JOIN_PASSPHRASE).optional(),
  /** Absent: the passphrase does not expire. */
  passphraseExpiresAt: z.number().int().positive().optional(),
})

/** Members that still occupy a slot: invited, waiting for approval or active. */
export const participating = (member: GroupMember) => member.state === 'active' || member.state === 'invited' || member.state === 'pending_admin_approval'

export const inviteBlocked = (member: GroupMember) => member.state === 'active' || member.state === 'pending_admin_approval'

const roleRank: Record<GroupRole, number> = { owner: 0, admin: 1, member: 2 }
const stateRank: Record<string, number> = { active: 0, pending_admin_approval: 1, invited: 2 }

export function sortGroupMembers(members: GroupMember[]): GroupMember[] {
  return [...members].sort((a, b) => (stateRank[a.state] ?? 3) - (stateRank[b.state] ?? 3) || roleRank[a.role] - roleRank[b.role] || a.did.localeCompare(b.did))
}

/** Session participants in display order: owner, admins, members, guests, then pending guest invitations. */
export function sortSessionParticipants(items: GroupSessionParticipant[]): GroupSessionParticipant[] {
  const rank = (item: GroupSessionParticipant) => item.state === 'invited' ? 4 : item.role ? roleRank[item.role] : 3
  return [...items].sort((a, b) => rank(a) - rank(b) || a.did.localeCompare(b.did))
}

/** Name used when the creator leaves the group name empty. */
export function defaultGroupName(memberNames: string[]): string {
  const names = memberNames.filter(Boolean)
  if (names.length === 0) return ''
  const head = names.slice(0, 3).join(', ')
  return names.length > 3 ? `${head} +${names.length - 3}` : head
}

/** Text of an invite link: the group DID plus the token issued by `group.create_invite_link`. */
export function formatInviteLink(groupDid: string, token: string): string {
  return `${groupDid}?invite=${encodeURIComponent(token)}`
}

/** Canonical MailboxAddress of a group session (`<group_did>[/<encoded session id>]`). */
export function groupSessionKey(groupDid: string, sessionId?: string): string {
  if (sessionId === undefined) return groupDid
  const encoded = [...new TextEncoder().encode(sessionId)].map(byte => /[A-Za-z0-9\-_.~:@]/.test(String.fromCharCode(byte)) && byte < 0x80 ? String.fromCharCode(byte) : `%${byte.toString(16).toUpperCase().padStart(2, '0')}`).join('')
  return `${groupDid}/${encoded}`
}

/** Raw `to_session` of a local group session key; undefined for the default session. */
export function groupSessionId(groupDid: string, sessionKey: string): string | undefined {
  if (sessionKey === groupDid || !sessionKey.startsWith(`${groupDid}/`)) return undefined
  return decodeURIComponent(sessionKey.slice(groupDid.length + 1))
}
