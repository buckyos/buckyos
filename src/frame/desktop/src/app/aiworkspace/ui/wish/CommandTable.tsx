/* The custom commands of a workspace: a name the macros use, and the command line it starts. */

import { useState } from 'react'
import { Plus, Trash2 } from 'lucide-react'
import { ServiceFailure } from '../../api/client'
import { describeError } from '../../api/session'
import type { Json, WorkspaceCommands } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { WishDialog } from './confirm'
import { rowProblem, rowsOf, tableOf, type RowProblem } from './commandGrants'
import { macroChanged } from './commandRuns'
import './commandRuns.css'

const PROBLEM: Record<RowProblem, string> = {
  dot: 'aiworkspace.devicerun.table.dot', name: 'aiworkspace.devicerun.table.badName', twice: 'aiworkspace.devicerun.table.twice', quote: 'aiworkspace.devicerun.table.quote',
}

export function CommandTable({ data, onBack }: { data: WorkspaceCommands; onBack: () => void }) {
  const store = useStore()
  const { t, list } = useAiwsText()
  const [rows, setRows] = useState(() => rowsOf(data))
  const [revision, setRevision] = useState(data.revision)
  const [tried, setTried] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const change = (id: number, patch: { name?: string; line?: string }) => setRows((before) => before.map((row) => (row.id === id ? { ...row, ...patch } : row)))
  const save = async () => {
    setTried(true)
    if (rows.some((row) => rowProblem(rows, row))) return
    setBusy(true)
    setError(null)
    try {
      await store.session.delegatedMacro('macro.set_commands', { revision, commands: tableOf(rows) as unknown as Json })
      macroChanged(store)
      onBack()
    } catch (e) {
      setError(describeError(e))
      if (e instanceof ServiceFailure && e.subCode === 'GRANTS_CHANGED') {
        const now = await store.session.delegatedMacro('macro.commands', {}).catch(() => null)
        if (now) { setRows(rowsOf(now)); setRevision(now.revision) }
      }
    } finally {
      setBusy(false)
    }
  }
  return (
    <WishDialog title={t('aiworkspace.devicerun.table.title')} kind="command-table" onClose={() => { if (!busy) onBack() }} actions={<>
      <button type="button" data-testid="aiws-table-back" disabled={busy} onClick={onBack}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-table-save" disabled={busy} onClick={() => { void save() }}>{t('aiworkspace.common.save')}</button>
    </>}>
      <div className="aiws-muted">{t('aiworkspace.devicerun.table.hint')}</div>
      {rows.length > 0 && (
        <div className="aiws-dr-table" role="group" aria-label={t('aiworkspace.devicerun.table.title')}>
          <span className="aiws-props-label" aria-hidden="true">{t('aiworkspace.devicerun.table.name')}</span>
          <span className="aiws-props-label" aria-hidden="true">{t('aiworkspace.devicerun.table.line')}</span>
          {rows.map((row) => {
            const problem = tried || row.name.includes('.') ? rowProblem(rows, row) : null
            const used = row.usedBy.length > 0
            return (
              <div key={row.id} className="aiws-dr-table-row" data-testid="aiws-table-row" data-command={row.name}>
                <input value={row.name} readOnly={used} disabled={busy} spellCheck={false} autoCapitalize="off" maxLength={64} aria-label={t('aiworkspace.devicerun.table.name')} aria-invalid={problem !== null && problem !== 'quote'} data-field="name"
                  onChange={(e) => change(row.id, { name: e.target.value })} />
                <input value={row.line} disabled={busy} spellCheck={false} autoCapitalize="off" maxLength={1024} aria-label={t('aiworkspace.devicerun.table.line')} placeholder={row.name} aria-invalid={problem === 'quote'} data-field="line"
                  onChange={(e) => change(row.id, { line: e.target.value })} />
                {used ? <span /> : (
                  <button type="button" className="aiws-tool" data-testid="aiws-table-remove" disabled={busy} aria-label={t('aiworkspace.devicerun.table.remove', { name: row.name })} title={t('aiworkspace.devicerun.table.remove', { name: row.name })}
                    onClick={() => setRows((before) => before.filter((other) => other.id !== row.id))}><Trash2 size={16} aria-hidden="true" /></button>
                )}
                {problem ? <span className="aiws-error aiws-dr-table-note" role="alert" data-testid="aiws-table-problem">{t(PROBLEM[problem])}</span>
                  : used && <span className="aiws-muted aiws-dr-table-note">{t('aiworkspace.devicerun.table.usedBy', { names: list(row.usedBy) })}</span>}
              </div>
            )
          })}
        </div>
      )}
      <div><button type="button" className="aiws-link aiws-dr-add" data-testid="aiws-table-add" disabled={busy}
        onClick={() => setRows((before) => [...before, { id: Math.max(-1, ...before.map((row) => row.id)) + 1, name: '', line: '', usedBy: [] }])}><Plus size={14} aria-hidden="true" /> {t('aiworkspace.devicerun.table.add')}</button></div>
      {error && <div className="aiws-error" role="alert" data-testid="aiws-table-error">{error}</div>}
    </WishDialog>
  )
}
