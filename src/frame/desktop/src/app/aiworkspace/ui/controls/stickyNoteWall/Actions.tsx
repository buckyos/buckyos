import { LocateFixed, Pin, PinOff, Trash2 } from 'lucide-react'
import { wallLayout, wallPin } from '@controls/stickyNoteWall'
import type { EntityEnvelope } from '../../../api/types'
import { useReadOnlyReason, useStore, useWorkspaceUi, type AnnotationMark } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { who } from '../../notes/model'
import { siblingKey, writableWall } from '../../notes/placement'
import { commitWall, movable, pinOp, restoreOps } from './moves'

export function WallActions({ note, cell, surface, width, locate }: {
  note: AnnotationMark; cell: EntityEnvelope; surface: EntityEnvelope; width: number; locate(): void
}) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  const readOnly = useReadOnlyReason()
  const wall = cell.parent_id!
  const canMove = !readOnly && movable(cell) && writableWall(store, wall, surface.entity_id)
  const pinned = !!wallPin(cell.placement)
  const pin = t(pinned ? 'aiworkspace.canvas.wall.restore' : 'aiworkspace.canvas.wall.pin')
  const place = async () => {
    const pos = wallLayout(store.outline.childrenOf(wall), width).nodes.get(cell.entity_id)
    if (pos && await commitWall(store, wall, pin, () => pinned ? restoreOps(store, wall, [cell], width) : [pinOp(store, cell, width, pos)])) locate()
  }
  const remove = async () => {
    const id = surface.entity_id
    if (await commitWall(store, wall, t('aiworkspace.canvas.wall.remove'), () => [{
      op: 'tree.move', entity_id: cell.entity_id, slot: null, new_parent_id: id, order_key: siblingKey(store, id),
      ...(surface.layout?.mode === 'free' ? { placement: { x: 80, y: 80, w: 240, h: 200 } } : {}), expect: { rev: cell.struct_rev },
    }])) ui.showAnnotations(null)
  }
  const copies = ui.entities.filter(e => !e.deleted && e.view_type === 'note' && e.source_id === note.entityId)
  const canDelete = (e: EntityEnvelope) => e.capabilities.includes('delete') && !store.outline.ancestors(e.entity_id).some(id => store.outline.get(id)?.locked)
  const canDeleteThread = note.envelope.capabilities.includes(who(note) === store.session.principal ? 'comment' : 'manage')
  const erase = async (thread: boolean) => {
    const label = t(thread ? 'aiworkspace.canvas.wall.deleteThread' : 'aiworkspace.canvas.wall.deleteCell')
    if ((thread || copies.length <= 1) && !window.confirm(t('aiworkspace.canvas.wall.confirm'))) return
    const all = thread ? [...copies, note.envelope] : [cell]
    if (await commitWall(store, wall, label, () => all.map(e => ({ op: 'entity.delete', entity_id: e.entity_id, expect: { rev: e.life_rev } })))) ui.showAnnotations(null)
  }
  return <>
    <button type="button" data-testid="aiws-wall-locate" onClick={locate}><LocateFixed size={15}/>{t('aiworkspace.directory.album.locate')}</button>
    {canMove && <>
      <button type="button" data-testid="aiws-wall-pin" onClick={() => void place()}>{pinned ? <PinOff size={15}/> : <Pin size={15}/>}{pin}</button>
      <button type="button" data-testid="aiws-wall-remove" onClick={() => void remove()}>{t('aiworkspace.canvas.wall.remove')}</button>
      {canDelete(cell) && <button type="button" data-testid="aiws-wall-delete-cell" onClick={() => void erase(false)}>{t('aiworkspace.canvas.wall.deleteCell')}</button>}
      {canDeleteThread && copies.every(canDelete) && <button type="button" data-testid="aiws-wall-delete-thread" onClick={() => void erase(true)}><Trash2 size={15}/>{t('aiworkspace.canvas.wall.deleteThread')}</button>}
    </>}
  </>
}
