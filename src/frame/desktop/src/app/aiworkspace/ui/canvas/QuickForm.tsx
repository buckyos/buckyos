import { useWorkspaceRoot } from '../window'
import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { X } from 'lucide-react'
import { recordRef, recordRefId } from 'buckyos'
import { located, placeItem, type LatLon } from '@controls/map'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { randomId } from '../../api/ids'
import { describeError } from '../../api/session'
import type { FieldDef, Json, TableSourceContent } from '../../api/types'
import { useEntity, useLoad, useStore, useWriteAccess } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useRecords } from '../controls/data/records'
import { uploadQueue, type UploadJob } from '../directory/uploads'
import { useOverlayMounted } from '../shell/popover'
import { usePhone } from '../shell/shellContext'
import { insertRecordOp, missingRecordFields } from '../table/insert'
import { DraftRecordForm, useDraftRecord } from '../table/RecordForm'
import { outcomeReason } from '../table/TableTree'
import { namedReasons, namedValues, usePublishedForm } from '../uimacro/instances'

type Values = Record<string, Json>
export type FormItem = {
  action: 'form'
  args?: never
  title?: string
  target: { entity_id: string }
  defaults?: Values
  ask?: string[]
  location?: { lat?: string; lon?: string; place?: string }
  upload?: { entity_id: string; field: string }
}
type Props = { item: FormItem; surfaceId: string; title: string; params: Values; onClose: () => void }

function initial(field: FieldDef, value: Json, params: Values, viewer: string | null, now: Date) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return value
  if (value.$now === true) {
    if (field.type === 'date') return new Date(now.getTime() - now.getTimezoneOffset() * 60_000).toISOString().slice(0, 10)
    return now.toISOString()
  }
  if (value.$viewer !== true && typeof value.$param !== 'string') return value
  const key = String(value.$param)
  const resolved = value.$viewer === true ? viewer : Object.hasOwn(params, key) ? params[key] : undefined
  if (typeof resolved !== 'string') return resolved
  if (field.ref_purpose === 'record' && field.ref_table) return resolved ? recordRef(field.ref_table, resolved) : undefined
  if (field.type === 'multi_select' || (field.type === 'person' && field.multiple)) return [resolved]
  return resolved
}

function distance(a: LatLon, b: LatLon) {
  const rad = Math.PI / 180
  const h = Math.sin((b.lat - a.lat) * rad / 2) ** 2 + Math.cos(a.lat * rad) * Math.cos(b.lat * rad) * Math.sin((b.lon - a.lon) * rad / 2) ** 2
  return Math.round(12_742_000 * Math.asin(Math.sqrt(Math.min(h, 1))))
}

function Location({ config, field, value, set }: {
  config: NonNullable<FormItem['location']>; field?: FieldDef; value?: Json; set: (id: string, raw: string) => void
}) {
  const { t } = useAiwsText()
  const table = field?.ref_table
  const { snapshot } = useRecords(table)
  const [origin, setOrigin] = useState<LatLon>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const locate = () => {
    setError('')
    if (!navigator.geolocation) { setError(t('aiworkspace.map.locationUnsupported')); return }
    setBusy(true)
    navigator.geolocation.getCurrentPosition(({ coords }) => {
      const point = { lat: coords.latitude, lon: coords.longitude }
      setBusy(false)
      setOrigin(point)
      if (config.lat && config.lon) {
        set(config.lat, String(point.lat))
        set(config.lon, String(point.lon))
      }
    }, e => {
      setBusy(false)
      setError(t(e.code === 1 ? 'aiworkspace.map.locationDenied' : 'aiworkspace.map.locationUnavailable'))
    }, { timeout: 6000, maximumAge: 30000 })
  }
  const options = snapshot.rows.map(row => {
    const place = placeItem(row.record_id, row.values)
    return { ...place, metres: origin && located(place) ? distance(origin, place) : Infinity }
  }).sort((a, b) => a.metres - b.metres)
  return <>
    <button type="button" data-testid="quick-form-locate" disabled={busy} onClick={locate}>{t(busy ? 'aiworkspace.map.locating' : 'aiworkspace.map.currentLocation')}</button>
    {(error || snapshot.error) && <div role="status" className="aiws-muted">{error || snapshot.error}</div>}
    {field && table && <label className="aiws-record-row">{field.name}
      <select className="aiws-field-input" data-testid="quick-form-place" value={recordRefId(value, table) ?? ''} disabled={busy} onChange={e => {
        const id = e.target.value
        set(field.field_id, id ? JSON.stringify(recordRef(table, id)) : '')
        const p = options.find(place => place.id === id)
        if (config.lat && config.lon) {
          set(config.lat, p?.lat == null ? '' : String(p.lat))
          set(config.lon, p?.lon == null ? '' : String(p.lon))
        }
      }}>
        <option value="">{t('aiworkspace.data.value.notSet')}</option>
        {options.map(p => <option key={p.id} value={p.id}>{p.title || p.id}{Number.isFinite(p.metres) ? ' · ' + p.metres + ' m' : ''}</option>)}
      </select>
    </label>}
  </>
}

function Confirm({ item, surfaceId, title, params, onClose, table, files }: Props & { table: TableSourceContent; files: UploadJob[] }) {
  const { t } = useAiwsText()
  const store = useStore()
  const source = item.target.entity_id
  const schema = useEntity(source)?.schema_id
  const [recordId] = useState(() => randomId('r'))
  const [defaults] = useState(() => {
    const now = new Date()
    const preset: Values = {}
    for (const field of table.fields) {
      const key = field.field_id
      if (field.submitter || !item.defaults || !Object.hasOwn(item.defaults, key)) continue
      const value = initial(field, item.defaults[key], params, store.session.principal, now)
      if (value != null) preset[key] = value
    }
    if (item.upload) preset[item.upload.field] = files.map(file => ({
      entity_id: file.place.entityId, name: file.added!, ...(file.objectId ? { object_id: file.objectId } : {}),
    }))
    return preset
  })
  const [error, setError] = useState('')
  const [pending, setPending] = useState(false)
  const submitting = useRef(false)
  const location = item.location
  const order = new Set([...(item.ask ?? table.fields.map(f => f.field_id)), location?.lat, location?.lon, location?.place,
    ...missingRecordFields(store.core, table.fields, schema, defaults)])
  const fields = [...order].flatMap(id => {
    const field = table.fields.find(f => f.field_id === id)
    if (!field || field.submitter || id === item.upload?.field || id === table.payload.tree?.order_field) return []
    return [{ id: field.field_id, name: field.name, def: field, fallback: defaults[field.field_id] ?? field.default, base: table.base,
      sourceId: source, testId: 'aiws-record-field-' + field.field_id }]
  })
  const draft = useDraftRecord(fields)
  const values = { ...defaults, ...draft.values }
  for (const id of Object.keys(draft.drafts)) {
    if (id === location?.place && draft.drafts[id].length === 0) delete values[id]
  }
  usePublishedForm(surfaceId, () => ({ values: namedValues(table.fields, values), invalid: namedReasons(table.fields, draft.invalid) }))
  const add = async () => {
    if (submitting.current) return
    const invalid = { ...draft.invalid }
    for (const id of missingRecordFields(store.core, table.fields, schema, values)) {
      invalid[id] ??= t('aiworkspace.data.record.required', { name: table.fields.find(f => f.field_id === id)?.name ?? id })
    }
    draft.setErrors(invalid)
    if (Object.keys(invalid).length) { setError(Object.values(invalid)[0]); return }
    submitting.current = true
    setPending(true)
    try {
      const result = await store.submit({ editId: 'record:' + source + ':' + recordId, label: title,
        operations: [insertRecordOp(source, table.fields, recordId, values)] })
      if (result.status === 'accepted' || result.status === 'saved_locally') onClose()
      else setError(outcomeReason(result))
    } catch (e) { setError(describeError(e)) }
    finally { submitting.current = false; setPending(false) }
  }
  const place = fields.find(f => f.id === location?.place)
  return <form className="aiws-table-record-body" onSubmit={e => { e.preventDefault(); void add() }}>
    {files.map(file => <div key={file.id}>{file.added}</div>)}
    {location && <Location config={location} field={place?.def} value={place && values[place.id]} set={draft.set} />}
    <DraftRecordForm fields={fields.filter(f => f !== place)} draft={draft} ariaLabel={name => t('aiworkspace.data.record.newAria', { name })} />
    {error && <div role="alert" className="aiws-error">{error}</div>}
    <div className="aiws-table-record-actions">
      <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="submit" data-testid="quick-form-submit" disabled={pending} className="is-primary">{t('aiworkspace.table.record.add')}</button>
    </div>
  </form>
}

function UploadFirst({ table, ...props }: Props & { table: TableSourceContent }) {
  const { t } = useAiwsText()
  const queue = uploadQueue(useStore())
  const dir = props.item.upload?.entity_id
  const target = useEntity(dir ?? '')
  const [batch, setBatch] = useState<UploadJob[]>([])
  useEffect(() => {
    if (!dir) return
    return queue.subscribe(() => {
      const current = new Map(queue.list(dir).map(job => [job.id, job]))
      setBatch(old => old.map(job => current.get(job.id) ?? job))
    })
  }, [dir, queue])
  if (!dir || (batch.length && batch.every(job => job.state === 'done'))) return <Confirm {...props} table={table} files={batch}/>
  return <div className="aiws-table-record-body">
    <strong>{t('aiworkspace.directory.add.title')} · {target?.title || target?.name || dir}</strong>
    {!batch.length && <input type="file" multiple data-testid="quick-form-upload" onChange={event => {
      const files = Array.from(event.target.files ?? []).map(file => ({ file, name: file.name, mode: 'new' as const }))
      setBatch(queue.add(dir, { entityId: dir, prefix: '' }, files))
    }}/>}
    {batch.map(job => <div key={job.id}>{job.name} · {job.error || job.added || job.state}
      {(job.state === 'failed' || job.state === 'paused') && <button type="button" onClick={() => queue.retry(job.id)}>{t('aiworkspace.common.retry')}</button>}</div>)}
  </div>
}

function configured(item: FormItem, table: TableSourceContent) {
  const field = (id?: string) => table.fields.find(f => f.field_id === id && !f.submitter)
  const loc = item.location
  if (loc && !(loc.lat || loc.lon || loc.place)) return false
  if (loc?.place && field(loc.place)?.ref_purpose !== 'record') return false
  if ((loc?.lat || loc?.lon) && (loc.lat === loc.lon || field(loc.lat)?.type !== 'number' || field(loc.lon)?.type !== 'number')) return false
  if (item.upload && field(item.upload.field)?.type !== 'json') return false
  if (item.ask != null && (!Array.isArray(item.ask) || item.ask.some(id => !field(id)))) return false
  if (item.defaults != null && (typeof item.defaults !== 'object' || Array.isArray(item.defaults))) return false
  return Object.keys(item.defaults ?? {}).every(id => field(id)) && (!table.payload.data_mode || table.payload.data_mode === 'embedded')
}

export function QuickForm(props: Props) {
  const { t } = useAiwsText()
  const store = useStore()
  const phone = usePhone()
  useOverlayMounted(phone)
  const { item, title, onClose } = props
  useMobileBackHandler(phone ? onClose : null)
  const id = item.target.entity_id
  const target = useEntity(id)
  const table = useLoad(useCallback(() => store.session.read<TableSourceContent>(id), [store, id]))
  const write = useWriteAccess(target, 'append')
  const upload = useWriteAccess(useEntity(item.upload?.entity_id ?? ''), 'append')
  const error = table.error || (!write.editable || (item.upload && !upload.editable) ? t('aiworkspace.table.readOnly.noAppend')
    : table.data && !configured(item, table.data.content) ? t('aiworkspace.blocks.resolve.invalidConfig', { issues: title }) : null)
  return createPortal(
    <div className={'aiws-table-record' + (phone ? ' is-phone' : '')} role="dialog" aria-label={title} data-testid="quick-form"
      onKeyDown={e => { if (e.key === 'Escape' && !e.defaultPrevented) { e.stopPropagation(); onClose() } }} onPointerDown={e => e.stopPropagation()}>
      <div className="aiws-table-record-head"><b className="aiws-table-record-title">{title} · {target?.name || id}</b>
        <button type="button" className="aiws-table-btn" onClick={onClose} aria-label={t('aiworkspace.common.close')}><X size={18}/></button>
      </div>
      {error ? <div role="alert" className="aiws-error">{error}</div> : table.data ? <UploadFirst {...props} table={table.data.content}/> : '…'}
    </div>, useWorkspaceRoot())
}
