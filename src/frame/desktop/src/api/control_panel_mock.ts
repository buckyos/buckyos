/* ── In-browser control panel for the mock runtime ──
 *
 * Answers the Agent (`agent.*`), own-profile (`user.get`, `user.profile.set`,
 * `user.*_msg_tunnel`), account management (`user.list`, `user.change_type`,
 * `user.set_account_options`), system user group (`user_group.*`) and Zone
 * display (`zone.presentation.*`) calls with the shapes of the Agent init
 * contract §3 and control_panel. State lives in
 * localStorage under MOCK_CONTROL_PANEL_STORAGE_KEY and is re-read on every
 * call, so e2e tests can seed or change it (a partial object is merged over
 * the defaults).
 *
 * Scripted outcomes: an Agent name starting with `fail-runtime` / `fail-start`
 * fails that creation step once; a bot token containing `FAIL` fails the
 * tunnel step once.
 *
 * Hybrid SSO (`auth.*`, `sso.settings.*`, `user.exclusive_invite.*`): `session`
 * says whom the browser speaks for (the account, an External DID or nobody);
 * `sso` holds the Zone switches, share entries, exclusive invite accounts and
 * invites (with their secret, mock only). A DID containing `offline` has an
 * unreachable home Zone; a group DID containing `offline` leaves the invite's
 * Session invitation pending.
 */

import {
  DEFAULT_JUMP_BASE_URL,
  RPCError,
  type AccessDenial,
  type AuthMethod,
  type CurrentIdentity,
  type DenyAdjust,
  type DenyReason,
  type EntryDescriptor,
  type EntryMethod,
  type EntryMethods,
  type EntryResource,
  type EntryService,
  type SessionScope,
} from 'buckyos'
import {
  ASSIGNABLE_USER_TYPES,
  USER_GROUP_ID_PATTERN,
  defaultCanChangePassword,
  defaultCanEditContacts,
  defaultContactProjectionRules,
  isPrivilegedUserType,
  parseUserGroupRef,
  parseUserType,
  type ContactProjectionRule,
} from './user_type.ts'
import type {
  AgentCreateRequest,
  AgentCreateStep,
  AgentEntry,
  AgentNameCheck,
  AgentPermissionMode,
  AgentProfile,
  AgentRuntimeChanges,
  AgentRuntimeInfo,
  AgentRuntimeOffer,
  ExecutorDevice,
  AgentSettings,
  AgentStatus,
  AgentTemplate,
  AgentTemplateBinding,
  UserTunnelBinding,
  UserInviteRecord,
} from './user_mgr.ts'
import type { AppAvailabilityPolicy } from './app_mgr.ts'
import type { ExclusiveInvite, InviteResource, OAuthSource, SsoSettings } from './sso.ts'

export const MOCK_CONTROL_PANEL_STORAGE_KEY = 'buckyos.mock.control-panel.v1'

interface MockAccount {
  user_id: string
  user_name: string
  user_type: string
  did: string
  /** Fields saved through `user.profile.set` (display_name, avatar, bio, …). */
  profile?: Record<string, string>
}

/** Per-account facts of the Zone's users; `null` overrides mean the type default. */
/** A password invitation keeps its link secret here; the real server keeps only its digest. */
type MockUserInvite = UserInviteRecord & { link_secret?: string }

function publicUserInvite(record: MockUserInvite): UserInviteRecord {
  const invite = { ...record }
  delete invite.link_secret
  return invite
}

interface MockZoneUser {
  user_type: string
  state?: string
  show_name?: string
  is_local?: boolean
  allow_password_change?: boolean | null
  allow_contact_edit?: boolean | null
}

interface MockUserGroup {
  group_id: string
  name: string
  description?: string
  updated_by: string
  created_at: number
  updated_at: number
  members: string[]
}

type MockZonePresentation = Partial<Record<'display_name' | 'description' | 'icon', string>>

interface MockAgent {
  agent_id: string
  agent_did: string
  owner_user_id: string
  owner_did: string
  permission_mode: AgentPermissionMode
  name: string
  profile: AgentProfile
  settings: AgentSettings
  bot_token: string | null
  template: AgentTemplateBinding
  install: AgentStatus
  idempotency_key: string
  fail_steps: AgentCreateStep[]
  step_started_at: number
  installed: boolean
}

interface MockExecutorDevice extends ExecutorDevice {
  owner_user_id: string
  profiles: Record<string, { workdir_roots?: string[]; ops?: string[] }>
}

interface MockState {
  intentHandlers?: Record<string, { app: string, path: string }>
  zone: string
  zone_owner: string
  has_sn: boolean
  account: MockAccount
  user_bindings: UserTunnelBinding[]
  user_names: string[]
  host_names: string[]
  templates: AgentTemplate[]
  /** The nodes open to the zone owner's Agents (`host` first). */
  runtime_offers: (AgentRuntimeInfo & Pick<AgentRuntimeOffer, 'aiws_setup'>)[]
  executor_devices?: MockExecutorDevice[]
  /** A node of the zone runs Agent containers (default true). */
  container_available?: boolean
  /** `lite`: BuckyOS Desktop Lite, one Agent and no containers (default full). */
  edition?: 'full' | 'lite'
  runtime_directory_error?: string
  agents: MockAgent[]
  step_ms: number
  zone_presentation?: MockZonePresentation
  /** Keyed by user_id; every name in `user_names` has one. */
  zone_users: Record<string, MockZoneUser>
  user_groups: MockUserGroup[]
  /** Unset until rules are saved; the defaults apply meanwhile. */
  projections?: { rules: ContactProjectionRule[]; updated_by: string; updated_at: number } | null
  /** Whom the browser session speaks for; unset means the account above. */
  session?: MockSession
  login_denial?: Pick<AccessDenial, 'reason' | 'detail'>
  /** Hybrid SSO state; a partial seed is merged over the defaults. */
  sso?: Partial<MockSso>
  user_invites?: Record<string, MockUserInvite>
  /** `apps.app_login.*`: the owner's switch per App instance (EXT-09 / EXT-11). */
  app_logins?: Record<string, { enabled: boolean; updated_by: string; updated_at: number }>
  /** `apps.availability.*`: the owner's policy per App instance; unset is `owner_default`. */
  app_availability?: Record<string, AppAvailabilityPolicy>
  /** `user.did_binding.*`: DIDs of other Zones that sign in as an account. */
  did_bindings?: { did: string; user_id: string; created_by: string; created_at: number }[]
  /** `user.main_agent.set`: the explicit choice per user. */
  main_agents?: Record<string, string>
}

type MockSession =
  | { kind: 'account'; auth_method?: AuthMethod }
  | { kind: 'external'; did: string; show_name: string }
  | { kind: 'anonymous' }

/** Limited accounts made by exclusive invites or self-registration. */
interface MockSsoAccount {
  show_name: string
  password_set: boolean
  state: 'active' | 'disabled'
}

interface MockEntry {
  service: EntryService
  entry_id: string
  state: 'active' | 'unavailable'
  resource?: EntryResource
  methods: EntryMethods
}

type MockInvite = ExclusiveInvite & { secret: string }

interface MockSso {
  settings: SsoSettings
  entries: MockEntry[]
  accounts: Record<string, MockSsoAccount>
  invites: MockInvite[]
  /** Target Zones the signed-in account agreed to (canonical side). */
  consents: string[]
  did_logins?: Record<string, { did: string; redirect_url: string }>
  /** `sso.oauth_source.accounts`: local accounts bound to each login source, by source ID. */
  oauth_accounts?: Record<string, { user_id: string; show_name: string; email: string; state: string }[]>
}

const RESERVED_NAMES = new Set(['root', 'system', 'admin', 'guest', '_', 'www', 'sys', 'homestation'])
const DNS_LABEL = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/

const jarvisTemplate: AgentTemplate = {
  template_id: 'bundled:jarvis.buckyos.bns.did',
  source: 'bundled',
  app_id: 'jarvis.buckyos.bns.did',
  app_did: 'did:bns:jarvis.buckyos',
  name: 'jarvis',
  show_name: 'Jarvis',
  description: 'A personal assistant that helps you manage files, messages and tasks in your Zone.',
  version: '0.7.0',
  icon: null,
  loader: 'opendan',
  is_default: true,
}

function defaultSettings(): AgentSettings {
  return {
    enabled: true,
    auto_start: true,
    allow_other_users: false,
    allow_group: false,
    role_supplement: '',
    template_auto_update: true,
    desktop_entry: null,
    homestation: true,
    auto_share_results: true,
    msg_tunnels: [],
  }
}

function defaultState(): MockState {
  const now = Date.UTC(2026, 3, 1) / 1000
  return {
    zone: 'alice',
    zone_owner: 'alice',
    has_sn: true,
    account: { user_id: 'alice', user_name: 'Alice', user_type: 'admin', did: 'did:bns:alice' },
    user_bindings: [
      { platform: 'email', account_id: 'alice@example.com', display_id: 'alice@example.com', status: 'active' },
    ],
    user_names: ['alice', 'bob', 'carol', 'dave'],
    host_names: ['messagehub', 'files', 'control-panel'],
    templates: [jarvisTemplate],
    runtime_offers: [{
      runtime_id: 'host', kind: 'node', node_id: 'desktop', node_did: 'did:dev:desktop',
      device_type: 'desktop', executor_id: null, name: 'Alice’s computer', computer: 'control', os: 'windows',
      workdir_roots: ['/home/alice'], read_only: false, expires_at_ms: null, run_as: true, closed: false,
    }],
    agents: [
      {
        agent_id: 'assistant.alice',
        agent_did: 'did:bns:assistant.alice',
        owner_user_id: 'alice',
        owner_did: 'did:bns:alice',
        permission_mode: 'read_write',
        name: 'assistant',
        profile: { display_name: 'BuckyOS Assistant', bio: 'Your personal AI assistant on BuckyOS.' },
        settings: { ...defaultSettings(), msg_tunnels: [{ platform: 'telegram', bot_account_id: 'bucky_bot' }] },
        bot_token: null,
        template: { template_id: jarvisTemplate.template_id, source: 'bundled', app_did: jarvisTemplate.app_did, version: '0.7.0', loaded_version: '0.7.0' },
        install: {
          agent_id: 'assistant.alice',
          agent_did: 'did:bns:assistant.alice',
          owner_user_id: 'alice',
          state: 'ready',
          step: 'done',
          tunnel_state: 'bound',
          created_at: now,
          updated_at: now,
        },
        idempotency_key: 'seed-assistant',
        fail_steps: [],
        step_started_at: 0,
        installed: true,
      },
    ],
    step_ms: 700,
    zone_users: {
      alice: { user_type: 'admin' },
      bob: { user_type: 'user' },
      carol: { user_type: 'user', state: 'pending' },
      dave: { user_type: 'limited' },
    },
    user_groups: [],
    projections: null,
  }
}

let memoryState: MockState | null = null

function loadState(): MockState {
  const defaults = defaultState()
  try {
    const raw = window.localStorage.getItem(MOCK_CONTROL_PANEL_STORAGE_KEY)
    if (raw) return { ...defaults, ...(JSON.parse(raw) as Partial<MockState>) }
  } catch {
    // Storage unavailable or corrupted: fall back to the in-memory copy.
  }
  return memoryState ?? defaults
}

function saveState(state: MockState) {
  memoryState = state
  try {
    window.localStorage.setItem(MOCK_CONTROL_PANEL_STORAGE_KEY, JSON.stringify(state))
  } catch {
    // Keep the in-memory copy only.
  }
}

class MockRpcError extends Error {
  constructor(reason: string) {
    super(`RPC call error: Failed due to reason: ${reason}`)
    this.name = 'RPCError'
  }
}

function stringParam(params: Record<string, unknown>, key: string): string {
  const value = params[key]
  if (typeof value !== 'string' || !value.trim()) throw new MockRpcError(`missing param ${key}`)
  return value.trim()
}

function optionalStringParam(params: Record<string, unknown>, key: string): string {
  const value = params[key]
  return typeof value === 'string' ? value.trim() : ''
}

function isLimited(account: MockAccount) {
  return parseUserType(account.user_type) === 'limited'
}

function isAdmin(account: MockAccount) {
  return isPrivilegedUserType(account.user_type)
}

function requireCreator(state: MockState) {
  if (isLimited(state.account)) throw new MockRpcError('limited_user: limited users cannot create agents')
}

function requireAdmin(state: MockState) {
  if (!isAdmin(state.account)) throw new MockRpcError('Admin privileges required')
}

function liveAgents(state: MockState) {
  return state.agents.filter((agent) => agent.install.state !== 'removed')
}

/** `user.main_agent.get`: the explicit choice while it counts, else the earliest read-and-write Agent. */
function mainAgentOf(state: MockState, userId: string): { agent_id: string | null; did: string | null; explicit: boolean } {
  const own = state.agents.filter((agent) => agent.owner_user_id === userId && agent.install.state !== 'failed' && agent.install.state !== 'removed')
  const chosen = own.find((agent) => agent.agent_id === state.main_agents?.[userId])
  if (chosen) return { agent_id: chosen.agent_id, did: chosen.agent_did, explicit: true }
  const first = own
    .filter((agent) => agent.permission_mode === 'read_write')
    .sort((a, b) => a.install.created_at - b.install.created_at || a.agent_id.localeCompare(b.agent_id))[0]
  return first ? { agent_id: first.agent_id, did: first.agent_did, explicit: false } : { agent_id: null, did: null, explicit: false }
}

function mainAgentUser(state: MockState, params: Record<string, unknown>) {
  const userId = typeof params.user_id === 'string' && params.user_id.trim() ? params.user_id.trim() : state.account.user_id
  if (userId !== state.account.user_id && !isAdmin(state.account)) throw new MockRpcError(`NoPermission: ${state.account.user_id} may not use the main Agent of ${userId}`)
  return userId
}

function nameTaken(state: MockState, name: string): 'reserved' | 'user_exists' | 'agent_exists' | 'host_taken' | null {
  if (RESERVED_NAMES.has(name)) return 'reserved'
  if (state.user_names.includes(name)) return 'user_exists'
  if (liveAgents(state).some((agent) => agent.name === name)) return 'agent_exists'
  if (state.host_names.includes(name)) return 'host_taken'
  return null
}

const reasonMessages = {
  invalid: 'Use 1-63 lowercase letters, digits or hyphens; it cannot start or end with a hyphen.',
  reserved: 'This name is reserved by the system.',
  user_exists: 'A user already uses this name.',
  agent_exists: 'An Agent already uses this name.',
  host_taken: 'An app already uses this name as its host name.',
}

function checkName(state: MockState, rawName: string): AgentNameCheck {
  const name = rawName.trim()
  const agentId = `${name}.${state.zone}`
  const base = { name, agent_id: agentId, agent_did: `did:bns:${agentId}` }
  if (!DNS_LABEL.test(name)) {
    return { ...base, available: false, reason: 'invalid', message: reasonMessages.invalid }
  }
  const reason = nameTaken(state, name)
  if (!reason) return { ...base, available: true }
  const owner = state.account.user_id
  let suggestion: string | undefined
  for (let index = 1; index < 50 && !suggestion; index += 1) {
    const candidate = index === 1 ? `${owner}-${name}` : `${owner}-${name}-${index}`
    if (DNS_LABEL.test(candidate) && !nameTaken(state, candidate)) suggestion = candidate
  }
  return { ...base, available: false, reason, message: reasonMessages[reason], ...(suggestion ? { suggestion } : {}) }
}

function nextStep(agent: MockAgent): AgentCreateStep {
  switch (agent.install.step) {
    case 'runtime':
      return 'bind'
    case 'bind':
      return agent.bot_token ? 'tunnel' : 'start'
    case 'tunnel':
      return 'start'
    default:
      return 'done'
  }
}

const failureCodes: Record<AgentCreateStep, string> = {
  runtime: 'app_install_failed',
  bind: 'bind_failed',
  tunnel: 'telegram_bot_invalid',
  start: 'start_timeout',
  done: '',
}

const failureMessages: Record<AgentCreateStep, string> = {
  runtime: 'The Agent App could not be installed: image pull timed out.',
  bind: 'The Agent identity could not be bound to its App.',
  tunnel: 'Telegram rejected the bot token (401 Unauthorized).',
  start: 'The Agent did not report ready within 5 minutes.',
  done: '',
}

function advance(state: MockState, agent: MockAgent, now: number) {
  while (agent.install.state === 'provisioning' || agent.install.state === 'bound') {
    const step = agent.install.step
    const duration = step === 'runtime' ? state.step_ms * 2 : state.step_ms
    const elapsed = now - agent.step_started_at
    if (step === 'runtime') {
      agent.install.runtime_task_id = `task-${agent.name}`
      agent.install.runtime_progress = {
        phase: 'install',
        percent: Math.min(99, Math.round((elapsed / duration) * 100)),
        message: 'Installing the Agent App',
      }
    }
    if (elapsed < duration) return
    agent.install.updated_at = Math.floor(now / 1000)
    if (agent.fail_steps.includes(step)) {
      agent.fail_steps = agent.fail_steps.filter((item) => item !== step)
      agent.install.state = 'failed'
      agent.install.last_error = { step, code: failureCodes[step], message: failureMessages[step], retryable: true }
      if (step === 'tunnel') agent.install.tunnel_state = 'failed'
      return
    }
    agent.step_started_at += duration
    if (step === 'runtime') {
      agent.installed = true
      agent.install.runtime_progress = { phase: 'install', percent: 100, message: 'Installed' }
    }
    if (step === 'tunnel') agent.install.tunnel_state = 'bound'
    const next = nextStep(agent)
    agent.install.step = next
    if (step === 'bind') agent.install.state = 'bound'
    if (next === 'done') agent.install.state = 'ready'
  }
}

function advanceAll(state: MockState) {
  const now = Date.now()
  for (const agent of state.agents) advance(state, agent, now)
}

function agentSlotHolder(state: MockState): MockAgent | undefined {
  return state.agents.find((agent) => agent.install.state !== 'removed')
}

function visibleAgents(state: MockState) {
  return liveAgents(state).filter((agent) => isAdmin(state.account) || agent.owner_user_id === state.account.user_id)
}

function findAgent(state: MockState, agentId: string) {
  const agent = visibleAgents(state).find((item) => item.agent_id === agentId)
  if (!agent) throw new MockRpcError(`agent_not_found: ${agentId}`)
  return agent
}

function effectiveDefaultRuntime(agent: MockAgent) {
  const configured = agent.settings.configured_default_runtime_id
  return configured && agent.settings.runtimes?.[configured]?.enabled ? configured : 'container'
}

/** The runtimes `owner` may assign: the nodes (zone owner only), then the devices the owner issued. */
function runtimeOffers(state: MockState, owner: string): AgentRuntimeInfo[] {
  const devices = (state.executor_devices ?? []).filter((device) => device.owner_user_id === owner).map((device): AgentRuntimeInfo => {
    const profile = Object.values(device.profiles)[0] ?? {}
    const ops = profile.ops ?? []
    return {
      runtime_id: `exec-${device.executor_id}`, kind: 'executor', node_id: '', node_did: '', device_type: '',
      executor_id: device.executor_id, name: device.name,
      computer: ops.includes('computer_act') ? 'control' : ops.includes('computer_observe') ? 'observe' : 'none',
      workdir_roots: profile.workdir_roots ?? [],
      read_only: !ops.some((op) => ['exec', 'write', 'edit'].includes(op)),
      expires_at_ms: device.expires_at_ms, run_as: false,
      closed: !device.enabled || (device.expires_at_ms !== null && device.expires_at_ms <= Date.now()),
      os: '',
    }
  })
  return [...(owner === state.zone_owner ? state.runtime_offers : []), ...devices]
}

function isRuntimeTarget(offer: AgentRuntimeInfo, target: NonNullable<AgentSettings['runtimes']>[string]['target']) {
  return target.kind === 'executor' ? offer.executor_id === target.executor_id : !offer.executor_id && offer.node_id === target.node_id
}

/** The Agent of `owner`, other than `except`, that has the device switched on. */
function deviceUser(state: MockState, owner: string, executorId: string, except?: MockAgent) {
  return state.agents.find((agent) => agent !== except && agent.owner_user_id === owner
    && Object.values(agent.settings.runtimes ?? {}).some((runtime) => runtime.enabled && runtime.target.kind === 'executor' && runtime.target.executor_id === executorId))
}

function applyRuntimeChanges(state: MockState, agent: MockAgent, changes: unknown, defaultRuntimeId: unknown) {
  const runtimes = { ...(agent.settings.runtimes ?? {}) }
  if (changes !== undefined && changes !== null) {
    if (typeof changes !== 'object' || Array.isArray(changes)) throw new MockRpcError('invalid_runtimes: runtimes must be an object')
    const offers = runtimeOffers(state, agent.owner_user_id)
    for (const [id, change] of Object.entries(changes as AgentRuntimeChanges)) {
      if (change === null) {
        delete runtimes[id]
        continue
      }
      if (typeof change !== 'object' || typeof change.enabled !== 'boolean' || Object.keys(change).some((key) => key !== 'enabled')) {
        throw new MockRpcError(`invalid_runtimes: runtime \`${id}\` takes \`enabled\` only`)
      }
      const offer = offers.find((item) => (runtimes[id] ? isRuntimeTarget(item, runtimes[id].target) : item.runtime_id === id))
      if (!offer || (offer.closed && change.enabled)) throw new MockRpcError(`runtime_not_offered: ${id} is not open to this owner`)
      const user = change.enabled && offer.executor_id ? deviceUser(state, agent.owner_user_id, offer.executor_id, agent) : undefined
      if (user) throw new MockRpcError(`runtime_in_use: device ${offer.name} is in use by Agent ${user.agent_id}`)
      runtimes[id] = {
        enabled: change.enabled,
        target: offer.executor_id
          ? { kind: 'executor', executor_id: offer.executor_id }
          : { kind: 'node', node_id: offer.node_id ?? '', node_did: offer.node_did ?? '' },
      }
    }
  }
  agent.settings.runtimes = runtimes
  if (defaultRuntimeId !== undefined) {
    const id = defaultRuntimeId === null || defaultRuntimeId === 'container' ? null : String(defaultRuntimeId)
    if (id && !runtimes[id]) throw new MockRpcError(`invalid_runtimes: default runtime \`${id}\` is not assigned to this Agent`)
    agent.settings.configured_default_runtime_id = id
  }
  agent.settings.default_runtime_id = effectiveDefaultRuntime(agent)
}

function unassignDevice(state: MockState, executorId: string): string[] {
  const changed: string[] = []
  for (const agent of state.agents) {
    const ids = Object.entries(agent.settings.runtimes ?? {})
      .filter(([, runtime]) => runtime.target.kind === 'executor' && runtime.target.executor_id === executorId)
      .map(([id]) => id)
    if (ids.length === 0) continue
    applyRuntimeChanges(state, agent, Object.fromEntries(ids.map((id) => [id, null])), undefined)
    if (agent.settings.configured_default_runtime_id && ids.includes(agent.settings.configured_default_runtime_id)) {
      applyRuntimeChanges(state, agent, undefined, null)
    }
    changed.push(agent.agent_id)
  }
  return changed
}

function handleExecutorDevice(state: MockState, method: string, params: Record<string, unknown>): unknown {
  requireAdmin(state)
  const owner = state.account.user_id
  const devices = state.executor_devices ?? (state.executor_devices = [])
  if (method === 'executor.device.list') {
    return { devices: devices.filter((device) => device.owner_user_id === owner).map((device) => ({ device, online: null })) }
  }
  const issued = (device: MockExecutorDevice) => {
    const access_url = `wss://${state.zone}.web3.buckyos.ai/kapi/control-panel/executor/manage?executor_id=${device.executor_id}#mock-credential-for-desktop-preview-only`
    return {
      device,
      access_url,
      start_command: `printf '%s\\n' '${access_url}' | ./buckyos_agent_daemon run --url-stdin`,
      windows_start_command: `'${access_url}' | .\\buckyos_agent_daemon.exe run --url-stdin`,
    }
  }
  if (method === 'executor.device.create') {
    const profiles = Object.fromEntries(Object.entries((params.profiles ?? {}) as MockExecutorDevice['profiles']).map(([id, profile]) => [id, {
      workdir_roots: profile.workdir_roots, ops: profile.ops,
    }]))
    if (Object.keys(profiles).length === 0) throw new MockRpcError('profiles are required')
    const device: MockExecutorDevice = {
      executor_id: crypto.randomUUID(), name: stringParam(params, 'name'), owner_user_id: owner, enabled: true,
      expires_at_ms: typeof params.expires_at_ms === 'number' ? params.expires_at_ms : null, profiles,
    }
    devices.push(device)
    return issued(device)
  }
  const id = stringParam(params, 'executor_id')
  const device = devices.find((item) => item.executor_id === id && item.owner_user_id === owner)
  if (!device) throw new MockRpcError(`device '${id}' not found`)
  if (method === 'executor.device.issue') {
    device.enabled = true
    device.expires_at_ms = typeof params.expires_at_ms === 'number' ? params.expires_at_ms : null
    return issued(device)
  }
  const unassigned = unassignDevice(state, id)
  if (method === 'executor.device.delete') state.executor_devices = devices.filter((item) => item !== device)
  else device.enabled = false
  return { unassigned }
}

function displayName(agent: MockAgent) {
  return agent.profile.display_name?.trim() || agent.name
}

function toEntry(state: MockState, agent: MockAgent): AgentEntry {
  const hostName = agent.owner_user_id === state.zone_owner ? agent.name : `${agent.name}-${agent.owner_user_id}`
  return {
    agent_id: agent.agent_id,
    agent_did: agent.agent_did,
    owner_user_id: agent.owner_user_id,
    owner_did: agent.owner_did,
    permission_mode: agent.permission_mode,
    name: agent.name,
    display_name: displayName(agent),
    profile: { ...agent.profile },
    settings: {
      ...agent.settings,
      msg_tunnels: agent.settings.msg_tunnels.map((tunnel) => ({ ...tunnel })),
      runtimes: agent.settings.runtimes ?? {},
      default_runtime_id: effectiveDefaultRuntime(agent),
      configured_default_runtime_id: agent.settings.configured_default_runtime_id ?? null,
    },
    install: { ...agent.install },
    template: templateBinding(state, agent),
    runtime: agent.installed
      ? {
        app_instance_id: `${agent.agent_id}@${agent.owner_user_id}`,
        app_host_name: hostName,
        has_web: true,
        state: agent.install.state === 'ready' ? 'running' : 'new',
      }
      : null,
  }
}

function templateBinding(state: MockState, agent: MockAgent) {
  const latest = state.templates.find((template) => template.template_id === agent.template.template_id)
  return {
    ...agent.template,
    latest_version: latest?.version ?? null,
    update_available: !!latest && latest.version !== agent.template.version,
  }
}

/** `agent.list_templates`: each template with the caller's Agents built from it (U7). */
function templatesWithUsers(state: MockState) {
  return state.templates.map((template) => {
    const used_by = liveAgents(state)
      .filter((agent) => agent.owner_user_id === state.account.user_id && agent.template.template_id === template.template_id)
      .map((agent) => ({
        agent_id: agent.agent_id,
        display_name: displayName(agent),
        version: agent.template.version,
        follows_template: agent.settings.template_auto_update,
        update_available: agent.template.version !== template.version,
      }))
    return { ...template, used_by, deletable: template.source === 'installed' && used_by.length === 0 }
  })
}

/** `agent.template.update_plan`: a fixed summary of what the move changes (XA6). */
function templateUpdatePlan(state: MockState, params: Record<string, unknown>) {
  const agent = findAgent(state, stringParam(params, 'agent_id'))
  const templateId = typeof params.template_id === 'string' && params.template_id ? params.template_id : agent.template.template_id
  const template = state.templates.find((item) => item.template_id === templateId)
  if (!template) throw new MockRpcError(`template_not_found: ${templateId}`)
  const satisfied = template.template_id === agent.template.template_id && template.version === agent.template.version
  return {
    agent_id: agent.agent_id,
    from: { template_id: agent.template.template_id, version: agent.template.version, app_doc_object_id: `appdoc:${agent.template.version}` },
    to: { template_id: template.template_id, source: template.source, version: template.version, app_doc_object_id: `appdoc:${template.version}` },
    satisfied,
    changes: satisfied
      ? { available: false, reason: 'satisfied' }
      : {
        available: true,
        added: [{ path: 'cmd_skills/release_notes/SKILL.md' }],
        updated: [{ path: 'behaviors/chat_route.toml' }, { path: 'agent.toml', kept_keys: ['runtime.language'] }],
        kept: [{ path: 'role.md', reason: 'modified' }],
        removed: [{ path: 'cmd_skills/legacy/SKILL.md' }],
        unchanged: 120,
      },
    plan_digest: `agenttplupdate:${agent.agent_id}:${agent.template.version}:${template.template_id}:${template.version}`,
  }
}

/** `user.did_binding.add` / `user.create { bound_did }`: a DID of another Zone, a bare host meaning `did:web:<host>`. */
function bindableDid(state: MockState, raw: string): string {
  const text = raw.trim()
  const did = text.startsWith('did:') ? text : `did:web:${text.toLowerCase()}`
  if (!/^did:[a-z0-9]+:[A-Za-z0-9.%:_-]+$/.test(did) || did.includes('*')) throw new MockRpcError(`ParseRequestError: \`${raw}\` is not a DID`)
  if (did.endsWith(`:${state.zone}`) || did === state.account.did) throw new MockRpcError('ParseRequestError: the DID belongs to this Zone')
  if ((state.did_bindings ?? []).some((binding) => binding.did === did)) throw new MockRpcError(`NoPermission: ${did} is already bound to an account`)
  return did
}

function zoneUser(state: MockState, userId: string): MockZoneUser {
  const user = state.zone_users[userId]
  if (!user) throw new MockRpcError(`User '${userId}' not found`)
  return user
}

function groupsOf(state: MockState, userId: string) {
  return state.user_groups.filter((group) => group.members.includes(userId)).map((group) => group.group_id).sort()
}

function effectiveOptions(user: MockZoneUser) {
  return {
    allow_password_change: user.allow_password_change ?? defaultCanChangePassword(user.user_type),
    allow_contact_edit: user.allow_contact_edit ?? defaultCanEditContacts(user.user_type),
  }
}

function userDetail(state: MockState, userId = state.account.user_id) {
  if (userId !== state.account.user_id) {
    requireAdmin(state)
    const user = zoneUser(state, userId)
    const profile = { did: `did:bns:${userId}.${state.zone}`, display_name: user.show_name ?? userId }
    return {
      user_id: userId,
      show_name: profile.display_name,
      user_type: user.user_type,
      state: user.state ?? 'active',
      res_pool_id: 'default',
      is_local: user.is_local ?? false,
      groups: groupsOf(state, userId),
      ...effectiveOptions(user),
      profile,
      local_profile: { ...profile, private_extra: { system_contact: { did: profile.did, bindings: [] } } },
    }
  }
  const { account } = state
  const contact = { did: account.did, bindings: state.user_bindings.map((binding) => ({ ...binding })) }
  const profile = { did: account.did, display_name: account.user_name, ...account.profile }
  const facts = state.zone_users[account.user_id] ?? { user_type: account.user_type }
  return {
    user_id: account.user_id,
    show_name: profile.display_name,
    user_type: account.user_type,
    state: facts.state ?? 'active',
    res_pool_id: 'default',
    is_local: false,
    groups: groupsOf(state, account.user_id),
    ...effectiveOptions({ ...facts, user_type: account.user_type }),
    profile,
    local_profile: {
      ...profile,
      private_extra: { system_contact: contact },
    },
  }
}

function userList(state: MockState, includeDeleted = false) {
  const users = state.user_names
    .filter((userId) => state.zone_users[userId])
    .filter((userId) => includeDeleted || state.zone_users[userId].state !== 'deleted')
    .map((userId) => {
      const user = zoneUser(state, userId)
      const effective = effectiveOptions(user)
      return {
        user_id: userId,
        show_name: userId === state.account.user_id ? state.account.user_name : user.show_name ?? userId,
        user_type: user.user_type,
        state: user.state ?? 'active',
        is_local: user.is_local ?? false,
        groups: groupsOf(state, userId),
        allow_password_change: user.allow_password_change ?? null,
        allow_contact_edit: user.allow_contact_edit ?? null,
        can_change_password: effective.allow_password_change && (user.state ?? 'active') === 'active',
        can_edit_contacts: effective.allow_contact_edit && (user.state ?? 'active') === 'active',
      }
    })
  return { total: users.length, users, zone_owner: state.zone_owner }
}

function optionParam(params: Record<string, unknown>, key: string): boolean | null | undefined {
  if (!(key in params)) return undefined
  const value = params[key]
  if (value === null || typeof value === 'boolean') return value
  throw new MockRpcError(`${key} must be a boolean or null`)
}

function stringListParam(params: Record<string, unknown>, key: string): string[] {
  const value = params[key]
  if (value === undefined) return []
  if (!Array.isArray(value) || value.some((item) => typeof item !== 'string')) throw new MockRpcError(`${key} must be a list of strings`)
  return value as string[]
}

function projections(state: MockState) {
  if (!state.projections) return { rules: defaultContactProjectionRules(), is_default: true, updated_by: '', updated_at: 0 }
  return { rules: state.projections.rules.map((rule) => ({ ...rule })), is_default: false, updated_by: state.projections.updated_by, updated_at: state.projections.updated_at }
}

function groupView(group: MockUserGroup) {
  return { ...group, members: [...group.members].sort() }
}

function findGroup(state: MockState, params: Record<string, unknown>) {
  const groupId = stringParam(params, 'group_id')
  const group = state.user_groups.find((item) => item.group_id === groupId)
  if (!group) throw new MockRpcError(`user group '${groupId}' not found`)
  return group
}

function validRules(state: MockState, raw: unknown): ContactProjectionRule[] {
  if (!Array.isArray(raw)) throw new MockRpcError('rules must be a list')
  const seen = new Set<string>()
  return raw.map((item) => {
    const rule = item as Partial<ContactProjectionRule>
    for (const ref of [rule.source, rule.target]) {
      const parsed = typeof ref === 'string' ? parseUserGroupRef(ref) : null
      if (!parsed) throw new MockRpcError(`invalid user group reference \`${String(ref)}\``)
      if (parsed.kind === 'group' && !state.user_groups.some((group) => group.group_id === parsed.groupId)) {
        throw new MockRpcError(`projection rule refers to undefined group \`${ref}\``)
      }
    }
    const key = `${rule.source}->${rule.target}`
    if (seen.has(key)) throw new MockRpcError(`duplicate projection rule ${rule.source} -> ${rule.target}`)
    seen.add(key)
    return { source: rule.source as string, target: rule.target as string }
  })
}

function handleUserGroup(state: MockState, method: string, params: Record<string, unknown>): unknown {
  requireAdmin(state)
  const now = Math.floor(Date.now() / 1000)
  switch (method) {
    case 'user_group.list':
      return { groups: state.user_groups.map(groupView), projections: projections(state) }
    case 'user_group.create': {
      const groupId = stringParam(params, 'group_id')
      if (!USER_GROUP_ID_PATTERN.test(groupId)) throw new MockRpcError(`invalid user group id \`${groupId}\``)
      if (state.user_groups.some((group) => group.group_id === groupId)) throw new MockRpcError(`user group '${groupId}' already exists`)
      const group: MockUserGroup = {
        group_id: groupId,
        name: stringParam(params, 'name'),
        ...(typeof params.description === 'string' && params.description.trim() ? { description: params.description.trim() } : {}),
        updated_by: state.account.user_id,
        created_at: now,
        updated_at: now,
        members: [],
      }
      state.user_groups.push(group)
      return { ok: true, group: groupView(group) }
    }
    case 'user_group.update': {
      const group = findGroup(state, params)
      if (typeof params.name === 'string') group.name = stringParam(params, 'name')
      if (typeof params.description === 'string') {
        if (params.description.trim()) group.description = params.description.trim()
        else delete group.description
      }
      group.updated_by = state.account.user_id
      group.updated_at = now
      return { ok: true, group: groupView(group) }
    }
    case 'user_group.delete': {
      const group = findGroup(state, params)
      const ref = `group:${group.group_id}`
      state.user_groups = state.user_groups.filter((item) => item !== group)
      let removedRules = 0
      if (state.projections) {
        const kept = state.projections.rules.filter((rule) => rule.source !== ref && rule.target !== ref)
        removedRules = state.projections.rules.length - kept.length
        state.projections = { ...state.projections, rules: kept }
      }
      return { ok: true, group_id: group.group_id, removed_members: group.members.length, removed_rules: removedRules }
    }
    case 'user_group.set_members': {
      const group = findGroup(state, params)
      const add = stringListParam(params, 'add')
      const remove = stringListParam(params, 'remove')
      for (const userId of add) {
        if (zoneUser(state, userId).user_type === 'root') throw new MockRpcError('the owner record cannot join user groups')
      }
      const members = new Set(group.members)
      for (const userId of add) members.add(userId)
      for (const userId of remove) members.delete(userId)
      group.members = [...members].sort()
      group.updated_at = now
      return { ok: true, group_id: group.group_id, members: [...group.members] }
    }
    case 'user_group.set_projections':
      state.projections = { rules: validRules(state, params.rules), updated_by: state.account.user_id, updated_at: now }
      return { ok: true, projections: projections(state) }
    case 'user_group.reset_projections':
      state.projections = null
      return { ok: true, projections: projections(state) }
    default:
      throw new MockRpcError(`Unknown method: ${method}`)
  }
}

const PROFILE_TEXT_FIELDS = ['display_name', 'avatar', 'bio', 'title', 'location', 'organization', 'website', 'email', 'phone'] as const

/** A field left out is kept; null or a blank string clears it. */
function applyTextPatch(target: Record<string, string>, params: Record<string, unknown>, keys: readonly string[]) {
  for (const key of keys) {
    if (!(key in params)) continue
    const value = params[key]
    if (value !== null && typeof value !== 'string') throw new MockRpcError(`${key} must be a string or null`)
    const text = value?.trim()
    if (text) target[key] = text
    else delete target[key]
  }
}

function zonePresentation(state: MockState) {
  return {
    zone_did: `did:bns:${state.zone}`,
    hostname: `${state.zone}.web3.buckyos.ai`,
    settings: { ...state.zone_presentation },
    document: {},
  }
}

function createAgent(state: MockState, params: Record<string, unknown>) {
  requireCreator(state)
  const request = params as unknown as AgentCreateRequest
  const permissionMode = request.permission_mode ?? 'read_write'
  if (permissionMode !== 'read_write' && permissionMode !== 'read_only') {
    throw new MockRpcError('invalid_permission_mode: expected read_write or read_only')
  }
  const existing = state.agents.find((agent) => agent.idempotency_key === request.idempotency_key && agent.install.state !== 'removed')
  if (existing) {
    return { agent_id: existing.agent_id, agent_did: existing.agent_did, status: { ...existing.install } }
  }
  if (request.allow_other_users) throw new MockRpcError('sharing_unsupported: sharing an Agent with other users is not available yet')
  if (permissionMode === 'read_only' && mainAgentOf(state, state.account.user_id).agent_id === null) {
    throw new MockRpcError('main_agent_read_only: the first Agent becomes the main Agent and must read and write')
  }
  const check = checkName(state, String(request.name ?? ''))
  if (!check.available) {
    if (check.reason === 'invalid') throw new MockRpcError(`invalid_name: ${check.message ?? ''}`)
    throw new MockRpcError(`name_conflict: ${check.message ?? ''}`)
  }
  const template = state.templates.find((item) => item.template_id === request.template_id)
  if (!template) throw new MockRpcError(`template_not_found: ${request.template_id}`)
  if (request.msg_tunnel && !/^\d+:[A-Za-z0-9_-]{30,}$/.test(request.msg_tunnel.bot_token)) {
    throw new MockRpcError('invalid_bot_token: the token does not look like a Telegram bot token')
  }
  if (request.msg_tunnel && !state.user_bindings.some((binding) => binding.platform === request.msg_tunnel?.platform)) {
    throw new MockRpcError('owner_identity_missing: add your Telegram account to your profile first')
  }
  const now = Date.now()
  const name = check.name
  const failSteps: AgentCreateStep[] = []
  if (name.startsWith('fail-runtime')) failSteps.push('runtime')
  if (name.startsWith('fail-start')) failSteps.push('start')
  if (request.msg_tunnel?.bot_token.includes('FAIL')) failSteps.push('tunnel')
  const agent: MockAgent = {
    agent_id: check.agent_id,
    agent_did: check.agent_did,
    owner_user_id: state.account.user_id,
    owner_did: state.account.did,
    permission_mode: permissionMode,
    name,
    profile: {
      ...(request.profile.display_name?.trim() ? { display_name: request.profile.display_name.trim() } : {}),
      ...(request.profile.avatar ? { avatar: request.profile.avatar } : {}),
      ...(request.profile.bio?.trim() ? { bio: request.profile.bio.trim() } : {}),
    },
    settings: {
      ...defaultSettings(),
      allow_group: request.allow_group !== false,
      homestation: request.homestation !== false,
      auto_share_results: request.auto_share_results !== false,
      role_supplement: request.role_supplement ?? '',
      template_auto_update: request.template_auto_update !== false,
      desktop_entry: request.desktop_entry ?? null,
      msg_tunnels: request.msg_tunnel ? [{ platform: request.msg_tunnel.platform, bot_account_id: null }] : [],
    },
    bot_token: request.msg_tunnel?.bot_token ?? null,
    template: { template_id: template.template_id, source: template.source, app_did: template.app_did, version: template.version, loaded_version: null },
    install: {
      agent_id: check.agent_id,
      agent_did: check.agent_did,
      owner_user_id: state.account.user_id,
      state: 'provisioning',
      step: 'runtime',
      tunnel_state: request.msg_tunnel ? 'pending' : 'none',
      created_at: Math.floor(now / 1000),
      updated_at: Math.floor(now / 1000),
    },
    idempotency_key: request.idempotency_key,
    fail_steps: failSteps,
    step_started_at: now,
    installed: false,
  }
  const requested = request.runtimes ?? {}
  const offers = runtimeOffers(state, state.account.user_id)
  const host = offers.find((offer) => offer.runtime_id === 'host' && !offer.closed)
  const changes: AgentRuntimeChanges = Object.fromEntries(Object.entries(requested).filter(([, change]) => change !== null))
  if (host && !('host' in requested) && (host.os !== 'linux' || state.container_available === false)) changes.host = { enabled: true }
  applyRuntimeChanges(state, agent, changes, request.default_runtime_id ?? (changes.host?.enabled ? 'host' : null))
  if (agent.settings.default_runtime_id === 'container' && state.container_available === false) {
    throw new MockRpcError('container_unavailable: no node of this zone runs Agent containers')
  }
  state.agents.push(agent)
  return { agent_id: agent.agent_id, agent_did: agent.agent_did, status: { ...agent.install } }
}

function retryCreate(state: MockState, params: Record<string, unknown>) {
  const agent = findAgent(state, stringParam(params, 'agent_id'))
  if (agent.install.state !== 'failed' || !agent.install.last_error) throw new MockRpcError('not_failed: nothing to retry')
  const step = agent.install.last_error.step
  agent.install.last_error = null
  agent.step_started_at = Date.now()
  if (step === 'tunnel' && params.skip_tunnel === true) {
    agent.install.tunnel_state = 'skipped'
    agent.bot_token = null
    agent.settings.msg_tunnels = []
    agent.install.step = 'start'
  } else {
    agent.install.step = step
    if (step === 'tunnel') agent.install.tunnel_state = 'pending'
  }
  agent.install.state = step === 'runtime' || step === 'bind' ? 'provisioning' : 'bound'
  return { ...agent.install }
}

function cancelCreate(state: MockState, params: Record<string, unknown>) {
  const agent = findAgent(state, stringParam(params, 'agent_id'))
  const step = agent.install.state === 'failed' ? agent.install.last_error?.step : agent.install.step
  const beforeSpec = agent.install.state === 'provisioning' || (agent.install.state === 'failed' && (step === 'runtime' || step === 'bind'))
  if (!beforeSpec) throw new MockRpcError('cancel_unavailable: the Agent is already bound; delete it instead')
  state.agents = state.agents.filter((item) => item !== agent)
  return { ok: true }
}

// ── Hybrid SSO ──

const nowSecs = () => Math.floor(Date.now() / 1000)
const INVITE_TTL_SECS = 48 * 3600
const RESEND_INTERVAL_SECS = 10 * 60
const ALL_SCOPES: SessionScope[] = ['account_self', 'msg_group', 'aiworkspace', 'homestation', 'aicc']
const EXTERNAL_SCOPES: SessionScope[] = ['msg_group', 'aiworkspace', 'homestation']
const USER_ID_PATTERN = /^[a-z0-9_.-]{1,64}$/

const DENY_ADJUST: Record<DenyReason, DenyAdjust> = {
  session_kind_not_allowed: { party: 'product' },
  session_ceiling_exceeded: { party: 'self', location: 'reauth' },
  resource_grant_missing: { party: 'sharer', location: 'share_panel' },
  entry_unavailable: { party: 'sharer', location: 'share_panel' },
  zone_method_disabled: { party: 'admin', location: 'cp:sso_settings' },
  account_state: { party: 'admin', location: 'cp:users' },
  credential_state: { party: 'self', location: 'credential' },
  source_revoked: { party: 'admin', location: 'cp:exclusive_invites' },
  authorization_unavailable: { party: 'none' },
}

function denialFor(reason: DenyReason, detail?: string, method?: string): AccessDenial {
  return { reason, adjust: DENY_ADJUST[reason], service: 'control-panel', ...(method ? { method } : {}), ...(detail ? { detail } : {}) }
}

/** A thrown denial, as the kRPC client surfaces a `code: access_denied` failure. */
function deny(reason: DenyReason, method: string, detail?: string): never {
  throw new RPCError(`access denied: ${reason}`, 'access_denied', denialFor(reason, detail, method))
}

function randomToken(): string {
  const bytes = new Uint8Array(16)
  crypto.getRandomValues(bytes)
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
}

function mockInvite(input: {
  invite_id: string
  user_id: string
  secret: string
  issued_at: number
  credential_state?: ExclusiveInvite['credential']['state']
  resource?: InviteResource
  return_path: string
  target_hint: string
}): MockInvite {
  return {
    invite_id: input.invite_id,
    user_id: input.user_id,
    issuer: { kind: 'user', user_id: 'alice' },
    channel: { kind: 'email', target_hint: input.target_hint },
    ...(input.resource ? { resource: input.resource } : {}),
    resource_state: input.resource ? 'done' : 'none',
    return_path: input.return_path,
    state: 'active',
    credential: {
      version: 1,
      issued_at: input.issued_at,
      expires_at: input.issued_at + INVITE_TTL_SECS,
      state: input.credential_state ?? 'active',
    },
    created_at: input.issued_at,
    updated_at: input.issued_at,
    secret: input.secret,
  }
}

function defaultSso(): MockSso {
  const now = nowSecs()
  const allMethods = { guest: true, password: true, self_register: true, did_login: true }
  return {
    settings: { self_register_enabled: true, did_login_enabled: true },
    entries: [
      {
        service: 'aiworkspace',
        entry_id: 'se-dj',
        state: 'active',
        resource: { kind: 'workspace', title: 'DJ Radio', owner_name: 'DJ', path: '/workspace' },
        methods: allMethods,
      },
      {
        service: 'msg-center',
        entry_id: 'did:bns:support.alice',
        state: 'active',
        resource: { kind: 'group', title: 'Acme Support', owner_name: 'Acme', path: '/messagehub/guest?group=did%3Abns%3Asupport.alice' },
        methods: { ...allMethods, guest: false },
      },
      { service: 'aiworkspace', entry_id: 'se-closed', state: 'unavailable', methods: { guest: false, password: false, self_register: false, did_login: false } },
    ],
    accounts: {
      'acme-c1': { show_name: 'Acme Customer', password_set: false, state: 'active' },
      'acme-c2': { show_name: 'Bolt Customer', password_set: false, state: 'active' },
      'acme-c3': { show_name: 'Cove Customer', password_set: true, state: 'active' },
    },
    invites: [
      mockInvite({
        invite_id: 'ei-active',
        user_id: 'acme-c1',
        secret: 'mock-secret-active',
        issued_at: now - 3600,
        resource: { kind: 'group_session', group_did: 'did:bns:support.alice', session_id: 't-123', title: 'Ticket #123' },
        return_path: '/?invite=ei-active',
        target_hint: 'a***@acme.com',
      }),
      mockInvite({ invite_id: 'ei-expired', user_id: 'acme-c2', secret: 'mock-secret-expired', issued_at: now - 3 * 86_400, return_path: '/', target_hint: 'b***@bolt.io' }),
      mockInvite({
        invite_id: 'ei-password',
        user_id: 'acme-c3',
        secret: 'mock-secret-password',
        issued_at: now - 86_400,
        credential_state: 'consumed_by_password',
        return_path: '/?invite=ei-password',
        target_hint: '138****5678',
      }),
    ],
    consents: [],
  }
}

function ssoOf(state: MockState): MockSso {
  const sso = { ...defaultSso(), ...state.sso }
  state.sso = sso
  return sso
}

function sessionOf(state: MockState): MockSession {
  return state.session ?? { kind: 'account' }
}

function zoneHostOf(state: MockState) {
  return `${state.zone}.web3.buckyos.ai`
}

function identityOf(state: MockState): CurrentIdentity {
  const session = sessionOf(state)
  if (session.kind === 'anonymous') return { kind: 'anonymous' }
  if (session.kind === 'external') {
    return {
      kind: 'external',
      did: session.did,
      show_name: session.show_name,
      zone_host: zoneHostOf(state),
      auth_method: 'did_federation',
      restricted: true,
      scopes: EXTERNAL_SCOPES,
    }
  }
  const { account } = state
  const restricted = isLimited(account)
  return {
    kind: 'account',
    user_id: account.user_id,
    did: account.did,
    user_type: parseUserType(account.user_type) ?? 'user',
    show_name: account.user_name,
    zone_host: zoneHostOf(state),
    auth_method: session.auth_method ?? 'password',
    restricted,
    ...(restricted ? { scopes: ALL_SCOPES } : {}),
    password_set: ssoOf(state).accounts[account.user_id]?.password_set ?? true,
  }
}

function signInAs(state: MockState, userId: string, userType: string, showName: string, authMethod: AuthMethod) {
  if (state.account.user_id !== userId) {
    state.account = { user_id: userId, user_name: showName, user_type: userType, did: `did:bns:${userId}` }
  }
  state.session = { kind: 'account', auth_method: authMethod }
}

function requireSignedIn(state: MockState, method: string) {
  if (sessionOf(state).kind === 'anonymous') throw new MockRpcError(`${method}: no session`)
}

/** Admin methods: a non-restricted administrator account. */
function requireSsoAdmin(state: MockState, method: string) {
  requireSignedIn(state, method)
  if (sessionOf(state).kind !== 'account' || isLimited(state.account)) deny('session_kind_not_allowed', method)
  requireAdmin(state)
}

function effectiveEntry(state: MockState, service: string, entryId: string): EntryDescriptor {
  const sso = ssoOf(state)
  const entry = sso.entries.find((item) => item.service === service && item.entry_id === entryId)
  const ref = { service: service as EntryService, entry_id: entryId }
  if (!entry || entry.state !== 'active') {
    return { entry: ref, state: 'unavailable', methods: { guest: false, password: false, self_register: false, did_login: false } }
  }
  const methods = { ...entry.methods }
  const zoneDisabled: EntryMethod[] = []
  if (methods.self_register && !sso.settings.self_register_enabled) {
    methods.self_register = false
    zoneDisabled.push('self_register')
  }
  if (methods.did_login && !sso.settings.did_login_enabled) {
    methods.did_login = false
    zoneDisabled.push('did_login')
  }
  if (methods.self_register) methods.password = true
  return { entry: ref, state: 'active', ...(entry.resource ? { resource: { ...entry.resource } } : {}), methods, ...(zoneDisabled.length ? { zone_disabled: zoneDisabled } : {}) }
}

function userTaken(state: MockState, userId: string) {
  return RESERVED_NAMES.has(userId) || Boolean(state.zone_users[userId]) || Boolean(ssoOf(state).accounts[userId])
}

/** The login decision for an invite link (contract §5.3), or the account it signs in. */
function inviteDecision(state: MockState, inviteId: string, secret: string): { invite: MockInvite; account: MockSsoAccount } | AccessDenial {
  const sso = ssoOf(state)
  const invite = sso.invites.find((item) => item.invite_id === inviteId)
  if (!invite || invite.state === 'revoked') return denialFor('source_revoked', 'revoked')
  const account = sso.accounts[invite.user_id]
  if (!account || account.state !== 'active') return denialFor('account_state', 'account_inactive')
  if (account.password_set || invite.credential.state === 'consumed_by_password') return denialFor('credential_state', 'password_required')
  if (invite.secret !== secret || invite.credential.state !== 'active') return denialFor('credential_state', 'link_replaced')
  if (nowSecs() > invite.credential.expires_at) return denialFor('credential_state', 'expired')
  return { invite, account }
}

function publicInvite(invite: MockInvite): ExclusiveInvite {
  const { secret: _secret, ...rest } = invite
  void _secret
  return { ...rest, credential: { ...rest.credential } }
}

function inviteLink(invite: MockInvite) {
  return `${window.location.origin}/sso/invite/${invite.invite_id}#s=${invite.secret}`
}

function findInvite(state: MockState, params: Record<string, unknown>) {
  const inviteId = stringParam(params, 'invite_id')
  const invite = ssoOf(state).invites.find((item) => item.invite_id === inviteId)
  if (!invite) throw new MockRpcError(`invite '${inviteId}' not found`)
  return invite
}

function inviteResourceParam(raw: unknown): InviteResource | undefined {
  if (raw === undefined || raw === null) return undefined
  const value = raw as Record<string, unknown>
  const title = typeof value.title === 'string' ? value.title.trim() : ''
  if (value.kind === 'group_session') {
    return { kind: 'group_session', group_did: stringParam(value, 'group_did'), session_id: stringParam(value, 'session_id'), title }
  }
  if (value.kind === 'workspace') return { kind: 'workspace', workspace_id: stringParam(value, 'workspace_id'), title }
  throw new MockRpcError('unknown invite resource kind')
}

function defaultReturnPath(resource: InviteResource | undefined) {
  if (resource?.kind === 'group_session') {
    return `/messagehub/guest?group=${encodeURIComponent(resource.group_did)}&session=${encodeURIComponent(resource.session_id)}`
  }
  // a workspace lives on its own origin (T4-8): the Zone host has only the list
  if (resource?.kind === 'workspace') return '/workspace'
  return '/'
}

function federationChecks(state: MockState, method: string, params: Record<string, unknown>) {
  requireSignedIn(state, method)
  if (sessionOf(state).kind !== 'account' || isLimited(state.account)) deny('session_kind_not_allowed', method)
  if (stringParam(params, 'did') !== state.account.did) deny('session_ceiling_exceeded', method)
  const redirectUri = stringParam(params, 'redirect_uri')
  let clientHost: string
  try {
    const url = new URL(redirectUri)
    if (url.pathname !== '/sso/did_callback') throw new Error('path')
    clientHost = url.host
  } catch {
    throw new MockRpcError('invalid redirect_uri')
  }
  return { clientZone: stringParam(params, 'client_zone'), clientHost, redirectUri, flowState: stringParam(params, 'state') }
}

/** `apps.app_login.get/set`: the App owner's per-instance switch; the mock does not track bound accounts. */
function handleAppLogin(state: MockState, method: string, params: Record<string, unknown>): unknown {
  requireSignedIn(state, method)
  const appInstanceId = stringParam(params, 'app_instance_id')
  state.app_logins ??= {}
  const current = state.app_logins[appInstanceId] ?? { enabled: false, updated_by: '', updated_at: 0 }
  switch (method) {
    case 'apps.app_login.get':
      return { settings: current, bound_accounts: 0 }
    case 'apps.app_login.set': {
      if (typeof params.enabled !== 'boolean') throw new MockRpcError('missing param enabled')
      const settings = { enabled: params.enabled, updated_by: state.account.user_id, updated_at: nowSecs() }
      state.app_logins[appInstanceId] = settings
      return { settings, families_revoked: 0 }
    }
    default:
      throw new MockRpcError(`Unknown method: ${method}`)
  }
}

/**
 * `apps.availability.get/set`: the App's owner (the part of the AppInstanceId after `@`) reads and writes the policy,
 * an admin reads it; the rules are checked as control-panel checks them (buckyos-api `validate_availability_rules`).
 */
function handleAppAvailability(state: MockState, method: string, params: Record<string, unknown>): unknown {
  requireSignedIn(state, method)
  const appInstanceId = stringParam(params, 'app_instance_id')
  const owner = appInstanceId.slice(appInstanceId.lastIndexOf('@') + 1)
  state.app_availability ??= {}
  const current: AppAvailabilityPolicy = state.app_availability[appInstanceId]
    ?? { schema_version: 1, app_instance_id: appInstanceId as AppAvailabilityPolicy['app_instance_id'], default_effect: 'deny', group_rules: [], user_rules: [], revision: 0, updated_by: '', updated_at: 0 }
  switch (method) {
    case 'apps.availability.get':
      if (owner !== state.account.user_id && state.account.user_type !== 'admin') throw new MockRpcError('only the app owner or an admin can inspect the policy')
      return current
    case 'apps.availability.set': {
      if (owner !== state.account.user_id) throw new MockRpcError('only the app owner can modify availability')
      const groupRules = Array.isArray(params.group_rules) ? params.group_rules as AppAvailabilityPolicy['group_rules'] : []
      const userRules = Array.isArray(params.user_rules) ? params.user_rules as AppAvailabilityPolicy['user_rules'] : []
      const groups = new Set<string>()
      for (const rule of groupRules) {
        const known = ['admins', 'users', 'limited', 'guest'].includes(rule.group_id)
          || state.user_groups.some((group) => `group:${group.group_id}` === rule.group_id)
        if (!known || groups.has(rule.group_id)) throw new MockRpcError(`invalid or duplicate availability group \`${rule.group_id}\``)
        groups.add(rule.group_id)
      }
      const users = new Set<string>()
      for (const rule of userRules) {
        if (!state.zone_users[rule.user_id] || users.has(rule.user_id)) throw new MockRpcError(`invalid or duplicate availability user \`${rule.user_id}\``)
        users.add(rule.user_id)
      }
      if (params.expected_revision !== current.revision) throw new MockRpcError(`availability revision conflict: expected ${String(params.expected_revision)}, current ${current.revision}`)
      const next: AppAvailabilityPolicy = { ...current, group_rules: groupRules, user_rules: userRules, revision: current.revision + 1, updated_by: state.account.user_id, updated_at: nowSecs() }
      state.app_availability[appInstanceId] = next
      return next
    }
    default:
      throw new MockRpcError(`Unknown method: ${method}`)
  }
}

/** The one resource invitation the mock serves: Alice invites did:bns:bob to edit a Workspace. */
const MOCK_SHARE_ID = 'inv-MockDirectedShareForBob000000000'

function mockShare(state: MockState, inviteId: string, method: string) {
  if (inviteId !== MOCK_SHARE_ID) deny('entry_unavailable', method)
  return {
    invite_id: MOCK_SHARE_ID,
    issuer: `did:bns:${state.zone}`,
    target: { kind: 'system' as const, service_id: 'aiworkspace' },
    target_url: `https://aiws-ws1.${zoneHostOf(state)}/`,
    resource_id: 'ws1',
    sharer: 'Alice',
    title: 'Team notes',
    operations: ['read', 'update'],
    audience: { kind: 'directed' as const, did: 'did:bns:bob' },
    methods: { guest: false, password: true, self_register: false, did_login: true, oauth: false },
    unavailable_reason: null,
  }
}

function handleSso(state: MockState, method: string, params: Record<string, unknown>): unknown {
  const sso = ssoOf(state)
  const now = nowSecs()
  switch (method) {
    case 'invoke.resolve':
      requireSignedIn(state, method)
      return state.intentHandlers?.[stringParam(params, 'action')] ?? {}
    case 'auth.describe_target':
      return { target: { kind: 'system', service_id: 'control-panel' }, display_name: 'Desktop' }
    case 'auth.sso_config':
      return {
        oauth_sources: (sso.settings.oauth_sources ?? []).filter((source) => source.enabled).map(({ id, display_name }) => ({ id, display_name })),
        self_register_enabled: sso.settings.self_register_enabled,
        did_login_enabled: sso.settings.did_login_enabled,
        jump_base_url: sso.settings.jump_base_url || DEFAULT_JUMP_BASE_URL,
        zone_origin: `https://${zoneHostOf(state)}`,
      }
    case 'auth.current_identity':
      requireSignedIn(state, method)
      return identityOf(state)
    case 'auth.entry.describe':
      return effectiveEntry(state, stringParam(params, 'service'), stringParam(params, 'entry_id'))
    case 'auth.register': {
      const service = stringParam(params, 'service')
      const entryId = stringParam(params, 'entry_id')
      const entry = effectiveEntry(state, service, entryId)
      if (entry.state !== 'active') return { status: 'denied', denial: denialFor('entry_unavailable', undefined, method) }
      if (!entry.methods.self_register) {
        const closed = entry.zone_disabled?.includes('self_register')
        return { status: 'denied', denial: denialFor(closed ? 'zone_method_disabled' : 'entry_unavailable', undefined, method) }
      }
      const userId = stringParam(params, 'user_id')
      if (!USER_ID_PATTERN.test(userId)) throw new MockRpcError('user_id contains invalid characters')
      stringParam(params, 'password_hash')
      if (userTaken(state, userId)) return { status: 'name_taken' }
      const showName = typeof params.show_name === 'string' && params.show_name.trim() ? params.show_name.trim() : userId
      sso.accounts[userId] = { show_name: showName, password_set: true, state: 'active' }
      return { status: 'created', user_id: userId }
    }
    case 'auth.login': {
      const username = stringParam(params, 'username')
      stringParam(params, 'password')
      if (state.login_denial) deny(state.login_denial.reason, method, state.login_denial.detail)
      const ssoAccount = sso.accounts[username]
      const zoneAccount = state.zone_users[username]
      if (!ssoAccount && !zoneAccount) throw new MockRpcError(`user not found: ${username}`)
      if (ssoAccount?.state === 'disabled') deny('account_state', method)
      if (ssoAccount && !ssoAccount.password_set) deny('credential_state', method, 'password_unset')
      signInAs(state, username, ssoAccount ? 'limited' : zoneAccount.user_type, ssoAccount?.show_name ?? (state.account.user_id === username ? state.account.user_name : username), 'password')
      return {
        session_token: `mock-session-${username}`,
        refresh_token: 'mock-refresh',
        sso_nonce: 0,
        user_info: { user_id: state.account.user_id, user_name: state.account.user_name, user_type: state.account.user_type },
        identity: identityOf(state),
      }
    }
    case 'auth.invite.describe': {
      const decision = inviteDecision(state, stringParam(params, 'invite_id'), stringParam(params, 'secret'))
      if ('reason' in decision) {
        // A valid link of an account that now has a password: its address stays an entry to password sign-in.
        const invite = sso.invites.find((item) => item.invite_id === params.invite_id)
        const passwordEntry = decision.detail === 'password_required' && invite?.secret === params.secret
        return { status: 'denied', denial: decision, ...(passwordEntry && invite ? { user_id: invite.user_id, return_path: invite.return_path } : {}) }
      }
      const { invite, account } = decision
      return {
        status: 'active',
        user_id: invite.user_id,
        show_name: account.show_name,
        ...(invite.resource?.title ? { resource_title: invite.resource.title } : {}),
        return_path: invite.return_path,
      }
    }
    case 'auth.invite.login': {
      const decision = inviteDecision(state, stringParam(params, 'invite_id'), stringParam(params, 'secret'))
      if ('reason' in decision) return { status: 'denied', denial: decision }
      signInAs(state, decision.invite.user_id, 'limited', decision.account.show_name, 'exclusive_invite')
      return { status: 'ready', callback_url: decision.invite.return_path }
    }
    case 'auth.invite.request_resend': {
      const invite = sso.invites.find((item) => item.invite_id === params.invite_id)
      const account = invite ? sso.accounts[invite.user_id] : undefined
      const expired = invite?.credential.state === 'active' && now > invite.credential.expires_at
      if (!invite || invite.state !== 'active' || !account || account.password_set || !expired) return { status: 'not_applicable' }
      if (invite.resend && now - invite.resend.requested_at < RESEND_INTERVAL_SECS) return { status: 'rate_limited' }
      invite.resend = { requested_at: now, count: (invite.resend?.count ?? 0) + 1 }
      invite.updated_at = now
      return { status: 'submitted' }
    }
    case 'auth.invite.set_password': {
      requireSignedIn(state, method)
      stringParam(params, 'new_password_hash')
      const account = sessionOf(state).kind === 'account' ? sso.accounts[state.account.user_id] : undefined
      if (!account) deny('session_kind_not_allowed', method)
      if (account.password_set) deny('credential_state', method, 'password_required')
      account.password_set = true
      for (const invite of sso.invites) {
        if (invite.user_id === state.account.user_id && invite.credential.state === 'active') {
          invite.credential.state = 'consumed_by_password'
          invite.updated_at = now
        }
      }
      return { status: 'ok' }
    }
    case 'auth.did.begin': {
      const did = stringParam(params, 'did')
      const redirectUrl = stringParam(params, 'redirect_url')
      if (!sso.settings.did_login_enabled) return { status: 'denied', denial: denialFor('zone_method_disabled', undefined, method) }
      if (!did.startsWith('did:')) throw new MockRpcError('invalid did')
      if (new URL(redirectUrl).origin !== window.location.origin) throw new MockRpcError('DID login returns to a page on the Zone root')
      if (did.includes('offline')) return { status: 'canonical_unavailable' }
      const canonicalHost = `${did.split(':').pop()}.web3.buckyos.ai`
      const url = new URL(`https://${canonicalHost}/sso/federate`)
      url.searchParams.set('did', did)
      url.searchParams.set('client_zone', `did:bns:${state.zone}`)
      url.searchParams.set('redirect_uri', `${window.location.origin}/sso/did_callback`)
      const flowState = `mock-state-${encodeURIComponent(redirectUrl).length}`
      sso.did_logins ??= {}
      sso.did_logins[flowState] = { did, redirect_url: redirectUrl }
      url.searchParams.set('state', flowState)
      url.searchParams.set('nonce', 'mock-nonce')
      url.searchParams.set('code_challenge', 'mock-challenge')
      url.searchParams.set('app_context','mock-system-context')
      return { status: 'redirect', url: url.toString() }
    }
    case 'auth.share.describe':
    case 'auth.share.identity': {
      const share = mockShare(state, stringParam(params, 'invite_id'), method)
      if (method === 'auth.share.describe') return share
      const session = sessionOf(state)
      if (session.kind === 'external') deny('session_kind_not_allowed', method)
      const held = session.kind === 'account' ? state.account.did : null
      const recipient = share.audience.kind === 'directed' ? share.audience.did : null
      return {
        session: held, native: null, oauth: null, required_source: null,
        mismatches: held && recipient && held !== recipient ? ['session'] : [],
      }
    }
    case 'auth.federation.consents':
    case 'auth.federation.forget': {
      if (method === 'auth.federation.forget') sso.consents = sso.consents.filter(id => id !== params.id)
      return {consents: sso.consents.map(id => ({ id, client_zone: id, target: 'system:control-panel' }))}
    }
    case 'auth.federation.describe': {
      const { clientZone, clientHost } = federationChecks(state, method, params)
      return {
        status: 'consent',
        client_zone: clientZone,
        client_host: clientHost, app_host: clientHost,
        profile: { show_name: state.account.user_name, avatar: state.account.profile?.avatar ?? null },
        already_granted: sso.consents.includes(clientZone),
      }
    }
    case 'auth.federation.approve': {
      const { clientZone, redirectUri, flowState } = federationChecks(state, method, params)
      if (params.remember === true && !sso.consents.includes(clientZone)) sso.consents.push(clientZone)
      const url = new URL(redirectUri)
      url.searchParams.set('code', 'fc-mock')
      url.searchParams.set('state', flowState)
      return { status: 'redirect', url: url.toString() }
    }
    case 'auth.federation.deny': {
      const { redirectUri, flowState } = federationChecks(state, method, params)
      const url = new URL(redirectUri)
      url.searchParams.set('error', 'access_denied')
      url.searchParams.set('state', flowState)
      return { status: 'redirect', url: url.toString() }
    }
    case 'sso.settings.get':
      requireSsoAdmin(state, method)
      return { ...sso.settings }
    case 'sso.settings.set': {
      // Fields left out keep their value, as on the real service.
      requireSsoAdmin(state, method)
      for (const key of ['self_register_enabled', 'did_login_enabled'] as const) {
        if (params[key] !== undefined && typeof params[key] !== 'boolean') throw new MockRpcError(`${key} must be a boolean`)
      }
      const next: SsoSettings = { ...sso.settings }
      if (typeof params.self_register_enabled === 'boolean') next.self_register_enabled = params.self_register_enabled
      if (typeof params.did_login_enabled === 'boolean') next.did_login_enabled = params.did_login_enabled
      if (params.jump_base_url !== undefined) {
        const jump = typeof params.jump_base_url === 'string' ? params.jump_base_url.trim() : ''
        if (jump && !/^https:\/\/[^/?#]+\/?$/.test(jump)) throw new MockRpcError('jump_base_url must be an https origin')
        if (jump) next.jump_base_url = jump
        else delete next.jump_base_url
      }
      if (Array.isArray(params.oauth_sources)) {
        const sources = params.oauth_sources as OAuthSource[]
        const ids = new Set(sources.map((source) => source.id))
        if (ids.size !== sources.length || sources.some((source) => !source.id || !source.display_name?.trim() || !source.client_id?.trim())) {
          throw new MockRpcError('invalid or duplicate OAuth source ID, display name, client ID or secret reference')
        }
        next.oauth_sources = sources
      }
      sso.settings = next
      return { oauth_sources: [], ...sso.settings }
    }
    case 'sso.oauth_source.accounts': {
      requireSsoAdmin(state, method)
      const id = String(params.source_id ?? '')
      if (!sso.settings.oauth_sources?.some((source) => source.id === id)) throw new MockRpcError(`unknown login source \`${id}\``)
      return { accounts: sso.oauth_accounts?.[id] ?? [] }
    }
    case 'user.exclusive_invite.create': {
      requireSsoAdmin(state, method)
      const channel = params.channel as Record<string, unknown> | undefined
      if (!channel || typeof channel.kind !== 'string' || !channel.kind.trim()) throw new MockRpcError('channel.kind is required')
      const resource = inviteResourceParam(params.resource)
      const newUser = params.new_user as Record<string, unknown> | undefined
      let userId: string
      if (newUser && params.user_id === undefined) {
        userId = stringParam(newUser, 'user_id')
        if (!USER_ID_PATTERN.test(userId)) throw new MockRpcError('user_id contains invalid characters')
        if (userTaken(state, userId)) throw new MockRpcError(`user '${userId}' already exists`)
        const showName = typeof newUser.show_name === 'string' && newUser.show_name.trim() ? newUser.show_name.trim() : userId
        sso.accounts[userId] = { show_name: showName, password_set: false, state: 'active' }
      } else if (!newUser && typeof params.user_id === 'string') {
        userId = params.user_id
        const limited = sso.accounts[userId] || parseUserType(state.zone_users[userId]?.user_type) === 'limited'
        if (!limited) throw new MockRpcError(`'${userId}' is not a Limited account`)
      } else {
        throw new MockRpcError('give either user_id or new_user')
      }
      const invite: MockInvite = {
        ...mockInvite({
          invite_id: `ei-${randomToken().slice(0, 10)}`,
          user_id: userId,
          secret: randomToken(),
          issued_at: now,
          resource,
          return_path: typeof params.return_path === 'string' && params.return_path.startsWith('/') ? params.return_path : defaultReturnPath(resource),
          target_hint: typeof channel.target_hint === 'string' ? channel.target_hint : '',
        }),
        issuer: { kind: 'user', user_id: state.account.user_id },
        channel: { kind: channel.kind.trim(), target_hint: typeof channel.target_hint === 'string' ? channel.target_hint : '' },
        resource_state: resource ? (resource.kind === 'group_session' && resource.group_did.includes('offline') ? 'pending' : 'done') : 'none',
      }
      sso.invites.push(invite)
      return { invite: publicInvite(invite), link: inviteLink(invite) }
    }
    case 'user.exclusive_invite.list': {
      requireSsoAdmin(state, method)
      const userId = typeof params.user_id === 'string' ? params.user_id : null
      return {
        invites: sso.invites
          .filter((invite) => !userId || invite.user_id === userId)
          .sort((left, right) => right.created_at - left.created_at)
          .map(publicInvite),
      }
    }
    case 'user.exclusive_invite.get':
      requireSsoAdmin(state, method)
      return { invite: publicInvite(findInvite(state, params)) }
    case 'user.exclusive_invite.revoke': {
      requireSsoAdmin(state, method)
      const invite = findInvite(state, params)
      invite.state = 'revoked'
      invite.updated_at = now
      return { invite: publicInvite(invite) }
    }
    case 'user.exclusive_invite.rotate': {
      requireSsoAdmin(state, method)
      const invite = findInvite(state, params)
      if (invite.state === 'revoked') deny('source_revoked', method, 'revoked')
      if (sso.accounts[invite.user_id]?.password_set) deny('credential_state', method, 'password_required')
      invite.secret = randomToken()
      invite.credential = { version: invite.credential.version + 1, issued_at: now, expires_at: now + INVITE_TTL_SECS, state: 'active' }
      invite.resend = null
      invite.updated_at = now
      return { invite: publicInvite(invite), link: inviteLink(invite) }
    }
    case 'user.exclusive_invite.retry_resource': {
      requireSsoAdmin(state, method)
      const invite = findInvite(state, params)
      if (invite.resource_state === 'pending') invite.resource_state = 'done'
      invite.updated_at = now
      return { invite: publicInvite(invite) }
    }
    default:
      throw new MockRpcError(`Unknown method: ${method}`)
  }
}

function handle(state: MockState, method: string, params: Record<string, unknown>): unknown {
  switch (method) {
    case 'user.invite.directory': {
      requireAdmin(state)
      const rows = Object.values(state.user_invites ?? {}).map(invite => ({
        did:invite.target_did, email:invite.oauth_email, user_id:invite.target_user_id,
        account_state:invite.state === 'pending' ? 'pending' : 'active',
        sources:[{invite_id:invite.invite_id, target:'system:control-panel', issuer:invite.created_by, title:'Zone login',state:invite.state}],
      }))
      return {users:rows}
    }
    case 'user.invite.create': {
      requireAdmin(state)
      const userId = stringParam(params, 'user_id').trim().toLowerCase()
      const targetDid = optionalStringParam(params, 'target_did')
      const password = optionalStringParam(params, 'credential') === 'password'
      if (!userId || (password ? !!targetDid : !targetDid)) {
        throw new MockRpcError(password ? 'A password invitation names a new local username and no DID' : 'A user and target DID are required')
      }
      if (state.zone_users[userId]) throw new MockRpcError('Account already exists')
      const id = crypto.randomUUID()
      const secret = password ? `uinv_${crypto.randomUUID().replaceAll('-', '')}` : undefined
      const invite: MockUserInvite = {invite_id:id, target_user_id:userId, ...(password ? {} : {target_did:targetDid}), created_at:nowSecs(),
        created_by:state.account.user_id, state:'pending', default_user_type: stringParam(params,'user_type') || 'user',
        groups: Array.isArray(params.groups) ? params.groups.map(String) : [],
        expires_at: nowSecs() + Number(params.ttl_secs || 604800), ...(secret ? {link_secret: secret} : {})}
      ;(state.user_invites ??= {})[id] = invite
      state.zone_users[userId] = {user_type:invite.default_user_type, state:'pending', ...(password ? {is_local:true} : {})}
      const url = new URL(`/users/invite/${id}`, location.origin)
      if (secret) url.hash = `s=${secret}`
      return {ok:true,invite:publicUserInvite(invite),invite_url:url.href}
    }
    case 'user.invite.accept_password': {
      const invite = state.user_invites?.[stringParam(params, 'invite_id')]
      if (!invite?.link_secret || optionalStringParam(params, 'secret') !== invite.link_secret) {
        throw new MockRpcError('The invitation link is incomplete or does not match')
      }
      if ((invite.expires_at != null && invite.expires_at <= nowSecs()) || invite.state !== 'pending') {
        throw new MockRpcError('Invitation is closed or has expired')
      }
      stringParam(params, 'password_hash')
      const userId = invite.target_user_id!
      if (state.zone_users[userId]?.state !== 'pending') throw new MockRpcError('Account is unavailable for this invitation')
      invite.state = 'accepted'
      invite.accepted_at = nowSecs()
      invite.accepted_user_id = userId
      const showName = optionalStringParam(params, 'show_name')
      state.zone_users[userId] = { user_type: invite.default_user_type, is_local: true, ...(showName ? { show_name: showName } : {}) }
      if (!state.user_names.includes(userId)) state.user_names.push(userId)
      return { ok: true, invite: publicUserInvite(invite), user_id: userId, state: 'active' }
    }
    case 'user.invite.get':
    case 'user.invite.accept': {
      const invite = state.user_invites?.[stringParam(params, 'invite_id')]
      if (!invite) throw new MockRpcError('Invitation not found')
      const expired = invite.expires_at != null && invite.expires_at < nowSecs()
      if (method === 'user.invite.get') {
        const credential = invite.link_secret ? 'password' : invite.oauth_email ? 'google' : 'did'
        const linkValid = invite.link_secret ? optionalStringParam(params, 'secret') === invite.link_secret : null
        const reserved = invite.target_user_id && !invite.bind_existing && invite.state === 'pending' ? state.zone_users[invite.target_user_id] : undefined
        const available = !expired && invite.state === 'pending' && (!reserved || reserved.state === 'pending')
        return { invite: publicUserInvite(invite), expired, available, credential, link_valid: linkValid, zone_did: `did:bns:${state.zone}`, zone_host: zoneHostOf(state) }
      }
      const identity = identityOf(state)
      if (identity.kind === 'anonymous' || identity.auth_method !== 'did_federation') deny('session_kind_not_allowed', method)
      if (invite.target_did !== identity.did) {
        deny('session_ceiling_exceeded', method)
      }
      if (expired || invite.state !== 'pending') throw new MockRpcError('Invitation is no longer pending')
      const userId = invite.target_user_id
      if (!userId) throw new MockRpcError('Account name is required')
      invite.state = 'accepted'
      invite.accepted_at = nowSecs()
      invite.accepted_user_id = userId
      state.zone_users[userId] = { user_type: invite.default_user_type }
      if (!state.user_names.includes(userId)) state.user_names.push(userId)
      return { ok: true, invite, user_id: userId, state: 'active' }
    }
    case 'agent.check_name':
      requireCreator(state)
      return checkName(state, stringParam(params, 'name'))
    case 'agent.list_templates':
      return { templates: templatesWithUsers(state) }
    case 'agent.template.delete': {
      requireAdmin(state)
      const templateId = stringParam(params, 'template_id')
      const template = templatesWithUsers(state).find((item) => item.template_id === templateId)
      if (!template) throw new MockRpcError(`template_not_found: ${templateId}`)
      if (template.source === 'bundled') throw new MockRpcError('template_bundled: a built-in template cannot be deleted')
      if (template.used_by.length > 0) {
        throw new MockRpcError(`template_in_use: ${templateId} is used by ${template.used_by.map((user) => user.agent_id).join(', ')}`)
      }
      state.templates = state.templates.filter((item) => item.template_id !== templateId)
      return { ok: true, template_id: templateId, owner_user_id: state.account.user_id, version: template.version }
    }
    case 'agent.template.update_plan':
      return templateUpdatePlan(state, params)
    case 'agent.template.update': {
      const plan = templateUpdatePlan(state, params)
      if (plan.plan_digest !== params.plan_digest) throw new MockRpcError('plan_changed: the template or the Agent changed since the summary was made; look at it again')
      const agent = findAgent(state, plan.agent_id)
      if (!plan.satisfied) {
        agent.template = { ...agent.template, template_id: plan.to.template_id, source: plan.to.source, version: plan.to.version, loaded_version: plan.to.version }
      }
      return { action: plan.satisfied ? 'satisfied' : 'template_updated', agent_id: agent.agent_id, template_id: plan.to.template_id, version: plan.to.version, runtime_task_id: null }
    }
    case 'system.product.get': {
      const lite = state.edition === 'lite'
      const holder = lite ? agentSlotHolder(state) : undefined
      return {
        edition: lite ? 'lite' : 'full',
        capabilities: {
          container: !lite,
          user_service_apps: !lite,
          static_web_apps: true,
          max_running_agents: lite ? 1 : null,
        },
        preinstalled_script_apps: [],
        agent_slot: holder
          ? { owner_user_id: holder.owner_user_id, agent_id: holder.agent_id, acquired_at: holder.step_started_at }
          : null,
      }
    }
    case 'agent.runtime_directory': {
      if (state.runtime_directory_error) throw new MockRpcError(state.runtime_directory_error)
      const agent = typeof params.agent_id === 'string' ? findAgent(state, params.agent_id) : null
      const owner = agent?.owner_user_id ?? state.account.user_id
      const containerAvailable = state.container_available !== false
      const offers = runtimeOffers(state, owner)
      const host = offers.find((offer) => offer.runtime_id === 'host')
      const settings = agent?.settings.runtimes ?? {}
      const defaultTarget = agent ? settings[effectiveDefaultRuntime(agent)]?.target : undefined
      return {
        container_available: containerAvailable,
        host_by_default: Boolean(host && !host.closed && (host.os !== 'linux' || !containerAvailable)),
        ...(agent ? {
          agent_service: defaultTarget?.kind === 'node' && offers.some((offer) => !offer.closed && isRuntimeTarget(offer, defaultTarget))
            ? { mode: 'native', node_id: defaultTarget.node_id }
            : { mode: 'container' },
        } : {}),
        runtimes: [
          ...offers.map((offer) => {
            const chosen = Object.entries(settings).find(([, runtime]) => isRuntimeTarget(offer, runtime.target))
            return {
              ...offer,
              runtime_id: chosen?.[0] ?? offer.runtime_id,
              assigned: Boolean(chosen),
              enabled: chosen?.[1].enabled ?? false,
              in_use_by: offer.executor_id ? deviceUser(state, owner, offer.executor_id, agent ?? undefined)?.agent_id ?? null : null,
            }
          }),
          ...Object.entries(settings).filter(([, runtime]) => !offers.some((offer) => isRuntimeTarget(offer, runtime.target))).map(([id, runtime]) => ({
            runtime_id: id, ...runtime.target, closed: true, withdrawn: true, assigned: true, enabled: runtime.enabled,
            computer: 'none', in_use_by: null,
          })),
        ],
        default_runtime_id: agent ? effectiveDefaultRuntime(agent) : null,
        configured_default_runtime_id: agent?.settings.configured_default_runtime_id ?? null,
        container: 'container',
      }
    }
    case 'agent.runtime_catalog': {
      const owner = state.account.user_id
      const offers = runtimeOffers(state, owner)
      const host = offers.find((offer) => offer.runtime_id === 'host')
      const containerAvailable = state.container_available !== false
      return {
        runtimes: offers.map((offer) => ({
          ...offer,
          online: offer.executor_id ? false : null,
          assigned_to: state.agents.filter((agent) => agent.owner_user_id === owner).flatMap((agent) =>
            Object.entries(agent.settings.runtimes ?? {}).filter(([, runtime]) => isRuntimeTarget(offer, runtime.target)).map(([id, runtime]) => ({
              agent_id: agent.agent_id, runtime_id: id, enabled: runtime.enabled, default: agent.settings.configured_default_runtime_id === id,
            }))),
        })),
        container: 'container',
        container_available: containerAvailable,
        host_by_default: Boolean(host && !host.closed && (host.os !== 'linux' || !containerAvailable)),
      }
    }
    case 'node.aiws_job_set': {
      requireAdmin(state)
      const node = state.runtime_offers.find((r) => r.node_id === params.node_id && r.node_did === params.node_did)
      const setup = node?.aiws_setup?.find((s) => s.profile_id === params.profile_id && s.isolated === params.isolated && s.account === params.account &&
        (s.kind ?? (s.isolated ? 'coding' : 'github')) === params.kind)
      if (state.account.user_id !== state.zone_owner || !setup?.manage || !Array.isArray(params.repos) || !params.repos.length) throw new MockRpcError('aiws_node_changed')
      if (params.expected_root !== undefined && params.expected_root !== setup.workdir_root) throw new MockRpcError('aiws_node_changed')
      const sorted = (values: unknown[]) => [...new Set(values.map((r) => String(r).toLowerCase()))].sort()
      const next = sorted(params.repos)
      const before = sorted(setup.repos)
      if (params.previous_repos !== undefined) {
        if (!params.enabled || !before.length || !Array.isArray(params.previous_repos) || sorted(params.previous_repos).join(',') !== before.join(',') ||
          before.some((r) => !next.includes(r))) throw new MockRpcError('aiws_node_changed')
      } else if (before.length && next.join(',') !== before.join(',')) throw new MockRpcError('aiws_node_changed')
      setup.repos = params.enabled ? next : []
      delete setup.needs_registration
      return { enabled: params.enabled }
    }
    case 'node.owner_agents_set': {
      requireAdmin(state)
      if (state.account.user_id !== state.zone_owner) throw new MockRpcError('only the zone owner changes what a node allows Agents')
      const nodeId = stringParam(params, 'node_id')
      const node = state.runtime_offers.find((offer) => offer.node_id === nodeId)
      if (!node) throw new MockRpcError('no_policy: this node is not open to Agents: no account for them was chosen when it was activated')
      if (Array.isArray(params.workdir_roots)) {
        const roots = params.workdir_roots.map(String)
        if (roots.some((root) => !/^(\/|[A-Za-z]:[\\/])/.test(root))) throw new MockRpcError('invalid_policy: workdir_roots must be absolute paths')
        node.workdir_roots = roots
      }
      if (typeof params.enabled === 'boolean') node.closed = !params.enabled
      if (params.computer === 'none' || params.computer === 'observe' || params.computer === 'control') node.computer = params.computer
      return { runtime: { ...node } }
    }
    case 'executor.device.list':
    case 'executor.device.create':
    case 'executor.device.issue':
    case 'executor.device.revoke':
    case 'executor.device.delete':
      return handleExecutorDevice(state, method, params)
    case 'agent.create': {
      // BuckyOS Desktop Lite runs one Agent: the run slot is taken until it is deleted.
      const holder = state.edition === 'lite' ? agentSlotHolder(state) : undefined
      if (holder) {
        throw new MockRpcError(`agent_slot_occupied: this BuckyOS edition runs one Agent and ${holder.agent_id} already exists; delete it before creating another`)
      }
      return createAgent(state, params)
    }
    case 'agent.create.status':
      return { ...findAgent(state, stringParam(params, 'agent_id')).install }
    case 'agent.create.retry':
      return retryCreate(state, params)
    case 'agent.create.cancel':
      return cancelCreate(state, params)
    case 'agent.list':
      return { agents: visibleAgents(state).map((agent) => toEntry(state, agent)) }
    case 'agent.get':
      return toEntry(state, findAgent(state, stringParam(params, 'agent_id')))
    case 'agent.update': {
      const agent = findAgent(state, stringParam(params, 'agent_id'))
      if (typeof params.allow_group === 'boolean') agent.settings.allow_group = params.allow_group
      if (typeof params.homestation === 'boolean') agent.settings.homestation = params.homestation
      if (typeof params.auto_share_results === 'boolean') agent.settings.auto_share_results = params.auto_share_results
      if (typeof params.template_auto_update === 'boolean') agent.settings.template_auto_update = params.template_auto_update
      if (typeof params.role_supplement === 'string') agent.settings.role_supplement = params.role_supplement.trim()
      if (params.permission_mode === 'read_write' || params.permission_mode === 'read_only') {
        if (params.permission_mode === 'read_only' && mainAgentOf(state, agent.owner_user_id).agent_id === agent.agent_id) {
          throw new MockRpcError('main_agent_read_only: make another Agent the main Agent before making this one read-only')
        }
        if (params.permission_mode !== agent.permission_mode && !agent.settings.template_auto_update && templateBinding(state, agent).update_available) {
          throw new MockRpcError('template_update_required: changing the permission mode rebuilds the Agent from its template; update the template first')
        }
        agent.permission_mode = params.permission_mode
      }
      if ('runtimes' in params || 'default_runtime_id' in params) applyRuntimeChanges(state, agent, params.runtimes, params.default_runtime_id)
      return toEntry(state, agent)
    }
    case 'user.main_agent.get':
      return mainAgentOf(state, mainAgentUser(state, params))
    case 'user.main_agent.set': {
      const userId = mainAgentUser(state, params)
      const others = { ...state.main_agents }
      delete others[userId]
      if (params.agent_id === null) {
        state.main_agents = others
        return mainAgentOf(state, userId)
      }
      const agentId = stringParam(params, 'agent_id')
      const agent = state.agents.find((item) => item.agent_id === agentId && item.owner_user_id === userId && item.install.state !== 'failed' && item.install.state !== 'removed')
      if (!agent) throw new MockRpcError(`agent_not_found: ${agentId} is not an Agent of ${userId}`)
      if (agent.permission_mode === 'read_only') throw new MockRpcError(`main_agent_read_only: ${agentId} is read-only; a main Agent must read and write`)
      state.main_agents = { ...others, [userId]: agentId }
      return mainAgentOf(state, userId)
    }
    case 'agent.profile.get':
      return { profile: { ...findAgent(state, stringParam(params, 'agent_id')).profile } }
    case 'agent.profile.set': {
      const agent = findAgent(state, stringParam(params, 'agent_id'))
      for (const key of ['display_name', 'avatar', 'bio'] as const) {
        const value = params[key]
        if (typeof value === 'string') agent.profile[key] = value || null
      }
      return { profile: { ...agent.profile } }
    }
    case 'agent.delete': {
      const agent = findAgent(state, stringParam(params, 'agent_id'))
      if (mainAgentOf(state, agent.owner_user_id).agent_id === agent.agent_id) {
        throw new MockRpcError('main_agent_undeletable: make another Agent the main Agent before deleting this one')
      }
      state.agents = state.agents.filter((item) => item !== agent)
      return { ok: true }
    }
    case 'user.get':
      return userDetail(state, typeof params.user_id === 'string' ? params.user_id : undefined)
    case 'user.list':
      return userList(state, params.include_deleted === true)
    case 'user.create': {
      requireAdmin(state)
      const userId = stringParam(params, 'user_id').toLowerCase()
      if (state.zone_users[userId]?.state === 'deleted') {
        throw new MockRpcError(`user_deleted: User '${userId}' was deleted; restore the existing account with user.change_state (state: active). Its identity, credentials, permissions and data are retained.`)
      }
      const check = checkName(state, userId)
      if (!check.available) throw new MockRpcError(`name_conflict: ${check.message}`)
      const userType = params.user_type ?? 'user'
      if (userType !== 'user' && userType !== 'limited') throw new MockRpcError('user.create supports the User and Limited types')
      const boundDid = typeof params.bound_did === 'string' && params.bound_did.trim() ? bindableDid(state, params.bound_did) : null
      if (!boundDid) stringParam(params, 'password_hash')
      const groups = stringListParam(params, 'groups')
      for (const groupId of groups) {
        if (!state.user_groups.some((group) => group.group_id === groupId)) throw new MockRpcError(`Unknown group '${groupId}'`)
      }
      state.zone_users[userId] = {
        user_type: userType,
        state: 'active',
        is_local: true,
        show_name: typeof params.show_name === 'string' ? params.show_name : userId,
        allow_password_change: optionParam(params, 'allow_password_change'),
        allow_contact_edit: optionParam(params, 'allow_contact_edit'),
      }
      state.user_names.push(userId)
      for (const group of state.user_groups) {
        if (groups.includes(group.group_id)) group.members.push(userId)
      }
      if (boundDid) state.did_bindings = [...(state.did_bindings ?? []), { did: boundDid, user_id: userId, created_by: state.account.user_id, created_at: nowSecs() }]
      return { ok: true, created: true, user_id: userId, user_type: userType, state: 'active', rbac_refreshed: true, ...(boundDid ? { bound_did: boundDid } : {}) }
    }
    case 'user.did_binding.list': {
      requireAdmin(state)
      const userId = typeof params.user_id === 'string' ? params.user_id.toLowerCase() : null
      return { bindings: (state.did_bindings ?? []).filter((binding) => !userId || binding.user_id === userId).sort((a, b) => a.user_id.localeCompare(b.user_id) || a.did.localeCompare(b.did)) }
    }
    case 'user.did_binding.add': {
      requireAdmin(state)
      const userId = stringParam(params, 'user_id').toLowerCase()
      const user = zoneUser(state, userId)
      if (user.user_type === 'root' || user.state === 'deleted') throw new MockRpcError(`NoPermission: '${userId}' cannot be bound to a DID`)
      const binding = { did: bindableDid(state, stringParam(params, 'did')), user_id: userId, created_by: state.account.user_id, created_at: nowSecs() }
      state.did_bindings = [...(state.did_bindings ?? []), binding]
      return { ok: true, binding }
    }
    case 'user.did_binding.remove': {
      requireAdmin(state)
      const did = stringParam(params, 'did')
      const binding = (state.did_bindings ?? []).find((item) => item.did === did)
      if (!binding) throw new MockRpcError(`no binding of ${did}`)
      state.did_bindings = (state.did_bindings ?? []).filter((item) => item !== binding)
      return { ok: true, binding }
    }
    case 'user.delete':
    case 'user.change_state': {
      requireAdmin(state)
      const userId = stringParam(params, 'user_id').toLowerCase()
      const user = zoneUser(state, userId)
      const nextState = method === 'user.delete' ? 'deleted' : stringParam(params, 'state')
      if (!['active', 'pending', 'deleted'].includes(nextState) && !/^(suspended|banned):/.test(nextState)) {
        throw new MockRpcError(`Invalid user state: ${nextState}`)
      }
      if (nextState !== 'active' && (userId === 'root' || user.user_type === 'root')) throw new MockRpcError('Cannot disable root user')
      if (nextState !== 'active' && userId === state.account.user_id) throw new MockRpcError('Cannot disable yourself')
      user.state = nextState
      return { ok: true, user_id: userId, state: nextState, rbac_refreshed: true }
    }
    case 'user.change_password': {
      stringParam(params, 'new_password_hash')
      const userId = typeof params.user_id === 'string' ? params.user_id.toLowerCase() : state.account.user_id
      if (userId !== state.account.user_id) {
        if (userId === state.zone_owner) throw new MockRpcError("only the Zone owner changes the owner's password")
        requireAdmin(state)
      } else if (!effectiveOptions({ ...state.zone_users[userId], user_type: state.account.user_type }).allow_password_change) {
        throw new MockRpcError('This account is not allowed to change its password')
      }
      return { ok: true, user_id: userId }
    }
    case 'user.change_type': {
      requireAdmin(state)
      const userId = stringParam(params, 'user_id')
      const user = zoneUser(state, userId)
      const target = parseUserType(params.user_type)
      if (!target || !(ASSIGNABLE_USER_TYPES as readonly string[]).includes(target)) throw new MockRpcError(`Invalid user_type: ${String(params.user_type)}`)
      if (user.user_type === 'root') throw new MockRpcError('Cannot change root user type')
      user.user_type = target
      if (userId === state.account.user_id) state.account.user_type = target
      return { ok: true, user_id: userId, user_type: target }
    }
    case 'user.set_account_options': {
      requireAdmin(state)
      const userId = stringParam(params, 'user_id')
      const user = zoneUser(state, userId)
      const password = optionParam(params, 'allow_password_change')
      const contacts = optionParam(params, 'allow_contact_edit')
      if (password !== undefined) user.allow_password_change = password
      if (contacts !== undefined) user.allow_contact_edit = contacts
      return { ok: true, user_id: userId, ...effectiveOptions(user) }
    }
    case 'user.profile.set': {
      const profile = { ...state.account.profile }
      applyTextPatch(profile, params, PROFILE_TEXT_FIELDS)
      if (profile.avatar && !profile.avatar.startsWith('data:image/')) throw new MockRpcError('invalid avatar: expect a base64 image data URL')
      state.account.profile = profile
      return { ok: true, user_id: state.account.user_id, profile: userDetail(state).local_profile }
    }
    case 'zone.presentation.get':
      return zonePresentation(state)
    case 'zone.presentation.set': {
      if (!isAdmin(state.account)) {
        throw new MockRpcError('only Zone administrators can change the Zone display settings')
      }
      const settings: Record<string, string> = { ...state.zone_presentation }
      applyTextPatch(settings, params, ['display_name', 'description', 'icon'])
      state.zone_presentation = settings
      return zonePresentation(state)
    }
    case 'user.set_msg_tunnel': {
      const platform = stringParam(params, 'platform')
      const binding: UserTunnelBinding = {
        platform,
        account_id: stringParam(params, 'account_id'),
        ...(typeof params.display_id === 'string' ? { display_id: params.display_id } : {}),
        status: 'active',
      }
      const index = state.user_bindings.findIndex((item) => item.platform === platform)
      if (index >= 0) state.user_bindings[index] = binding
      else state.user_bindings.push(binding)
      return { ok: true, user_id: state.account.user_id, platform, total_bindings: state.user_bindings.length, contact: userDetail(state).local_profile.private_extra.system_contact }
    }
    case 'user.remove_msg_tunnel': {
      const platform = stringParam(params, 'platform')
      const before = state.user_bindings.length
      state.user_bindings = state.user_bindings.filter((item) => item.platform !== platform)
      if (state.user_bindings.length === before) throw new MockRpcError(`No binding for platform '${platform}' found on user '${state.account.user_id}'`)
      return { ok: true, user_id: state.account.user_id, platform, remaining_bindings: state.user_bindings.length, contact: userDetail(state).local_profile.private_extra.system_contact }
    }
    default:
      if (method.startsWith('user_group.')) return handleUserGroup(state, method, params)
      if (method === 'invoke.resolve' || method.startsWith('auth.') || method.startsWith('sso.') || method.startsWith('user.exclusive_invite.')) return handleSso(state, method, params)
      if (method.startsWith('apps.app_login.')) return handleAppLogin(state, method, params)
      if (method.startsWith('apps.availability.')) return handleAppAvailability(state, method, params)
      throw new MockRpcError(`Unknown method: ${method}`)
  }
}

export async function callMockControlPanel<T>(
  method: string,
  params: Record<string, unknown>,
): Promise<{ data: T | null; error: unknown }> {
  await new Promise((resolve) => window.setTimeout(resolve, 120))
  const state = loadState()
  advanceAll(state)
  try {
    const data = handle(state, method, params) as T
    saveState(state)
    return { data, error: null }
  } catch (error) {
    saveState(state)
    return { data: null, error }
  }
}

/** For the network mock: whether the signed-in mock account may edit its address book. */
export function mockContactEditAllowed(): boolean {
  const state = loadState()
  const facts = state.zone_users[state.account.user_id] ?? { user_type: state.account.user_type }
  return effectiveOptions({ ...facts, user_type: state.account.user_type }).allow_contact_edit
}

/** The signed-in account; null when the session is an External DID or there is none. */
export function mockCurrentAccount() {
  const state = loadState()
  if (sessionOf(state).kind !== 'account') return null
  const { account } = state
  return { user_id: account.user_id, user_name: account.user_name, user_type: account.user_type }
}

export function mockAppAccess() {
  const state = loadState()
  return { is_zone_owner: sessionOf(state).kind === 'account' && state.account.user_id === state.zone_owner, has_sn: state.has_sn }
}

export function mockZoneOwner(): string {
  return loadState().zone_owner
}

export function mockCurrentIdentity(): CurrentIdentity {
  return identityOf(loadState())
}

/** `/sso_logout` of the mock: the browser speaks for nobody until the next sign-in. */
export function mockEndSession() {
  const state = loadState()
  state.session = { kind: 'anonymous' }
  saveState(state)
}

/** For the MessageHub mock: whether a control-panel Agent may join groups (null when it is not one). */
export function mockAgentGroupAllowed(agentDid: string): boolean | null {
  const agent = liveAgents(loadState()).find((item) => item.agent_did === agentDid)
  return agent ? agent.settings.allow_group : null
}
