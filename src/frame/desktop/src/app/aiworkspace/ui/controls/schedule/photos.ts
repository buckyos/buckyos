import { useMemo } from 'react'
import type { CellPayload, Json, QueryRow } from '../../../api/types'
import { useEntity, useStore } from '../../../state/hooks'
import { useTableBase } from '../../baseDate'
import { useDirectoryListing } from '../../directory/listing'
import type { DirectoryMember } from '../../directory/model'
import { linkedPhotos } from '../../directory/photos'
import { assetMediaType } from '../../media/kinds'

const noop = () => {}

export function usePhotoDirectory(items?: string, photos?: string, places?: string, footprints?: string, itemFields?: Json) {
  const store = useStore()
  const directory = useEntity(photos ?? '')
  const source = (items || places) && directory?.type_id === 'buckyos.dir' && !directory.deleted && directory.capabilities.includes('read') ? directory.entity_id : ''
  const { base } = useTableBase(source ? items : undefined)
  const options = {
    ...(itemFields && { item_fields: itemFields }), ...(places && { places }), ...(items && { items }), ...(footprints && { footprints }),
    ...(base?.tz && { timezone: base.tz }), ...(base?.date && { base_date: base.date }),
  }
  const { data, error } = useDirectoryListing(store, source, options, noop)
  return source && !error && data?.entity_id === source && !data.mount && !data.truncated ? data : null
}

export function photoCandidates(members: Record<string, DirectoryMember>, items?: string, places?: string, imagesOnly = true) {
  return Object.fromEntries(Object.entries(members).filter(([name, m]) =>
    m.kind === 'file' && (!m.link?.item || m.link.item.entity_id === items) &&
    (!m.link?.place || m.link.place.entity_id === places || (!places && m.link.item?.entity_id === items)) &&
    (!imagesOnly || assetMediaType(m.media_type, name).startsWith('image/'))))
}

export function useCardPhotos(sourceId: string, bindings: CellPayload['bindings'], rows: readonly QueryRow[], itemFields?: Json) {
  const listing = usePhotoDirectory(sourceId, bindings?.photos?.entity_id, bindings?.places?.entity_id, bindings?.footprints?.entity_id, itemFields)
  return useMemo(() => {
    if (!listing) return null
    const targets = new Map(rows.map(row => [row.record_id, row.record_id]))
    const members = photoCandidates(listing.members, sourceId, bindings?.places?.entity_id)
    return linkedPhotos(members, targets, null, 1)
  }, [listing, rows, sourceId, bindings?.places?.entity_id])
}
