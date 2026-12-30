/* "展开" on a phone (UI 框架 PRD §6.4, §7.1): the data a Block of a free canvas shows, full screen, in its standard
 * editor — the same one as its data mode tab: the table editor (records as cards, the record form), the directory
 * editor, the rich text editor (its format tools over the keyboard), the record form. It has no bar of its own: it covers
 * the system's title row (mobile-app-frame TODO T4.2) with the object's name over the canvas's, Back to the canvas and
 * the Block's menu in "more". The editor gets the whole height below that row. Writing follows the data's
 * rights and the window's read-only state (Q12): the canvas stays in view mode, and shows the changes when it is back. */

import { useCallback, useEffect, useRef, useState, type RefObject } from 'react'
import type { EditorView } from 'prosemirror-view'
import { useDirectReadOnly, useOutlineVersion, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useBlockContext } from '../blocks/useBlockContext'
import { RecordCell } from '../blocks/editors'
import { DocumentText } from '../documents/DocumentText'
import { useDocumentTitle } from '../documents/useDocument'
import { DirectoryEditor } from '../directory/DirectoryEditor'
import { useOverlayMounted, type MenuItem } from '../shell/popover'
import { useShell } from '../shell/shellContext'
import { StatusDock } from '../shell/StatusSummary'
import { entryLabel } from '../surfaces/tree'
import { StandardTableEditor } from '../table/StandardTableEditor'
import { FormatBar, FormatScope } from './FormatBar'
import { usePhoneRow } from './titleRow'
import './phone.css'

export interface ExpandTarget { cellId: string; sourceId: string }

export function FullscreenData({ target }: { target: ExpandTarget }) {
  const { context, resolution, error } = useBlockContext({ cellId: target.cellId, mode: 'edit', view: 'canvas' })
  const { t } = useAiwsText()
  if (error) return <div className="aiws-error">{error}</div>
  if (!context) return null
  const { source, payload, readOnlyReason } = context
  if (!resolution?.ok || !source || source.entity_id !== target.sourceId) return <div className="aiws-muted">{t('aiworkspace.blocks.readOnly.dataUnavailable')}</div>
  if (source.type_id === 'buckyos.dir') return <DirectoryEditor key={source.entity_id} entityId={source.entity_id} size="full" readOnlyReason={readOnlyReason} cellId={target.cellId} payload={payload} />
  const saved = context.cell.placement?.viewport || payload.filter || payload.fields || payload.sorts || payload.config || payload.bindings || payload.tree !== undefined || payload.row_order || payload.group
  return <StandardTableEditor cellId={saved ? target.cellId : undefined} sourceId={source.entity_id} source={source} size="fullscreen" readOnly={!!readOnlyReason || Boolean(source.source)} readOnlyReason={readOnlyReason} />
}

export function ExpandView({ target, onClose, menu, at, viewRef }: {
  target: ExpandTarget; onClose: () => void; menu: () => MenuItem[]
  /** A document: the paragraph to show, and its editor for the menu. */
  at?: string | null
  viewRef?: RefObject<EditorView | null>
}) {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  useOutlineVersion()
  useOverlayMounted(true)
  const readOnly = useDirectReadOnly()
  const [missing, setMissing] = useState(false)
  const onMissing = useCallback(() => setMissing(true), [])
  const source = store.outline.get(target.sourceId)
  const cell = store.outline.get(target.cellId)
  const own = useRef<EditorView | null>(null)
  const editor = viewRef ?? own
  const words = useDocumentTitle(cell, source, editor)
  const name = source?.type_id === 'buckyos.richtext' ? words : source?.title ?? source?.name ?? cell?.title ?? t('aiworkspace.phone.untitled')
  // the data went away (deleted elsewhere): back to the canvas
  const gone = !source || source.deleted
  useEffect(() => { if (gone) onClose() }, [gone, onClose])
  const row = usePhoneRow(gone ? null : { title: name, subtitle: shell.activeSurface ? entryLabel(shell.activeSurface) : null, back: onClose, menu, cover: true },
    { label: t('aiworkspace.canvas.near.more'), testId: 'aiws-context-menu' })
  if (gone) return null
  let content
  switch (source.type_id) {
    case 'buckyos.table-source': case 'buckyos.dir': content = <FullscreenData target={target} />; break
    case 'buckyos.richtext': content = <FormatScope id={`expand:${source.entity_id}`}><DocumentText source={source} viewRef={editor} at={at} focus={false} onExit={onClose} onMissing={onMissing} /></FormatScope>; break
    case 'buckyos.record': content = <div className="aiws-phone-expand-text"><RecordCell entityId={source.entity_id} entity={source} readOnly={readOnly} /></div>; break
    default: content = <div className="aiws-muted aiws-phone-expand-none">{t('aiworkspace.phone.noEditor')}</div>
  }
  return (
    <div className="aiws-phone-expand" role="dialog" aria-modal="true" aria-label={t('aiworkspace.phone.expanded', { name })} data-testid="aiws-phone-expand" data-source-id={source.entity_id} data-type={source.type_id}
      onPointerDown={(event) => event.stopPropagation()} onKeyDown={(event) => { if (event.key === 'Escape' && !event.defaultPrevented) { event.stopPropagation(); onClose() } }}>
      {row}
      {missing && <div className="aiws-doc-notice" role="status" data-testid="aiws-doc-missing">{t('aiworkspace.documents.placeGone')}</div>}
      <div className="aiws-phone-expand-body">{content}</div>
      <FormatBar />
      <StatusDock document />
    </div>
  )
}
