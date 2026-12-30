/* "Turn into a document" on a note's discussion: what goes in, where it goes, how it will read — or the document it
 * became already. The note and its replies are not touched. */

import { useCallback, useContext, useMemo, useState } from 'react'
import { createPortal } from 'react-dom'
import { FileText } from 'lucide-react'
import { describeError, errorCodeText } from '../../api/session'
import type { CommitOutcome } from '../../api/types'
import { StaticDocument } from '../../richtext/RichTextEditor'
import { useDirectReadOnly, useLoad, useOutlineVersion, useStore, useVersion, useWorkspaceUi, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { authorName } from '../notes/model'
import { usePeople } from '../people'
import { Modal } from '../shell/dialogs'
import { ShellContext } from '../shell/shellContext'
import { entryLabel } from '../surfaces/tree'
import { useWorkspaceRoot } from '../window'
import { canvasesFor, documentOfNote, noteDocument, noteDocumentOps, noteTitle, pictureOf } from './fromNote'

export function NoteDocumentAction({ note, replies }: { note: AnnotationMark; replies: AnnotationMark[] }) {
  const { t } = useAiwsText()
  const store = useStore()
  const ui = useWorkspaceUi()
  const [drafting, setDrafting] = useState(false)
  useOutlineVersion()
  const id = note.entityId
  const { data: made } = useLoad(useCallback(() => documentOfNote(store, id), [store, id]), useVersion(`e:${id}`))
  const open = ui.openDocument
  if (!open || (!made && canvasesFor(store).length === 0)) return null
  const show = (sourceId: string, cellId?: string) => { ui.showAnnotations(null); open(sourceId, { cellId }) }
  return <>
    <button type="button" data-testid="aiws-note-to-document" onClick={async () => {
      // a colleague may have made it a moment ago
      const there = await documentOfNote(store, id).catch(() => made ?? null)
      if (there) show(there); else setDrafting(true)
    }}><FileText size={15} aria-hidden="true" />{t(made ? 'aiworkspace.documents.fromNote.open' : 'aiworkspace.documents.fromNote.action')}</button>
    {drafting && <NoteDocumentDialog note={note} replies={replies} onClose={() => setDrafting(false)} onMade={show} />}
  </>
}

function NoteDocumentDialog({ note, replies, onClose, onMade }: { note: AnnotationMark; replies: AnnotationMark[]; onClose: () => void; onMade: (sourceId: string, cellId?: string) => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const people = usePeople()
  const shell = useContext(ShellContext)
  const canvases = canvasesFor(store)
  const [title, setTitle] = useState(() => noteTitle(note))
  const said = useMemo(() => [
    ...(note.payload.resolution?.text ? [{ id: 'resolution', from: t('aiworkspace.blocks.note.result'), text: note.payload.resolution.text }] : []),
    ...replies.filter((reply) => reply.payload.body?.trim()).map((reply) => ({ id: reply.entityId, from: authorName(people, reply), text: reply.payload.body.trim() })),
  ], [note, replies, people, t])
  const [picked, setPicked] = useState<ReadonlySet<string>>(() => new Set(['resolution']))
  const [surfaceId, setSurfaceId] = useState(() => (canvases.find((surface) => surface.entity_id === shell?.activeSurface?.entity_id) ?? canvases[0])?.entity_id ?? '')
  const [state, setState] = useState<{ busy: boolean; problem?: string }>({ busy: false })
  const readOnly = useDirectReadOnly()
  const surface = canvases.find((one) => one.entity_id === surfaceId)
  const draft = useMemo(() => ({ title: title.trim(), conclusions: said.filter((one) => picked.has(one.id)).map((one) => one.text) }), [title, said, picked])
  const preview = useMemo(() => noteDocument(note, draft, pictureOf(store, note)), [store, note, draft])
  const create = async () => {
    if (!surface || state.busy) return
    setState({ busy: true })
    try {
      // an answer that was lost on the last try: it may be there
      const there = await documentOfNote(store, note.entityId)
      if (there) { onMade(there); return }
      const { cellId, sourceId, operations } = noteDocumentOps(store, note, draft, surface)
      const outcome = await store.submit({ editId: `note-document:${note.entityId}`, label: t('aiworkspace.documents.fromNote.action'), operations })
      if (outcome.status === 'accepted' || outcome.status === 'saved_locally') { onMade(sourceId, cellId); return }
      setState({ busy: false, problem: reasonOf(outcome) })
    } catch (error) {
      setState({ busy: false, problem: describeError(error) })
    }
  }
  const root = useWorkspaceRoot()
  return createPortal(
    <Modal label={t('aiworkspace.documents.fromNote.action')} testId="aiws-note-document" className="aiws-note-document" onClose={onClose}>
      <b>{t('aiworkspace.documents.fromNote.action')}</b>
      <div className="aiws-muted">{t('aiworkspace.documents.fromNote.keeps')}</div>
      <label className="aiws-note-document-field">{t('aiworkspace.documents.fromNote.title')}
        <input autoFocus maxLength={80} value={title} data-testid="aiws-note-document-title" onChange={(event) => setTitle(event.target.value)} />
      </label>
      {said.length > 0 && <fieldset className="aiws-note-document-said">
        <legend>{t('aiworkspace.documents.fromNote.pick')}</legend>
        {said.map((one) => <label key={one.id}>
          <input type="checkbox" checked={picked.has(one.id)} data-testid={`aiws-note-document-pick-${one.id}`} onChange={(event) => setPicked((before) => { const next = new Set(before); if (event.target.checked) next.add(one.id); else next.delete(one.id); return next })} />
          <span><b>{one.from}</b> {one.text}</span>
        </label>)}
      </fieldset>}
      <label className="aiws-note-document-field">{t('aiworkspace.documents.fromNote.canvas')}
        <select value={surfaceId} data-testid="aiws-note-document-canvas" onChange={(event) => setSurfaceId(event.target.value)}>
          {canvases.map((one) => <option key={one.entity_id} value={one.entity_id}>{entryLabel(one)}</option>)}
        </select>
      </label>
      <div className="aiws-note-document-preview" role="region" aria-label={t('aiworkspace.documents.fromNote.preview')} data-testid="aiws-note-document-preview" inert><StaticDocument ast={preview} renderEmbed={() => null} /></div>
      {state.problem && <div className="aiws-error" role="alert" data-testid="aiws-note-document-problem">{t('aiworkspace.documents.fromNote.failed', { reason: state.problem })}</div>}
      <div className="aiws-dialog-actions">
        <button type="button" className="is-primary" disabled={!surface || state.busy || readOnly} data-testid="aiws-note-document-create" onClick={() => void create()}>{t('aiworkspace.documents.fromNote.create')}</button>
        <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      </div>
    </Modal>, root)
}

function reasonOf(outcome: CommitOutcome): string {
  const refused = outcome as { code?: string; errors?: { data?: unknown }[]; status: string }
  return errorCodeText(refused.code, refused.errors?.[0]?.data as Record<string, unknown> | undefined) ?? refused.code ?? refused.status
}
