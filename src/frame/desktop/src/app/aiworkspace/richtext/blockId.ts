/* block_id assignment (design §3.3.2). The backend never repairs ids; this plugin is the only place
 * they are assigned:
 *   - a new block gets a new id;
 *   - a split keeps the id on the first half, the second half gets a new one;
 *   - pasted blocks get new ids, whatever they carried — but blocks dragged to another place of this document, or cut
 *     from it and pasted back, are the same blocks: they keep theirs, and what is said about them stays with them;
 *   - a join keeps the first block's id (ProseMirror keeps the first node's attrs);
 *   - a missing, malformed or duplicate id is replaced (first occurrence in document order wins).
 * Documents rebuilt from the CRDT (remote imports, undo, initial load) are left alone: repairing them
 * here would answer remote operations with local ones. */

import { Fragment, Slice, type Node as PMNode } from 'prosemirror-model'
import { Plugin, PluginKey, Selection, type Transaction } from 'prosemirror-state'
import { randomId } from '../api/ids'
import { BLOCK_ID_PATTERN } from './schema'
import { isSynced } from './sync'

export const blockIdPluginKey = new PluginKey('aiws-block-id')

export function newBlockId(): string {
  return randomId('b')
}

function stripIds(fragment: Fragment): Fragment {
  const out: PMNode[] = []
  fragment.forEach((node) => {
    const content = stripIds(node.content)
    out.push('block_id' in node.attrs ? node.type.create({ ...node.attrs, block_id: null }, content, node.marks) : node.copy(content))
  })
  return Fragment.fromArray(out)
}

const empty = (node: PMNode) => node.isTextblock && node.content.size === 0

/** Without the ids `doc` still has: undone since, or part of a paragraph that stayed. What a cut leaves of a paragraph
 * — an empty one — does not count. */
function idsGone(fragment: Fragment, doc: PMNode): Fragment {
  const there = new Set<unknown>()
  doc.descendants((node) => { if (!empty(node)) there.add(node.attrs.block_id); return !node.isTextblock })
  const free = (part: Fragment): Fragment => {
    const out: PMNode[] = []
    part.forEach((node) => { out.push(there.has(node.attrs.block_id) ? node.type.create({ ...node.attrs, block_id: null }, free(node.content), node.marks) : node.copy(free(node.content))) })
    return Fragment.fromArray(out)
  }
  return free(fragment)
}

const isMac = typeof navigator !== 'undefined' && /Mac|iP(hone|[oa]d)/.test(navigator.platform)

export function blockIdPlugin(): Plugin {
  let cut: Slice | null = null
  let returned: Slice | null = null
  let moving = false
  return new Plugin({
    key: blockIdPluginKey,
    props: {
      handleDOMEvents: {
        cut: (view) => { cut = view.editable && !view.state.selection.empty ? view.state.selection.content() : null; return false },
        copy: () => { cut = null; return false },
        drop: (view, event) => { moving = view.dragging !== null && !(isMac ? event.altKey : event.ctrlKey); return false },
      },
      transformPasted: (slice, view) => {
        const stripped = new Slice(stripIds(slice.content), slice.openStart, slice.openEnd)
        if (moving) { moving = false; return slice }
        if (!cut || !new Slice(stripIds(cut.content), cut.openStart, cut.openEnd).eq(stripped)) return stripped
        const back = new Slice(idsGone(cut.content, view.state.doc), cut.openStart, cut.openEnd)
        cut = null
        returned = back
        return back
      },
      // into an empty paragraph the blocks go as they were, not their words into that one
      handlePaste: (view, _event, slice) => {
        const { $from, empty: caret } = view.state.selection
        if (slice !== returned || slice.openStart !== 1 || slice.openEnd !== 1 || typeof slice.content.firstChild?.attrs.block_id !== 'string') return false
        if (!caret || $from.depth === 0 || !empty($from.parent) || !$from.node(-1).canReplace($from.index(-1), $from.indexAfter(-1), slice.content)) return false
        const tr = view.state.tr.replaceWith($from.before(), $from.after(), slice.content)
        view.dispatch(tr.setSelection(Selection.near(tr.doc.resolve($from.before() + slice.content.size), -1)).scrollIntoView().setMeta('paste', true).setMeta('uiEvent', 'paste'))
        return true
      },
    },
    appendTransaction(transactions, _oldState, newState) {
      const changed = transactions.filter((tr) => tr.docChanged)
      if (changed.length === 0) return null
      if (changed.every(isSynced)) return null
      const seen = new Set<string>()
      // blocks that come back keep their id over the empty paragraph they left
      const filled = new Set<unknown>()
      if (changed.some((tr) => ['paste', 'drop'].includes(tr.getMeta('uiEvent') as string))) {
        newState.doc.descendants((node) => { if (!empty(node)) filled.add(node.attrs.block_id); return !node.isTextblock })
      }
      let fix: Transaction | null = null
      newState.doc.descendants((node, pos) => {
        if ('block_id' in node.attrs) {
          const id: unknown = node.attrs.block_id
          if (typeof id === 'string' && BLOCK_ID_PATTERN.test(id) && !seen.has(id) && !(empty(node) && filled.has(id))) {
            seen.add(id)
          } else {
            const fresh = newBlockId()
            seen.add(fresh)
            fix = (fix ?? newState.tr).setNodeMarkup(pos, undefined, { ...node.attrs, block_id: fresh })
          }
        }
        return !node.isTextblock && !node.isAtom
      })
      return fix
    },
  })
}

/** The innermost block with a block_id around the selection head. */
export function blockIdAt(doc: PMNode, pos: number): string | null {
  const resolved = doc.resolve(Math.min(Math.max(pos, 0), doc.content.size))
  for (let depth = resolved.depth; depth > 0; depth--) {
    const id: unknown = resolved.node(depth).attrs.block_id
    if (typeof id === 'string') return id
  }
  const after = resolved.nodeAfter
  return after && typeof after.attrs.block_id === 'string' ? after.attrs.block_id : null
}
