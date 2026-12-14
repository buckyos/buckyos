import { useRef, useState, useSyncExternalStore } from 'react'
import { createPortal } from 'react-dom'
import type { Json } from '../../api/types'
import { QuickForm, type FormItem } from './QuickForm'
import { recordAt } from '@controls/stops'
import { useReadOnlyReason, useStore, useUserState, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useRecords } from '../controls/data/records'
import { selectedStop } from '../controls/schedule/state'
import type { PhotoRef } from '../directory/model'
import { uploadQueue } from '../directory/uploads'
import { recordTarget, type StartNote } from '../notes/model'
import { usePhone } from '../shell/shellContext'
import { FootprintPanel } from '../table/FootprintPanel'
import { pageId, type Trip } from './pages'

export type QuickItem = FormItem | { action: 'note' | 'upload' | 'footprint'; target?: { entity_id: string }; args?: StartNote }

export function TripQuick({ trip, surfaceId, items, day, params, onNote, canNote }: {
  trip?: Trip; params?: Record<string, Json>; canNote?: boolean; surfaceId: string; items: QuickItem[]; day?: number; onNote: (start: StartNote) => void
}) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const phone = usePhone()
  const disabled = useReadOnlyReason()
  const { t } = useAiwsText()
  const [menu, setMenu] = useState(false)
  const [foot, setFoot] = useState(false)
  const [form, setForm] = useState<{ key: string; params: Record<string, Json> }>()
  const [record, choose] = useState('')
  const input = useRef<HTMLInputElement>(null)
  const personal = useUserState<{ day?: string }>('surface:' + surfaceId + '/params')
  const date = typeof day === 'number' ? 'D' + day : personal?.day
  const { snapshot: plan } = useRecords(menu || foot ? trip?.stops.entity_id : undefined)
  const { snapshot: places } = useRecords(menu || foot ? trip?.places.entity_id : undefined)
  const { snapshot: visits } = useRecords(foot ? trip?.footprints.entity_id : undefined)
  const options = plan.rows.filter(row => !date || date === 'all' || (date === 'none' ? !row.values.date : row.values.date === date))
  const selected = options.find(r => r.record_id === record)
  const planned = /^D(\d+)$/.exec(String(selected?.values.date))
  const dayPage = trip && planned ? pageId(trip, Number(planned[1])) : undefined
  const place = trip ? recordAt(selected?.values.place, trip.places.entity_id) : ''
  const placeTitle = places.rows.find(row => row.record_id === place)?.values.title
  const queue = uploadQueue(store)
  useSyncExternalStore(queue.subscribe, queue.snapshot)
  const labels: Record<string, string> = { note: t('aiworkspace.blocks.note.start'), upload: t('aiworkspace.scene.trip.upload'), footprint: t('aiworkspace.foot.add') }
  const label = (item: QuickItem) => item.action === 'form' ? (typeof item.title === 'string' && item.title.trim() || t('aiworkspace.table.record.newTitle')) : labels[item.action]
  const enabled = items.map((item, index) => ({ item, index })).filter(({ item }) => {
    if (!item || disabled) return false
    if (item.action === 'note' && !trip) return canNote && (!item.target || item.target.entity_id === surfaceId)
    const id = item.target?.entity_id
    const target = id ? ui.byId.get(id) : undefined
    if (!target || target.deleted || !target.capabilities.includes('read')) return false
    if (item.action === 'form') {
      if (target.type_id !== 'buckyos.table-source' || target.schema_id === 'buckyos.footprint@1' || target.source || !target.capabilities.includes('append')) return false
      if (item.upload == null) return true
      const dir = ui.byId.get(item.upload.entity_id)
      return dir && dir.type_id === 'buckyos.dir' && !dir.deleted && !dir.source && dir.capabilities.includes('read') && dir.capabilities.includes('append')
    }
    if (!trip) return false
    if (item.action === 'note') return id === trip.notes.entity_id && target.kind === 'surface' && target.capabilities.includes('comment')
    return target.capabilities.includes('append') && (item.action === 'upload' && id === trip.photos.entity_id && target.type_id === 'buckyos.dir' ||
      item.action === 'footprint' && id === trip.footprints.entity_id && target.schema_id === 'buckyos.footprint@1' && !!store.session.info().did)
  })
  if (!enabled.length) return null
  const active = form && enabled.find(({ item }) => form.key === JSON.stringify(item))?.item
  const photoRef = (entity_id: string, record_id: string): PhotoRef => ({ entity_id, selector: { kind: 'table_record', record_id } })
  return <>
    <button type="button" className="aiws-note-start" data-testid="trip-quick" aria-label={enabled.map(({ item }) => label(item)).join(' / ')} aria-expanded={menu}
      onClick={() => { choose(selectedStop(store, surfaceId) ?? ''); setMenu(!menu) }}>{menu ? '×' : '+'}</button>
    {menu && <div className="aiws-trip-menu" onPointerDown={e => e.stopPropagation()}>
      {trip && <select value={selected?.record_id ?? ''} data-testid="trip-quick-record" onChange={e => choose(e.target.value)}>
        <option value="">{t('aiworkspace.scene.trip.linkStop')}</option>
        {options.map(row => <option key={row.record_id} value={row.record_id}>{String(row.values.date ?? '')} {String(row.values.title)}</option>)}
      </select>}
      {enabled.map(({ item, index }) => <button type="button" key={index} disabled={item.action === 'form' && !params} data-testid={'trip-quick-' + item.action} onClick={() => {
        if (item.action === 'upload') { input.current?.click(); return }
        if (item.action === 'footprint') setFoot(true)
        if (item.action === 'form') setForm({ key: JSON.stringify(item), params: { ...params, ...(trip && date ? { day: date } : {}) } })
        if (item.action === 'note') onNote(trip ? { ...item.args, surface: trip.notes.entity_id, dayPage, about: selected ? recordTarget(trip.stops.entity_id, selected.record_id) : undefined } : item.args ?? {})
        setMenu(false)
      }}>{label(item)}</button>)}
      {trip && <input ref={input} hidden type="file" multiple accept="image/*,video/*" data-testid="trip-quick-files" onChange={e => {
        const link = selected ? { item: photoRef(trip.stops.entity_id, selected.record_id), ...(place ? { place: photoRef(trip.places.entity_id, place) } : {}) } : undefined
        const dir = trip.photos.entity_id
        queue.add(dir, { entityId: dir, prefix: '' }, Array.from(e.target.files ?? []).map(file => ({ file, name: file.name, mode: 'new', link })))
        e.target.value = ''
      }}/>}
      {trip && queue.list(trip.photos.entity_id).map(job => <span key={job.id}>{job.name} · {job.error ?? job.state}
        {(job.state === 'failed' || job.state === 'paused') && <button onClick={() => queue.retry(job.id)}>{t('aiworkspace.common.retry')}</button>}</span>)}
    </div>}
    {form && active?.action === 'form' && <QuickForm key={form.key} item={active} title={label(active)} params={form.params} onClose={() => setForm(undefined)} />}
    {trip && foot && enabled.some(({ item }) => item.action === 'footprint') && createPortal(
      <div className={'aiws-table-record' + (phone ? ' is-phone' : '')} role="dialog" data-testid="trip-footprint" onPointerDown={e => e.stopPropagation()} onKeyDown={e => { if (e.key === 'Escape') setFoot(false) }}>
        {visits.error || (visits.loading ? '…' : <FootprintPanel sourceId={trip.footprints.entity_id} state={{ kind: 'new' }}
          preset={{ itemId: selected?.record_id ?? '', placeId: place, place: placeTitle ? { name: String(placeTitle) } : {} }}
          fields={[...visits.fields]} onClose={() => setFoot(false)} canAppend canDelete={false}
          bindings={{ photos: trip.photos, stamps: trip.stamps }} />)}
      </div>, document.querySelector('.aiws-root') ?? document.body)}
  </>
}
