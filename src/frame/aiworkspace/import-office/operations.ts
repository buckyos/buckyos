/* A docx plan → commit operations (Office 导入 TODO §3.2): every segment is a Block on the flow page in document
 * order — a rich text entity in the page's content folder with its Cell, or a picture's asset entity with its asset
 * Cell — and the original file last as a file Block; or the whole of it is one document, its pictures standing between
 * the paragraphs (`buildDocumentOperations`), shown by one Cell. A slide deck goes through the draw.io importer's
 * `buildOperations` page by page instead. Batches keep each data entity before the Cell showing it and stay under
 * the core's 10 000 operations and the service's 8 MiB request body. */

import { keysAfter, randomId } from '../import-drawio/keys.ts'
import type { ImportOp, UploadedAsset } from '../import-drawio/operations.ts'
import type { Json } from '../import-drawio/convert.ts'
import type { DocPlan } from './plan.ts'
import { LIMITS, measure, type AstNode } from './richtext.ts'

export interface DocTarget {
  /** The flow page and its content folder, and the last order keys among their children (null: empty). */
  surfaceId: string
  contentFolderId: string
  afterKey: string | null
  contentAfterKey: string | null
  /** Uploaded pictures by plan image key; absent or null → the picture is left out. */
  assets: Map<string, UploadedAsset | null>
  /** The original file, a file Block after the text (kept for "open as is" and download). */
  original?: { object_id: string; file_name: string } | null
  newId?: (prefix: string) => string
}

export interface BuiltDoc {
  ops: ImportOp[]
  /** The page's new Cells, in order. */
  blocks: string[]
  /** Pictures left out because they could not be stored. */
  missing: number
}

export function buildDocOperations(plan: DocPlan, target: DocTarget): BuiltDoc {
  const newId = target.newId ?? randomId
  const shown = plan.segments.filter((s) => s.kind === 'richtext' || target.assets.get(s.image))
  const extra = target.original ? 1 : 0
  const cellKeys = keysAfter(target.afterKey, shown.length + extra)
  const dataKeys = keysAfter(target.contentAfterKey, shown.length + extra)
  const ops: ImportOp[] = []
  const blocks: string[] = []
  const names = new Map(plan.images.map((i) => [i.key, i.name]))
  shown.forEach((segment, k) => {
    const dataId = newId('d')
    const cellId = newId('c')
    if (segment.kind === 'richtext') {
      ops.push({ op: 'entity.create', entity_id: dataId, type_id: 'buckyos.richtext', parent_id: target.contentFolderId, order_key: dataKeys[k], payload: { content: segment.content as unknown as Json } })
      ops.push({ op: 'entity.create', entity_id: cellId, type_id: 'buckyos.cell', parent_id: target.surfaceId, order_key: cellKeys[k], payload: { view: { type: 'richtext' }, source_ref: { entity_id: dataId } } })
    } else {
      const asset = target.assets.get(segment.image)!
      const payload: Record<string, Json> = { object_id: asset.object_id, file_name: (asset.file_name || names.get(segment.image) || 'image').slice(0, 255), ...(segment.pixels ? { image: segment.pixels } : {}) }
      ops.push({ op: 'entity.create', entity_id: dataId, type_id: 'buckyos.asset-ref', parent_id: target.contentFolderId, order_key: dataKeys[k], payload })
      ops.push({ op: 'entity.create', entity_id: cellId, type_id: 'buckyos.cell', parent_id: target.surfaceId, order_key: cellKeys[k], payload: { view: { type: 'asset' }, source_ref: { entity_id: dataId }, ...(segment.title ? { title: segment.title } : {}) } })
    }
    blocks.push(cellId)
  })
  if (target.original) {
    const dataId = newId('d')
    const cellId = newId('c')
    ops.push({ op: 'entity.create', entity_id: dataId, type_id: 'buckyos.asset-ref', parent_id: target.contentFolderId, order_key: dataKeys[shown.length], payload: { object_id: target.original.object_id, file_name: target.original.file_name.slice(0, 255) } })
    ops.push({ op: 'entity.create', entity_id: cellId, type_id: 'buckyos.cell', parent_id: target.surfaceId, order_key: cellKeys[shown.length], payload: { view: { type: 'asset' }, source_ref: { entity_id: dataId } } })
    blocks.push(cellId)
  }
  return { ops, blocks, missing: plan.segments.length - shown.length }
}

/** Why a plan does not fit into one document, or null: what it would hold against the schema's limits. */
export function documentExcess(plan: DocPlan): { blocks: number; text: number } | null {
  let [blocks, text] = [0, 0]
  for (const segment of plan.segments) {
    const held = segment.kind === 'image' ? { blocks: 1, text: segment.title?.length ?? 0 } : measure(segment.content)
    blocks += held.blocks
    text += held.text
  }
  return blocks > LIMITS.max_blocks || text > LIMITS.max_text_utf16 ? { blocks, text } : null
}

/** The whole plan as one text: a picture stands where the document shows it, as wide a share of the column as there.
 * `pictures`: the entities of the plan's images; one without is left out. */
export function documentOf(plan: DocPlan, pictures: ReadonlyMap<string, string>, newId: (prefix: string) => string = randomId): AstNode {
  const content = plan.segments.flatMap((segment): AstNode[] => {
    if (segment.kind === 'richtext') return segment.content.content ?? []
    const entity = pictures.get(segment.image)
    if (!entity) return []
    const share = segment.size ? Math.round((segment.size.w / plan.textWidth) * 100) : 100
    return [{ type: 'image', attrs: { block_id: newId('b'), ref: { entity_id: entity }, ...(share < 100 ? { width: Math.max(5, share) } : {}), ...(segment.title ? { alt: segment.title } : {}) } }]
  })
  return { type: 'doc', content: content.length ? content : [{ type: 'paragraph', attrs: { block_id: newId('b') } }] }
}

export interface DocumentTarget extends Omit<DocTarget, 'afterKey'> {
  /** The Cell's place among the surface's children. */
  orderKey: string
  /** The document's own name, free among the folder's children. */
  name: string
  /** Where and how the Cell stands on a free canvas. */
  placement?: Record<string, number>
  config?: Record<string, Json>
}

/** One document and the Cell showing it; the original file stays in the folder beside it. */
export function buildDocumentOperations(plan: DocPlan, target: DocumentTarget): BuiltDoc & { document: string } {
  const newId = target.newId ?? randomId
  const names = new Map(plan.images.map((i) => [i.key, i.name]))
  const used = [...new Map(plan.segments.flatMap((s) => (s.kind === 'image' ? [[s.image, s] as const] : []))).values()]
  const stored = used.filter((s) => target.assets.get(s.image))
  const keys = keysAfter(target.contentAfterKey, stored.length + 2)
  const pictures = new Map(stored.map((s) => [s.image, newId('d')]))
  const document = newId('d')
  const cell = newId('c')
  const ops: ImportOp[] = stored.map((s, k) => {
    const asset = target.assets.get(s.image)!
    return { op: 'entity.create', entity_id: pictures.get(s.image)!, type_id: 'buckyos.asset-ref', parent_id: target.contentFolderId, order_key: keys[k], payload: { object_id: asset.object_id, file_name: (asset.file_name || names.get(s.image) || 'image').slice(0, 255), ...(s.pixels ? { image: s.pixels } : {}) } }
  })
  if (target.original) ops.push({ op: 'entity.create', entity_id: newId('d'), type_id: 'buckyos.asset-ref', parent_id: target.contentFolderId, order_key: keys[stored.length + 1], payload: { object_id: target.original.object_id, file_name: target.original.file_name.slice(0, 255) } })
  ops.push({ op: 'entity.create', entity_id: document, type_id: 'buckyos.richtext', parent_id: target.contentFolderId, order_key: keys[stored.length], name: target.name, payload: { content: documentOf(plan, pictures, newId) as unknown as Json } })
  ops.push({ op: 'entity.create', entity_id: cell, type_id: 'buckyos.cell', parent_id: target.surfaceId, order_key: target.orderKey, ...(target.placement ? { placement: target.placement } : {}),
    payload: { view: { type: 'richtext' }, source_ref: { entity_id: document }, ...(target.config ? { config: target.config } : {}) } })
  return { ops, blocks: [cell], document, missing: used.length - stored.length }
}
