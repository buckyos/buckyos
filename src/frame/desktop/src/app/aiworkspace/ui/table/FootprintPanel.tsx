import { footprintActionKey } from './appearance'
import { useEffect, useMemo, useRef, useState } from 'react'
import { X } from 'lucide-react'
import { addFootprint, footprintRecordId, footprintTimeChoices, ndn, recordRef, recordRefId, zonedParts } from 'buckyos'
import { useStore } from '../../state/hooks'
import { workspacePageUrl } from '../../links'
import { surfaceOf } from '../controls/schedule/params'
import { useAiwsText } from '../../useAiwsText'
import type { QueryRow } from '../../api/types'
import type { WorkspaceSession } from '../../api/session'
import type { TableRecordPanelProps } from './RecordPanel'
import { outcomeReason } from './TableTree'
import { FootprintMedia } from './FootprintMedia'
import { listDirectory } from '../directory/listing'

type Draft = {
  key: string; visit: string; kind: ndn.FootprintKind; at: string; tz: string; instant?: number
  place: ndn.Place; placeId: string; itemId: string; pair?: string; title: string; note: string
  companions: { name: string; did?: string }[]; stamp?: string; attachments: string[]
  files: { file: File; stamp: boolean }[]; uploaded?: { file: File; id: string; stamp: boolean }[]; expect: string
}
const localTime = (ms: number, tz: string) => {
  const p = zonedParts(ms, tz)
  return new Date(Date.UTC(p.y, p.m - 1, p.d, p.h, p.mi, p.s, ms % 1000)).toISOString().slice(0, -1)
}
function initial(row?: QueryRow, object?: ndn.FootprintObject): Draft {
  let tz = object ? object.tz ?? 'UTC' : Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
  try { new Intl.DateTimeFormat('en', { timeZone: tz }) } catch { tz = 'UTC' }
  const instant = object?.occurred_at_ms ?? Date.now()
  return { key: crypto.randomUUID(), visit: object?.visit_id ?? ndn.newFootprintVisitId(), kind: object?.kind ?? 'checkin',
    at: localTime(instant, tz), instant, tz, place: object?.place ?? {}, placeId: recordRefId(row?.values.place) ?? '',
    itemId: recordRefId(row?.values.item) ?? '', title: object?.title ?? '', note: object?.note ?? '',
    companions: object?.companions ?? [], stamp: object?.stamp, attachments: object?.attachments ?? [],
    files: [], expect: String(row?.values.footprint_id ?? 'absent') }
}

async function draftStorage(key: string, draft?: Draft | null): Promise<Draft | undefined> {
  const db = await new Promise<IDBDatabase>((resolve,reject) => {
    const request = indexedDB.open('aiworkspace-footprints', 1)
    request.onupgradeneeded = () => request.result.createObjectStore('drafts')
    request.onerror = () => reject(request.error)
    request.onsuccess = () => resolve(request.result)
  })
  try {
    return await new Promise<Draft | undefined>((resolve,reject) => {
      const tx = db.transaction('drafts', draft === undefined ? 'readonly' : 'readwrite')
      const drafts = tx.objectStore('drafts')
      const read = draft === undefined ? drafts.get(key) : null
      if (draft === null) drafts.delete(key)
      else if (draft) drafts.put(draft,key)
      tx.oncomplete = () => resolve(read?.result)
      tx.onabort = () => reject(tx.error)
    })
  } finally { db.close() }
}

async function choices(session: WorkspaceSession, source?: string, actor?: string) {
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
async function read(session: WorkspaceSession, source: string, id: string) {
  const row = (await session.read<QueryRow>(source, { kind: 'table_record', record_id: id })).content
  const [object, oid] = ndn.footprintObjectFromJsonChecked(row.meta?.footprint_id)
  if (oid.toString() !== row.values.footprint_id) throw new Error('Footprint ObjId mismatch')
  return { row, object }
}

export function FootprintPanel({ sourceId, cellId, surfaceId, state, onClose, fields, bindings, canAppend, canDelete, pager, preset }: Pick<TableRecordPanelProps,
  'sourceId' | 'state' | 'onClose' | 'fields' | 'bindings' | 'canAppend' | 'canDelete'> & {
    cellId?: string | null; surfaceId?: string
    pager?: TableRecordPanelProps['pager']; preset?: Pick<Draft, 'itemId' | 'placeId' | 'place'>
  }) {
  const store = useStore()
  const initialPreset = useRef(preset)
  const { session } = store
  const { t } = useAiwsText()
  const info = session.info()
  const actor = info.did
  const id = state.kind === 'edit' ? state.recordId : ''
  const scope = JSON.stringify([session.principal,session.workspaceId,info.epoch,sourceId,id])
  const photoDir = bindings?.photos?.entity_id
  const stampDir = bindings?.stamps?.entity_id
  const [original, setOriginal] = useState<Awaited<ReturnType<typeof read>>>()
  const [draft, setDraft] = useState<Draft>()
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [places, setPlaces] = useState<QueryRow[]>([])
  const [items, setItems] = useState<QueryRow[]>([])
  const [mine, setMine] = useState<QueryRow[]>([])
  const [photos, setPhotos] = useState<[string,string][]>([])
  const [stamps, setStamps] = useState<[string,string][]>([])
  const placeTable = fields.find(f => f.field_id === 'place')?.ref_table
  const itemTable = fields.find(f => f.field_id === 'item')?.ref_table
  const saved = useRef(Promise.resolve())
  const persist = (next: Draft | null) => {
    saved.current = saved.current.then(() => draftStorage(scope, next)).then(() => {}).catch(() => setError(t('aiworkspace.foot.storage')))
    return saved.current
  }
  useEffect(() => {
    let active = true
    async function load() {
      const data = id ? await read(session,sourceId,id) : undefined
      const saved = await draftStorage(scope).catch(() => undefined)
      if (!active) return
      setOriginal(data)
      const fresh = initial(data?.row,data?.object)
      if (saved && !saved.pair && saved.expect !== fresh.expect) setError(t('aiworkspace.foot.conflict'))
      setDraft(saved ?? { ...fresh, ...initialPreset.current })
    }
    void load().catch(e => setError(String(e)))
    const loadChoices = (source: string | undefined, set: (rows: QueryRow[]) => void, did?: string) => {
      void choices(session, source, did).then(rows => { if (active) set(rows) }).catch(() => {})
    }
    loadChoices(placeTable, setPlaces)
    loadChoices(itemTable, setItems)
    if (actor) loadChoices(sourceId, setMine, actor)
    for (const key of ['photos','stamps'] as const) {
      const dir = key === 'photos' ? photoDir : stampDir
      if (dir) void listDirectory(store,dir,{}).then(list => {
        if (!active || !list) return
        const files: [string,string][] = []
        for (const [name,m] of Object.entries(list.members)) {
          if (m.kind === 'file' && ndn.isFileRef(m.object_id) && (key === 'stamps' ? m.media_type?.startsWith('image/') : m.added_by === session.principal)) files.push([name,m.object_id])
        }
        if (key === 'photos') setPhotos(files)
        else setStamps(files)
      }).catch(() => {})
    }
    return () => { active = false }
  }, [session, scope, actor, sourceId, id, placeTable, itemTable, store, photoDir, stampDir, t])

  const at = draft?.at, zone = draft?.tz
  const times = useMemo(() => at && zone ? footprintTimeChoices(at, zone) : [], [at, zone])
  const header = <div className="aiws-table-record-head"><b className="aiws-table-record-title">{t(id ? 'aiworkspace.foot.detail' : 'aiworkspace.foot.add')}</b>
    <button type="button" className="aiws-table-btn" onClick={onClose} aria-label={t('aiworkspace.common.close')}><X size={18} /></button></div>
  if (!draft) return <>{header}<div className="aiws-table-record-body">{error || '…'}</div></>
  const d = draft
  const own = !original || (original.row.values.attribution === 'self' && original.object.actor === actor && original.row.values.added_by === session.principal)
  const writable = canAppend && own && info.footprint_version === 1
  const change = (patch: Partial<Draft>) => {
    const next = { ...d, ...patch, key: crypto.randomUUID() }
    setError('')
    setDraft(next)
    void persist(next)
  }
  const other = d.kind === 'arrive' ? 'leave' : 'arrive'
  const paired = new Set(mine.filter(r => r.values.kind === d.kind && r.values.attribution !== 'unverified').map(r => r.values.visit_id))
  const candidates = mine.filter(r => r.values.attribution === 'self' && r.values.kind === other && r.values.added_by === session.principal &&
    !paired.has(r.values.visit_id))
  const pair = async (recordId: string, kind: ndn.FootprintKind) => {
    if (!recordId) { change({ visit: ndn.newFootprintVisitId(), pair: undefined }); return }
    setBusy(true)
    try {
      const { row, object } = await read(session,sourceId,recordId)
      if (object.actor !== actor || row.values.attribution !== 'self') throw new Error(t('aiworkspace.foot.unverified'))
      const instant = Date.now(), tz = object.tz ?? 'UTC'
      change({ ...(d.expect === 'absent' ? {} : { ...initial(), tz, instant, at: localTime(instant,tz) }),
        kind, pair: recordId, visit: object.visit_id, place: object.place, placeId: recordRefId(row.values.place) ?? '', itemId: recordRefId(row.values.item) ?? '' })
    } catch (e) { setError(String(e)) } finally { setBusy(false) }
  }
  const fresh = d.expect === 'absent'
  const save = async () => {
    if (!actor || busy || !writable) return
    setBusy(true)
    try {
      const ms = times?.length === 1 ? times[0] : times?.find(x => x === d.instant)
      if (ms === undefined) throw new Error(t('aiworkspace.foot.timeError'))
      let next = d
      await persist(next)
      for (const upload of next.uploaded ?? []) {
        if (upload.id !== next.stamp && !next.attachments.includes(upload.id)) continue
        if (!await session.assetStreamUrl(upload.id)) {
          const restored = await session.uploadAsset(upload.file, upload.file.name)
          if (restored.object_id !== upload.id) throw new Error(t('aiworkspace.foot.unavailable'))
        }
      }
      while (next.files.length) {
        const [{file,stamp}, ...files] = next.files
        const { object_id } = await session.uploadAsset(file, file.name)
        next = { ...next, files, uploaded: [...(next.uploaded ?? []), { file, stamp, id: object_id }],
          ...(stamp ? { stamp: object_id } : { attachments: [...new Set([...next.attachments,object_id])] }) }
        setDraft(next)
        await persist(next)
      }
      const identity = { actor, visit_id: d.visit, kind: d.kind }
      let origin = original?.object.origin
      if (fresh) {
        const record = footprintRecordId(identity)
        const pageId = surfaceId ?? surfaceOf(store, cellId ?? undefined)
        const page = pageId ? store.outline.get(pageId) : undefined
        const url = workspacePageUrl(info.public_base, info.title,
          page && { id: page.entity_id, title: page.title ?? page.name ?? '' }, cellId, cellId ? { record } : undefined)
        origin = { app_id: 'aiworkspace', workspace_id: session.workspaceId, source_id: sourceId, record_id: record, ...(url ? { url } : {}) }
      }
      const object = ndn.buildFootprint({ ...identity, occurred_at_ms: ms, origin,
        tz: !fresh && !original?.object.tz && d.tz === 'UTC' ? undefined : d.tz,
        place: d.place, companions: d.companions, title: d.title, note: d.note, stamp: next.stamp, attachments: next.attachments },
        fresh ? undefined : original?.object)
      const links = { place: placeTable && d.placeId ? recordRef(placeTable,d.placeId) : null, item: itemTable && d.itemId ? recordRef(itemTable,d.itemId) : null }
      const op = addFootprint(sourceId, object, { ...links, expect: d.expect })
      const operations = [op]
      if (!fresh && original && d.kind !== 'checkin' && (JSON.stringify(d.place) !== JSON.stringify(original.object.place) || d.placeId !== (recordRefId(original.row.values.place) ?? ''))) {
        const peer = mine.find(r => r.record_id === footprintRecordId({ ...object, kind: other }) && r.values.attribution === 'self')
        if (peer) {
          if (!window.confirm(t('aiworkspace.foot.pairEdit'))) return
          const prev = await read(session,sourceId,peer.record_id)
          operations.push(addFootprint(sourceId,{ ...prev.object, place: object.place }, { place: links.place, expect: String(peer.values.footprint_id) }))
        }
      }
      const result = await store.submit({ editId: 'footprint/' + footprintRecordId(object), label: t('aiworkspace.foot.add'), operations, idempotencyKey: d.key })
      if (result.status !== 'accepted' && result.status !== 'saved_locally') {
        setError(result.status === 'conflict' ? t('aiworkspace.foot.conflict') : outcomeReason(result))
        return
      }
      await persist(null)
      pager?.refresh()
      if (result.status === 'saved_locally') store.notify('info',t('aiworkspace.foot.pending'))
      onClose()
    } catch (e) { setError(String(e)) } finally { setBusy(false) }
  }
  const remove = async () => {
    if (!original || !window.confirm(t('aiworkspace.foot.withdraw'))) return
    const result = await store.submit({ editId: 'footprint/' + id, label: t('aiworkspace.common.delete'), operations: [
      { op: 'table.delete_records', source_id: sourceId, records: [{ record_id: id, expect: { rev: original.row.rev } }], owned_bodies: 'detach' },
    ] })
    if (result.status === 'accepted' || result.status === 'saved_locally') { await persist(null); pager?.refresh(); onClose() }
    else setError(outcomeReason(result))
  }
  const selected = places.find(p => p.record_id === d.placeId)?.values
  const point = typeof selected?.lat === 'number' && typeof selected.lon === 'number' ? { lat: selected.lat, lon: selected.lon } : undefined
  const append = (files: FileList | null, stamp: boolean) => {
    if (!files?.length) return
    change({ files: [...d.files.filter(f => !stamp || !f.stamp), ...Array.from(files).map(file => ({ file, stamp }))] })
  }
  return <>{header}<div className="aiws-table-record-body aiws-foot-form">
    <span>{original?.object.actor ?? actor ?? t('aiworkspace.foot.identity')}</span>
    {original?.row.values.attribution === 'unverified' && <strong>{t('aiworkspace.foot.unverified')}</strong>}
    {!fresh && writable && d.kind !== 'checkin' &&
      !mine.some(r => r.values.kind === other && r.values.visit_id === d.visit && r.values.attribution === 'self') &&
      <button type="button" className="aiws-table-btn" onClick={() => void pair(id,other)}>{t(footprintActionKey(other))}</button>}
    <fieldset disabled={!writable || busy}>
      <label>{t('aiworkspace.foot.kind')}<select disabled={!fresh} value={d.kind} onChange={e => change({ kind: e.target.value as ndn.FootprintKind, pair: undefined, visit: ndn.newFootprintVisitId() })}>
        {['arrive','leave','checkin'].map(k => <option key={k} value={k}>{t(footprintActionKey(k))}</option>)}</select></label>
      {fresh && d.kind !== 'checkin' && <label>{t('aiworkspace.foot.visit')}<select value={d.pair ?? ''} onChange={e => void pair(e.target.value,d.kind)}>
        <option value="">{t('aiworkspace.foot.standalone')}</option>
        {candidates.map(r => <option key={r.record_id} value={r.record_id}>{String(r.values.place_name)} · {String(r.values.occurred_at)}</option>)}</select></label>}
      <label>{t('aiworkspace.foot.time')}<input type="datetime-local" step="0.001" value={d.at} onChange={e => change({ at: e.target.value, instant: undefined })} /></label>
      <label>{t('aiworkspace.foot.zone')}<input value={d.tz} onChange={e => change({ tz: e.target.value, instant: undefined })} /></label>
      {times && times.length > 1 && <select aria-label="UTC" value={d.instant ?? ''} onChange={e => change({ instant: Number(e.target.value) })}>
        <option value="">UTC</option>{times.map(ms => <option value={ms} key={ms}>{new Date(ms).toISOString()}</option>)}</select>}
      {placeTable && <label>{t('aiworkspace.foot.card')}<select disabled={!!d.pair} value={d.placeId} onChange={e => {
        const v = places.find(r => r.record_id === e.target.value)?.values
        change({ placeId: e.target.value, place: v ? { name: String(v.title), address: typeof v.address === 'string' ? v.address : undefined } : {} })
      }}><option value="">—</option>{places.map(r => <option key={r.record_id} value={r.record_id}>{String(r.values.title)}</option>)}</select></label>}
      <label>{t('aiworkspace.foot.place')}<input data-testid="footprint-place" disabled={!!d.pair} value={d.place.name ?? ''} onChange={e => change({ place: { ...d.place, name: e.target.value } })} /></label>
      <label>{t('aiworkspace.foot.address')}<input disabled={!!d.pair} value={d.place.address ?? ''} onChange={e => change({ place: { ...d.place, address: e.target.value } })} /></label>
      {(point || d.place.geo) && <label><input type="checkbox" disabled={!!d.pair} checked={!!d.place.geo} onChange={e => change({ place: { ...d.place, geo: e.target.checked ? point : undefined } })} />{t('aiworkspace.foot.geo')} {(d.place.geo ?? point)?.lat}, {(d.place.geo ?? point)?.lon}</label>}
      {itemTable && <label>{t('aiworkspace.foot.item')}<select value={d.itemId} onChange={e => change({ itemId: e.target.value })}>
        <option value="">—</option>{items.map(r => <option key={r.record_id} value={r.record_id}>{String(r.values.title)}</option>)}</select></label>}
      {d.companions.map((c,i) => <div className="aiws-foot-person" key={i}>
        <input placeholder={t('aiworkspace.foot.companion')} value={c.name} onChange={e => change({ companions: d.companions.map((p,j) => i === j ? { ...p, name: e.target.value } : p) })} />
        <input placeholder="DID" value={c.did ?? ''} onChange={e => change({ companions: d.companions.map((p,j) => i === j ? { ...p, did: e.target.value || undefined } : p) })} />
        <button type="button" onClick={() => change({ companions: d.companions.filter((_,j) => i !== j) })}>×</button></div>)}
      {writable && <button type="button" disabled={d.companions.length >= 20} onClick={() => change({ companions: [...d.companions,{ name: '' }] })}>+ {t('aiworkspace.foot.companion')}</button>}
      <label>{t('aiworkspace.foot.title')}<input value={d.title} onChange={e => change({ title: e.target.value })} /></label>
      <label>{t('aiworkspace.foot.note')}<textarea value={d.note} onChange={e => change({ note: e.target.value })} /></label>
      {writable && <>
        <label>{t('aiworkspace.foot.stamp')}<input type="file" accept="image/*" onChange={e => append(e.target.files,true)} /></label>
        {stamps.length > 0 && <div className="aiws-foot-files">{stamps.map(([name,file]) => <button type="button" key={name} title={name} aria-label={name} aria-pressed={d.stamp === file && !d.files.some(f => f.stamp)} disabled={!writable || busy} onClick={() => change({ stamp: file, files: d.files.filter(f => !f.stamp) })}><FootprintMedia id={file} /></button>)}</div>}
        <label>{t('aiworkspace.foot.files')}<input type="file" multiple accept="image/*,audio/*,video/*" onChange={e => append(e.target.files,false)} /></label>
        {photos.length > 0 && <select aria-label={t('aiworkspace.foot.existing')} value="" onChange={e => change({ attachments: [...d.attachments,e.target.value] })}>
          <option value="" disabled>{t('aiworkspace.foot.existing')}</option>{photos.map(([name,file]) => <option key={name} value={file} disabled={d.attachments.includes(file)}>{name}</option>)}</select>}
      </>}
      {d.files.map(({file,stamp},i) => <button type="button" key={i} onClick={() => change({ files: d.files.filter((_,j) => i !== j) })}>{stamp && t('aiworkspace.foot.stamp')} {file.name} ×</button>)}
    </fieldset>
      {d.stamp && <div className="aiws-foot-files">{t('aiworkspace.foot.stamp')}<FootprintMedia key={d.stamp} id={d.stamp} />{writable && !busy && <button type="button" onClick={() => change({ stamp: undefined })}>×</button>}</div>}
      {d.attachments.map((file,i) => <div className="aiws-foot-files" key={file}><FootprintMedia id={file} />{writable && !busy && <>
        <button type="button" onClick={() => change({ stamp: file })}>{t('aiworkspace.foot.stamp')}</button>
        <button type="button" onClick={() => change({ attachments: d.attachments.filter((_,j) => i !== j) })}>×</button></>}</div>)}
    {error && <div role="alert" className="aiws-error">{error}</div>}
    {writable && <><p>{t('aiworkspace.foot.audience')}</p>
      <button type="button" className="aiws-table-btn" data-testid="footprint-save" disabled={busy || !actor} onClick={() => void save()}>{t('aiworkspace.foot.confirm')}</button>
      <button type="button" disabled={busy} onClick={() => { void persist(null); onClose() }}>{t('aiworkspace.foot.discard')}</button></>}
    {original && !fresh && (canDelete || writable) && <button type="button" disabled={busy} onClick={() => void remove()}>{t('aiworkspace.foot.withdraw')}</button>}
  </div></>
}
