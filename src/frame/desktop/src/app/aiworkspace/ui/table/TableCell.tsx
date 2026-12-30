import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent, type RefObject } from 'react'
import { ChevronRight, ExternalLink, MessageSquare, MessageSquarePlus, Plus } from 'lucide-react'
import type { TableGridProps } from './TableGrid'
import { ReferenceDisplay } from './TableReference'
import type { FieldDef, QueryRow } from '../../api/types'
import { contactRecordHref } from '../../links'
import { EDIT_STATE_LABEL } from '../../state/edits'
import { useEdit, useStore, type AnnotationMark } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { ConflictBox } from './ConflictBox'
import { ValueEditor } from '../ValueEditor'
import { UNSET, emptyInput, formatValue, type Input } from '../values'
import { cellAnchor, cellEditId, isCopyKey, shownValue, writeCell, writeOperation } from './model'
import { FootprintMedia } from './FootprintMedia'
import { localTime } from './footprints'
import { footprintActionKey } from './appearance'
import { CellDisplay } from './RecordForm'

const ARROWS: Record<string, [number, number]> = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] }

interface TableCellProps extends TableGridProps {
  duration?: number
  field: FieldDef
  row: QueryRow
  rowIndex: number
  colIndex: number
  width: number
  /** Kept in place while the rest scrolls sideways (a phone's first column): its left offset. */
  sticky: number | null
  onNavigate: (row: number, col: number) => void
  onTab: (row: number, col: number, back: boolean) => void
  onExit: () => void
  activeColumn: boolean
  resizeColumn?: (e: PointerEvent<HTMLElement>) => void
  annotation?: AnnotationMark
  /** Alt+Shift+→ / ← on a cell of a tree's row. */
  onTreeKey?: (recordId: string, action: 'indent' | 'outdent') => void
}

export function TableCell({ footprint, duration, onOpen, onCopyCell, showHandles, annotatedRecords, pager, sourceId, field, row, rowIndex, colIndex, onNavigate, onTab, onExit, activeColumn, resizeColumn, compact, activateCells, width, sticky, editable: canEdit, resultTable, annotation, onAnnotate, onActivateAnnotation, phone, phoneCell, onPhoneCell, onPhoneEdit, base, tree, onTreeKey }: TableCellProps) {
  const { t } = useAiwsText()
  const store = useStore()
  const editId = cellEditId(sourceId, row.record_id, field.field_id)
  const entry = useEdit(editId)
  // The rev the user saw when the edit began: a change that arrives while typing must conflict, not be overwritten.
  const [editing, setEditing] = useState<{ baseRev: number; text?: string } | null>(null)
  /** A tick box shows the click at once; the write follows (and the stored value takes over when it lands). */
  const [ticked, setTicked] = useState<boolean | null>(null)
  const value = row.values[field.field_id]
  const meta = row.meta?.[field.field_id]
  const pending = entry && entry.state !== 'committed' && entry.hasMine
  // When the inline editor closes by Enter/Escape focus would fall to <body>: give it back to the cell.
  const valueRef = useRef<HTMLButtonElement | HTMLInputElement | HTMLDivElement>(null)
  const wasEditing = useRef(false)
  useEffect(() => {
    if (editing) { wasEditing.current = true; return }
    if (!wasEditing.current) return
    wasEditing.current = false
    if (document.activeElement === document.body || document.activeElement === null) valueRef.current?.focus({ preventScroll: true })
  }, [editing])

  const write = (input: Input, baseRev: number) => writeCell(store, pager, sourceId, field, row.record_id, input, baseRev)

  const mine = entry?.mine === null ? emptyInput(field) : entry?.mine
  const current = pending ? (mine === UNSET ? undefined : mine) : value
  const allowsInput = !field.submitter && (field.type !== 'object_ref' || Boolean(field.ref_purpose))
  const editable = canEdit && allowsInput
  const opens = footprint && !canEdit && !field.ref_purpose
  const disabled = !(opens || editable || (activateCells && allowsInput))
  const shown = shownValue(field, pending ? current : value, base, phone)
  // a date of a table with a base date takes what is typed (`-3`, `D0 9:15`); a plain date has its picker only
  const dated = field.type === 'date' || field.type === 'datetime'
  const place = colIndex === 0 && tree ? row.tree : undefined
  const selectedOnPhone = phone && phoneCell?.recordId === row.record_id && phoneCell.fieldId === field.field_id
  const startEdit = (text?: string) => {
    if (!editable || editing) return
    setEditing({ baseRev: row.revs[field.field_id] ?? 0, ...(text !== undefined ? { text } : {}) })
  }
  const tap = () => {
    if (opens) { onOpen(row.record_id); return }
    if (!editable) return
    if (!phone) { startEdit(); return }
    const cell = { recordId: row.record_id, fieldId: field.field_id }
    onPhoneCell(cell)
    onPhoneEdit(cell)
  }
  // arrows move between cells; a typed character starts editing with it (a spreadsheet's habit, 流式页交互改进 §5.3)
  const onCellKey = (event: ReactKeyboardEvent<HTMLElement>) => {
    const arrow = ARROWS[event.key]
    if (onTreeKey && event.altKey && event.shiftKey && !event.ctrlKey && !event.metaKey && (event.key === 'ArrowRight' || event.key === 'ArrowLeft')) {
      event.preventDefault(); event.stopPropagation()
      if (!event.repeat) onTreeKey(row.record_id, event.key === 'ArrowRight' ? 'indent' : 'outdent')
      return
    }
    if (arrow && !event.altKey && !event.ctrlKey && !event.metaKey) { event.preventDefault(); onNavigate(rowIndex + arrow[0], colIndex + arrow[1]); return }
    if (event.key === 'Tab' && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault(); event.stopPropagation()
      if (!event.repeat) onTab(rowIndex, colIndex, event.shiftKey)
      return
    }
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); onExit(); return }
    // the focused cell's value; words the user selected are the browser's to copy
    if (onCopyCell && isCopyKey(event) && document.getSelection()?.isCollapsed !== false) {
      event.preventDefault(); event.stopPropagation()
      if (!event.repeat) onCopyCell(row.record_id, field.field_id)
      return
    }
    if ((event.key === 'Backspace' || event.key === 'Delete') && editable && value !== undefined) {
      event.preventDefault()
      if (field.required && !field.nullable) store.notify('error', t('aiworkspace.data.record.required', { name: field.name }))
      else void write(emptyInput(field), row.revs[field.field_id] ?? 0)
      return
    }
    if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey && !event.nativeEvent.isComposing && editable
      && field.type !== 'boolean' && field.type !== 'select' && field.type !== 'multi_select' && field.type !== 'object_ref' && field.type !== 'person' && !(dated && !base)) {
      event.preventDefault()
      startEdit(event.key)
    }
  }
  const href = contactRecordHref(field.field_id, current)
  const cellAttrs = { 'data-row': rowIndex, 'data-col': colIndex, tabIndex: compact ? -1 : 0, 'aria-label': `${field.name} ${row.record_id}` }

  return (
    <div
      className={`aiws-td${sticky !== null ? ' is-sticky' : ''}${selectedOnPhone ? ' is-picked' : ''}${activeColumn ? ' is-selected-column' : ''}`}
      role="gridcell"
      data-record-id={row.record_id} data-field-id={field.field_id} aria-colindex={colIndex + 1} aria-label={field.name}
      style={{ width, ...(sticky !== null ? { left: sticky } : {}) }}
      data-testid={`aiws-cell-${row.record_id}-${field.field_id}`}
      data-state={entry?.state ?? 'clean'}
      data-editable={editable ? 'true' : 'false'}
      data-type={field.type}
      aria-selected={phone ? selectedOnPhone : undefined}
      onClick={(event) => { if (event.target === event.currentTarget && (editable || opens)) valueRef.current?.click() }}
    >
      {place && (
        <span className="aiws-tree-lead" style={{ '--aiws-tree-depth': place.depth } as CSSProperties}>
          {place.has_children ? (
            <button type="button" className="aiws-tree-fold" tabIndex={-1} aria-expanded={!tree!.folded(row)} data-testid={`aiws-tree-fold-${row.record_id}`}
              aria-label={t(tree!.folded(row) ? 'aiworkspace.table.tree.unfold' : 'aiworkspace.table.tree.fold', { name: shown || row.record_id })}
              onClick={(event) => { event.stopPropagation(); tree!.onFold(row) }}><ChevronRight size={14} aria-hidden="true" /></button>
          ) : <span className="aiws-tree-fold" aria-hidden="true" />}
        </span>
      )}
      {editing ? (
        <ValueEditor
          def={field}
          value={value}
          initialText={editing.text}
          base={base}
          sourceId={sourceId}
          recordId={row.record_id}
          ariaLabel={`${field.name} ${row.record_id}`}
          onCancel={() => setEditing(null)}
          onCommit={async (input) => { const ok = await write(input, editing.baseRev); setEditing(null); return ok }}
          onTab={(back) => onTab(rowIndex, colIndex, back)}
        />
      ) : field.type === 'boolean' ? (
        <label className="aiws-cell-check">
          <input ref={valueRef as RefObject<HTMLInputElement>} type="checkbox" checked={ticked ?? current === true} aria-disabled={disabled} {...cellAttrs}
            onChange={(event) => { if (!editable) return; const next = event.target.checked; setTicked(next); void write(next, row.revs[field.field_id] ?? 0).finally(() => setTicked(null)) }} onKeyDown={onCellKey} />
        </label>
      ) : field.ref_purpose ? (
        <div ref={valueRef as RefObject<HTMLDivElement>} role="button" aria-disabled={disabled} className="aiws-cell-value aiws-ref-value" onClick={tap}
          onKeyDown={(event) => { if (event.target !== event.currentTarget) return; if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); tap() } else onCellKey(event) }} {...cellAttrs}><ReferenceDisplay field={field} value={current} /></div>
      ) : href && !editable ? (
        <a href={href} target="_blank" rel="noreferrer" className="aiws-cell-value" onKeyDown={onCellKey} {...cellAttrs}>{shown}</a>
      ) : (
        <button ref={valueRef as RefObject<HTMLButtonElement>} type="button" className={'aiws-cell-value' + (opens ? ' aiws-foot-cell' : '')} aria-disabled={disabled} onClick={tap} onKeyDown={onCellKey} title={editable ? shown || undefined : undefined} {...cellAttrs}>
          {opens && field.field_id === 'stamp' && typeof value === 'string' ? <span className="aiws-foot-stamp"><FootprintMedia key={value} stamp id={value} /></span>
            : opens && field.field_id === 'place_name' ? <span><strong>{shown}</strong>{duration !== undefined &&
              <small>{t('aiworkspace.foot.stay', { hours: Math.floor(duration/3600000), minutes: Math.floor(duration/60000)%60 })}</small>}</span>
            : opens && field.field_id === 'occurred_at' ? <FootprintTime row={row} />
            : opens && field.field_id === 'kind' ? t(footprintActionKey(value))
            : <CellDisplay def={field} value={current} shown={shown} />}
        </button>
      )}
      {place && tree?.onAddChild && !editing && !phone && (
        <button type="button" className="aiws-tree-add" tabIndex={-1} aria-label={t('aiworkspace.table.tree.addChildOf', { name: shown || row.record_id })} title={t('aiworkspace.table.tree.addChild')}
          data-testid={`aiws-tree-add-${row.record_id}`} onClick={(event) => { event.stopPropagation(); tree.onAddChild?.(row.record_id) }}><Plus size={14} aria-hidden="true" /></button>
      )}
      {resizeColumn && !editing && <span className="aiws-grid-resize is-column" aria-hidden="true" onPointerDown={resizeColumn} />}
      {!editing && href && editable && <a href={href} target="_blank" rel="noreferrer" aria-label={t('aiworkspace.blockui.openLink')}><ExternalLink size={14} /></a>}
      {!editing && meta?.derived && !resultTable && (
        <span className="aiws-chip aiws-chip-derived" data-testid="aiws-derived" title={t('aiworkspace.data.cell.derivedBy', { program: meta.derived.program ?? t('aiworkspace.data.cell.processingProgram') })}>
          {t('aiworkspace.data.cell.derived')}
        </span>
      )}
      {!editing && meta?.manual_override && <span className="aiws-chip aiws-chip-warn" data-testid="aiws-manual-override" title={t('aiworkspace.data.cell.manualOverrideTitle')}>{t('aiworkspace.data.cell.manualOverride')}</span>}
      {!editing && annotation && (
        <button type="button" className="aiws-chip aiws-chip-note" title={annotation.payload.body} data-testid="aiws-cell-annotation"
          {...{ [`data-anno-${annotation.entityId}`]: '' }} onClick={() => onActivateAnnotation?.(annotation.entityId)}>{t('aiworkspace.data.cell.annotation')}</button>
      )}
      {!editing && onAnnotate && !annotation && !phone && (
        <button type="button" className="aiws-cell-annotate" title={t('aiworkspace.table.cell.comment')} aria-label={t('aiworkspace.table.cell.commentAria', { field: field.name, record: row.record_id })}
          onClick={() => onAnnotate(cellAnchor(sourceId, field, row))}><MessageSquarePlus size={14} aria-hidden="true" /></button>
      )}
      {entry && !editing && (
        <span className={`aiws-state aiws-state-${entry.state}`} data-testid="aiws-edit-state" title={entry.detail}>{EDIT_STATE_LABEL[entry.state]}</span>
      )}
      {entry && entry.state === 'needs_attention' && !editing && editable && (
        <ConflictBox
          store={store}
          editId={editId}
          theirs={entry.hasTheirs ? formatValue(field, entry.theirs, base) || t('aiworkspace.data.value.notSet') : null}
          mine={entry.hasMine ? (mine === UNSET ? t('aiworkspace.data.value.cleared') : formatValue(field, mine, base)) : null}
          detail={entry.detail ?? ''}
          onKeepMine={entry.hasMine && entry.currentRev !== undefined ? () => { void write(mine === UNSET || mine === undefined ? UNSET : mine, entry.currentRev ?? 0) } : undefined}
          onEditAgain={entry.hasMine ? () => {
            // Start a new edit from my kept input, based on what is current now.
            const mineText = entry.mine === null || entry.mine === undefined ? '' : typeof entry.mine === 'object' ? '' : String(entry.mine)
            setEditing({ baseRev: entry.currentRev ?? row.revs[field.field_id] ?? 0, text: mineText })
          } : undefined}
        />
      )}
      {entry && entry.state === 'unsaved' && entry.unknownKey && !editing && (
        <button type="button" className="aiws-link" onClick={() => {
          const input: Input = mine === undefined ? UNSET : mine
          void store.retry({ editId, label: entry.label, mine: entry.mine, hasMine: true, operations: [writeOperation(sourceId, field, row.record_id, input, 0)] }, entry.unknownKey ?? '')
        }}>{t('aiworkspace.common.retry')}</button>
      )}
      {!editing && showHandles && colIndex === 0 && annotatedRecords.has(row.record_id) && (
        <MessageSquare size={13} className="aiws-table-record-note-icon" aria-label={t('aiworkspace.table.record.hasComments')} />
      )}
    </div>
  )
}

function FootprintTime({ row }: { row: QueryRow }) {
  const tz = String(row.values.tz ?? 'UTC')
  const ms = Date.parse(String(row.values.occurred_at))
  let clock
  try { clock = localTime(ms, tz) } catch { return String(row.values.occurred_at) }
  return <time>{clock.slice(0, 10)}<small>{clock.slice(11, 19)} · {tz}</small></time>
}
