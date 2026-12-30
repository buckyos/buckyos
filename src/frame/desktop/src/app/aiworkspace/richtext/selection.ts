/* The selection while a tool of the text has the focus: a menu or a search field takes the browser's own selection away,
 * the editor keeps its own (it follows changes made elsewhere) and this shows it. */

import { Plugin, PluginKey } from 'prosemirror-state'
import { Decoration, DecorationSet, type EditorView } from 'prosemirror-view'

const key = new PluginKey<boolean>('aiws-held-selection')

export function heldSelectionPlugin(): Plugin<boolean> {
  return new Plugin<boolean>({
    key,
    state: { init: () => false, apply: (tr, held) => (tr.getMeta(key) as boolean | undefined) ?? held },
    props: {
      decorations(state) {
        const { from, to } = state.selection
        return key.getState(state) && from < to ? DecorationSet.create(state.doc, [Decoration.inline(from, to, { class: 'aiws-held-selection' })]) : null
      },
    },
  })
}

export function holdSelection(view: EditorView, held: boolean) {
  if (!view.isDestroyed && key.getState(view.state) !== held) view.dispatch(view.state.tr.setMeta(key, held))
}
