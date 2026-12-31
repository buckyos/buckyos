/* "Turn into a document" for a flow page of text and pictures: what goes in and in which order, what stays with the
 * page, where the document goes, how it will read. The page itself stays as it is. */

import { useCallback, useContext, useMemo, useState } from 'react'
import { LIMITS } from '@office/richtext'
import { describeError } from '../../api/session'
import type { EntityEnvelope } from '../../api/types'
import { StaticDocument } from '../../richtext/RichTextEditor'
import { useDirectReadOnly, useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { accepted } from '../canvas/surfaceManage'
import { useAcl } from '../permissions/aclData'
import { Modal } from '../shell/dialogs'
import { ShellContext } from '../shell/shellContext'
import { entryLabel, inNavigation, isListed } from '../surfaces/tree'
import { canvasesFor } from './fromNote'
import { pageDocument, pageDocumentOps, pageExcess, pageObstacles, readPage } from './fromPage'
import { reasonOf } from './outcome'

const NEW = 'new'

export function PageDocumentDialog({ page, onClose, onMade }: { page: EntityEnvelope; onClose: () => void; onMade: (cellId: string) => void }) {
  const { t, list } = useAiwsText()
  const store = useStore()
  const shell = useContext(ShellContext)
  const { api } = useAcl()
  const label = t('aiworkspace.documents.fromPage.action').replace(/…$/, '')
  const read = useLoad(useCallback(async () => {
    const obstacles = pageObstacles(store, page, (await api.all()).entries)
    const mergeable = !obstacles.hidden && !obstacles.permissions && obstacles.others.length === 0
    return { obstacles, contents: mergeable ? await readPage(store, page) : null }
  }, [store, page, api]))
  const canvases = canvasesFor(store).filter((surface) => surface.entity_id !== page.entity_id)
  const canCreate = store.session.info().capabilities.includes('structure')
  const [title, setTitle] = useState(() => entryLabel(page))
  const [surfaceId, setSurfaceId] = useState(() => {
    const free = canvases.filter((surface) => surface.layout?.mode === 'free' && inNavigation(store, surface))
    return (free.find((surface) => surface.entity_id === shell?.activeSurface?.entity_id) ?? free[0])?.entity_id ?? (canCreate ? NEW : canvases[0]?.entity_id ?? '')
  })
  const [unlist, setUnlist] = useState(false)
  const [state, setState] = useState<{ busy: boolean; problem?: string }>({ busy: false })
  const readOnly = useDirectReadOnly()
  const contents = read.data?.contents ?? null
  const preview = useMemo(() => (contents ? pageDocument(page, contents, title.trim()) : null), [page, contents, title])
  const excess = useMemo(() => (preview ? pageExcess(preview) : null), [preview])
  const empty = contents?.parts.length === 0
  const surface = canvases.find((one) => one.entity_id === surfaceId) ?? null
  const create = async () => {
    if (!contents || state.busy) return
    setState({ busy: true })
    try {
      // what was written on the page since this dialog opened goes in too
      const { cellId, operations } = await pageDocumentOps(store, { page, contents: await readPage(store, page), title: title.trim(), surface, canvasName: t('aiworkspace.documents.fromPage.newCanvasName'), unlist })
      const outcome = await store.submit({ editId: `page-document:${cellId}`, label, operations })
      if (accepted(outcome)) { onMade(cellId); return }
      setState({ busy: false, problem: reasonOf(outcome) })
    } catch (error) {
      setState({ busy: false, problem: describeError(error) })
    }
  }
  const obstacles = read.data?.obstacles
  const stays = contents ? [
    ...(contents.comments ? [['comments', t('aiworkspace.documents.fromPage.comments', { count: contents.comments })]] : []),
    ...(contents.incoming ? [['incoming', t('aiworkspace.documents.fromPage.incoming', { count: contents.incoming })]] : []),
    ...(contents.shared ? [['shared', t('aiworkspace.documents.fromPage.shared', { count: contents.shared })]] : []),
    ...(contents.lost.links ? [['links', t('aiworkspace.documents.fromPage.lostLinks', { count: contents.lost.links })]] : []),
    ...(contents.lost.embeds ? [['embeds', t('aiworkspace.documents.fromPage.lostEmbeds', { count: contents.lost.embeds })]] : []),
  ] : []
  return (
    <Modal label={label} testId="aiws-page-document" className="aiws-note-document" onClose={onClose}>
      <b>{label}</b>
      {read.error ? <div className="aiws-error" role="alert">{read.error}</div>
        : !read.data ? <div className="aiws-muted">{t('aiworkspace.documents.fromPage.reading')}</div>
        : !contents || empty ? (
          <div data-testid="aiws-page-document-refused">
            <div>{t(empty ? 'aiworkspace.documents.fromPage.empty' : 'aiworkspace.documents.fromPage.refused')}</div>
            {!empty && obstacles && <ul className="aiws-import-notes">
              {obstacles.others.length > 0 && <li data-kind="others">{t('aiworkspace.documents.fromPage.others', { names: list(obstacles.others.slice(0, 5)), count: obstacles.others.length })}</li>}
              {obstacles.permissions && <li data-kind="permissions">{t('aiworkspace.documents.fromPage.permissions')}</li>}
              {obstacles.hidden && <li data-kind="hidden">{t('aiworkspace.documents.fromPage.hidden')}</li>}
            </ul>}
          </div>
        ) : (
          <>
            <div className="aiws-muted">{t('aiworkspace.documents.fromPage.keeps')}</div>
            <label className="aiws-note-document-field">{t('aiworkspace.documents.fromNote.title')}
              <input autoFocus maxLength={80} value={title} data-testid="aiws-page-document-title" onChange={(event) => setTitle(event.target.value)} />
            </label>
            <label className="aiws-note-document-field">{t('aiworkspace.documents.fromNote.canvas')}
              <select value={surface?.entity_id ?? NEW} data-testid="aiws-page-document-canvas" onChange={(event) => setSurfaceId(event.target.value)}>
                {canvases.map((one) => <option key={one.entity_id} value={one.entity_id}>{entryLabel(one)}</option>)}
                {(canCreate || !surface) && <option value={NEW} disabled={!canCreate}>{t('aiworkspace.documents.fromPage.newCanvas')}</option>}
              </select>
            </label>
            {isListed(page) && page.capabilities.includes('structure') && <label className="aiws-inline-form">
              <input type="checkbox" checked={unlist} data-testid="aiws-page-document-unlist" onChange={(event) => setUnlist(event.target.checked)} />{t('aiworkspace.documents.fromPage.unlist')}
            </label>}
            <div data-testid="aiws-page-document-facts">
              <div>{t('aiworkspace.documents.fromPage.order', { pictures: contents.pictures, headings: contents.headings.length })}</div>
              {stays.length > 0 && <ul className="aiws-import-notes">{stays.map(([kind, text]) => <li key={kind} data-kind={kind}>{text}</li>)}</ul>}
            </div>
            {excess && <div className="aiws-error" role="alert" data-testid="aiws-page-document-too-long">{t('aiworkspace.documents.fromPage.tooLong', { blocks: excess.blocks, maxBlocks: LIMITS.max_blocks, characters: excess.text, maxCharacters: LIMITS.max_text_utf16 })}</div>}
            <div className="aiws-note-document-preview" role="region" aria-label={t('aiworkspace.documents.fromNote.preview')} data-testid="aiws-page-document-preview" inert><StaticDocument ast={preview!} renderEmbed={(ref) => <span className="aiws-chip">{store.outline.get(ref.entity_id)?.title ?? store.outline.get(ref.entity_id)?.name}</span>} /></div>
            {state.problem && <div className="aiws-error" role="alert">{t('aiworkspace.documents.fromNote.failed', { reason: state.problem })}</div>}
          </>
        )}
      <div className="aiws-dialog-actions">
        {contents && !empty && <button type="button" className="is-primary" disabled={state.busy || readOnly || excess !== null || (!surface && !canCreate)} data-testid="aiws-page-document-create" onClick={() => void create()}>{t('aiworkspace.documents.fromNote.create')}</button>}
        <button type="button" autoFocus onClick={onClose}>{t(contents && !empty ? 'aiworkspace.common.cancel' : 'aiworkspace.common.close')}</button>
      </div>
    </Modal>
  )
}
