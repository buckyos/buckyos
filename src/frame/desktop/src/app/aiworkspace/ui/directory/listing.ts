/* What the service tells about a directory beyond its members (目录控件 TODO §3): who may change what, each file's
 * rating, and for a mounted directory the files of its folder in Files (§3.5). `dir.list` answers all of it; offline,
 * or where it cannot be asked, the directory as read stands, unrated. A mounted directory's files are no Workspace
 * assets: they are read, previewed and shown through the Workspace by their name (`mountReader`), and changed with the
 * `dir.mount_*` methods instead of a Commit. */

import { useCallback, useEffect, useState } from 'react'
import { unwrap } from '../../api/client'
import type { Json, Result } from '../../api/types'
import { describeError } from '../../api/session'
import type { WorkspaceStore } from '../../state/store'
import type { AssetReader } from '../media/previewGrant'
import type { DirectoryMember, PhotoRow, Rating } from './model'

export interface DirectoryListing {
  entity_id: string
  photo_comments?: boolean
  /** The folder a mounted directory is (`/home/<owner>/…`), or null. */
  mount: string | null
  members: Record<string, DirectoryMember>
  /** A mounted folder with more than the service lists. */
  truncated: boolean
  /** How many people's ratings count (the owner and the people the directory is shared with by name). */
  raters: number
  places?: PhotoRow[]
  items?: PhotoRow[]
  matches?: Set<string>
  can: { update: boolean; append: boolean }
}

type Listed = DirectoryMember & { node_id?: string; etag?: string }

/** A mounted directory's file as the reader below names it: its place, and its version (a file changed in Files is
 * shown again). */
export const mountedId = (entityId: string, name: string, etag: string | undefined) => `${encodeURIComponent(`${entityId}/${name}`)}@${etag ?? ''}`
const mountedPath = (id: string) => decodeURIComponent(id.slice(0, id.lastIndexOf('@')))

export async function listDirectory(store: WorkspaceStore, entityId: string, options: Record<string, Json>, names?: string[]): Promise<DirectoryListing | null> {
  const params = { workspace_id: store.session.workspaceId, ...options, ...(names ? { names } : {}) }
  const answer = await store.session.call<Result<Omit<DirectoryListing, 'members'> & { members: Record<string, Listed> }>>('dir.list', { ...params, entity_id: entityId })
  const listed = unwrap(answer)
  const query = options.filter ? unwrap(await store.session.call<Result<{items: { name:string }[]; truncated?: boolean}>>('dir.query', { ...params, entity_ids: [entityId] })) : null
  const matches = query && new Set(query.items.map(x => x.name))
  const members: Record<string, DirectoryMember> = Object.create(null)
  for (const [name, member] of Object.entries(listed.members ?? {})) {
    members[name] = listed.mount && member.kind === 'file' ? { ...member, object_id: mountedId(entityId, name, member.etag) } : member
  }
  return {
    matches: matches ?? undefined, places: listed.places, items: listed.items, entity_id: entityId, mount: listed.mount ?? null,
    photo_comments: !listed.mount && listed.photo_comments === true, members,
    truncated: Boolean(listed.truncated || (query?.truncated ?? (query?.items.length === 10000))),
    raters: listed.raters ?? 0, can: listed.can ?? { update: false, append: false },
  }
}

export function useDirectoryListing(store: WorkspaceStore, entityId: string, options: Record<string,Json>, invalidate: () => void) {
  const [data, setData] = useState<DirectoryListing | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [tick, setTick] = useState(0)
  const reload = useCallback(() => setTick((v) => v + 1), [])
  const key = JSON.stringify(options)
  const scope = JSON.stringify([entityId, key])
  const [displayed, setDisplayed] = useState(scope)
  if (scope !== displayed) {
    setDisplayed(scope)
    setData(null)
    setError(null)
  }
  useEffect(() => {
    if (!entityId) return
    let live = true
    let running = false
    let full = true
    let generation = 0
    const pending = new Set<string>()
    let timer = 0
    const fetch = async () => {
      if (running || !live) return
      running = true
      const snapshot = generation
      const names = full ? undefined : [...pending]
      pending.clear()
      full = false
      try {
        const result = await listDirectory(store,entityId,JSON.parse(key),names)
        if (!live || !result || generation !== snapshot) return
        setError(null)
        setData((prev) => {
          if (!prev || !names) return result
          const members = { ...prev.members }
          const matches = prev.matches && new Set(prev.matches)
          for (const name of names) { delete members[name]; matches?.delete(name) }
          for (const name of result.matches ?? []) matches?.add(name)
          return { ...result, truncated: prev.truncated || result.truncated, matches, members: { ...members, ...result.members } }
        })
      } catch (e) {
        if (live && generation === snapshot) { full = false; setError(describeError(e)); if (!names) setData(null) }
      } finally {
        running = false
        if (live && (full || pending.size)) schedule()
      }
    }
    function schedule() {
      if (!timer) timer = window.setTimeout(() => { timer = 0; void fetch() },100)
    }
    void fetch()
    const off = store.session.subscribeChanges((event) => {
      for (const t of event.touched ?? []) {
        const selector = t.selector as { kind: string; name?: string } | undefined
        if (t.entity_id === entityId) {
          if (selector?.kind === 'folder_member' && selector.name) pending.add(selector.name)
          else { full = true; invalidate() }
        } else if (key.includes(JSON.stringify(t.entity_id))) full = true
      }
      if (full || pending.size) schedule()
    })
    const rated = (e: Event) => {
      const detail = (e as CustomEvent).detail
      if (detail.workspace_id !== store.session.workspaceId || detail.entity_id !== entityId) return
      for (const name of detail.names) pending.add(name)
      schedule()
    }
    const visible = () => { if (document.visibilityState === 'visible') { full = true; schedule() } }
    window.addEventListener('aiws-dir-rated',rated)
    document.addEventListener('visibilitychange',visible)
    const reconnect = store.session.subscribeStatus(() => {
      if (store.session.status().kind === 'live') { full = true; invalidate(); schedule() }
    })
    const acl = store.session.subscribeAcl(() => { generation += 1; setData(null); full = true; schedule() })
    return () => {
      live = false
      window.clearTimeout(timer)
      off()
      acl()
      reconnect()
      window.removeEventListener('aiws-dir-rated',rated)
      document.removeEventListener('visibilitychange',visible)
    }
  },[store,entityId,key,tick,invalidate])
  const confirmRating = (name: string, rating: Rating) => setData((prev) => {
    const member = prev?.members[name]
    if (!prev || prev.entity_id !== entityId || member?.kind !== 'file') return prev
    return { ...prev, members: { ...prev.members, [name]: { ...member, rating } } }
  })
  return { data,error,reload,confirmRating }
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
