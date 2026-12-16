import { useCallback, useEffect, useRef, useState, type CSSProperties } from 'react'
import { BookOpen, Camera, Check, ChevronDown, CircleCheck, Clock3, ImagePlus, MapPin, Maximize2, PlaneLanding, PlaneTakeoff, RotateCcw, Stamp, X } from 'lucide-react'
import { isTimeZone } from 'buckyos'
import { placeCheckin } from '@controls/tabledefs'
import type { QueryRow, TableSourceContent } from '../../api/types'
import { useEntity, useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useProjectedRecords, useRecords } from '../controls/data/records'
import { useAclRev } from '../permissions/aclData'
import { footprintActionKey } from './appearance'
import { checkinSettings, splitText, stampStyles, type CheckinKind, type StampStyle } from './checkin'
import { arrivals, freezeCheckin, preparePhoto, readCheckinReceipt, submitCheckin, type Impression, type Receipt } from './checkinSubmission'
import { draftStorage, endpoints, localTime, placePreset } from './footprints'
import { OriginalPostcard } from './FootprintMedia'
import type { FootprintProps } from './FootprintPanel'
import { loadCheckinArt, loadImage } from './checkinArt'
import { PostcardPreview } from './Postcard'
import type { Postcard } from './postcardPrint'
import './checkin-panel.css'

type Props = FootprintProps & {
  onFull: (preset: NonNullable<FootprintProps['preset']>) => void
  onView: (record: string) => void
}
type Draft = {
  name?: string; kind?: CheckinKind; style?: StampStyle; notes?: Partial<Record<CheckinKind, string>>
  pair?: string; photo?: File; share?: boolean; geo?: boolean; frozen?: Impression
}
type Selection = { itemId: string; placeId: string }
const writes = new Map<string, Promise<void>>()
function remember<T>(key: string, value: T | null) {
  const next = (writes.get(key) ?? Promise.resolve()).catch(() => {}).then(async () => { await draftStorage(key, value) })
  writes.set(key, next)
  const done = () => { if (writes.get(key) === next) writes.delete(key) }
  void next.then(done, done)
  return next
}
async function restore<T>(key: string) {
  await writes.get(key)
  return draftStorage<T>(key)
}

function DraftImage({ file }: { file: File }) {
  const ref = useRef<HTMLImageElement>(null)
  useEffect(() => {
    const url = URL.createObjectURL(file)
    if (ref.current) ref.current.src = url
    return () => URL.revokeObjectURL(url)
  }, [file])
  return <img ref={ref} alt="" />
}

export function CheckinPanel(props: Props) {
  const { session } = useStore()
  const { t } = useAiwsText()
  const [preset] = useState(props.preset)
  const actor = session.info().did ?? ''
  const scope = JSON.stringify(['postcard', session.principal, actor, session.workspaceId, session.info().epoch, props.sourceId, preset?.itemId ?? ''])
  const placeTable = props.fields.find(f => f.field_id === 'place')?.ref_table
  const itemTable = props.fields.find(f => f.field_id === 'item')?.ref_table
  const { snapshot: places } = useRecords(placeTable)
  const { snapshot: items } = useRecords(itemTable)
  const mine = useProjectedRecords(actor ? props.sourceId : undefined, undefined, { op: 'cmp', field_id: 'actor', operator: 'eq', value: actor })
  const [selection, select] = useState<Selection>()
  const fields = preset?.fields ?? props.visitFields
  const acl = useAclRev()
  const load = useCallback(async () => {
    const [saved, config] = await Promise.all([
      restore<Selection>(scope).catch(() => undefined),
      placeTable ? session.read<TableSourceContent>(placeTable).then(r => r.content.payload.config).catch(() => undefined) : undefined,
    ])
    const ref = placeCheckin(config, '').timezone_source
    const zone = ref && await session.read<{ value: unknown }>(ref.entity_id, ref.selector).then(r => r.content.value).catch(() => undefined)
    return { saved, config, zone }
  }, [scope, placeTable, session])
  const context = useLoad(load, acl)
  const saved = selection ?? context.data?.saved
  const itemId = preset?.itemId || saved?.itemId || ''
  const item = items.rows.find(r => r.record_id === itemId)
  const { from, to } = endpoints(item, fields, placeTable)
  const preferred = saved?.placeId ?? (from || to || preset?.placeId || '')
  const placeId = places.rows.some(r => r.record_id === preferred) ? preferred : ''
  const choose = (next: Selection) => {
    select(next)
    void remember(scope, next).catch(() => {})
  }
  if (!context.data || places.loading || items.loading || mine.loading) return <div className="aiws-table-record-head">
    <b className="aiws-table-record-title">{context.error ?? '…'}</b>
    <button type="button" onClick={props.onClose} aria-label={t('aiworkspace.common.close')}><X /></button>
  </div>
  const key = JSON.stringify([scope, itemId, placeId])
  const row = places.rows.find(r => r.record_id === placeId)
  const title = fields?.place_title ?? places.titleField ?? 'title'
  const defaults = placeCheckin(context.data.config, row?.values[title])
  const settings = checkinSettings(row?.values.ext, defaults)
  const zones = [settings.tz, to && placeId === to && item?.values[fields?.end_timezone ?? ''],
    item?.values[fields?.timezone ?? ''], context.data.zone, items.base?.tz, Intl.DateTimeFormat().resolvedOptions().timeZone]
  const tz = zones.find((z): z is string => typeof z === 'string' && isTimeZone(z)) ?? 'UTC'
  return <Compose key={key} {...props} preset={preset} storageKey={key} scope={scope} mine={mine.rows}
    settings={settings} tz={tz} title={title} row={row} places={places.rows} items={items.rows} from={from} to={to}
    placeTable={placeTable} itemTable={itemTable} itemId={itemId} placeId={placeId} choose={choose} />
}

function Compose({ sourceId, cellId, surfaceId, bindings, canAppend, pager, preset, visitFields, storageKey, scope, mine, settings, tz, title,
  row, places, items, from, to, placeTable, itemTable, itemId, placeId, choose, onClose, onFull, onView }: Props & Selection & {
    storageKey: string; scope: string; mine: readonly QueryRow[]; settings: ReturnType<typeof checkinSettings>
    tz: string; title: string; row?: QueryRow; places: readonly QueryRow[]; items: readonly QueryRow[]
    from: string; to: string; placeTable?: string; itemTable?: string; choose: (next: Selection) => void
  }) {
  const store = useStore()
  const { session } = store
  const { t } = useAiwsText()
  const actor = session.info().did ?? ''
  const fields = preset?.fields ?? visitFields
  const photoDir = bindings?.photos?.entity_id
  const album = useEntity(photoDir ?? '')
  const canShare = !!album && !album.deleted && !album.source && album.capabilities.includes('append') && album.capabilities.includes('read')
  const stampDirectory = bindings?.stamps?.entity_id
  const stampField = fields?.stamp
  const acl = useAclRev()
  const art = useLoad(useCallback(() => loadCheckinArt(store, { table: placeTable, record: placeId, stampField, stampDirectory, title, values: row?.values }),
    [store, placeTable, placeId, stampField, stampDirectory, title, row]), acl)
  const [draft, setDraft] = useState<Draft>()
  const [photo, setPhoto] = useState<HTMLImageElement>()
  const [instant, setInstant] = useState<number>()
  const [now, tick] = useState(Date.now)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [pending, setPending] = useState(false)
  const [notSubmitted, setNotSubmitted] = useState('')
  const [receipt, setReceipt] = useState<Receipt>()
  const submitting = useRef(false)
  const zoom = useRef<HTMLDialogElement>(null)
  const picker = useRef<HTMLDialogElement>(null)
  const picture = useRef<HTMLInputElement>(null)
  const camera = useRef<HTMLInputElement>(null)
  useEffect(() => {
    const viewport = window.visualViewport
    const reveal = () => {
      const input = document.activeElement
      if (input instanceof HTMLInputElement && input.closest('.aiws-checkin-editor')) input.scrollIntoView({ block: 'nearest' })
    }
    viewport?.addEventListener('resize', reveal)
    return () => viewport?.removeEventListener('resize', reveal)
  }, [])
  const frozen = draft?.frozen
  const at = frozen?.object.occurred_at_ms ?? instant ?? now
  const currentZone = frozen?.object.tz ?? tz
  const [date, time] = localTime(at, currentZone).split('T')
  const { place } = placePreset(placeId, places, [], stampField, title)
  const name = frozen?.object.place.name ?? frozen?.object.place.address ?? String(row ? place.name : draft?.name ?? (placeId ? '' : preset?.place?.name ?? '')).trim()
  const candidates = arrivals(mine, session.principal, actor, itemId, placeId, name, at)
  const kind = draft?.kind ?? (candidates.length ? 'leave' : 'arrive')
  const pair = kind === 'leave' ? draft?.pair ?? (candidates.length === 1 ? candidates[0].record_id : '') : ''
  const arrival = candidates.find(r => r.record_id === pair)
  const style = draft?.style ?? 'classic'
  const note = frozen ? frozen.object.note ?? '' : draft?.notes?.[kind] ?? settings.notes[kind]
  const card: Postcard = { ...art.data, name: String(arrival?.values.place_name ?? name), kind, action: t(footprintActionKey(kind)),
    at, tz: currentZone, style, palette: settings.palette, note: note.trim(), photo }
  const disabled = busy || !!frozen
  const vars = { '--seal': settings.palette.accent, '--on-seal': settings.onAccent, '--paper': settings.palette.paper, '--ink': settings.palette.ink } as CSSProperties
  const storageError = () => setError(t('aiworkspace.foot.storage'))
  const change = (patch: Partial<Draft>) => {
    const next = { ...draft, ...patch }
    setDraft(next)
    setError('')
    void remember(storageKey, next).catch(storageError)
    void remember(scope, { itemId, placeId }).catch(storageError)
  }
  const sentence = (value?: string) => change({ notes: { ...draft?.notes, [kind]: value === undefined ? undefined : splitText(value).slice(0, 32).join('') } })
  const pickPhoto = async (file?: File) => {
    picker.current?.close()
    if (!file || disabled) return
    setBusy(true)
    try {
      const copy = await preparePhoto(file)
      setPhoto(await loadImage(copy))
      change({ photo: copy, share: false })
    } catch { setError(t('aiworkspace.foot.badPhoto')) } finally { setBusy(false) }
  }
  useEffect(() => {
    let active = true
    void restore<Draft>(storageKey).then(async saved => {
      if (saved?.photo) {
        const image = await loadImage(saved.photo)
        if (active) setPhoto(image)
      }
      if (active) setDraft(saved ?? {})
    }).catch(() => { if (active) { setDraft({}); setError(t('aiworkspace.foot.storage')) } })
    return () => { active = false }
  }, [storageKey, t])
  useEffect(() => {
    if (frozen || receipt || instant !== undefined) return
    const clock = window.setInterval(() => tick(Date.now()), 1000)
    return () => window.clearInterval(clock)
  }, [frozen, receipt, instant])
  const finish = useCallback(async (result: Receipt) => {
    setReceipt(result)
    setPending(false)
    pager?.refresh()
    await Promise.all([remember(storageKey, null), remember(scope, null)])
  }, [pager, storageKey, scope])
  useEffect(() => {
    if (!frozen?.operations || busy || receipt) return
    let active = true
    const refresh = async () => {
      const queued = session.offline?.pending().find(p => p.idempotency_key === frozen.key)
      if (queued) {
        const failed = ['conflict', 'rejected', 'blocked_asset'].includes(queued.state)
        setPending(!failed)
        if (failed) setError(t('aiworkspace.foot.syncFailed'))
        return
      }
      if (session.offline && session.status().kind !== 'live') return
      const result = await session.submissionStatus(session.info().epoch, frozen.key)
      if (!active) return
      if (result.status === 'accepted') {
        const confirmation = await readCheckinReceipt(session, frozen)
        if (active) await finish(confirmation)
      } else {
        setNotSubmitted(frozen.key)
        setPending(false)
      }
    }
    const update = () => { void refresh().catch(() => {
      if (!active) return
      setPending(false)
      setError(t('aiworkspace.foot.syncFailed'))
    }) }
    update()
    const off = session.offline?.subscribeSubmissions(event => { if (event.key === frozen.key) update() })
    const reconnect = session.subscribeStatus(() => { if (session.status().kind === 'live') update() })
    return () => { active = false; off?.(); reconnect() }
  }, [session, frozen, busy, receipt, finish, t])
  const submit = async (click: number) => {
    if (!draft || !actor || submitting.current || !canAppend || busy || pending) return
    submitting.current = true
    setBusy(true)
    setNotSubmitted('')
    setInstant(click)
    setError('')
    const persist = async (value: Impression) => {
      const next = { ...draft, frozen: value, kind, style, pair }
      setDraft(next)
      await remember(storageKey, next)
    }
    try {
      let value = frozen
      if (!value) {
        if (pair && !arrival) throw new Error(t('aiworkspace.foot.conflict'))
        const media = await loadCheckinArt(store, { table: placeTable, record: placeId, stampField, stampDirectory, title })
        if (media.motif?.dataset.file !== card.motif?.dataset.file || media.tint !== card.tint ||
            (!photo && media.cover?.dataset.file !== card.cover?.dataset.file)) {
          art.reload()
          throw new Error(t('aiworkspace.foot.unavailable'))
        }
        const exact = { ...card, at: click }
        const delay = window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 360
        const refs = { source: sourceId, itemTable, placeTable, itemId, placeId, album: draft.share && canShare ? photoDir : undefined }
        const [printed] = await Promise.all([
          freezeCheckin(store, refs, exact, { ...place, name, geo: draft.geo ? place.geo : undefined }, draft.photo, arrival, cellId, surfaceId),
          new Promise(resolve => window.setTimeout(resolve, delay)),
        ])
        value = printed
        await remember(scope, { itemId, placeId })
        await persist(value)
      }
      const result = await submitCheckin(store, value, persist, t('aiworkspace.foot.add'))
      if (result) await finish(result)
      else { setPending(true); pager?.refresh() }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      submitting.current = false
      setBusy(false)
      setInstant(undefined)
    }
  }
  const close = <button type="button" className="aiws-checkin-close" onClick={onClose} aria-label={t('aiworkspace.common.close')}><X size={20} /></button>
  if (!draft) return <>{close}…</>
  if (receipt) return <div className="aiws-checkin-success" style={vars}>
    <h3><CircleCheck size={22} />{t('aiworkspace.foot.success')}</h3>{close}
    <OriginalPostcard sourceId={sourceId} row={receipt.row} initial={receipt.original} onView={() => onView(receipt.row.record_id)} />
  </div>
  return <div className="aiws-checkin" data-testid="checkin" data-busy={busy || undefined} style={vars}>
    {close}
    <section className="aiws-checkin-summary">
      <div className="aiws-checkin-studio">
        <button type="button" className="aiws-checkin-card" aria-label={t('aiworkspace.foot.preview')} onClick={() => zoom.current?.showModal()}>
          {frozen ? <DraftImage file={frozen.postcard.file} /> : <PostcardPreview card={card} animating={instant !== undefined} />}
        </button>
        <Maximize2 size={16} aria-hidden="true" />
      </div>
      <div className="aiws-checkin-position">
        <div className="aiws-checkin-where">
          {places.length ? <label><b>{name || t('aiworkspace.foot.card')}</b><ChevronDown size={16} />
            <select disabled={disabled} aria-label={t('aiworkspace.foot.card')} value={placeId} data-testid="footprint-place"
              onChange={e => choose({ itemId, placeId: e.target.value })}>
              <option value="">—</option>
              {places.map(r => <option key={r.record_id} value={r.record_id}>{String(r.values[title])}</option>)}
            </select>
          </label> : null}
          {!places.length && <input type="text" disabled={disabled} placeholder={t('aiworkspace.foot.place')} aria-label={t('aiworkspace.foot.place')}
            data-testid="footprint-place" value={draft.name ?? preset?.place?.name ?? ''} onChange={e => change({ name: e.target.value })} />}
          {place.geo && !arrival && <label className="aiws-checkin-geo"><input type="checkbox" disabled={disabled} checked={!!draft.geo} onChange={e => change({ geo: e.target.checked })} />
            <MapPin size={13} />{t('aiworkspace.foot.geo')}</label>}
        </div>
        <time><b><Clock3 size={15} />{time.slice(0, 8)}</b><small>{date.replaceAll('-', '.')} · {currentZone}</small></time>
      </div>
      {to && <div className="aiws-foot-endpoints">{([['from', from], ['to', to]] as const).map(([label, id]) => {
        const endpoint = places.find(p => p.record_id === id)
        return endpoint && <button key={label} type="button" disabled={disabled} aria-pressed={id === placeId} onClick={() => choose({ placeId: id, itemId })}>
          {t('aiworkspace.foot.' + label)} · {String(endpoint.values[title])}</button>
      })}</div>}
    </section>
    <div className="aiws-checkin-editor aiws-foot-form">
      <fieldset disabled={disabled}>
        <div className="aiws-checkin-kinds" role="group" aria-label={t('aiworkspace.foot.kind')}>
          {(['arrive', 'leave'] as const).map(k => <button type="button" key={k} aria-pressed={kind === k} onClick={() => change({ kind: k })}>
            {k === 'arrive' ? <PlaneLanding size={18} /> : <PlaneTakeoff size={18} />}{t(footprintActionKey(k))}{kind === k && <Check size={14} />}</button>)}
        </div>
        {kind === 'leave' && candidates.length > 0 && <select aria-label={t('aiworkspace.foot.visit')} value={pair} onChange={e => change({ pair: e.target.value })}>
          <option value="">{t('aiworkspace.foot.alone')}</option>
          {candidates.map(r => <option value={r.record_id} key={r.record_id}>{t('aiworkspace.foot.arrive')} · {localTime(Date.parse(String(r.values.occurred_at)), currentZone).slice(0, 19).replace('T', ' ')} · {String(r.values.place_name)}</option>)}
        </select>}
        <div className="aiws-checkin-label">{t('aiworkspace.foot.chooseStyle')} <strong>*</strong></div>
        <div className="aiws-checkin-stamps" role="group" aria-label={t('aiworkspace.foot.stamp')}>
          {stampStyles.map(s => <button key={s} type="button" aria-label={t('aiworkspace.foot.' + s)} title={t('aiworkspace.foot.' + s)}
            aria-pressed={s === style} data-style={s} onClick={() => change({ style: s })}>
            <PostcardPreview card={{ ...card, style: s }} stampOnly />
            {s === style && <Check size={16} />}
          </button>)}
        </div>
        <div className="aiws-checkin-label">{t('aiworkspace.foot.message')}<small>{splitText(note).length}/32</small>
          {note !== settings.notes[kind] && <button type="button" onClick={() => sentence()} aria-label={t('aiworkspace.foot.restore')}><RotateCcw size={15}/></button>}
        </div>
        <div className="aiws-checkin-note">
          <label><input type="text" autoComplete="off" enterKeyHint="done" placeholder={t('aiworkspace.foot.message')} aria-label={t('aiworkspace.foot.message')} value={note}
            onKeyDown={e => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) e.currentTarget.blur() }} onChange={e => sentence(e.target.value)} />
            {note && <button type="button" aria-label={t('aiworkspace.foot.clearNote')} onClick={() => sentence('')}><X size={16}/></button>}
          </label>
          <button type="button" aria-label={t(photo ? 'aiworkspace.foot.replacePhoto' : 'aiworkspace.foot.addPhoto')} onClick={() => picker.current?.showModal()}>
            {draft.photo ? <DraftImage file={draft.photo}/> : <ImagePlus size={20}/>}
          </button>
        </div>
        {photo && canShare && <label className="aiws-checkin-share"><input type="checkbox" data-testid="footprint-share" checked={!!draft.share} onChange={e => change({ share: e.target.checked })}/>{t('aiworkspace.foot.share')}</label>}
        {itemTable && !preset?.itemId && <select value={itemId} aria-label={t('aiworkspace.foot.item')} onChange={e => {
          const itemId = e.target.value
          const ends = endpoints(items.find(i => i.record_id === itemId), fields, placeTable)
          choose({ itemId, placeId: ends.from || ends.to || '' })
        }}><option value="">{t('aiworkspace.foot.item')} · —</option>{items.map(i => <option key={i.record_id} value={i.record_id}>{String(i.values.title)}</option>)}</select>}
      </fieldset>
    </div>
    <div className="aiws-checkin-footer">
      {error && <div role="alert">{error}</div>}
      {!actor && <small>{t('aiworkspace.foot.identity')}</small>}
      <button type="button" className="aiws-postcard-primary" data-testid="footprint-save"
        disabled={busy || pending || !actor || !canAppend || session.info().footprint_version !== 1 || (!frozen && (!name || art.loading))}
        onClick={() => void submit(frozen?.object.occurred_at_ms ?? Date.now())}><Stamp size={20}/>{t(pending ? 'aiworkspace.foot.pending' : busy ? 'aiworkspace.foot.pressing' : frozen ? 'aiworkspace.common.retry' : 'aiworkspace.foot.press')}</button>
      {!frozen && <button type="button" className="aiws-checkin-full" disabled={busy} data-testid="footprint-full" title={t('aiworkspace.foot.full')} aria-label={t('aiworkspace.foot.full')}
        onClick={() => onFull({ itemId, placeId, place: { name }, fields })}><BookOpen size={17}/>{t('aiworkspace.foot.full')}</button>}
      {frozen && (!frozen.operations || frozen.key === notSubmitted) && !busy && !pending && <button type="button" onClick={() => change({ frozen: undefined })}>{t('aiworkspace.foot.revise')}</button>}
    </div>
    <dialog ref={zoom} className="aiws-postcard-dialog" onKeyDown={e => e.stopPropagation()} onClick={() => zoom.current?.close()}>
      {frozen ? <DraftImage file={frozen.postcard.file}/> : <PostcardPreview card={card}/>}<button type="button" aria-label={t('aiworkspace.common.close')}><X /></button>
    </dialog>
    <dialog ref={picker} className="aiws-checkin-picker" onKeyDown={e => e.stopPropagation()} onClick={e => { if (e.target === e.currentTarget) picker.current?.close() }}>
      <button type="button" onClick={() => picture.current?.click()}><ImagePlus/>{t('aiworkspace.foot.addPhoto')}</button>
      <button type="button" onClick={() => camera.current?.click()}><Camera/>{t('aiworkspace.foot.camera')}</button>
      {photo && <button type="button" onClick={() => { setPhoto(undefined); change({ photo: undefined, share: false }); picker.current?.close() }}>{t('aiworkspace.foot.removePhoto')}</button>}
      <button type="button" onClick={() => picker.current?.close()}>{t('aiworkspace.common.close')}</button>
      <input ref={picture} type="file" hidden accept="image/*" onChange={e => { void pickPhoto(e.target.files?.[0]); e.target.value = '' }}/>
      <input ref={camera} type="file" hidden accept="image/*" capture="environment" onChange={e => { void pickPhoto(e.target.files?.[0]); e.target.value = '' }}/>
    </dialog>
  </div>
}
