import { aiwsT } from '../../i18n'
import { REL_MAX } from 'buckyos'
import type { Json, KeyedContent, Operation, QueryRow } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import type { AnnotationMark } from '../../state/hooks'
import { createSurfaceOps } from '../canvas/surfaceOps'
import { atTarget } from '../notes/model'

type Ref = { entity_id: string }
export type Trip = Record<'stops' | 'places' | 'choices' | 'map' | 'table' | 'overview' | 'notes' | 'orders' | 'photos' | 'album' | 'stamps' |
  'footprints' | 'todos' | 'events' | 'bookings' | 'coverage' | 'expenses' | 'roster' | 'memory', Ref> & {
    summary: Ref & { record_id: string }
    finish: Ref & { record_id: string }
    day_prefix: string
    group_field?: string
    common_group?: string
  }

export function tripOf(value?: Json): Trip | undefined {
  const trip = value as Trip | undefined
  if (!trip || typeof trip.day_prefix !== 'string' || typeof trip.summary?.record_id !== 'string' || typeof trip.finish?.record_id !== 'string') return
  if (['stops','places','choices','map','table','overview','notes','orders','photos','album','stamps','footprints','todos','events','bookings',
    'coverage','expenses','roster','memory','summary','finish'].every(key => typeof (trip[key as keyof Trip] as Ref)?.entity_id === 'string')) return trip
}

export function change(source: Ref, row: QueryRow, values: Record<string, Json>): Operation {
  return { op: 'table.set_values', source_id: source.entity_id,
    values: Object.entries(values).map(([field_id, value]) => ({ record_id: row.record_id, field_id, value, expect: { rev: row.revs[field_id] ?? 0 } })) }
}

export const pageId = (trip: Trip, day: number | null) => day === null ? trip.memory.entity_id : trip.day_prefix + day

function pageOps(store: WorkspaceStore, trip: Trip, day: number | null, overview: Record<string, Json>, notes: AnnotationMark[]) {
  const id = pageId(trip, day)
  const folder = id + '-content'
  const title = day === null ? aiwsT('aiworkspace.scene.trip.memoryPage') : 'Day ' + day
  const mode = day === null ? 'free' : 'flow'
  const { ops } = createSurfaceOps(store, title, mode)
  const nav = (overview.reading as { nav?: Json })?.nav
  const group = trip.group_field
  const config = { trip, interactive: true, trip_day: day, ...(day !== null ? { toolbar: overview.toolbar,
    ...(nav ? { reading: { nav }, theme: { creators: true } } : {}) } : {}) }
  const operations: Operation[] = [
    { ...ops[0], entity_id: folder, payload: { kind: 'folder', title, system: 'surface_content', surface_id: id } },
    { ...ops[1], entity_id: id, payload: { kind: 'surface', title, layout: { mode }, content_folder_id: folder, config } },
  ]
  const cell = (name: string, key: string, type: string, source_ref: Ref, extra: object, placement?: object) =>
    operations.push({ op: 'entity.create', type_id: 'buckyos.cell', entity_id: id + '-' + name, parent_id: id, order_key: key,
      payload: { view: { type, ...(type === 'note' ? { version: 2 } : {}) }, source_ref, ...extra }, placement })
  const paragraph = (name: string, key: string, content: object[], extra: object, placement?: object) => {
    const entity_id = id + '-' + name + '-d'
    operations.push({ op: 'entity.create', type_id: 'buckyos.richtext', entity_id, parent_id: folder, name, order_key: key,
      payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: entity_id }, content }] } } })
    cell(name, key, 'richtext', { entity_id }, extra, placement)
  }
  const links = [[trip.overview, 'Overview'], [trip.orders, aiwsT('aiworkspace.scene.trip.bookings')], [trip.notes, 'Notes'], [trip.album, aiwsT('aiworkspace.scene.trip.photos')]] as const
  paragraph('nav', 'a', links.flatMap(([ref, label]) => [{ type: 'object_link', attrs: { ref, label } }, { type: 'text', text: '  ' }]),
    { config: { trip_panel: day === null ? 'publish' : 'day' } }, day === null ? { x: 0, y: 0, w: 1000, h: 124 } : undefined)
  const media = { bindings: { places: trip.places, items: trip.stops, footprints: trip.footprints } }
  const album = { layout: 'photos', group: 'day', accept: 'media', base_date: { ...trip.summary, field_id: 'start_date' } }
  if (day === null) {
    cell('highlights', 'b', 'directory', trip.photos, { ...media, title: aiwsT('aiworkspace.scene.trip.highlights'),
      config: { ...album, mode: 'wall', wall: true, curated: true, wall_group: 'place', target: 5, picks: [] } },
    { x: 0, y: 144, w: 1000, h: 590, viewport: { anchor: 'top-left', device: 'phone', fill: 'primary', w: 1000, h: 590 } })
    cell('passport', 'c', 'table', trip.footprints, { title: aiwsT('aiworkspace.scene.trip.passport'), bindings: { photos: trip.photos, stamps: trip.stamps },
      config: { layout: 'cards', item_style: 'footprint.passport' } }, { x: 1020, y: 0, w: 420, h: 470 })
    paragraph('story', 'd', [{ type: 'text', text: aiwsT('aiworkspace.scene.trip.story') }], {}, { x: 1020, y: 490, w: 420, h: 244 })
  } else {
    cell('plan', 'b', 'table', trip.stops, { title, bindings: { footprints: trip.footprints, choices: trip.choices, photos: trip.photos, places: trip.places },
      config: { layout: 'cards', stop_order: true, fixed_day: day,
        card: { mode: group ? 'grouped' : 'timeline', title: 'title', time: 'time', period: 'period', place: 'place', location: 'location_text', summary: 'note', action: 'open',
          ...(group ? { group, common: trip.common_group } : {}) } },
      fields: [...new Set(['title', 'time', 'period', 'route', 'place', 'location_text', 'members', 'choice', 'note', ...(group ? [group] : [])])].map(field_id => ({ field_id })),
      filter: { op: 'cmp', field_id: 'date', operator: 'eq', value: 'D' + day } })
    for (const [i, note] of notes.entries()) cell('note-' + i, 'c' + String(i + 1).padStart(5, '0') + 'a', 'note', { entity_id: note.entityId }, {})
    paragraph('updates', 'd', [{ type: 'text', text: aiwsT('aiworkspace.scene.trip.updates') }], {})
    cell('photos', 'e', 'directory', trip.photos, { ...media, title: 'Day ' + day, config: { ...album,
      fixed_day: day } })
  }
  return operations
}

export async function samePage(store: WorkspaceStore, trip: Trip, day: number | null) {
  const id = pageId(trip, day)
  const page = store.outline.get(id)
  if (!page) return false
  const { payload } = (await store.session.read<KeyedContent<{ config?: Record<string, Json> }>>(id)).content
  const folder = store.outline.get(id + '-content')
  if (page.deleted || page.kind !== 'surface' || page.content_folder_id !== folder?.entity_id || folder?.surface_id !== id ||
      page.layout?.mode !== (day === null ? 'free' : 'flow') || payload.config?.trip_day !== day ||
      tripOf(payload.config?.trip)?.stops.entity_id !== trip.stops.entity_id) throw new Error(aiwsT('aiworkspace.scene.trip.idConflict') + ' · ' + id)
  return true
}

export async function ensurePage(store: WorkspaceStore, trip: Trip, day: number | null, annotations: AnnotationMark[], create: boolean) {
  if (day !== null && (!Number.isInteger(day) || day < 0 || day > REL_MAX)) throw new RangeError('Day ' + day)
  const id = pageId(trip, day)
  if (await samePage(store, trip, day)) return id
  if (!create || !store.outline.get('surfaces')?.capabilities.includes('structure')) throw new Error(aiwsT('aiworkspace.scene.trip.unavailable') + ' · ' + id)
  const overview = (await store.session.read<KeyedContent<{ config: Record<string, Json> }>>(trip.overview.entity_id)).content.payload
  const notes = new Set<AnnotationMark>()
  if (day !== null) {
    let cursor: string | undefined
    do {
      const rows = await store.session.query({ source_id: trip.stops.entity_id, cursor, limit: 500,
        filter: { op: 'cmp', field_id: 'date', operator: 'eq', value: 'D' + day } })
      for (const row of rows.rows) for (const note of atTarget(annotations, trip.stops.entity_id, row.record_id)) {
        if (note.payload.kind === 'note') notes.add(note)
      }
      cursor = rows.next_cursor ?? undefined
    } while (cursor)
  }
  const verifyExisting = async () => {
    await store.outline.reload()
    return samePage(store, trip, day)
  }
  const result = await store.submit({ editId: 'create:' + id, label: id, verifyExisting,
    operations: pageOps(store, trip, day, overview.config, [...notes]) })
  if (!(await verifyExisting())) throw new Error(id + ' · ' + result.status)
  return id
}
