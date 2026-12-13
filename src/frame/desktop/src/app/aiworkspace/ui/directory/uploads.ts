/* Uploads into directories (框架 PRD §7.4 "上传"): each file is a job with its own progress and cancel; a finished
 * upload becomes a member in its own Commit, so one large video does not hold back the rest. Every caller uploads
 * through the Workspace (目录控件 TODO §3.2), which records who added the file; into a mounted directory the file is
 * written into its folder, and the listing follows. The queue belongs to the workspace store, not to an editor: leaving
 * the editor (a canvas Block deselected, a tab closed) does not stop it. */

import { assetLimitOf, describeError, MEDIA_LIMIT_BYTES } from '../../api/session'
import { randomId } from '../../api/ids'
import { aiwsT } from '../../i18n'
import { Emitter } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'
import { formatBytes } from './format'
import type { PhotoLink, Place } from './model'
import { pinUpload } from './wall'
import { mountedId } from './listing'
import { unwrap } from '../../api/client'
import type { Result } from '../../api/types'

export type UploadState = 'paused' | 'persisting' | 'waiting' | 'sending' | 'saving' | 'done' | 'failed' | 'cancelled'

export interface UploadJob {
  id: string
  /** The editor root the upload was started from (whose editors list it). */
  rootId: string
  place: Place
  name: string
  mode: 'new' | 'replace'
  state: UploadState
  sent: number
  total: number
  error?: string
  /** The member name it was added under (a "keep both" may change it). */
  added?: string
  already?: boolean
  preview?: string
  capture?: boolean
  link?: PhotoLink
  wall?: { cellId: string; group: string }
}

const CONCURRENCY = 2
/** How long a finished upload stays listed. */
const DONE_LINGER_MS = 6000

type Saved = { job: UploadJob; file: File }
async function storage(scope: string, id?: string, value?: Saved): Promise<Saved[]> {
  const db = await new Promise<IDBDatabase>((resolve,reject) => {
    const req = indexedDB.open('aiworkspace-directory-uploads', 1)
    req.onupgradeneeded = () => req.result.createObjectStore('jobs')
    req.onerror = () => reject(req.error)
    req.onsuccess = () => resolve(req.result)
  })
  try {
    return await new Promise<Saved[]>((resolve,reject) => {
      const tx = db.transaction('jobs', id ? 'readwrite' : 'readonly')
      const jobs = tx.objectStore('jobs')
      const read = !id ? jobs.getAll(IDBKeyRange.bound(scope, scope + '\uffff')) : null
      if (id) {
        if (value) jobs.put(value,scope + id)
        else jobs.delete(scope + id)
      }
      tx.oncomplete = () => resolve(read?.result ?? [])
      tx.onabort = () => reject(tx.error)
    })
  } finally { db.close() }
}

export class UploadQueue {
  private jobs: UploadJob[] = []
  private readonly files = new Map<string, File>()
  private readonly controllers = new Map<string, AbortController>()
  private readonly emitter = new Emitter()
  private version = 0
  readonly subscribe = this.emitter.subscribe
  snapshot = () => this.version
  private readonly store: WorkspaceStore

  private readonly scope: string
  private pinning = Promise.resolve()
  constructor(store: WorkspaceStore) {
    this.store = store
    this.scope = JSON.stringify([store.session.workspaceId, store.session.principal]) + '/'
    void storage(this.scope).then((saved) => {
      for (const { job, file } of saved) {
        if (this.files.has(job.id)) continue
        this.files.set(job.id, file)
        this.jobs.push({ ...job, state: 'paused', preview: this.thumbnail(file) })
      }
      this.changed()
    }).catch(() => undefined)
  }

  private thumbnail(file: File) {
    return file.type.startsWith('image/') ? URL.createObjectURL(file) : undefined
  }

  retry(id: string) {
    if (!this.files.has(id) || !this.jobs.some((j) => j.id === id && (j.state === 'failed' || j.state === 'paused'))) return
    this.update(id, { state: 'waiting', sent: 0, error: undefined })
    this.pump()
  }

  list(rootId: string): UploadJob[] { return this.jobs.filter((job) => job.rootId === rootId) }
  /** Uploads still running anywhere (for a status line). */
  active(): UploadJob[] { return this.jobs.filter((job) => job.state === 'persisting' || job.state === 'waiting' || job.state === 'sending' || job.state === 'saving') }

  /** Queue files under the names chosen for them; a file over its limit is listed as failed with the limit. */
  add(rootId: string, place: Place, items: { file: File; name: string; mode: 'new' | 'replace'; capture?: boolean; link?: PhotoLink; wall?: UploadJob['wall'] }[]) {
    for (const item of items) {
      const id = randomId('up')
      const limit = assetLimitOf(item.file)
      const job: UploadJob = { id, rootId, place, name: item.name, mode: item.mode, capture: item.capture, link: item.link, wall: item.wall, state: 'persisting', sent: 0, total: item.file.size }
      if (item.file.size > limit) {
        job.state = 'failed'
        job.error = aiwsT(limit === MEDIA_LIMIT_BYTES ? 'aiworkspace.directory.upload.tooLargeMedia' : 'aiworkspace.directory.upload.tooLarge', { limit: formatBytes(limit), size: formatBytes(item.file.size) })
      } else {
        this.files.set(id, item.file)
        const persisted = storage(this.scope, id, { job: { ...job }, file: item.file })
        job.preview = this.thumbnail(item.file)
        void persisted.catch(() => this.store.notify('error', aiwsT('aiworkspace.directory.photo.noStorage'))).then(() => {
          if (!this.files.has(id)) { this.forget(id); return }
          this.update(id, { state: 'waiting' })
          this.pump()
        })
      }
      this.jobs.push(job)
    }
    this.changed()
    this.pump()
  }

  cancel(id: string) {
    const job = this.jobs.find((item) => item.id === id)
    if (!job) return
    if (job.state === 'persisting' || job.state === 'waiting') { this.forget(id); this.update(id, { state: 'cancelled' }); this.later(id); return }
    this.controllers.get(id)?.abort()
  }

  private forget(id: string) {
    this.files.delete(id)
    void storage(this.scope, id).catch(() => undefined)
  }

  dismiss(id: string) {
    const preview = this.jobs.find((job) => job.id === id)?.preview
    if (preview) URL.revokeObjectURL(preview)
    this.forget(id)
    this.jobs = this.jobs.filter((job) => job.id !== id)
    this.files.delete(id)
    this.changed()
  }

  private changed() { this.version += 1; this.emitter.emit() }

  private update(id: string, patch: Partial<UploadJob>) {
    this.jobs = this.jobs.map((job) => (job.id === id ? { ...job, ...patch } : job))
    this.changed()
  }

  private later(id: string) { window.setTimeout(() => this.dismiss(id), DONE_LINGER_MS) }

  private pump() {
    const running = this.jobs.filter((job) => job.state === 'sending' || job.state === 'saving').length
    const next = this.jobs.filter((job) => job.state === 'waiting').slice(0, Math.max(0, CONCURRENCY - running))
    for (const job of next) void this.run(job)
  }

  private async run(job: UploadJob) {
    const file = this.files.get(job.id)
    if (!file) return
    const controller = new AbortController()
    this.controllers.set(job.id, controller)
    this.update(job.id, { state: 'sending' })
    try {
      let shown = 0
      const done = await this.store.session.uploadIntoDirectory(job.place.entityId, `${job.place.prefix}${job.name}`, file, {
        signal: controller.signal, replace: job.mode === 'replace', link: job.link, capture: job.capture,
        saving: () => this.update(job.id, { state: 'saving', sent: file.size }),
        onProgress: (sent, total) => {
          // a few updates a second are enough for a bar
          const now = performance.now()
          if (sent < total && now - shown < 200) return
          shown = now
          this.update(job.id, { sent, total: total || file.size })
        },
      })
      const added = done.name.slice(job.place.prefix.length)
      if (job.wall) {
        let objectId = done.object_id
        if (!objectId) {
          const answer = unwrap(await this.store.session.call<Result<{members: Record<string,{etag?: string}>}>>('dir.list', {
            workspace_id: this.store.session.workspaceId, entity_id: job.place.entityId, names: [done.name],
          }))
          if (answer.members[done.name]) objectId = mountedId(job.place.entityId,done.name,answer.members[done.name].etag)
        }
        const pending = this.pinning.then(() => pinUpload(this.store, job.wall!, job.place.entityId, objectId))
        this.pinning = pending.catch(() => undefined)
        await pending
      }
      this.forget(job.id)
      this.update(job.id, { state: 'done', added, already: Boolean(done.already) })
      if (done.already) this.store.notify('info', aiwsT('aiworkspace.directory.photo.already'))
      this.later(job.id)
    } catch (error) {
      if (controller.signal.aborted) { this.forget(job.id); this.update(job.id, { state: 'cancelled' }); this.later(job.id) }
      else this.update(job.id, { state: 'failed', error: describeError(error) })
    } finally {
      this.controllers.delete(job.id)
      this.pump()
    }
  }
}

const queues = new WeakMap<WorkspaceStore, UploadQueue>()

export function uploadQueue(store: WorkspaceStore): UploadQueue {
  let queue = queues.get(store)
  if (!queue) { queue = new UploadQueue(store); queues.set(store, queue) }
  return queue
}
