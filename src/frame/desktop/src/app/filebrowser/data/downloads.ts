/**
 * Downloads of folders and of several items (UI_DATAMODEL.md §4.11). The BuckyOS App writes them into a folder of the
 * device; a browser cannot, so there the server packs one ZIP. A single file never comes here.
 *
 * The store outlives the Files window that started a download; the transfers panel draws it.
 */

import { getBuckyApi, getRuntimeEnvironment, type BuckyApi } from 'buckyos'
import type { FileEntry } from '../types'
import { toUiError, type UiError } from './state'
import { archiveSplit, DEVICE_SCHEME } from './urls'

export interface DownloadIssue { path: string; reason: string }
export type DownloadPhase = 'queued' | 'counting' | 'packing' | 'writing' | 'waiting' | 'review' | 'done' | 'failed' | 'cancelled'

export interface DownloadProgress {
  items: number
  bytes: number
  doneItems: number
  doneBytes: number
}
export interface DownloadLimit { items: number; bytes: number; maxItems: number; maxBytes: number; partial: boolean }

export interface DownloadTask extends DownloadProgress {
  id: string
  way: 'zip' | 'app'
  /** The ZIP's name; in the App, the folder of this device that was chosen. */
  name: string
  phase: DownloadPhase
  /** Seen in Files, but not part of the result. */
  omitted: DownloadIssue[]
  failed: DownloadIssue[]
  renamed: { from: string; to: string }[]
  url?: string
  expiresAt?: number
  error?: UiError
  tooLarge?: DownloadLimit
  canRetry?: boolean
}

export interface ZipState extends DownloadProgress {
  phase: 'queued' | 'counting' | 'packing' | 'ready' | 'failed'
  name: string
  omitted: DownloadIssue[]
  url?: string
  expiresAt?: number
  error?: UiError
  tooLarge?: DownloadLimit
}

/** The backend that packs ZIPs; absent when the server cannot. */
export interface ZipSource {
  start(entries: FileEntry[], name: string): Promise<string>
  state(id: string): Promise<ZipState>
  cancel(id: string): Promise<void>
}

let zipSource: ZipSource | null = null
export function registerZipSource(source: ZipSource): () => void {
  zipSource = source
  return () => { if (zipSource === source) zipSource = null }
}

const APP_CAPABILITY = 'files.download'
const appApi = (): BuckyApi | undefined => (getRuntimeEnvironment().capabilities.includes(APP_CAPABILITY) ? getBuckyApi() : undefined)

export type DownloadWay = { way: 'direct' | 'zip' | 'app' } | { way: 'unsupported'; reason: string }

/** How a selection is downloaded here. `direct`: file by file, as the browser does it. */
export function downloadWay(entries: FileEntry[]): DownloadWay {
  const folders = entries.filter((entry) => entry.kind === 'folder')
  if (entries.length < 2 && !folders.length) return { way: 'direct' }
  const outside = entries.find((entry) => !entry.path.startsWith('/') || archiveSplit(entry.path))
  if (!outside && appApi()) return { way: 'app' }
  if (!outside && zipSource) return { way: 'zip' }
  if (folders.length < entries.length) return { way: 'direct' }
  if (outside?.path.startsWith(DEVICE_SCHEME)) return { way: 'unsupported', reason: 'Folders of this computer cannot be downloaded' }
  if (outside && archiveSplit(outside.path)) return { way: 'unsupported', reason: 'Download the archive instead of a folder inside it' }
  return { way: 'unsupported', reason: outside ? 'Download is not available here' : 'Browsers cannot download a folder. Open it and select its files' }
}

// ─── Store ───

const RUNNING: ReadonlySet<DownloadPhase> = new Set(['queued', 'counting', 'packing', 'writing', 'waiting'])
export const isDownloadRunning = (task: DownloadTask) => RUNNING.has(task.phase)

const POLL_MS = 400
const RETRY_MS = 1000
const POLL_ERRORS = 60
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

let tasks: readonly DownloadTask[] = []
let sequence = 0
const listeners = new Set<() => void>()
const emit = (next: readonly DownloadTask[]) => {
  tasks = next
  listeners.forEach((listener) => listener())
}
const update = (id: string, change: Partial<DownloadTask>) => emit(tasks.map((task) => (task.id === id ? { ...task, ...change } : task)))
const find = (id: string) => tasks.find((task) => task.id === id)
const blank = { items: 0, bytes: 0, doneItems: 0, doneBytes: 0, omitted: [], failed: [], renamed: [] }

function saveFromUrl(url: string, name: string) {
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = name
  anchor.click()
}

async function watchZip(id: string, onTooLarge?: () => void) {
  const source = zipSource
  if (!source) return
  let errors = 0
  while (find(id)?.phase !== 'cancelled' && find(id)) {
    let state: ZipState
    try {
      state = await source.state(id)
      errors = 0
    } catch (error) {
      const known = toUiError(error)
      if (known.code !== 'NETWORK' || ++errors > POLL_ERRORS) {
        if (find(id)?.phase !== 'cancelled') update(id, { phase: 'failed', error: known })
        return
      }
      await wait(RETRY_MS)
      continue
    }
    if (find(id)?.phase === 'cancelled') return
    const { phase, ...rest } = state
    if (phase === 'ready') {
      update(id, { ...rest, phase: state.omitted.length ? 'review' : 'done' })
      if (!state.omitted.length && state.url) saveFromUrl(state.url, state.name)
      return
    }
    if (phase === 'failed') {
      if (state.tooLarge && onTooLarge) {
        emit(tasks.filter((task) => task.id !== id))
        onTooLarge()
      } else update(id, { ...rest, phase: 'failed' })
      return
    }
    update(id, { ...rest, phase })
    await wait(POLL_MS)
  }
}

interface AppState extends DownloadProgress {
  id: string
  state: 'counting' | 'writing' | 'waiting' | 'done' | 'failed' | 'cancelled'
  folder: string
  omitted?: DownloadIssue[]
  failed?: DownloadIssue[]
  renamed?: { from: string; to: string }[]
  error?: { code: string; needed?: number; free?: number; items?: number; maxItems?: number }
  canRetry?: boolean
}

const appError = (error: AppState['error']): UiError | undefined => (error
  ? { code: error.code, messageKey: `filebrowser.download.error.${error.code}`, fallback: 'The download did not finish', retryable: true, details: { ...error } }
  : undefined)

function applyAppState(state: AppState) {
  const next: Partial<DownloadTask> = {
    name: state.folder, phase: state.state, items: state.items, bytes: state.bytes, doneItems: state.doneItems, doneBytes: state.doneBytes,
    omitted: state.omitted ?? [], failed: state.failed ?? [], renamed: state.renamed ?? [], error: appError(state.error), canRetry: state.canRetry,
  }
  if (find(state.id)) update(state.id, next)
}

let listening = false
function listenToApp(api: BuckyApi) {
  if (listening) return
  listening = true
  api.on('files.download', (payload) => applyAppState(payload as AppState))
}

export const downloadStore = {
  subscribe(listener: () => void) {
    listeners.add(listener)
    return () => { listeners.delete(listener) }
  },
  tasks: () => tasks,
  /** Grows with every new download, so that a hidden panel comes back for it. */
  lastTaskSeq: () => sequence,

  summary() {
    const running = tasks.filter(isDownloadRunning)
    const moving = running.filter((task) => task.phase === 'packing' || task.phase === 'writing')
    const sum = (key: 'bytes' | 'doneBytes') => moving.reduce((total, task) => total + task[key], 0)
    return { active: running.length, failed: tasks.filter((task) => task.phase === 'failed').length, bytesSent: sum('doneBytes'), totalBytes: sum('bytes') }
  },

  /** Downloads the App is still doing, or did, for a Files window that was closed since. */
  async resumeApp(): Promise<void> {
    const api = appApi()
    if (!api || listening) return
    listenToApp(api)
    const states = await api.call('files.download.list') as AppState[]
    const known = states.filter((state) => !find(state.id))
    if (!known.length) return
    sequence += 1
    emit([...tasks, ...known.map((state): DownloadTask => ({ ...blank, id: state.id, way: 'app', name: state.folder, phase: state.state }))])
    known.forEach(applyAppState)
  },

  /** `onTooLarge` takes over a selection that is too large for one ZIP. */
  async startZip(entries: FileEntry[], name: string, onTooLarge?: () => void): Promise<void> {
    if (!zipSource) throw new Error('no ZIP source')
    const id = await zipSource.start(entries, name)
    sequence += 1
    emit([{ ...blank, id, way: 'zip', name: `${name}.zip`, phase: 'queued' }, ...tasks])
    void watchZip(id, onTooLarge)
  },

  /** Resolves once the user chose a folder of this device, or dismissed the choice. */
  async startApp(entries: FileEntry[]): Promise<void> {
    const api = appApi()
    if (!api) throw new Error('no App download')
    listenToApp(api)
    const started = await api.call('files.download.start', { items: entries.map((entry) => ({ path: entry.path, name: entry.name })) }) as AppState | null
    if (!started) return
    sequence += 1
    emit([{ ...blank, id: started.id, way: 'app', name: started.folder, phase: 'counting' }, ...tasks])
    applyAppState(await api.call('files.download.state', { id: started.id }) as AppState)
  },

  /** Saves a packed ZIP: again, or after the user has read what it leaves out. */
  save(id: string) {
    const task = find(id)
    if (!task?.url) return
    if (task.expiresAt && task.expiresAt * 1000 <= Date.now()) {
      update(id, { phase: 'failed', error: { code: 'NOT_FOUND', messageKey: 'filebrowser.download.error.expired', fallback: 'The ZIP is no longer kept on the server. Download again.', retryable: false } })
      return
    }
    saveFromUrl(task.url, task.name)
    update(id, { phase: 'done' })
  },

  cancel(id: string) {
    const task = find(id)
    if (!task) return
    if (task.way === 'zip') {
      update(id, { phase: 'cancelled' })
      void zipSource?.cancel(id).catch(() => undefined)
    } else void appApi()?.call('files.download.cancel', { id }).catch(() => undefined)
  },

  retry(id: string) {
    void appApi()?.call('files.download.retry', { id }).then((state) => applyAppState(state as AppState)).catch((error: unknown) => update(id, { error: toUiError(error) }))
  },

  dismiss(id: string) {
    const task = find(id)
    if (task?.phase === 'review') void zipSource?.cancel(id).catch(() => undefined)
    if (task?.way === 'app') void appApi()?.call('files.download.dismiss', { id }).catch(() => undefined)
    emit(tasks.filter((task) => task.id !== id))
  },
}
