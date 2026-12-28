/* A picture of an asset in a place of its caller's size — a table cell, a projected node, an HTML Block's snapshot, a
 * sample's frame: the Preview Pipeline's still for the box it is shown in (Preview 用途档 TODO 第二期: a cell comes out at
 * the 320 step), cached and shared by the Preview client. The original stands in only where the Pipeline cannot help (a
 * small picture or an SVG, a node without a Pipeline). A video shows its frame with a film mark, never the whole file. */

import { useCallback, useRef } from 'react'
import { Film, Play } from 'lucide-react'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { sessionAssetReader } from '../media/previewGrant'
import { useAssetStill, useShownBox } from '../media/rendition'

export function AssetBlobImage({ objectId, mediaType, alt, fit = 'contain', name, size }: {
  objectId: string; mediaType: string; alt: string; fit?: 'contain' | 'cover'
  /** The file's name and size, when known: a small picture is its own still. */
  name?: string; size?: number
}) {
  const store = useStore()
  const { t } = useAiwsText()
  // the box is the caller's element this picture fills (its layout size)
  const host = useRef<HTMLElement | null>(null)
  const bind = useCallback((element: HTMLElement | null) => { if (element?.parentElement) host.current = element.parentElement }, [])
  const box = useShownBox(host)
  const video = mediaType.startsWith('video/')
  const still = useAssetStill(sessionAssetReader(store.session), { object_id: objectId, media_type: mediaType, file_name: name, size }, name || alt || objectId, box,
    // a video's frame drawn by this browser would read the whole file: without the Pipeline's, the film mark stays
    video ? { allowOriginal: false } : undefined)
  if (still.status === 'error' && !video) return <div ref={bind} className="aiws-error">{still.error.message}</div>
  if (still.status !== 'ready') {
    return still.status === 'error'
      ? <span ref={bind} className="aiws-blob-video is-empty" role="img" aria-label={alt} data-object-id={objectId}><Film size={20} aria-hidden="true" /></span>
      : <div ref={bind} className="aiws-muted">{t('aiworkspace.extension.loadingImage')}</div>
  }
  if (!video) return <img ref={bind} className="aiws-blob-image" src={still.url} alt={alt} style={{ objectFit: fit }} decoding="async" data-object-id={objectId} data-via={still.via} />
  return (
    <span ref={bind} className="aiws-blob-video" data-object-id={objectId}>
      <img className="aiws-blob-image" src={still.url} alt={alt} style={{ objectFit: fit }} decoding="async" data-via={still.via} />
      <span className="aiws-blob-video-mark" aria-hidden="true"><Play size={12} fill="currentColor" /></span>
    </span>
  )
}
