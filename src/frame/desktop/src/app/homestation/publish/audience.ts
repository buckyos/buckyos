import type { AudienceSpec, ContactGroup } from '../datamodel/types'
import type { Did } from '../protocol/feed'

/**
 * Mentioned people the audience leaves out (P10). Followers and friends are decided by the HomeStation service and
 * aren't known here, so nobody is reported for them.
 */
export function unseenMentions(audience: AudienceSpec, mentions: Did[], groups: ContactGroup[], owner: Did): Did[] {
  const others = mentions.filter(did => did !== owner)
  switch (audience.kind) {
    case 'dids':
      return others.filter(did => !audience.dids.includes(did))
    case 'group': {
      const members = groups.find(group => group.id === audience.groupId)?.members ?? []
      return others.filter(did => !members.includes(did))
    }
    default:
      return []
  }
}
