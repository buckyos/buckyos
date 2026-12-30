/* Client document management of an open rich text (design §3.3.7), one per workspace window and rich text however many
 * places show it: every editor view of it is bound to the same working document, one update goes out at a time and one
 * undo history covers them all. The views come and go (a card, the canvas, the expanded page); the document stays while
 * something is unsent or can still be undone.
 *
 *   confirmed doc  only updates the backend accepted (mine and, from the change stream, others')
 *   working doc    confirmed.fork() + local edits not yet accepted; bound to the editors
 *
 * editor transaction → working doc → debounce → `richtext.apply_update` (everything the working doc
 * has and the confirmed doc lacks) → accepted → the same bytes go into the confirmed doc.
 * Remote updates go into both. A refused update never stays in the working doc: its AST is kept as
 * a recoverable draft and the working doc is forked again from the confirmed one.
 *
 * Replica session (design §6.3): the confirmed doc comes from the replica's confirmed layer and the
 * working doc is "confirmed + this device's pending updates". An editor update becomes a
 * `richtext.apply_update` submission of the replica — durable on this device once the commit resolves
 * `saved_locally` — and `base doc` tracks what has been handed over that way, so each submission
 * carries only what the previous ones did not. Text typed offline therefore survives closing the tab
 * as pending rows; nothing else is persisted for it.
 *
 * A block moved or rewritten by somebody else is a new CRDT container: what I had typed in the old one and nobody has
 * yet would be in the history and nowhere in the text. `rescue` writes it again where the block is now, by a three-way
 * merge; what cannot be merged is kept for the user. The backend refuses (`conflict`) an update that edits such a block
 * without having seen the change, so it is done here and only here. */

import { LoroDoc, LoroList, LoroMap, UndoManager, VersionVector, type ContainerID, type OpId, type PeerID } from 'loro-crdt'
import { Node as PMNode } from 'prosemirror-model'
import type { EditorView } from 'prosemirror-view'
import { ServiceFailure } from '../api/client'
import { base64ToBytes, bytesToBase64, randomId } from '../api/ids'
import type { SubmissionEvent } from '../api/session'
import type { AstNode, CollabState, CommitEvent, CommitOutcome, Json, Operation, RichTextContent } from '../api/types'
import { Emitter } from '../state/emitter'
import { aiwsT } from '../i18n'
import { documentTitle } from '../ui/documents/preview'
import type { WorkspaceStore } from '../state/store'
import { astPlainText, deleteDraft, listDrafts, saveDraft, type RichTextDraft } from './drafts'
import { newBlockId } from './blockId'
import { linkLabel, localize, pictureIds } from './html'
import { loadLoro } from './loro'
import { mergeBlocks, type JsonNode } from './merge'
import { PictureUploads } from './pictures'
import { loroTextStyles } from './schema'
import { docOf, writeDoc, type SyncHost, type ViewBinding } from './sync'

const DEBOUNCE_MS = 500
/** Documents without a view that are kept for their undo history alone. */
const KEPT_WITHOUT_VIEW = 8
const RICHTEXT_BLOCK_OPS = new Set(['richtext.insert_blocks', 'richtext.replace_block', 'richtext.delete_blocks', 'richtext.move_block'])

export type CollabPhase = 'clean' | 'dirty' | 'sending' | 'blocked'

interface Documents { confirmed: LoroDoc; working: LoroDoc; base: LoroDoc }
interface Held { ready: Promise<RichTextCollab>; collab: RichTextCollab | null; views: number; usedAt: number }

const open = new WeakMap<WorkspaceStore, Map<string, Held>>()

/** Has `a` operations `b` lacks? */
function ahead(a: LoroDoc, b: LoroDoc): boolean {
  const order = a.oplogVersion().compare(b.oplogVersion())
  return order === undefined || order > 0
}

const THINGS = new Set(['image', 'object_embed', 'object_link', 'table', 'horizontal_rule'])
const nothingIn = (node: AstNode | JsonNode): boolean => !node.text && !THINGS.has(node.type) && ((node.content ?? []) as JsonNode[]).every(nothingIn)

/** What both versions hold. */
function meet(a: VersionVector, b: VersionVector): VersionVector {
  const other = b.toJSON()
  const out = new Map<PeerID, number>()
  for (const [peer, end] of a.toJSON()) { const have = other.get(peer); if (have) out.set(peer, Math.min(end, have)) }
  return new VersionVector(out)
}

/** The CRDT container behind every block. */
function containers(doc: LoroDoc): Map<string, ContainerID> {
  const out = new Map<string, ContainerID>()
  const walk = (map: LoroMap) => {
    const attrs = map.get('attributes')
    const id = attrs instanceof LoroMap ? attrs.get('block_id') : undefined
    if (typeof id === 'string') out.set(id, map.id)
    const children = map.get('children')
    if (children instanceof LoroList) for (const child of children.toArray()) if (child instanceof LoroMap) walk(child)
  }
  walk(doc.getMap('doc'))
  return out
}

export class RichTextCollab implements SyncHost {
  readonly entityId: string
  readonly editorId = randomId('ed')
  readonly lineageId: string
  private confirmedDoc: LoroDoc
  private workingDoc: LoroDoc
  /** What the session already has: the confirmed doc itself (direct), or confirmed + locally saved updates (replica). */
  private baseDoc: LoroDoc
  private undoManager: UndoManager | null = null
  private readonly replicaMode: boolean
  /** The documents are being read again after a refusal: nothing goes out, what is typed meanwhile is carried over. */
  private rebuilding = false
  readonly store: WorkspaceStore
  private readonly emitter = new Emitter()
  private readonly unsubscribe: (() => void)[] = []
  private watching: (() => void)[] = []
  private readonly views = new Set<ViewBinding>()
  /** Containers changed by the change under way; null outside of one. */
  private changed: Set<ContainerID> | null = null
  /** A list lost or replaced children in the change under way. */
  private relisted = false
  private timer: number | null = null
  private sending = false
  private inflight: Promise<void> | null = null
  private composing = false
  private deferredForWorking: Uint8Array[] = []
  private closed = false
  private currentGeneration = 0
  private currentPhase: CollabPhase = 'clean'
  /** Set while commits are refused for a reason that keeps the edits valid (write lock missing). */
  private blockedReason: string | null = null
  private markdown: { text: string; unapplied: boolean } | null = null
  /** Refusals in a row, without an accepted update in between. */
  private refusals = 0
  /** The document after each edit that may not be sent yet. */
  private steps: OpId[][] = []
  /** Submissions of the replica that were refused and are replaced by the next one. */
  private readonly replaced = new Set<string>()
  /** The draft that holds what is unsent here, while there is one. */
  private keptDraft: string | null = null
  readonly subscribe = this.emitter.subscribe
  /** Pictures being uploaded for this text, and those of it the backend does not have yet. */
  readonly pictures: PictureUploads
  /** Submissions of the replica that create pictures, until they are answered. */
  private readonly creating = new Map<string, string[]>()

  private constructor(store: WorkspaceStore, entityId: string, lineageId: string, docs: Documents) {
    this.store = store
    this.entityId = entityId
    this.lineageId = lineageId
    this.confirmedDoc = docs.confirmed
    this.workingDoc = docs.working
    this.baseDoc = docs.base
    this.replicaMode = store.session.offline !== null
    this.pictures = new PictureUploads(this)
  }

  private static documents(store: WorkspaceStore, state: CollabState): Documents {
    const styles = loroTextStyles(store.schemaDef)
    const confirmed = new LoroDoc()
    confirmed.configTextStyle(styles)
    confirmed.import(base64ToBytes(state.snapshot))
    const working = confirmed.fork()
    working.configTextStyle(styles)
    if (store.session.offline === null) return { confirmed, working, base: confirmed }
    // this device's pending updates are part of the working document (they are already saved in the replica)
    for (const update of state.pending_updates ?? []) working.import(base64ToBytes(update))
    const base = working.fork()
    base.configTextStyle(styles)
    return { confirmed, working, base }
  }

  /** The document of this rich text, opened by its first user and shared by the others. Every call is paired with a `release`. */
  static async acquire(store: WorkspaceStore, entityId: string): Promise<RichTextCollab> {
    let held = open.get(store)
    if (!held) { held = new Map(); open.set(store, held) }
    let entry = held.get(entityId)
    if (!entry) {
      const created: Held = { ready: RichTextCollab.open(store, entityId), collab: null, views: 0, usedAt: 0 }
      created.ready.then((collab) => { created.collab = collab }, () => { if (held.get(entityId) === created) held.delete(entityId) })
      held.set(entityId, created)
      entry = created
    }
    entry.views += 1
    try {
      const collab = await entry.ready
      if (store.locks.isHeld(entityId)) collab.resume()
      return collab
    } catch (error) {
      entry.views -= 1
      throw error
    }
  }

  release() {
    const entry = open.get(this.store)?.get(this.entityId)
    if (!entry || entry.collab !== this) return
    entry.views -= 1
    entry.usedAt = Date.now()
    this.composing = false
    this.applyDeferred()
    void this.flush().then(() => RichTextCollab.trim(this.store))
  }

  /** Close the documents nobody shows and nothing depends on. */
  private static trim(store: WorkspaceStore) {
    const held = open.get(store)
    if (!held) return
    const idle = [...held.values()].filter((entry) => entry.views === 0 && entry.collab !== null).sort((a, b) => b.usedAt - a.usedAt)
    let kept = 0
    for (const { collab } of idle) {
      if (!collab || collab.busy()) continue
      if (store.undo.hasEditorSteps(collab.editorId) && kept < KEPT_WITHOUT_VIEW) kept += 1
      else collab.close()
    }
  }

  /** Is there nothing in this text, nor anything on its way into it? */
  static async blank(store: WorkspaceStore, entityId: string): Promise<boolean> {
    const collab = open.get(store)?.get(entityId)?.collab
    if (!collab) return nothingIn((await store.session.read<RichTextContent>(entityId)).content.content)
    await collab.flush()
    return !collab.busy() && nothingIn(collab.json())
  }

  /** What was written in this text so far is on its way. */
  static async settled(store: WorkspaceStore, entityId: string): Promise<void> {
    await open.get(store)?.get(entityId)?.collab?.flush()
  }

  private busy(): boolean {
    return this.sending || this.rebuilding || this.hasUnsent() || this.deferredForWorking.length > 0 || this.pictures.pending
  }

  private static async open(store: WorkspaceStore, entityId: string): Promise<RichTextCollab> {
    await loadLoro()
    // Subscribe before reading the state: events that race with the read are imported afterwards
    // (CRDT imports are idempotent, so overlap is harmless).
    const early: CommitEvent[] = []
    let collab: RichTextCollab | null = null
    const off = store.session.subscribeChanges((event) => { if (collab) collab.onRemote(event); else early.push(event) })
    try {
      const state = await store.session.getCollabState(entityId)
      const created = new RichTextCollab(store, entityId, state.lineage_id, RichTextCollab.documents(store, state))
      collab = created
      created.unsubscribe.push(off)
      window.addEventListener('pagehide', created.keepUnsent)
      created.unsubscribe.push(() => window.removeEventListener('pagehide', created.keepUnsent))
      if (store.session.offline) created.unsubscribe.push(store.session.offline.subscribeSubmissions((event) => created.onSubmission(event)))
      created.unsubscribe.push(store.beforeClose(() => { created.keepUnsent(); created.close() }))
      created.unsubscribe.push(store.undo.registerEditor(created.editorId, { undo: () => created.replay('undo'), redo: () => created.replay('redo'),
        upload: (direction, group) => (direction === 'undo' ? created.pictures.withdraw(group) : created.pictures.restore(group)) }))
      created.watchWorking()
      early.forEach((event) => created.onRemote(event))
      created.takeUp()
      return created
    } catch (error) {
      off()
      throw error
    }
  }

  get working(): LoroDoc { return this.workingDoc }
  get confirmed(): LoroDoc { return this.confirmedDoc }
  /** Bumps whenever the working doc object is replaced: the editor must be rebuilt on it. */
  snapshot = (): string => `${this.currentGeneration}:${this.currentPhase}:${this.blockedReason ?? ''}`
  get generation(): number { return this.currentGeneration }
  get phase(): CollabPhase { return this.currentPhase }
  get blocked(): string | null { return this.blockedReason }

  private get editId() { return `rt:${this.entityId}` }
  private get name() { return documentTitle(this.store, null, this.store.outline.get(this.entityId)) }
  private get label() { return aiwsT('aiworkspace.richtext.collab.label', { id: this.name }) }

  /** The document as the editor writes it (the CRDT's own shape is not readable anywhere else). */
  json(doc: LoroDoc = this.workingDoc): JsonNode {
    return (doc === this.workingDoc ? this.document() : docOf(this.store.pmSchema, doc)).toJSON() as JsonNode
  }

  document(): PMNode {
    return docOf(this.store.pmSchema, this.workingDoc)
  }

  /** A change of the document that no editor makes; the editors follow it. */
  rewrite(doc: PMNode) {
    this.change(() => writeDoc(this.workingDoc, doc))
  }

  // ---- changes of the working document

  bind(view: ViewBinding): () => void {
    this.views.add(view)
    return () => { this.views.delete(view) }
  }

  capture(view: EditorView) { this.pictures.capture(view) }

  /** Every change of the working document goes through here: the views keep their selections over it. */
  private change(run: () => void, from: ViewBinding | null = null, replayed = false) {
    if (this.changed) { run(); return }
    const others = [...this.views].filter((view) => view !== from)
    for (const view of others) view.capture()
    const changed = new Set<ContainerID>()
    this.changed = changed
    this.relisted = false
    try { run() } finally { this.changed = null }
    if (changed.size > 0) for (const view of others) view.refresh(changed, replayed)
  }

  edit(view: ViewBinding, run: () => void, step: boolean) {
    if (step) this.store.undo.seal(this.editorId)
    this.change(run, view)
    if (step) this.store.undo.seal(this.editorId)
  }

  private replay(direction: 'undo' | 'redo'): boolean {
    let done = false
    this.change(() => { done = this.undoManager?.[direction]() ?? false }, null, true)
    return done
  }

  private watchWorking() {
    this.watching.splice(0).forEach((off) => off())
    this.undoManager?.setOnPush(undefined)
    this.undoManager?.free()
    const doc = this.workingDoc
    this.steps = []
    this.watching.push(
      doc.subscribe((batch) => {
        for (const event of batch.events) {
          this.changed?.add(event.target)
          if (event.diff.type === 'list' && event.diff.diff.some((part) => part.delete !== undefined)) this.relisted = true
        }
      }),
      doc.subscribeLocalUpdates(() => { if (doc === this.workingDoc) { this.steps.push(doc.frontiers()); this.markDirty() } }),
    )
    // Local undo: Loro UndoManager on the working doc; remote imports are never part of a step.
    // Its steps are announced to the UndoCoordinator, which alone decides when one is undone.
    // No merging inside Loro: every local commit is one step and the coordinator groups them into entries,
    // so the single undo stack and the editor's history can never disagree about what "one step" is.
    const undoManager = new UndoManager(doc, { mergeInterval: 0, maxUndoSteps: 5000, excludeOriginPrefixes: ['sys:'] })
    undoManager.setOnPush((isUndo) => {
      if (isUndo) this.store.undo.pushEditorStep(this.entityId, this.editorId)
      return { value: null, cursors: [] }
    })
    this.undoManager = undoManager
  }

  /** What came from the backend, for the confirmed document and (not under a composition) the working one. */
  private take(updates: Uint8Array[]) {
    for (const bytes of updates) {
      this.confirmedDoc.import(bytes)
      if (this.baseDoc !== this.confirmedDoc) this.baseDoc.import(bytes)
    }
    if (this.composing) this.deferredForWorking.push(...updates)
    else this.importWorking(updates)
  }

  private importWorking(updates: Uint8Array[]) {
    const doc = this.workingDoc
    const unconfirmed = ahead(doc, this.confirmedDoc)
    const mine = unconfirmed ? doc.frontiers() : null
    this.change(() => {
      for (const bytes of updates) doc.import(bytes)
      if (mine && this.relisted) this.rescue(mine)
    })
  }

  private applyDeferred() {
    const deferred = this.deferredForWorking.splice(0)
    if (deferred.length > 0) this.importWorking(deferred)
  }

  /** Edits made up to `mine` that sit in containers the document has replaced since: merged into the blocks as they are now. */
  private rescue(mine: OpId[]) {
    const doc = this.workingDoc
    const mineDoc = doc.forkAt(mine)
    const baseDoc = mineDoc.forkAt(mineDoc.vvToFrontiers(meet(mineDoc.oplogVersion(), this.confirmedDoc.oplogVersion())))
    const before = containers(mineDoc)
    const now = containers(doc)
    const current = this.json()
    const merged = mergeBlocks(this.json(baseDoc).content ?? [], this.json(mineDoc).content ?? [], current.content ?? [], {
      settled: (id) => id === null || before.get(id) === undefined || before.get(id) === now.get(id),
    })
    let conflicts = merged.conflicts.map((item) => item.mine)
    if (JSON.stringify(merged.content) !== JSON.stringify(current.content)) {
      try {
        const next = PMNode.fromJSON(this.store.pmSchema, { ...current, content: merged.content })
        next.check()
        writeDoc(doc, next)
      } catch { conflicts = this.json(mineDoc).content ?? [] }
    }
    this.keepConflicts(conflicts)
  }

  /** An update made elsewhere (a refused submission, the draft of a closed page) as part of this document. */
  private adopt(update: Uint8Array): boolean {
    const doc = this.workingDoc
    let whole = true
    this.change(() => {
      const status = doc.import(update)
      whole = status.pending === null || status.pending.size === 0
      const last = [...status.success].filter(([, span]) => span.end > span.start).map(([peer, span]): OpId => ({ peer, counter: span.end - 1 }))
      if (last.length > 0) this.rescue(last)
    })
    return whole
  }

  /** Text of earlier sessions the backend does not have: what a closed page left behind, and submissions refused because
   * their block was replaced. They become unsent edits of this document; importing one that did arrive changes nothing. */
  private takeUp() {
    const { session } = this.store
    for (const row of session.offline?.pending() ?? []) {
      if (row.meta?.kind !== 'richtext' || row.meta.entity_id !== this.entityId || row.state !== 'conflict' || (row.result as { status?: string } | null)?.status !== 'conflict') continue
      for (const op of row.request.operations) if (typeof op.update === 'string') this.adopt(base64ToBytes(op.update))
      this.replaced.add(row.idempotency_key)
    }
    for (const draft of listDrafts(this.scope())) {
      if (draft.update === undefined || draft.lineage_id !== this.lineageId || draft.epoch !== session.info().epoch) continue
      if (this.adopt(base64ToBytes(draft.update)) && draft.markdown === undefined) deleteDraft(draft.draft_id)
    }
    if (this.hasUnsent()) { this.leaveOutUnsaved(); this.markDirty() } else void this.dropReplaced()
  }

  /** Pictures of a closed page the backend never got: their files are gone with it. The text is sent without them. */
  private leaveOutUnsaved() {
    const { store } = this
    const had = new Set(pictureIds(this.json(this.confirmedDoc) as unknown as AstNode))
    const lost = (id: string) => !had.has(id) && !store.outline.get(id)
    const doc = this.json() as unknown as AstNode
    if (!pictureIds(doc).some(lost)) return
    const content = (doc.content ?? []).flatMap((node) => (node.type === 'image' && pictureIds(node).some(lost) ? (linkLabel(node) ? localize(store, [node]) : []) : [node]))
    this.rewrite(PMNode.fromJSON(store.pmSchema, { ...doc, content: content.length > 0 ? content : [{ type: 'paragraph', attrs: { block_id: newBlockId() } }] }))
    store.notify('info', aiwsT('aiworkspace.richtext.picture.lost'))
  }

  // ---- state

  private setPhase(phase: CollabPhase) {
    if (phase === 'clean' && !this.markdown?.unapplied) this.markdown = null
    if (phase === this.currentPhase) return
    this.currentPhase = phase
    this.emitter.emit()
  }

  private markDirty() {
    if (this.blockedReason === null) {
      if (this.store.edits.get(this.editId)?.state !== 'unsaved') this.store.edits.set({ id: this.editId, label: this.label, state: 'unsaved' })
      if (!this.sending) this.setPhase('dirty')
    }
    this.schedule(DEBOUNCE_MS)
  }

  private schedule(delay: number) {
    if (this.closed) return
    if (this.timer !== null) window.clearTimeout(this.timer)
    this.timer = window.setTimeout(() => { this.timer = null; void this.flush() }, delay)
  }

  private hasUnsent(): boolean {
    return ahead(this.workingDoc, this.baseDoc)
  }

  /** Nothing here is waiting any more: the state of the edit is what the backend, or this device, says. */
  private settled() {
    if (this.keptDraft && !this.markdown?.unapplied) { deleteDraft(this.keptDraft); this.keptDraft = null }
    this.refusals = 0
    this.steps = []
    this.blockedReason = null
    this.store.noteUnsaved(this.editId, null)
    const shown = this.store.edits.get(this.editId)
    if (shown && (shown.state === 'unsaved' || shown.code?.startsWith('LOCK_'))) this.store.showSaved(this.editId, this.label)
    this.setPhase('clean')
  }

  /** Source text being typed, as long as it is not part of the document. */
  noteMarkdown(text: string, unapplied: boolean) {
    this.markdown = { text, unapplied }
  }

  /** The source view closes with text that could not become part of the document: a draft of its own. */
  leaveMarkdown(text: string) {
    this.markdown = null
    if (!this.keep({ reason: aiwsT('aiworkspace.richtext.source.draft'), markdown: text })) this.store.notify('error', aiwsT('aiworkspace.richtext.source.draftFailed'))
  }

  /** Blocks of an edit that somebody else's change of the same words left out: kept, and shown below the text. */
  keepConflicts(mine: JsonNode[]) {
    if (mine.length === 0) return
    const reason = aiwsT('aiworkspace.richtext.collab.overwritten')
    if (!this.keep({ reason, ast: { type: 'doc', content: mine } })) this.store.notify('error', aiwsT('aiworkspace.richtext.source.draftFailed'))
    else this.store.notify('info', reason)
  }

  // ---- drafts

  scope() {
    const { session } = this.store
    return { principal: session.principal ?? '', workspace_id: session.workspaceId, entity_id: this.entityId }
  }

  private keep(content: Pick<RichTextDraft, 'reason'> & Partial<RichTextDraft>): boolean {
    const session = this.store.session
    const draft: RichTextDraft = { draft_id: randomId('d'), ...this.scope(), epoch: session.info().epoch, lineage_id: this.lineageId, saved_at: new Date().toISOString(), ...content }
    // a replica session also keeps what was refused in the replica database, where the export finds it
    if (draft.update === undefined && draft.ast !== undefined) {
      void session.offline?.saveDraft({ draft_id: draft.draft_id, entity_id: this.entityId, kind: 'richtext_refused', base: { reason: draft.reason }, content: draft.ast as never, updated_at: draft.saved_at }).catch(() => undefined)
    }
    return saveDraft(draft)
  }

  /** The page is going away: everything neither the backend nor this device's replica has, so that the next one can take
   * it up. Written over the previous copy; gone once the update is accepted after all. */
  readonly keepUnsent = () => {
    const unsent = this.hasUnsent()
    if (!unsent && !this.markdown?.unapplied) return
    const source = this.markdown?.unapplied ? { markdown: this.markdown.text } : {}
    this.keptDraft ??= randomId('d')
    const reason = aiwsT('aiworkspace.richtext.source.draft')
    const draft = { draft_id: this.keptDraft, reason, ...source, ...(unsent ? { update: bytesToBase64(this.workingDoc.export({ mode: 'update', from: this.baseDoc.oplogVersion() })) } : {}) }
    if (!this.keep(unsent ? { ...draft, ast: this.json() } : draft) && !this.keep(draft)) this.store.notify('error', aiwsT('aiworkspace.richtext.source.draftFailed'))
  }

  private noteUnsaved(operations: Operation[], reason: string) {
    this.store.noteUnsaved(this.editId, { label: this.label, operations, mine: this.json() as unknown as Json, reason, at: new Date().toISOString() })
  }

  private preview(): string {
    const text = astPlainText(this.json()).trim()
    return text.length > 400 ? `${text.slice(0, 400)}…` : text
  }

  /** A pending update of this rich text was refused by the backend (or dropped out at a rebase). */
  private onSubmission(event: SubmissionEvent) {
    if (this.closed || event.meta?.kind !== 'richtext' || event.meta.entity_id !== this.entityId) return
    if (event.state !== 'conflict' && event.state !== 'rejected') return
    const result = (event.result ?? {}) as { status?: string; code?: string; detail?: string; errors?: { detail?: string }[] }
    // updates build on each other: the ones after a refused one go with it, and one new submission replaces them all
    const follows = this.replaced.size > 0 && result.code === 'BASE_UNKNOWN'
    if (result.status === 'conflict' || follows) {
      this.replaced.add(event.key)
      void this.resubmit()
      return
    }
    const pictures = this.creating.get(event.key)
    if (pictures && !this.rebuilding) {
      this.creating.delete(event.key)
      this.pictures.refused(pictures, result.errors?.[0]?.detail ?? result.detail ?? result.code ?? '')
      this.replaced.add(event.key)
      void this.resubmit()
      return
    }
    if (this.rebuilding) return
    this.reject(result.code ?? 'UNKNOWN', result.errors?.[0]?.detail ?? result.detail ?? '', this.workingDoc.frontiers(), true)
  }

  /** IME composition: remote updates would rebuild the editor document under the composition. */
  setComposing(composing: boolean) {
    this.composing = composing
    if (!composing) {
      this.applyDeferred()
      if (this.hasUnsent()) this.schedule(DEBOUNCE_MS)
    }
  }

  /** What came in between is not to be had as changes: the state as it is now, with what is still unsent here on it. */
  private async readAgain(): Promise<CollabState | null> {
    for (;;) {
      try {
        const state = await this.store.session.getCollabState(this.entityId)
        if (this.closed) return null
        this.take([state.snapshot, ...state.pending_updates ?? []].map(base64ToBytes))
        return state
      } catch (error) {
        if (error instanceof ServiceFailure && error.code !== 'BACKEND_UNREACHABLE') return null // gone, or no longer readable: its view goes with the outline
        await new Promise((resolve) => window.setTimeout(resolve, 3000))
        if (this.closed) return null
      }
    }
  }

  private onRemote(event: CommitEvent) {
    if (event.reread) void this.readAgain()
    const updates: Uint8Array[] = []
    for (const op of event.ops ?? []) {
      if (op.entity_id !== this.entityId) continue
      const encoded = op.op === 'richtext.apply_update' ? op.update : RICHTEXT_BLOCK_OPS.has(op.op) ? op.server_update : undefined
      if (typeof encoded === 'string') updates.push(base64ToBytes(encoded))
    }
    if (updates.length > 0) this.take(updates)
  }

  // ---- sending

  /** Send what the working doc has beyond the confirmed doc. Safe to call at any time. */
  flush(): Promise<void> {
    if (this.closed || this.sending) return this.inflight ?? Promise.resolve()
    const run = this.flushNow().finally(() => { if (this.inflight === run) this.inflight = null })
    this.inflight = run
    return run
  }

  private async flushNow(): Promise<void> {
    if (this.composing) { this.schedule(DEBOUNCE_MS); return }
    if (this.rebuilding) return
    if (!this.hasUnsent()) {
      if (this.currentPhase !== 'clean' || this.store.edits.get(this.editId)?.state === 'unsaved') this.settled()
      return
    }
    this.sending = true
    this.setPhase('sending')
    const base = this.baseDoc
    const { doc, update } = this.nextUpdate()
    const sent = doc.frontiers()
    // the assets of new pictures are created in the same Commit as the references to them
    const pictures = this.pictures.creations(this.json() as unknown as AstNode)
    const operation: Operation = { op: 'richtext.apply_update', entity_id: this.entityId, lineage_id: this.lineageId, update: bytesToBase64(update), seen: bytesToBase64(doc.oplogVersion().encode()) }
    const operations = [...pictures.operations, operation]
    let outcome: CommitOutcome
    try {
      outcome = await this.store.session.commit(operations, {
        message: aiwsT('aiworkspace.richtext.collab.commitMessage'),
        meta: this.replicaMode ? { editId: this.editId, label: this.label, kind: 'richtext', entity_id: this.entityId, undoable: false, mine: this.preview(), hasMine: true } : undefined,
      })
    } catch (error) {
      outcome = { status: 'unknown', idempotency_key: '', detail: error instanceof Error ? error.message : String(error) }
    }
    this.sending = false
    if (this.closed) return
    if (outcome.status === 'saved_locally' || outcome.status === 'accepted') {
      this.pictures.arrived(pictures.ids)
      if (outcome.status === 'saved_locally' && pictures.ids.length > 0) this.creating.set(outcome.idempotency_key, pictures.ids)
      // `saved_locally`: durable in the replica database; the store's submission listener shows 已保存到本设备 → 已提交
      if (outcome.status === 'accepted') this.confirmedDoc.import(update)
      if (base === this.baseDoc && base !== this.confirmedDoc) base.import(update)
      await this.dropReplaced()
      if (this.hasUnsent()) {
        this.blockedReason = null
        this.setPhase('dirty')
        this.schedule(0)
      } else this.settled()
      return
    }
    if (outcome.status === 'storage_failed') {
      // NOT saved: the text is only in this editor. Say so, keep it exportable, try again later.
      this.noteUnsaved(operations, outcome.detail)
      this.store.edits.set({ id: this.editId, label: this.label, state: 'unsaved', storageFailed: true, detail: aiwsT('aiworkspace.richtext.collab.storageFailed', { detail: outcome.detail }) })
      this.setPhase('dirty')
      this.schedule(5000)
      return
    }
    if (outcome.status === 'unknown') {
      // Not known to be refused: keep the edits, try again. A superset of an already accepted update
      // is harmless (CRDT import is idempotent), so no same-key bookkeeping is needed here.
      this.noteUnsaved(operations, outcome.detail)
      await this.pictures.settle(pictures.ids)
      this.store.edits.set({ id: this.editId, label: this.label, state: 'unsaved', detail: aiwsT('aiworkspace.richtext.collab.notDelivered', { detail: outcome.detail }) })
      this.setPhase('dirty')
      this.schedule(3000)
      return
    }
    const code = outcome.code
    const detail = outcome.status === 'rejected' ? (outcome.errors?.[0]?.detail ?? outcome.detail ?? '') : ''
    await this.pictures.settle(pictures.ids)
    if (this.closed) return
    if (outcome.status === 'rejected' && pictures.ids.length > 0 && code !== 'BASE_UNKNOWN' && !code.startsWith('LOCK_')) {
      // the text goes without its new pictures: they stand there to be tried again
      this.pictures.refused(this.pictures.creations(this.json() as unknown as AstNode).ids, detail || code)
      this.setPhase('dirty')
      this.schedule(0)
      return
    }
    if ((outcome.status === 'conflict' || code === 'BASE_UNKNOWN') && this.refusals < 5) {
      // A block was replaced under these edits, or the backend lacks operations they build on: the text as it is now
      // comes in, the edits are put onto it, and they are sent again.
      this.refusals += 1
      this.setPhase('dirty')
      const state = await this.readAgain()
      if (state && this.replicaMode) this.baseDoc = this.savedDocument(state)
      this.schedule(this.refusals > 1 ? DEBOUNCE_MS : 0)
      return
    }
    if (code.startsWith('LOCK_')) {
      // The edits are valid, only the lock is missing: keep them in the working doc as pending.
      this.blockedReason = code === 'LOCK_HELD' ? aiwsT('aiworkspace.richtext.collab.lockHeld') : aiwsT('aiworkspace.richtext.collab.lockMissing')
      this.store.locks.noteLost(this.entityId, this.blockedReason)
      this.noteUnsaved(operations, this.blockedReason)
      this.store.edits.set({ id: this.editId, label: this.label, state: 'needs_attention', code, detail: aiwsT('aiworkspace.richtext.collab.blocked', { reason: this.blockedReason }) })
      this.currentPhase = 'blocked'
      this.emitter.emit()
      return
    }
    this.reject(code, detail, sent)
  }

  /** What goes out next: everything, or as many whole steps as one update may hold (much was written while nothing could
   * be sent; each step alone fits, see `limitPassed`). */
  private nextUpdate(): { doc: LoroDoc; update: Uint8Array } {
    const from = this.baseDoc.oplogVersion()
    const all = { doc: this.workingDoc, update: this.workingDoc.export({ mode: 'update', from }) }
    const limit = this.store.schemaDef.limits.max_update_bytes
    if (all.update.length <= limit) return all
    let part: typeof all | null = null
    for (let low = 0, high = this.steps.length - 1; low <= high;) {
      const middle = (low + high) >> 1
      const doc = this.workingDoc.forkAt(this.steps[middle])
      const update = doc.export({ mode: 'update', from })
      if (update.length <= limit) { part = { doc, update }; low = middle + 1 } else high = middle - 1
    }
    return part && ahead(part.doc, this.baseDoc) ? part : all
  }

  /** The lock was (re)acquired: pending edits may go out again. */
  resume() {
    if (this.blockedReason === null) return
    this.blockedReason = null
    this.currentPhase = 'dirty'
    this.emitter.emit()
    this.schedule(0)
  }

  /** Confirmed + what this device has saved and still waits to be sent. */
  private savedDocument(state: CollabState): LoroDoc {
    const base = this.confirmedDoc.fork()
    base.configTextStyle(loroTextStyles(this.store.schemaDef))
    for (const update of state.pending_updates ?? []) base.import(base64ToBytes(update))
    return base
  }

  /** Submissions of the replica stopped applying because a block of theirs was replaced: this document has everything
   * they had, merged into the blocks as they are now, and sends it as one new submission. */
  private async resubmit() {
    if (this.rebuilding) return
    this.rebuilding = true
    const state = await this.readAgain()
    this.rebuilding = false
    if (!state) return
    this.baseDoc = this.savedDocument(state)
    if (this.hasUnsent()) this.markDirty()
    else { await this.dropReplaced(); this.settled() }
    this.schedule(0)
  }

  private async dropReplaced() {
    const offline = this.store.session.offline
    for (const key of [...this.replaced]) {
      this.replaced.delete(key)
      await offline?.discardPending(key, { force: true }).catch(() => undefined)
    }
  }

  /** Refused for good: keep the text as a draft, rebuild the working doc from the confirmed one. What was typed after
   * `sent` was not part of the refusal: it is put onto the rebuilt document.
   * `pendingRow`: the refusal concerns a pending submission of the replica, which stays listed until dismissed. */
  private reject(code: string, detail: string, sent: OpId[], pendingRow = false) {
    const draftId = randomId('d')
    const reason = `${code}${detail ? `: ${detail}` : ''}`
    const keepNow = () => this.keep({ draft_id: draftId, reason, ast: this.json(), ...(this.markdown && { markdown: this.markdown.text }) })
    const kept = keepNow()
    if (this.keptDraft) { deleteDraft(this.keptDraft); this.keptDraft = null }
    const attention = () => {
      const previous = this.store.edits.get(this.editId)
      this.store.edits.set({
        id: this.editId, label: this.label, state: 'needs_attention', code,
        pendingKey: pendingRow ? previous?.pendingKey : undefined, mine: previous?.mine, hasMine: previous?.hasMine,
        detail: kept
          ? detail ? aiwsT('aiworkspace.richtext.collab.refusedKeptDetail', { code, detail }) : aiwsT('aiworkspace.richtext.collab.refusedKept', { code })
          : detail ? aiwsT('aiworkspace.richtext.collab.refusedLostDetail', { code, detail }) : aiwsT('aiworkspace.richtext.collab.refusedLost', { code }),
      })
    }
    attention()
    this.store.noteUnsaved(this.editId, null)
    this.store.notify('error', kept
      ? aiwsT('aiworkspace.richtext.collab.refusedNoticeKept', { id: this.name, code })
      : aiwsT('aiworkspace.richtext.collab.refusedNoticeLost', { id: this.name, code }))
    this.refusals += 1
    const adopt = (docs: Documents) => {
      const later = this.refusals < 3 && this.workingDoc.cmpWithFrontiers(sent) !== 0 ? { base: this.json(this.workingDoc.forkAt(sent)), mine: this.json() } : null
      if (later) keepNow()
      this.adoptDocuments(docs)
      if (!later) return
      const current = this.json()
      const merged = mergeBlocks(later.base.content ?? [], later.mine.content ?? [], current.content ?? [])
      if (JSON.stringify(merged.content) === JSON.stringify(current.content)) return
      try {
        const next = PMNode.fromJSON(this.store.pmSchema, { ...current, content: merged.content })
        next.check()
        this.change(() => writeDoc(this.workingDoc, next))
      } catch { /* the draft has it */ }
    }
    if (!this.replicaMode) {
      const working = this.confirmedDoc.fork()
      working.configTextStyle(loroTextStyles(this.store.schemaDef))
      adopt({ confirmed: this.confirmedDoc, working, base: this.confirmedDoc })
      return
    }
    // replica: confirmed layer + whatever of this device is still pending
    this.rebuilding = true
    const again = () => {
      if (this.closed) { keepNow(); return }
      this.store.session.getCollabState(this.entityId).then((state) => {
        this.rebuilding = false
        if (this.closed) { keepNow(); return }
        adopt(RichTextCollab.documents(this.store, state))
      }, (error: unknown) => {
        keepNow()
        this.store.edits.set({ id: this.editId, label: this.label, state: 'needs_attention', code, detail: aiwsT('aiworkspace.richtext.collab.rebuildFailed', { id: this.name, detail: error instanceof Error ? error.message : String(error) }) })
        window.setTimeout(again, 3000)
      })
    }
    again()
  }

  private adoptDocuments(docs: Documents) {
    this.confirmedDoc = docs.confirmed
    this.workingDoc = docs.working
    this.baseDoc = docs.base
    this.deferredForWorking = []
    this.currentGeneration += 1
    this.store.undo.forgetEditorSteps(this.editorId)
    this.watchWorking()
    this.currentPhase = 'clean'
    this.emitter.emit()
  }

  private close() {
    if (this.closed) return
    this.closed = true
    if (this.timer !== null) { window.clearTimeout(this.timer); this.timer = null }
    const held = open.get(this.store)
    if (held?.get(this.entityId)?.collab === this) held.delete(this.entityId)
    this.pictures.close()
    this.watching.splice(0).forEach((off) => off())
    this.unsubscribe.splice(0).forEach((off) => off())
    this.undoManager?.setOnPush(undefined)
    this.undoManager?.free()
    this.undoManager = null
  }
}
