import { useState } from 'react'
import { describeError } from '../../api/session'
import type { DelegatedMacro } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useLabels } from '../permissions/labels'
import { useConfirm } from './confirm'
import { needsDeviceSetup } from './commandGrants'
import { macroChanged, openGrants, openPublish, problemText } from './commandRuns'
import './commandRuns.css'

const EVERY = [900, 3600, 21600, 86400]
const EVERY_TEXT: Record<number, string> = {
  900: 'aiworkspace.devicerun.every.quarter', 3600: 'aiworkspace.devicerun.every.hour', 21600: 'aiworkspace.devicerun.every.sixHours', 86400: 'aiworkspace.devicerun.every.day',
}

function Schedule({ macro, disabled }: { macro: DelegatedMacro; disabled: boolean }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const schedule = macro.schedule
  const on = schedule?.state === 'on'
  const set = (every: number | null) => {
    setBusy(true)
    setError(null)
    store.session.delegatedMacro('macro.schedule', { wish_id: macro.wish_id, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? 'UTC', ...(every ? { every_secs: every } : {}) })
      .then(() => macroChanged(store))
      .catch((e: unknown) => setError(describeError(e)))
      .finally(() => setBusy(false))
  }
  const choices = on && !EVERY.includes(schedule.every_secs) ? [schedule.every_secs, ...EVERY] : EVERY
  return (
    <div className="aiws-dr-schedule" data-testid="aiws-device-schedule" data-state={schedule?.state ?? 'off'}>
      <label className="aiws-inline-form">
        <span>{t('aiworkspace.devicerun.schedule')}</span>
        <select data-testid="aiws-device-schedule-every" disabled={busy || disabled} value={on ? String(schedule.every_secs) : ''} onChange={(event) => set(event.target.value ? Number(event.target.value) : null)}>
          <option value="">{t('aiworkspace.devicerun.every.off')}</option>
          {choices.map((secs) => <option key={secs} value={secs} disabled={!macro.release?.can_schedule}>{EVERY_TEXT[secs] ? t(EVERY_TEXT[secs]) : t('aiworkspace.devicerun.every.minutes', { minutes: Math.round(secs / 60) })}</option>)}
        </select>
      </label>
      {on && <span className="aiws-muted">{t('aiworkspace.devicerun.scheduleHint')}</span>}
      {schedule?.reason && <span className="aiws-warning">{problemText(schedule.reason)}</span>}
      {error && <span className="aiws-error" role="alert">{error}</span>}
    </div>
  )
}

export function DelegatedMacroSection({ wishId, macro, error, readOnly }: { wishId: string; macro: DelegatedMacro | null | undefined; error: string | null; readOnly: boolean }) {
  const store = useStore()
  const { t } = useAiwsText()
  const labels = useLabels()
  const { node, confirm } = useConfirm()
  const [failed, setFailed] = useState<string | null>(null)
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
  const commands = macro.draft?.commands ?? []
  if (needsDeviceSetup(macro)) return (
    <div className="aiws-dr-section" data-testid="aiws-device-macro" data-version="" data-runner="owner">
      <details className="aiws-muted">
        <summary>{t('aiworkspace.devicerun.commands', { n: commands.length })}</summary>
        {commands.map((cmd) => cmd.id + ' v' + cmd.version + ' (' + cmd.resource + ')').join(', ')}
      </details>
    </div>
  )
  return (
    <div className="aiws-dr-section" data-testid="aiws-device-macro" data-version={release?.version ?? ''} data-runner={macro.runner ?? ''} data-outdated={macro.outdated ? 'true' : 'false'}>
      {release ? (
        <>
          <div><b>{t('aiworkspace.devicerun.version', { version: release.version })}</b> <span className="aiws-muted">{release.agent_id}</span></div>
          {owner && <div className="aiws-muted" data-testid="aiws-device-runners">{(macro.runners ?? []).length ? t('aiworkspace.devicerun.openTo', { names: (macro.runners ?? []).map((s) => labels.subject(s)).join(', ') }) : t('aiworkspace.devicerun.openToNobody')}</div>}
          {!owner && !macro.runner && <div className="aiws-warning">{problemText({ code: 'NOT_RUNNER' })}</div>}
        </>
      ) : <div className="aiws-muted">{t(owner ? 'aiworkspace.devicerun.unpublishedOwner' : 'aiworkspace.devicerun.unpublished')}</div>}
      {release && macro.outdated && owner && <div className="aiws-warning" data-testid="aiws-device-outdated">{t('aiworkspace.devicerun.outdated', { version: release.version })}</div>}
      {owner && missing.length > 0 && (
        <div className="aiws-warning" data-testid="aiws-missing-commands">
          {t('aiworkspace.devicerun.missing')} · {missing.map((item) => item.id + ' v' + item.version + ' (' + item.resource + ')').join(', ')}
          <button type="button" className="aiws-link" disabled={readOnly} onClick={() => openGrants(store, true)}>{t('aiworkspace.devicerun.settings')}</button>
        </div>
      )}
      {owner && macro.declared && (
        <div className="aiws-inline-form">
          <button type="button" className={!release || macro.outdated ? 'is-primary' : undefined} data-testid="aiws-device-open-publish" disabled={readOnly} onClick={() => openPublish(store, wishId)}>{t(release ? 'aiworkspace.devicerun.publishAgain' : 'aiworkspace.devicerun.publishOpen')}</button>
          {release && <button type="button" data-testid="aiws-device-stop-button" disabled={readOnly} onClick={() => { void stop() }}>{t('aiworkspace.devicerun.stop')}</button>}
        </div>
      )}
      {owner && release && (release.can_schedule || macro.schedule?.state === 'on') && <Schedule macro={macro} disabled={readOnly} />}
      {failed && <div className="aiws-error" role="alert">{failed}</div>}
      {node}
    </div>
  )
}
