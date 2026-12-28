/**
 * NFSP `mount.*` (nfs-server extension, advertised as the `mount` feature).
 *
 * Calls that touch a folder of the device (`file://`) go through a sudo
 * session opened with the owner's BuckyOS sudo token; everything else uses the
 * window's normal session.
 */

import { NfspClient } from '../../../../api/nfsp_client'
import { forgetFolderChildren } from '../sidebarSources'
import {
  registerMountSource,
  type MountBrowseResult,
  type MountCallOptions,
  type MountDiscovery,
  type MountInfo,
  type MountSchemes,
} from '../mounts'
import { normalizeUrl } from '../urls'
import { ensureSession, nfspBaseUrl, nfspClient } from './client'
import { nfspToUiError } from './errors'
import { notifyDfsPath } from './invalidation'
import { cyfsToDfsPath } from './mapping'

interface WireMount {
  id: string
  path: string
  target: string
  scheme: 'file' | 'smb'
  state: 'online' | 'offline'
  username?: string
  error?: string
}

export function mapMount(wire: WireMount): MountInfo {
  return { id: wire.id, path: cyfsToDfsPath(wire.path) ?? wire.path, target: wire.target, scheme: wire.scheme, state: wire.state, username: wire.username, error: wire.error }
}

const parentOf = (path: string) => path.slice(0, path.lastIndexOf('/')) || '/'

/** Folder listings and the tree both show mounts: refresh them where one changed. */
function touched(path: string) {
  const parent = parentOf(path)
  void nfspClient().invalidateContainer(parent).catch(() => undefined)
  notifyDfsPath(parent)
  forgetFolderChildren(normalizeUrl(parent))
}

/** The sudo session of the token the wizard holds: one hello for all its calls, gone with the next token. */
let sudoSession: { token: string; client: Promise<NfspClient> } | null = null

function sudoClient(token: string): Promise<NfspClient> {
  if (sudoSession?.token === token) return sudoSession.client
  void sudoSession?.client.then((old) => old.bye()).catch(() => undefined)
  const client = new NfspClient({ baseUrl: nfspBaseUrl(), sessionToken: async () => token })
  const ready = client.hello().then(() => client)
  sudoSession = { token, client: ready }
  return ready
}

async function call<T>(method: string, args: Record<string, unknown>, sudoToken?: string): Promise<T> {
  try {
    if (!sudoToken) {
      await ensureSession()
      return await nfspClient().copyCall<T>(method, args)
    }
    return (await (await sudoClient(sudoToken)).call(method, { args })) as T
  } catch (err) {
    // A session that failed (expired token, restarted service) is not reused.
    if (sudoToken && sudoSession?.token === sudoToken) sudoSession = null
    throw nfspToUiError(err)
  }
}

const credentialArgs = (options?: MountCallOptions) => {
  const username = options?.credentials?.username?.trim()
  return username ? { username, password: options?.credentials?.password ?? '' } : {}
}

export function registerNfspMountSource() {
  return registerMountSource({
    async list() {
      const result = await call<{ mounts: WireMount[]; schemes: { file: MountSchemes['file']; smb: { available: boolean; list_shares?: boolean; reason?: string; detail?: string } } }>('mount.list', {})
      return {
        mounts: result.mounts.map(mapMount),
        schemes: { file: result.schemes.file, smb: { available: result.schemes.smb.available, listShares: result.schemes.smb.list_shares, reason: result.schemes.smb.reason, detail: result.schemes.smb.detail } },
      }
    },
    async add(parentPath, name, target, options) {
      const result = await call<{ mount: WireMount }>('mount.add', { parent: { path: parentPath }, name, target, ...credentialArgs(options) }, options?.sudoToken)
      const mount = mapMount(result.mount)
      touched(mount.path)
      return mount
    },
    async remove(id) {
      const { mounts } = await this.list()
      await call('mount.remove', { id })
      const gone = mounts.find((mount) => mount.id === id)
      if (gone) touched(gone.path)
    },
    async reconnect(id, credentials) {
      const result = await call<{ mount: WireMount }>('mount.reconnect', { id, ...(credentials ? { username: credentials.username ?? '', password: credentials.password ?? '' } : {}) })
      const mount = mapMount(result.mount)
      touched(mount.path)
      return mount
    },
    discover: () => call<MountDiscovery>('mount.discover', {}),
    browse: (target, options) => call<MountBrowseResult>('mount.browse', { target, ...credentialArgs(options) }, options?.sudoToken),
  })
}
