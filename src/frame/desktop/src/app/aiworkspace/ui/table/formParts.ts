import type { ReactNode } from 'react'
import { PLACE_SCHEMA_ID } from '@controls/map'
import { formPlan, type FormEntry } from '@controls/tabledefs'
import type { FieldDef } from '../../api/types'
import type { FormParts } from './RecordForm'

export function recordPlan(schemaId: string | null | undefined, ...args: Parameters<typeof formPlan<FieldDef>>) {
  const plan = formPlan(...args)
  if (schemaId !== PLACE_SCHEMA_ID) return plan
  const axis = (id: string) => plan.entries.find(e => e.kind === 'field' && e.field.field_id === id && e.field.type === 'number')
  const lat = axis('lat'), lon = axis('lon')
  if (lat?.kind === 'field' && lon?.kind === 'field') {
    plan.entries = plan.entries.filter(e => e !== lon).map(e => e === lat
      ? { kind: 'editor', editor: 'map-point', group: e.group, fields: { lat: lat.field, lon: lon.field } } : e)
  }
  return plan
}

/** The rows a form definition draws itself, for the fields of its entries in order: a `map-point` editor is one row
 * of two fields, a group is named where it begins. */
export function formParts<F extends { id: string }>(entries: readonly FormEntry<FieldDef>[], point: (title: string | undefined, lat: F, lon: F) => ReactNode, byId: (id: string) => F | undefined): FormParts<F> {
  const own = new Map<string, ReactNode | null>()
  const groups: Record<string, string> = {}
  let last: string | undefined
  for (const entry of entries) {
    const first = entry.kind === 'field' ? entry.field.field_id : entry.fields.lat.field_id
    if (entry.group && entry.group !== last) groups[first] = entry.group
    last = entry.group
    if (entry.kind !== 'editor') continue
    const [lat, lon] = [byId(entry.fields.lat.field_id), byId(entry.fields.lon.field_id)]
    if (!lat || !lon) continue
    own.set(lat.id, point(entry.title, lat, lon))
    own.set(lon.id, null)
  }
  return { replace: (field) => own.get(field.id), groups }
}

/** The fields a plan asks, in its order. */
export function planFields(entries: readonly FormEntry<FieldDef>[]): FieldDef[] {
  return entries.flatMap((entry) => (entry.kind === 'field' ? [entry.field] : [entry.fields.lat, entry.fields.lon]))
}
