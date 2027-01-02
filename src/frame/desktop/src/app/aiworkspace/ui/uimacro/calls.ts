/* One press of a button that runs a front-end macro. The macro's script asks for what its contract declares; this side
 * reads the bound Blocks, shows one window for the questions and the confirmation, writes what the script saves, checks
 * what goes to the background macro and starts it at most once. Cancelling, closing, a lost Block or permission ends the call: nothing was started
 * then. Once a run has its id it is on its own; the button keeps that id and shows the run again. */

import { describeError } from '../../api/session'
import { ServiceFailure } from '../../api/client'
import { randomId } from '../../api/ids'
import { isGuestPrincipal } from '../../api/transport'
import type { DelegatedMacroParam, Json, PreparedCommandRun, UiBinding, UiContract, UiDialogSpec, WishPayloadRead, WishRunView } from '../../api/types'
import { aiwsT } from '../../i18n'
import { Emitter, perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'
import { readable } from '../canvas/reading'
import { readParams, surfaceOf } from '../controls/schedule/params'
import { taskMessage } from '../jarvis/context'
import { openJarvis } from '../jarvis/open'
import { panelAgent, sendToPanelSession } from '../jarvis/session'
import { macroChanged, nextRequest, prepareRun, problemText, type CommandRunRequest } from '../wish/commandRuns'
import { entryTitle, presetsOf, recordId, UiMacroError, unboundNames, uiOf, valueProblem } from './contract'
import type { InstanceSnapshot } from './instances'
import { BlockReader, type UiRecord } from './reader'
import { MAX_TASK, runScript, type UiQuestion } from './sandbox'
import { UiWriter } from './writes'

export interface UiFormPhase { kind: 'form'; name: string; spec: UiDialogSpec; initial: Record<string, Json>; /** The records a person chooses among, by field. */ choices: Record<string, UiRecord[]>; cellId?: string; round: number }
export type UiPhase =
  | UiFormPhase
  /** Something the call read was edited since: look at it again. */
  | { kind: 'changed'; titles: string[] }
  | { kind: 'confirm'; request: CommandRunRequest }
  | { kind: 'run'; runId: string }
  | { kind: 'failed'; error: string; at?: string }

/** What the button says next to itself: the script's notice, or why the call could not go on. */
export interface UiNote { kind: 'notice' | 'error'; text: string }

/** The last run a button started, kept for this person: `confirm_token` while it is not known whether it started. */
export type UiLastRun = { wish_id: string; at: string; run_id?: string; confirm_token?: string }
export const lastRunKey = (cellId: string) => `ui-run:${cellId}`
function keepLast(store: WorkspaceStore, cellId: string, run: UiLastRun | null): Promise<void> {
  const key = lastRunKey(cellId)
  store.userState.set(key, run as unknown as Json)
  return store.userState.flush(key)
}

interface UiCalls { busy: Set<string>; shown: UiCall | null; notes: Map<string, UiNote>; emitter: Emitter }
export const uiCallsOf = perWorkspace((): UiCalls => ({ busy: new Set(), shown: null, notes: new Map(), emitter: new Emitter() }))

export interface UiCallRequest { cellId: string; wishId: string; binding: UiBinding; snapshot: InstanceSnapshot; event?: { name: string; params: Record<string, Json> }; open?: (entityId: string) => void }

const CANCELLED = Symbol('cancelled')
const AGAIN = Symbol('again')

/** Start the front-end macro a button (or an event) binds. A second press while it is open does nothing. */
export async function startUiMacro(store: WorkspaceStore, request: UiCallRequest): Promise<void> {
  const state = uiCallsOf(store)
  if (state.busy.has(request.cellId) || state.shown) return
  state.busy.add(request.cellId)
  state.notes.delete(request.cellId)
  state.emitter.emit()
  try {
    if (await settleLast(store, request.cellId)) await new UiCall(store, request).run()
  } finally {
    state.busy.delete(request.cellId)
    state.emitter.emit()
  }
}

/** A start whose answer got lost is looked up before the button starts anything else. False: it did start, or nobody can
 * tell yet; the button says so. */
export async function settleLast(store: WorkspaceStore, cellId: string): Promise<boolean> {
  const last = store.userState.get<Json>(lastRunKey(cellId)) as UiLastRun | undefined
  if (!last?.confirm_token) return true
  const { notes, emitter } = uiCallsOf(store)
  const say = (kind: UiNote['kind'], text: string) => { notes.set(cellId, { kind, text }); emitter.emit(); return false }
  try {
    const run = await store.wish.confirmedRun(last.confirm_token)
    void keepLast(store, cellId, run ? { wish_id: last.wish_id, at: last.at, run_id: run.run_id } : null)
    return run ? say('notice', aiwsT('aiworkspace.uimacro.unknown.found')) : true
  } catch (error) {
    return say('error', aiwsT('aiworkspace.uimacro.unknown.stillUnknown', { reason: describeError(error) }))
  }
}

export function dismissNote(store: WorkspaceStore, cellId: string) {
  const state = uiCallsOf(store)
  if (state.notes.delete(cellId)) state.emitter.emit()
}

/** The window goes away (another workspace, the page closes): every open question ends. */
export function endUiCalls(store: WorkspaceStore) { uiCallsOf(store).shown?.close() }

const outcomeOf = (run: WishRunView): Json => ({ run_id: run.run_id, state: run.state, error: run.error ? { code: run.error.sub_code ?? run.error.code, detail: run.error.detail ?? '' } : null })

export class UiCall {
  phase: UiPhase | null = null
  title = ''
  /** The script or the host works on what was submitted: the form waits. */
  working = false
  private readonly store: WorkspaceStore
  private readonly request: UiCallRequest
  private readonly state: UiCalls
  private readonly ending = new AbortController()
  private attempt = new AbortController()
  private settleForm: ((values: Record<string, Json> | null) => void) | null = null
  /** What was typed in each dialog: a repeated round starts from it. */
  private readonly typed = new Map<string, Record<string, Json>>()
  private rounds = 0
  private called = false
  private cancelled = false
  private started: WishRunView | null = null
  private settleRun: ((outcome: WishRunView | null) => void) | null = null
  private contract: UiContract = {}
  private reader!: BlockReader
  private writer!: UiWriter

  constructor(store: WorkspaceStore, request: UiCallRequest) {
    this.store = store
    this.request = request
    this.state = uiCallsOf(store)
  }

  get cellId() { return this.request.cellId }

  async run(): Promise<void> {
    const { store, request } = this
    const offs: (() => void)[] = []
    try {
      const wish = store.outline.get(request.wishId)
      if (!readable(wish)) throw new UiMacroError('MACRO_GONE', aiwsT('aiworkspace.blocks.button.unavailable'))
      this.title = wish.title ?? wish.name ?? wish.entity_id
      const { payload } = (await store.session.read<WishPayloadRead>(request.wishId)).content
      const contract = uiOf(payload.program)
      const source = await store.wish.sourceOf(payload.program)
      if (!contract || !source) throw new UiMacroError('NOT_UI', aiwsT('aiworkspace.uimacro.error.notUi'))
      this.contract = contract
      this.reader = new BlockReader(store, contract, request.binding, request.snapshot)
      this.writer = new UiWriter(store, contract, request.binding, request.cellId, this.title)
      const config = presetsOf(contract, request.binding)
      const [missing] = unboundNames(contract, request.binding, (id) => readable(store.outline.get(id)))
      if (missing) throw new UiMacroError('NOT_BOUND', aiwsT(missing.gone ? 'aiworkspace.uimacro.error.gone' : 'aiworkspace.uimacro.error.notBound', { name: missing.title }), missing.name)
      const page = await this.page()
      const watch = () => this.check()
      offs.push(store.session.subscribeAcl(watch), store.outline.subscribe(watch))
      for (;;) {
        this.attempt = new AbortController()
        const signal = AbortSignal.any([this.ending.signal, this.attempt.signal])
        try {
          await runScript(source, { config, event: (request.event ?? {}) as Json, page }, (question) => this.answer(question), signal)
          break
        } catch (error) {
          if (this.attempt.signal.aborted && this.attempt.signal.reason === AGAIN && !this.ending.signal.aborted) {
            this.restart()
            continue
          }
          if (this.started) { this.note('error', describeError(error)); break }
          if (this.ending.signal.aborted) throw this.ending.signal.reason
          // sending it again could start a second run: the button keeps the confirmation to look it up with
          if (!this.phase || (error instanceof UiMacroError && error.code === 'START_UNKNOWN')) throw error
          // the window is open: the reason shows there, and the form can be corrected
          if (!await this.failed(error)) throw CANCELLED
          this.restart()
        }
      }
      if (!this.started) this.show(null)
    } catch (error) {
      this.show(null)
      if (error !== CANCELLED && !this.cancelled) this.note('error', error instanceof Error ? describeError(error) : String(error))
    } finally {
      for (const off of offs) off()
      this.settleForm = null
    }
  }

  private restart() {
    this.reader.reset()
    this.writer.reset()
    this.called = false
  }

  /** The canvas the button is on, with its parameters as this person sees them. */
  private async page(): Promise<Json> {
    const { store, request } = this
    const id = surfaceOf(store, request.cellId)
    if (!id) return {}
    const page = store.outline.get(id)
    return { id, title: page?.title ?? page?.name ?? '', params: (await readParams(store, id)).values }
  }

  // ---- the window

  private show(phase: UiPhase | null) {
    this.phase = phase
    this.working = false
    const { state } = this
    if (phase) state.shown = this
    else if (state.shown === this) state.shown = null
    state.emitter.emit()
  }

  private note(kind: UiNote['kind'], text: string) {
    this.state.notes.set(this.request.cellId, { kind, text })
    this.state.emitter.emit()
  }

  submitForm(values: Record<string, Json>) {
    if (this.phase?.kind !== 'form' || this.working) return
    this.typed.set(this.phase.name, values)
    this.working = true
    this.state.emitter.emit()
    this.settleForm?.(values)
  }

  /** Close the window: before a run has started this is "cancel", afterwards the run goes on without it. A run that was
   * only looked at gives way to the rest of the script. */
  readonly close = () => {
    if (this.phase?.kind === 'run') { const seen = this.settleForm; this.settleForm = null; this.show(null); seen?.(null); return }
    if (this.started) { this.show(null); return }
    this.cancelled = true
    const form = this.settleForm
    this.settleForm = null
    const run = this.settleRun
    this.settleRun = null
    if (form || run) { form?.(null); run?.(null); this.show(null) } else this.ending.abort(CANCELLED)
  }

  /** Run the script again from its first line: the same records as they are now, the forms as they were filled in. */
  readonly again = () => {
    if (this.started) return
    this.settleForm = null
    this.settleRun = null
    if (this.repeat) { const repeat = this.repeat; this.repeat = null; repeat(true) } else this.attempt.abort(AGAIN)
  }
  private repeat: ((again: boolean) => void) | null = null

  /** Show why it stopped; true: the person goes back to correct it. */
  private failed(error: unknown): Promise<boolean> {
    return new Promise((resolve) => {
      const done = (again: boolean) => { this.ending.signal.removeEventListener('abort', ended); this.repeat = null; resolve(again) }
      const ended = () => done(false)
      this.repeat = done
      this.ending.signal.addEventListener('abort', ended, { once: true })
      this.show({ kind: 'failed', error: error instanceof Error ? describeError(error) : String(error), at: error instanceof UiMacroError ? error.at : undefined })
    })
  }

  /** The button, its macro, a bound Block or a permission went away while the call was open. */
  private check() {
    if (this.started || this.ending.signal.aborted) return
    const { store, request, contract } = this
    const gone = (name: string) => this.ending.abort(new UiMacroError('GONE', aiwsT('aiworkspace.uimacro.error.gone', { name }), name))
    if (!readable(store.outline.get(request.cellId)) || !readable(store.outline.get(request.wishId))) { gone(this.title); return }
    for (const [name, spec] of Object.entries(contract.blocks ?? {})) {
      const id = request.binding.blocks?.[name]?.cell_id
      const block = id ? store.outline.get(id) : undefined
      if (id && (!readable(block) || (block.source_id && !readable(store.outline.get(block.source_id))))) { gone(entryTitle(name, spec)); return }
    }
    for (const part of ['samples', 'tables'] as const) {
      for (const [name, spec] of Object.entries(contract[part] ?? {})) {
        const id = request.binding[part]?.[name]?.entity_id
        if (id && !readable(store.outline.get(id))) { gone(entryTitle(name, spec)); return }
      }
    }
    for (const [name, spec] of Object.entries(contract.backends ?? {})) {
      const id = request.binding.backends?.[name]?.wish_id
      const wish = id ? store.outline.get(id) : undefined
      if (id && !(readable(wish) && wish.capabilities.includes('run'))) { this.ending.abort(new UiMacroError('NOT_RUNNER', aiwsT('aiworkspace.devicerun.error.notRunner'), entryTitle(name, spec))); return }
    }
  }

  // ---- what the script asks

  private async answer(question: UiQuestion): Promise<Json | undefined> {
    if (this.cancelled && question.what !== 'notice') { this.ending.abort(CANCELLED); throw new UiMacroError('CANCELLED', '') }
    switch (question.what) {
      case 'read': return this.reader.read(question.name, question.kind)
      case 'dialog': return this.dialog(question.name, question.initial, question.choices)
      case 'notice': this.note('notice', question.text); return null
      case 'save':
        // once a run has started, what it writes itself is no reason to ask again
        if (!this.started && !await this.unchanged()) return this.waitAgain()
        return this.writer.save(question.rows, question.pages)
      case 'createPage': {
        if (!await this.unchanged()) return this.waitAgain()
        const page = await this.writer.createPage(question.name, question.options)
        if (question.options.open) this.request.open?.(page.id)
        return page
      }
      case 'callBackend': return this.callBackend(question.name, question.params)
      case 'waitRun': {
        if (question.run_id !== this.started?.run_id) throw new UiMacroError('NOT_THIS_RUN', aiwsT('aiworkspace.uimacro.error.notThisRun'))
        return outcomeOf(await this.store.wish.ended(question.run_id))
      }
      case 'openRun': {
        await this.store.wish.follow(question.run_id)
        await new Promise<void>((resolve) => {
          this.settleForm = () => resolve()
          this.show({ kind: 'run', runId: question.run_id })
        })
        const run = this.store.wish.runById(question.run_id)
        return run ? outcomeOf(run) : null
      }
      case 'sendToAgent': return this.sendToAgent(question.text)
    }
  }

  /** A task for the person's own Agent, in the conversation of its panel. What a page wrote is not their word yet: they
   * see all of it, may change it, and send it themselves. */
  private async sendToAgent(text: string): Promise<Json> {
    const { store, request } = this
    if (this.called) throw new UiMacroError('ALREADY_CALLED', aiwsT('aiworkspace.uimacro.error.afterCall'))
    const agent = isGuestPrincipal(store.session.info().principal) ? null : await panelAgent()
    if (!agent) throw new UiMacroError('NO_AGENT', aiwsT('aiworkspace.jarvis.none') + ' ' + aiwsT('aiworkspace.jarvis.noneHint'))
    const answer = await this.form('$agent', {
      title: aiwsT('aiworkspace.jarvis.title', { name: agent.name }), submit: aiwsT('aiworkspace.sourcereq.send'),
      fields: [{ name: 'text', type: 'text', title: aiwsT('aiworkspace.jarvis.placeholder', { name: agent.name }), max: MAX_TASK }],
    }, { text: this.typed.get('$agent')?.text ?? text }, {})
    if (!answer) return { cancelled: true }
    if (store.session.status().kind !== 'live') throw new UiMacroError('OFFLINE', aiwsT('aiworkspace.shell.needsOnline'))
    const workspace = store.session.workspaceId
    const requestId = randomId()
    await sendToPanelSession(agent, taskMessage(workspace, request.cellId, String(answer.text), requestId), { workspace, requestId })
    openJarvis(store)
    return { cancelled: false }
  }

  private async dialog(name: string, initial: Record<string, Json>, choices: Record<string, UiRecord[]>): Promise<Json> {
    const spec = this.contract.dialogs?.[name]
    if (!spec) throw new UiMacroError('UNDECLARED', aiwsT('aiworkspace.uimacro.error.undeclared', { name }), name)
    if (this.called) throw new UiMacroError('ALREADY_CALLED', aiwsT('aiworkspace.uimacro.error.afterCall'))
    const fields = new Map(spec.fields.map((field) => [field.name, field]))
    const noField = (key: string) => new UiMacroError('UNDECLARED', aiwsT('aiworkspace.uimacro.error.noField', { dialog: entryTitle(name, spec), field: key }), key)
    for (const key of Object.keys(choices)) if (fields.get(key)?.type !== 'record') throw noField(key)
    const values: Record<string, Json> = {}
    for (const field of spec.fields) if (field.default !== undefined) values[field.name] = field.default
    for (const [key, value] of Object.entries(initial)) {
      const field = fields.get(key)
      if (!field) throw noField(key)
      if (value === null || value === undefined || value === '') { if (value === null) delete values[key]; else if (value === '') values[key] = ''; continue }
      const problem = valueProblem(field.type === 'enum' && field.readonly ? { ...field, type: 'line' } : field, recordId(field.type, value))
      if (problem) throw new UiMacroError('INITIAL', aiwsT('aiworkspace.uimacro.error.field', { field: entryTitle(key, field), reason: problem }), key)
      values[key] = value
    }
    const typed = this.typed.get(name)
    if (typed) for (const field of spec.fields) if (!field.readonly && (field.type !== 'record' || field.name in choices) && field.name in typed) values[field.name] = typed[field.name]
    const answered = await this.form(name, spec, values, choices, this.request.binding.dialogs?.[name]?.cell_id)
    return { cancelled: !answered, values: answered ?? {} }
  }

  private async form(name: string, spec: UiDialogSpec, initial: Record<string, Json>, choices: Record<string, UiRecord[]>, cellId?: string): Promise<Record<string, Json> | null> {
    const answered = await new Promise<Record<string, Json> | null>((resolve) => {
      this.settleForm = resolve
      this.show({ kind: 'form', name, spec, initial, choices, cellId, round: ++this.rounds })
    })
    this.settleForm = null
    return answered
  }

  private async callBackend(name: string, params: Record<string, Json | undefined>): Promise<Json> {
    const { store, request } = this
    const spec = this.contract.backends?.[name]
    if (!spec) throw new UiMacroError('UNDECLARED', aiwsT('aiworkspace.uimacro.error.undeclared', { name }), name)
    if (this.called) throw new UiMacroError('ALREADY_CALLED', aiwsT('aiworkspace.uimacro.error.once'))
    const wishId = request.binding.backends?.[name]?.wish_id
    const title = entryTitle(name, spec)
    if (!wishId) throw new UiMacroError('NOT_BOUND', aiwsT('aiworkspace.uimacro.error.notBound', { name: title }), name)
    const wish = store.outline.get(wishId)
    if (!readable(wish)) throw new UiMacroError('GONE', aiwsT('aiworkspace.uimacro.error.gone', { name: title }), name)
    if (!wish.capabilities.includes('run')) throw new UiMacroError('NOT_RUNNER', aiwsT('aiworkspace.devicerun.error.notRunner'), name)
    this.called = true
    const { release } = await store.session.delegatedMacro('macro.get', { wish_id: wishId })
    const given = release ? mapParams(release.params, spec.params, params, this.reader.records) : {}
    if (!await this.unchanged()) return this.waitAgain()
    const options = { cellId: request.cellId }
    let refusal: unknown
    const prepared: PreparedCommandRun | null = await prepareRun(store, { wishId, options }, given).catch((e: unknown) => {
      if (!(e instanceof ServiceFailure)) throw e
      refusal = e
      return null
    })
    // a value the macro refuses goes back to the form it came from
    const wrong = prepared?.problems.find((problem) => problem.param && problem.param in given)
    if (wrong) {
      const param = paramTitle(release?.params, wrong.param!)
      // some of the reasons begin with the name themselves
      const reason = problemText({ ...wrong, param })
      throw new UiMacroError(wrong.code, reason.startsWith(param) ? reason : aiwsT('aiworkspace.uimacro.error.param', { param, reason }), wrong.param)
    }
    if (refusal instanceof ServiceFailure && refusal.subCode === 'PARAM_REFUSED') throw refusal
    const start = (token: string) => this.start(wishId, token)
    if (prepared?.confirm_token && prepared.ready && !prepared.release.confirm && !prepared.running) {
      return this.took(await start(prepared.confirm_token))
    }
    const run = await new Promise<WishRunView | null>((resolve) => {
      this.settleRun = resolve
      this.show({
        kind: 'confirm',
        request: {
          id: nextRequest(), wishId, options, params: given, prepared,
          started: (view) => { this.started = view; void this.remember({ wish_id: wishId, run_id: view.run_id }); this.settleRun = null; resolve(view) },
          closed: () => undefined,
          ui: { close: this.close, back: this.typed.size ? this.again : undefined, check: () => this.unchanged(), start },
        },
      })
    })
    return run ? { run_id: run.run_id, state: 'started' } : { cancelled: true }
  }

  private took(run: WishRunView): Json {
    this.started = run
    macroChanged(this.store)
    this.show(null)
    return { run_id: run.run_id, state: 'started' }
  }

  /** The id of the confirmation is kept until the run's own is known, so a lost answer can be looked up later: it is
   * saved before the start goes out, or an older entry could come back after a reload. */
  private async start(wishId: string, token: string): Promise<WishRunView> {
    await this.remember({ wish_id: wishId, confirm_token: token })
    try {
      const run = await this.store.wish.beginDelegated(wishId, token)
      void this.remember({ wish_id: wishId, run_id: run.run_id })
      return run
    } catch (error) {
      if (!(error instanceof UiMacroError && error.code === 'START_UNKNOWN')) void keepLast(this.store, this.request.cellId, null)
      throw error
    }
  }

  private remember(run: Omit<UiLastRun, 'at'>): Promise<void> {
    return keepLast(this.store, this.request.cellId, { ...run, at: new Date().toISOString() })
  }

  /** What was read is as it was; else the window says what changed and offers the round again. */
  private async unchanged(): Promise<boolean> {
    const titles = await this.reader.changed()
    if (!titles.length) return true
    this.show({ kind: 'changed', titles })
    return false
  }

  private waitAgain(): Promise<never> { return new Promise(() => undefined) }
}

const paramTitle = (params: DelegatedMacroParam[] | undefined, name: string) => entryTitle(name, params?.find((p) => p.name === name))

/** The parameters a script gives, checked against what the published macro declares. Nothing is dropped or replaced: a
 * name it does not take, an empty value it needs, or a record of another table names the parameter. A value left out
 * takes the macro's default. */
export function mapParams(declared: DelegatedMacroParam[], allowed: string[] | undefined, given: Record<string, Json | undefined>, records: ReadonlyMap<string, string>): Record<string, Json> {
  const out: Record<string, Json> = {}
  for (const [name, raw] of Object.entries(given)) {
    if (raw === undefined) continue
    const spec = declared.find((p) => p.name === name)
    if (!spec || (allowed && !allowed.includes(name))) throw new UiMacroError('PARAM_UNKNOWN', aiwsT(spec ? 'aiworkspace.uimacro.error.paramUndeclared' : 'aiworkspace.uimacro.error.paramUnknown', { param: name }), name)
    const refuse = (reason: string) => new UiMacroError('PARAM_INVALID', aiwsT('aiworkspace.uimacro.error.param', { param: entryTitle(name, spec), reason }), name)
    if (raw === null) {
      if (!spec.optional || spec.default !== undefined || spec.from) throw refuse(aiwsT('aiworkspace.uimacro.value.empty'))
      continue
    }
    const value = recordId(spec.type, raw)
    const problem = valueProblem({ ...spec, type: spec.type === 'id' || spec.type === 'runtime' ? 'line' : spec.type }, value)
    if (problem) throw refuse(problem)
    if (spec.type === 'record') {
      const from = typeof raw === 'object' && !Array.isArray(raw) && typeof raw.source_id === 'string' ? raw.source_id : records.get(String(value))
      if (from && spec.input_id && from !== spec.input_id) throw refuse(aiwsT('aiworkspace.uimacro.value.otherTable'))
    }
    out[name] = value
  }
  return out
}
