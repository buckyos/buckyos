/**
 * Mounts: a folder of the Zone that is a link to another address — a folder of
 * the device the file service runs on (`file://`) or a network share (`smb://`).
 *
 * The backend (NFSP `mount.*` or the mock) is behind one registry, like the
 * other File Browser data sources; components only see these shapes.
 */

import { useSyncExternalStore } from 'react'
import type { UiError } from './state'

export type MountScheme = 'file' | 'smb'

export interface MountInfo {
  id: string
  /** DFS path of the folder the mount shows up as (`/home/alice/photo`). */
  path: string
  /** Where it leads: `file:///…` or `smb://server/share[/folder]`, never with a password. */
  target: string
  scheme: MountScheme
  state: 'online' | 'offline'
  username?: string
  /** Why the share is not connected, as the system reported it. */
  error?: string
}

export interface MountSchemes {
  file: {
    available: boolean
    /** Needs a BuckyOS sudo token (the owner confirms their password). */
    sudo?: boolean
    reason?: string
  }
  smb: {
    available: boolean
    /** The server lists the shares of a server; otherwise the share name is typed. */
    listShares?: boolean
    reason?: string
    detail?: string
  }
}

export interface MountCredentials {
  username?: string
  password?: string
}

export interface MountBrowseEntry {
  name: string
  kind: 'share' | 'dir'
  url: string
  comment?: string
}

export interface MountBrowseResult {
  target: string
  parent: string | null
  /** The address itself can be mounted (a share or a folder, not a bare server). */
  mountable: boolean
  truncated: boolean
  entries: MountBrowseEntry[]
}

export interface DiscoveredHost {
  address: string
  name?: string
  url: string
}

export interface MountDiscovery {
  hosts: DiscoveredHost[]
  /** The networks that were asked, e.g. `192.168.1.0/24`. */
  networks: string[]
  scanned: number
}

/** Options of a call that touches a folder of the device. */
export interface MountCallOptions {
  credentials?: MountCredentials
  /** BuckyOS sudo token (`aud: nfs-server`) for `file://` targets. */
  sudoToken?: string
}

export interface MountSource {
  list(): Promise<{ mounts: MountInfo[]; schemes: MountSchemes }>
  add(parentPath: string, name: string, target: string, options?: MountCallOptions): Promise<MountInfo>
  remove(id: string): Promise<void>
  reconnect(id: string, credentials?: MountCredentials): Promise<MountInfo>
  discover(): Promise<MountDiscovery>
  browse(target: string, options?: MountCallOptions): Promise<MountBrowseResult>
}

/** What the file service says when a mount cannot be made, by the `reason` it reports. */
const MOUNT_ERRORS: Record<string, { code: string; fallback: string }> = {
  smb_auth: { code: 'PERMISSION_DENIED', fallback: 'The server did not accept this account or password' },
  smb_host: { code: 'NOT_FOUND', fallback: 'No file server answers at this address' },
  smb_share: { code: 'NOT_FOUND', fallback: 'The server has no share or folder with this name' },
  smb_unavailable: { code: 'UNSUPPORTED', fallback: 'This device cannot connect to network shares' },
  mount_name: { code: 'NAMESPACE_CONFLICT', fallback: 'This name already exists here' },
  mount_target: { code: 'INVALID_ARGUMENT', fallback: 'Choose an existing folder or a share' },
  mount_inside_zone: { code: 'INVALID_ARGUMENT', fallback: 'This folder already belongs to your Zone' },
  mount_nested: { code: 'UNSUPPORTED', fallback: 'A mount cannot be placed inside another mount' },
  mount_parent: { code: 'UNSUPPORTED', fallback: 'A mount can only be added to a folder of your Zone' },
  mount_owner_only: { code: 'PERMISSION_DENIED', fallback: 'Only the Zone owner can mount a folder of this device' },
  mount_offline: { code: 'UNAVAILABLE', fallback: 'The mounted folder is not connected' },
  mount_scheme: { code: 'UNSUPPORTED', fallback: 'Only smb:// and file:// addresses can be mounted' },
  link_privilege: { code: 'UNSUPPORTED', fallback: 'Windows needs administrator rights or Developer Mode to link a network share' },
}

/** The display-safe error of a mount failure, or null when `reason` is not one of them. */
export function mountUiError(reason: unknown, code?: string): UiError | null {
  const shape = typeof reason === 'string' ? MOUNT_ERRORS[reason] : undefined
  if (!shape) return null
  return { code: code ?? shape.code, messageKey: `filebrowser.mount.error.${reason}`, fallback: shape.fallback, retryable: false, details: { reason } }
}

export const mountErrorReason = (err: unknown): string | null => {
  const reason = (err as { details?: { reason?: unknown } } | null)?.details?.reason
  return typeof reason === 'string' ? reason : null
}

let source: MountSource | null = null
const sourceListeners = new Set<() => void>()

export function registerMountSource(next: MountSource): () => void {
  source = next
  sourceListeners.forEach((listener) => listener())
  return () => {
    if (source === next) source = null
    sourceListeners.forEach((listener) => listener())
  }
}

/** Whether this backend offers mounts (an nfs-server that advertises them answers after its hello). */
export function useMountsAvailable(): boolean {
  return useSyncExternalStore((listener) => { sourceListeners.add(listener); return () => { sourceListeners.delete(listener) } }, () => source !== null)
}

/** Null when this backend has no mounts (the entry points stay hidden). */
export function mountSource(): MountSource | null {
  return source
}

export function mountSchemeOf(target: string): MountScheme | null {
  const lower = target.trim().toLowerCase()
  if (lower.startsWith('smb://') || lower.startsWith('\\\\') || lower.startsWith('//')) return 'smb'
  if (lower.startsWith('file://') || lower.startsWith('/') || /^[a-z]:[\\/]/.test(lower)) return 'file'
  return null
}

/** The name a new mount gets by default: the last part of its address. */
export function mountNameOf(target: string): string {
  const trimmed = target.trim().replace(/[\\/]+$/, '')
  const rest = trimmed.replace(/^[a-z]+:\/\/(?:[^/@]*@)?/i, '').replace(/^[\\/]{2}/, '')
  const parts = rest.split(/[\\/]/).filter(Boolean)
  const last = parts.at(-1) ?? ''
  try {
    return decodeURIComponent(last).replace(/[<>:"|?*\\/]/g, ' ').trim()
  } catch {
    return last
  }
}

/** A typed server (`nas`, `192.168.1.20`, `\\nas\photo`) as an `smb://` address. */
export function smbAddressOf(input: string): string {
  const text = input.trim()
  if (/^smb:\/\//i.test(text)) return text
  return `smb://${text.replace(/^[\\/]+/, '').replace(/\\/g, '/')}`
}
