/* What the service tells about a directory beyond its members (目录控件 TODO §3): who may change what, each file's
 * rating, and for a mounted directory the files of its folder in Files (§3.5). `dir.list` answers all of it; offline,
 * or where it cannot be asked, the directory as read stands, unrated. A mounted directory's files are no Workspace
 * assets: they are read, previewed and shown through the Workspace by their name (`mountReader`), and changed with the
 * `dir.mount_*` methods instead of a Commit. */

import { useCallback } from 'react'
import { unwrap } from '../../api/client'
import type { Json, Result } from '../../api/types'
import { useLoad } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import type { AssetReader } from '../media/previewGrant'
import type { DirectoryMember, Rating } from './model'

export interface DirectoryListing {
  entity_id: string
  /** The folder a mounted directory is (`/home/<owner>/…`), or null. */
  mount: string | null
  members: Record<string, DirectoryMember>
  /** A mounted folder with more than the service lists. */
  truncated: boolean
  /** How many people's ratings count (the owner and the people the directory is shared with by name). */
  raters: number
  can: { update: boolean; append: boolean }
}

type Listed = DirectoryMember & { node_id?: string; etag?: string }

/** A mounted directory's file as the reader below names it: its place, and its version (a file changed in Files is
 * shown again). */
export const mountedId = (entityId: string, name: string, etag: string | undefined) => `${encodeURIComponent(`${entityId}/${name}`)}@${etag ?? ''}`
const mountedPath = (id: string) => decodeURIComponent(id.slice(0, id.lastIndexOf('@')))

async function listDirectory(store: WorkspaceStore, entityId: string): Promise<DirectoryListing | null> {
  let answer: Result<Omit<DirectoryListing, 'members'> & { members: Record<string, Listed> }>
  try {
    answer = await store.session.call('dir.list', { workspace_id: store.session.workspaceId, entity_id: entityId })
  } catch { return null }
  const listed = unwrap(answer)
  const members: Record<string, DirectoryMember> = {}
  for (const [name, member] of Object.entries(listed.members ?? {})) {
    members[name] = listed.mount && member.kind === 'file' ? { ...member, object_id: mountedId(entityId, name, member.etag) } : member
  }
  return { entity_id: entityId, mount: listed.mount ?? null, members, truncated: Boolean(listed.truncated), raters: listed.raters ?? 0, can: listed.can ?? { update: false, append: false } }
}

/** The service's listing of `entityId`, asked again when the directory changes (`version`); null where there is none. */
export function useDirectoryListing(store: WorkspaceStore, entityId: string, version: number | string) {
  const load = useCallback(() => listDirectory(store, entityId), [store, entityId])
  return useLoad<DirectoryListing | null>(load, version)
}

/** The files of a mounted directory as assets are read: through the Workspace by their name. */
const mountReaders = new WeakMap<WorkspaceStore, AssetReader>()
export function mountReader(store: WorkspaceStore): AssetReader {
  let reader = mountReaders.get(store)
  if (!reader) {
    const session = store.session
    reader = {
      workspaceId: session.workspaceId,
      read: (id) => session.fetchMountedFile(mountedPath(id)),
      grant: async () => [],
      still: (target, edge) => session.serviceStill('objectId' in target ? { path: mountedPath(target.objectId) } : target, edge),
      stillsFirst: async () => true,
    }
    mountReaders.set(store, reader)
  }
  return reader
}

/** A rating of 0–5 (null takes the caller's back): of an asset, or of a mounted directory's file by its name. */
export async function rateFile(store: WorkspaceStore, target: { objectId: string } | { entityId: string; name: string }, value: number | null) {
  const params: Record<string, Json> = 'objectId' in target ? { object_id: target.objectId } : { entity_id: target.entityId, name: target.name }
  unwrap(await store.session.call<Result<{ value: number | null }>>('asset.rate', { workspace_id: store.session.workspaceId, ...params, value }))
}

/** A change of a mounted directory's folder (`dir.mount_remove | mount_move | mount_mkdir`). */
export async function changeMounted(store: WorkspaceStore, method: 'dir.mount_remove' | 'dir.mount_move' | 'dir.mount_mkdir', entityId: string, params: Record<string, Json>) {
  unwrap(await store.session.call<Result<Record<string, Json>>>(method, { workspace_id: store.session.workspaceId, entity_id: entityId, ...params }))
}

/** Mount the directory on a folder of the owner's Files (`cyfs:///home/<owner>/…`), or take the mount away (null). */
export async function setMount(store: WorkspaceStore, entityId: string, folder: string | null, rev: number, label: string) {
  const outcome = await store.submit({
    editId: `directory:${entityId}:mount`, label,
    operations: [folder ? { op: 'entity.set_keys', entity_id: entityId, keys: [{ key: 'mount', value: folder, expect: { rev } }] } : { op: 'entity.unset_keys', entity_id: entityId, keys: [{ key: 'mount', expect: { rev } }] }],
  })
  return outcome.status === 'accepted' || outcome.status === 'saved_locally'
}

/** Who a rating summary counts and what it adds up to: everyone's (an unrated person counts 3) and the caller's own. */
export const ratedBy = (rating: Rating | undefined) => Object.keys(rating?.by ?? {}).length
