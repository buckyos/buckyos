import { ImageOff } from 'lucide-react'
import { useMemo, useState, type CSSProperties } from 'react'
import { classifyMedia, detectRuntimeProfile } from '../../components/preview/mediaTypes'
import { usePreviewThumbnail } from '../../components/preview/thumbnail'
import { useI18n } from '../../i18n/provider'
import { homeStationTransport } from './api/transport'
import { fileSourceRef, mediaUrl } from './media'
import type { ndn } from 'buckyos'
import type { ObjId } from './protocol/feed'

const THUMB_EDGE = 640

/**
 * A feed picture (card, cover, background): the Preview Pipeline's
 * `thumbnail` JPEG, so HEIC/HEVC show on every browser and the feed loads
 * less. A browser that can decode the original can also show it directly.
 */
export function MediaThumb({ objId, file, alt, className, style, loading }: {
  objId: ObjId
  file?: ndn.FileObjectJson
  alt?: string
  className?: string
  style?: CSSProperties
  loading?: 'lazy' | 'eager'
}) {
  const { t } = useI18n()
  const [failedUrl, setFailedUrl] = useState<string>()
  const transport = homeStationTransport()
  const source = useMemo(() => (transport ? fileSourceRef(objId, file, alt) : null), [transport, objId, file, alt])
  const thumb = usePreviewThumbnail(source, { width: THUMB_EDGE, height: THUMB_EDGE, prefer: 'pipeline' })
  const useOriginal = !source || (thumb.status === 'error' && detectRuntimeProfile().imageMediaTypes.includes(
    classifyMedia({ name: file?.name ?? alt, hints: file?.mime ? [file.mime] : [] }).mediaType,
  ))
  const src = useOriginal ? mediaUrl(objId, file, alt) : thumb.status === 'ready' ? thumb.thumbnail.url : undefined
  const via = useOriginal ? 'original' : thumb.status === 'ready' ? thumb.thumbnail.via : thumb.status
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
  return <img src={src} alt={alt ?? ''} loading={loading} onError={() => setFailedUrl(src)} className={className} style={style} data-thumb={via} data-object={objId} />
}
