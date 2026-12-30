/* Canvas object clipboard (UI improvement §6.4): Blocks and groups, within a Workspace and into another one.
 *
 *   copy → paste   new Block / group identities, the layout and view configuration copied; a Block's own data
 *                  (created with it on the canvas, not declared shared) is cloned through `entity.clone` when
 *                  pasted on the same canvas and shared when pasted elsewhere (内核架构改进 D05); shared data
 *                  of the data tree is always shared; one commit, one undo step. In another Workspace, or when
 *                  the data was deleted since, it is made anew from what the copy read (./clipPlace.ts)
 *   cut  → paste   cut only marks the objects; paste moves them in one commit, identities and data
 *                  references unchanged; a refused paste leaves them where they were
 *   connectors     (连接线实现方案 §8.1) a copied line keeps only the bindings to objects copied with it, rebound to
 *                  their copies; its other ends become coordinates where they were when copied. Objects are created
 *                  before lines. A flow page takes no lines.
 *   mind maps      (脑图方案 §7.2, R9) a node is copied with its subtree and its "auto" placement. Pasted while a node is
 *                  selected it hangs under that node (a cut moves it there); pasted onto the canvas, nodes become the
 *                  roots of a new mind map (Blocks never live loose with children); a whole control is placed by its
 *                  origin. A Block pasted under a node becomes a node, laid out by the control (a non-text one keeps its
 *                  size). Lines stay on the canvas.
 *   composites     (扩展控件 P1) a copied instance is pasted with `tree.clone` while its source exists in this Workspace
 *                  (the core copies the subtree and the own data, the definition stays shared); its Blocks pasted onto
 *                  the canvas are ordinary Blocks (no mind map around them); a Block pasted into a composite takes the
 *                  slot of the Block it follows, else the first slot that accepts it (none: refused).
 *
 * A clip travels as a desktop transfer record behind the handle a copy or cut writes (./transfer.ts, 剪贴板规范 §3.4):
 * a paste uses it only when that paste carries its handle. It never touches annotations, run history or data
 * snapshots. */

import { isControlKind, isTextView } from '@controls/contract'
import { num } from '@controls/placement'
import { randomId } from '../../api/ids'
import type { Json, Operation, StoredPlacement } from '../../api/types'
import { aiwsT } from '../../i18n'
import { objectTitle } from '../../richtext/html'
import { perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'
import { boxOf } from './connectors/geometry'
import { isConnector } from './connectors/layout'
import { readClipData, type ClipData, type ShownReader } from './clipData'
import type { PlacedClip } from './clipPlace'
import type { Point } from './geometry'
import { followCopies } from '../uimacro/contract'
import { isComposite, slotForDrop } from '../controls/composite/model'
import { controlRegistry, isBoxControl, isCanvasContainer } from '../controls/registry'
import { boundsOf, topLevel, type Laid } from './layout'
import type { Rect } from './render/camera'

/** `ends`: a line's two ends (world) when it was copied. `node`: it was laid out by a control (its placement keeps the
 * stored "auto" components; `controlConfig`: that control's config, for a new map around it). `kind`: a container's. */
export interface ClipItem { rev?: number; id: string; /** What a notice calls it (a copy). */ label?: string; isGroup: boolean; kind?: string; placement: StoredPlacement; payload: Record<string, Json>; children: ClipItem[]; ends?: [Point, Point]; node?: boolean; controlConfig?: Record<string, Json>
  /** The kind of the control laying it out (a tree control wraps pasted nodes in a new map; a composite does not). */
  controlKind?: string
  /** A top-level item's placement as stored (its "auto" size components). */
  stored?: StoredPlacement }

export interface Clip extends ClipData {
  workspaceId: string
  surfaceId: string
  kind: 'copy' | 'cut'
  ids: string[]
  items: ClipItem[]
  bounds: Rect
  /** Pastes of a copy so far: each one lands a step further. */
  pastes: number
}

async function snapshotItem(store: WorkspaceStore, laid: Map<string, Laid>, id: string, placement: StoredPlacement): Promise<ClipItem | null> {
  const entity = store.outline.get(id)
  if (!entity || entity.deleted) return null
  const isGroup = entity.type_id === 'buckyos.container'
  // a container's Blocks, and a node's children inside a control
  const inside = store.outline.childrenOf(id).filter((child) => child.type_id === 'buckyos.cell' || isCanvasContainer(child))
  const [read, ...children] = await Promise.all([store.readBatched<{ payload: Record<string, Json> }>(id),
    ...inside.map((child) => snapshotItem(store, laid, child.entity_id, child.placement ?? { x: 0, y: 0, w: 320, h: 200 }))])
  // a copy is never locked (标准对象的交互改进 §7.2)
  const { locked: _locked, ...payload } = read.content.payload
  void _locked
  const l = laid.get(id)
  const geom = l?.connector?.geom
  const control = l?.node ? store.outline.get(l.node.control) : undefined
  return { id, label: objectTitle(store, id) || (isGroup ? controlRegistry.get(entity.kind)?.title ?? aiwsT('aiworkspace.canvas.group') : ''), isGroup, ...(isGroup ? { kind: entity.kind } : {}), placement, payload,
    children: children.filter((child) => child !== null), ...(geom ? { ends: [geom.start.point, geom.end.point] as [Point, Point] } : {}),
    ...(l?.node ? { node: true, controlKind: control?.kind ?? undefined, controlConfig: (control?.config ?? {}) as Record<string, Json> } : {}) }
}

const hasLines = (items: ClipItem[]): boolean => items.some((item) => item.ends !== undefined || hasLines(item.children))
const isInk = (payload: Record<string, Json>) => (payload.view as { type?: string } | undefined)?.type === 'ink'
const hasInk = (items: ClipItem[]): boolean => items.some((item) => isInk(item.payload) || hasInk(item.children))

/** The world placement of a laid-out object, rotation included; a control that wraps its Blocks by its origin (its size
 * stays "auto"), a box-sized one (to-do, calendar, PDF Frame) like a Block: the core takes "auto" only from the former. */
function worldPlacement(l: Laid): StoredPlacement {
  if (l.control && !isBoxControl(l.control.kind)) return { x: Math.round(l.control.origin.x), y: Math.round(l.control.origin.y), w: 'auto', h: 'auto' }
  return { x: Math.round(l.rect.x), y: Math.round(l.rect.y), w: Math.round(l.rect.w), h: Math.round(l.rect.h), ...(l.rotation ? { rotation: l.rotation } : {}) }
}

/** The clip of the top-level selection (a copy snapshots the view payloads now; Ctrl+D duplicates through it).
 * `shown`: a copy that is kept reads the data its Blocks show too. */
export async function makeClip(store: WorkspaceStore, surfaceId: string, laid: Map<string, Laid>, selection: ReadonlySet<string>, kind: 'copy' | 'cut', shown?: ShownReader): Promise<Clip | null> {
  // a cut moves the objects: locked ones stay out of it
  const ids = topLevel(laid, new Set(selection)).filter((id) => kind === 'copy' || !(laid.get(id)?.locked ?? store.outline.get(id)?.locked))
  const pinned = ids.filter((id) => store.outline.get(id)?.placement?.viewport)
  const bounds = boundsOf(laid, ids) ?? (pinned.length ? { x: 0, y: 0, w: 0, h: 0 } : null)
  if (ids.length === 0 || !bounds) return null
  const items: ClipItem[] = []
  if (kind === 'copy') {
    items.push(...(await Promise.all(ids.map(async (id) => {
      const l = laid.get(id)
      const stored = store.outline.get(id)?.placement
      const placement = stored?.viewport ? stored : l && worldPlacement(l)
      const item = placement ? await snapshotItem(store, laid, id, placement) : null
      return item ? [{ ...item, stored }] : []
    }))).flat())
  } else {
    for (const id of ids) {
      const l = laid.get(id)
      const root = store.outline.get(id)
      if (root?.placement?.viewport && !root.locked) {
        items.push({ id, isGroup: root.type_id === 'buckyos.container', placement: root.placement, payload: {}, children: [], rev: root.struct_rev })
        continue
      }
      // a cut remembers whether it carries lines (a flow page refuses them)
      const lines = l && (isConnector(l.entity) || store.outline.descendants(id).some((d) => isConnector(d)))
      const control = l?.node ? store.outline.get(l.node.control) : undefined
      if (l) items.push({ id, isGroup: l.isGroup, ...(l.isGroup ? { kind: l.entity.kind } : {}), placement: worldPlacement(l), payload: {}, children: [], ...(lines ? { ends: [{ x: 0, y: 0 }, { x: 0, y: 0 }] as [Point, Point] } : {}),
        ...(l.node ? { node: true, controlKind: control?.kind ?? undefined, controlConfig: (control?.config ?? {}) as Record<string, Json> } : {}) })
    }
  }
  const flat = (list: ClipItem[]): ClipItem[] => list.flatMap((item) => [item, ...flat(item.children)])
  const data = kind === 'copy' && shown ? await readClipData(store, flat(items), shown) : { data: new Map(), shown: new Map() }
  return { workspaceId: store.session.workspaceId, surfaceId, kind, ids, items, bounds, pastes: 0, ...data }
}

/** Copies still reading what their Blocks show: a deletion waits for them (./CanvasView.tsx). */
const copiesOf = perWorkspace(() => new Set<Promise<unknown>>())
export function holdForCopy(store: WorkspaceStore, clip: Promise<unknown>) {
  const copies = copiesOf(store)
  const settled = clip.catch(() => null).finally(() => copies.delete(settled))
  copies.add(settled)
}
export const copySettled = async (store: WorkspaceStore) => { await Promise.all(copiesOf(store)) }

/** Does a Block size itself inside a control (a text view, a control that wraps its Blocks)? Its pasted size then stays
 * "auto"; a box-sized control keeps the size the user gave it. */
const sizesItself = (item: ClipItem) => (item.isGroup ? isControlKind(item.kind) && !isBoxControl(item.kind) : isTextView((item.payload.view as { type?: string } | undefined)?.type))
/** Where a Block goes inside a control: laid out ("auto" x / y), its size its own or the one it had. */
function inControl(item: ClipItem, stored?: StoredPlacement): StoredPlacement {
  if (sizesItself(item) && (stored === undefined || stored.w === 'auto' || stored.h === 'auto')) return { x: 'auto', y: 'auto', w: 'auto', h: 'auto' }
  return { x: 'auto', y: 'auto', w: num(stored?.w) ?? num(item.placement.w) ?? 160, h: num(stored?.h) ?? num(item.placement.h) ?? 90 }
}

export interface PasteTarget {
  surfaceId: string
  isFree: boolean
  /** World point where the clip's top-left goes (right-click paste), or null for the visible centre. */
  at: { x: number; y: number } | null
  /** Centre of the unobstructed visible area, in world coordinates. */
  center: { x: number; y: number }
  /** Inside a control (脑图方案 §7.2): the node (or control) the clip hangs under, after its child `after` (end when absent). */
  into?: { parentId: string; after?: string | null }
}

/** What `tree.clone` with this seed makes of an item and its Blocks: original → copy. */
const clonedIds = (store: WorkspaceStore, seed: string, item: ClipItem): [string, string][] => [[item.id, store.core.clone_id(seed, item.id)], ...item.children.flatMap((child) => clonedIds(store, seed, child))]

/** The operations of one paste (one commit); `newIds` are the top-level identities to select afterwards;
 * `refused` says why nothing is pasted. `placed`: the clip's data as it is here (./clipPlace.ts); a copy made on this
 * canvas and pasted at once does without. */
export function pasteOperations(store: WorkspaceStore, clip: Clip, target: PasteTarget, placed?: PlacedClip): { operations: Operation[]; newIds: string[]; label: string; refused?: string } {
  if (!target.isFree && hasLines(clip.items)) return { operations: [], newIds: [], label: '', refused: aiwsT('aiworkspace.canvas.clipboard.linesOnFlowPage') }
  // ink is written on free canvases (a flow page's handwriting is a later extension)
  if (!target.isFree && (clip.kind === 'copy' ? hasInk(clip.items) : clip.items.some((item) => store.outline.get(item.id)?.view_type === 'ink' || store.outline.descendants(item.id).some((d) => d.view_type === 'ink')))) {
    return { operations: [], newIds: [], label: '', refused: aiwsT('aiworkspace.canvas.clipboard.inkOnFlowPage') }
  }
  const into = target.into
  if (into && clip.items.some((i) => i.placement.viewport)) return { operations: [], newIds: [], label: '', refused: aiwsT('aiworkspace.float.detach') }
  // a control lays out Blocks, not lines (连接线方案 R7: lines are drawn on the canvas)
  if (into && hasLines(clip.items)) return { operations: [], newIds: [], label: '', refused: aiwsT('aiworkspace.mindmap.noLinesInside') }
  if (into && clip.kind === 'cut' && clip.items.some((item) => item.id === into.parentId || store.outline.ancestors(into.parentId).includes(item.id))) {
    return { operations: [], newIds: [], label: '', refused: aiwsT('aiworkspace.mindmap.notIntoItself') }
  }
  const step = clip.kind === 'copy' ? 24 * (clip.pastes + 1) : 0
  const anchor = target.at ?? { x: target.center.x - clip.bounds.w / 2 + step, y: target.center.y - clip.bounds.h / 2 + step }
  const dx = Math.round(anchor.x - clip.bounds.x)
  const dy = Math.round(anchor.y - clip.bounds.y)
  const shifted = (p: StoredPlacement): StoredPlacement => p.x === undefined ? p : ({ ...p, x: (num(p.x) ?? 0) + dx, y: (num(p.y) ?? 0) + dy })
  const operations: Operation[] = []
  const newIds: string[] = []
  let key = store.outline.childrenOf(target.surfaceId).at(-1)?.order_key ?? undefined
  const nextKey = () => { key = store.core.order_key_between(key, undefined); return key }
  // inside a control: keys right after `after` (or at the end) among the parent's children
  const intoKeys: string[] = []
  if (into) {
    const siblings = store.outline.childrenOf(into.parentId).filter((c) => !clip.items.some((item) => item.id === c.entity_id))
    const at = into.after ? siblings.findIndex((c) => c.entity_id === into.after) : siblings.length - 1
    let low = siblings[at]?.order_key ?? undefined
    const high = siblings[at + 1]?.order_key ?? undefined
    for (let i = 0; i < clip.items.length; i++) { low = store.core.order_key_between(low, high); intoKeys.push(low) }
  }
  // a Block pasted into a composite fills a slot: the one of the Block it follows, else the first that takes it
  const slots: (string | null)[] = []
  if (into && isComposite(store.outline.get(into.parentId))) {
    const moving = new Set(clip.kind === 'cut' ? clip.items.map((item) => item.id) : [])
    for (const item of clip.items) {
      const view = (item.payload.view as { type?: string } | undefined)?.type ?? store.outline.get(item.id)?.view_type ?? null
      const block = { type_id: item.isGroup ? 'buckyos.container' : 'buckyos.cell', view_type: view, def_id: (item.payload.def_ref as { entity_id?: string } | undefined)?.entity_id ?? store.outline.get(item.id)?.def_id ?? null }
      const slot = slotForDrop(store, into.parentId, block, into.after ?? null, moving)
      if (!slot) return { operations: [], newIds: [], label: '', refused: aiwsT('aiworkspace.ext.composite.slotRefuses') }
      slots.push(slot)
    }
  }
  // nodes of a tree control pasted onto the canvas become the roots of a new mind map (a Block holding Blocks lives
  // only in such a control); a composite's Blocks are ordinary Blocks on their own
  const wrap = !into && clip.items.some((item) => item.node && item.controlKind === 'mindmap')
  const mapId = wrap ? randomId('m') : null
  let mapKey: string | undefined
  if (wrap && mapId) {
    const first = clip.items.find((item) => item.node && item.controlKind === 'mindmap')!
    const origin = shifted(first.placement)
    operations.push({ op: 'entity.create', entity_id: mapId, type_id: 'buckyos.container', parent_id: target.surfaceId, order_key: nextKey(),
      ...(target.isFree ? { placement: { x: origin.x, y: origin.y, w: 'auto', h: 'auto' } } : {}),
      payload: { kind: 'mindmap', layout: { mode: 'tree' }, ...(typeof first.payload.title === 'string' ? { title: first.payload.title } : {}), config: first.controlConfig ?? {} } })
  }
  /** Where a top-level item goes: under the node pasted into, into the new map, or onto the canvas. */
  const destination = (item: ClipItem, index: number, stored: StoredPlacement | undefined): { parent: string; key: string; placement: StoredPlacement | null } => {
    const v = item.placement.viewport
    if (v) {
      const offset = clip.surfaceId === target.surfaceId ? 16 * (clip.pastes + 1) : 0
      const placement = clip.kind === 'copy' && offset
        ? { ...item.placement, viewport: { ...v, dx: (v.dx ?? 0) + offset, dy: (v.dy ?? 0) + offset } } : item.placement
      return { parent: target.surfaceId, key: nextKey(), placement }
    }
    if (into) return { parent: into.parentId, key: intoKeys[index], placement: inControl(item, stored) }
    if (mapId && item.node && item.controlKind === 'mindmap') { mapKey = store.core.order_key_between(mapKey, undefined); return { parent: mapId, key: mapKey, placement: inControl(item, stored) } }
    return { parent: target.surfaceId, key: nextKey(), placement: target.isFree ? shifted(item.placement) : null }
  }
  if (clip.kind === 'cut') {
    clip.items.forEach((item, index) => {
      const entity = store.outline.get(item.id)
      if (!entity || entity.deleted) return
      const d = destination(item, index, entity.placement)
      const sameParent = entity.parent_id === d.parent
      if (target.isFree && d.placement && !d.placement.viewport) store.noteLayoutIntent(item.id, d.placement, sameParent ? undefined : d.key, sameParent ? undefined : d.parent)
      // into a composite a Block takes its slot; out of one into anything else it drops it
      const slot = slots.length > 0 ? slots[index] : entity.slot && isComposite(store.outline.get(entity.parent_id ?? '')) && !into ? null : undefined
      const expect = item.placement.viewport ? { expect: { rev: item.rev } } : {}
      operations.push(sameParent && !into && slot === undefined
        ? { op: 'tree.place', entity_id: item.id, ...expect, ...(d.placement ? { placement: d.placement } : {}) }
        : { op: 'tree.move', entity_id: item.id, ...expect, new_parent_id: d.parent, order_key: d.key, ...(d.placement ? { placement: d.placement } : {}), ...(slot !== undefined ? { slot } : {}) })
      newIds.push(item.id)
    })
    return { operations, newIds, label: aiwsT('aiworkspace.canvas.clipboard.moveLabel', { count: newIds.length }) }
  }
  // every identity first, so a line can be rebound to the copy of an object it was copied with
  const fresh = placed?.fresh ?? new Map<string, string>()
  const allocate = (item: ClipItem) => { fresh.set(item.id, randomId(item.isGroup ? 'g' : 'c')); item.children.forEach(allocate) }
  if (!placed) clip.items.forEach(allocate)
  operations.unshift(...placed?.operations ?? [])
  const lines: Operation[] = []
  // a copied stroke is a stroke of its own: its segments get one new logical id, so erasing one never takes the other
  const strokes = new Map<string, string>()
  const freshInk = (payload: Record<string, Json>): Record<string, Json> => {
    const config = payload.config as Record<string, Json> | undefined
    const stroke = typeof config?.stroke === 'string' ? config.stroke : null
    if (!isInk(payload) || !config || !stroke) return payload
    if (!strokes.has(stroke)) strokes.set(stroke, randomId('k'))
    return { ...payload, config: { ...config, stroke: strokes.get(stroke)! } }
  }
  // own data of a Block copied onto the same canvas is cloned (D05); the planner then makes the copy own its clone
  const sameCanvas = clip.workspaceId === store.session.workspaceId && clip.surfaceId === target.surfaceId
  const cloned = new Map<string, string>()
  const ownData = (payload: Record<string, Json>): string | null => {
    if (!sameCanvas || payload.data_ownership === 'shared') return null
    const id = (payload.source_ref as { entity_id?: string } | undefined)?.entity_id
    const source = id ? store.outline.get(id) : undefined
    if (!source || source.deleted || !source.parent_id || !store.outline.ancestors(source.entity_id).includes('canvas-content')) return null
    if (cloned.has(source.entity_id)) return cloned.get(source.entity_id) ?? null
    const copy = randomId('d')
    operations.push({ op: 'entity.clone', entity_id: source.entity_id, new_entity_id: copy, parent_id: source.parent_id, order_key: store.core.order_key_between(store.outline.childrenOf(source.parent_id).at(-1)?.order_key, undefined), ...(source.name ? { name: `${source.name} ${clip.pastes + 2}` } : {}) })
    cloned.set(source.entity_id, copy)
    return copy
  }
  /** `origin`: the parent's world position after the paste (lines are placed from their world ends). */
  const create = (item: ClipItem, parentId: string, orderKey: string, placement: StoredPlacement | null, origin: Point, top = false) => {
    const id = fresh.get(item.id) ?? randomId('c')
    if (item.ends) {
      const rebind = (end: Json | undefined): Json => {
        const b = end as { entity_id?: string; anchor?: Json } | null | undefined
        const copy = b?.entity_id ? fresh.get(b.entity_id) : undefined
        return copy && b?.anchor ? { entity_id: copy, anchor: b.anchor } : null
      }
      const { rect, flip } = boxOf({ x: item.ends[0].x + dx, y: item.ends[0].y + dy }, { x: item.ends[1].x + dx, y: item.ends[1].y + dy })
      const { flip: _flip, ...rest } = placed?.payload(item) ?? item.payload
      void _flip
      const payload: Record<string, Json> = { ...rest, start: rebind(item.payload.start), end: rebind(item.payload.end), ...(flip.h || flip.v ? { flip: { ...(flip.h ? { h: true } : {}), ...(flip.v ? { v: true } : {}) } } : {}) }
      lines.push({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: parentId, order_key: orderKey, placement: { x: rect.x - origin.x, y: rect.y - origin.y, w: rect.w, h: rect.h }, payload })
      return id
    }
    const own = item.isGroup ? null : ownData(item.payload)
    // a slot is a role among siblings (R22): kept inside a copied parent (a new namespace), dropped by the copy itself
    const settings = placed?.payload(item) ?? item.payload
    const { slot: _slot, ...base } = settings
    void _slot
    const kept = top ? base : settings
    const payload = own ? { ...kept, source_ref: { ...(kept.source_ref as Record<string, Json>), entity_id: own } } : freshInk(kept)
    operations.push({ op: 'entity.create', entity_id: id, type_id: item.isGroup ? 'buckyos.container' : 'buckyos.cell', parent_id: parentId, order_key: orderKey, ...(placement ? { placement } : {}), payload })
    const here = placement ? { x: origin.x + (num(placement.x) ?? 0), y: origin.y + (num(placement.y) ?? 0) } : origin
    let childKey: string | undefined
    for (const child of item.children) {
      childKey = store.core.order_key_between(childKey, undefined)
      create(child, id, childKey, child.placement, here)
    }
    return id
  }
  const seed = randomId('s')
  clip.items.forEach((item, index) => {
    const d = destination(item, index, item.stored)
    // a composite instance whose source is still here: the core copies it (Q17), sharing its definition
    const source = store.outline.get(item.id)
    if (item.isGroup && item.kind === 'composite' && clip.workspaceId === store.session.workspaceId && source && !source.deleted) {
      operations.push({ op: 'tree.clone', source_id: item.id, parent_id: d.parent, order_key: d.key, id_seed: seed, ...(d.placement ? { placement: d.placement } : {}), ...(slots.length > 0 ? { slot: slots[index] } : {}) })
      newIds.push(store.core.clone_id(seed, item.id))
      return
    }
    const id = create(item, d.parent, d.key, d.placement, { x: 0, y: 0 }, true)
    if (slots.length > 0) {
      const op = operations.find((o) => o.op === 'entity.create' && o.entity_id === id)
      if (op) op.payload = { ...(op.payload as Record<string, Json>), slot: slots[index] }
    }
    newIds.push(id)
  })
  // lines after every object they may be bound to (§7: a binding needs its target to exist)
  operations.push(...lines)
  const copies = new Set(fresh.values())
  const ids = new Map([...fresh, ...cloned, ...clip.items.flatMap((item, i): [string, string][] => (fresh.get(item.id) === newIds[i] ? [] : clonedIds(store, seed, item)))])
  for (const op of operations) {
    if (op.op === 'entity.create' && op.payload) op.payload = followCopies(op.payload as Record<string, Json>, ids)
    const payload = op.payload as { view?: {type:string}; config?: {source?:{cell_id:string}}; bindings?: {directory?:{entity_id:string}} } | undefined
    if (payload?.view?.type !== 'photo_wall') continue
    const source = payload.config?.source?.cell_id
    const dir = payload.bindings?.directory?.entity_id
    const cell = source && (fresh.get(source) ?? (copies.has(source) ? source : undefined))
    if (cell && dir) {
      op.payload = { ...payload, config: { ...payload.config, source: {cell_id:cell} },
        bindings:{ ...payload.bindings,directory:{entity_id:cloned.get(dir) ?? dir} } }
    }
  }
  return { operations, newIds, label: aiwsT('aiworkspace.canvas.clipboard.pasteLabel', { count: newIds.length }) }
}
