/* WishService (许愿格详细设计 §3, §13; 许愿格交互升级 §3.3): the window's side of wish runs. The service does the
 * work — snapshot, context map, model and program, validation — and writes each stage's product itself when the stage
 * ends: one commit with the product and the stage's record in the wish's history, nothing waits for a confirmation.
 * This class starts stages, follows their progress, puts the commit of a stage this window started into this window's
 * undo stack, cancels, and rolls a stage's current record back.
 *
 * Nothing here runs because of change events: every run is started by the user. */

import { ServiceFailure } from '../../api/client'
import { describeError } from '../../api/session'
import { devModelEndpoint, isGuestPrincipal, TransportError } from '../../api/transport'
import type { FreshnessInfo, Json, Operation, TableSourceContent, WishExecutionMode, WishMainStatus, WishPayloadRead, WishProgram, WishRecord, WishRollbackResult, WishRunView, WishStage } from '../../api/types'
import { loadCore } from '../../api/wasm'
import { createInfer } from '../../executor/infer'
import { claims, LocalExecutor } from '../../executor/localExecutor'
import { aiwsT } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import { panelAgent, type PanelAgent } from '../jarvis/session'
import { describeSource, mentionsContract } from '../uimacro/sandbox'
import { UI_API_VERSION, uiOf, UiMacroError } from '../uimacro/contract'
import { isDelegated, runDelegated } from './commandRuns'
import { latestRecord } from './records'

const ACTIVE = new Set(['queued', 'snapshotting', 'running', 'validating', 'applying'])

async function sha256(bytes: Uint8Array<ArrayBuffer>) {
  const digest = await crypto.subtle.digest('SHA-256', bytes)
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('')
}

/** A table an Agent-only wish may update: the columns, and those a run finds the row of a thing by. */
export interface AgentTable { entity_id: string; fields: string[]; key: string[] }

/** The execution mode this browser prefers (内核架构改进 D14); a per-viewer convenience. */
const EXECUTION_KEY = 'aiworkspace.execution'
export const EXECUTION_LABEL: Record<WishExecutionMode, string> = { local: 'aiworkspace.wish.execution.local', hosted: 'aiworkspace.wish.execution.hosted' }

export function isActive(run: WishRunView | undefined | null): boolean { return Boolean(run && ACTIVE.has(run.state)) }
const CODING_CODES = new Set(['PROGRAM_FAILED', 'MACRO_CODE_CHANGED', 'NEEDS_CODING'])
/** Run codes that send a wish back to coding (the core's `CODING_CODES`): the macro failed, its code changed, or it no
 * longer fits its inputs. */
export function isCodingFailure(error: { code?: string; sub_code?: string } | null | undefined): boolean {
  return Boolean(error && CODING_CODES.has(error.sub_code ?? error.code ?? ''))
}
/** The failed run the next coding repairs (第一期 §2.1): its macro failed, its HTML code changed, or it no longer fits its inputs. */
export function repairOf(run: WishRunView | undefined | null): WishRunView | null {
  return run && run.state === 'failed' && run.stage !== 'analyze' && isCodingFailure(run.error) ? run : null
}

function lostAnswer(error: unknown): boolean {
  return error instanceof TransportError && (error.kind === 'network' || (error.status ?? 0) >= 500)
}

const needsInteraction = () => new UiMacroError('NEEDS_INTERACTION', aiwsT('aiworkspace.uimacro.error.needsInteraction'))

/** Where the run was started from (§5.2): a hint for the context map, never a dependency. */
export interface WishLocation { cell_id?: string; surface_id?: string; selection?: string[]; viewport?: { x: number; y: number; w: number; h: number } }

export type WishBusy = 'analyzing' | 'coding' | 'running' | 'cancelling' | 'rolling_back'

const UNDO_LABEL: Record<WishStage, string> = { analyze: 'aiworkspace.wishcard.undo.analyze', code: 'aiworkspace.wishcard.undo.code', run: 'aiworkspace.wishcard.undo.run' }

export class WishService {
  private readonly store: WorkspaceStore
  /** The run each wish shows (the latest one this window knows). */
  private readonly runs = new Map<string, WishRunView>()
  /** Every run this window follows, by its own id: another run of the same macro does not take its place. */
  private readonly byId = new Map<string, WishRunView>()
  private readonly polling = new Set<string>()
  private readonly restored = new Set<string>()
  /** Runs this window started or resumed: their commit joins this window's undo stack when they end (§3.3). */
  private readonly own = new Set<string>()
  private readonly settled = new Set<string>()
  /** Local runs this window executes, by run id (T3-4). */
  private readonly locals = new Map<string, LocalExecutor>()
  private readonly listeners = new Set<() => void>()
  private disposed = false
  private version = 0
  readonly subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener) } }
  snapshot = () => this.version
  readonly busy = new Map<string, WishBusy>()
  /** Why the last thing asked of a wish could not start (a run never taken, a rollback refused), shown by its card. */
  readonly errors = new Map<string, string>()

  constructor(store: WorkspaceStore) {
    this.store = store
    // the page goes away: local executors stop without reporting a failure — the lease lapses and the run is
    // interrupted, which this browser can resume (D15)
    window.addEventListener('pagehide', this.onPageHide)
  }

  private readonly onPageHide = () => { for (const local of this.locals.values()) local.cancel() }

  private changed() { this.version += 1; for (const listener of [...this.listeners]) listener() }

  run(wishId: string): WishRunView | undefined { return this.runs.get(wishId) }

  runById(runId: string): WishRunView | undefined { return this.byId.get(runId) }

  /** The runs under way this window follows, with their latest progress (the status bar's "运行中", §3.8). */
  activeRuns(): WishRunView[] { return [...this.runs.values()].filter(isActive) }

  private setRun(run: WishRunView) {
    this.byId.set(run.run_id, run)
    const shown = this.runs.get(run.wish_id)
    if (!shown || shown.run_id === run.run_id || run.created_at >= shown.created_at) this.runs.set(run.wish_id, run)
    this.changed()
    if (!isActive(run)) void this.settle(run)
  }

  /** A stage this window started has ended and written: its commit joins this window's undo stack, as an edit would. */
  private async settle(run: WishRunView) {
    const commit = run.applied?.commit
    if (!this.own.has(run.run_id) || this.settled.has(run.run_id) || run.state !== 'succeeded' || commit?.status !== 'accepted') return
    this.settled.add(run.run_id)
    const wish = this.store.outline.get(run.wish_id)
    this.store.undo.pushCommit(commit.commit_id, aiwsT(UNDO_LABEL[run.stage], { name: wish?.title ?? wish?.name ?? run.wish_id }))
    await this.store.session.whenApplied(commit.seq)
  }

  private async guard<T>(wishId: string, busy: WishBusy, work: () => Promise<T>): Promise<T> {
    this.busy.set(wishId, busy)
    this.errors.delete(wishId)
    this.changed()
    try {
      return await work()
    } catch (error) {
      this.errors.set(wishId, describeError(error))
      throw error
    } finally {
      this.busy.delete(wishId)
      this.changed()
    }
  }

  /** Fixed parameters of a run: today in the user's calendar and time zone (§7.2). */
  private request(): Record<string, Json> {
    const now = new Date()
    const pad = (n: number) => String(n).padStart(2, '0')
    return { today: `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? 'UTC' }
  }

  /** The task location: the wish's Block, the canvas selection made before it, the viewport. */
  location(wishId: string, cellId?: string): WishLocation {
    const focus = this.store.canvasFocus
    const cell = cellId ?? this.store.outline.all().find((e) => e.type_id === 'buckyos.cell' && e.source_id === wishId && !e.deleted && (!focus.surfaceId || this.store.outline.ancestors(e.entity_id).includes(focus.surfaceId)))?.entity_id
    const loc: WishLocation = {}
    if (cell) loc.cell_id = cell
    if (focus.surfaceId) loc.surface_id = focus.surfaceId
    const selection = focus.selection.filter((id) => id !== cell)
    if (selection.length) loc.selection = selection
    if (focus.viewport) loc.viewport = focus.viewport
    return loc
  }

  /** Pick up the latest run of a wish after a reload (§13.2: closing the page cancels nothing). */
  async restore(wishId: string): Promise<void> {
    if (this.restored.has(wishId)) return
    this.restored.add(wishId)
    try {
      const runs = await this.store.session.wishList(wishId, 5)
      const latest = runs[0]
      if (!latest || this.runs.has(wishId)) return
      this.setRun(isActive(latest) ? await this.store.session.wishGet(latest.run_id) : latest)
      if (isActive(latest)) void this.poll(latest.run_id)
    } catch { /* offline or no access: nothing to restore */ }
  }

  private async poll(runId: string): Promise<WishRunView> {
    if (this.polling.has(runId)) {
      while (this.polling.has(runId) && !this.disposed) await new Promise((resolve) => window.setTimeout(resolve, 200))
      return this.byId.get(runId) ?? await this.store.session.wishGet(runId)
    }
    this.polling.add(runId)
    try {
      let delay = 250
      for (;;) {
        if (this.disposed) throw new Error(aiwsT('aiworkspace.wish.error.windowClosed'))
        const run = await this.store.session.wishGet(runId).catch((error: unknown) => {
          if (error instanceof TransportError && (error.kind === 'network' || (error.status ?? 0) >= 500)) return null
          throw error
        })
        if (!run) {
          await new Promise((resolve) => window.setTimeout(resolve, 3000))
          continue
        }
        this.setRun(run)
        if (!ACTIVE.has(run.state)) return run
        await new Promise((resolve) => window.setTimeout(resolve, delay))
        delay = Math.min(run.execution?.mode === 'delegated' ? 3000 : 1000, delay + 150)
      }
    } finally {
      this.polling.delete(runId)
    }
  }

  // ---- where a run executes (内核架构改进 §9, D14; 2026-11-16: hosted is the viewer's own Agent)

  /** The viewer's own Agent (the one the Agent panel talks to), once looked up; a guest has none. */
  private agent: PanelAgent | null | undefined
  private agentLookup: Promise<PanelAgent | null> | null = null

  private viewerAgent(): Promise<PanelAgent | null> {
    if (isGuestPrincipal(this.store.session.info().principal)) return Promise.resolve(null)
    this.agentLookup ??= panelAgent().catch(() => null).then((found) => { this.agent = found; this.changed(); return found })
    return this.agentLookup
  }

  /** The modes this viewer has here: this browser, and its own Agent once it has one. Empty on a service without the
   * execution model. */
  executionModes(): WishExecutionMode[] {
    if (!this.store.session.info().wish_execution) return []
    if (this.agent === undefined) void this.viewerAgent()
    return this.agent ? ['local', 'hosted'] : ['local']
  }

  /** The mode this viewer chose, else the service's default — whether or not it is available. */
  private wantedMode(): WishExecutionMode | undefined {
    let saved: string | null = null
    try { saved = window.localStorage.getItem(EXECUTION_KEY) } catch { saved = null }
    return saved === 'local' || saved === 'hosted' ? saved : this.store.session.info().wish_execution?.default
  }

  executionMode(): WishExecutionMode {
    const wanted = this.wantedMode()
    return wanted && this.executionModes().includes(wanted) ? wanted : 'local'
  }

  setExecutionMode(mode: WishExecutionMode) {
    try { window.localStorage.setItem(EXECUTION_KEY, mode) } catch { /* not remembered */ }
    this.changed()
  }

  /** Why this browser cannot call the model of a stage it would execute (浏览器优先 Q5, 余下任务 A4): a guest has no
   * Zone session to call AICC with, nor an Agent of its own to hand the stage to. */
  noModelReason(): string | null {
    if (devModelEndpoint() || !isGuestPrincipal(this.store.session.info().principal)) return null
    return aiwsT('aiworkspace.wish.noModel')
  }

  /** An interrupted local run resumes from this browser, which keeps its claim token. */
  canResume(run: WishRunView | undefined | null): boolean {
    return Boolean(run && run.state === 'interrupted' && run.execution?.mode === 'local' && claims.get(run.run_id))
  }

  private runLocally(runId: string, claimToken: string, wishId: string) {
    claims.set(runId, claimToken)
    const executor = new LocalExecutor(this.store.session, createInfer(), runId, claimToken)
    this.locals.set(runId, executor)
    executor.run()
      .then((outcome) => { if (outcome === 'finished') claims.forget(runId) })
      .catch((error: unknown) => { this.errors.set(wishId, describeError(error)); this.changed() })
      .finally(() => { this.locals.delete(runId) })
  }

  async resume(run: WishRunView): Promise<WishRunView> {
    return this.guard(run.wish_id, run.stage === 'analyze' ? 'analyzing' : run.stage === 'code' ? 'coding' : 'running', async () => {
      const token = claims.get(run.run_id)
      if (!token) throw new Error(aiwsT('aiworkspace.wish.resumeHint'))
      this.own.add(run.run_id)
      this.runLocally(run.run_id, token, run.wish_id)
      return this.poll(run.run_id)
    })
  }

  /** Start a stage and follow it to its end. A run that fails is no error here: it wrote its record (§3.3), which says why. */
  private async start(wishId: string, stage: WishStage, extra: Record<string, Json>, cellId?: string, raised?: { event: Json; key: string }): Promise<WishRunView> {
    const params: Record<string, Json> = { wish_id: wishId, stage, location: this.location(wishId, cellId) as unknown as Json, request: { ...this.request(), ...(raised ? { event: raised.event } : {}) }, ...extra }
    if (this.store.session.info().wish_execution) {
      // a hosted run names the viewer's Agent: looked up when that is what the viewer chose (none: this browser)
      const agent = this.wantedMode() === 'hosted' ? await this.viewerAgent() : null
      params.execution = agent ? { mode: 'hosted', agent: agent.did } : { mode: 'local' }
    }
    // the stage's commit is written in this window's session: the write locks it holds count
    params.session_id = this.store.session.sessionId
    const started = await this.store.session.wishStart('wish.xllm@1', params, raised?.key)
    this.own.add(started.run_id)
    this.setRun(started)
    if (started.claim_token) this.runLocally(started.run_id, started.claim_token, wishId)
    return this.poll(started.run_id)
  }

  private async payload(wishId: string): Promise<WishPayloadRead> {
    return (await this.store.session.read<WishPayloadRead>(wishId)).content
  }

  // ---- the three stages (AI Native 第一期 §2.1)

  /** Analyze the request: the task contract and the inputs it found are written when the stage ends. */
  async analyze(wishId: string, cellId?: string): Promise<WishRunView> {
    return this.guard(wishId, 'analyzing', () => this.start(wishId, 'analyze', {}, cellId))
  }

  /** Write (or repair) the wish's macro and trial-run it; only the macro is written. `parentRunId`: a failed run to repair. */
  async code(wishId: string, options: { cellId?: string; parentRunId?: string } = {}): Promise<WishRunView> {
    return this.guard(wishId, 'coding', () => this.start(wishId, 'code', options.parentRunId ? { parent_run_id: options.parentRunId } : {}, options.cellId))
  }

  /** Run the stored macro (no model loop); its results are written when it ends. `event` / `idempotencyKey`: the run an
   * event handler starts (扩展控件 P2): `request.event` names it, and it is keyed like the event's writes. */
  async runMacro(wishId: string, options: { cellId?: string; event?: Json; idempotencyKey?: string } = {}): Promise<WishRunView | null> {
    const { payload } = await this.payload(wishId)
    if (uiOf(payload.program)) throw needsInteraction()
    if (isDelegated(payload.program)) {
      try {
        return await runDelegated(this.store, wishId, options)
      } catch (error) {
        this.errors.set(wishId, describeError(error))
        this.changed()
        throw error
      }
    }
    return this.guard(wishId, 'running', () => this.start(wishId, 'run', {}, options.cellId, options.event && options.idempotencyKey ? { event: options.event, key: options.idempotencyKey } : undefined))
  }

  /** Start the confirmed run; resolves once it has an id. An answer that got lost is looked up by its confirmation, never
   * sent again: `UiMacroError` `START_UNKNOWN` when that does not tell. */
  async beginDelegated(wishId: string, confirmToken: string, idempotencyKey?: string): Promise<WishRunView> {
    const started = await this.store.session.wishStart('wish.xllm@1', { wish_id: wishId, stage: 'run', session_id: this.store.session.sessionId, execution: { mode: 'delegated', confirm_token: confirmToken } }, idempotencyKey)
      .catch(async (error: unknown) => {
        if (!lostAnswer(error)) throw error
        const found = await this.confirmedRun(confirmToken).catch(() => null)
        if (!found) throw new UiMacroError('START_UNKNOWN', aiwsT('aiworkspace.uimacro.error.startUnknown'))
        return found
      })
    this.errors.delete(wishId)
    this.setRun(started)
    void this.poll(started.run_id).catch(() => undefined)
    return started
  }

  /** The run a confirmation started, or null when the service knows of none. */
  async confirmedRun(confirmToken: string): Promise<WishRunView | null> {
    try {
      const run = await this.store.session.wishConfirmed(confirmToken)
      this.setRun(run)
      if (isActive(run)) void this.poll(run.run_id).catch(() => undefined)
      return run
    } catch (error) {
      if (error instanceof ServiceFailure && error.code === 'NOT_FOUND') return null
      throw error
    }
  }

  /** Follow a run to its end; what it wrote is in this window when this resolves. */
  async ended(runId: string): Promise<WishRunView> {
    const run = await this.poll(runId)
    if (run.applied?.commit.status === 'accepted') await this.store.session.whenApplied(run.applied.commit.seq)
    return run
  }

  async startDelegated(wishId: string, confirmToken: string, idempotencyKey?: string): Promise<WishRunView> {
    return this.guard(wishId, 'running', async () => this.poll((await this.beginDelegated(wishId, confirmToken, idempotencyKey)).run_id))
  }

  async follow(runId: string): Promise<void> {
    const run = await this.store.session.wishGet(runId)
    this.setRun(run)
    if (isActive(run)) void this.poll(runId).catch(() => undefined)
  }

  async continueDelegated(run: WishRunView, method: 'proc.resume' | 'proc.retry_write', params: Record<string, Json> = {}): Promise<void> {
    await this.store.session.delegatedMacro(method, { run_id: run.run_id, ...params })
    await this.follow(run.run_id)
  }

  /** What the page knows of a wish's runs, in the shape `wish_main_status` reads: the run under way, and the last
   * failure — the newest record when it is a failure, or a failed run its record has not arrived from yet. */
  runSummary(wishId: string, payload?: WishPayloadRead['payload']): Json {
    const run = this.runs.get(wishId)
    if (run && isActive(run)) return { active: { stage: run.stage, state: run.state } }
    const latest = latestRecord(payload?.history)
    if (run?.state === 'failed' && (!latest || latest.at < run.created_at)) return { last_failed: { stage: run.stage, error: (run.error ?? null) as unknown as Json } }
    if (latest && !latest.ok && latest.action !== 'rollback') return { last_failed: { stage: latest.stage, error: (latest.error ?? null) as unknown as Json } }
    return {}
  }

  /** The main state and the next action of a wish (PRD §5.8): computed by the core from its freshness and its runs. */
  async mainStatus(wishId: string, freshness: FreshnessInfo | undefined | null, payload?: WishPayloadRead['payload']): Promise<WishMainStatus | null> {
    if (!freshness) return null
    const core = await loadCore()
    return JSON.parse(core.wish_main_status(JSON.stringify(freshness), JSON.stringify(this.runSummary(wishId, payload)))) as WishMainStatus
  }

  /** The wish's next action — analyze, code (repairing a macro that failed) or run — as an event handler asks for it. */
  async next(wishId: string, options: { cellId?: string; event?: Json; idempotencyKey?: string } = {}): Promise<WishRunView | null> {
    const read = await this.payload(wishId)
    if (uiOf(read.payload.program)) throw needsInteraction()
    if (isDelegated(read.payload.program)) return this.runMacro(wishId, options)
    const fresh = (await this.store.session.freshness([wishId]))[0]
    const status = await this.mainStatus(wishId, fresh, read.payload)
    switch (status?.next_action) {
      case 'analyze': return this.analyze(wishId, options.cellId)
      case 'code': return this.code(wishId, { cellId: options.cellId, parentRunId: repairOf(this.runs.get(wishId))?.run_id })
      case 'cancel':
      case 'none': return this.runs.get(wishId) ?? null
      default: return this.runMacro(wishId, options)
    }
  }

  async cancel(run: WishRunView): Promise<void> {
    await this.guard(run.wish_id, 'cancelling', async () => {
      this.locals.get(run.run_id)?.cancel()
      await this.store.session.procCancel(run.run_id)
      await this.follow(run.run_id)
    })
  }

  // ---- rollback (§3.4, D3)

  /** Roll `record` (its stage's current one) back to the version before it. `needs_confirm` names what later changes it
   * would lose and writes nothing: asked again with `confirm`, it goes ahead. An accepted rollback is one commit of this
   * window's undo stack. */
  async rollback(wishId: string, record: WishRecord, confirm = false): Promise<WishRollbackResult> {
    return this.guard(wishId, 'rolling_back', async () => {
      const result = await this.store.session.procRollback(record.id, confirm)
      if (result.status === 'accepted' && result.commit.status === 'accepted') {
        const wish = this.store.outline.get(wishId)
        this.store.undo.pushCommit(result.commit.commit_id, aiwsT('aiworkspace.wishcard.undo.rollback', { name: wish?.title ?? wish?.name ?? wishId }))
        await this.store.session.whenApplied(result.commit.seq)
      }
      return result
    })
  }

  // ---- the program (§9.1)

  async programSource(wishId: string): Promise<string | null> {
    return this.sourceOf((await this.payload(wishId)).payload.program)
  }

  async sourceOf(program: WishProgram | null | undefined): Promise<string | null> {
    return program?.source ? (await this.store.session.fetchAsset(program.source)).text() : null
  }

  /** The declaration a hand-edited source brings: a front-end macro's is its exported `contract`, read again on every
   * save; any other macro keeps the one its last trial run resolved. */
  private async declared(source: string, previous?: WishProgram): Promise<Pick<WishProgram, 'api_version' | 'manifest'>> {
    const contract = mentionsContract(source) ? (await describeSource(source)).contract : null
    if (contract === null) {
      if (uiOf(previous)) throw new UiMacroError('NO_CONTRACT', aiwsT('aiworkspace.uimacro.error.noContract'))
      return { api_version: previous?.api_version ?? 3, manifest: previous?.manifest ?? { inputs: {}, results: {} } }
    }
    if (previous && !uiOf(previous)) throw new UiMacroError('OTHER_KIND', aiwsT('aiworkspace.uimacro.error.otherKind'))
    try { this.store.core.check_ui_contract(JSON.stringify(contract)) } catch (error) {
      throw new UiMacroError('CONTRACT_INVALID', aiwsT('aiworkspace.uimacro.error.contract', { reason: error instanceof Error ? error.message : String(error) }))
    }
    return { api_version: UI_API_VERSION, manifest: { inputs: {}, results: {}, ui: contract } }
  }

  async uploadProgram(source: string, previous?: WishProgram): Promise<WishProgram> {
    const bytes = new TextEncoder().encode(source)
    const { api_version, manifest } = await this.declared(source, previous)
    const digest = await this.macroDigest(bytes, manifest ?? null)
    const uploaded = await this.store.session.uploadAsset(new Blob([bytes], { type: 'text/plain' }), 'main.js')
    return { language: 'js', api_version, source: uploaded.object_id, digest, manifest, produces: previous?.produces ?? [], edited_by: this.store.session.principal ?? 'user' }
  }

  /** Save a hand-edited macro: a new source asset with the manifest it had (a trial run in coding resolves a new one);
   * results then show as generated under another configuration. */
  async saveProgram(wishId: string, source: string): Promise<void> {
    const read = await this.payload(wishId)
    const program = await this.uploadProgram(source, read.payload.program)
    const outcome = await this.store.submit({
      editId: `wish:${wishId}:program`, label: aiwsT('aiworkspace.wish.edit.program'),
      operations: [{ op: 'entity.set_keys', entity_id: wishId, keys: [{ key: 'program', value: program as unknown as Json, expect: { rev: read.key_revs.program ?? 0 } }] }],
    })
    if (outcome.status === 'conflict' || outcome.status === 'rejected') throw new Error(aiwsT('aiworkspace.wish.error.programNotSaved', { code: outcome.code }))
  }

  /** Let the Agent carry the wish out without a macro, updating `tables` (its inputs), or take that back (`null`). The
   * inputs get the names the declaration knows them by, in the same commit. */
  async setAgentOnly(wishId: string, tables: AgentTable[] | null): Promise<void> {
    const read = await this.payload(wishId)
    const rev = (key: string) => ({ rev: read.key_revs[key] ?? 0 })
    const operations: Operation[] = []
    if (tables === null) operations.push({ op: 'entity.unset_keys', entity_id: wishId, keys: [{ key: 'program', expect: rev('program') }] })
    else {
      const taken = new Set((read.payload.inputs ?? []).map((i) => i.name))
      const inputs = (read.payload.inputs ?? []).map((input) => {
        if (input.name) return input
        let n = 1
        while (taken.has(`input${n}`)) n++
        taken.add(`input${n}`)
        return { ...input, name: `input${n}` }
      })
      const manifest = { inputs: {} as Record<string, Json>, results: {} as Record<string, Json> }
      for (const table of tables) {
        const name = inputs.find((i) => i.entity_id === table.entity_id && (!i.selector || i.selector.kind === 'entity'))?.name
        if (!name) continue
        const { fields: all } = (await this.store.session.read<TableSourceContent>(table.entity_id)).content
        const fields = all.filter((f) => table.fields.includes(f.field_id) || table.key.includes(f.field_id)).map(({ field_id, name: label, type }) => ({ field_id, name: label, type }))
        manifest.inputs[name] = { entity_id: table.entity_id, type_id: 'buckyos.table-source', fields }
        manifest.results[name] = { type: 'table_rows', input: name, fields, key: fields.filter((f) => table.key.includes(f.field_id)).map((f) => f.name) }
      }
      const program = { language: 'agent', api_version: 3, digest: await this.macroDigest(new Uint8Array(), manifest), manifest, produces: Object.keys(manifest.results) }
      operations.push({ op: 'entity.set_keys', entity_id: wishId, keys: [
        ...(inputs.some((x, i) => x !== read.payload.inputs?.[i]) ? [{ key: 'inputs', value: inputs as unknown as Json, expect: rev('inputs') }] : []),
        { key: 'program', value: program as unknown as Json, expect: rev('program') },
      ] })
    }
    const outcome = await this.store.submit({ editId: `wish:${wishId}:program`, label: aiwsT('aiworkspace.wish.agentOnly.title'), operations })
    if (outcome.status === 'conflict' || outcome.status === 'rejected') throw new Error(aiwsT('aiworkspace.wish.notSaved', { code: outcome.code }))
  }

  private async macroDigest(source: Uint8Array<ArrayBuffer>, manifest: Json): Promise<string> {
    return sha256(new TextEncoder().encode(this.store.core.canonical_json(JSON.stringify({ source: await sha256(source), manifest }))))
  }

  dispose() {
    this.disposed = true
    window.removeEventListener('pagehide', this.onPageHide)
    for (const local of this.locals.values()) local.cancel()
    this.locals.clear()
    this.runs.clear()
    this.byId.clear()
  }
}
