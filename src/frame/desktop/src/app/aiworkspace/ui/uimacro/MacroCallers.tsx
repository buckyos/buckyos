import { useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { entityLabel } from '../sources/dataOps'
import { useMacroCallers } from './callers'

/** The Blocks a change of this macro reaches; nothing when no button uses it. */
export function MacroCallers({ wishId, onSaveCopy, busy }: { wishId: string; onSaveCopy?: () => void; busy?: boolean }) {
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  const callers = useMacroCallers(wishId)
  if (!callers?.length) return null
  return (
    <details className="aiws-ui-callers" data-testid="aiws-ui-callers" data-count={callers.length} open={Boolean(onSaveCopy)}>
      <summary>{t('aiworkspace.uimacro.callers.title', { count: callers.length })}</summary>
      <ul>
        {callers.map((c) => (
          <li key={`${c.block.entity_id}/${c.event}/${c.how}`}>
            <button type="button" className="aiws-link" onClick={() => ui.openEntity(c.block.entity_id)}>{c.block.title || entityLabel(c.block)}</button>
            {' '}<span className="aiws-muted">{[c.surface && entityLabel(c.surface), t(c.how === 'runs' ? 'aiworkspace.uimacro.callers.runs' : 'aiworkspace.uimacro.callers.calls')].filter(Boolean).join(' · ')}</span>
          </li>
        ))}
      </ul>
      {onSaveCopy && <>
        <div className="aiws-muted">{t('aiworkspace.uimacro.callers.hint')}</div>
        <button type="button" data-testid="aiws-wish-program-copy" disabled={busy} onClick={onSaveCopy}>{t('aiworkspace.uimacro.callers.copy')}</button>
      </>}
    </details>
  )
}
