/* A tree table in the table editor (树形表格 TODO H4–H6): the rows of a tree view as nodes, where a row goes when it is
 * indented, outdented, dropped or moved, and the operations of each edit — one Commit, every cell expected at the
 * version it was read with. Places and order keys are the websdk's arithmetic (aiws_tree); where a row goes is read
 * off the view (what the person sees), the keys off the whole table. */

import { canPlaceUnder, isOrderKey, liftChildrenOps, orderKeyAt, outdentPlace, outlineText, recordRef, recordRefId, resolveRelDate, setValuesOps, subtreeOf, topmostOf, treeMoveOps, treeOf, type TreeDecl, type TreeNode, type TreePlace } from 'buckyos'
import type { OutlineNode } from '@controls/outline'
import { aiwsT } from '../../i18n'
import type { WorkspaceSession } from '../../api/session'
import type { FieldDef, Json, Operation, QueryRow, RowOrder } from '../../api/types'
import type { AiwsCore } from '../../api/wasm'
import { insertRecordOp } from './insert'
import { placeRow } from './rowOrder'

export type RowNode = TreeNode<QueryRow>

export interface TablePartition { op: 'cmp'; field_id: string; operator: 'eq'; value: string | number | boolean }

export function tablePartition(config?: Record<string, Json>): TablePartition | null | undefined {
  const field_id = config?.partition_field
  if (!field_id) return undefined
  const defaults = config?.create_defaults
  if (typeof field_id !== 'string' || !defaults || typeof defaults !== 'object' || Array.isArray(defaults)) return null
  const value = defaults[field_id]
  if (!(typeof value === 'string' && value || typeof value === 'number' || typeof value === 'boolean')) return null
  return { op: 'cmp', field_id, operator: 'eq', value }
}

/** How far a level is indented, and the room of the fold arrow before a title (px). */
export const TREE_INDENT = 18
export const TREE_ARROW = 20
/** A pasted list makes at most so many records at once. */
export const PASTE_LIMIT = 500

/** Where a dragged row is let go: on a row (its last sub-item), or between two rows at a level. */
export type TreeDrop = { kind: 'child'; id: string } | { kind: 'between'; above: string | null; depth: number; anchor?: string }
type Place = TreePlace & { dateFrom?: string }

/** The rows of a tree view as nodes: the parent of each is the nearest row above it one level up. */
export function viewNodes(rows: readonly QueryRow[]): RowNode[] {
  const path: (QueryRow | undefined)[] = []
  return rows.map((row) => {
    const depth = row.tree?.depth ?? 0
    path.length = depth
    path[depth] = row
    return { row, depth, hasChildren: Boolean(row.tree?.has_children), context: Boolean(row.tree?.context), parent: depth > 0 ? path[depth - 1] ?? null : null }
  })
}

/** A move needs the entire subtree, including folded rows, later pages and rows omitted by a filter.
 * Guard the read against a concurrent insertion or reparenting that cell-level revisions alone would miss. */
export async function readTreeSnapshot(session: WorkspaceSession, sourceId: string, partition?: TablePartition) {
  const rows: QueryRow[] = []
  let cursor: string | undefined
  let rev: number | undefined
  for (let pages = 0; pages < 100; pages++) {
    const page = await session.query({ source_id: sourceId, tree: false, filter: partition, limit: 1000, consistency: 'best_effort', ...(cursor ? { cursor } : {}) })
    rev ??= page.content_rev
    if (page.content_rev !== rev || (partition && page.rows.some(row => row.values[partition.field_id] !== partition.value))) break
    rows.push(...page.rows)
    if (!page.next_cursor) {
      if (rows.length !== page.total) break
      return { rows, preconditions: [{ target: { entity_id: sourceId }, expect: { rev } }] }
    }
    if (page.rows.length === 0) break
    cursor = page.next_cursor
  }
  throw new Error(aiwsT('aiworkspace.datasource.contacts.changed'))
}

/** Every record of a table, flat, in the table's own order. */
export async function readAllRows(session: WorkspaceSession, sourceId: string): Promise<QueryRow[]> {
  return (await readTreeSnapshot(session, sourceId)).rows
}

/** What an edit of the tree works on. */
export interface TreeEdit {
  partition?: TablePartition
  sourceId: string
  decl: TreeDecl
  /** Explicitly configured date inherited from the root, independent of any time-of-day fields. */
  dateField?: string
  dateBase?: string | null
  preconditions?: unknown[]
  /** The whole table as its tree (every sibling, the versions as read now). */
  nodes: RowNode[]
  /** The view's loaded rows in the order shown. */
  view: readonly QueryRow[]
  core: AiwsCore
  /** The view's manual order, kept when the table declares no order field and the view may be ordered by hand. */
  rowOrder?: RowOrder
  ordersRows: boolean
}

export function treeNodes(rows: readonly QueryRow[], decl: TreeDecl, sourceId: string, rowOrder?: RowOrder): RowNode[] {
  return treeOf(rows, decl, { tableId: sourceId, ...(!decl.order_field && rowOrder ? { rowOrder } : {}) })
}

export interface TreeChange {
  operations: Operation[]
  /** The rows that got a new parent or place. */
  moved: string[]
  /** The rows the moved ones are under now: unfolded, so what moved stays in sight. */
  parents: string[]
  /** The view's manual order with the moved rows placed (no order field), when it changed. */
  rowOrder?: RowOrder
}

/** The topmost of `ids` (the rest follows its ancestor), in the order the view shows them. */
function topmost(edit: TreeEdit, ids: Iterable<string>): QueryRow[] {
  const at = new Map(edit.view.map((row, i) => [row.record_id, i]))
  return topmostOf(edit.nodes, ids).map((n) => n.row).sort((a, b) => (at.get(a.record_id) ?? 1e9) - (at.get(b.record_id) ?? 1e9))
}

const siblingsOf = (nodes: readonly RowNode[], parent: string | null) => nodes.filter((n) => (n.parent?.record_id ?? null) === parent)

type Position = Pick<TreeEdit, 'sourceId' | 'decl' | 'nodes' | 'dateField' | 'dateBase' | 'partition'>

function checkPosition(edit: Position, ...ids: (string | null | undefined)[]) {
  if (edit.partition && ids.some(id => id && !edit.nodes.some(node => node.row.record_id === id))) {
    throw new Error(aiwsT('aiworkspace.datasource.contacts.changed'))
  }
}

function dateOf(nodes: readonly RowNode[], field: string, id: string) {
  const value = nodes.find(n => n.row.record_id === id)?.row.values[field]
  return typeof value === 'string' ? value : null
}

/** Root keys need only be comparable within a single day. Never use the next day's first key as an upper bound. */
function atDate(edit: Position, parent: string | null, day: string | null) {
  const field = edit.dateField
  if (!field || parent) return edit.nodes
  const base = edit.dateBase ? { date: edit.dateBase } : null
  const resolve = (raw: Json | undefined) => typeof raw === 'string' && base ? resolveRelDate(raw, { base }) ?? raw : raw ?? null
  const target = resolve(day)
  return edit.nodes.filter(n => n.parent || resolve(n.row.values[field]) === target)
}

function setDates(sourceId: string, rows: QueryRow[], field: string, day: string | null): Operation[] {
  const values = rows.filter(row => (row.values[field] ?? null) !== day).map(row => ({
    record_id: row.record_id, field_id: field, expect: { rev: row.revs[field] ?? 0 }, ...(day === null ? {} : { value: day }),
  }))
  return values.length ? [{ op: day === null ? 'table.unset_values' : 'table.set_values', source_id: sourceId, values }] : []
}

/** Added in the same Commit as a cell write. A change to a child's own day puts it at the top level of that
 * day. A new parent supplies the day. The editor itself keeps the original cell's type and revision checks. */
export function datedCellOps(edit: Position & { dateField: string }, id: string, field: string, value: Json): Operation[] {
  const { nodes, decl, dateField, sourceId } = edit
  const subtree = subtreeOf(nodes, id)
  const row = subtree[0]?.row
  if (!row) throw new Error(aiwsT('aiworkspace.datasource.contacts.changed'))
  const changedDate = field === dateField
  const parent = changedDate ? null : recordRefId(value, sourceId)
  checkPosition(edit, parent)
  const day = changedDate ? (typeof value === 'string' ? value : null) : dateOf(nodes, dateField, parent ?? id)
  if (changedDate && day === (row.values[field] ?? null)) return []
  const changes: Record<string, Json> = {}
  if (changedDate && subtree[0].parent) changes[decl.parent_field] = null
  const key = orderKeyAt(atDate(edit, parent, day), decl, { parent }, [id])
  if (key && decl.order_field) changes[decl.order_field] = key
  return [
    ...setValuesOps(sourceId, row, changes) as Operation[],
    ...setDates(sourceId, subtree.slice(changedDate ? 1 : 0).map(n => n.row), dateField, day),
  ]
}

/** A root created without an anchor appends to its day. Read the parent again at submission, since a form
 * may have been open while it moved. 'Save and add another' must not reuse the same sibling key twice. */
export function orderedInsert(edit: Position, draft: Record<string, Json>) {
  const { nodes, decl, dateField, sourceId } = edit
  const parent = recordRefId(draft[decl.parent_field], sourceId)
  checkPosition(edit, parent)
  const day = !dateField ? null : parent ? dateOf(nodes, dateField, parent) : (typeof draft[dateField] === 'string' ? draft[dateField] : null)
  const values = { ...draft }
  if (edit.partition) values[edit.partition.field_id] = edit.partition.value
  if (parent && dateField) {
    if (day === null) delete values[dateField]
    else values[dateField] = day
  }
  const order = decl.order_field
  if (order) {
    const local = atDate(edit, parent, day)
    const duplicate = siblingsOf(local, parent).find(n => n.row.values[order] === values[order])
    if (!isOrderKey(values[order]) || duplicate) {
      const key = orderKeyAt(local, decl, { parent, after: isOrderKey(values[order]) ? duplicate?.row.record_id : undefined })
      if (key) values[order] = key
    }
  }
  return values
}

function place(edit: TreeEdit, change: TreeChange, rows: QueryRow[], at: Place) {
  if (rows.length === 0) return
  checkPosition(edit, at.parent, at.after, at.dateFrom)
  const field = edit.dateField
  const dateSource = at.parent ?? at.dateFrom ?? at.after
  const day = field && dateSource ? dateOf(edit.nodes, field, dateSource) : null
  const local = field && dateSource ? atDate(edit, at.parent, day) : edit.nodes
  const target = at.after && !local.some(n => n.row.record_id === at.after) ? { ...at, after: null } : at
  change.operations.push(...(treeMoveOps(edit.sourceId, local, edit.decl, rows, target) as Operation[]))
  if (field && dateSource) {
    const moved = rows.flatMap(row => subtreeOf(edit.nodes, row.record_id).map(n => n.row))
    change.operations.push(...setDates(edit.sourceId, moved, field, day))
  }
  change.moved.push(...rows.map((row) => row.record_id))
  if (at.parent) change.parents.push(at.parent)
  if (edit.decl.order_field || !edit.ordersRows) return
  // no order field: the view's own order puts them among the siblings there
  const moving = new Set(rows.map((row) => row.record_id))
  const siblings = siblingsOf(edit.nodes, at.parent).filter((n) => !moving.has(n.row.record_id))
  let anchor = at.after === null ? siblings[0]?.row : at.after === undefined ? siblings.at(-1)?.row : siblings.find((n) => n.row.record_id === at.after)?.row
  if (!anchor) return
  let side: 'before' | 'after' = at.after === null ? 'before' : 'after'
  let order = change.rowOrder ?? edit.rowOrder
  for (const row of rows) {
    order = placeRow(edit.core, order, row.record_id, anchor, side)
    anchor = row
    side = 'after'
  }
  change.rowOrder = order
}

const empty = (): TreeChange => ({ operations: [], moved: [], parents: [] })

/** Indent: each becomes the last sub-item of the row above it at its level (one that is not moving too). */
export function indentChange(edit: TreeEdit, ids: Iterable<string>): TreeChange {
  const change = empty()
  const rows = topmost(edit, ids)
  const moving = new Set(rows.map((row) => row.record_id))
  const shown = viewNodes(edit.view)
  const groups = new Map<string, QueryRow[]>()
  for (const row of rows) {
    const i = shown.findIndex((n) => n.row.record_id === row.record_id)
    if (i < 0) continue
    let parent: string | null = null
    for (let k = i - 1; k >= 0 && shown[k].depth >= shown[i].depth; k--) {
      if (shown[k].depth === shown[i].depth && !moving.has(shown[k].row.record_id)) { parent = shown[k].row.record_id; break }
    }
    if (!parent || !canPlaceUnder(edit.nodes, row.record_id, parent)) continue
    groups.set(parent, [...(groups.get(parent) ?? []), row])
  }
  for (const [parent, group] of groups) place(edit, change, group, { parent })
  return change
}

/** Outdent: each becomes the next sibling of its parent; the siblings after it stay where they are. */
export function outdentChange(edit: TreeEdit, ids: Iterable<string>): TreeChange {
  const change = empty()
  const groups = new Map<string, { at: TreePlace; rows: QueryRow[] }>()
  for (const row of topmost(edit, ids)) {
    const at = outdentPlace(edit.nodes, row.record_id)
    if (!at || typeof at.after !== 'string') continue
    const group = groups.get(at.after) ?? { at, rows: [] }
    group.rows.push(row)
    groups.set(at.after, group)
  }
  for (const group of groups.values()) place(edit, change, group.rows, group.at)
  return change
}

/** Move to a place: under `at.parent`, after the sibling `at.after` (null: first; absent: last). Rows that cannot go
 * there (under themselves, too deep) stay. */
export function moveChange(edit: TreeEdit, ids: Iterable<string>, at: Place): TreeChange {
  const change = empty()
  const rows = topmost(edit, ids).filter((row) => canPlaceUnder(edit.nodes, row.record_id, at.parent))
  const moving = new Set(rows.map((row) => row.record_id))
  let after = at.after
  if (typeof after === 'string' && moving.has(after)) {
    // the place is after a row that moves too: after the sibling before it that stays
    const siblings = siblingsOf(edit.nodes, at.parent)
    let k = siblings.findIndex((n) => n.row.record_id === after) - 1
    while (k >= 0 && moving.has(siblings[k].row.record_id)) k -= 1
    after = k >= 0 ? siblings[k].row.record_id : null
  }
  place(edit, change, rows, { ...at, after })
  return change
}

/** The place a drop names, read off the view: on a row, or between two rows at a level. */
export function dropPlace(view: readonly QueryRow[], drop: TreeDrop): Place | null {
  if (drop.kind === 'child') return { parent: drop.id }
  if (drop.above === null) return { parent: null, after: null, dateFrom: drop.anchor }
  const shown = viewNodes(view)
  let node = shown.find((n) => n.row.record_id === drop.above)
  if (!node) return null
  if (drop.depth > node.depth) return { parent: node.row.record_id, after: null }
  // the row above, or the ancestor of it at that level: the dropped rows follow it
  while (node.depth > drop.depth && node.parent) {
    const parent: QueryRow = node.parent
    const up = shown.find((n) => n.row === parent)
    if (!up) break
    node = up
  }
  return { parent: node.parent?.record_id ?? null, after: node.row.record_id, dateFrom: drop.anchor }
}

/** The levels a drop between `above` and `below` may take: from the row below (it stays a sibling or sub-item of what
 * is dropped before it) to one under the row above. */
export function dropDepths(above: QueryRow | undefined, below: QueryRow | undefined): { min: number; max: number } {
  const max = above ? (above.tree?.depth ?? 0) + 1 : 0
  return { min: Math.min(max, below?.tree?.depth ?? 0), max }
}

/** The values a new sub-item of `parentId` starts with: its parent and, with an order field, the key of the last place. */
export function childValues(edit: Position, parentId: string): Record<string, Json> {
  checkPosition(edit, parentId)
  const key = orderKeyAt(edit.nodes, edit.decl, { parent: parentId })
  return { [edit.decl.parent_field]: recordRef(edit.sourceId, parentId) as unknown as Json,
    ...(edit.dateField ? { [edit.dateField]: dateOf(edit.nodes, edit.dateField, parentId) } : {}),
    ...(key && edit.decl.order_field ? { [edit.decl.order_field]: key } : {}) }
}

/** The values a new record next to `anchorId` starts with: the same parent, and the key of the place before or after
 * it among its siblings. */
export function siblingValues(edit: Position, anchorId: string, side: 'before' | 'after'): Record<string, Json> {
  checkPosition(edit, anchorId)
  const node = edit.nodes.find((n) => n.row.record_id === anchorId)
  if (!node) return {}
  const parent = node.parent?.record_id ?? null
  const day = edit.dateField ? dateOf(edit.nodes, edit.dateField, parent ?? anchorId) : null
  const local = atDate(edit, parent, day)
  const siblings = siblingsOf(local, parent)
  const at = siblings.indexOf(node)
  const key = orderKeyAt(local, edit.decl, { parent, after: side === 'after' ? anchorId : at > 0 ? siblings[at - 1].row.record_id : null })
  return { ...(parent ? { [edit.decl.parent_field]: recordRef(edit.sourceId, parent) as unknown as Json } : {}),
    ...(edit.dateField ? { [edit.dateField]: day } : {}),
    ...(key && edit.decl.order_field ? { [edit.decl.order_field]: key } : {}) }
}

export interface DeletePlan {
  /** The chosen records with no chosen ancestor. */
  top: QueryRow[]
  /** They and everything under them. */
  all: QueryRow[]
  /** How many of `all` were not chosen themselves: the sub-items that go along. */
  extra: number
}

export function deletePlan(nodes: readonly RowNode[], ids: readonly string[]): DeletePlan {
  const chosen = new Set(ids)
  const top = topmostOf(nodes, ids).map((n) => n.row)
  const all = top.flatMap((row) => subtreeOf(nodes, row.record_id).map((n) => n.row))
  return { top, all, extra: all.filter((row) => !chosen.has(row.record_id)).length }
}

export function deleteOp(sourceId: string, rows: readonly QueryRow[]): Operation {
  return { op: 'table.delete_records', source_id: sourceId, records: rows.map((row) => ({ record_id: row.record_id, expect: { rev: row.rev } })) }
}

/** "Only this one": its sub-items move up one level into its place, then it is deleted. */
export function deleteOnlyOps(edit: Position, row: QueryRow): Operation[] {
  const day = edit.dateField ? dateOf(edit.nodes, edit.dateField, row.record_id) : null
  const local = atDate(edit, recordRefId(row.values[edit.decl.parent_field]), day)
  return [...(liftChildrenOps(edit.sourceId, local, edit.decl, row.record_id) as Operation[]), deleteOp(edit.sourceId, [row])]
}

/** Rows of a tree view as an indented list of their titles (what copying them puts on the clipboard as text). */
export function rowsOutline(rows: readonly QueryRow[], title: (row: QueryRow) => string): string {
  return outlineText(viewNodes(rows), title)
}

/** How many items an outline has. */
export function outlineSize(nodes: readonly OutlineNode[]): number {
  return nodes.reduce((sum, node) => sum + 1 + outlineSize(node.children), 0)
}

/** An indented list as records at `at`, level by level: one insert, parents before their sub-items. */
export function outlineOps(edit: TreeEdit, fields: readonly FieldDef[], titleField: FieldDef, outline: readonly OutlineNode[], at: TreePlace, newId: () => string): { operation: Operation; ids: string[] } | null {
  const { decl, sourceId, core } = edit
  checkPosition(edit, at.parent, at.after)
  const from = at.parent ?? at.after
  const day = edit.dateField && from ? dateOf(edit.nodes, edit.dateField, from) : null
  const local = atDate(edit, at.parent, day)
  const records: { record_id: string; values: Record<string, Json> }[] = []
  const revs: Record<string, number> = {}
  const add = (node: OutlineNode, parent: string | null, key: string | null) => {
    const id = newId()
    const op = insertRecordOp(sourceId, fields, id, {
      [titleField.field_id]: node.text,
      ...(edit.partition ? { [edit.partition.field_id]: edit.partition.value } : {}),
      ...(day && edit.dateField ? { [edit.dateField]: day } : {}),
      ...(parent ? { [decl.parent_field]: recordRef(sourceId, parent) as unknown as Json } : {}),
      ...(key && decl.order_field ? { [decl.order_field]: key } : {}),
    }) as unknown as { field_type_revs: Record<string, number>; records: typeof records }
    Object.assign(revs, op.field_type_revs)
    records.push(...op.records)
    let last: string | undefined
    for (const child of node.children) {
      last = decl.order_field ? core.order_key_between(last, undefined) : undefined
      add(child, id, last ?? null)
    }
    return id
  }
  // the first goes to the place, the rest right after it, before the sibling that follows there
  const siblings = siblingsOf(local, at.parent)
  const index = at.after === null ? 0 : at.after === undefined ? siblings.length : siblings.findIndex((n) => n.row.record_id === at.after) + 1 || siblings.length
  const keyOf = (n: RowNode | undefined) => { const k = decl.order_field ? n?.row.values[decl.order_field] : undefined; return typeof k === 'string' && k ? k : undefined }
  let lo = decl.order_field ? orderKeyAt(local, decl, at) : null
  let hi: string | undefined
  for (let k = index; k < siblings.length && hi === undefined; k++) hi = keyOf(siblings[k])
  const ids: string[] = []
  for (const node of outline) {
    ids.push(add(node, at.parent, lo))
    if (lo !== null) lo = core.order_key_between(lo, hi !== undefined && hi > lo ? hi : undefined)
  }
  if (records.length === 0) return null
  return { operation: { op: 'table.insert_records', source_id: sourceId, field_type_revs: revs, records }, ids }
}
