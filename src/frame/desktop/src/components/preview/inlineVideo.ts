import { useCallback, useEffect, useRef, useSyncExternalStore } from 'react'
import { ensureRuntimeProfile } from './mediaTypes'
import { ensurePreviewProvider } from './provider'
import { refIdentity } from './session'
import { pipelineSourceOf, wait } from './thumbnail'
import { isAbortError, type ContentRef, type PreviewUnsupportedReason, type PreviewWorkState } from './types'

/**
 * The `inline` rendition of a video or an animated GIF: a small MP4 (nfs_server `inline-video`: ≤720p, ≤30 fps,
 * ~1.5 Mbps, sound kept) to play muted in a feed, a canvas or a bubble. Never the original: while it is prepared
 * (`processing`) the caller keeps its still, and where there is none (`unavailable`) nothing plays by itself.
 */
export type PreviewInlineVideo =
  | { status: 'idle' }
  | { status: 'processing' }
  | { status: 'ready'; url: string; width?: number; height?: number }
  | { status: 'unavailable'; reason: PreviewUnsupportedReason | 'failed' }

const IDLE: PreviewInlineVideo = { status: 'idle' }
const PROCESSING: PreviewInlineVideo = { status: 'processing' }
const POLL_MIN_MS = 500
const POLL_MAX_MS = 8_000
const READY_KEPT = 48

interface Entry {
  state: PreviewInlineVideo
  listeners: Set<() => void>
  /** Consumers that want it now: work goes on while there is one. */
  wanted: number
  controller: AbortController | null
  ownedUrl?: string
}

const entries = new Map<string, Entry>()

function entryOf(key: string): Entry {
  let entry = entries.get(key)
  if (!entry) {
    entry = { state: IDLE, listeners: new Set(), wanted: 0, controller: null }
    entries.set(key, entry)
  }
  return entry
}

function set(entry: Entry, state: PreviewInlineVideo) {
  entry.state = state
  for (const listener of entry.listeners) listener()
}

function trim() {
  let ready = 0
  for (const [key, entry] of [...entries].reverse()) {
    if (entry.listeners.size > 0 || entry.wanted > 0) continue
    if (entry.state.status === 'ready' && ++ready <= READY_KEPT) continue
    entries.delete(key)
    if (entry.ownedUrl) URL.revokeObjectURL(entry.ownedUrl)
  }
}

async function run(entry: Entry, source: ContentRef, signal: AbortSignal) {
  const provider = await ensurePreviewProvider()
  const { known } = await pipelineSourceOf(provider, source, signal)
  const runtime = await ensureRuntimeProfile()
  signal.throwIfAborted()
  const ensured = await provider.ensurePreviewWork({
    source: known,
    mediaType: known.mediaTypeHints[0],
    runtimeProfile: { ...runtime, acceptTypes: ['video'] },
    targetProfile: { purpose: 'inline', viewport: { width: window.innerWidth, height: window.innerHeight, dpr: window.devicePixelRatio || 1 }, quality: 'balanced' },
    options: { signal },
  })
  if ('kind' in ensured) return set(entry, { status: 'unavailable', reason: ensured.reason })
  let state: PreviewWorkState = ensured
  let delay = 0
  // A transcode can take a minute: ask again, less often, for as long as someone waits.
  while (state.state === 'processing') {
    if (entry.state.status !== 'processing') set(entry, PROCESSING)
    delay = Math.min(Math.max(state.retryAfterMs ?? 1000, delay * 1.5, POLL_MIN_MS), POLL_MAX_MS)
    await wait(delay, signal)
    state = await provider.getPreviewWork(state.workKey, { signal })
  }
  if (state.state === 'failed' || state.result.resultType !== 'video') return set(entry, { status: 'unavailable', reason: 'failed' })
  const { readRef, width, height } = state.result
  let url: string
  if (readRef.kind === 'url') {
    url = readRef.url
  } else {
    url = URL.createObjectURL(readRef.blob)
    entry.ownedUrl = url
  }
  set(entry, { status: 'ready', url, width, height })
}

function want(key: string, source: ContentRef): () => void {
  const entry = entryOf(key)
  entry.wanted += 1
  if (entry.state.status === 'idle' && !entry.controller) {
    const controller = new AbortController()
    entry.controller = controller
    run(entry, source, controller.signal).catch((error: unknown) => {
      if (!controller.signal.aborted && !isAbortError(error)) set(entry, { status: 'unavailable', reason: 'failed' })
    }).finally(() => {
      if (entry.controller === controller) entry.controller = null
    })
  }
  return () => {
    entry.wanted -= 1
    if (entry.wanted > 0) return
    entry.controller?.abort()
    entry.controller = null
    // Work stopped half-way, or a failure, is asked again when someone wants it next.
    const { state } = entry
    if (state.status === 'processing' || (state.status === 'unavailable' && state.reason === 'failed')) set(entry, IDLE)
    trim()
  }
}

/**
 * The inline rendition of `source`, shared per source. Work runs while `wanted` (a card's playback turn, a bubble's
 * autoplay) and the component is mounted; a ready rendition stays available after that.
 */
export function usePreviewInlineVideo(source: ContentRef | null, wanted: boolean): PreviewInlineVideo {
  const key = source ? refIdentity(source) : null
  const latest = useRef(source)
  useEffect(() => {
    latest.current = source
  })
  const subscribe = useCallback((listener: () => void) => {
    if (!key) return () => {}
    const entry = entryOf(key)
    entry.listeners.add(listener)
    return () => {
      entry.listeners.delete(listener)
      trim()
    }
  }, [key])
  const state = useSyncExternalStore(subscribe, () => (key ? entries.get(key)?.state ?? IDLE : IDLE))
  useEffect(() => {
    const current = latest.current
    if (!key || !wanted || !current) return
    return want(key, current)
  }, [key, wanted])
  return state
}
