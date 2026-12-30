/* A sticky note's discussion as the first draft of a document (notepads/aiws-document-block-todo.md §5 D5): the note's
 * words and picture and the conclusions someone picks. The replies, votes and names stay with the note; the document
 * links back to it, and that link is how the note finds the document it became. */

import { randomId } from '../../api/ids'
import type { AstNode, EntityEnvelope, Json, Operation } from '../../api/types'
import { aiwsT } from '../../i18n'
import type { AnnotationMark } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { layoutSurface } from '../canvas/layout'
import { surfacesOf } from '../canvas/surfaceOps'
import { textDocument } from '../canvas/transfer'
import { siblingKey } from '../notes/placement'
import { readableSource, titleIn } from './preview'

export interface NoteDraft { title: string; conclusions: string[] }

/** The size a document's card is placed at. */
export const CARD = { w: 340, h: 260 }
const GAP = 40

export const paragraph = (content: AstNode[]): AstNode => ({ type: 'paragraph', attrs: { block_id: randomId('b') }, ...(content.length ? { content } : {}) })
export const heading = (level: number, text: string): AstNode => ({ type: 'heading', attrs: { block_id: randomId('b'), level }, content: [{ type: 'text', text }] })
const lines = (text: string): AstNode[] => ((textDocument(text)?.content ?? []) as AstNode[]).filter((line) => line.content?.length)
const bullets = (items: AstNode[][]): AstNode => ({ type: 'bullet_list', attrs: { block_id: randomId('b') }, content: items.map((content) => ({ type: 'list_item', attrs: { block_id: randomId('b') }, content })) })

/** The first line of a note names the document made of it. */
export const noteTitle = (note: AnnotationMark) => titleIn((note.payload.body ?? '').split('\n').find((line) => line.trim()) ?? '')

export function pictureOf(store: WorkspaceStore, note: AnnotationMark): string | null {
  const id = note.payload.image_ref?.entity_id
  return id && readableSource(store.outline.get(id)) ? id : null
}

export function noteDocument(note: AnnotationMark, draft: NoteDraft, picture: string | null): AstNode {
  const body = lines(note.payload.body ?? '')
  const said = titleIn((body[0]?.content ?? []).map((node) => node.text ?? '').join(''))
  const items = (note.payload.checklist ?? []).map((item) => lines(item.text)).filter((item) => item.length)
  const picked = draft.conclusions.map(lines).filter((item) => item.length)
  return { type: 'doc', content: [
    ...(draft.title ? [heading(1, draft.title)] : []),
    ...(draft.title && said === draft.title ? body.slice(1) : body),
    ...(items.length ? [bullets(items)] : []),
    ...(picture ? [{ type: 'image', attrs: { block_id: randomId('b'), ref: { entity_id: picture } } }] : []),
    ...(picked.length ? [heading(2, aiwsT('aiworkspace.documents.fromNote.result')), bullets(picked)] : []),
    paragraph([{ type: 'text', text: aiwsT('aiworkspace.documents.fromNote.source') }, { type: 'object_link', attrs: { ref: { entity_id: note.entityId }, label: noteTitle(note) || aiwsT('aiworkspace.blocks.note.discussion') } }]),
  ] }
}

/** The canvases this user may put a new document on. */
export function canvasesFor(store: WorkspaceStore): EntityEnvelope[] {
  return surfacesOf(store).filter((surface) => surface.capabilities.includes('structure') && store.outline.get(surface.content_folder_id ?? '')?.capabilities.includes('structure'))
}

/** The document a note became, the first of them; `null`: none this user can read. */
export async function documentOfNote(store: WorkspaceStore, noteId: string): Promise<string | null> {
  const { incoming } = await store.session.relations(noteId)
  const made = incoming.flatMap((line) => (line.kind === 'object_link' ? store.outline.get(line.entity_id) ?? [] : [])).filter((entity) => entity.type_id === 'buckyos.richtext' && readableSource(entity))
  return made.sort((a, b) => (a.created_seq ?? 0) - (b.created_seq ?? 0))[0]?.entity_id ?? null
}

/** Beside the note (or the wall it hangs on) when it is on this canvas, else to the right of everything; never on a Block. */
function spotFor(store: WorkspaceStore, surfaceId: string, beside: EntityEnvelope | undefined): { x: number; y: number } {
  const placed = [...layoutSurface(store.outline, surfaceId).values()].filter((l) => l.parentId === surfaceId)
  if (!placed.length) return { x: GAP, y: GAP }
  const from = placed.find((l) => l.entity.entity_id === beside?.entity_id)?.bounds
  const spot = from ? { x: from.x + from.w + GAP, y: from.y } : { x: Math.max(...placed.map((l) => l.bounds.x + l.bounds.w)) + GAP, y: Math.min(...placed.map((l) => l.bounds.y)) }
  for (;;) {
    const hit = placed.find(({ bounds: b }) => b.x < spot.x + CARD.w && spot.x < b.x + b.w && b.y < spot.y + CARD.h && spot.y < b.y + b.h)
    if (!hit) return { x: Math.round(spot.x), y: Math.round(spot.y) }
    spot.y = hit.bounds.y + hit.bounds.h + GAP
  }
}

/** The canvas a new document goes on; one that is only being made has no Blocks yet. */
export type DocumentPlace = Pick<EntityEnvelope, 'entity_id' | 'content_folder_id' | 'layout'>

/** A new document and the Block that shows it (a card on a free canvas). `pictures` become copies of its own: the
 * originals may go with what they belong to. */
export function newDocumentOps(store: WorkspaceStore, surface: DocumentPlace, pictures: readonly string[], content: (copies: ReadonlyMap<string, string>) => AstNode, beside?: EntityEnvelope): { cellId: string; sourceId: string; operations: Operation[] } {
  const folder = surface.content_folder_id ?? 'data'
  const [cellId, sourceId] = [randomId('c'), randomId('d')]
  const free = surface.layout?.mode === 'free'
  const copies = new Map<string, string>()
  const operations: Operation[] = []
  let key = siblingKey(store, folder)
  for (const picture of pictures) {
    const copy = randomId('d')
    copies.set(picture, copy)
    operations.push({ op: 'entity.clone', entity_id: picture, new_entity_id: copy, parent_id: folder, order_key: key })
    key = store.core.order_key_between(key, undefined)
  }
  operations.push(
    { op: 'entity.create', entity_id: sourceId, type_id: 'buckyos.richtext', parent_id: folder, order_key: key, payload: { content: content(copies) as unknown as Json } },
    { op: 'entity.create', entity_id: cellId, type_id: 'buckyos.cell', parent_id: surface.entity_id, order_key: siblingKey(store, surface.entity_id, free ? undefined : beside?.entity_id),
      ...(free ? { placement: { ...spotFor(store, surface.entity_id, beside), ...CARD } } : {}), payload: { view: { type: 'richtext' }, source_ref: { entity_id: sourceId }, ...(free ? { config: { display: 'card' } } : {}) } },
  )
  return { cellId, sourceId, operations }
}

export function noteDocumentOps(store: WorkspaceStore, note: AnnotationMark, draft: NoteDraft, surface: EntityEnvelope) {
  const original = pictureOf(store, note)
  // on a wall the note hangs in it: what stands on the canvas itself is the wall
  let beside = store.outline.all().find((cell) => cell.type_id === 'buckyos.cell' && cell.source_id === note.entityId && !cell.deleted && store.outline.ancestors(cell.entity_id).includes(surface.entity_id))
  while (beside && beside.parent_id !== surface.entity_id) beside = store.outline.get(beside.parent_id ?? '')
  return newDocumentOps(store, surface, original ? [original] : [], (copies) => noteDocument(note, draft, original ? copies.get(original) ?? null : null), beside)
}
