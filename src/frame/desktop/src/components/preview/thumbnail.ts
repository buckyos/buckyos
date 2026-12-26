import { useCallback, useEffect, useRef, useState } from 'react'
import { previewSourceResolverFor } from './hostSources'
import { readAll, readProbe } from './io'
import { classifyMedia, decideDirect, ensureRuntimeProfile, thumbnailEdge, type MediaClassification } from './mediaTypes'
import { ensurePreviewProvider } from './provider'
import { refIdentity } from './session'
import {
  PreviewError,
  type ContentRef,
  type PreviewPipelineSource,
  type PreviewProvider,
  type PreviewReadRef,
  type PreviewRendererType,
  type PreviewResult,
  type PreviewUnsupportedReason,
  type PreviewWorkState,
  type ResolvedPreviewSource,
} from './types'

/**
 * A still for a picture shown in a `width` × `height` CSS-px box: the Pipeline's `thumbnail` at the ladder edge for
 * that box on this screen (`thumbnailEdge`). The original stands in for SVG, for bytes already in memory and for a
 * raster original of at most 256 KiB that is not a GIF — and whenever the node has no Pipeline for the content
 * (`no-pipeline` / `not-content`) and this browser decodes it. A conversion that failed is an error, not the original.
 */
export interface PreviewThumbnailRequest {
  width: number
  height: number
  /**
   * `pipeline`: the derived still also for a small original (Files lists). `original`: the original whenever this
   * browser decodes it (no conversion).
   */
  prefer?: 'pipeline' | 'original'
  /**
   * `false`: never read the original. Where it would stand in, the request fails with `UNSUPPORTED` and detail
   * `ORIGINAL_STANDS_IN` (`originalStandsIn`), so a host that reads it its own way does so.
   */
  allowOriginal?: false
}

/** Raster originals up to this size are their own thumbnail: no conversion, and transparency kept. */
export const SMALL_ORIGINAL_BYTES = 256 * 1024
export const ORIGINAL_STANDS_IN = 'original'

/** The request was told not to read the original, and the original is what would stand in. */
export function originalStandsIn(error: unknown): boolean {
  return error instanceof PreviewError && error.code === 'UNSUPPORTED' && error.detail === ORIGINAL_STANDS_IN
}

/** Unsupported answers that mean the node cannot convert this content at all: the original may stand in. */
const NO_PIPELINE_REASONS = new Set<PreviewUnsupportedReason>(['no-pipeline', 'not-content'])

export interface PreviewThumbnail {
  url: string
  mediaType: string
  contentRenderer: PreviewRendererType | null
  contentMediaType: string
  via: 'direct' | 'pipeline' | 'runtime-capture'
  width?: number
  height?: number
  durationSeconds?: number
}

const PROBE_BYTES = 512
const PIPELINE_TIMEOUT_MS = 60_000
const PIPELINE_ENSURE_TIMEOUT_MS = 8_000
const CAPTURE_TIMEOUT_MS = 20_000
const CAPTURE_CONCURRENCY = 2
const CACHE_MAX = 96
const DIAGRAM_THUMBNAIL_MAX_BYTES = 8 * 1024 * 1024

interface CacheEntry {
  promise: Promise<PreviewThumbnail>
  controller: AbortController
  consumers: number
  settled: boolean
  ownedUrl?: string
}

const cache = new Map<string, CacheEntry>()

function evict(key: string) {
  const entry = cache.get(key)
  if (!entry) return
  cache.delete(key)
  if (!entry.settled) entry.controller.abort()
  if (entry.ownedUrl) URL.revokeObjectURL(entry.ownedUrl)
}

function trimCache() {
  for (const [key, entry] of cache) {
    if (cache.size <= CACHE_MAX) return
    if (entry.consumers === 0) evict(key)
  }
}

function viewportOf(request: PreviewThumbnailRequest) {
  const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
  return { width: Math.max(1, Math.round(request.width)), height: Math.max(1, Math.round(request.height)), dpr }
}

/** Shared per source, ladder edge and policy. */
export function previewThumbnailKey(source: ContentRef, request: PreviewThumbnailRequest): string {
  const policy = `${request.prefer ? `|${request.prefer}` : ''}${request.allowOriginal === false ? '|no-original' : ''}`
  return `${refIdentity(source)}|${thumbnailEdge(viewportOf(request))}${policy}`
}

/**
 * A source for Pipeline work without reading its bytes when its host can describe it (a resolve may download the
 * whole original); `resolve` reads it, once, for the cases where the original itself is needed.
 */
export async function pipelineSourceOf(
  provider: PreviewProvider,
  source: ContentRef,
  signal: AbortSignal,
): Promise<{ known: PreviewPipelineSource; resolved: ResolvedPreviewSource | null; resolve: () => Promise<ResolvedPreviewSource> }> {
  let pending: Promise<ResolvedPreviewSource> | null = null
  const resolve = () => (pending ??= provider.resolvePreviewSource(source, { signal }))
  const describe = previewSourceResolverFor(source.kind)?.describePreviewSource
  if (describe) return { known: await describe(source, { signal }), resolved: null, resolve }
  const resolved = await resolve()
  return { known: resolved, resolved, resolve }
}

export function ensurePreviewThumbnail(
  source: ContentRef,
  request: PreviewThumbnailRequest,
  signal?: AbortSignal,
): Promise<PreviewThumbnail> {
  const key = previewThumbnailKey(source, request)
  let entry = cache.get(key)
  if (!entry) {
    const controller = new AbortController()
    const created: CacheEntry = { controller, consumers: 0, settled: false, promise: Promise.resolve(null as never) }
    created.promise = buildThumbnail(source, request, controller.signal, (url) => {
      created.ownedUrl = url
    }).then(
      (thumbnail) => {
        created.settled = true
        return thumbnail
      },
      (err: unknown) => {
        created.settled = true
        if (cache.get(key) === created) cache.delete(key)
        if (created.ownedUrl) URL.revokeObjectURL(created.ownedUrl)
        throw err
      },
    )
    cache.set(key, created)
    trimCache()
    entry = created
  } else {
    cache.delete(key)
    cache.set(key, entry)
  }
  const joined = entry
  joined.consumers += 1
  let released = false
  const release = () => {
    if (released) return
    released = true
    joined.consumers -= 1
    if (joined.consumers === 0 && !joined.settled && cache.get(key) === joined) evict(key)
  }
  if (signal?.aborted) {
    release()
    return Promise.reject(new PreviewError('CANCELLED', 'Cancelled'))
  }
  return new Promise<PreviewThumbnail>((resolve, reject) => {
    const onAbort = () => {
      release()
      reject(new PreviewError('CANCELLED', 'Cancelled'))
    }
    signal?.addEventListener('abort', onAbort, { once: true })
    joined.promise.then(
      (thumbnail) => {
        signal?.removeEventListener('abort', onAbort)
        release()
        resolve(thumbnail)
      },
      (err: unknown) => {
        signal?.removeEventListener('abort', onAbort)
        release()
        reject(err)
      },
    )
  })
}

function throwIfAborted(signal: AbortSignal) {
  if (signal.aborted) throw new PreviewError('CANCELLED', 'Cancelled')
}

function urlOf(readRef: PreviewReadRef, own: (url: string) => void): string {
  if (readRef.kind === 'url') return readRef.url
  const url = URL.createObjectURL(readRef.blob)
  own(url)
  return url
}

function originalPreferred(
  request: PreviewThumbnailRequest,
  renderer: PreviewRendererType | null,
  mediaType: string,
  size: number | undefined,
  resolved: ResolvedPreviewSource | null,
): boolean {
  if (renderer === 'svg' || request.prefer === 'original') return true
  if (request.prefer === 'pipeline') return false
  if (resolved?.readRef.kind === 'blob') return true
  return size !== undefined && size <= SMALL_ORIGINAL_BYTES && mediaType !== 'image/gif'
}

async function buildThumbnail(
  source: ContentRef,
  request: PreviewThumbnailRequest,
  signal: AbortSignal,
  own: (url: string) => void,
): Promise<PreviewThumbnail> {
  const provider = await ensurePreviewProvider()
  const { known, resolved: atHand, resolve } = await pipelineSourceOf(provider, source, signal)
  throwIfAborted(signal)
  let size = known.size

  let probeBytes: Uint8Array | null = null
  let contentType: string | null = null
  if (atHand) {
    try {
      const probe = await readProbe(atHand.readRef, PROBE_BYTES, signal)
      probeBytes = probe.bytes
      contentType = probe.contentType
      if (size === undefined && probe.totalLength !== null) size = probe.totalLength
    } catch (err) {
      if (err instanceof PreviewError && (err.code === 'PERMISSION_DENIED' || err.code === 'NOT_FOUND' || err.code === 'CANCELLED')) throw err
    }
    throwIfAborted(signal)
  }
  const classification = classifyMedia({
    name: known.displayName,
    hints: known.mediaTypeHints,
    contentType,
    magic: probeBytes,
    objectType: known.objectType,
  })
  const runtime = await ensureRuntimeProfile()
  const direct = decideDirect(classification, size, runtime)
  const renderer = classification.rendererType
  const decodable = direct.ok && (renderer === 'image' || renderer === 'svg')
  const reading = async () => {
    if (request.allowOriginal === false) {
      throw new PreviewError('UNSUPPORTED', 'The original stands in for this thumbnail', { detail: ORIGINAL_STANDS_IN })
    }
    const resolved = await resolve()
    throwIfAborted(signal)
    return resolved
  }
  const original = async (): Promise<PreviewThumbnail> => ({
    url: urlOf((await reading()).readRef, own),
    mediaType: classification.mediaType,
    contentRenderer: renderer,
    contentMediaType: classification.mediaType,
    via: 'direct',
  })

  if (decodable && originalPreferred(request, renderer, classification.mediaType, size, atHand)) return original()

  if (renderer === 'diagram' && direct.ok) {
    if (size !== undefined && size > DIAGRAM_THUMBNAIL_MAX_BYTES) {
      throw new PreviewError('UNSUPPORTED', 'The diagram is too large for a thumbnail', { detail: contentLabel(classification) })
    }
    const resolved = await reading()
    const drawn = await runCapture(() => drawDiagramPage(resolved.readRef, request, signal, own), signal)
    return { ...drawn, contentRenderer: renderer, contentMediaType: classification.mediaType, via: 'runtime-capture' }
  }

  let answer: Awaited<ReturnType<typeof pipelineThumbnail>>
  try {
    answer = await pipelineThumbnail(known, classification.mediaType, request, signal)
  } catch (err) {
    if (signal.aborted) throw new PreviewError('CANCELLED', 'Cancelled')
    throw err instanceof PreviewError ? err : new PreviewError('PIPELINE_FAILED', err instanceof Error ? err.message : String(err))
  }
  if ('result' in answer) {
    const result = answer.result
    return {
      url: urlOf(result.readRef, own),
      mediaType: result.mediaType,
      contentRenderer: renderer,
      contentMediaType: classification.mediaType,
      via: 'pipeline',
      width: result.width,
      height: result.height,
      durationSeconds: result.durationSeconds,
    }
  }

  // Only a node without a Pipeline for this content falls back on the original.
  if (NO_PIPELINE_REASONS.has(answer.reason)) {
    if (decodable) return original()
    if (renderer === 'video' && direct.ok) {
      const resolved = await reading()
      const frame = await runCapture(() => captureVideoFrame(resolved.readRef, request, signal, own), signal)
      return { ...frame, contentRenderer: renderer, contentMediaType: classification.mediaType, via: 'runtime-capture' }
    }
  }
  throw new PreviewError('UNSUPPORTED', answer.detail ?? 'No thumbnail is available for this content', { detail: contentLabel(classification) })
}

function contentLabel(classification: MediaClassification): string {
  return classification.extension ? `${classification.extension} · ${classification.mediaType}` : classification.mediaType
}

async function pipelineThumbnail(
  source: PreviewPipelineSource,
  mediaType: string,
  request: PreviewThumbnailRequest,
  signal: AbortSignal,
): Promise<{ result: PreviewResult } | { reason: PreviewUnsupportedReason; detail?: string }> {
  const provider = await ensurePreviewProvider()
  const runtime = await ensureRuntimeProfile()
  const ensured = await withTimeout(provider.ensurePreviewWork({
    source,
    mediaType,
    runtimeProfile: { ...runtime, acceptTypes: ['image'] },
    targetProfile: { purpose: 'thumbnail', viewport: viewportOf(request), quality: 'fast' },
    options: { signal },
  }), PIPELINE_ENSURE_TIMEOUT_MS)
  if (!ensured) throw new PreviewError('TIMEOUT', 'The content server did not answer in time')
  if ('kind' in ensured) return { reason: ensured.reason, detail: ensured.detail }
  let state: PreviewWorkState = ensured
  const startedAt = Date.now()
  while (state.state === 'processing') {
    if (Date.now() - startedAt > PIPELINE_TIMEOUT_MS) throw new PreviewError('TIMEOUT', 'Preparing the thumbnail took too long')
    await wait(Math.min(Math.max(state.retryAfterMs ?? 800, 150), 3000), signal)
    state = await provider.getPreviewWork(state.workKey, { signal })
  }
  if (state.state === 'failed') {
    throw new PreviewError('PIPELINE_FAILED', state.error.message, { retryable: state.error.retryable, detail: state.error.code })
  }
  const result = state.result
  if (result.resultType !== 'image' && result.resultType !== 'svg') throw new PreviewError('PIPELINE_FAILED', 'The thumbnail is not a picture')
  return { result }
}

function withTimeout<T>(pending: Promise<T>, ms: number): Promise<T | null> {
  let timer = 0
  const timeout = new Promise<null>((resolve) => {
    timer = window.setTimeout(() => resolve(null), ms)
  })
  return Promise.race([pending, timeout]).finally(() => window.clearTimeout(timer))
}

export function wait(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = window.setTimeout(() => {
      signal.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    const onAbort = () => {
      window.clearTimeout(timer)
      reject(new PreviewError('CANCELLED', 'Cancelled'))
    }
    signal.addEventListener('abort', onAbort, { once: true })
  })
}

let activeCaptures = 0
const captureQueue: Array<() => void> = []

async function runCapture<T>(task: () => Promise<T>, signal: AbortSignal): Promise<T> {
  if (activeCaptures >= CAPTURE_CONCURRENCY) {
    await new Promise<void>((resolve) => captureQueue.push(resolve))
  }
  activeCaptures += 1
  try {
    throwIfAborted(signal)
    return await task()
  } finally {
    activeCaptures -= 1
    captureQueue.shift()?.()
  }
}

function mediaEvent(video: HTMLVideoElement, event: 'loadedmetadata' | 'loadeddata' | 'seeked', signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const cleanup = () => {
      window.clearTimeout(timer)
      video.removeEventListener(event, onEvent)
      video.removeEventListener('error', onError)
      signal.removeEventListener('abort', onAbort)
    }
    const onEvent = () => {
      cleanup()
      resolve()
    }
    const onError = () => {
      cleanup()
      reject(new PreviewError('UNSUPPORTED', 'This browser could not decode the video'))
    }
    const onAbort = () => {
      cleanup()
      reject(new PreviewError('CANCELLED', 'Cancelled'))
    }
    const timer = window.setTimeout(() => {
      cleanup()
      reject(new PreviewError('TIMEOUT', 'The video did not load in time'))
    }, CAPTURE_TIMEOUT_MS)
    video.addEventListener(event, onEvent, { once: true })
    video.addEventListener('error', onError, { once: true })
    signal.addEventListener('abort', onAbort, { once: true })
  })
}

async function captureVideoFrame(
  readRef: PreviewReadRef,
  request: PreviewThumbnailRequest,
  signal: AbortSignal,
  own: (url: string) => void,
): Promise<Omit<PreviewThumbnail, 'contentRenderer' | 'contentMediaType' | 'via'>> {
  const temporaryUrl = readRef.kind === 'blob' ? URL.createObjectURL(readRef.blob) : null
  const video = document.createElement('video')
  video.muted = true
  video.playsInline = true
  video.preload = 'auto'
  try {
    const metadata = mediaEvent(video, 'loadedmetadata', signal)
    video.src = temporaryUrl ?? (readRef.kind === 'url' ? readRef.url : '')
    await metadata
    const duration = Number.isFinite(video.duration) ? video.duration : undefined
    const at = duration !== undefined ? Math.min(1, duration * 0.1) : 0
    if (at > 0) {
      const seeked = mediaEvent(video, 'seeked', signal)
      video.currentTime = at
      await seeked
    } else if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA) {
      await mediaEvent(video, 'loadeddata', signal)
    }
    const sourceWidth = video.videoWidth
    const sourceHeight = video.videoHeight
    if (!sourceWidth || !sourceHeight) throw new PreviewError('UNSUPPORTED', 'The media has no video track')
    const box = thumbnailEdge(viewportOf(request))
    const scale = Math.min(1, box / Math.max(sourceWidth, sourceHeight))
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(sourceWidth * scale))
    canvas.height = Math.max(1, Math.round(sourceHeight * scale))
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new PreviewError('INTERNAL', 'Canvas unavailable')
    ctx.drawImage(video, 0, 0, canvas.width, canvas.height)
    let blob: Blob | null
    try {
      blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.82))
    } catch {
      // A cross-origin video without CORS taints the canvas.
      throw new PreviewError('PERMISSION_DENIED', 'The video frame cannot be read')
    }
    if (!blob) throw new PreviewError('INTERNAL', 'The frame could not be encoded')
    throwIfAborted(signal)
    const url = URL.createObjectURL(blob)
    own(url)
    return { url, mediaType: 'image/jpeg', width: sourceWidth, height: sourceHeight, durationSeconds: duration }
  } finally {
    video.removeAttribute('src')
    video.load()
    if (temporaryUrl) URL.revokeObjectURL(temporaryUrl)
  }
}

async function drawDiagramPage(
  readRef: PreviewReadRef,
  request: PreviewThumbnailRequest,
  signal: AbortSignal,
  own: (url: string) => void,
): Promise<Omit<PreviewThumbnail, 'contentRenderer' | 'contentMediaType' | 'via'>> {
  const blob = await readAll(readRef, DIAGRAM_THUMBNAIL_MAX_BYTES, signal)
  const bytes = new Uint8Array(await blob.arrayBuffer())
  throwIfAborted(signal)
  const { openDiagram, renderDiagramPage } = await import('./drawioSvg')
  const page = await openDiagram(bytes).then(
    (file) => file.pages[0],
    () => undefined,
  )
  if (!page) throw new PreviewError('UNSUPPORTED', 'The file has no draw.io page')
  const rendered = await renderDiagramPage(page, { aspect: request.width > 0 && request.height > 0 ? request.width / request.height : undefined })
  throwIfAborted(signal)
  const url = URL.createObjectURL(new Blob([rendered.svg], { type: 'image/svg+xml' }))
  own(url)
  return { url, mediaType: 'image/svg+xml' }
}

export type PreviewThumbnailState =
  | { status: 'idle' }
  | { status: 'loading' }
  | { status: 'ready'; thumbnail: PreviewThumbnail }
  | { status: 'error'; error: PreviewError }

function asPreviewError(err: unknown): PreviewError {
  if (err instanceof PreviewError) return err
  return new PreviewError('INTERNAL', err instanceof Error ? err.message : String(err))
}

export function usePreviewThumbnail(
  source: ContentRef | null,
  request: PreviewThumbnailRequest,
): PreviewThumbnailState & { retry: () => void } {
  const [attempt, setAttempt] = useState(0)
  const key = source ? `${previewThumbnailKey(source, request)}#${attempt}` : null
  const [entry, setEntry] = useState<{ key: string; state: PreviewThumbnailState } | null>(null)
  const latest = useRef({ source, request })
  useEffect(() => {
    latest.current = { source, request }
  })
  useEffect(() => {
    const current = latest.current.source
    if (!key || !current) return
    const controller = new AbortController()
    ensurePreviewThumbnail(current, latest.current.request, controller.signal).then(
      (thumbnail) => setEntry({ key, state: { status: 'ready', thumbnail } }),
      (err: unknown) => {
        if (!controller.signal.aborted) setEntry({ key, state: { status: 'error', error: asPreviewError(err) } })
      },
    )
    return () => controller.abort()
  }, [key])
  const state: PreviewThumbnailState = !key ? { status: 'idle' } : entry?.key === key ? entry.state : { status: 'loading' }
  const retry = useCallback(() => setAttempt((value) => value + 1), [])
  return { ...state, retry }
}
