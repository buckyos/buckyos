import { GripVertical, Images, MessageSquareText } from 'lucide-react'
import { PIN_SIZE, placeSticker, type Size, type StickerBox } from '@controls/map'
import { useMemo, useRef, useState, type PointerEvent, type ReactNode } from 'react'
import { useMobileBackHandler } from '../../../../../desktop/windows/MobileNavContext'
import type { CellPayload, QueryRow } from '../../../api/types'
import { useStore, useUserState, useWorkspaceUi } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { photoCandidates, usePhotoDirectory } from './photos'
import { PreviewPane, Thumb, type PreviewFile } from '../../directory/parts'
import { linkedPhotos } from '../../directory/photos'
import { sessionAssetReader } from '../../media/previewGrant'
import { atTarget } from '../../notes/model'
import { useOverlayMounted } from '../../shell/popover'
import { localPoint, type Point } from '../data/gestures'
import { anchorOf, ControlPanel, type AnchorRect } from '../data/ControlPopover'
import { useSchedule } from './state'

type Schedule = ReturnType<typeof useSchedule>
type Offsets = Record<string, { x: number; y: number }>
type Pin = { key: string; id: string; sourceId: string; at: Point }
const noop = () => {}

function usePhotos(schedule: Schedule) {
  return usePhotoDirectory(schedule.stopsId, schedule.refs?.photos?.entity_id, schedule.placesId, schedule.refs?.footprints?.entity_id)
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

export function VisitPhotos({ cellId, recordId, sourceId, bindings }: { cellId: string; recordId: string; sourceId: string; bindings: CellPayload['bindings'] }) {
  const direct = bindings?.photos?.entity_id
  const schedule = useSchedule(direct ? undefined : cellId, 'table')
  const listing = usePhotoDirectory(direct ? sourceId : schedule.stopsId, direct ?? schedule.refs?.photos?.entity_id,
    bindings?.places?.entity_id ?? schedule.placesId, bindings?.footprints?.entity_id)
  if (!listing) return null
  const members = photoCandidates(listing.members, sourceId, bindings?.places?.entity_id ?? schedule.placesId, false)
  const files = linkedPhotos(members, new Map([[recordId, recordId]]), null, 3).get(recordId)
  return files?.length ? <Pictures files={files} /> : null
}

function Sticker({ pin, storage, layout, count, children }: { pin: Pin; storage: string; layout: ReturnType<typeof placeSticker>; count: number; children: ReactNode }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [popup, setPopup] = useState<AnchorRect | null>(null)
  const [preview, setPreview] = useState<Point>()
  const anchor = useRef<{ id: number; x: number; y: number } | null>(null)
  const delta = preview ?? { x: layout.box.x - pin.at.x, y: layout.box.y - pin.at.y }
  const label = count ? t('aiworkspace.directory.photo.photos') + ' · ' + count : t('aiworkspace.datactl.annotate')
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
    {layout.compact ? <button type="button" className="aiws-sticker-count" aria-label={label} aria-expanded={!!popup}
      onClick={e => setPopup(anchorOf(e.currentTarget))}>
      {count ? <><Images size={14} aria-hidden="true" />{count}</> : <MessageSquareText size={15} aria-hidden="true" />}
    </button> : <div>{children}</div>}
    {layout.compact && popup && <ControlPanel anchor={popup} onClose={() => setPopup(null)} label={label}>
      {children}
    </ControlPanel>}
  </div>
}

export function MapStickers({ schedule, pins, visits, size }: { schedule: Schedule; pins: Pin[]; visits: Map<string, QueryRow[]>; size: Size }) {
  const ui = useWorkspaceUi()
  const listing = usePhotos(schedule)
  const storage = 'block:' + schedule.mapId + '/stickers'
  const offsets = useUserState<Offsets>(storage)
  const { photos, counts } = useMemo(() => {
    const targets = new Map<string, string>()
    for (const [key, rows] of visits) for (const row of rows) targets.set(row.record_id, key)
    const members = photoCandidates(listing?.members ?? {}, schedule.stopsId, schedule.placesId)
    const counts = new Map<string, number>()
    return { photos: linkedPhotos(members, targets, schedule.placesId ?? null, 2, schedule.params.day, counts), counts }
  }, [listing, schedule.stopsId, schedule.placesId, schedule.params.day, visits])
  const occupied: StickerBox[] = pins.map(({ at }) => ({ x: at.x - PIN_SIZE.w / 2, y: at.y - PIN_SIZE.h, ...PIN_SIZE }))
  return pins.map(pin => {
    const note = atTarget(ui.annotations, pin.sourceId, pin.id).at(-1)
    const files = photos.get(pin.key)
    if (!note && !files?.length) return null
    const layout = placeSticker(pin.at, size, occupied, offsets?.[pin.key])
    occupied.push(layout.box)
    return <Sticker key={pin.key} pin={pin} storage={storage} layout={layout} count={counts.get(pin.key) ?? 0}>
      {note && <button type="button" className="aiws-sticker-note" onClick={() => ui.showAnnotations(pin.sourceId, pin.id)}>
        {note.payload.resolution?.text || note.payload.body?.split('\n')[0]}
      </button>}
      {files?.length && <Pictures files={files} />}
    </Sticker>
  })
}
