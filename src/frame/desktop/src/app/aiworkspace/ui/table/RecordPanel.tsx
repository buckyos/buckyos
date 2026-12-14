/* One record of a table in a panel (UI 框架 PRD §7.3): a side panel on a computer, the whole screen on a phone. The
 * record form, the previous / next record of the view, and the record's ⋯ — comment, copy its link, materialize a
 * formula, delete (asked first). A new record's empty form adds it in one Commit, or adds it and starts the next. */

import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { VisitPhotos } from '../controls/schedule/LinkedPhotos'
import { LinkedFootprints } from '../controls/data/LinkedFootprints'
import { FootprintPanel } from './FootprintPanel'
import { RecordNotes } from '../notes/Targets'
import { ContextAction } from '../extensions/ContextAction'
import { surfaceOf } from '../controls/schedule/params'
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { ChevronDown, ChevronLeft, ChevronUp, Link2, MessageSquarePlus, MoreHorizontal, Sigma, Trash2, X } from 'lucide-react'
import type { TreeDecl } from 'buckyos'
import { randomId } from '../../api/ids'
import { describeError, type ReadOk } from '../../api/session'
import type { CommitOutcome, FieldDef, Json, QueryRow } from '../../api/types'
import { useLoad, useStore, useVersion, useWorkspaceUi } from '../../state/hooks'
import { contactRecordHref } from '../../links'
import { useAiwsText } from '../../useAiwsText'
import { copyRecordLink, recordAnchor } from '../controls/data/focus'
import { asFormula, formulaResult } from '../formula'
import { useOverlayMounted } from '../shell/popover'
import { usePhone } from '../shell/shellContext'
import type { RelBase } from '../reldates'
import type { TablePager } from '../tablePager'
import { UNSET, type Input } from '../values'
import { missingRecordFields } from './insert'
import { cellEditId, recordTitle, writeOperation } from './model'
import { DraftRecordForm, RecordForm, useDraftRecord, type DraftFieldDef, type FormField } from './RecordForm'
import { ConfirmPop, TableMenu, usePop, type AnchorRect, type MenuItem } from './TablePop'
import { PLACE_SCHEMA_ID, placeItem } from '@controls/map'
import { PlaceLink } from './recordRefs'
import { RecordLinks } from './RecordLinks'
import { ParentPath } from './TableTree'

/** `preset`: values a new record starts with that its form does not ask for (a sub-item's parent and place). */
export type RecordPanelState = { kind: 'edit'; recordId: string } | { kind: 'new'; preset?: Record<string, Json> }

export interface TableRecordPanelProps {
  itemFields?: Json
  bindings?: Record<string, { entity_id: string }>
  /** The workspace root the panel is placed in. */
  host: HTMLElement | null
  sourceId: string
  schemaId: string | null | undefined
  onInsert: (recordId: string, values: Record<string, Json>) => Promise<CommitOutcome>
  /** The table-view Block, when there is one: a record's link names it. */
  cellId: string | null
  fields: FieldDef[]
  titleField: FieldDef | undefined
  state: RecordPanelState
  rows: readonly QueryRow[]
  pager: TablePager
  canUpdate: boolean
  canAppend: boolean
  canDelete: boolean
  /** Why nothing can be edited here (shown in the panel), or null. */
  readOnlyReason: string | null
  /** The table's base date as this reader has it; null when it declares none. */
  base?: RelBase | null
  /** A tree table: its declaration, and placing this record under another (absent: not allowed here). */
  tree?: { decl: TreeDecl; onMove?: (recordId: string, parent: string | null) => void } | null
  /** The host asks before the record is deleted (a tree table says what goes along) and closes the panel itself. */
  onAskDelete?: (recordId: string, anchor: AnchorRect) => void
  onOpen: (recordId: string) => void
  onClose: () => void
}

export function TableRecordPanel(props: TableRecordPanelProps) {
  const phone = usePhone()
  useOverlayMounted(phone)
  const { onClose } = props
  useMobileBackHandler(phone ? onClose : null)
  const host = props.host ?? (document.querySelector('.aiws-root') as HTMLElement | null) ?? document.body
  const body = props.schemaId === 'buckyos.footprint@1' ? <FootprintPanel key={props.state.kind === 'edit' ? props.state.recordId : 'new'} {...props} /> : props.state.kind === 'new' ? <NewRecord {...props} /> : <EditRecord {...props} recordId={props.state.recordId} />
  return createPortal(
    <div className={`aiws-table-record${phone ? ' is-phone' : ''}`} role="dialog" aria-modal={phone ? 'true' : undefined} data-testid="aiws-table-record-panel"
      data-mode={props.state.kind} data-record-id={props.state.kind === 'edit' ? props.state.recordId : undefined}
      onKeyDown={(event) => { if (event.key === 'Escape' && !event.defaultPrevented) { event.stopPropagation(); onClose() } }}
      onPointerDown={(event) => event.stopPropagation()}>
      {body}
    </div>,
    host,
  )
}

function PanelHead({ title, onClose, children }: { title: string; onClose: () => void; children?: ReactNode }) {
  const { t } = useAiwsText()
  const phone = usePhone()
  return (
    <div className="aiws-table-record-head">
      {phone && <button type="button" className="aiws-table-btn" aria-label={t('aiworkspace.table.record.back')} title={t('aiworkspace.table.record.back')} data-testid="aiws-table-record-close" onClick={onClose}><ChevronLeft size={20} aria-hidden="true" /></button>}
      <b className="aiws-table-record-title" data-testid="aiws-table-record-title">{title}</b>
      {children}
      {!phone && <button type="button" className="aiws-table-btn" aria-label={t('aiworkspace.common.close')} title={t('aiworkspace.common.close')} data-testid="aiws-table-record-close" onClick={onClose}><X size={18} aria-hidden="true" /></button>}
    </div>
  )
}

function EditRecord({ recordId, sourceId, schemaId, cellId, bindings, itemFields, fields, titleField, rows, pager, canUpdate, canDelete, readOnlyReason, base, tree, onAskDelete, onOpen, onClose }: TableRecordPanelProps & { recordId: string }) {
  const { t } = useAiwsText()
  const store = useStore()
  const surface = surfaceOf(store, cellId ?? undefined)
  const ui = useWorkspaceUi()
  const index = rows.findIndex((row) => row.record_id === recordId)
  const listed = index >= 0 ? rows[index] : undefined
  // a record outside the loaded rows (a link, a record the filter no longer shows): read on its own
  const version = useVersion(`e:${sourceId}`)
  const load = useCallback(() => (listed ? Promise.resolve(null) : store.session.read<QueryRow>(sourceId, { kind: 'table_record', record_id: recordId })), [listed, store, sourceId, recordId])
  const alone = useLoad<ReadOk<QueryRow> | null>(load, listed ? 0 : version)
  const row: QueryRow | undefined = listed ?? (alone.data ? { ...alone.data.content, record_id: recordId } : undefined)
  useEffect(() => { if (index >= 0) pager.ensure(index + 2) }, [pager, index])
  const pops = usePop<'menu' | 'delete'>()
  const title = recordTitle(titleField, row, t('aiworkspace.table.record.untitled'))

  const write = async (field: FormField, input: Input, baseRev: number) => {
    const def = fields.find((item) => item.field_id === field.id)
    if (!def) return
    const outcome = await store.submit({
      editId: field.editId, label: `${def.name} · ${recordId}`, mine: input === UNSET ? null : input, hasMine: true,
      operations: [writeOperation(sourceId, def, recordId, input, baseRev)],
    })
    if (outcome.status === 'accepted') pager.patchLocal(recordId, def.field_id, input === UNSET ? undefined : input, outcome.seq)
  }
  const formulas = row ? fields.flatMap((field) => { const formula = asFormula(row.values[field.field_id]); return formula ? [{ field, formula, value: formulaResult(formula, row.values, fields) }] : [] }) : []
  // the keys that order a tree's siblings are not for people
  const formFields: FormField[] = row ? fields.filter((field) => field.field_id !== tree?.decl.order_field).map((field) => {
    const value = row.values[field.field_id]
    const href = canUpdate ? null : contactRecordHref(field.field_id, value)
    const formula = formulas.find((item) => item.field.field_id === field.field_id)
    return {
      id: field.field_id, name: field.name, def: field, value, rev: row.revs[field.field_id] ?? 0,
      editId: cellEditId(sourceId, recordId, field.field_id), testId: `aiws-record-field-${field.field_id}`, base, sourceId, recordId,
      locked: !canUpdate ? (readOnlyReason ?? '') : field.submitter ? '' : null,
      // a tree's parent: the path down to this record, and the tree to choose another place from
      ...(field.field_id === tree?.decl.parent_field ? { control: <ParentPath sourceId={sourceId} recordId={recordId} ariaLabel={field.name}
        disabled={!canUpdate || !tree.onMove ? (readOnlyReason ?? t('aiworkspace.table.readOnly.noUpdate')) : null} onMove={(parent) => tree.onMove?.(recordId, parent)} /> } : {}),
      ...(href ? { display: <a href={href} target="_blank" rel="noreferrer">{String(value)}</a> } : {}),
      ...(formula ? { display: <span title={t('aiworkspace.data.cell.formulaTitle', { formula: formula.formula.$formula.expr })}>{formula.value === null ? `= ${formula.formula.$formula.expr}` : String(formula.value)} <span className="aiws-chip">{t('aiworkspace.table.record.formula')}</span></span> } : {}),
    }
  }) : []

  const materialize = (item: (typeof formulas)[number]) => {
    if (!row || item.value === null) return
    const editId = cellEditId(sourceId, recordId, item.field.field_id)
    void store.submit({
      editId, label: t('aiworkspace.data.cell.materializeLabel', { field: item.field.name, record: recordId }), mine: item.value, hasMine: true,
      operations: [{ op: 'table.set_values', source_id: sourceId, values: [{ record_id: recordId, field_id: item.field.field_id, value: item.value, expect: { rev: row.revs[item.field.field_id] ?? 0 } }], derived: { program: 'formula', formula: item.formula.$formula.expr } }],
    }).then((outcome) => { if (outcome.status === 'accepted') pager.patchLocal(recordId, item.field.field_id, item.value as Json, outcome.seq) })
  }
  const remove = async () => {
    if (!row) return
    const next = rows[index + 1]?.record_id ?? rows[index - 1]?.record_id ?? null
    const outcome = await store.submit({
      editId: `record:${sourceId}:${recordId}`, label: t('aiworkspace.data.record.deleteNamed', { id: title }),
      operations: [{ op: 'table.delete_records', source_id: sourceId, records: [{ record_id: recordId, expect: { rev: row.rev } }] }],
    })
    if (outcome.status === 'accepted' || outcome.status === 'saved_locally') { if (next) onOpen(next); else onClose() }
  }
  const menu: (MenuItem | 'separator')[] = [
    { id: 'record-comment', label: t('aiworkspace.table.record.comment'), icon: <MessageSquarePlus size={14} />, disabled: ui.annotate ? false : t('aiworkspace.table.record.noComment'),
      run: () => ui.annotate?.(recordAnchor(sourceId, recordId, title)) },
    { id: 'record-link', label: t('aiworkspace.table.record.copyLink'), icon: <Link2 size={14} />, disabled: cellId ? false : t('aiworkspace.table.record.noLink'),
      run: () => { if (cellId) copyRecordLink(store, cellId, recordId, null, t('aiworkspace.datactl.linkCopied')) } },
    ...formulas.map((item): MenuItem => ({ id: `record-materialize-${item.field.field_id}`, label: t('aiworkspace.table.record.materialize', { field: item.field.name }), icon: <Sigma size={14} />,
      disabled: !canUpdate ? (readOnlyReason ?? t('aiworkspace.table.readOnly.noUpdate')) : item.value === null ? t('aiworkspace.table.record.formulaInvalid') : false, run: () => materialize(item) })),
    ...(canDelete ? ['separator' as const, { id: 'record-delete', label: t('aiworkspace.data.record.delete'), icon: <Trash2 size={14} />, danger: true, run: () => {
      const anchor = pops.pop?.anchor ?? { left: window.innerWidth / 2, top: window.innerHeight / 2, width: 0, height: 0 }
      if (onAskDelete) onAskDelete(recordId, anchor)
      else pops.openAt('delete', anchor)
    } }] : []),
  ]
  const prev = index > 0 ? rows[index - 1] : undefined
  const next = index >= 0 ? rows[index + 1] : undefined
  return (
    <>
      <PanelHead title={title} onClose={onClose}>
        <button type="button" className="aiws-table-btn" aria-label={t('aiworkspace.table.record.prev')} title={t('aiworkspace.table.record.prev')} data-testid="aiws-table-record-prev" disabled={!prev} onClick={() => prev && onOpen(prev.record_id)}><ChevronUp size={18} aria-hidden="true" /></button>
        <button type="button" className="aiws-table-btn" aria-label={t('aiworkspace.table.record.next')} title={t('aiworkspace.table.record.next')} data-testid="aiws-table-record-next" disabled={!next} onClick={() => next && onOpen(next.record_id)}><ChevronDown size={18} aria-hidden="true" /></button>
        <button type="button" className="aiws-table-btn" aria-label={t('aiworkspace.table.record.more')} title={t('aiworkspace.table.record.more')} aria-haspopup="menu" data-testid="aiws-table-record-more" disabled={!row}
          onClick={(event) => pops.open('menu', event.currentTarget)}><MoreHorizontal size={18} aria-hidden="true" /></button>
      </PanelHead>
      <div className="aiws-table-record-body">
        {readOnlyReason && <div className="aiws-muted aiws-table-record-note" data-testid="aiws-table-record-readonly">{readOnlyReason}</div>}
        <RecordNotes table={sourceId} record={recordId} />
        {row && surface && <ContextAction surface={surface} kind="record" source={sourceId} record={recordId} />}
        {row && cellId && (bindings?.photos || bindings?.footprints) && <VisitPhotos itemFields={itemFields} recordId={recordId} sourceId={sourceId} bindings={bindings} />}
        {row && bindings?.footprints?.entity_id && <LinkedFootprints source={bindings.footprints.entity_id} field="item" target={sourceId} id={recordId} />}
        {row && schemaId === PLACE_SCHEMA_ID && <PlaceLink place={placeItem(recordId, row.values)} text={t('aiworkspace.map.navigateHere')} />}
        {row && <RecordLinks sourceId={sourceId} recordId={recordId} onOpen={onOpen} onClose={onClose} />}
        {row ? <RecordForm key={recordId} fields={formFields} write={write} testId={`aiws-record-form-${recordId}`} />
          : alone.error ? <div className="aiws-error" role="alert">{t('aiworkspace.table.record.readFailed', { error: alone.error })}</div>
            : <div className="aiws-muted">{t('aiworkspace.blocks.loading')}</div>}
      </div>
      {pops.pop?.kind === 'menu' && <TableMenu anchor={pops.pop.anchor} onClose={pops.close} label={t('aiworkspace.table.record.more')} items={menu} testId="aiws-table-record-menu" />}
      {pops.pop?.kind === 'delete' && (
        <ConfirmPop anchor={pops.pop.anchor} title={t('aiworkspace.table.record.deleteAsk', { name: title })} detail={t('aiworkspace.table.undoHint')} confirm={t('aiworkspace.common.delete')}
          onConfirm={() => { void remove() }} onClose={pops.close} />
      )}
    </>
  )
}

function NewRecord({ state, sourceId, fields, schemaId, canAppend, readOnlyReason, base, tree, onInsert, onClose }: TableRecordPanelProps) {
  const { t } = useAiwsText()
  const store = useStore()
  const preset = state.kind === 'new' ? state.preset : undefined
  // what the preset already says (where a sub-item goes) is not asked again
  const asked: DraftFieldDef[] = fields.filter((field) => !field.submitter && field.field_id !== tree?.decl.order_field && !(preset && field.field_id in preset))
    .map((field) => ({ id: field.field_id, name: field.name, def: field, testId: `aiws-record-field-${field.field_id}`, fallback: field.default, base, sourceId }))
  const draft = useDraftRecord(asked)
  const missing = missingRecordFields(store.core, fields, schemaId, { ...preset, ...draft.values })
  const [expanded, setExpanded] = useState(false)
  const visible = asked.filter((field) => expanded || missing.includes(field.id) || field.id in draft.drafts || field.id in draft.errors)
  const [status, setStatus] = useState<{ kind: 'error' | 'info'; text: string } | null>(null)
  const [round, setRound] = useState(0)
  const [pending, setPending] = useState(false)
  const submitting = useRef(false)
  const [recordId, setRecordId] = useState(() => randomId('r'))
  const add = async (keepOpen: boolean) => {
    if (submitting.current || !canAppend) return
    const errors = { ...draft.invalid }
    for (const id of missing) errors[id] ??= t('aiworkspace.data.record.required', { name: fields.find((f) => f.field_id === id)?.name ?? id })
    draft.setErrors(errors)
    if (Object.keys(errors).length) { setStatus(null); return }
    submitting.current = true
    setPending(true)
    try {
      const outcome = await onInsert(recordId, { ...preset, ...draft.values })
      if (outcome.status !== 'accepted' && outcome.status !== 'saved_locally') {
        let message = t('aiworkspace.data.record.addFailed')
        if (outcome.status === 'rejected') {
          for (const error of outcome.errors ?? []) {
            const field = error.data?.field_id ?? error.path?.match(/\/values\/([^/]+)$/)?.[1]
            if (typeof field === 'string') errors[field] = error.detail ?? error.code
          }
          message = outcome.errors?.[0]?.detail ?? outcome.detail ?? message
        } else if (outcome.status === 'conflict') {
          for (const conflict of outcome.conflicts) {
            const id = conflict.selector && 'field_id' in conflict.selector ? conflict.selector.field_id : undefined
            if (typeof id === 'string') errors[id] = conflict.detail ?? conflict.code
          }
          message = outcome.conflicts[0]?.detail ?? outcome.code
        } else message = outcome.detail
        draft.setErrors(errors)
        setStatus({ kind: 'error', text: message })
        return
      }
      if (!keepOpen) { onClose(); return }
      draft.reset()
      setRound((n) => n + 1)
      setRecordId(randomId('r'))
      setStatus({ kind: 'info', text: t('aiworkspace.table.record.added') })
    } catch (error) {
      setStatus({ kind: 'error', text: describeError(error) })
    } finally {
      submitting.current = false
      setPending(false)
    }
  }
  return (
    <>
      <PanelHead title={t('aiworkspace.table.record.newTitle')} onClose={onClose} />
      <form className="aiws-table-record-body" onSubmit={(event) => { event.preventDefault(); void add(false) }}>
        {!canAppend && <div className="aiws-muted aiws-table-record-note">{readOnlyReason ?? t('aiworkspace.table.readOnly.noAppend')}</div>}
        {visible.length === 0 && <div className="aiws-muted">{t('aiworkspace.data.record.noRequired')}</div>}
        <DraftRecordForm key={round} fields={visible.map((field) => missing.includes(field.id) ? { ...field, def: { ...field.def, required: true } } : field)} draft={draft} ariaLabel={(name) => t('aiworkspace.data.record.newAria', { name })} />
        {!expanded && visible.length < asked.length && <button type="button" onClick={() => setExpanded(true)} data-testid="aiws-table-record-expand">{t('aiworkspace.table.record.expandFields')}</button>}
        {status && <div className={status.kind === 'error' ? 'aiws-error' : 'aiws-muted'} role={status.kind === 'error' ? 'alert' : 'status'} data-testid="aiws-table-record-status">{status.text}</div>}
        <div className="aiws-table-record-actions">
          <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
          <button type="button" data-testid="aiws-table-record-add-next" disabled={!canAppend || pending} onClick={() => { void add(true) }}>{t('aiworkspace.table.record.addNext')}</button>
          <button type="submit" className="is-primary" data-testid="aiws-table-record-add" disabled={!canAppend || pending}>{t('aiworkspace.table.record.add')}</button>
        </div>
      </form>
    </>
  )
}
