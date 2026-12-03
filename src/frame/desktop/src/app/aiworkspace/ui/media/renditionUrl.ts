/* Renditions of an asset as addresses, for a caller that is not a component (the HTML extension host API 7:
 * `aiws.mediaUrl(binding, member?, { purpose })`, `aiws.input(name).bytes({ purpose })`): the still for a box and the
 * inline rendition, asked of the Preview Pipeline as rendition.ts asks it. An address handed out lives as long as the
 * page (a blob URL of the Preview cache is copied: the cache may let its own go). */

import { ensureRuntimeProfile } from '../../../../components/preview/mediaTypes'
import { ensurePreviewProvider } from '../../../../components/preview/provider'
import { ensurePreviewThumbnail, pipelineSourceOf, wait } from '../../../../components/preview/thumbnail'
import type { PreviewWorkState } from '../../../../components/preview/types'
import { printAssetUrl } from '../../print/renderer/assets'
import { mediaKindOf, posterFacts } from './kinds'
import type { AssetReader } from './previewGrant'
import { assetSourceOf, type AssetFacts } from './source'
import type { ShownBox } from './rendition'

/** How long an inline rendition is waited for before the answer is "none now" (a transcode may take a minute). */
export const INLINE_WAIT_MS = 20_000
const POLL_MIN_MS = 500
const POLL_MAX_MS = 4_000

/** A file's facts with its stored poster (an AssetRef's payload; a directory member has none). */
export type StillFacts = AssetFacts & { poster?: string }

const kept = new Map<string, Promise<string | null>>()

/** An address that outlives the Preview cache's own blob URL. */
async function keep(url: string): Promise<string> {
  if (!url.startsWith('blob:')) return url
  return URL.createObjectURL(await (await fetch(url)).blob())
}

/**
 * The still of a file for a `box` of CSS px: a picture's own, a video's or a PDF's stored poster (what the canvas
 * shows), else the Pipeline's frame or first page. Null where there is none (no Pipeline for it, a failed conversion).
 * The original stands in for a small picture as in rendition.ts; a video's frame is never drawn from the whole file.
 */
export function assetStillUrl(reader: AssetReader, file: StillFacts, name: string, box: ShownBox): Promise<string | null> {
  const picture = mediaKindOf(file.media_type, file.file_name ?? name) === 'image'
  const poster = picture ? null : posterFacts(file.poster, name)
  const facts = poster ?? file
  const shown = poster?.file_name ?? name
  const key = `${reader.workspaceId}|${facts.object_id}|${Math.round(box.width)}x${Math.round(box.height)}`
  let pending = kept.get(key)
  if (!pending) {
    const packaged = printAssetUrl(facts.object_id)
    pending = packaged ? Promise.resolve(packaged)
      : ensurePreviewThumbnail(assetSourceOf(reader, facts, shown), { width: box.width, height: box.height, ...(picture || poster ? {} : { allowOriginal: false as const }) })
        .then((still) => keep(still.url), () => null)
    kept.set(key, pending)
    void pending.then((url) => { if (url === null) kept.delete(key) })
  }
  return pending
}

/**
 * The inline rendition of a video or an animated GIF (≤720p MP4), waited for up to `waitMs`; null while it is still
 * being prepared after that, or where there is none (not a video, no converter, offline). The work goes on at the node:
 * asking again later may find it ready.
 */
export async function assetInlineUrl(reader: AssetReader, file: AssetFacts, name: string, waitMs = INLINE_WAIT_MS): Promise<string | null> {
  if (printAssetUrl(file.object_id)) return null
  const controller = new AbortController()
  const timer = window.setTimeout(() => controller.abort(), waitMs)
  const signal = controller.signal
  try {
    const provider = await ensurePreviewProvider()
    const { known } = await pipelineSourceOf(provider, assetSourceOf(reader, file, name), signal)
    const runtime = await ensureRuntimeProfile()
    const ensured = await provider.ensurePreviewWork({
      source: known, mediaType: known.mediaTypeHints[0], runtimeProfile: { ...runtime, acceptTypes: ['video'] },
      targetProfile: { purpose: 'inline', viewport: { width: window.innerWidth, height: window.innerHeight, dpr: window.devicePixelRatio || 1 }, quality: 'balanced' },
      options: { signal },
    })
    if ('kind' in ensured) return null
    let state: PreviewWorkState = ensured
    let delay = 0
    while (state.state === 'processing') {
      delay = Math.min(Math.max(state.retryAfterMs ?? 1000, delay * 1.5, POLL_MIN_MS), POLL_MAX_MS)
      await wait(delay, signal)
      state = await provider.getPreviewWork(state.workKey, { signal })
    }
    if (state.state === 'failed' || state.result.resultType !== 'video') return null
    const { readRef } = state.result
    return readRef.kind === 'url' ? readRef.url : URL.createObjectURL(readRef.blob)
  } catch {
    return null
  } finally {
    window.clearTimeout(timer)
  }
}
