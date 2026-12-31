import { useState } from 'react'
import { describeError } from '../../api/session'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { createMacro, type Place } from '../datamode/ops'
import { useNewMacroReason } from '../framework/macros'
import { uiMacroStarter } from '../uimacro/contract'
import { WishDialog } from './confirm'
import './wish.css'

type Kind = 'data' | 'ask' | 'backend'
const KINDS: Record<Kind, string> = { data: 'aiworkspace.uimacro.new.data', ask: 'aiworkspace.uimacro.new.ask', backend: 'aiworkspace.uimacro.new.backend' }

/** `button`: opened to give a button something to do, so it starts from one that asks. */
export function NewMacroDialog({ place, button = false, onCreated, onClose }: { place: Place; button?: boolean; onCreated: (id: string) => void; onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const [title, setTitle] = useState('')
  const name = title.trim()
  const invalidName = name.includes('/') || name === '.' || name === '..'
  const reason = useNewMacroReason(place.parentId) ?? (invalidName ? t('aiworkspace.directory.name.invalid') : null)
  const starter = (of: Kind) => of !== 'data' ? uiMacroStarter(t, of) : `export default async function main(aiws) {
  aiws.declare({ inputs: {} })
  aiws.result.text('result', ${JSON.stringify(t('aiworkspace.datamode.macroStarter'))})
}
`
  const [kind, setKind] = useState<Kind>(button ? 'ask' : 'data')
  const [source, setSource] = useState(() => starter(kind))
  const choose = (next: Kind) => {
    // what was typed stays: only an untouched example is replaced
    if (source === starter(kind)) setSource(starter(next))
    setKind(next)
  }
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const disabled = busy || !!reason || !name || !source.trim()
  const save = async () => {
    if (disabled) return
    setBusy(true)
    setError(null)
    try {
      const id = await createMacro(store, place, name, source)
      if (id) { onCreated(id); onClose() }
      else setError(t('aiworkspace.datamode.new.failed'))
    } catch (failure) {
      setError(describeError(failure))
    } finally {
      setBusy(false)
    }
  }
  return (
    <WishDialog title={t('aiworkspace.datamode.newMacro')} kind="new-macro" onClose={() => { if (!busy) onClose() }}>
      <form className="aiws-new-macro" data-testid="aiws-new-macro-dialog" onSubmit={(event) => { event.preventDefault(); void save() }}>
        <label className="aiws-field">{t('aiworkspace.datamode.macroName')}
          <input autoFocus autoComplete="off" data-testid="aiws-new-macro-title" value={title} disabled={busy} aria-invalid={invalidName}
            maxLength={128 - t('aiworkspace.data.default.wishResult', { name: '' }).length} onChange={(event) => { setTitle(event.target.value); setError(null) }} />
        </label>
        <label className="aiws-field">{t('aiworkspace.uimacro.new.kind')}
          <select data-testid="aiws-new-macro-kind" value={kind} disabled={busy} onChange={(event) => choose(event.target.value as Kind)}>
            {Object.entries(KINDS).map(([k, label]) => <option key={k} value={k}>{t(label)}</option>)}
          </select>
        </label>
        <label className="aiws-field">{t('aiworkspace.datamode.page.code')}
          <textarea className="aiws-wish-code-edit" rows={12} dir="ltr" spellCheck={false} data-testid="aiws-new-macro-code" value={source}
            disabled={busy} onChange={(event) => setSource(event.target.value)} />
        </label>
        <div className="aiws-muted">{t(kind === 'data' ? 'aiworkspace.datamode.macroHint' : 'aiworkspace.uimacro.new.hint')}</div>
        {(reason || error) && <div className="aiws-error" role="alert">{reason ?? error}</div>}
        <div className="aiws-dialog-actions">
          <span className="aiws-grow" />
          <button type="button" disabled={busy} data-testid="aiws-new-macro-cancel" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
          <button type="submit" disabled={disabled} className="is-primary" data-testid="aiws-new-macro-save">{t('aiworkspace.data.tree.create')}</button>
        </div>
      </form>
    </WishDialog>
  )
}
