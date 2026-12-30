/* Pictures on their way into a rich text.
 *
 *   put in → a placeholder at that spot, the upload starts → the picture takes its place → one Commit creates the
 *   asset and the reference to it
 *
 * The placeholder is no part of the document: text typed meanwhile is sent as ever, and nothing refers to an asset that
 * may never come. Its place is a position of the editor that every transaction maps; while no editor shows the document
 * it is remembered as the text or the blocks it stands between (./sync.ts `savePoint`). A picture whose asset the
 * backend refuses comes out of the text again and stands there as a placeholder that can be tried once more. */

import type { LoroDoc } from 'loro-crdt'
import type { Node as PMNode } from 'prosemirror-model'
import { EditorState, NodeSelection, Plugin, PluginKey, TextSelection, type Command, type Transaction } from 'prosemirror-state'
import { Decoration, DecorationSet, type EditorView } from 'prosemirror-view'
import { describeError } from '../api/session'
import { randomId } from '../api/ids'
import type { AstNode, EntityEnvelope, Json, Operation, Reference } from '../api/types'
import { aiwsT } from '../i18n'
import { Emitter } from '../state/emitter'
import type { WorkspaceStore } from '../state/store'
import { assetMediaType } from '../ui/media/kinds'
import { describeMediaFile } from '../ui/media/poster'
import { stageMediaFile, type StagedPayload } from '../ui/media/stage'
import { siblingKey } from '../ui/notes/placement'
import { blockIdPlugin, newBlockId } from './blockId'
import { pictureIds } from './html'
import { STEP_META, findPoint, isSynced, savePoint, type Point } from './sync'

export interface PictureSize { width: number; height: number }

/** A picture file and where in the text it goes. */
export interface NewPicture { file: File; pos: number; alt?: string; below?: boolean; /** The picture it takes the place of, by its block id. */ replaces?: string }

export interface PictureUpload {
  readonly id: string
  readonly name: string
  readonly url: string
  readonly size: PictureSize | null
  readonly state: 'sending' | 'failed'
  /** 0…1, once known. */
  readonly progress: number | null
  readonly error: string | null
  /** It was put in where pictures do not go (a list, a table, a quote, code) and stands below that. */
  readonly below: boolean
}

interface Anchor { text: Point | null; before: string | null; after: string | null; pos: number }
interface Entry { file: File; alt: string; replaces?: string; anchor: Anchor | null; abort: AbortController | null; group: string; view: PictureUpload }
/** A picture of the text whose asset this page uploaded. `new`: the backend does not have the asset yet. */
interface Placed { entry: Entry; payload: StagedPayload; state: 'new' | 'known' }

export interface PictureHost {
  readonly store: WorkspaceStore
  readonly entityId: string
  readonly editorId: string
  readonly working: LoroDoc
  document(): PMNode
  rewrite(doc: PMNode): void
}

interface PluginState { at: ReadonlyMap<string, number>; drop: number | null }
export const pictureKey = new PluginKey<PluginState>('aiws-pictures')

export const pictureTypes = 'image/*'
export const isPicture = (file: { type: string; name: string }): boolean => assetMediaType(file.type, file.name).startsWith('image/')

/** Where the assets of a document's pictures go: its own folder (a record's text hangs under its table: the table's). */
function folderOf(store: WorkspaceStore, entityId: string): EntityEnvelope | null {
  for (let at = store.outline.get(entityId); at?.parent_id;) {
    at = store.outline.get(at.parent_id)
    if (at?.type_id === 'buckyos.container') return at
  }
  return null
}

/** Why no new picture file can be put into this document; null when it can. Pictures the workspace has can be, always. */
export function newPictureReason(store: WorkspaceStore, entityId: string): string | null {
  return folderOf(store, entityId)?.capabilities.includes('structure') ? null : aiwsT('aiworkspace.richtext.picture.noFolderRight')
}

/** Where a picture put in at `pos` goes. It stands in the text itself: from inside a list, a table, a quote or code it
 * goes right below the whole of it. */
export function flowPlace(doc: PMNode, pos: number): { pos: number; below: boolean } {
  const $pos = doc.resolve(Math.min(Math.max(pos, 0), doc.content.size))
  if ($pos.depth === 0) return { pos: $pos.pos, below: false }
  if ($pos.depth > 1 || !$pos.parent.isTextblock || $pos.parent.type.spec.code) return { pos: $pos.after(1), below: true }
  return { pos: $pos.parentOffset === 0 ? $pos.before(1) : $pos.pos, below: false }
}

/** Where the user puts something in: at the caret, in place of selected text, after a selected object. */
export function caretPlace(tr: Transaction): { pos: number; below: boolean } {
  if (tr.selection instanceof NodeSelection) return flowPlace(tr.doc, tr.selection.to)
  if (!tr.selection.empty) tr.deleteSelection()
  return flowPlace(tr.doc, tr.selection.head)
}

/** `node` in the text at `pos` (as `flowPlace` gives it); where it stands now. The paragraph it is put into is parted;
 * what is typed at `caret` goes on below it, in a paragraph made for that only where there is none. */
export function putBlock(tr: Transaction, pos: number, node: PMNode, caret: number | null): number {
  const paragraph = tr.doc.type.schema.nodes.paragraph
  const $pos = tr.doc.resolve(pos)
  if ($pos.depth === 0) {
    tr.insert(pos, pos === tr.doc.content.size ? [node, paragraph.create({ block_id: newBlockId() })] : node)
    return pos
  }
  if ($pos.parentOffset < $pos.parent.content.size) { tr.split(pos).insert(pos + 1, node); return pos + 1 }
  const after = $pos.after(1)
  if (caret !== pos && after < tr.doc.content.size) { tr.insert(after, node); return after }
  tr.insert(after, [node, paragraph.create({ block_id: newBlockId() })])
  if (caret === pos) tr.setSelection(TextSelection.create(tr.doc, after + node.nodeSize + 1))
  return after
}

const blockId = (node: PMNode | null | undefined): string | null => (typeof node?.attrs.block_id === 'string' ? node.attrs.block_id : null)

function anchorAt(doc: PMNode, loro: LoroDoc, pos: number): Anchor {
  const $pos = doc.resolve(pos)
  if ($pos.depth > 0) return { text: savePoint(doc, loro, pos), before: null, after: blockId($pos.node(1)), pos }
  return { text: null, before: blockId($pos.nodeAfter), after: blockId($pos.nodeBefore), pos }
}

function findAnchor(doc: PMNode, loro: LoroDoc, anchor: Anchor, otherwise?: number): number {
  const text = anchor.text ? findPoint(doc, loro, anchor.text, 'previous') : null
  if (text !== null) return text
  const gaps = new Map<string, number>()
  doc.forEach((node, offset) => {
    if (anchor.before && blockId(node) === anchor.before) gaps.set('before', offset)
    if (anchor.after && blockId(node) === anchor.after) gaps.set('after', offset + node.nodeSize)
  })
  const gap = gaps.get('before') ?? gaps.get('after')
  if (gap !== undefined) return gap
  if (otherwise !== undefined) return otherwise
  const $pos = doc.resolve(Math.min(anchor.pos, doc.content.size))
  return $pos.depth === 0 ? $pos.pos : $pos.after(1)
}

/** The other placeholders once `id`'s picture is in the text at `put`: the ones that stood at the same spot keep their
 * order, before and behind it. */
const through = (tr: Transaction, at: ReadonlyMap<string, number>, id: string, order: readonly string[], put: number | null): Map<string, number> => {
  const behind = (other: string) => order.indexOf(other) > order.indexOf(id)
  return new Map([...at].filter(([other]) => other !== id).map(([other, pos]) =>
    [other, put !== null && pos === at.get(id) && behind(other) ? put + 1 : tr.mapping.map(pos, behind(other) ? 1 : -1)]))
}

const PARALLEL = 3

export class PictureUploads {
  private readonly host: PictureHost
  private readonly entries = new Map<string, Entry>()
  /** Taken back by an undo: a redo puts them there again. */
  private readonly withdrawn = new Map<string, Entry>()
  private readonly placed = new Map<string, Placed>()
  private readonly editors = new Set<EditorView>()
  private readonly emitter = new Emitter()
  private readonly queue: string[] = []
  private running = 0
  private closed = false
  private listed: PictureUpload[] = []
  readonly subscribe = this.emitter.subscribe

  constructor(host: PictureHost) { this.host = host }

  snapshot = (): readonly PictureUpload[] => this.listed
  get(id: string): PictureUpload | undefined { return this.entries.get(id)?.view }
  /** The picture of an asset this page uploaded, as it is here: shown before the backend has it. */
  local(assetId: string): { url: string; size: PictureSize | null; name: string } | undefined {
    return this.placed.get(assetId)?.entry.view
  }

  get pending(): boolean { return this.entries.size > 0 }

  // ---- what the user does

  /** New pictures, in this order. `tr`: a change of the text that goes with them (positions are in its document). */
  add(view: EditorView, pictures: NewPicture[], tr: Transaction = view.state.tr) {
    const group = randomId('up')
    const at = new Map([...pictureKey.getState(view.state)?.at ?? []].map(([id, pos]) => [id, tr.mapping.map(pos, -1)]))
    for (const { file, pos, alt = '', below = false, replaces } of pictures) {
      const id = randomId('up')
      this.entries.set(id, { file, alt, ...(replaces ? { replaces } : {}), anchor: null, abort: null, group, view: { id, name: file.name, url: URL.createObjectURL(file), size: null, state: 'sending', progress: null, error: null, below } })
      at.set(id, pos)
      this.queue.push(id)
    }
    view.dispatch(tr.setMeta(pictureKey, { at }).setMeta(STEP_META, true))
    const taken = pictureKey.getState(view.state)?.at
    if (![...at.keys()].every((id) => taken?.has(id))) { for (const [id, entry] of this.entries) if (entry.group === group) this.drop(id); return }
    this.spread(view)
    this.host.store.undo.pushUpload(this.host.editorId, group)
    this.changed()
    this.work()
  }

  retry(id: string) {
    const entry = this.entries.get(id)
    if (!entry || entry.view.state !== 'failed') return
    this.show(entry, { state: 'sending', progress: null, error: null })
    this.queue.push(id)
    this.work()
  }

  /** The user does not want this one after all. */
  remove(id: string) {
    const entry = this.entries.get(id)
    if (!entry) return
    this.drop(id)
    if (![...this.entries.values()].some((other) => other.group === entry.group)) this.host.store.undo.forgetUpload(entry.group)
    this.spread(null)
    this.changed()
  }

  /** Undo of putting pictures in, as long as they are not part of the text; false when there is nothing left of it. */
  withdraw(group: string): boolean {
    const ids = [...this.entries].filter(([, entry]) => entry.group === group).map(([id]) => id)
    for (const id of ids) {
      const entry = this.entries.get(id)!
      this.keepAnchors([id])
      this.withdrawn.set(id, entry)
      this.drop(id)
    }
    this.spread(null)
    this.changed()
    return ids.length > 0
  }

  restore(group: string): boolean {
    const back = [...this.withdrawn].filter(([, entry]) => entry.group === group)
    for (const [id, entry] of back) {
      this.withdrawn.delete(id)
      entry.view = { ...entry.view, state: 'sending', progress: null, error: null }
      this.entries.set(id, entry)
      this.queue.push(id)
    }
    this.join()
    this.changed()
    this.work()
    return back.length > 0
  }

  private drop(id: string) {
    const entry = this.entries.get(id)
    entry?.abort?.abort()
    if (entry) entry.abort = null
    this.entries.delete(id)
  }

  // ---- uploading

  private work() {
    while (this.running < PARALLEL && this.queue.length > 0) {
      const id = this.queue.shift()!
      const entry = this.entries.get(id)
      if (!entry || entry.abort) continue
      this.running += 1
      void this.send(id, entry).finally(() => { this.running -= 1; this.work() })
    }
  }

  private async send(id: string, entry: Entry) {
    const { store } = this.host
    const abort = new AbortController()
    entry.abort = abort
    const gone = () => this.closed || abort.signal.aborted || this.entries.get(id) !== entry
    try {
      const facts = await describeMediaFile(entry.file)
      if (gone()) return
      if (facts.image) this.show(entry, { size: facts.image })
      const { payload } = await stageMediaFile(store, entry.file, facts, { signal: abort.signal, onProgress: (sent, total) => { if (!gone() && total > 0) { entry.view = { ...entry.view, progress: sent / total }; this.list() } } })
      if (gone()) return
      entry.abort = null
      this.place(id, entry, payload)
    } catch (error) {
      if (gone()) return
      entry.abort = null
      this.show(entry, { state: 'failed', error: store.session.status().kind === 'live' ? aiwsT('aiworkspace.richtext.picture.failed', { reason: describeError(error) }) : aiwsT('aiworkspace.richtext.picture.offline') })
    }
  }

  private show(entry: Entry, change: Partial<PictureUpload>) {
    entry.view = { ...entry.view, ...change }
    this.changed()
  }

  /** The upload is done: the picture where its placeholder stands now. */
  private place(id: string, entry: Entry, payload: StagedPayload) {
    const { host } = this
    const document = host.store.outline.get(host.entityId)
    if (!document || document.deleted) { this.remove(id); return }
    const refuse = (error: string) => this.show(entry, { state: 'failed', error })
    if (!document.capabilities.includes('update')) { refuse(aiwsT('aiworkspace.richtext.picture.noRight')); return }
    const editors = [...this.editors].filter((view) => !view.isDestroyed)
    // a change under a composition would end it
    if (editors.some((view) => view.composing)) { window.setTimeout(() => { if (!this.closed && this.entries.get(id) === entry) this.place(id, entry, payload) }, 200); return }
    const assetId = randomId('a')
    const node = host.store.pmSchema.nodes.image.create({ ref: { entity_id: assetId }, alt: entry.alt, block_id: newBlockId() })
    const order = [...this.entries.keys()]
    this.placed.set(assetId, { entry, payload, state: 'new' })
    const view = editors.find((editor) => pictureKey.getState(editor.state)?.at.has(id))
    if (view) {
      const { state } = view
      const at = pictureKey.getState(state)!.at
      const { tr } = state
      const put = this.put(tr, at.get(id)!, node, entry, state.selection.empty ? state.selection.head : null)
      view.dispatch(tr.setMeta(pictureKey, { at: through(tr, at, id, order, put) }).setMeta(STEP_META, true))
      if (view.state.doc === state.doc) { this.placed.delete(assetId); refuse(aiwsT('aiworkspace.richtext.picture.full')); return }
      this.entries.delete(id)
      this.spread(view)
    } else {
      this.keepAnchors()
      const doc = host.document()
      const at = new Map([...this.entries].map(([other, { anchor }]) => [other, anchor ? findAnchor(doc, host.working, anchor) : doc.content.size]))
      const state = EditorState.create({ doc, plugins: [blockIdPlugin()] })
      const { tr } = state
      const put = this.put(tr, at.get(id)!, node, entry, null)
      this.entries.delete(id)
      host.rewrite(state.apply(tr).doc)
      this.anchorAll(through(tr, at, id, order, put))
    }
    if (![...this.entries.values()].some((other) => other.group === entry.group)) host.store.undo.forgetUpload(entry.group)
    this.changed()
  }

  /** Where the picture stands; null when it took the place of another one. */
  private put(tr: Transaction, pos: number, node: PMNode, entry: Entry, caret: number | null): number | null {
    let old: number | null = null
    if (entry.replaces) tr.doc.forEach((child, offset) => { if (child.type === node.type && blockId(child) === entry.replaces) old = offset })
    if (old === null) return putBlock(tr, flowPlace(tr.doc, pos).pos, node, caret)
    const at: number = old
    const selected = tr.selection instanceof NodeSelection && tr.selection.from === at
    tr.setNodeMarkup(at, undefined, { ...tr.doc.nodeAt(at)!.attrs, ref: node.attrs.ref as unknown })
    if (selected) tr.setSelection(NodeSelection.create(tr.doc, at))
    return null
  }

  // ---- the Commit

  /** The assets the text of `doc` refers to and the backend does not have. */
  creations(doc: AstNode): { ids: string[]; operations: Operation[] } {
    const { store, entityId } = this.host
    const wanted = new Set(pictureIds(doc))
    const ids = [...this.placed].filter(([id, placed]) => placed.state === 'new' && wanted.has(id) && !store.outline.get(id)).map(([id]) => id)
    const folder = ids.length > 0 ? folderOf(store, entityId) : null
    if (!folder) return { ids: [], operations: [] }
    let key = siblingKey(store, folder.entity_id)
    return {
      ids,
      operations: ids.map((id, i): Operation => {
        if (i > 0) key = store.core.order_key_between(key, undefined)
        return { op: 'entity.create', entity_id: id, type_id: 'buckyos.asset-ref', parent_id: folder.entity_id, order_key: key, payload: this.placed.get(id)!.payload as unknown as Json }
      }),
    }
  }

  arrived(ids: readonly string[]) {
    for (const id of ids) { const placed = this.placed.get(id); if (placed) placed.state = 'known' }
  }

  /** An answer that did not come or was a refusal: the ones the backend has all the same are not created again. */
  async settle(ids: readonly string[]) {
    await Promise.all(ids.map((id) => this.host.store.session.read(id).then(() => this.arrived([id]), () => undefined)))
  }

  /** The backend does not take these assets: their pictures leave the text and wait there for another try. */
  refused(ids: readonly string[], reason: string) {
    const { host } = this
    const back = new Map(ids.flatMap((id): [string, Entry][] => { const placed = this.placed.get(id); return placed ? [[id, placed.entry]] : [] }))
    const view = [...this.editors].find((editor) => !editor.isDestroyed)
    const { tr } = EditorState.create({ doc: host.document() })
    const found: { id: string; pos: number }[] = []
    tr.doc.descendants((node, pos) => { if (node.type.name === 'image' && back.has(refId(node))) found.push({ id: refId(node), pos }); return !node.isTextblock })
    this.keepAnchors()
    for (const { pos } of [...found].reverse()) {
      if (tr.doc.childCount === 1) tr.replaceWith(0, tr.doc.content.size, host.store.pmSchema.nodes.paragraph.create({ block_id: newBlockId() }))
      else tr.delete(pos, pos + 1)
    }
    host.rewrite(tr.doc)
    const doc = host.document()
    for (const { id, pos } of found) {
      const entry = back.get(id)!
      this.placed.delete(id)
      entry.anchor = anchorAt(doc, host.working, Math.min(tr.mapping.map(pos, -1), doc.content.size))
      entry.view = { ...entry.view, state: 'failed', progress: null, error: aiwsT('aiworkspace.richtext.picture.failed', { reason }) }
      this.entries.set(entry.view.id, entry)
    }
    if (view) this.join()
    this.changed()
  }

  // ---- places

  bind(view: EditorView): () => void {
    this.editors.add(view)
    return () => {
      const last = ![...this.editors].some((other) => other !== view && !other.isDestroyed)
      if (last) this.keepAnchors([...this.entries.keys()], view)
      this.editors.delete(view)
    }
  }

  /** Where the placeholders stand in `doc`, which a new editor shows. */
  positions(doc: PMNode): Map<string, number> {
    const { working } = this.host
    this.keepAnchors()
    return new Map([...this.entries].flatMap(([id, { anchor }]) => (anchor ? [[id, findAnchor(doc, working, anchor)] as const] : [])))
  }

  /** The document is about to change, not by `view`: the placeholders keep their places by the characters around them. */
  capture(view: EditorView) { if (this.entries.size > 0) this.keepAnchors([...this.entries.keys()], view) }

  /** Where they stand in `doc`, the changed document; `mapped`: as far as the steps of the change tell. */
  followed(doc: PMNode, mapped: ReadonlyMap<string, number>): Map<string, number> {
    const { working } = this.host
    return new Map([...mapped].map(([id, pos]) => { const anchor = this.entries.get(id)?.anchor; return [id, anchor ? findAnchor(doc, working, anchor, pos) : pos] }))
  }

  private keepAnchors(ids: readonly string[] = [...this.entries.keys()], from?: EditorView) {
    const view = from ?? [...this.editors].find((editor) => !editor.isDestroyed)
    if (!view) return
    const at = pictureKey.getState(view.state)?.at
    for (const id of ids) {
      const pos = at?.get(id)
      const entry = this.entries.get(id)
      if (entry && pos !== undefined) entry.anchor = anchorAt(view.state.doc, this.host.working, pos)
    }
  }

  private anchorAll(at: ReadonlyMap<string, number>) {
    const doc = this.host.document()
    for (const [id, pos] of at) { const entry = this.entries.get(id); if (entry) entry.anchor = anchorAt(doc, this.host.working, pos) }
    this.join()
  }

  /** Placeholders that only have an anchor get their place in the editors. */
  private join() {
    for (const view of this.editors) {
      if (view.isDestroyed) continue
      const now = pictureKey.getState(view.state)?.at ?? new Map<string, number>()
      const at = new Map([...this.entries].flatMap(([id, { anchor }]) => {
        const pos = now.get(id) ?? (anchor ? findAnchor(view.state.doc, this.host.working, anchor) : undefined)
        return pos === undefined ? [] : [[id, pos] as const]
      }))
      view.dispatch(view.state.tr.setMeta(pictureKey, { at }))
    }
  }

  /** The other editors show the same text: the same places. Null: only what is gone goes. */
  private spread(from: EditorView | null) {
    for (const view of this.editors) {
      if (view === from || view.isDestroyed) continue
      const at = new Map([...pictureKey.getState((from ?? view).state)?.at ?? []].filter(([id]) => this.entries.has(id)))
      view.dispatch(view.state.tr.setMeta(pictureKey, { at }))
    }
  }

  // ----

  private list() {
    this.listed = [...this.entries.values()].map((entry) => entry.view)
    this.emitter.emit()
  }

  private changed() {
    const { store, entityId } = this.host
    this.list()
    const editId = `rt-pictures:${entityId}`
    const failed = this.listed.filter((upload) => upload.state === 'failed').length
    if (this.listed.length === 0) store.edits.remove(editId)
    else store.edits.set({ id: editId, label: aiwsT('aiworkspace.richtext.picture.label'), state: 'unsaved', detail: failed ? aiwsT('aiworkspace.richtext.picture.unsaved', { count: failed }) : aiwsT('aiworkspace.richtext.picture.sending', { count: this.listed.length }) })
  }

  close() {
    this.closed = true
    for (const entry of [...this.entries.values(), ...this.withdrawn.values(), ...[...this.placed.values()].map((placed) => placed.entry)]) {
      entry.abort?.abort()
      URL.revokeObjectURL(entry.view.url)
    }
    this.host.store.edits.remove(`rt-pictures:${this.host.entityId}`)
  }
}

const refId = (node: PMNode): string => String((node.attrs.ref as Partial<Reference> | null)?.entity_id ?? '')

/** Backspace right behind a placeholder takes that away. */
export function dropWaiting(uploads: PictureUploads): Command {
  return (state, dispatch) => {
    const { $head, empty } = state.selection
    if (!empty || !$head.parent.isTextblock) return false
    const before = $head.parentOffset === 0 && $head.depth === 1 ? $head.before(1) : null
    const id = [...pictureKey.getState(state)?.at ?? []].filter(([, pos]) => pos === $head.pos || pos === before).at(-1)?.[0]
    if (id && dispatch) uploads.remove(id)
    return id !== undefined
  }
}

/** `holder`: the element that shows the placeholder of an upload in this editor. */
export function picturesPlugin(uploads: PictureUploads, holder: (id: string) => HTMLElement): Plugin<PluginState> {
  return new Plugin<PluginState>({
    key: pictureKey,
    state: {
      init: (_config, state) => ({ at: uploads.positions(state.doc), drop: null }),
      apply(tr, value) {
        const set = tr.getMeta(pictureKey) as Partial<PluginState> | undefined
        let at = set?.at ?? value.at
        if (!set?.at && tr.docChanged && at.size > 0) {
          at = new Map([...at].flatMap(([id, pos]) => {
            const next = tr.mapping.mapResult(pos, -1)
            // deleted with the text around it; when somebody else deletes that, the picture is still to come
            return next.deletedAcross && !isSynced(tr) ? [] : [[id, next.pos] as const]
          }))
          if (isSynced(tr)) at = uploads.followed(tr.doc, at)
        }
        const drop = set && 'drop' in set ? set.drop ?? null : tr.docChanged ? null : value.drop
        return at === value.at && drop === value.drop ? value : { at, drop }
      },
    },
    props: {
      decorations(state) {
        const { at, drop } = pictureKey.getState(state)!
        if (at.size === 0 && drop === null) return null
        const widgets = [...at].map(([id, pos]) => Decoration.widget(pos, () => holder(id), { key: id, side: -1, stopEvent: () => true, ignoreSelection: true }))
        if (drop !== null) {
          widgets.push(Decoration.widget(drop, () => { const line = document.createElement('div'); line.className = 'aiws-drop-line'; return line }, { key: 'drop', side: -1, ignoreSelection: true }))
        }
        return DecorationSet.create(state.doc, widgets)
      },
    },
    view(view) {
      const off = uploads.bind(view)
      return {
        update(now, previous) {
          const was = pictureKey.getState(previous)?.at
          const at = pictureKey.getState(now.state)?.at
          if (!was || !at || was === at) return
          const gone = [...was.keys()].filter((id) => !at.has(id) && uploads.get(id))
          if (gone.length > 0) queueMicrotask(() => { for (const id of gone) uploads.remove(id) })
        },
        destroy: off,
      }
    },
  })
}
