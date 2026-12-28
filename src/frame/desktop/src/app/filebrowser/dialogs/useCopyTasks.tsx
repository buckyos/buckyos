import { Button, Dialog, DialogActions, DialogContent, DialogTitle } from '@mui/material'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { formatBytes } from '../fileDisplay'
import { useTransferSummary } from '../useTransfers'
import { folderOps, type BatchOptions, type OperationResult } from '../data/folderOps'
import { operationFeedback } from '../data/operationFeedback'
import { toUiError } from '../data/state'

/**
 * Copy tasks of a window and its uploads: while uploads run (or some failed) the entry shows their progress and opens
 * the transfers panel instead of the list of copy tasks. The desktop status bar draws it as a button; on a phone it is
 * an item of the title row's "more" menu.
 */
export function useCopyTasks({ ownerId, reveal, onShowTransfers }: { ownerId?: string; reveal: (path: string) => void; onShowTransfers?: () => void }) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const transfer = useTransferSummary()
  const percent = transfer.totalBytes > 0 ? Math.floor((transfer.bytesSent / transfer.totalBytes) * 100) : null
  const transferState = transfer.active ? 'active' : transfer.failed ? 'failed' : 'idle'
  const transferText = transferState === 'active'
    ? [
        t('filebrowser.transfer.statusActive', 'Transferring {{count}}', { count: transfer.active }),
        percent !== null ? `${percent}%` : null,
        transfer.bytesPerSecond !== null ? `${formatBytes(Math.round(transfer.bytesPerSecond))}/s` : null,
      ].filter(Boolean).join(' · ')
    : transferState === 'failed'
      ? t('filebrowser.transfer.statusFailed', 'Transfers failed: {{count}}', { count: transfer.failed })
      : null
  const [tasks, setTasks] = useState<{ task_id: string; name: string; phase: string }[]>([])
  const [error, setError] = useState<ReturnType<typeof toUiError> | null>(null)
  const refresh = async () => {
    try { setTasks(await folderOps().listCopies?.() ?? []); setError(null) } catch (error) { setError(toUiError(error)) }
  }
  const view = async (taskId: string, retry = false) => {
    if (operationFeedback.isRunning()) return
    setOpen(false)
    const operationKey = crypto.randomUUID()
    const controller = new AbortController()
    let currentId = taskId
    const options: BatchOptions = {
      signal: controller.signal,
      retryOf: retry ? taskId : undefined,
      onProgress: (results) => operationFeedback.setBatchTask((task) => task?.operationKey === operationKey ? { ...task, results } : task),
      onTask: (next) => { currentId = next.taskId; operationFeedback.setBatchTask((task) => task?.operationKey === operationKey ? { ...task, ...next } : task) },
      onCopyConflict: (conflict) => operationFeedback.requestConflict(conflict, ownerId),
    }
    operationFeedback.setBatchTask({ operationKey, ownerId, taskId, title: t('filebrowser.actions.copyTo', 'Copy to'), total: 0, results: [], running: true, reveal, cancel: () => { controller.abort(); operationFeedback.setBatchTask((task) => task ? { ...task, cancelling: true } : task) }, retry: () => {} })
    try {
      const results: OperationResult[] = retry ? await folderOps().copyEntries([], '', options) : await folderOps().resumeCopy!(taskId, options)
      operationFeedback.setBatchTask((task) => task ? { ...task, results, running: false, cancelling: false, retry: () => void view(currentId, true) } : task)
    } catch (error) {
      setError(toUiError(error))
      operationFeedback.setBatchTask((task) => task ? { ...task, running: false, cancelling: false } : task)
      setOpen(true)
    }
  }
  const showTransfers = transferText !== null && onShowTransfers !== undefined
  const label = showTransfers ? transferText : t('filebrowser.operation.copyTasks', 'Copy tasks')
  const activate = () => {
    if (showTransfers) onShowTransfers()
    else { setOpen(true); void refresh() }
  }
  const dialog = (
    <Dialog open={open} onClose={() => setOpen(false)} fullWidth maxWidth="sm" data-testid="copy-tasks-dialog">
      <DialogTitle>{t('filebrowser.operation.copyTasks', 'Copy tasks')}</DialogTitle>
      <DialogContent>
        {error && <p role="alert">{t(error.messageKey, error.fallback)}</p>}
        {!tasks.length && <p>{t('filebrowser.operation.noCopyTasks', 'No submitted copy tasks')}</p>}
        {tasks.map((task) => <div key={task.task_id} className="border-b py-2"><p>{task.name} · {task.phase}</p><p className="break-all text-xs">{task.task_id}</p><Button disabled={operationFeedback.isRunning()} onClick={() => void view(task.task_id)}>{t('filebrowser.operation.viewTask', 'View task')}</Button></div>)}
      </DialogContent>
      <DialogActions><Button onClick={() => void refresh()}>{t('filebrowser.topbar.refresh', 'Refresh')}</Button><Button onClick={() => setOpen(false)}>{t('common.close', 'Close')}</Button></DialogActions>
    </Dialog>
  )
  return {
    /** Nothing to show: no uploads to report and no service that keeps copy tasks. */
    available: showTransfers || !!folderOps().listCopies,
    label,
    state: showTransfers ? transferState : 'idle',
    activate,
    dialog,
  }
}
