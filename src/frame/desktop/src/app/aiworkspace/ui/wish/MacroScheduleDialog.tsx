import { useState } from 'react'
import { describeError } from '../../api/session'
import type { DelegatedMacro } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { WishDialog } from './confirm'
import { EVERY, everyText, setSchedule } from './commandRuns'
import { RunInputs, RunProblems } from './RunInputs'
import { usePreparation } from './usePreparation'

const NO_OPTIONS = {}

/** A schedule asks nothing when it is due, so what a run needs is filled in here. */
export function MacroScheduleDialog({ macro, onClose }: { macro: DelegatedMacro; onClose: () => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const before = macro.schedule
  const [request] = useState({ wishId: macro.wish_id, options: NO_OPTIONS })
  const preparation = usePreparation(store, request, { params: before?.params?.params ?? {}, runtime: before?.params?.runtime })
  const { prepared, preparing, failure, fail } = preparation
  const [every, setEvery] = useState(before?.every_secs ?? 3600)
  const [saving, setSaving] = useState(false)
  const save = async () => {
    setSaving(true)
    fail(null)
    try {
      await setSchedule(store, macro.wish_id, every, preparation.params, preparation.runtime)
      onClose()
    } catch (e) {
      fail({ text: describeError(e) })
    } finally {
      setSaving(false)
    }
  }
  return (
    <WishDialog title={t('aiworkspace.devicerun.scheduleTitle', { name: macro.title ?? '' })} kind="macro-schedule" onClose={() => { if (!saving) onClose() }} actions={<>
      <button type="button" data-testid="aiws-schedule-cancel" disabled={saving} onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-schedule-save" disabled={saving || preparing || !prepared?.ready} onClick={() => { void save() }}>{t(before?.state === 'on' ? 'aiworkspace.common.save' : 'aiworkspace.devicerun.scheduleOn')}</button>
    </>}>
      <div className="aiws-muted">{t('aiworkspace.devicerun.scheduleHint')}</div>
      <label className="aiws-dr-param">
        <span className="aiws-props-label">{t('aiworkspace.devicerun.scheduleEvery')}</span>
        <select data-testid="aiws-schedule-every" disabled={saving} value={every} onChange={(event) => setEvery(Number(event.target.value))}>
          {[...new Set([...EVERY, every])].sort((a, b) => a - b).map((secs) => <option key={secs} value={secs}>{everyText(secs)}</option>)}
        </select>
      </label>
      {!prepared && !failure && <div className="aiws-muted">{t('aiworkspace.devicerun.preparing')}</div>}
      <RunInputs preparation={preparation} disabled={saving} />
      <RunProblems preparation={preparation} />
      {failure && <div className="aiws-error" role="alert" data-testid="aiws-schedule-error">{failure.text}</div>}
    </WishDialog>
  )
}
