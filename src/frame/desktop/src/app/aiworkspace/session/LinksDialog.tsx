/* The room's links (第四期规划 Q14): what each kind lets its holder do is the session's, not the Workspace's sharing.
 * Every kind can have several links, each copied and taken back on its own. */

import { useCallback, useEffect, useRef, useState } from 'react'
import { Copy, MonitorPlay, MonitorSpeaker, NotebookText, Users, Volume2 } from 'lucide-react'
import { describeError } from '../api/session'
import { LiveDialog } from '../presentation/shell'
import { useAiwsText } from '../useAiwsText'
import type { SessionChannel, Welcome } from './channel'
import { LINK_KEY } from './labels'
import { SessionReadersOf } from './ReadersOf'
import type { Invite, LinkKind } from './types'

function sessionLink(welcome: Welcome, token: string): string {
  const url = new URL(window.location.href)
  url.search = `?session=${encodeURIComponent(welcome.session.session_id)}`
  url.hash = `k=${encodeURIComponent(token)}`
  return url.toString()
}

export function LinksDialog({ channel, welcome, onClose }: { channel: SessionChannel; welcome: Welcome; onClose: () => void }) {
  const { t } = useAiwsText()
  const [invites, setInvites] = useState<Invite[] | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const [making, setMaking] = useState(false)
  const [copied, setCopied] = useState<string | null>(null)
  const [manual, setManual] = useState<string | null>(null)
  const [revoking, setRevoking] = useState<Record<string, true | string>>({})
  const load = useCallback(() => channel.call<{ invites: Invite[] }>('session.list_invites', {}).then((r) => setInvites(r.invites), (e: unknown) => setProblem(describeError(e))), [channel])
  useEffect(() => { void load() }, [load])
  const make = async (kind: LinkKind, config?: Record<string, unknown>) => {
    setMaking(true)
    setProblem(null)
    try { await channel.call('session.invite', { kind, ...(config ? { config } : {}) }); await load() } catch (e) { setProblem(describeError(e)) } finally { setMaking(false) }
  }
  const revoke = async (id: string) => {
    setRevoking((r) => ({ ...r, [id]: true }))
    try {
      await channel.call('session.revoke_invite', { invite_id: id })
      await load()
      setRevoking((r) => Object.fromEntries(Object.entries(r).filter(([k]) => k !== id)))
    } catch (e) { const why = describeError(e); setRevoking((r) => ({ ...r, [id]: why })) }
  }
  const timer = useRef(0)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  const copy = async (invite: Invite) => {
    try {
      await navigator.clipboard.writeText(sessionLink(welcome, invite.token))
      setManual(null)
      setCopied(invite.invite_id)
      window.clearTimeout(timer.current)
      timer.current = window.setTimeout(() => setCopied(null), 2000)
    } catch {
      setCopied(null)
      setManual(invite.invite_id)
    }
  }
  const label = (i: Invite) => t(LINK_KEY[i.kind]) + (i.kind === 'dt' && i.config.voice === true ? ` · ${t('aiworkspace.session.links.withVoice')}` : '') + (i.kind === 'at' && i.config.speak === true ? ` · ${t('aiworkspace.session.links.withSpeak')}` : '')
  const kinds = [
    { id: 'at', icon: <Users size={18} />, name: t('aiworkspace.session.links.newAudience'), help: t('aiworkspace.session.links.audienceHelp'), run: () => make('at') },
    ...(welcome.session.voice ? [{ id: 'speaker', icon: <Volume2 size={18} />, name: t('aiworkspace.session.links.newSpeaker'), help: t('aiworkspace.session.links.speakerHelp'), run: () => make('at', { speak: true }) }] : []),
    { id: 'dt', icon: <MonitorPlay size={18} />, name: t('aiworkspace.session.links.newDisplay'), help: t('aiworkspace.session.links.displayHelp'), run: () => make('dt', { voice: false }) },
    { id: 'dt-voice', icon: <MonitorSpeaker size={18} />, name: t('aiworkspace.session.links.newRemoteDisplay'), help: t('aiworkspace.session.links.remoteDisplayHelp'), run: () => make('dt', { voice: true }) },
    { id: 'pt', icon: <NotebookText size={18} />, name: t('aiworkspace.session.links.newPrompter'), help: t('aiworkspace.session.links.prompterHelp'), run: () => make('pt') },
  ]
  const active = (invites ?? []).filter((i) => !i.revoked)
  return (
    <LiveDialog title={t('aiworkspace.session.links.title')} testId="aiws-session-links-panel" onClose={onClose}>
      <p className="aiws-muted">{t('aiworkspace.session.links.help')}</p>
      <div className="aiws-session-kinds">
        {kinds.map((k) => (
          <button key={k.id} type="button" data-testid={`aiws-session-new-${k.id}`} disabled={making} onClick={() => { void k.run() }}>
            <span className="aiws-session-kind-icon" aria-hidden="true">{k.icon}</span>
            <span><b>{k.name}</b><small className="aiws-muted">{k.help}</small></span>
          </button>
        ))}
      </div>
      {problem && <div className="aiws-error" role="alert">{problem}</div>}
      {active.length > 0 && <b className="aiws-session-section">{t('aiworkspace.session.links.active', { count: active.length })}</b>}
      <ul className="aiws-session-list aiws-session-invites">
        {active.map((i) => {
          const state = revoking[i.invite_id]
          return (
            <li key={i.invite_id} data-testid={`aiws-session-invite-${i.kind}`} data-link={sessionLink(welcome, i.token)}>
              <span className="aiws-grow">{label(i)}</span>
              {copied === i.invite_id && <span className="aiws-session-copied" role="status">{t('aiworkspace.session.links.copied')}</span>}
              <button type="button" className="aiws-tool aiws-tool-text" aria-label={t('aiworkspace.session.links.copy')} data-testid="aiws-session-invite-copy" onClick={() => { void copy(i) }}><Copy size={15} aria-hidden="true" /><span>{t('aiworkspace.session.links.copyShort')}</span></button>
              <button type="button" className="aiws-tool aiws-tool-text is-danger" data-testid="aiws-session-invite-revoke" disabled={state === true} onClick={() => { void revoke(i.invite_id) }}>{t('aiworkspace.session.links.revoke')}</button>
              {i.kind === 'pt' && <small className="aiws-session-trust">{t('aiworkspace.session.links.prompterTrust')}</small>}
              {manual === i.invite_id && (
                <label className="aiws-session-manual">{t('aiworkspace.session.links.copyManually')}
                  <input readOnly value={sessionLink(welcome, i.token)} data-testid="aiws-session-invite-link" ref={(el) => { if (el && document.activeElement !== el) { el.focus(); el.select() } }} onFocus={(event) => event.currentTarget.select()} />
                </label>
              )}
              {typeof state === 'string' && <div className="aiws-error" role="alert">{t('aiworkspace.session.links.revokeFailed', { detail: state })}</div>}
            </li>
          )
        })}
      </ul>
      <SessionReadersOf channel={channel} initial={welcome.session.readers_of} editable={welcome.role === 'presenter' || welcome.role === 'owner'} />
    </LiveDialog>
  )
}
