import { buckyos, getActiveSessionToken, RuntimeType } from 'buckyos'
import { OpenDanError, type LoginState, type OpenDanDataModel } from './datamodel'
import type { AgentProfile, LoaderStatus, RouteGroup } from './types'

const SERVICE_URL = '/api/opendan'

// In a zone the gateway admits this page's requests only with the zone login
// (the SSO cookies of this host) and answers the others with a redirect to the
// zone's login page, which a call cannot follow (another origin): it fails as
// "Failed to fetch". The login is gone for good once renewing it fails, e.g.
// after verify-hub restarted and forgot the refresh token: the zone then
// clears the cookies. The page says so instead of showing failed calls.
let loginLost = false
const loginListeners = new Set<() => void>()

const login: LoginState = {
  lost: () => loginLost,
  subscribe: (notify) => {
    loginListeners.add(notify)
    return () => loginListeners.delete(notify)
  },
}

const markLoginLost = () => {
  if (loginLost) return
  loginLost = true
  loginListeners.forEach((notify) => notify())
}

const gatewayWantsLogin = async (): Promise<boolean> => {
  try {
    const response = await fetch(SERVICE_URL, { headers: { accept: 'application/json' }, redirect: 'manual', cache: 'no-store' })
    return response.type === 'opaqueredirect'
  } catch {
    return false
  }
}

const LOGIN_LOST = 'the zone login has expired; sign in again'

// The session token of the zone login (SSO cookie -> /sso_refresh). The token
// is issued to the app that serves this page; the service names it on GET.
// Outside a zone (`--dev`) there is no app and nothing is checked. A failure
// means "no token"; that answer is kept for a while so polling does not retry
// the refresh on each call.
const NO_TOKEN_TTL_MS = 60_000
let sdkReady: Promise<boolean> | null = null
let noTokenUntil = 0

const initSdk = async (): Promise<boolean> => {
  const response = await fetch(SERVICE_URL, { headers: { accept: 'application/json' } })
  const { app_id: appId } = (await response.json()) as { app_id?: string | null }
  if (!appId) return false
  await buckyos.initBuckyOS(appId, {
    appId,
    zoneHost: window.location.host,
    defaultProtocol: `${window.location.protocol}//`,
    runtimeType: RuntimeType.Browser,
  })
  return true
}

export const sessionToken = async (): Promise<string | null> => {
  if (Date.now() < noTokenUntil) return null
  sdkReady ??= initSdk().catch(() => false)
  const token = (await sdkReady) ? await getActiveSessionToken().catch(() => null) : null
  if (!token) noTokenUntil = Date.now() + NO_TOKEN_TTL_MS
  return token || null
}

const toError = (error: unknown): OpenDanError => {
  const text = error instanceof Error ? error.message : String(error)
  const start = text.indexOf('{')
  if (start >= 0) {
    try {
      const wire = JSON.parse(text.slice(start)) as { kind?: unknown; message?: unknown }
      if (typeof wire.message === 'string') {
        return new OpenDanError(typeof wire.kind === 'string' ? wire.kind : 'other', wire.message)
      }
    } catch {
      // not the service's error object
    }
  }
  return new OpenDanError('transport', text)
}

export const createKrpcDataModel = (): OpenDanDataModel => {
  const client = new buckyos.kRPCClient(SERVICE_URL, null, null, { sessionTokenProvider: sessionToken })
  const call = async <T>(method: string, params: Record<string, unknown> = {}): Promise<T> => {
    if (loginLost) throw new OpenDanError('login_lost', LOGIN_LOST)
    try {
      return await client.call<T, Record<string, unknown>>(method, params)
    } catch (error) {
      const failure = toError(error)
      if (failure.kind === 'transport' && !loginLost && (await gatewayWantsLogin())) markLoginLost()
      throw loginLost ? new OpenDanError('login_lost', LOGIN_LOST) : failure
    }
  }

  // The Control Panel with the owner's own session, for what a read-only agent's runtime may not ask it.
  const controlPanel = async (method: string, params: Record<string, unknown>): Promise<void> => {
    const client = new buckyos.kRPCClient('/kapi/control-panel/', null, null, { sessionTokenProvider: sessionToken })
    try {
      await client.call<unknown, Record<string, unknown>>(method, params)
    } catch (error) {
      throw toError(error)
    }
  }

  // A service older than the home page answers `unknown method`.
  const optional = async <T>(method: string, fallback: () => T | Promise<T>): Promise<T> => {
    try {
      return await call<T>(method)
    } catch (error) {
      if (error instanceof OpenDanError && error.message.includes('unknown method')) return fallback()
      throw error
    }
  }

  return {
    source: 'krpc',
    login,
    loaderStatus: () => call('loader.status'),
    profile: () =>
      optional<AgentProfile>('agent.profile', async () => {
        const status = await call<LoaderStatus>('loader.status')
        return {
          agent_did: status.agent_did,
          agent_id: status.agent_id,
          display_name: status.agent_id,
          avatar: null,
          bio: '',
          owner_did: null,
          desktop_url: null,
          zone_agent_id: null,
          read_only: false,
          editable: false,
        }
      }).then((p) => ({ ...p, editable: p.editable ?? true })),
    setProfile: async (current, patch) => {
      if (!current.read_only || !current.zone_agent_id) return call<AgentProfile>('agent.profile_set', { ...patch }).then((p) => ({ ...p, editable: true }))
      await controlPanel('agent.profile.set', { agent_id: current.zone_agent_id, ...patch })
      return call<AgentProfile>('agent.profile').then((p) => ({ ...p, editable: true }))
    },
    msgTunnel: () => call('agent.msg_tunnel'),
    setMsgTunnel: async (current, botToken) => {
      const params = { platform: current.platform, bot_token: botToken }
      if (!current.read_only) return call('agent.msg_tunnel_set', params)
      await controlPanel('agent.set_msg_tunnel', { agent_id: current.agent_id, ...params })
      return call('agent.msg_tunnel')
    },
    removeMsgTunnel: async (current) => {
      const params = { platform: current.platform }
      if (!current.read_only) return call('agent.msg_tunnel_remove', params)
      await controlPanel('agent.remove_msg_tunnel', { agent_id: current.agent_id, ...params })
      return call('agent.msg_tunnel')
    },
    usageModels: () => optional('usage.models', () => null),
    uiBindings: () => optional('ui.bindings', () => []),
    workspaces: () => call('home.workspaces'),
    runtimes: () => call('runtimes.list'),
    checkWorkspace: (workspaceId) => call('workspaces.check', { workspace_id: workspaceId }),
    relocateWorkspace: (workspace, location) => call('workspaces.discover', {
      request: { location, expected_revision: workspace.revision, expected_workspace_id: workspace.workspace_id },
    }),
    createWorkspace: (request) => call('workspaces.create', { request }),
    importWorkspace: (request) => call('workspaces.import', { request }),
    setWorkspaceUrl: (workspace, url) => call('workspaces.update', {
      workspace_id: workspace.workspace_id,
      request: { expected_revision: workspace.revision, url },
    }),
    checkRuntime: (runtimeId) => call('runtimes.check', { runtime_id: runtimeId }),
    runtimeExtTools: (runtimeId) => call('runtimes.ext_tools', { runtime_id: runtimeId }),
    runtimeSettings: () => call('runtimes.settings'),
    setRuntimeSetting: (patch) => call('runtimes.settings_set', { ...patch }),
    runtimeImpact: (runtimeId) => call('runtimes.impact', { runtime_id: runtimeId }),
    removeRuntime: (runtimeId) => call('runtimes.remove', { runtime_id: runtimeId }),
    sessions: () => call('sessions.query'),
    activeSessions: () => call('activity.active', { limit: 50 }),
    session: (sid, worklog = 40) => call('session.read', { sid, worklog }),
    stopSession: (sid, scope, reason) => call('session.stop', { sid, scope, ...(reason ? { reason } : {}) }),
    resumeSession: (sid) => call('session.resume', { sid }),
    deleteSession: (sid) => call('sessions.delete', { sid }),
    decideSession: (sid, decision, note) => call('session.decide', { sid, decision, ...(note ? { note } : {}) }),
    setRouteGroup: (sid, routeGroup) => call('session.route_group', { sid, route_group: routeGroup }),
    routeGroups: async () => {
      // AICC with the same zone login (`/kapi/aicc`); outside a zone there is none.
      if (!(await sessionToken())) return null
      const aicc = new buckyos.kRPCClient('/kapi/aicc/', null, null, { sessionTokenProvider: sessionToken })
      try {
        return (await aicc.call<{ groups: RouteGroup[] }, Record<string, unknown>>('routing.groups.list', {})).groups ?? []
      } catch (error) {
        throw toError(error)
      }
    },
    postMessage: (sid, text) => call('session.post', { sid, text }),
    artifacts: () => call('artifacts.list'),
    artifactVersions: (aid) => call('artifacts.versions', { aid }),
    behaviors: async () => {
      const [revision, behaviors] = await Promise.all([
        call<string>('behaviors.revision'),
        call<[]>('behaviors.list'),
      ])
      return { revision, behaviors }
    },
    behavior: (name) => call('behaviors.get', { name }),
    identity: () => call('behaviors.identity'),
    queryMemory: (session, words) =>
      call('cognition.query', {
        session,
        query: { text: words.join(' '), tags: words, include_recent_perceptions: true, limit: 20 },
      }),
    memoryOverview: () => call('memory.overview'),
    memoryList: (layer, limit, cursor) => call('memory.list', { layer, limit, ...(cursor ? { cursor } : {}) }),
    memoryRead: async (reference) => ({ detail: await call('memory.read', { reference }) }),
    memoryForget: (reference, expectedRevision) =>
      call('memory.forget', { reference, ...(expectedRevision != null ? { expected_revision: expectedRevision } : {}) }),
    goals: () => call('goals.list'),
    goal: (goalId) => call('goals.get', { goal_id: goalId }),
    goalRevision: (goalId, revision) => call('goals.revision', { goal_id: goalId, revision }),
    goalChanges: (goalId, limit = 0) => call('goals.changes', { goal_id: goalId, limit }),
    goalState: (goalId) => call('goals.state', { goal_id: goalId }),
    goalSchedule: (goalId) => call('goals.schedule', { goal_id: goalId }),
    goalActivations: (goalId, epoch, limit = 0) =>
      call('goals.activations', { goal_id: goalId, query: { ...(epoch != null ? { epoch } : {}), limit } }),
    activateGoal: (goalId, reason) => call('goals.activate', { goal_id: goalId, ...(reason ? { reason } : {}) }),
    setGoalStatus: (goalId, status, reason) =>
      call('goals.set_status', { goal_id: goalId, request: { status, ...(reason ? { reason } : {}) } }),
    reopenGoal: (goalId, reason, freshState = false) =>
      call('goals.reopen', { goal_id: goalId, request: { reason, fresh_state: freshState } }),
    restartGoal: (goalId, reason, carryState = false) =>
      call('goals.restart', { goal_id: goalId, request: { reason, carry_state: carryState } }),
    deleteGoal: (goalId) => call('goals.delete', { goal_id: goalId }),
    reviseGoal: (goalId, request) => call('goals.revise', { goal_id: goalId, request }),
    setGoalCheck: (goalId, request) => call('goals.set_check', { goal_id: goalId, request }),
    goalCheckScript: (goalId, version) => call('goals.check_script', { goal_id: goalId, ...(version != null ? { version } : {}) }),
    goalStats: (goalId, periods) => call('goals.stats', { goal_id: goalId, periods }),
    goalJobs: (goalId) => call('goals.jobs', { goal_id: goalId }),
    goalJobRuns: (goalId, jobId, limit) => call('goals.job_runs', { goal_id: goalId, job_id: jobId, limit }),
    goalJobLog: (goalId, jobId, runId) => call('goals.job_log', { goal_id: goalId, job_id: jobId, run_id: runId }),
    runGoalJob: (goalId, jobId) => call('goals.job_run', { goal_id: goalId, job_id: jobId }),
    setGoalJobEnabled: (goalId, jobId, enabled) => call('goals.job_set_enabled', { goal_id: goalId, job_id: jobId, enabled }),
    rollbackGoalJob: (goalId, jobId, to) => call('goals.job_rollback', { goal_id: goalId, job_id: jobId, to }),
    deleteGoalJob: (goalId, jobId) => call('goals.job_delete', { goal_id: goalId, job_id: jobId }),
    skills: () => call('skills.list'),
    skillsState: () => call('skills.state'),
    uiSkills: () => call('skills.ui_get'),
    skillsStatus: (runtimeId) => call('skills.status', runtimeId ? { runtime_id: runtimeId } : {}),
    skillInstallPlan: (source, runtimeId) => call('skills.install_plan', { ...source, ...(runtimeId ? { runtime_id: runtimeId } : {}) }),
    skillDrafts: () => call('skills.drafts'),
    skillDraftFile: (slug, file) => call('skills.draft_file', { slug, file }),
    installSkills: (source, planDigest, replace = false) =>
      call('skills.install', { ...source, plan_digest: planDigest, ...(replace ? { replace: true } : {}) }),
    removeSkill: (kind, name) => call('skills.remove', { kind, name }),
    setSkillEnabled: (kind, name, enabled, reason) => call('skills.set_enabled', { kind, name, enabled, ...(reason ? { reason } : {}) }),
    setUiSkills: (names) => call('skills.ui_set', { names }),
    importSkill: (request) => call('skills.import', { ...request }),
    discardSkillDraft: (slug) => call('skills.draft_discard', { slug }),
    setSelfImprove: (duty, enabled) => call('skills.self_improve_set', { duty, enabled }),
  }
}
