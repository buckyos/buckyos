import { useState } from 'react'
import { X } from 'lucide-react'
import { describeError } from '../../api/session'
import type { DelegatedMacro } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useLabels } from '../permissions/labels'
import { subjectProblem } from '../permissions/logic'
import { SubjectPicker } from '../permissions/SubjectPicker'
import { WishDialog } from './confirm'
import { macroChanged } from './commandRuns'

/** Who besides the owner may run the published macro. */
export function MacroRunnersDialog({ macro, onClose }: { macro: DelegatedMacro; onClose: () => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const labels = useLabels()
  const [runners, setRunners] = useState<string[]>(macro.runners ?? [])
  const [adding, setAdding] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const problem = adding ? subjectProblem(adding, labels.groups) : null
  const picked = adding && !problem && !runners.includes(adding) ? [...runners, adding] : runners
  const add = () => { setRunners(picked); setAdding('') }
  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      await store.session.delegatedMacro('macro.open', { release_id: macro.release?.release_id ?? '', subjects: picked })
      macroChanged(store)
      onClose()
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <WishDialog title={t('aiworkspace.devicerun.whoRuns')} kind="macro-runners" onClose={() => { if (!busy) onClose() }} actions={<>
      <button type="button" disabled={busy} onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-device-runners-save" disabled={busy || Boolean(problem)} onClick={() => { void save() }}>{t('aiworkspace.common.save')}</button>
    </>}>
      <div className="aiws-muted">{t('aiworkspace.devicerun.whoRunsHint')}</div>
      {runners.length > 0 && (
        <ul className="aiws-dr-people">
          {runners.map((subject) => (
            <li key={subject} className="aiws-chip" data-testid="aiws-device-runner" data-subject={subject}>
              {labels.subject(subject)}
              <button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.devicerun.removeRunner', { name: labels.subject(subject) })} title={t('aiworkspace.devicerun.removeRunner', { name: labels.subject(subject) })} onClick={() => setRunners((before) => before.filter((x) => x !== subject))}><X size={14} /></button>
            </li>
          ))}
        </ul>
      )}
      <div className="aiws-inline-form">
        <SubjectPicker value={adding} onChange={setAdding} labels={labels} fixed={false} testId="aiws-device-add-runner" />
        <button type="button" data-testid="aiws-device-add-runner-ok" disabled={!adding || Boolean(problem)} onClick={add}>{t('aiworkspace.devicerun.addRunner')}</button>
      </div>
      {error && <div className="aiws-error" role="alert" data-testid="aiws-device-runners-error">{error}</div>}
    </WishDialog>
  )
}
