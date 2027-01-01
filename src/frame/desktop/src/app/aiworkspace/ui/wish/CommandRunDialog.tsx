import { useState, useSyncExternalStore } from 'react'
import { RefreshCw } from 'lucide-react'
import { describeError } from '../../api/session'
import type { WishRunView } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useWorkspaceCaps } from '../permissions/aclData'
import { UiMacroError } from '../uimacro/contract'
import { WishDialog } from './confirm'
import { CommandRunProgress } from './CommandRunProgress'
import { closeRun, macroChanged, machineText, openGrants, type CommandRunRequest } from './commandRuns'
import { Commands, RunInputs, RunProblems } from './RunInputs'
import { usePreparation } from './usePreparation'
import './commandRuns.css'

/** What the owner settles in the approval window. */
const OWNER_SETTLES = ['NOT_PUBLISHED', 'COMMAND_DENIED', 'GRANT_REVOKED', 'AGENT_REQUIRED', 'DEV_MODE_OFF']

export function CommandRunDialog({ request }: { request: CommandRunRequest }) {
  const store = useStore()
  const { t } = useAiwsText()
  useSyncExternalStore(store.wish.subscribe, store.wish.snapshot)
  const preparation = usePreparation(store, request, request)
  const { prepared, preparing, failure, fail } = preparation
  const [starting, setStarting] = useState(false)
  const busy = preparing || starting
  const { owner } = useWorkspaceCaps()
  const [runId, setRunId] = useState<string | null>(null)
  const [unknown, setUnknown] = useState(false)
  const { wishId, trial } = request
  const wish = store.outline.get(wishId)
  const name = wish?.title ?? wish?.name ?? ''
  const close = request.ui?.close ?? (() => closeRun(store))
  const run = runId ? store.wish.runById(runId) : undefined
  if (run) {
    return (
      <WishDialog title={t(trial ? 'aiworkspace.devicerun.trialTitle' : 'aiworkspace.devicerun.title', { name })} kind="device-run" onClose={close} wide
        actions={<button type="button" className="is-primary" data-testid="aiws-device-run-done" onClick={close}>{t('aiworkspace.common.close')}</button>}>
        <CommandRunProgress run={run} />
        {trial && run.state === 'succeeded' && (
          <div className="aiws-wd-section" data-testid="aiws-device-trial-results">
            <b>{t('aiworkspace.devicerun.trialResults')}</b>
            <pre className="aiws-wd-json">{JSON.stringify(run.trial_results ?? {}, null, 2)}</pre>
          </div>
        )}
      </WishDialog>
    )
  }

  const took = (started: WishRunView) => {
    setRunId(started.run_id)
    request.started(started)
    macroChanged(store)
  }
  const start = async () => {
    if (busy || !prepared?.ready || !prepared.confirm_token) return
    setStarting(true)
    fail(null)
    setUnknown(false)
    try {
      if (request.ui && !await request.ui.check()) return
      took(await (request.ui ? request.ui.start(prepared.confirm_token) : store.wish.beginDelegated(wishId, prepared.confirm_token, request.options.idempotencyKey)))
    } catch (e) {
      const text = describeError(e)
      if (e instanceof UiMacroError && e.code === 'START_UNKNOWN') setUnknown(true)
      else await preparation.again()
      fail({ text })
    } finally {
      setStarting(false)
    }
  }
  /** Look for the run of this confirmation; without one the same confirmation may be used again: it starts one run. */
  const verify = async () => {
    if (busy || !prepared?.confirm_token) return
    setStarting(true)
    try {
      const found = await store.wish.confirmedRun(prepared.confirm_token)
      if (found) took(found)
      else { setUnknown(false); fail({ text: t('aiworkspace.uimacro.unknown.none') }) }
    } catch (e) {
      fail({ text: t('aiworkspace.uimacro.unknown.stillUnknown', { reason: describeError(e) }) })
    } finally {
      setStarting(false)
    }
  }
  const release = prepared?.release
  const commands = prepared?.commands ?? []
  const open = prepared?.running
  const agent = prepared?.agent_id ?? ''
  // a machine asked for below is named there
  const machine = prepared?.runtimes || prepared?.params.some((p) => p.type === 'runtime') ? null : prepared?.runtime
  return (
    <WishDialog title={t(trial ? 'aiworkspace.devicerun.trialTitle' : 'aiworkspace.devicerun.title', { name })} kind="device-run" onClose={close} wide actions={<>
      {request.ui?.back && <button type="button" data-testid="aiws-ui-back" disabled={starting || unknown} onClick={request.ui.back}>{t('aiworkspace.uimacro.back')}</button>}
      <button type="button" data-testid="aiws-device-cancel" onClick={close}>{t('aiworkspace.common.cancel')}</button>
      {unknown && <button type="button" className="is-primary" data-testid="aiws-device-verify" disabled={busy} onClick={() => { void verify() }}>{t('aiworkspace.uimacro.unknown.verify')}</button>}
      <button type="button" className="is-primary" data-testid="aiws-device-confirm" disabled={busy || unknown || !prepared?.ready || !prepared.confirm_token || Boolean(open)} onClick={() => { void start() }}>
        {t(starting ? 'aiworkspace.devicerun.starting' : trial ? 'aiworkspace.devicerun.tryNow' : 'aiworkspace.devicerun.confirm')}
      </button>
    </>}>
      {release && (
        <div className="aiws-dr-release">
          <span data-testid="aiws-device-release">{trial ? t('aiworkspace.devicerun.trialNote') : t('aiworkspace.devicerun.version', { version: release.version })}</span>
          <span className="aiws-muted" data-testid="aiws-device-executor">{machine ? t('aiworkspace.devicerun.byAgentOn', { agent, machine: machineText(machine) }) : t('aiworkspace.devicerun.byAgent', { agent })}</span>
        </div>
      )}
      {!prepared && !failure && <div className="aiws-muted">{t('aiworkspace.devicerun.preparing')}</div>}
      <RunInputs preparation={preparation} given={request.params} disabled={starting} />
      <div className="aiws-dr-target-head">
        <b>{commands.length > 0 && t('aiworkspace.devicerun.commands')}</b>
        <button type="button" className="aiws-link" data-testid="aiws-device-refresh" disabled={busy} onClick={() => { void preparation.again() }}><RefreshCw size={14} aria-hidden="true" /> {t('aiworkspace.devicerun.refresh')}</button>
      </div>
      <Commands commands={commands} />
      <RunProblems preparation={preparation} />
      {open && <div className="aiws-warning" data-testid="aiws-device-already">{t(open.state === 'interrupted' ? 'aiworkspace.devicerun.alreadyInterrupted' : 'aiworkspace.devicerun.alreadyRunning')} <button type="button" className="aiws-link" onClick={() => { void store.wish.follow(open.run_id).catch((e: unknown) => fail({ text: describeError(e) })); setRunId(open.run_id) }}>{t('aiworkspace.devicerun.viewRun')}</button></div>}
      {failure && <div className="aiws-error" role="alert" data-testid="aiws-device-error">{failure.text}</div>}
      {owner && failure?.code && OWNER_SETTLES.includes(failure.code) && <div className="aiws-inline-form"><button type="button" disabled={busy} data-testid="aiws-device-to-grants" onClick={() => { close(); openGrants(store, true) }}>{t('aiworkspace.devicerun.settings')}</button></div>}
    </WishDialog>
  )
}
