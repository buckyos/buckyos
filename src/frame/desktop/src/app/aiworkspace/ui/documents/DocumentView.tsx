/* A document opened over the canvas (or the data mode), which stays as it is underneath: a comfortable column of text
 * with its format tools, undo, comments and save state in sight, and the way back. On a phone it is the full-screen
 * editor of ui/phone/ExpandView.tsx. */

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { ArrowLeft, Ellipsis, MessageSquareText, PanelsTopLeft } from 'lucide-react'
import type { EditorView } from 'prosemirror-view'
import type { EntityEnvelope } from '../../api/types'
import { EDIT_STATE_LABEL } from '../../state/edits'
import { useEdit, useEntity, useOutlineVersion, useStore, useWorkspaceUi, useWriteAccess, WorkspaceUiContext, type WorkspaceUi } from '../../state/hooks'
import type { CapturedAnchor } from '../../anchors/registry'
import { useAiwsText } from '../../useAiwsText'
import { EditorToolbarContext, requestIntent, ToolbarSink } from '../blocks/editorToolbar'
import { HistoryButtons } from '../canvas/ObjectToolbar'
import { ToolItem } from '../canvas/tools'
import { ExpandView } from '../phone/ExpandView'
import { usePhoneRow } from '../phone/titleRow'
import { AnnotationsPanel } from '../shell/AnnotationsPanel'
import { MenuButton, useOverlayMounted, type MenuItem } from '../shell/popover'
import { useShell } from '../shell/shellContext'
import { StatusDock } from '../shell/StatusSummary'
import { DocumentText } from './DocumentText'
import { copyDocumentLink, documentLink, placesOf } from './documentLink'
import { readableSource } from './preview'
import { caretBlock, documentKey, useDocumentTitle } from './useDocument'
import './documents.css'

export interface OpenedDocument { id: string; cellId: string | null; at: string | null }

export function DocumentView({ opened, onBack }: { opened: OpenedDocument; onBack: () => void }) {
  const source = useEntity(opened.id)
  const shell = useShell()
  if (!readableSource(source)) return <DocumentGone onBack={onBack} />
  return shell.phone ? <PhoneDocument opened={opened} source={source} onBack={onBack} /> : <DocumentPage opened={opened} source={source} onBack={onBack} />
}

/** Deleted while it was open, or the right to read it was taken back: its words go at once. */
function DocumentGone({ onBack }: { onBack: () => void }) {
  const { t } = useAiwsText()
  const { phone } = useShell()
  useOverlayMounted(true)
  const row = usePhoneRow(phone ? { title: t('aiworkspace.documents.untitled'), back: onBack, cover: true } : null, { label: '', testId: 'aiws-doc-menu' })
  return (
    <div className="aiws-doc-view" role="dialog" aria-modal="true" aria-label={t('aiworkspace.documents.gone')} data-testid="aiws-doc-view" data-gone="true"
      onKeyDown={(event) => { if (event.key === 'Escape' && !event.defaultPrevented) { event.stopPropagation(); onBack() } }}>
      {row}
      <div className="aiws-doc-gone">
        <p role="alert">{t('aiworkspace.documents.gone')}</p>
        <button type="button" autoFocus data-testid="aiws-doc-back" onClick={onBack}>{t('aiworkspace.documents.back')}</button>
      </div>
    </div>
  )
}

/** What can be done with an opened document besides writing in it. */
function useDocumentMenu(opened: OpenedDocument, viewRef: React.RefObject<EditorView | null>) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  useOutlineVersion()
  const places = placesOf(store, opened.id)
  const here = places.find(({ cell }) => cell.entity_id === opened.cellId) ?? places[0]
  const nameOf = (surface: EntityEnvelope) => surface.title ?? surface.name ?? surface.entity_id
  const goTo: MenuItem[] = places.map(({ cell, surface }) => ({
    id: `go-${cell.entity_id}`, testId: `aiws-doc-go-${cell.entity_id}`, label: t('aiworkspace.documents.goTo', { name: nameOf(surface) }), run: () => ui.openEntity(cell.entity_id),
  }))
  const items = (): MenuItem[] => [
    ...goTo,
    ...(here ? [
      { id: 'copy-link', testId: 'aiws-doc-copy-link', label: t('aiworkspace.documents.copyLink'), run: () => copyDocumentLink(store, documentLink(store, here.cell, here.surface)) },
      { id: 'copy-place', testId: 'aiws-doc-copy-place', label: t('aiworkspace.documents.copyPlaceLink'), run: () => copyDocumentLink(store, documentLink(store, here.cell, here.surface, caretBlock(viewRef.current))) },
    ] : []),
  ]
  return { places, goTo, items, nameOf }
}

function PhoneDocument({ opened, source, onBack }: { opened: OpenedDocument; source: EntityEnvelope; onBack: () => void }) {
  const viewRef = useRef<EditorView | null>(null)
  const { items } = useDocumentMenu(opened, viewRef)
  return <ExpandView target={{ cellId: opened.cellId ?? '', sourceId: source.entity_id }} at={opened.at} viewRef={viewRef} onClose={onBack} menu={items} />
}

/** The editor publishes its tools whenever it renders: only this row follows them. */
function DocumentTools({ sink, editable }: { sink: ToolbarSink; editable: boolean }) {
  const { t } = useAiwsText()
  useSyncExternalStore(sink.subscribe, sink.snapshot)
  const tools = sink.items()
  return (
    <div className="aiws-doc-tools" role="toolbar" aria-label={t('aiworkspace.documents.tools')} data-testid="aiws-doc-tools" hidden={!editable && tools.length === 0}>
      {editable && <><HistoryButtons size={18} testId="aiws-doc" /><span className="aiws-toolbar-sep" /></>}
      {tools.map((item) => <ToolItem key={item.id} item={item} />)}
    </div>
  )
}

function DocumentPage({ opened, source, onBack }: { opened: OpenedDocument; source: EntityEnvelope; onBack: () => void }) {
  const { t } = useAiwsText()
  const ui = useWorkspaceUi() as WorkspaceUi & { draft?: CapturedAnchor | null }
  const id = source.entity_id
  const page = useRef<HTMLDivElement>(null)
  const viewRef = useRef<EditorView | null>(null)
  const [sink] = useState(() => new ToolbarSink())
  const [comments, setComments] = useState(false)
  const [missing, setMissing] = useState(false)
  const access = useWriteAccess(source)
  const edit = useEdit(`rt:${id}`)
  const cell = useEntity(opened.cellId ?? '')
  const title = useDocumentTitle(cell, source, viewRef)
  const { places, goTo, items, nameOf } = useDocumentMenu(opened, viewRef)
  const elsewhere = places.filter(({ cell }) => cell.entity_id !== opened.cellId)
  useOverlayMounted(true)
  const store = useStore()
  // keys pressed before the text has the focus are not lost, and Tab starts here
  useEffect(() => { if (!page.current?.contains(document.activeElement)) page.current?.focus({ preventScroll: true }) }, [])
  const own = useMemo(() => {
    const ids = new Set([id])
    for (const mark of ui.annotations) if (mark.payload.target?.entity_id === id) ids.add(mark.entityId)
    return ui.annotations.filter((mark) => ids.has(mark.payload.target?.entity_id ?? '') || ids.has(mark.entityId))
  }, [ui.annotations, id])
  const inner = useMemo(() => ({ ...ui, annotations: own }), [ui, own])
  const threads = own.filter((mark) => mark.payload.target?.entity_id === id).length
  const commenting = comments || Boolean(ui.draft)
  const onMissing = useCallback(() => setMissing(true), [])
  return (
    <WorkspaceUiContext.Provider value={inner}>
      <div ref={page} className="aiws-doc-view" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} data-testid="aiws-doc-view" data-source-id={id} data-editable={access.editable} inert={Boolean(ui.annotationFilter)}
        onKeyDown={(event) => {
          if (event.defaultPrevented || event.nativeEvent.isComposing) return
          if (event.key === 'Escape') { event.stopPropagation(); onBack(); return }
          if (event.target !== event.currentTarget || !access.editable || event.key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey) return
          event.preventDefault()
          requestIntent(store, documentKey(id), `type:${event.key}`)
        }}>
        <header className="aiws-doc-head">
          <button type="button" className="aiws-tool aiws-doc-back" data-testid="aiws-doc-back" title={t('aiworkspace.documents.back')} onClick={onBack}><ArrowLeft size={18} aria-hidden="true" />{t('aiworkspace.documents.back')}</button>
          <h1 className="aiws-doc-name" data-testid="aiws-doc-name" title={title}>{title}</h1>
          <span className="aiws-doc-saved" data-testid="aiws-doc-saved" data-state={access.editable ? edit?.state ?? 'committed' : 'read-only'} role="status">
            {access.editable ? EDIT_STATE_LABEL[edit?.state ?? 'committed'] : t('aiworkspace.documents.readOnly')}
          </span>
          {elsewhere.length > 0 && (
            <MenuButton items={goTo} label={t('aiworkspace.documents.places')} title={places.map(({ surface }) => nameOf(surface)).join('\n')} testId="aiws-doc-places" align="end">
              <PanelsTopLeft size={18} aria-hidden="true" />{t('aiworkspace.documents.alsoOn', { count: elsewhere.length })}
            </MenuButton>
          )}
          <button type="button" className="aiws-tool" data-testid="aiws-doc-comments" aria-pressed={commenting} title={t('aiworkspace.documents.comments')} aria-label={t('aiworkspace.documents.comments')} onClick={() => setComments(!commenting)}>
            <MessageSquareText size={18} aria-hidden="true" />{threads > 0 && <span data-testid="aiws-doc-comment-count">{threads}</span>}
          </button>
          {items().length > 0 && <MenuButton items={items} label={t('aiworkspace.canvas.near.more')} title={t('aiworkspace.canvas.near.more')} testId="aiws-doc-more" menuTestId="aiws-doc-menu" align="end"><Ellipsis size={18} aria-hidden="true" /></MenuButton>}
        </header>
        <DocumentTools sink={sink} editable={access.editable} />
        {missing && <div className="aiws-doc-notice" role="status" data-testid="aiws-doc-missing">{t('aiworkspace.documents.placeGone')}</div>}
        <div className="aiws-doc-body">
          <EditorToolbarContext.Provider value={sink}>
            <DocumentText key={`${id}:${opened.at ?? ''}`} source={source} viewRef={viewRef} at={opened.at} focus onExit={onBack} onMissing={onMissing} />
          </EditorToolbarContext.Provider>
          {commenting && (
            <aside className="aiws-doc-comments" aria-label={t('aiworkspace.documents.comments')} data-testid="aiws-doc-comments-panel">
              <AnnotationsPanel parentId={source.parent_id ?? null} />
            </aside>
          )}
        </div>
        <StatusDock document />
      </div>
    </WorkspaceUiContext.Provider>
  )
}
