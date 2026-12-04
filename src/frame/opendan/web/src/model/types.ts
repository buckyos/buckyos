export type SessionKind = 'ui' | 'work' | 'goal'
export type RunState = 'created' | 'ready' | 'running' | 'waiting' | 'finished'
export type Outcome = 'succeeded' | 'failed' | 'stopped'
export type Acceptance = 'n/a' | 'pending' | 'accepted' | 'discarded'
export type TurnStatus = 'completed' | 'failed' | 'budget_exhausted' | 'stopped'
export type OutboxStatus = 'pending' | 'sent' | 'failed'
export type Decision = 'accept' | 'discard'
/** `user`: the owner; `parent`: with its parent session; `interrupted`: the host restarted; `goal`: with its dormant Goal; `budget`: its Goal's budget ran out. */
export type PauseSource = 'user' | 'parent' | 'interrupted' | 'goal' | 'budget'
export type StopScope = 'turn' | 'session'

export interface Touching {
  kind: string
  ref: string
  mode: string
  since_ms: number
}

export interface Activity {
  summary: string
  touching?: Touching[]
  heartbeat_ms: number
}

export interface SessionStatus {
  rev: number
  run_state: RunState
  outcome?: Outcome
  acceptance: Acceptance
  one_line_status: string
  report_brief: string
  pending_decision?: unknown
  /** Waiting, and only someone's input can move it. */
  needs_input?: boolean
  turn_open?: boolean
  /** It infers no more until resumed; the value says what paused it. */
  paused?: PauseSource
  /** Backing off after retryable errors: it infers again from then on (epoch ms). */
  retry_not_before_ms?: number
  activity: Activity
  last_runner?: { runner_id: string; host?: string; pid: number; lock_epoch: number; at_ms: number }
  last_error?: unknown
  updated_at_ms: number
}

export interface Origin {
  parent_session?: string
  intent_ref?: string
  reason_messages?: string[]
  report?: string
  created_by_call?: string
  /** The Goal whose activation started this work. */
  goal?: { goal_id: string; revision?: number; epoch?: number; activation_seq?: number; at_ms?: number }
}

export interface RegistryEntry {
  session_id: string
  kind: SessionKind
  class: string
  created_by: { principal: string; via: string }
  idempotency_key?: string
  route_key?: string
  driver: { principal: string }
  location: string
  input_queue?: string
  wake_event?: string
  agent_access: 'full' | 'status_only'
  origin?: Origin
  workspace?: WorkspaceRef
  artifact_id?: string
  objective: string
  scope?: { objects?: string[]; paths?: string[] }
  status: SessionStatus
  unreachable?: boolean
  /** The runtime an unfinished session is on, and why it cannot be used now. */
  runtime_id?: string
  runtime_unavailable?: string
  location_rev: number
}

export interface OpenTurn {
  index: number
  run_id: string
  input_seq: number
  hook?: string
  inputs?: string[]
  at_ms: number
}

export interface ChildCall {
  mode: 'switch_context' | 'create_sub_context' | 'fork'
  behavior: string
  trigger: { kind: 'behavior' } | { kind: 'tool'; call_id: string; task_id: string }
  task?: string
}

export interface ProcessFrame {
  entry: string
  role: 'parked' | 'caller'
  call?: ChildCall
  run_id: string
  turns: unknown[]
}

export interface PendingEventVersion {
  seq: number | null
  key: string
  event: string
  summary: string
  data_ref: string | null
  received_at_ms: number
}

export interface PendingEvent {
  subscription_id: string | null
  source: { kind: string; id: string }
  latest: PendingEventVersion | null
  terminal: PendingEventVersion | null
  superseded: number
}

export interface OutboxEntry {
  key: string
  msg: unknown
  turn: number
  purpose?: 'reply' | 'placeholder' | 'final_edit' | 'notice'
  status: OutboxStatus
  msg_id?: string
  deliveries?: string[]
  error?: string
  attempts: number
  updated_at_ms: number
}

/** An answer that did not come from the usecase's own model (AICC `route_trace.fallback`), once per usecase and model. */
export interface RouteFallbackNote {
  /** `coverage`: the usecase has no model, the fallback LLM answered. `unavailable`: its model failed, another one answered. */
  kind: 'coverage' | 'unavailable'
  usecase: string
  model: string
  replaced?: string
  turn?: number
  at_ms: number
}

/** An AICC routing group of the signed-in user (`routing.groups.list`). */
export interface RouteGroup {
  group_id: string
  name: string
  version: number
  updated_at_ms: number
  app_ids?: string[]
}

export interface SessionState {
  schema: string
  rev: number
  writer?: { runner_id: string; principal: string; host?: string; pid: number; lock_epoch: number }
  run_state: RunState
  /** Sub sessions a waiting session must hear from. */
  wait_children?: string[]
  outcome?: Outcome
  acceptance: Acceptance
  result?: unknown
  turn_seq: number
  open_turn?: OpenTurn
  turns_completed: number
  current_behavior?: string
  process_entry?: string
  process_stack?: ProcessFrame[]
  live_run: { run_id: string } | null
  last_run: string | null
  pending_events?: PendingEvent[]
  reply?: unknown
  outbox?: OutboxEntry[]
  watched_tasks?: string[]
  activity: Activity
  one_line_status: string
  last_error?: unknown
  pending_decision?: unknown
  stop_requested: boolean
  route_fallbacks?: RouteFallbackNote[]
  updated_at_ms: number
}

// `seq` plus a body tagged by `t` (created, turn_started, input_batch,
// user_message, assistant_message, step, action_result, outcome, turn_ended,
// compaction, decide, input_rejected, event_dropped, control_applied).
export interface WorklogEntry {
  seq: number
  t: string
  [field: string]: unknown
}

export interface LockInfo {
  resource: string
  epoch: number
  holder: { runner_id: string; principal: string; host?: string; pid: number; runtime_id?: string }
  acquired_at_ms: number
  released_at_ms: number | null
}

export interface Binding {
  schema: string
  target: unknown
  runtime_id: string
  /** `native | node_executor`: how the working runtime is reached. */
  connector: string
  workdir: string
  bound_at_ms: number
  bound_by: string
  workspace?: WorkspaceBinding | null
}

// Tagged by `kind`: idle, finished, outcomes_handled, turn_closed, turn_open,
// busy, run_busy, not_driver, unregistered, bind_failed, lease_lost, error, …
export interface DriveResult {
  kind: string
  [field: string]: unknown
}

export interface HostedStatus {
  session_id: string
  class: string
  loaded: boolean
  loaded_at_ms: number
  drives: number
  last_result?: DriveResult
  last_result_at_ms: number
  idle_unload_secs: number | null
  reason: string
}

export interface SessionConfigSummary {
  session: unknown
  runtime: unknown
  workspace: unknown
  workspace_binding?: WorkspaceBinding | null
  subscriptions: unknown
  /** The session's own routing group. */
  route_group?: string | null
  channels: unknown
  behavior: string
  frozen: { catalog_rev: string; frozen_at_ms: number; frozen_by: string; behaviors: string[] } | null
}

export interface SessionDetail {
  entry: RegistryEntry
  state?: SessionState
  report?: string
  worklog?: WorklogEntry[]
  note?: string
  config?: SessionConfigSummary
  binding?: Binding | null
  statistics?: Record<string, number> | null
  runs?: string[]
  lease_holder?: LockInfo | null
  children: string[]
  hosted: HostedStatus | null
  /** The routing group in force: the session's own or the nearest parent's. */
  route_group?: { group_id: string; session_id: string } | null
}

export interface ActiveSession {
  session_id: string
  kind: SessionKind
  run_state: RunState
  objective: string
  activity: Activity
  relation: 'same_target' | 'overlap' | 'other'
  overlap: string[]
  possibly_interrupted: boolean
  driver: string
}

export interface WorkspaceRef {
  workspace_id: string
  access?: 'read_write' | 'read_only'
}

export interface WorkspaceLocation {
  runtime_id: string
  directory: string
}

export interface WorkspaceBinding extends WorkspaceRef {
  runtime_host: string
  revision: number
  location_revision: number
  location: WorkspaceLocation
}

/** A runtime the agent's sessions and workspaces may use (`state/runtimes/`, record version 5). */
export type ComputerAccess = 'none' | 'observe' | 'control'

/** How a runtime is reached: the record's only type tag. */
export type RuntimeConnector =
  | { type: 'native'; aliases?: string[]; computer?: { endpoint: string; node_did: string; profile_id: string; access: ComputerAccess } }
  | { type: 'node_executor'; node_did?: string | null; executor_id?: string | null; profile_id: string }
  | { type: 'ssh'; host: string; user?: string | null; port?: number | null; identity_file?: string | null }

/** Where a check found a command and who provides it; `version` comes from a full check only. */
export interface ResolvedCommand {
  path: string
  version?: string | null
  provided_by: 'buckyos_root' | 'exttools' | 'agent' | 'dev' | 'system'
  stub?: boolean
}

/** A check of commands on the runtime (`check --commands`, skill installation). */
export interface ToolsCheck {
  checked_at_ms: number
  present: string[]
  missing: string[]
  resolved?: Record<string, ResolvedCommand>
  error?: string | null
}

/** The extended layer of a runtime, whatever it declares. */
export interface ExtCheck {
  status: 'ok' | 'partial' | 'none' | 'system'
  missing: string[]
  system: string[]
  /** Commands that are there and wait for their online item to be downloaded; not missing. */
  waiting?: string[]
}

/** The last check of a runtime's tools against its declaration: a hint, never the declaration. */
export interface BaselineCheck {
  checked_at_ms: number
  level?: RuntimeBaseline
  missing: string[]
  unmanaged?: string[]
  resolved?: Record<string, ResolvedCommand>
  ext?: ExtCheck | null
  ok: boolean
  error?: string | null
}

/** What the machine can do (learned when it is checked; `baseline` is declared). */
export interface RuntimeCaps {
  os: string
  arch: string
  shell: string
  desktop: boolean
  desktop_error?: string
  identity_mode?: string | null
  baseline: RuntimeBaseline
  /** `$BUCKYOS_ROOT` of that machine as its executor reports it. */
  buckyos_root?: string | null
  baseline_check?: BaselineCheck | null
  tools_check?: ToolsCheck | null
}

/** What this runtime allows: its own configuration, with the daemon URL's term. */
export interface RuntimeGrant {
  ops: string[]
  roots: string[]
  computer: ComputerAccess
  expires_at_ms?: number | null
}

export interface RuntimeUsage {
  sessions_total: number
  last_used_at_ms?: number | null
  last_session_id?: string | null
  workspaces: number
}

export interface KnownRuntime {
  version: number
  runtime_id: string
  name: string
  desc: string
  runtime_host: string
  connector: RuntimeConnector
  /** Switched on in the owner's settings. */
  enabled: boolean
  caps: RuntimeCaps
  grant: RuntimeGrant
  availability: 'available' | 'runtime_unavailable' | 'permission_denied'
  builtin: boolean
  /** The owner's default runtime: the owner's machine; it may also be the private runtime. */
  default: boolean
  /** `retired`: withdrawn, expired or unregistered; kept for its history. */
  lifecycle: 'active' | 'retired'
  usage: RuntimeUsage
  revision: number
  registered_by: string
  registered_at_ms: number
  updated_at_ms: number
  checked_at_ms: number | null
  last_error: string | null
}

export interface KnownWorkspace {
  version: number
  runtime_host: string
  workspace_id: string
  name: string
  description: string
  /** The project this directory is a working copy of (http/https), or null. */
  url: string | null
  location: WorkspaceLocation
  usage: 'private' | 'collaborative'
  lifecycle: 'active' | 'archived'
  availability: 'available' | 'missing' | 'runtime_unavailable' | 'permission_denied' | 'invalid_metadata' | 'conflict'
  revision: number
  location_revision: number
  updated_at_ms: number
  checked_at_ms: number | null
  source_session: string | null
  conflict: { code: string; message: string; candidate: WorkspaceLocation; at_ms: number } | null
  last_error: string | null
}

export interface WorkspaceCreateRequest {
  operation_id: string
  name: string
  description: string
  url: string | null
  location: WorkspaceLocation
}

export interface WorkspaceImportRequest {
  operation_id: string
  name: string | null
  description: string
  url: string | null
  location: WorkspaceLocation
}

/** `runtimes.ext_tools`: what the node's reconciler installed under a runtime's `tools/`. An Agent only ever reads this. */
export interface RuntimeExtTools {
  runtime_id: string
  tools_root: string
  /** `node_volume`: a worker's view of its node's tools volume. */
  managed_by: 'node' | 'node_volume'
  packages: Record<string, { version: string; origin: 'seed' | 'desired'; commands: Record<string, string> }>
}

export type RuntimeBaseline = 'standard' | 'extended'

export interface RuntimeSettings {
  runtimes: Record<string, { enabled: boolean; target: unknown }>
  default_runtime_id: string
  /** The owner's choice; it stays while that runtime is switched off. */
  configured_default_runtime_id: string | null
}

export interface RuntimeSettingPatch {
  runtime_id: string
  enabled?: boolean
  default?: boolean
}

/** `runtimes.impact`: what switching a runtime off or removing it touches. */
export interface RuntimeImpact {
  runtime_id: string
  owner_default: boolean
  /** Sessions that started run on it and it is usable: it cannot be switched off or removed now. */
  blocking: boolean
  running_sessions: string[]
  active_sessions: { session_id: string; kind: SessionKind; class: string; title: string; run_state: string }[]
  pending_todos: { session_id: string; todo_id: string; title: string; status: string }[]
  workspaces: { workspace_id: string; name: string; directory: string; lifecycle: string }[]
  usage: RuntimeUsage
}

export interface ArtifactHead {
  aid: string
  workspace?: WorkspaceRef
  head: string | null
  rev: number
  updated_at_ms: number
}

export interface ArtifactVersion {
  ver: string
  session: string
  base: string | null
  state: 'produced' | 'accepted' | 'discarded'
  outputs?: string[]
  workspace_ref?: unknown
  side_effects?: { call_id: string; tool: string; note: string }[]
  updated_at_ms: number
}

export interface BehaviorMeta {
  name: string
  objective?: string
  next?: string[]
}

export interface IdentityText {
  role?: string
  self?: string
  i18n?: Record<string, string>
}

/** A Memory clue (`libopendan::memory::Hint`), as far as the page shows it. */
export interface Hint {
  layer: 'cognition' | 'perception' | 'clarification'
  /** `item_x@3`, or `<sid>:<seq>` for a note not yet consolidated. */
  reference: string
  id: string
  summary: string
  kind?: string
  state: string
  observed_at?: string
  session_id?: string
}

/** `cognition.query` (an active Memory query as one session). */
export interface MemoryQueryResult {
  status: 'not_triggered' | 'recalled' | 'unchanged'
  cognitions: Hint[]
  recent_perceptions: Hint[]
  pending_in_scope: number
}

export interface ModuleStatus {
  name: string
  enabled: boolean
  running: boolean
  note?: string
}

export interface InboxStatus {
  route_key: string
  session_id?: string
  delivered: number
  dropped: number
  held?: string
  last_at_ms: number
}

export interface LoaderStatus {
  agent_did: string
  agent_id: string
  who: string
  agent_root: string
  started_at_ms: number
  now_ms: number
  authentication: {
    state: 'ready' | 'retry_pending' | 'unavailable' | 'reauthorization_required'
    last_error: string | null
    error_code: string | null
    since: number | null
    next_retry_time: number | null
  } | null
  modules: ModuleStatus[]
  hosted: HostedStatus[]
  ui: { scans: number; last_scan_ms: number; last_error?: string; inboxes: InboxStatus[] } | null
  errors: { at_ms: number; source: string; message: string }[]
}

// The agent's profile record in the zone; without a nickname `display_name`
// is the agent's user name. `owner_did` / `desktop_url` are null outside a
// zone. `editable` is false when the service is too old to keep a profile.
export interface AgentProfile {
  agent_did: string
  agent_id: string
  display_name: string
  avatar: string | null
  bio: string
  owner_did: string | null
  desktop_url: string | null
  /** The control panel's id of this Agent; null outside a Zone. */
  zone_agent_id: string | null
  /** A read-only Agent's runtime may not write its profile: the owner's own session asks the control panel. */
  read_only: boolean
  editable: boolean
}

export interface ProfilePatch {
  display_name?: string
  avatar?: string
  bio?: string
}

export type MsgTunnelState = 'none' | 'pending' | 'bound' | 'failed' | 'skipped'

// The agent's external message channel (only Telegram for now). The bot token
// is never read back. A bot is bound only for an owner whose profile has a
// Telegram account. A read-only agent's runtime may not change its channel:
// the owner's own session asks the control panel for it (`agent_id`).
export interface MsgTunnel {
  agent_id: string
  platform: 'telegram'
  /** The bound bot's Telegram id; null: no bot is bound. */
  bot_account_id: string | null
  state: MsgTunnelState
  owner_identity: boolean
  read_only: boolean
}

export interface TokenCount {
  input: number
  output: number
  total: number
}

export interface ModelUsage {
  model: string
  hour: TokenCount
  day: TokenCount
  all: TokenCount
}

export interface UsageByModel {
  now_ms: number
  since_ms: number | null
  models: ModelUsage[]
}

// The conversation a UI session answers: the peer (or group) and the
// conversation's session id on that side.
export interface UiBinding {
  session_id: string
  to: string
  to_session?: string | null
  kind: string
}

// Goals (`state/goals/<goal_id>/`), mirroring lib_opendan/src/protocol/goal.rs.
export type GoalLifecycle = 'achieve' | 'maintain'
export type GoalStatus = 'active' | 'paused' | 'achieved' | 'archived'
export type EpochStart = 'created' | 'reopened' | 'restarted'
export type EpochEnd = 'archived' | 'achieved' | 'restarted'
export type ActivationReasonKind = 'created' | 'scheduled' | 'child' | 'feedback' | 'manual' | 'reopened' | 'restarted' | 'event' | 'answer' | 'guarantee'
export type ActivationOutcome = 'completed' | 'failed' | 'budget_exhausted' | 'stopped' | 'needs_input'
export type ActivationDecision = 'no_action' | 'acted' | 'created_work' | 'needs_info' | 'unknown'
export type GoalQuestionStatus = 'open' | 'answered' | 'dismissed' | 'expired' | 'canceled'
export type ReceiptStage = 'prepared' | 'memory_committed' | 'published' | 'completed' | 'failed'
export type CandidateKind = 'goal' | 'schedule'
export type CandidateStatus = 'proposed' | 'needs_confirmation' | 'approved' | 'materializing' | 'created' | 'linked' | 'rejected' | 'expired' | 'blocked'

/** `extensions.opendan`: the host's trusted marks of a Goal. */
export interface OpendanGoalExtension {
  builtin?: string
  policy_version: number
  capabilities?: string[]
  records_perception?: boolean
}

export interface GoalScope {
  objects?: string[]
  paths?: string[]
  workspace?: string
}

export interface GoalSkill {
  name: string
  ref?: string
  version?: string
  note?: string
}

export interface ActivationBudget {
  max_total_tokens?: number
  max_runs?: number
  max_wall_secs?: number
}

export interface PeriodBudget {
  window_secs?: number
  max_total_tokens?: number
  max_activations?: number
  max_works?: number
}

export interface GoalBudget {
  activation?: ActivationBudget
  period?: PeriodBudget
}

/** `state/goals/<id>/checks/<version>.ts`. */
export interface GoalCheckScript {
  version: number
  sha256: string
  /** `package:<path>` | `owner` | `ui_session:<sid>` | `goal_session:<sid>`. */
  source: string
  /** The package script a built-in Goal started from: what "restore" copies again. */
  package?: string
  updated_at_ms: number
}

/** The gates of a run opportunity: hard guarantee, hard interval, period budget (`GoalBudget`) and the check. */
export interface GoalScheduleSpec {
  /** Check timetable (at least 60). */
  every_secs?: number
  cron?: string
  /** IANA zone of `cron`. */
  timezone?: string
  /** Changed through `goals.set_check` only. */
  check?: GoalCheckScript
  /** Absent: the agent's default. */
  min_interval_secs?: number
  /** Absent: the agent's default; 0: off. */
  guarantee_secs?: number
  start_on_create?: boolean
  /** Absent: the agent's default. Changed through `goals.set_check` only. */
  context?: GoalContext
}

/** What an Activation starts with besides its header: nothing, or the history of the Goal Session. */
export type GoalContext = 'fresh' | 'carry'

export interface GoalRevise {
  expected_revision: number
  reason?: string
  budget?: GoalBudget
  schedule?: GoalScheduleSpec
}

/** A change of the check script, the timetable or the context (not a content revision). */
export interface GoalCheckChange {
  script?: string
  restore_package?: boolean
  clear_script?: boolean
  every_secs?: number
  cron?: string
  timezone?: string
  context?: GoalContext
  reason?: string
}

export interface GoalEpoch {
  epoch: number
  sid: string
  started_at_ms: number
  start: EpochStart
  reason?: string
  keep?: 'all' | 'facts'
  ended_at_ms?: number
  end?: EpochEnd
  end_reason?: string
}

export interface GoalDefinition {
  schema: string
  goal_id: string
  revision: number
  change_seq?: number
  title: string
  objective: string
  scope?: GoalScope
  lifecycle?: GoalLifecycle
  achieved_when?: string
  healthy_state?: string
  distance_evaluation?: string
  constraints?: string[]
  initial_skills?: GoalSkill[]
  owner: string
  /** `work`: the Work that created it. */
  created_by: { principal: string; via: string; work?: string }
  beneficiaries?: string[]
  budget?: GoalBudget
  schedule?: GoalScheduleSpec
  behavior?: string
  status: GoalStatus
  status_changed_at_ms?: number
  status_reason?: string
  status_by?: string
  session: { epoch: number; sid: string }
  epochs?: GoalEpoch[]
  idempotency_key?: string
  created_at_ms: number
  updated_at_ms?: number
  extensions?: Record<string, unknown>
}

export interface GoalChange {
  seq: number
  at_ms: number
  kind: string
  who: string
  via: string
  reason?: string
  revision?: number
  epoch?: number
  detail?: unknown
}

export interface ActivationReason {
  kind: ActivationReasonKind
  key: string
  ref?: string
  missed?: number
  note?: string
}

export interface ActivationCost {
  runs?: number
  total_tokens?: number
}

export interface GoalActivation {
  schema: string
  goal_id: string
  epoch: number
  seq: number
  session_id: string
  goal_revision: number
  started_at_ms: number
  ended_at_ms: number
  reasons?: ActivationReason[]
  outcome: ActivationOutcome
  decision: ActivationDecision
  summary?: string
  report_ref?: string
  works_created?: string[]
  works_absorbed?: string[]
  cost?: ActivationCost
  end_reason?: string
  result?: unknown
}

export interface LastActivation {
  epoch: number
  seq: number
  at_ms: number
  reasons?: ActivationReason[]
  outcome: ActivationOutcome
  decision: ActivationDecision
  summary?: string
}

export interface GoalDistance {
  text: string
  observed_at_ms?: number
  evidence_refs?: string[]
  unknowns?: string[]
}

export interface GoalQuestion {
  text: string
  at_ms: number
  epoch: number
  activation: number
  notify_id?: string
  status?: GoalQuestionStatus
  answer?: string
  candidate_id?: string
  /** Absent: free text only. */
  options?: { id: string; label: string }[]
  /** Free text is taken besides the options. */
  allow_text?: boolean
}

export interface GoalWork {
  sid: string
  objective?: string
  epoch: number
  created_in_activation: number
  goal_revision: number
}

export interface RecentWork {
  sid: string
  outcome?: Outcome
  one_line_status?: string
  report_ref?: string
  absorbed_in: [number, number]
}

export interface GoalUsage {
  period_start_ms: number
  tokens?: number
  activations?: number
  works?: number
  work_tokens?: number
  job_tokens?: number
}

export interface ConsolidationReceipt {
  operation_id: string
  epoch: number
  activation: number
  batch_id: string
  graph_seq: number
  refs?: string[]
  batch: unknown
  plan?: unknown
  stage: ReceiptStage
  memory_occasion?: string
  operations?: number
  dispositions?: number
  cleanup_pending?: boolean
  created_at_ms: number
  updated_at_ms?: number
  last_error?: string
}

export interface MaintenanceCandidate {
  candidate_id: string
  revision: number
  kind: CandidateKind
  semantic_key: string
  title: string
  action: string
  scope?: string[]
  source_refs?: string[]
  evidence_refs?: string[]
  intent_basis: string
  authorization_ref?: string
  missing_fields?: string[]
  proposed?: unknown
  estimated_budget?: string
  expected_effects?: string[]
  status: CandidateStatus
  question_id?: string
  notify_id?: string
  approved_revision?: number
  approved_by?: string
  approved_at_ms?: number
  linked_id?: string
  operation_key?: string
  last_error?: string
  retry_at_ms?: number
  created_at_ms: number
  updated_at_ms?: number
  review_at_ms?: number
  expires_at_ms?: number
}

export interface MaintenanceState {
  receipts?: ConsolidationReceipt[]
  candidates?: MaintenanceCandidate[]
  last_successful_consolidation_at_ms?: number
  consolidations?: number
  operations?: number
  dispositions?: number
  abandoned_batches?: number
  last_error?: string
}

export type HoldReason = 'min_interval' | 'period_budget' | 'agent_budget'

/** Events waiting for the gate right now. */
export interface GoalHold {
  reason: HoldReason
  since_ms: number
  until_ms?: number
  checked_at_ms: number
}

/** Events the gate held in the current period. */
export interface GoalHolds {
  period_start_ms: number
  min_interval: number
  budget: number
}

export interface GoalState {
  schema: string
  goal_id: string
  rev: number
  epoch: number
  goal_revision_seen?: number
  last_activation?: LastActivation
  distance?: GoalDistance
  pending?: string[]
  questions?: GoalQuestion[]
  active_works?: GoalWork[]
  absorbed?: string[]
  recent_works?: RecentWork[]
  current_skills?: GoalSkill[]
  usage: GoalUsage
  /** Activations in a row that ended `no_action`. */
  consecutive_no_action: number
  /** Activations in a row that failed, ran out of budget or left no valid result. */
  activations_failed_in_a_row: number
  /** Work taken in that did not succeed, in a row. */
  works_failed_in_a_row: number
  holding?: GoalHold
  holds: GoalHolds
  last_error?: unknown
  maintenance?: MaintenanceState
  updated_at_ms?: number
}

export interface PendingFire {
  slot: number
  key: string
  missed: number
}

export type CheckOutcome = 'true' | 'false' | 'error'

/** The last check the host ran. */
export interface CheckRecord {
  at_ms: number
  outcome: CheckOutcome
  reason?: string
  script_version: number
  elapsed_ms: number
  /** Title of the notification the check had the host send. */
  notified?: string
  /** It ran while the gate held the goal's inferences (`min_interval | period_budget | agent_budget | guarantee | waiting`): a `true` was set aside. */
  held?: string
}

/** What the gate did in the current period. */
export interface GateStats {
  period_start_ms: number
  skipped_min_interval: number
  skipped_budget: number
  checks_true: number
  checks_false: number
  checks_error: number
  guarantees: number
  /** Notifications the checks had the host send (no inference). */
  notified: number
}

export interface SkippedFire {
  slot: number
  at_ms: number
  /** `paused | not_active | min_interval | period_budget | agent_budget | guarantee | waiting | check_false | check_error`. */
  reason: string
}

export interface GoalSchedule {
  schema: string
  goal_id: string
  backend: string
  /** `every:<secs>` | `cron:<expr>@<zone>`. */
  timetable?: string
  last_slot?: number
  pending?: PendingFire
  last_posted_key?: string
  last_fire_at_ms?: number
  start_posted_epoch?: number
  skipped?: SkippedFire[]
  last_error?: string
  last_check?: CheckRecord
  /** Checks in a row that failed. */
  check_errors: number
  last_check_error?: string
  check_state?: unknown
  stats: GateStats
  guarantee_posted_for_ms: number
  /** A built-in Goal switched off in `agent.toml`, or every duty of it by the owner: no session, no checks, no jobs. */
  switched_off: boolean
  updated_at_ms?: number
}

/** One statistics period (`goals.stats`; the current one is not over yet). */
export interface GoalPeriod {
  start_ms: number
  end_ms: number
  start: string
  activations: number
  decisions: Record<string, number>
  outcomes: Record<string, number>
  reasons: Record<string, number>
  works_created: number
  tokens_by_goal: number
  tokens_by_works: number
  tokens_by_jobs: number
  job_runs_ok: number
  job_runs_failed: number
  tokens_per_activation: number
  checks_true: number
  checks_false: number
  checks_error: number
  notifications_by_checks: number
  skipped_by_interval: number
  skipped_by_budget: number
  hard_guarantees: number
}

export interface GoalStats {
  goal_id: string
  period_secs: number
  /** Oldest first; the last one is the current period. */
  periods: GoalPeriod[]
  no_action_in_a_row: number
  activations_failed_in_a_row: number
  works_failed_in_a_row: number
  check_errors_in_a_row: number
}

// Goal jobs (`state/goals/<goal_id>/jobs/<job_id>/`), mirroring lib_opendan/src/goal_jobs.rs.
export type JobRunStatus = 'ok' | 'failed' | 'timeout' | 'killed'

export interface GoalJob {
  schema: string
  goal_id: string
  job_id: string
  title: string
  /** The installed program. */
  version: number
  command: string[]
  every_secs?: number
  cron?: string
  timezone?: string
  timeout_secs: number
  enabled: boolean
  updated_at_ms: number
  /** `owner | ui_session:<sid> | work_session:<sid> | goal_session:<sid>`. */
  updated_by: string
}

export interface JobRun {
  run_id: string
  version: number
  at_ms: number
  ended_at_ms: number
  status: JobRunStatus
  /** Why it failed: `transient | auth | program | budget`. */
  kind?: string
  summary: string
  metrics?: unknown
  /** `schedule | install | manual`. */
  trigger: string
  exit_code?: number
  attempts: number
  /** Model tokens it used. */
  tokens: number
  request_id?: string
}

export interface JobRunning {
  run_id: string
  version: number
  at_ms: number
  trigger: string
  pid?: number
}

export interface JobView extends GoalJob {
  running?: JobRunning
  last_run?: JobRun
  /** Runs in a row that failed. */
  failures: number
  next_at_ms?: number
  /** Versions kept, oldest first (the installed one included). */
  versions: number[]
}

export interface JobRequest {
  request_id: string
  by: string
  at_ms: number
}

/** Skills (`libopendan::skills`, `protocol::SkillMeta`). */
export type SkillKind = 'work' | 'plan' | 'goal'
export type SkillOrigin = 'package' | 'installed' | 'imported' | 'local'

export interface SkillDisabled {
  at_ms: number
  by: string
  reason?: string
}

/** How often sessions were created with a manual. */
export interface SkillUsage {
  frozen: number
  last_ms: number
  recent_sessions?: string[]
}

export interface SkillInstallState {
  risk?: { level: string; accepted_by: string; accepted_at_ms: number; plan_digest: string } | null
}

export type PikgSecurityLevel = 'system' | 'trusted' | 'friend' | 'self_signed' | 'stranger' | 'unsigned'
export type PikgRiskLevel = 'low' | 'medium' | 'high'

/** What every landing side of a `.pikg` records (AppId, version, levels, who approved it, where it came from). */
export interface PikgInstallRecord {
  app_id: string
  version: string
  app_doc_object_id: string
  pikg_digest: string
  security_level: PikgSecurityLevel
  risk_level: PikgRiskLevel
  signer_did?: string | null
  approved_by: string
  approved_at: number
  source?: { kind: string; referrer?: string; curator?: string; note?: string }
}

export interface SkillInstallRecord {
  /** Name as shown; a skill package is told from another by `pikg.app_id`. */
  package: string
  version: string
  digest: string
  installed_at_ms: number
  installed_by: string
  imported_from?: unknown
  /** Installed from a skill package (`.pikg`). */
  pikg?: PikgInstallRecord | null
}

export interface SkillMeta {
  kind: SkillKind
  name: string
  /** `ui` | `ui,work`; absent: work. */
  scope?: string
  description: string
  requires?: string
  origin: SkillOrigin
  install?: SkillInstallRecord | null
  baseline?: RuntimeBaseline
  platforms?: string[]
  commands?: string[]
  /** Bytes of the manual's body. */
  size: number
  references?: string[]
  enabled: boolean
  disabled?: SkillDisabled | null
  usage?: SkillUsage | null
  install_state?: SkillInstallState | null
}

export interface SkillAudit {
  at_ms: number
  by: string
  action: string
  skill?: string
  note?: string
}

/** `.meta/skills_state.json`. */
export interface SkillsState {
  disabled?: Record<string, SkillDisabled>
  ui_cmd_skills?: string[] | null
  /** By `<kind>:<name>`; `none`: work created without any manual. */
  usage?: Record<string, SkillUsage>
  install?: Record<string, SkillInstallState>
  audit?: SkillAudit[]
  /** The owner's switches of the self improvement Goal's duties; a duty that is not there is on. */
  self_improve?: Record<string, boolean>
}

/** The manuals every new conversation takes. */
export interface UiSkills {
  names: string[]
  source: 'state' | 'template'
  total_bytes: number
  available?: string[]
}

export interface SkillCommandsStatus {
  /** `ready_system`: complete, some from the owner's own installation. */
  state: 'ready' | 'ready_system' | 'partial'
  commands: Record<string, { present: boolean; provided_by?: string | null }>
  recommended_packages?: { id: string; version: string; requires_chain?: string[]; provides: string[] }[]
  no_package?: string[]
  /** Commands whose package is installed while the online item they run is not downloaded to the node yet. */
  waiting_online?: { package: string; item: string; commands: string[] }[]
}

/** One work skill on one runtime (`skills.status`). */
export interface SkillRuntimeStatus {
  name: string
  scope?: string
  enabled?: boolean
  /** Switched off by the owner. */
  off?: boolean
  requires?: string
  /** Why a session on this runtime does not take it. */
  unmet?: string | null
  commands: SkillCommandsStatus
}

export interface SkillsStatus {
  runtime_id: string
  skills: SkillRuntimeStatus[]
}

/** What this page installs itself: a draft on the AgentRoot. Skill packages (`.pikg`) go through the system installer. */
export type SkillSource = { draft: string }

export interface SkillFinding {
  code: string
  level: 'error' | 'block' | 'high' | 'medium' | 'low'
  where: string
  note: string
}

export interface PlannedSkill extends SkillMeta {
  /** Origin of the skill of the same name it would replace. */
  replaces?: string | null
}

export interface InstallPlan {
  package: string
  version: string
  digest: string
  plan_digest: string
  skills: PlannedSkill[]
  risk: { level: 'low' | 'medium' | 'high'; findings: SkillFinding[] }
  command_status?: { name: string; commands: string[]; status: SkillCommandsStatus }[]
  /** The runtime the manuals' commands were checked on. */
  checked_runtime_id?: string
  /** Skills of the package's earlier version the new one no longer has (`<kind>:<name>`). */
  removes?: string[]
  /** Why it cannot be installed as it is. */
  blockers?: SkillFinding[]
}

export interface SkillDraft {
  slug: string
  /** `draft.json`: `imported_from`, how the text was split, what was verified, the risk text. */
  draft: unknown
  skills: SkillMeta[]
  files: string[]
  updated_at_ms: number
  error?: string | null
}

export interface SkillImportRequest {
  text: string
  name?: string
  scope?: string
  source?: string
}

export type MemoryLayer = 'cognition' | 'perception'

/** One line of the owner's view of Memory (`memory.list`, `memory.overview`). */
export interface MemoryEntry {
  layer: MemoryLayer
  reference: string
  summary: string
  kind: string
  /** Cognition: `active | disputed`. Perception: `pending | deferred | absorbed | duplicate | discarded`. */
  state: string
  at_ms: number
  revised_at_ms?: number
  /** A cognition: its current revision (what a delete expects). */
  revision?: number
  subjects: string[]
  session_id?: string
  deletable: boolean
  /** A perception already consolidated: the cognitions that took it in. */
  absorbed_into?: string[]
  /** A perception whose body was cleaned. */
  cleared?: boolean
}

export interface MemoryOverview {
  cognitions: { current: number }
  perceptions: { total: number; pending: number }
  last_consolidation_at_ms: number | null
  maintenance_goal_id: string | null
  recent: { cognitions: MemoryEntry[]; perceptions: MemoryEntry[] }
}

export interface MemoryPage {
  entries: MemoryEntry[]
  next_cursor?: string | null
}

/** `memory.read`: the entry, its revision (cognition) and the record itself (a cognition with its sources). */
export interface MemoryDetail {
  /** What `memory.read` returns, shown as it is. */
  detail: unknown
}
