/* What a composer starts from — an empty post, a post handed over by another app or the share dialog, a saved draft or the current
 * version of an own post (E1) — and how its state becomes a publish input, a draft or an edit. */

import type { ndn } from 'buckyos'
import type { ShareRequest } from 'buckyos/content'
import type { ShareHandoff } from '../../../api/shares'
import { sharedItemText } from '../../standalone/share'
import type { HomeStationCompose } from '../launch'
import { linkCardSchema, type AttachmentInput, type EditInput, type PublishInput } from '../datamodel/inputs'
import type { AudienceSpec, CardView, DraftInput, DraftMode, DraftView, IdentityView, WrappedBody } from '../datamodel/types'
import { composeCategory, type Did, type ObjId } from '../protocol/feed'
import { IMAGE_PREFIX } from '../article/schema'
import type { MentionPick } from '../ui/mentions'

export interface SeedImage { name: string; object: ObjId; file?: ndn.FileObjectJson }

export interface ArticleSeed {
  title: string
  summary: string
  markdown: string
  images: SeedImage[]
  /** The summary was written by the author (otherwise it follows the start of the body). */
  summaryEdited: boolean
}

export interface ComposerSeed {
  mode: DraftMode
  input: PublishInput
  article: ArticleSeed
  mentions: MentionPick[]
  /** The cover the post already has, and what it was made from (a changed post gets a new one). */
  cover?: { object: ObjId; key: string; file?: ndn.FileObjectJson }
  draft?: DraftView
  scheduleAt?: number
  shareId?: string
  /** Attachments the launch named that were not taken. */
  leftOut?: number
  /** What another App shared: its files are attached once the composer is open. */
  received?: ShareRequest
}

export const emptyArticle = (): ArticleSeed => ({ title: '', summary: '', markdown: '', images: [], summaryEdited: false })

export function emptyInput(audience: AudienceSpec): PublishInput {
  return { text: '', attachments: [], link: null, audience, tags: [], userStatus: null }
}

/** What a cover is made from: a post whose cover-making parts are unchanged keeps its cover. */
export function coverKey(input: Pick<PublishInput, 'attachments' | 'link' | 'article'>, mode: DraftMode): string {
  if (mode === 'article') return 'article'
  if (input.link) return `link:${input.link.url}`
  const parts = input.attachments.filter(attachment => attachment.kind !== 'image' || !input.attachments.some(other => other.kind === 'video'))
  return parts.map(attachment => `${attachment.kind}:${attachment.object ?? attachment.id}`).join('|')
}

export function seedFromCompose(compose: HomeStationCompose, audience: AudienceSpec): ComposerSeed {
  return {
    mode: 'post',
    input: {
      ...emptyInput(audience),
      text: compose.text ?? '',
      link: compose.link ? { url: compose.link.url, title: compose.link.title, summary: compose.link.summary ?? '', ...(compose.link.cover ? { cover: compose.link.cover } : {}) } : null,
      ...(compose.category ? { category: compose.category } : {}),
    },
    article: emptyArticle(),
    mentions: [],
    leftOut: compose.attachments?.length,
  }
}

/** What the system share dialog handed over: pictures, a video or a sound are attached, anything else is a link. */
export function seedFromHandoff(share: ShareHandoff, audience: AudienceSpec): ComposerSeed {
  const kind = share.images ? 'image' : share.kind === 'image' || share.kind === 'video' || share.kind === 'audio' ? share.kind : null
  const objects = share.images ?? (share.obj_id ? [{ obj_id: share.obj_id, name: share.name }] : [])
  const attached = share.mode === 'attachment' && kind && objects.length > 0
  return {
    mode: 'post',
    input: {
      ...emptyInput(audience),
      text: share.caption ?? '',
      attachments: attached ? objects.map(({ obj_id, name }) => ({ id: crypto.randomUUID(), kind, name: name.slice(0, 200), object: obj_id, status: 'uploaded' })) : [],
      link: !attached && share.url ? { url: share.url, title: (share.title ?? share.name).slice(0, 120), summary: '' } : null,
    },
    article: emptyArticle(),
    mentions: [],
    shareId: share.share_id,
  }
}

/** A share of another App: its first link is the post's card, the rest of its words are the text, however long. */
export function seedFromReceived(share: ShareRequest, audience: AudienceSpec): ComposerSeed {
  const card = share.items.find(item => item.kind === 'link' && linkCardSchema.shape.url.safeParse(item.url).success)
  const text = share.items.map(item => (item === card && item.kind === 'link' ? item.text ?? '' : sharedItemText(item))).filter(Boolean).join('\n\n')
  return {
    mode: 'post',
    input: {
      ...emptyInput(audience),
      text,
      link: card?.kind === 'link' ? { url: card.url, title: (card.title ?? card.url).slice(0, 120), summary: '' } : null,
    },
    article: emptyArticle(),
    mentions: [],
    received: share,
  }
}

const nameOf = (identity: (did: Did) => IdentityView) => (did: Did): MentionPick => ({ did, name: identity(did).name })

export function seedFromDraft(draft: DraftView, identity: (did: Did) => IdentityView): ComposerSeed {
  const input = { ...draft.input, attachments: draft.input.attachments.map(attachment => ({ ...attachment, id: attachment.id || crypto.randomUUID() })) }
  const article = input.article
  return {
    mode: draft.mode,
    input: { ...input, article: null },
    article: article ? { title: article.title, summary: article.summary, markdown: article.markdown, images: article.images, summaryEdited: !!article.summary } : emptyArticle(),
    mentions: (input.mentions ?? []).map(nameOf(identity)),
    cover: input.cover ? { object: input.cover, key: coverKey(input, draft.mode) } : undefined,
    draft,
    scheduleAt: draft.scheduleAt,
  }
}

/** A first `# Title` line that repeats the title is the title, not part of the body. */
function bodyOf(markdown: string, title: string): string {
  const match = /^#\s+(.*)\n+/.exec(markdown)
  return match && match[1].trim() === title.trim() ? markdown.slice(match[0].length) : markdown
}

export function seedFromCard(view: CardView, body: WrappedBody | null, identity: (did: Did) => IdentityView): ComposerSeed {
  const { item } = view
  const object = item.object
  const content = object.content
  const mode: DraftMode = item.contentType === 'article' ? 'article' : 'post'
  const part = (kind: AttachmentInput['kind'], objectId: ObjId, name: string): AttachmentInput => ({ id: crypto.randomUUID(), kind, name: name.slice(0, 200) || kind, status: 'uploaded', object: objectId })
  let attachments: AttachmentInput[] = []
  if (item.contentType === 'files') attachments = item.media.map(media => part(media.object.startsWith('cydir:') ? 'dir' : 'file', media.object, media.alt ?? media.file?.name ?? 'file'))
  else if (item.contentType === 'image') attachments = item.media.map(media => part('image', media.object, media.alt ?? media.file?.name ?? 'image'))
  else if (item.contentType === 'audio') attachments = item.media.map(media => part('audio', media.object, media.file?.name ?? media.alt ?? 'audio'))
  else if (item.contentType === 'video' && object.wraps) attachments = [part('video', object.wraps, item.wrappedFile?.name ?? content?.title ?? 'video')]
  const link = object.link && content?.title && (item.contentType === 'link' || item.contentType === 'product')
    ? { url: object.link, title: content.title, summary: content.summary ?? '', ...(content.cover ? { cover: content.cover } : {}) }
    : null
  const input: PublishInput = {
    text: content?.text ?? '',
    attachments,
    link,
    audience: item.audience.spec,
    tags: object.tags ?? [],
    userStatus: content?.user_status ?? null,
    ...(composeCategory(object.publication_category) ? { category: composeCategory(object.publication_category) } : {}),
  }
  const ready = body?.state === 'ready' ? body : null
  const article: ArticleSeed = mode === 'article'
    ? {
        title: content?.title ?? '',
        summary: content?.summary ?? '',
        markdown: ready ? bodyOf(ready.markdown, content?.title ?? '') : '',
        images: Object.entries(ready?.images ?? {}).map(([key, ref]) => ({ name: key.startsWith(IMAGE_PREFIX) ? key.slice(IMAGE_PREFIX.length) : key, object: ref.object, file: ref.file })),
        summaryEdited: true,
      }
    : emptyArticle()
  return {
    mode,
    input,
    article,
    mentions: (object.mentions?.dids ?? []).map(nameOf(identity)),
    cover: content?.cover && !link ? { object: content.cover, key: coverKey(input, mode), file: item.cover?.file } : undefined,
  }
}

/** Attachments that can be kept in a draft: uploaded ones (an upload in progress is lost with the page). */
export function storableInput(input: PublishInput): PublishInput {
  return { ...input, attachments: input.attachments.filter(attachment => attachment.status === 'uploaded' && attachment.object).map(({ id, kind, name, status, object }) => ({ id, kind, name, status, object })) }
}

export function hasContent(input: PublishInput, mode: DraftMode): boolean {
  if (mode === 'article') return !!(input.article?.title.trim() || input.article?.markdown.trim() || input.article?.images.length)
  return !!(input.text.trim() || input.attachments.length || input.link)
}

export function draftOf(input: PublishInput, mode: DraftMode, scheduleAt: number | null | undefined): DraftInput {
  return { mode, input: storableInput(input), ...(scheduleAt ? { scheduleAt } : {}) }
}

export function editOf(input: PublishInput): EditInput {
  const { text, attachments, link, article, cover, tags, mentions, userStatus, category } = input
  return { text, attachments, link, article, cover, tags, mentions, userStatus, category }
}

export const SUMMARY_FROM_BODY = 120

export interface ArticleState {
  title: string
  summary: string
  summaryEdited: boolean
  markdown: string
  /** Picture addresses of the body, in order. */
  sources: string[]
  /** The body as plain text (the default summary). */
  text: string
}

export function articleSummary(article: ArticleState): string {
  return (article.summaryEdited ? article.summary : article.text.slice(0, SUMMARY_FROM_BODY)).trim()
}
