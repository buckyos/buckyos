/* An asset on the canvas (多媒体对象 §4): a picture shows itself; any other file shows its poster (a video frame, a
 * PDF's first page, an album cover) or, without one, its icon card. A video or sound this browser plays is played in
 * place by the system Preview component; everything else opens the preview on top of the workspace.
 *
 * What the Block shows is the Preview Pipeline's still at the size of the Block (Preview 用途档 TODO 第二期; a stage: the
 * largest), never the whole original, which stands in only where the Pipeline cannot help (rendition.ts). An animated
 * GIF shows its first frame and, on screen, plays its inline rendition over it. "Play" and "preview" are the viewer:
 * they open the original. */

import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { File as FileIcon, FileText, Film, Music, Play, X } from 'lucide-react'
import { ContentPreview, type ContentPreviewProps } from '../../../../components/ContentPreview'
import { PhonePreview } from '../../../../components/PhonePreview'
import type { ContentRef } from '../../../../components/preview/types'
import type { ReadOk } from '../../api/session'
import type { AssetContent } from '../../api/types'
import { useOutlineVersion, useStore } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useAiwsText } from '../../useAiwsText'
import { consumeIntent, useIntent } from '../blocks/editorToolbar'
import { usePhoneTitleRow } from '../phone/titleRow'
import { assetMediaType, fileBadge, formatDuration, mediaKindOf, playsInPlace, posterFacts, type MediaKind } from './kinds'
import { assetSource, surfaceMediaSession } from './source'
import { useSession } from '../../session/context'
import { SessionMediaPlayer } from '../../session/media'
import { BroadcastMedia, broadcastOf } from './BroadcastMedia'
import { sessionAssetReader } from './previewGrant'
import { STAGE_BOX, useAssetInline, useAssetStill, useShownBox, type ShownBox } from './rendition'

/**
 * The box a still is asked for. A picture shown at its own size up to the column (a flow page, the data-source view) is
 * not stretched to the box, so its still is not allowed the client's 1.25× upscale: never narrower than the column.
 */
function stillBox(measured: ShownBox | null, stage: boolean, natural: boolean): ShownBox | null {
  if (stage) return STAGE_BOX
  if (!measured || !natural) return measured
  const k = Math.max(1, 1.25 / (window.devicePixelRatio || 1))
  return { width: Math.round(measured.width * k), height: Math.round(measured.height * k) }
}

const REDUCED_MOTION = '(prefers-reduced-motion: reduce)'
function subscribeMotion(listener: () => void) {
  if (typeof window.matchMedia !== 'function') return () => undefined
  const query = window.matchMedia(REDUCED_MOTION)
  query.addEventListener('change', listener)
  return () => query.removeEventListener('change', listener)
}
const reducedMotion = () => typeof window.matchMedia === 'function' && window.matchMedia(REDUCED_MOTION).matches

/** Whether `ref`'s element is on screen now (followed while `enabled`). */
function useOnScreen(ref: RefObject<HTMLElement | null>, enabled: boolean): boolean {
  const [on, setOn] = useState(false)
  useEffect(() => {
    const element = ref.current
    if (!enabled || !element || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver((records) => setOn(records.some((r) => r.isIntersecting)))
    observer.observe(element)
    return () => { observer.disconnect(); setOn(false) }
  }, [ref, enabled])
  return on
}

type Placed = { left: number; top: number; width: number; height: number }

/** Where the picture `element` lies in its parent: a clip over it takes the same box (and the same `object-fit`), on a
 * canvas Block and at its own size on a flow page alike. */
function usePlaced(element: HTMLElement | null): Placed | null {
  const [placed, setPlaced] = useState<Placed | null>(null)
  useEffect(() => {
    if (!element) return
    const measure = () => {
      const next = { left: element.offsetLeft, top: element.offsetTop, width: element.offsetWidth, height: element.offsetHeight }
      setPlaced((current) => (current && current.left === next.left && current.top === next.top && current.width === next.width && current.height === next.height ? current : next))
    }
    measure()
    element.addEventListener('load', measure)
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure)
    observer?.observe(element)
    return () => { element.removeEventListener('load', measure); observer?.disconnect() }
  }, [element])
  return placed
}

const KIND_ICON: Record<MediaKind, typeof FileIcon> = { image: FileIcon, video: Film, audio: Music, pdf: FileText, file: FileIcon }

export interface AssetMediaProps {
  asset: ReadOk<AssetContent>
  /** The Block showing it (toolbar and canvas intents, the preview's list); null in the data-source view. */
  cellId: string | null
  fit: 'contain' | 'cover'
  /** Mounted by an explicit activation (double-click, Enter, "play" on a free canvas): it plays, or opens the preview. */
  activated?: boolean
  /** On a free canvas in edit mode "play" activates the Block, so the canvas lets the controls have the pointer. */
  onActivate?: () => void
  /** Playback stopped or the preview closed. */
  onDone?: () => void
  /** On a printed page (打印 TODO §3.2): a picture, a video's poster or the file's card; nothing plays or opens. */
  print?: boolean
  /** On a presentation stage: the Block fills the screen, so its still is the largest (2048). */
  stage?: boolean
  /** The picture shows at its own size up to the column (a flow page, the data-source view) instead of filling a Block. */
  natural?: boolean
}

export function AssetMedia(props: AssetMediaProps) {
  const session = useSession()
  const payload = props.asset.content.payload
  const kind = mediaKindOf(assetMediaType(payload.media_type, payload.file_name))
  if (props.print) return <PlainAssetMedia {...props} />
  // on a session's stage a video or sound plays from the run Workspace, kept to the presenter's playback (第四期规划 §7.3.2)
  if (session && (kind === 'video' || kind === 'audio')) {
    return <SessionMediaPlayer entityId={props.asset.entity_id} objectId={payload.object_id} kind={kind} name={payload.file_name ?? props.asset.name ?? props.asset.entity_id} />
  }
  return <MediaOrBroadcast {...props} kind={kind} />
}

/** In a composite's media slot a video or sound is a broadcast (G17): it plays where the composite's anchor says. */
function MediaOrBroadcast(props: AssetMediaProps & { kind: MediaKind }) {
  const store = useStore()
  useOutlineVersion()
  const payload = props.asset.content.payload
  const broadcast = props.kind === 'video' || props.kind === 'audio' ? broadcastOf(store, props.cellId) : null
  if (broadcast) {
    return <BroadcastMedia assetId={props.asset.entity_id} objectId={payload.object_id} mediaType={assetMediaType(payload.media_type, payload.file_name)} size={payload.size} poster={payload.poster}
      kind={props.kind as 'video' | 'audio'} name={payload.file_name ?? props.asset.name ?? props.asset.entity_id} compositeId={broadcast.compositeId} media={broadcast.media} config={broadcast.config} />
  }
  return <PlainAssetMedia {...props} />
}

function PlainAssetMedia({ asset, cellId, fit, activated = false, onActivate, onDone, print = false, stage = false, natural = false }: AssetMediaProps) {
  const { t } = useAiwsText()
  const store = useStore()
  const payload = asset.content.payload
  const mediaType = assetMediaType(payload.media_type, payload.file_name)
  const kind = mediaKindOf(mediaType)
  const playable = !print && playsInPlace(kind, mediaType)
  const name = payload.file_name ?? asset.name ?? asset.entity_id
  const [playing, setPlaying] = useState(activated && playable)
  const [previewing, setPreviewing] = useState(activated && !playable)
  // "preview" (the toolbar) and "open" (a double-click while reading: play in place, or preview)
  const intent = useIntent(cellId ?? '')
  const [seen, setSeen] = useState(0)
  const wanted = !print && intent && (intent.value === 'preview' || intent.value === 'open') ? intent : undefined
  if (wanted && wanted.seq !== seen) {
    setSeen(wanted.seq)
    if (wanted.value === 'open' && playable) setPlaying(true)
    else setPreviewing(true)
  }
  useEffect(() => { if (wanted && cellId) consumeIntent(store, cellId, wanted) }, [store, wanted, cellId])
  // the still of the picture (or of the poster) for the Block's own box, not the zoomed one; a print package's file
  const frame = useRef<HTMLDivElement>(null)
  const measured = useShownBox(frame)
  const reader = sessionAssetReader(store.session)
  const stillOf = kind === 'image' ? { object_id: payload.object_id, media_type: mediaType, file_name: payload.file_name ?? name, size: payload.size } : posterFacts(payload.poster, name)
  const still = useAssetStill(reader, stillOf, kind === 'image' ? name : stillOf?.file_name ?? name, stillBox(measured, stage, natural))
  // an animated GIF plays its inline rendition over the first frame while it is on screen (unless motion is reduced)
  const gif = kind === 'image' && mediaType === 'image/gif' && !print
  const reduced = useSyncExternalStore(subscribeMotion, reducedMotion)
  const onScreen = useOnScreen(frame, gif && !reduced)
  const clip = useAssetInline(reader, gif ? stillOf : null, name, gif && onScreen && !reduced)
  const [picture, setPicture] = useState<HTMLImageElement | null>(null)
  const placed = usePlaced(gif ? picture : null)
  const current = assetSource(store, payload, name)
  const play = () => { if (onActivate) onActivate(); else setPlaying(true) }
  const stop = () => { setPlaying(false); onDone?.() }
  const closePreview = () => { setPreviewing(false); onDone?.() }
  const Icon = KIND_ICON[kind]
  const facts = [
    payload.duration_ms ? formatDuration(payload.duration_ms) : null,
    payload.page_count ? t('aiworkspace.blocks.media.pages', { count: payload.page_count }) : null,
  ].filter(Boolean).join(' · ')

  let face: ReactNode
  if (kind === 'image' || payload.poster) {
    face = still.status === 'ready' ? (
      <img ref={setPicture} className="aiws-media-picture" src={still.url} alt={name} style={{ objectFit: fit }} draggable={false} decoding="async" data-via={still.via}
        data-testid={kind === 'image' ? 'aiws-asset-image' : 'aiws-media-poster'} />
    ) : still.status === 'error' ? (
      <div className="aiws-error" role="alert">{t('aiworkspace.blocks.asset.imageFailed', { error: still.error.message })}</div>
    ) : <div className="aiws-muted aiws-media-loading">{t('aiworkspace.blocks.asset.readingImage')}</div>
  } else {
    face = (
      <div className="aiws-media-card" data-testid="aiws-media-card">
        <span className="aiws-media-card-icon"><Icon size={28} aria-hidden="true" /><span className="aiws-media-card-badge">{fileBadge(mediaType, payload.file_name)}</span></span>
        <span className="aiws-media-card-text">
          <span className="aiws-media-card-name" title={name}>{name}</span>
          {facts && <span className="aiws-media-card-facts">{facts}</span>}
        </span>
      </div>
    )
  }
  const poster = Boolean(payload.poster) || kind === 'image'
  return (
    <div ref={frame} className="aiws-media" data-kind={kind} data-poster={poster ? 'true' : 'false'} data-state={playing ? 'playing' : 'idle'}
      data-clip={gif ? clip.status : undefined} data-testid={`aiws-media-${asset.entity_id}`}>
      {face}
      {gif && onScreen && !reduced && still.status === 'ready' && clip.status === 'ready' && placed && (
        <video className="aiws-media-clip" src={clip.url} muted loop playsInline autoPlay aria-hidden="true" style={{ ...placed, objectFit: fit }} data-testid="aiws-media-clip" />
      )}
      {!playing && playable && (
        <button type="button" className="aiws-media-play" aria-label={t('aiworkspace.blocks.media.play', { name })} title={t('aiworkspace.blocks.media.play', { name })} data-testid="aiws-media-play" onClick={play}><Play size={22} aria-hidden="true" /></button>
      )}
      {!playing && poster && kind !== 'image' && (
        <span className="aiws-media-badge" data-testid="aiws-media-badge">{facts || fileBadge(mediaType, payload.file_name)}</span>
      )}
      {playing && (
        <div className={`aiws-media-player aiws-preview-host is-${kind}`} data-role="editor" data-testid="aiws-media-player">
          <ContentPreview source={current} variant="inline" autoPlay autoFocus allowExport={false} onRequestExit={stop} data-testid="aiws-media-inline" />
          <button type="button" className="aiws-media-stop" aria-label={t('aiworkspace.blocks.media.stop')} title={t('aiworkspace.blocks.media.stop')} data-testid="aiws-media-stop" onClick={stop}><X size={14} aria-hidden="true" /></button>
        </div>
      )}
      {previewing && <MediaPreviewDialog store={store} cellId={cellId} source={current} name={name} onClose={closePreview} />}
    </div>
  )
}

/** The preview over the workspace (not the canvas world, which is transformed): previous / next go through the media
 * of the same Surface. On a phone it is a page of the window that takes the title row over (`PhonePreview`). */
export function MediaPreviewDialog({ store, cellId, source, name, onClose }: { store: WorkspaceStore; cellId: string | null; source: ContentRef; name: string; onClose: () => void }) {
  const { t } = useAiwsText()
  const [host, setHost] = useState<HTMLElement | null>(null)
  const [session] = useState(() => (cellId ? surfaceMediaSession(store, cellId, source) : undefined))
  const bindAnchor = (element: HTMLSpanElement | null) => { if (element) setHost(element.closest<HTMLElement>('.aiws-root') ?? document.body) }
  const stop = (event: { stopPropagation: () => void }) => event.stopPropagation()
  const row = usePhoneTitleRow()
  const viewerProps: ContentPreviewProps = { source, session, uiMode: 'visible', autoFocus: true, prefetchAdjacent: false, className: 'aiws-media-dialog-body' }
  return (
    <>
      <span ref={bindAnchor} hidden />
      {host && createPortal(
        <div className={`aiws-media-dialog aiws-preview-host${host === document.body ? ' is-page' : ''}${row ? ' is-phone' : ''}`} role="dialog" aria-modal="true" aria-label={t('aiworkspace.blocks.media.previewOf', { name })}
          data-role="editor" data-testid="aiws-media-preview"
          onPointerDown={stop} onDoubleClick={stop} onContextMenu={stop} onWheel={stop}
          onClick={(event) => { if (event.target === event.currentTarget) onClose() }}>
          {row ? <PhonePreview {...viewerProps} title={name} onClose={onClose} /> : <ContentPreview {...viewerProps} onRequestExit={onClose} />}
        </div>,
        host,
      )}
    </>
  )
}
