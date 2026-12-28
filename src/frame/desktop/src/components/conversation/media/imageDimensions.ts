import { isLocalObjectId, onObjectCachesReset } from '../history/objectAccess'
import type { MessageAttachment } from './source'

export interface ImageDimensions { width: number; height: number }
type Attachment = Pick<MessageAttachment, 'objId' | 'uri'>

export function imageDimensions(width: unknown, height: unknown): ImageDimensions | undefined {
  return typeof width === 'number' && Number.isSafeInteger(width) && width > 0 &&
    typeof height === 'number' && Number.isSafeInteger(height) && height > 0 ? { width, height } : undefined
}

const MEMORY_LIMIT = 1024
const STORAGE_LIMIT = 4096
export const imageDimensionsDatabaseName = 'messagehub-media-layout'
const dimensionStoreName = 'dimensions'
let database: Promise<IDBDatabase> | undefined

function openDatabase(): Promise<IDBDatabase> {
  database ??= new Promise((resolve, reject) => {
    const request = indexedDB.open(imageDimensionsDatabaseName, 1)
    let abandoned = false
    const unavailable = () => { abandoned = true; reject(new Error('Media layout cache unavailable')) }
    // Another tab may be deleting the cache on logout. Let the conversation open even if IDB is blocked.
    const timeout = setTimeout(unavailable, 1500)
    request.onblocked = unavailable
    request.onupgradeneeded = () => {
      const store = request.result.createObjectStore(dimensionStoreName, { keyPath: ['viewer', 'key'] })
      store.createIndex('byStoredAt', 'storedAt')
    }
    request.onsuccess = () => {
      clearTimeout(timeout)
      const db = request.result
      if (abandoned) { db.close(); database = undefined; return }
      db.onversionchange = () => { db.close(); database = undefined }
      resolve(db)
    }
    request.onerror = () => { clearTimeout(timeout); database = undefined; reject(request.error) }
  })
  return database
}

let viewer = ''
let sizes = new Map<string, ImageDimensions | undefined>()
const reads = new Map<string, Promise<void>>()

function resetDimensions() {
  viewer = ''
  sizes = new Map()
  reads.clear()
}

export function setImageDimensionViewer(identity: string) {
  if (identity === viewer) return
  resetDimensions()
  viewer = identity
}

onObjectCachesReset(resetDimensions)

function keyOf(attachment: Attachment) {
  return attachment.objId || attachment.uri
}

function cache(key: string, size: ImageDimensions | undefined) {
  sizes.delete(key)
  sizes.set(key, size)
  if (sizes.size > MEMORY_LIMIT) sizes.delete(sizes.keys().next().value!)
}

export function getImageDimensions(attachment: Attachment): ImageDimensions | undefined {
  return sizes.get(keyOf(attachment) ?? '')
}

/** Read just this render window, before mounting it. Remember misses and share reads between overlapping windows. */
export async function preloadImageDimensions(attachments: readonly Attachment[]): Promise<void> {
  if (!viewer || typeof indexedDB === 'undefined') return
  const keys = new Set<string>()
  const waiting = new Set<Promise<void>>()
  for (const attachment of attachments) {
    const key = keyOf(attachment)
    if (!key || isLocalObjectId(key) || sizes.has(key)) continue
    const pending = reads.get(key)
    if (pending) waiting.add(pending)
    else keys.add(key)
  }
  if (keys.size) {
    const entries = sizes
    const batch = openDatabase().then(async db => {
      if (entries !== sizes) return
      const transaction = db.transaction(dimensionStoreName)
      const store = transaction.objectStore(dimensionStoreName)
      for (const key of keys) {
        const request = store.get([viewer, key])
        request.onsuccess = () => {
          if (entries !== sizes || entries.has(key)) return
          const record = request.result
          cache(key, imageDimensions(record?.width, record?.height))
        }
      }
      await new Promise<void>(resolve => { transaction.oncomplete = transaction.onabort = () => resolve() })
    }).catch(() => undefined).finally(() => {
      if (entries === sizes) for (const key of keys) reads.delete(key)
    })
    for (const key of keys) reads.set(key, batch)
    waiting.add(batch)
  }
  if (waiting.size) await Promise.all(waiting)
}

/** Persist original dimensions only. A draft's temporary identity is meaningful only in this page. */
export function rememberImageDimensions(attachment: Attachment, width: number, height: number): void {
  const size = imageDimensions(width, height)
  const key = keyOf(attachment)
  if (!size || !key) return
  const previous = sizes.get(key)
  if (previous?.width === width && previous.height === height) return
  cache(key, size)
  if (!viewer || isLocalObjectId(key) || typeof indexedDB === 'undefined') return
  const entries = sizes
  void openDatabase().then(db => {
    if (entries !== sizes) return
    const store = db.transaction(dimensionStoreName, 'readwrite').objectStore(dimensionStoreName)
    store.put({ viewer, key, width, height, storedAt: Date.now() })
    const count = store.count()
    count.onsuccess = () => {
      const excess = count.result - STORAGE_LIMIT
      if (excess > 0) {
        const oldest = store.index('byStoredAt').getAllKeys(undefined, excess)
        oldest.onsuccess = () => { for (const id of oldest.result) store.delete(id) }
      }
    }
  }).catch(() => undefined)
}
