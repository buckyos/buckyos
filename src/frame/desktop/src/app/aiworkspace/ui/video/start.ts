/* Ways into smart video editing (TODO E1): a new Workspace for it, or videos chosen in an album. Small, because the
 * dialogs and the directories carry it; the Blocks themselves are loaded when they are shown. */

import { BOARD, HOME, LIBRARY, LIBRARY_FILES, libraryOps, RAW, studioOps, STUDIO, type Role } from '@video/studio.ts'
import { DEFAULT_LIMITS, isPhoto, type FileRef, type Limits } from '@video/model.ts'
import { type AiwsClient, unwrap } from '../../api/client'
import { PROTOCOL_VERSION, type Json, type Operation, type WorkspaceSummary } from '../../api/types'
import { aiwsT, currentAiwsLocale } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import { mediaKindOf } from '../media/kinds'

export { BOARD, HOME }
export const draftKey = (cellId: string) => `block:${cellId}/draft`

export interface Picked { title: string; role: Role; file: FileRef; size?: number; media_type?: string }
/** What was chosen so far, kept for this person on every device until it is sent. A pick without a `file` is still on
 * its way up (`key` is then the upload). */
export interface Draft { picks: (Omit<Picked, 'file'> & { key: string; file?: FileRef })[]; limits: Limits; topic?: string }
export const NOTHING: Draft = { picks: [], limits: DEFAULT_LIMITS }
export const MATERIAL_ACCEPT = 'video/*,audio/*,image/jpeg,image/png,image/webp,.jpg,.jpeg,.png,.webp'

export const roleOf = (type: string, name: string): Role | null => {
  const kind = mediaKindOf(type, name)
  return kind === 'video' || isPhoto(name, type) ? 'footage' : kind === 'audio' ? 'music' : null
}
export const hasStudio = (store: WorkspaceStore) => { const e = store.outline.get(STUDIO); return Boolean(e && !e.deleted) }
/** Whether this person can have videos made here at all. */
export const canStart = (store: WorkspaceStore) => (hasStudio(store) ? Boolean(store.outline.get(RAW)?.capabilities.some((c) => c === 'append' || c === 'update')) : store.session.info().capabilities.includes('structure'))

export function readDraft(store: WorkspaceStore, cellId: string): Draft {
  const now = store.userState.get<Json>(draftKey(cellId)) as unknown as Draft | null | undefined
  return now?.picks ? now : NOTHING
}
export function writeDraft(store: WorkspaceStore, cellId: string, next: Draft | null, flush = true) {
  store.userState.set(draftKey(cellId), next as unknown as Json)
  if (flush) void store.userState.flush(draftKey(cellId))
}
export function withPicks(draft: Draft, picks: readonly Picked[]): Draft {
  const seen = new Set(draft.picks.map((p) => p.file?.object_id))
  const added = picks.flatMap((p) => {
    const key = p.file.object_id
    if (seen.has(key)) return []
    seen.add(key)
    return [{ ...p, key }]
  })
  const chosen = new Map(picks.map((p) => [p.file.object_id, p]))
  const kept = draft.picks.map((p) => {
    const pick = p.file && chosen.get(p.file.object_id)
    return pick && pick.file.entity_id === p.file?.entity_id ? { ...p, file: pick.file, title: pick.title } : p
  })
  return { ...draft, picks: [...kept, ...added] }
}

export async function openLibrary(store: WorkspaceStore, open: (id: string) => void): Promise<void> {
  const canvas = store.outline.get(LIBRARY)
  if (!canvas && store.session.info().capabilities.includes('structure')) {
    const editId = 'video:library'
    const locale = currentAiwsLocale()
    const outcome = await store.submit({ editId, label: aiwsT('aiworkspace.video.library'), operations: libraryOps(locale) as Operation[], undoable: false })
    if (outcome.status !== 'accepted' && !store.outline.get(LIBRARY)) throw new Error(store.edits.get(editId)?.detail ?? aiwsT('aiworkspace.video.notSaved'))
  }
  const files = store.outline.get(LIBRARY_FILES)
  open(files && !files.deleted && files.source_id === RAW && !store.outline.get(LIBRARY)?.deleted ? LIBRARY : RAW)
}

export async function ensureStudio(store: WorkspaceStore): Promise<void> {
  if (hasStudio(store)) return
  const outcome = await store.submit({ editId: 'video:studio', label: aiwsT('aiworkspace.video.title'), operations: studioOps(currentAiwsLocale()) as Operation[], undoable: false })
  // somebody else may have made it a moment ago
  if (outcome.status !== 'accepted' && !hasStudio(store)) throw new Error(store.edits.get('video:studio')?.detail ?? aiwsT('aiworkspace.video.notSaved'))
}

/** Files of this Workspace, put on the board; `open` then shows it. */
export async function startWith(store: WorkspaceStore, files: readonly { entity_id: string; member: string; name: string; object_id: string; size?: number; media_type?: string }[], open: (id: string) => void): Promise<void> {
  await ensureStudio(store)
  writeDraft(store, BOARD, withPicks(readDraft(store, BOARD), files.flatMap((f): Picked[] => {
    const role = roleOf(f.media_type ?? '', f.name)
    return role ? [{ title: f.name, role, file: { entity_id: f.entity_id, member: f.member, object_id: f.object_id }, size: f.size, media_type: f.media_type }] : []
  })))
  open(HOME)
}

export async function newVideoWorkspace(client: AiwsClient, title: string): Promise<WorkspaceSummary> {
  const workspace = unwrap(await client.wsCreate(title.trim() || aiwsT('aiworkspace.video.title')))
  const result = await client.commit({
    protocol_version: PROTOCOL_VERSION, workspace_id: workspace.workspace_id, epoch: workspace.epoch, idempotency_key: 'video/studio', session_id: 'new', origin: 'human',
    message: aiwsT('aiworkspace.video.title'), operations: studioOps(currentAiwsLocale()) as Operation[],
  })
  if (result.status !== 'accepted') throw new Error(aiwsT('aiworkspace.video.notSaved'))
  return workspace
}
