/* eslint-disable react-refresh/only-export-components -- the place's panels and the label of its day */
/* A place of the map control (官网京都故事 TODO T19, T20): its details (category, day, address, coordinates, note, link)
 * with "Navigate here" and its actions, its record form to edit every field, and the lists of places (the ones without a
 * location; a printed page's places by day). */

import { RecordNotes } from '../../notes/Targets'
import { BedDouble, Camera, ShoppingBag, TramFront, Utensils, Crosshair, ExternalLink, Link2, MapPin, MessageSquarePlus, Navigation, Pencil, Trash2 } from 'lucide-react'
import type { DayGroup, PlaceItem } from '@controls/map'
import { tagsOf } from '@controls/stops'
import { formPlan, resolveForm } from '@controls/tabledefs'
import { useCallback } from 'react'
import type { FieldDef, Json, QueryRow, TableSourceContent } from '../../../api/types'
import { useLoad, useStore, useVersion } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { RecordForm, type FormField } from '../../table/RecordForm'
import { formParts, planFields } from '../../table/formParts'
import { PointLive } from '../../table/PointField'
import { cellEditId, writeOperation } from '../../table/model'
import { UNSET, type Input } from '../../values'
import { optionPillStyle, StatusIcon, statusScope, useOptionImages } from '../../statusLook'

export interface Place extends PlaceItem { key: string; sourceId: string; row: QueryRow }

type T = ReturnType<typeof useAiwsText>['t']

/** A day's name: "Day 3", a date, or "Not planned". */
export function groupLabel(t: T, g: Pick<DayGroup, 'day' | 'date' | 'key'>, dateFmt: Intl.DateTimeFormat): string {
  if (g.day !== null) return t('aiworkspace.map.day', { n: g.day })
  if (g.date) return dateFmt.format(new Date(`${g.date}T00:00:00Z`))
  return t('aiworkspace.map.unplanned')
}

export const placeTitle = (t: T, p: PlaceItem) => p.title || t('aiworkspace.map.untitled')

/** A select field's label for an option id (the table's own, in the language it was made in). */
export function optionLabel(fields: readonly FieldDef[] | undefined, fieldId: string, value: string | null): string | null {
  if (!value) return null
  return fields?.find((f) => f.field_id === fieldId)?.options?.find((o) => o.option_id === value)?.label ?? value
}

export function PlaceDetail({ place, color, number, fields, dateFmt, tagsField, canWrite, noWrite, navigateUrl, onEdit, onLocate, onDelete, onCopyLink, onAnnotate }: {
  place: Place; color: string; number: string; fields: readonly FieldDef[] | undefined; dateFmt: Intl.DateTimeFormat
  tagsField: string
  canWrite: boolean; noWrite: string; navigateUrl: string | null
  onEdit: () => void; onLocate: () => void; onDelete: () => void; onCopyLink: () => void; onAnnotate: (() => void) | null
}) {
  const { t } = useAiwsText()
  const categories = tagsOf(place.row.values.category)
  const tags = tagsField === 'category' ? [] : tagsOf(place.row.values[tagsField])
  const labels = [...new Set(categories)].map(id => ({ id, category: true })).concat([...new Set(tags)].map(id => ({ id, category: false })))
    .map(label => ({ ...label, option: fields?.find(f => f.field_id === (label.category ? 'category' : tagsField))?.options?.find(o => o.option_id === label.id) }))
  const images = useOptionImages(labels.flatMap(label => label.option ? [label.option] : []))
  const planned = place.day !== null || place.date !== null
  const when = [place.day !== null ? t('aiworkspace.map.day', { n: place.day }) : null, place.date ? dateFmt.format(new Date(`${place.date}T00:00:00Z`)) : null].filter(Boolean).join(' · ')
  const disabled = canWrite ? undefined : noWrite
  return (
    <div className="aiws-map-detail" data-testid="aiws-map-detail" data-record-id={place.id}>
      <div className="aiws-map-detail-title">
        <span className="aiws-map-num" style={{ background: color }}>{number || <MapPin size={12} aria-hidden="true" />}</span>
        <span>{placeTitle(t, place)}</span>
      </div>
      {(labels.length > 0 || planned) && (
        <div className="aiws-map-detail-meta">
          {labels.map(({ id, category, option }) => {
            const Icon = ({ food: Utensils, transport: TramFront, sight: Camera, lodging: BedDouble, shop: ShoppingBag } as Record<string, typeof MapPin>)[id] ?? MapPin
            return <span key={String(category) + id} className="aiws-pill" data-tone="0" data-color={option?.color} style={optionPillStyle(option)}>
              {option?.icon ? <StatusIcon size={13} scope={statusScope(id, option, undefined, images)} /> : category ? <Icon size={13} aria-hidden="true" /> : '#'}
              {option?.label || id}
            </span>
          })}
          {planned && <span data-testid="aiws-map-detail-when">{when}</span>}
        </div>
      )}
      {place.address && <div className="aiws-map-detail-row"><MapPin size={14} aria-hidden="true" /><span>{place.address}</span></div>}
      {place.lat !== null && place.lon !== null && (
        <div className="aiws-map-detail-row" title={t('aiworkspace.map.coordinates')}><Crosshair size={14} aria-hidden="true" /><span className="aiws-muted">{place.lat.toFixed(5)}, {place.lon.toFixed(5)}</span></div>
      )}
      {place.note && <div className="aiws-map-detail-note">{place.note}</div>}
      {place.url && <div className="aiws-map-detail-row"><ExternalLink size={14} aria-hidden="true" /><a className="aiws-link" href={place.url} target="_blank" rel="noopener noreferrer">{t('aiworkspace.map.openLink')}</a></div>}
      {navigateUrl && (
        <a className="aiws-map-go" href={navigateUrl} target="_blank" rel="noopener" data-testid="aiws-map-navigate-here"><Navigation size={15} aria-hidden="true" />{t('aiworkspace.map.navigateHere')}</a>
      )}
      <div className="aiws-map-actions">
        <button type="button" disabled={!canWrite} title={disabled} data-testid="aiws-map-detail-edit" onClick={onEdit}><Pencil size={14} aria-hidden="true" /> {t('aiworkspace.map.edit')}</button>
        <button type="button" disabled={!canWrite} title={disabled} data-testid="aiws-map-detail-locate" onClick={onLocate}><Crosshair size={14} aria-hidden="true" /> {t('aiworkspace.map.setLocation')}</button>
        <button type="button" className="aiws-dc-iconbtn" aria-label={t('aiworkspace.datactl.copyLink')} title={t('aiworkspace.datactl.copyLink')} data-testid="aiws-map-detail-link" onClick={onCopyLink}><Link2 size={15} aria-hidden="true" /></button>
        {onAnnotate && <button type="button" className="aiws-dc-iconbtn" aria-label={t('aiworkspace.datactl.annotate')} title={t('aiworkspace.datactl.annotate')} onClick={onAnnotate}><MessageSquarePlus size={15} aria-hidden="true" /></button>}
        <button type="button" className="aiws-danger-link" disabled={!canWrite} title={disabled} data-testid="aiws-map-detail-delete" onClick={onDelete}><Trash2 size={14} aria-hidden="true" /> {t('aiworkspace.common.delete')}</button>
      </div>
      <RecordNotes table={place.sourceId} record={place.id} />
    </div>
  )
}

/** Every field of the place (but `ext`), each written on its own when it is left, as a table's record form. */
export function PlaceEdit({ place, fields, canWrite, noWrite }: { place: Place; fields: readonly FieldDef[]; canWrite: boolean; noWrite: string }) {
  const store = useStore()
  const write = async (field: FormField, input: Input, baseRev: number) => {
    const def = fields.find((f) => f.field_id === field.id)
    if (!def) return
    await store.submit({
      editId: field.editId, label: `${def.name} · ${place.title || place.id}`, mine: input === UNSET ? null : input, hasMine: true,
      operations: [writeOperation(place.sourceId, def, place.id, input, baseRev)],
    })
  }
  // the same form as the table's own: what the place table says a place is asked for, a position as one input
  const version = useVersion('e:' + place.sourceId)
  const load = useCallback(() => store.readBatched<TableSourceContent>(place.sourceId), [store, place.sourceId])
  const table = useLoad(load, version)
  const payload = table.data?.entity_id === place.sourceId ? table.data.content.payload : undefined
  const form = resolveForm(payload?.config)
  const computed = payload?.view?.columns ?? {}
  const plan = formPlan(form, fields, 'edit', { skip: (f) => f.field_id === 'ext' })
  const formFields: FormField[] = planFields(plan.entries).map((f) => ({
    id: f.field_id, name: f.name, def: f, value: place.row.values[f.field_id] as Json | undefined, rev: place.row.revs?.[f.field_id] ?? 0,
    editId: cellEditId(place.sourceId, place.id, f.field_id), testId: `aiws-map-field-${f.field_id}`, sourceId: place.sourceId, recordId: place.id,
    locked: !canWrite ? noWrite : f.submitter || f.field_id in computed ? '' : null,
  }))
  return <RecordForm key={place.key} fields={formFields} write={write} testId={`aiws-map-form-${place.id}`} autoFocusFirst
    parts={form ? formParts(plan.entries, (title, lat, lon) => <PointLive key={place.key + lat.id} title={title} lat={lat} lon={lon} />, (id) => formFields.find((f) => f.id === id)) : undefined} />
}

/** Places in a list, each with its number and colour (a day's, or the ones without a location). */
export function PlaceRows({ places, colorOf, numberOf, onOpen, onLocate, canLocate }: {
  places: readonly Place[]; colorOf: (p: Place) => string; numberOf: (p: Place) => string
  onOpen?: (p: Place, el: HTMLElement) => void; onLocate?: (p: Place) => void; canLocate?: (p: Place) => boolean
}) {
  const { t } = useAiwsText()
  return (
    <>
      {places.map((p, index) => (
        <div key={p.key + index} className="aiws-map-list-item" data-testid={`aiws-map-row-${p.id}`}>
          <span className="aiws-map-num" style={{ background: colorOf(p) }}>{numberOf(p)}</span>
          {onOpen ? <button type="button" className="aiws-map-name" onClick={(e) => onOpen(p, e.currentTarget)}>{placeTitle(t, p)}</button> : <span className="aiws-map-name">{placeTitle(t, p)}</span>}
          {p.address && !onLocate && <span className="aiws-map-sub">{p.address}</span>}
          {onLocate && <button type="button" className="aiws-dc-ghostbtn" disabled={canLocate ? !canLocate(p) : false} data-testid={`aiws-map-locate-${p.id}`} onClick={() => onLocate(p)}><Crosshair size={13} aria-hidden="true" /> {t('aiworkspace.map.setLocation')}</button>}
        </div>
      ))}
    </>
  )
}
