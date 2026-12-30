/* UndoCoordinator (design §2.7): one per session, one stack.
 *
 *   { kind: 'editor', entity_id }  one step of a rich text editor's Loro UndoManager
 *   { kind: 'commit', commit_id }  an accepted Compensable commit → `doc.undo`
 *
 * Ctrl/Cmd+Z pops exactly one entry and hands it to its executor. Editors do not bind undo keys
 * themselves. Redo of a commit is the undo of its compensating commit (there is no redo storage on
 * the backend).
 *
 *   { kind: 'pending', key }       replica session: a submission that was not sent yet → it is removed
 *                                  from the pending queue (no network). Once the backend accepted it the
 *                                  entry becomes a `commit` entry.
 *   { kind: 'resubmit', … }        the redo of a removed pending submission: the same operations again, under the
 *                                  preconditions it was first submitted with (what it depended on must still hold). */

import type { WorkspaceSession } from '../api/session'
import type { CommitOutcome, Operation } from '../api/types'
import { aiwsT } from '../i18n'
import { Emitter } from './emitter'

export type UndoEntry =
  /** `steps`: how many UndoManager steps this entry groups (typing within a short pause is one entry). */
  | { kind: 'editor'; entity_id: string; editor_id: string; steps: number; last_at: number }
  /** Pictures put into a text and not part of it yet (richtext/pictures.ts): gone once they are. */
  | { kind: 'upload'; editor_id: string; group: string }
  | { kind: 'commit'; commit_id: string; label: string }
  | { kind: 'pending'; key: string; label: string }
  | { kind: 'resubmit'; operations: Operation[]; preconditions?: unknown[]; label: string }

export interface EditorUndoHandle {
  undo(): boolean
  redo(): boolean
  /** Take uploads that are under way back, or start them again. */
  upload(direction: 'undo' | 'redo', group: string): boolean
}

/** Editor changes closer together than this are one undo entry. */
const EDITOR_MERGE_MS = 400

export interface UndoSnapshot {
  undo: readonly UndoEntry[]
  redo: readonly UndoEntry[]
  busy: boolean
  /** Result of the last undo/redo that needs the user's attention (conflict, NOT_UNDOABLE…). */
  problem: string | null
}

type Direction = 'undo' | 'redo'

/** The messages of one direction: whole sentences per direction (the verb is part of each). */
const TEXT: Record<Direction, { conflict: string; cannot: string; unknown: string; incomplete: string; noEditorStep: string; notPending: string; failed: string }> = {
  undo: {
    conflict: 'aiworkspace.core.undo.conflict.undo',
    cannot: 'aiworkspace.core.undo.cannot.undo',
    unknown: 'aiworkspace.core.undo.unknown.undo',
    incomplete: 'aiworkspace.core.undo.incomplete.undo',
    noEditorStep: 'aiworkspace.core.undo.noEditorStep.undo',
    notPending: 'aiworkspace.core.undo.notPending.undo',
    failed: 'aiworkspace.core.undo.failed.undo',
  },
  redo: {
    conflict: 'aiworkspace.core.undo.conflict.redo',
    cannot: 'aiworkspace.core.undo.cannot.redo',
    unknown: 'aiworkspace.core.undo.unknown.redo',
    incomplete: 'aiworkspace.core.undo.incomplete.redo',
    noEditorStep: 'aiworkspace.core.undo.noEditorStep.redo',
    notPending: 'aiworkspace.core.undo.notPending.redo',
    failed: 'aiworkspace.core.undo.failed.redo',
  },
}

function describeFailure(direction: Direction, label: string, outcome: CommitOutcome): string {
  const text = TEXT[direction]
  if (outcome.status === 'conflict') {
    return aiwsT(text.conflict, { label, count: outcome.conflicts?.length ?? 0, code: outcome.code })
  }
  if (outcome.status === 'rejected') {
    const detail = outcome.errors?.[0]?.detail ?? outcome.detail ?? ''
    if (outcome.code === 'NOT_UNDOABLE') return detail ? aiwsT('aiworkspace.core.undo.notUndoableDetail', { label, detail }) : aiwsT('aiworkspace.core.undo.notUndoable', { label })
    return aiwsT(text.cannot, { label, reason: `${outcome.code}${detail ? ` — ${detail}` : ''}` })
  }
  if (outcome.status === 'unknown') return aiwsT(text.unknown, { label, detail: outcome.detail })
  if (outcome.status === 'storage_failed') return aiwsT(text.incomplete, { label, detail: outcome.detail })
  return ''
}

export class UndoCoordinator {
  private undoStack: UndoEntry[] = []
  private redoStack: UndoEntry[] = []
  private busy = false
  private problem: string | null = null
  private replaying = false
  private chain: Promise<void> = Promise.resolve()
  private readonly sending = new Set<Promise<void>>()
  private readonly editors = new Map<string, EditorUndoHandle>()
  private readonly emitter = new Emitter()
  private cached: UndoSnapshot = { undo: [], redo: [], busy: false, problem: null }
  private readonly session: WorkspaceSession
  readonly subscribe = this.emitter.subscribe

  constructor(session: WorkspaceSession) {
    this.session = session
  }

  snapshot = (): UndoSnapshot => this.cached

  private publish() {
    this.cached = { undo: [...this.undoStack], redo: [...this.redoStack], busy: this.busy, problem: this.problem }
    this.emitter.emit()
  }

  registerEditor(editorId: string, handle: EditorUndoHandle): () => void {
    this.editors.set(editorId, handle)
    return () => {
      this.editors.delete(editorId)
      // Steps of a closed document cannot be executed any more.
      this.keepOnly((entry) => entry.kind !== 'upload' || entry.editor_id !== editorId)
      this.forgetEditorSteps(editorId)
    }
  }

  private keepOnly(wanted: (entry: UndoEntry) => boolean) {
    this.undoStack = this.undoStack.filter(wanted)
    this.redoStack = this.redoStack.filter(wanted)
    this.publish()
  }

  forgetEditorSteps(editorId: string) {
    this.keepOnly((entry) => entry.kind !== 'editor' || entry.editor_id !== editorId)
  }

  pushUpload(editorId: string, group: string) {
    this.undoStack.push({ kind: 'upload', editor_id: editorId, group })
    this.redoStack = []
    this.publish()
  }

  forgetUpload(group: string) {
    this.keepOnly((entry) => entry.kind !== 'upload' || entry.group !== group)
  }

  hasEditorSteps(editorId: string): boolean {
    return [...this.undoStack, ...this.redoStack].some((entry) => entry.kind === 'editor' && entry.editor_id === editorId)
  }

  /** What follows is an entry of its own, however soon it comes. */
  seal(editorId: string) {
    const top = this.undoStack.at(-1)
    if (top?.kind === 'editor' && top.editor_id === editorId) top.last_at = 0
  }

  /** Called by an editor for every step its UndoManager records (not while this coordinator replays one). */
  pushEditorStep(entityId: string, editorId: string) {
    if (this.replaying) return
    const now = Date.now()
    const top = this.undoStack.at(-1)
    if (top && top.kind === 'editor' && top.editor_id === editorId && now - top.last_at < EDITOR_MERGE_MS) {
      top.steps += 1
      top.last_at = now
    } else {
      this.undoStack.push({ kind: 'editor', entity_id: entityId, editor_id: editorId, steps: 1, last_at: now })
    }
    this.redoStack = []
    this.publish()
  }

  /** Called for every accepted Compensable commit made by this session. */
  pushCommit(commitId: string, label: string) {
    this.undoStack.push({ kind: 'commit', commit_id: commitId, label })
    this.redoStack = []
    this.publish()
  }

  /** A submission of this session was saved on this device and is waiting to be sent. */
  pushPending(key: string, label: string) {
    this.undoStack.push({ kind: 'pending', key, label })
    this.redoStack = []
    this.publish()
  }

  /** The backend settled a pending submission: accepted → it is now undone like any commit; refused → nothing to undo. */
  resolvePending(key: string, commitId: string | null) {
    const settle = (stack: UndoEntry[]) => stack.flatMap((entry): UndoEntry[] => {
      if (entry.kind !== 'pending' || entry.key !== key) return [entry]
      return commitId ? [{ kind: 'commit', commit_id: commitId, label: entry.label }] : []
    })
    this.undoStack = settle(this.undoStack)
    this.redoStack = settle(this.redoStack)
    this.publish()
  }

  dismissProblem() {
    this.problem = null
    this.publish()
  }

  /** A submission of this session on its way to the backend: an undo asked for meanwhile waits for its answer, so it
   * takes back that submission and not the one before it. */
  hold<T>(submission: Promise<T>): Promise<T> {
    const answered = submission.then(() => undefined, () => undefined)
    this.sending.add(answered)
    void answered.then(() => { this.sending.delete(answered) })
    return submission
  }

  undo(): Promise<void> { return this.enqueue('undo') }
  redo(): Promise<void> { return this.enqueue('redo') }

  private enqueue(direction: Direction): Promise<void> {
    const run = this.chain.then(() => Promise.all([...this.sending])).then(() => this.step(direction))
    this.chain = run.catch(() => undefined)
    return run
  }

  private async step(direction: Direction) {
    const from = direction === 'undo' ? this.undoStack : this.redoStack
    const to = direction === 'undo' ? this.redoStack : this.undoStack
    const entry = from.pop()
    if (!entry) return
    const text = TEXT[direction]
    this.problem = null
    if (entry.kind === 'editor') {
      const handle = this.editors.get(entry.editor_id)
      this.replaying = true
      let done = false
      try {
        for (let i = 0; handle && i < entry.steps; i++) {
          if (!(direction === 'undo' ? handle.undo() : handle.redo())) break
          done = true
        }
      } finally { this.replaying = false }
      // never extend a replayed entry with later typing
      if (done) to.push({ ...entry, last_at: 0 })
      else this.problem = aiwsT(text.noEditorStep)
      this.publish()
      return
    }
    if (entry.kind === 'upload') {
      if (this.editors.get(entry.editor_id)?.upload(direction, entry.group)) to.push(entry)
      else this.problem = aiwsT(text.noEditorStep)
      this.publish()
      return
    }
    if (entry.kind === 'pending') {
      // not sent yet: taking it out of the queue is the whole undo, no network involved
      try {
        const removed = await this.session.offline?.discardPending(entry.key)
        if (removed) to.push({ kind: 'resubmit', ...removed, label: entry.label })
        else this.problem = aiwsT(text.notPending, { label: entry.label })
      } catch (error) {
        from.push(entry)
        this.problem = aiwsT(text.cannot, { label: entry.label, reason: error instanceof Error ? error.message : String(error) })
      }
      this.publish()
      return
    }
    if (entry.kind === 'resubmit') {
      this.busy = true
      this.publish()
      try {
        const outcome = await this.session.commit(entry.operations, { message: entry.label, meta: { label: entry.label }, preconditions: entry.preconditions })
        if (outcome.status === 'saved_locally') to.push({ kind: 'pending', key: outcome.idempotency_key, label: entry.label })
        else if (outcome.status === 'accepted') to.push({ kind: 'commit', commit_id: outcome.commit_id, label: entry.label })
        else {
          if (outcome.status === 'storage_failed') from.push(entry)
          this.problem = describeFailure(direction, entry.label, outcome)
        }
      } catch (error) {
        from.push(entry)
        this.problem = aiwsT(text.failed, { error: error instanceof Error ? error.message : String(error) })
      } finally {
        this.busy = false
        this.publish()
      }
      return
    }
    this.busy = true
    this.publish()
    try {
      const outcome = await this.session.undoCommit(entry.commit_id)
      if (outcome.status === 'accepted') {
        // The compensating commit is what the opposite direction has to undo.
        to.push({ kind: 'commit', commit_id: outcome.commit_id, label: entry.label })
        await this.session.whenApplied(outcome.seq)
      } else {
        if (outcome.status === 'unknown') from.push(entry)
        this.problem = describeFailure(direction, entry.label, outcome)
      }
    } catch (error) {
      from.push(entry)
      this.problem = aiwsT(text.failed, { error: error instanceof Error ? error.message : String(error) })
    } finally {
      this.busy = false
      this.publish()
    }
  }
}
