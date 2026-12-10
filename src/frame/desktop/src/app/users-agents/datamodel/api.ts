import { fetchCurrentAccount } from '../../../api/account.ts'
import { parseUserType, userTypeCanCreateAgents } from '../../../api/user_type.ts'
import { fetchAppList } from '../../../api/app_mgr.ts'
import {
  callControlPanel,
  fetchAgentList,
  fetchUserDetail,
  fetchUserGroups,
  fetchUserList,
} from '../../../api/user_mgr.ts'
import type { UserContactSettings, UserDetail, UserInfo } from '../../../api/user_mgr.ts'
import { isPrivilegedUserType } from '../../../api/user_type.ts'
import { buckyos } from 'buckyos'
import { usableImageUrl } from '../../../presentation/model.ts'
import {
  mockLocalUsers,
  mockSelf,
} from '../mock/seed'
import type {
  AgentEntity,
  LocalUserEntity,
  MainAgentChoice,
  UserGroupsInfo,
  UsersAgentsSnapshot,
} from './types'
import {
  appListTargetUserIds,
  toAgentEntity,
  toLocalUserEntity,
  toSelfEntity,
  toSocialAccounts,
  toUserGroupsInfo,
  toVisibleLocalUserEntities,
} from './transforms'

interface AccountInfo {
  user_name: string
  user_id: string
  user_type?: string
}

function accountDetail(account: AccountInfo): UserDetail {
  return {
    user_id: account.user_id,
    show_name: account.user_name || account.user_id,
    user_type: account.user_type || '',
    state: 'active',
    res_pool_id: '',
    profile: {
      display_name: account.user_name || account.user_id,
    },
    allow_password_change: false,
  }
}

const APP_LIST_CONCURRENCY = 4

async function forEachWithConcurrency<T>(
  items: readonly T[],
  limit: number,
  worker: (item: T) => Promise<void>,
): Promise<void> {
  let nextIndex = 0
  const runners = Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (nextIndex < items.length) {
      const item = items[nextIndex]
      nextIndex += 1
      await worker(item)
    }
  })
  await Promise.all(runners)
}

interface MainAgentView {
  agent_id: string | null
  did: string | null
  explicit: boolean
}

function toMainAgentChoice(view: MainAgentView): MainAgentChoice {
  return { agentId: view.agent_id ?? null, explicit: Boolean(view.explicit) }
}

/** `user.main_agent.set`; `agentId: null` goes back to the earliest Agent. */
export async function setMainAgent(userId: string, agentId: string | null): Promise<{ data: MainAgentChoice | null; error: unknown }> {
  const { data, error } = await callControlPanel<MainAgentView>('user.main_agent.set', { user_id: userId, agent_id: agentId })
  return { data: data ? toMainAgentChoice(data) : null, error }
}

/** `user.main_agent.get` of one user; null when it cannot be read. */
export async function fetchMainAgent(userId: string): Promise<MainAgentChoice | null> {
  const { data } = await callControlPanel<MainAgentView>('user.main_agent.get', { user_id: userId })
  return data ? toMainAgentChoice(data) : null
}

/** The main Agent of every owner in the list; an owner whose answer fails is left out. */
async function loadMainAgents(agents: AgentEntity[]): Promise<Record<string, MainAgentChoice>> {
  const owners = [...new Set(agents.map((agent) => agent.ownerUserId))]
  const out: Record<string, MainAgentChoice> = {}
  await forEachWithConcurrency(owners, APP_LIST_CONCURRENCY, async (owner) => {
    const choice = await fetchMainAgent(owner)
    if (choice) out[owner] = choice
  })
  return out
}

/** Groups and projection rules are for admins only; anyone else (or a failed read) gets null. */
async function loadUserGroups(viewerIsAdmin: boolean): Promise<UserGroupsInfo | null> {
  if (!viewerIsAdmin) return null
  const { data } = await fetchUserGroups()
  return data ? toUserGroupsInfo(data) : null
}

export async function fetchUsersAgentsSnapshot(): Promise<UsersAgentsSnapshot> {
  const accountInfo = await buckyos.getAccountInfo() as AccountInfo | null
  const selfUserId = accountInfo?.user_id
  const [
    usersResult,
    selfResult,
    agentsResult,
  ] = await Promise.all([
    fetchUserList(),
    fetchUserDetail(selfUserId ? { userId: selfUserId } : {}),
    fetchAgentList(),
  ])
  const viewerType = accountInfo?.user_type || String(selfResult.data?.user_type ?? '')
  const viewerIsAdmin = isPrivilegedUserType(viewerType)
  if (!usersResult.data) throw usersResult.error ?? new Error('user.list failed')
  const userGroups = await loadUserGroups(viewerIsAdmin)

  const targetUserIds = appListTargetUserIds(
    selfUserId,
    viewerType,
    usersResult.data?.users ?? [],
  )
  const appsByUser = new Map<string, NonNullable<Awaited<ReturnType<typeof fetchAppList>>['data']>['apps']>()
  await forEachWithConcurrency(targetUserIds, APP_LIST_CONCURRENCY, async (userId) => {
    const result = await fetchAppList({ userId })
    if (result.data) appsByUser.set(userId, result.data.apps)
  })

  const selfDetail = selfResult.data ?? (accountInfo ? accountDetail(accountInfo) : null)
  const hasCoreData = Boolean(
    selfDetail ||
      usersResult.data ||
      appsByUser.size > 0 ||
      agentsResult.data,
  )
  if (!hasCoreData) {
    throw new Error('users-agents core APIs unavailable')
  }

  const empty = createEmptyUsersAgentsSnapshot()
  const selfApps = selfUserId ? appsByUser.get(selfUserId) ?? [] : []
  const self = toSelfEntity(selfDetail, selfApps, empty.self)
  const now = new Date().toISOString()
  const localUsers = usersResult.data
    ? toVisibleLocalUserEntities(usersResult.data.users, appsByUser, self.id, now, usersResult.data.zone_owner ?? null)
    : []
  const userType = viewerType || String(selfDetail?.user_type ?? '')
  const agents = (agentsResult.data?.agents ?? []).map(toAgentEntity)

  return {
    self,
    agents,
    mainAgents: await loadMainAgents(agents),
    localUsers,
    entityGroups: [],
    canCreateAgents: Boolean(userType) && userTypeCanCreateAgents(userType),
    viewerIsAdmin,
    userGroups,
  }
}

/** The mock keeps its seed people and takes the account facts (type, groups, permissions) from the mock control panel. */
function withAccountFacts(user: LocalUserEntity, listed: UserInfo | undefined, now: string, zoneOwner: string | null): LocalUserEntity {
  if (!listed) return user
  const facts = toLocalUserEntity(listed, [], now, zoneOwner)
  return {
    ...user,
    role: facts.role,
    isZoneOwner: facts.isZoneOwner,
    groups: facts.groups,
    passwordChangeAllowed: facts.passwordChangeAllowed,
    passwordChangeOverride: facts.passwordChangeOverride,
    contactEditAllowed: facts.contactEditAllowed,
    contactEditOverride: facts.contactEditOverride,
    canChangePassword: facts.passwordChangeAllowed && user.status === 'active',
  }
}

/** The mock runtime keeps its seed people and reads Agents and its own identities from the mock control panel. */
export async function fetchMockUsersAgentsSnapshot(): Promise<UsersAgentsSnapshot> {
  const [account, selfResult, agentsResult, usersResult] = await Promise.all([
    fetchCurrentAccount(),
    fetchUserDetail(),
    fetchAgentList(),
    fetchUserList(),
  ])
  const viewerIsAdmin = isPrivilegedUserType(account?.user_type)
  if (!usersResult.data) throw usersResult.error ?? new Error('user.list failed')
  const userGroups = await loadUserGroups(viewerIsAdmin)
  const listed = new Map((usersResult.data?.users ?? []).map((user) => [user.user_id, user]))
  const zoneOwner = usersResult.data.zone_owner ?? null
  const now = new Date().toISOString()
  const base = createMockUsersAgentsSnapshot()
  const contact = (selfResult.data?.local_profile?.private_extra?.system_contact ?? {}) as UserContactSettings
  const profile = (selfResult.data?.profile ?? {}) as Record<string, unknown>
  const avatarUrl = usableImageUrl(profile.avatar)
  const agents = (agentsResult.data?.agents ?? []).map(toAgentEntity)
  return {
    ...base,
    self: {
      ...base.self,
      id: account?.user_id ?? base.self.id,
      role: parseUserType(selfResult.data?.user_type ?? account?.user_type) ?? 'unknown',
      socialAccounts: toSocialAccounts(contact.bindings),
      canChangePassword: selfResult.data?.allow_password_change === true,
      ...(avatarUrl ? { avatarUrl } : {}),
      ...(typeof profile.bio === 'string' ? { bio: profile.bio } : {}),
    },
    agents,
    mainAgents: await loadMainAgents(agents),
    localUsers: toVisibleLocalUserEntities(usersResult.data.users, new Map(), account?.user_id ?? base.self.id, now, zoneOwner)
      .map((user) => {
        const seed = base.localUsers.find((item) => item.id === user.id)
        return seed ? { ...withAccountFacts(seed, listed.get(user.id), now, zoneOwner), status: user.status, isOnline: user.isOnline } : user
      }),
    canCreateAgents: userTypeCanCreateAgents(account?.user_type),
    viewerIsAdmin,
    userGroups,
  }
}

export function createEmptyUsersAgentsSnapshot(): UsersAgentsSnapshot {
  const createdAt = '1970-01-01T00:00:00Z'
  const self: UsersAgentsSnapshot['self'] = {
    id: 'self',
    kind: 'self',
    role: 'unknown',
    displayName: 'Current User',
    socialAccounts: [],
    createdAt,
    info: {},
    settings: {},
    canChangePassword: false,
  }
  return {
    self,
    agents: [],
    mainAgents: {},
    localUsers: [],
    entityGroups: [],
    canCreateAgents: false,
    viewerIsAdmin: false,
    userGroups: null,
  }
}

export function createMockUsersAgentsSnapshot(): UsersAgentsSnapshot {
  return {
    self: structuredClone(mockSelf),
    agents: [],
    mainAgents: {},
    localUsers: structuredClone(mockLocalUsers),
    entityGroups: [],
    canCreateAgents: true,
    viewerIsAdmin: true,
    userGroups: null,
  }
}
