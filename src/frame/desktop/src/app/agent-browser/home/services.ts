/* What home reads besides the reading and the browser (Agent browser product upgrade TODO §3.6): the owner's
 * notifications of the Agent browser — msg-center Notify whose link opens it (K5), read and acknowledged as the
 * Desktop's notification centre does — and the tokens an Agent used (AICC `usage.query` by `caller_app_ids`, K4). On a
 * Zone these are the services themselves; in the mock runtime, mock/home.ts. */

import { buckyos, getActiveSessionToken } from 'buckyos'
import { toAiccRpcCallOptions } from '../../../api/aicc_rpc_options'
import { isMockRuntime } from '../../../runtime'
import type { NotifyView } from 'buckyos'
import { notifyItem } from '@buckyos/desktop-shared/activity/notifies'
import type { ActivityNotifyItem } from '@buckyos/desktop-shared/activity/model'
import { getNotifyWatch } from '../../messagehub/notify'

/** How a notification of the Agent browser is told from the others: its link opens the App (K5). */
export const AGENT_BROWSER_LINK = '/?agent_browser='

/** The most notifications looked through for the App's own: `notify.list` answers at most this many. */
const NOTIFY_SCAN = 200

export interface HomeServices {
  /** The owner's notifications of the Agent browser that are not closed, newest first. */
  notifies(): Promise<ActivityNotifyItem[]>
  /** The owner has seen a notification (`notify.ack`). */
  ackNotify(notifyId: string): Promise<void>
  /** The owner is done with a notification (`notify.dismiss`): it is archived and leaves the list. */
  dismissNotify(notifyId: string): Promise<void>
  /** The tokens the Agent's calls used from `since` until now. */
  tokens(agentId: string, since: number): Promise<number>
  /** The questions a task waits on (`ask_user`: an `input` of its session that is not closed), newest first. */
  questions(sid: string): Promise<string[]>
  /** Answers a question with `text`, or dismisses it. */
  answer(notifyId: string, answer: { text: string } | { dismiss: true }): Promise<void>
}

/** The rows of `notify.list` that are the Agent browser's. */
export async function agentBrowserNotifies(): Promise<ActivityNotifyItem[]> {
  const views = await getNotifyWatch().list({ include_questions: true, status: ['open', 'read'], limit: NOTIFY_SCAN })
  return views.map(notifyItem).filter((item) => item.link?.startsWith(AGENT_BROWSER_LINK)).sort((a, b) => b.timestamp - a.timestamp)
}

/** The questions of a session: asked of the owner, so in their notifications, found by its id. */
export async function sessionQuestions(sid: string): Promise<string[]> {
  const views: NotifyView[] = await getNotifyWatch().list({ include_questions: true, status: ['open', 'read'], kind: 'input', session_id: sid, limit: 20 })
  return views.filter((view) => view.kind === 'input' && view.source.session_id === sid).sort((a, b) => b.created_at_ms - a.created_at_ms).map((view) => view.notify_id)
}

export async function answerQuestion(notifyId: string, answer: { text: string } | { dismiss: true }): Promise<void> {
  if (await getNotifyWatch().answer(notifyId, answer) === 'unknown') throw Error('answer_unconfirmed')
}

function tokenCount(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : 0
}

const zoneServices: HomeServices = {
  notifies: agentBrowserNotifies,
  questions: sessionQuestions,
  answer: answerQuestion,
  async ackNotify(notifyId) {
    await getNotifyWatch().ack(notifyId)
  },
  async dismissNotify(notifyId) {
    await getNotifyWatch().dismiss(notifyId)
  },
  async tokens(agentId, since) {
    const account = await buckyos.getAccountInfo()
    const sessionToken = account?.session_token?.trim() || await getActiveSessionToken()
    // An Agent's calls are recorded under its owner with the AgentId as the caller App (S0-6).
    const response = await buckyos.getServiceRpcClient('aicc').call('usage.query', {
      time_range: { kind: 'explicit', start_time_ms: since, end_time_ms: Date.now() },
      zone_wide: false,
      filters: { caller_app_ids: [agentId] },
      output_mode: 'summary',
    }, toAiccRpcCallOptions(sessionToken)) as { total?: { total_tokens?: unknown; input_tokens?: unknown; output_tokens?: unknown } } | null
    const total = response?.total
    if (!total) throw Error('Invalid token usage response')
    return total.total_tokens === undefined ? tokenCount(total.input_tokens) + tokenCount(total.output_tokens) : tokenCount(total.total_tokens)
  },
}

let services: Promise<HomeServices> | null = null

export function getHomeServices(): Promise<HomeServices> {
  services ??= isMockRuntime() ? import('../mock/home').then((module) => module.mockHomeServices) : Promise.resolve(zoneServices)
  return services
}
