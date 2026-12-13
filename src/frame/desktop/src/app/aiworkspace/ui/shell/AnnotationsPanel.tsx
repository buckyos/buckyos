/* Annotations in scope (design §3.7, phase two §8.4): the ones anchored to what is shown or placed
 * under a parent (a Surface's content folder, the selected data). New annotations are allowed with
 * the `comment` capability in edit and view mode alike (D13). */

import { useContext, useEffect, useRef, useState } from 'react'
import type { CapturedAnchor } from '../../anchors/registry'
import { authorLabel, readGuestName } from '../../state/guest'
import { useStore, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { annotationOp } from '../creators'
import { anchorStatus, annotationLabel, revealAnnotation } from '../annotationInfo'
import { Discussion, type PlaceNote } from '../notes/Discussion'
import { Composer, MessageInput } from '../notes/Composer'
import { ExistingNotes } from '../notes/Targets'
import { Signature } from '../notes/Card'
import { who, type NotePost, type StartNote } from '../notes/model'
import { ShellContext } from './shellContext'

/** A note being written before it is placed (view mode, a phone): `save` places it with this text. */
export interface NoteDraft { save: (post: NotePost) => Promise<boolean>; start?: StartNote; cancel: () => void }

export function AnnotationsPanel({ parentId, draft, onDraftDone, noteDraft, place, existing }: { existing?: { pick: (id: string) => void; cancel: () => void; structure: boolean }; place?: PlaceNote; parentId: string | null; draft?: CapturedAnchor | null; onDraftDone?: () => void; noteDraft?: NoteDraft | null }) {
  const store = useStore()
  const { t } = useAiwsText()
  const { annotations: all, annotate, activeAnnotation, setActiveAnnotation, draft: uiDraft, clearDraft, annotationFilter, showAnnotations } = useWorkspaceUi() as ReturnType<typeof useWorkspaceUi> & { draft?: CapturedAnchor | null; clearDraft?: () => void }
  const [body, setBody] = useState('')
  const guest = useContext(ShellContext)?.identity.guest ?? false
  const pending = draft ?? uiDraft ?? null
  const done = onDraftDone ?? clearDraft ?? (() => undefined)
  const selected = useRef<HTMLDivElement>(null)
  const found = all.some(mark => mark.entityId === activeAnnotation)
  useEffect(() => { selected.current?.scrollIntoView({ block: 'center' }) }, [activeAnnotation, found])
  const target = parentId ?? 'data'
  if (existing) return <ExistingNotes {...existing} />
  if (noteDraft) return <Composer post={noteDraft.save} cancel={noteDraft.cancel} about={noteDraft.start?.about} start={!!noteDraft.start} />
  if (annotationFilter && !pending) return <Discussion key={annotationFilter} id={annotationFilter} place={place} />
  const annotations = all.filter((n) => store.outline.get(n.payload.target?.entity_id ?? '')?.type_id !== 'buckyos.annotation')
  return (
    <div className="aiws-annotations" data-testid="aiws-annotations">
      <div className="aiws-panel-title">{t('aiworkspace.shell.side.annotations')} <span className="aiws-muted">{annotations.length}</span></div>
      {pending && (
        <form className="aiws-annotation-draft" onSubmit={(event) => {
          event.preventDefault()
          if (body.trim() === '') return
          void store.submit({ editId: `annotation:new`, label: t('aiworkspace.shell.annotations.editLabel', { target: pending.label }), mine: body, hasMine: true, operations: [annotationOp(store.core, store.outline.childrenOf(target), target, pending, body.trim(), guest ? readGuestName() : undefined)] })
            .then((outcome) => { if (outcome.status === 'accepted' || outcome.status === 'saved_locally') { setBody(''); done() } })
        }}>
          <div data-testid="aiws-annotation-draft-target">{t('aiworkspace.shell.annotations.target', { target: pending.label })}</div>
          {pending.context?.quote && pending.range && <div className="aiws-annotation-quote">{pending.context.quote.exact}</div>}
          <MessageInput label={t('aiworkspace.shell.annotations.body')} value={body} onChange={setBody} focus />
          <button type="submit" data-testid="aiws-annotation-save">{t('aiworkspace.shell.annotations.save')}</button>
          <button type="button" onClick={() => { setBody(''); done() }}>{t('aiworkspace.common.cancel')}</button>
        </form>
      )}
      {annotations.length === 0 && !pending && (
        <div className="aiws-muted">{annotate ? t('aiworkspace.shell.annotations.emptyHint') : t('aiworkspace.shell.annotations.empty')}</div>
      )}
      {activeAnnotation && !found && <div role="status" className="aiws-muted">{t('aiworkspace.shell.workspace.targetGone')}</div>}
      {annotations.map((mark) => {
        const capabilities = mark.envelope.capabilities
        const quote = mark.payload.context?.quote?.exact
        const free = !mark.payload.target
        return (
          <div
            ref={mark.entityId === activeAnnotation ? selected : undefined}
            key={mark.entityId}
            className={`aiws-annotation${mark.entityId === activeAnnotation ? ' is-active' : ''}`}
            data-testid="aiws-annotation"
            data-annotation-id={mark.entityId}
            data-anchor-state={mark.anchor?.state}
            data-anchor-level={mark.anchor?.level}
            style={{ background: typeof mark.payload.style?.color === 'string' ? mark.payload.style.color : undefined }}
            onClick={() => { setActiveAnnotation(mark.entityId); revealAnnotation(mark.entityId) }}
          >
            <Signature note={mark} />
            <div className="aiws-annotation-body">{mark.payload.body}</div>
            {quote && mark.payload.range && mark.anchor?.level !== 'range' && <div className="aiws-annotation-quote" title={t('aiworkspace.shell.annotations.quote')}>{quote}</div>}
            <div className="aiws-annotation-meta">
              <span>{free ? t('aiworkspace.shell.annotations.freeNote') : annotationLabel(mark)}</span>
              {!free && mark.anchor && <span data-testid="aiws-anchor-state">{anchorStatus(mark.anchor)}</span>}
              {authorLabel(mark.payload) && <span data-testid="aiws-annotation-author">{authorLabel(mark.payload)}</span>}
              {mark.payload.kind === 'note' && !mark.payload.range && mark.payload.target?.selector?.kind !== 'table_cell' &&
                <button className="aiws-link" type="button" onClick={(e) => { e.stopPropagation(); showAnnotations(mark.entityId) }}>{t('aiworkspace.blocks.note.details')}</button>}
              {((who(mark) === store.session.principal && capabilities.includes('comment')) || capabilities.includes('manage')) && (
                <button type="button" className="aiws-link" onClick={(event) => {
                  event.stopPropagation()
                  void store.submit({ editId: `entity:${mark.entityId}`, label: t('aiworkspace.shell.annotations.deleteLabel'), operations: [{ op: 'entity.delete', entity_id: mark.entityId, expect: { rev: mark.envelope.life_rev } }] })
                }}>{t('aiworkspace.common.delete')}</button>
              )}
            </div>
          </div>
        )
      })}
    </div>
  )
}
