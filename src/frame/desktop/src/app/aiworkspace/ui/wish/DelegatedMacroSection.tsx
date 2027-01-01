import { useState } from 'react'
import { describeError } from '../../api/session'
import type { DelegatedMacro } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useLabels } from '../permissions/labels'
import { useConfirm } from './confirm'
import { isUnpublished } from './commandGrants'
import { everyText, macroChanged, openGrants, problemText, setSchedule, tryDelegated } from './commandRuns'
import { MacroRunnersDialog } from './MacroRunnersDialog'
import { MacroScheduleDialog } from './MacroScheduleDialog'
import type { MacroPublish } from './useDelegatedMacro'
import './commandRuns.css'

function Schedule({ macro, disabled }: { macro: DelegatedMacro; disabled: boolean }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const schedule = macro.schedule
  const on = schedule?.state === 'on'
  const turnOff = () => {
    setBusy(true)
    setError(null)
    setSchedule(store, macro.wish_id, null).catch((e: unknown) => setError(describeError(e))).finally(() => setBusy(false))
  }
  if (!on && !macro.release?.can_schedule) return <div className="aiws-muted" data-testid="aiws-device-schedule" data-state="never">{t('aiworkspace.devicerun.scheduleNever')}</div>
  return (
    <div className="aiws-dr-schedule" data-testid="aiws-device-schedule" data-state={schedule?.state ?? 'off'}>
      <div className="aiws-inline-form">
        <span>{t('aiworkspace.devicerun.schedule')}{on && <> · <b>{everyText(schedule.every_secs)}</b></>}</span>
        <button type="button" data-testid="aiws-device-schedule-set" disabled={busy || disabled} onClick={() => setOpen(true)}>{t(on ? 'aiworkspace.devicerun.scheduleChange' : 'aiworkspace.devicerun.scheduleOn')}</button>
        {on && <button type="button" data-testid="aiws-device-schedule-off" disabled={busy || disabled} onClick={turnOff}>{t('aiworkspace.devicerun.scheduleOff')}</button>}
      </div>
      {schedule?.reason && <span className="aiws-warning" data-testid="aiws-device-schedule-reason">{on ? t('aiworkspace.devicerun.scheduleSkipped', { reason: problemText(schedule.reason) }) : problemText(schedule.reason)}</span>}
      {error && <span className="aiws-error" role="alert">{error}</span>}
      {open && <MacroScheduleDialog macro={macro} onClose={() => setOpen(false)} />}
    </div>
  )
}

export function DelegatedMacroSection({ wishId, macro, error, publishing, readOnly }: { wishId: string; macro: DelegatedMacro | null | undefined; error: string | null; publishing: MacroPublish; readOnly: boolean }) {
  const store = useStore()
  const { t, list } = useAiwsText()
  const labels = useLabels()
  const { node, confirm } = useConfirm()
  const [failed, setFailed] = useState<string | null>(null)
  const [runners, setRunners] = useState(false)
  if (error && !macro) return <div className="aiws-error" role="alert">{error}</div>
  if (!macro) return null
  const owner = macro.runner === 'owner'
  const release = macro.release
  const stop = async () => {
    if (!(await confirm({ title: t('aiworkspace.devicerun.stop'), body: t('aiworkspace.devicerun.stopBody'), ok: t('aiworkspace.devicerun.stop'), cancel: t('aiworkspace.common.cancel'), testId: 'aiws-device-stop' }))) return
    setFailed(null)
    store.session.delegatedMacro('macro.stop', { wish_id: wishId }).then(() => macroChanged(store)).catch((e: unknown) => setFailed(describeError(e)))
  }
  const missing = macro.draft?.missing ?? []
  // without an Agent nothing was allowed yet, also when the macro asks for no command
  const unapproved = owner && Boolean(macro.draft) && (missing.length > 0 || !macro.agent_id)
  const unpublished = isUnpublished(macro)
  return (
    <div className="aiws-dr-section" data-testid="aiws-device-macro" data-version={release?.version ?? ''} data-runner={macro.runner ?? ''} data-outdated={macro.outdated ? 'true' : 'false'}>
      {release ? (
        <>
          <div><b>{t('aiworkspace.devicerun.version', { version: release.version })}</b> <span className="aiws-muted">{macro.agent_id}</span></div>
          {owner && (
            <div className="aiws-inline-form">
              <span className="aiws-muted" data-testid="aiws-device-runners">{(macro.runners ?? []).length ? t('aiworkspace.devicerun.openTo', { names: (macro.runners ?? []).map((s) => labels.subject(s)).join(', ') }) : t('aiworkspace.devicerun.openToNobody')}</span>
              <button type="button" className="aiws-link" data-testid="aiws-device-runners-edit" disabled={readOnly} onClick={() => setRunners(true)}>{t('aiworkspace.devicerun.runnersEdit')}</button>
            </div>
          )}
          {!owner && !macro.runner && <div className="aiws-warning">{problemText({ code: 'NOT_RUNNER' })}</div>}
        </>
      ) : <div className="aiws-muted">{t(owner ? 'aiworkspace.devicerun.unpublishedOwner' : 'aiworkspace.devicerun.unpublished')}</div>}
      {release && macro.outdated && owner && <div className="aiws-warning" data-testid="aiws-device-outdated">{t('aiworkspace.devicerun.outdated', { version: release.version })}</div>}
      {owner && missing.length > 0 && <div className="aiws-warning" data-testid="aiws-missing-commands">{t('aiworkspace.devicerun.missing', { commands: list(missing) })}</div>}
      {owner && macro.declared && (
        <div className="aiws-inline-form">
          {unapproved ? <button type="button" className="is-primary" data-testid="aiws-device-open-grants" onClick={() => openGrants(store, true)}>{unpublished ? t('aiworkspace.devicerun.approve') : t('aiworkspace.devicerun.settings')}</button>
            : <>
              {unpublished && <button type="button" className="is-primary" data-testid="aiws-device-publish" disabled={readOnly || publishing.busy} onClick={publishing.publish}>{t(publishing.busy ? 'aiworkspace.devicerun.publishing' : 'aiworkspace.devicerun.publish')}</button>}
              {unpublished && <button type="button" data-testid="aiws-device-trial" disabled={readOnly || publishing.busy} onClick={() => tryDelegated(store, wishId, { draft_digest: macro.draft_digest })}>{t('aiworkspace.devicerun.tryOut')}</button>}
            </>}
          {release && <button type="button" data-testid="aiws-device-stop-button" disabled={readOnly} onClick={() => { void stop() }}>{t('aiworkspace.devicerun.stop')}</button>}
        </div>
      )}
      {publishing.error && <div className="aiws-error" role="alert" data-testid="aiws-device-publish-error">{publishing.error}</div>}
      {owner && release && <Schedule macro={macro} disabled={readOnly} />}
      {failed && <div className="aiws-error" role="alert">{failed}</div>}
      {runners && <MacroRunnersDialog macro={macro} onClose={() => setRunners(false)} />}
      {node}
    </div>
  )
}
