import { useState, useSyncExternalStore } from 'react'
import { MousePointerClick, Play, Plus } from 'lucide-react'
import { ID_PATTERN, randomId } from '../../api/ids'
import { describeError, needsCodingReasonText } from '../../api/session'
import { DATA_ID, type CellPayload, type EntityEnvelope, type EventHandler } from '../../api/types'
import { useEntity, useFreshness, useReadOnlyReason, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { readable } from '../canvas/reading'
import { listMacros, macroBusy, runMacro, useMacros, useNewMacroReason } from '../framework/macros'
import { NewMacroDialog } from '../wish/NewMacroDialog'
import { macroRunnable } from '../wish/macro'
import { uiBindingOf } from '../uimacro/contract'
import { UiBindingEditor } from '../uimacro/UiBindingEditor'
import { UiButton } from '../uimacro/UiButton'
import { useFlowBlock } from './flowContext'
import { changeHandler } from './ops'
import type { RenderContext } from './registry'

function clickHandler(payload: CellPayload) {
  const click = payload.on?.click
  if (Array.isArray(click) && click.length !== 1) return null
  const handler = Array.isArray(click) ? click[0] : click
  return handler?.kind === 'wish' && typeof handler.wish_id === 'string' && ID_PATTERN.test(handler.wish_id) ? handler : null
}

const macroName = (wish: EntityEnvelope) => wish.title || wish.name || wish.entity_id

export function ButtonMacroPicker({ value, disabled, onChange, onDialogChange }: { value: string; disabled?: boolean; onChange: (id: string) => void; onDialogChange?: (open: boolean) => void }) {
  const { t } = useAiwsText()
  const [creating, setCreating] = useState(false)
  const toggleDialog = (open: boolean) => { setCreating(open); onDialogChange?.(open) }
  const reason = useNewMacroReason(DATA_ID)
  const macros = useMacros().filter(readable)
  const names = new Set<string>()
  const duplicates = new Set<string>()
  for (const name of macros.map(macroName)) {
    if (names.has(name)) duplicates.add(name)
    names.add(name)
  }
  const missing = value && !macros.some((wish) => wish.entity_id === value)
  return <>
    <label className="aiws-props-field">
      <span className="aiws-props-label">{t('aiworkspace.blocks.button.onClick')}</span>
      <select data-testid="aiws-button-macro" value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
        <option value="">{t('aiworkspace.blocks.button.unbound')}</option>
        {missing && <option disabled value={value}>{t('aiworkspace.blocks.button.unavailable')}</option>}
        {macros.map((wish) => {
          const name = macroName(wish)
          return <option key={wish.entity_id} value={wish.entity_id}>{duplicates.has(name) ? `${name} · ${wish.entity_id}` : name}</option>
        })}
      </select>
    </label>
    {!value && !macros.length && <div className="aiws-muted">{t('aiworkspace.datamode.noMacros')}</div>}
    {!disabled && <button type="button" className="aiws-link" data-testid="aiws-button-new-macro" disabled={!!reason} title={reason ?? undefined}
      onClick={() => toggleDialog(true)}><Plus size={14} aria-hidden="true" />{t('aiworkspace.datamode.newMacro')}</button>}
    {creating && <NewMacroDialog button place={{ parentId: DATA_ID, afterId: null }} onCreated={onChange} onClose={() => toggleDialog(false)} />}
  </>
}

export function ButtonInspector({ cell, payload, mode, readOnlyReason }: RenderContext) {
  const store = useStore()
  const { t } = useAiwsText()
  const canBind = cell.capabilities.includes('structure')
  const handler = clickHandler(payload)
  const disabled = mode !== 'edit' || !!readOnlyReason || !canBind
  const change = (next: (now: EventHandler | null) => EventHandler | null) => {
    void changeHandler(store, cell.entity_id, 'click', next, t('aiworkspace.blocks.button.onClick')).catch((error: unknown) => store.notify('error', describeError(error)))
  }
  return <>
    <ButtonMacroPicker value={handler?.wish_id ?? ''} disabled={disabled} onChange={(id) => change(() => id ? { kind: 'wish', wish_id: id } : null)} />
    {handler && <UiBindingEditor key={handler.wish_id} wishId={handler.wish_id} cellId={cell.entity_id} value={uiBindingOf(handler)} disabled={disabled} 
      onChange={(update) => change((now) => now?.kind === 'wish' && now.wish_id === handler.wish_id ? { ...now, ui: update(now.ui ?? {}) } : now)} />}
    {!canBind && !readOnlyReason && <div className="aiws-muted">{t('aiworkspace.blocks.frame.noStructure')}</div>}
  </>
}

export function ButtonBlock({ cell, payload, interactive, openEntity }: RenderContext) {
  const store = useStore()
  const { t } = useAiwsText()
  const flow = useFlowBlock()
  const handler = clickHandler(payload)
  const id = handler?.wish_id ?? ''
  const target = useEntity(id)
  const wish = readable(target) && target.type_id === 'buckyos.wish' ? target : undefined
  const fresh = useFreshness(interactive && wish ? id : null)
  const readOnly = useReadOnlyReason()
  const [pending, setPending] = useState(false)
  const busy = useSyncExternalStore(store.wish.subscribe, () => interactive && macroBusy(store, id))
  const name = wish ? macroName(wish) : t('aiworkspace.blocks.button.unavailable')
  const label = payload.title || (id ? name : t('aiworkspace.blocks.button.title'))
  const Icon = id ? Play : MousePointerClick
  const content = <><Icon size={16} aria-hidden="true" /><span>{label}</span></>
  if (!interactive) {
    return <span className="aiws-macro-button" data-testid="aiws-macro-button" role="button" aria-disabled="true"
      title={t(id ? 'aiworkspace.ext.event.designHint' : 'aiworkspace.blocks.button.hint')} onClick={() => flow?.select()}>{content}</span>
  }
  if (handler && wish && fresh?.interactive) return <UiButton cellId={cell.entity_id} wishId={id} binding={uiBindingOf(handler) ?? {}} label={label} title={t('aiworkspace.framework.macro.one', { name })} />
  const disabledReason = () => {
    if (!id) return t('aiworkspace.blocks.button.hint')
    if (readOnly) return readOnly
    if (!wish || fresh?.error) return t('aiworkspace.blocks.button.unavailable')
    if (!fresh) return t('aiworkspace.blocks.loading')
    if (busy) return t('aiworkspace.framework.macro.running')
    if (macroRunnable(wish, fresh)) return null
    if (!wish.capabilities.includes(fresh.delegated ? 'run' : 'update')) return t('aiworkspace.devicerun.error.notRunner')
    if (fresh.needs_analysis) return t('aiworkspace.wishcard.reason.analysisStale')
    const first = fresh.needs_coding?.reasons[0]
    if (first) return t('aiworkspace.wishcard.reason.recodeFirst', { reason: needsCodingReasonText(first) })
    return t('aiworkspace.blocks.button.unavailable')
  }
  const reason = disabledReason()
  const click = async () => {
    if (pending || reason || !handler) return
    const macro = listMacros(store, store.canvasFocus.surfaceId).find((m) => m.wishId === id)
    if (!macro || macro.busy) return
    setPending(true)
    try {
      await runMacro(store, macro, openEntity, {
        event: { name: 'click', instance_id: cell.entity_id, params: {}, inputs: handler.inputs ?? null },
        idempotencyKey: `evt/${cell.entity_id}/click/${randomId()}`,
      })
    } finally {
      setPending(false)
    }
  }
  return <button type="button" className="aiws-macro-button is-primary" data-testid="aiws-macro-button" disabled={pending || !!reason} aria-busy={busy}
    title={reason ?? t('aiworkspace.framework.macro.one', { name })} onClick={click}
    onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') e.stopPropagation() }}>{busy ? t('aiworkspace.framework.macro.running') : content}</button>
}
