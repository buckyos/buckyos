import type {
  ActiveSession,
  AgentProfile,
  ArtifactHead,
  ArtifactVersion,
  BehaviorMeta,
  Decision,
  GoalActivation,
  GoalChange,
  GoalCheckChange,
  GoalDefinition,
  GoalJob,
  GoalRevise,
  GoalSchedule,
  GoalState,
  GoalStats,
  GoalStatus,
  JobRequest,
  JobRun,
  JobView,
  MemoryDetail,
  MemoryLayer,
  MemoryOverview,
  MemoryPage,
  MemoryQueryResult,
  IdentityText,
  InstallPlan,
  KnownRuntime,
  RuntimeExtTools,
  KnownWorkspace,
  LoaderStatus,
  MsgTunnel,
  ProfilePatch,
  RegistryEntry,
  RouteGroup,
  RuntimeImpact,
  RuntimeSettingPatch,
  RuntimeSettings,
  SessionDetail,
  SkillDraft,
  SkillImportRequest,
  SkillKind,
  SkillMeta,
  SkillSource,
  SkillsState,
  SkillsStatus,
  StopScope,
  UiBinding,
  UiSkills,
  UsageByModel,
  WorkspaceCreateRequest,
  WorkspaceImportRequest,
  WorkspaceLocation,
} from './types'

export interface BehaviorCatalog {
  revision: string
  behaviors: BehaviorMeta[]
}

/** Whether the page still has the zone login its calls need. */
export interface LoginState {
  /** `true` once the zone turns this page away: only a new sign-in helps. */
  lost(): boolean
  subscribe(notify: () => void): () => void
}

export interface OpenDanDataModel {
  readonly source: 'mock' | 'krpc'
  readonly login: LoginState

  loaderStatus(): Promise<LoaderStatus>

  profile(): Promise<AgentProfile>
  setProfile(current: AgentProfile, patch: ProfilePatch): Promise<AgentProfile>
  msgTunnel(): Promise<MsgTunnel>
  /** Checks the token with Telegram first: fails with kind `telegram_bot_invalid`, `owner_identity_missing`, … */
  setMsgTunnel(current: MsgTunnel, botToken: string): Promise<MsgTunnel>
  removeMsgTunnel(current: MsgTunnel): Promise<MsgTunnel>
  /** `null`: the service does not record usage by model. */
  usageModels(): Promise<UsageByModel | null>
  uiBindings(): Promise<UiBinding[]>
  workspaces(): Promise<KnownWorkspace[]>
  runtimes(): Promise<KnownRuntime[]>
  checkWorkspace(workspaceId: string): Promise<KnownWorkspace>
  relocateWorkspace(workspace: KnownWorkspace, location: WorkspaceLocation): Promise<KnownWorkspace>
  createWorkspace(request: WorkspaceCreateRequest): Promise<KnownWorkspace>
  importWorkspace(request: WorkspaceImportRequest): Promise<KnownWorkspace>
  /** `''` clears the project URL. */
  setWorkspaceUrl(workspace: KnownWorkspace, url: string): Promise<KnownWorkspace>
  checkRuntime(runtimeId: string): Promise<KnownRuntime>
  runtimeExtTools(runtimeId: string): Promise<RuntimeExtTools>
  runtimeSettings(): Promise<RuntimeSettings>
  setRuntimeSetting(patch: RuntimeSettingPatch): Promise<RuntimeSettings>
  runtimeImpact(runtimeId: string): Promise<RuntimeImpact>
  removeRuntime(runtimeId: string): Promise<RuntimeSettings>

  sessions(): Promise<RegistryEntry[]>
  activeSessions(): Promise<ActiveSession[]>
  session(sid: string, worklog?: number): Promise<SessionDetail>

  /** `turn`: the message being handled. `session`: a work ends; a Goal session's Goal goes dormant; a UI session refuses. */
  stopSession(sid: string, scope: StopScope, reason?: string): Promise<{ index: number }>
  /** Also resumes the sub sessions paused with it. */
  resumeSession(sid: string): Promise<{ index: number }>
  /** A finished work with all its (finished) descendants. */
  deleteSession(sid: string): Promise<{ deleted: string[] }>
  decideSession(sid: string, decision: Decision, note?: string): Promise<{ index: number }>
  /** `null` clears it: the session follows its parent's group, else the App binding and the user's own table. */
  setRouteGroup(sid: string, routeGroup: string | null): Promise<{ index: number }>
  /** The signed-in user's AICC routing groups; `null`: AICC cannot be reached from here. */
  routeGroups(): Promise<RouteGroup[] | null>
  postMessage(sid: string, text: string): Promise<{ index: number; key: string }>

  artifacts(): Promise<ArtifactHead[]>
  artifactVersions(aid: string): Promise<ArtifactVersion[]>
  behaviors(): Promise<BehaviorCatalog>
  behavior(name: string): Promise<unknown>
  identity(): Promise<IdentityText>
  /** What session `session` finds in Memory for `words` (its grants decide what is visible). */
  queryMemory(session: string, words: string[]): Promise<MemoryQueryResult>

  memoryOverview(): Promise<MemoryOverview>
  memoryList(layer: MemoryLayer, limit: number, cursor?: string): Promise<MemoryPage>
  memoryRead(reference: string): Promise<MemoryDetail>
  /** Fails with kind `busy` while the consolidation holds Memory. */
  memoryForget(reference: string, expectedRevision?: number): Promise<unknown>

  goals(): Promise<GoalDefinition[]>
  /** `null`: no such Goal (or revision). */
  goal(goalId: string): Promise<GoalDefinition | null>
  goalRevision(goalId: string, revision: number): Promise<GoalDefinition | null>
  /** The newest `limit` changes, oldest first (0: all). */
  goalChanges(goalId: string, limit?: number): Promise<GoalChange[]>
  goalState(goalId: string): Promise<GoalState | null>
  goalSchedule(goalId: string): Promise<GoalSchedule | null>
  /** The newest `limit` Activations (of one epoch), oldest first. */
  goalActivations(goalId: string, epoch?: number, limit?: number): Promise<GoalActivation[]>
  activateGoal(goalId: string, reason?: string): Promise<{ index: number; key: string }>
  setGoalStatus(goalId: string, status: GoalStatus, reason?: string): Promise<GoalDefinition>
  reopenGoal(goalId: string, reason: string, freshState?: boolean): Promise<GoalDefinition>
  restartGoal(goalId: string, reason: string, carryState?: boolean): Promise<GoalDefinition>
  deleteGoal(goalId: string): Promise<{ goal_id: string; sessions: string[] }>
  /** Fails with kind `goal_conflict` when the Goal is no longer at `expected_revision`. A `schedule` keeps its `check`. */
  reviseGoal(goalId: string, request: GoalRevise): Promise<GoalDefinition>
  /** The check script, the timetable and the context; not a content revision. */
  setGoalCheck(goalId: string, request: GoalCheckChange): Promise<GoalDefinition>
  /** Source of a version of the check script (default: the current one); `null`: none. */
  goalCheckScript(goalId: string, version?: number): Promise<string | null>
  /** The last `periods` statistics periods, oldest first. */
  goalStats(goalId: string, periods: number): Promise<GoalStats>
  goalJobs(goalId: string): Promise<JobView[]>
  /** The newest `limit` runs of a job, oldest first. */
  goalJobRuns(goalId: string, jobId: string, limit: number): Promise<JobRun[]>
  /** The end of what a run printed; `null`: none is kept. */
  goalJobLog(goalId: string, jobId: string, runId: string): Promise<string | null>
  /** Asks the host for a run; fails for a job that is switched off and a Goal that is not active. */
  runGoalJob(goalId: string, jobId: string): Promise<JobRequest>
  setGoalJobEnabled(goalId: string, jobId: string, enabled: boolean): Promise<GoalJob>
  rollbackGoalJob(goalId: string, jobId: string, to: number): Promise<GoalJob>
  deleteGoalJob(goalId: string, jobId: string): Promise<unknown>

  skills(): Promise<SkillMeta[]>
  skillsState(): Promise<SkillsState>
  uiSkills(): Promise<UiSkills>
  /** Probes the runtime (default: the private one): it can take seconds. */
  skillsStatus(runtimeId?: string): Promise<SkillsStatus>
  /** What installing would do; nothing is written. `runtimeId`: where the manuals' commands are checked. */
  skillInstallPlan(source: SkillSource, runtimeId?: string): Promise<InstallPlan>
  skillDrafts(): Promise<SkillDraft[]>
  skillDraftFile(slug: string, file: string): Promise<{ text: string }>
  // Owner only.
  installSkills(source: SkillSource, planDigest: string, replace?: boolean): Promise<unknown>
  removeSkill(kind: SkillKind, name: string): Promise<unknown>
  setSkillEnabled(kind: SkillKind, name: string, enabled: boolean, reason?: string): Promise<SkillMeta>
  /** `null`: back to the agent package's set. */
  setUiSkills(names: string[] | null): Promise<UiSkills>
  /** The agent writes a draft from the text; it appears in `skillDrafts` when the session is done. */
  importSkill(request: SkillImportRequest): Promise<{ session_id: string; inbox?: unknown }>
  discardSkillDraft(slug: string): Promise<unknown>
  /** A duty of the self improvement Goal on or off. */
  setSelfImprove(duty: string, enabled: boolean): Promise<{ self_improve?: Record<string, boolean> }>
}

export class OpenDanError extends Error {
  readonly kind: string

  constructor(kind: string, message: string) {
    super(message)
    this.kind = kind
  }
}
