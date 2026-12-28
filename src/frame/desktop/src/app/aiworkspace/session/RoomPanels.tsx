/* eslint-disable react-refresh/only-export-components -- the side's panels and the symbols and counters they share */
/* The side of a room (演示 UI 改版 E2): its tabs, what the audience sends in, the members — and the raised hands, which
 * stay answerable whatever tab is open or whether the side is open at all. The tabs stay mounted, so a place in the
 * notes is where it was left. */

import { useId, useState, type ReactNode } from 'react'
import { ChevronDown, ChevronUp, Hand, Mic, MicOff } from 'lucide-react'
import { clockText } from '../presentation/clock'
import { Person } from '../presentation/shell'
import { useAiwsText } from '../useAiwsText'
import type { Welcome } from './channel'
import type { RoomReaction, RoomSnapshot } from './room'
import type { People } from './usePeople'
import { VOICE_MODE_KEY } from './labels'

export const SYMBOLS = ['👍', '❓', '👏', '💡']

export interface SideTab { id: string; label: string; testId: string; badge?: number; alert?: boolean; panel: ReactNode; panelTestId: string }

/** Tabs whose panels lie on each other: the hidden ones keep their size and their scroll position. */
export function SideTabs({ tabs, active, onPick, label }: { tabs: SideTab[]; active: string; onPick: (id: string) => void; label: string }) {
  const { t } = useAiwsText()
  const base = useId()
  const onKey = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const rtl = document.documentElement.dir === 'rtl'
    const step = event.key === (rtl ? 'ArrowLeft' : 'ArrowRight') ? 1 : event.key === (rtl ? 'ArrowRight' : 'ArrowLeft') ? -1 : 0
    const to = step ? (tabs.findIndex((x) => x.id === active) + step + tabs.length) % tabs.length : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : null
    if (to === null) return
    event.preventDefault()
    onPick(tabs[to].id)
    event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]')[to]?.focus()
  }
  return (
    <>
      <div className="aiws-session-tabs" role="tablist" aria-label={label} onKeyDown={onKey}>
        {tabs.map((tab) => (
          <button key={tab.id} type="button" role="tab" id={`${base}-${tab.id}`} aria-controls={`${base}-${tab.id}-panel`} aria-selected={tab.id === active} tabIndex={tab.id === active ? 0 : -1} data-testid={tab.testId} data-alert={tab.alert ? 'true' : undefined}
            aria-label={tab.badge ? t('aiworkspace.session.side.unread', { name: tab.label, count: tab.badge }) : tab.alert ? t('aiworkspace.session.side.asking', { name: tab.label }) : undefined} onClick={() => onPick(tab.id)}>
            {tab.label}
            {!!tab.badge && <span className="aiws-session-badge" data-testid={`${tab.testId}-unread`}>{tab.badge > 99 ? '99+' : tab.badge}</span>}
            {tab.alert && <span className="aiws-session-alert-dot" />}
          </button>
        ))}
      </div>
      <div className="aiws-session-tabpanels">
        {tabs.map((tab) => (
          <div key={tab.id} role="tabpanel" id={`${base}-${tab.id}-panel`} aria-labelledby={`${base}-${tab.id}`} className={`aiws-session-tabpanel${tab.id === active ? ' is-on' : ''}`} data-testid={tab.panelTestId} aria-hidden={tab.id !== active} inert={tab.id !== active}>
            {tab.panel}
          </div>
        ))}
      </div>
    </>
  )
}

/** What the audience sent in: how often each symbol came, and the latest comments and marks, the newest at the bottom.
 * Without names where the room shows none. */
export function SaidPanel({ log, counts, named, testId }: { log: RoomReaction[]; counts: Record<string, number>; named: boolean; testId: string }) {
  const { t } = useAiwsText()
  const symbols = [...SYMBOLS, ...Object.keys(counts).filter((s) => !SYMBOLS.includes(s))].filter((s) => counts[s])
  return (
    <div className="aiws-session-said" data-testid={testId} data-count={log.length}>
      {symbols.length > 0 && (
        <div className="aiws-session-counts" aria-label={t('aiworkspace.session.side.total')}>
          <span className="aiws-muted">{t('aiworkspace.session.side.total')}</span>
          {symbols.map((s) => <span key={s} data-testid={`aiws-session-count-${s}`}>{s} <b>{counts[s]}</b></span>)}
        </div>
      )}
      {log.length === 0 ? <p className="aiws-muted aiws-session-nothing">{t('aiworkspace.session.side.nothingYet')}</p> : (
        <ul className="aiws-session-log" aria-label={t('aiworkspace.session.side.latest')} tabIndex={0}>
          {[...log].reverse().map((r) => (
            <li key={r.seq} data-testid="aiws-session-said-item" data-kind={r.kind}>
              <Person name={named && r.name ? r.name : '·'} small />
              <span className="aiws-session-said-body">
                <span className="aiws-muted">{r.own ? t('aiworkspace.session.side.you') : named && r.name ? r.name : t('aiworkspace.session.side.someone')}<time>{clockText(r.t)}</time></span>
                <span dir="auto">{r.symbol ? `${r.symbol}${r.text ? ` ${r.text}` : ''}` : r.text}</span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/** Everyone who came in (§5.4): the right to speak (a switch: the manager's own setting for them), their mode, whether
 * they speak now or asked to; the room's speaking settings and "mute everyone". */
export function PeoplePanel({ people, snap, welcome }: { people: People; snap: RoomSnapshot; welcome: Welcome }) {
  const { t } = useAiwsText()
  const [problem, setProblem] = useState<string | null>(null)
  const voice = welcome.session.voice
  const asking = new Map(people.hands.map((h, i) => [h.principal, i]))
  const listed = [...people.list].sort((a, b) => (asking.get(a.principal) ?? 999) - (asking.get(b.principal) ?? 999) || Number(people.online(b)) - Number(people.online(a)))
  return (
    <div className="aiws-session-people">
      <div className="aiws-session-people-head">
        <span>{t('aiworkspace.session.people.count', { online: people.here.length, all: people.joined })}</span><span className="aiws-grow" />
        {voice && <button type="button" data-testid="aiws-session-mute-all" title={t('aiworkspace.session.people.muteAllHelp')} onClick={() => { void people.muteAll().then(setProblem) }}><MicOff size={14} aria-hidden="true" />{t('aiworkspace.session.people.muteAll')}</button>}
      </div>
      {voice && (
        <div className="aiws-session-people-voice">
          <label className="aiws-check"><input type="checkbox" data-testid="aiws-session-room-speak" checked={people.room.speak === 'all'}
            onChange={(event) => { void people.setRoom({ speak: event.target.checked ? 'all' : 'granted' }).then(setProblem) }} />{t('aiworkspace.session.people.roomSpeak')}</label>
          <label className="aiws-inline-form">{t('aiworkspace.session.people.startMode')}
            <select data-testid="aiws-session-room-speak-mode" value={people.room.speak_mode} onChange={(event) => { void people.setRoom({ speak_mode: event.target.value === 'auto' ? 'auto' : 'manual' }).then(setProblem) }}>
              <option value="manual">{t('aiworkspace.session.voice.mode.manual')}</option>
              <option value="auto">{t('aiworkspace.session.voice.mode.auto')}</option>
            </select>
          </label>
        </div>
      )}
      {problem && <div className="aiws-error" role="alert">{problem}</div>}
      {listed.length === 0 && <p className="aiws-muted aiws-session-nothing">{t('aiworkspace.session.people.nobody')}</p>}
      <ul className="aiws-session-list">
        {listed.map((p) => {
          const mode = snap.voices[p.principal]?.mode
          const speaking = p.principal in snap.speaking
          const online = people.online(p)
          const speaks = people.speaks(p)
          return (
            <li key={p.principal} data-testid="aiws-session-person" data-principal={p.principal} data-online={online ? 'true' : 'false'} data-speak={speaks ? 'true' : 'false'} data-speaking={speaking ? 'true' : undefined}>
              <span className="aiws-session-who"><Person name={p.name} small /><span className={`aiws-session-dot${online ? ' is-on' : ''}`} title={online ? t('aiworkspace.session.people.online') : t('aiworkspace.session.people.offline')} /></span>
              <span className="aiws-session-person-name"><span>{p.name}</span>
                {(p.level === 'guest' || p.role === 'owner' || !online) && <small className="aiws-muted">{[p.role === 'owner' ? t('aiworkspace.session.people.owner') : null, p.level === 'guest' ? t('aiworkspace.session.people.guest') : null, online ? null : t('aiworkspace.session.people.offline')].filter(Boolean).join(' · ')}</small>}
              </span>
              {people.asks(p) && <span className="aiws-session-tag is-asking" data-testid="aiws-session-person-request"><Hand size={12} aria-hidden="true" />{t('aiworkspace.session.people.requested')}</span>}
              {speaking && <span className="aiws-session-speaking-dot" role="img" aria-label={t('aiworkspace.session.people.speaking')} title={t('aiworkspace.session.people.speaking')} />}
              {voice && speaks && mode && <span className="aiws-muted" role="img" aria-label={t(VOICE_MODE_KEY[mode])} title={t(VOICE_MODE_KEY[mode])} data-testid="aiws-session-person-mode" data-mode={mode}>
                {mode === 'auto' ? <Mic size={14} /> : mode === 'manual' ? <Hand size={14} /> : <MicOff size={14} />}</span>}
              {voice && (
                <label className="aiws-check"><input type="checkbox" data-testid="aiws-session-person-speak" checked={speaks}
                  onChange={(event) => { void people.allow(p.principal, event.target.checked).then(setProblem) }} />{t('aiworkspace.session.people.speak')}</label>
              )}
            </li>
          )
        })}
      </ul>
    </div>
  )
}

/** The raised hands: the first one answered in one press; a decision that did not go through leaves the hand up. */
export function HandsStrip({ people }: { people: People }) {
  const { t } = useAiwsText()
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState<string[]>([])
  const [problem, setProblem] = useState<string | null>(null)
  const { hands } = people
  if (hands.length === 0) {
    if (problem) setProblem(null)
    return null
  }
  const answer = (principal: string, value: boolean) => {
    setBusy((b) => [...b, principal])
    void people.allow(principal, value).then((failed) => { setBusy((b) => b.filter((x) => x !== principal)); setProblem(failed) })
  }
  const shown = open ? hands : hands.slice(0, 1)
  return (
    <section className="aiws-session-hands" aria-label={t('aiworkspace.session.people.requested')} data-testid="aiws-session-hands" data-count={hands.length}>
      <ul>
        {shown.map((h, i) => (
          <li key={h.principal} data-testid="aiws-session-hand" data-principal={h.principal}>
            {i === 0 && <Hand size={18} aria-hidden="true" className="aiws-session-hand-icon" />}
            <span className="aiws-session-hand-name"><b>{h.name}</b> <span>{t('aiworkspace.session.people.requested')}</span></span>
            <button type="button" data-testid="aiws-session-hand-refuse" disabled={busy.includes(h.principal)} aria-label={t('aiworkspace.session.side.refuseName', { name: h.name })} onClick={() => answer(h.principal, false)}>{t('aiworkspace.session.side.refuse')}</button>
            <button type="button" className="is-primary" data-testid="aiws-session-hand-allow" disabled={busy.includes(h.principal)} aria-label={t('aiworkspace.session.side.allowName', { name: h.name })} onClick={() => answer(h.principal, true)}>{t('aiworkspace.session.side.allow')}</button>
          </li>
        ))}
      </ul>
      {hands.length > 1 && (
        <button type="button" className="aiws-session-hands-more" aria-expanded={open} data-testid="aiws-session-hands-more" onClick={() => setOpen(!open)}>
          {open ? t('aiworkspace.session.side.fewer') : t('aiworkspace.session.side.moreHands', { count: hands.length - 1 })}{open ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronUp size={14} aria-hidden="true" />}
        </button>
      )}
      {problem && <div className="aiws-error" role="alert" data-testid="aiws-session-hand-problem">{problem}</div>}
      <span className="aiws-sr-only" role="status">{t('aiworkspace.session.side.handsUp', { count: hands.length })}</span>
    </section>
  )
}

/** How much came since the list was last looked at. What was there on arrival is not new. */
export function useUnread(log: RoomReaction[], seen: boolean, head: number): number {
  const [read, setRead] = useState(head)
  const last = log.at(-1)?.seq ?? head
  if (seen && read < last) setRead(last)
  return seen ? 0 : log.filter((r) => r.seq > read && !r.own).length
}
