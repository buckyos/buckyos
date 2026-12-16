import { wallGrid, wallPin, wallSlots, WALL_NOTE_SIZE } from '@controls/stickyNoteWall'
import type { EntityEnvelope, Operation } from '../../../api/types'
import { aiwsT } from '../../../i18n'
import type { WorkspaceStore } from '../../../state/store'
import { siblingKey } from '../../notes/placement'

export function movable(cell: EntityEnvelope) {
  return !cell.locked && cell.struct_rev !== undefined && cell.capabilities.includes('structure')
}

export function pinOp(store: WorkspaceStore, cell: EntityEnvelope, width: number, point: { x: number; y: number }): Operation {
  const parent = cell.parent_id!
  const slot_hint = cell.slot ?? cell.placement?.slot_hint
  const placement = { ...WALL_NOTE_SIZE, ...wallGrid(width).anchor(point.x, point.y), ...(slot_hint ? { slot_hint } : {}) }
  return {
    ...(cell.slot ? { op: 'tree.move', new_parent_id: parent, slot: null } : { op: 'tree.place' }),
    entity_id: cell.entity_id, order_key: siblingKey(store, parent), placement, expect: { rev: cell.struct_rev },
  }
}

export function restoreOps(store: WorkspaceStore, wall: string, cells: EntityEnvelope[], width: number) {
  const ids = new Set(cells.map(c => c.entity_id))
  const take = wallSlots(store.outline.childrenOf(wall).filter(c => !ids.has(c.entity_id)), width)
  return cells.filter(c => wallPin(c.placement)).map(c => ({
    op: 'tree.move', entity_id: c.entity_id, new_parent_id: wall, order_key: c.order_key,
    placement: { x: 'auto', y: 'auto', ...WALL_NOTE_SIZE }, slot: take(c.placement?.slot_hint), expect: { rev: c.struct_rev },
  }))
}

export async function commitWall(store: WorkspaceStore, wall: string, label: string, build: () => Operation[]) {
  for (let attempt = 0; attempt < 4; attempt++) {
    const operations = build()
    if (!operations.length) return false
    const result = await store.submit({ editId: 'wall:' + wall, label, operations })
    if (result.status === 'accepted' || result.status === 'saved_locally') return true
    if (result.status !== 'rejected' && result.status !== 'conflict') return false
    await store.outline.reload().catch(() => undefined)
    if (result.code !== 'SLOT_CONFLICT' && result.sub_code !== 'SLOT_CONFLICT') break
  }
  store.notify('error', aiwsT('aiworkspace.canvas.wall.conflict'))
  return false
}
