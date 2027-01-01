/* The browser conversation's tasks on the mock Agent Service (agent-browser-product-upgrade TODO K1): its UI Session
 * (`ui.conversation`), the work sessions under it (`session.work_tree`) and the owner's controls of them
 * (`session.pause` / `resume` / `stop` / `post`). One task at a time, as the host runs a `serial_work` conversation: the
 * earliest unfinished task not held by the queue is the one being done, the others wait (`paused: 'queue'`); when
 * none is being done the first waiting one starts, unless the last task that started failed or was stopped — then the
 * queue stays stopped until one is resumed. A task stopped before it started is taken off the queue and stops nothing.
 * The Agent's side (a task message became a work session, it succeeded, failed, asks) is driven through
 * `window.__agentBrowserMock.tasks`. */

import { isWorkFinished, type WorkState } from '../../../components/conversation/worksessions/model'
import { getMockNotifyBackend } from '../../messagehub/mock/notify'

interface MockWork {
  sid: string
  title: string
  line: string
  state: WorkState
  paused: 'user' | 'queue' | null
  createdAt: number
  finishedAt: number | null
  rounds: number
  result?: unknown
}

interface MockConversation { uiSid: string; works: MockWork[]; posts: Array<{ sid: string; text: string }> }

const conversations = new Map<string, MockConversation>()
let nextWork = 1
let lastTime = 0
/** Strictly increasing, so the order of creation and of finishing is never a tie. */
const now = () => (lastTime = Math.max(lastTime + 1, Date.now()))

function conversationOf(agentId: string): MockConversation {
  let conversation = conversations.get(agentId)
  if (!conversation) {
    conversation = { uiSid: `mock-ui-browser-${agentId}`, works: [], posts: [] }
    conversations.set(agentId, conversation)
  }
  return conversation
}

const holdByQueue = (work: MockWork) => work.state === 'paused' && work.paused === 'queue'

function start(work: MockWork) {
  work.state = 'running'
  work.paused = null
  work.rounds = Math.max(1, work.rounds)
  work.line = 'working'
}

function finish(work: MockWork, state: 'succeeded' | 'failed' | 'blocked' | 'stopped') {
  work.state = state
  work.paused = null
  work.finishedAt = now()
}

/** The host's rules for a conversation that does one task at a time (K1 rules 1–4). */
function settle(conversation: MockConversation) {
  const open = conversation.works.filter((work) => !isWorkFinished(work.state))
  const current = open.find((work) => !holdByQueue(work))
  if (current?.state === 'queued') start(current)
  for (const work of open) {
    if (work !== current && work.state === 'queued') {
      work.state = 'paused'
      work.paused = 'queue'
    }
  }
  if (current) return
  const waiting = open.filter(holdByQueue)
  if (waiting.length === 0) return
  const last = conversation.works.filter((work) => isWorkFinished(work.state) && work.rounds > 0).sort((a, b) => (a.finishedAt ?? 0) - (b.finishedAt ?? 0)).at(-1)
  if (!last || last.state === 'succeeded') start(waiting[0])
}

function card(work: MockWork) {
  return {
    session_id: work.sid,
    shape: 'simple',
    title: work.title,
    created_at_ms: work.createdAt,
    finished_at_ms: work.finishedAt,
    state: work.state,
    line: work.line,
    turns: work.rounds,
    usage: { input_tokens: work.rounds * 1200, output_tokens: work.rounds * 90, rounds: work.rounds, models: [] },
    model: null,
    subtree_usage: null,
    todos: null,
    ...(work.state === 'paused' && work.paused ? { paused: work.paused } : {}),
    children: [],
  }
}

function workOf(agentId: string, sid: unknown): MockWork {
  const work = conversationOf(agentId).works.find((item) => item.sid === sid)
  if (!work) throw Error(`no session ${String(sid)}`)
  return work
}

/** The work session being done, or the one named. */
function currentOf(agentId: string, sid?: string): MockWork {
  const conversation = conversationOf(agentId)
  const work = sid ? workOf(agentId, sid) : conversation.works.find((item) => !isWorkFinished(item.state) && !holdByQueue(item))
  if (!work) throw Error('no task is being done')
  return work
}

/** Undefined for a method this part does not answer. */
export function mockTasksCall(agentId: string, method: string, params: Record<string, unknown>): unknown {
  switch (method) {
    case 'ui.conversation': {
      const { uiSid } = conversationOf(agentId)
      const created = 1_700_000_000_000
      return { current: { session_id: uiSid, run_state: 'idle', needs_input: false, one_line_status: '', route_key: `mock-route-${agentId}` }, generations: [{ session_id: uiSid, created_at_ms: created }] }
    }
    case 'session.work_tree': {
      const conversation = conversationOf(agentId)
      const sid = String(params.sid ?? '')
      const works = sid === conversation.uiSid ? conversation.works : []
      const listed = params.unfinished_only === true ? works.filter((work) => !isWorkFinished(work.state)) : works
      return { agent_did: `did:mock:${agentId}`, session_id: sid, complete: true, sessions: listed.map(card) }
    }
    case 'session.read': {
      const work = workOf(agentId, params.sid)
      return { entry: { session_id: work.sid }, state: { result: isWorkFinished(work.state) ? { answer: work.line, result: work.result ?? null } : null } }
    }
    case 'session.pause': {
      if (params.sid === conversationOf(agentId).uiSid) return { applied: true }
      const work = workOf(agentId, params.sid)
      if (!isWorkFinished(work.state) && work.state !== 'paused') {
        work.state = 'paused'
        work.paused = 'user'
      }
      settle(conversationOf(agentId))
      return { applied: true }
    }
    case 'session.resume': {
      if (params.sid === conversationOf(agentId).uiSid) return { applied: true }
      const work = workOf(agentId, params.sid)
      if (work.state === 'paused') start(work)
      settle(conversationOf(agentId))
      return { applied: true }
    }
    case 'session.stop': {
      const conversation = conversationOf(agentId)
      if (params.sid === conversation.uiSid) return { applied: true }
      const work = workOf(agentId, params.sid)
      if (!isWorkFinished(work.state)) finish(work, 'stopped')
      settle(conversation)
      return { applied: true }
    }
    case 'session.post': {
      const conversation = conversationOf(agentId)
      conversation.posts.push({ sid: String(params.sid ?? ''), text: String(params.text ?? '') })
      return { index: conversation.posts.length, key: `mock-post-${conversation.posts.length}` }
    }
    default:
      return undefined
  }
}

/** The Agent's side of the tasks, for the e2e specs and for trying the App by hand. */
export const mockTasksControl = {
  /** A task message became a work session: it starts at once or waits in the queue. Returns its id. */
  add(agentId: string, title: string) {
    const conversation = conversationOf(agentId)
    const sid = `mock-work-${nextWork++}`
    conversation.works.push({ sid, title, line: '', state: 'queued', paused: null, createdAt: now(), finishedAt: null, rounds: 0 })
    settle(conversation)
    return sid
  },
  succeed(agentId: string, sid?: string, result?: unknown) {
    const work = currentOf(agentId, sid)
    finish(work, 'succeeded')
    work.result = result
    settle(conversationOf(agentId))
  },
  fail(agentId: string, sid?: string) {
    finish(currentOf(agentId, sid), 'failed')
    settle(conversationOf(agentId))
  },
  /** The task being done ends on a `blocked` report: like a failure it stops the queue. */
  block(agentId: string, line: string, sid?: string, result?: unknown) {
    const work = currentOf(agentId, sid)
    finish(work, 'blocked')
    work.line = line
    work.result = result
    settle(conversationOf(agentId))
  },
  /** The task being done waits for the owner's answer (`needs_input`, its question among the owner's notifications), or goes on after it. Returns the question's id. */
  ask(agentId: string, waiting = true, sid?: string) {
    const work = currentOf(agentId, sid)
    work.state = waiting ? 'needs_input' : 'running'
    work.line = waiting ? 'waiting for input' : 'working'
    return waiting ? getMockNotifyBackend().ask({ app_id: agentId, session_id: work.sid }, `${work.title}: answer once you let me continue`) : null
  },
  list(agentId: string) {
    return conversationOf(agentId).works.map((work) => ({ ...work }))
  },
  /** What `session.post` received. */
  posts(agentId: string) {
    return [...conversationOf(agentId).posts]
  },
  reset() {
    conversations.clear()
  },
}
