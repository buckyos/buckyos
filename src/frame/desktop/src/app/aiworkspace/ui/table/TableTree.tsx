/* eslint-disable react-refresh/only-export-components -- a tree table's edits in the table editor: the hook and its pieces */
/* A tree table's edits in the table editor (树形表格 TODO H5, H6): a sub-item, a level in or out, a drop, "move to…",
 * deleting a record with what is under it or alone, a pasted list, and the parent of a record as a path in its form.
 * Each is one undoable Commit read off the table as it is at that moment; what cannot be done is said in place, above
 * the rows. */

import { useMemo, useState, type ClipboardEvent as ReactClipboardEvent, type ReactNode } from 'react'
import { X } from 'lucide-react'
import { treeOf, treePath, type TreeDecl, type TreePlace } from 'buckyos'
import { parseMarkdownOutline } from '@controls/outline'
import { randomId } from '../../api/ids'
import { describeError } from '../../api/session'
import type { CommitOutcome, FieldDef, Json, QueryRow, RowOrder } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useRecords } from '../controls/data/records'
import type { TablePager } from '../tablePager'
import { formatValue } from '../values'
import { RecordPicker } from './recordRefs'
import { CardRelations, type RelationAction } from './RecordRelations'
import { relationsOf, unlinkTasks } from './relations'
import { rowOrderOp } from './rowOrder'
import type { CellRead } from './TableEditor'
import type { GridTree } from './TableGrid'
import { TableMenu, TablePop, usePop, type AnchorRect, type MenuItem } from './TablePop'
import {
  PASTE_LIMIT, childValues, deleteOnlyOps, deleteOp, deletePlan, dropPlace, indentChange, moveChange, outdentChange, outlineOps, outlineSize, readTreeSnapshot, siblingValues, treeNodes, viewNodes,
  type DeletePlan, type TreeChange, type TreeDrop, type TreeEdit,
} from './tree'

const accepted = (outcome: CommitOutcome) => outcome.status === 'accepted' || outcome.status === 'saved_locally'
/** The views whose tree is being edited: one edit at a time (a key pressed again meanwhile does nothing). */
const editing = new WeakSet<TablePager>()

/** Why a Commit did not happen, as the service said it. */
export function outcomeReason(outcome: CommitOutcome): string {
  if (outcome.status === 'rejected') return outcome.errors?.[0]?.detail ?? outcome.detail ?? outcome.code
  if (outcome.status === 'conflict') return outcome.conflicts[0]?.detail ?? outcome.code
  if (outcome.status === 'unknown' || outcome.status === 'storage_failed') return outcome.detail
  return ''
}

export interface TableTreeArgs {
  tableConfig?: Record<string, Json>
  cardActionsInMenu?: boolean
  rowActions?: (id: string) => MenuItem[]
  pager: TablePager
  cell: CellRead
  sourceId: string
  sourceMode: boolean
  /** The table's tree declaration; null: the table is no tree. */
  decl: TreeDecl | null
  /** The view shows its rows as a tree now. */
  shown: boolean
  fields: readonly FieldDef[] | undefined
  titleField: FieldDef | undefined
  rowOrder: RowOrder | undefined
  sorted: boolean
  canUpdate: boolean
  canAppend: boolean
  canDelete: boolean
  canEditView: boolean
  /** The record the editor is on: a pasted list goes after it. */
  currentId: string | null
  folded: (row: QueryRow) => boolean
  onFold: (row: QueryRow) => void
  /** Rows to unfold: what moved under them stays in sight. */
  onUnfold: (ids: readonly string[]) => void
  /** This person's own order of the table without a Block. */
  writeRowOrder: (order: RowOrder) => void
  /** A new record with these values to start with (the editor's own insert: its form when fields are required); why
   * it was not added, or null. */
  onInsertChild: (values: Record<string, Json>, parentId: string) => Promise<string | null>
  onStartSelect: (recordId: string) => void
  onDeleted: (ids: readonly string[]) => void
}

export interface TableTree {
  /** What the grid and the cards need of the tree; null when the view is not one. */
  grid: GridTree | null
  /** Ask, then delete: says what goes along and offers "only this one". For any view of a tree table. */
  askDelete: ((ids: string[], anchor: AnchorRect, done?: () => void) => void) | null
  /** A card's long press: the row's menu. */
  openMenu: (recordId: string, anchor: AnchorRect, withRelations?: boolean) => void
  moveTo: ((ids: string[], anchor: AnchorRect) => void) | null
  indent: ((ids: string[]) => void) | null
  outdent: ((ids: string[]) => void) | null
  /** Place a record under another (the record form's parent). */
  place: ((ids: string[], at: TreePlace) => void) | null
  /** The values a new record next to a row of the tree starts with: the same parent, the place before or after it. */
  siblingValues: (anchorId: string, side: 'before' | 'after') => Promise<Record<string, Json>>
  onPaste: (event: ReactClipboardEvent<HTMLElement>) => void
  /** Say something above the rows (why an edit of the table did not happen); null takes it away. */
  say: (text: string | null) => void
  /** What could not be done, said above the rows. */
  note: ReactNode
  overlays: ReactNode
}

export function useTableTree(a: TableTreeArgs): TableTree {
  const { t } = useAiwsText()
  const store = useStore()
  const { decl, sourceId, pager } = a
  const { tasks, notice } = relationsOf(a.tableConfig)
  const [note, setNote] = useState<string | null>(null)
  const [moving, setMoving] = useState<{ ids: string[]; anchor: AnchorRect } | null>(null)
  const [menu, setMenu] = useState<{ id: string; anchor: AnchorRect; action?: RelationAction; withRelations?: boolean } | null>(null)
  const [doomed, setDoomed] = useState<{ ids: string[]; anchor: AnchorRect; done?: () => void; edit: TreeEdit | null; plan: DeletePlan | null } | null>(null)
  const title = (row: QueryRow | undefined) => (a.titleField && row ? formatValue(a.titleField, row.values[a.titleField.field_id]) : '') || t('aiworkspace.table.record.untitled')

  /** The whole table as its tree, read now: every sibling and the versions an edit is expected at. */
  const readEdit = async (): Promise<TreeEdit | null> => {
    if (!decl) return null
    const partition = pager.partition
    const { rows, preconditions } = await readTreeSnapshot(store.session, sourceId, partition)
    return {
      sourceId, decl, partition, nodes: treeNodes(rows, decl, sourceId, a.rowOrder), view: pager.snapshot().rows, core: store.core, rowOrder: a.rowOrder,
      ...(tasks || notice || pager.datedTree || partition ? { preconditions } : {}),
      ...(pager.datedTree ? { dateField: pager.datedTree.dateField, dateBase: pager.datedTree.dateBase } : {}),
      ordersRows: !decl.order_field && !a.sorted && (a.sourceMode || a.canEditView),
    }
  }
  /** One edit of the tree: read, planned, committed. `nothing`: what to say when the plan changes nothing. */
  const run = async (label: string, plan: (edit: TreeEdit) => TreeChange | null, nothing: string | null) => {
    if (editing.has(pager)) return
    editing.add(pager)
    try {
      const edit = await readEdit()
      const change = edit ? plan(edit) : null
      if (!change || change.operations.length === 0) { setNote(nothing); return }
      if (notice && !window.confirm(notice)) return
      const operations = [...change.operations]
      if (change.rowOrder && !a.sourceMode) operations.push(rowOrderOp(a.cell, change.rowOrder))
      const outcome = await store.submit({ editId: `tree:${sourceId}:${randomId().slice(0, 6)}`, label, operations, preconditions: edit?.preconditions })
      if (!accepted(outcome)) { setNote(t('aiworkspace.table.tree.failed', { reason: outcomeReason(outcome) })); return }
      if (change.rowOrder && a.sourceMode) a.writeRowOrder(change.rowOrder)
      setNote(null)
      a.onUnfold(change.parents)
      pager.refresh()
    } catch (error) {
      setNote(t('aiworkspace.table.tree.failed', { reason: describeError(error) }))
    } finally {
      editing.delete(pager)
    }
  }
  const indent = (ids: string[]) => { void run(t('aiworkspace.table.tree.indentEdit'), (edit) => indentChange(edit, ids), t('aiworkspace.table.tree.noIndent')) }
  const outdent = (ids: string[]) => { void run(t('aiworkspace.table.tree.outdentEdit'), (edit) => outdentChange(edit, ids), t('aiworkspace.table.tree.noOutdent')) }
  const place = (ids: string[], at: TreePlace) => { void run(t('aiworkspace.table.tree.moveEdit'), (edit) => moveChange(edit, ids, at), t('aiworkspace.table.tree.cannotMove')) }
  const drop = (ids: string[], where: TreeDrop) => {
    void run(t('aiworkspace.table.tree.moveEdit'), (edit) => { const at = dropPlace(edit.view, where); return at ? moveChange(edit, ids, at) : null }, null)
  }
  const addChild = (parentId: string) => {
    if (notice && !window.confirm(notice)) return
    void readEdit().then((edit) => (edit ? a.onInsertChild(childValues(edit, parentId), parentId) : null))
      .then((reason) => setNote(reason ? t('aiworkspace.table.tree.failed', { reason }) : null), (error) => setNote(t('aiworkspace.table.tree.failed', { reason: describeError(error) })))
  }

  const askDelete = (ids: string[], anchor: AnchorRect, done?: () => void) => {
    setDoomed({ ids, anchor, done, edit: null, plan: null })
    void readEdit().then(
      (edit) => setDoomed((current) => (current?.ids === ids && edit ? { ...current, edit, plan: deletePlan(edit.nodes, ids) } : current)),
      (error) => { setDoomed(null); setNote(t('aiworkspace.table.tree.failed', { reason: describeError(error) })) },
    )
  }
  const runDelete = async (only: boolean) => {
    const asked = doomed
    setDoomed(null)
    if (!asked?.plan || !asked.edit || asked.plan.all.length === 0) return
    asked.done?.()
    const rows = only ? [asked.plan.top[0]] : asked.plan.all
    try {
      const ids = rows.map(row => row.record_id)
      const cleanup = tasks && await unlinkTasks(store.session, sourceId, new Set(ids), tasks)
      const operations = only ? deleteOnlyOps(asked.edit, asked.plan.top[0]) : [deleteOp(sourceId, asked.plan.all)]
      const outcome = await store.submit({
        editId: `records:${sourceId}:${randomId().slice(0, 6)}`, label: t('aiworkspace.table.selection.deleteEdit', { count: rows.length }),
        preconditions: cleanup ? [...asked.edit.preconditions ?? [], ...cleanup.preconditions] : asked.edit.preconditions,
        operations: cleanup ? [...cleanup.operations, ...operations] : operations,
      })
      if (accepted(outcome)) { setNote(null); a.onDeleted(ids) }
      else setNote(t('aiworkspace.table.tree.failed', { reason: outcomeReason(outcome) }))
    } catch (error) {
      setNote(t('aiworkspace.table.tree.failed', { reason: describeError(error) }))
    }
  }

  const onPaste = (event: ReactClipboardEvent<HTMLElement>) => {
    const titleField = a.titleField
    if (!decl || !a.shown || !a.canAppend || !a.fields || !titleField || titleField.type !== 'text') return
    if ((event.target as HTMLElement).closest('input, textarea, select, [contenteditable="true"], [contenteditable="plaintext-only"]')) return
    // a copied table is the import's to take, not a list
    if (/data-buckyos-table/.test(event.clipboardData.getData('text/html'))) return
    const text = event.clipboardData.getData('text/plain').replace(/\r\n?/g, '\n')
    const lines = text.split('\n').filter((line) => line.trim())
    const marked = /^\s*(?:[-*+]|\d{1,9}[.)])\s+/m.test(text)
    // a list: items with markers, or several lines one under the other (indented ones are sub-items)
    if (!marked && lines.length < 2) return
    const outline = parseMarkdownOutline(marked ? text : lines.map((line) => line.replace(/^(\s*)/, '$1- ')).join('\n'))
    const size = outlineSize(outline)
    if (size === 0) return
    event.preventDefault()
    event.stopPropagation()
    if (size > PASTE_LIMIT) { setNote(t('aiworkspace.table.tree.pasteTooMany', { count: size, max: PASTE_LIMIT })); return }
    const fields = a.fields
    // after the row the paste was made in, else the record the editor is on
    const current = (event.target as HTMLElement).closest<HTMLElement>('[data-record-id]')?.dataset.recordId ?? a.currentId
    void run(t('aiworkspace.table.tree.pasteEdit', { count: size }), (edit) => {
      const at = current ? viewNodes(edit.view).find((n) => n.row.record_id === current) : undefined
      const made = outlineOps(edit, fields, titleField, outline, at ? { parent: at.parent?.record_id ?? null, after: current } : { parent: null }, () => randomId('r'))
      return made ? { operations: [made.operation], moved: made.ids, parents: at?.parent ? [at.parent.record_id] : [] } : null
    }, null)
  }

  const editable = Boolean(decl) && a.canUpdate
  const grid: GridTree | null = !decl || !a.shown ? null : {
    folded: a.folded, onFold: a.onFold,
    ...(a.canAppend && a.canUpdate ? { onAddChild: addChild } : {}),
    ...(editable ? { onIndent: indent, onOutdent: outdent, onDrop: drop, onMoveTo: (ids: string[], anchor: AnchorRect) => setMoving({ ids, anchor }) } : {}),
  }
  const menuRow = menu ? pager.snapshot().rows.find((row) => row?.record_id === menu.id) : undefined
  const showRelations = (a.cardActionsInMenu || menu?.withRelations) && menuRow && !menuRow.tree?.context
  if (menu && (!menuRow || menuRow.tree?.context || (menu.action && !showRelations))) setMenu(null)
  const menuItems: (MenuItem | 'separator')[] = !menu ? [] : [
    ...a.rowActions?.(menu.id) ?? [],
    { id: 'tree-select', label: t('aiworkspace.table.selection.start'), run: () => a.onStartSelect(menu.id) },
    ...(grid?.onAddChild ? [{ id: 'tree-add-child', label: t('aiworkspace.table.tree.addChild'), run: () => addChild(menu.id) }] : []),
    ...(grid && editable ? [
      { id: 'tree-indent', label: t('aiworkspace.table.tree.indent'), run: () => indent([menu.id]) },
      { id: 'tree-outdent', label: t('aiworkspace.table.tree.outdent'), disabled: (menuRow?.tree?.depth ?? 0) === 0 ? t('aiworkspace.table.tree.noOutdent') : false as const, run: () => outdent([menu.id]) },
      { id: 'tree-move-to', label: t('aiworkspace.table.tree.moveTo'), run: () => setMoving({ ids: [menu.id], anchor: menu.anchor }) },
    ] : []),
    ...(grid && a.canDelete ? ['separator' as const, { id: 'tree-delete', label: t('aiworkspace.table.grid.deleteRow'), danger: true, run: () => askDelete([menu.id], menu.anchor) }] : []),
  ]

  const menuProps = menu && { anchor: menu.anchor, label: title(menuRow), items: menuItems, testId: 'aiws-tree-row-menu',
    onClose: () => setMenu(current => current === menu ? null : current) }
  const plan = doomed?.plan
  const one = plan && plan.top.length === 1 && doomed.ids.length === 1 ? plan.top[0] : null
  const question = !plan ? t('aiworkspace.table.ref.loading')
    : plan.extra === 0 ? t('aiworkspace.table.selection.deleteAsk', { count: plan.all.length })
      : one ? t('aiworkspace.table.tree.deleteWith', { name: title(one), count: plan.extra })
        : t('aiworkspace.table.tree.deleteManyWith', { records: plan.all.length - plan.extra, count: plan.extra })
  const overlays = (
    <>
      {menu && menuProps && (showRelations
        ? <CardRelations key={menu.id} recordId={menu.id} menu={{ ...menuProps, action: menu.action, open: action => setMenu({ ...menu, action }) }} />
        : <TableMenu {...menuProps} />)}
      {moving && decl && (
        <TablePop anchor={moving.anchor} onClose={() => setMoving(null)} label={t('aiworkspace.table.tree.moveToTitle')} testId="aiws-tree-move-pop">
          <RecordPicker tableId={sourceId} noneLabel={t('aiworkspace.table.tree.topLevel')} moving={moving.ids}
            onPick={(id) => { const ids = moving.ids; setMoving(null); place(ids, { parent: id }) }} />
        </TablePop>
      )}
      {doomed && (
        <TablePop anchor={doomed.anchor} onClose={() => setDoomed(null)} label={question} testId="aiws-table-confirm" width={320}>
          {plan && notice && <p>{notice}</p>}
          {plan && <div className="aiws-muted">{t('aiworkspace.table.undoHint')}</div>}
          <div className="aiws-table-pop-actions">
            <button type="button" onClick={() => setDoomed(null)}>{t('aiworkspace.common.cancel')}</button>
            {one && plan && plan.extra > 0 && <button type="button" data-testid="aiws-tree-delete-only" title={t('aiworkspace.table.tree.deleteOnlyTitle')} onClick={() => { void runDelete(true) }}>{t('aiworkspace.table.tree.deleteOnly')}</button>}
            <button type="button" className="is-danger" data-testid="aiws-table-confirm-ok" disabled={!plan} autoFocus onClick={() => { void runDelete(false) }}>{t('aiworkspace.common.delete')}</button>
          </div>
        </TablePop>
      )}
    </>
  )
  return {
    grid,
    askDelete: decl && a.canDelete ? askDelete : null,
    openMenu: (id, anchor, withRelations) => setMenu({ id, anchor, withRelations }),
    moveTo: grid && editable ? (ids, anchor) => setMoving({ ids, anchor }) : null,
    indent: grid && editable ? indent : null,
    outdent: grid && editable ? outdent : null,
    place: editable ? place : null,
    siblingValues: async (anchorId, side) => { const edit = await readEdit(); return edit ? siblingValues(edit, anchorId, side) : {} },
    onPaste,
    say: setNote,
    note: note && (
      <div className="aiws-warning aiws-table-note" role="alert" data-testid="aiws-table-note">
        <span>{note}</span>
        <button type="button" className="aiws-table-chip-remove" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} onClick={() => setNote(null)}><X size={12} aria-hidden="true" /></button>
      </div>
    ),
    overlays,
  }
}

/** The parent of a tree's record in its form: the path down to it ("Buy tickets › Compare flights"), and the tree to
 * choose another place from — itself and what is under it cannot be chosen. */
export function ParentPath({ sourceId, recordId, ariaLabel, disabled, onMove }: { sourceId: string; recordId: string; ariaLabel: string; disabled?: string | null; onMove: (parent: string | null) => void }) {
  const { t } = useAiwsText()
  const { snapshot } = useRecords(sourceId)
  const pops = usePop<'pick'>()
  const titleField = snapshot.fields.find((f) => f.field_id === snapshot.titleField) ?? snapshot.fields[0]
  const path = useMemo(() => (snapshot.tree ? treePath(treeOf(snapshot.rows, snapshot.tree, { tableId: sourceId }), recordId) : []), [snapshot.rows, snapshot.tree, sourceId, recordId])
  const name = (row: QueryRow) => (titleField ? formatValue(titleField, row.values[titleField.field_id]) : '') || t('aiworkspace.table.record.untitled')
  return (
    <>
      <button type="button" className="aiws-field-input aiws-tree-path" aria-label={ariaLabel} aria-haspopup="listbox" disabled={Boolean(disabled)} title={disabled || undefined} data-testid="aiws-tree-path"
        onClick={(event) => pops.open('pick', event.currentTarget)}>
        {path.length === 0 ? <span className="aiws-muted">{t('aiworkspace.table.tree.topLevel')}</span>
          : path.flatMap((row, i) => [...(i > 0 ? [<span key={`s${row.record_id}`} className="aiws-tree-path-sep" aria-hidden="true">›</span>] : []), <span key={row.record_id}>{name(row)}</span>])}
      </button>
      {pops.pop && (
        <TablePop anchor={pops.pop.anchor} onClose={pops.close} label={t('aiworkspace.table.tree.moveToTitle')} testId="aiws-tree-move-pop">
          <RecordPicker tableId={sourceId} value={path.at(-1)?.record_id ?? null} noneLabel={t('aiworkspace.table.tree.topLevel')} moving={[recordId]}
            onPick={(id) => { pops.close(); if (id !== (path.at(-1)?.record_id ?? null)) onMove(id) }} />
        </TablePop>
      )}
    </>
  )
}
