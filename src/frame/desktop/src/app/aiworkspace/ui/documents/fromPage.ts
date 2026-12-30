/* A flow page of text and pictures as one document (notepads/aiws-document-block-todo.md §7 N1): what goes into it, in
 * the page's order, and what does not. The page is not touched: its comments, its address and what points at it stay
 * there, and the document's last line leads back to it. A page that holds anything else — tables, controls, parts with
 * permissions of their own — is not merged. The other way round, a document grows into a canvas by being shown on it. */

import { LIMITS, measure, type AstNode as OfficeNode } from '@office/richtext'
import { randomId } from '../../api/ids'
import type { AclEntry, AstNode, EntityEnvelope, Json, Operation, RichTextContent } from '../../api/types'
import { aiwsT } from '../../i18n'
import { RichTextCollab } from '../../richtext/collab'
import { setConfigOp } from '../../state/settings'
import type { WorkspaceStore } from '../../state/store'
import { createSurfaceOps } from '../canvas/surfaceOps'
import { SURFACES_ROOT } from '../surfaces/tree'
import { placesOf } from './documentLink'
import { heading, newDocumentOps, paragraph } from './fromNote'
import { readableSource, titleIn } from './preview'

type Part = { heading: string } | { picture: string; label: string } | { text: string; content: AstNode[] }

/** Why a page is not merged. */
export interface PageObstacles {
  /** Blocks and groups that are neither text nor pictures, by what they are called. */
  others: string[]
  /** Something on it cannot be read by this user. */
  hidden: boolean
  /** It, a folder it is in or a part of it has permissions of its own. */
  permissions: boolean
}

export interface PageContents {
  parts: Part[]
  headings: string[]
  pictures: number
  /** Discussions and sticky notes on the page and its texts. */
  comments: number
  /** Links and embedded objects in the texts that this user cannot follow. */
  lost: { links: number; embeds: number }
  /** Places elsewhere that point at the page or something on it. */
  incoming: number
  /** Texts that are shown in other places too. */
  shared: number
}

const isPicture = (source: EntityEnvelope) => source.type_id === 'buckyos.asset-ref' && Boolean(source.media_type?.startsWith('image/'))
const titleOf = (entity: EntityEnvelope) => entity.title?.trim() || entity.name || entity.entity_id

/** The page's Blocks in reading order, or what stands in the way. */
function blocksOf(store: WorkspaceStore, page: EntityEnvelope): { blocks: ({ heading: string } | { cell: EntityEnvelope; source: EntityEnvelope })[]; notes: string[]; others: string[]; hidden: boolean } {
  const out: ReturnType<typeof blocksOf> = { blocks: [], notes: [], others: [], hidden: false }
  const walk = (parentId: string) => {
    for (const child of store.outline.treeChildrenOf(parentId)) {
      const source = store.outline.get(child.source_id ?? '')
      if (child.path_only) out.hidden = true
      else if (child.type_id === 'buckyos.container' && child.kind === 'group') {
        if (child.title?.trim()) out.blocks.push({ heading: titleIn(child.title) })
        walk(child.entity_id)
      } else if (child.type_id !== 'buckyos.cell') out.others.push(titleOf(child))
      else if (child.view_type === 'note') out.notes.push(child.entity_id)
      else if (child.view_type !== 'richtext' && child.view_type !== 'asset') out.others.push(titleOf(child))
      else if (!readableSource(source)) out.hidden = true
      else if (child.view_type === 'richtext' ? source.type_id === 'buckyos.richtext' : isPicture(source)) out.blocks.push({ cell: child, source })
      else out.others.push(titleOf(source))
    }
  }
  walk(page.entity_id)
  return out
}

export function pageObstacles(store: WorkspaceStore, page: EntityEnvelope, entries: readonly AclEntry[]): PageObstacles {
  const { blocks, others, hidden } = blocksOf(store, page)
  const folder = page.content_folder_id ?? ''
  const ids = new Set([...store.outline.ancestors(page.entity_id), ...store.outline.descendants(page.entity_id).map((e) => e.entity_id), folder, ...blocks.flatMap((b) => ('source' in b ? [b.source.entity_id] : []))])
  for (const above of store.outline.ancestors(SURFACES_ROOT)) ids.delete(above)
  return { others, hidden, permissions: entries.some((entry) => entry.resource.entity_id !== null && ids.has(entry.resource.entity_id)) }
}

export async function readPage(store: WorkspaceStore, page: EntityEnvelope): Promise<PageContents> {
  const { blocks, notes } = blocksOf(store, page)
  const lost = { links: 0, embeds: 0 }
  const parts = (await Promise.all(blocks.map(async (block): Promise<Part[]> => {
    if ('heading' in block) return [block]
    const { cell, source } = block
    if (cell.view_type === 'asset') return [{ picture: source.entity_id, label: cell.title?.trim() || source.title?.trim() || '' }]
    await RichTextCollab.settled(store, source.entity_id)
    const { content } = await store.session.read<RichTextContent>(source.entity_id)
    const nodes = (content.content.content ?? []).flatMap((node) => carried(store, node, lost))
    return nodes.some(says) ? [{ text: source.entity_id, content: nodes }] : []
  }))).flat()
  const texts = blocks.flatMap((block) => ('cell' in block && block.cell.view_type === 'richtext' ? [block.source.entity_id] : []))
  const onPage = new Set([page.entity_id, ...store.outline.descendants(page.entity_id).map((e) => e.entity_id), ...texts])
  const pointing = new Set<string>()
  for (const { incoming } of await Promise.all([...onPage].map((id) => store.session.relations(id)))) {
    for (const line of incoming) if ((line.kind === 'object_link' || line.kind === 'object_embed') && !onPage.has(line.entity_id)) pointing.add(line.entity_id)
  }
  const pictures = new Set(parts.flatMap(picturesOf))
  return {
    parts, pictures: pictures.size, lost, incoming: pointing.size,
    headings: parts.flatMap((part) => ('heading' in part ? [part.heading] : 'content' in part ? part.content.filter((node) => node.type === 'heading').map((node) => titleIn(words(node))).filter(Boolean) : [])),
    comments: notes.length + store.outline.all().filter((entity) => !entity.deleted && entity.type_id === 'buckyos.annotation' && onPage.has(entity.target_id ?? '')).length,
    shared: new Set(texts.filter((id) => placesOf(store, id).some(({ surface }) => surface.entity_id !== page.entity_id))).size,
  }
}

const words = (node: AstNode): string => node.text ?? (node.type === 'object_link' ? String(node.attrs?.label ?? '') : (node.content ?? []).map(words).join(''))
const says = (node: AstNode): boolean => node.type === 'image' || node.type === 'object_embed' || node.type === 'horizontal_rule' || Boolean(node.text?.trim()) || node.type === 'object_link' || (node.content ?? []).some(says)
const refOf = (node: AstNode) => (node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id

/** A node as the document takes it: its own ids, and no way to what this user cannot open. */
function carried(store: WorkspaceStore, node: AstNode, lost: PageContents['lost']): AstNode[] {
  const target = refOf(node)
  if (target && !readableSource(store.outline.get(target))) {
    if (node.type === 'object_link') { lost.links += 1; const label = String(node.attrs?.label ?? ''); return label ? [{ type: 'text', text: label, ...(node.marks ? { marks: node.marks } : {}) }] : [] }
    lost.embeds += 1
    return []
  }
  const content = node.content?.flatMap((child) => carried(store, child, lost))
  return [{ ...node, ...(node.attrs?.block_id ? { attrs: { ...node.attrs, block_id: randomId('b') } } : {}), ...(content ? { content } : {}) }]
}

const imagesIn = (node: AstNode): string[] => (node.type === 'image' ? [refOf(node) ?? ''].filter(Boolean) : (node.content ?? []).flatMap(imagesIn))
const picturesOf = (part: Part): string[] => ('picture' in part ? [part.picture] : 'content' in part ? part.content.flatMap(imagesIn) : [])

const withPictures = (node: AstNode, copies: ReadonlyMap<string, string>): AstNode => ({
  ...node,
  ...(node.type === 'image' ? { attrs: { ...node.attrs, ref: { entity_id: copies.get(refOf(node) ?? '') ?? refOf(node) ?? '' } } } : {}),
  ...(node.content ? { content: node.content.map((child) => withPictures(child, copies)) } : {}),
})

/** The document as it will read; `copies`: its pictures, once they are its own. */
export function pageDocument(page: EntityEnvelope, contents: PageContents, title: string, copies: ReadonlyMap<string, string> = new Map()): AstNode {
  const body = contents.parts.flatMap((part): AstNode[] => {
    if ('heading' in part) return [heading(2, part.heading)]
    if ('picture' in part) return [{ type: 'image', attrs: { block_id: randomId('b'), ref: { entity_id: copies.get(part.picture) ?? part.picture }, ...(part.label ? { caption: part.label } : {}) } }]
    return part.content.map((node) => withPictures(node, copies))
  })
  const named = body[0]?.type === 'heading' && titleIn(words(body[0])) === titleIn(title)
  return { type: 'doc', content: [
    ...(title && !named ? [heading(1, title)] : []), ...body,
    paragraph([{ type: 'text', text: aiwsT('aiworkspace.documents.fromPage.source') }, { type: 'object_link', attrs: { ref: { entity_id: page.entity_id }, label: titleOf(page) } }]),
  ] }
}

/** What it would hold against one document's limits, when it is over them. */
export function pageExcess(document: AstNode): { blocks: number; text: number } | null {
  const held = measure(document as OfficeNode)
  return held.blocks > LIMITS.max_blocks || held.text > LIMITS.max_text_utf16 ? held : null
}

export interface PageDocumentPlan { page: EntityEnvelope; contents: PageContents; title: string; /** Null: a new canvas of this name. */ surface: EntityEnvelope | null; canvasName: string; /** Take the page out of the canvas navigation. */ unlist: boolean }

/** One Commit: the document with pictures of its own, its Block, the canvas when it is a new one. */
export async function pageDocumentOps(store: WorkspaceStore, plan: PageDocumentPlan): Promise<{ cellId: string; sourceId: string; surfaceId: string; operations: Operation[] }> {
  const made = plan.surface ? null : createSurfaceOps(store, plan.canvasName, 'free')
  const surface = plan.surface ?? { entity_id: made!.surfaceId, content_folder_id: `${made!.surfaceId}-content`, layout: { mode: 'free' as const } }
  const pictures = [...new Set(plan.contents.parts.flatMap(picturesOf))]
  const { cellId, sourceId, operations } = newDocumentOps(store, surface, pictures, (copies) => pageDocument(plan.page, plan.contents, plan.title, copies))
  const unlist = plan.unlist ? [setConfigOp(plan.page.entity_id, { unlisted: true }, (await store.session.read<{ key_revs?: Record<string, number> }>(plan.page.entity_id)).content.key_revs ?? {})] : []
  return { cellId, sourceId, surfaceId: surface.entity_id, operations: [...(made?.ops ?? []), ...operations, ...unlist] }
}

/** A flow page that shows the document itself, with room for more around it: there is still one text. */
export function canvasOfDocumentOps(store: WorkspaceStore, sourceId: string, title: string): { surfaceId: string; operations: Operation[] } {
  const { ops, surfaceId } = createSurfaceOps(store, title, 'flow')
  const cell: Operation = { op: 'entity.create', entity_id: randomId('c'), type_id: 'buckyos.cell', parent_id: surfaceId, order_key: store.core.order_key_between(undefined, undefined), payload: { view: { type: 'richtext' }, source_ref: { entity_id: sourceId } as Json } }
  return { surfaceId, operations: [...ops, cell] }
}
