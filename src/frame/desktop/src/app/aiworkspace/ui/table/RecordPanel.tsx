/* One record of a table in a panel (UI 框架 PRD §7.3): a side panel on a computer, the whole screen on a phone. The
 * record form, the previous / next record of the view, and the record's ⋯ — comment, copy its link, delete (asked
 * first). A new record's empty form adds it in one Commit, or adds it and starts the next. */

import FocusTrap from '@mui/material/Unstable_TrapFocus'
import { inFront, useWorkspaceRoot, useWorkspaceWindow } from '../window'
import { useMobileBackHandler, useMobileHeader } from '../../../../desktop/windows/MobileNavContext'
import { usePhoneViewport } from '../phone/titleRow'
import { VisitPhotos } from '../controls/schedule/LinkedPhotos'
import { LinkedFootprints } from '../controls/data/LinkedFootprints'
import { FootprintLayer, FootprintPanel } from './FootprintPanel'
import { RecordNotes } from '../notes/Targets'
import { ContextAction } from '../extensions/ContextAction'
import { surfaceOf } from '../controls/schedule/params'
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { ChevronDown, ChevronLeft, ChevronUp, Link2, MessageSquarePlus, MoreHorizontal, Trash2, X } from 'lucide-react'
import type { TreeDecl } from 'buckyos'
import { randomId } from '../../api/ids'
import { describeError, type ReadOk } from '../../api/session'
import type { CommitOutcome, FieldDef, Json, QueryRow } from '../../api/types'
import { useLoad, useStore, useVersion, useWorkspaceUi } from '../../state/hooks'
import { contactRecordHref } from '../../links'
import { useAiwsText } from '../../useAiwsText'
import { copyRecordLink, recordAnchor } from '../controls/data/focus'
import { useOverlayMounted } from '../shell/popover'
import { usePhone } from '../shell/shellContext'
import type { RelBase } from '../reldates'
import type { TablePager } from '../tablePager'
import type { Input } from '../values'
import type { FormDef } from '@controls/tabledefs'
import { missingRecordFields } from './insert'
import { cellEditId, recordTitle, writeCell } from './model'
import { DraftRecordForm, RecordForm, useDraftRecord, type DraftFieldDef, type FormField } from './RecordForm'
import { formParts, planFields, recordPlan } from './formParts'
import { PointDraft, PointLive } from './PointField'
import { pointDraftProblem } from './pointRules'
import { notifyPlaceAdded, useExistingLink, usePlacePaste } from './placePaste'
import { ConfirmPop, TableMenu, usePop, type AnchorRect, type MenuItem } from './TablePop'
import { PLACE_SCHEMA_ID, placeItem } from '@controls/map'
import { PlaceLink, RecordRefDisplay } from './recordRefs'
import { OriginalRecord, RecordLinks } from './RecordLinks'
import { ParentPath } from './TableTree'
import { PanelRelations } from './RecordRelations'
import { namedReasons, namedValues, usePublishedForm } from '../uimacro/instances'

/** `preset`: values a new record starts with that its form does not ask for (a sub-item's parent and place). */
export type RecordPanelState = { kind: 'edit'; recordId: string; focusField?: string } | { kind: 'new'; preset?: Record<string, Json>; focusPaste?: boolean }

export interface TableRecordPanelProps {
  onCheckin?: (id: string) => void
  visitFields?: import('./footprints').VisitFields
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
  pager?: TablePager
  canUpdate: boolean
  canAppend: boolean
  canDelete: boolean
  /** Why nothing can be edited here (shown in the panel), or null. */
  readOnlyReason: string | null
  /** The fields the table's view part computes: shown, never asked or edited. */
  computed?: ReadonlySet<string>
  /** The rows are the result of the table's query: a record reference opens the record a row was made from. */
  queryTable?: boolean
  /** The record form this entry uses (the Block's, else the table's default); null or absent: every field. */
  form?: FormDef | null
  /** The values a record added here starts with (the display's `create_defaults`): shown filled in, written unless changed. */
  starts?: Record<string, Json>
  /** The table's base date as this reader has it; null when it declares none. */
  base?: RelBase | null
  /** A tree table: its declaration, and placing this record under another (absent: not allowed here). */
  tree?: { decl: TreeDecl; notice?: string; onMove?: (recordId: string, parent: string | null) => void } | null
  /** The host asks before the record is deleted (a tree table says what goes along) and closes the panel itself. */
  onAskDelete?: (recordId: string, anchor: AnchorRect) => void
  onOpen: (recordId: string) => void
  onClose: () => void
}

export function TableRecordPanel(props: TableRecordPanelProps) {
  const { t } = useAiwsText()
  const phone = usePhone()
  const footprint = props.schemaId === 'buckyos.footprint@1'
  const checkin = footprint && props.state.kind === 'new'
  const creating = !footprint && props.state.kind === 'new'
  const viewport = usePhoneViewport(phone && creating)
  useMobileHeader(phone && creating ? {} : null, undefined, { cover: true, keepTitle: true })
  useOverlayMounted(creating || (phone && !checkin))
  const { onClose } = props
  const record = useRef<HTMLDivElement>(null)
  useMobileBackHandler(phone && !checkin ? () => {
    const dialog = footprint && record.current?.querySelector<HTMLDialogElement>('dialog[open]')
    if (dialog) dialog.close()
    else onClose()
  } : null)
  const root = useWorkspaceRoot()
  const windowId = useWorkspaceWindow()
  const active = useCallback(() => inFront(windowId), [windowId])
  const host = props.host ?? root
  const body = footprint ? <FootprintPanel key={props.state.kind === 'edit' ? props.state.recordId : 'new'} {...props} /> : props.state.kind === 'new' ? <NewRecord {...props} /> : <EditRecord {...props} recordId={props.state.recordId} />
  const panel = (
    <div ref={record} className={creating ? 'aiws-dialog aiws-record-create' : `aiws-table-record${phone ? ' is-phone' : ''}`} role="dialog" aria-modal={phone || props.state.kind === 'new' || undefined}
      aria-label={creating ? t('aiworkspace.table.record.newTitle') : undefined} tabIndex={creating ? -1 : undefined} data-testid="aiws-table-record-panel"
      data-mode={props.state.kind} data-record-id={props.state.kind === 'edit' ? props.state.recordId : undefined}
      onKeyDown={(event) => { if (event.key === 'Escape' && !event.defaultPrevented && !event.nativeEvent.isComposing) { event.stopPropagation(); onClose() } }}
      onPointerDown={(event) => event.stopPropagation()}>
      {body}
    </div>
  )
  if (creating) return createPortal(
    <div ref={viewport} className="aiws-modal-backdrop aiws-record-backdrop" data-phone={phone || undefined}
      onPointerDown={event => event.stopPropagation()}
      onKeyDown={event => event.stopPropagation()}
      onClick={event => { event.stopPropagation(); if (event.target === event.currentTarget) onClose() }}>
      <FocusTrap open isEnabled={active}>{panel}</FocusTrap>
    </div>, host)
  return createPortal(checkin ? <FootprintLayer active onClose={onClose}>{panel}</FootprintLayer> : panel, host)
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

function EditRecord({ state, onCheckin, recordId, sourceId, schemaId, cellId, bindings, itemFields, fields, titleField, rows, pager, canUpdate, canDelete, readOnlyReason, computed, queryTable, form, base, tree, onAskDelete, onOpen, onClose }: TableRecordPanelProps & { recordId: string }) {
  const { t } = useAiwsText()
  const store = useStore()
  const surface = surfaceOf(store, cellId ?? undefined)
  const ui = useWorkspaceUi()
  const index = rows.findIndex((row) => row.record_id === recordId)
  const listed = index >= 0 ? rows[index] : undefined
  // a record outside the loaded rows (a link, a record the filter no longer shows): read on its own
  const version = useVersion(`e:${sourceId}`)
  const load = useCallback(async () => {
    if (listed) return null
    const result = await store.session.read<QueryRow>(sourceId, { kind: 'table_record', record_id: recordId })
    const scope = pager?.partition
    if (scope && result.content.values[scope.field_id] !== scope.value) throw new Error(t('aiworkspace.data.table.viewBroken'))
    return result
  }, [listed, store, sourceId, recordId, pager, t])
  const alone = useLoad<ReadOk<QueryRow> | null>(load, listed ? 0 : version)
  const row: QueryRow | undefined = listed ?? (alone.data ? { ...alone.data.content, record_id: recordId } : undefined)
  useEffect(() => { if (index >= 0) pager?.ensure(index + 2) }, [pager, index])
  const pops = usePop<'menu' | 'delete'>()
  const title = recordTitle(titleField, row, t('aiworkspace.table.record.untitled'))

  const write = async (field: FormField, input: Input, baseRev: number) => {
    const def = fields.find((item) => item.field_id === field.id)
    if (!def) return
    await writeCell(store, pager, sourceId, def, recordId, input, baseRev)
  }
  // the keys that order a tree's siblings are not for people; a form definition says which fields, in which order
  const plan = recordPlan(schemaId, form ?? null, fields, 'edit', { skip: (field) => field.field_id === tree?.decl.order_field })
  const formFields: FormField[] = row ? planFields(plan.entries).map((field) => {
    const value = row.values[field.field_id]
    const href = canUpdate ? null : contactRecordHref(field.field_id, value)
    return {
      id: field.field_id, name: field.name, def: form?.person_source?.field === field.field_id ? { ...field, person_source: form.person_source } : field, value, rev: row.revs?.[field.field_id] ?? 0,
      editId: cellEditId(sourceId, recordId, field.field_id), testId: `aiws-record-field-${field.field_id}`, base, sourceId, recordId,
      locked: !canUpdate ? (readOnlyReason ?? '') : field.submitter || computed?.has(field.field_id) ? '' : null,
      // a tree's parent: the path down to this record, and the tree to choose another place from
      ...(field.field_id === tree?.decl.parent_field ? { control: <ParentPath sourceId={sourceId} recordId={recordId} ariaLabel={field.name}
        disabled={!canUpdate || !tree.onMove ? (readOnlyReason ?? t('aiworkspace.table.readOnly.noUpdate')) : null} onMove={(parent) => tree.onMove?.(recordId, parent)} /> } : {}),
      ...(href ? { display: <a href={href} target="_blank" rel="noreferrer">{String(value)}</a> } : {}),
      ...(queryTable && field.ref_purpose === 'record' && value !== undefined && value !== null ? { display: <OriginalRecord field={field} value={value} onClose={onClose} /> } : {}),
    }
  }) : []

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
        {row && !row.tree?.context && onCheckin && <button type="button" className="aiws-table-foot-btn" data-testid="aiws-record-checkin" onClick={() => onCheckin(recordId)}>{t('aiworkspace.foot.visitNow')}</button>}
        <RecordNotes table={sourceId} record={recordId} />
        {row && !row.tree?.context && surface && <ContextAction surface={surface} kind="record" source={sourceId} record={recordId} />}
        {row && cellId && (bindings?.photos || bindings?.footprints) && <VisitPhotos itemFields={itemFields} recordId={recordId} sourceId={sourceId} bindings={bindings} />}
        {row && bindings?.footprints?.entity_id && <LinkedFootprints source={bindings.footprints.entity_id} field="item" target={sourceId} id={recordId} />}
        {row && schemaId === PLACE_SCHEMA_ID && <PlaceLink place={placeItem(recordId, row.values)} text={t('aiworkspace.map.navigateHere')} />}
        {row && <RecordLinks sourceId={sourceId} recordId={recordId} onOpen={onOpen} onClose={onClose} />}
        {plan.problems.length > 0 && <div className="aiws-muted aiws-table-record-note" data-testid="aiws-record-form-problems">{t('aiworkspace.table.form.problem', { items: plan.problems.map((p) => p.item).join(', ') })}</div>}
        {row && <PanelRelations row={row} />}
        {row ? <RecordForm key={recordId} focusField={state.kind === 'edit' ? state.focusField : undefined} fields={formFields} write={write} testId={`aiws-record-form-${recordId}`}
          parts={form || schemaId === PLACE_SCHEMA_ID ? formParts(plan.entries, (title, lat, lon) => <PointLive key={recordId} title={title} lat={lat} lon={lon} />, (id) => formFields.find((f) => f.id === id)) : undefined} />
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

function PlacePasteInput({ sourceId, titleField, autoFocus, disabled, paste, onOpen }: Pick<TableRecordPanelProps, 'sourceId' | 'titleField' | 'onOpen'> & {
  autoFocus: boolean; disabled: boolean; paste: ReturnType<typeof usePlacePaste>
}) {
  const { t, list } = useAiwsText()
  const existing = useExistingLink(sourceId, 'url', paste.link)
  const label = t('aiworkspace.map.pastePlace')
  const { state } = paste
  return (
    <div className="aiws-place-paste">
      <textarea className="aiws-field-input" rows={1} aria-label={label} placeholder={label} disabled={disabled} autoFocus={autoFocus}
        value="" spellCheck={false} data-testid="aiws-place-paste" onChange={event => {
          if ((event.nativeEvent as InputEvent).inputType === 'insertFromPaste' && !disabled) paste.paste(event.currentTarget.value)
        }} onPaste={event => {
          event.preventDefault()
          event.stopPropagation()
          const text = event.clipboardData.getData('text/plain')
          if (text && !disabled) paste.paste(text)
        }} />
      {state?.kind === 'invalid' && <div className="aiws-error aiws-record-error" role="alert">{t('aiworkspace.table.form.pointPaste')}</div>}
      {(state?.kind === 'asking' || state?.kind === 'missing') && <div className="aiws-muted" role="status" data-testid="aiws-place-lookup">
        {t(state.kind === 'asking' ? 'aiworkspace.receive.locating' : 'aiworkspace.map.noCoordinates')}
      </div>}
      {state?.kind === 'replace' && <div className="aiws-warning" role="status">
        {t('aiworkspace.map.replaceFields', { fields: list(state.names) })}
        <button type="button" onClick={paste.cancel}>{t('aiworkspace.common.cancel')}</button>
        <button type="button" className="is-primary" data-testid="aiws-place-replace" onClick={paste.replace}>{t('aiworkspace.map.replace')}</button>
      </div>}
      {existing && <div className="aiws-warning" role="status">
        {t('aiworkspace.receive.existing', { name: recordTitle(titleField, existing, t('aiworkspace.table.record.untitled')) })}{' '}
        <button type="button" className="aiws-link" disabled={disabled} data-testid="aiws-place-open-existing" onClick={() => onOpen(existing.record_id)}>{t('aiworkspace.map.openExisting')}</button>
      </div>}
    </div>
  )
}

function NewRecord({ state, cellId, sourceId, fields, titleField, schemaId, canAppend, readOnlyReason, computed, form, starts, base, tree, onInsert, onOpen, onClose }: TableRecordPanelProps) {
  const { t } = useAiwsText()
  const store = useStore()
  const preset = state.kind === 'new' ? state.preset : undefined
  const parent = preset && fields.find(field => field.field_id === tree?.decl.parent_field && preset[field.field_id])
  // what the preset already says (where a sub-item goes) is not asked again; a form definition says what is asked, and
  // a required field it leaves out — with no value from the entry — is asked all the same
  const plan = recordPlan(schemaId, form ?? null, fields, 'create', {
    skip: (field) => Boolean(field.submitter || computed?.has(field.field_id) || field.field_id === tree?.decl.order_field || (preset && field.field_id in preset)),
    given: { ...starts, ...preset },
  })
  const asked: DraftFieldDef[] = planFields(plan.entries)
    .map((field) => ({ id: field.field_id, name: field.name, def: form?.person_source?.field === field.field_id ? { ...field, person_source: form.person_source } : field, testId: `aiws-record-field-${field.field_id}`, fallback: field.default, start: starts?.[field.field_id], base, sourceId }))
  const place = schemaId === PLACE_SCHEMA_ID && canAppend
  const focusPaste = place && state.kind === 'new' && !!state.focusPaste
  const original = useDraftRecord(asked)
  const paste = usePlacePaste(asked, original, place)
  const draft = place ? { ...original, set: paste.set } : original
  // what the entry gives a new record and the form does not show goes with it as it is
  const unseen = Object.fromEntries(Object.entries(starts ?? {}).filter(([id]) => !asked.some((field) => field.id === id)))
  const values = { ...unseen, ...preset, ...draft.values }
  const missing = missingRecordFields(store.core, fields, schemaId, values)
  usePublishedForm(cellId, () => ({ values: namedValues(fields, values), invalid: { ...namedReasons(fields, draft.invalid), ...Object.fromEntries(missing.map((id) => [fields.find((f) => f.field_id === id)?.name ?? id, t('aiworkspace.uimacro.value.empty')])) } }))
  const [expanded, setExpanded] = useState(missing.length === 0)
  const visible = form || schemaId === PLACE_SCHEMA_ID ? asked : asked.filter((field) => expanded || missing.includes(field.id) || field.id in draft.drafts || field.id in draft.errors)
  const pairs = plan.entries.flatMap((entry) => (entry.kind === 'editor' ? [[asked.find((f) => f.id === entry.fields.lat.field_id), asked.find((f) => f.id === entry.fields.lon.field_id)] as const] : []))
  const [status, setStatus] = useState<{ kind: 'error' | 'info'; text: string } | null>(null)
  const [round, setRound] = useState(0)
  const [pending, setPending] = useState(false)
  const submitting = useRef(false)
  const [recordId, setRecordId] = useState(() => randomId('r'))
  const add = async (keepOpen: boolean) => {
    if (submitting.current || !canAppend) return
    const errors = { ...draft.invalid }
    for (const id of missing) errors[id] ??= t('aiworkspace.data.record.required', { name: fields.find((f) => f.field_id === id)?.name ?? id })
    for (const [lat, lon] of pairs) {
      const problem = lat && lon ? pointDraftProblem(t, lat, lon, draft) : null
      if (lat && problem) errors[lat.id] = problem
    }
    draft.setErrors(errors)
    if (Object.keys(errors).length) { setStatus(null); return }
    if (tree?.notice && !parent && values[tree.decl.parent_field] && !window.confirm(tree.notice)) return
    paste.cancel()
    submitting.current = true
    setPending(true)
    try {
      const outcome = await onInsert(recordId, values)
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
      if (place) notifyPlaceAdded(store, onOpen, recordId)
      if (!keepOpen) { onClose(); return }
      paste.reset()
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
      <form onSubmit={(event) => { event.preventDefault(); void add(false) }}>
        <div className="aiws-table-record-body">
          {!canAppend && <div className="aiws-muted aiws-table-record-note">{readOnlyReason ?? t('aiworkspace.table.readOnly.noAppend')}</div>}
          {place && <PlacePasteInput key={recordId} paste={paste} autoFocus={focusPaste} disabled={pending} sourceId={sourceId} titleField={titleField} onOpen={onOpen} />}
          {parent && <div className="aiws-record-row" data-testid="aiws-record-parent">
            <span className="aiws-record-label">{parent.name}</span>
            <RecordRefDisplay field={parent} value={preset[parent.field_id]} variant="name" />
          </div>}
          {visible.length === 0 && <div className="aiws-muted">{t('aiworkspace.data.record.noRequired')}</div>}
          <DraftRecordForm key={round} autoFocusFirst={!focusPaste} prefill={form?.prefill_title_from && titleField ? { from: form.prefill_title_from, title: titleField.field_id } : undefined} fields={visible.map((field) => missing.includes(field.id) ? { ...field, def: { ...field.def, required: true } } : field)} draft={draft} ariaLabel={(name) => t('aiworkspace.data.record.newAria', { name })}
            parts={form || schemaId === PLACE_SCHEMA_ID ? formParts(plan.entries, (title, lat, lon) => <PointDraft title={title} lat={lat} lon={lon} draft={draft} />, (id) => asked.find((f) => f.id === id)) : undefined} />
          {!expanded && visible.length < asked.length && <button type="button" className="aiws-link aiws-record-expand" onClick={() => setExpanded(true)} data-testid="aiws-table-record-expand"><ChevronDown size={15} aria-hidden="true" />{t('aiworkspace.table.record.expandFields')}</button>}
        </div>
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
