import { useCallback, useMemo, useRef, useState, type CSSProperties } from 'react'
import { usePreviewInlineVideo } from '../../../components/preview/inlineVideo'
import type { PreviewSessionContext } from '../../../components/preview/types'
import { useI18n } from '../../../i18n/provider'
import type { ResolvedMedia } from '../datamodel/types'
import { isAnimatedImage, usePlaybackTurn, useReducedMotion } from '../feed/playback'
import { fileSourceRef } from '../media'
import { MediaThumb, type MediaProblem } from '../MediaThumb'
import { useMediaViewer } from './mediaViewer'

/**
 * A feed picture. GIF / animated WebP / APNG show the Pipeline's still until the feed player gives
 * them a turn, then their inline clip (an MP4, made from a GIF), and the still again after (F2). One
 * without a clip stays still; the viewer shows the original.
 */
export function FeedImage({ part, className, style, loading, onProblem }: FeedImageProps) {
  if (!isAnimatedImage(part.file, part.alt)) return <MediaThumb objId={part.object} file={part.file} alt={part.alt} loading={loading} className={className} style={style} onProblem={onProblem} />
  return <AnimatedImage part={part} className={className} style={style} loading={loading} onProblem={onProblem} />
}

interface FeedImageProps {
  part: ResolvedMedia
  className?: string
  style?: CSSProperties
  loading?: 'lazy' | 'eager'
  onProblem?: (problem: MediaProblem | null) => void
}

function AnimatedImage({ part, className, style, loading, onProblem }: FeedImageProps) {
  const ref = useRef<HTMLSpanElement>(null)
  const reduced = useReducedMotion()
  const turn = usePlaybackTurn(ref, !reduced)
  const source = useMemo(() => fileSourceRef(part.object, part.file, part.alt), [part.object, part.file, part.alt])
  const clip = usePreviewInlineVideo(source, turn)
  const playing = turn && clip.status === 'ready'
  return (
    <span ref={ref} className="relative block h-full w-full" data-testid="hs-animated" data-playing={playing ? 'true' : 'false'} data-clip={clip.status}>
      <MediaThumb objId={part.object} file={part.file} alt={part.alt} loading={loading} className={className} style={style} still onProblem={onProblem} />
      {playing ? <video src={clip.url} muted loop playsInline autoPlay aria-hidden="true" className={className} style={{ ...style, position: 'absolute', inset: 0 }} data-thumb="inline" /> : null}
    </span>
  )
}

/** The big view of a post's pictures, opened at the one that was tapped. */
function useImageViewer() {
  const { t } = useI18n()
  const { open, page } = useMediaViewer()
  return useCallback((media: ResolvedMedia[], index: number) => {
    const part = media[index]
    if (!part) return
    const session: PreviewSessionContext = {
      kind: 'list',
      sessionId: `hs-viewer-${media.map(entry => entry.object).join(',')}`,
      items: media.map(entry => ({ id: entry.object, source: fileSourceRef(entry.object, entry.file, entry.alt), title: entry.alt })),
      currentIndex: index,
      navigation: 'bounded',
    }
    const image = part.alt ?? t('homestation.media.viewer', 'Image')
    void open({
      // A phone's title row names the picture shown, "2 of 3" under it.
      title: page || media.length === 1 ? image : t('homestation.immersive.imageOf', 'Image {{n}} of {{total}}', { n: index + 1, total: media.length }),
      source: fileSourceRef(part.object, part.file, part.alt),
      session,
      fitMode: 'contain',
      height: 'min(78dvh, 860px)',
      testId: 'hs-image-preview',
    })
  }, [open, page, t])
}

function ratioOf(part: ResolvedMedia, fallback: number) {
  const width = part.file?.width
  const height = part.file?.height
  if (!width || !height) return fallback
  return Math.min(Math.max(width / height, 0.5), 2)
}

const DRAG_SLOP = 6

/**
 * Desktop: drag the strip with the mouse (it glides on a little after release); a drag never opens
 * a picture. Touch scrolls natively with momentum, trackpads scroll it sideways.
 */
function useDragScroll() {
  const state = useRef<{ id: number; x: number; left: number; moved: boolean; lastX: number; lastT: number; v: number } | null>(null)
  const glide = useRef(0)
  const suppressClick = useRef(false)
  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.pointerType !== 'mouse' || event.button !== 0) return
    cancelAnimationFrame(glide.current)
    state.current = { id: event.pointerId, x: event.clientX, left: event.currentTarget.scrollLeft, moved: false, lastX: event.clientX, lastT: event.timeStamp, v: 0 }
  }
  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const drag = state.current
    if (!drag || drag.id !== event.pointerId) return
    const dx = event.clientX - drag.x
    if (!drag.moved && Math.abs(dx) < DRAG_SLOP) return
    if (!drag.moved) {
      drag.moved = true
      event.currentTarget.setPointerCapture(event.pointerId)
      event.currentTarget.dataset.dragging = 'true'
    }
    const dt = Math.max(event.timeStamp - drag.lastT, 1)
    drag.v = (event.clientX - drag.lastX) / dt
    drag.lastX = event.clientX
    drag.lastT = event.timeStamp
    event.currentTarget.scrollLeft = drag.left - dx
  }
  const end = (event: React.PointerEvent<HTMLDivElement>) => {
    const drag = state.current
    if (!drag || drag.id !== event.pointerId) return
    state.current = null
    const strip = event.currentTarget
    delete strip.dataset.dragging
    if (!drag.moved) return
    suppressClick.current = true
    window.setTimeout(() => { suppressClick.current = false }, 0)
    let velocity = drag.v * 16
    const step = () => {
      if (Math.abs(velocity) < 0.5) return
      strip.scrollLeft -= velocity
      velocity *= 0.92
      glide.current = requestAnimationFrame(step)
    }
    glide.current = requestAnimationFrame(step)
  }
  const onClickCapture = (event: React.MouseEvent) => {
    if (!suppressClick.current) return
    event.preventDefault()
    event.stopPropagation()
    suppressClick.current = false
  }
  return { onPointerDown, onPointerMove, onPointerUp: end, onPointerCancel: end, onClickCapture }
}

/** One picture of a post: a tap opens it, or loads it again when it could not be. */
function PictureButton({ part, onOpen, className, style, imageClassName, ...rest }: {
  part: ResolvedMedia
  onOpen: () => void
  className: string
  style: CSSProperties
  imageClassName: string
  draggable?: boolean
  'data-testid': string
}) {
  const { t } = useI18n()
  const [problem, setProblem] = useState<MediaProblem | null>(null)
  const name = part.alt ?? t('homestation.media.open', 'Open images')
  const label = problem?.kind === 'missing' ? `${t('homestation.media.missing', 'This picture could not be loaded')} · ${t('common.retry', 'Retry')}`
    : problem ? t('homestation.resources.denied', 'Not shared with you by its publisher') : undefined
  return (
    <button type="button" onClick={event => { event.stopPropagation(); if (problem?.kind === 'missing') problem.retry(); else if (!problem) onOpen() }} className={className} style={style} aria-label={label ? `${name} (${label})` : name} aria-disabled={problem?.kind === 'denied' || undefined} {...rest}>
      <FeedImage part={part} loading="lazy" className={imageClassName} onProblem={setProblem} />
    </button>
  )
}

/**
 * Pictures at their own proportions. One fits the column; several sit in a strip of one height
 * that starts at the text column and, scrolled, runs out to the card's edges (Threads, F3).
 */
export function MediaGrid({ media, large = false }: { media: ResolvedMedia[]; large?: boolean }) {
  const { t } = useI18n()
  const openViewer = useImageViewer()
  const drag = useDragScroll()
  const sizes = useMemo(() => media.map(part => ratioOf(part, 4 / 5)), [media])
  if (media.length === 0) return null
  if (media.length === 1) {
    const part = media[0]
    const ratio = ratioOf(part, 4 / 3)
    const maxHeight = large ? 560 : 440
    return <PictureButton part={part} onOpen={() => openViewer(media, 0)} className="hs-media mt-3 block" style={{ aspectRatio: String(ratio), width: `min(100%, ${Math.round(maxHeight * ratio)}px)` }} imageClassName="h-full w-full object-cover" data-testid="hs-media-grid" />
  }
  const height = large ? 360 : 260
  return (
    <div className="hs-strip mt-3" role="group" aria-label={t('homestation.media.open', 'Open images')} data-testid="hs-media-grid" {...drag}>
      {media.map((part, index) => (
        <PictureButton key={`${index}-${part.object}`} part={part} onOpen={() => openViewer(media, index)} className="hs-media" style={{ height, aspectRatio: String(sizes[index]) }} imageClassName="pointer-events-none h-full w-full object-cover" data-testid="hs-strip-item" draggable={false} />
      ))}
    </div>
  )
}
