/* A document on canvases: shown in one more place, or made into a separate one; an empty one goes again. */

import { randomId } from '../../api/ids'
import type { EntityEnvelope, Json, Operation } from '../../api/types'
import { aiwsT } from '../../i18n'
import { RichTextCollab } from '../../richtext/collab'
import { perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'
import { placesOf } from './documentLink'
import { chosenName } from './preview'

interface MadeDocument { cellId: string; sourceId: string; commitId: string | null }

const justMade = perWorkspace(() => ({ document: null as MadeDocument | null }))

/** A document made a moment ago: left without a word in it, it goes again (and its data with it). */
export function noteMadeDocument(store: WorkspaceStore, made: MadeDocument) { justMade(store).document = made }

/** The user went on to something else (`stays`: not yet). */
export function leaveMadeDocument(store: WorkspaceStore, stays: (made: MadeDocument) => boolean = () => false) {
  const made = justMade(store).document
  if (!made || stays(made)) return
  justMade(store).document = null
  void dropBlankDocument(store, made).catch((error: unknown) => console.warn('[aiworkspace] an empty document stays', error))
}

/** Take a new document back when nothing was written in it and nothing else was done with it. */
async function dropBlankDocument(store: WorkspaceStore, made: MadeDocument): Promise<void> {
  const cell = store.outline.get(made.cellId)
  const alone = placesOf(store, made.sourceId).length === 1
  const discussed = store.outline.all().some((entity) => !entity.deleted && entity.type_id === 'buckyos.annotation' && (entity.target_id === made.cellId || entity.target_id === made.sourceId))
  if (!cell || cell.deleted || !alone || discussed || !(await RichTextCollab.blank(store, made.sourceId))) return
  const done = store.undo.snapshot().undo
  const at = done.findLastIndex((entry) => (entry.kind === 'commit' ? entry.commit_id === made.commitId : entry.kind === 'pending' && !made.commitId))
  if (at < 0 || done.slice(at + 1).some((entry) => entry.kind !== 'editor')) return
  if (at === done.length - 1) { await store.undo.undo(); return }
  await store.submit({ editId: `blank:${made.cellId}`, label: aiwsT('aiworkspace.canvas.delete.label', { count: 1 }), operations: [{ op: 'entity.delete', entity_id: made.cellId, expect: { rev: cell.life_rev } }] })
}

/** A copy of a document in `folderId`: what makes it, and its id. */
function copyOf(store: WorkspaceStore, source: EntityEnvelope, folderId: string): { id: string; operation: Operation } {
  const id = randomId('d')
  const name = chosenName(source)
  const operation: Operation = {
    op: 'entity.clone', entity_id: source.entity_id, new_entity_id: id, parent_id: folderId,
    order_key: store.core.order_key_between(store.outline.childrenOf(folderId).at(-1)?.order_key ?? undefined, undefined),
    ...(name ? { name: `${name} 2` } : {}),
  }
  return { id, operation }
}

/** What a duplicated Block shows: the same document once more, or a copy of its own. */
export function duplicateAs(store: WorkspaceStore, operations: Operation[], source: EntityEnvelope, folderId: string, separate: boolean): Operation[] {
  const rest = operations.filter((op) => op.op !== 'entity.clone')
  const copy = separate ? copyOf(store, source, folderId) : null
  const shown = copy?.id ?? source.entity_id
  return [...(copy ? [copy.operation] : []), ...rest.map((op) => {
    const payload = op.payload as Record<string, Json> | undefined
    return op.op === 'entity.create' && payload?.source_ref ? { ...op, payload: { ...payload, source_ref: { ...(payload.source_ref as Record<string, Json>), entity_id: shown } } } : op
  })]
}

/** These Blocks get documents of their own (Blocks of one document share one); the other places keep the original. */
export async function separateDocuments(store: WorkspaceStore, cellIds: readonly string[], folderId: string): Promise<boolean> {
  const copies = new Map<string, { id: string; operation: Operation }>()
  const operations: Operation[] = []
  for (const cellId of cellIds) {
    const cell = store.outline.get(cellId)
    const source = cell?.deleted ? undefined : store.outline.get(cell?.source_id ?? '')
    if (!source) continue
    let copy = copies.get(source.entity_id)
    if (!copy) {
      await RichTextCollab.settled(store, source.entity_id)
      copy = copyOf(store, source, folderId)
      copies.set(source.entity_id, copy)
      operations.push(copy.operation)
    }
    const read = await store.session.read<{ key_revs?: Record<string, number> }>(cellId)
    operations.push({ op: 'entity.set_keys', entity_id: cellId, keys: [{ key: 'source_ref', value: { entity_id: copy.id }, expect: { rev: read.content.key_revs?.source_ref ?? 0 } }] })
  }
  if (!operations.length) return false
  const outcome = await store.submit({ editId: `separate:${cellIds[0]}`, label: aiwsT('aiworkspace.documents.separate'), operations })
  return outcome.status === 'accepted' || outcome.status === 'saved_locally'
}
