/* Where the data of pasted Blocks comes from (剪贴板规范 §2.1): the original while it is in this workspace; else what
 * was read when the Blocks were copied (./clipData.ts) is made anew here, in the same commit as the Blocks.
 *
 *   once        Blocks that showed one table or text still show one: what they share is made once
 *   what shows  another workspace gets what the Blocks showed: a table's filtered rows and shown columns (several Blocks:
 *               all of theirs), the columns a chart draws, a control's whole table
 *   references  to what is pasted along point to the copies; others keep pointing where they did here, and in another
 *               workspace become the words they showed (references to records and people as `../import/copyTable`)
 *   left out    what only works where it was (wishes, extension controls, mounted folders), files this person may not
 *               take out, and what could not be read: named to the user, the rest is pasted */

import { recordIds, recordOperations, uniqueName, type NewRecord } from '@table/operations'
import { randomId } from '../../api/ids'
import type { AstNode, BaseDateDecl, FieldDef, Json, Operation, QueryRow, Reference } from '../../api/types'
import { linkLabel, pictureIds, placeReferences } from '../../richtext/html'
import { guestAuthorName } from '../../state/guest'
import type { WorkspaceStore } from '../../state/store'
import type { DirectoryMember, PhotoLink } from '../directory/model'
import { formatValue } from '../values'
import type { Clip, ClipItem } from './clipboard'
import { dataIds, STANDARD_TABLES, type TableDatum } from './clipData'

/** Why a Block is not pasted: it only works in its workspace, its file may not leave it, its data could not be read. */
export type LeftReason = 'kind' | 'export' | 'unread'
export interface LeftOut { label: string; reason: LeftReason }

export interface PlacedClip {
  items: ClipItem[]
  left: LeftOut[]
  /** What makes the data anew; it goes before the Blocks. */
  operations: Operation[]
  /** The Blocks' new identities. */
  fresh: Map<string, string>
  /** A Block's settings as they are written here. */
  payload(item: ClipItem): Record<string, Json>
}

/** The Block types and containers another workspace shows as they were. */
const BLOCKS = new Set(['table', 'richtext', 'record', 'asset', 'note', 'shape', 'frame', 'connector', 'ink', 'label', 'mindnode', 'directory', 'photo_wall', 'sample.metric', 'sample.bar-chart', 'sample.line-chart'])
const CONTAINERS = new Set(['group', 'mindmap', 'todo', 'calendar', 'map', 'pdf-frame', 'sticky-note-wall'])
/** What a chart draws when its settings name no column: the first one of these types. */
const CHART_FIELDS: Record<string, Record<string, FieldDef['type'][]>> = {
  'sample.metric': { field: ['number', 'decimal'] },
  'sample.bar-chart': { value: ['number', 'decimal'], by: ['select', 'text'] },
  'sample.line-chart': { x: ['date', 'text'], y: ['number', 'decimal'] },
}

const FIELD_KEYS = ['name', 'type', 'nullable', 'unique', 'description', 'maintained_by', 'scale', 'options', 'target_types', 'ref_purpose', 'ref_table', 'multiple', 'currency', 'max_items', 'default'] as const

const viewOf = (item: ClipItem) => (item.payload.view as { type?: string } | undefined)?.type ?? ''
const sourceOf = (item: ClipItem) => (item.payload.source_ref as { entity_id?: string } | undefined)?.entity_id
const flat = (items: readonly ClipItem[]): ClipItem[] => items.flatMap((item) => [item, ...flat(item.children)])
const isObject = (value: unknown): value is Record<string, Json> => typeof value === 'object' && value !== null && !Array.isArray(value)

/** Where something stands now: a new id; undefined: where it was; null: nowhere. */
type At = (id: string) => string | null | undefined
type RowAt = (tableId: string, recordId: string) => string | null | undefined

/** `value` with its references as they stand here; undefined when it is a reference to nothing. */
function rewire(value: Json, at: At, rowAt: RowAt): Json | undefined {
  if (Array.isArray(value)) return value.flatMap((item) => { const next = rewire(item, at, rowAt); return next === undefined ? [] : [next] })
  if (!isObject(value)) return value
  const out: Record<string, Json> = {}
  const table = typeof value.entity_id === 'string' ? value.entity_id : null
  for (const [key, item] of Object.entries(value)) {
    if ((key === 'entity_id' || key === 'cell_id') && typeof item === 'string') {
      const to = at(item)
      if (to === null) return undefined
      out[key] = to ?? item
    } else if (key === 'record_id' && typeof item === 'string' && table) {
      const to = rowAt(table, item)
      if (to === null) return undefined
      out[key] = to ?? item
    } else if (key === 'selector' && table && isObject(item) && typeof item.record_id === 'string') {
      const to = rowAt(table, item.record_id)
      if (to === null) return undefined
      out[key] = { ...item, record_id: to ?? item.record_id }
    } else {
      const next = rewire(item, at, rowAt)
      if (next !== undefined) out[key] = next
    }
  }
  return out
}

/** The items a paste keeps: `reasonOf` says why one stays out. A group or map with nothing left in it goes too. */
function keep(items: readonly ClipItem[], reasonOf: (item: ClipItem) => LeftReason | null, left: LeftOut[]): ClipItem[] {
  return items.flatMap((item) => {
    const reason = reasonOf(item)
    if (reason) {
      // a container stands for what it holds; under a map's node hang Blocks of their own
      for (const one of item.isGroup ? [item] : flat([item])) left.push({ label: one.label ?? '', reason })
      return []
    }
    if (!item.children.length) return [item]
    const before = left.length
    const children = keep(item.children, reasonOf, left)
    if (((item.kind === 'group' || item.kind === 'mindmap') && !children.length) || (item.kind === 'composite' && left.length > before)) return []
    return [{ ...item, children }]
  })
}

/** Files as this workspace's own: the object each one is here. */
async function importFiles(store: WorkspaceStore, ids: readonly string[]): Promise<Map<string, string>> {
  const here = new Map<string, string>()
  const queue = [...new Set(ids)]
  await Promise.all(Array.from({ length: 6 }, async () => {
    for (let id = queue.pop(); id !== undefined; id = queue.pop()) {
      const asset = await store.session.importObject(id).catch(() => null)
      if (asset) here.set(id, asset.object_id)
    }
  }))
  return here
}

export async function placeClip(store: WorkspaceStore, clip: Clip, folderId: string): Promise<PlacedClip> {
  const { data, shown } = clip
  const foreign = clip.workspaceId !== store.session.workspaceId
  const alive = (id: string) => { const entity = foreign ? undefined : store.outline.get(id); return !!entity && !entity.deleted }

  // ---- what stays out
  const files = (id: string): string[] => {
    const datum = data.get(id)
    if (datum?.type === 'richtext') return pictureIds(datum.content).flatMap(files)
    if (datum?.type === 'asset') return [datum.payload.object_id, ...(datum.payload.poster ? [datum.payload.poster] : [])]
    return datum?.type === 'dir' ? Object.values(datum.payload.members ?? {}).flatMap((m) => (m.kind === 'file' ? [m.object_id] : m.kind === 'dir' ? files(m.entity_id) : [])) : []
  }
  const snapshotOf = (item: ClipItem) => (item.payload.config as { snapshot?: { object_id?: string } } | undefined)?.snapshot?.object_id
  const here = foreign ? await importFiles(store, flat(clip.items).flatMap((item) => [snapshotOf(item) ?? [], ...dataIds(item.payload).map(files)].flat())) : new Map<string, string>()
  const objectHere = (id: string) => here.get(id) ?? id
  const dataReason = (id: string): LeftReason | null => {
    if (alive(id)) return null
    const datum = data.get(id)
    if (!datum) return 'unread'
    if (datum.fixed) return 'kind'
    if (!foreign) return null
    if ((datum.type === 'asset' || datum.type === 'dir') && !datum.exportable) return 'export'
    // a text goes without the pictures that cannot come along
    return datum.type === 'richtext' || files(id).every((file) => here.has(file)) ? null : 'unread'
  }
  const copied = new Set(flat(clip.items).map((item) => item.id))
  const reasonOf = (item: ClipItem): LeftReason | null => {
    if (foreign && (item.payload.def_ref || (item.isGroup ? !CONTAINERS.has(item.kind ?? '') : !BLOCKS.has(viewOf(item))))) return 'kind'
    if (foreign && viewOf(item) === 'photo_wall' && !copied.has((item.payload.config as { source?: { cell_id?: string } } | undefined)?.source?.cell_id ?? '')) return 'kind'
    if (foreign && viewOf(item) === 'table' && !shown.has(item.id)) return 'unread'
    return dataIds(item.payload).map(dataReason).find((reason) => reason !== null) ?? null
  }
  const left: LeftOut[] = []
  const items = keep(clip.items, reasonOf, left)
  const all = flat(items)

  // ---- identities
  const fresh = new Map(all.map((item) => [item.id, randomId(item.isGroup ? 'g' : 'c')]))
  const made = new Map<string, string>()
  const rows = new Map<string, Map<string, string>>()
  /** For data, which is there before the Blocks are; `at` for the Blocks. */
  const dataAt: At = (id) => made.get(id) ?? (alive(id) ? undefined : null)
  const at: At = (id) => fresh.get(id) ?? dataAt(id)
  const rowAt: RowAt = (tableId, recordId) => (rows.has(tableId) ? rows.get(tableId)!.get(recordId) ?? null : undefined)
  const wired = (value: Json) => rewire(value, dataAt, rowAt)

  // ---- the data, once each
  const operations: Operation[] = []
  const used = new Set(all.flatMap((item) => dataIds(item.payload)).filter((id) => !alive(id)))
  const siblings = store.outline.childrenOf(folderId)
  const names = new Set(siblings.flatMap((entity) => (!entity.deleted && entity.name ? [entity.name] : [])))
  let key = siblings.at(-1)?.order_key ?? undefined
  const create = (id: string, typeId: string, name: string | null, payload: Record<string, Json>, more: Record<string, Json> = {}) => {
    key = store.core.order_key_between(key, undefined)
    const free = name ? uniqueName(name, names) : null
    if (free) names.add(free)
    operations.push({ op: 'entity.create', entity_id: id, type_id: typeId, parent_id: folderId, order_key: key, ...(free ? { name: free } : {}), payload, ...more })
  }
  /** The new id of data pasted along (made now if it was not yet); undefined: it stays as `at` has it. */
  const making = new Set<string>()
  const ensure = (id: string): string | undefined => {
    if (making.has(id) || made.has(id)) return made.get(id)
    const datum = data.get(id)
    if (!datum || !used.has(id) || dataReason(id)) return undefined
    making.add(id)
    const prefix = { richtext: 't', table: 's', record: 'o', asset: 'a', dir: 'dir', note: 'n' }[datum.type]
    const next = randomId(prefix)
    switch (datum.type) {
      case 'richtext': create(next, 'buckyos.richtext', datum.name, { content: words(datum) as unknown as Json }); break
      case 'note': create(next, 'buckyos.annotation', datum.name, { ...datum.payload, ...guestAuthorName(store.session.principal) }); break
      case 'asset': create(next, 'buckyos.asset-ref', datum.name, { ...datum.payload, object_id: objectHere(datum.payload.object_id), ...(datum.payload.poster ? { poster: objectHere(datum.payload.poster) } : {}) } as Record<string, Json>); break
      case 'record': {
        const kept = datum.schema.properties.map((def) => convert({ ...def, field_id: def.key } as unknown as FieldDef))
        const properties = kept.map(({ out }) => { const { field_id, ...def } = out; return { key: field_id, ...def } })
        const props = Object.fromEntries(kept.flatMap(({ out, value }) => { const v = value(datum.props[out.field_id as string]); return v === undefined ? [] : [[out.field_id, v]] }))
        create(next, 'buckyos.record', datum.name, { schema: { properties } as Json, props })
        break
      }
      case 'dir': {
        const { members = {}, links = {}, meta } = datum.payload
        const inside: Record<string, Json> = {}
        for (const [name, member] of Object.entries(members) as [string, DirectoryMember][]) {
          if (member.kind === 'file') inside[name] = { kind: 'file', object_id: objectHere(member.object_id) }
          else if (member.kind === 'folder') inside[name] = { kind: 'folder' }
          else {
            const reason = dataReason(member.entity_id)
            if (reason) { left.push({ label: `${datum.title}/${name}`, reason }); continue }
            used.add(member.entity_id)
            inside[name] = { kind: 'dir', entity_id: alive(member.entity_id) ? member.entity_id : ensure(member.entity_id)! }
          }
        }
        const kept = Object.fromEntries((Object.entries(links) as [string, PhotoLink][]).flatMap(([name, { date, shift_s, geo, place, item }]) => {
          for (const ref of [place, item]) if (ref) ensure(ref.entity_id)
          const link = wired(JSON.parse(JSON.stringify({ date, shift_s, geo, place, item })) as Json) as Record<string, Json>
          return isObject(inside[name]) && Object.keys(link).length ? [[name, link]] : []
        }))
        create(next, 'buckyos.dir', datum.name, { members: inside, ...(Object.keys(kept).length ? { links: kept } : {}), ...(meta?.footprint_stamps ? { meta: { footprint_stamps: true } } : {}) })
        break
      }
      case 'table': made.set(id, next); table(id, next, datum); break
    }
    made.set(id, next)
    making.delete(id)
    return next
  }

  /** A document with its references as they stand here; the words that stood for the others. */
  const words = (datum: { content: AstNode; titles: Record<string, string> }): AstNode => placeReferences([datum.content], (ref, node) => {
    if (node.type === 'image') used.add(ref.entity_id)
    ensure(ref.entity_id)
    const next = wired(ref as unknown as Json)
    return next === undefined ? linkLabel(node) || datum.titles[ref.entity_id] || '' : next as unknown as Reference
  })[0]

  /** A field as it is defined here and what its values become (`text`: a reference or people as their words). */
  const convert = (field: FieldDef, tableId?: string, schemaId?: string | null) => {
    const target = field.type === 'object_ref' && field.ref_purpose === 'record' ? field.ref_table : undefined
    if (target && target !== tableId) ensure(target)
    const table = target ? dataAt(target) : undefined
    const text = field.type === 'person' ? foreign && !(schemaId && STANDARD_TABLES.has(schemaId))
      : field.type === 'object_ref' && (target ? table === null : foreign)
    if (text) return { out: { field_id: field.field_id, name: field.name, type: 'text', nullable: true, ...(field.description ? { description: field.description } : {}) } as Record<string, Json>, text,
      value: (value: Json | undefined): Json | undefined => (value === undefined || value === null ? value : formatValue(field, value)) }
    const out: Record<string, Json> = { field_id: field.field_id }
    for (const name of FIELD_KEYS) if (field[name] !== undefined) out[name] = wired(field[name] as Json) as Json
    if (target) out.ref_table = table ?? target
    const options = new Set(field.options?.map((o) => o.option_id))
    return { out, text, value: (value: Json | undefined): Json | undefined => {
      // a field with a default is filled in where a row says nothing
      if (value === undefined || value === null) return field.nullable && (value === null || field.default !== undefined) ? null : undefined
      if (field.type === 'select') return options.has(value as string) ? value : field.nullable ? null : undefined
      if (field.type === 'multi_select') return Array.isArray(value) ? value.filter((id) => options.has(id as string)) : undefined
      return field.type === 'object_ref' ? wired(value) ?? (field.nullable ? null : undefined) : value
    } }
  }

  /** The rows and columns of a table that are pasted: all of them here, what the Blocks showed elsewhere. */
  const seen = (id: string, datum: TableDatum): { rows: QueryRow[]; fields: FieldDef[] } => {
    const read = new Map(datum.rows.map((row) => [row.record_id, row]))
    const byId = new Map(read)
    const views = all.filter((item) => !item.isGroup && viewOf(item) === 'table' && sourceOf(item) === id).flatMap((item) => { const view = shown.get(item.id); return view ? [{ item, view }] : [] })
    // rows ordered by hand keep that order: the table lists its rows as they are inserted
    const manual = views.find(({ item }) => Object.keys((item.payload.row_order ?? {}) as object).length && !(item.payload.sorts as Json[] | undefined)?.length)?.view.rows ?? []
    const wantedRows = new Set<string>(manual.map((row) => row.record_id))
    const fields = new Set<string>()
    let whole = !foreign
    for (const { view } of views) {
      for (const field of view.fields) fields.add(field.field_id)
      // rows past what was read of the table as a whole
      for (const row of view.rows) if (!read.has(row.record_id)) byId.set(row.record_id, { ...row, values: { ...byId.get(row.record_id)?.values, ...row.values } })
    }
    const showing = new Set(views.flatMap(({ view }) => view.rows.map((row) => row.record_id)))
    let allRows = !foreign
    for (const item of all) {
      if (!dataIds(item.payload).includes(id) || (viewOf(item) === 'table' && sourceOf(item) === id)) continue
      allRows = true
      const drawn = item.isGroup ? undefined : CHART_FIELDS[viewOf(item)]
      if (!drawn) { whole = true; continue }
      const config = (item.payload.config ?? {}) as Record<string, Json>
      for (const [name, types] of Object.entries(drawn)) {
        const field = datum.fields.find((f) => f.field_id === config[name] || f.name === config[name]) ?? types.map((type) => datum.fields.find((f) => f.type === type)).find((f) => f)
        if (field) fields.add(field.field_id)
      }
    }
    for (const recordId of byId.keys()) if (allRows || showing.has(recordId)) wantedRows.add(recordId)
    const kept = datum.fields.filter((field) => whole || fields.has(field.field_id))
    return { rows: [...wantedRows].flatMap((recordId) => byId.get(recordId) ?? []), fields: kept.length ? kept : datum.fields.slice(0, 1) }
  }
  const columns = new Map<string, Map<string, boolean>>()

  const table = (id: string, next: string, datum: TableDatum) => {
    const { payload } = datum
    const { rows: list, fields } = seen(id, datum)
    const ids = recordIds(list.length)
    rows.set(id, new Map(list.map((row, i) => [row.record_id, ids[i]])))
    // columns the table computes go on computing where the tables they read are; elsewhere their values stay
    const embedded = !payload.data_mode || payload.data_mode === 'embedded'
    for (const read of Object.values(payload.view?.tables ?? {})) ensure(read.entity_id)
    const view = embedded && !foreign && payload.view && Object.values(payload.view.tables ?? {}).every((read) => dataAt(read.entity_id) !== null) ? wired(payload.view as unknown as Json) : undefined
    const computed = new Set(view ? Object.keys(payload.view?.columns ?? {}) : [])
    const kept = fields.map((field) => ({ id: field.field_id, relative: field.type === 'date' || field.type === 'datetime', loose: !embedded || !!payload.view?.columns?.[field.field_id], ...convert(field, id, datum.schemaId) }))
    columns.set(id, new Map(kept.map((column) => [column.id, !column.text])))
    const as = (fieldId: string | undefined) => (fieldId !== undefined && columns.get(id)?.get(fieldId) ? fieldId : undefined)
    const values = list.map((row) => {
      const out: Record<string, Json> = {}
      for (const column of kept) {
        if (computed.has(column.id)) continue
        let value = column.value(row.values[column.id])
        if (value === undefined) continue
        // a value an SQL expression gave need not be one of the field's
        if (column.loose && value !== null) try { value = JSON.parse(store.core.normalize_value_in(JSON.stringify(column.out), JSON.stringify(value), !!payload.base_date)) as Json } catch { continue }
        out[column.id] = value
      }
      return out
    })
    for (const column of kept) if (datum.fields.find((f) => f.field_id === column.id)?.required && values.every((row) => column.id in row)) column.out.required = true
    const base = payload.base_date
    const baseDate = (): BaseDateDecl | undefined => {
      if (!base?.ref) return base
      const { ref, ...decl } = base
      const selector = ref.selector as { kind?: string; field_id?: string } | undefined
      if (ref.entity_id !== id) ensure(ref.entity_id)
      const there = ref.entity_id === id && !as(selector?.field_id) ? undefined : wired(ref as unknown as Json)
      return there ? { ...decl, ref: there as unknown as Reference } : { ...decl, ...(datum.base?.date ? { date: datum.base.date } : {}) }
    }
    const parent = as(payload.tree?.parent_field)
    const order = as(payload.tree?.order_field)
    const partition = payload.config?.partition_field as string | undefined
    const { partition_field: _p, create_defaults: _d, ...unsplit } = payload.config ?? {}
    void _p
    void _d
    const config = wired((partition && !as(partition) ? unsplit : payload.config ?? {}) as Json) as Record<string, Json>
    const title = datum.fields.find((f) => f.field_id === payload.title_field_id)
    const declared = baseDate()
    const standard = fields.length === datum.fields.length && !!datum.schemaId && (!foreign || STANDARD_TABLES.has(datum.schemaId))
    create(next, 'buckyos.table-source', datum.name, {
      ...(title && as(title.field_id) ? { title_field_id: title.field_id } : {}),
      ...(payload.description ? { description: payload.description } : {}),
      ...(parent ? { tree: { parent_field: parent, ...(order ? { order_field: order } : {}) } } : {}),
      ...(declared ? { base_date: declared as unknown as Json } : {}),
      ...(view ? { view } : {}), ...(Object.keys(config).length ? { config } : {}),
      fields: kept.map((column) => column.out),
    }, standard ? { schema_id: datum.schemaId! } : {})
    // a record's own text hangs under its table; a table Block does not show it
    const withText = !foreign || all.some((item) => item.isGroup && dataIds(item.payload).includes(id))
    let bodyKey: string | undefined
    const records = list.map((row, i): NewRecord => {
      const text = withText && row.body_ref ? data.get(row.body_ref.entity_id) : undefined
      if (text?.type !== 'richtext') return { record_id: ids[i], values: values[i] }
      const bodyId = randomId('t')
      bodyKey = store.core.order_key_between(bodyKey, undefined)
      operations.push({ op: 'entity.create', entity_id: bodyId, type_id: 'buckyos.richtext', parent_id: next, order_key: bodyKey, payload: { content: words(text) as unknown as Json } })
      return { record_id: ids[i], values: values[i], body_ref: { entity_id: bodyId } }
    })
    operations.push(...recordOperations(next, records) as Operation[])
  }
  for (const id of [...used]) ensure(id)

  // ---- the Blocks' settings
  /** A table view's own settings, as far as the columns they are about came along. */
  const tableView = (payload: Record<string, Json>, id: string): Record<string, Json> => {
    const here = columns.get(id)!
    const out = { ...payload }
    // the rows were inserted in this order
    delete out.row_order
    const filter = JSON.stringify(payload.filter ?? null)
    const fieldIds = [...filter.matchAll(/"field_id":"([^"]+)"/g)].map((match) => match[1])
    if (filter.includes('"$param"') || filter.includes('"entity_id"') || !fieldIds.every((fieldId) => here.get(fieldId))) delete out.filter
    const about = (list: Json | undefined) => ((list ?? []) as { field_id: string }[])
    if (payload.fields) out.fields = about(payload.fields).filter((f) => here.has(f.field_id)) as unknown as Json
    if (payload.sorts) out.sorts = about(payload.sorts).filter((f) => here.get(f.field_id)) as unknown as Json
    if (isObject(payload.group) && !here.get(String(payload.group.field_id))) delete out.group
    const config = payload.config as Record<string, Json> | undefined
    if (isObject(config?.row_heights)) out.config = { ...config, row_heights: Object.fromEntries(Object.entries(config.row_heights).flatMap(([recordId, px]) => { const to = rowAt(id, recordId); return to ? [[to, px]] : [] })) }
    return out
  }
  /** A map's routes name places by record id alone. */
  const mapRoutes = (payload: Record<string, Json>): Record<string, Json> => {
    const config = payload.config as Record<string, Json> | undefined
    const tables = dataIds(payload)
    if (!Array.isArray(config?.routes) || !tables.some((id) => rows.has(id))) return payload
    const place = (value: Json | undefined) => (typeof value === 'string' ? tables.map((id) => rowAt(id, value)).find((to) => to) ?? value : value)
    const stops = (value: Json): Json => (isObject(value) ? Object.fromEntries(Object.entries(value).map(([name, item]) => [name, name === 'from' || name === 'to' ? place(item)! : name === 'segments' && Array.isArray(item) ? item.map(stops) : item])) : value)
    return { ...payload, config: { ...config, routes: config.routes.map(stops) } }
  }
  const payload = (item: ClipItem): Record<string, Json> => {
    const source = sourceOf(item)
    const renewed = dataIds(item.payload).some((id) => made.has(id))
    let out = item.payload
    if (!item.isGroup && viewOf(item) === 'table' && source && made.has(source)) out = tableView(out, source)
    if (item.kind === 'map') out = mapRoutes(out)
    if (foreign || renewed) { const { data_ownership: _o, ...rest } = out; void _o; out = rest }
    if (foreign) { const { on: _on, ...rest } = out; void _on; out = rest }
    const snapshot = snapshotOf(item)
    if (snapshot && here.has(snapshot)) out = { ...out, config: { ...(out.config as Record<string, Json>), snapshot: { ...((out.config as Record<string, Json>).snapshot as Record<string, Json>), object_id: here.get(snapshot)! } } }
    // a line's ends are bound when it is placed
    const { start, end, ...rest } = out
    return { ...rewire(rest, at, rowAt) as Record<string, Json>, ...(start !== undefined ? { start } : {}), ...(end !== undefined ? { end } : {}) }
  }
  return { items, left, operations, fresh, payload }
}
