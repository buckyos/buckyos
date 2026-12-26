import { Button, Checkbox, Dialog, DialogActions, DialogContent, DialogTitle, FormControlLabel } from '@mui/material'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import type { FileItem } from '../data/FolderReader'
import type { ConflictChoice, OperationResult } from '../data/folderOps'
import type { ConflictRequest, BatchTask } from '../data/operationFeedback'
import { formatBytes, formatDate } from '../fileDisplay'

export interface DeleteRequest {
  items: FileItem[]
  location: string
  references: boolean
  submit: () => void
}
export function DeleteDialog({ request, onClose }: { request: DeleteRequest | null; onClose: () => void }) {
  const { t } = useI18n()
  if (!request) return null
  const title = request.references ? t('filebrowser.actions.removeFromCollection', 'Remove from collection') : t('filebrowser.operation.permanentDelete', 'Permanently delete')
  return <Dialog open onClose={onClose} maxWidth="sm" fullWidth data-testid="delete-dialog">
    <DialogTitle>{title} · {request.items.length}</DialogTitle>
    <DialogContent>
      <p className="break-all text-sm">{request.location}</p>
      <ul className="my-3 max-h-48 overflow-auto">{request.items.map((item) => <li className="break-all py-1" key={item.key}>{item.entry.name}</li>)}</ul>
      <p>{request.references ? t('filebrowser.operation.refsRemain', 'Original files remain in their folders.') : t('filebrowser.operation.cannotUndo', 'This cannot be undone. There is no recycle bin on this server.')}</p>
      {!request.references && request.items.some((item) => item.entry.kind === 'folder') && <p className="mt-2 font-semibold">{t('filebrowser.operation.folderContents', 'All contents of the selected folders will also be permanently deleted.')}</p>}
      {!request.references && request.items.some((item) => item.entry.appDocument) && <p className="mt-2" data-testid="delete-app-documents">{t('filebrowser.operation.appDocuments', 'The App loses this too. Shares you made keep working until you stop them in My Content, and older versions the App keeps stay in its storage.')}</p>}
    </DialogContent>
    <DialogActions><Button onClick={onClose}>{t('common.cancel', 'Cancel')}</Button><Button color="error" onClick={() => { onClose(); request.submit() }}>{title}</Button></DialogActions>
  </Dialog>
}
export function ConflictDialog({ request }: { request: ConflictRequest | null }) {
  const { t, locale } = useI18n()
  const [apply, setApply] = useState(false)
  if (!request) return null
  const choose = (choice: ConflictChoice) => { request.resolve(choice, apply); setApply(false) }
  return <Dialog open onClose={() => choose('cancel')} maxWidth="sm" fullWidth data-testid="conflict-dialog">
    <DialogTitle>{t('filebrowser.operation.conflictTitle', 'A name already exists')}</DialogTitle>
    <DialogContent>
      <p className="break-all">{request.targetPath}</p>
      <table className="my-4 w-full text-left text-sm"><thead><tr><th>{t('filebrowser.operation.source', 'Source')}</th><th>{t('filebrowser.operation.destination', 'Destination')}</th></tr></thead><tbody>
        <tr>{[request.source, request.target].map((entry, i) => <td key={i} className="max-w-48 break-all p-2 align-top"><strong>{entry.name}</strong><p>{t(`filebrowser.kind.${entry.kind}`, entry.kind)}</p><p>{entry.kind === 'folder' ? t('filebrowser.meta.notCalculated', 'Not calculated') : formatBytes(entry.sizeBytes, locale)}</p><p>{formatDate(entry.modifiedAt, locale)}</p></td>)}</tr>
      </tbody></table>
      {(request.source.kind === 'folder' || request.target.kind === 'folder') && <p>{t('filebrowser.operation.noMerge', 'Folders will be kept separately. Their contents will not be merged.')}</p>}
      <FormControlLabel control={<Checkbox checked={apply} onChange={(_, checked) => setApply(checked)} />} label={t('filebrowser.operation.applyConflicts', 'Apply to remaining conflicts of this type')} />
    </DialogContent>
    <DialogActions className="flex-wrap"><Button onClick={() => choose('cancel')}>{t('filebrowser.operation.cancelRemaining', 'Cancel remaining')}</Button><Button onClick={() => choose('skip')}>{t('filebrowser.operation.skip', 'Skip')}</Button><Button variant="contained" onClick={() => choose('keep-both')}>{t('filebrowser.operation.keepBoth', 'Keep both')}</Button></DialogActions>
  </Dialog>
}
export function BatchResults({ task, onClose }: { task: BatchTask | null; onClose: () => void }) {
  const { t } = useI18n()
  const [expanded, setExpanded] = useState(true)
  if (!task) return null
  const count = (status: OperationResult['status']) => task.summary?.[status] ?? task.results.filter((result) => result.status === status).length
  const failed = count('failed')
  return <div data-testid="batch-results" className="absolute bottom-10 left-3 z-30 max-h-[55%] w-[min(432px,calc(100%-24px))] overflow-auto rounded-[12px] border border-[color:var(--files-hairline)] bg-[color:var(--cp-surface-opaque)] px-3 pb-3 pt-2 text-[13px] text-[color:var(--cp-text)] shadow-[var(--cp-panel-shadow)]" aria-live="polite">
    <div className="flex items-center gap-2"><button type="button" className="min-h-8 min-w-0 flex-1 truncate text-left font-medium tabular-nums" onClick={() => setExpanded(!expanded)}>{task.title} · {task.summary ? task.total - task.summary.pending : task.results.length}/{task.total}</button><button type="button" onClick={task.running ? task.cancel : onClose} className="files-btn files-btn-ghost !px-2">{task.cancelling ? t('filebrowser.operation.cancelling', 'Cancelling…') : task.running ? t('filebrowser.operation.cancelRemaining', 'Cancel remaining') : t('common.close', 'Close')}</button></div>
    <p className="text-[12px] tabular-nums text-[color:var(--cp-muted)]">{t('filebrowser.operation.counts', '{{success}} succeeded · {{failed}} failed · {{skipped}} skipped · {{cancelled}} cancelled', { success: count('success'), failed, skipped: count('skipped'), cancelled: count('cancelled') })}</p>
    {expanded && <ul className="mt-2 max-h-48 overflow-auto">{task.results.map((result, i) => <li key={i} className="break-all border-t border-[color:var(--files-hairline)] py-2" data-status={result.status}><span className="font-medium">{result.entry.name}</span> <span className="text-[color:var(--cp-muted)]">· {t(`filebrowser.operation.${result.status}`, result.status)}</span><p className="mt-0.5 font-[family-name:var(--files-mono)] text-[12px] text-[color:var(--cp-muted)]">{result.entry.path}{result.targetPath ? ` → ${result.targetPath}` : ''}</p>{result.error && <p className="mt-0.5 text-[12px] text-[color:var(--cp-danger)]">{t(result.error.messageKey, result.error.fallback)}</p>}{result.targetPath && task.reveal && result.status === 'success' && <button type="button" className="files-btn files-btn-ghost mt-1 !min-h-7 !px-2 !text-[12px]" onClick={() => task.reveal?.(result.targetPath!)}>{t('filebrowser.operation.locateCopy', 'Locate copy')}</button>}</li>)}</ul>}
    {task.summary && task.summary.bytes > 0 && <p className="mt-1 text-[12px] tabular-nums text-[color:var(--cp-muted)]">{t('filebrowser.operation.copiedBytes', '{{bytes}} copied', { bytes: formatBytes(task.summary.bytes) })}</p>}
    {task.taskId && <p className="mt-1 break-all font-[family-name:var(--files-mono)] text-[12px] text-[color:var(--cp-muted)]" data-testid="copy-task-id">{task.taskId}</p>}
    {task.loadMore && <Button size="small" onClick={() => void task.loadMore?.()}>{t('filebrowser.operation.loadMore', 'Load more')}</Button>}
    {!task.running && (failed > 0 || count('cancelled') > 0) && <Button size="small" onClick={task.retry}>{t('filebrowser.operation.retryFailed', 'Retry failed items')}</Button>}
  </div>
}
