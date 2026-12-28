/* The official to-do control's model (控件机制 TODO §0.2, G2–G8; 待办与日历 TODO T1–T4): its kind, its view (list or
 * board, hidden completed items, folded columns and folded parents — the instance's default and each person's own, G6),
 * the tree its list shows (subtasks under their parent), what the templates read of an item (the control's contract:
 * `TODO_ITEM_SCOPE`) and the item sizes the layouts use. */

import { parseMarkdownOutline, type OutlineNode } from '@controls/outline'
import { personStackWidth, type Rect } from '@controls/projection'
import { CARD_TEMPLATE, LIST_TEMPLATE } from '@controls/schedule'
import {
  canPlaceUnder, isOrderKey, isRelative, newRecordId, orderKeysBetween, recordRef, subtreeOf, TODO_DONE, todoDueDate, todoItem, todoOverdue, treeOf,
  type TodoItem, type TreeDecl, type TreeNode, type TreePlace,
} from 'buckyos'
import type { Json, Operation, QueryRow, TableBase } from '../../../api/types'
import { FOLD_SVG, type StatusScope } from '../../statusLook'

export { CARD_TEMPLATE, LIST_TEMPLATE }

export const TODO_KIND = 'todo'
/** The binding naming the to-do table. */
export const ITEMS_BINDING = 'items'

export interface TodoView extends Record<string, Json | undefined> {
  mode: 'list' | 'board'
  hide_done: boolean
  /** Folded board columns (status option ids). */
  collapsed: string[]
  /** Folded parents (record ids): their subtasks are not listed. */
  folded: string[]
  /** Only what is assigned to the reader. */
  mine: boolean
}

export const TODO_VIEW_DEFAULTS: TodoView = { mode: 'list', hide_done: false, collapsed: [], folded: [], mine: false }
export const TODO_VIEW_KEYS = ['mode', 'hide_done', 'collapsed', 'folded', 'mine'] as const

export const LIST_ROW_H = 38
export const LIST_GAP = 2
/** How far a subtask's row starts right of its parent's (the contract's `layouts.list.indent`). */
export const LIST_INDENT = 20
/** The room before the rows for the fold arrows, once any item has subtasks. */
export const FOLD_GUTTER = 18
export const CARD_GAP = 8
export const COLUMN_W = 260
export const COLUMN_COLLAPSED_W = 44
export const COLUMN_HEADER = 40
export const COLUMN_GAP = 12

export type Priority = 'low' | 'normal' | 'high' | 'urgent'
export const PRIORITY_COLOR: Record<Priority, string> = { low: 'muted', normal: 'accent', high: 'warning', urgent: 'danger' }

export type TodoNode = TreeNode<TodoItem>

/** A table without a tree declaration is listed flat: no record has a parent, the order field still sorts. */
const FLAT: TreeDecl = { parent_field: '~', order_field: 'order' }

/** The to-dos as the list shows them: subtasks under their parent, siblings by `order` (T1). `matched`: the ones a
 * filter keeps — their ancestors stay as dimmed context. */
export function todoTree(items: readonly TodoItem[], tree: TreeDecl | null, tableId: string, matched?: (item: TodoItem) => boolean): TodoNode[] {
  return treeOf(items, tree ?? FLAT, { tableId, ...(matched ? { matched } : {}) })
}

/** The declaration moves are written with: the table's own, or the one a flat table has (only `order` is written). */
export const treeDeclOrFlat = (tree: TreeDecl | null): TreeDecl => tree ?? FLAT

/** The list's two sections: a top-level item goes to "completed" with everything under it once all of it is closed; a
 * closed subtask stays under its open parent. */
export function sectionsOf(nodes: readonly TodoNode[]): { open: TodoNode[]; closed: TodoNode[] } {
  const open: TodoNode[] = []
  const closed: TodoNode[] = []
  for (let i = 0; i < nodes.length;) {
    let end = i + 1
    while (end < nodes.length && nodes[end].depth > nodes[i].depth) end++
    const sub = nodes.slice(i, end)
    ;(sub.every((n) => n.row.closed) ? closed : open).push(...sub)
    i = end
  }
  return { open, closed }
}

/** The rows shown: what is under a folded parent is left out. */
export function unfolded(nodes: readonly TodoNode[], folded: ReadonlySet<string>): TodoNode[] {
  const out: TodoNode[] = []
  let hideBelow = -1
  for (const n of nodes) {
    if (hideBelow >= 0 && n.depth > hideBelow) continue
    hideBelow = -1
    out.push(n)
    if (n.hasChildren && folded.has(n.row.record_id)) hideBelow = n.depth
  }
  return out
}

/** Where a dragged row would land in the list. */
export interface ListDrop {
  place: TreePlace
  /** The level the insertion line is drawn at; the row it lands in (its last subtask) instead of a line. */
  depth: number
  into: string | null
  lineY: number
}

/** The drop of rows dragged over the list (T1: "拖动时左右移动决定层级"): `rows` are the visible rows of the section
 * without the dragged ones, `y` the pointer, `left` where the dragged row's left edge is now (the level), `levels`
 * whether the table has subtasks. The middle of a row takes the drop as that item's last subtask. Null: not allowed
 * there (under itself, too deep). */
export function listDropAt(rows: readonly TodoNode[], rects: ReadonlyMap<string, Rect>, all: readonly TodoNode[], moving: readonly string[], y: number, left: number, opts: { levels: boolean; gutter: number; emptyY: number }): ListDrop | null {
  const allowed = (parent: string | null) => moving.every((m) => canPlaceUnder(all, m, parent))
  let index = rows.length
  for (let i = 0; i < rows.length; i++) {
    const r = rects.get(rows[i].row.record_id)
    if (!r) continue
    if (opts.levels && y >= r.y + r.h * 0.3 && y <= r.y + r.h * 0.7) {
      const id = rows[i].row.record_id
      return allowed(id) ? { place: { parent: id }, depth: rows[i].depth + 1, into: id, lineY: r.y } : null
    }
    if (y < r.y + r.h / 2) { index = i; break }
  }
  const prev = index > 0 ? rows[index - 1] : null
  const next = index < rows.length ? rows[index] : null
  const min = next ? next.depth : 0
  const max = prev ? prev.depth + 1 : 0
  const wanted = opts.levels ? Math.round((left - opts.gutter) / LIST_INDENT) : 0
  const depth = Math.max(min, Math.min(max, wanted))
  const by = new Map(all.map((n) => [n.row.record_id, n]))
  let place: TreePlace
  if (!prev) place = { parent: null, after: null }
  else if (depth > prev.depth) place = { parent: prev.row.record_id, ...(next && next.depth === depth ? { after: null } : {}) }
  else {
    // the ancestor of the row above at this level is the sibling it follows
    let at: TodoNode | undefined = prev
    while (at && at.depth > depth) at = at.parent ? by.get(at.parent.record_id) : undefined
    if (!at) return null
    place = { parent: at.parent?.record_id ?? null, after: at.row.record_id }
  }
  if (!allowed(place.parent)) return null
  const edge = next ? rects.get(next.row.record_id) : prev ? rects.get(prev.row.record_id) : undefined
  const lineY = next && edge ? edge.y - 1 : prev && edge ? edge.y + edge.h + 1 : opts.emptyY
  return { place, depth, into: null, lineY }
}

/** What `table.set_values` / `table.unset_values` operations change, per record: shown at once while the Commit travels. */
export function overlayOf(ops: readonly Operation[]): Record<string, Record<string, Json | undefined>> {
  const out: Record<string, Record<string, Json | undefined>> = {}
  for (const op of ops as unknown as { op: string; values?: { record_id: string; field_id: string; value?: Json }[] }[]) {
    if (op.op !== 'table.set_values' && op.op !== 'table.unset_values') continue
    for (const v of op.values ?? []) (out[v.record_id] ??= {})[v.field_id] = op.op === 'table.set_values' ? v.value : undefined
  }
  return out
}

/** Text pasted into quick add as an outline: a Markdown list, or plain lines whose indentation nests them. */
export function pastedOutline(text: string): OutlineNode[] {
  const lines = text.replace(/\r\n?/g, '\n').split('\n').filter((l) => l.trim())
  const marked = lines.some((l) => /^\s*(?:[-*+]|\d{1,9}[.)])\s+/.test(l))
  const source = marked ? lines : lines.map((l) => l.replace(/^(\s*)/, '$1- '))
  return parseMarkdownOutline(source.join('\n'))
}

export const outlineCount = (nodes: readonly OutlineNode[]): number => nodes.reduce((n, node) => n + 1 + outlineCount(node.children), 0)
export const outlineNested = (nodes: readonly OutlineNode[]): boolean => nodes.some((n) => n.children.length > 0)

/** The records of an outline added under `parent` (null: top level) after the keyed sibling `after`: each level's items
 * in order, children pointing at their parent. `flat`: the table has no subtasks — every line becomes a top-level item. */
export function outlineRecords(sourceId: string, outline: readonly OutlineNode[], opts: { parent: string | null; after: string | null; before?: string | null; status: string; flat?: boolean }): { record_id: string; values: Record<string, Json> }[] {
  const out: { record_id: string; values: Record<string, Json> }[] = []
  const add = (nodes: readonly OutlineNode[], parent: string | null, after: string | null, before: string | null) => {
    const keys = orderKeysBetween(after, before, nodes.length)
    nodes.forEach((node, i) => {
      const record_id = newRecordId('t')
      out.push({ record_id, values: { title: [...node.text].slice(0, 256).join(''), status: opts.status, order: keys[i], ...(parent ? { parent: recordRef(sourceId, parent) } : {}) } })
      if (node.children.length) add(node.children, record_id, null, null)
    })
  }
  if (opts.flat) {
    const lines: OutlineNode[] = []
    const walk = (nodes: readonly OutlineNode[]) => { for (const n of nodes) { lines.push({ text: n.text, children: [] }); walk(n.children) } }
    walk(outline)
    add(lines, null, opts.after, opts.before ?? null)
  } else add(outline, opts.parent, opts.after, opts.before ?? null)
  return out
}

/** The last order key among the children of `parent` (null: the top level), or null. */
export function lastOrderUnder(nodes: readonly TodoNode[], parent: string | null): string | null {
  let last: string | null = null
  for (const n of nodes) {
    if ((n.parent?.record_id ?? null) !== parent) continue
    const k = n.row.order
    if (isOrderKey(k) && (last === null || k > last)) last = k
  }
  return last
}

/** How many records a delete of these (each with what is under it) removes. */
export function subtreeRows(nodes: readonly TodoNode[], topmost: readonly TodoNode[]): TodoItem[] {
  return topmost.flatMap((n) => subtreeOf(nodes, n.row.record_id).map((s) => s.row))
}

export interface ScopeOptions {
  selected: boolean
  /** Today on the reader's calendar. */
  today: string
  statusLabel: string
  /** The first status (its label is not drawn on a row). */
  firstStatus: string
  look: StatusScope
  /** The table's base date as the reader has it (null: the table has none). */
  base: TableBase | null
  noted?: boolean
  /** A narrow place: a relative due date shows one of its two halves. */
  narrow?: boolean
  hasChildren?: boolean
  folded?: boolean
  /** Shown only as the ancestor of a matching item: dimmed. */
  context?: boolean
  /** A board card: the parent's title on it, the people at its bottom right. */
  card?: boolean
  parentTitle?: string | null
}

/** What a projected item's placeholders read (the contract's `TODO_ITEM_SCOPE`): the record's values as the control
 * shows them, and where the right-hand nodes of its row or card go. */
export function itemScope(item: TodoItem, opts: ScopeOptions): Record<string, unknown> {
  const reader = { base: opts.base }
  const dueDate = todoDueDate(item, reader)
  const overdue = todoOverdue(item, opts.today, reader)
  const dueToday = !item.closed && dueDate === opts.today
  const relative = item.due !== null && isRelative(item.due)
  const priority = typeof item.ext.priority === 'string' ? item.ext.priority as Priority : null
  const tags = Array.isArray(item.ext.tags) && item.ext.tags.length ? (item.ext.tags as string[]).join(' · ') : null
  const statusShown = item.status !== opts.firstStatus && !item.done
  // the row's right-hand nodes, from the right: due date, people, status
  const dueW = dueWidth(item, opts.narrow)
  const whoR = whoRight(item, opts.narrow)
  let right = whoR
  const whoW = personStackWidth(item.assignee.length, opts.card ? 20 : 22, 3)
  if (whoW) right += whoW + 6
  const statusR = right
  if (statusShown) right += Math.min(72, Math.ceil(textWidth(opts.statusLabel, 11))) + 6
  return {
    item: {
      id: item.record_id, title: item.title || null, due: item.due, done: item.done, closed: item.closed, status: item.status, status_label: opts.statusLabel,
      ...opts.look, ...(opts.context ? { title_color: 'muted' } : {}),
      status_shown: statusShown ? true : null,
      due_format: relative ? 'relative_day' : 'relative', due_short: opts.narrow ? true : null, base: opts.base,
      due_color: overdue ? 'danger' : dueToday ? 'accent' : 'muted',
      row_fill: opts.selected ? 'selected' : 'none', row_stroke: opts.selected ? 'selected-border' : 'none',
      card_stroke: opts.selected ? 'accent' : 'border',
      priority, priority_color: priority ? PRIORITY_COLOR[priority] : null,
      has_children: opts.hasChildren ? true : null, fold_svg: opts.folded ? FOLD_SVG.folded : FOLD_SVG.open,
      parent_title: opts.parentTitle || null,
      assignee: item.assignee.length ? item.assignee : null,
      tags, noted: opts.noted ? true : null,
      title_r: right + 4, status_r: statusR, who_r: whoR, who_w: whoW, due_w: dueW,
      check_y: opts.parentTitle ? 24 : 10, title_y: opts.parentTitle ? 23 : 9, tags_r: whoW ? whoW + 14 : 10,
    },
  }
}

/** The width a row keeps for its due date (a relative one shows the day and the date it computes to). */
export function dueWidth(item: TodoItem, narrow?: boolean): number {
  return item.due === null ? 0 : isRelative(item.due) && !narrow ? 132 : 88
}

/** How far from the row's right edge its people end (where "assign" appears on an unassigned row). */
export function whoRight(item: TodoItem, narrow?: boolean): number {
  const due = dueWidth(item, narrow)
  return 8 + (due ? due + 4 : 0)
}

/** `table.add_option` of a new status named `label`: before `done`, so completed stays the last. */
export function newStatusOp(sourceId: string, options: readonly { option_id: string }[], label: string, rev: number): Operation {
  const base = label.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 24) || 's'
  let id = /^[a-z0-9]/.test(base) ? base : `s${base}`
  const ids = new Set(options.map((o) => o.option_id))
  for (let n = 2; ids.has(id); n++) id = `${base}-${n}`
  const done = options.findIndex((o) => o.option_id === TODO_DONE)
  return { op: 'table.add_option', source_id: sourceId, field_id: 'status', option: { option_id: id, label }, index: done >= 0 ? done : options.length, expect: { rev } } as Operation
}

/** Rough text width (CJK about one em, Latin about half): enough to size a wrapping card without measuring the DOM. */
export function textWidth(text: string, size: number): number {
  let w = 0
  for (const ch of text) w += /[ᄀ-￿]/.test(ch) ? size : /[A-Z0-9mwMW]/.test(ch) ? size * 0.62 : size * 0.52
  return w
}

/** A card's height: the parent's title (a subtask), its title's lines, and the footer line when it has a due date,
 * tags or people. */
export function cardHeight(item: TodoItem, width: number, parentTitle?: string | null): number {
  const lines = Math.min(6, Math.max(1, Math.ceil(textWidth(item.title || ' ', 13) / Math.max(40, width - 46))))
  const footer = item.due || item.assignee.length || (Array.isArray(item.ext.tags) && item.ext.tags.length) ? 24 : 0
  return 10 + (parentTitle ? 14 : 0) + lines * 18 + footer + 8
}

export function itemsOf(rows: readonly QueryRow[]): TodoItem[] {
  return rows.map((r) => todoItem(r as never))
}

/** Today on the reader's calendar (`YYYY-MM-DD`). */
export function todayLocal(now = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`
}
