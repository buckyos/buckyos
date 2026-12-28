import { useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { peopleOf } from 'buckyos'
import type { FieldDef, Json } from '../api/types'
import { useAiwsText } from '../useAiwsText'
import { PeoplePicker, usePeople } from './people'
import { RelDateEditor } from './RelDateEditor'
import type { RelBase } from './reldates'
import { sameDateValue } from './table/model'
import { CellDisplay } from './table/RecordForm'
import { TablePop, anchorOf, type AnchorRect } from './table/TablePop'
import { RecordRefInput } from './table/recordRefs'
import { ReferenceInput } from './table/TableReference'
import { UNSET, editText, formatValue, parseInput, type Input } from './values'

interface Props {
  def: FieldDef
  value: Json | undefined
  initialText?: string
  /** The base date of the value's table as this reader has it (null: it declares none): a date there is a concrete
   * day or one counted from it. */
  base?: RelBase | null
  /** The table and the record the value belongs to. */
  sourceId?: string
  recordId?: string
  ariaLabel: string
  onCommit: (value: Input) => Promise<boolean>
  onCancel: () => void
  onTab: (back: boolean) => void
}

function focusInput(editor: HTMLSpanElement | null) {
  editor?.querySelector<HTMLElement>('input, select, textarea')?.focus({ preventScroll: true })
}

/** An editor too large for a cell: the value stays in the cell and the editor opens beside it (a sheet on a phone).
 * Leaving it any way but Esc keeps what was entered: `onLeave` after the control in it was left. */
function BesideCell({ label, shown, onLeave, children }: { label: string; shown: ReactNode; onLeave: () => void; children: ReactNode }) {
  const [anchor, setAnchor] = useState<AnchorRect | null>(null)
  const body = useRef<HTMLDivElement>(null)
  const leave = () => {
    const active = document.activeElement
    if (active instanceof HTMLElement && body.current?.contains(active)) active.blur()
    onLeave()
  }
  return (
    <span className="aiws-cell-value aiws-editor-beside" ref={(el) => { if (el && !anchor) setAnchor(anchorOf(el.closest<HTMLElement>('.aiws-td') ?? el)) }}>
      {shown}
      {anchor && <TablePop anchor={anchor} onClose={leave} label={label} testId="aiws-cell-editor-pop"><div ref={body}>{children}</div></TablePop>}
    </span>
  )
}

function PersonEditor({ def, value, ariaLabel, onCommit, onCancel }: { def: FieldDef; value: Json | undefined; ariaLabel: string; onCommit: (ids: string[]) => void; onCancel: () => void }) {
  const people = usePeople()
  const [ids, setIds] = useState(() => peopleOf(value))
  // one person: chosen and written; several: written when the list is left
  return (
    <BesideCell label={ariaLabel} shown={<CellDisplay def={def} value={def.multiple ? ids : ids[0]} shown="" />} onLeave={() => onCommit(ids)}>
      <span onKeyDown={(event) => { if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); onCancel() } }}>
        <PeoplePicker value={ids} multiple={def.multiple} people={people} onChange={(next) => { setIds(next); if (!def.multiple) onCommit(next) }} />
      </span>
    </BesideCell>
  )
}

export function ValueEditor({ def, value, initialText, base, sourceId, recordId, ariaLabel, onCommit, onCancel, onTab }: Props) {
  const { t } = useAiwsText()
  const [startText] = useState(() => editText(def, value))
  const [text, setText] = useState(initialText ?? startText)
  const [error, setError] = useState<string | null>(null)
  const [selected, setSelected] = useState<string[]>(Array.isArray(value) ? value.map(String) : [])
  const settled = useRef(false)

  const cancel = () => {
    if (settled.current) return
    settled.current = true
    onCancel()
  }
  const finish = async (next: Input, back?: boolean) => {
    if (settled.current) return
    if (next === UNSET && def.required && !def.nullable) {
      setError(t('aiworkspace.data.record.required', { name: def.name }))
      return
    }
    settled.current = true
    const input = next === UNSET && def.required && def.nullable ? null : next
    const unchanged = (input === UNSET && value === undefined) || input === value || (Array.isArray(input) && JSON.stringify(input) === JSON.stringify(value))
    if (unchanged) onCancel()
    else if (!await onCommit(input)) return
    if (back !== undefined) onTab(back)
  }
  const commit = (back?: boolean) => {
    if (settled.current) return
    if (def.type === 'multi_select') { void finish(selected.length ? selected : UNSET, back); return }
    if (text === startText) {
      cancel()
      if (back !== undefined) onTab(back)
      return
    }
    const parsed = parseInput(def, text)
    if (!parsed.ok) { setError(parsed.error); return }
    void finish(parsed.value, back)
  }
  const keyDown = (event: KeyboardEvent) => {
    if (event.nativeEvent.isComposing || event.key === 'Process') return
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); cancel() }
    if (event.key === 'Tab') { event.preventDefault(); event.stopPropagation(); if (!event.repeat) commit(event.shiftKey) }
    if (event.key === 'Enter' && (def.type !== 'json' || event.ctrlKey || event.metaKey) && def.type !== 'multi_select' && def.type !== 'select' && def.type !== 'object_ref') {
      event.preventDefault(); event.stopPropagation(); commit()
    }
  }
  if (def.type === 'object_ref' && def.ref_purpose === 'record') {
    // the list of records does not fit a cell: beside it, written when one is chosen
    return (
      <BesideCell label={ariaLabel} shown={<CellDisplay def={def} value={value} shown="" />} onLeave={cancel}>
        <RecordRefInput field={def} value={value} recordId={def.ref_table && def.ref_table === sourceId ? recordId : undefined} onChange={(v) => { void finish(v ?? UNSET) }} onCancel={cancel} />
      </BesideCell>
    )
  }
  if (def.type === 'object_ref' && def.ref_purpose) {
    return <span ref={focusInput} onKeyDown={keyDown}><ReferenceInput field={def} value={value} ariaLabel={ariaLabel} recordId={def.ref_table && def.ref_table === sourceId ? recordId : undefined} onChange={(v) => { void finish(v ?? UNSET) }} onCancel={cancel} /></span>
  }
  if ((def.type === 'date' || def.type === 'datetime') && base && sourceId) {
    return (
      <BesideCell label={ariaLabel} shown={formatValue(def, value, base)} onLeave={cancel}>
        <RelDateEditor type={def.type} value={typeof value === 'string' ? value : null} base={base} sourceId={sourceId} ariaLabel={ariaLabel} initialText={initialText?.replace(/^\s*[dD]/, '')} autoFocus
          onCommit={(next) => { if (sameDateValue(next, value)) cancel(); else void finish(next ?? UNSET) }} onCancel={cancel} />
      </BesideCell>
    )
  }
  if (def.type === 'person') {
    return <PersonEditor def={def} value={value} ariaLabel={ariaLabel} onCancel={cancel}
      onCommit={(ids) => { void finish(ids.length === 0 ? UNSET : def.multiple ? ids : ids[0]) }} />
  }
  return (
    <span ref={focusInput} className={`aiws-editor${def.type === 'json' ? ' aiws-editor-json' : def.type === 'multi_select' ? ' aiws-editor-multi' : ''}`} onKeyDown={keyDown}
      role={def.type === 'multi_select' ? 'group' : undefined} aria-label={def.type === 'multi_select' ? ariaLabel : undefined}>
      {def.type === 'select' || def.type === 'boolean' ? (
        <select aria-label={ariaLabel} defaultValue={value === undefined || value === null ? '' : String(value)} onBlur={cancel}
          onChange={(event) => { const v = event.target.value; void finish(v === '' ? UNSET : def.type === 'boolean' ? v === 'true' : v) }}>
          <option value="">{t('aiworkspace.data.value.notSet')}</option>
          {def.type === 'boolean' ? <><option value="true">{t('aiworkspace.common.yes')}</option><option value="false">{t('aiworkspace.common.no')}</option></>
            : def.options?.map((option) => <option key={option.option_id} value={option.option_id}>{option.label}</option>)}
        </select>
      ) : def.type === 'multi_select' ? (
        <>
          {def.options?.map((option) => (
            <label key={option.option_id}>
              <input type="checkbox" checked={selected.includes(option.option_id)}
                onChange={(event) => setSelected(event.target.checked ? [...selected, option.option_id] : selected.filter((id) => id !== option.option_id))} />
              {option.label}
            </label>
          ))}
          <button type="button" onClick={() => commit()}>{t('aiworkspace.common.ok')}</button>
          <button type="button" onClick={cancel}>{t('aiworkspace.common.cancel')}</button>
        </>
      ) : def.type === 'json' ? (
        <textarea aria-label={ariaLabel} rows={Math.min(12, Math.max(3, text.split('\n').length))} value={text} spellCheck={false}
          onChange={(event) => { setText(event.target.value); setError(null) }} onBlur={() => commit()} />
      ) : (
        <input aria-label={ariaLabel} type={def.type === 'date' ? 'date' : def.type === 'datetime' ? 'datetime-local' : 'text'}
          inputMode={def.type === 'number' || def.type === 'decimal' ? 'decimal' : undefined}
          placeholder={def.type === 'currency' && def.currency ? def.currency : undefined}
          value={text} onChange={(event) => { setText(event.target.value); setError(null) }} onBlur={() => commit()} />
      )}
      {error && <span className="aiws-error" role="alert">{error}</span>}
    </span>
  )
}
