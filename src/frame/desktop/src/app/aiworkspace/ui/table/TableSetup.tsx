/* eslint-disable react-refresh/only-export-components -- what a table is: its base date's panel, its tree declaration's operations */
/* What a table is, set from the table editor's ⋯ menu: its base date (待办与日历 TODO R2, R4) — declared, named, set,
 * removed — and whether its records form a tree (树形表格 TODO H1). Both are keys of the table and need its
 * `structure`. A base date that relative values still count from is removed only with those values turned into the
 * days they compute to, in the same Commit; while the base date is unknown that cannot be done. */

import { useState } from 'react'
import { isRelative, tableBaseDate, tableTree, toConcrete } from 'buckyos'
import { randomId } from '../../api/ids'
import { describeError, type ReadOk } from '../../api/session'
import type { CellPayload, FieldDef, Json, KeyedContent, Operation, TableBase, TableSourceContent } from '../../api/types'
import { useStore } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { setBaseDate } from '../baseDate'
import { BaseDateForm } from '../RelDateEditor'
import { baseName, dayText } from '../reldates'
import { outcomeReason } from './TableTree'
import { readAllRows } from './tree'

type SourceRead = ReadOk<TableSourceContent>
const accepted = (status: string) => status === 'accepted' || status === 'saved_locally'
const VALUES_PER_OP = 500

/** The relative values a table holds, each with the day it computes to (null: the base date is unknown). */
async function relativeValues(store: WorkspaceStore, source: SourceRead, base: TableBase | null) {
  const dated = source.content.fields.filter((field) => field.type === 'date' || field.type === 'datetime')
  if (dated.length === 0) return []
  const rows = await readAllRows(store.session, source.entity_id)
  const found: { record_id: string; field: FieldDef; value: string | null; rev: number }[] = []
  for (const row of rows) for (const field of dated) {
    const value = row.values[field.field_id]
    if (isRelative(value)) found.push({ record_id: row.record_id, field, value: toConcrete(field.type as 'date' | 'datetime', value, { base }), rev: row.revs[field.field_id] ?? 0 })
  }
  return found
}

export function BaseDatePanel({ source, base, structureReason, onClose }: { source: SourceRead; base: TableBase | null; structureReason: string | null; onClose: () => void }) {
  const { t } = useAiwsText()
  const store = useStore()
  const sourceId = source.entity_id
  const decl = source.content.payload.base_date ?? null
  const [name, setName] = useState(decl?.name ?? '')
  const [date, setDate] = useState('')
  const [tz, setTz] = useState(decl?.tz ?? '')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [setting, setSetting] = useState(false)
  /** Asked before the base date is removed: the relative values it leaves behind. */
  const [leaving, setLeaving] = useState<Awaited<ReturnType<typeof relativeValues>> | null>(null)
  const timed = source.content.fields.some((field) => field.type === 'datetime')
  const locked = structureReason !== null

  const submit = async (label: string, operations: Operation[]) => {
    setBusy(true)
    setError(null)
    try {
      const outcome = await store.submit({ editId: `base-date:${sourceId}:${randomId().slice(0, 6)}`, label, operations })
      if (accepted(outcome.status)) return true
      setError(outcomeReason(outcome))
    } catch (failure) {
      setError(describeError(failure))
    } finally {
      setBusy(false)
    }
    return false
  }
  const declare = () => submit(t('aiworkspace.table.base.declareEdit'), [tableBaseDate(source, { date: date || null, ...(name.trim() ? { name: name.trim() } : {}), ...(tz.trim() ? { tz: tz.trim() } : {}) }) as Operation])
  /** The name and the zone of the declaration; where the date is kept stays. */
  const rename = () => {
    if (!decl || locked) return
    const next = { name: name.trim(), tz: tz.trim() }
    if (next.name === (decl.name ?? '') && next.tz === (decl.tz ?? '')) return
    const kept = decl.ref !== undefined ? { ref: decl.ref as unknown as Json } : { date: decl.date ?? null }
    void submit(t('aiworkspace.table.base.renameEdit'), [tableBaseDate(source, { ...kept, ...(next.name ? { name: next.name } : {}), ...(next.tz ? { tz: next.tz } : {}) }) as Operation])
  }
  const remove = async (found: NonNullable<typeof leaving>) => {
    const operations: Operation[] = []
    for (let i = 0; i < found.length; i += VALUES_PER_OP) {
      const part = found.slice(i, i + VALUES_PER_OP)
      operations.push({
        op: 'table.set_values', source_id: sourceId, field_type_revs: Object.fromEntries(part.map((item) => [item.field.field_id, item.field.type_rev])),
        values: part.map((item) => ({ record_id: item.record_id, field_id: item.field.field_id, value: item.value, expect: { rev: item.rev } })),
      })
    }
    operations.push(tableBaseDate(source, null) as Operation)
    if (await submit(t('aiworkspace.table.base.removeEdit'), operations)) onClose()
  }
  const askRemove = async () => {
    setBusy(true)
    setError(null)
    try {
      const found = await relativeValues(store, source, base)
      if (found.length === 0) await remove(found)
      else setLeaving(found)
    } catch (failure) {
      setError(describeError(failure))
    } finally {
      setBusy(false)
    }
  }
  const clearDate = async () => {
    const done = await setBaseDate(store, sourceId, null)
    setError(done.ok ? null : done.reason)
  }

  const zones = (
    <label>
      <span>{t('aiworkspace.table.base.zone')}</span>
      <input list="aiws-base-zones" value={tz} disabled={locked} placeholder={t('aiworkspace.table.base.zoneViewer')} spellCheck={false} autoComplete="off" data-testid="aiws-basedate-zone"
        onChange={(event) => setTz(event.target.value)} onBlur={decl ? rename : undefined} />
      <datalist id="aiws-base-zones">{Intl.supportedValuesOf('timeZone').map((zone) => <option key={zone} value={zone} />)}</datalist>
    </label>
  )
  const nameField = (
    <label>
      <span>{t('aiworkspace.table.base.name')}</span>
      <input value={name} disabled={locked} placeholder={t('aiworkspace.reldate.baseName')} maxLength={40} data-testid="aiws-basedate-name"
        onChange={(event) => setName(event.target.value)} onBlur={decl ? rename : undefined}
        onKeyDown={(event) => { if (event.key === 'Enter' && decl) { event.preventDefault(); rename() } }} />
    </label>
  )
  if (!decl) {
    return (
      <form className="aiws-table-setup" data-testid="aiws-basedate-panel" data-declared="false" onSubmit={(event) => { event.preventDefault(); if (!locked && !busy) void declare() }}>
        <div className="aiws-muted">{t('aiworkspace.table.base.intro')}</div>
        {nameField}
        <label>
          <span>{t('aiworkspace.table.base.date')}</span>
          <input type="date" value={date} disabled={locked} data-testid="aiws-basedate-first" onChange={(event) => setDate(event.target.value)} />
        </label>
        {timed && zones}
        {structureReason && <div className="aiws-muted" data-testid="aiws-basedate-locked">{structureReason}</div>}
        {error && <div className="aiws-error" role="alert">{error}</div>}
        <div className="aiws-table-pop-actions">
          <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
          <button type="submit" className="is-primary" disabled={locked || busy} data-testid="aiws-basedate-declare">{t('aiworkspace.table.base.declare')}</button>
        </div>
      </form>
    )
  }
  const unknown = leaving?.some((item) => item.value === null)
  // a date the table keeps itself is part of its structure; one kept elsewhere is a value there
  const ownLocked = locked && decl.ref === undefined
  return (
    <div className="aiws-table-setup" data-testid="aiws-basedate-panel" data-declared="true" data-date={base?.date ?? ''}>
      <div data-testid="aiws-basedate-current">
        {base?.date ? t('aiworkspace.table.base.current', { name: baseName(base), date: dayText(base.date) }) : t('aiworkspace.table.base.currentUnset', { name: baseName(base) })}
      </div>
      {decl.ref !== undefined && <div className="aiws-muted">{t('aiworkspace.table.base.keptElsewhere')}</div>}
      {setting
        ? <BaseDateForm sourceId={sourceId} base={base} onDone={() => setSetting(false)} onCancel={() => setSetting(false)} />
        : (
          <div className="aiws-table-setup-row">
            <button type="button" disabled={ownLocked} title={ownLocked ? structureReason ?? undefined : undefined} data-testid="aiws-basedate-set" onClick={() => setSetting(true)}>{base?.date ? t('aiworkspace.table.base.change') : t('aiworkspace.reldate.setBase', { name: baseName(base) })}</button>
            {base?.date && !ownLocked && <button type="button" className="aiws-link" data-testid="aiws-basedate-clear" onClick={() => { void clearDate() }}>{t('aiworkspace.table.base.clear')}</button>}
          </div>
        )}
      {nameField}
      {timed && zones}
      {structureReason && <div className="aiws-muted" data-testid="aiws-basedate-locked">{structureReason}</div>}
      {error && <div className="aiws-error" role="alert">{error}</div>}
      {leaving ? (
        <div className="aiws-field-confirm" role="alertdialog" aria-label={t('aiworkspace.table.base.remove')} data-testid="aiws-basedate-leaving">
          <b>{unknown ? t('aiworkspace.table.base.removeUnknown', { count: leaving.length, name: baseName(base) }) : t('aiworkspace.table.base.removeAsk', { count: leaving.length })}</b>
          {!unknown && <span className="aiws-muted">{t('aiworkspace.table.undoHint')}</span>}
          <div className="aiws-table-pop-actions">
            <button type="button" onClick={() => setLeaving(null)}>{t('aiworkspace.common.cancel')}</button>
            {!unknown && <button type="button" className="is-danger" disabled={busy} data-testid="aiws-basedate-convert" onClick={() => { void remove(leaving) }}>{t('aiworkspace.table.base.removeConvert')}</button>}
          </div>
        </div>
      ) : (
        <div className="aiws-table-setup-row">
          <button type="button" className="is-danger" disabled={locked || busy} title={structureReason ?? undefined} data-testid="aiws-basedate-remove" onClick={() => { void askRemove() }}>{t('aiworkspace.table.base.remove')}</button>
        </div>
      )}
    </div>
  )
}

/** The operations that make a table a tree: a field that names the parent record (one the table already has for its
 * own records is taken), a field of order keys, and the declaration. With a view that shows every field, the view
 * lists the fields it showed until now, so the two do not turn up as columns. */
export function treeOnOps(source: SourceRead, cell: ReadOk<KeyedContent<CellPayload>> | null, names: { parent: string; order: string }): { operations: Operation[]; added: string[] } {
  const sourceId = source.entity_id
  const fields = source.content.fields
  const own = fields.find((field) => field.type === 'object_ref' && field.ref_purpose === 'record' && field.ref_table === sourceId)
  const parent = own?.field_id ?? randomId('f')
  const order = randomId('f')
  const operations: Operation[] = []
  if (cell && !cell.content.payload.fields?.length) {
    operations.push({ op: 'entity.set_keys', entity_id: cell.entity_id, keys: [{ key: 'fields', value: fields.map((field) => ({ field_id: field.field_id })) as unknown as Json, expect: { rev: cell.content.key_revs.fields ?? 0 } }] })
  }
  if (!own) operations.push({ op: 'table.add_field', source_id: sourceId, field: { field_id: parent, name: names.parent, type: 'object_ref', ref_purpose: 'record', ref_table: sourceId, nullable: true } })
  operations.push({ op: 'table.add_field', source_id: sourceId, field: { field_id: order, name: names.order, type: 'text' } })
  operations.push(tableTree(source, { parent_field: parent, order_field: order }) as Operation)
  return { operations, added: own ? [order] : [parent, order] }
}

export function treeOffOp(source: SourceRead): Operation {
  return tableTree(source, null) as Operation
}
