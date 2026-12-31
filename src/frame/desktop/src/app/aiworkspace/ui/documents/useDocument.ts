/* The preview of a document, and what an opened one is called while it is being written. */

import { useCallback, useEffect, useState, type RefObject } from 'react'
import type { Node as PMNode } from 'prosemirror-model'
import type { EditorView } from 'prosemirror-view'
import type { EntityEnvelope, RichTextContent } from '../../api/types'
import { objectTitle } from '../../richtext/html'
import { useLoad, useStore, useVersion } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { givenTitle, knownPreview, previewOf, previews, readableSource, titleIn, type DocumentPreview } from './preview'

/** The preview of `id` as it is now; while a newer version is being read, the one before. Nothing of a text the user may
 * not read, or no longer. */
export function useDocumentPreview(id: string | null | undefined, paused = false): { preview: DocumentPreview | null; loading: boolean; error: string | null } {
  const store = useStore()
  const version = useVersion(`e:${id ?? ''}`)
  const readable = readableSource(id ? store.outline.get(id) : undefined)
  const load = useCallback(async () => {
    if (!id || !readable || paused) return
    const known = previews(store)
    if (known.get(id)?.version === version) return
    const read = await store.readBatched<RichTextContent>(id)
    known.set(id, { version, preview: previewOf(read.content.content, (link) => objectTitle(store, link)) })
  }, [store, id, readable, version, paused])
  const { error, loading } = useLoad(load)
  useEffect(() => { if (id && !readable) previews(store).delete(id) }, [store, id, readable])
  const preview = id && readable ? previews(store).get(id)?.preview ?? null : null
  return { preview, loading: loading && !preview, error: preview ? null : error }
}

function titleOf(doc: PMNode): string {
  let line = ''
  let heading = ''
  doc.descendants((node) => {
    if (heading) return false
    if (!node.isTextblock) return true
    const words = titleIn(node.textBetween(0, node.content.size, ' ', (leaf) => String(leaf.attrs.label ?? ' ')))
    if (node.type.name === 'heading') heading = words
    line ||= words
    return false
  })
  return heading || line
}

export function useDocumentTitle(cell: EntityEnvelope | undefined, source: EntityEnvelope | undefined, view: RefObject<EditorView | null>): string {
  const store = useStore()
  const { t } = useAiwsText()
  const given = givenTitle(cell, source)
  const [written, setWritten] = useState<string | null>(null)
  useEffect(() => {
    if (given) return
    let seen: PMNode | null = null
    let timer = 0
    const look = () => {
      const doc = view.current && !view.current.isDestroyed ? view.current.state.doc : null
      if (doc && doc !== seen) { seen = doc; setWritten(titleOf(doc)) }
      timer = window.setTimeout(look, seen ? 500 : 50)
    }
    timer = window.setTimeout(look)
    return () => window.clearTimeout(timer)
  }, [given, view])
  // its first words are not known yet: no name rather than "untitled" for a moment
  return given || written || (written === null ? knownPreview(store, source?.entity_id ?? '')?.title ?? '' : t('aiworkspace.documents.untitled'))
}

/** What an opened document's editor is asked to do goes by this key: a Block showing the same text has its own. */
export const documentKey = (id: string) => `document:${id}`

/** The block the caret is in. */
export function caretBlock(view: EditorView | null): string | null {
  if (!view || view.isDestroyed) return null
  const { $head } = view.state.selection
  for (let depth = $head.depth; depth > 0; depth--) {
    const block = $head.node(depth).attrs.block_id as string | undefined
    if (block) return block
  }
  return null
}
