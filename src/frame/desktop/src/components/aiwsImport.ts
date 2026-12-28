/**
 * "Import to AI Workspace…" (notepads/aiws-import-quick-entry-todo.md §3, T1): the one way every entry — Preview's
 * More, Files, a chat message, a HomeStation card, an Agent's deliverable — hands files to AI Workspace. The entry
 * names what it has; this module says whether the entry is offered here and opens the handover panel (AI Workspace's
 * `ui/handover/`, loaded when asked), which asks for the workspace and the canvas, then reads and hands over.
 *
 * - A file of the user's own Zone goes by its reference (a path or an object id) and is read in AI Workspace with the
 *   user's session; anything else — another's object received in a chat or on HomeStation, an archive member, an
 *   Agent's deliverable — is read here, in the host it comes from, as "Download to this device" reads it (Q7), and
 *   becomes the workspace's own resource.
 * - In the Desktop the handover is in memory, to the AI Workspace window of this page ('window'). A Preview opened alone
 *   in a tab has no such window: it opens the workspace's page with the references in its address ('page'), so only
 *   Zone files go from there (Q8).
 *
 * Kept small: the panel and everything of AI Workspace load only when the entry is used.
 */

import { useSyncExternalStore } from 'react'
import type { ZoneContent } from 'buckyos/content'
import { desktopUIStore } from '../models/DesktopUIDataModel'
import { SEND_COPY_MAX_BYTES } from './delivery'
import { readAll } from './preview/io'
import { zoneContentOfPreviewSource } from './preview/transferSource'
import { isCyfsPathRef, PreviewError, type ContentRef, type PreviewReadRef } from './preview/types'

/** A file read here before it is handed over is held in memory whole, then uploaded: the limit "Send a copy…" has. */
export const AIWS_IMPORT_MAX_BYTES = SEND_COPY_MAX_BYTES

/** One file to import. */
export interface AiwsImportItem {
  name: string
  mime?: string
  size?: number
  /** A file of the user's own Zone: handed over by reference. */
  zone?: ZoneContent
  /** Anything else: its bytes, read in the host it comes from once the user has chosen where it goes. */
  read?: (signal: AbortSignal) => Promise<Blob>
}

/** How content reaches AI Workspace from this page: its AI Workspace window, or a workspace page of its own. */
export type AiwsImportWay = 'window' | 'page'

const WORKSPACE_HOST = /^aiws-[a-z0-9]+\./

// ─── Whether the entry is offered ───
// A restricted identity (a Limited account, an External DID) owns no workspace and creates none: no entry. Known once
// AI Workspace's transport has asked; until then the entry is not shown.
let allowed: boolean | null = null
let checking = false
const allowedListeners = new Set<() => void>()
function checkAllowed(): void {
  if (checking) return
  checking = true
  void import('../app/aiworkspace/api/transport')
    .then(async ({ resolveTransport }) => {
      const availability = resolveTransport()
      return availability.ok ? !(await availability.transport.restricted()) : false
    })
    .catch(() => false)
    .then((value) => {
      allowed = value
      allowedListeners.forEach((listener) => listener())
    })
}

/** How "Import to AI Workspace…" goes from this page; null when it is not offered: AI Workspace is not installed, the
 * identity is restricted, or this is a workspace's own page (it is AI Workspace). */
export function aiwsImportWay(): AiwsImportWay | null {
  if (typeof window === 'undefined' || WORKSPACE_HOST.test(window.location.host)) return null
  if (!desktopUIStore.getSnapshot().apps.some((app) => app.id === 'aiworkspace')) return null
  if (allowed === null) { checkAllowed(); return null }
  if (!allowed) return null
  return desktopUIStore.isStandalone() ? 'page' : 'window'
}

const subscribeAllowed = (listener: () => void) => { allowedListeners.add(listener); return () => { allowedListeners.delete(listener) } }

const subscribeWay = (listener: () => void) => {
  const stopApps = desktopUIStore.subscribe(listener)
  const stopAllowed = subscribeAllowed(listener)
  return () => { stopApps(); stopAllowed() }
}

/** `aiwsImportWay`, following the installed Apps and the identity check (a component re-renders only when the answer
 * changes: every chat bubble asks). */
export function useAiwsImportWay(): AiwsImportWay | null {
  return useSyncExternalStore(subscribeWay, aiwsImportWay, () => null)
}

/** The files of `items` that can go the given way (a workspace page takes only Zone references). */
export function importableItems(items: AiwsImportItem[], way: AiwsImportWay | null): AiwsImportItem[] {
  if (!way) return []
  return way === 'page' ? items.filter((item) => item.zone) : items.filter((item) => item.zone || item.read)
}

// ─── The request the panel answers ───

export interface AiwsImportRequest {
  id: number
  items: AiwsImportItem[]
  way: AiwsImportWay
}

let request: AiwsImportRequest | null = null
let nextId = 1
const requestListeners = new Set<() => void>()
const emitRequest = () => requestListeners.forEach((listener) => listener())

/**
 * Opens the handover panel for `items`, over what the user is looking at (a Preview shown full screen leaves full
 * screen first: the panel would be behind it). Nothing is read or handed over until a canvas is chosen; a new request
 * replaces one still open. False when nothing of `items` can be imported from here.
 */
export function importToAiws(items: AiwsImportItem[]): boolean {
  const way = aiwsImportWay()
  const files = importableItems(items, way)
  if (!way || files.length === 0) return false
  if (typeof document !== 'undefined' && document.fullscreenElement) void document.exitFullscreen().catch(() => undefined)
  request = { id: nextId++, items: files, way }
  emitRequest()
  return true
}

export function closeAiwsImport(id?: number): void {
  if (id !== undefined && request?.id !== id) return
  request = null
  emitRequest()
}

export const subscribeAiwsImport = (listener: () => void) => { requestListeners.add(listener); return () => { requestListeners.delete(listener) } }
export const aiwsImportRequest = (): AiwsImportRequest | null => request

/** A response's body as a Blob, refusing one past the limit before it is read. */
export async function readResponse(response: Response): Promise<Blob> {
  if (!response.ok) throw new Error(`HTTP ${response.status}`)
  if (Number(response.headers.get('Content-Length') ?? 0) > AIWS_IMPORT_MAX_BYTES) throw new AiwsImportTooLarge()
  const blob = await response.blob()
  if (blob.size > AIWS_IMPORT_MAX_BYTES) throw new AiwsImportTooLarge()
  return blob
}

/** Reads `url` (with the page's cookies, as a download does) within the limit. */
export function fetchWithin(url: string, signal?: AbortSignal): Promise<Blob> {
  return fetch(url, { credentials: 'include', signal }).then(readResponse)
}

/** A file to be read here is larger than `AIWS_IMPORT_MAX_BYTES`: it goes into My Files first. */
export class AiwsImportTooLarge extends Error {
  constructor() {
    super('too large')
    this.name = 'AiwsImportTooLarge'
  }
}

/** Reads `readRef` whole, as "Download to this device" does, within the limit. */
export function readWithin(readRef: PreviewReadRef, signal?: AbortSignal): Promise<Blob> {
  return readAll(readRef, AIWS_IMPORT_MAX_BYTES, signal).catch((error: unknown) => {
    if (error instanceof PreviewError && error.code === 'TOO_LARGE') throw new AiwsImportTooLarge()
    throw error
  })
}

/** What Preview shows, as a file to import: a file of the user's own Zone (a path) by reference, anything else — an
 * object received from someone, an archive member, a file of this device — by its bytes (`readRef`). Null when it can
 * be neither. */
export function previewImportItem(source: ContentRef, info: { name: string; mime?: string; size?: number; readRef?: PreviewReadRef | null }): AiwsImportItem | null {
  const { name, mime, readRef } = info
  const size = info.size ?? (readRef?.kind === 'blob' ? readRef.blob.size : undefined)
  const zone = isCyfsPathRef(source) ? zoneContentOfPreviewSource(source, { name, ...(mime ? { mime } : {}), ...(size !== undefined ? { size } : {}) }) : null
  if (zone) return { name, mime, size, zone }
  if (!readRef) return null
  return { name, mime, size, read: (signal) => readWithin(readRef, signal) }
}

/** What was offered as a file is a folder (an attachment whose kind the chat did not know yet): only files go. */
export class AiwsImportNotFile extends Error {
  constructor() {
    super('not a file')
    this.name = 'AiwsImportNotFile'
  }
}
