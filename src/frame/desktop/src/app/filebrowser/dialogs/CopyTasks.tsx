import { ListTodo, Upload, XCircle } from 'lucide-react'
import { useCopyTasks } from './useCopyTasks'

/** The status-bar slot for copy tasks. */
export function CopyTasks(props: { ownerId?: string; reveal: (path: string) => void; onShowTransfers?: () => void }) {
  const { available, label, state, activate, dialog } = useCopyTasks(props)
  const tone = state === 'failed' ? 'text-[color:var(--files-warning-ink)]' : 'text-[color:var(--cp-muted)]'
  if (!available) return null
  return <>
    <button type="button" data-testid="copy-tasks" data-transfer-state={state} className={`inline-flex h-6 min-w-0 items-center gap-1 rounded-[6px] px-1.5 text-[12px] tabular-nums ${tone} hover:bg-[color:var(--files-hover)] hover:text-[color:var(--cp-text)]`} onClick={activate}>
      {state === 'idle' ? <ListTodo size={14} className="shrink-0" /> : state === 'failed' ? <XCircle size={14} className="shrink-0" /> : <Upload size={14} className="shrink-0" />}
      <span className="min-w-0 truncate">{label}</span>
    </button>
    {dialog}
  </>
}
