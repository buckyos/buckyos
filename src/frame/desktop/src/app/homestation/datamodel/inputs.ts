import { z } from 'zod'
import { MAX_TAG_CHARS, TAG_LIMITS, tagDimension } from '../protocol/feed'

export const audienceSchema = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('public') }),
  z.object({ kind: z.literal('followers') }),
  z.object({ kind: z.literal('friends') }),
  z.object({ kind: z.literal('group'), groupId: z.string().min(1, 'homestation.validation.groupRequired') }),
  z.object({
    kind: z.literal('dids'),
    dids: z.array(z.string().trim().regex(/^did:[a-z0-9]+:.+/i, 'homestation.validation.didFormat')).min(1, 'homestation.validation.didRequired').max(20),
  }),
])

export const attachmentSchema = z.object({
  id: z.string().min(1),
  kind: z.enum(['image', 'video', 'audio', 'file', 'dir']),
  name: z.string().min(1).max(200),
  status: z.enum(['uploading', 'uploaded', 'failed', 'cancelled']),
  error: z.string().optional(),
  progress: z.number().optional(),
  object: z.string().optional(),
})

export const linkCardSchema = z.object({
  url: z.string().trim().regex(/^https?:\/\/[^\s/]+\.[^\s]+$/i, 'homestation.validation.url'),
  title: z.string().trim().min(1, 'homestation.validation.linkTitle').max(120),
  summary: z.string().trim().max(280),
  /** Preview picture stored as a `cyfile` (the page's `og:image`, a workspace cover). */
  cover: z.string().optional(),
})

/** A long read (P1): Markdown body whose pictures are files of the published `cydir`, referenced as `images/<name>`. */
export const articleInputSchema = z.object({
  title: z.string().trim().min(1, 'homestation.validation.articleTitle').max(120),
  summary: z.string().trim().max(280),
  markdown: z.string().max(200_000, 'homestation.validation.articleTooLong'),
  images: z.array(z.object({ name: z.string().min(1).max(120), object: z.string().min(1) })).max(64),
})

export const userStatusSchema = z.object({
  preset: z.string().max(64).optional(),
  text: z.string().trim().max(40, 'homestation.validation.statusTooLong').optional(),
})

export const tagsSchema = z.array(z.string().trim().min(1).max(MAX_TAG_CHARS)).superRefine((tags, ctx) => {
  for (const dimension of ['topic', 'person', 'place'] as const) {
    if (tags.filter(tag => tagDimension(tag) === dimension).length > TAG_LIMITS[dimension]) {
      ctx.addIssue({ code: 'custom', message: `homestation.validation.tooMany.${dimension}` })
    }
  }
})

export const publishInputSchema = z
  .object({
    text: z.string().trim().max(2000, 'homestation.validation.textTooLong'),
    attachments: z.array(attachmentSchema).max(9, 'homestation.validation.tooManyAttachments'),
    link: linkCardSchema.nullable(),
    audience: audienceSchema,
    /** Also list the post in the zone feed (§4.6); sent only with a public audience. */
    zoneFeed: z.boolean().optional(),
    article: articleInputSchema.nullable().optional(),
    /** A generated or chosen cover (`cyfile` image), fixed into the object (F4, P2). */
    cover: z.string().optional(),
    tags: tagsSchema.optional(),
    mentions: z.array(z.string().regex(/^did:[a-z0-9]+:.+/i)).max(20).optional(),
    userStatus: userStatusSchema.nullable().optional(),
    /** `work` for an AI workspace card (P8), `product` for a product link. */
    category: z.enum(['work', 'product']).optional(),
  })
  .superRefine((value, ctx) => {
    if (!value.text && value.attachments.length === 0 && !value.link && !value.article) {
      ctx.addIssue({ code: 'custom', path: ['text'], message: 'homestation.validation.empty' })
    }
    if (value.attachments.some(attachment => attachment.status !== 'uploaded' || !attachment.object)) {
      ctx.addIssue({ code: 'custom', path: ['attachments'], message: 'homestation.validation.uploadPending' })
    }
    if (value.attachments.filter(attachment => attachment.kind === 'video').length > 1 || value.attachments.filter(attachment => attachment.kind === 'audio').length > 1) {
      ctx.addIssue({ code: 'custom', path: ['attachments'], message: 'homestation.validation.oneVideoOrAudio' })
    }
  })

export type AudienceInput = z.infer<typeof audienceSchema>
export type AttachmentInput = z.infer<typeof attachmentSchema>
export type LinkCardInput = z.infer<typeof linkCardSchema>
export type PublishInput = z.infer<typeof publishInputSchema>
export type ArticleInput = z.infer<typeof articleInputSchema>
export type UserStatusInput = z.infer<typeof userStatusSchema>

/** A new version of an own post (E2): everything but the entry, its kind, its audience and its zone-feed listing. */
export type EditInput = Omit<PublishInput, 'audience' | 'zoneFeed'>

export const commentInputSchema = z.object({
  text: z.string().trim().min(1, 'homestation.validation.commentEmpty').max(1000, 'homestation.validation.textTooLong'),
})

export type CommentInput = z.infer<typeof commentInputSchema>

export const sourceInputSchema = z
  .object({
    kind: z.enum(['follow', 'url', 'natural']),
    text: z.string().trim().min(1, 'homestation.validation.sourceEmpty').max(300),
  })
  .superRefine((value, ctx) => {
    if (value.kind === 'url' && !/^https?:\/\/[^\s/]+\.[^\s]+$/i.test(value.text)) {
      ctx.addIssue({ code: 'custom', path: ['text'], message: 'homestation.validation.url' })
    }
    if (value.kind === 'natural' && value.text.length < 4) {
      ctx.addIssue({ code: 'custom', path: ['text'], message: 'homestation.validation.intentTooShort' })
    }
  })

export type SourceInput = z.infer<typeof sourceInputSchema>

export const filterRuleInputSchema = z.object({
  enabled: z.boolean(),
  conditions: z.array(z.enum(['ai_full', 'ai_assisted', 'low_quality'])).min(1, 'homestation.validation.conditionRequired'),
  acceptInferred: z.boolean(),
  minConfidence: z.number().min(0.5).max(0.99),
  unknown: z.enum(['show', 'hide']),
})

export type FilterRuleInput = z.infer<typeof filterRuleInputSchema>
