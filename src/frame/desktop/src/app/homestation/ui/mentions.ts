import type { IdentityView } from '../datamodel/types'
import type { Did } from '../protocol/feed'

/** A person picked after `@`: the text shows `@name`, the post records the DID (P10). */
export interface MentionPick {
  did: Did
  name: string
}

const MENU_SIZE = 6
/** `@` at the start, after a space or an opening bracket, followed by what has been typed of the name. */
export const MENTION_QUERY = /(?:^|[\s(（「])@([^\s@]{0,30})$/u

export function mentionCandidates(people: IdentityView[], query: string): (IdentityView & { did: Did })[] {
  const needle = query.toLocaleLowerCase()
  const withDid = people.filter((person): person is IdentityView & { did: Did } => !!person.did)
  const starts = withDid.filter(person => person.name.toLocaleLowerCase().startsWith(needle))
  const contains = withDid.filter(person => !starts.includes(person) && person.name.toLocaleLowerCase().includes(needle))
  return [...starts, ...contains].slice(0, MENU_SIZE)
}

/** Mentions whose `@name` is still in the text, without repeats. */
export function mentionsInText(text: string, picked: readonly MentionPick[]): Did[] {
  return [...new Set(picked.filter(person => text.includes(`@${person.name}`)).map(person => person.did))]
}
