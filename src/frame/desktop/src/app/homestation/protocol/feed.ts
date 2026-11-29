/* Cross-node objects of HomeStation architecture v0.6 §5.8–§5.11. Field names follow the
   architecture examples; they are not a frozen wire format. */

export type ObjId = string
export type Did = string
export type EntryUrl = string

export type FeedObjectKind = 'post' | 'comment'
export type CommentType = 'text' | 'like' | 'bookmark' | 'repost' | 'quote'
export type ContentType = 'files' | 'text' | 'image' | 'video' | 'audio' | 'article' | 'link' | 'product'
export type PublicationCategory = 'work' | 'product'

export interface MediaPart {
  object: ObjId
  alt?: string
}

/** The status the publisher carried on this post (F7): a preset of the system list and/or a short text. */
export interface UserStatus {
  preset?: string
  text?: string
}

export interface FeedContent {
  type: ContentType
  text?: string
  title?: string
  summary?: string
  cover?: ObjId
  media?: MediaPart[]
  user_status?: UserStatus
}

/** People the post @-mentions (the MsgObject `MsgMentions` shape without `all`); notifications read only this. */
export interface FeedMentions {
  dids: Did[]
}

export interface FeedReference {
  relation: 'comment_on'
  object_id: ObjId
}

export interface FeedSource {
  kind: 'web' | 'rss' | 'platform'
  original_url: string
  original_author?: string
  captured_at_ms: number
}

export interface FeedObject {
  kind: FeedObjectKind
  comment_type?: CommentType
  publisher: Did
  iat: number
  entry?: EntryUrl
  content?: FeedContent
  wraps?: ObjId
  references?: FeedReference[]
  tags?: string[]
  source?: FeedSource
  link?: string
  publication_category?: PublicationCategory
  base_on?: ObjId
  mentions?: FeedMentions
}

export type HeadState = 'active' | 'withdrawn'

export interface FeedHead {
  kind: 'feed_head'
  entry: EntryUrl
  seq: number
  state: HeadState
  current?: ObjId
  updated_at_ms: number
}

export interface FollowDeclaration {
  kind: 'follow'
  publisher: Did
  iat: number
  entry: EntryUrl
  target: { publisher: Did; stream: string }
}

export function commentTarget(object: FeedObject): ObjId | undefined {
  if (object.comment_type === 'repost' || object.comment_type === 'quote') return object.wraps
  return object.references?.find(reference => reference.relation === 'comment_on')?.object_id
}

/** Author tags carry their dimension as a prefix: `person:Donald Trump`, `place:Los Angeles`; others are topics. */
export type TagDimension = 'topic' | 'person' | 'place'

export const TAG_LIMITS: Record<TagDimension, number> = { topic: 16, person: 16, place: 4 }
export const MAX_TAG_CHARS = 64

export function tagDimension(tag: string): TagDimension {
  if (tag.startsWith('person:')) return 'person'
  if (tag.startsWith('place:')) return 'place'
  return 'topic'
}

/** The tag without its dimension prefix. */
export function tagValue(tag: string): string {
  const dimension = tagDimension(tag)
  return dimension === 'topic' ? tag : tag.slice(dimension.length + 1)
}

export function dimensionTag(dimension: TagDimension, value: string): string {
  const trimmed = value.trim()
  return dimension === 'topic' ? trimmed : `${dimension}:${trimmed}`
}

export function tagsOf(object: FeedObject, dimension: TagDimension): string[] {
  return (object.tags ?? []).filter(tag => tagDimension(tag) === dimension).map(tagValue)
}
