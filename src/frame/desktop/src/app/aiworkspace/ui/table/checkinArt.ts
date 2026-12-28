import { ndn, recordRef } from 'buckyos'
import { placeCheckin, resolveForm } from '@controls/tabledefs'
import type { AssetContent, EntityEnvelope, Json, QueryRow, TableSourceContent } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import { readDirectory } from '../directory/ops'
import { object } from './checkin'

export type CheckinArt = { motif?: HTMLImageElement; cover?: HTMLImageElement; tint?: boolean }
export type ArtTarget = { table?: string; record?: string; stampField?: string; stampDirectory?: string; title?: string; values?: QueryRow['values'] }

export async function loadImage(blob: Blob): Promise<HTMLImageElement> {
  const image = new Image()
  const url = URL.createObjectURL(blob)
  try {
    image.src = url
    await image.decode()
    if (!image.naturalWidth || !image.naturalHeight) throw Error('Invalid image dimensions')
    return image
  } finally { URL.revokeObjectURL(url) }
}

export function canCompose(entity?: EntityEnvelope) {
  return entity && !entity.deleted && entity.capabilities.includes('read') && entity.capabilities.includes('export')
}

export async function stampLibrary(store: WorkspaceStore, directory: string) {
  const read = await readDirectory(store, directory)
  const dir = read.content.payload
  if (read.type_id !== 'buckyos.dir' || !canCompose(read) || dir.mount || !dir.meta?.footprint_stamps) return []
  return Object.entries(dir.members).flatMap(([name, m]) =>
    m.kind === 'file' && m.media_type?.startsWith('image/') && ndn.isFileRef(m.object_id) && (!m.added_by || m.added_by === read.created_by)
      ? [{ name, id: m.object_id }] : [])
}

export function imageId(value: unknown) {
  const ref = object(value)
  return !ref.workspace_id && !ref.selector && typeof ref.entity_id === 'string' ? ref.entity_id : ''
}

async function artwork(store: WorkspaceStore, file: string) {
  const image = await loadImage(await store.session.fetchAsset(file))
  image.dataset.file = file
  return image
}

async function picture(store: WorkspaceStore, id: string) {
  if (!id) return
  const read = await store.session.read<AssetContent>(id)
  if (read.type_id !== 'buckyos.asset-ref' || !canCompose(read) || read.content.availability !== 'available') return
  const file = read.content.payload
  if (!file.media_type?.startsWith('image/') || !ndn.isFileRef(file.object_id)) return
  return artwork(store, file.object_id)
}

export async function placeImages(store: WorkspaceStore, media: string, table: string, record: string) {
  const rows: QueryRow[] = []
  if (!media || !canCompose(store.outline.get(media))) return rows
  let cursor: string | undefined
  do {
    const page = await store.session.query({ source_id: media, cursor, consistency: 'snapshot', limit: 100,
      filter: { op: 'cmp', field_id: 'place', operator: 'eq', value: recordRef(table, record) } })
    rows.push(...page.rows.filter(row => imageId(row.values.image)))
    cursor = page.next_cursor ?? undefined
  } while (cursor)
  return rows.sort((a, b) => Number(b.values.priority ?? -Infinity) - Number(a.values.priority ?? -Infinity) || a.record_id.localeCompare(b.record_id))
}

export async function resolveArt(store: WorkspaceStore, values: Record<string, Json>, config: unknown, field?: string, directory?: string): Promise<CheckinArt> {
  const defaults = placeCheckin(config, values.title)
  const checkin = object(object(values.ext).checkin)
  const stamp = field && values[field]
  const motif = async () => {
    if (stamp && directory && typeof stamp === 'string') {
      const stamps = await stampLibrary(store, directory)
      if (stamps.some(s => s.id === stamp)) return artwork(store, stamp)
      return
    }
    return picture(store, imageId(checkin.motif === undefined ? defaults.motif : checkin.motif))
  }
  const cover = checkin.cover === undefined ? (values.cover ?? defaults.cover) : checkin.cover
  const [art, image] = await Promise.all([motif().catch(() => undefined), picture(store, imageId(cover)).catch(() => undefined)])
  return { motif: art, cover: image, tint: !stamp && checkin.motif === undefined && defaults.motif?.tint === true }
}

export async function loadCheckinArt(store: WorkspaceStore, { table, record, stampField, stampDirectory, title = 'title', values }: ArtTarget): Promise<CheckinArt> {
  if (!table || !record) return {}
  try {
    const source = await store.session.read<TableSourceContent>(table)
    if (!canCompose(source)) return {}
    const config = source.content.payload.config
    const spec = resolveForm(config)?.stamp
    const fields = values ?? (await store.session.read<QueryRow>(table, { kind: 'table_record', record_id: record })).content.values
    const row = title === 'title' ? fields : { ...fields, title: fields[title] }
    const media = placeCheckin(config, row.title).media?.entity_id
    const checkin = object(object(row.ext).checkin)
    const cover = media && !row.cover && checkin.cover === undefined
      ? (await placeImages(store, media, table, record).catch(() => [])).find(r => r.values.role === 'cover')?.values.image : undefined
    return resolveArt(store, cover ? { ...row, cover } : row, config, stampField || spec?.field, stampDirectory || spec?.directory?.entity_id)
  } catch { return {} }
}
