import { getBootIdentity } from '../sso/identity.ts'
import { TRAY_TASK_WINDOW } from '@buckyos/desktop-shared/activity/tasks'

type DownloadOrigin = { taskId: string; startedAt: number; filename?: string }

const listeners = new Set<() => void>()
let fallback: DownloadOrigin[] = []
let fallbackKey = ''

function storageKey() {
  const identity = getBootIdentity()
  return identity.kind === 'account' ? 'buckyos.desktop.download-origins.v1.' + identity.user_id : ''
}

function safeName(name: unknown): string | undefined {
  if (typeof name !== 'string' || !name || name.length > 200 || /[\\/:?#%=&\p{Cc}\p{Cf}]/u.test(name)) return
  return name
}

function displayName(filename: string | undefined, url: string) {
  if (filename) return safeName(filename)
  try {
    const { pathname } = new URL(url)
    if (pathname.startsWith('/s/')) return
    const name = decodeURIComponent(pathname.split('/').pop() ?? '')
    if (/\.\w{1,10}$/.test(name)) return safeName(name)
  } catch { return }
}

export function localDownloads(): Map<string, DownloadOrigin> {
  const key = storageKey()
  const downloads = new Map<string, DownloadOrigin>()
  if (!key) return downloads
  let rows: unknown
  try {
    rows = JSON.parse(localStorage.getItem(key) ?? '[]')
  } catch { rows = [] }
  const oldest = Date.now() - TRAY_TASK_WINDOW.lookbackMs
  for (const row of [...(Array.isArray(rows) ? rows : []), ...(fallbackKey === key ? fallback : [])]) {
    if (typeof row?.taskId === 'string' && Number.isFinite(row.startedAt) && row.startedAt >= oldest) {
      downloads.set(row.taskId, { taskId: row.taskId, startedAt: row.startedAt, filename: safeName(row.filename) })
    }
  }
  return downloads
}

export function rememberDownload(taskId: string, filename: string | undefined, url: string) {
  const key = storageKey()
  if (!key) return
  const downloads = localDownloads()
  downloads.set(taskId, { taskId, startedAt: Date.now(), filename: displayName(filename, url) })
  const rows = [...downloads.values()].slice(-128)
  try {
    localStorage.setItem(key, JSON.stringify(rows))
    fallback = []
  } catch {
    fallbackKey = key
    fallback = rows
  }
  listeners.forEach(listener => listener())
}

export function onDownloadCreated(listener: () => void) {
  const changed = (event: StorageEvent) => { if (event.key === storageKey()) listener() }
  window.addEventListener('storage', changed)
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', changed)
  }
}
