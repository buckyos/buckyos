/* One editor view on the working Loro document of a RichTextCollab.
 *
 *   editor → Loro   after every state change of the view, by the converter of `loro-prosemirror`
 *   Loro → editor   small steps (patch.ts) in one transaction that also puts the selection back
 *
 * The selection is taken before the document changes, while the editor and Loro still hold the same text: each end is
 * tied to the character it stands behind (or before) and finds it again afterwards. Offsets taken after the change
 * point into the new text and are off by whatever somebody typed further up. */

import { Cursor, LoroMap, LoroText, type ContainerID, type LoroDoc } from 'loro-crdt'
import { createNodeFromLoroObj, updateLoroToPmState, type LoroDocType, type LoroNodeMapping } from 'loro-prosemirror'
import type { Node as PMNode, ResolvedPos, Schema } from 'prosemirror-model'
import { AllSelection, NodeSelection, Plugin, PluginKey, Selection, TextSelection, type EditorState, type Transaction } from 'prosemirror-state'
import type { EditorView } from 'prosemirror-view'
import { patchDoc } from './patch'

/** Set on transactions that bring in what the Loro document holds: nothing answers them with changes of its own. */
export const syncKey = new PluginKey('aiws-loro-sync')
export const isSynced = (tr: Transaction): boolean => tr.getMeta(syncKey) !== undefined

/** Set to true on a transaction that is one step of the undo history by itself (a command, a dropped picture). */
export const STEP_META = 'aiws-step'

export interface ViewBinding {
  /** The document is about to change: remember where the selection stands. */
  capture(): void
  /** It changed in these containers. `replayed`: by an undo or a redo. */
  refresh(changed: ReadonlySet<ContainerID>, replayed: boolean): void
}

export interface SyncHost {
  readonly working: LoroDoc
  bind(view: ViewBinding): () => void
  /** The document is about to change under this editor: keep what else stands at a place of its text. */
  capture(view: EditorView): void
  /** Run a change made in this view on the working document; the other views follow. */
  edit(view: ViewBinding, run: () => void, step: boolean): void
}

export function docOf(schema: Schema, loro: LoroDoc, mapping: LoroNodeMapping = new Map()): PMNode {
  return createNodeFromLoroObj(schema, (loro as LoroDocType).getMap('doc'), mapping)
}

export function writeDoc(loro: LoroDoc, doc: PMNode, mapping: LoroNodeMapping = new Map()) {
  updateLoroToPmState(loro as LoroDocType, mapping, { doc } as EditorState)
}

// ---- positions

type Neighbour = { cursor: Cursor; length: number } | { atom: ContainerID }

export interface Point {
  previous: Neighbour | null
  next: Neighbour | null
  /** The node a node selection holds. */
  node: ContainerID | null
  blockId: string | null
  offset: number
  pos: number
}

/** Inline children as the Loro document keeps them: a run of text, or one atom. */
function runs(block: PMNode): { from: number; to: number; text: string | null }[] {
  const out: { from: number; to: number; text: string | null }[] = []
  block.forEach((child, offset) => {
    const last = out.at(-1)
    if (child.isText && last && last.text !== null) { last.to += child.nodeSize; last.text += child.text ?? '' }
    else out.push({ from: offset, to: offset + child.nodeSize, text: child.isText ? child.text ?? '' : null })
  })
  return out
}

function pathTo($pos: ResolvedPos, depth: number): string {
  let path = 'doc'
  for (let d = 0; d < depth; d++) path += `/children/${$pos.index(d)}`
  return path
}

const lowSurrogate = (text: string, at: number) => { const code = text.charCodeAt(at); return code >= 0xdc00 && code <= 0xdfff }

export function savePoint(doc: PMNode, loro: LoroDoc, pos: number): Point {
  const $pos = doc.resolve(pos)
  let blockId: string | null = null
  for (let d = $pos.depth; d > 0 && blockId === null; d--) blockId = typeof $pos.node(d).attrs.block_id === 'string' ? $pos.node(d).attrs.block_id as string : null
  const point: Point = { previous: null, next: null, node: null, blockId, offset: $pos.parentOffset, pos }
  if (!$pos.parent.isTextblock) {
    const at = loro.getByPath(`${pathTo($pos, $pos.depth)}/children/${$pos.index()}`)
    if (at instanceof LoroMap && $pos.nodeAfter) {
      point.node = at.id
      point.blockId = typeof $pos.nodeAfter.attrs.block_id === 'string' ? $pos.nodeAfter.attrs.block_id as string : blockId
    }
    return point
  }
  const path = pathTo($pos, $pos.depth)
  const offset = $pos.parentOffset
  runs($pos.parent).forEach((run, i) => {
    if (offset < run.from || offset > run.to) return
    const child = loro.getByPath(`${path}/children/${i}`)
    if (run.text === null) {
      if (!(child instanceof LoroMap)) return
      if (offset === run.to) point.previous = { atom: child.id }
      if (offset === run.from) { point.next = { atom: child.id }; point.node = child.id }
      return
    }
    if (!(child instanceof LoroText) || child.length !== run.text.length) return
    const at = offset - run.from
    if (at > 0) {
      const from = lowSurrogate(run.text, at - 1) && at > 1 ? at - 2 : at - 1
      const cursor = child.getCursor(from)
      if (cursor) point.previous = { cursor, length: at - from }
    }
    if (at < run.text.length) {
      const cursor = child.getCursor(at)
      if (cursor) point.next = { cursor, length: 0 }
    }
  })
  return point
}

/** Where a container of the Loro document stands in the editor document that shows it: before the node, or before the text run. */
function posOfContainer(doc: PMNode, loro: LoroDoc, id: ContainerID): number | null {
  const container = loro.getContainerById(id)
  if (!(container instanceof LoroMap || container instanceof LoroText) || container.isDeleted()) return null
  const path = loro.getPathToContainer(id)
  if (!path) return null
  const indices = path.filter((part): part is number => typeof part === 'number')
  let node = doc
  let pos = -1
  for (const [depth, index] of indices.entries()) {
    if (node.isTextblock) {
      const run = runs(node)[index]
      return depth === indices.length - 1 && run ? pos + 1 + run.from : null
    }
    if (index >= node.childCount) return null
    pos += 1
    for (let i = 0; i < index; i++) pos += node.child(i).nodeSize
    node = node.child(index)
  }
  return pos
}

function neighbourPos(doc: PMNode, loro: LoroDoc, neighbour: Neighbour | null, after: boolean, exact: boolean): number | null {
  if (!neighbour) return null
  if ('atom' in neighbour) {
    const pos = posOfContainer(doc, loro, neighbour.atom)
    return pos === null ? null : pos + (after ? 1 : 0)
  }
  const found = loro.getCursorPos(neighbour.cursor)
  if (!found || (exact && found.update)) return null
  const start = posOfContainer(doc, loro, neighbour.cursor.containerId())
  if (start === null) return null
  return start + found.offset + (after && !found.update ? neighbour.length : 0)
}

/** `side`: the character that decides — the one before a caret or a selection's end, the one after a selection's start. */
export function findPoint(doc: PMNode, loro: LoroDoc, point: Point, side: 'previous' | 'next'): number | null {
  const other = side === 'previous' ? 'next' : 'previous'
  const pos = neighbourPos(doc, loro, point[side], side === 'previous', true)
    ?? neighbourPos(doc, loro, point[other], other === 'previous', true)
    ?? neighbourPos(doc, loro, point[side], side === 'previous', false)
  if (pos !== null) return Math.min(pos, doc.content.size)
  // its container was replaced (a block moved or rewritten elsewhere): the same place of the same block
  let found: number | null = null
  if (point.blockId) {
    doc.descendants((node, at) => {
      if (found !== null) return false
      if (node.attrs.block_id === point.blockId) found = node.isTextblock ? at + 1 + Math.min(point.offset, node.content.size) : at
      return found === null && !node.isTextblock
    })
  }
  return found
}

export function findNode(doc: PMNode, loro: LoroDoc, point: Point): number | null {
  const pos = point.node ? posOfContainer(doc, loro, point.node) : null
  if (pos !== null) return pos
  let found: number | null = null
  if (point.blockId) doc.descendants((node, at) => { if (found === null && node.attrs.block_id === point.blockId) found = at; return found === null })
  return found
}

interface Kept { selection: Selection; anchor: Point; head: Point }

function restore(tr: Transaction, loro: LoroDoc, kept: Kept): Selection {
  const doc = tr.doc
  const { selection } = kept
  if (selection instanceof AllSelection) return new AllSelection(doc)
  if (selection instanceof NodeSelection) {
    const pos = findNode(doc, loro, kept.anchor)
    const node = pos === null ? null : doc.nodeAt(pos)
    if (pos !== null && node && node.type === selection.node.type && NodeSelection.isSelectable(node)) return NodeSelection.create(doc, pos)
    return Selection.near(doc.resolve(tr.mapping.map(selection.from)))
  }
  const forward = selection.anchor <= selection.head
  const side = (edge: 'start' | 'end') => (selection.empty || edge === 'end' ? 'previous' as const : 'next' as const)
  const anchor = findPoint(doc, loro, kept.anchor, side(forward ? 'start' : 'end')) ?? tr.mapping.map(selection.anchor)
  const head = selection.empty ? anchor : findPoint(doc, loro, kept.head, side(forward ? 'end' : 'start')) ?? tr.mapping.map(selection.head)
  return TextSelection.between(doc.resolve(anchor), doc.resolve(head))
}

// ---- the plugin

export function syncPlugin(host: SyncHost, mapping: LoroNodeMapping): Plugin {
  return new Plugin({
    key: syncKey,
    state: {
      init: () => ({ step: false }),
      apply: (tr, value: { step: boolean }) => (tr.docChanged ? { step: tr.getMeta(STEP_META) === true || (value.step && tr.getMeta('appendedTransaction') !== undefined) } : value),
    },
    view(view) {
      const loro = host.working
      let kept: Kept | null = null
      let incoming = false
      const binding: ViewBinding = {
        capture() {
          const { doc, selection } = view.state
          kept = { selection, anchor: savePoint(doc, loro, selection instanceof NodeSelection ? selection.from : selection.anchor), head: savePoint(doc, loro, selection.head) }
          host.capture(view)
        },
        refresh(changed, replayed) {
          if (view.isDestroyed) return
          for (const id of changed) {
            mapping.delete(id)
            for (let parent = loro.getContainerById(id)?.parent(); parent; parent = parent.parent()) mapping.delete(parent.id)
          }
          const next = docOf(view.state.schema, loro, mapping)
          if (!next || next.eq(view.state.doc)) return
          const tr = patchDoc(view.state.tr, next)
          tr.setMeta(syncKey, true)
          if (replayed && view.hasFocus()) {
            const last = tr.steps.length > 0 ? tr.mapping.maps[0] : null
            let end = -1
            last?.forEach((_from, _to, _newFrom, newTo) => { end = Math.max(end, newTo) })
            if (end >= 0) tr.setSelection(Selection.near(tr.doc.resolve(Math.min(tr.mapping.slice(1).map(end), tr.doc.content.size)), -1)).scrollIntoView()
          } else if (kept) tr.setSelection(restore(tr, loro, kept))
          incoming = true
          try { view.dispatch(tr) } finally { incoming = false }
        },
      }
      const off = host.bind(binding)
      return {
        update(now, previous) {
          if (incoming || now.state.doc === previous.doc || now.state.doc.eq(previous.doc)) return
          host.edit(binding, () => writeDoc(loro, now.state.doc, mapping), (syncKey.getState(now.state) as { step: boolean }).step)
        },
        destroy: off,
      }
    },
  })
}
