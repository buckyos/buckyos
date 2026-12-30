/* The data copied Blocks show, read when they are copied (剪贴板规范 §2.1): a paste makes it anew where the original is
 * out of reach — in another workspace, or once it was deleted (./clipPlace.ts). It stays in the desktop's transfer
 * record with the Blocks; the system clipboard gets only what people read (./transfer.ts). */

import { CALENDAR_SCHEMA_ID, TODO_SCHEMA_ID } from 'buckyos'
import { PLACE_SCHEMA_ID } from '@controls/map'
import type { ReadOk } from '../../api/session'
import type { AnnotationContent, AssetContent, AssetPayload, AstNode, FieldDef, Json, KeyedContent, QueryRow, RecordContent, RichTextContent, TableSourceContent } from '../../api/types'
import { objectTitle, pictureIds } from '../../richtext/html'
import { perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'
import type { DirectoryPayload } from '../directory/model'
import { COPY_LIMIT, type ShownTable } from '../import/copyTable'
import type { RelBase } from '../reldates'
import { blockColumns } from '../table/model'

export type ClipDatum = {
  /** What the data tree calls it, and what people do. */
  name: string | null
  title: string
  /** Its files may leave the workspace (the `export` capability). */
  exportable: boolean
  /** It only means something where it is (a mounted folder, a private directory, a footprint or order table). */
  fixed?: true
} & (
  /** `titles`: what the objects the text refers to are called. */
  | { type: 'richtext'; content: AstNode; titles: Record<string, string> }
  /** `rows`: at most `COPY_LIMIT`, in the table's own order; `total`: all there are. */
  | { type: 'table'; schemaId: string | null; payload: TableSourceContent['payload']; fields: FieldDef[]; rows: QueryRow[]; total: number; base: RelBase | null }
  | { type: 'record'; schema: RecordContent['schema']; props: Record<string, Json> }
  | { type: 'asset'; payload: AssetPayload }
  | { type: 'dir'; payload: DirectoryPayload }
  | { type: 'note'; payload: Record<string, Json> }
)
/** The standard tables whose rows anyone may write. */
export const STANDARD_TABLES: ReadonlySet<string> = new Set([TODO_SCHEMA_ID, CALENDAR_SCHEMA_ID, PLACE_SCHEMA_ID])
export type TableDatum = Extract<ClipDatum, { type: 'table' }>

/** `shown`: what each table Block showed — its filter, its columns (Block id → rows and fields). */
export interface ClipData { data: Map<string, ClipDatum>; shown: Map<string, ShownTable> }

/** A mounted table Block's own rows and columns, a filter of the moment included. */
export type ShownReader = (cellId: string) => ShownTable | Promise<ShownTable> | undefined

const references = (nodes: readonly AstNode[]): string[] => nodes.flatMap((node) => [
  ...(node.type === 'object_embed' || node.type === 'object_link' || node.type === 'image' ? [(node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id ?? ''] : []),
  ...references(node.content ?? [])]).filter(Boolean)

/** The data ids a Block's or a control's settings name. */
export function dataIds(payload: Record<string, Json>): string[] {
  const id = (ref: unknown) => (ref as { entity_id?: unknown } | null | undefined)?.entity_id
  const bound = Object.values((payload.bindings ?? {}) as Record<string, Json>).flatMap((ref) => (Array.isArray(ref) ? ref.map(id) : [id(ref)]))
  return [id(payload.source_ref), ...bound].filter((x): x is string => typeof x === 'string')
}

/** Every row of a table, in its own order, up to `COPY_LIMIT`. */
async function rowsOf(store: WorkspaceStore, query: { source_id: string; view_id?: string; tree?: boolean }, limit = COPY_LIMIT): Promise<{ rows: QueryRow[]; total: number }> {
  const rows: QueryRow[] = []
  let cursor: string | undefined
  for (;;) {
    const page = await store.session.query({ ...query, limit: Math.min(1000, limit - rows.length), cursor, consistency: 'best_effort' })
    rows.push(...page.rows)
    cursor = page.next_cursor ?? undefined
    if (!cursor || !page.rows.length || rows.length >= limit) return { rows, total: page.total }
  }
}

async function readOne(store: WorkspaceStore, id: string): Promise<{ rev: number; datum: ClipDatum } | null> {
  const entity = store.outline.get(id)
  if (!entity || entity.deleted) return null
  const about = { name: entity.name ?? null, title: objectTitle(store, id), exportable: entity.capabilities.includes('export') }
  const read = <C>(): Promise<ReadOk<C>> => store.readBatched<C>(id)
  switch (entity.type_id) {
    case 'buckyos.richtext': {
      const { content, content_rev } = await read<RichTextContent>()
      return { rev: content_rev, datum: { ...about, type: 'richtext', content: content.content, titles: Object.fromEntries(references([content.content]).map((ref) => [ref, objectTitle(store, ref)])) } }
    }
    case 'buckyos.table-source': {
      const [{ content, content_rev }, { rows, total }] = await Promise.all([read<TableSourceContent>(), rowsOf(store, { source_id: id, tree: false })])
      const fixed = entity.schema_id?.startsWith('buckyos.') && !STANDARD_TABLES.has(entity.schema_id)
      return { rev: content_rev, datum: { ...about, ...(fixed ? { fixed } : {}), type: 'table', schemaId: entity.schema_id ?? null, payload: content.payload, fields: content.fields, rows, total, base: content.base ?? null } }
    }
    case 'buckyos.record': {
      const { content, content_rev } = await read<RecordContent>()
      return { rev: content_rev, datum: { ...about, type: 'record', schema: content.schema, props: content.props } }
    }
    case 'buckyos.asset-ref': {
      const { content, content_rev } = await read<AssetContent>()
      return content.payload?.object_id ? { rev: content_rev, datum: { ...about, type: 'asset', payload: content.payload } } : null
    }
    case 'buckyos.dir': {
      const { content, content_rev } = await read<KeyedContent<DirectoryPayload>>()
      return { rev: content_rev, datum: { ...about, ...(content.payload.mount || content.payload.meta?.private ? { fixed: true as const } : {}), type: 'dir', payload: content.payload } }
    }
    case 'buckyos.annotation': {
      const { content, content_rev } = await read<AnnotationContent>()
      const { body, style, checklist } = content.payload as unknown as Record<string, Json>
      return { rev: content_rev, datum: { ...about, type: 'note', payload: { kind: 'note', body: body ?? '', ...(style ? { style } : {}), ...(checklist ? { checklist } : {}) } } }
    }
    default: return null
  }
}

/** What was read of the data beside its rows, kept while it stands: a copy event writes during its dispatch. */
const factsOf = perWorkspace(() => new Map<string, { rev: number; datum: ClipDatum }>())
const MAX_FACTS = 400

/** The datum as it is now, when it was read before. */
export function knownDatum(store: WorkspaceStore, id: string): ClipDatum | undefined {
  const fact = factsOf(store).get(id)
  return fact && store.outline.get(id)?.content_rev === fact.rev ? fact.datum : undefined
}

export async function readDatum(store: WorkspaceStore, id: string): Promise<ClipDatum | null> {
  const known = knownDatum(store, id)
  if (known) return known
  const read = await readOne(store, id).catch(() => null)
  const facts = factsOf(store)
  if (read && read.datum.type !== 'table') {
    facts.delete(id)
    facts.set(id, read)
    if (facts.size > MAX_FACTS) facts.delete(facts.keys().next().value as string)
  }
  return read?.datum ?? null
}

/** Reads ahead what a copy of these objects writes: everything but the rows of tables. */
export function readAhead(store: WorkspaceStore, ids: readonly string[]) {
  const wanted = new Set(ids.flatMap((id) => [id, ...store.outline.descendants(id).map((e) => e.entity_id)]).flatMap((id) => store.outline.get(id)?.source_id ?? []))
  for (const id of [...wanted].slice(0, MAX_FACTS / 2)) if (store.outline.get(id)?.type_id !== 'buckyos.table-source' && !knownDatum(store, id)) void readDatum(store, id)
}

/** What a table Block that is not on screen shows. */
async function shownOf(store: WorkspaceStore, cellId: string, sourceId: string, payload: Record<string, Json>, table: TableDatum): Promise<ShownTable> {
  const fields = blockColumns(table.fields, payload.fields as { field_id: string }[] | undefined).filter((c) => c.shown).map((c) => c.field)
  const limit = typeof payload.row_limit === 'number' ? payload.row_limit : null
  const own = !payload.filter && !(payload.sorts as Json[] | undefined)?.length && !payload.row_order && !limit && !table.payload.tree
  const { rows, total } = own ? table : await rowsOf(store, { source_id: sourceId, view_id: cellId })
  const kept = rows.filter((row) => !row.tree?.context)
  return { fields, rows: limit ? kept.slice(0, limit) : kept, total: limit ? Math.min(limit, total) : total, base: table.base }
}

/** The data of copied Blocks and what their tables show; what could not be read is missing. */
export async function readClipData(store: WorkspaceStore, blocks: readonly { id: string; payload: Record<string, Json> }[], shownBy: ShownReader): Promise<ClipData> {
  const data = new Map<string, ClipDatum>()
  const shown = new Map<string, ShownTable>()
  const asked = new Set<string>()
  const load = async (id: string): Promise<void> => {
    if (asked.has(id)) return
    asked.add(id)
    const datum = await readDatum(store, id)
    if (!datum) return
    data.set(id, datum)
    // a directory's linked directories, a record's own text, a text's pictures
    const inner = datum.type === 'dir' ? Object.values(datum.payload.members ?? {}).flatMap((m) => (m.kind === 'dir' ? [m.entity_id] : []))
      : datum.type === 'table' ? datum.rows.flatMap((row) => row.body_ref?.entity_id ?? []) : datum.type === 'richtext' ? pictureIds(datum.content) : []
    await Promise.all(inner.map(load))
  }
  const onScreen = blocks.map((block) => [block.id, shownBy(block.id)] as const)
  await Promise.all(blocks.flatMap((block) => dataIds(block.payload)).map(load))
  await Promise.all(onScreen.map(async ([id, table]) => { if (table) await Promise.resolve(table).then((t) => { shown.set(id, t) }, () => undefined) }))
  await Promise.all(blocks.map(async ({ id, payload }) => {
    const source = (payload.source_ref as { entity_id?: string } | undefined)?.entity_id
    const table = source ? data.get(source) : undefined
    if (shown.has(id) || (payload.view as { type?: string } | undefined)?.type !== 'table' || !source || table?.type !== 'table') return
    await shownOf(store, id, source, payload, table).then((t) => { shown.set(id, t) }, () => undefined)
  }))
  return { data, shown }
}
