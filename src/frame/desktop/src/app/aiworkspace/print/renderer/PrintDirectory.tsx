import { useCallback } from 'react'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import type { CellPayload } from '../../api/types'
import { useProjectedRecords } from '../../ui/controls/data/records'
import type { DirectoryContent } from '../../ui/directory/model'
import type { PhotoConfig } from '../../ui/directory/photos'
import { printAssetUrl } from './assets'

/** A print session has no shell or live directory service. Only use files and explicit
 * links in the readable snapshot. Never expand an unresolved filter to the full folder. */
export function PrintDirectory({ id, payload }: { id: string; payload: CellPayload }) {
  const store = useStore()
  const { t } = useAiwsText()
  const load = useCallback(async () => (await store.session.read<DirectoryContent>(id)).content.payload, [store, id])
  const { data, error } = useLoad(load, 0)
  const config = (payload.config ?? {}) as PhotoConfig
  const day = config.fixed_day
  const field = config.item_fields?.date
  const items = payload.bindings?.items?.entity_id
  const rows = useProjectedRecords(day != null && field ? items : undefined, undefined,
    typeof day === 'number' && field ? { op: 'cmp', field_id: field, operator: 'eq', value: 'D' + day } : undefined)
  if (error) return null
  if (!data || rows.loading) return <div className="aiws-block-loading">{t('aiworkspace.blocks.loading')}</div>
  const unavailable = <div className="aiws-print-blank">{t('aiworkspace.printrender.unprintable')}</div>
  if (data.mount || rows.error || config.filter || config.presets?.some(p => p.filter) || config.wall_filter ||
    (day != null && (!Number.isSafeInteger(day) || !field || !items))) return unavailable
  const records = new Set(rows.rows.map(r => r.record_id))
  const files = Object.entries(data.members ?? {}).flatMap(([name, member]) => {
    if (member.kind !== 'file') return []
    const link = data.links?.[name]?.item ?? member.link?.item
    if (day != null && (link?.entity_id !== items || link?.selector?.kind !== 'table_record' || !records.has(link.selector.record_id))) return []
    return [{ name, member }]
  })
  const byId = new Map(files.map(f => [f.member.object_id, f]))
  const shown = config.wall ? (config.picks ?? []).flatMap(p => byId.get(p.object_id) ?? []) : files
  if (!shown.length) return Object.keys(data.members ?? {}).length ? unavailable :
    <div className="aiws-muted">{t('aiworkspace.directory.emptyTitle')}</div>
  return <div className="aiws-print-directory">{shown.map(({ name, member }) => {
    const url = printAssetUrl(member.object_id)
    return <figure key={name}>
      {url && member.media_type?.startsWith('image/') && <img src={url} alt="" />}
      <figcaption>{name}</figcaption>
    </figure>
  })}</div>
}
