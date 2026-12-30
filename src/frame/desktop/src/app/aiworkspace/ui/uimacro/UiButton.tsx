/* A button bound to a front-end macro, on a page in use. The press reads what the bound Blocks hold before it takes the
 * focus from them. Beside the button: what the macro said, and the last run this person started from it. */

import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { CircleCheck, CircleDashed, CircleHelp, CircleX, Play } from 'lucide-react'
import { describeError } from '../../api/session'
import type { Json, UiBinding } from '../../api/types'
import { useOutlineVersion, useReadOnlyReason, useStore, useUserState, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { readable } from '../canvas/reading'
import { anchorOf, TablePop } from '../table/TablePop'
import { CommandRunProgress } from '../wish/CommandRunProgress'
import { isActive } from '../wish/WishService'
import { dismissNote, lastRunKey, settleLast, startUiMacro, uiCallsOf, type UiLastRun } from './calls'
import { unboundNames } from './contract'
import type { InstanceSnapshot } from './instances'
import { snapshotOf, useUiMacro } from './useUiMacro'
import './uimacro.css'

/** A press this old is not the one a click ends (a key press has none). */
const PRESS_MS = 5000

export function UiButton({ cellId, wishId, binding, label, title }: { cellId: string; wishId: string; binding: UiBinding; label: string; title: string }) {
  const store = useStore()
  const { t, list } = useAiwsText()
  const ui = useWorkspaceUi()
  const readOnly = useReadOnlyReason()
  useOutlineVersion()
  const { data, error } = useUiMacro(wishId)
  const contract = data?.contract
  const { emitter } = uiCallsOf(store)
  const open = useSyncExternalStore(emitter.subscribe, () => uiCallsOf(store).busy.has(cellId))
  const note = useSyncExternalStore(emitter.subscribe, () => uiCallsOf(store).notes.get(cellId))
  const [box, bindBox] = useState<HTMLSpanElement | null>(null)
  const pressed = useRef<{ at: number; snapshot: InstanceSnapshot } | null>(null)
  const missing = contract ? unboundNames(contract, binding, (id) => readable(store.outline.get(id))) : []
  const locked = Object.values(binding.backends ?? {}).some(({ wish_id }) => { const wish = store.outline.get(wish_id); return readable(wish) && !wish.capabilities.includes('run') })
  const unbound = missing.length > 0 ? t('aiworkspace.uimacro.button.unbound', { names: list(missing.map((m) => m.title)) }) : null
  const reason = readOnly ?? error ?? (!data ? t('aiworkspace.blocks.loading') : !contract ? t('aiworkspace.uimacro.error.notUi') : locked ? t('aiworkspace.devicerun.error.notRunner') : unbound)
  const press = () => { if (contract && !reason) pressed.current = { at: Date.now(), snapshot: snapshotOf(store, contract, binding) } }
  const click = () => {
    if (reason || !contract) return
    const held = pressed.current && Date.now() - pressed.current.at < PRESS_MS ? pressed.current.snapshot : snapshotOf(store, contract, binding)
    pressed.current = null
    void startUiMacro(store, { cellId, wishId, binding, snapshot: held, event: { name: 'click', params: {} }, open: ui.openEntity })
  }
  return (
    <span className="aiws-ui-button" ref={bindBox}>
      <button type="button" className="aiws-macro-button is-primary" data-testid="aiws-macro-button" data-front="true" disabled={open || !!reason} aria-busy={open} title={reason ?? title}
        onPointerDown={press} onClick={click} onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.stopPropagation(); pressed.current = null } }}>
        <Play size={16} aria-hidden="true" /><span>{label}{unbound && !readOnly && !locked && <small className="aiws-ui-unbound" data-testid="aiws-ui-unbound">{unbound}</small>}</span>
      </button>
      <LastRun cellId={cellId} />
      {note && box && (
        <TablePop anchor={anchorOf(box)} onClose={() => dismissNote(store, cellId)} label={label} testId="aiws-ui-note" width={300}>
          <div className={`aiws-ui-note${note.kind === 'error' ? ' aiws-error' : ''}`} role={note.kind === 'error' ? 'alert' : 'status'} data-kind={note.kind}>{note.text}</div>
        </TablePop>
      )}
    </span>
  )
}

/** The last run this person started from the button, by its own id: another run of the same macro is not shown here. */
function LastRun({ cellId }: { cellId: string }) {
  const store = useStore()
  const { t } = useAiwsText()
  const last = useUserState<Json>(lastRunKey(cellId)) as unknown as UiLastRun | null | undefined
  const runId = last?.run_id
  const run = useSyncExternalStore(store.wish.subscribe, () => (runId ? store.wish.runById(runId) : undefined))
  const [error, setError] = useState<string | null>(null)
  const [button, bindButton] = useState<HTMLButtonElement | null>(null)
  const [shown, setShown] = useState(false)
  const [checking, setChecking] = useState(false)
  const known = Boolean(run)
  useEffect(() => {
    if (!runId || !last || known) return
    let live = true
    store.wish.follow(runId).then(() => { if (live) setError(null) }, (e: unknown) => { if (live) setError(describeError(e)) })
    return () => { live = false }
  }, [store, runId, last, known])
  if (!last) return null
  const state = run?.state ?? (last.confirm_token || error ? 'unknown' : 'queued')
  const Icon = state === 'succeeded' ? CircleCheck : state === 'unknown' ? CircleHelp : run && !isActive(run) ? CircleX : CircleDashed
  const label = t(state === 'unknown' ? 'aiworkspace.uimacro.run.unknown' : 'aiworkspace.uimacro.run.last')
  const verify = async () => {
    setChecking(true)
    await settleLast(store, cellId)
    setChecking(false)
    setShown(false)
  }
  return <>
    <button type="button" ref={bindButton} className="aiws-ui-run" data-testid="aiws-front-run" data-state={state} data-run-id={runId} aria-label={label} title={label}
      onClick={(e) => { e.stopPropagation(); setShown(true) }}><Icon size={16} aria-hidden="true" /></button>
    {shown && button && (
      <TablePop anchor={anchorOf(button)} onClose={() => setShown(false)} label={label} testId="aiws-front-run-details" width={420}>
        {run ? <CommandRunProgress run={run} /> : last.confirm_token ? <>
          <div className="aiws-warning">{t('aiworkspace.uimacro.unknown.text')}</div>
          <div className="aiws-inline-form"><button type="button" className="is-primary" data-testid="aiws-front-verify" disabled={checking} onClick={() => { void verify() }}>{t('aiworkspace.uimacro.unknown.verify')}</button></div>
        </> : error ? <div className="aiws-error" role="alert">{error}</div> : <div className="aiws-muted">{t('aiworkspace.blocks.loading')}</div>}
      </TablePop>
    )}
  </>
}
