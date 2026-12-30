import { PanelsTopLeft } from 'lucide-react'
import { STICKY_NOTE_WALL, WALL_CONTROL, WALL_SIZE } from '@controls/stickyNoteWall'
import { solveBox } from '@controls/solve'
import { aiwsT } from '../../../i18n'
import { DataFlow } from '../data/DataFlow'
import type { ContainerDefinition } from '../registry'
import { StickyNoteWall } from './StickyNoteWall'

export const stickyNoteWall: ContainerDefinition = {
  kind: STICKY_NOTE_WALL, version: 1, get title() { return aiwsT('aiworkspace.canvas.wall.title') }, icon: PanelsTopLeft,
  get description() { return aiwsT('aiworkspace.canvas.wall.description') },
  configSchema: { type: 'object' }, children: { accepts: ['note'], containers: false },
  sizing: 'box', catalogGroup: 'layout', defaultSize: WALL_SIZE,
  layout: { direction: 'top_down', algorithm: 'fixed', solve: solveBox },
  Body: StickyNoteWall,
  Flow: props => <DataFlow {...props} />,
  create: args => [{ op: 'entity.create', entity_id: args.cellId, type_id: 'buckyos.container', parent_id: args.parentId,
    order_key: args.orderKey, placement: args.placement,
    payload: { kind: STICKY_NOTE_WALL, layout: { mode: 'free' }, title: args.title || aiwsT('aiworkspace.canvas.wall.title') } }],
  agent: WALL_CONTROL,
}
