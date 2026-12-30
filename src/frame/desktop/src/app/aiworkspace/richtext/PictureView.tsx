/* A picture of a rich text: the picture at its place, or why it is not shown there; and the placeholder of one that is
 * still being uploaded (./pictures.ts). The box has its size before the picture is decoded, so the text does not jump. */

import { useCallback, useEffect, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type RefObject } from 'react'
import { ImageOff } from 'lucide-react'
import type { AssetContent } from '../api/types'
import { printPackage } from '../print/renderer/assets'
import { useEntity, useLoad, useStore, useVersion } from '../state/hooks'
import { MediaPreviewDialog } from '../ui/media/AssetMedia'
import { assetMediaType } from '../ui/media/kinds'
import { sessionAssetReader } from '../ui/media/previewGrant'
import { useAssetStill, useShownBox } from '../ui/media/rendition'
import { assetSource } from '../ui/media/source'
import { useAiwsText } from '../useAiwsText'
import type { PictureSize, PictureUpload } from './pictures'

export interface PictureAttrs { ref: { entity_id: string }; width: number | null; alt: string; caption: string }

/** Without a width of its own a picture is as wide as its file, up to the column, and no higher than this. */
const MAX_HEIGHT = 640
const MIN_WIDTH = 5

const ownWidth = (size: PictureSize) => `${Math.round(Math.min(size.width, (MAX_HEIGHT * size.width) / size.height))}px`
const ratio = (size: PictureSize | null) => (size ? `${size.width} / ${size.height}` : undefined)

function frameStyle(size: PictureSize | null, width: number | null) {
  return { width: width ? `${width}%` : size ? `min(100%, ${ownWidth(size)})` : '100%', aspectRatio: ratio(size) }
}

/** Was `ref`'s element near the screen yet? A long text does not ask for all its pictures at once; a printed page does. */
function useNear(ref: RefObject<HTMLElement | null>): boolean {
  const [near, setNear] = useState(() => typeof IntersectionObserver === 'undefined' || printPackage() !== null)
  useEffect(() => {
    const element = ref.current
    if (near || !element) return
    const observer = new IntersectionObserver((records) => { if (records.some((record) => record.isIntersecting)) setNear(true) }, { rootMargin: '600px' })
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref, near])
  return near
}

export interface PictureProps {
  picture: PictureAttrs
  /** This page has the file itself (it was just put in). */
  local?: { url: string; size: PictureSize | null; name: string }
  /** The picture is selected in an editor that may change it: its width can be dragged. */
  onWidth?: (width: number) => void
  /** The large view is asked for from outside (the toolbar); in a text that is only read, a press on the picture does. */
  open?: boolean
  onOpen: (open: boolean) => void
  pressOpens: boolean
}

export function Picture({ picture, local, onWidth, open = false, onOpen, pressOpens }: PictureProps) {
  const { t } = useAiwsText()
  const store = useStore()
  const id = picture.ref.entity_id
  const entity = useEntity(id)
  const allowed = entity?.type_id === 'buckyos.asset-ref' && !entity.deleted && entity.capabilities.includes('read')
  const read = useCallback(async () => (allowed ? store.readBatched<AssetContent>(id) : null), [store, id, allowed])
  const { data, error, loading, reload } = useLoad(read, useVersion(`e:${id}`))
  const payload = allowed && data?.entity_id === id ? data.content.payload : null
  const lost = data && (data.content.availability === 'missing' || data.content.availability === 'corrupt')
  const name = payload?.file_name ?? local?.name ?? entity?.name ?? ''
  const frame = useRef<HTMLDivElement>(null)
  const box = useShownBox(frame)
  const near = useNear(frame)
  const facts = payload && !lost && assetMediaType(payload.media_type, payload.file_name).startsWith('image/') ? payload : null
  const still = useAssetStill(sessionAssetReader(store.session), local ? null : facts, name, near ? box : null)
  const [measured, setMeasured] = useState<{ id: string; size: PictureSize } | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const [dragged, setDragged] = useState<number | null>(null)
  const size = local?.size ?? payload?.image ?? (measured?.id === id ? measured.size : null)
  const url = local?.url ?? (still.status === 'ready' ? still.url : null)
  const broken = url !== null && failed === url
  const pending = !url && !broken && (loading || still.status === 'loading' || still.status === 'idle')
  let why: string | null = null
  if (!local) {
    if (entity?.deleted) why = t('aiworkspace.richtext.picture.gone')
    else if (!entity) why = t('aiworkspace.richtext.picture.notHere')
    else if (!allowed) why = t('aiworkspace.richtext.picture.noAccess')
    else if (lost) why = t('aiworkspace.richtext.picture.missing')
    else if (error || broken || still.status === 'error' || (data && !facts)) {
      why = store.session.status().kind === 'live' ? t('aiworkspace.richtext.picture.unreadable') : t('aiworkspace.richtext.picture.notCached')
    }
  }
  const again = why !== null && allowed && !lost
  const retry = () => { setFailed(null); reload(); if ('retry' in still) still.retry() }

  const dragWidth = (event: ReactPointerEvent<HTMLElement>) => {
    const element = frame.current
    const column = element?.parentElement
    if (!element || !column || !onWidth) return
    event.preventDefault()
    event.stopPropagation()
    const handle = event.currentTarget
    const whole = column.getBoundingClientRect().width
    const start = element.getBoundingClientRect().width
    const x = event.clientX
    let width: number | null = null
    handle.setPointerCapture(event.pointerId)
    const move = (now: PointerEvent) => {
      width = Math.min(100, Math.max(MIN_WIDTH, Math.round(((start + now.clientX - x) / whole) * 100)))
      setDragged(width)
    }
    const end = (now: PointerEvent) => {
      handle.removeEventListener('pointermove', move)
      handle.removeEventListener('pointerup', end)
      handle.removeEventListener('pointercancel', end)
      setDragged(null)
      if (now.type === 'pointerup' && width !== null) onWidth(width)
    }
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', end)
    handle.addEventListener('pointercancel', end)
  }

  const alt = picture.alt || picture.caption || name
  const opens = pressOpens && why === null && payload !== null
  const image = url && !broken && (
    <img src={url} alt={alt} draggable={false} decoding="async" onError={() => setFailed(url)}
      onLoad={(event) => { if (!size && event.currentTarget.naturalWidth) setMeasured({ id, size: { width: event.currentTarget.naturalWidth, height: event.currentTarget.naturalHeight } }) }} />
  )
  return (
    <>
      <div ref={frame} className="aiws-picture-frame" style={frameStyle(size, dragged ?? picture.width)} data-testid={`aiws-picture-${id}`} data-state={why ? 'unavailable' : pending ? 'loading' : 'ready'}
        data-print-pending={(pending && !why) || undefined}>
        {why !== null ? (
          <div className="aiws-picture-why" role="note">
            <ImageOff size={18} aria-hidden="true" />
            <span>{alt && alt !== name ? `${alt} · ${why}` : why}</span>
            {again && <button type="button" className="aiws-link" data-testid="aiws-picture-reload" onClick={retry}>{t('aiworkspace.common.retry')}</button>}
          </div>
        ) : opens && image ? (
          <button type="button" className="aiws-picture-open" aria-label={t('aiworkspace.richtext.picture.openNamed', { name: alt })} data-testid="aiws-picture-open" onClick={(event) => { event.stopPropagation(); onOpen(true) }}>{image}</button>
        ) : image || <span className="aiws-picture-loading aiws-muted">{t('aiworkspace.extension.loadingImage')}</span>}
        {onWidth && why === null && <span className="aiws-picture-handle" aria-hidden="true" data-testid="aiws-picture-handle" onPointerDown={dragWidth} />}
        {dragged !== null && <span className="aiws-picture-width">{dragged}%</span>}
      </div>
      {picture.caption && <figcaption>{picture.caption}</figcaption>}
      {open && payload && <MediaPreviewDialog store={store} cellId={null} source={assetSource(store, payload, name)} name={name} onClose={() => onOpen(false)} />}
    </>
  )
}

/** The placeholder of a picture on its way: what is happening to it, and what can be done about it. */
export function PictureWaiting({ upload, onRetry, onRemove }: { upload: PictureUpload; onRetry: () => void; onRemove: () => void }) {
  const { t } = useAiwsText()
  const failed = upload.state === 'failed'
  return (
    <span className="aiws-picture-frame aiws-picture-waiting" style={upload.size ? { '--shown': ownWidth(upload.size) } as CSSProperties : undefined} data-state={upload.state} data-testid="aiws-picture-waiting" role="status">
      <img src={upload.url} alt="" draggable={false} style={{ aspectRatio: ratio(upload.size) }} />
      <span className="aiws-picture-status">
        <span className="aiws-picture-status-text">{failed ? upload.error : t('aiworkspace.richtext.picture.uploading', { name: upload.name })}{!failed && upload.progress !== null && ` ${Math.round(upload.progress * 100)}%`}
          {upload.below && <span className="aiws-picture-below">{t('aiworkspace.richtext.picture.below')}</span>}</span>
        {failed && <button type="button" className="aiws-link" data-testid="aiws-picture-retry" onClick={onRetry}>{t('aiworkspace.common.retry')}</button>}
        <button type="button" className="aiws-link" data-testid="aiws-picture-remove" onClick={onRemove}>{t(failed ? 'aiworkspace.richtext.picture.leaveOut' : 'aiworkspace.common.cancel')}</button>
      </span>
    </span>
  )
}
