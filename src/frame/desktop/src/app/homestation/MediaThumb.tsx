import { ImageOff } from 'lucide-react'
import { useEffect, useMemo, useState, type CSSProperties } from 'react'
import { classifyMedia, detectRuntimeProfile } from '../../components/preview/mediaTypes'
import { usePreviewThumbnail } from '../../components/preview/thumbnail'
import { useI18n } from '../../i18n/provider'
import { homeStationTransport } from './api/transport'
import { fileSourceRef, mediaUrl } from './media'
import type { ndn } from 'buckyos'
import type { ObjId } from './protocol/feed'

const THUMB_EDGE = 640

/** The first frame of an animated picture shown as-is (no Pipeline answered): drawImage takes the default frame. */
function stillFrame(image: HTMLImageElement): Promise<string | null> {
  const scale = Math.min(1, THUMB_EDGE / Math.max(image.naturalWidth, image.naturalHeight, 1))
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

/**
 * A feed picture (card, cover, background): the Preview Pipeline's
 * `thumbnail` JPEG, so HEIC/HEVC show on every browser and the feed loads
 * less. A browser that can decode the original can also show it directly.
 * `still`: an animated picture stays on its first frame until the feed's player gives it a turn.
 */
export function MediaThumb({ objId, file, alt, className, style, loading, still = false }: {
  objId: ObjId
  file?: ndn.FileObjectJson
  alt?: string
  className?: string
  style?: CSSProperties
  loading?: 'lazy' | 'eager'
  still?: boolean
}) {
  const { t } = useI18n()
  const [failedUrl, setFailedUrl] = useState<string>()
  const [frozen, setFrozen] = useState<{ from: string; url: string | null }>()
  const transport = homeStationTransport()
  const source = useMemo(() => (transport ? fileSourceRef(objId, file, alt) : null), [transport, objId, file, alt])
  const thumb = usePreviewThumbnail(source, { width: THUMB_EDGE, height: THUMB_EDGE, prefer: 'pipeline' })
  const useOriginal = !source || (thumb.status === 'error' && detectRuntimeProfile().imageMediaTypes.includes(
    classifyMedia({ name: file?.name ?? alt, hints: file?.mime ? [file.mime] : [] }).mediaType,
  ))
  const src = useOriginal ? mediaUrl(objId, file, alt) : thumb.status === 'ready' ? thumb.thumbnail.url : undefined
  const via = useOriginal ? 'original' : thumb.status === 'ready' ? thumb.thumbnail.via : thumb.status
  const freeze = still && via !== 'pipeline' && via !== 'runtime-capture'
  const frozenUrl = freeze && frozen && frozen.from === src ? frozen.url : undefined
  useEffect(() => () => {
    if (frozenUrl) URL.revokeObjectURL(frozenUrl)
  }, [frozenUrl])
  if ((!src && thumb.status === 'error') || (src && src === failedUrl)) {
    const label = t('preview.error.unsupported')
    return (
      <span className={className} style={{ ...style, display: 'inline-grid', placeItems: 'center' }}
        role="img" aria-label={alt ? `${alt} (${label})` : label} title={label} data-thumb="error" data-object={objId}>
        <ImageOff aria-hidden size={20} />
      </span>
    )
  }
  if (!src) return <span className={className} style={style} aria-hidden data-thumb={via} data-object={objId} />
  if (frozenUrl) return <img src={frozenUrl} alt={alt ?? ''} className={className} style={style} data-thumb="still" data-object={objId} />
  return (
    <img
      src={src}
      alt={alt ?? ''}
      loading={loading}
      onError={() => setFailedUrl(src)}
      onLoad={freeze ? event => void stillFrame(event.currentTarget).then(url => setFrozen({ from: src, url })) : undefined}
      className={className}
      style={freeze && frozen?.from !== src ? { ...style, visibility: 'hidden' } : style}
      data-thumb={via}
      data-object={objId}
    />
  )
}
