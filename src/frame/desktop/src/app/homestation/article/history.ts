/* Undo for the long-read editor. Desktop has no prosemirror-history (AI Workspace undoes through Loro), so this keeps
 * document snapshots: edits within a short pause form one step, and undo puts the previous snapshot back. */

import type { Node as PMNode } from 'prosemirror-model'
import { Plugin, PluginKey, Selection, type Command, type EditorState } from 'prosemirror-state'

interface Snapshot { doc: PMNode; anchor: number; head: number }
interface HistoryState { done: Snapshot[]; undone: Snapshot[]; lastAt: number }

const key = new PluginKey<HistoryState>('hs-article-history')
const GROUP_MS = 700
const DEPTH = 200

const snapshot = (state: EditorState): Snapshot => ({ doc: state.doc, anchor: state.selection.anchor, head: state.selection.head })

export function historyPlugin(): Plugin<HistoryState> {
  return new Plugin<HistoryState>({
    key,
    state: {
      init: () => ({ done: [], undone: [], lastAt: 0 }),
      apply(tr, previous, oldState) {
        const meta = tr.getMeta(key) as 'undo' | 'redo' | undefined
        if (meta === 'undo') return { done: previous.done.slice(0, -1), undone: [...previous.undone, snapshot(oldState)], lastAt: 0 }
        if (meta === 'redo') return { done: [...previous.done, snapshot(oldState)], undone: previous.undone.slice(0, -1), lastAt: 0 }
        if (!tr.docChanged || tr.getMeta('addToHistory') === false) return previous
        const now = Date.now()
        const grouped = now - previous.lastAt < GROUP_MS && previous.done.length > 0 && !tr.getMeta('paste') && !tr.getMeta('uiEvent')
        return { done: grouped ? previous.done : [...previous.done, snapshot(oldState)].slice(-DEPTH), undone: [], lastAt: now }
      },
    },
  })
}

function restore(direction: 'undo' | 'redo'): Command {
  return (state, dispatch) => {
    const history = key.getState(state)
    const target = direction === 'undo' ? history?.done.at(-1) : history?.undone.at(-1)
    if (!target) return false
    if (dispatch) {
      const tr = state.tr.replaceWith(0, state.doc.content.size, target.doc.content)
      const size = tr.doc.content.size
      tr.setSelection(Selection.near(tr.doc.resolve(Math.min(target.head, size))))
      dispatch(tr.setMeta(key, direction).scrollIntoView())
    }
    return true
  }
}

export const undo = restore('undo')
export const redo = restore('redo')
