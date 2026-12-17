/* eslint-disable react-refresh/only-export-components -- the record form, its field controls and their hooks */
/* The record form (UI 框架 PRD §7.3, §7.5): every field of one record, one above the other, each with the control of its
 * type — a date picker, a list of options, a number keyboard, a tick box. Each field is written on its own when it is
 * left (or chosen), exactly like a cell of the grid: one undoable Commit guarded by the version seen when the edit began,
 * the save state and a conflict shown under the field. The same form edits a table's record and a `buckyos.record`. A
 * new record's form collects the values and the host writes them in one Commit. */

import { Fragment, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import type { FormDef } from '@controls/tabledefs'
import { useRecords } from '../controls/data/records'
import type { Json, OptionDef } from '../../api/types'
import { EDIT_STATE_LABEL, type EditEntry } from '../../state/edits'
import { useEdit, useEntity, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { ReferenceDisplay, ReferenceInput } from './TableReference'
import { ConflictBox } from './ConflictBox'
import { UNSET, emptyInput, formatValue, type Input, type ValueDef } from '../values'
import { inputOf, isEmptyRaw, rawOf, sameDateValue, sameRaw, toneOf, type Raw } from './model'
import { parseRelativeInput, peopleOf, recordRef, recordRefId } from 'buckyos'
import { Faces, PeoplePicker, usePeople } from '../people'
import { RelDateEditor } from '../RelDateEditor'
import type { RelBase } from '../reldates'
import { optionPillStyle, StatusIcon, statusScope, useOptionImages } from '../statusLook'
import { RecordPicker, RecordRefDisplay } from './recordRefs'
import { TablePop, usePop } from './TablePop'

export function OptionIcon({ option, size = 14 }: { option: OptionDef; size?: number }) {
  const imageId = option.icon && typeof option.icon === 'object' ? option.icon.entity_id : undefined
  const image = useEntity(imageId ?? '')
  const readable = image?.capabilities.includes('read') && !image.deleted && image.type_id === 'buckyos.asset-ref' && image.media_type?.startsWith('image/')
  const images = useOptionImages(readable ? [option] : undefined)
  if (imageId && (!readable || !images.has(imageId))) return null
  return <StatusIcon scope={statusScope(option.option_id, option, undefined, images)} size={size} />
}

/** The value as a page shows it: option pills, or text. */
export function CellDisplay({ def, value, shown }: { def: ValueDef; value: Json | undefined; shown: string }) {
  const { t } = useAiwsText()
  if (def.type === 'object_ref') return <ReferenceDisplay field={def} value={value} />
  if (def.type === 'person') return <PeopleDisplay value={value} />
  if ((def.type === 'select' || def.type === 'multi_select') && value !== undefined && value !== null) {
    const ids = Array.isArray(value) ? value.map(String) : [String(value)]
    const known = (def.options ?? []).filter((option) => ids.includes(option.option_id))
    const unknown = ids.filter((id) => !(def.options ?? []).some((option) => option.option_id === id))
    return (
      <span className="aiws-pills">
        {known.map((option) => <span key={option.option_id} className="aiws-pill" data-tone={toneOf(option.option_id)} data-color={option.color} style={optionPillStyle(option)}>{option.icon && <OptionIcon option={option} />}<span className="aiws-pill-label">{option.label}</span></span>)}
        {unknown.map((id) => <span key={id} className="aiws-pill" data-tone="0">{t('aiworkspace.data.value.unknownOption', { id })}</span>)}
      </span>
    )
  }
  return <>{shown || <span className="aiws-muted">&nbsp;</span>}</>
}

/** The people of a `person` value: their faces, and the name beside a single one. */
export function PeopleDisplay({ value }: { value: Json | undefined }) {
  const people = usePeople()
  const ids = peopleOf(value)
  if (ids.length === 0) return <span className="aiws-muted">&nbsp;</span>
  return <Faces ids={ids} people={people} names />
}

export interface FormField {
  /** Field id or property key. */
  id: string
  name: string
  def: ValueDef
  value: Json | undefined
  rev: number
  /** The save-state entry this field's writes use (the same as the grid's cell). */
  editId: string
  /** Why the field cannot be edited here, or null. */
  locked: string | null
  /** Shown instead of the value and never edited (a contact's link for a reader who cannot edit). */
  display?: ReactNode
  /** Drawn instead of the type's control: the host edits the value itself (a tree's parent, shown as its path). */
  control?: ReactNode
  /** The base date of the value's table as this reader has it (null: it declares none): a date is then a concrete
   * day or one counted from it. */
  base?: RelBase | null
  /** The table and the record the value belongs to. */
  sourceId?: string
  recordId?: string
  testId: string
}

export type FieldWrite = (field: FormField, input: Input, baseRev: number) => Promise<unknown>

/** One field being edited in place: what is typed stays until it is left, the version is the one seen when it began. */
export function useLiveValue(field: FormField, write: FieldWrite) {
  const { t } = useAiwsText()
  const entry = useEdit(field.editId)
  const pending = Boolean(entry && entry.state !== 'committed' && entry.hasMine)
  const mine = entry?.mine === null ? emptyInput(field.def) : entry?.mine
  const current = pending ? (mine === UNSET ? undefined : mine) : field.value
  const [draft, setDraft] = useState<Raw | null>(null)
  const [error, setError] = useState<string | null>(null)
  const base = useRef<number | null>(null)
  // what was last written or cancelled: a late blur (the control removed, Enter then leaving) must not write it again
  const settled = useRef<{ raw: Raw } | 'cancelled' | null>(null)
  const stored = rawOf(field.def, current)
  const raw = draft ?? stored
  const begin = () => { if (base.current === null) base.current = field.rev }
  const change = (next: Raw) => { begin(); settled.current = null; setDraft(next); setError(null) }
  /** Write `next` (the typed text by default); false when it was refused here (cannot be shaped, required). */
  const commit = (next: Raw = raw): boolean => {
    const done = settled.current
    if (done === 'cancelled' || (done && sameRaw(done.raw, next))) return true
    const rev = base.current ?? field.rev
    base.current = null
    if (sameRaw(next, stored)) { if (draft !== null) { setDraft(null); setError(null) } return true }
    const parsed = inputOf(field.def, next)
    if (!parsed.ok) { setDraft(next); setError(parsed.error); base.current = rev; return false }
    if (parsed.value === UNSET && field.def.required) { setDraft(next); setError(t('aiworkspace.data.record.required', { name: field.name })); base.current = rev; return false }
    settled.current = { raw: next }
    setDraft(null)
    setError(null)
    void write(field, parsed.value, rev)
    return true
  }
  /** Take back what is typed; true when there was something to take back. */
  const cancel = (): boolean => { const had = draft !== null || error !== null; base.current = null; settled.current = 'cancelled'; setDraft(null); setError(null); return had }
  /** After a conflict: my kept input again, based on what is current now. */
  const editAgain = (from: EditEntry) => {
    base.current = from.currentRev ?? field.rev
    settled.current = null
    setDraft(rawOf(field.def, from.mine === null ? undefined : from.mine))
  }
  return { entry, current, mine, raw, draft, error, begin, change, commit, cancel, editAgain } as const
}

/** A stored date as the relative editor takes it, from what a control holds (the text `editText` gives). */
function storedDate(type: 'date' | 'datetime', raw: Raw): string | null {
  const text = typeof raw === 'string' ? raw : ''
  return parseRelativeInput(type, text) ?? (text || null)
}

/** People chosen in a list beside the field: one person is written when chosen, several when the list is closed. */
export function PersonControl({ def, raw, ariaLabel, disabled, id, onPick, inline }: { inline?: boolean; def: ValueDef; raw: Raw; ariaLabel: string; disabled?: boolean; id?: string; onPick: (raw: string) => void }) {
  const { t } = useAiwsText()
  const directory = usePeople()
  const spec = (def as ValueDef & Pick<FormDef, 'person_source'>).person_source
  const { snapshot } = useRecords(spec?.source?.entity_id)
  const me = useStore().session.info().did
  const names = new Map<string, string>()
  if (spec) {
    for (const row of snapshot.rows) {
      const did = row.values[spec.did]
      const name = row.values[spec.name]
      if (typeof did === 'string' && did.startsWith('did:')) names.set(did, typeof name === 'string' ? name : did)
    }
    for (const p of directory.candidates) if (p.id.startsWith('did:')) names.set(p.id, p.name)
    if (me && !names.has(me)) names.set(me, directory.nameOf(me))
  }
  const people = spec ? { ...directory, candidates: [...names].map(([id, name]) => ({ id, name: name === id ? id : name + ' · ' + id, kind: 'user' })),
    nameOf: (id: string) => names.get(id) ?? directory.nameOf(id) } : directory
  const pops = usePop<'people'>()
  const stored = (typeof raw === 'string' ? raw : '').split(';').map((part) => part.trim()).filter(Boolean)
  const [picked, setPicked] = useState<string[] | null>(null)
  const latest = useRef<string[] | null>(null)
  const ids = picked ?? stored
  const pick = (next: string[]) => { latest.current = next; setPicked(next) }
  const close = () => {
    const next = latest.current
    latest.current = null
    pops.close()
    setPicked(null)
    if (next && (inline || next.join('; ') !== stored.join('; '))) onPick(next.join('; '))
  }
  if (inline) return <>
    <PeoplePicker value={ids} multiple={def.multiple} people={people} onChange={pick} onDone={close} />
    {def.multiple && <button className="is-primary" type="button" disabled={!picked} onClick={close}>{t('aiworkspace.common.save')}</button>}
  </>
  return (
    <>
      <button id={id} type="button" className="aiws-field-input aiws-field-pick" aria-label={ariaLabel} aria-haspopup="listbox" disabled={disabled} data-testid="aiws-field-people"
        onClick={(event) => pops.open('people', event.currentTarget)}>
        {ids.length > 0 ? <Faces ids={ids} people={people} max={5} names /> : <span className="aiws-muted">{t('aiworkspace.data.value.notSet')}</span>}
      </button>
      {pops.pop && (
        <TablePop anchor={pops.pop.anchor} onClose={close} label={ariaLabel} testId="aiws-field-people-pop">
          <PeoplePicker value={ids} multiple={def.multiple} people={people} onChange={pick} onDone={close} />
        </TablePop>
      )}
    </>
  )
}

/** A record of a table chosen in a list beside the field. */
function RecordRefControl({ def, raw, ariaLabel, disabled, id, recordId, onPick, suggestTitle }: { def: ValueDef; raw: Raw; ariaLabel: string; disabled?: boolean; id?: string; recordId?: string; onPick: (raw: string) => void; suggestTitle?: (title: string) => void }) {
  const { t } = useAiwsText()
  const pops = usePop<'record'>()
  const value = typeof raw === 'string' && raw ? JSON.parse(raw) as Json : undefined
  const table = def.ref_table ?? ''
  const current = recordRefId(value, table)
  return (
    <>
      <button id={id} type="button" className="aiws-field-input aiws-field-pick" aria-label={ariaLabel} aria-haspopup="listbox" disabled={disabled || !table} data-testid="aiws-field-record"
        onClick={(event) => pops.open('record', event.currentTarget)}>
        {current ? <RecordRefDisplay field={def} value={value} variant="name" /> : <span className="aiws-muted">{t('aiworkspace.data.value.notSet')}</span>}
      </button>
      {current && <RecordRefDisplay field={def} value={value} variant="link" />}
      {pops.pop && (
        <TablePop anchor={pops.pop.anchor} onClose={pops.close} label={ariaLabel} testId="aiws-field-record-pop">
          <RecordPicker create tableId={table} value={current} noneLabel={t('aiworkspace.data.value.notSet')} moving={recordId ? [recordId] : undefined}
            onPick={(next, title) => { pops.close(); onPick(next ? JSON.stringify(recordRef(table, next)) : ''); if (title) suggestTitle?.(title) }} />
        </TablePop>
      )}
    </>
  )
}

interface ControlProps {
  inline?: boolean
  def: ValueDef
  raw: Raw
  ariaLabel: string
  /** The base date of the value's table as this reader has it: with one a date is edited as concrete or relative. */
  base?: RelBase | null
  /** The table and the record the value belongs to. */
  sourceId?: string
  recordId?: string
  disabled?: boolean
  autoFocus?: boolean
  id?: string
  onFocus?: () => void
  onChange: (raw: Raw) => void
  /** A typed value is left (blur, Enter); a choice is made (select, tick, option). */
  onCommit: (raw: Raw) => void
  /** Esc: true when it took something back (the key goes no further), false to let it close what holds the control. */
  onCancel?: () => boolean
  /** Choices are kept until the host commits (a new record's form). */
  deferChoices?: boolean
  suggestTitle?: (title: string) => void
}

/** The control of a value type: what a phone needs to enter it (date picker, number keyboard, option list, tick box). */
export function ValueControl({ inline, def, raw, ariaLabel, base, sourceId, recordId, disabled, autoFocus, id, onFocus, onChange, onCommit, onCancel, deferChoices, suggestTitle }: ControlProps) {
  const { t } = useAiwsText()
  const choose = (next: Raw) => { onChange(next); if (!deferChoices) onCommit(next) }
  if ((def.type === 'date' || def.type === 'datetime') && base && sourceId) {
    const stored = storedDate(def.type, raw)
    return (
      <div onFocus={onFocus}>
        <RelDateEditor key={stored ?? ''} type={def.type} value={stored} base={base} sourceId={sourceId} ariaLabel={ariaLabel} disabled={disabled} autoFocus={autoFocus}
          onCommit={(next) => { if (!sameDateValue(next, stored)) { onChange(next ?? ''); onCommit(next ?? '') } }} onCancel={onCancel ? () => { onCancel() } : undefined} />
      </div>
    )
  }
  if (def.type === 'person') return <PersonControl inline={inline} def={def} raw={raw} ariaLabel={ariaLabel} disabled={disabled} id={id} onPick={choose} />
  if (def.type === 'object_ref' && def.ref_purpose === 'record') {
    return <RecordRefControl def={def} raw={raw} ariaLabel={ariaLabel} disabled={disabled} id={id} recordId={def.ref_table && def.ref_table === sourceId ? recordId : undefined} onPick={choose} suggestTitle={suggestTitle} />
  }
  if (def.type === 'boolean') {
    return (
      <label className="aiws-field-check">
        <input id={id} type="checkbox" aria-label={ariaLabel} checked={raw === 'true'} disabled={disabled} autoFocus={autoFocus} onFocus={onFocus}
          onChange={(event) => choose(event.target.checked ? 'true' : 'false')} />
        <span>{raw === 'true' ? t('aiworkspace.common.yes') : raw === 'false' ? t('aiworkspace.common.no') : t('aiworkspace.data.value.notSet')}</span>
      </label>
    )
  }
  if (def.type === 'select') {
    if (inline) return <div className="aiws-card-options" role="listbox" aria-label={ariaLabel}>
      {(def.options ?? []).map(option => <button key={option.option_id} type="button" role="option" aria-selected={option.option_id === raw}
        onClick={() => choose(option.option_id)}><CellDisplay def={def} value={option.option_id} shown={option.label} /></button>)}
      {!def.required && <button type="button" role="option" aria-selected={!raw} onClick={() => choose('')}>{t('aiworkspace.data.value.notSet')}</button>}
    </div>
    const active = def.options?.find(o => o.option_id === raw)
    return <>
      {active?.icon && <OptionIcon option={active} />}
      <select style={optionPillStyle(active)} id={id} className="aiws-field-input" aria-label={ariaLabel} value={typeof raw === 'string' ? raw : ''} disabled={disabled} autoFocus={autoFocus} onFocus={onFocus}
        onChange={(event) => choose(event.target.value)}>
        <option value="">{t('aiworkspace.data.value.notSet')}</option>
        {(def.options ?? []).map((option) => <option key={option.option_id} value={option.option_id}>{option.label}</option>)}
      </select>
    </>
  }
  if (def.type === 'multi_select') {
    const ids = Array.isArray(raw) ? raw : []
    return (
      <span className="aiws-field-options" role="group" aria-label={ariaLabel}>
        {(def.options ?? []).map((option, index) => {
          const on = ids.includes(option.option_id)
          return (
            <button key={option.option_id} type="button" className="aiws-field-option" style={on ? optionPillStyle(option) : undefined} data-tone={toneOf(option.option_id)} aria-pressed={on} disabled={disabled} autoFocus={autoFocus && index === 0} onFocus={onFocus}
              onClick={() => choose(on ? ids.filter((x) => x !== option.option_id) : [...ids, option.option_id])}>{option.icon && <OptionIcon option={option} />}{option.label}</button>
          )
        })}
        {(def.options ?? []).length === 0 && <span className="aiws-muted">{t('aiworkspace.table.form.noOptions')}</span>}
      </span>
    )
  }
  if (def.type === 'object_ref') {
    return <ReferenceInput field={def} disabled={disabled} ariaLabel={ariaLabel} autoFocus={autoFocus} value={typeof raw === 'string' && raw ? JSON.parse(raw) as Json : undefined}
      onChange={(value) => choose(value === undefined ? '' : JSON.stringify(value))} />
  }
  const text = typeof raw === 'string' ? raw : ''
  const keys = (event: React.KeyboardEvent<HTMLInputElement | HTMLTextAreaElement>, multiline: boolean) => {
    if (event.key === 'Escape' && onCancel?.()) { event.preventDefault(); event.stopPropagation() }
    if (event.key === 'Enter' && (!multiline || event.ctrlKey || event.metaKey) && !event.nativeEvent.isComposing) { event.preventDefault(); onCommit(text) }
  }
  if (def.type === 'json') {
    return (
      <textarea id={id} className="aiws-field-input" aria-label={ariaLabel} rows={Math.min(10, Math.max(3, text.split('\n').length))} value={text} spellCheck={false} disabled={disabled} autoFocus={autoFocus}
        onFocus={onFocus} onChange={(event) => onChange(event.target.value)} onBlur={() => onCommit(text)} onKeyDown={(event) => keys(event, true)} />
    )
  }
  const numeric = def.type === 'number' || def.type === 'decimal'
  return (
    <input id={id} className="aiws-field-input" aria-label={ariaLabel} value={text} disabled={disabled} autoFocus={autoFocus}
      type={def.type === 'date' ? 'date' : def.type === 'datetime' ? 'datetime-local' : 'text'}
      inputMode={numeric ? 'decimal' : undefined} enterKeyHint="done"
      placeholder={def.type === 'currency' && def.currency ? def.currency : undefined}
      onFocus={onFocus} onChange={(event) => onChange(event.target.value)} onBlur={() => onCommit(text)} onKeyDown={(event) => keys(event, false)} />
  )
}

/** The save state and, on a conflict, both values with the choices (the grid's conflict box). */
export function EditState({ field, live, write }: { field: FormField; live: ReturnType<typeof useLiveValue>; write: FieldWrite }) {
  const { t } = useAiwsText()
  const store = useStore()
  const { entry } = live
  if (!entry) return null
  const show = (value: Json | undefined) => formatValue(field.def, value, field.base)
  return (
    <>
      <span className={`aiws-state aiws-state-${entry.state}`} data-testid="aiws-edit-state" title={entry.detail}>{EDIT_STATE_LABEL[entry.state]}</span>
      {entry.state === 'needs_attention' && field.locked === null && (
        <ConflictBox
          store={store}
          editId={field.editId}
          theirs={entry.hasTheirs ? show(entry.theirs) || t('aiworkspace.data.value.notSet') : null}
          mine={entry.hasMine ? (live.mine === UNSET ? t('aiworkspace.data.value.cleared') : show(live.mine)) : null}
          detail={entry.detail ?? ''}
          onKeepMine={entry.hasMine && entry.currentRev !== undefined ? () => { void write(field, live.mine === undefined ? UNSET : live.mine, entry.currentRev ?? 0) } : undefined}
          onEditAgain={entry.hasMine ? () => live.editAgain(entry) : undefined}
        />
      )}
    </>
  )
}

function FieldLabel({ field, htmlFor }: { field: { name: string; def: ValueDef }; htmlFor?: string }) {
  const { t } = useAiwsText()
  return (
    <label className="aiws-record-label" htmlFor={htmlFor}>
      {field.name}{field.def.required && <span className="aiws-required" title={t('aiworkspace.table.form.requiredTitle')} aria-hidden="true"> *</span>}
    </label>
  )
}

/** One field of an existing record, edited in place. */
export function LiveField({ field, write, autoFocus, inline, onUnchanged }: { field: FormField; write: FieldWrite; autoFocus?: boolean; inline?: boolean; onUnchanged?: () => void }) {
  const live = useLiveValue(field, write)
  const id = `aiws-f-${field.editId.replace(/[^\w-]/g, '_')}`
  const shown = formatValue(field.def, live.current, field.base)
  return (
    <div className="aiws-record-row" data-testid={field.testId} data-state={live.entry?.state ?? 'clean'} data-type={field.def.type}>
      <FieldLabel field={field} htmlFor={field.locked === null && !field.display ? id : undefined} />
      <div className="aiws-record-control">
        {field.display !== undefined ? <span className="aiws-record-value">{field.display}</span>
          : field.locked !== null ? <span className="aiws-record-value" title={field.locked || undefined}><CellDisplay def={field.def} value={live.current} shown={shown} /></span>
            : field.control !== undefined ? field.control
              : <ValueControl inline={inline} id={id} def={field.def} raw={live.raw} ariaLabel={field.name} base={field.base} sourceId={field.sourceId} recordId={field.recordId} autoFocus={autoFocus} onFocus={live.begin} onChange={live.change} onCommit={(raw) => { if (live.commit(raw) && sameRaw(raw, live.raw)) onUnchanged?.() }} onCancel={live.cancel} />}
      </div>
      {live.error && <div className="aiws-error aiws-record-error" role="alert">{live.error}</div>}
      {live.entry && <div className="aiws-record-state"><EditState field={field} live={live} write={write} /></div>}
    </div>
  )
}

/** What a form definition changes of the rows (Table 内核与扩展 TODO E1, E2): `replace` draws a field's row itself
 * (undefined: the plain row; null: no row — the field is part of another's editor), `groups` names the group a field
 * begins. */
export interface FormParts<F> { replace?: (field: F) => ReactNode | null | undefined; groups?: Record<string, string> }

function FormRows<F extends { id: string }>({ fields, parts, row }: { fields: readonly F[]; parts?: FormParts<F>; row: (field: F, index: number) => ReactNode }) {
  return <>{fields.map((field, index) => {
    const own = parts?.replace?.(field)
    const group = parts?.groups?.[field.id]
    return own === null ? null : <Fragment key={field.id}>
      {group && <div className="aiws-record-group" role="heading" aria-level={3}>{group}</div>}
      {own ?? row(field, index)}
    </Fragment>
  })}</>
}

/** Every field of one record, one above the other. */
export function RecordForm({ fields, write, testId, autoFocusFirst, focusField, parts }: { focusField?: string; fields: FormField[]; write: FieldWrite; testId?: string; autoFocusFirst?: boolean; parts?: FormParts<FormField> }) {
  const firstEditable = fields.find((field) => field.locked === null && field.display === undefined)?.id
  return (
    <div className="aiws-record-form" data-testid={testId}>
      <FormRows fields={fields} parts={parts} row={(field) => <LiveField field={field} write={write} autoFocus={field.id === focusField || autoFocusFirst && field.id === firstEditable} />} />
    </div>
  )
}

// ---- a new record: the values are collected and written together

/** `fallback`: the field's default (§7.3), shown filled in; the service gives it to a field the insert leaves out, so a
 * field emptied here gets it too. `start`: the value the entry gives a new record (a display's `create_defaults`, what
 * the caller prefills): shown filled in and written unless it is changed; emptied, the field is left out. */
export interface DraftFieldDef { id: string; name: string; def: ValueDef; testId: string; fallback?: Json; start?: Json; base?: RelBase | null; sourceId?: string }

export function useDraftRecord(fields: readonly DraftFieldDef[]) {
  const [drafts, setDrafts] = useState<Record<string, Raw>>({})
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [validation, setValidation] = useState(0)
  const report = (next: Record<string, string>) => {
    setErrors({ ...next })
    if (Object.keys(next).length) setValidation(n => n + 1)
  }
  const rawFor = (field: DraftFieldDef): Raw => drafts[field.id] ?? rawOf(field.def, field.start ?? field.fallback)
  const set = (id: string, raw: Raw) => {
    setDrafts((previous) => ({ ...previous, [id]: raw }))
    setErrors((previous) => {
      if (!(id in previous)) return previous
      const next = { ...previous }
      delete next[id]
      return next
    })
  }
  const values: Record<string, Json> = {}
  const invalid: Record<string, string> = {}
  for (const field of fields) {
    const raw = drafts[field.id]
    if (raw === undefined) { if (field.start !== undefined) values[field.id] = field.start; continue }
    if (isEmptyRaw(raw) || (field.start === undefined && field.fallback !== undefined && sameRaw(raw, rawOf(field.def, field.fallback)))) continue
    const parsed = inputOf(field.def, raw)
    if (!parsed.ok) invalid[field.id] = parsed.error
    else if (parsed.value !== UNSET) values[field.id] = parsed.value
  }
  const reset = () => { setDrafts({}); setErrors({}) }
  return { rawFor, set, drafts, errors, setErrors: report, validation, values, invalid, reset }
}

/** The fields of a new record: nothing is written until the host adds it. */
export function DraftRecordForm({ fields, draft, ariaLabel, autoFocusFirst = true, parts, prefill }: { prefill?: { from: string; title: string }; fields: readonly DraftFieldDef[]; draft: ReturnType<typeof useDraftRecord>; ariaLabel: (name: string) => string; autoFocusFirst?: boolean; parts?: FormParts<DraftFieldDef> }) {
  const { t } = useAiwsText()
  const form = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (!draft.validation) return
    const row = form.current?.querySelector<HTMLElement>('[data-invalid="true"]')
    const control = row?.querySelector<HTMLElement>('[aria-invalid="true"]') ?? row?.querySelector<HTMLElement>('input, textarea, select, button')
    if (control) {
      control.focus({ preventScroll: true })
      row?.scrollIntoView({ block: 'center' })
    }
  }, [draft.validation])
  return (
    <div className="aiws-record-form" ref={form} data-testid="aiws-table-new-form">
      <FormRows fields={fields} parts={parts} row={(field, index) => {
        const id = `aiws-new-${field.id}`
        const error = draft.errors[field.id]
        const raw = draft.rawFor(field)
        return (
          <div className="aiws-record-row" data-testid={field.testId} data-invalid={error ? 'true' : undefined} data-type={field.def.type}>
            <FieldLabel field={field} htmlFor={id} />
            <div className="aiws-record-control">
              <ValueControl id={id} def={field.def} raw={raw} ariaLabel={ariaLabel(field.name)} base={field.base} sourceId={field.sourceId} autoFocus={autoFocusFirst && index === 0} deferChoices
                suggestTitle={field.id === prefill?.from ? title => {
                  const target = fields.find(f => f.id === prefill.title && f.def.type === 'text')
                  if (target && !String(draft.rawFor(target)).trim()) draft.set(target.id, title)
                } : undefined}
                onChange={(next) => draft.set(field.id, next)} onCommit={(next) => draft.set(field.id, next)} />
            </div>
            {field.fallback !== undefined && field.start === undefined && isEmptyRaw(raw) && (
              <div className="aiws-muted aiws-record-error" data-testid="aiws-table-field-default">{t('aiworkspace.fielddefault.emptyTakes', { value: formatValue(field.def, field.fallback, field.base) })}</div>
            )}
            {error && <div className="aiws-error aiws-record-error" role="alert" data-testid="aiws-table-field-error">{error}</div>}
          </div>
        )
      }} />
    </div>
  )
}
