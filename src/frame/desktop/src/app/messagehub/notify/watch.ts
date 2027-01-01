import { newerStatus } from '@buckyos/desktop-shared/activity/model'
import { isNotifyClosed, isNotifySettled, NOTIFY_ACTION_ANSWER, NOTIFY_ACTION_DISMISS, notifyTaskResult, resultOption, resultText, TASK_ERR_ALREADY_COMPLETED, TASK_ERR_REVISION_CONFLICT, validateNotifyAnswer, type NotifyAnswer, type NotifyResult, type NotifyView } from './model'

/** What answering needs of a notification's TaskMgr task. */
export interface NotifyTaskState {
  revision: number
  phase: string
  outcome?: string
  completed_by?: { user_id: string; app_id: string }
  completed_at?: number
  result?: unknown
}

export type NotifyReadFailure = 'missing' | 'denied' | 'error'

/**
 * msg-center `notify.*` plus the TaskMgr side of answering an `input`. Two
 * implementations: the msg-center / TaskMgr client (`api.ts`) and the
 * scripted mock (`mock/notify.ts`).
 */
/** The `notify.list` filters used; newest first. */
export interface NotifyListQuery {
  include_questions?: boolean
  status?: NotifyView['status'][]
  kind?: NotifyView['kind']
  category?: NotifyView['category']
  agent_did?: string
  session_id?: string
  goal_id?: string
  limit?: number
}

export interface NotifyBackend {
  get(notifyId: string): Promise<NotifyView>
  /** The caller's own notifications, newest first. */
  list(query: NotifyListQuery): Promise<NotifyView[]>
  ack(notifyId: string): Promise<NotifyView>
  dismiss(notifyId: string): Promise<NotifyView>
  getTask(taskId: string): Promise<NotifyTaskState>
  commitResult(taskId: string, result: unknown, expectedRevision: number): Promise<NotifyTaskState>
  /** TaskMgr error code of a failed call (`task_already_completed`, `revision_conflict`, …). */
  taskErrorCode(error: unknown): string | null
  failure(error: unknown): NotifyReadFailure
  /** Calls `onHint` when the notification may have changed (`/obj/taskmgr/<task_id>/changed` for an `input`): only a hint to read again. */
  subscribe(notifyId: string, taskId: string | undefined, onHint: () => void): () => void
  /** The logged-in user as TaskMgr names a submitter. */
  submitter(): Promise<string>
  now(): number
}

/** The state of one notification: every card of it reads this same entry. */
export interface NotifyEntry {
  notifyId: string
  status: 'loading' | 'ready' | NotifyReadFailure
  view?: NotifyView
  /** A read failed after a good one, so `view` may be outdated. */
  stale: boolean
  answerState?: 'submitting' | 'unknown' | 'committed' | 'closed' | 'failed'
  checking?: boolean
}

export type NotifyCommit = 'committed' | 'already_closed' | 'unknown'
type AnswerReceipt = { kind: NotifyCommit; task?: NotifyTaskState }

function needsCheck(entry?: NotifyEntry) {
  return entry?.answerState === 'unknown' || entry?.answerState === 'committed' || entry?.answerState === 'closed'
}

function taskAnswer(view: NotifyView, task: NotifyTaskState): NotifyView | undefined {
  if (task.phase !== 'Terminal' || (task.outcome && task.outcome !== 'Succeeded')) return
  const raw = task.result as Partial<NotifyResult> & { kind?: string } | undefined
  if (raw?.kind !== 'human') return
  const actor = task.completed_by
  const result: NotifyResult = {
    action: raw.action ?? NOTIFY_ACTION_ANSWER,
    values: raw.values,
    submitted_by: raw.submitted_by,
    submitted_at: raw.submitted_at,
    committed_by: actor ? `${actor.user_id}|${actor.app_id}` : undefined,
  }
  const status = result.action === NOTIFY_ACTION_DISMISS ? 'dismissed' : 'answered'
  if (status === 'answered' && !resultOption(result) && !resultText(result)) return
  return { ...view, status, result, closed_at_ms: task.completed_at ?? view.closed_at_ms }
}

/**
 * Commits an answer to the task of an `input` (`commit_notify_answer`): read
 * the latest snapshot, write with `expected_revision`; first wins. A lost
 * race is not an error: the caller re-reads and shows the final result.
 */
export async function commitNotifyAnswer(backend: Pick<NotifyBackend, 'getTask' | 'commitResult' | 'taskErrorCode'>, taskId: string, answer: NotifyAnswer, submittedBy: string, nowMs: number): Promise<AnswerReceipt> {
  for (let attempt = 0; attempt < 3; attempt++) {
    const task = await backend.getTask(taskId)
    if (task.phase === 'Terminal' || task.result != null) return { kind: 'already_closed', task }
    try {
      const committed = await backend.commitResult(taskId, notifyTaskResult(answer, submittedBy, nowMs), task.revision)
      return { kind: 'committed', task: committed }
    } catch (error) {
      const code = backend.taskErrorCode(error)
      if (code === TASK_ERR_ALREADY_COMPLETED) return { kind: 'already_closed' }
      if (code === TASK_ERR_REVISION_CONFLICT) continue
      if (!code) return { kind: 'unknown' }
      throw error
    }
  }
  const task = await backend.getTask(taskId)
  if (task.phase === 'Terminal' || task.result != null) return { kind: 'already_closed', task }
  throw Error('task_keeps_changing')
}

export interface NotifyWatchOptions {
  /** Delay before the n-th poll of an open notification; the last one repeats. */
  pollDelaysMs?: number[]
  /** Polling stops after this many polls; hints and `resync` still re-read. */
  maxPolls?: number
  maxConcurrentReads?: number
}

interface Watch {
  refs: number
  polls: number
  timer?: ReturnType<typeof setTimeout>
  close?: () => void
}

/**
 * Shared cache of notification states, keyed by `notify_id`. The home record
 * and every copy of a notification read one entry, so all of its cards show
 * the same state. A watched notification is read once, then again on a hint
 * (its task's kevent) or a bounded backoff poll until it is settled: closed,
 * or a `notice` that was read. A closed one is never read again unless asked;
 * a read `notice` only when the page comes back (`resync`).
 */
export class NotifyWatch {
  private readonly backend: NotifyBackend
  private readonly pollDelaysMs: number[]
  private readonly maxPolls: number
  private readonly maxConcurrentReads: number
  private entries = new Map<string, NotifyEntry>()
  private watches = new Map<string, Watch>()
  private reading = new Map<string, { again: boolean; manual: boolean; done: Promise<void> }>()
  private restoring?: Promise<void>
  private signingIn?: Promise<string>
  private listeners = new Set<() => void>()
  private activeReads = 0
  private waitingReads: Array<{ notifyId: string; start: () => void }> = []
  private startingReads = false
  private onScreen = new Set<string>()
  private changes = 0

  constructor(backend: NotifyBackend, options: NotifyWatchOptions = {}) {
    this.backend = backend
    this.pollDelaysMs = options.pollDelaysMs ?? [3_000, 5_000, 10_000, 20_000, 30_000]
    this.maxPolls = options.maxPolls ?? 120
    this.maxConcurrentReads = options.maxConcurrentReads ?? 4
  }

  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener) } }
  /** Changes so far: a snapshot for views that read many entries. */
  version = () => this.changes
  entry(notifyId: string): NotifyEntry | undefined { return this.entries.get(notifyId) }
  /** A fresh `notify.list`, outside the per-notification cache. */
  async list(query: NotifyListQuery): Promise<NotifyView[]> {
    return (await this.backend.list(query)).map(view => {
      const current = this.entries.get(view.notify_id)?.view
      return current && (!newerStatus(current.status, view.status) || (current.result && !view.result)) ? current : view
    }).filter(view => !query.status || query.status.includes(view.status))
  }

  private emit() {
    this.changes++
    this.listeners.forEach(listener => listener())
  }

  private set(entry: NotifyEntry) {
    this.entries.set(entry.notifyId, entry)
    this.emit()
  }

  private viewer?: string
  private viewerLoading = false
  private submitter() {
    this.signingIn ??= this.backend.submitter().finally(() => { this.signingIn = undefined })
    return this.signingIn
  }

  /** The logged-in user as a submitter (`result.submitted_by`), once known; the first call starts loading it. */
  me(): string | undefined {
    if (this.viewer === undefined && !this.viewerLoading) {
      this.viewerLoading = true
      void this.submitter().then(name => { this.viewer = name; this.emit() }, () => { this.viewerLoading = false })
    }
    return this.viewer
  }

  private setView(view: NotifyView) {
    const previous = this.entries.get(view.notify_id)
    if (!newerStatus(previous?.view?.status, view.status) || (previous?.view?.result && !view.result)) return this.afterRead(view.notify_id)
    const incomplete = view.status === 'answered' && !view.result && !!view.task_id
    const answerState = incomplete ? (previous?.answerState === 'committed' ? 'committed' : 'closed')
      : isNotifyClosed(view.status) ? undefined : previous?.answerState
    this.set({ notifyId: view.notify_id, status: 'ready', view, stale: false, answerState, checking: answerState && previous?.checking })
    this.afterRead(view.notify_id)
  }

  /** Keeps the notification current until released. */
  watch(notifyId: string): () => void {
    let watch = this.watches.get(notifyId)
    if (!watch) { watch = { refs: 0, polls: 0 }; this.watches.set(notifyId, watch) }
    const entry = watch
    entry.refs++
    if (entry.refs === 1) {
      const known = this.entries.get(notifyId)
      if (!known) this.set({ notifyId, status: 'loading', stale: false })
      if (known?.view && isNotifySettled(known.view.kind, known.view.status) && !needsCheck(known)) this.afterRead(notifyId)
      else void this.refresh(notifyId)
    }
    let released = false
    return () => {
      if (released) return
      released = true
      entry.refs--
      if (entry.refs > 0) return
      if (entry.timer) clearTimeout(entry.timer)
      entry.close?.()
      this.watches.delete(notifyId)
    }
  }

  /** Reads the notification now and resolves to its entry (a link to it needs its `home` record). */
  async load(notifyId: string): Promise<NotifyEntry> {
    if (!this.entries.has(notifyId)) this.set({ notifyId, status: 'loading', stale: false })
    await this.refresh(notifyId)
    return this.entries.get(notifyId) ?? { notifyId, status: 'error', stale: false }
  }

  /** Reads the notifications not read yet (a filter needs every status), without watching them. */
  ensure(notifyIds: readonly string[]) {
    for (const notifyId of notifyIds) {
      if (this.entries.has(notifyId)) continue
      this.set({ notifyId, status: 'loading', stale: false })
      void this.refresh(notifyId)
    }
  }

  /** Reads again every watched notification that is still open (back online, page visible again). */
  resync() {
    if (!this.watches.size) return
    this.restoring ??= this.submitter().then(() => {
      for (const [notifyId, watch] of this.watches) {
        const entry = this.entries.get(notifyId)
        if (entry?.view && isNotifyClosed(entry.view.status) && !needsCheck(entry)) continue
        watch.polls = 0
        void this.refresh(notifyId)
      }
    }, () => {
      for (const id of this.watches.keys()) this.afterRead(id)
    }).finally(() => { this.restoring = undefined })
    return this.restoring
  }

  recheck(notifyId: string): Promise<void> {
    const entry = this.entries.get(notifyId)
    if (!needsCheck(entry) || entry?.checking) return Promise.resolve()
    return this.refresh(notifyId, true)
  }

  /** Reads the notification now; concurrent calls share one read and a call during a read reads once more. */
  refresh(notifyId: string, manual = false): Promise<void> {
    const pending = this.reading.get(notifyId)
    if (pending) { pending.again = true; pending.manual ||= manual; return pending.done }
    const state = { again: false, manual, done: Promise.resolve() }
    this.reading.set(notifyId, state)
    state.done = (async () => {
      do {
        state.again = false
        const explicit = state.manual
        state.manual = false
        await this.read(notifyId, explicit)
      } while (state.again)
    })().finally(() => { this.reading.delete(notifyId) })
    return state.done
  }

  private async slot<T>(notifyId: string, work: () => Promise<T>): Promise<T> {
    await new Promise<void>(start => {
      this.waitingReads.push({ notifyId, start })
      // The cards of a list ask together: the reads start once all of them have, so the order they asked in does not decide.
      if (this.startingReads) return
      this.startingReads = true
      queueMicrotask(() => { this.startingReads = false; this.startReads() })
    })
    try { return await work() } finally {
      this.activeReads--
      this.startReads()
    }
  }

  private startReads() {
    while (this.activeReads < this.maxConcurrentReads && this.waitingReads.length) {
      const [next] = this.waitingReads.splice(Math.max(0, this.waitingReads.findIndex(item => this.onScreen.has(item.notifyId))), 1)
      this.onScreen.delete(next.notifyId)
      this.activeReads++
      next.start()
    }
  }

  /** The card of this notification came on screen: its next read goes before the ones of cards that are not. */
  hurry(notifyId: string) {
    this.onScreen.add(notifyId)
  }

  private async read(notifyId: string, manual: boolean) {
    const entry = this.entries.get(notifyId)
    const taskId = entry?.view?.task_id
    try {
      if (taskId && entry?.view && needsCheck(entry)) {
        this.set({ ...entry, checking: true })
        const task = await this.slot(notifyId, () => this.backend.getTask(taskId)).catch(() => undefined)
        if (task) {
          const resolved = taskAnswer(entry.view, task)
          if (resolved) return this.setView(resolved)
          if (manual && entry.answerState === 'unknown' && task.phase === 'Waiting' && task.result == null) {
            this.set({ ...entry, answerState: 'failed', stale: false })
            return this.afterRead(notifyId)
          }
        }
      }
      const view = await this.slot(notifyId, () => this.backend.get(notifyId))
      const previous = this.entries.get(notifyId)
      if (previous?.status === 'ready' && !previous.stale && previous.view && JSON.stringify(previous.view) === JSON.stringify(view)) this.afterRead(notifyId)
      else this.setView(view)
    } catch (error) {
      const failure = this.backend.failure(error)
      const previous = this.entries.get(notifyId)
      if (previous?.answerState || (previous?.view && isNotifyClosed(previous.view.status))) return this.afterRead(notifyId)
      if (failure === 'error' && previous?.view) this.set({ ...previous, stale: true })
      else this.set({ notifyId, status: failure, stale: false })
      if (failure === 'error') this.schedulePoll(notifyId)
    } finally {
      const latest = this.entries.get(notifyId)
      if (latest?.checking) this.set({ ...latest, checking: false })
    }
  }

  /** Subscribes and polls an open watched notification; a settled one is left alone. */
  private afterRead(notifyId: string) {
    const watch = this.watches.get(notifyId)
    if (!watch) return
    const entry = this.entries.get(notifyId)
    const view = entry?.view
    if (view && isNotifySettled(view.kind, view.status) && !needsCheck(entry)) {
      if (watch.timer) clearTimeout(watch.timer)
      watch.timer = undefined
      watch.close?.()
      watch.close = undefined
      return
    }
    if (view && !watch.close) watch.close = this.backend.subscribe(notifyId, view.task_id, () => { void this.refresh(notifyId) })
    this.schedulePoll(notifyId)
  }

  private schedulePoll(notifyId: string) {
    const watch = this.watches.get(notifyId)
    if (!watch || watch.polls >= this.maxPolls) return
    if (watch.timer) clearTimeout(watch.timer)
    const delay = this.pollDelaysMs[Math.min(watch.polls, this.pollDelaysMs.length - 1)]
    watch.timer = setTimeout(() => {
      watch.timer = undefined
      watch.polls++
      void this.refresh(notifyId)
    }, delay)
  }

  /** `notice`: mark read. */
  async ack(notifyId: string) {
    this.setView(await this.backend.ack(notifyId))
  }

  /** `notice`: dismiss (archive every record). */
  async dismiss(notifyId: string) {
    this.setView(await this.backend.dismiss(notifyId))
  }

  async answer(notifyId: string, answer: NotifyAnswer): Promise<NotifyCommit> {
    if (!this.entries.get(notifyId)?.view) await this.load(notifyId)
    const entry = this.entries.get(notifyId)
    const view = entry?.view
    if (!view) throw Error(entry?.status ?? 'error')
    if (view.kind === 'notice') {
      if (answer.dismiss) await this.dismiss(notifyId)
      else await this.ack(notifyId)
      return 'committed'
    }
    if (entry.answerState === 'submitting') return 'unknown'
    if (needsCheck(entry)) {
      await this.refresh(notifyId)
      return needsCheck(this.entries.get(notifyId)) ? 'unknown' : 'already_closed'
    }
    if (isNotifyClosed(view.status) || !view.task_id) return 'already_closed'
    const invalid = validateNotifyAnswer(answer, view.prompt)
    if (invalid) throw Error(invalid)
    this.set({ ...entry, answerState: 'submitting' })
    let receipt: AnswerReceipt
    try {
      const submittedBy = await this.submitter()
      receipt = await commitNotifyAnswer(this.backend, view.task_id, answer, submittedBy, this.backend.now())
    } catch (error) {
      const latest = this.entries.get(notifyId)
      if (latest?.answerState !== 'submitting') return 'already_closed'
      this.set({ ...latest, answerState: 'failed' })
      throw error
    }
    const latest = this.entries.get(notifyId)
    if (latest?.view && (latest.answerState === 'submitting' || needsCheck(latest))) {
      const resolved = receipt.task && taskAnswer(latest.view, receipt.task)
      if (resolved) {
        this.setView(resolved)
        return receipt.kind
      }
      const answerState = receipt.kind === 'already_closed' || latest.answerState === 'closed' ? 'closed' : receipt.kind
      this.set({ ...latest, answerState })
      await this.refresh(notifyId)
    }
    if (receipt.kind === 'unknown') {
      const checked = this.entries.get(notifyId)
      if (checked?.view && isNotifyClosed(checked.view.status) && !needsCheck(checked)) {
        const result = checked.view.result
        const matches = answer.dismiss ? checked.view.status === 'dismissed'
          : checked.view.status === 'answered' && resultOption(result) === answer.option && resultText(result) === answer.text
        return matches ? 'committed' : 'already_closed'
      }
    }
    return receipt.kind
  }
}
