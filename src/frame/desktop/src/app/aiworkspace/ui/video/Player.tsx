/* eslint-disable react-refresh/only-export-components -- the address a video plays, with what plays it */
/* A stretch of an original, or a film, over the page: it plays from its first moment to its last and stops there. What
 * belongs to a moment (`pause`) shows only while it stands still. */

import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { RotateCcw, X } from 'lucide-react'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { AssetBlobImage } from '../extensions/AssetBlobImage'
import { useOverlayMounted } from '../shell/popover'
import { useWorkspaceRoot } from '../window'

/** The address a `<video>` plays: a new one whenever the old one ran out (it lives six hours) or was refused. */
export function useFilmUrl(objectId: string | null): { url: string | null; failed: boolean; renew: () => void } {
  const store = useStore()
  const [state, setState] = useState<{ id: string | null; url: string | null; failed: boolean }>({ id: null, url: null, failed: false })
  const [round, setRound] = useState(0)
  useEffect(() => {
    if (!objectId) return
    let alive = true
    void store.session.assetStreamUrl(objectId).then((url) => { if (alive) setState({ id: objectId, url, failed: !url }) })
    return () => { alive = false }
  }, [store, objectId, round])
  const current = state.id === objectId ? state : { url: null, failed: false }
  return { url: current.url, failed: current.failed, renew: useCallback(() => setRound((n) => n + 1), []) }
}

/** `at_ms`: where it stands to begin with (a page come back to). */
export interface Playing { objectId: string; title: string; from_ms?: number; to_ms?: number; at_ms?: number; photoType?: string }

export function Player({ of, onClose }: { of: Playing; onClose: () => void }) {
  const { t } = useAiwsText()
  const root = useWorkspaceRoot()
  const video = useRef<HTMLVideoElement>(null)
  const [ended, setEnded] = useState(false)
  useOverlayMounted()
  useMobileBackHandler(onClose)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); onClose() } }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [onClose])
  return createPortal(
    <div className="aiws-video-player" role="dialog" aria-modal="true" aria-label={of.title} data-testid="aiws-video-player">
      <header>
        <strong>{of.title}</strong>
        <button type="button" className="aiws-video-round" aria-label={t('aiworkspace.common.close')} data-testid="aiws-video-player-close" onClick={onClose}><X size={20} aria-hidden="true" /></button>
      </header>
      {of.photoType
        ? <div className="aiws-video-stage" data-testid="aiws-video-photo"><AssetBlobImage objectId={of.objectId} mediaType={of.photoType} alt={of.title} /></div>
        : <Stretch of={of} video={video} onEnd={setEnded} />}
      {ended && of.to_ms !== undefined && (
        <button type="button" className="aiws-video-again" onClick={() => { const v = video.current; if (v) { v.currentTime = (of.from_ms ?? 0) / 1000; setEnded(false); void v.play() } }}>
          <RotateCcw size={18} aria-hidden="true" />{t('aiworkspace.video.playAgain')}
        </button>
      )}
    </div>,
    root,
  )
}

/** The video itself, kept inside its stretch. */
export function Stretch({ of, video, onEnd, onTime, onPaused, children }: {
  of: Playing; video: React.RefObject<HTMLVideoElement | null>; onEnd?: (ended: boolean) => void; onTime?: (ms: number) => void; onPaused?: (paused: boolean) => void; children?: ReactNode
}) {
  const { t } = useAiwsText()
  const { url, failed, renew } = useFilmUrl(of.objectId)
  const from = (of.from_ms ?? 0) / 1000
  const to = of.to_ms === undefined ? null : of.to_ms / 1000
  const place = useRef<number | null>(of.at_ms === undefined ? null : of.at_ms / 1000)
  const retried = useRef(0)
  if (failed) return <p className="aiws-video-note" role="alert">{t('aiworkspace.video.cannotPlay')}</p>
  return (
    <div className="aiws-video-stage">
      {url ? (
        <video ref={video} src={url} controls playsInline autoPlay={to !== null} preload="metadata" data-testid="aiws-video-element"
          onLoadedMetadata={(e) => { e.currentTarget.currentTime = place.current ?? from }}
          onTimeUpdate={(e) => {
            const v = e.currentTarget
            place.current = v.currentTime
            onTime?.(v.currentTime * 1000)
            if (to !== null && v.currentTime >= to && !v.paused) { v.pause(); onEnd?.(true) }
          }}
          onSeeked={(e) => onTime?.(e.currentTarget.currentTime * 1000)}
          onPlay={(e) => { onPaused?.(false); onEnd?.(false); if (to !== null && e.currentTarget.currentTime >= to) e.currentTarget.currentTime = from }}
          onPause={(e) => { onTime?.(e.currentTarget.currentTime * 1000); onPaused?.(true) }}
          // an address that ran out is asked for again, at the place where it stood
          onError={() => { if (retried.current++ < 2) renew() }} />
      ) : <p className="aiws-video-note" role="status">{t('aiworkspace.video.loading')}</p>}
      {children}
    </div>
  )
}
