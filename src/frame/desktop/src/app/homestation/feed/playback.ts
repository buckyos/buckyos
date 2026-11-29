import { useEffect, useState, useSyncExternalStore, type RefObject } from 'react'
import type { ndn } from 'buckyos'
import { previewSourceResolverFor } from '../../../components/preview/hostSources'
import { fileSourceRef, HOMESTATION_FILE_SOURCE } from '../media'
import type { ObjId } from '../protocol/feed'

/**
 * The feed's one playback slot (F2): videos and animated pictures ask for it when they reach the middle
 * of the screen (phone) or the pointer (desktop); only the latest asker plays. An overlay (immersive
 * mode) suspends the cards while it is open.
 */
export interface Player {
  play: () => void
  pause: () => void
}

const askers: Player[] = []
let current: Player | null = null
let suspended = 0

function settle() {
  const next = suspended > 0 ? null : askers[askers.length - 1] ?? null
  if (next === current) return
  current?.pause()
  current = next
  next?.play()
}

function ask(player: Player) {
  const index = askers.indexOf(player)
  if (index >= 0) askers.splice(index, 1)
  askers.push(player)
  settle()
}

function leave(player: Player) {
  const index = askers.indexOf(player)
  if (index >= 0) askers.splice(index, 1)
  settle()
}

/** While mounted, no card plays (immersive mode has the screen). */
export function useSuspendFeedPlayback() {
  useEffect(() => {
    suspended += 1
    settle()
    return () => {
      suspended -= 1
      settle()
    }
  }, [])
}

/* Muted by default; the corner toggle holds for this session. */
const MUTED_KEY = 'hs.feed.muted'
let muted = (() => {
  try {
    return window.sessionStorage.getItem(MUTED_KEY) !== 'false'
  } catch {
    return true
  }
})()
const mutedListeners = new Set<() => void>()

export function setFeedMuted(value: boolean) {
  muted = value
  try {
    window.sessionStorage.setItem(MUTED_KEY, String(value))
  } catch {
    // the session keeps it in memory
  }
  for (const listener of mutedListeners) listener()
}

export function useFeedMuted(): boolean {
  return useSyncExternalStore(listener => {
    mutedListeners.add(listener)
    return () => mutedListeners.delete(listener)
  }, () => muted)
}

export function feedMuted() {
  return muted
}

/* Where a card's video was, so its detail (or immersive mode) goes on from there. */
const positions = new Map<ObjId, { time: number; playing: boolean }>()

export function rememberPosition(objId: ObjId, video: HTMLVideoElement) {
  if (video.currentTime > 0) positions.set(objId, { time: video.currentTime, playing: !video.paused })
}

/**
 * A player that just opened (detail, immersive) goes on from the card's position. It plays when
 * `autoplay` says so, else when the card was playing; a browser that refuses sound gets it muted.
 */
export function resumeVideo(objId: ObjId, video: HTMLVideoElement, options: { muted: boolean; autoplay?: boolean }) {
  const position = positions.get(objId)
  positions.delete(objId)
  const play = options.autoplay ?? !!position?.playing
  if (!position && !play) return
  const apply = () => {
    if (position) video.currentTime = position.time
    if (!play) return
    video.muted = options.muted
    void video.play().catch(() => {
      if (video.muted) return
      video.muted = true
      void video.play().catch(() => {})
    })
  }
  if (video.readyState >= 1) apply()
  else video.addEventListener('loadedmetadata', apply, { once: true })
}

function useMediaQuery(query: string) {
  return useSyncExternalStore(listener => {
    const list = window.matchMedia(query)
    list.addEventListener('change', listener)
    return () => list.removeEventListener('change', listener)
  }, () => window.matchMedia(query).matches)
}

export function useReducedMotion() {
  return useMediaQuery('(prefers-reduced-motion: reduce)')
}

/** A mouse that hovers: play on hover. Otherwise (touch) play in the middle of the screen. */
export function useHoverPlayback() {
  return useMediaQuery('(hover: hover) and (pointer: fine)')
}

/**
 * Whether it is `ref`'s turn to play. `enabled` covers the rules outside the slot: ready resources,
 * no reduced motion, a source that plays.
 */
export function usePlaybackTurn(ref: RefObject<HTMLElement | null>, enabled: boolean) {
  const hover = useHoverPlayback()
  const [turn, setTurn] = useState(false)
  useEffect(() => {
    const element = ref.current
    if (!element || !enabled) return
    const player: Player = { play: () => setTurn(true), pause: () => setTurn(false) }
    let cleanup: () => void
    if (hover) {
      const enter = (event: PointerEvent) => {
        if (event.pointerType === 'mouse') ask(player)
      }
      const exit = () => leave(player)
      element.addEventListener('pointerenter', enter)
      element.addEventListener('pointerleave', exit)
      cleanup = () => {
        element.removeEventListener('pointerenter', enter)
        element.removeEventListener('pointerleave', exit)
      }
    } else {
      const observer = new IntersectionObserver(entries => {
        for (const entry of entries) {
          if (entry.isIntersecting) ask(player)
          else leave(player)
        }
      }, { rootMargin: '-42% 0px -42% 0px' })
      observer.observe(element)
      cleanup = () => observer.disconnect()
    }
    return () => {
      cleanup()
      leave(player)
      setTurn(false)
    }
  }, [enabled, hover, ref])
  return enabled && turn
}

const ANIMATED_MIME = new Set(['image/gif', 'image/webp', 'image/apng'])

/** GIF, animated WebP and APNG play by the video rules (owner 11-29); a `.png` APNG is not detected. */
export function isAnimatedImage(file: ndn.FileObjectJson | undefined, alt?: string) {
  if (file?.mime && ANIMATED_MIME.has(file.mime)) return true
  return /\.(gif|webp|apng)$/i.test(file?.name ?? alt ?? '')
}

/** The original bytes of a file, read the way Preview reads them (bucket binding or content route). */
export function useOriginalUrl(objId: ObjId | undefined, file: ndn.FileObjectJson | undefined, name: string | undefined, wanted: boolean) {
  const [resolved, setResolved] = useState<{ objId: ObjId; url: string | null }>()
  const have = !!resolved && resolved.objId === objId
  useEffect(() => {
    if (!wanted || !objId || have) return
    const resolver = previewSourceResolverFor(HOMESTATION_FILE_SOURCE)
    if (!resolver) return
    const controller = new AbortController()
    let owned: string | undefined
    resolver.resolvePreviewSource(fileSourceRef(objId, file, name), { signal: controller.signal }).then(source => {
      if (controller.signal.aborted) return
      const ref = source.readRef
      if (ref.kind === 'blob') owned = URL.createObjectURL(ref.blob)
      setResolved({ objId, url: ref.kind === 'url' ? ref.url : owned ?? null })
    }, () => {
      if (!controller.signal.aborted) setResolved({ objId, url: null })
    })
    return () => controller.abort()
  }, [file, have, name, objId, wanted])
  useEffect(() => {
    const url = resolved?.url
    return () => {
      if (url?.startsWith('blob:')) URL.revokeObjectURL(url)
    }
  }, [resolved?.url])
  return resolved && have ? resolved.url : undefined
}
