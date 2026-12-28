/* The Agent's avatar and name (TODO §3.5): its ring says what the Agent does with the browser — blue and slowly
 * pulsing while it operates, yellow while the owner has the page (taken over, or the task paused) or the Agent waits
 * for an answer, red when it is stuck, none when idle. Pressed while idle, asking or stuck it opens the conversation;
 * while the Agent operates or the owner holds the page it opens the menu of the task: pause and take over, stop and
 * take over, the conversation — or let the Agent continue, stop the task, the conversation. On a phone the avatar
 * floats at the bottom right of the stage and its menu comes up from the bottom. */

import { MessageSquare, Pause, Play, Square } from 'lucide-react'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { useI18n } from '../../../i18n/provider'
import { HubAvatar } from '../../messagehub/HubAvatar'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { avatarState, type AvatarState } from '../tasks/model'
import { statusSentence } from '../tasks/status'
import { Sheet } from './Sheet'

type Translate = ReturnType<typeof useI18n>['t']

function avatarStateLabel(t: Translate, state: AvatarState): string {
  switch (state) {
    case 'agent': return t('agentBrowser.avatar.agent', 'operating the browser')
    case 'held': return t('agentBrowser.avatar.held', 'the page is yours until you let it continue')
    case 'asking': return t('agentBrowser.avatar.asking', 'waiting for your answer')
    case 'stuck': return t('agentBrowser.avatar.stuck', 'stuck')
    case 'idle': return t('agentBrowser.avatar.idle', 'idle')
  }
}

function MenuItem({ icon, title, detail, testId, disabled, onClick }: { icon: ReactNode; title: string; detail: string; testId: string; disabled?: boolean; onClick: () => void }) {
  return (
    <li role="none">
      <button type="button" role="menuitem" className="ab-list-item ab-agent-menu-item" disabled={disabled} data-testid={testId} onClick={onClick}>
        {icon}
        <span className="ab-list-text">
          <span className="ab-list-title">{title}</span>
          <span className="ab-agent-menu-detail">{detail}</span>
        </span>
      </button>
    </li>
  )
}

/** The menu of the task in front: its first line says who operates and what the Agent does. */
function AgentMenu({ state, onClose, onContinue }: { state: 'agent' | 'held'; onClose: () => void; onContinue: () => void }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const sentence = useAgentBrowser((snapshot) => statusSentence(t, snapshot))
  const busy = useAgentBrowser((snapshot) => snapshot.pending !== null)
  const run = (action: () => void) => () => { onClose(); action() }
  const chat = <MenuItem icon={<MessageSquare size={18} aria-hidden />} title={t('agentBrowser.agentMenu.chat', 'Open the conversation')} detail={state === 'agent' ? t('agentBrowser.agentMenu.chatHint', 'The task goes on.') : t('agentBrowser.agentMenu.chatHeldHint', 'The page stays yours.')} testId="ab-agent-chat" onClick={run(() => store.setChatOpen(true))} />
  return (
    <>
      <p className="ab-agent-menu-status" role="status" data-testid="ab-agent-menu-status">{sentence}</p>
      <ul className="ab-list" role="menu" aria-label={name}>
        {state === 'agent' ? (
          <>
            <MenuItem icon={<Pause size={18} aria-hidden />} title={t('agentBrowser.agentMenu.pause', 'Pause and take over')} detail={t('agentBrowser.agentMenu.pauseHint', 'The task pauses and the page is yours, for a step {{name}} cannot do, such as a verification code. Then let it continue.', { name })} testId="ab-agent-pause" disabled={busy} onClick={run(() => void store.pauseTask())} />
            <MenuItem icon={<Square size={17} aria-hidden />} title={t('agentBrowser.agentMenu.stop', 'Stop and take over')} detail={t('agentBrowser.agentMenu.stopHint', 'The task ends and the page is yours. It does not count as done: tasks waiting after it do not start by themselves.')} testId="ab-agent-stop" disabled={busy} onClick={run(() => void store.stopTask())} />
          </>
        ) : (
          <>
            <MenuItem icon={<Play size={18} aria-hidden />} title={t('agentBrowser.agentMenu.continue', 'Let {{name}} continue', { name })} detail={t('agentBrowser.agentMenu.continueHint', '{{name}} gets the page back and goes on from the page as it is now.', { name })} testId="ab-agent-continue" disabled={busy} onClick={run(onContinue)} />
            <MenuItem icon={<Square size={17} aria-hidden />} title={t('agentBrowser.agentMenu.stopHeld', 'Stop the task')} detail={t('agentBrowser.agentMenu.stopHeldHint', 'The task ends and the page stays yours. Tasks waiting after it do not start by themselves.')} testId="ab-agent-stop" disabled={busy} onClick={run(() => void store.stopTask())} />
          </>
        )}
        {chat}
      </ul>
    </>
  )
}

/** The menu as a panel from the bottom (a phone). */
export function AgentMenuSheet({ onClose, onContinue }: { onClose: () => void; onContinue: () => void }) {
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const state = useAgentBrowser(avatarState)
  // The state moved on (the task ended, the page was handed back): there is no menu any more.
  useEffect(() => { if (state !== 'agent' && state !== 'held') onClose() }, [state, onClose])
  if (state !== 'agent' && state !== 'held') return null
  return <Sheet testId="ab-agent-menu" title={name} onClose={onClose}><AgentMenu state={state} onClose={onClose} onContinue={onContinue} /></Sheet>
}

/** A menu under the avatar on a desktop: Escape and a press elsewhere close it. */
function Popover({ onClose, children }: { onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  const latest = useRef(onClose)
  useEffect(() => { latest.current = onClose })
  useEffect(() => {
    ref.current?.querySelector<HTMLElement>('[role="menuitem"]:not(:disabled)')?.focus({ preventScroll: true })
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.stopPropagation()
      latest.current()
    }
    const onDown = (event: PointerEvent) => {
      if (!ref.current?.parentElement?.contains(event.target as Node)) latest.current()
    }
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('pointerdown', onDown, true)
    }
  }, [])
  return <div ref={ref} className="ab-agent-menu" data-testid="ab-agent-menu">{children}</div>
}

/**
 * `fab`: the phone's floating avatar on the stage, whose menu is a panel (`onSheet('agent')`); otherwise the desktop
 * top's avatar, with the name unless `compact`, and its menu under it. "Let the Agent continue" asks `onSheet('continue')`.
 */
export function AgentButton({ fab = false, compact = false, onSheet }: { fab?: boolean; compact?: boolean; onSheet: (sheet: 'agent' | 'continue') => void }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const state = useAgentBrowser(avatarState)
  const sentence = useAgentBrowser((snapshot) => statusSentence(t, snapshot))
  const chatOpen = useAgentBrowser((snapshot) => snapshot.chatOpen)
  const unread = useAgentBrowser((snapshot) => (snapshot.session?.unreadCount ?? 0) > 0)
  const [menu, setMenu] = useState(false)
  if (!agent) return null
  const withMenu = state === 'agent' || state === 'held'
  const open = menu && withMenu
  const press = () => {
    if (!withMenu) store.setChatOpen(!chatOpen)
    else if (fab) onSheet('agent')
    else setMenu(!open)
  }
  return (
    <div className={fab ? 'ab-agent-fab' : 'ab-agent-wrap'}>
      <button
        type="button"
        className="ab-agent"
        aria-label={t('agentBrowser.avatar.label', '{{name}}: {{state}}', { name: agent.name, state: avatarStateLabel(t, state) })}
        aria-haspopup={withMenu ? 'menu' : 'dialog'}
        aria-expanded={withMenu ? open : chatOpen}
        title={sentence}
        data-testid={fab ? 'ab-agent-fab' : 'ab-agent'}
        data-state={state}
        onClick={press}
      >
        <span className="ab-avatar" data-state={state}>
          <HubAvatar type="agent" name={agent.name} avatar={agent.avatar} size={fab ? 44 : 26} />
          {unread && !chatOpen ? <span className="ab-avatar-unread" role="img" aria-label={t('agentBrowser.chat.unread', 'New messages')} data-testid={fab ? 'ab-agent-fab-unread' : 'ab-agent-unread'} /> : null}
        </span>
        {fab || compact ? null : <span className="ab-agent-name" data-testid="ab-agent-name">{agent.name}</span>}
      </button>
      {open ? <Popover onClose={() => setMenu(false)}><AgentMenu state={state} onClose={() => setMenu(false)} onContinue={() => onSheet('continue')} /></Popover> : null}
    </div>
  )
}
