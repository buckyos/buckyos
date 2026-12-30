/* A document as a card on a canvas: what it is called, how it starts, its first picture, and the way in. No editor and
 * no collaboration session: those start with the opened document (./DocumentView.tsx). */

import { useCallback, useEffect, useEffectEvent, useSyncExternalStore } from 'react'
import { Maximize2 } from 'lucide-react'
import type { AssetContent, EntityEnvelope } from '../../api/types'
import { draftsVersion, listDrafts, subscribeDrafts } from '../../richtext/drafts'
import { useEdit, useEntity, useLoad, useStore, useVersion, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { consumeIntent, requestIntent, useIntent } from '../blocks/editorToolbar'
import { useFlowBlock } from '../blocks/flowContext'
import type { RenderContext } from '../blocks/registry'
import { sessionAssetReader } from '../media/previewGrant'
import { useAssetStill } from '../media/rendition'
import { givenTitle, readableSource, summaryOf } from './preview'
import { documentKey, useDocumentPreview } from './useDocument'
import './documents.css'

/** The first of `ids` there is a picture of; none while it is looked for. */
function Cover({ ids }: { ids: string[] }) {
  const store = useStore()
  const id = ids.find((id) => { const entity = store.outline.get(id); return entity?.type_id === 'buckyos.asset-ref' && readableSource(entity) })
  return id ? <CoverPicture id={id} rest={ids.slice(ids.indexOf(id) + 1)} /> : null
}

function CoverPicture({ id, rest }: { id: string; rest: string[] }) {
  const store = useStore()
  const load = useCallback(() => store.readBatched<AssetContent>(id), [store, id])
  const { data, error } = useLoad(load, useVersion(`e:${id}`))
  const lost = Boolean(error) || (data !== undefined && (!data.content.payload.media_type?.startsWith('image/') || data.content.availability === 'missing' || data.content.availability === 'corrupt'))
  const file = data && !lost ? data.content.payload : null
  const still = useAssetStill(sessionAssetReader(store.session), file, file?.file_name ?? '', { width: 320, height: 200 })
  if (lost || (file && still.status !== 'ready' && still.status !== 'loading')) return <Cover ids={rest} />
  return <div className="aiws-doc-cover" data-testid="aiws-doc-cover" data-picture={id} data-print-pending={still.status === 'ready' ? undefined : true}>
    {still.status === 'ready' && <img src={still.url} alt="" draggable={false} />}
  </div>
}

/** What a document is called where it has no room for more (a far canvas, a Block being loaded). */
export function DocumentName({ cell, source }: { cell: EntityEnvelope; source: EntityEnvelope | undefined }) {
  const { t } = useAiwsText()
  const given = givenTitle(cell, source)
  const { preview } = useDocumentPreview(given ? null : source?.entity_id)
  return <>{given || preview?.title || t('aiworkspace.documents.untitled')}</>
}

/** A placeholder knows its Block by the outline alone. */
export function PlacedDocumentName({ cell }: { cell: EntityEnvelope }) {
  return <DocumentName cell={cell} source={useEntity(cell.source_id ?? '')} />
}

export function DocumentCard(context: RenderContext) {
  const { t } = useAiwsText()
  const store = useStore()
  const ui = useWorkspaceUi()
  const { cell, source, mode } = context
  const id = source?.entity_id
  const { preview, loading, error } = useDocumentPreview(id, id !== undefined && ui.openedDocument === id)
  const edit = useEdit(`rt:${id ?? ''}`)
  useSyncExternalStore(subscribeDrafts, draftsVersion)
  if (!id) return null
  const title = givenTitle(cell, source) || preview?.title || ''
  const summary = preview ? summaryOf(preview, title) : ''
  const drafts = mode !== 'print' && listDrafts({ principal: store.session.principal ?? '', workspace_id: store.session.workspaceId, entity_id: id }).length > 0
  const state = edit?.state === 'needs_attention' || drafts ? 'attention' : edit?.state === 'unsaved' || edit?.state === 'saved_locally' ? 'unsent' : null
  const open = ui.openDocument
  return (
    <div className="aiws-doc-card" data-testid={`aiws-doc-card-${cell.entity_id}`} data-print-pending={loading || undefined}>
      {preview && preview.pictures.length > 0 && <Cover ids={preview.pictures} />}
      <div className="aiws-doc-words">
        <div className="aiws-doc-title" data-testid="aiws-doc-title">{title || (!loading && t('aiworkspace.documents.untitled'))}</div>
        {summary && <p className="aiws-doc-summary" data-testid="aiws-doc-summary">{summary}</p>}
        {!summary && !loading && preview?.lines.length === 0 && <p className="aiws-doc-summary is-empty">{t(preview.pictures.length ? 'aiworkspace.documents.onlyPictures' : 'aiworkspace.documents.empty')}</p>}
        {error && <p className="aiws-doc-summary is-empty" role="alert">{error}</p>}
      </div>
      {mode !== 'print' && <div className="aiws-doc-foot">
        {open && <button type="button" className="aiws-doc-open" data-testid={`aiws-doc-open-${cell.entity_id}`} onPointerDown={(event) => { if (event.pointerType !== 'touch') event.stopPropagation() }} onDoubleClick={(event) => event.stopPropagation()}
          onClick={(event) => { event.stopPropagation(); open(id, { cellId: cell.entity_id }) }}><Maximize2 size={14} aria-hidden="true" />{t('aiworkspace.documents.open')}</button>}
        {state && <span className="aiws-chip" data-testid="aiws-doc-state" data-state={state}>{t(state === 'attention' ? 'aiworkspace.documents.needsAttention' : 'aiworkspace.documents.unsent')}</span>}
      </div>}
    </div>
  )
}

/** "Edit" on a card (double click, Enter, typing) opens the document; the card itself has no text to put a caret in.
 * `started`: a card from the start, not a text turned into a card while it was being written. */
export function DocumentCardEditor({ context, started }: { context: RenderContext; started: boolean }) {
  const store = useStore()
  const { openDocument } = useWorkspaceUi()
  const flow = useFlowBlock() !== null
  const { cell, source, deactivateEditor } = context
  const cellId = cell.entity_id
  const sourceId = source?.entity_id
  const intent = useIntent(cellId)
  const open = useEffectEvent(() => {
    if (intent) consumeIntent(store, cellId, intent)
    if (!flow) deactivateEditor()
    if (!sourceId || !openDocument) return
    const typed = intent?.value.startsWith('type:') ? intent.value : null
    if (typed) requestIntent(store, documentKey(sourceId), typed)
    openDocument(sourceId, { cellId })
  })
  // on a page every Block has its editor from the start: there something must ask for it
  useEffect(() => { if (flow ? intent : started) open(); else if (!flow) deactivateEditor() }, [flow, started, intent, deactivateEditor])
  return <DocumentCard {...context} />
}
