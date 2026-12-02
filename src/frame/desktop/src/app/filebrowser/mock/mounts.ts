/**
 * Mock mounts: a small made-up network and device tree so the wizard can be
 * walked without a file service.
 *
 * - Servers found by a scan: `NAS` (192.168.1.20, guest access) and `STUDIO-PC`
 *   (192.168.1.31, needs the account `alice` / any password but `wrong`), plus
 *   one that answers without a name.
 * - `?fbMount=offline` seeds a mount whose share is not connected;
 *   `?fbMount=noshares` makes servers refuse to list their shares;
 *   `?fbMount=nolan` makes the scan find nothing.
 * - Folders of the device need a sudo token, as on a real Zone.
 */

import type { FileEntry } from '../types'
import { invalidateMockPath, mockDelay } from '../data/mockReader'
import { mountUiError, registerMountSource, type MountBrowseEntry, type MountCallOptions, type MountInfo } from '../data/mounts'
import { forgetFolderChildren } from '../data/sidebarSources'
import type { UiError } from '../data/state'
import { normalizeUrl } from '../data/urls'
import { mockAddEntry, mockEntriesAtPath, mockEntryByPath, mockNameExists, mockRemoveEntry } from './data'

const mode = (() => {
  try {
    return new URLSearchParams(window.location.search).get('fbMount') ?? ''
  } catch {
    return ''
  }
})()

const SERVERS: Record<string, { name?: string; account?: string; shares: Record<string, Record<string, string[]>> }> = {
  '192.168.1.20': { name: 'NAS', shares: { photo: { '': ['2023', '2024', 'Family'], '2024': ['Birthday', 'Trip'] }, video: { '': ['Movies'] }, backup: { '': [] } } },
  '192.168.1.31': { name: 'STUDIO-PC', account: 'alice', shares: { Projects: { '': ['2026', 'Archive'] }, Users: { '': ['alice'] } } },
  '192.168.1.77': { shares: { public: { '': [] } } },
}
const ALIASES: Record<string, string> = { nas: '192.168.1.20', 'studio-pc': '192.168.1.31' }

const DEVICE: Record<string, string[]> = {
  '': ['data', 'home', 'mnt'],
  mnt: ['disk1', 'disk2'],
  'mnt/disk1': ['Movies', 'Photos'],
  'mnt/disk2': [],
  data: [],
  home: ['alice'],
  'home/alice': [],
  'mnt/disk1/Movies': [],
  'mnt/disk1/Photos': ['2025'],
  'mnt/disk1/Photos/2025': [],
}

const mounts: MountInfo[] = []
const parentOf = (path: string) => path.slice(0, path.lastIndexOf('/')) || '/'

const fail = (reason: string): UiError => mountUiError(reason)!
const sudoRequired = (): UiError => ({ code: 'SUDO_REQUIRED', messageKey: 'filebrowser.mount.sudoRequired', fallback: 'Confirm your password to see the folders of this device', retryable: true })

function parseSmb(target: string) {
  const rest = target.replace(/^smb:\/\//i, '').replace(/\/+$/, '')
  const [authority, ...segments] = rest.split('/')
  const host = (authority.split('@').pop() ?? '').toLowerCase()
  const address = ALIASES[host] ?? host
  const parts = segments.map((segment) => decodeURIComponent(segment))
  return { host, address, server: SERVERS[address], share: parts[0] ?? '', dirs: parts.slice(1) }
}

function checkAccount(server: (typeof SERVERS)[string], options?: MountCallOptions) {
  if (!server.account) return
  const { username, password } = options?.credentials ?? {}
  if (username !== server.account || !password || password === 'wrong') throw fail('smb_auth')
}

const encode = (segment: string) => encodeURIComponent(segment)

function seed(path: string, target: string, state: MountInfo['state'], children: string[]): MountInfo {
  const info: MountInfo = { id: crypto.randomUUID().slice(0, 12), path, target, scheme: target.startsWith('smb://') ? 'smb' : 'file', state, ...(state === 'offline' ? { error: 'No file server answers at this address' } : {}) }
  const entry: FileEntry = { id: `mount:${info.id}`, name: path.slice(path.lastIndexOf('/') + 1), kind: 'folder', path, modifiedAt: new Date().toISOString(), mount: { id: info.id, target, state, error: info.error } }
  mockAddEntry(entry)
  if (state === 'online') {
    for (const name of children) mockAddEntry({ id: crypto.randomUUID(), name, kind: 'folder', path: `${path}/${name}`, modifiedAt: new Date().toISOString() })
  }
  mounts.push(info)
  return info
}

function live(): MountInfo[] {
  // A mount deleted like any folder is gone from the table too.
  for (const mount of [...mounts]) {
    if (!mockEntryByPath(mount.path)?.mount) mounts.splice(mounts.indexOf(mount), 1)
  }
  return mounts.map((mount) => ({ ...mount }))
}

function touched(path: string) {
  invalidateMockPath(parentOf(path))
  forgetFolderChildren(normalizeUrl(parentOf(path)))
}

let seeded = false
function ensureSeed() {
  if (seeded) return
  seeded = true
  if (mode === 'offline' && mockEntriesAtPath('/home') && !mockNameExists('/home', 'NAS backup')) seed('/home/NAS backup', 'smb://192.168.1.20/backup', 'offline', [])
}

export function registerMockMountSource() {
  ensureSeed()
  return registerMountSource({
    async list() {
      await mockDelay(30, 80)
      return { mounts: live(), schemes: { file: { available: true, sudo: true }, smb: { available: true, listShares: mode !== 'noshares' } } }
    },
    async discover() {
      await mockDelay(500, 700)
      const hosts = mode === 'nolan' ? [] : Object.entries(SERVERS).map(([address, server]) => ({ address, name: server.name, url: `smb://${address}` }))
      return { hosts, networks: ['192.168.1.0/24'], scanned: 253 }
    },
    async browse(target, options) {
      await mockDelay(120, 240)
      if (/^file:\/\//i.test(target)) {
        if (!options?.sudoToken) throw sudoRequired()
        const rel = decodeURIComponent(target.replace(/^file:\/\/\/?/i, '')).replace(/\/+$/, '')
        const names = DEVICE[rel]
        if (!names) throw { code: 'NOT_FOUND', messageKey: 'filebrowser.error.notFound', fallback: 'This item no longer exists', retryable: true } satisfies UiError
        const url = (path: string) => `file:///${path.split('/').filter(Boolean).map(encode).join('/')}`
        return { target: url(rel), parent: rel ? url(rel.split('/').slice(0, -1).join('/')) : null, mountable: true, truncated: false, entries: names.map((name): MountBrowseEntry => ({ name, kind: 'dir', url: url(rel ? `${rel}/${name}` : name) })) }
      }
      const { host, server, share, dirs } = parseSmb(target)
      if (!server) throw fail('smb_host')
      checkAccount(server, options)
      const base = `smb://${host}`
      if (!share) {
        if (mode === 'noshares') throw fail('smb_unavailable')
        return { target: base, parent: null, mountable: false, truncated: false, entries: Object.keys(server.shares).map((name): MountBrowseEntry => ({ name, kind: 'share', url: `${base}/${encode(name)}` })) }
      }
      const names = server.shares[share]?.[dirs.join('/')]
      if (!names) throw fail('smb_share')
      const here = [share, ...dirs].map(encode).join('/')
      return {
        target: `${base}/${here}`,
        parent: dirs.length ? `${base}/${[share, ...dirs.slice(0, -1)].map(encode).join('/')}` : base,
        mountable: true,
        truncated: false,
        entries: names.map((name): MountBrowseEntry => ({ name, kind: 'dir', url: `${base}/${here}/${encode(name)}` })),
      }
    },
    async add(parentPath, name, target, options) {
      await mockDelay(200, 400)
      if (mockEntriesAtPath(parentPath) === undefined) throw fail('mount_parent')
      if (mounts.some((mount) => parentPath === mount.path || parentPath.startsWith(`${mount.path}/`))) throw fail('mount_nested')
      if (mockNameExists(parentPath, name)) throw fail('mount_name')
      const path = `${parentPath === '/' ? '' : parentPath}/${name}`
      if (/^file:\/\//i.test(target)) {
        if (!options?.sudoToken) throw sudoRequired()
        const rel = decodeURIComponent(target.replace(/^file:\/\/\/?/i, '')).replace(/\/+$/, '')
        if (!DEVICE[rel]) throw fail('mount_target')
        const info = seed(path, target, 'online', DEVICE[rel])
        touched(path)
        return { ...info }
      }
      const { server, share, dirs } = parseSmb(target)
      if (!server) throw fail('smb_host')
      if (!share) throw fail('mount_target')
      checkAccount(server, options)
      const names = server.shares[share]?.[dirs.join('/')]
      if (!names) throw fail('smb_share')
      const info = seed(path, target, 'online', names)
      if (options?.credentials?.username) info.username = options.credentials.username
      touched(path)
      return { ...info }
    },
    async remove(id) {
      await mockDelay(60, 120)
      const mount = mounts.find((item) => item.id === id)
      if (!mount) return
      mockRemoveEntry(`mount:${id}`)
      mounts.splice(mounts.indexOf(mount), 1)
      touched(mount.path)
    },
    async reconnect(id, credentials) {
      await mockDelay(300, 500)
      const mount = mounts.find((item) => item.id === id)
      if (!mount) throw { code: 'NOT_FOUND', messageKey: 'filebrowser.error.notFound', fallback: 'This item no longer exists', retryable: true } satisfies UiError
      if (credentials?.password === 'wrong') throw fail('smb_auth')
      mount.state = 'online'
      delete mount.error
      if (credentials?.username) mount.username = credentials.username
      const entry = mockEntryByPath(mount.path)
      if (entry?.mount) entry.mount = { ...entry.mount, state: 'online', error: undefined }
      touched(mount.path)
      return { ...mount }
    },
  })
}
