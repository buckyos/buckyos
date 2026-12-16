import { Search } from 'lucide-react'
import { useRef, useState } from 'react'
import { useI18n } from '../../i18n/provider'
import { messageSummaryText } from '../../components/conversation/history/relations'
import { groupErrorText } from '../../components/conversation/model/groupNotice'
import { HubAvatar } from './HubAvatar'
import type { MessageObject } from '../../components/conversation/model/msgobj'
import { DialogFocus, hubButtonClass, hubInputClass } from '../../components/conversation/DialogFocus'
import { useMessageHubStore } from './store'
import type { Entity, MessageHubContext } from './types'

/** Picks who gets `preview`. The form stays until `onPick` is over, and shows why it failed. */
export function PickEntityForm({ context, preview, pendingLabel, failure, onPick, onCancel }: { context: MessageHubContext; preview: string; pendingLabel: string; failure: (error: unknown, entity: Entity) => string; onPick: (entity: Entity) => Promise<void>; onCancel: () => void }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const [query, setQuery] = useState('')
  const [pending, setPending] = useState<string | null>(null)
  const [error, setError] = useState('')
  const busy = useRef(false)
  const needle = query.trim().toLowerCase()
  const targets = store.entities(context).flatMap(entity => [entity, ...(entity.children ?? [])]).filter(entity => !entity.systemNotify && (!needle || entity.name.toLowerCase().includes(needle)))
  const pick = async (entity: Entity) => {
    if (busy.current) return
    busy.current = true; setPending(entity.id); setError('')
    try {
      await onPick(entity)
    } catch (error) {
      setError(failure(error, entity))
    } finally { busy.current = false; setPending(null) }
  }
  return <DialogFocus onCancel={() => { if (!busy.current) onCancel() }}><div className="space-y-3" data-testid="forward-dialog">
    <p className="line-clamp-2 break-words rounded-lg border-l-2 border-[color:var(--cp-accent)] bg-[color:color-mix(in_srgb,var(--cp-text)_5%,transparent)] px-3 py-2 text-[13px] text-[color:var(--cp-muted)]" data-testid="forward-preview">{preview}</p>
    <label className="relative block">
      <span className="sr-only">{t('messagehub.forward.search')}</span>
      <Search size={15} className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-[color:var(--cp-muted)]" aria-hidden />
      <input data-autofocus className={`${hubInputClass} mt-0 pl-9`} placeholder={t('messagehub.forward.search')} value={query} onChange={event => setQuery(event.target.value)} />
    </label>
    <ul className="max-h-[320px] space-y-0.5 overflow-y-auto" data-testid="forward-targets">
      {targets.map(entity => <li key={entity.id}>
        <button type="button" disabled={pending !== null} onClick={() => void pick(entity)} className="flex min-h-11 w-full items-center gap-3 rounded-lg px-2 text-left text-sm hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)] disabled:opacity-50">
          <HubAvatar type={entity.type} name={entity.name} did={entity.id} avatar={entity.avatar} size={32} />
          <span className="min-w-0 flex-1 truncate">{entity.name}</span>
          {pending === entity.id ? <span className="shrink-0 text-xs text-[color:var(--cp-muted)]">{pendingLabel}</span> : null}
        </button>
      </li>)}
      {targets.length === 0 ? <li className="px-2 py-4 text-center text-sm text-[color:var(--cp-muted)]">{t('messagehub.forward.empty')}</li> : null}
    </ul>
    {error && <p role="alert" className="text-sm text-[color:var(--cp-danger)]">{error}</p>}
    <div className="flex justify-end"><button type="button" className={hubButtonClass} disabled={pending !== null} onClick={onCancel}>{t('messagehub.cancel')}</button></div>
  </div></DialogFocus>
}

/** Picks the entity whose default session (an Agent's: the one the viewer can write in) receives a copy of `message`. */
export function ForwardMessageForm({ context, message, confirmationFor, onDone, onCancel }: { context: MessageHubContext; message: MessageObject; confirmationFor: (sessionId: string) => string | undefined; onDone: (entity: Entity, sessionId: string) => void; onCancel: () => void }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const send = async (entity: Entity) => {
    const session = await store.ensureDefaultSession(context, entity.id, { writable: true })
    if (!session) throw Error('session_missing')
    await store.forward(context, session.id, message, confirmationFor(session.id))
    onDone(entity, session.id)
  }
  return <PickEntityForm
    context={context}
    preview={messageSummaryText(message)}
    pendingLabel={t('messagehub.forward.sending')}
    failure={(error, entity) => error instanceof Error && error.message.startsWith('rejected') ? groupErrorText(t, error) : t('messagehub.forward.failed', undefined, { name: entity.name })}
    onPick={send}
    onCancel={onCancel}
  />
}
