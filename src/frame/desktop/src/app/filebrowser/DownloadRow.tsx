/** A download of the transfers panel (UI_DATAMODEL.md §4.11): what it is doing, and what the result does not contain. */

import type { ReactNode } from 'react'
import { CheckCircle2, CircleAlert, Download, RotateCcw, X, XCircle } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import { downloadStore, isDownloadRunning, type DownloadIssue, type DownloadPhase, type DownloadTask } from './data/downloads'
import { formatBytes } from './fileDisplay'

const PHASE_LABEL: Record<DownloadPhase, { key: string; fallback: string }> = {
  queued: { key: 'filebrowser.transfer.stage.queued', fallback: 'Queued' },
  counting: { key: 'filebrowser.download.phase.counting', fallback: 'Counting' },
  packing: { key: 'filebrowser.download.phase.packing', fallback: 'Packing' },
  writing: { key: 'filebrowser.download.phase.writing', fallback: 'Downloading' },
  waiting: { key: 'filebrowser.download.phase.waiting', fallback: 'Waiting for the connection' },
  review: { key: 'filebrowser.download.phase.review', fallback: 'Incomplete' },
  done: { key: 'filebrowser.transfer.stage.success', fallback: 'Done' },
  failed: { key: 'filebrowser.transfer.stage.error', fallback: 'Failed' },
  cancelled: { key: 'filebrowser.transfer.stage.cancelled', fallback: 'Cancelled' },
}

const REASONS: Record<string, string> = {
  name: 'Its name cannot be used',
  unreadable: 'It cannot be read',
  denied: 'You do not have access to this item',
  broken_link: 'The link leads nowhere',
  directory_link: 'Links to folders are not followed',
  special: 'It is not a file',
  offline: 'Its storage is not connected',
  gone: 'It no longer exists',
  unsupported: 'It cannot be downloaded',
  changing: 'It keeps changing while it is read',
  write: 'It could not be written to this device',
}

function Issues({ title, issues, open }: { title: string; issues: DownloadIssue[]; open?: boolean }) {
  const { t } = useI18n()
  return (
    <details className="mt-1 pl-6 text-[12px] text-[color:var(--files-warning-ink)]" open={open} data-testid="download-issues">
      <summary className="cursor-pointer">{title}</summary>
      <ul className="mt-1 max-h-40 overflow-y-auto text-[color:var(--cp-muted)]">
        {issues.map(({ path, reason }) => (
          <li key={path} className="py-0.5">
            <span className="break-all text-[color:var(--cp-text)]">{path}</span>
            {' · '}
            {t(`filebrowser.download.reason.${reason}`, REASONS[reason] ?? REASONS.unsupported)}
          </li>
        ))}
      </ul>
    </details>
  )
}

export function DownloadRow({ task }: { task: DownloadTask }) {
  const { t, locale } = useI18n()
  const running = isDownloadRunning(task)
  const size = (bytes: number) => formatBytes(bytes, locale)
  const measured = task.phase === 'packing' || task.phase === 'writing' || (task.phase === 'waiting' && task.bytes > 0)
  const phase = PHASE_LABEL[task.phase]
  const limit = task.tooLarge
  const savable = task.way === 'zip' && !!task.url && (task.phase === 'done' || task.phase === 'review')
  const iconButton = (label: string, run: () => void, icon: ReactNode) => (
    <button type="button" onClick={run} aria-label={label} title={label} className="files-icon-btn !h-6 !min-w-6 !p-0">{icon}</button>
  )

  return (
    <div className="px-3 py-2" data-testid={`download-${task.phase}`}>
      <div className="flex items-center gap-2">
        {task.phase === 'failed' ? <XCircle size={16} className="shrink-0 text-[color:var(--files-warning-ink)]" />
          : task.phase === 'review' || (task.phase === 'done' && task.omitted.length) ? <CircleAlert size={16} className="shrink-0 text-[color:var(--files-warning-ink)]" />
            : task.phase === 'done' ? <CheckCircle2 size={16} className="shrink-0 text-[color:var(--cp-success)]" />
              : <Download size={16} className="shrink-0 text-[color:var(--cp-muted)]" />}
        <span className="min-w-0 flex-1 truncate text-[13px] text-[color:var(--cp-text)]" title={task.name}>{task.name}</span>
        <span className="shrink-0 text-[12px] text-[color:var(--cp-muted)]">{t(phase.key, phase.fallback)}</span>
        {task.canRetry && !running ? iconButton(t('filebrowser.retry', 'Retry'), () => downloadStore.retry(task.id), <RotateCcw size={14} />) : null}
        {running
          ? iconButton(t('common.cancel', 'Cancel'), () => downloadStore.cancel(task.id), <X size={14} />)
          : iconButton(t('common.close', 'Close'), () => downloadStore.dismiss(task.id), <X size={14} />)}
      </div>
      {task.phase === 'counting' || task.phase === 'done' ? (
        <p className="mt-0.5 pl-6 text-[12px] tabular-nums text-[color:var(--cp-muted)]">
          {t('filebrowser.download.counted', '{{count}} item(s) · {{size}}', { count: task.items, size: size(task.bytes) })}
        </p>
      ) : null}
      {measured ? (
        <div className="mt-1.5 flex items-center gap-2 pl-6">
          <div className="h-1 flex-1 overflow-hidden rounded-[2px] bg-[color:color-mix(in_srgb,var(--cp-border)_55%,transparent)]">
            <div className="h-full w-full origin-left rounded-[2px] transition-transform duration-200" style={{ transform: `scaleX(${task.bytes ? Math.min(1, task.doneBytes / task.bytes) : 0})`, background: 'var(--cp-accent)' }} />
          </div>
          <span className="shrink-0 text-[12px] tabular-nums text-[color:var(--cp-muted)]">{size(task.doneBytes)} / {size(task.bytes)}</span>
        </div>
      ) : null}
      {limit ? (
        <p className="mt-1 pl-6 text-[12px] text-[color:var(--files-warning-ink)]" data-testid="download-too-large">
          {t(limit.partial ? 'filebrowser.download.tooLargePartial' : 'filebrowser.download.tooLarge', limit.partial
            ? 'This selection has more than {{items}} items or {{size}}. One ZIP holds up to {{maxItems}} items and {{maxSize}}. Download it in smaller parts, or use the BuckyOS App.'
            : 'This selection has {{items}} items, {{size}}. One ZIP holds up to {{maxItems}} items and {{maxSize}}. Download it in smaller parts, or use the BuckyOS App.', {
            items: limit.items, size: size(limit.bytes), maxItems: limit.maxItems, maxSize: size(limit.maxBytes),
          })}
        </p>
      ) : task.error ? (
        <p className="mt-1 pl-6 text-[12px] text-[color:var(--files-warning-ink)]">
          {t(task.error.messageKey, task.error.fallback, Object.fromEntries(Object.entries(task.error.details ?? {}).map(([key, value]) => [key, key === 'needed' || key === 'free' ? size(Number(value)) : String(value)])))}
        </p>
      ) : null}
      {task.failed.length ? <Issues open issues={task.failed} title={t('filebrowser.download.failedItems', 'Not downloaded: {{count}}', { count: task.failed.length })} /> : null}
      {task.omitted.length ? <Issues open={task.phase === 'review'} issues={task.omitted} title={t('filebrowser.download.omitted', 'Not included: {{count}}', { count: task.omitted.length })} /> : null}
      {task.renamed.length ? (
        <details className="mt-1 pl-6 text-[12px] text-[color:var(--cp-muted)]" data-testid="download-renamed">
          <summary className="cursor-pointer">{t('filebrowser.download.renamed', 'Renamed for this device: {{count}}', { count: task.renamed.length })}</summary>
          <ul className="mt-1 max-h-40 overflow-y-auto">
            {task.renamed.map(({ from, to }) => <li key={from} className="break-all py-0.5">{from} → {to}</li>)}
          </ul>
        </details>
      ) : null}
      {savable ? (
        <div className="mt-1.5 pl-6">
          <button type="button" className="files-btn !min-h-7 !px-2 !text-[12px]" onClick={() => downloadStore.save(task.id)} data-testid="download-save">
            {task.phase === 'review' ? t('filebrowser.download.saveAnyway', 'Download without them') : t('filebrowser.download.save', 'Download')}
          </button>
        </div>
      ) : null}
    </div>
  )
}
