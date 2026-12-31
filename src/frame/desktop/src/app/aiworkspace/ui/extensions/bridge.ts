/* The host side of the HTML extension API (phase two §10.4; `aiws` v2 of 许愿格 §9.4): everything an
 * extension can do goes through here, so its writes carry the same permissions, locks, undo and
 * save states as a user's. Not a security boundary (D16) — a boundary of bookkeeping.
 *
 * v2 speaks in binding names (`source` is the Block's `source_ref`, the rest its `bindings`), plain
 * values (option labels, numbers) and typed writes; the host turns them into ordinary operations
 * with the right `expect`s. A batch collects typed writes into one commit and one undo step. */

import { siblingValues, treeNodes } from '../table/tree'
import { FOOTPRINT_SCHEMA_ID } from 'buckyos'
import { recordAt, stopEndpoints, stopFields } from '@controls/stops'
import type { VisitFields } from '../table/FootprintPanel'
import type { PreviewFile } from '../directory/parts'
import { uploadQueue } from '../directory/uploads'
import type { DirectoryContent, PhotoRef } from '../directory/model'
import { visibleGroups } from '../controls/schedule/presets'
import { openGrants } from '../wish/commandRuns'
import { openPermissions } from '../permissions/requests'
import { ALL_AUTO } from '@controls/placement'
import { requestCoverDialog } from '../cover/cover'
import { openJarvis } from '../jarvis/open'
import { CONTEXT_HEADER, objectUrl } from '../jarvis/context'
import { panelAgent, sendToPanelSession } from '../jarvis/session'
import { listDirectory } from '../directory/listing'
import { instantiatePage } from './pages'
import { readable } from '../canvas/reading'
import { recordAnchor } from '../controls/data/focus'
import type { CanvasOutline } from '../canvas/canvasOutline'
import { placePresenter, registerPlaceDetail } from '../controls/schedule/placeDetail'
import { canPresentMap, presentMap } from '../controls/schedule/state'
import { extensionParams, watchParams, readOverrides, surfaceOf } from '../controls/schedule/params'
import { numericPlacement } from '../canvas/layout'
import { unwrap } from '../../api/client'
import { bytesToBase64, ID_PATTERN, randomId } from '../../api/ids'
import type {
  CellPayload, EntityEnvelope, FieldDef, Json, KeyedContent, Operation, QueryPage, QueryParams, QueryRow, RecordContent, Reference, Result, RichTextContent, Selector, StoredPlacement, TableSourceContent,
} from '../../api/types'
import { pathOf, resolvePath } from '../../api/paths'
import { aiwsT, aiwsText } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import { modePolicy, type CanvasMode } from '../blocks/registry'
import { submitProps } from '../blocks/ops'
import { isComposite, isFixedComposite, slotRefusal } from '../controls/composite/model'
import { sessionAssetReader } from '../media/previewGrant'
import { assetInlineUrl, assetStillUrl, type StillFacts } from '../media/renditionUrl'
import type { ShownBox } from '../media/rendition'
import type { HostBridge } from './htmlRuntime'

export type HtmlPanel =
  | { kind: 'visit'; source: string; fields: VisitFields; item?: string }
  | { kind: 'comment'; parent: string; pending: ReturnType<typeof recordAnchor> }
  | { kind: 'preview'; dir: string; files: PreviewFile[]; start: string }

export interface BridgeTarget {
  canvas?: CanvasOutline | null
  agentTasks?: boolean
  /** A standalone map starts its presenter for this map alone. Canvas runtimes may serve several maps. */
  placeDetails?: boolean | string
  showPanel?: (panel: HtmlPanel) => void
  pickPhotos?: () => Promise<File[]>
  alive?: () => boolean
  openNote?: (id: string) => void
  openEntity?: (id: string) => void
  expand?: (height: number, width?: number) => void
  cell: EntityEnvelope
  payload: CellPayload
  keyRevs: Record<string, number>
  source: EntityEnvelope | undefined
  mode: CanvasMode
  /** The canvas is in run mode (扩展控件 P2, Q27): `aiws.context.interactive`, writes in view mode, `emit` runs. */
  interactive?: boolean
  /** `aiws.emit` (host API 3): the event executor of the Block, which checks the name and the mode. */
  onEmit?: (name: string, params: Record<string, Json>) => Promise<{ handled: boolean; event_id: string | null }>
  /** Extra context handed to the extension (wish executors get the wish and its inputs). */
  extra?: Record<string, Json>
}

export interface Binding { entity_id: string; selector?: Selector }

/** The bindings of a Block or a control instance by name: `source` is its `source_ref`, the rest its `bindings`. */
export function bindingsOf(payload: { source_ref?: { entity_id: string }; bindings?: Record<string, Binding> }): Record<string, Binding> {
  const out: Record<string, Binding> = {}
  if (payload.source_ref) out.source = { entity_id: payload.source_ref.entity_id }
  for (const [name, b] of Object.entries(payload.bindings ?? {})) out[name] = b
  return out
}

/** May `entityId` be written now: the mode allows writes, or the canvas runs in view mode and the caller may update it
 * (Q27: view's `writes: false` no longer refuses every write). */
export function writeAllowed(store: WorkspaceStore, mode: CanvasMode, interactive: boolean, entityId: string): boolean {
  if (modePolicy(mode).writes) return true
  // `append` alone: the records a person submits (控件机制 TODO G20); the service decides which those are
  const caps = store.outline.get(entityId)?.capabilities ?? []
  return mode === 'view' && interactive && (caps.includes('update') || caps.includes('append'))
}

/** A rendition asked of `mediaUrl` / `bytes` (host API 7): null for the original. */
function renditionOf(options: Json | null | undefined, allowInline: boolean): { purpose: 'thumbnail'; box: ShownBox } | { purpose: 'inline' } | null {
  if (options === null || options === undefined) return null
  const o = (typeof options === 'object' && !Array.isArray(options) ? options : {}) as Record<string, Json>
  if (o.purpose === undefined || o.purpose === null) return null
  if (o.purpose === 'inline' && allowInline) return { purpose: 'inline' }
  const size = (v: Json | undefined) => (typeof v === 'number' && Number.isFinite(v) && v >= 1 ? Math.min(Math.round(v), 8192) : null)
  const width = size(o.width)
  const height = size(o.height)
  if (o.purpose === 'thumbnail' && width !== null && height !== null) return { purpose: 'thumbnail', box: { width, height } }
  throw new Error(allowInline
    ? "aiws.mediaUrl(binding, member?, options?): options are { purpose: 'thumbnail', width, height } (CSS px) or { purpose: 'inline' } (host API 7)"
    : "aiws.input(name).bytes(options?): options are { purpose: 'thumbnail', width, height } (CSS px) (host API 7)")
}

export function plain(field: FieldDef, v: Json | undefined): Json | undefined {
  if (v === undefined || v === null) return v
  const label = (id: Json) => field.options?.find((o) => o.option_id === id)?.label ?? id
  if (field.type === 'decimal' && typeof v === 'string') { const n = Number(v); return Number.isFinite(n) ? n : v }
  if (field.type === 'select') return label(v)
  if (field.type === 'multi_select' && Array.isArray(v)) return v.map(label)
  return v
}

/** A plain value in the stored form of `field` (labels → option ids, numbers → decimals). */
export function stored(field: FieldDef, v: Json | undefined): Json | undefined {
  if (v === undefined || v === null || (v === '' && field.type !== 'text')) return undefined
  const option = (x: Json) => {
    const o = field.options?.find((opt) => opt.label === x || opt.option_id === x)
    if (!o) throw new Error(aiwsT('aiworkspace.extension.noOption', { field: field.name, option: String(x) }))
    return o.option_id
  }
  switch (field.type) {
    case 'decimal': {
      const n = typeof v === 'number' ? v : Number(String(v).replace(/[,¥$\s]/g, ''))
      if (!Number.isFinite(n)) throw new Error(aiwsT('aiworkspace.extension.needsNumber', { field: field.name, value: JSON.stringify(v) }))
      return n.toFixed(field.scale ?? 2)
    }
    case 'number': {
      const n = typeof v === 'number' ? v : Number(String(v).replace(/[,¥$\s]/g, ''))
      if (!Number.isFinite(n)) throw new Error(aiwsT('aiworkspace.extension.needsNumber', { field: field.name, value: JSON.stringify(v) }))
      return n
    }
    case 'select': return option(v)
    case 'multi_select': return (Array.isArray(v) ? v : [v]).map(option)
    case 'boolean': return Boolean(v)
    case 'text': return typeof v === 'string' ? v : JSON.stringify(v)
    default: return v
  }
}

/** An option id for a name: its letters and digits, lower case, and a short hash of the whole name (stable, unique). */
export function optionIdOf(name: string, taken: Set<string> = new Set()): string {
  let h = 0x811c9dc5
  for (const c of name) h = Math.imul(h ^ c.codePointAt(0)!, 0x01000193) >>> 0
  const slug = name.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 48) || 'o'
  let id = `${/^[a-z0-9]/.test(slug) ? slug : `o${slug}`}-${h.toString(36)}`.slice(0, 64)
  for (let i = 2; taken.has(id); i++) id = `${id.slice(0, 60)}-${i}`
  return id
}

/** The typed writes of host API 2 as operations (`upsert`, `setColumn`, `recordSet`, `setMarkdown`, `createBlock`) over
 * the bindings of `anchor`: what `aiws.table / record / text / createBlock` and the `write` handlers of an event build. */
export function typedWriter(store: WorkspaceStore, anchor: EntityEnvelope, bindings: Record<string, Binding>) {
  const binding = (name: string): Binding => {
    const b = bindings[name]
    if (!b) {
      const names = Object.keys(bindings)
      throw new Error(aiwsT('aiworkspace.extension.unknownBinding', { name, bindings: names.length ? aiwsText().list(names) : aiwsT('aiworkspace.common.none') }))
    }
    return b
  }
  const tableOf = async (name: string) => {
    const b = binding(name)
    const meta = await store.session.read<TableSourceContent>(b.entity_id)
    if (meta.type_id !== 'buckyos.table-source') throw new Error(aiwsT('aiworkspace.extension.notTable', { name }))
    return { b, meta: meta.content }
  }
  const allRows = async (b: Binding, treeDate?: string, fields?: string[]): Promise<QueryRow[]> => {
    const rows: QueryRow[] = []
    const view = b.selector?.kind === 'table_view' ? String((b.selector as { cell_id?: string }).cell_id ?? '') : null
    if (view === '') throw new Error(aiwsT('aiworkspace.map.invalidBindings'))
    const selected = view !== null || b.selector?.kind === 'table_query'
    const surface = selected ? surfaceOf(store, view || anchor.entity_id) : undefined
    const overrides = selected ? await readOverrides(store, surface) : undefined
    const choiceKey = surface ? 'surface:' + surface + '/params' : undefined
    const choice = choiceKey ? store.userState.get(choiceKey) : undefined
    let cursor: string | undefined
    for (let page = 0; page < 60; page++) {
      const params: QueryParams = { source_id: b.entity_id, limit: 1000, ...(fields ? { fields } : {}),
        ...(treeDate ? { tree: true, sorts: [{ field_id: treeDate, direction: 'asc' as const }] } : {}),
        ...(view ? { view_id: view } : {}), ...(selected ? { surface_id: surface, params: { ...overrides, ...b.selector?.params }, filter: b.selector?.filter } : {}) }
      if (cursor) params.cursor = cursor
      const result: QueryPage = await store.session.query(params)
      if (choiceKey && store.userState.get(choiceKey) !== choice) throw new Error(aiwsT('aiworkspace.map.incomplete'))
      if (selected && result.source_id !== b.entity_id) throw new Error(aiwsT('aiworkspace.map.invalidBindings'))
      rows.push(...result.rows)
      cursor = result.next_cursor ?? undefined
      if (!cursor) break
    }
    if (cursor) throw new Error(aiwsT('aiworkspace.map.incomplete'))
    return rows
  }
  /** The nearest container at or above `id`, walking up through Cells (a tree control's node holds Blocks). */
  const enclosing = (id: string): EntityEnvelope | undefined => {
    let e = store.outline.get(id)
    for (let i = 0; e && e.type_id === 'buckyos.cell' && i < 256; i++) e = e.parent_id ? store.outline.get(e.parent_id) : undefined
    return e
  }
  /** Where `createBlock` puts the new Block (host API 3, Q31): beside the Block, inside it (`self`, only in a tree
   * control), or under an entity / the entity a binding names — a composite needs a slot of its definition. */
  const parentOf = (a: Record<string, Json>, renderer: string): { parentId: string; slot?: string; laidOut: boolean } => {
    const spec = a.parent
    if (spec === undefined || spec === null) {
      if (!anchor.parent_id) throw new Error(aiwsT('aiworkspace.extension.notOnCanvas'))
      const host = enclosing(anchor.parent_id)
      return { parentId: anchor.parent_id, slot: anchor.slot ?? undefined, laidOut: anchor.parent_id !== host?.entity_id || host?.kind === 'mindmap' || (isComposite(host) && !isFixedComposite(store, host.entity_id)) }
    }
    const id = spec === 'self' ? anchor.entity_id
      : typeof spec === 'string' ? spec
        : typeof spec === 'object' && !Array.isArray(spec) && typeof spec.binding === 'string' ? binding(spec.binding).entity_id : ''
    if (!id) throw new Error(aiwsT('aiworkspace.extension.parentShape'))
    const parent = store.outline.get(id)
    if (!parent || parent.deleted) throw new Error(aiwsT('aiworkspace.extension.parentMissing', { id }))
    const tree = enclosing(id)?.kind === 'mindmap'
    if (spec === 'self' && !(parent.type_id === 'buckyos.cell' && tree)) throw new Error(aiwsT('aiworkspace.extension.selfOutsideTree'))
    if (isComposite(parent)) {
      const slot = typeof a.slot === 'string' ? a.slot : ''
      if (!slot) throw new Error(aiwsT('aiworkspace.extension.slotRequired'))
      const refused = slotRefusal(store, id, slot, { type_id: 'buckyos.cell', view_type: renderer, def_id: typeof a.def_id === 'string' ? a.def_id : null })
      if (refused) throw new Error(aiwsT(refused === 'unknown' ? 'aiworkspace.extension.slotUnknown' : refused === 'full' ? 'aiworkspace.extension.slotFull' : 'aiworkspace.extension.slotRefuses', { slot }))
      return { parentId: id, slot, laidOut: !isFixedComposite(store, id) }
    }
    if (parent.type_id === 'buckyos.cell' && !tree) throw new Error(aiwsT('aiworkspace.extension.parentNotContainer', { id }))
    return { parentId: id, laidOut: tree || parent.kind === 'mindmap' }
  }
  const write = async (kind: string, name: string, args: Json | null): Promise<{ ops: Operation[]; entity_id?: string }> => {
    const a = (args ?? {}) as Record<string, Json>
    switch (kind) {
      case 'upsert': {
        const { b, meta } = await tableOf(name)
        const rows = (a.rows as Record<string, Json>[] | null) ?? []
        const key = (a.key as string[] | null) ?? []
        const byName = new Map(meta.fields.map((f) => [f.name, f]))
        for (const r of rows) for (const k of Object.keys(r)) if (k !== '_id' && !byName.has(k)) throw new Error(aiwsT('aiworkspace.extension.noTableField', { field: k }))
        const current = await allRows({ entity_id: b.entity_id })
        const keyOf = (values: Record<string, Json>, byField: boolean) => JSON.stringify(key.map((k) => {
          const f = byName.get(k)
          if (!f) throw new Error(aiwsT('aiworkspace.extension.noKeyField', { field: k }))
          return byField ? plain(f, values[f.field_id]) ?? null : values[k] ?? null
        }))
        const index = new Map(current.map((r) => [key.length ? keyOf(r.values, true) : r.record_id, r]))
        const inserts: { record_id: string; values: Record<string, Json> }[] = []
        const sets: { record_id: string; field_id: string; value: Json; expect: { rev: number } }[] = []
        for (const r of rows) {
          const existing = typeof r._id === 'string' ? current.find((c) => c.record_id === r._id) : key.length ? index.get(keyOf(r, false)) : undefined
          if (!existing) {
            const values: Record<string, Json> = {}
            for (const [k, v] of Object.entries(r)) { if (k === '_id') continue; const f = byName.get(k)!; const s = stored(f, v); if (s !== undefined) values[f.field_id] = s }
            inserts.push({ record_id: `r${randomId().slice(0, 16)}`, values })
            continue
          }
          for (const [k, v] of Object.entries(r)) {
            if (k === '_id') continue
            const f = byName.get(k)!
            const s = stored(f, v)
            if (s === undefined || JSON.stringify(existing.values[f.field_id]) === JSON.stringify(s)) continue
            sets.push({ record_id: existing.record_id, field_id: f.field_id, value: s, expect: { rev: existing.revs[f.field_id] ?? 0 } })
          }
        }
        const ops: Operation[] = []
        if (inserts.length) ops.push({ op: 'table.insert_records', source_id: b.entity_id, records: inserts })
        if (sets.length) ops.push({ op: 'table.set_values', source_id: b.entity_id, values: sets })
        return { ops }
      }
      case 'toggle': {
        // one value in a list field of the caller's own record (控件机制 TODO G20: a table whose `submitter` field the
        // service fills; each person writes only theirs): added when absent, removed when present; the record is created
        // on the first choice; `max` (and the field's `max_items`, which the core enforces) caps the list
        const { b, meta } = await tableOf(name)
        const f = meta.fields.find((x) => x.name === a.field || x.field_id === a.field)
        if (!f) throw new Error(aiwsT('aiworkspace.extension.noTableField', { field: String(a.field) }))
        const submitter = meta.fields.find((x) => x.submitter)
        const principal = store.session.info().principal
        if (!submitter || !principal) throw new Error(aiwsT('aiworkspace.extension.toggleNeedsSubmitter', { name }))
        const raw = typeof a.value === 'string' ? a.value : String(a.value ?? '')
        // a select's option, named by its id or its label (a projected photo is keyed by its name)
        const option = f.options ? f.options.find((o) => o.option_id === raw) ?? f.options.find((o) => o.label === raw) : undefined
        if (f.options && !option) throw new Error(aiwsT('aiworkspace.extension.toggleUnknown', { value: raw, field: f.name }))
        const value = option ? option.option_id : raw
        const own = (await allRows({ entity_id: b.entity_id })).find((r) => r.values[submitter.field_id] === principal)
        const before = own ? (Array.isArray(own.values[f.field_id]) ? (own.values[f.field_id] as Json[]).map(String) : []) : []
        const next = before.includes(value) ? before.filter((x) => x !== value) : [...before, value]
        const max = typeof a.max === 'number' ? a.max : f.max_items
        if (max !== undefined && next.length > max) throw new Error(aiwsT('aiworkspace.extension.toggleMax', { max }))
        if (!own) return { ops: [{ op: 'table.insert_records', source_id: b.entity_id, records: [{ record_id: `r${randomId().slice(0, 16)}`, values: { [f.field_id]: next } }] }] }
        return { ops: [next.length
          ? { op: 'table.set_values', source_id: b.entity_id, values: [{ record_id: own.record_id, field_id: f.field_id, value: next, expect: { rev: own.revs[f.field_id] ?? 0 } }] }
          : { op: 'table.unset_values', source_id: b.entity_id, values: [{ record_id: own.record_id, field_id: f.field_id, expect: { rev: own.revs[f.field_id] ?? 0 } }] }] }
      }
      case 'addOptions': {
        // the options of a select field from the files of a bound directory (`from`; `accept`: image / audio / video):
        // one per file not yet an option, its label the file's name (a photo vote's ballot, 控件机制 TODO §0.4)
        const { b, meta } = await tableOf(name)
        const f = meta.fields.find((x) => x.name === a.field || x.field_id === a.field)
        if (!f?.options) throw new Error(aiwsT('aiworkspace.extension.noTableField', { field: String(a.field) }))
        const dir = await store.session.read<{ payload: { members?: Record<string, { kind: string; media_type?: string }> } }>(binding(String(a.from ?? '')).entity_id)
        const accept = typeof a.accept === 'string' ? a.accept : 'any'
        const labels = new Set(f.options.map((o) => o.label))
        const ids = new Set(f.options.map((o) => o.option_id))
        const ops: Operation[] = []
        for (const [member, m] of Object.entries(dir.content.payload?.members ?? {}).sort((x, y) => x[0].localeCompare(y[0]))) {
          if (m.kind !== 'file' || labels.has(member) || (accept !== 'any' && !(m.media_type ?? '').startsWith(`${accept}/`))) continue
          const id = optionIdOf(member, ids)
          ids.add(id)
          // several in one Commit: each `expect` is the field's revision before it (the service accepts its own bump)
          ops.push({ op: 'table.add_option', source_id: b.entity_id, field_id: f.field_id, option: { option_id: id, label: member.slice(0, 256) }, expect: { rev: f.def_rev } })
        }
        return { ops }
      }
      case 'setColumn': {
        const { b, meta } = await tableOf(name)
        const f = meta.fields.find((x) => x.name === a.field || x.field_id === a.field)
        if (!f) throw new Error(aiwsT('aiworkspace.extension.noTableField', { field: String(a.field) }))
        const current = new Map((await allRows({ entity_id: b.entity_id })).map((r) => [r.record_id, r]))
        const values: { record_id: string; field_id: string; value: Json; expect: { rev: number } }[] = []
        for (const [rid, v] of Object.entries((a.values ?? {}) as Record<string, Json>)) {
          const r = current.get(rid)
          if (!r) throw new Error(aiwsT('aiworkspace.extension.noRecord', { id: rid }))
          const s = stored(f, v)
          if (s === undefined || JSON.stringify(r.values[f.field_id]) === JSON.stringify(s)) continue
          values.push({ record_id: rid, field_id: f.field_id, value: s, expect: { rev: r.revs[f.field_id] ?? 0 } })
        }
        return { ops: values.length ? [{ op: 'table.set_values', source_id: b.entity_id, values }] : [] }
      }
      case 'recordSet': {
        const b = binding(name)
        const rec = await store.session.read<RecordContent>(b.entity_id)
        if (rec.type_id !== 'buckyos.record') throw new Error(aiwsT('aiworkspace.extension.notRecord', { name }))
        const keys: { key: string; value: Json; expect: { rev: number } }[] = []
        for (const [n, v] of Object.entries((a.props ?? {}) as Record<string, Json>)) {
          const p = rec.content.schema.properties.find((x) => x.name === n || x.key === n)
          if (!p) throw new Error(aiwsT('aiworkspace.extension.noProperty', { property: n }))
          const s = stored({ ...p, field_id: p.key, def_rev: 0, type_rev: 0, values_rev: 0 } as FieldDef, v)
          if (s === undefined || JSON.stringify(rec.content.props[p.key]) === JSON.stringify(s)) continue
          keys.push({ key: `p:${p.key}`, value: s, expect: { rev: rec.content.key_revs[`p:${p.key}`] ?? 0 } })
        }
        return { ops: keys.length ? [{ op: 'entity.set_keys', entity_id: b.entity_id, keys }] : [] }
      }
      case 'setMarkdown': {
        const b = binding(name)
        const rt = await store.session.read<RichTextContent>(b.entity_id)
        if (rt.type_id !== 'buckyos.richtext') throw new Error(aiwsT('aiworkspace.extension.notRichText', { name }))
        const ast = store.core.markdown_to_richtext(String(a.markdown ?? ''), `x${randomId().slice(0, 6).toLowerCase()}`, undefined)
        const ops = JSON.parse(store.core.richtext_diff(b.entity_id, JSON.stringify(rt.content.content), ast, JSON.stringify(rt.content.blocks))) as Operation[]
        return { ops }
      }
      case 'createBlock': {
        const data = typeof a.data === 'string' ? (bindings[a.data]?.entity_id ?? a.data) : null
        const renderer = String(a.renderer ?? '')
        if (!renderer) throw new Error(aiwsT('aiworkspace.extension.createBlockNeedsRenderer'))
        const where = parentOf(a, renderer)
        const p = (a.placement ?? {}) as { x?: number; y?: number; w?: number; h?: number }
        const last = store.outline.childrenOf(where.parentId).at(-1)?.order_key ?? undefined
        const id = `blk-${randomId().slice(0, 12).toLowerCase()}`
        const placement: StoredPlacement = where.laidOut
          ? { ...ALL_AUTO, w: p.w ?? 360, h: p.h ?? 240 }
          : (() => { const here = numericPlacement(anchor.placement, { x: 0, y: 0, w: 320, h: 200 }); return { x: p.x ?? (where.parentId === anchor.parent_id ? here.x + here.w + 40 : 12), y: p.y ?? (where.parentId === anchor.parent_id ? here.y : 12), w: p.w ?? 360, h: p.h ?? 240 } })()
        const op: Operation = {
          op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: where.parentId, order_key: store.core.order_key_between(last, undefined), placement,
          payload: { view: { type: renderer }, ...(data ? { source_ref: { entity_id: data } } : {}), ...(typeof a.title === 'string' ? { title: a.title } : {}), ...(a.config ? { config: a.config } : {}), ...(where.slot ? { slot: where.slot } : {}) },
        }
        return { ops: [op], entity_id: id }
      }
      default: throw new Error(aiwsT('aiworkspace.extension.unknownWrite', { kind }))
    }
  }
  /** The entity a typed write changes (for the run-mode write rule). */
  const subject = (kind: string, name: string, args: Json | null): string => {
    if (kind !== 'createBlock') return binding(name).entity_id
    const a = (args ?? {}) as Record<string, Json>
    try { return parentOf(a, String(a.renderer ?? '')).parentId } catch { return anchor.parent_id ?? anchor.entity_id }
  }
  return { binding, tableOf, allRows, write, subject }
}

export function makeBridge(store: WorkspaceStore, target: BridgeTarget, onSnapshot?: (objectId: string, mediaType: string) => void): HostBridge {
  const bindings = bindingsOf(target.payload)
  const action = target.extra?.action as { source: string; note?: string } | undefined
  const permitted = new Set(Object.values(bindings).map(b => b.entity_id))
  const limit = () => { throw new Error(aiwsT('aiworkspace.blocks.data.unreadable')) }
  const active = () => {
    if (action && (!permitted.has(action.source) || !readable(store.outline.get(action.source)) ||
      !readable(store.outline.get(target.cell.entity_id)) || (action.note && !readable(store.outline.get(action.note))))) limit()
  }
  const interactive = target.interactive === true
  const writer = typedWriter(store, target.cell, bindings)
  const { binding, tableOf, allRows } = writer
  const available = (id: string) => interactive && !action && target.alive?.() && readable(store.outline.get(target.cell.entity_id)) && readable(store.outline.get(id))
  const whole = (value: unknown, id: string) => {
    const ref = value as Reference | undefined
    return ref?.entity_id === id && ref.workspace_id === undefined &&
      (!ref.selector || ref.selector.kind === 'entity') && (!ref.version || ref.version.mode === 'live_head')
  }
  const source = target.payload.source_ref?.entity_id
  const sourceTable = () => source && available(source) && whole(target.payload.source_ref, source) && store.outline.get(source)?.type_id === 'buckyos.table-source'
  const commentParent = () => {
    if (!target.showPanel || !modePolicy(target.mode).annotate) return
    const surface = surfaceOf(store, target.cell.entity_id)
    const parent = surface && store.outline.get(surface)?.content_folder_id
    if (parent && available(parent) && store.outline.get(parent)?.capabilities.includes('comment')) return parent
  }
  const batches = new Map<string, { label: string; operations: Operation[] }>()
  const requireWrites = (entityId: string = target.cell.entity_id) => { if (!writeAllowed(store, target.mode, interactive, entityId)) throw new Error(aiwsT('aiworkspace.extension.writesNotAllowed', { mode: target.mode })) }
  const submit = async (operations: Operation[], label: string, preconditions?: Json[]): Promise<Json> => {
    requireWrites()
    if (!Array.isArray(operations) || operations.length === 0) throw new Error(aiwsT('aiworkspace.extension.emptyOperations'))
    active()
    if (action) {
      if (preconditions?.length) limit()
      for (const op of operations) {
        if (!['table.set_values', 'table.insert_records', 'table.delete_records'].includes(op.op) ||
          typeof op.source_id !== 'string' || !permitted.has(op.source_id)) limit()
        requireWrites(String(op.source_id))
      }
    }
    const outcome = await store.submit({ editId: `ext:${target.cell.entity_id}:${Date.now()}`, label: label || aiwsT('aiworkspace.extension.editLabel', { name: target.payload.view.type }), operations, preconditions })
    return outcome as unknown as Json
  }
  /** Collect into a batch, or submit now. */
  const emit = async (operations: Operation[], label: string, batch: string | null): Promise<Json> => {
    if (operations.length === 0) return { status: 'unchanged' }
    if (batch) {
      const b = batches.get(batch)
      if (!b) throw new Error(aiwsT('aiworkspace.extension.batchEnded'))
      b.operations.push(...operations)
      return { status: 'batched', operations: operations.length }
    }
    return submit(operations, label)
  }
  const { canvas } = target
  return {
    placeDetail: target.placeDetails && interactive && !action ? (mapId, render, activate) => {
      if (typeof target.placeDetails === 'string' && target.placeDetails !== mapId) return limit()
      const cellId = target.cell.entity_id
      const surface = surfaceOf(store, cellId)
      const valid = () => !!surface && !!available(mapId) && placePresenter(store, mapId, surface) === cellId
      if (!valid()) return limit()
      const sources = new Set(Object.entries(bindings).flatMap(([name, b]) => {
        const ref = name === 'source' ? target.payload.source_ref : b
        return b?.entity_id && whole(ref, b.entity_id) ? [b.entity_id] : []
      }))
      const canCommit = () => writeAllowed(store, target.mode, interactive, cellId)
      const remove = registerPlaceDetail(store, mapId, { valid, canCommit, sources, render, activate })
      const unwatch = store.outline.subscribe(() => { if (!valid()) remove() })
      return () => { unwatch(); remove() }
    } : undefined,
    present: canvas && interactive && !action ? (mapId, spec, activate) => {
      if (mapId && typeof target.placeDetails === 'string' && target.placeDetails !== mapId) return limit()
      const cellId = target.cell.entity_id
      const local = (id: string) => available(id) && surfaceOf(store, id) === canvas.surfaceId
      const valid = () => local(cellId) && available(canvas.surfaceId) && (!mapId || local(mapId) && canPresentMap(store, cellId, mapId))
      if (!valid()) return limit()
      const notify: typeof activate = (id, method) => { if (valid()) activate(id, method) }
      const imageSource = (name: string) => {
        const b = name === 'source' ? target.payload.source_ref : bindings[name]
        if (b?.entity_id && whole(b, b.entity_id) && valid() && available(b.entity_id)) return b.entity_id
      }
      const remove = mapId ? presentMap(store, mapId, spec, notify) : canvas.set(spec, notify, imageSource)
      const unwatch = store.outline.subscribe(() => { if (!valid()) remove() })
      return () => { unwatch(); remove() }
    } : undefined,
    expand: target.expand,
    params: (action, arg) => {
      if (action !== 'get' && !interactive) throw new Error('Inactive control')
      return extensionParams(store, target.cell.entity_id, action, arg)
    },
    watchParams: notify => watchParams(store, target.cell.entity_id, notify),
    page: async (spec, open) => {
      active()
      if (!interactive || !readable(store.outline.get(target.cell.entity_id))) throw new Error('Inactive control')
      return instantiatePage(store, target, spec, open)
    },
    command: async (name, value) => {
      active()
      if (!interactive || !readable(store.outline.get(target.cell.entity_id))) throw new Error('Inactive control')
      if (name === 'confirm') return window.confirm(String(value))
      if (name === 'focusBlock') {
        const surface = surfaceOf(store, target.cell.entity_id)
        if (!surface || !target.openEntity || typeof value !== 'string' || !available(value) ||
          store.outline.get(value)?.type_id !== 'buckyos.cell' || surfaceOf(store, value) !== surface) return limit()
        target.openEntity(value)
        return null
      }
      if (name === 'sendToAgent') {
        const { requestId, text } = (value ?? {}) as Record<string, Json>
        const id = target.cell.entity_id
        const check = () => {
          if (!target.agentTasks || !available(id) || !store.outline.get(id)?.capabilities.includes('update')) limit()
          if (store.session.status().kind !== 'live') throw new Error(aiwsT('aiworkspace.shell.needsOnline'))
          if (store.session.offline?.pending().some(p => p.request.operations.some(op => {
            const items = op.op === 'table.insert_records' ? op.records : op.op === 'table.set_values' ? op.values : null
            return Array.isArray(items) && items.some(r => r?.record_id === requestId)
          }))) throw new Error(aiwsT('aiworkspace.extension.snapshotNotSaved'))
        }
        check()
        if (typeof requestId !== 'string' || !ID_PATTERN.test(requestId) ||
          typeof text !== 'string' || !text.trim() || text.length > 12000) return limit()
        const workspace = store.session.workspaceId
        const message = [text, '', CONTEXT_HEADER, 'workspace: ' + objectUrl(workspace),
          'block: ' + objectUrl(workspace, id), 'request: ' + requestId].join('\n')
        const agent = await panelAgent()
        if (!agent) throw new Error(aiwsT('aiworkspace.jarvis.none') + ' ' + aiwsT('aiworkspace.jarvis.noneHint'))
        await sendToPanelSession(agent, message, { workspace, requestId, check })
        if (available(id)) openJarvis(store)
        return true
      }
      if (name === 'cover' && store.outline.get('root')?.capabilities.includes('manage')) {
        requestCoverDialog(store)
        return null
      }
      if (!action && name === 'commandGrants') {
        if (!store.session.info().owner) throw new Error(aiwsT('aiworkspace.devicerun.error.ownerOnly'))
        if (store.session.status().kind !== 'live') throw new Error(aiwsT('aiworkspace.shell.needsOnline'))
        const request = value && typeof value === 'object' && !Array.isArray(value) ? value : null
        const repos = request ? request.repos : value
        if (!Array.isArray(repos) || repos.length > 50 || !repos.every((r) => typeof r === 'string' && /^[a-z0-9-]{1,39}\/[a-z0-9_.-]{1,100}$/i.test(r))) return limit()
        let wishId: string | undefined
        if (request) {
          const on = target.payload.on
          if (!on || typeof request.event !== 'string' || !Object.hasOwn(on, request.event)) return limit()
          const handler = on[request.event]
          if (Array.isArray(handler) || handler.kind !== 'wish' || !available(handler.wish_id)) return limit()
          wishId = handler.wish_id
        }
        openGrants(store, true, repos as string[], wishId)
        return null
      }
      if (!action && name === 'permissions') {
        openPermissions(store, { kind: 'workspace' })
        return null
      }
      if (!action && name === 'note' && typeof value === 'string' && target.openNote) {
        const note = await store.session.read<KeyedContent<{ kind: string }>>(value)
        if (note.type_id !== 'buckyos.annotation' || note.content.payload.kind !== 'note' || !readable(store.outline.get(value))) limit()
        target.openNote(value)
        return null
      }
      if (name === 'comment' && target.showPanel) {
        const { binding: input, record } = (value ?? {}) as Record<string, Json>
        const parent = commentParent()
        if (!parent || typeof input !== 'string' || typeof record !== 'string' || !record) return limit()
        const table = binding(input).entity_id
        const ref = input === 'source' ? target.payload.source_ref : bindings[input]
        if (!available(table) || !whole(ref, table) || store.outline.get(table)?.type_id !== 'buckyos.table-source') return limit()
        const row = (await store.session.read<QueryRow>(table, { kind: 'table_record', record_id: record })).content
        if (row.record_id !== record || !available(table) || commentParent() !== parent) return limit()
        const title = typeof row.values.title === 'string' && row.values.title || record
        target.showPanel({ kind: 'comment', parent, pending: recordAnchor(table, record, title) })
        return null
      }
      if (!action && name === 'preview' && target.showPanel) {
        const { dir, names, start } = (value ?? {}) as Record<string, Json>
        if (typeof dir !== 'string' || !available(dir) || store.outline.get(dir)?.type_id !== 'buckyos.dir' ||
          !Array.isArray(names) || !names.every(n => typeof n === 'string') || typeof start !== 'string' || !names.includes(start)) return limit()
        const bound = whole(target.payload.source_ref, dir) || Object.values(target.payload.bindings ?? {}).some(b => whole(b, dir))
        if (!bound) {
          if (!source || !sourceTable()) return limit()
          const { fields } = (await store.readBatched<TableSourceContent>(source)).content
          const refs = fields.filter(f => f.type === 'object_ref' && !f.ref_purpose && (!f.target_types || f.target_types.includes('buckyos.dir'))).map(f => f.field_id)
          if (!refs.length) return limit()
          const rows = await allRows({ entity_id: source }, undefined, refs)
          if (!rows.some(row => refs.some(id => whole(row.values[id], dir)))) return limit()
        }
        const { members } = (await store.readBatched<DirectoryContent>(dir)).content.payload
        const files = [...new Set(names)].flatMap(key => {
          const member = members?.[key]
          return member?.kind === 'file' ? [{ key, name: key, member }] : []
        })
        if (!available(dir) || (!bound && !sourceTable()) || !files.some(file => file.key === start)) return limit()
        target.showPanel({ kind: 'preview', dir, files, start })
        return null
      }
      if ((name === 'visit' || name === 'photos') && source && sourceTable()) {
        const fields = target.payload.config?.item_fields as VisitFields | undefined
        const selection = name === 'photos' && value && typeof value === 'object' ? value as Record<string, Json> : undefined
        const record = selection ? selection.record : value
        const item = typeof record === 'string' && record ? record : undefined
        if (name === 'visit' && target.showPanel) {
          const visits = binding('footprints').entity_id
          const entity = store.outline.get(visits)
          if (!available(visits) || !whole(bindings.footprints, visits) || entity?.schema_id !== FOOTPRINT_SCHEMA_ID ||
            (value !== null && !item) || fields?.[item ? 'checkin' : 'mine'] !== true ||
            (item && (entity.source || !entity.capabilities.includes('append')))) return limit()
          if (item) await store.session.read<QueryRow>(source, { kind: 'table_record', record_id: item })
          if (!available(source) || !available(visits)) return limit()
          target.showPanel({ kind: 'visit', source, item, fields })
          return null
        }
        if (name === 'photos' && item && target.pickPhotos) {
          const dir = binding('photos').entity_id
          const writable = () => {
            const entity = store.outline.get(dir)
            return available(dir) && whole(bindings.photos, dir) && entity?.type_id === 'buckyos.dir' && !entity.source && entity.capabilities.includes('append')
          }
          if (!writable()) return limit()
          requireWrites(dir)
          const files = await target.pickPhotos()
          if (!files.length) return null
          if (!writable() || !available(source)) return limit()
          const row = (await store.session.read<QueryRow>(source, { kind: 'table_record', record_id: item })).content
          if (!writable() || !available(source) || row.record_id !== item) return limit()
          const places = bindings.places?.entity_id
          const { start, end } = stopEndpoints(row, stopFields(fields))
          const endpoints = places && available(places) && whole(bindings.places, places) ? [recordAt(start, places), recordAt(end, places)] : []
          const place = selection ? endpoints.find(id => id && id === selection.place) : endpoints[0]
          if (selection && !place) return limit()
          const ref = (entity_id: string, record_id: string): PhotoRef => ({ entity_id, selector: { kind: 'table_record', record_id } })
          const link = { item: ref(source, item), ...(place ? { place: ref(places, place) } : {}) }
          uploadQueue(store).add(dir, { entityId: dir, prefix: '' }, files.map(file => ({ file, name: file.name, mode: 'new', link })))
          return null
        }
      }
      if (name === 'copy') {
        const data = value as { text: string; agent?: boolean }
        await navigator.clipboard.writeText(data.text)
        if (data.agent && target.extra?.agent) openJarvis(store)
        return null
      }
      throw new Error(aiwsT('aiworkspace.extension.unknownCall', { type: name }))
    },
    context: () => ({
      surface_id: surfaceOf(store, target.cell.entity_id) ?? null,
      canComment: !!commentParent(),
      owner: !!store.session.info().owner,
      manage: !!store.outline.get('root')?.capabilities.includes('manage'),
      create: !!store.outline.get('surfaces')?.capabilities.includes('structure'),
      cell_id: target.cell.entity_id,
      title: target.payload.title ?? null,
      config: (target.payload.config ?? {}) as Json,
      source: target.source ? { entity_id: target.source.entity_id, type_id: target.source.type_id, name: target.source.name, title: target.source.title ?? null } : null,
      bindings: Object.fromEntries(Object.entries(bindings).map(([name, b]) => {
        const e = store.outline.get(b.entity_id)
        return [name, { entity_id: b.entity_id, type_id: e?.type_id ?? null, title: e?.title ?? e?.name ?? null, capabilities: e?.capabilities ?? [], selector: (b.selector ?? null) as Json }]
      })),
      mode: target.mode,
      interactive,
      principal: store.session.principal,
      did: store.session.info().did ?? null,
      workspace_id: store.session.workspaceId,
      ...(target.extra ?? {}),
    }),
    read: async (entityId, selector) => {
      active()
      if (action && !permitted.has(entityId) && entityId !== action.note) limit()
      if (selector && typeof selector === 'object' && !Array.isArray(selector) && selector.kind === 'dir_query') {
        return unwrap(await store.session.call<Result<{ items: Json[] }>>('dir.query', {
          ...selector, workspace_id: store.session.workspaceId, entity_ids: [entityId],
        }))
      }
      const result = await store.session.read<Json>(entityId, (selector ?? undefined) as Selector | undefined)
      return result as unknown as Json
    },
    query: async (params) => {
      if (action) limit()
      const p = (params ?? {}) as { sql?: unknown; params?: Json[] | null }
      if (typeof p.sql !== 'string') throw new Error('aiws.query(sql, params?) takes one SQL SELECT (host API 6)')
      return (await store.session.sql({ sql: p.sql, ...(p.params ? { params: p.params } : {}) })) as unknown as Json
    },
    submit,
    upload: async (bytes, fileName, mediaType) => {
      if (action) limit()
      const blob = new Blob([bytes as BlobPart], mediaType ? { type: mediaType } : undefined)
      return store.session.uploadAsset(blob, fileName)
    },
    snapshot: async (dataUrl) => {
      if (action) limit()
      requireWrites()
      // the static snapshot is an asset: what the Block shows before it is activated (§10.4 lifecycle)
      const match = /^data:([^;,]+)(;base64)?,(.*)$/s.exec(dataUrl)
      if (!match) throw new Error(aiwsT('aiworkspace.extension.snapshotNeedsDataUrl'))
      const mediaType = match[1]
      const bytes = match[2] ? Uint8Array.from(atob(match[3]), (c) => c.charCodeAt(0)) : new TextEncoder().encode(decodeURIComponent(match[3]))
      const uploaded = await store.session.uploadAsset(new Blob([bytes], { type: mediaType }), `snapshot.${mediaType.includes('svg') ? 'svg' : mediaType.includes('png') ? 'png' : 'bin'}`)
      const snapshot = { object_id: uploaded.object_id, media_type: uploaded.media_type, size: uploaded.size }
      // the snapshot is bookkeeping of the Block, not a user edit: no undo entry; it is one property of `config`, so
      // a concurrent edit of another property stays (Q28)
      const current = await store.session.read<KeyedContent<CellPayload>>(target.cell.entity_id)
      const outcome = await submitProps(store, {
        entityId: target.cell.entity_id, key: 'config', props: { snapshot: snapshot as unknown as Json }, keyRevs: current.content.key_revs, defId: current.content.payload.def_ref?.entity_id,
        label: aiwsT('aiworkspace.extension.snapshotLabel'), editId: `ext-snapshot:${target.cell.entity_id}`, undoable: false,
      })
      if (outcome && outcome.status !== 'accepted' && outcome.status !== 'saved_locally') throw new Error(aiwsT('aiworkspace.extension.snapshotNotSaved'))
      onSnapshot?.(uploaded.object_id, uploaded.media_type)
    },
    notify: (text) => store.notify('info', text),
    // a file of the definition's source snapshot that its component.json lists in `assets` (P1, additive to API 2)
    asset: async (name) => {
      const defId = (target.payload.def_ref as { entity_id?: string } | undefined)?.entity_id
      if (!defId) throw new Error(aiwsT('aiworkspace.extension.assetNoDefinition'))
      const def = await store.session.read<KeyedContent<{ source_dir?: { entity_id: string } }>>(defId)
      const dirId = def.content.payload.source_dir?.entity_id
      if (!dirId) throw new Error(aiwsT('aiworkspace.extension.assetNoSnapshot'))
      const dir = await store.session.read<KeyedContent<{ members?: Record<string, { object_id?: string; media_type?: string }> }>>(dirId)
      const members = dir.content.payload.members ?? {}
      const component = members['component.json']?.object_id
      const listed = component ? ((JSON.parse(await (await store.session.fetchAsset(component)).text()) as { assets?: unknown }).assets) : undefined
      const member = members[name]
      if (!Array.isArray(listed) || !listed.includes(name) || !member?.object_id) throw new Error(aiwsT('aiworkspace.extension.assetNotListed', { name }))
      const blob = await store.session.fetchAsset(member.object_id)
      return { bytes: new Uint8Array(await blob.arrayBuffer()), media_type: member.media_type ?? blob.type ?? '' }
    },

    // ---- v2 reads
    input: async (name, what, args) => {
      active()
      if (what === 'groups') return await visibleGroups(store.session)
      const b = binding(name)
      const a = (args ?? {}) as { dateField?: string; record?: string; side?: string; fields?: string[]; filter?: Record<string, Json> | null; sort?: string | string[]; limit?: number }
      switch (what) {
        case 'records':
          if (!readable(store.outline.get(b.entity_id))) throw new Error(aiwsT('aiworkspace.blocks.data.unreadable'))
          return await allRows(b, typeof a.dateField === 'string' ? a.dateField : undefined) as unknown as Json
        case 'sibling': {
          const { meta } = await tableOf(name)
          const decl = meta.payload.tree
          if (!decl || !a.record || !['before', 'after'].includes(a.side ?? '')) throw new Error('Invalid tree position')
          const sourceId = b.entity_id
          const rows = await allRows({ entity_id: sourceId })
          const nodes = treeNodes(rows, decl, sourceId)
          return siblingValues({ sourceId, decl, nodes, dateField: a.dateField, dateBase: meta.base?.date }, a.record, a.side === 'before' ? 'before' : 'after')
        }
        case 'listing': {
          const options = (args ?? {}) as Record<string, Json>
          const query: Record<string, Json> = {}
          for (const k of ['places', 'items', 'footprints']) {
            if (typeof options[k] === 'string') query[k] = binding(options[k]).entity_id
          }
          for (const k of ['item_fields', 'place_fields', 'footprint_fields', 'timezone']) if (options[k]) query[k] = options[k]
          return await listDirectory(store, b.entity_id, query) as unknown as Json
        }
        case 'thumbnail': {
          const { member, width, height } = (args ?? {}) as Record<string, Json>
          if (!available(b.entity_id) || !whole(name === 'source' ? target.payload.source_ref : b, b.entity_id) ||
            typeof member !== 'string' || store.outline.get(b.entity_id)?.type_id !== 'buckyos.dir') return limit()
          const wanted = renditionOf({ purpose: 'thumbnail', width, height }, false)
          const file = (await store.readBatched<DirectoryContent>(b.entity_id)).content.payload.members?.[member]
          if (file?.kind !== 'file' || wanted?.purpose !== 'thumbnail') return null
          const url = await assetStillUrl(sessionAssetReader(store.session), file, member, wanted.box)
          if (!url) return null
          const blob = await (await fetch(url)).blob()
          if (!blob.type.startsWith('image/')) return null
          const bytes = new Uint8Array(await blob.arrayBuffer())
          if (!available(b.entity_id)) return null
          return `data:${blob.type};base64,${bytesToBase64(bytes)}`
        }
        case 'fields': {
          const { meta } = await tableOf(name)
          return meta.fields.map((f) => ({ name: f.name, type: f.type, id: f.field_id, options: f.options?.map((o) => o.label) ?? null }))
        }
        case 'rows': {
          const { meta } = await tableOf(name)
          const byId = new Map(meta.fields.map((f) => [f.field_id, f]))
          for (const f of a.fields ?? []) if (!meta.fields.some((x) => x.name === f)) throw new Error(aiwsT('aiworkspace.extension.noBindingField', { name, field: f }))
          let rows = (await allRows(b)).map((r) => {
            const o: Record<string, Json> = { _id: r.record_id }
            for (const [fid, v] of Object.entries(r.values)) { const f = byId.get(fid); if (f) o[f.name] = plain(f, v) ?? null }
            return o
          })
          if (a.filter) {
            const conds = Object.entries(a.filter)
            rows = rows.filter((r) => conds.every(([k, v]) => (Array.isArray(v) ? v.includes(r[k]) : r[k] === v)))
          }
          if (a.sort) {
            const keys = (Array.isArray(a.sort) ? a.sort : [a.sort]).map((s) => (s.startsWith('-') ? { f: s.slice(1), d: -1 } : { f: s, d: 1 }))
            const { compare } = aiwsText()
            rows = [...rows].sort((x, y) => {
              for (const k of keys) {
                const c = compare(String(x[k.f] ?? ''), String(y[k.f] ?? ''))
                if (c !== 0) return c * k.d
              }
              return 0
            })
          }
          if (a.fields) rows = rows.map((r) => Object.fromEntries([['_id', r._id], ...(a.fields ?? []).map((f) => [f, r[f] ?? null])]))
          if (typeof a.limit === 'number') rows = rows.slice(0, a.limit)
          return rows as unknown as Json
        }
        case 'markdown': {
          const rt = await store.session.read<RichTextContent>(b.entity_id)
          if (rt.type_id !== 'buckyos.richtext') throw new Error(aiwsT('aiworkspace.extension.notRichText', { name }))
          return store.core.richtext_to_markdown(JSON.stringify(rt.content.content))
        }
        case 'props': {
          const rec = await store.session.read<RecordContent>(b.entity_id)
          if (rec.type_id !== 'buckyos.record') throw new Error(aiwsT('aiworkspace.extension.notRecord', { name }))
          return Object.fromEntries(rec.content.schema.properties.map((p) => [p.name, plain({ ...p, field_id: p.key, def_rev: 0, type_rev: 0, values_rev: 0 } as FieldDef, rec.content.props[p.key]) ?? null]))
        }
        case 'bytes': {
          const asset = await store.session.read<KeyedContent<StillFacts>>(b.entity_id)
          // host API 7: the bytes of the still for a box instead of the whole file (null without one)
          const wanted = renditionOf(args, false)
          if (wanted?.purpose === 'thumbnail') {
            const url = await assetStillUrl(sessionAssetReader(store.session), asset.content.payload, asset.content.payload.file_name ?? asset.name ?? b.entity_id, wanted.box)
            return url ? Array.from(new Uint8Array(await (await fetch(url)).arrayBuffer())) : null
          }
          const blob = await store.session.fetchAsset(asset.content.payload.object_id)
          return Array.from(new Uint8Array(await blob.arrayBuffer()))
        }
        default: throw new Error(aiwsT('aiworkspace.extension.unknownRead', { what }))
      }
    },
    // the one path syntax and the name / title matching of `doc.find` (核心 API 调整 R5): what a path printed anywhere names
    outline: async (what, args) => {
      if (action) limit()
      const a = (args ?? {}) as { target?: string | null; depth?: number; text?: string }
      const brief = (e: EntityEnvelope) => ({ entity_id: e.entity_id, type_id: e.type_id, target_id: e.target_id ?? null, source_id: e.source_id ?? null, view_type: e.view_type ?? null, kind: e.kind ?? null, name: e.name, title: e.title ?? null, path: pathOf(store.outline, e.entity_id), parent_id: e.parent_id ?? null })
      if (what === 'find') {
        const t = String(a.text ?? '').toLowerCase()
        const all = store.outline.all().filter((e) => !e.deleted && e.entity_id !== 'root')
        return all.filter((e) => [e.name, e.title].some((x) => typeof x === 'string' && x.toLowerCase().includes(t))).slice(0, 50).map(brief) as unknown as Json
      }
      if (what === 'resolve') {
        const e = resolvePath(store.outline, String(a.target ?? ''))
        return (e ? [brief(e)] : []) as unknown as Json
      }
      const root = a.target ? (resolvePath(store.outline, a.target)?.entity_id ?? a.target) : 'data'
      const out: ReturnType<typeof brief>[] = []
      const walk = (id: string, depth: number) => {
        for (const c of store.outline.childrenOf(id)) {
          if (c.deleted) continue
          out.push(brief(c))
          if (depth + 1 < (a.depth ?? 1)) walk(c.entity_id, depth + 1)
        }
      }
      walk(root, 0)
      return out as unknown as Json
    },

    // ---- v2 typed writes
    write: async (kind, name, args, batch) => {
      requireWrites(writer.subject(kind, name, args))
      const label = aiwsT('aiworkspace.extension.editLabel', { name: target.payload.title ?? target.payload.view.type })
      const made = await writer.write(kind, name, args)
      const r = await emit(made.ops, label, batch)
      return made.entity_id ? { ...(r as Record<string, Json>), entity_id: made.entity_id } : r
    },
    emit: (name, params) => {
      if (!target.onEmit) return Promise.reject(new Error(aiwsT('aiworkspace.extension.notProvided', { type: 'emit' })))
      return target.onEmit(name, params)
    },
    batch: async (action, id, label) => {
      if (action === 'begin') {
        const key = randomId()
        batches.set(key, { label: label || aiwsT('aiworkspace.extension.editLabel', { name: target.payload.title ?? target.payload.view.type }), operations: [] })
        return key
      }
      const b = id ? batches.get(id) : undefined
      if (id) batches.delete(id)
      if (!b) throw new Error(aiwsT('aiworkspace.extension.noBatch'))
      if (action === 'abort' || b.operations.length === 0) return { status: action === 'abort' ? 'aborted' : 'unchanged' }
      return submit(b.operations, b.label)
    },
    // ---- v4 (控件机制 TODO H4, H6)
    userState: async (action, key, value) => {
      if (!/^[A-Za-z0-9_.:-]{1,64}$/.test(key)) throw new Error(aiwsT('aiworkspace.extension.userStateKey'))
      const full = `block:${target.cell.entity_id}/${key}`
      if (action === 'get') return (store.userState.get<Json>(full) ?? null) as Json
      store.userState.set(full, value)
      return null
    },
    mediaUrl: async (name, member, options) => {
      const b = binding(name)
      const read = await store.session.read<{ payload: Partial<StillFacts> & { members?: Record<string, Partial<StillFacts>> } }>(b.entity_id)
      const payload = read.content.payload
      const file = member !== null ? payload.members?.[member] : payload
      const objectId = file?.object_id
      if (!file || !objectId) throw new Error(aiwsT('aiworkspace.extension.noMedia', { name: member ?? name }))
      // host API 7: a rendition instead of the original — null where there is none now
      const wanted = renditionOf(options, true)
      if (wanted) {
        const facts: StillFacts = { ...file, object_id: objectId }
        const shown = member ?? file.file_name ?? read.name ?? b.entity_id
        return wanted.purpose === 'thumbnail'
          ? assetStillUrl(sessionAssetReader(store.session), facts, shown, wanted.box)
          : assetInlineUrl(sessionAssetReader(store.session), facts, shown)
      }
      const url = await store.session.assetStreamUrl(objectId)
      return url ?? URL.createObjectURL(await store.session.fetchAsset(objectId))
    },
    watch: (name, notify) => {
      if (name === '$notes' && !action) {
        return store.session.subscribeChanges(event => {
          if (event.touched?.some(t => store.outline.get(t.entity_id)?.type_id === 'buckyos.annotation' || !store.outline.get(t.entity_id))) notify()
        })
      }
      const b = name === '$root' ? { entity_id: 'root' } : bindings[name]
      if (!b) return null
      const view = b.selector?.kind === 'table_view' ? b.selector.cell_id : undefined
      const surface = view || b.selector?.kind === 'table_query' ? surfaceOf(store, view || target.cell.entity_id) : undefined
      const keys = [b.entity_id, view, surface].filter(Boolean)
      const rev = () => keys.map(id => store.versions.get('e:' + id)).join('/')
      let last = rev()
      const changed = store.versions.subscribe(() => {
        const now = rev()
        if (now !== last) { last = now; notify() }
      })
      const choice = surface ? store.userState.subscribeKey('surface:' + surface + '/params', notify) : undefined
      const acl = store.session.subscribeAcl(notify)
      return () => { changed(); choice?.(); acl() }
    },
  }
}
