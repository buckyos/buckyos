import { addFootprint, footprintRecordId, ndn, recordRef } from 'buckyos'
import type { WorkspaceStore } from '../../state/store'
import type { Operation, QueryRow } from '../../api/types'
import { loadImage } from './checkinArt'
import { png, renderPostcard, renderStamp, type Postcard } from './postcardPrint'
import { fetchPostcard, footprintOrigin, matchingVisit, postcardId, read, sharePhotos } from './footprints'
import { outcomeReason } from './TableTree'

type Asset = { file: File; id?: string }
export type Impression = {
  key: string; source: string; itemTable?: string; placeTable?: string; itemId: string; placeId: string
  album?: string; object: ndn.FootprintObject; stamp: Asset; postcard: Asset; photo?: Asset
  operations?: Operation[]
}
export type Receipt = { row: QueryRow; original: Awaited<ReturnType<typeof fetchPostcard>> }

export async function preparePhoto(file: File) {
  if (!/^image\/(jpeg|png|webp|gif|avif|heic|heif|bmp)$/i.test(file.type)) throw new Error('Invalid image')
  const image = await loadImage(file)
  const ratio = Math.min(1, 2400 / Math.max(image.naturalWidth, image.naturalHeight))
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(image.naturalWidth * ratio))
  canvas.height = Math.max(1, Math.round(image.naturalHeight * ratio))
  const context = canvas.getContext('2d')
  if (!context) throw new Error('Photo unavailable')
  context.fillStyle = 'white'
  context.fillRect(0, 0, canvas.width, canvas.height)
  context.drawImage(image, 0, 0, canvas.width, canvas.height)
  const blob = await new Promise<Blob>((ok, fail) => canvas.toBlob(b => b ? ok(b) : fail(new Error('Photo unavailable')), 'image/jpeg', 0.93))
  return new File([blob], 'photo.jpg', { type: 'image/jpeg' })
}

export function arrivals(rows: readonly QueryRow[], principal: string | null, actor: string, item: string, place: string, name: string, at: number) {
  const used = new Set(rows.filter(r => r.values.actor === actor && r.values.kind !== 'arrive').map(r => r.values.visit_id))
  return rows.filter(row => {
    const v = row.values
    const trusted = v.attribution === 'signed' || (v.attribution === 'self' && v.added_by === principal)
    return v.kind === 'arrive' && v.actor === actor && trusted && !used.has(v.visit_id) && matchingVisit(row, item, place, name) && Date.parse(String(v.occurred_at)) <= at
  }).sort((a, b) => Date.parse(String(b.values.occurred_at)) - Date.parse(String(a.values.occurred_at)))
}

export async function freezeCheckin(store: WorkspaceStore, refs: Pick<Impression, 'itemTable' | 'placeTable' | 'source' | 'itemId' | 'placeId' | 'album'>,
  card: Postcard, place: ndn.Place, photo: File | undefined, arrival: QueryRow | undefined, cellId?: string | null, surfaceId?: string) {
  const { session } = store
  const actor = session.info().did
  if (!actor) throw new Error('Missing DID')
  let visit_id = ndn.newFootprintVisitId()
  if (arrival) {
    const { row, object } = await read(session, refs.source, arrival.record_id)
    if (card.kind !== 'leave' || row.values.footprint_id !== arrival.values.footprint_id ||
        object.actor !== actor || object.kind !== 'arrive' || object.occurred_at_ms > card.at ||
        !arrivals([row], session.principal, actor, refs.itemId, refs.placeId, card.name, card.at).length) throw new Error('Arrival changed')
    place = object.place
    visit_id = object.visit_id
  }
  const identity = { actor, visit_id, kind: card.kind }
  const object = ndn.buildFootprint({ ...identity, place, occurred_at_ms: card.at, tz: card.tz, note: card.note,
    origin: footprintOrigin(store, refs.source, footprintRecordId(identity), cellId, surfaceId) })
  const exact = { ...card, name: object.place.name ?? object.place.address!, note: object.note ?? '' }
  const seal = renderStamp(exact)
  const [stamp, postcard] = await Promise.all([png(seal), png(renderPostcard(exact, seal))])
  const asset = (data: Blob, name: string) => ({ file: new File([data], name + '.png', { type: 'image/png' }) })
  return { ...refs, key: crypto.randomUUID(), object, stamp: asset(stamp, 'stamp'), postcard: asset(postcard, 'postcard'), photo: photo && { file: photo } }
}

export async function readCheckinReceipt(session: WorkspaceStore['session'], frozen: Impression): Promise<Receipt> {
  const { source } = frozen
  const recordId = footprintRecordId(frozen.object)
  const { row } = await read(session.onlineSession?.() ?? session, source, recordId)
  if (postcardId(row) !== frozen.postcard.id || row.values.footprint_id !== ndn.footprintObjectFromJsonChecked(frozen.object)[1].toString()) throw new Error('Footprint changed')
  const original = await fetchPostcard(session, source, row)
  const image = await loadImage(original.image)
  if (!original.canExport || image.naturalWidth !== 1200 || image.naturalHeight !== 1280) throw new Error('Postcard unavailable')
  return { row, original }
}

export async function submitCheckin(store: WorkspaceStore, frozen: Impression, save: (value: Impression) => Promise<void>, label: string) {
  const { session } = store
  const { key, source, itemTable, placeTable, itemId, placeId, album } = frozen
  const recordId = footprintRecordId(frozen.object)
  if (frozen.operations) {
    const pending = session.offline?.pending().find(p => p.idempotency_key === key)
    if (pending) {
      if (['rejected', 'conflict', 'blocked_asset'].includes(pending.state)) await session.offline?.requeuePending(key)
      return null
    }
    const status = await session.submissionStatus(session.info().epoch, key)
    if (status.status === 'accepted') return readCheckinReceipt(session, frozen)
  }
  let next = frozen
  for (const role of ['stamp', 'photo', 'postcard'] as const) {
    const asset = next[role]
    if (!asset || (asset.id && await (session.onlineSession?.() ?? session).assetStreamUrl(asset.id))) continue
    const { object_id } = await session.uploadAsset(asset.file, asset.file.name)
    if (!ndn.isFileRef(object_id) || (asset.id && asset.id !== object_id)) throw new Error('File changed')
    next = { ...next, [role]: { ...asset, id: object_id } }
    await save(next)
  }
  const attachments = next.photo?.id ? [next.photo.id] : []
  const object = ndn.buildFootprint({ ...next.object, stamp: next.stamp.id, attachments })
  const op = addFootprint(source, object, { place: placeTable && placeId ? recordRef(placeTable, placeId) : null,
    item: itemTable && itemId ? recordRef(itemTable, itemId) : null })
  const operations: Operation[] = next.operations ?? [
    { ...op, postcard: next.postcard.id },
    ...(album && next.photo?.id ? sharePhotos({ key, placeId, itemId, attachments, uploaded: [
      { file: next.photo.file, id: next.photo.id, stamp: false },
    ] }, album, itemTable, placeTable) : []),
  ]
  next = { ...next, object, operations }
  await save(next)
  const result = await store.submit({ editId: 'footprint/' + recordId, label, operations, idempotencyKey: key })
  if (result.status === 'saved_locally') return null
  if (result.status !== 'accepted') throw new Error(outcomeReason(result))
  return readCheckinReceipt(session, next)
}
