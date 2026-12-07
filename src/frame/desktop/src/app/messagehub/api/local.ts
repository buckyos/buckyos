/**
 * Viewer-local state that never goes to the backend: unsent drafts (text and
 * files), the Action Message display filter and the tunnel write
 * confirmation are all keyed by `(viewerDid, ownerDid, sessionId)`.
 */
import type { ComposerAttachmentInput } from '../../../components/conversation/input/attachmentDraft'
import { resetObjectCaches } from '../../../components/conversation/history/objectAccess'
import { imageDimensionsDatabaseName } from '../../../components/conversation/media/imageDimensions'

interface LocalRecord {
  drafts: Record<string, string>
  draftAttachments: Record<string, ComposerAttachmentInput[]>
  showActions: Record<string, boolean>
  policies: Record<string, 'default' | 'allow' | 'deny'>
}

const DB_NAME = 'messagehub-local-v1'
const RECORD_FIELDS = ['drafts', 'draftAttachments', 'showActions', 'policies'] as const

function isLocalRecord(value: unknown): value is LocalRecord {
  if (!value || typeof value !== 'object') return false
  const record = value as Record<string, unknown>
  return RECORD_FIELDS.every(field => record[field] !== null && typeof record[field] === 'object')
}

function openDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DB_NAME, 1)
    request.onupgradeneeded = () => request.result.createObjectStore('state')
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}

/**
 * Drops every viewer's unsent drafts and cached media dimensions on this
 * device, and revokes this page's attachment Blob URLs on logout.
 */
export async function clearMessageHubLocalState(timeoutMs = 1_500): Promise<void> {
  resetObjectCaches()
  if (typeof indexedDB === 'undefined') return
  await Promise.all([DB_NAME, imageDimensionsDatabaseName].map(name => new Promise<void>(resolve => {
    const timer = setTimeout(resolve, timeoutMs)
    const done = () => { clearTimeout(timer); resolve() }
    try {
      const request = indexedDB.deleteDatabase(name)
      request.onsuccess = done
      request.onerror = done
    } catch {
      done()
    }
  })))
}

export class LocalStateStore {
  private db?: IDBDatabase
  private state: LocalRecord = { drafts: {}, draftAttachments: {}, showActions: {}, policies: {} }
  private stateVersion = 0
  private queue = Promise.resolve()

  async load(): Promise<void> {
    if (typeof indexedDB === 'undefined') return
    try {
      const db = await openDatabase()
      // Yield to a logout that deletes the database instead of blocking it;
      // later edits in this page stay in memory only.
      db.onversionchange = () => { db.close(); if (this.db === db) this.db = undefined }
      this.db = db
      const stored = await new Promise<unknown>((resolve, reject) => {
        const request = this.db!.transaction('state').objectStore('state').get('snapshot')
        request.onsuccess = () => resolve(request.result)
        request.onerror = () => reject(request.error)
      })
      if (isLocalRecord(stored)) this.state = stored
    } catch (error) {
      console.warn('MessageHub local state unavailable, drafts will not persist.', error)
    }
  }

  get(): LocalRecord { return this.state }

  /** Bumped on every committed `update`; lets derived caches key on local state. */
  get version(): number { return this.stateVersion }

  update(mutate: (next: LocalRecord) => void): Promise<void> {
    const result = this.queue.then(async () => {
      const next: LocalRecord = { drafts: { ...this.state.drafts }, draftAttachments: { ...this.state.draftAttachments }, showActions: { ...this.state.showActions }, policies: { ...this.state.policies } }
      mutate(next)
      this.state = next
      this.stateVersion++
      if (!this.db) return
      await new Promise<void>((resolve, reject) => {
        const transaction = this.db!.transaction('state', 'readwrite')
        transaction.objectStore('state').put(next, 'snapshot')
        transaction.oncomplete = () => resolve()
        transaction.onerror = () => reject(transaction.error ?? Error('storage_failed'))
        transaction.onabort = () => reject(transaction.error ?? Error('storage_failed'))
      })
    })
    this.queue = result.then(() => undefined, () => undefined)
    return result
  }
}
