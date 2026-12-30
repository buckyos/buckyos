/* Drafts of a rich text below its text: what was refused, what a closed page left, what somebody else's change of the same
 * words kept out. Nothing here replaces anything by itself: a draft can be read against the text, copied, and put in — its
 * blocks go next to the ones they come from — and stays until it is deleted. */

import { useMemo, useState, useSyncExternalStore } from 'react'
import { Fragment, Node as PMNode } from 'prosemirror-model'
import type { EditorView } from 'prosemirror-view'
import { useAiwsText } from '../useAiwsText'
import type { AstNode } from '../api/types'
import { newBlockId } from './blockId'
import type { RichTextCollab } from './collab'
import { astPlainText, deleteDraft, draftsVersion, listDrafts, subscribeDrafts, type RichTextDraft } from './drafts'
import { localize } from './html'
import type { MdCodec } from './markdownSource'
import type { JsonNode } from './merge'
import { STEP_META } from './sync'

const bare = (value: unknown): string => JSON.stringify(value, (key, inner: unknown) => (key === 'block_id' ? undefined : inner))

function blocksOf(draft: RichTextDraft, codec: MdCodec): JsonNode[] {
  if (draft.ast === undefined && draft.markdown !== undefined) return codec.parse(draft.markdown)
  return (draft.ast as JsonNode | undefined)?.content ?? []
}

const fresh = (node: JsonNode): JsonNode => ({
  ...node,
  ...(node.attrs && 'block_id' in node.attrs ? { attrs: { ...node.attrs, block_id: newBlockId() } } : {}),
  ...(node.content ? { content: node.content.map(fresh) } : {}),
})

/** The top-level block an id is in. */
function topOf(doc: PMNode): Map<string, number> {
  const ends = new Map<string, number>()
  doc.forEach((node, pos) => {
    const end = pos + node.nodeSize
    if (typeof node.attrs.block_id === 'string') ends.set(node.attrs.block_id, end)
    node.descendants((child) => { if (typeof child.attrs.block_id === 'string') ends.set(child.attrs.block_id, end); return !child.isTextblock })
  })
  return ends
}

/** Put the blocks of a draft that the text does not have after the ones they come from. False when there is nothing to put in. */
function putBack(view: EditorView, collab: RichTextCollab, draft: JsonNode[]): boolean {
  const blocks = localize(collab.store, draft as AstNode[], (id) => collab.pictures.local(id) !== undefined) as JsonNode[]
  const { doc, schema, tr } = view.state
  const present = new Set<string>()
  doc.forEach((node) => present.add(bare(node.toJSON())))
  const ends = topOf(doc)
  let at = doc.content.size
  let placed = false
  const inserts: { at: number; node: PMNode }[] = []
  for (const block of blocks) {
    const id = block.attrs?.block_id
    const own = typeof id === 'string' ? ends.get(id) : undefined
    if (own !== undefined) { at = own; placed = true }
    if (present.has(bare(block)) || !(block.content?.length || block.attrs?.ref)) continue
    // a list item or another inner block of a conflict needs its frame
    const node = PMNode.fromJSON(schema, fresh(block.type === 'list_item' ? { type: 'bullet_list', attrs: { block_id: '' }, content: [block] } : block))
    inserts.push({ at: placed ? at : doc.content.size, node })
  }
  if (inserts.length === 0) return false
  inserts.sort((a, b) => a.at - b.at)
  const from = inserts[0].at
  for (const { at: pos, node } of [...inserts].reverse()) tr.insert(pos, Fragment.from(node))
  tr.doc.check()
  view.dispatch(tr.setMeta(STEP_META, true))
  view.dom.querySelector(`[data-block-id="${String(view.state.doc.nodeAt(from)?.attrs.block_id)}"]`)?.scrollIntoView({ block: 'nearest' })
  return true
}

export function DraftsBar({ collab, view, codec, editable }: { collab: RichTextCollab; view: EditorView | null; codec: MdCodec; editable: boolean }) {
  const { t, dateTime } = useAiwsText()
  const version = useSyncExternalStore(subscribeDrafts, draftsVersion)
  const drafts = useMemo(() => { void version; return listDrafts(collab.scope()) }, [collab, version])
  const [open, setOpen] = useState(false)
  const [said, setSaid] = useState<{ id: string; text: string } | null>(null)
  if (drafts.length === 0) return null
  const words = (draft: RichTextDraft) => draft.markdown ?? astPlainText(draft.ast)
  const copy = (draft: RichTextDraft) => {
    navigator.clipboard.writeText(words(draft)).then(() => setSaid({ id: draft.draft_id, text: t('aiworkspace.richtext.drafts.copied') }), () => setSaid({ id: draft.draft_id, text: t('aiworkspace.richtext.drafts.copyFailed') }))
  }
  const put = (draft: RichTextDraft) => {
    if (!view || view.isDestroyed) return
    let done: boolean | null = null
    try { done = putBack(view, collab, blocksOf(draft, codec)) } catch { /* said below */ }
    setSaid({ id: draft.draft_id, text: t(done === null ? 'aiworkspace.richtext.drafts.putFailed' : done ? 'aiworkspace.richtext.drafts.put' : 'aiworkspace.richtext.drafts.nothingMissing') })
  }
  return (
    <div className="aiws-drafts" data-testid="aiws-drafts">
      <button type="button" aria-expanded={open} onClick={() => setOpen((value) => !value)}>{t('aiworkspace.richtext.drafts.toggle', { count: drafts.length })}{open ? ' ▾' : ' ▸'}</button>
      {open && drafts.map((draft) => (
        <div key={draft.draft_id} className="aiws-draft" data-testid="aiws-draft">
          <div className="aiws-muted">{dateTime(draft.saved_at)} · {draft.reason}</div>
          {typeof draft.markdown === 'string' && <textarea readOnly rows={6} aria-label={t('aiworkspace.richtext.source.label')} value={draft.markdown} />}
          {draft.ast !== undefined && <>
            <pre>{astPlainText(draft.ast) || JSON.stringify(draft.ast)}</pre>
            <details><summary>{t('aiworkspace.richtext.drafts.exportJson')}</summary><textarea readOnly rows={6} value={JSON.stringify(draft.ast, null, 2)} /></details>
          </>}
          <div className="aiws-draft-actions">
            {editable && view && <button type="button" data-testid="aiws-draft-put" title={t('aiworkspace.richtext.drafts.putBackTitle')} onClick={() => put(draft)}>{t('aiworkspace.richtext.drafts.putBack')}</button>}
            <button type="button" data-testid="aiws-draft-copy" onClick={() => copy(draft)}>{t('aiworkspace.richtext.drafts.copy')}</button>
            <button type="button" onClick={() => deleteDraft(draft.draft_id)}>{t('aiworkspace.richtext.drafts.delete')}</button>
            {said?.id === draft.draft_id && <span className="aiws-muted" role="status">{said.text}</span>}
          </div>
        </div>
      ))}
    </div>
  )
}
