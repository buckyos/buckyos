import { useEffect, useRef, useState, type ReactNode } from 'react'
import { FolderOpen, Download, CircleCheck } from 'lucide-react'
import { createDownloadTask } from '../api/downloads'
import { filenameFromUrl, listMockDownloads, mockDownloadState } from '../api/downloads_mock'
import { createTaskWatchSource } from '../api/task_mgr'
import { useWindowDialog, WindowDialogProvider } from '../desktop/windows/dialogs'
import { useI18n } from '../i18n/provider'
import { getBootIdentity } from '../sso/identity'
import { isMockRuntime } from '../runtime'
import { pickZoneFolder, readableZoneFolder } from './app_installer/pick'

type Props = { params: Record<string, string>, switchZone: ReactNode }
type Progress = { completed?: number, total?: number, path?: string, mime?: string, error?: string }

function privateHost(host: string): boolean {
  const mapped = /^\[::ffff:([a-f0-9]+):([a-f0-9]+)\]$/i.exec(host)
  if (mapped) {
    const pair = parseInt(mapped[1], 16)
    return privateHost(`${pair >> 8}.${pair & 255}.0.0`)
  }
  if (/^\[f[cd]/i.test(host) || host.endsWith('.local') || host.endsWith('.lan')) return true
  if (!/^\d+\.\d+\.\d+\.\d+$/.test(host)) return false
  const [a, b] = host.split('.').map(Number)
  return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 100 && b >= 64 && b <= 127)
}

function SaveForm({ params, switchZone }: Props) {
  const { t } = useI18n()
  const dialog = useWindowDialog()
  const url = new URL(params.url)
  const identity = getBootIdentity()
  const home = identity.kind === 'account' ? '/home/' + identity.user_id : ''
  const [filename, setFilename] = useState(() => params.name || filenameFromUrl(params.url))
  const [dir, setDir] = useState<string>()
  const [taskId, setTaskId] = useState<string>()
  const [progress, setProgress] = useState<Progress>({})
  const [pending, setPending] = useState(false)
  const submitted = useRef(false)
  const locked = pending || !!taskId
  const valid = !!filename.trim() && !/[/\\\p{Cc}]|^\.+$/u.test(filename.trim()) && new TextEncoder().encode(filename.trim()).length <= 200
  const choose = async () => {
    const picked = await pickZoneFolder(dialog, t('invoke.folder'), { writable: true })
    if (!picked) return
    const folder = readableZoneFolder(picked).slice('cyfs://'.length)
    if (!isMockRuntime() && folder !== home && !folder.startsWith(home + '/')) {
      setProgress({ error: t('invoke.home') })
      return
    }
    setProgress({})
    setDir(folder)
  }
  const submit = async () => {
    if (submitted.current || !valid) return
    submitted.current = true
    setPending(true)
    setProgress({})
    try {
      setTaskId(await createDownloadTask({ url: params.url, filename, dir }))
    } catch (error) {
      submitted.current = false
      setProgress({ error: String(error) })
    } finally { setPending(false) }
  }
  useEffect(() => {
    if (!taskId) return
    const source = createTaskWatchSource()
    let live = true
    let timer: number
    const read = async () => {
      let next: Progress
      try {
        if (isMockRuntime()) {
          const task = listMockDownloads().find(d => d.taskId === taskId)!
          const state = mockDownloadState(task, Date.now())
          next = { completed: state.completedBytes, total: task.totalBytes, error: state.outcome === 'Canceled' ? t('invoke.failed') : state.error,
            path: state.outcome === 'Succeeded' ? `${task.dir || '/home/self/Downloads'}/${task.filename}` : undefined }
        } else {
          const task = await source.getTask(taskId)
          const bytes = (task.progress as { bytes?: Progress } | undefined)?.bytes
          const result = task.result as { local_path?: string, output?: { content_type?: string } } | undefined
          next = { completed: bytes?.completed, total: bytes?.total }
          if (task.phase === 'Terminal') {
            if (task.outcome === 'Succeeded' && result?.local_path) {
              next.path = result.local_path
              next.mime = result.output?.content_type
            } else next.error = task.error?.message || t('invoke.failed')
          }
        }
      } catch { next = { error: t('invoke.failed') } }
      if (!live) return
      setProgress(next)
      if (!next.path && !next.error) timer = window.setTimeout(read, 850)
    }
    void read()
    return () => { live = false; window.clearTimeout(timer) }
  }, [taskId, t])
  const pct = progress.total ? Math.min(100, Math.floor(100 * (progress.completed || 0) / progress.total)) : undefined
  const folder = progress.path?.slice(0, progress.path.lastIndexOf('/'))
  return (
    <main className="relative z-10 mx-auto w-full max-w-xl px-4 py-8 sm:py-16">
      <section className="grid gap-5 rounded-3xl bg-[var(--cp-surface)] p-6 text-[var(--cp-text)] shadow-xl sm:p-8">
        <header className="flex items-center justify-between gap-2">
          <h1 className="flex items-center gap-2 text-lg font-semibold"><Download size={20} />{t('invoke.saveAs')}</h1>
          {!locked && switchZone}
        </header>
        <div>
          <p className="text-sm text-[var(--cp-muted)]">{t('invoke.host')}</p>
          <div dir="ltr" className="mt-1 break-all text-3xl font-semibold">{url.host}</div>
          <details className="mt-2 text-sm"><summary className="cursor-pointer text-[var(--cp-accent)]">{t('invoke.full')}</summary>
            <bdi dir="ltr" className="block break-all py-2">{url.href}</bdi>
          </details>
        </div>
        {privateHost(url.hostname) && <p role="alert" className="rounded-xl bg-amber-100 p-3 text-sm text-amber-950">{t('invoke.private')}</p>}
        <label className="grid gap-2 text-sm">{t('invoke.filename')}
          <input value={filename} disabled={locked} onChange={e => setFilename(e.target.value)} aria-invalid={!valid} className="min-w-0 rounded-xl border border-[var(--cp-border)] bg-transparent px-3 py-3 text-base" />
          {!valid && <span role="alert">{t('invoke.badName')}</span>}
        </label>
        <div className="grid gap-2 text-sm">{t('invoke.folder')}
          <button type="button" disabled={locked} onClick={() => void choose()} className="flex items-center gap-2 break-all rounded-xl border border-[var(--cp-border)] px-3 py-3 text-start">
            <FolderOpen size={18} className="shrink-0" />{dir || 'Downloads'}
          </button>
        </div>
        {params.page_url && <div className="break-all text-sm text-[var(--cp-muted)]">{t('invoke.source')}<bdi className="block" dir="ltr">{params.page_url}</bdi></div>}
        {progress.error && <div role="alert" className="break-all text-sm text-red-600">{progress.error}</div>}
        {progress.path ? <div role="status" className="grid gap-3 break-all">
          <div className="flex items-center gap-2 font-medium"><CircleCheck size={18} />{t('invoke.saved')}</div>
          <bdi dir="ltr">{progress.path}</bdi>
          {progress.mime && <p className="text-sm">{progress.mime} {progress.mime.toLowerCase().includes('html') && t('invoke.html')}</p>}
          <a className="text-[var(--cp-accent)]" href={'/app/files?' + new URLSearchParams({ path: folder! })}>{t('invoke.files')}</a>
          {params.page_url && <a rel="noreferrer" href={params.page_url}>{t('invoke.back')}</a>}
        </div> : locked ? !progress.error && <div role="status">
          {t('invoke.saving')} {pct !== undefined && pct + '%'}<progress className="w-full" value={pct} max={100} />
        </div> : <button type="button" onClick={() => void submit()} disabled={!valid} className="rounded-xl bg-[var(--cp-accent)] p-3 font-semibold text-white disabled:opacity-50">{t('invoke.save')}</button>}
      </section>
    </main>
  )
}

export function SaveAs(props: Props) {
  return <WindowDialogProvider permissions={{ fullscreen: true }} surface={window.matchMedia('(max-width: 767px)').matches ? 'mobile' : 'desktop'}>
    <SaveForm {...props} />
  </WindowDialogProvider>
}
