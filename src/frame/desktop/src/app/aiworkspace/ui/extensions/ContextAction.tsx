import type { Json } from '../../api/types'
import { useBlockContext } from '../blocks/useBlockContext'
import { ContextHtml } from './HtmlBlockHost'
import { useAction, type Kind } from './useContextAction'

export function ContextAction({ surface, kind, source, record, date, note }: {
  surface: string; kind: Kind; source: string; record?: string; date?: string; note?: string
}) {
  const action = useAction(surface, kind, source, record)
  if (!action) return null
  const context = { kind, source, record: record ?? null, date: date ?? null, note: note ?? null }
  return <Instance key={JSON.stringify(context)} id={action.instance.entity_id} action={context} />
}

function Instance({ id, action }: { id: string; action: Json }) {
  const { context, resolution } = useBlockContext({ cellId: id, mode: 'view', view: 'canvas' })
  const source = (action as { source: string }).source
  if (!resolution?.ok || !context?.documentDefinition?.trusted ||
      !Object.values(context.payload.bindings ?? {}).some(ref => ref.entity_id === source)) return null
  return <div className="aiws-context-action" data-testid="aiws-context-action"><ContextHtml context={context} action={action} /></div>
}
