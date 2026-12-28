/** ZIP downloads packed by the server (`zip_start` / `zip_status` / `zip_cancel`, nfs_server.md §16). */

import type { DownloadLimit, ZipSource, ZipState } from '../downloads'
import { registerZipSource } from '../downloads'
import type { UiError } from '../state'
import { ensureSession, nfspBaseUrl, nfspClient } from './client'
import { nfspToUiError } from './errors'

interface WireZip {
  id: string
  state: ZipState['phase']
  name: string
  items: number
  bytes: number
  packed_items: number
  packed_bytes: number
  omitted?: { path: string; reason: string }[]
  url?: string
  expires_at?: number
  error?: { code: string; message: string; reason?: string } & Partial<Record<'items' | 'bytes' | 'max_items' | 'max_bytes', number>> & { partial?: boolean; path?: string }
}

const REASONS: Record<string, string> = {
  zip_busy: 'The server is packing too much for other downloads right now. Try again later.',
  zip_disk_full: 'The server does not have enough free space to pack this.',
  zip_empty: 'Nothing in this selection can be downloaded.',
  source_changing: '"{{path}}" keeps changing while it is read. Try again when it is no longer being written.',
}

function errorOf(error: NonNullable<WireZip['error']>): UiError {
  const { code, reason, path } = error
  if (reason && REASONS[reason]) return { code, messageKey: `filebrowser.download.error.${reason}`, fallback: REASONS[reason], retryable: true, details: { reason, path } }
  return nfspToUiError({ code })
}

function limitOf(error: WireZip['error']): DownloadLimit | undefined {
  if (error?.reason !== 'zip_too_large') return undefined
  return { items: error.items ?? 0, bytes: error.bytes ?? 0, maxItems: error.max_items ?? 0, maxBytes: error.max_bytes ?? 0, partial: !!error.partial }
}

async function call<T>(method: string, args: Record<string, unknown>): Promise<T> {
  try {
    await ensureSession()
    return await nfspClient().copyCall<T>(method, args)
  } catch (error) { throw nfspToUiError(error) }
}

const source: ZipSource = {
  async start(entries, name) {
    const items = entries.map((entry) => ({ at: { path: entry.path }, name: entry.name }))
    return (await call<WireZip>('zip_start', { items, name, utc_offset_minutes: -new Date().getTimezoneOffset() })).id
  },
  async state(id) {
    const wire = await call<WireZip>('zip_status', { id })
    return {
      phase: wire.state, name: wire.name, items: wire.items, bytes: wire.bytes, doneItems: wire.packed_items, doneBytes: wire.packed_bytes,
      omitted: wire.omitted ?? [], url: wire.url && `${nfspBaseUrl()}${wire.url}`, expiresAt: wire.expires_at,
      error: wire.error && errorOf(wire.error), tooLarge: limitOf(wire.error),
    }
  },
  cancel: async (id) => { await call('zip_cancel', { id }) },
}

export const registerNfspZipSource = () => registerZipSource(source)
