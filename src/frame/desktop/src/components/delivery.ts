/**
 * Handing content to someone outside BuckyOS (#798, notepads/issue-798-content-delivery-entries-todo.md §3): the
 * entries named by where the content goes and what the receiver gets.
 *
 * - B "Download to this device": the browser downloads the original bytes.
 * - C "Copy image": the picture as `image/png` on the system clipboard (the only image format a page can write).
 * - D "Send a copy…": the system share sheet with the file (`navigator.share({ files })`).
 *
 * A "Save to My Files…" is `saveToZone.ts`; E "Copy" (Zone references, for other BuckyOS Apps) is `transfer/`.
 */

import { useSyncExternalStore } from 'react'
import { CHROMIUM_SHARE_MAX_BYTES, chromiumShareType, isChromium, isPhoneSystem } from './shareTypes'

/** A phone or a tablet without a mouse. Phones use D in place of B (TODO §3 B). The pointer alone does not tell: a Windows
 * computer with a touch screen may report no mouse although it has one. */
export function isPhoneOrTablet(): boolean {
  return typeof window !== 'undefined' && isPhoneSystem(navigator)
    && !!window.matchMedia?.('(pointer: coarse)').matches && !window.matchMedia('(any-pointer: fine)').matches
}

/** Why handing content over did not work: `denied` the browser refused, `unsupported` it cannot do it at all, `read` the
 * content could not be read, `decode` the picture could not be turned into a PNG. */
export type DeliveryFailure = 'denied' | 'unsupported' | 'read' | 'decode'

export class DeliveryError extends Error {
  readonly reason: DeliveryFailure
  constructor(reason: DeliveryFailure, message: string) {
    super(message)
    this.name = 'DeliveryError'
    this.reason = reason
  }
}

/** Text for a failed delivery, by reason (the caller's `t`). */
export function deliveryFailureText(
  error: unknown,
  t: (key: string, fallback?: string, vars?: Record<string, string | number>) => string,
): string {
  const reason = error instanceof DeliveryError ? error.reason : 'read'
  const detail = error instanceof Error ? error.message : String(error)
  switch (reason) {
    case 'denied': return t('delivery.failure.clipboardDenied', 'The browser did not allow writing to the clipboard. Allow clipboard access for this site, then try again.')
    case 'unsupported': return t('delivery.failure.copyImageUnsupported', 'This browser cannot copy pictures. Use “Download to this device” instead.')
    case 'decode': return t('delivery.failure.imageUndecodable', 'This picture cannot be turned into one that can be pasted.')
    default: return t('delivery.failure.imageUnreadable', 'Could not read the picture: {{reason}}', { reason: detail })
  }
}

// ─── B: download to this device ───

/** Downloads `href` (a signed read address, or a blob URL) as `name`. */
export function downloadToDevice(href: string, name: string): void {
  const anchor = document.createElement('a')
  anchor.href = href
  anchor.download = name
  anchor.rel = 'noopener'
  anchor.click()
}

export function downloadBlobToDevice(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob)
  downloadToDevice(url, name)
  window.setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

/** B is always offered on a computer, and on a phone only when D cannot send this file. */
export function offersDownload(sendCopyAvailable: boolean): boolean {
  return !isPhoneOrTablet() || !sendCopyAvailable
}

// ─── C: copy image ───

/** Up to about 16 MP (4096²) a picture keeps its pixels; a larger one is scaled to a long edge of 4096. 4096² is also
 * the largest canvas iOS Safari draws. */
export const COPY_IMAGE_MAX_PIXELS = 4096 * 4096
export const COPY_IMAGE_LONG_EDGE = 4096

type ClipboardItemCtor = (new (items: Record<string, Blob | Promise<Blob>>) => ClipboardItem) & { supports?: (type: string) => boolean }

const clipboardItemCtor = (): ClipboardItemCtor | undefined => (globalThis as { ClipboardItem?: ClipboardItemCtor }).ClipboardItem

/** Whether this browser can put a picture on the system clipboard. */
export function canCopyImage(): boolean {
  const Item = clipboardItemCtor()
  if (!Item || typeof navigator === 'undefined' || typeof navigator.clipboard?.write !== 'function') return false
  return Item.supports ? Item.supports('image/png') : true
}

/** The size a copied picture of `width` × `height` gets (TODO §3 C). */
export function copyImageSize(width: number, height: number): { width: number; height: number } {
  if (width * height <= COPY_IMAGE_MAX_PIXELS) return { width, height }
  const scale = COPY_IMAGE_LONG_EDGE / Math.max(width, height)
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) }
}

async function decodeImage(blob: Blob): Promise<HTMLImageElement> {
  const url = URL.createObjectURL(blob)
  const image = new Image()
  image.decoding = 'async'
  image.src = url
  try {
    await image.decode()
    return image
  } catch {
    throw new DeliveryError('decode', 'The picture could not be decoded')
  } finally {
    // Drawn from the decoded image: the address is not needed any more.
    window.setTimeout(() => URL.revokeObjectURL(url), 0)
  }
}

/** The picture in `blob` (any format the browser shows, SVG included) as a PNG of the size `copyImageSize` gives. EXIF
 * orientation is applied, other metadata is not kept; an animation keeps its first frame. */
export async function pngForClipboard(blob: Blob): Promise<Blob> {
  const image = await decodeImage(blob)
  // An SVG without a size of its own has none here: it is drawn at the size a browser gives such a picture.
  const natural = { width: image.naturalWidth || 1024, height: image.naturalHeight || 1024 }
  const size = copyImageSize(natural.width, natural.height)
  if (blob.type === 'image/png' && size.width === natural.width && size.height === natural.height) return blob
  const canvas = document.createElement('canvas')
  canvas.width = size.width
  canvas.height = size.height
  const context = canvas.getContext('2d')
  if (!context) throw new DeliveryError('decode', 'No canvas to draw the picture on')
  context.imageSmoothingQuality = 'high'
  context.drawImage(image, 0, 0, size.width, size.height)
  const png = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
  canvas.width = 0
  canvas.height = 0
  if (!png) throw new DeliveryError('decode', 'The picture could not be encoded')
  return png
}

/**
 * C "Copy image". Call it inside the click or key handler: Safari takes the clipboard item only while handling the
 * gesture, with its picture to follow (a Promise), so the item is made at once and the bytes are read and encoded after.
 */
export function copyImage(load: () => Promise<Blob>): Promise<void> {
  const Item = clipboardItemCtor()
  if (!canCopyImage() || !Item) return Promise.reject(new DeliveryError('unsupported', 'This browser cannot copy pictures'))
  let failure: unknown = null
  const png = (async () => {
    let blob: Blob
    try {
      blob = await load()
    } catch (error) {
      throw (failure = error instanceof DeliveryError ? error : new DeliveryError('read', error instanceof Error ? error.message : String(error)))
    }
    try {
      return await pngForClipboard(blob)
    } catch (error) {
      throw (failure = error instanceof DeliveryError ? error : new DeliveryError('decode', String(error)))
    }
  })()
  return navigator.clipboard.write([new Item({ 'image/png': png })]).catch((error: unknown) => {
    // The picture failed: that is the reason, not the write it made fail.
    if (failure) throw failure
    if (error instanceof DOMException && error.name === 'NotAllowedError') throw new DeliveryError('denied', error.message)
    throw new DeliveryError('denied', error instanceof Error ? error.message : String(error))
  })
}

/**
 * Copies `text` through a selected field. The browser allows this while it handles the user's click, also in a frame
 * whose embedder did not delegate `clipboard-write` (#865) and on a page without HTTPS.
 */
function copyThroughSelection(text: string): boolean {
  if (typeof document === 'undefined') return false
  const focused = document.activeElement instanceof HTMLElement ? document.activeElement : null
  const field = document.createElement('textarea')
  field.value = text
  field.readOnly = true
  field.setAttribute('aria-hidden', 'true')
  field.style.cssText = 'position:fixed;top:0;left:-9999px;opacity:0'
  // Inside an open dialog: a focus trap or a modal does not let a field outside it take the focus.
  ;(focused?.closest('dialog, [role="dialog"]') ?? document.body).append(field)
  try {
    field.focus({ preventScroll: true })
    field.select()
    return document.execCommand('copy')
  } catch {
    return false
  } finally {
    field.remove()
    focused?.focus({ preventScroll: true })
  }
}

/**
 * Plain text on the clipboard (a path, an object ID, a link, a message); a refusal is reported, never swallowed. Call it
 * inside the click or key handler.
 */
export async function copyText(text: string): Promise<void> {
  let failure = new DeliveryError('unsupported', 'The clipboard is not available')
  if (typeof navigator !== 'undefined' && typeof navigator.clipboard?.writeText === 'function') {
    try {
      await navigator.clipboard.writeText(text)
      return
    } catch (error) {
      failure = new DeliveryError('denied', error instanceof Error ? error.message : String(error))
    }
  }
  if (!copyThroughSelection(text)) throw failure
}

// ─── D: send a copy ───

/** The largest file read whole into memory to be handed over. */
export const SEND_COPY_MAX_BYTES = 200 * 1024 * 1024

/** The largest file this browser's share sheet takes. */
export function sendCopyMaxBytes(): number {
  return typeof navigator !== 'undefined' && isChromium(navigator) ? CHROMIUM_SHARE_MAX_BYTES : SEND_COPY_MAX_BYTES
}

/** The media type a file is shared with here; null when the browser would refuse the file (see `shareTypes.ts`). */
function shareTypeOf(name: string, mime?: string): string | null {
  return isChromium(navigator) ? chromiumShareType(name) : mime || 'application/octet-stream'
}

/** Whether this browser's share sheet takes a file of this name, type and size (desktop Firefox and Chrome on Linux
 * take none, Chromium elsewhere only some types: no Markdown, ZIP or Office document). */
export function canSendCopy(name: string, mime?: string, size?: number): boolean {
  if (typeof navigator === 'undefined' || typeof navigator.share !== 'function' || typeof navigator.canShare !== 'function') return false
  if (typeof size === 'number' && size > sendCopyMaxBytes()) return false
  const type = shareTypeOf(name, mime)
  if (!type) return false
  try {
    return navigator.canShare({ files: [new File([], name || 'file', { type })] })
  } catch {
    return false
  }
}

export type SendCopyState = 'idle' | 'preparing' | 'ready' | 'failed'

interface PreparedCopy {
  key: string
  state: SendCopyState
  file?: File
  error?: string
}

// One copy is prepared at a time: the one of the menu open now (the file is held in memory until another one replaces it).
let prepared: PreparedCopy | null = null
const listeners = new Set<() => void>()
const changed = () => listeners.forEach((listener) => listener())

/**
 * Starts reading the file for D (when a menu that offers it opens): the share sheet must open within the click, too
 * soon to read the file then.
 */
export function prepareSendCopy(key: string, file: { name: string; mime?: string }, load: () => Promise<Blob>): Promise<void> {
  if (prepared?.key === key && prepared.state !== 'failed') return Promise.resolve()
  const entry: PreparedCopy = { key, state: 'preparing' }
  prepared = entry
  changed()
  return load().then((blob) => {
    if (blob.size > sendCopyMaxBytes()) throw new Error('too large')
    const type = shareTypeOf(file.name, file.mime || blob.type)
    if (!type) throw new Error('not a type the share sheet takes')
    entry.file = new File([blob], file.name, { type })
    entry.state = navigator.canShare?.({ files: [entry.file] }) ? 'ready' : 'failed'
  }).catch((error: unknown) => {
    entry.state = 'failed'
    entry.error = error instanceof Error ? error.message : String(error)
  }).finally(() => {
    if (prepared === entry) changed()
  })
}

export function sendCopyState(key: string): SendCopyState {
  return prepared?.key === key ? prepared.state : 'idle'
}

/** Opens the share sheet with the prepared file (inside the click). `cancelled` when the user closed the sheet. */
export async function sendPreparedCopy(key: string): Promise<'sent' | 'cancelled'> {
  const file = prepared?.key === key ? prepared.file : undefined
  if (!file) throw new DeliveryError('read', 'The copy is not ready yet')
  try {
    await navigator.share({ files: [file] })
    return 'sent'
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') return 'cancelled'
    throw error
  }
}

export function subscribeSendCopy(listener: () => void): () => void {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

/** Re-renders when a prepared copy becomes ready (or fails). */
export function useSendCopyState(key: string | null): SendCopyState {
  return useSyncExternalStore(subscribeSendCopy, () => (key ? sendCopyState(key) : 'idle'), () => 'idle')
}
