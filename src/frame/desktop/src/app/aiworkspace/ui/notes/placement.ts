import { STICKY_NOTE_WALL, WALL_NOTE_SIZE, wallSlots } from '@controls/stickyNoteWall'
import { randomId } from '../../api/ids'
import type { EntityEnvelope, Operation, QueryRow } from '../../api/types'
import { aiwsT } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import type { QuickItem, SelectionSpec } from '../canvas/QuickActions'
import type { NotePost, StartNote } from './model'

export function siblingKey(store: WorkspaceStore, parent: string, afterId?: string | null): string {
  const children = store.outline.childrenOf(parent)
  const index = afterId === undefined ? -2 : afterId === null ? -1 : children.findIndex((child) => child.entity_id === afterId)
  if (index === -2 || (afterId && index < 0)) return store.core.order_key_between(children.at(-1)?.order_key ?? undefined, undefined)
  return store.core.order_key_between(children[index]?.order_key ?? undefined, children[index + 1]?.order_key ?? undefined)
}

export interface NoteDraft {
  world?: { x: number; y: number } | null
  parent?: string
  after?: string | null
  start?: StartNote
  wallComposer?: boolean
}

export function writableWall(store: WorkspaceStore, wallId: string, surfaceId: string) {
  const wall = store.outline.get(wallId)
  const path = store.outline.ancestors(wallId)
  return !!wall && wall.kind === STICKY_NOTE_WALL && !wall.deleted && path.includes(surfaceId)
    && !path.some(id => store.outline.get(id)?.locked) && (wall.capabilities.includes('structure') || wall.capabilities.includes('comment'))
    && (wall.write_policy !== 'lock_required' || store.locks.isHeld(wallId))
}

export async function noteDestination(store: WorkspaceStore, surface: EntityEnvelope, draft: NoteDraft) {
  const dest = draft.start?.surface ? store.outline.get(draft.start.surface) : surface
  if (!dest?.content_folder_id || dest.kind !== 'surface' || dest.deleted) throw new Error(aiwsT('aiworkspace.shell.workspace.targetGone'))
  let wallId = draft.start?.wall
  const id = dest.entity_id
  if (!wallId && draft.start) {
    const read = await store.session.read<{ payload: { config?: { default_note_wall?: { entity_id: string } } } }>(id)
    const ref = read.content.payload.config?.default_note_wall
    if (ref) {
      if (!ref.entity_id) throw new Error(aiwsT('aiworkspace.canvas.wall.unavailable'))
      wallId = ref.entity_id
    } else {
      const walls = store.outline.descendants(id).filter(e => e.kind === STICKY_NOTE_WALL)
      if (walls.length > 1 || (!walls.length && draft.wallComposer)) throw new Error(aiwsT('aiworkspace.canvas.wall.unavailable'))
      wallId = walls[0]?.entity_id
    }
  }
  const parent = wallId ?? draft.parent ?? id
  if (store.outline.get(parent)?.kind === STICKY_NOTE_WALL) wallId = parent
  if (wallId && !writableWall(store, wallId, id)) throw new Error(aiwsT('aiworkspace.canvas.wall.unavailable'))
  return { surface: dest, folder: dest.content_folder_id, parent, wallId }
}

type Destination = Awaited<ReturnType<typeof noteDestination>>

export function noteContent(store: WorkspaceStore, folder: string, id: string, post: NotePost, author: string) {
  const operations: Operation[] = []
  let key = siblingKey(store, folder)
  const assetId = post.image ? randomId('a') : undefined
  if (assetId) {
    operations.push({ op: 'entity.create', entity_id: assetId, type_id: 'buckyos.asset-ref', parent_id: folder, order_key: key, payload: post.image })
    key = store.core.order_key_between(key, undefined)
  }
  const payload = {
    kind: 'note', body: post.body, style: { look: post.look, ...(post.color ? { color: post.color } : {}) },
    ...(post.poll ? { poll: post.poll } : {}), ...(post.target ? { target: post.target } : {}),
    ...(author ? { author_name: author } : {}), ...(post.checklist ? { checklist: post.checklist } : {}),
    ...(assetId ? { image_ref: { entity_id: assetId } } : {}), ...(post.notify_all ? { notify_all: true } : {}),
  }
  operations.push({ op: 'entity.create', entity_id: id, type_id: 'buckyos.annotation', parent_id: folder, order_key: key, payload })
  return operations
}

function noteCell(cell: string, source: string, parent: string, order: string, slot?: string): Operation {
  return { op: 'entity.create', entity_id: cell, type_id: 'buckyos.cell', parent_id: parent, order_key: order,
    payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: source }, ...(slot ? { slot } : {}) } }
}

type MirrorConfig = {
  instance?: { seed?: string }
  toolbar?: { zones?: { quick?: { items?: QuickItem[]; selection?: SelectionSpec } } }
}

export async function mirrorNote(store: WorkspaceStore, dest: string, id: string, start: StartNote | undefined, post: NotePost): Promise<Operation[]> {
  const target = post.target
  if (!target || !start) return []
  const selected = start.mirrorId && target.entity_id === start.about?.entity_id && target.selector.record_id === start.about.selector.record_id
  const candidates = selected ? [start.mirrorId!] : start.wall || start.surface
    ? [...new Set(store.outline.all().flatMap(e => e.parent_id && !e.deleted && e.source_id === target.entity_id &&
      e.entity_id.startsWith(e.parent_id + '-') ? [e.parent_id] : []))]
    : []
  const pages = candidates.filter(key => {
    const page = store.outline.get(key)
    return page && key !== dest && !page.deleted && !page.locked && page.kind === 'surface' && page.capabilities.includes('comment')
  })
  if (!pages.length) return []
  const record = !selected && (await store.session.read<QueryRow>(target.entity_id, target.selector)).content.values
  const matches = await Promise.all(pages.map(async key => {
    const { content } = await store.readBatched<{ payload: { config?: MirrorConfig } }>(key)
    const config = content.payload.config
    if (config?.instance?.seed !== key) return
    let after = start.after
    if (record) {
      const quick = config.toolbar?.zones?.quick
      const spec = quick?.selection
      if (spec?.source?.entity_id !== target.entity_id || !spec.mirror ||
          !quick?.items?.some(item => item.action === 'note' && item.target?.entity_id === dest)) return
      const group = record[spec.field]
      const { strip, prefix } = spec.mirror
      if (typeof group !== 'string' || !group.startsWith(strip) || prefix + group.slice(strip.length) !== key) return
      after = spec.mirror.after
    }
    const anchor = after && store.outline.get(key + '-' + after)
    if (anchor && !anchor.deleted && anchor.parent_id === key && anchor.source_id === target.entity_id) return { key, after: anchor.entity_id }
  }))
  const mirrors = matches.filter(m => !!m)
  if (mirrors.length !== 1) return []
  const [mirror] = mirrors
  return [noteCell(randomId('c'), id, mirror.key, siblingKey(store, mirror.key, mirror.after))]
}

export async function placeDiscussion(store: WorkspaceStore, destination: Destination, draft: NoteDraft, source: string,
  operations: Operation[], width: number, freePlacement?: { x: number; y: number; w: number; h: number }) {
  const { parent, wallId, surface } = destination
  const cell = randomId('c')
  const label = aiwsT('aiworkspace.blocks.note.start')
  const after = draft.start ? draft.start.at === 'bottom' ? undefined : null : draft.after
  for (let attempt = 0; attempt < 5; attempt++) {
    const children = store.outline.childrenOf(parent)
    if (wallId && !writableWall(store, wallId, surface.entity_id)) throw new Error(aiwsT('aiworkspace.canvas.wall.unavailable'))
    if (wallId) {
      const existing = children.find(e => e.source_id === source)
      if (existing) return existing.entity_id
    }
    const slot = wallId ? wallSlots(children, width)() : undefined
    const block = noteCell(cell, source, parent, siblingKey(store, parent, wallId ? undefined : after), slot)
    if (slot) block.placement = { x: 'auto', y: 'auto', ...WALL_NOTE_SIZE }
    else if (freePlacement) block.placement = freePlacement
    const result = await store.submit({ editId: 'note:' + source, label, operations: [...operations, block] })
    if (result.status === 'accepted' || result.status === 'saved_locally') return cell
    if (!wallId || (result.status !== 'rejected' && result.status !== 'conflict') ||
        (result.sub_code !== 'SLOT_CONFLICT' && result.code !== 'SLOT_CONFLICT')) return
    await store.outline.reload()
  }
  throw new Error(aiwsT('aiworkspace.canvas.wall.conflict'))
}
