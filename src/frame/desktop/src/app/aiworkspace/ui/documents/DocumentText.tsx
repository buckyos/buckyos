/* The text of an opened document: the same editor as everywhere, which finds back where this person was in it (the
 * paragraph, the caret), or goes to the paragraph a link names. */

import { useCallback, useLayoutEffect, useRef, type RefObject } from 'react'
import { Selection, TextSelection } from 'prosemirror-state'
import type { EditorView } from 'prosemirror-view'
import type { EntityEnvelope, Reference } from '../../api/types'
import { perWorkspace } from '../../state/emitter'
import { useStore, useWorkspaceUi } from '../../state/hooks'
import { RichTextCell } from '../blocks/editors'
import { getIntent, requestIntent } from '../blocks/editorToolbar'
import { documentKey } from './useDocument'

interface Place {
  /** The caret: a block of the text and how far into it. */
  caret: { block: string; offset: number } | null
  /** The first block in sight and how far it was scrolled past. */
  top: { block: string; past: number } | null
}

const places = perWorkspace(() => new Map<string, Place>())

const blockIn = (view: EditorView, id: string) => view.dom.querySelector<HTMLElement>(`[data-block-id="${CSS.escape(id)}"]`)

function placeOf(view: EditorView, scroller: HTMLElement): Place {
  const { $head } = view.state.selection
  let caret: Place['caret'] = null
  for (let depth = $head.depth; depth > 0 && !caret; depth--) {
    const block = $head.node(depth).attrs.block_id as string | undefined
    if (block) caret = { block, offset: $head.pos - $head.start(depth) }
  }
  const edge = scroller.getBoundingClientRect().top
  let top: Place['top'] = null
  for (const element of view.dom.children) {
    const box = element.getBoundingClientRect()
    const block = element.getAttribute('data-block-id')
    if (block && box.bottom > edge) { top = { block, past: edge - box.top }; break }
  }
  return { caret, top }
}

function putCaret(view: EditorView, caret: Place['caret']) {
  const { doc } = view.state
  let at: Selection | null = null
  if (caret) doc.descendants((node, pos) => {
    if (at) return false
    if (node.attrs.block_id === caret.block) at = node.isTextblock ? TextSelection.create(doc, pos + 1 + Math.min(caret.offset, node.content.size)) : Selection.near(doc.resolve(pos + 1))
    return !at
  })
  view.dispatch(view.state.tr.setSelection(at ?? Selection.atStart(doc)))
}

export function DocumentText({ source, viewRef, at, focus, onExit, onMissing }: {
  source: EntityEnvelope
  /** The editor, once it is there. */
  viewRef: RefObject<EditorView | null>
  /** The paragraph a link names. */
  at?: string | null
  /** The caret goes into the text at once (a phone's keyboard waits for a tap). */
  focus: boolean
  onExit: () => void
  /** The paragraph asked for is not in the text any more. */
  onMissing?: () => void
}) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const id = source.entity_id
  const host = useRef<HTMLDivElement>(null)
  const settled = useRef(false)
  const renderEmbed = useCallback((reference: Reference) => ui.renderCell(reference.entity_id, 1), [ui])
  const onReady = useCallback((ready: EditorView) => {
    viewRef.current = ready
    const scroller = host.current
    if (settled.current || !scroller) return
    settled.current = true
    const place = places(store).get(id)
    const target = at ? blockIn(ready, at) : null
    if (at && !target) onMissing?.()
    if (!getIntent(store, documentKey(id))) {
      putCaret(ready, target && at ? { block: at, offset: 0 } : place?.caret ?? null)
      if (focus && ready.editable) ready.focus()
    }
    if (target) {
      target.scrollIntoView({ block: 'center' })
      target.animate([{ backgroundColor: 'color-mix(in srgb, var(--cp-accent) 24%, transparent)' }, { backgroundColor: 'transparent' }], { duration: 1800, easing: 'ease-in' })
      return
    }
    const top = place?.top && blockIn(ready, place.top.block)
    if (top) scroller.scrollTop += top.getBoundingClientRect().top - scroller.getBoundingClientRect().top + place.top!.past
  }, [store, id, at, focus, onMissing, viewRef])
  // before the page goes: the text is still laid out
  useLayoutEffect(() => {
    const scroller = host.current
    return () => {
      const last = viewRef.current
      if (scroller && last && !last.isDestroyed && settled.current) places(store).set(id, placeOf(last, scroller))
    }
  }, [store, id, viewRef])
  return (
    <div ref={host} className="aiws-doc-scroll" data-testid="aiws-doc-scroll"
      onClick={(event) => { if (event.target instanceof Element && event.target.matches('.aiws-doc-scroll, .aiws-doc-page')) requestIntent(store, documentKey(id), 'end') }}>
      <div className="aiws-doc-page">
        <RichTextCell entity={source} entityId={id} renderEmbed={renderEmbed} intentKey={documentKey(id)} onExit={onExit} onReady={onReady} />
      </div>
    </div>
  )
}
