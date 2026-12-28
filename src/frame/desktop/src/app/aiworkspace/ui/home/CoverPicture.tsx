/* A home card's cover (UI 框架 PRD §9.2, Q37): `ws.list` and `session.list_open` name the picture the Workspace's
 * managers chose in its settings (a public class: its courseware's). Once the card is near the screen (covers load
 * lazily, §9.3) it shows the Preview Pipeline's still of that picture for the card's box (Preview 用途档 TODO 第二期: a
 * 320 or 640 step, never the whole original), read through the asset route with the caller's own token; the Preview
 * client caches it for the page. Without one, while it loads, or when it cannot be loaded or drawn, the card keeps its
 * placeholder (an icon on a colour of its own). The cover dialog (ui/cover/) shows the current one the same way, at the
 * size of its own preview. */

import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import type { Transport } from '../../api/transport'
import type { HomeCover } from '../../api/types'
import { transportAssetReader } from '../media/previewGrant'
import { useAssetStill, useShownBox } from '../media/rendition'

/** The cover area of a card: the picture once loaded, else `children` (the placeholder). */
export function CoverPicture({ transport, cover, preview, className, style, children }: {
  transport: Transport
  cover: HomeCover | null | undefined
  preview?: string | null
  className: string
  style?: CSSProperties
  children: ReactNode
}) {
  const ref = useRef<HTMLSpanElement>(null)
  const key = cover ? `${cover.workspace_id}/${cover.object_id}` : null
  const [near, setNear] = useState<string | null>(null)
  const lazy = typeof IntersectionObserver !== 'undefined'
  useEffect(() => {
    const el = ref.current
    if (!key || near === key || !el || !lazy) return
    const observer = new IntersectionObserver((records) => {
      if (!records.some((r) => r.isIntersecting)) return
      observer.disconnect()
      setNear(key)
    }, { rootMargin: '200px' })
    observer.observe(el)
    return () => observer.disconnect()
  }, [key, near, lazy])
  const measured = useShownBox(ref)
  const reader = cover ? transportAssetReader(transport, cover.workspace_id) : null
  const still = useAssetStill(reader, cover ? { object_id: cover.object_id, media_type: cover.media_type } : null, 'cover', near === key || !lazy ? measured : null)
  const [broken, setBroken] = useState<string | null>(null)
  const source = preview ?? (still.status === 'ready' ? still.url : null)
  const url = broken === source ? null : source
  const state = url ? 'shown' : !key && !preview ? 'none' : source || still.status === 'error' ? 'failed' : 'loading'
  return (
    <span ref={ref} className={`${className}${state === 'shown' ? ' has-picture' : ''}`} style={style} aria-hidden="true" data-testid="aiws-home-cover" data-cover={state}>
      {url
        ? <img className="aiws-home-cover-picture" src={url} alt="" draggable={false} decoding="async" data-testid="aiws-home-cover-picture" onError={() => setBroken(url)} />
        : children}
    </span>
  )
}
