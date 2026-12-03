/* The picture a long read's cover template is drawn around (its first picture). This device's copy is drawn as it is
 * (the bytes are here already); a picture of the Zone is drawn from the Preview Pipeline's still, not its original: the
 * 1280 step for the template previews, decoded once and shared by every canvas that shows it, and the 2048 step for the
 * cover that is uploaded — that cover is 1200 × 900 and a picture fills it, so a 16:9 or portrait picture at 1280 would
 * be enlarged by a quarter or more, while 2048 fills it from any usual shape. */

import type { ndn } from 'buckyos'
import { ensurePreviewThumbnail } from '../../../components/preview/thumbnail'
import { fileSourceRef, stepBox } from '../media'
import type { ObjId } from '../protocol/feed'
import { loadPicture } from './draw'

export interface CoverPicture {
  /** This device's copy (a picture inserted here): wins over the object. */
  local?: string
  object?: ObjId
  file?: ndn.FileObjectJson
  name: string
}

type Picture = ImageBitmap | HTMLImageElement

const PREVIEW_EDGE = 1280
const EXPORT_EDGE = 2048

export function coverPictureKey(picture: CoverPicture): string {
  return picture.local ? `local:${picture.local}` : `object:${picture.object ?? ''}`
}

async function decode(picture: CoverPicture, edge: number): Promise<Picture | null> {
  if (picture.local) return loadPicture(picture.local)
  if (!picture.object) return null
  try {
    const still = await ensurePreviewThumbnail(fileSourceRef(picture.object, picture.file, picture.name), stepBox(edge))
    return await loadPicture(still.url)
  } catch {
    return null
  }
}

// By the picture value (the same one while the article's first picture is: `ArticleImages.coverPicture`), so a decoded
// picture goes with the composer that shows it.
const shown = new WeakMap<CoverPicture, Promise<Picture | null>>()

/** For the template previews: one decode per picture, whichever canvases draw it and however often they redraw. */
export function previewCoverPicture(picture: CoverPicture): Promise<Picture | null> {
  let pending = shown.get(picture)
  if (!pending) shown.set(picture, (pending = decode(picture, PREVIEW_EDGE)))
  return pending
}

/** For the cover that is uploaded. */
export function exportCoverPicture(picture: CoverPicture): Promise<Picture | null> {
  return decode(picture, EXPORT_EDGE)
}
