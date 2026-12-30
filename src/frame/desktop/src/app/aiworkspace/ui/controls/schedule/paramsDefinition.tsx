import { ListFilter } from 'lucide-react'
import { PARAMS_CONTROL } from '@controls/params'
import { solveBox } from '@controls/solve'
import { aiwsT } from '../../../i18n'
import type { ContainerDefinition } from '../registry'
import { DataFlow } from '../data/DataFlow'
import { ParamBody } from './SurfaceParams'

export const paramsControl: ContainerDefinition = {
  kind: 'params', version: 1, get title() { return aiwsT('aiworkspace.ext.template.params') }, icon: ListFilter,
  get description() { return aiwsT('aiworkspace.ext.params.description') },
  configSchema: { type: 'object' }, children: { accepts: [], containers: false }, sizing: 'box', defaultSize: { w: 560, h: 60 },
  layout: { direction: 'bottom_up', algorithm: 'fixed', solve: solveBox },
  Body: ParamBody,
  Flow: ({ containerId, mode }) => <DataFlow containerId={containerId} mode={mode} height={60} />,
  create: args => [{ op: 'entity.create', entity_id: args.cellId, type_id: 'buckyos.container', parent_id: args.parentId, order_key: args.orderKey,
    placement: { x: Math.round(args.placement.x), y: Math.round(args.placement.y), w: Math.round(args.placement.w), h: Math.round(args.placement.h) },
    payload: { kind: 'params', layout: { mode: 'data' }, title: args.title || aiwsT('aiworkspace.ext.template.params') } }],
  agent: PARAMS_CONTROL,
}
