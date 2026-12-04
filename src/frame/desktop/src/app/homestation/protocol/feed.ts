/* HomeStation's own cross-node objects (architecture v0.6 §5.8–§5.11). The FeedObject is the CYFS
   standard object (`CYFS 标准对象` §18), `ndn.FeedObject` of the websdk. */
import { ndn } from 'buckyos'

export type ObjId = string
export type Did = string
export type EntryUrl = string

/** The publication categories a composer offers; a FeedObject may carry others. */
export type ComposeCategory = 'work' | 'product'

export function composeCategory(category: ndn.FeedPublicationCategory | undefined): ComposeCategory | undefined {
  return category === 'work' ? 'work' : category === 'product' ? 'product' : undefined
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

/** Author tags carry their dimension as a prefix: `person:Donald Trump`, `place:Los Angeles`; others are topics. */
export type TagDimension = 'topic' | 'person' | 'place'

export const TAG_LIMITS = Object.fromEntries(ndn.FEED_TAG_LIMITS) as Record<TagDimension, number>

export function dimensionTag(dimension: TagDimension, value: string): string {
  const trimmed = value.trim()
  return dimension === 'topic' ? trimmed : `${dimension}:${trimmed}`
}

export function tagsOf(object: ndn.FeedObject, dimension: TagDimension): string[] {
  return (object.tags ?? []).filter(tag => ndn.feedTagDimension(tag) === dimension).map(ndn.feedTagValue)
}
