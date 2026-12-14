import type { Json } from '../../api/types'
import { useEntity } from '../../state/hooks'
import { useSurfaceConfig } from '../canvas/surfaceManage'
import { useBlockContext } from '../blocks/useBlockContext'
import { readable } from '../canvas/reading'
import { ContextHtml } from './HtmlBlockHost'

type Action = { instance: { entity_id: string }; source: { entity_id: string }; record_id?: string }

export function ContextAction({ surface, kind, source, record, date, note }: {
  surface: string; kind: 'record' | 'calendar' | 'discussion'; source: string; record?: string; date?: string; note?: string
}) {
  const { config } = useSurfaceConfig(surface)
  const action = (config.context_actions as Record<string, Action> | undefined)?.[kind]
  const cell = useEntity(action?.instance?.entity_id ?? '')
  const data = useEntity(source)
  if (!action || action.source?.entity_id !== source || !readable(data) || !readable(cell) || cell.view_type !== 'html' ||
      (action.record_id && action.record_id !== record)) return null
  const context = { kind, source, record: record ?? null, date: date ?? null, note: note ?? null }
  return <Instance key={JSON.stringify(context)} id={cell.entity_id} action={context} />
}

function Instance({ id, action }: { id: string; action: Json }) {
  const { context, resolution } = useBlockContext({ cellId: id, mode: 'view', view: 'canvas' })
  const source = (action as { source: string }).source
  if (!resolution?.ok || !context?.documentDefinition?.trusted ||
      !Object.values(context.payload.bindings ?? {}).some(ref => ref.entity_id === source)) return null
  return <div className="aiws-context-action" data-testid="aiws-context-action"><ContextHtml context={context} action={action} /></div>
}
