/* ── The desktop state of the signed-in account (`@buckyos/desktop-shared/controlPanel/desktopState`) ──
 *
 * Wallpaper pictures are kept in the account's `user/control-panel/{user}/wallpapers` bucket, keyed by content
 * hash and read back straight from the bucket data plane. The mock runtime keeps both in this browser.
 */

import { bucket, buckyos } from 'buckyos'
import { bucketObjectUrl } from '../components/preview/bucketSource'
import { deviceTypes } from '../desktop/session/deviceType.ts'
import { isMockRuntime } from '../runtime'
import * as state from '@buckyos/desktop-shared/controlPanel/desktopState'
import { shellChannel } from './channel.ts'

export { DESKTOP_API, DESKTOP_SESSION_ID, DesktopApiError, DesktopStateConflict, type DesktopStateRead } from '@buckyos/desktop-shared/controlPanel/desktopState'

export const WALLPAPER_APP_ID = 'control-panel'
export const WALLPAPER_BUCKET = 'wallpapers'
/** Pictures kept, the newest included: a device that has not refreshed its state yet still finds the one it shows. */
export const KEPT_WALLPAPERS = 3

export const sendDesktopApi = <T>(url: string, init: RequestInit) => state.sendDesktopApi<T>(shellChannel, url, init)

export async function readDesktopState<T>(stateKey: string, sessionId = state.DESKTOP_SESSION_ID): Promise<state.DesktopStateRead<T>> {
  if (isMockRuntime()) {
    const { readMockDesktopState } = await import('./desktop_state_mock')
    return readMockDesktopState<T>(stateKey, sessionId)
  }
  return state.readDesktopState<T>(shellChannel, stateKey, sessionId)
}

/** Writes the whole state, or with `jsonPath` (dot-separated) one field of it, leaving the rest as stored. */
export async function writeDesktopState(stateKey: string, value: unknown, jsonPath?: string, sessionId = state.DESKTOP_SESSION_ID): Promise<void> {
  if (isMockRuntime()) {
    const { writeMockDesktopState } = await import('./desktop_state_mock')
    writeMockDesktopState(stateKey, value, jsonPath, sessionId)
    return
  }
  await state.writeDesktopState(shellChannel, stateKey, value, jsonPath, sessionId)
}

export async function writeDesktopStateAt<T>(sessionId: string, stateKey: string, value: T, revision: string): Promise<state.DesktopStateRead<T>> {
  if (isMockRuntime()) {
    const { writeMockDesktopStateAt } = await import('./desktop_state_mock')
    return writeMockDesktopStateAt(sessionId, stateKey, value, revision)
  }
  return state.writeDesktopStateAt(shellChannel, sessionId, stateKey, value, revision)
}

const wallpaperExtensions: Record<string, string> = {
  'image/jpeg': 'jpg',
  'image/png': 'png',
  'image/gif': 'gif',
  'image/webp': 'webp',
  'image/avif': 'avif',
}

/** `{sha256[..32]}.{ext}`: the picture's key in the wallpapers bucket. */
export async function wallpaperKey(blob: Blob): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', await blob.arrayBuffer()))
  const hash = Array.from(digest, (byte) => byte.toString(16).padStart(2, '0')).join('').slice(0, 32)
  return `${hash}.${wallpaperExtensions[blob.type] ?? 'jpg'}`
}

/** Keys to unbind: all but the newest `keep` pictures, never `current` nor one a desktop still names (`referenced`). */
export function wallpapersToPrune(
  items: readonly { key: string; created_at: number }[],
  current: string,
  keep = KEPT_WALLPAPERS,
  referenced: readonly string[] = [],
): string[] {
  return [...items]
    .sort((a, b) => b.created_at - a.created_at || a.key.localeCompare(b.key))
    .filter((item) => item.key !== current)
    .slice(Math.max(0, keep - 1))
    .filter((item) => !referenced.includes(item.key))
    .map((item) => item.key)
}

export async function referencedWallpapers(): Promise<string[]> {
  const reads = await Promise.all(
    [state.DESKTOP_SESSION_ID, ...deviceTypes].map((session) => readDesktopState<{ wallpaper?: { image?: { ref?: unknown } } }>('appearance', session)),
  )
  return reads.flatMap((read) => {
    const ref = read.value?.wallpaper?.image?.ref
    const key = typeof ref === 'string' ? bucket.parseBucketObjUrl(ref)?.key : undefined
    return key ? [key] : []
  })
}

async function accountWallpaperBucket(): Promise<string> {
  const account = await buckyos.getAccountInfo().catch(() => null)
  if (!account?.user_id) throw new state.DesktopApiError(401, 'authentication required')
  return bucket.userBucketId(WALLPAPER_APP_ID, account.user_id, WALLPAPER_BUCKET)
}

async function pruneWallpapers(client: bucket.BucketClient, bucketId: string, current: string) {
  const referenced = await referencedWallpapers()
  const { items } = await client.listObjects(bucketId, { limit: 1000 })
  for (const key of wallpapersToPrune(items, current, KEPT_WALLPAPERS, referenced)) await client.delete(bucketId, key)
}

/** Stores a picture in the account's wallpapers bucket; answers its `obj://bucket/...` reference. */
export async function uploadWallpaper(blob: Blob): Promise<string> {
  if (isMockRuntime()) {
    const { uploadMockWallpaper } = await import('./desktop_state_mock')
    return uploadMockWallpaper(blob)
  }
  const bucketId = await accountWallpaperBucket()
  const key = await wallpaperKey(blob)
  const client = buckyos.getBucketClient()
  try {
    await client.putBytes(bucketId, key, blob, { contentType: blob.type || undefined })
  } catch (error) {
    const status = error instanceof bucket.BucketError ? (error.status ?? 0) : 0
    throw new state.DesktopApiError(status, error instanceof Error ? error.message : String(error))
  }
  // Keeping only the newest few is this app's choice; a failed clean-up is retried by the next upload.
  void pruneWallpapers(client, bucketId, key).catch(() => {})
  return bucket.bucketObjUrl(bucketId, key)
}

/** The picture's URL when it is known without a round trip (the bucket's); null in the mock runtime. */
export function wallpaperUrlNow(ref: string): string | null {
  if (isMockRuntime()) return null
  try {
    return bucketObjectUrl(ref)
  } catch {
    return null
  }
}

/**
 * The picture fetched with the session token in a header, as a `blob:` URL: for when a plain load is refused
 * because the page has no usable session cookie. Null when that fails too.
 */
export async function fetchWallpaperWithToken(ref: string): Promise<string | null> {
  const target = bucket.parseBucketObjUrl(ref)
  if (!target || isMockRuntime()) return null
  try {
    const response = await buckyos.getBucketClient().fetchObject(target.bucketId, target.key)
    return URL.createObjectURL(await response.blob())
  } catch {
    return null
  }
}

/**
 * The Preview Pipeline's still of the picture for a `box` of CSS px on this screen (Preview 用途档 TODO 第二期: a
 * wallpaper takes the ladder step of the screen, at most 2048; a GIF its first frame). Null where the original stands
 * in: a small picture, a node without a Pipeline, a failed conversion (the desktop keeps its picture), the mock runtime.
 */
export async function wallpaperRendition(ref: string, box: { width: number; height: number }): Promise<string | null> {
  if (isMockRuntime()) return null
  try {
    const { ensurePreviewThumbnail } = await import('../components/preview/thumbnail')
    const still = await ensurePreviewThumbnail({ kind: 'bucket-object', url: ref }, box)
    return still.via === 'pipeline' ? still.url : null
  } catch {
    return null
  }
}

/** A URL the page can draw the picture from; the bucket's is immutable (the key is its hash). */
export async function wallpaperUrl(ref: string): Promise<string | null> {
  if (isMockRuntime()) {
    const { mockWallpaperUrl } = await import('./desktop_state_mock')
    return mockWallpaperUrl(ref)
  }
  return wallpaperUrlNow(ref)
}
