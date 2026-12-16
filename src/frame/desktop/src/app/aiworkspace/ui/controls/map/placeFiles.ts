import { resolveForm } from '@controls/tabledefs'
import { FOOTPRINT_SCHEMA_ID, footprintRecordId, ndn, recordRefId } from 'buckyos'
import type { WorkspaceSession } from '../../../api/session'
import type { AssetContent, EntityEnvelope, FieldDef, QueryRow, TableSourceContent } from '../../../api/types'
import type { WorkspaceStore } from '../../../state/store'
import type { DirectoryContent, DirectoryMember } from '../../directory/model'
import type { PreviewFile } from '../../directory/parts'
import { assetMediaType } from '../../media/kinds'
import { imageId } from '../../table/checkinArt'
import { isOwnFootprint, read } from '../../table/footprints'
import type { Place } from './PlaceDetail'

export type PlaceFile = PreviewFile & { canExport: boolean }

export function readable(entity?: EntityEnvelope) {
  return entity && !entity.deleted && entity.capabilities.includes('read') && !entity.degraded
}

export function assetRefs(place: Place, fields: readonly FieldDef[] | undefined, names: string[], images: boolean) {
  const ids = names.flatMap(name => {
    const field = fields?.find(f => f.field_id === name)
    const value = place.row.values[name]
    if (!images && field?.type === 'json' && Array.isArray(value)) return value.map(imageId)
    if (field?.type !== 'object_ref' || (field.ref_purpose && field.ref_purpose !== 'image')) return []
    return [imageId(value)]
  })
  return [...new Set(ids.filter(Boolean))]
}

export async function readAsset(store: WorkspaceStore, id: string, images: boolean): Promise<PlaceFile | undefined> {
  const result = await store.readBatched<AssetContent>(id)
  if (!readable(result) || result.type_id !== 'buckyos.asset-ref' || result.content.availability !== 'available') return
  const file = result.content.payload
  const name = file.file_name || result.title || result.name || id
  const media = assetMediaType(file.media_type, name)
  if (!file.object_id || (images && !media.startsWith('image/'))) return
  return {
    key: id, name, canExport: result.capabilities.includes('export'),
    member: { kind: 'file', object_id: file.object_id, media_type: media, size: file.size },
  }
}

export function placePhotos(place: Place, covers: PlaceFile[], members: Record<string, DirectoryMember>, extra: string[] | undefined,
  canExport: boolean, singleTable: boolean) {
  const files = [...covers]
  const seen = new Set(covers.map(f => f.member.object_id))
  const added = new Set(extra)
  for (const [key, member] of Object.entries(members)) {
    if (member.kind !== 'file' || !member.object_id || seen.has(member.object_id) || !assetMediaType(member.media_type, key).startsWith('image/')) continue
    const direct = member.link?.place
    if (direct) {
      if (direct.entity_id !== place.sourceId || recordRefId(direct, place.sourceId) !== place.id) continue
    } else if (!added.has(key) && !(singleTable && !member.item && !member.link?.item && member.place === place.id)) continue
    seen.add(member.object_id)
    files.push({ key: member.object_id, name: key.split('/').at(-1) || key, member, canExport })
  }
  return files
}

async function stampArtwork(online: WorkspaceSession, place: Place) {
  const table = await online.read<TableSourceContent>(place.sourceId)
  const spec = resolveForm(table.content.payload.config)?.stamp
  const artwork = new Set<unknown>()
  if (spec) {
    artwork.add(place.row.values[spec.field])
    const library = await online.read<DirectoryContent>(spec.directory.entity_id)
    if (library.type_id !== 'buckyos.dir' || !readable(library)) throw new Error('Unavailable stamp library')
    for (const member of Object.values(library.content.payload.members)) if (member.kind === 'file') artwork.add(member.object_id)
  }
  return artwork
}

export async function ownStamp(session: WorkspaceSession, source: string, rows: readonly QueryRow[], place: Place, active: () => boolean) {
  const online = session.onlineSession?.() ?? session
  const actor = session.info().did
  if (!actor) return
  const matches = (row: QueryRow) => isOwnFootprint(row, session.principal, actor) &&
    ['arrive', 'leave', 'checkin'].includes(String(row.values.kind)) && recordRefId(row.values.place, place.sourceId) === place.id &&
    typeof row.values.stamp === 'string' && ndn.isFileRef(row.values.stamp)
  const candidates = rows.filter(matches).sort((a, b) => Date.parse(String(b.values.occurred_at)) - Date.parse(String(a.values.occurred_at)))
  let library: ReturnType<typeof stampArtwork> | undefined
  for (const candidate of candidates) {
    if (!active()) return
    try {
      const { row, object } = await read(online, source, candidate.record_id)
      if (!active() || !matches(row) || typeof row.values.place !== 'object' || object.actor !== actor ||
        object.stamp !== candidate.values.stamp || !object.stamp || footprintRecordId(object) !== candidate.record_id ||
        row.values.footprint_id !== candidate.values.footprint_id) continue
      if ((await (library ??= stampArtwork(online, place))).has(object.stamp)) continue
      if (!active()) return
      const url = await online.assetStreamUrl(object.stamp)
      if (!url || !active()) continue
      const image = new Image()
      image.src = url
      await image.decode()
      if (image.naturalWidth && image.naturalHeight) return url
    } catch { continue }
  }
}

export function footprintBinding(entity?: EntityEnvelope) {
  return readable(entity) && entity?.schema_id === FOOTPRINT_SCHEMA_ID ? entity.entity_id : undefined
}
