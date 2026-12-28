import { recordAt, stopEndpoints, stopFields } from '@controls/stops'
import { footprintDurations, footprintRecordId, ndn, recordRefId, zonedParts } from 'buckyos'
import type { Operation, QueryRow } from '../../api/types'
import type { WorkspaceSession } from '../../api/session'
import type { WorkspaceStore } from '../../state/store'
import { workspacePageUrl } from '../../links'
import { surfaceOf } from '../controls/schedule/params'
import { recordTarget } from '../notes/model'

export type VisitFields = { checkin?: boolean; mine?: boolean; kind?: string; segment_kind?: string; place?: string; origin?: string; destination?: string; stamp?: string; timezone?: string; end_timezone?: string; place_title?: string }
export type Files = [string, string][]

export function endpoints(item: QueryRow | undefined, fields?: VisitFields, table?: string) {
  if (!item || !fields || !table) return { from: '', to: '' }
  const { start, end, segment } = stopEndpoints(item, stopFields(fields))
  const from = recordAt(start, table), to = recordAt(end, table)
  return { from, to: segment || to !== from ? to : '' }
}

export function placePreset(id: string, places: readonly QueryRow[], stamps: Files = [], field?: string, title = 'title') {
  const v = places.find(p => p.record_id === id)?.values
  const stamp = field && v?.[field]
  const geo = typeof v?.lat === 'number' && Math.abs(v.lat) <= 90 && typeof v.lon === 'number' && Math.abs(v.lon) <= 180
    ? { lat: v.lat, lon: v.lon } : undefined
  return {
    placeId: v ? id : '',
    place: v ? { name: String(v[title] || ''), address: typeof v.address === 'string' ? v.address : undefined, geo } : {},
    stamp: typeof stamp === 'string' && stamps.some(([, objectId]) => stamp === objectId) ? stamp : undefined,
  }
}

/** Share only on request. The two directory operations refer to the staged original, and either commit
 * together with the footprint or leave the draft untouched. The idempotency key covers all three. */
export function sharePhotos(draft: { itemId: string; placeId: string; attachments: string[]; key: string; uploaded?: { file: File; id: string; stamp: boolean }[] }, directory: string, item?: string, place?: string): Operation[] {
  const link = {
    ...(item && draft.itemId ? { item: recordTarget(item, draft.itemId) } : {}),
    ...(place && draft.placeId ? { place: recordTarget(place, draft.placeId) } : {}),
  }
  return draft.attachments.flatMap((id, i) => {
    const upload = draft.uploaded?.find(u => u.id === id && !u.stamp && u.file.type.startsWith('image/'))
    if (!upload) return []
    const name = draft.key + '-' + i + (upload.file.name.match(/\.[a-z0-9]{1,8}$/i)?.[0] ?? '')
    const member = { entity_id: directory, name, expect: { rev: 0 } }
    return [
      { op: 'dir.set_member', ...member, member: { kind: 'file', object_id: id } },
      ...(Object.keys(link).length ? [{ op: 'dir.link', ...member, link }] : []),
    ]
  })
}

export const localTime = (ms: number, tz: string) => {
  const p = zonedParts(ms, tz)
  return new Date(Date.UTC(p.y, p.m - 1, p.d, p.h, p.mi, p.s, ms % 1000)).toISOString().slice(0, -1)
}

type StoredFile = { __aiwsFile: ArrayBuffer; name: string; type: string; lastModified: number }

async function storeFiles(value: unknown): Promise<unknown> {
  if (value instanceof File) return { __aiwsFile: await value.arrayBuffer(), name: value.name, type: value.type, lastModified: value.lastModified }
  if (Array.isArray(value)) return Promise.all(value.map(storeFiles))
  if (!value || typeof value !== 'object') return value
  return Object.fromEntries(await Promise.all(Object.entries(value).map(async ([k, v]) => [k, await storeFiles(v)])))
}

function restoreFiles(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(restoreFiles)
  if (!value || typeof value !== 'object' || value instanceof File) return value
  const file = value as StoredFile
  if (file.__aiwsFile instanceof ArrayBuffer) return new File([file.__aiwsFile], file.name, { type: file.type, lastModified: file.lastModified })
  return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, restoreFiles(v)]))
}

export async function draftStorage<T>(key: string, draft?: T | null): Promise<T | undefined> {
  const encoded = await storeFiles(draft)
  const db = await new Promise<IDBDatabase>((resolve,reject) => {
    const request = indexedDB.open('aiworkspace-footprints', 1)
    request.onupgradeneeded = () => request.result.createObjectStore('drafts')
    request.onerror = () => reject(request.error)
    request.onsuccess = () => resolve(request.result)
  })
  try {
    return await new Promise<T | undefined>((resolve,reject) => {
      const tx = db.transaction('drafts', draft === undefined ? 'readonly' : 'readwrite')
      const drafts = tx.objectStore('drafts')
      const read = draft === undefined ? drafts.get(key) : null
      if (draft === null) drafts.delete(key)
      else if (draft) drafts.put(encoded,key)
      tx.oncomplete = () => resolve(restoreFiles(read?.result) as T | undefined)
      tx.onabort = () => reject(tx.error)
    })
  } finally { db.close() }
}

export async function choices(session: WorkspaceSession, source?: string, actor?: string) {
  const rows: QueryRow[] = []
  if (!source) return rows
  let cursor: string | undefined
  do {
    const page = await session.query({ source_id: source, cursor, limit: 300, consistency: 'snapshot',
      ...(actor ? { filter: { op: 'cmp' as const, field_id: 'actor', operator: 'eq', value: actor } } : {}) })
    rows.push(...page.rows)
    cursor = page.next_cursor ?? undefined
  } while (cursor)
  return rows
}

export async function read(session: WorkspaceSession, source: string, id: string) {
  const row = (await session.read<QueryRow>(source, { kind: 'table_record', record_id: id })).content
  const [object, oid] = ndn.footprintObjectFromJsonChecked(row.meta?.footprint_id)
  if (oid.toString() !== row.values.footprint_id) throw new Error('Footprint ObjId mismatch')
  return { row, object }
}

export function footprintOrigin(store: WorkspaceStore, sourceId: string, record: string, cellId?: string | null, surfaceId?: string) {
  const { session } = store
  const info = session.info()
  const pageId = surfaceId ?? surfaceOf(store, cellId ?? undefined)
  const page = pageId ? store.outline.get(pageId) : undefined
  const url = workspacePageUrl(info.public_base, info.title,
    page && { id: page.entity_id, title: page.title ?? page.name ?? '' }, cellId, cellId ? { record } : undefined)
  return { app_id: 'aiworkspace', workspace_id: session.workspaceId, source_id: sourceId, record_id: record, ...(url ? { url } : {}) }
}

export function isOwnFootprint(row: QueryRow, principal: string | null, actor: string) {
  const v = row.values
  return !!actor && v.actor === actor && (v.attribution === 'signed' || (v.attribution === 'self' && !!principal && v.added_by === principal))
}

export function matchingVisit(row: QueryRow, item: string, place: string, name: string) {
  const v = row.values
  return (recordRefId(v.item) ?? '') === item && (recordRefId(v.place) ?? '') === place &&
    (!!place || (!!name.trim() && name.trim() === v.place_name))
}

export function postcardId(row: QueryRow) {
  const meta = row.meta?.stamp as { footprint_id?: string; postcard?: string } | undefined
  return meta?.footprint_id === row.values.footprint_id && meta?.postcard && ndn.isFileRef(meta.postcard) ? meta.postcard : undefined
}

export async function fetchPostcard(session: WorkspaceSession, sourceId: string, row: QueryRow, download = false) {
  const object_id = postcardId(row)
  if (!object_id) throw new Error('Postcard unavailable')
  const ticket = await session.call<{ url: string; can_export: boolean }>('asset.stream_url', {
    workspace_id: session.workspaceId, object_id,
    postcard: { source_id: sourceId, record_id: row.record_id, footprint_id: row.values.footprint_id, export: download },
  })
  if (!ticket.url || (download && !ticket.can_export)) throw new Error('Postcard unavailable')
  const response = await fetch(ticket.url, { cache: 'no-store' })
  if (!response.ok) throw new Error('Postcard unavailable')
  const image = await response.blob()
  return { image, canExport: ticket.can_export }
}

export function visibleDurations(rows: readonly QueryRow[]) {
  const durations = footprintDurations(rows)
  const visible = new Map(rows.map(r => [r.record_id, r.values]))
  for (const id of durations.keys()) {
    const v = visible.get(id)!
    const arrival = visible.get(footprintRecordId({ actor: String(v.actor), visit_id: String(v.visit_id), kind: 'arrive' }))
    if (!arrival || recordRefId(arrival.item) !== recordRefId(v.item) || recordRefId(arrival.place) !== recordRefId(v.place)) durations.delete(id)
  }
  return durations
}
