/* What the handover panel reads (TODO aiws-import-quick-entry §3.1): the workspaces the user may write to, recent first,
 * and one workspace's canvas tree with the canvas this user last had open — without opening the workspace (no session,
 * no replica), and without reading the files to import. */

import { unwrap, type AiwsClient } from '../../api/client'
import type { EntityEnvelope, Json, WorkspaceListItem } from '../../api/types'
import { OutlineModel } from '../../state/outline'
import { readRecentList } from '../../state/recent'
import { COLLAPSED_KEY, entriesOf, SURFACES_ROOT, type TreeSource } from '../surfaces/tree'

/** The recent workspaces listed before "All workspaces". */
export const RECENT_SHOWN = 5

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })

/** A workspace the user may put something into: it may add to a canvas, or change the document at all. A workspace
 * shared read-only (a public class, a view link) is not listed; a canvas inside that this user may not add to is shown
 * in the tree, not chosen. */
export function writableWorkspace(workspace: WorkspaceListItem): boolean {
  return workspace.capabilities.some((c) => c === 'structure' || c === 'append' || c === 'update')
}

export interface WorkspaceChoices {
  /** Opened most recently (this window's record and the service's, on any device), newest first. */
  recent: WorkspaceListItem[]
  /** Every writable workspace, by title. */
  all: WorkspaceListItem[]
}

export async function loadWorkspaces(client: AiwsClient): Promise<WorkspaceChoices> {
  const [list, local] = await Promise.all([client.wsList().then((r) => unwrap(r).workspaces), readRecentList(client.transport).catch(() => [])])
  const usable = list.filter(writableWorkspace)
  const localAt = new Map(local.filter((e) => e.kind === 'workspace').map((e) => [e.id, e.at]))
  const openedAt = (w: WorkspaceListItem): string | null => {
    const here = localAt.get(w.workspace_id) ?? null
    const server = w.opened_at ?? null
    return !server ? here : here && here > server ? here : server
  }
  const recent = usable.filter((w) => openedAt(w)).sort((a, b) => openedAt(b)!.localeCompare(openedAt(a)!)).slice(0, RECENT_SHOWN)
  return { recent, all: [...usable].sort((a, b) => collator.compare(a.title, b.title)) }
}

export interface CanvasTree extends TreeSource {
  /** The canvas this user had open last (`surface:active`), when it is still there. */
  active: string | null
  /** The folders this user keeps collapsed in the canvas picker. */
  collapsed: string[]
  /** How long the outline took to read (the TODO asks how a workspace of hundreds of canvases does). */
  readMs: number
}

export async function loadCanvasTree(client: AiwsClient, workspaceId: string): Promise<CanvasTree> {
  const ws = { workspace_id: workspaceId }
  const outline = new OutlineModel(async () => unwrap(await client.outline(ws)).entities, async () => [], null)
  const started = performance.now()
  const [, state] = await Promise.all([
    outline.reload().then(() => undefined),
    client.wsGetUserState(ws).then((r) => unwrap(r).entries, () => ({} as Record<string, Json>)),
  ])
  const readMs = Math.round(performance.now() - started)
  const remembered = typeof state['surface:active'] === 'string' ? state['surface:active'] : null
  const active = remembered && outline.get(remembered)?.kind === 'surface' ? remembered : null
  const collapsed = Array.isArray(state[COLLAPSED_KEY]) ? (state[COLLAPSED_KEY] as Json[]).filter((id): id is string => typeof id === 'string') : []
  return { outline, active, collapsed, readMs }
}

/** Every readable canvas, in tree order. */
export function canvasesOf(tree: TreeSource): EntityEnvelope[] {
  const out: EntityEnvelope[] = []
  const walk = (parentId: string) => {
    for (const e of entriesOf(tree, parentId)) {
      if (e.kind === 'folder') walk(e.entity_id)
      else out.push(e)
    }
  }
  walk(SURFACES_ROOT)
  return out
}

/** A canvas this user may add to (the right a dropped file needs: `structure` on it). */
export function canAddTo(surface: EntityEnvelope): boolean {
  return surface.capabilities.includes('structure')
}

/** A folder a new canvas may be made in. */
export function canCreateIn(tree: TreeSource, folderId: string): boolean {
  return Boolean(tree.outline.get(folderId)?.capabilities.includes('structure'))
}
