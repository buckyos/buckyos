import { GripVertical } from 'lucide-react'
import { useMemo, useRef, useState, type PointerEvent, type ReactNode } from 'react'
import { useMobileBackHandler } from '../../../../../desktop/windows/MobileNavContext'
import type { QueryRow } from '../../../api/types'
import { useEntity, useStore, useUserState, useWorkspaceUi } from '../../../state/hooks'
import { useTableBase } from '../../baseDate'
import { useDirectoryListing } from '../../directory/listing'
import { PreviewPane, Thumb, type PreviewFile } from '../../directory/parts'
import { linkedPhotos } from '../../directory/photos'
import { sessionAssetReader } from '../../media/previewGrant'
import { atTarget } from '../../notes/model'
import { useOverlayMounted } from '../../shell/popover'
import { localPoint, type Point } from '../data/gestures'
import { useSchedule } from './state'

type Schedule = ReturnType<typeof useSchedule>
type Offsets = Record<string, { x: number; y: number }>
type Pin = { key: string; id: string; sourceId: string; at: Point }
const noop = () => {}

function usePhotos(schedule: Schedule) {
  const store = useStore()
  const directory = useEntity(schedule.refs?.photos?.entity_id ?? '')
  const source = schedule.enabled && directory?.type_id === 'buckyos.dir' && directory.capabilities.includes('read') ? directory.entity_id : ''
  const { base, decl } = useTableBase(source ? schedule.stopsId : null)
  const ref = decl?.ref
  const sel = ref?.selector
  const baseDate = ref && sel?.kind === 'table_cell' && sel.record_id && sel.field_id && ref.entity_id === schedule.summaryId
    ? { entity_id: ref.entity_id, record_id: sel.record_id, field_id: sel.field_id } : null
  const options = {
    places: schedule.placesId ?? '', items: schedule.stopsId ?? '',
    ...(base?.tz ? { timezone: base.tz } : {}), ...(baseDate ? { base_date: baseDate } : {}),
  }
  const { data } = useDirectoryListing(store, source, options, noop)
  const listing = source && data?.entity_id === source && !data.mount && !data.truncated ? data : null
  return listing
}

function Pictures({ files }: { files: PreviewFile[] }) {
  const store = useStore()
  const [start, setStart] = useState<string | null>(null)
  const active = start !== null && files.some(file => file.key === start)
  const close = () => setStart(null)
  useMobileBackHandler(active ? close : null)
  useOverlayMounted(active)
  return <div className="aiws-linked-photos">
    {files.map(file => <button key={file.key} type="button" aria-label={file.name} onClick={() => setStart(file.key)}>
      <Thumb kind="file" name={file.name} member={file.member} />
    </button>)}
    {active && <PreviewPane key={files.map(file => file.member.object_id).join('/')} immersive files={files} start={start}
      allowExport={false} reader={sessionAssetReader(store.session)} onRate={null} onShown={noop} onClose={close}
      actions={() => null} error={null} raters={0} displayName={id => id ?? ''} />}
  </div>
}

export function VisitPhotos({ cellId, recordId }: { cellId: string; recordId: string }) {
  const schedule = useSchedule(cellId, 'table')
  const listing = usePhotos(schedule)
  if (!listing) return null
  const files = linkedPhotos(listing.members, new Map([[recordId, recordId]]), null, 3).get(recordId)
  return files?.length ? <Pictures files={files} /> : null
}

function Sticker({ pin, storage, children }: { pin: Pin; storage: string; children: ReactNode }) {
  const store = useStore()
  const offsets = useUserState<Offsets>(storage)
  const [preview, setPreview] = useState<Point>()
  const anchor = useRef<{ id: number; x: number; y: number } | null>(null)
  const delta = preview ?? offsets?.[pin.key] ?? { x: 20, y: -52 }
  const move = (event: PointerEvent<HTMLButtonElement>, done: boolean) => {
    if (anchor.current?.id !== event.pointerId) return
    const p = localPoint(event.currentTarget.parentElement?.parentElement ?? null, event.clientX, event.clientY)
    const next = { x: Math.round(p.x - anchor.current.x), y: Math.round(p.y - anchor.current.y) }
    if (done) {
      store.userState.set(storage, { ...store.userState.get<Offsets>(storage), [pin.key]: next })
      anchor.current = null
      setPreview(undefined)
    } else setPreview(next)
  }
  return <div className="aiws-map-sticker" data-testid={'aiws-map-sticker-' + pin.key} style={{ left: pin.at.x + delta.x, top: pin.at.y + delta.y }}
    onPointerDown={e => e.stopPropagation()} onDoubleClick={e => e.stopPropagation()}>
    <button type="button" className="aiws-sticker-grip" aria-label={pin.key}
      onPointerDown={e => {
        if (e.button || anchor.current) return
        const p = localPoint(e.currentTarget.parentElement?.parentElement ?? null, e.clientX, e.clientY)
        anchor.current = { id: e.pointerId, x: p.x - delta.x, y: p.y - delta.y }
        e.currentTarget.setPointerCapture(e.pointerId)
      }}
      onPointerMove={e => move(e, false)} onPointerUp={e => move(e, true)}
      onLostPointerCapture={() => { anchor.current = null; setPreview(undefined) }}>
      <GripVertical size={14} />
    </button>
    <div>{children}</div>
  </div>
}

export function MapStickers({ schedule, pins, visits }: { schedule: Schedule; pins: Pin[]; visits: Map<string, QueryRow[]> }) {
  const ui = useWorkspaceUi()
  const listing = usePhotos(schedule)
  const photos = useMemo(() => {
    const targets = new Map<string, string>()
    for (const [key, rows] of visits) for (const row of rows) targets.set(row.record_id, key)
    return linkedPhotos(listing?.members ?? {}, targets, schedule.placesId ?? null, 2, schedule.params.day)
  }, [listing, schedule.placesId, schedule.params.day, visits])
  return pins.map(pin => {
    const note = atTarget(ui.annotations, pin.sourceId, pin.id).at(-1)
    const files = photos.get(pin.key)
    if (!note && !files?.length) return null
    return <Sticker key={pin.key} pin={pin} storage={'block:' + schedule.mapId + '/stickers'}>
      {note && <button type="button" className="aiws-sticker-note" onClick={() => ui.showAnnotations(pin.sourceId, pin.id)}>
        {note.payload.resolution?.text || note.payload.body?.split('\n')[0]}
      </button>}
      {files?.length && <Pictures files={files} />}
    </Sticker>
  })
}
