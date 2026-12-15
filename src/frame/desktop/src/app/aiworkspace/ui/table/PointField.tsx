/* A latitude and a longitude as one input of the record form (Table 内核与扩展 TODO E5): a form's `map-point` editor.
 * The two are set or cleared together (WGS 84; zero is a place); a record that has one without the other says so and
 * is completed here. "Set on the map" opens a picker that gives the pair back to this input only: a new record's draft
 * keeps it until the record is added, an existing record's is written — both fields in one Commit, guarded by the
 * versions seen — when "Save location" is pressed. */

import { useState, type ReactNode } from 'react'
import { MapPin } from 'lucide-react'
import type { LatLon } from '@controls/map'
import { parsePoint, pointText } from '@controls/tabledefs'
import type { FieldDef, Operation } from '../../api/types'
import { describeError } from '../../api/session'
import { useEdit, useStore } from '../../state/hooks'
import { EDIT_STATE_LABEL } from '../../state/edits'
import { useAiwsText } from '../../useAiwsText'
import { PointPicker } from '../controls/map/PointPicker'
import { pointMessage } from './pointRules'
import type { DraftFieldDef, FormField, useDraftRecord } from './RecordForm'

function PointRow({ title, testId, required, typed, disabled, onType, onPick, children }: {
  title: string; testId: string; required?: boolean; typed: { lat: string; lon: string }; disabled?: string | null
  onType: (next: { lat: string; lon: string }) => void; onPick: (point: LatLon) => void; children?: ReactNode
}) {
  const { t } = useAiwsText()
  const [picking, setPicking] = useState(false)
  const parsed = parsePoint(typed.lat, typed.lon)
  return (
    <div className="aiws-record-row" role="group" aria-label={title} data-testid={testId} data-type="map-point">
      <span className="aiws-record-label">{title}{required && <span className="aiws-required" aria-hidden="true"> *</span>}</span>
      <div className="aiws-record-control aiws-record-point">
        <input className="aiws-field-input" inputMode="decimal" aria-label={t('aiworkspace.table.form.lat')} placeholder={t('aiworkspace.table.form.lat')} value={typed.lat} disabled={Boolean(disabled)} title={disabled || undefined}
          data-testid={`${testId}-lat`} onChange={(e) => onType({ lat: e.target.value, lon: typed.lon })} />
        <input className="aiws-field-input" inputMode="decimal" aria-label={t('aiworkspace.table.form.lon')} placeholder={t('aiworkspace.table.form.lon')} value={typed.lon} disabled={Boolean(disabled)} title={disabled || undefined}
          data-testid={`${testId}-lon`} onChange={(e) => onType({ lat: typed.lat, lon: e.target.value })} />
        {!disabled && <button type="button" className="aiws-table-btn" data-testid={`${testId}-pick`} onClick={() => setPicking(true)}><MapPin size={14} aria-hidden="true" />{t('aiworkspace.map.setLocation')}</button>}
      </div>
      {children}
      {picking && <PointPicker title={title} initial={parsed.ok ? parsed.point : null} onCancel={() => setPicking(false)} onUse={(point) => { setPicking(false); onPick(point) }} />}
    </div>
  )
}

/** The pair of a record that is not added yet: kept in its draft. */
export function PointDraft({ title, lat, lon, draft }: { title?: string; lat: DraftFieldDef; lon: DraftFieldDef; draft: ReturnType<typeof useDraftRecord> }) {
  const { t } = useAiwsText()
  const typed = { lat: String(draft.rawFor(lat)), lon: String(draft.rawFor(lon)) }
  const set = (next: { lat: string; lon: string }) => { draft.set(lat.id, next.lat); draft.set(lon.id, next.lon) }
  const error = draft.errors[lat.id] ?? draft.errors[lon.id]
  return (
    <PointRow title={title ?? t('aiworkspace.table.form.point')} testId={lat.id === 'lat' ? 'aiws-record-point' : 'aiws-record-point-' + lat.id} required={lat.def.required || lon.def.required} typed={typed} onType={set}
      onPick={(point) => set(pointText(point.lat, point.lon))}>
      {error && <div className="aiws-error aiws-record-error" role="alert" data-testid="aiws-table-field-error">{error}</div>}
    </PointRow>
  )
}

/** The pair of an existing record: typed or picked, then written together. */
export function PointLive({ title, lat, lon }: { title?: string; lat: FormField; lon: FormField }) {
  const { t } = useAiwsText()
  const store = useStore()
  const stored = pointText(lat.value, lon.value)
  const [typed, setTyped] = useState<{ lat: string; lon: string } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // the versions seen when the edit began: a change of either coordinate by someone else is a conflict of the pair
  const [seen, setSeen] = useState<{ lat: number; lon: number } | null>(null)
  const entry = useEdit(lat.editId)
  const locked = lat.locked ?? lon.locked
  const shown = typed ?? stored
  const changed = typed !== null && (typed.lat.trim() !== stored.lat || typed.lon.trim() !== stored.lon)
  const type = (next: { lat: string; lon: string }) => { if (!seen) setSeen({ lat: lat.rev, lon: lon.rev }); setTyped(next); setError(null) }
  const revert = () => { setTyped(null); setSeen(null); setError(null) }
  const save = async () => {
    if (!typed || busy || !lat.sourceId || !lat.recordId) return
    const parsed = parsePoint(typed.lat, typed.lon)
    if (!parsed.ok) { setError(pointMessage(t, parsed.reason)); return }
    if (!parsed.point && (lat.def.required || lon.def.required)) { setError(t('aiworkspace.data.record.required', { name: title ?? t('aiworkspace.table.form.point') })); return }
    const revs = seen ?? { lat: lat.rev, lon: lon.rev }
    const defs = [lat.def, lon.def] as FieldDef[]
    const cell = (field: FormField, rev: number) => ({ record_id: lat.recordId!, field_id: field.id, expect: { rev } })
    const operation: Operation = parsed.point
      ? { op: 'table.set_values', source_id: lat.sourceId, field_type_revs: { [lat.id]: defs[0].type_rev, [lon.id]: defs[1].type_rev },
          values: [{ ...cell(lat, revs.lat), value: parsed.point.lat }, { ...cell(lon, revs.lon), value: parsed.point.lon }] }
      : { op: 'table.unset_values', source_id: lat.sourceId, values: [cell(lat, revs.lat), cell(lon, revs.lon)] }
    setBusy(true)
    try {
      const outcome = await store.submit({ editId: lat.editId, label: `${title ?? t('aiworkspace.table.form.point')} · ${lat.recordId}`, mine: parsed.point ? `${parsed.point.lat}, ${parsed.point.lon}` : null, hasMine: true, operations: [operation] })
      if (outcome.status === 'accepted' || outcome.status === 'saved_locally') revert()
      else setError(outcome.status === 'conflict' ? t('aiworkspace.table.form.pointConflict') : outcome.status === 'rejected' ? outcome.errors?.[0]?.detail ?? outcome.detail ?? outcome.status : outcome.detail)
    } catch (e) { setError(describeError(e)) } finally { setBusy(false) }
  }
  return (
    <PointRow title={title ?? t('aiworkspace.table.form.point')} testId={lat.id === 'lat' ? 'aiws-record-point' : 'aiws-record-point-' + lat.id} typed={shown} disabled={locked} onType={type} onPick={(point) => type(pointText(point.lat, point.lon))}>
      {stored.half && !typed && <div className="aiws-muted aiws-record-error" data-testid="aiws-record-point-half">{t('aiworkspace.table.form.pointBoth')}</div>}
      {error && <div className="aiws-error aiws-record-error" role="alert" data-testid="aiws-record-point-error">{error}</div>}
      {changed && <div className="aiws-record-point-actions">
        <button type="button" onClick={revert}>{t('aiworkspace.common.cancel')}</button>
        <button type="button" className="is-primary" disabled={busy} data-testid="aiws-record-point-save" onClick={() => { void save() }}>{t('aiworkspace.table.form.savePoint')}</button>
      </div>}
      {entry && !changed && <div className="aiws-record-state"><span className={`aiws-state aiws-state-${entry.state}`} data-testid="aiws-edit-state" title={entry.detail}>{EDIT_STATE_LABEL[entry.state]}</span></div>}
    </PointRow>
  )
}
