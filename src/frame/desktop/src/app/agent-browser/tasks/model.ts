/* The browser conversation's tasks (TODO §3.4, §3.5): the work sessions its UI Session started, one at a time — the
 * Agent Service keeps the rest queued (paused with `queue`) and stops the queue after a task that failed or was
 * stopped. Read from `ui.conversation` and `session.work_tree`, the way MessageHub's Agent panel reads them. */

import { isWorkFinished, type WorkCard, type WorkState, type WorkTree } from '../../../components/conversation/worksessions/model'
import type { AgentBrowserSnapshot } from '../store/store'

export interface BrowserTask {
  sid: string
  title: string
  line: string
  state: WorkState
  /** Why a `paused` task is paused: the owner (`user`), the queue (`queue`), … */
  paused?: string
  todos: { done: number; total: number } | null
  createdAt: number
  finishedAt: number | null
}

export interface BrowserTasks {
  uiSid: string
  current: BrowserTask | null
  queued: BrowserTask[]
  /** While the queue is stopped: the task it stopped after. */
  halted: BrowserTask | null
  finished: BrowserTask[]
}

export type AvatarState = 'idle' | 'agent' | 'held' | 'asking' | 'stuck'

function taskOf(card: WorkCard): BrowserTask {
  return {
    sid: card.session_id,
    title: card.title,
    line: card.line,
    state: card.state,
    ...(card.paused ? { paused: card.paused } : {}),
    todos: card.todos && card.todos.total > 0 ? { done: card.todos.done, total: card.todos.total } : null,
    createdAt: card.created_at_ms,
    finishedAt: card.finished_at_ms,
  }
}

/** Waits for its turn: never driven yet, or held back by the queue. */
const waiting = (card: WorkCard) => card.state === 'queued' || (card.state === 'paused' && card.paused === 'queue')

/**
 * Whether a task that ended ran, which a failure or stop of holds the queue (SCP §7.1): it opened a Turn, and, stopped,
 * it ran a Round. One stopped before it did anything (taken off the queue, or taken back by the Agent in its first Round)
 * does not stop the queue.
 */
const started = (card: WorkCard) => (card.turns ?? 0) > 0 && !(card.state === 'stopped' && card.usage.rounds === 0)

/** The tasks of a UI Session from its whole work tree (`session.work_tree {sid}`, finished ones included). */
export function browserTasksOf(uiSid: string, tree: WorkTree): BrowserTasks {
  const cards = [...tree.sessions].sort((a, b) => a.created_at_ms - b.created_at_ms)
  const open = cards.filter((card) => !isWorkFinished(card.state))
  const current = open.find((card) => !waiting(card)) ?? null
  const queued = open.filter(waiting)
  const last = cards.filter((card) => isWorkFinished(card.state) && started(card)).sort((a, b) => (a.finished_at_ms ?? 0) - (b.finished_at_ms ?? 0)).at(-1)
  const halted = !current && queued.length > 0 && last && last.state !== 'succeeded' ? last : null
  return { uiSid, current: current ? taskOf(current) : null, queued: queued.map(taskOf), halted: halted ? taskOf(halted) : null, finished: cards.filter((card) => isWorkFinished(card.state)).map(taskOf) }
}

/** The task the owner paused (or that is paused with its parent): it goes on once resumed. */
export const pausedByOwner = (task: BrowserTask | null | undefined): boolean => task?.state === 'paused' && task.paused !== 'queue'

/**
 * What the Agent's avatar says about the browser (TODO §3.5). "Operating" goes by the task, not by the lease, which is
 * released between the commands of one task. In order: the owner holds the page (taken over, or the task paused), the
 * Agent waits for an answer, the Agent operates, it is stuck, idle.
 */
export function avatarState(snapshot: AgentBrowserSnapshot): AvatarState {
  const group = snapshot.group
  const current = snapshot.tasks?.current ?? null
  if (group?.user_hold || pausedByOwner(current)) return 'held'
  if (group?.agent_state === 'waiting_answer' || current?.state === 'needs_input') return 'asking'
  if (group?.controller === 'agent' || current?.state === 'running') return 'agent'
  if (group?.agent_state === 'stuck') return 'stuck'
  return 'idle'
}

/** How many tasks are ahead of a new one. */
export const tasksAhead = (tasks: BrowserTasks | null): number => (tasks ? (tasks.current ? 1 : 0) + tasks.queued.length : 0)

/** A new task starts at once: nothing is being done and nothing waits. */
export const agentFree = (snapshot: AgentBrowserSnapshot): boolean => tasksAhead(snapshot.tasks) === 0 && snapshot.group?.controller !== 'agent'
