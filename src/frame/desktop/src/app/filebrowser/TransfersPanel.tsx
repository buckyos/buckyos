/**
 * Floating transfer list — renders the §4.7 TransferTask contract: stage +
 * determinate progress while running, retry/cancel context on failure, and
 * settled tasks stay dismissable until cleared. Downloads (§4.11) come first.
 *
 * The header × only hides the panel; tasks keep running and the status bar
 * carries their progress. New tasks bring the panel back.
 */

import { useSyncExternalStore } from 'react'
import { CheckCircle2, RotateCcw, Upload, X, XCircle } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import type { TransferStatus, TransferTask } from './data/state'
import { downloadStore, isDownloadRunning } from './data/downloads'
import { isTransferRunning, transferStore } from './data/transfers'
import { DownloadRow } from './DownloadRow'
import { lastTransferSeq, type TransfersPanelState } from './useTransfers'
import { formatBytes } from './fileDisplay'

const STAGE_LABEL: Record<TransferStatus, { key: string; fallback: string }> = {
  queued: { key: 'filebrowser.transfer.stage.queued', fallback: 'Queued' },
  hashing: { key: 'filebrowser.transfer.stage.hashing', fallback: 'Preparing' },
  probing: { key: 'filebrowser.transfer.stage.probing', fallback: 'Checking destination' },
  uploading: { key: 'filebrowser.transfer.stage.uploading', fallback: 'Uploading' },
  committing: { key: 'filebrowser.transfer.stage.committing', fallback: 'Saving' },
  success: { key: 'filebrowser.transfer.stage.success', fallback: 'Done' },
  error: { key: 'filebrowser.transfer.stage.error', fallback: 'Failed' },
  cancelled: { key: 'filebrowser.transfer.stage.cancelled', fallback: 'Cancelled' },
  skipped: { key: 'filebrowser.operation.skipped', fallback: 'Skipped' },
}

const baseName = (path: string) => path.slice(path.lastIndexOf('/') + 1)

function TaskRow({ task, onOpenTarget }: { task: TransferTask; onOpenTarget?: (path: string) => void }) {
  const { t, locale } = useI18n()
  const stage = STAGE_LABEL[task.status] ?? STAGE_LABEL.queued
  const running = isTransferRunning(task.status)
  const percent =
    task.totalBytes > 0 ? Math.round((task.bytesSent / task.totalBytes) * 100) : 0
  const renamed = [...(task.candidate.renamed ?? []), ...(task.renamed ?? [])]

  return (
    <div className="px-3 py-2" data-testid={`transfer-${task.status}`}>
      <div className="flex items-center gap-2">
        {task.status === 'success' ? (
          <CheckCircle2 size={16} className="shrink-0 text-[color:var(--cp-success)]" />
        ) : task.status === 'error' ? (
          <XCircle size={16} className="shrink-0 text-[color:var(--files-warning-ink)]" />
        ) : (
          <Upload size={16} className="shrink-0 text-[color:var(--cp-muted)]" />
        )}
        <span className="min-w-0 flex-1 truncate text-[13px] text-[color:var(--cp-text)]">
          {task.candidate.name}
        </span>
        <span className="shrink-0 text-[12px] text-[color:var(--cp-muted)]">
          {t(stage.key, stage.fallback)}
        </span>
        {task.status === 'error' || task.status === 'cancelled' ? (
          task.error?.retryable !== false ? (
            <button
              type="button"
              onClick={() => transferStore.retry(task.id)}
              aria-label={t('filebrowser.retry', 'Retry')}
              className="files-icon-btn !h-6 !min-w-6 !p-0"
            >
              <RotateCcw size={14} />
            </button>
          ) : null
        ) : null}
        {running ? (
          <button
            type="button"
            onClick={() => transferStore.cancel(task.id)}
            aria-label={t('common.cancel', 'Cancel')}
            className="files-icon-btn !h-6 !min-w-6 !p-0"
          >
            <X size={14} />
          </button>
        ) : (
          <button
            type="button"
            onClick={() => transferStore.dismiss(task.id)}
            aria-label={t('common.close', 'Close')}
            className="files-icon-btn !h-6 !min-w-6 !p-0"
          >
            <X size={14} />
          </button>
        )}
      </div>
      <button type="button" className="mt-0.5 block min-h-6 max-w-full truncate pl-6 text-left text-[12px] text-[color:var(--cp-muted)] hover:text-[color:var(--cp-text)] hover:underline" onClick={() => onOpenTarget?.(task.committedEntry?.path ?? `${task.targetUrl}/${task.candidate.name}`)}>{task.targetUrl}{task.status === 'success' ? ` · ${t('filebrowser.operation.openLocation', 'Open location')}` : ''}</button>
      {running ? (
        <div className="mt-1.5 flex items-center gap-2 pl-6">
          <div className="h-1 flex-1 overflow-hidden rounded-[2px] bg-[color:color-mix(in_srgb,var(--cp-border)_55%,transparent)]">
            <div
              className="h-full w-full origin-left rounded-[2px] transition-transform duration-200"
              style={{ transform: `scaleX(${percent / 100})`, background: 'var(--cp-accent)' }}
            />
          </div>
          <span className="shrink-0 text-[12px] tabular-nums text-[color:var(--cp-muted)]">
            {formatBytes(task.bytesSent, locale)} / {formatBytes(task.totalBytes, locale)}
          </span>
        </div>
      ) : null}
      {renamed.length ? (
        <p className="mt-0.5 truncate pl-6 text-[12px] text-[color:var(--cp-muted)]" title={renamed.map(entry => `${entry.from} → ${entry.to}`).join('\n')} data-testid="transfer-renamed">
          {t('filebrowser.transfer.renamed', 'Renamed to work on every system: {{names}}', {
            names: renamed.slice(0, 3).map(entry => `${baseName(entry.from)} → ${baseName(entry.to)}`).join(', ') + (renamed.length > 3 ? ` +${renamed.length - 3}` : ''),
          })}
        </p>
      ) : null}
      {task.status === 'error' && task.error ? (
        <p className="mt-1 pl-6 text-[12px] text-[color:var(--files-warning-ink)]">
          {t(task.error.messageKey, task.error.fallback, { name: task.candidate.name })}
        </p>
      ) : null}
    </div>
  )
}

export function TransfersPanel({ onOpenTarget, panel }: { onOpenTarget?: (path: string) => void; panel: TransfersPanelState }) {
  const { t } = useI18n()
  useSyncExternalStore(transferStore.subscribe, transferStore.snapshot)
  const downloads = useSyncExternalStore(downloadStore.subscribe, downloadStore.tasks)
  const tasks = transferStore.tasks()
  if (!tasks.length && !downloads.length) return null
  if (panel.hiddenAt !== null && lastTransferSeq() <= panel.hiddenAt) return null

  const activeDownloads = downloads.filter(isDownloadRunning)
  const active = tasks.filter((task) => isTransferRunning(task.status)).length + activeDownloads.length
  const completed = tasks.filter((task) => task.status === 'success')
  const completedDownloads = downloads.filter((task) => task.phase === 'done')
  const cancelAll = () => {
    tasks.forEach((task) => transferStore.cancel(task.id))
    activeDownloads.forEach((task) => downloadStore.cancel(task.id))
  }
  const clearCompleted = () => {
    completed.forEach((task) => transferStore.dismiss(task.id))
    completedDownloads.forEach((task) => downloadStore.dismiss(task.id))
  }
  const actionClass = 'files-btn files-btn-ghost !min-h-7 shrink-0 !px-2 !text-[12px]'

  return (
    <div
      className="absolute bottom-20 right-3 z-30 w-[min(320px,calc(100%-24px))] overflow-hidden rounded-[12px] border border-[color:var(--files-hairline)] bg-[color:var(--cp-surface-opaque)] shadow-[var(--cp-panel-shadow)]"
      data-testid="transfers-panel"
    >
      <div className="flex min-h-10 items-center gap-1 border-b border-[color:var(--files-hairline)] pl-3 pr-2.5">
        <span className="mr-1 shrink-0 text-[13px] font-medium tabular-nums text-[color:var(--cp-text)]">
          {active
            ? t('filebrowser.transfer.titleCount', 'Transfers ({{count}})', { count: active })
            : t('filebrowser.transfer.title', 'Transfers')}
        </span>
        {active ? <button type="button" className={actionClass} onClick={cancelAll}>{t('filebrowser.transfer.cancelAll', 'Cancel all')}</button> : null}
        {completed.length + completedDownloads.length ? <button type="button" className={actionClass} onClick={clearCompleted}>{t('filebrowser.transfer.clearCompleted', 'Clear completed')}</button> : null}
        <button
          type="button"
          onClick={panel.hide}
          aria-label={t('filebrowser.transfer.hide', 'Close panel')}
          title={t('filebrowser.transfer.hide', 'Close panel')}
          className="files-icon-btn ml-auto !h-7 !min-w-7 !p-0"
          data-testid="transfers-hide"
        >
          <X size={16} />
        </button>
      </div>
      <div className="max-h-[40vh] divide-y divide-[color:var(--files-hairline)] overflow-y-auto">
        {downloads.map((task) => <DownloadRow key={task.id} task={task} />)}
        {tasks.map((task) => (
          <TaskRow key={task.id} task={task} onOpenTarget={onOpenTarget} />
        ))}
      </div>
    </div>
  )
}
