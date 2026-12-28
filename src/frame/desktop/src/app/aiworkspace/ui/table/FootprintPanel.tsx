import { footprintActionKey } from './appearance'
import { choices, draftStorage, endpoints, footprintOrigin, localTime, placePreset, postcardId, read, sharePhotos, type Files, type VisitFields } from './footprints'
import { CheckinPanel } from './CheckinPanel'
export type { VisitFields } from './footprints'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { X } from 'lucide-react'
import { addFootprint, footprintRecordId, footprintTimeChoices, ndn, recordRef, recordRefId } from 'buckyos'
import { useMobileBackHandler, useMobileHeader } from '../../../../desktop/windows/MobileNavContext'
import { useEntity, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import type { Operation, QueryRow } from '../../api/types'
import type { TableRecordPanelProps } from './RecordPanel'
import { outcomeReason } from './TableTree'
import { FootprintMedia, OriginalPostcard } from './FootprintMedia'
import { readDirectory } from '../directory/ops'
import { usePhoneViewport } from '../phone/titleRow'
import { useOverlayMounted } from '../shell/popover'

export function FootprintLayer({ active, children, onClose }: { active: boolean; children: ReactNode; onClose: () => void }) {
  const viewport = usePhoneViewport(active)
  const dismiss = () => {
    const dialog = viewport.current?.querySelector<HTMLDialogElement>('dialog[open]')
    if (dialog) dialog.close()
    else onClose()
  }
  useOverlayMounted(active)
  useMobileHeader(active ? {} : null, undefined, { cover: true, keepTitle: true })
  useMobileBackHandler(active ? dismiss : null)
  if (!active) return children
  return <div ref={viewport} className="aiws-modal-backdrop aiws-foot-backdrop" data-phone
    onPointerDown={event => event.stopPropagation()}
    onKeyDownCapture={event => {
      if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); dismiss() }
    }}
    onClick={event => { event.stopPropagation(); if (event.target === event.currentTarget) dismiss() }}>
    {children}
  </div>
}

type Draft = {
  share?: boolean
  key: string; visit: string; kind: ndn.FootprintKind; at: string; tz: string; instant?: number
  place: ndn.Place; placeId: string; itemId: string; pair?: string; title: string; note: string
  companions: { name: string; did?: string }[]; stamp?: string; attachments: string[]
  files: { file: File; stamp: boolean }[]; uploaded?: { file: File; id: string; stamp: boolean }[]; expect: string
}
function initial(row?: QueryRow, object?: ndn.FootprintObject, zone?: string): Draft {
  let tz = zone ?? (object ? object.tz ?? 'UTC' : Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC')
  try { new Intl.DateTimeFormat('en', { timeZone: tz }) } catch { tz = 'UTC' }
  const instant = object?.occurred_at_ms ?? Date.now()
  return { key: crypto.randomUUID(), visit: object?.visit_id ?? ndn.newFootprintVisitId(), kind: object?.kind ?? 'checkin',
    at: localTime(instant, tz), instant, tz, place: object?.place ?? {}, placeId: recordRefId(row?.values.place) ?? '',
    itemId: recordRefId(row?.values.item) ?? '', title: object?.title ?? '', note: object?.note ?? '',
    companions: object?.companions ?? [], stamp: object?.stamp, attachments: object?.attachments ?? [],
    files: [], expect: String(row?.values.footprint_id ?? 'absent') }
}

export type FootprintProps = Pick<TableRecordPanelProps,
  'sourceId' | 'state' | 'onClose' | 'fields' | 'bindings' | 'canAppend' | 'canDelete'> & {
    cellId?: string | null; surfaceId?: string; visitFields?: VisitFields
    pager?: TableRecordPanelProps['pager']; preset?: Pick<Draft, 'itemId' | 'placeId' | 'place'> & { fields?: VisitFields }
  }

export function FootprintPanel(props: FootprintProps) {
  const enabled = useStore().session.info().postcard_version === 1
  const [full, setFull] = useState<FootprintProps['preset']>()
  const [recordId, open] = useState('')
  if (enabled && props.state.kind === 'new' && !full && !recordId) return <CheckinPanel {...props} onFull={setFull} onView={open} />
  return <FootprintForm {...props} preset={full ?? props.preset} state={recordId ? { kind: 'edit', recordId } : props.state} />
}

function FootprintForm({ sourceId, cellId, surfaceId, state, onClose, fields, bindings, canAppend, canDelete, pager, preset }: FootprintProps) {
  const store = useStore()
  const [initialPreset] = useState(preset)
  const { session } = store
  const { t } = useAiwsText()
  const info = session.info()
  const actor = info.did
  const id = state.kind === 'edit' ? state.recordId : ''
  const scope = JSON.stringify([session.principal, session.workspaceId, info.epoch, sourceId, id,
    ...(initialPreset?.itemId || initialPreset?.placeId ? [actor, initialPreset.itemId, initialPreset.placeId] : [])])
  const photoDir = bindings?.photos?.entity_id
  const stampDir = bindings?.stamps?.entity_id
  const album = useEntity(photoDir ?? '')
  const library = useEntity(stampDir ?? '')
  const canShare = !!album && !album.deleted && !album.source && album.capabilities.includes('append') && album.capabilities.includes('read')
  const canStamp = !!library && !library.deleted && library.capabilities.includes('read') &&
    (library.capabilities.includes('export') || library.capabilities.includes('manage'))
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
    const directory = async (dir: string | undefined, stamp: boolean): Promise<Files> => {
      if (!dir) return []
      const list = await readDirectory(store, dir).then(r => r.content.payload).catch(() => null)
      const files: Files = []
      if (!list || list.mount || (stamp && !list.meta?.footprint_stamps)) return files
      for (const [name,m] of Object.entries(list.members ?? {})) {
        if (m.kind !== 'file' || !ndn.isFileRef(m.object_id)) continue
        if (stamp ? m.media_type?.startsWith('image/') && (!m.added_by || m.added_by === library?.created_by || m.added_by === session.principal)
          : m.added_by === session.principal) files.push([name,m.object_id])
      }
      return files
    }
    async function load() {
      const [data, saved, available, stops, stamps] = await Promise.all([
        id ? read(session, sourceId, id) : undefined,
        draftStorage<Draft>(scope).catch(() => undefined),
        choices(session, placeTable).catch(() => []),
        choices(session, itemTable).catch(() => []),
        directory(canStamp ? stampDir : undefined, true),
      ])
      if (!active) return
      setPlaces(available)
      setItems(stops)
      setStamps(stamps)
      setOriginal(data)
      const fresh = initial(data?.row, data?.object)
      if (saved && !saved.pair && saved.expect !== fresh.expect) setError(t('aiworkspace.foot.conflict'))
      if (saved || !initialPreset) { setDraft(saved ?? fresh); return }
      const { itemId, fields, placeId, place } = initialPreset
      const item = stops.find(row => row.record_id === itemId)
      const { from, to } = endpoints(item, fields, placeTable)
      const preset = fields || placeId ? placePreset(placeId || from || to, available, stamps, fields?.stamp, fields?.place_title) : { placeId, place }
      setDraft({ ...fresh, itemId, ...preset, place: { ...preset.place, geo: undefined } })
    }
    void load().catch(e => { if (active) setError(String(e)) })
    if (actor) void choices(session, sourceId, actor).then(rows => { if (active) setMine(rows) }).catch(() => {})
    void directory(photoDir, false).then(rows => { if (active) setPhotos(rows) })
    return () => { active = false }
  }, [session, scope, actor, sourceId, id, placeTable, itemTable, store, photoDir, stampDir, canStamp, library?.created_by, initialPreset, t])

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
  const { from, to } = endpoints(items.find(r => r.record_id === d.itemId), initialPreset?.fields, placeTable)
  const pickPlace = (id: string) => {
    const { place, placeId, stamp } = placePreset(id, places, stamps, initialPreset?.fields?.stamp, initialPreset?.fields?.place_title)
    change({ place: { ...place, geo: undefined }, placeId, ...(fresh && initialPreset?.fields?.stamp ? { stamp } : {}) })
  }
  const other = d.kind === 'arrive' ? 'leave' : 'arrive'
  const paired = new Set(mine.filter(r => r.values.kind === d.kind && r.values.attribution !== 'unverified').map(r => r.values.visit_id))
  const candidates = mine.filter(r => r.values.attribution === 'self' && r.values.kind === other && r.values.added_by === session.principal &&
    (!initialPreset?.itemId || recordRefId(r.values.item, itemTable) === initialPreset.itemId) && !paired.has(r.values.visit_id))
  const pair = async (recordId: string, kind: ndn.FootprintKind) => {
    if (!recordId) { change({ visit: ndn.newFootprintVisitId(), pair: undefined }); return }
    setBusy(true)
    try {
      const { row, object } = await read(session,sourceId,recordId)
      if (object.actor !== actor || row.values.attribution !== 'self') throw new Error(t('aiworkspace.foot.unverified'))
      change({ ...(d.expect === 'absent' ? {} : initial(undefined, undefined, object.tz ?? 'UTC')),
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
      const origin = fresh ? footprintOrigin(store, sourceId, footprintRecordId(identity), cellId, surfaceId) : original?.object.origin
      const object = ndn.buildFootprint({ ...identity, occurred_at_ms: ms, origin,
        tz: !fresh && !original?.object.tz && d.tz === 'UTC' ? undefined : d.tz,
        place: d.place, companions: d.companions, title: d.title, note: d.note, stamp: next.stamp, attachments: next.attachments },
        fresh ? undefined : original?.object)
      const links = { place: placeTable && d.placeId ? recordRef(placeTable,d.placeId) : null, item: itemTable && d.itemId ? recordRef(itemTable,d.itemId) : null }
      const op = addFootprint(sourceId, object, { ...links, expect: d.expect })
      const operations: Operation[] = [op]
      if (next.share && photoDir && canShare) operations.push(...sharePhotos(next, photoDir, itemTable, placeTable))
      if (!fresh && original && d.kind !== 'checkin' && (JSON.stringify(d.place) !== JSON.stringify(original.object.place) || d.placeId !== (recordRefId(original.row.values.place) ?? '') || d.itemId !== (recordRefId(original.row.values.item) ?? ''))) {
        const peer = mine.find(r => r.record_id === footprintRecordId({ ...object, kind: other }) && r.values.attribution === 'self')
        if (peer) {
          if (!window.confirm(t('aiworkspace.foot.pairEdit'))) return
          const prev = await read(session,sourceId,peer.record_id)
          operations.push(addFootprint(sourceId,{ ...prev.object, place: object.place }, { ...links, expect: String(peer.values.footprint_id) }))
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
    {original && !fresh && postcardId(original.row) && <OriginalPostcard sourceId={sourceId} row={original.row} />}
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
      {placeTable && (from || to) && <div className="aiws-foot-endpoints">
        {([['from', from], ['to', to]] as const).map(([label, id]) => {
          const row = id && places.find(p => p.record_id === id)
          return row && <button key={label} type="button" aria-pressed={id === d.placeId} disabled={!!d.pair}
            onClick={() => pickPlace(id)}>{t('aiworkspace.foot.' + label)} · {String(row.values.title)}</button>
        })}
      </div>}
      {placeTable && <label>{t('aiworkspace.foot.card')}<select disabled={!!d.pair} value={d.placeId} onChange={e => pickPlace(e.target.value)}><option value="">—</option>{places.map(r => <option key={r.record_id} value={r.record_id}>{String(r.values.title)}</option>)}</select></label>}
      <label>{t('aiworkspace.foot.place')}<input data-testid="footprint-place" disabled={!!d.pair} value={d.place.name ?? ''} onChange={e => change({ place: { ...d.place, name: e.target.value } })} /></label>
      <label>{t('aiworkspace.foot.address')}<input disabled={!!d.pair} value={d.place.address ?? ''} onChange={e => change({ place: { ...d.place, address: e.target.value } })} /></label>
      {(point || d.place.geo) && <label><input type="checkbox" disabled={!!d.pair} checked={!!d.place.geo} onChange={e => change({ place: { ...d.place, geo: e.target.checked ? point : undefined } })} />{t('aiworkspace.foot.geo')} {(d.place.geo ?? point)?.lat}, {(d.place.geo ?? point)?.lon}</label>}
      {itemTable && <label>{t('aiworkspace.foot.item')}<select value={d.itemId} disabled={!!initialPreset?.itemId || !!d.pair} onChange={e => change({ itemId: e.target.value })}>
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
        {initialPreset?.fields && <label>{t('aiworkspace.foot.camera')}<input type="file" accept="image/*" capture="environment" onChange={e => append(e.target.files,false)} /></label>}
        {canShare && (d.files.some(u => !u.stamp && u.file.type.startsWith('image/')) || d.uploaded?.some(u => !u.stamp && u.file.type.startsWith('image/') && d.attachments.includes(u.id))) &&
          <label><input type="checkbox" data-testid="footprint-share" checked={!!d.share} onChange={e => change({ share: e.target.checked })} />{t('aiworkspace.foot.share')}</label>}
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
