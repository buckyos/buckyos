import { Bookmark, BookmarkCheck, File, FileArchive, FileText, Film, FolderOpen, ImageOff, Music, Play } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, type DragEvent, type ReactNode } from 'react'
import { readZoneContent } from 'buckyos/content'
import { contentRefsRepresentations } from 'buckyos/transfer'
import { LoadingOrb } from '../../LoadingOrb'
import { writeTransferEvent } from '../../../transfer'
import { networkCache } from '../../network/cache'
import { usePreviewInlineVideo } from '../../preview/inlineVideo'
import { thumbnailEdge } from '../../preview/mediaTypes'
import { ensurePreviewThumbnail, originalStandsIn, usePreviewThumbnail, type PreviewThumbnailRequest } from '../../preview/thumbnail'
import { PreviewError } from '../../preview/types'
import { useI18n } from '../../../i18n/provider'
import { getObjectAccess, isLocalObjectId, objectFailure, type ObjectFailure, type ObjectInfo } from '../history/objectAccess'
import { useOpenAttachment } from './context'
import { DownloadButton, SaveButton } from './AttachmentFileActions'
import { messageFolderSource } from './folderSource'
import { getImageDimensions, imageDimensions, rememberImageDimensions, type ImageDimensions } from './imageDimensions'
import { knownReadyObject, objectCacheKey, readyObjectKind, rememberReadyObject, type ReadyObjectState } from './objectCache'
import { useMediaSettings } from './settings'
import {
  attachmentKindOf,
  attachmentMediaType,
  installMessageHubPreviewSources,
  isInlineImageType,
  type AttachmentKind,
  type MessageAttachment,
} from './source'

installMessageHubPreviewSources()

const ESTIMATED_MEDIA_SIZE: ImageDimensions = { width: 240, height: 150 }
const MEDIA_MAX = { width: 420, height: 320 }
/** A local read answers well before this; anything slower is waiting for another Zone. */
const FETCHING_HINT_MS = 1200

/** Keep small media at natural size; cap larger media and scale down further on narrow screens. */
function mediaBox(size: ImageDimensions = ESTIMATED_MEDIA_SIZE) {
  return {
    width: Math.min(size.width, MEDIA_MAX.width, MEDIA_MAX.height * size.width / size.height),
    maxWidth: '100%',
    aspectRatio: `${size.width} / ${size.height}`,
  }
}

/** The CSS-px box `mediaBox` gives a picture of this size: what its still is made for (the largest box while unknown). */
function shownBox(size?: ImageDimensions): { width: number; height: number } {
  if (!size) return MEDIA_MAX
  const width = Math.round(mediaBox(size).width)
  return { width, height: Math.round(width * size.height / size.width) }
}

const stillRequest = (box: { width: number; height: number }): PreviewThumbnailRequest => ({ ...box, allowOriginal: false })

/**
 * The size of a picture known only from its still: the still's own when the still is smaller than its ladder edge
 * (the original was), else its proportions at the largest box, which a larger original fills too.
 */
function stillDimensions(width: number, height: number, box: { width: number; height: number }): ImageDimensions {
  const edge = thumbnailEdge({ ...box, dpr: window.devicePixelRatio || 1 })
  if (Math.max(width, height) < edge - 1) return { width, height }
  const scale = Math.max(1, Math.min(MEDIA_MAX.width / width, MEDIA_MAX.height / height))
  return { width: Math.round(width * scale), height: Math.round(height * scale) }
}

/** Failures of reading the attachment that the bubble shows as such (with a retry where one helps). */
const READ_FAILURES = new Set<ObjectFailure>(['fetching', 'unreachable', 'corrupt', 'awaiting_acceptance', 'denied'])

function describedSize(info?: ObjectInfo): ImageDimensions | undefined {
  return imageDimensions(info?.width, info?.height)
}

/** Dragging out of the history needs a fine pointer: on touch a press scrolls and long-presses. */
const canDragOut = () => !window.matchMedia?.('(pointer: coarse)').matches

/**
 * A received or sent attachment as a Zone content reference (`obj://<objId>`, 剪贴板规范 §2.2) for dragging it to
 * Files, another conversation or another App. A target reads it with its own session; a local draft object (not sent
 * yet) is not one.
 */
function attachmentDragProps(attachment: MessageAttachment, info: ObjectInfo): { draggable?: true; onDragStart?: (event: DragEvent) => void } {
  const objId = attachment.objId
  if (!objId || isLocalObjectId(objId) || !canDragOut()) return {}
  const name = info.name ?? attachment.label
  const item = readZoneContent({
    origin: 'zone', kind: info.isDirectory ? 'folder' : 'file', source: { kind: 'object-id', objectId: objId },
    hints: { name: name.split('/').pop() || name, mime: info.isDirectory ? undefined : attachmentMediaType(info, attachment.label), size: info.size },
  })
  if (!item) return {}
  return {
    draggable: true,
    onDragStart: (event) => {
      writeTransferEvent(event.dataTransfer, contentRefsRepresentations([item]))
      event.dataTransfer.effectAllowed = 'copy'
    },
  }
}

function formatBytes(size: number): string {
  if (size < 1024) return `${size} B`
  if (size < 1024 * 1024) return `${Math.round(size / 102.4) / 10} KB`
  return `${Math.round(size / (1024 * 102.4)) / 10} MB`
}

function formatDuration(seconds: number): string {
  const total = Math.max(0, Math.round(seconds))
  const m = Math.floor(total / 60)
  const s = total % 60
  return `${m}:${String(s).padStart(2, '0')}`
}

export function MessageAttachmentView({ attachment, isSelf, onKind }: { attachment: MessageAttachment; isSelf: boolean; onKind?: (kind: AttachmentKind) => void }) {
  if (attachment.uri) {
    const mediaType = attachmentMediaType(undefined, attachment.uri)
    return <InlineImage key={attachment.uri} attachment={attachment} url={attachment.uri} isGif={mediaType === 'image/gif'} />
  }
  return <ObjectAttachment key={objectCacheKey(attachment)} attachment={attachment} isSelf={isSelf} onKind={onKind} />
}

type ObjectState =
  | { phase: 'loading'; info?: ObjectInfo }
  | { phase: 'fetching'; info?: ObjectInfo }
  | { phase: 'awaiting'; info?: ObjectInfo }
  | ReadyObjectState
  | { phase: 'error'; failure: ObjectFailure; info?: ObjectInfo }

/** Failures a retry cannot change, with what to say about them. */
const FINAL_FAILURES: Partial<Record<ObjectFailure, string>> = {
  directory: 'messagehub.attachmentDirectoryUnsupported',
  too_large: 'messagehub.attachmentTooLargeToOpen',
  corrupt: 'messagehub.attachmentCorrupt',
}

function ObjectAttachment({ attachment, isSelf, onKind }: { attachment: MessageAttachment; isSelf: boolean; onKind?: (kind: AttachmentKind) => void }) {
  const { t } = useI18n()
  const objId = attachment.objId ?? ''
  const cacheKey = objectCacheKey(attachment)
  const [state, setState] = useState<ObjectState>(() => knownReadyObject(attachment) ?? { phase: 'loading' })
  const [retry, setRetry] = useState(0)
  const alreadyReady = state.phase === 'ready'
  const latest = useRef(attachment)
  useEffect(() => {
    latest.current = attachment
  })
  useEffect(() => {
    if (alreadyReady) return
    const access = getObjectAccess()
    let cancelled = false
    const controller = new AbortController()
    let slow = 0
    const watchSlow = () => {
      window.clearTimeout(slow)
      slow = window.setTimeout(() => { if (!cancelled) setState(current => current.phase === 'loading' ? { ...current, phase: 'fetching' } : current) }, FETCHING_HINT_MS)
    }
    watchSlow()
    const failed = (error: unknown) => {
      if (cancelled) return
      const failure = objectFailure(error)
      setState(current => failure === 'awaiting_acceptance'
        ? { phase: 'awaiting', info: current.info }
        : { phase: 'error', failure, info: current.info })
    }
    const resolve = access ? access.describe(objId, attachment.context) : Promise.reject(new Error('unavailable'))
    void resolve.then(async (info) => {
      if (cancelled) return
      const mediaType = attachmentMediaType(info, attachment.label)
      const inline = info.isFile && isInlineImageType(mediaType)
      const size = describedSize(info)
      if (size && info.isFile && (mediaType?.startsWith('image/') || mediaType?.startsWith('video/'))) {
        rememberImageDimensions({ objId }, size.width, size.height)
      }
      let contentUrl: string | undefined
      let still: ReadyObjectState['still']
      if (inline && access) {
        setState(current => current.phase === 'loading' || current.phase === 'fetching' ? { ...current, info } : current)
        // A picture in this Zone shows a Pipeline still at the bubble's size; the original waits until it is opened.
        if (!info.remote) {
          window.clearTimeout(slow)
          const box = shownBox(size ?? getImageDimensions(latest.current))
          try {
            await ensurePreviewThumbnail(latest.current.source, stillRequest(box), controller.signal)
            still = box
          } catch (error) {
            if (cancelled) return
            if (!originalStandsIn(error)) {
              const reason = new Error(error instanceof PreviewError ? error.detail ?? error.message : String(error))
              if (READ_FAILURES.has(objectFailure(reason))) {
                failed(reason)
                return
              }
              // The conversion failed: a tile, like a picture this browser cannot show.
              setState({ phase: 'ready', info })
              return
            }
            watchSlow()
          }
        }
        if (!still) {
          try {
            contentUrl = await access.contentUrl(objId, attachment.context)
          } catch (error) {
            if (READ_FAILURES.has(objectFailure(error))) {
              failed(error)
              return
            }
          }
        }
      }
      if (cancelled) return
      const ready: ReadyObjectState = { phase: 'ready', info, contentUrl, still }
      if ((!inline || contentUrl || still) && !info.remote) rememberReadyObject(cacheKey, ready)
      setState(ready)
    }).catch(failed).finally(() => window.clearTimeout(slow))
    return () => { cancelled = true; controller.abort(); window.clearTimeout(slow) }
  }, [objId, attachment.label, attachment.context, cacheKey, retry, alreadyReady])

  const retryRead = useCallback(() => {
    setState(current => ({ phase: 'loading', info: current.info }))
    setRetry(value => value + 1)
  }, [])
  // Accepting the sender changes access. Keep the geometry while checking again.
  const awaiting = state.phase === 'awaiting'
  useEffect(() => {
    if (!awaiting) return
    const seen = networkCache.getEpoch()
    return networkCache.subscribe(() => {
      if (networkCache.getEpoch() === seen) return
      retryRead()
    })
  }, [awaiting, retryRead])

  const label = attachment.label
  const described = state.info
  const readyKind = described ? readyObjectKind({ phase: 'ready', info: described }, label) : undefined
  useEffect(() => { if (readyKind) onKind?.(readyKind) }, [readyKind, onKind])
  if (state.phase !== 'ready') {
    const size = describedSize(described) ?? getImageDimensions(attachment)
    const kind = readyKind ?? attachmentKindOf(undefined, label)
    const media = kind === 'image' || kind === 'video' || !!size
    // Thumbnail tiles also have a filename and download controls below the picture.
    const tile = kind === 'video' || (kind === 'image' && !isInlineImageType(attachmentMediaType(described, label)))
    const fetching = state.phase === 'fetching'
    let status: ReactNode
    if (state.phase === 'error') {
      const final = FINAL_FAILURES[state.failure]
      status = <>{label} · {t(final ?? 'messagehub.attachmentUnavailable')} {final ? null : <button type="button" className="underline" onClick={retryRead}>{t('messagehub.retry')}</button>}</>
    } else if (state.phase === 'awaiting') {
      status = <>{label} · {t('messagehub.attachmentAwaitingAcceptance')}</>
    } else {
      status = <>{t(fetching ? 'messagehub.attachmentFetching' : 'messagehub.attachmentLoading')} · {label}</>
    }
    return (
      <div
        className={media ? `relative max-w-full overflow-hidden rounded-xl bg-[color:var(--cp-surface)] ${tile ? 'mb-9' : ''}` : 'flex items-center'}
        style={media ? mediaBox(size) : kind ? { minHeight: 56 } : undefined}
        data-testid={`attachment-${state.phase}`}
        role={state.phase === 'error' ? 'alert' : undefined}
        data-failure={state.phase === 'error' ? state.failure : undefined}
        data-attachment-box={media ? label : undefined}
      >
        <span className={`flex items-center gap-1.5 break-all text-xs ${media ? 'absolute inset-0 justify-center p-2' : ''}`}>
          {fetching && <LoadingOrb size={12} decorative monochrome />}
          <span>{status}</span>
        </span>
      </div>
    )
  }
  const { info } = state
  if (info.isDirectory) return <div {...attachmentDragProps(attachment, info)}><DirectoryAttachment attachment={attachment} info={info} /></div>
  if (!info.isFile) {
    return <span className="flex items-center gap-2 text-sm break-all" data-testid="attachment-ready" data-kind="object"><FileText size={14} />{info.name ?? label} · {t('messagehub.attachmentNotFile')}</span>
  }
  const mediaType = attachmentMediaType(info, label)
  const kind = readyKind ?? 'file'
  const drag = attachmentDragProps(attachment, info)
  let body: ReactNode
  if (kind === 'image' && (state.contentUrl || state.still)) {
    body = (
      <div className="group/collect relative w-fit max-w-full">
        <InlineImage attachment={attachment} url={state.contentUrl} still={state.still} size={describedSize(info)} isGif={mediaType === 'image/gif'} dragOut={!!drag.draggable} />
        <span className="absolute right-2 top-2 flex gap-1">
          <SaveButton attachment={attachment} name={info.name ?? label} kind="file" overlay />
          <CollectButton attachment={attachment} name={info.name ?? label} overlay />
        </span>
      </div>
    )
  } else if (kind === 'video' || kind === 'image') {
    body = <ThumbnailTile attachment={attachment} kind={kind} info={info} dragOut={!!drag.draggable} />
  } else {
    body = <FileCard attachment={attachment} kind={kind} info={info} mediaType={mediaType} isSelf={isSelf} />
  }
  return <div className="flex min-w-0 max-w-full flex-col gap-1" data-testid="attachment-ready" data-kind={kind} {...drag}>{body}</div>
}

/**
 * `still`: the Pipeline still made for this box, and for a GIF that plays its inline clip (muted, looping) once it is
 * ready. `url`: the original (no Pipeline for it, a small picture, another Zone's). `dragOut`: the attachment around it
 * drags its reference, so the picture does not drag itself.
 */
function InlineImage({ attachment, url, still, size, isGif, dragOut = false }: { attachment: MessageAttachment; url?: string; still?: { width: number; height: number }; size?: ImageDimensions; isGif: boolean; dragOut?: boolean }) {
  const { t } = useI18n()
  const open = useOpenAttachment()
  const { autoplayGif } = useMediaSettings()
  const [decoded, setDecoded] = useState<ImageDimensions>()
  const dimensions = decoded ?? size ?? getImageDimensions(attachment)
  const thumbnail = usePreviewThumbnail(still ? attachment.source : null, stillRequest(still ?? MEDIA_MAX))
  const clip = usePreviewInlineVideo(still && isGif && autoplayGif ? attachment.source : null, true)
  const stillUrl = thumbnail.status === 'ready' ? thumbnail.thumbnail.url : undefined
  const loaded = (image: HTMLImageElement) => {
    const { naturalWidth, naturalHeight } = image
    if (!naturalWidth || !naturalHeight) return
    if (still && size) return
    const { width, height } = still ? stillDimensions(naturalWidth, naturalHeight, still) : { width: naturalWidth, height: naturalHeight }
    rememberImageDimensions(attachment, width, height)
    if (width !== dimensions?.width || height !== dimensions.height) setDecoded({ width, height })
  }
  const picture = still
    ? stillUrl
      ? <img src={stillUrl} alt={attachment.label} onLoad={event => loaded(event.currentTarget)} className="absolute inset-0 size-full object-contain" decoding="async" draggable={dragOut ? false : undefined} data-testid="attachment-still" />
      : (
        <span className="absolute inset-0 flex items-center justify-center" style={{ color: 'var(--cp-muted)' }} role="img" aria-label={attachment.label}>
          {thumbnail.status === 'error' ? <ImageOff size={24} /> : null}
        </span>
      )
    : isGif && !autoplayGif
      ? <GifStill url={url!} label={attachment.label} loaded={loaded} />
      : <img src={url} alt={attachment.label} onLoad={event => loaded(event.currentTarget)} className="absolute inset-0 size-full object-contain" decoding="async" draggable={dragOut ? false : undefined} />
  return (
    <button
      type="button"
      onClick={() => open(attachment, 'image')}
      className="group relative block cursor-zoom-in overflow-hidden rounded-xl focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)]"
      style={mediaBox(dimensions)}
      data-attachment-box={attachment.label}
      title={t('messagehub.media.open', undefined, { name: attachment.label })}
      data-testid="attachment-image"
      data-gif={isGif ? (autoplayGif ? 'animated' : 'still') : undefined}
      data-picture={still ? 'still' : 'original'}
      data-clip={still && isGif && autoplayGif ? clip.status : undefined}
    >
      {picture}
      {clip.status === 'ready' ? <video src={clip.url} muted loop playsInline autoPlay aria-hidden="true" className="pointer-events-none absolute inset-0 size-full object-contain" data-testid="attachment-gif-clip" /> : null}
      {isGif ? <span className="pointer-events-none absolute left-2 top-2 rounded px-1.5 py-0.5 text-[10px] font-semibold text-white" style={{ background: 'rgba(0,0,0,0.55)' }}>GIF</span> : null}
    </button>
  )
}

function GifStill({ url, label, loaded }: { url: string; label: string; loaded: (image: HTMLImageElement) => void }) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const draw = (image: HTMLImageElement) => {
    const canvas = canvasRef.current
    if (!canvas) return
    canvas.width = image.naturalWidth
    canvas.height = image.naturalHeight
    canvas.getContext('2d')?.drawImage(image, 0, 0)
    loaded(image)
  }
  return <>
    <img hidden src={url} alt="" decoding="async" onLoad={event => draw(event.currentTarget)} />
    <canvas ref={canvasRef} role="img" aria-label={label} className="absolute inset-0 size-full object-contain" data-testid="attachment-gif-still" />
  </>
}

function ThumbnailTile({ attachment, kind, info, dragOut = false }: { attachment: MessageAttachment; kind: AttachmentKind; info: ObjectInfo; dragOut?: boolean }) {
  const { t } = useI18n()
  const open = useOpenAttachment()
  const box = shownBox(describedSize(info) ?? getImageDimensions(attachment))
  // A thumbnail needs the bytes: one still in another Zone waits for a click.
  const thumbnail = usePreviewThumbnail(info.remote ? null : attachment.source, box)
  const ready = thumbnail.status === 'ready' ? thumbnail.thumbnail : null
  const duration = ready?.durationSeconds
  const isVideo = kind === 'video'
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <button
        type="button"
        onClick={() => open(attachment, kind)}
        className="relative block w-fit max-w-[min(100%,420px)] cursor-pointer overflow-hidden rounded-xl focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)]"
        style={{ ...mediaBox(describedSize(info) ?? getImageDimensions(attachment)), background: ready ? undefined : 'color-mix(in srgb, var(--cp-text) 10%, transparent)' }}
        title={t('messagehub.media.open', undefined, { name: attachment.label })}
        data-testid={isVideo ? 'attachment-video' : 'attachment-thumbnail'}
        data-attachment-box={attachment.label}
        data-thumbnail={thumbnail.status}
        data-thumbnail-via={ready?.via}
      >
        {ready
          ? <img src={ready.url} alt={attachment.label} className="absolute inset-0 size-full object-contain" decoding="async" draggable={dragOut ? false : undefined} />
          : (
            <div className="absolute inset-0 flex items-center justify-center" style={{ color: 'var(--cp-muted)' }} role="img" aria-label={attachment.label}>
              {thumbnail.status === 'loading' ? <LoadingOrb size={20} decorative /> : isVideo ? <Film size={28} /> : <File size={28} />}
            </div>
          )}
        {isVideo ? (
          <span className="pointer-events-none absolute inset-0 flex items-center justify-center">
            <span className="flex h-12 w-12 items-center justify-center rounded-full text-white" style={{ background: 'rgba(0,0,0,0.55)' }}><Play size={22} fill="currentColor" /></span>
          </span>
        ) : null}
        {duration !== undefined ? <span className="pointer-events-none absolute bottom-2 right-2 rounded px-1.5 py-0.5 text-[10px] font-semibold tabular-nums text-white" style={{ background: 'rgba(0,0,0,0.55)' }}>{formatDuration(duration)}</span> : null}
      </button>
      <span className="flex max-w-[min(100%,420px)] items-center gap-1">
        <span className="min-w-0 flex-1 truncate text-[11px] opacity-75">{info.name ?? attachment.label}{info.size !== undefined ? ` · ${formatBytes(info.size)}` : ''}</span>
        <SaveButton attachment={attachment} name={info.name ?? attachment.label} kind="file" compact />
        <CollectButton attachment={attachment} name={info.name ?? attachment.label} compact />
        <DownloadButton attachment={attachment} name={info.name ?? attachment.label} size={info.size} compact />
      </span>
    </div>
  )
}

function fileIcon(kind: AttachmentKind, mediaType: string | undefined) {
  if (kind === 'audio') return <Music size={18} />
  if (mediaType === 'application/pdf' || mediaType?.startsWith('text/')) return <FileText size={18} />
  if (mediaType && /zip|tar|gzip|7z|rar/.test(mediaType)) return <FileArchive size={18} />
  return <File size={18} />
}

function FileCard({ attachment, kind, info, mediaType, isSelf }: { attachment: MessageAttachment; kind: AttachmentKind; info: ObjectInfo; mediaType: string | undefined; isSelf: boolean }) {
  const { t } = useI18n()
  const open = useOpenAttachment()
  return (
    <div className="flex w-full min-w-[200px] items-center rounded-xl pr-1" style={{ background: 'color-mix(in srgb, currentColor 9%, transparent)' }} data-testid="attachment-file">
      <button
        type="button"
        onClick={() => open(attachment, kind)}
        className="flex min-w-0 flex-1 items-center gap-3 rounded-xl py-2 pl-3 pr-1 text-left focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)]"
        title={t('messagehub.media.open', undefined, { name: attachment.label })}
      >
        <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg" style={{ background: 'color-mix(in srgb, currentColor 12%, transparent)', color: isSelf ? 'var(--cp-message-self-link)' : 'var(--cp-accent)' }}>
          {fileIcon(kind, mediaType)}
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm font-medium">{info.name ?? attachment.label}</span>
          <span className="block truncate text-[11px] opacity-75">{[info.size !== undefined ? formatBytes(info.size) : null, mediaType].filter(Boolean).join(' · ')}</span>
        </span>
      </button>
      <SaveButton attachment={attachment} name={info.name ?? attachment.label} kind="file" />
      <CollectButton attachment={attachment} name={info.name ?? attachment.label} />
      <DownloadButton attachment={attachment} name={info.name ?? attachment.label} size={info.size} />
    </div>
  )
}

/** Saves the attachment to the viewer's collection, which keeps it after the message is recalled. */
function CollectButton({ attachment, name, compact = false, overlay = false }: { attachment: MessageAttachment; name: string; compact?: boolean; overlay?: boolean }) {
  const { t } = useI18n()
  const [state, setState] = useState<'idle' | 'saving' | 'saved' | 'failed'>('idle')
  const access = getObjectAccess()
  const objId = attachment.objId
  if (!access?.collect || !objId || !attachment.context || isLocalObjectId(objId)) return null
  const collect = access.collect
  const save = () => {
    if (state === 'saving' || state === 'saved') return
    setState('saving')
    collect(objId, attachment.context).then(() => setState('saved'), () => setState('failed'))
  }
  const label = state === 'saved' ? t('messagehub.media.collected') : state === 'failed' ? `${t('messagehub.media.collectFailed')} · ${t('messagehub.retry')}` : t('messagehub.media.collect', undefined, { name })
  const size = compact || overlay ? 14 : 18
  const placement = overlay
    ? `h-8 w-8 rounded-full text-white ${state === 'idle' ? 'opacity-0 group-hover/collect:opacity-100 focus-visible:opacity-100' : ''}`
    : `rounded-lg ${compact ? 'h-8 w-8' : 'h-11 w-11'}`
  return (
    <button
      type="button"
      onClick={save}
      className={`flex shrink-0 items-center justify-center focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)] ${placement}`}
      style={overlay ? { background: 'rgba(0,0,0,0.55)', color: state === 'failed' ? 'var(--cp-danger)' : undefined } : { color: state === 'failed' ? 'var(--cp-danger)' : 'inherit', opacity: state === 'idle' ? 0.8 : 1 }}
      aria-label={label}
      title={label}
      aria-busy={state === 'saving'}
      data-testid="attachment-collect"
      data-state={state}
    >
      {state === 'saving' ? <LoadingOrb size={size} decorative monochrome /> : state === 'saved' ? <BookmarkCheck size={size} /> : <Bookmark size={size} />}
    </button>
  )
}

function DirectoryAttachment({ attachment, info }: { attachment: MessageAttachment; info: ObjectInfo }) {
  const { t } = useI18n()
  const open = useOpenAttachment()
  const name = info.name || attachment.label
  return (
    <div className="flex min-w-0 items-center gap-1" data-testid="attachment-directory">
      <button
        type="button"
        className="flex min-w-0 flex-1 items-center gap-2 rounded-lg px-2 py-2 text-left focus-visible:outline focus-visible:outline-2 focus-visible:outline-[color:var(--cp-accent)]"
        title={t('messagehub.media.open', undefined, { name })}
        onClick={() => open({ ...attachment, label: name, source: messageFolderSource(attachment, name) }, null)}
      >
        <FolderOpen size={18} className="shrink-0" />
        <span className="truncate">{name}</span>
      </button>
      <SaveButton attachment={attachment} name={name} kind="dir" compact />
    </div>
  )
}
