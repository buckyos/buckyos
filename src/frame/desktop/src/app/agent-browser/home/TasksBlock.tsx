/* Block 2 of home (TODO §3.4, §3.6): the tasks given to the Agent in its browser ("+", or "Add" here), one at a time.
 * The one being done with how far it is, what the Agent waits for from the owner, the ones waiting in turn, and — when
 * a task failed or was stopped — where the queue stopped, with the one way to go on. Pausing and letting the Agent go
 * on are in the avatar's menu, not here. */

import { MessageSquare, Plus, Square, X } from 'lucide-react'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { TaskSheet } from '../shell/PlusSheet'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { avatarState, pausedByOwner, type BrowserTask } from '../tasks/model'
import { statusSentence } from '../tasks/status'
import { Block } from './Block'

type Translate = ReturnType<typeof useI18n>['t']

const taskName = (t: Translate, task: BrowserTask): string => task.title.trim() || task.line.trim() || t('agentBrowser.home.tasks.untitled', 'A task')

function Current({ task }: { task: BrowserTask }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const avatar = useAgentBrowser(avatarState)
  const sentence = useAgentBrowser((snapshot) => statusSentence(t, snapshot))
  const [stopping, setStopping] = useState(false)
  const paused = pausedByOwner(task)
  const waiting = avatar === 'asking' || avatar === 'held' || avatar === 'stuck'
  const stop = async () => {
    setStopping(true)
    try { await store.stopTask() } finally { setStopping(false) }
  }
  return (
    <div className="ab-task ab-task-current" data-tone={waiting ? 'attention' : 'busy'} data-testid="ab-task-current" data-sid={task.sid} data-state={task.state}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{taskName(t, task)}</p>
        {task.line && task.line !== task.title ? <p className="ab-site-sub ab-site-clamp" data-testid="ab-task-line">{task.line}</p> : null}
        <p className="ab-site-sub">
          {[
            paused ? t('agentBrowser.home.tasks.paused', 'Paused') : null,
            task.todos ? t('agentBrowser.home.tasks.todos', '{{done}} of {{total}} steps done', { done: task.todos.done, total: task.todos.total }) : null,
          ].filter(Boolean).join(' · ')}
        </p>
        {waiting ? <p className="ab-site-sub ab-task-waiting" data-testid="ab-task-waiting">{sentence}</p> : null}
      </div>
      <div className="ab-task-actions">
        {avatar === 'asking' ? <button type="button" className="ab-button ab-button-primary" data-testid="ab-task-answer" onClick={() => store.setChatOpen(true)}><MessageSquare size={16} aria-hidden />{t('agentBrowser.home.tasks.answer', 'Answer')}</button> : null}
        <button type="button" className="ab-button" disabled={stopping} data-testid="ab-task-stop" onClick={() => void stop()}><Square size={14} aria-hidden />{t('agentBrowser.home.tasks.stop', 'Stop')}</button>
      </div>
    </div>
  )
}

/** The queue stopped after a task that failed or was stopped: it goes on only when the owner says so. */
function Halted({ task, waiting }: { task: BrowserTask; waiting: number }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const [busy, setBusy] = useState(false)
  const go = async () => {
    setBusy(true)
    try { await store.continueQueue() } finally { setBusy(false) }
  }
  const name = taskName(t, task)
  const site = useSiteController()
  const upgrade = useSite((snapshot) => Object.keys(snapshot.upgradeWorks).find((id) => snapshot.upgradeWorks[id].sid === task.sid))
  return (
    <div className="ab-task" data-tone={task.state === 'blocked' ? 'attention' : 'failed'} role="status" data-testid="ab-task-halted" data-sid={task.sid} data-state={task.state}>
      <span className="ab-site-dot" aria-hidden />
      <div className="ab-site-text">
        <p className="ab-site-main">{task.state === 'blocked'
          ? t('agentBrowser.home.tasks.haltedBlocked', 'The queue stopped: “{{task}}” is blocked', { task: name })
          : task.state === 'failed'
            ? t('agentBrowser.home.tasks.haltedFailed', 'The queue stopped: “{{task}}” failed', { task: name })
            : t('agentBrowser.home.tasks.haltedStopped', 'The queue stopped: “{{task}}” was stopped', { task: name })}</p>
        {task.line ? <p className="ab-site-sub ab-site-clamp" data-testid="ab-task-halted-line">{task.line}</p> : null}
        <p className="ab-site-sub">{t('agentBrowser.home.tasks.haltedHint', '{{count}} waiting. They start only when you continue.', { count: waiting })}</p>
      </div>
      {upgrade ? <button type="button" className="ab-button" aria-haspopup="dialog" data-testid="ab-task-upgrade" onClick={() => site.openSheet({ kind: 'upgrade', id: upgrade })}>{t('agentBrowser.site.upgrade.title', 'Upgrade request')}</button> : null}
      <button type="button" className="ab-button ab-button-primary" disabled={busy} data-testid="ab-task-continue" onClick={() => void go()}>{t('agentBrowser.home.tasks.continue', 'Continue')}</button>
    </div>
  )
}

function Queued({ task, index }: { task: BrowserTask; index: number }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const name = taskName(t, task)
  return (
    <li className="ab-task" data-tone="idle" data-testid="ab-task-queued" data-sid={task.sid}>
      <span className="ab-task-turn" aria-hidden>{index + 1}</span>
      <div className="ab-site-text">
        <p className="ab-site-main">{name}</p>
        {task.line && task.line !== task.title ? <p className="ab-site-sub ab-site-clamp">{task.line}</p> : null}
      </div>
      <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.home.tasks.remove', 'Remove “{{task}}” from the queue', { task: name })} data-testid="ab-task-remove" onClick={() => void store.removeTask(task.sid)}><X size={16} aria-hidden /></button>
    </li>
  )
}

export function TasksBlock() {
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const readOnly = useAgentBrowser((snapshot) => snapshot.agent?.readOnly ?? false)
  const conversations = useAgentBrowser((snapshot) => snapshot.conversations)
  const tasks = useAgentBrowser((snapshot) => snapshot.tasks)
  const avatar = useAgentBrowser(avatarState)
  const sentence = useAgentBrowser((snapshot) => statusSentence(t, snapshot))
  const [adding, setAdding] = useState(false)
  const current = tasks?.current ?? null
  const queued = tasks?.queued ?? []
  // The owner holds the page, or the Agent asks or is stuck, without a task of the queue: said on its own.
  const loose = !current && (avatar === 'asking' || avatar === 'held' || avatar === 'stuck')
  const empty = !current && !tasks?.halted && queued.length === 0 && !loose
  return (
    <Block
      name="tasks"
      title={t('agentBrowser.home.tasks.title', 'To-dos of {{name}}', { name })}
      actions={<button type="button" className="ab-button" disabled={readOnly || conversations === 'unavailable'} aria-haspopup="dialog" aria-label={t('agentBrowser.home.tasks.addLabel', 'Add a task')} data-testid="ab-task-add" onClick={() => setAdding(true)}><Plus size={16} aria-hidden />{t('agentBrowser.home.tasks.add', 'Add')}</button>}
    >
      {conversations === 'unavailable' ? <p className="ab-reading-empty" data-testid="ab-tasks-unavailable">{t('agentBrowser.home.tasks.unavailable', 'The conversation with {{name}} is not available, so its tasks cannot be shown.', { name })}</p> : (
        <div className="ab-tasks" data-testid="ab-tasks">
          {current ? <Current task={current} /> : null}
          {loose ? (
            <div className="ab-task" data-tone="attention" data-testid="ab-task-waiting">
              <span className="ab-site-dot" aria-hidden />
              <div className="ab-site-text"><p className="ab-site-sub">{sentence}</p></div>
            </div>
          ) : null}
          {tasks?.halted ? <Halted task={tasks.halted} waiting={queued.length} /> : null}
          {queued.length > 0 ? (
            <>
              <h3 className="ab-list-heading">{t('agentBrowser.home.tasks.queued', 'Waiting in turn')}</h3>
              <ol className="ab-list ab-tasks-queued" data-testid="ab-tasks-queued">{queued.map((task, index) => <Queued key={task.sid} task={task} index={index} />)}</ol>
            </>
          ) : null}
          {empty ? <p className="ab-reading-empty" data-testid="ab-tasks-empty">{t('agentBrowser.home.tasks.empty', 'Nothing to do. Press “＋” on a page to hand {{name}} a task there, or add one here.', { name })}</p> : null}
        </div>
      )}
      {adding ? <TaskSheet page={null} onClose={() => setAdding(false)} /> : null}
    </Block>
  )
}
