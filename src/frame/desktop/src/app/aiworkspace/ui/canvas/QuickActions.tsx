import { useWorkspaceRoot } from '../window'
import { useRef, useState, useSyncExternalStore } from 'react'
import { createPortal } from 'react-dom'
import { boundIds } from 'buckyos'
import { Plus, X } from 'lucide-react'
import type { Json } from '../../api/types'
import { QuickForm, type FormItem } from './QuickForm'
import { endpoints } from '../table/footprints'
import { useReadOnlyReason, useStore, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useRecords } from '../controls/data/records'
import { selectedStop, useMapPresentation } from '../controls/schedule/state'
import type { PhotoRef } from '../directory/model'
import { uploadQueue } from '../directory/uploads'
import { recordTarget, type StartNote } from '../notes/model'
import { usePhone } from '../shell/shellContext'
import { FootprintLayer, FootprintPanel } from '../table/FootprintPanel'
import './quick.css'

type Ref = { entity_id: string }
export type SelectionSpec = { source: Ref; map?: Ref; title: string; field: string; param: string; value?: string; all?: string; empty?: string;
  kind?: string; segment_kind?: string; origin?: string; destination?: string; stamp?: string; timezone?: string; end_timezone?: string; label?: string; place?: Ref; place_field: string; place_title: string; mirror?: { prefix: string; strip: string; after: string } }
export type QuickItem = FormItem | { action: 'note' | 'upload' | 'footprint'; target?: Ref; title?: string; args?: StartNote; bindings?: Record<string, Ref> }

export function QuickActions({ selection, surfaceId, items, params, onNote, canNote }: {
  selection?: SelectionSpec; params?: Record<string, Json>; canNote?: boolean; surfaceId: string; items: QuickItem[]; onNote: (start: StartNote) => void
}) {
  const host = useWorkspaceRoot()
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
  const mirror = selection?.mirror
  const mirrored = mirror?.prefix && surfaceId.startsWith(mirror.prefix) ? mirror.strip + surfaceId.slice(mirror.prefix.length) : undefined
  const value = selection?.value ?? mirrored ?? (selection && params?.[selection.param])
  const footprint = items.find(i => i.action === 'footprint')
  const dir = items.find(i => i.action === 'upload')?.target?.entity_id
  const { snapshot: records } = useRecords(menu || foot ? selection?.source?.entity_id : undefined)
  const { snapshot: places } = useRecords(menu || foot ? selection?.place?.entity_id : undefined)
  const { snapshot: visits } = useRecords(foot ? footprint?.target?.entity_id : undefined)
  const mapId = phone && selection?.map?.entity_id
  const map = mapId && ui.byId.get(mapId)
  const scope = useMapPresentation(map && map.parent_id === surfaceId && boundIds(map.bindings?.stops)[0] === selection?.source.entity_id ? map.entity_id : undefined)
  const indexed = scope?.records && new Map(records.rows.map(r => [r.record_id, r]))
  const options = indexed && scope?.records ? scope.records.flatMap(id => indexed.get(id) ?? []) : selection ? records.rows.filter(row => value === selection.all || value == null ||
    (value === selection.empty ? !row.values[selection.field] : row.values[selection.field] === value)) : []
  const selected = options.find(r => r.record_id === record)
  const group = selection && selected?.values[selection.field]
  const mirrorId = mirror && typeof group === 'string' && group.startsWith(mirror.strip) ? mirror.prefix + group.slice(mirror.strip.length) : undefined
  const visitFields = selection
    ? { place: selection.place_field, place_title: selection.place_title, timezone: selection.timezone, end_timezone: selection.end_timezone, kind: selection.kind, segment_kind: selection.segment_kind, origin: selection.origin, destination: selection.destination, stamp: selection.stamp } : undefined
  const visitSource = footprint?.target && ui.byId.get(footprint.target.entity_id)
  const visitReason = !store.session.info().did ? t('aiworkspace.foot.identity') :
    !visitSource?.capabilities.includes('append') || visitSource.source ? t('aiworkspace.table.readOnly.noAppend') : ''
  const { from, to } = endpoints(selected, visitFields, selection?.place?.entity_id)
  const place = from || to
  const placeTitle = selection && places.rows.find(row => row.record_id === place)?.values[selection.place_title]
  const queue = uploadQueue(store)
  useSyncExternalStore(queue.subscribe, queue.snapshot)
  const labels: Record<string, string> = { note: t('aiworkspace.blocks.note.start'), upload: t('aiworkspace.common.upload'), footprint: t('aiworkspace.foot.add') }
  const label = (item: QuickItem) => item.action === 'form' ? (typeof item.title === 'string' && item.title.trim() || t('aiworkspace.table.record.newTitle')) : item.title || labels[item.action]
  const enabled = items.map((item, index) => ({ item, index })).filter(({ item }) => {
    if (!item || disabled) return false
    if (item.action === 'note' && !item.target) return canNote
    const id = item.target?.entity_id
    const target = id ? ui.byId.get(id) : undefined
    if (!target || target.deleted || !target.capabilities.includes('read')) return false
    if (item.action === 'form') {
      if (target.type_id !== 'buckyos.table-source' || target.schema_id === 'buckyos.footprint@1' || target.source || !target.capabilities.includes('append')) return false
      if (item.upload == null) return true
      const dir = ui.byId.get(item.upload.entity_id)
      return dir && dir.type_id === 'buckyos.dir' && !dir.deleted && !dir.source && dir.capabilities.includes('read') && dir.capabilities.includes('append')
    }
    if (item.action === 'note') return target.kind === 'surface' && target.capabilities.includes('comment')
    if (item.action === 'footprint') return target.schema_id === 'buckyos.footprint@1' && (!!visitFields || !visitReason)
    return target.capabilities.includes('append') && item.action === 'upload' && target.type_id === 'buckyos.dir'
  })
  if (!enabled.length) return null
  const active = form && enabled.find(({ item }) => form.key === JSON.stringify(item))?.item
  const photoRef = (entity_id: string, record_id: string): PhotoRef => ({ entity_id, selector: { kind: 'table_record', record_id } })
  return <>
    <button type="button" className="aiws-note-start is-primary" data-testid="aiws-quick" aria-label={enabled.map(({ item }) => label(item)).join(' / ')} aria-expanded={menu}
      onClick={() => { choose(selectedStop(store, surfaceId, selection?.source?.entity_id) ?? ''); setMenu(!menu) }}>
      {menu ? <X size={24} aria-hidden="true" /> : <Plus size={24} aria-hidden="true" />}
    </button>
    {menu && <div className="aiws-quick-menu" onPointerDown={e => e.stopPropagation()}>
      {selection && <select value={selected?.record_id ?? ''} data-testid="aiws-quick-record" onChange={e => choose(e.target.value)}>
        <option value="">{selection.label || '—'}</option>
        {options.map(row => <option key={row.record_id} value={row.record_id}>{String(row.values[selection.field] ?? '')} {String(row.values[selection.title])}</option>)}
      </select>}
      {enabled.map(({ item, index }) => <button type="button" key={index} disabled={(item.action === 'form' && !params) || (item.action === 'footprint' && !!visitReason)} data-testid={'aiws-quick-' + item.action} onClick={() => {
        if (item.action === 'upload') { input.current?.click(); return }
        if (item.action === 'footprint') setFoot(true)
        if (item.action === 'form') setForm({ key: JSON.stringify(item), params: { ...params } })
        if (item.action === 'note') onNote({ ...item.args, surface: item.target?.entity_id,
          ...(selection && selected ? { mirrorId, after: mirror?.after, about: recordTarget(selection.source.entity_id, selected.record_id) } : {}) })
        setMenu(false)
      }}>{label(item)}{item.action === 'footprint' && visitReason && <small> · {visitReason}</small>}</button>)}
      {dir && <input ref={input} hidden type="file" multiple accept="image/*,video/*" data-testid="aiws-quick-files" onChange={e => {
        const link = selected && selection ? { item: photoRef(selection.source.entity_id, selected.record_id),
          ...(place && selection.place ? { place: photoRef(selection.place.entity_id, place) } : {}) } : undefined
        queue.add(dir, { entityId: dir, prefix: '' }, Array.from(e.target.files ?? []).map(file => ({ file, name: file.name, mode: 'new', link })))
        e.target.value = ''
      }}/>}
      {dir && queue.list(dir).map(job => <span key={job.id}>{job.name} · {job.error ?? job.state}
        {(job.state === 'failed' || job.state === 'paused') && <button onClick={() => queue.retry(job.id)}>{t('aiworkspace.common.retry')}</button>}</span>)}
    </div>}
    {form && active?.action === 'form' && <QuickForm key={form.key} surfaceId={surfaceId} item={active} title={label(active)} params={form.params} onClose={() => setForm(undefined)} />}
    {footprint?.action === 'footprint' && footprint.target && foot && !visitReason && enabled.some(({ item }) => item.action === 'footprint') && createPortal(
      <FootprintLayer active onClose={() => setFoot(false)}>
        <div className={'aiws-table-record' + (phone ? ' is-phone' : '')} role="dialog" aria-modal="true" aria-label={labels.footprint}
          data-testid="aiws-quick-visit" onPointerDown={e => e.stopPropagation()} onKeyDown={e => { if (e.key === 'Escape') { e.stopPropagation(); setFoot(false) } }}>
          {visits.error || (visits.loading ? '…' : <FootprintPanel sourceId={footprint.target.entity_id} surfaceId={surfaceId} state={{ kind: 'new' }}
            preset={{ itemId: selected?.record_id ?? '', placeId: place, place: placeTitle ? { name: String(placeTitle) } : {}, fields: visitFields }}
            fields={[...visits.fields]} onClose={() => setFoot(false)} canAppend canDelete={false} bindings={footprint.bindings ?? {}} />)}
        </div>
      </FootprintLayer>, host)}
  </>
}
