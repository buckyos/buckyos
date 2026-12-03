/* What a spec (or a hand in the console) puts in place before the App's mock is loaded:
 * `window.__agentBrowserMockSeed`. The e2e specs seed the shared samples of doc/opendan/protocol/fixtures/site/ into
 * the Spider library this way, and play the Agent's side after through `window.__agentBrowserMock.site`. */

import type { AvailabilityPreset } from '../../app-service/availability'

/** A garden App the owner installed, as `apps.list` and its availability show it. */
export interface MockGarden {
  /** Its AppId, as `garden-news.alice.bns.did`. */
  app_id: string
  /** Its AppDoc `name`; else the first label of `app_id`. */
  name?: string
  /** Its AppDoc `categories`: a garden declares `garden`. */
  categories?: string[]
  title: string
  version?: string
  /** Its App availability. */
  audience?: AvailabilityPreset
  /** The people and groups let in, for `audience: 'selected'`. */
  users?: number
}

export interface MockSeed {
  /** Objects of the user's Spider library (`user/homestation/<user>/spider`): key → text. */
  spider?: Record<string, string>
  /** Agents (by id) that have read-only access. */
  readOnly?: string[]
  /** `browser.page_hint` by the host of the current tab. */
  hints?: Record<string, 'reading' | 'task' | 'unknown'>
  /** The owner's garden Apps. */
  gardens?: MockGarden[]
  /** The rows of HomeStation's `sources.list`. */
  homestation?: Array<Record<string, unknown>>
  /** The rows of HomeStation's `threads.list` (`ThreadSummary`): the ones with `follow` are papers. */
  threads?: Array<Record<string, unknown>>
  /** The owner's notifications of the Agent browser, put among MessageHub's mock notifications (mock/home.ts). */
  notifies?: MockNotify[]
  /** `browser.sign_ins` of each Agent (by id). */
  signIns?: Record<string, MockSignIn[]>
}

/** A notification an Agent sent with a link into its browser. */
export interface MockNotify {
  id: string
  title: string
  message?: string
  /** `/?agent_browser=…` */
  link: string
  minutesAgo?: number
  /** `read`: the owner looked at it already. */
  status?: 'open' | 'read'
}

/** A record of `browser.sign_ins` (Agent browser product upgrade TODO K2). */
export interface MockSignIn {
  host: string
  state: 'pending' | 'signed_in' | 'signed_out'
  account?: string | null
  minutesAgo?: number
  via?: 'form' | 'handover'
  url?: string
}

export const mockSeed: MockSeed = (window as { __agentBrowserMockSeed?: MockSeed }).__agentBrowserMockSeed ?? {}
