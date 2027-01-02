/* The permission calls of one open workspace (UI 框架 PRD §8, K8): the `acl.*` client methods bound to the workspace,
 * the permissions' revision the views reload by (权限需求 R4: the change stream's `acl_rev`, and the revision every
 * write answers), and the names of principals (Zone users from control-panel, system user groups from the service).
 * Permission operations run online only: never queued, never on the document's undo stack. */

import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { iconCandidates } from '../../../../presentation/model'
import { didPresentationLoader, presentationStore } from '../../../../presentation/store'
import { fetchUserList } from '../../../../api/user_mgr'
import { unwrap } from '../../api/client'
import type { WorkspaceSession } from '../../api/session'
import type { AclAuditItem, AclChange, Json, Result, ShareEntry, Subject } from '../../api/types'
import { useLoad, useSessionStatus, useStore, type Loaded } from '../../state/hooks'
import { useShell } from '../shell/shellContext'
import type { CanvasParts } from '../shell/shareScope'

// ---- the permissions' revision

interface RevState { local: number; listeners: Set<() => void> }
const revs = new WeakMap<WorkspaceSession, RevState>()

function revState(session: WorkspaceSession): RevState {
  let state = revs.get(session)
  if (!state) { state = { local: 0, listeners: new Set() }; revs.set(session, state) }
  return state
}

/** A revision learnt from a write's answer: the views reload at once, without waiting for the change stream. */
export function noteAclRev(session: WorkspaceSession, rev: number | undefined) {
  const state = revState(session)
  if (rev === undefined || rev <= Math.max(state.local, session.info().acl_rev ?? 0)) return
  state.local = rev
  for (const listener of [...state.listeners]) listener()
}

function currentRev(session: WorkspaceSession): number {
  return Math.max(session.info().acl_rev ?? 0, revState(session).local)
}

/** The permissions' revision: it moves whenever an entry, a group, a member, anonymous access or a binding changes. */
export function useAclRev(): number {
  const { session } = useStore()
  const subscribe = useCallback((listener: () => void) => {
    const state = revState(session)
    state.listeners.add(listener)
    const off = session.subscribeAcl(listener)
    return () => {
      state.listeners.delete(listener)
      off()
    }
  }, [session])
  return useSyncExternalStore(subscribe, () => currentRev(session))
}

// ---- reads shared by the views of one revision

const reads = new WeakMap<WorkspaceSession, Map<string, { rev: number; promise: Promise<unknown> }>>()

function cachedRead<T>(session: WorkspaceSession, key: string, rev: number, load: () => Promise<T>): Promise<T> {
  let map = reads.get(session)
  if (!map) { map = new Map(); reads.set(session, map) }
  const known = map.get(key)
  if (known && known.rev === rev) return known.promise as Promise<T>
  const promise = load()
  map.set(key, { rev, promise })
  promise.catch(() => { if (map.get(key)?.promise === promise) map.delete(key) })
  return promise
}

/** A permission read, loaded again whenever the revision moves; views asking the same `key` share one request.
 * `key` null: nothing is loaded. */
export function useAclRead<T>(key: string | null, load: () => Promise<T>): Loaded<T> {
  const { session } = useStore()
  const rev = useAclRev()
  // `key` names what `load` reads: a new closure of the same read is not a new read
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const run = useCallback(() => (key === null ? Promise.resolve(undefined as T) : cachedRead(session, key, rev, load)), [session, key, rev])
  return useLoad<T>(run, `${key}:${rev}`)
}

// ---- the calls

/** Changes one `acl.set` takes. */
const MAX_CHANGES = 500

export type AclApi = ReturnType<typeof makeApi>

function makeApi(shell: ReturnType<typeof useShell>, session: WorkspaceSession) {
  const client = shell.client
  const ws = { workspace_id: session.workspaceId }
  const wrote = <T extends { acl_rev?: number }>(result: Result<T>) => { const r = unwrap(result); noteAclRev(session, r.acl_rev); return r }
  return {
    ws,
    client,
    // reads
    all: async () => unwrap(await client.aclQueryAll(ws)),
    groups: async () => unwrap(await client.aclGroups(ws)),
    entity: async (resource: string) => unwrap(await client.aclQueryEntity(ws, resource)),
    subject: async (subject?: string) => unwrap(await client.aclQuerySubject(ws, subject)),
    explain: async (resource: string, principal?: string) => unwrap(await client.aclExplain(ws, resource, principal)),
    /** A canvas, its content folder, and what it shows from elsewhere: what sharing it opens. */
    canvas: async (id: string): Promise<CanvasParts> => {
      const { content, shown } = unwrap(await client.aclQueryCanvas(ws, id))
      return { id, content: content?.entity_id ?? null, shown: shown.flatMap((r) => r.entity_id ?? []) }
    },
    entries: async (): Promise<ShareEntry[]> => unwrap(await client.wsListEntries(ws)).entries,
    /** The whole operation record, oldest first (at most `max` records). */
    audit: async (max = 5000): Promise<AclAuditItem[]> => {
      const out: AclAuditItem[] = []
      for (let after = 0; out.length < max;) {
        const page = unwrap(await client.aclAudit(ws, after, 1000)).items
        out.push(...page)
        if (page.length < 1000) break
        after = page[page.length - 1].seq
      }
      return out
    },
    // writes (each answers the new revision)
    set: async (changes: AclChange[]) => wrote(await client.aclSet(ws, changes)),
    /** Any number of changes, none included: more than the service takes at once go in turn. */
    setAll: async (changes: AclChange[]) => { for (let i = 0; i < changes.length; i += MAX_CHANGES) wrote(await client.aclSet(ws, changes.slice(i, i + MAX_CHANGES))) },
    setGroup: async (groupId: string, title?: string, description?: string) => wrote(await client.aclSetGroup(ws, groupId, title, description)),
    deleteGroup: async (groupId: string) => wrote(await client.aclDeleteGroup(ws, groupId)),
    members: async (groupId: string, add: string[], remove: string[] = []) => wrote(await client.aclMembers(ws, groupId, add, remove)),
    setAnonymous: async (enabled: boolean) => wrote(await client.aclSetAnonymous(ws, enabled)),
    bindMacro: async (wish: string, groupId: string | null, mode: 'union' | 'intersection') => wrote(await client.aclBindMacro(ws, wish, groupId, mode)),
  }
}

/** The `acl.*` calls of this workspace, and whether they can be made now (online). */
export function useAcl(): { api: AclApi; online: boolean } {
  const shell = useShell()
  const { session } = useStore()
  const status = useSessionStatus()
  const api = useMemo(() => makeApi(shell, session), [shell, session])
  return { api, online: status.kind === 'live' }
}

// ---- names

/** Who a principal or member spec is, by name (§8.2): Zone users from control-panel, system user groups and Agents from
 * the service's subject list. Unknown ones stay their raw id. */
export interface Directory {
  candidates: Subject[]
  agents: ReadonlySet<string>
  userName(id: string): string | null
  avatar(id: string): string | undefined
  sysGroupName(id: string): string | null
}

const subjectLists = new WeakMap<WorkspaceSession, Promise<Subject[]>>()
type Profile = { name?: string; avatar?: string }
const profiles = new WeakMap<WorkspaceSession, { at: number; promise: Promise<Map<string, Profile>> }>()

export function zoneProfiles(session: WorkspaceSession) {
  const known = profiles.get(session)
  if (known && Date.now() - known.at < 60_000) return known.promise
  const promise = fetchUserList().then(({ data }) => {
    const out = new Map<string, Profile>()
    for (const user of data?.users ?? []) {
      const name = user.show_name?.trim()
      const profile = { name: name && name !== user.user_id ? name : undefined, avatar: iconCandidates(user.avatar)[0] }
      out.set(user.user_id, profile)
      if (user.did) out.set(user.did, profile)
    }
    return out
  }, () => new Map<string, Profile>())
  profiles.set(session, { at: Date.now(), promise })
  return promise
}

const EMPTY_DIRECTORY: Directory = { candidates: [], agents: new Set(), userName: () => null, avatar: () => undefined, sysGroupName: () => null }
const PUBLISHED_PERSON = /^(did:(bns|web):|[a-z0-9][a-z0-9_-]*$)/u

function publishedPerson(id: string) {
  if (!PUBLISHED_PERSON.test(id)) return undefined
  const found = presentationStore.get(id)
  if (!found) queueMicrotask(() => void presentationStore.ensure(id, didPresentationLoader(id, 'user', 'en')))
  return found?.status === 'resolved' ? found : undefined
}

export function useDirectory(): Directory {
  const { session } = useStore()
  const load = useCallback(async (): Promise<Directory> => {
    let subjects = subjectLists.get(session)
    if (!subjects) {
      subjects = session.listSubjects().catch(() => [] as Subject[])
      subjectLists.set(session, subjects)
    }
    const [list, names] = await Promise.all([subjects, zoneProfiles(session)])
    const groups = new Map(list.filter((s) => s.subject.startsWith('group:')).map((s) => [s.subject.slice(6), s.name ?? null]))
    return {
      candidates: list,
      agents: new Set(list.filter((s) => s.kind === 'agent').map((s) => s.subject)),
      userName: (id) => names.get(id)?.name ?? null,
      avatar: (id) => names.get(id)?.avatar,
      sysGroupName: (id) => groups.get(id) ?? null,
    }
  }, [session])
  const loaded = useLoad(load)
  const [published, setPublished] = useState(0)
  useEffect(() => presentationStore.subscribe(() => setPublished((n) => n + 1)), [])
  return useMemo(() => {
    const base = loaded.data ?? EMPTY_DIRECTORY
    return {
      ...base,
      userName: (id: string) => base.userName(id) ?? publishedPerson(id)?.title ?? null,
      avatar: (id: string) => base.avatar(id) ?? publishedPerson(id)?.icons[0],
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `published` re-reads the presentation cache
  }, [loaded.data, published])
}

/** The current value of `info()` re-read when the permissions move. */
export function useWorkspaceCaps(): { capabilities: string[]; owner: boolean; anonymous: boolean } {
  const { session } = useStore()
  useAclRev()
  const info = session.info()
  return { capabilities: info.capabilities, owner: info.owner === true, anonymous: info.anonymous === true }
}

/** Raw JSON helpers for audit records. */
export function field(value: Json | undefined, ...path: string[]): Json | undefined {
  let cur: Json | undefined = value
  for (const key of path) {
    if (!cur || typeof cur !== 'object' || Array.isArray(cur)) return undefined
    cur = (cur as Record<string, Json>)[key]
  }
  return cur
}
