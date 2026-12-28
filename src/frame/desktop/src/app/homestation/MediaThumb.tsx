import { ImageOff, Lock, RefreshCw } from 'lucide-react'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { usePreviewThumbnail } from '../../components/preview/thumbnail'
import { useI18n } from '../../i18n/provider'
import { homeStationTransport } from './api/transport'
import { fileSourceRef, mediaUrl } from './media'
import type { ndn } from 'buckyos'
import type { ObjId } from './protocol/feed'

/** Why a picture does not show: its publisher does not share it with the reader, or loading it once more may help. */
export type MediaProblem = { kind: 'denied' } | { kind: 'missing'; retry: () => void }

/** Where the shown size cannot be measured (not laid out yet). */
const DEFAULT_EDGE = 640

/** The first frame of an animated picture shown as-is (no Pipeline answered): drawImage takes the default frame. */
function stillFrame(image: HTMLImageElement, edge: number): Promise<string | null> {
  const scale = Math.min(1, (edge * (window.devicePixelRatio || 1)) / Math.max(image.naturalWidth, image.naturalHeight, 1))
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(image.naturalWidth * scale))
  canvas.height = Math.max(1, Math.round(image.naturalHeight * scale))
  try {
    canvas.getContext('2d')?.drawImage(image, 0, 0, canvas.width, canvas.height)
    return new Promise(resolve => canvas.toBlob(blob => resolve(blob ? URL.createObjectURL(blob) : null), 'image/jpeg', 0.85))
  } catch {
    return Promise.resolve(null)
  }
}

/** The long edge (CSS px) of the box the picture fills; a box without a height takes the picture's proportions. */
function shownEdge(element: HTMLElement | null, file: ndn.FileObjectJson | undefined): number {
  const box = element?.getBoundingClientRect()
  if (!box || box.width < 1) return 0
  const height = box.height >= 1 ? box.height : file?.width && file.height ? box.width * file.height / file.width : 0
  return Math.round(Math.max(box.width, height))
}

/**
 * A feed picture (card, cover, background, article): the Preview Pipeline's `thumbnail` at the size it is shown at
 * (measured, or `edge` CSS px), so HEIC/HEVC show on every browser and a phone loads a still, not the original. The
 * original stands in only where the node has no Pipeline for it (or for a small one); a failed conversion is an icon.
 * `still`: an animated picture stays on its first frame until the feed's player gives it a turn.
 * `onProblem`: the place has room to say why it does not show, and offers the retry itself.
 */
export function MediaThumb({ objId, file, alt, className, style, loading, still = false, edge, onProblem }: {
  objId: ObjId
  file?: ndn.FileObjectJson
  alt?: string
  className?: string
  style?: CSSProperties
  loading?: 'lazy' | 'eager'
  still?: boolean
  /** The long edge it is shown at, in CSS px, where measuring the box would not tell (a background). */
  edge?: number
  onProblem?: (problem: MediaProblem | null) => void
}) {
  const { t } = useI18n()
  const [failedUrl, setFailedUrl] = useState<string>()
  const [frozen, setFrozen] = useState<{ from: string; url: string | null }>()
  const holder = useRef<HTMLSpanElement>(null)
  const [measured, setMeasured] = useState<number>()
  const transport = homeStationTransport()
  const shown = edge ?? (measured === undefined ? undefined : measured || DEFAULT_EDGE)
  useLayoutEffect(() => {
    if (transport && edge === undefined && measured === undefined) setMeasured(shownEdge(holder.current, file))
  }, [transport, edge, measured, file])
  const source = useMemo(() => (transport && shown ? fileSourceRef(objId, file, alt) : null), [transport, shown, objId, file, alt])
  const thumb = usePreviewThumbnail(source, { width: shown ?? DEFAULT_EDGE, height: shown ?? DEFAULT_EDGE })
  const src = !transport ? mediaUrl(objId, file, alt) : thumb.status === 'ready' ? thumb.thumbnail.url : undefined
  const via = !transport ? 'original' : thumb.status === 'ready' ? thumb.thumbnail.via : thumb.status
  const freeze = still && via !== 'pipeline' && via !== 'runtime-capture'
  const frozenUrl = freeze && frozen && frozen.from === src ? frozen.url : undefined
  useEffect(() => () => {
    if (frozenUrl) URL.revokeObjectURL(frozenUrl)
  }, [frozenUrl])
  const failed = thumb.status === 'error' || (!!src && src === failedUrl)
  const error = thumb.status === 'error' ? thumb.error : undefined
  const problem = !failed ? null
    : error?.code === 'PERMISSION_DENIED' && error.status === 403 ? 'denied' as const
      : !error || error.retryable || error.code === 'NOT_FOUND' ? 'missing' as const : null
  const retryThumb = thumb.retry
  const retry = useCallback(() => {
    setFailedUrl(undefined)
    retryThumb()
  }, [retryThumb])
  useEffect(() => {
    onProblem?.(problem === 'missing' ? { kind: problem, retry } : problem ? { kind: problem } : null)
  }, [onProblem, problem, retry])
  if (failed) {
    const label = problem === 'denied' ? t('homestation.resources.denied', 'Not shared with you by its publisher')
      : problem === 'missing' ? t('homestation.media.missing', 'This picture could not be loaded')
        : t('preview.error.unsupported')
    const Icon = problem === 'denied' ? Lock : ImageOff
    return (
      <span className={className} style={{ ...style, display: 'inline-grid', placeItems: 'center' }}
        role="img" aria-label={alt ? `${alt} (${label})` : label} title={label} data-thumb="error" data-problem={problem ?? undefined} data-object={objId}>
        <span className="flex max-w-full flex-col items-center gap-1 px-3 text-center text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
          <Icon aria-hidden size={20} />
          {onProblem ? label : null}
          {onProblem && problem === 'missing' ? <span className="flex items-center gap-1 font-medium" style={{ color: 'var(--cp-text)' }}><RefreshCw aria-hidden size={13} />{t('common.retry', 'Retry')}</span> : null}
        </span>
      </span>
    )
  }
  if (!src) return <span ref={holder} className={className} style={{ ...style, display: 'block' }} aria-hidden data-thumb={via} data-object={objId} data-edge={shown} />
  if (frozenUrl) return <img src={frozenUrl} alt={alt ?? ''} className={className} style={style} data-thumb="still" data-object={objId} />
  return (
    <img
      src={src}
      alt={alt ?? ''}
      loading={loading}
      onError={() => setFailedUrl(src)}
      onLoad={freeze ? event => void stillFrame(event.currentTarget, shown ?? DEFAULT_EDGE).then(url => setFrozen({ from: src, url })) : undefined}
      className={className}
      style={freeze && frozen?.from !== src ? { ...style, visibility: 'hidden' } : style}
      data-thumb={via}
      data-object={objId}
      data-edge={shown}
    />
  )
}
