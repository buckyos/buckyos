/* What the new home reads in the mock runtime besides the reading (Agent browser product upgrade TODO §3.6):
 * `browser.sign_ins` / `sign_in_report` / `sign_out_site` / `storage` of the Agent Service (K2, K3), the tokens an Agent
 * used (K4), and the owner's notifications of the Agent browser (K5), put among the MessageHub mock's notifications so
 * that the Desktop's notification centre and MessageHub see them too. The specs drive it through
 * `window.__agentBrowserMock.home`. */

import { getMockEntityDid } from '../../messagehub/mock/data'
import { getMockNotifyBackend } from '../../messagehub/mock/notify'
import type { NotifyView } from '../../messagehub/notify/model'
import { agentBrowserNotifies, answerQuestion, sessionQuestions, type HomeServices } from '../home/services'
import { mockSeed, type MockNotify, type MockSignIn } from './site'

const MINUTE = 60_000
/** Where the MessageHub mock keeps its notifications (app/messagehub/mock/notify.ts). */
const NOTIFY_KEY = 'buckyos.messagehub.mock-notify.v1'

interface SignInRecord {
  host: string
  state: 'pending' | 'signed_in' | 'signed_out'
  account: string | null
  signed_in_at_ms: number
  checked_at_ms: number | null
  via: 'form' | 'handover'
  url: string | null
}

const signIns = new Map<string, SignInRecord[]>()
const storage = new Map<string, { profile: number; downloads: number }>()
const tokens = new Map<string, { today: number; week: number }>()

const record = (given: MockSignIn, now = Date.now()): SignInRecord => ({
  host: given.host,
  state: given.state,
  account: given.account ?? null,
  signed_in_at_ms: now - (given.minutesAgo ?? 0) * MINUTE,
  checked_at_ms: given.state === 'pending' ? null : now - (given.minutesAgo ?? 0) * MINUTE,
  via: given.via ?? 'form',
  url: given.url ?? null,
})

function recordsOf(agentId: string): SignInRecord[] {
  let list = signIns.get(agentId)
  if (!list) {
    list = (mockSeed.signIns?.[agentId] ?? []).map((item) => record(item))
    signIns.set(agentId, list)
  }
  return list
}

/** `browser.clear_profile` (mock/backend.ts) empties the record of sites signed in to. */
export function mockClearSignIns(agentId: string) {
  signIns.set(agentId, [])
}

const sorted = (list: SignInRecord[]) => [...list].sort((a, b) => b.signed_in_at_ms - a.signed_in_at_ms)

function report(agentId: string, host: string, signedIn: boolean, account?: string): SignInRecord | null {
  const list = recordsOf(agentId)
  const at = list.findIndex((item) => item.host === host)
  const now = Date.now()
  if (signedIn) {
    const next: SignInRecord = { ...(at >= 0 ? list[at] : record({ host, state: 'pending' }, now)), state: 'signed_in', account: account ?? null, checked_at_ms: now }
    if (at >= 0) list[at] = next
    else list.push(next)
    return next
  }
  if (at < 0) return null
  if (list[at].state === 'pending') {
    list.splice(at, 1)
    return null
  }
  list[at] = { ...list[at], state: 'signed_out', checked_at_ms: now }
  return list[at]
}

const hostParam = (params: Record<string, unknown>): string => {
  const host = typeof params.host === 'string' ? params.host.trim().toLowerCase() : ''
  if (!host) throw Object.assign(new Error('RPC call error: Failed due to reason: {"kind":"browser","code":"invalid_argument","message":"host is required"}'), { code: 'invalid_argument' })
  return host
}

/** The kRPC methods of home; undefined for any other. */
export function mockHomeCall(agentId: string, method: string, params: Record<string, unknown>): unknown {
  switch (method) {
    case 'browser.sign_ins':
      return { sign_ins: sorted(recordsOf(agentId)) }
    case 'browser.sign_in_report':
      return report(agentId, hostParam(params), params.signed_in === true, typeof params.account === 'string' ? params.account : undefined)
    case 'browser.sign_out_site': {
      const host = hostParam(params)
      const list = recordsOf(agentId)
      const at = list.findIndex((item) => item.host === host)
      if (at >= 0) list.splice(at, 1)
      return {}
    }
    case 'browser.storage': {
      const sizes = storage.get(agentId) ?? { profile: 186_400_000, downloads: 12_800_000 }
      return { profile_bytes: sizes.profile, downloads_bytes: sizes.downloads, measured_at_ms: Date.now() }
    }
    default:
      return undefined
  }
}

// ── Notifications ──

type StoredNotify = { view: Omit<NotifyView, 'status' | 'result'>; notice: 'open' | 'read' }

/** The MessageHub mock's notifications, with its own seeded first so that they are not replaced by these. */
async function storedNotifies(): Promise<Record<string, StoredNotify>> {
  await getMockNotifyBackend().list({ limit: 1 })
  try {
    return JSON.parse(window.localStorage.getItem(NOTIFY_KEY) ?? '{}') as Record<string, StoredNotify>
  } catch {
    return {}
  }
}

/** Puts notifications of the Agent browser among the MessageHub mock's; one that is there already is left as it is. */
async function addNotifies(list: MockNotify[]) {
  const state = await storedNotifies()
  const now = Date.now()
  for (const item of list) {
    if (state[item.id]) continue
    const agent = new URL(item.link, window.location.origin).searchParams.get('agent_browser') ?? ''
    state[item.id] = {
      notice: item.status ?? 'open',
      view: {
        notify_id: item.id,
        url: `/messagehub?notify=${item.id}`,
        to_user: 'self',
        kind: 'notice',
        category: 'agent',
        level: 'normal',
        prompt: { title: item.title, ...(item.message ? { message: item.message } : {}), controls: [] },
        source: { app_id: agent, agent_did: getMockEntityDid('agent-coder'), link: item.link },
        created_at_ms: now - (item.minutesAgo ?? 0) * MINUTE,
      },
    }
  }
  window.localStorage.setItem(NOTIFY_KEY, JSON.stringify(state))
}

let seeded: Promise<void> | null = null
const ready = () => (seeded ??= addNotifies(mockSeed.notifies ?? []))

export const mockHomeServices: HomeServices = {
  async notifies() {
    await ready()
    return agentBrowserNotifies()
  },
  async ackNotify(notifyId) {
    await getMockNotifyBackend().ack(notifyId)
  },
  async dismissNotify(notifyId) {
    await getMockNotifyBackend().dismiss(notifyId)
  },
  questions: sessionQuestions,
  answer: answerQuestion,
  async tokens(agentId, since) {
    const used = tokens.get(agentId) ?? { today: 12_480, week: 86_200 }
    const today = new Date()
    today.setHours(0, 0, 0, 0)
    return since >= today.getTime() ? used.today : used.week
  },
}

/** For the specs: the Agent's side of the sign-ins, the sizes, the tokens, and notifications that arrive. */
export const mockHomeControl = {
  /** The fixed rule noticed a sign-in (a password form sent, or a page handed back after the Agent asked for one). */
  signIn(agentId: string, host: string, via: 'form' | 'handover' = 'form') {
    const list = recordsOf(agentId)
    const at = list.findIndex((item) => item.host === host)
    const next = record({ host, state: 'pending', via })
    if (at >= 0) list[at] = next
    else list.push(next)
  },
  /** What the Agent's check reported (`agent-browser signin`). */
  report(agentId: string, host: string, signedIn: boolean, account?: string) {
    return report(agentId, host, signedIn, account)
  },
  signIns: (agentId: string) => sorted(recordsOf(agentId)),
  setStorage(agentId: string, sizes: { profile: number; downloads: number }) {
    storage.set(agentId, sizes)
  },
  setTokens(agentId: string, used: { today: number; week: number }) {
    tokens.set(agentId, used)
  },
  /** A notification an Agent sent (`agent-session notify send … --url /?agent_browser=…`). */
  notify(item: MockNotify) {
    return ready().then(() => addNotifies([item]))
  },
}
