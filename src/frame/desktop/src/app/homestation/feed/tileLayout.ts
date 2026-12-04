import type { CardView, FeedItemView, ResolvedMedia } from '../datamodel/types'

/*
 * A tile of the picture reading mode (F6, Pinterest / Xiaohongshu): a cover cropped to 3:4…4:3, two lines
 * of title or first sentence, who posted it and its likes. A text post is a text card on a tint of the
 * publisher's colour, 1:1 for a line and 3:4 for a paragraph. Sizes come from the objects (cyfile
 * width / height) so the layout is fixed before any picture loads.
 */

const MIN_RATIO = 3 / 4
const MAX_RATIO = 4 / 3
const BODY_PAD = 8
const TITLE_HEIGHT = 40
const META_HEIGHT = 28
export const TEXT_PAD = 14
export const TEXT_LINE = 24

export type TileCover =
  | { kind: 'image'; part: ResolvedMedia; ratio: number }
  | { kind: 'video'; item: FeedItemView; ratio: number }
  | { kind: 'article'; title: string; ratio: number }
  | { kind: 'link'; url?: string; title?: string; ratio: number }
  | { kind: 'audio'; durationMs?: number; ratio: number }
  | { kind: 'files'; items: ResolvedMedia[]; ratio: number }
  | { kind: 'text'; text: string; ratio: number }
  | { kind: 'withdrawn'; ratio: number }

const clampRatio = (width?: number, height?: number, fallback = 4 / 5) => Math.min(Math.max(width && height ? width / height : fallback, MIN_RATIO), MAX_RATIO)
const ratioOf = (part: ResolvedMedia | undefined, fallback?: number) => clampRatio(part?.file?.width, part?.file?.height, fallback)

function firstSentence(text: string | undefined) {
  if (!text) return undefined
  const line = text.trim().split('\n')[0]
  return (line.match(/^.+?[.!?。！？…](?=\s|$)/u)?.[0] ?? line).trim() || undefined
}

/** What a tile shows: a repost or quote shows the post it wraps. */
export function visualOf(item: FeedItemView) {
  const type = item.object.comment_type
  const inner = item.embedded?.visibility === 'visible' ? item.embedded.item : undefined
  return (type === 'repost' || type === 'quote') && inner ? inner : item
}

export function coverOf(view: CardView): TileCover {
  const { item } = view
  if (item.entry?.state === 'withdrawn') return { kind: 'withdrawn', ratio: 1 }
  const visual = visualOf(item)
  const content = visual.object.content
  switch (visual.contentType) {
    case 'image':
      return visual.media[0] ? { kind: 'image', part: visual.media[0], ratio: ratioOf(visual.media[0]) } : textCover(visual)
    case 'video':
      return { kind: 'video', item: visual, ratio: clampRatio(visual.wrappedFile?.width, visual.wrappedFile?.height, 16 / 9) }
    case 'article':
      return visual.cover ? { kind: 'image', part: visual.cover, ratio: ratioOf(visual.cover, 4 / 3) } : { kind: 'article', title: content?.title ?? '', ratio: MIN_RATIO }
    case 'link':
    case 'product': {
      const picture = visual.cover ?? visual.media[0]
      return picture ? { kind: 'image', part: picture, ratio: ratioOf(picture, 4 / 3) } : { kind: 'link', url: visual.object.link, title: content?.title, ratio: 1 }
    }
    case 'audio':
      return { kind: 'audio', durationMs: visual.media[0]?.file?.duration_ms, ratio: MAX_RATIO }
    case 'files':
      return { kind: 'files', items: visual.media, ratio: 1 }
    default:
      return visual.cover ? { kind: 'image', part: visual.cover, ratio: ratioOf(visual.cover, 4 / 3) } : textCover(visual)
  }
}

function textCover(item: FeedItemView): TileCover {
  const content = item.object.content
  const text = content?.text ?? content?.summary ?? content?.title ?? ''
  return { kind: 'text', text, ratio: 1 - (1 - MIN_RATIO) * Math.min(1, text.length / 140) }
}

export function titleOf(view: CardView, cover: TileCover) {
  if (cover.kind === 'text' || cover.kind === 'withdrawn' || cover.kind === 'article') return undefined
  const own = view.item.object.comment_type === 'quote' ? view.item.object.content?.text : undefined
  const content = visualOf(view.item).object.content
  return firstSentence(own) ?? content?.title ?? firstSentence(content?.text) ?? content?.summary
}

/** The tile's height at `width` before it renders (the masonry places tiles by it). */
export function tileHeight(view: CardView | null, width: number) {
  if (!view) return width + META_HEIGHT + BODY_PAD * 2
  const cover = coverOf(view)
  return Math.round(width / cover.ratio) + BODY_PAD * 2 + (titleOf(view, cover) ? TITLE_HEIGHT : 0) + META_HEIGHT
}
