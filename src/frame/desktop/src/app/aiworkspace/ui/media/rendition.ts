/* Renditions of Workspace assets (Preview 用途档 TODO 第二期): apart from the viewer (the preview dialog, playing in place
 * after a "play"), an asset shows as the Preview Pipeline's still at the size it is shown at, and a video that plays by
 * itself plays the inline rendition (≤720p MP4), never the original. The original stands in where the Pipeline cannot
 * help: a small picture or an SVG (kept sharp and transparent), a node without a Pipeline, a session that cannot hand the
 * asset over (`previewGranted`: a guest, offline). A print page shows its packaged files. */

import { useEffect, useLayoutEffect, useState, type RefObject } from 'react'
import { usePreviewInlineVideo, type PreviewInlineVideo } from '../../../../components/preview/inlineVideo'
import { usePreviewThumbnail, type PreviewThumbnailRequest } from '../../../../components/preview/thumbnail'
import { PreviewError } from '../../../../components/preview/types'
import { printAssetUrl } from '../../print/renderer/assets'
import type { AssetReader } from './previewGrant'
import { assetMediaType, mediaKindOf } from './kinds'
import { assetSourceOf, type AssetFacts } from './source'

/** A box in CSS px (the Pipeline picks the ladder step for it on this screen: 320 / 640 / 1280 / 2048). */
export interface ShownBox { width: number; height: number }

/** A stage, a presentation, a wallpaper-like full view: the largest step whatever the box measures. */
export const STAGE_BOX: ShownBox = { width: 2048, height: 2048 }

export type AssetStill =
  | { status: 'idle' }
  | { status: 'loading' }
  | { status: 'ready'; url: string; via: 'print' | 'direct' | 'pipeline' | 'runtime-capture' | 'service' }
  | { status: 'error'; error: PreviewError }

/**
 * The still of `asset` — a picture, or the poster object of a video or a PDF — for a `box` of CSS px. `box` null: not
 * yet (not measured, not near the screen), nothing is asked. An animated GIF gives its first frame (its inline
 * rendition plays it: `useAssetInline`). `allowOriginal: false`: never read the original (a video's frame drawn by this
 * browser from the whole file, for a small picture of a row): where it would stand in, the still is an error.
 */
export function useAssetStill(reader: AssetReader | null, asset: AssetFacts | null, name: string, box: ShownBox | null, options?: Pick<PreviewThumbnailRequest, 'allowOriginal'> & { serviceFirst?: boolean }): AssetStill & { retry: () => void } {
  const packaged = printAssetUrl(asset?.object_id)
  // a guest, a Limited account or an External DID has no content-store session of its own, and this browser cannot
  // decode every picture (HEIC): their stills are made by the file service through the Workspace (目录控件 TODO §3.3)
  const first = useStillsFirst(reader)
  const type = asset ? assetMediaType(asset.media_type, asset.file_name ?? name) : ''
  const undecodable = type.startsWith('image/') && mediaKindOf(type) === 'file'
  const wantService = Boolean(reader?.still && asset && !packaged && (undecodable || first === true || options?.serviceFirst))
  const service = useServiceStill(wantService ? reader : null, asset ? { objectId: asset.object_id } : null, box)
  const viaService = wantService && (service.status !== 'error' || options?.serviceFirst)
  const source = reader && asset && !packaged && !viaService && (first !== null || undecodable) ? assetSourceOf(reader, asset, name) : null
  const thumb = usePreviewThumbnail(box ? source : null, { ...(box ?? { width: 1, height: 1 }), ...options })
  if (packaged) return { status: 'ready', url: packaged, via: 'print', retry: thumb.retry }
  if (viaService) return { ...service, retry: thumb.retry }
  if (thumb.status === 'ready') return { status: 'ready', url: thumb.thumbnail.url, via: thumb.thumbnail.via, retry: thumb.retry }
  return thumb
}

/** The long sides of the service's stills (NFSP `repr`): the smallest that covers the box on this screen. */
const EDGES = [320, 640, 1280, 2048]
export const stillEdge = (box: ShownBox) => {
  const px = Math.max(box.width, box.height) * (window.devicePixelRatio || 1)
  return EDGES.find((edge) => edge >= px) ?? EDGES[EDGES.length - 1]
}

const firstAnswers = new WeakMap<AssetReader, Promise<boolean>>()
const firstKnown = new WeakMap<AssetReader, boolean>()

/** Whether `reader`'s stills come from the service first; null until known (asked once per reader). */
function useStillsFirst(reader: AssetReader | null): boolean | null {
  const [, setTick] = useState(0)
  const known = reader ? firstKnown.get(reader) : false
  useEffect(() => {
    if (!reader || firstKnown.has(reader)) return
    let answer = firstAnswers.get(reader)
    if (!answer) {
      answer = reader.stillsFirst ? reader.stillsFirst().catch(() => false) : Promise.resolve(false)
      firstAnswers.set(reader, answer)
      void answer.then((first) => firstKnown.set(reader, first))
    }
    let live = true
    void answer.then(() => { if (live) setTick((n) => n + 1) })
    return () => { live = false }
  }, [reader])
  return known ?? null
}

/** Stills the service made, as addresses kept for the page (a remounted row does not ask again). */
const serviceStills = new Map<string, Promise<string | null>>()

/** The service's still of an asset or of a mounted directory's file for `box` (nothing asked while it is null). */
export function useServiceStill(reader: AssetReader | null, target: { objectId: string } | { path: string } | null, box: ShownBox | null): AssetStill {
  const edge = box ? stillEdge(box) : null
  const id = target ? ('objectId' in target ? `o:${target.objectId}` : `p:${target.path}`) : ''
  const key = reader && target && edge ? `${reader.workspaceId}|${id}|${edge}` : ''
  const [state, setState] = useState<{ key: string; still: AssetStill }>({ key: '', still: { status: 'idle' } })
  useEffect(() => {
    if (!key || !reader?.still || !target || !edge) return
    let pending = serviceStills.get(key)
    if (!pending) {
      pending = reader.still(target, edge).then((blob) => (blob ? URL.createObjectURL(blob) : null), () => null)
      serviceStills.set(key, pending)
      void pending.then((url) => { if (url === null) serviceStills.delete(key) })
    }
    let live = true
    void pending.then((url) => {
      if (!live) return
      setState({ key, still: url ? { status: 'ready', url, via: 'service' } : { status: 'error', error: new PreviewError('UNSUPPORTED', 'No still for this file') } })
    })
    return () => { live = false }
    // the target is named by `key`
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, reader])
  if (!key) return { status: 'idle' }
  return state.key === key ? state.still : { status: 'loading' }
}

/**
 * The inline rendition of a video or an animated GIF asset, worked on while `wanted` (it plays by itself now). While it
 * is prepared (`processing`) or where there is none (`unavailable`), the caller keeps its still and plays nothing by
 * itself: a "play" opens the viewer, which plays the original.
 */
export function useAssetInline(reader: AssetReader | null, asset: AssetFacts | null, name: string, wanted: boolean): PreviewInlineVideo {
  const source = reader && asset && !printAssetUrl(asset.object_id) ? assetSourceOf(reader, asset, name) : null
  return usePreviewInlineVideo(source, wanted && source !== null)
}

/**
 * The layout size of `ref`'s element in CSS px (its own box: a zoomed canvas does not change it), followed as it is
 * resized; null until it has one. A change within the same ladder step asks for nothing new.
 */
export function useShownBox(ref: RefObject<HTMLElement | null>): ShownBox | null {
  const [box, setBox] = useState<ShownBox | null>(null)
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const measure = () => {
      const width = Math.round(element.offsetWidth)
      const height = Math.round(element.offsetHeight)
      if (width < 1 || height < 1) return
      setBox((current) => (current && current.width === width && current.height === height ? current : { width, height }))
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref])
  return box
}
