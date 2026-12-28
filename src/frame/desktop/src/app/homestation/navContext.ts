import type { ShareRequest } from 'buckyos/content'
import { createContext, useContext } from 'react'
import type { EntryUrl, ObjId } from './protocol/feed'
import type { DraftMode, ReaderIdentity } from './datamodel/types'
import type { HomeStationSource } from './launch'
import type { ViewPerspective } from './types'

export type HsPage =
  | { name: 'feed' }
  | { name: 'profile' }
  | { name: 'published' }
  | { name: 'candidates' }
  | { name: 'saved'; kind: 'bookmark' | 'read_later' }
  | { name: 'sources' }
  | { name: 'prefs' }
  | { name: 'detail'; objId: ObjId; comment?: string }
  | { name: 'me' }
  /** The full composer: a new post, a new version of an own post (`edit`, E1), a saved draft (`draftId`, P4), or a post of
   * what the system share dialog handed over (`shareId`). */
  | { name: 'publish'; edit?: { entry: EntryUrl; objId: ObjId }; draftId?: string; shareId?: string; mode?: DraftMode; share?: ShareRequest }
  | { name: 'drafts' }
  | { name: 'mentions' }
  /** The BuckyOS HomeStation publishing agreement (L3). */
  | { name: 'terms' }
  /** Edit history of the entry `objId` belongs to (E4). */
  | { name: 'versions'; objId: ObjId }
  /** An AI Thread: its sentence, status and list (SR6). */
  | { name: 'thread'; id: string }
  /** The AI Thread wizard: new, from a recommended topic (`topic`), or re-run for a Thread's new sentence (`threadId`);
   * `follow`: its “Follow up” part starts open (a new Thread for a pictorial). */
  | { name: 'thread-wizard'; threadId?: string; topic?: string; follow?: boolean }
  /** Everything one source brought in, wherever it is now (BK3). */
  | { name: 'source'; source: HomeStationSource }

export interface HsNav {
  page: HsPage
  perspective: ViewPerspective
  reader: ReaderIdentity
  isDesktop: boolean
  /** Shown in a tab of the BuckyOS client: its own navigation is at the bottom, so there is no round "New post" button. */
  inTab: boolean
  /**
   * The host draws the phone's title row (the Desktop's mobile shell, the BuckyOS client): a page puts its title, Back
   * and actions there (`PageHeader`) instead of drawing a header of its own.
   */
  hostHeader: boolean
  /** `reset`: the page over the feed. */
  navigate: (page: HsPage, options?: { reset?: boolean }) => void
  back: () => void
  openDetail: (objId: ObjId) => void
  showFilteredInFeed: () => void
}

const noop = () => {}

export const HsNavContext = createContext<HsNav>({
  page: { name: 'feed' },
  perspective: 'owner',
  reader: { kind: 'owner' },
  isDesktop: true,
  inTab: false,
  hostHeader: false,
  navigate: noop,
  back: noop,
  openDetail: noop,
  showFilteredInFeed: noop,
})

export function useHsNav() {
  return useContext(HsNavContext)
}
