/* Who operates the browser and what the Agent is doing (TODO §3.5): the sentence at the top of the avatar's menu,
 * the home's to-dos and, shorter, the desktop status bar. They follow `avatarState`. */

import type { useI18n } from '../../../i18n/provider'
import type { AgentBrowserSnapshot } from '../store/store'
import { avatarState, pausedByOwner, type BrowserTask } from './model'

type Translate = ReturnType<typeof useI18n>['t']

const taskName = (task: BrowserTask | null | undefined): string => (task?.title || task?.line || '').trim()

/** Why the Agent asked the owner to take over, with the note it left. */
function handoverReason(t: Translate, snapshot: AgentBrowserSnapshot): string {
  const group = snapshot.group
  const reason = group?.handover?.reason ?? 'other'
  const why = t(`agentBrowser.handover.${reason}`, reason)
  const note = group?.handover?.note ?? group?.note ?? ''
  return note ? `${why} · ${note}` : why
}

/** The one sentence of who operates and what the Agent is doing. */
export function statusSentence(t: Translate, snapshot: AgentBrowserSnapshot): string {
  const name = snapshot.agent?.name ?? ''
  const group = snapshot.group
  const tasks = snapshot.tasks
  const current = tasks?.current ?? null
  const task = taskName(current)
  const waiting = tasks?.queued.length ?? 0
  switch (avatarState(snapshot)) {
    case 'held':
      if (group?.user_hold && group.handover) return t('agentBrowser.status.asked', '{{name}} asks you to take over: {{why}}', { name, why: handoverReason(t, snapshot) })
      if (pausedByOwner(current) && task) return t('agentBrowser.status.paused', '“{{task}}” is paused and the page is yours. {{name}} goes on when you let it continue.', { name, task })
      return t('agentBrowser.status.held', 'You have taken over the page. {{name}} goes on when you let it continue.', { name })
    case 'asking':
      return t('agentBrowser.status.asking', '{{name}} is waiting for your answer in the conversation.', { name })
    case 'agent': {
      const doing = task ? t('agentBrowser.status.agentTask', '{{name}} is working on “{{task}}”. The page is view only.', { name, task }) : t('agentBrowser.status.agent', '{{name}} is operating. The page is view only.', { name })
      return waiting > 0 ? `${doing} ${t('agentBrowser.status.waiting', '{{count}} more waiting.', { count: waiting })}` : doing
    }
    case 'stuck': {
      const note = group?.note ?? ''
      return note ? t('agentBrowser.status.stuckNote', '{{name}} is stuck: {{note}}', { name, note }) : t('agentBrowser.status.stuck', '{{name}} is stuck. It says where in the conversation.', { name })
    }
    case 'idle':
      if (tasks?.halted) {
        const after = taskName(tasks.halted)
        if (tasks.halted.state === 'blocked') return t('agentBrowser.status.haltedBlocked', 'The queue is stopped: “{{task}}” is blocked and needs something from you. {{count}} waiting until you continue it in Home.', { task: after, count: waiting })
        return tasks.halted.state === 'failed'
          ? t('agentBrowser.status.haltedFailed', 'The queue is stopped: “{{task}}” failed. {{count}} waiting until you continue it in Home.', { task: after, count: waiting })
          : t('agentBrowser.status.haltedStopped', 'The queue is stopped: “{{task}}” was stopped. {{count}} waiting until you continue it in Home.', { task: after, count: waiting })
      }
      return t('agentBrowser.status.idle', '{{name}} is idle. The page is yours.', { name })
  }
}

/** The status bar's short form: the task being done, whether the page is view only, what waits. */
export function statusLine(t: Translate, snapshot: AgentBrowserSnapshot): string {
  const name = snapshot.agent?.name ?? ''
  const tasks = snapshot.tasks
  const task = taskName(tasks?.current)
  const waiting = tasks?.queued.length ?? 0
  const more = waiting > 0 ? ` · ${t('agentBrowser.statusBar.waiting', '{{count}} waiting', { count: waiting })}` : ''
  switch (avatarState(snapshot)) {
    case 'held':
      return (snapshot.group?.user_hold && snapshot.group.handover
        ? t('agentBrowser.statusBar.asked', '{{name}} asks you to take over', { name })
        : task ? t('agentBrowser.statusBar.paused', 'Paused: {{task}}', { task }) : t('agentBrowser.statusBar.held', 'You have taken over')) + more
    case 'asking':
      return t('agentBrowser.statusBar.asking', '{{name}} waits for your answer', { name }) + more
    case 'agent':
      return (task ? t('agentBrowser.statusBar.agentTask', '{{name}}: {{task}} · page view only', { name, task }) : t('agentBrowser.statusBar.agent', '{{name}} is operating · page view only', { name })) + more
    case 'stuck':
      return t('agentBrowser.statusBar.stuck', '{{name}} is stuck', { name }) + more
    case 'idle':
      return tasks?.halted ? t('agentBrowser.statusBar.halted', 'Queue stopped · {{count}} waiting', { count: waiting }) : t('agentBrowser.statusBar.idle', 'Idle')
  }
}
