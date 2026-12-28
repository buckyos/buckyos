/* eslint-disable react-refresh/only-export-components -- the panel and the address it opens */
/* "开公开课" (第四期规划 §3.1, Q03, Q13): a session of a presentation path — a room with its own links, recorded from
 * the start, on the Workspace's own host. The room's policy is set here (guest interaction, voice, the audience it
 * expects) and who may come in without a link (UI 框架 PRD Q19: the readers of an object, by default the canvas of the
 * path's first step); the courseware's earlier sessions are listed below it (§8: 历次演示). */

import { useEffect, useState } from 'react'
import { describeError } from '../api/session'
import type { Transport } from '../api/transport'
import { openWorkspacePage } from '../launch'
import { workspacePageUrl, workspaceSlug } from '../links'
import type { WorkspaceStore } from '../state/store'
import { useAiwsText } from '../useAiwsText'
import { entityLabel } from '../ui/sources/dataOps'
import { createSession, listSessions } from './api'
import { ReadersOfRow } from './ReadersOf'
import type { ReadersOf, SessionInfo, SpeakPolicy } from './types'
import { STATE_KEY } from './labels'

/** The permission object as this window's outline names it (the service names it once the room exists). */
function localReadersOf(store: WorkspaceStore, entityId: string): ReadersOf {
  if (entityId === 'root') return { entity_id: 'root', path: '/', title: null, type_id: null, kind: 'workspace', alive: true }
  const e = store.outline.get(entityId)
  return e && !e.deleted
    ? { entity_id: entityId, path: null, title: entityLabel(e), type_id: e.type_id, kind: e.kind ?? null, alive: true }
    : { entity_id: entityId, path: null, title: null, type_id: null, kind: null, alive: false }
}

/** A session's address: the Workspace's own page with `?session=`. */
export function sessionPageUrl(store: WorkspaceStore, sessionId: string): string {
  const info = store.session.info()
  const page = workspacePageUrl((info as { public_base?: string | null }).public_base ?? null, info.title) ?? `${window.location.origin}/${workspaceSlug(info.title)}`
  return `${page}?session=${encodeURIComponent(sessionId)}`
}

/** `firstSurfaceId`: the canvas of the path's first playable step — the default permission object (Q19). */
export function StartSessionPanel({ store, transport, pathId, title, firstSurfaceId, disabled, onStarted, onCancel }: { store: WorkspaceStore; transport: Transport; pathId: string; title: string; firstSurfaceId: string | null; disabled: boolean; onStarted: () => void; onCancel: () => void }) {
  const { t } = useAiwsText()
  // a choice holds for the path it was made on; another path starts from its own first canvas
  const [picked, setPicked] = useState<{ pathId: string; entityId: string } | null>(null)
  const readersOf = picked?.pathId === pathId ? picked.entityId : firstSurfaceId ?? 'root'
  const [name, setName] = useState(title)
  const [guests, setGuests] = useState(false)
  const [voice, setVoice] = useState(true)
  // “小班课” (多人发言 §2 裁决 5): a preset of the two speaking settings, nothing kept of its own
  const [speak, setSpeak] = useState<SpeakPolicy>('granted')
  const [speakMode, setSpeakMode] = useState<'auto' | 'manual'>('manual')
  const small = speak === 'all' && speakMode === 'auto'
  const [expected, setExpected] = useState(50)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const go = async () => {
    setBusy(true)
    setError(null)
    try {
      const { session } = await createSession(transport, { workspace_id: store.session.workspaceId, path_id: pathId, title: name.trim() || title, policy: { guest_interact: guests, voice, expected_audience: expected, speak, speak_mode: speakMode }, readers_of: readersOf })
      await openWorkspacePage(sessionPageUrl(store, session.session_id), { newTab: true })
      onStarted()
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="aiws-session-create" data-testid="aiws-session-create">
      <div className="aiws-muted">{t('aiworkspace.session.create.help')}</div>
      <label className="aiws-inline-form">{t('aiworkspace.session.create.title')}
        <input data-testid="aiws-session-create-title" value={name} maxLength={256} onChange={(event) => setName(event.target.value)} />
      </label>
      <label className="aiws-check"><input type="checkbox" data-testid="aiws-session-create-guests" checked={guests} onChange={(event) => setGuests(event.target.checked)} />{t('aiworkspace.session.create.guests')}</label>
      <label className="aiws-check"><input type="checkbox" data-testid="aiws-session-create-voice" checked={voice} onChange={(event) => setVoice(event.target.checked)} />{t('aiworkspace.session.create.voice')}</label>
      {voice && (
        <>
          <label className="aiws-check" title={t('aiworkspace.session.create.smallHelp')}>
            <input type="checkbox" data-testid="aiws-session-create-small" checked={small} onChange={(event) => { setSpeak(event.target.checked ? 'all' : 'granted'); setSpeakMode(event.target.checked ? 'auto' : 'manual') }} />
            {t('aiworkspace.session.create.small')}<span className="aiws-muted">{t('aiworkspace.session.create.smallHelp')}</span>
          </label>
          <details className="aiws-session-create-speak">
            <summary>{t('aiworkspace.session.create.speakSettings')}</summary>
            <label className="aiws-inline-form">{t('aiworkspace.session.create.speak')}
              <select data-testid="aiws-session-create-speak" value={speak} onChange={(event) => setSpeak(event.target.value === 'all' ? 'all' : 'granted')}>
                <option value="granted">{t('aiworkspace.session.create.speakGranted')}</option>
                <option value="all">{t('aiworkspace.session.create.speakAll')}</option>
              </select>
            </label>
            <label className="aiws-inline-form">{t('aiworkspace.session.create.speakMode')}
              <select data-testid="aiws-session-create-speak-mode" value={speakMode} onChange={(event) => setSpeakMode(event.target.value === 'auto' ? 'auto' : 'manual')}>
                <option value="manual">{t('aiworkspace.session.voice.mode.manual')}</option>
                <option value="auto">{t('aiworkspace.session.voice.mode.auto')}</option>
              </select>
            </label>
          </details>
        </>
      )}
      <label className="aiws-inline-form">{t('aiworkspace.session.create.expected')}
        <input type="number" min={1} max={10000} value={expected} onChange={(event) => setExpected(Math.max(1, Math.min(10000, Number(event.target.value) || 1)))} />
      </label>
      <ReadersOfRow value={localReadersOf(store, readersOf)} onPick={(entityId) => setPicked({ pathId, entityId })} busy={busy} />
      {error && <div className="aiws-error" role="alert">{t('aiworkspace.session.create.failed', { detail: error })}</div>}
      <div className="aiws-dialog-actions">
        <button type="button" className="is-primary" data-testid="aiws-session-create-go" disabled={disabled || busy} onClick={() => { void go() }}>{busy ? t('aiworkspace.session.create.creating') : t('aiworkspace.session.create.go')}</button>
        <button type="button" disabled={busy} onClick={onCancel}>{t('aiworkspace.common.cancel')}</button>
      </div>
      <SessionHistory store={store} transport={transport} />
    </div>
  )
}

/** The sessions of this courseware the caller may see (§8): live ones to rejoin, saved ones to replay. */
export function SessionHistory({ store, transport }: { store: WorkspaceStore; transport: Transport }) {
  const { t, dateTime } = useAiwsText()
  const [sessions, setSessions] = useState<SessionInfo[] | null>(null)
  useEffect(() => {
    let live = true
    listSessions(transport, store.session.workspaceId).then((s) => { if (live) setSessions(s) }, () => { if (live) setSessions([]) })
    return () => { live = false }
  }, [store, transport])
  if (!sessions || sessions.length === 0) return null
  return (
    <div className="aiws-session-history" data-testid="aiws-session-history">
      <b>{t('aiworkspace.session.create.history')}</b>
      <ul className="aiws-session-list">
        {sessions.map((s) => (
          <li key={s.session_id} data-testid={`aiws-session-history-${s.session_id}`}>
            <span className="aiws-grow">{s.title}</span>
            <span className="aiws-muted">{t(STATE_KEY[s.state])} · {dateTime(s.created_at)}</span>
            {s.state !== 'expired' && <button type="button" onClick={() => { void openWorkspacePage(sessionPageUrl(store, s.session_id), { newTab: true }) }}>{s.state === 'archived' || s.state === 'ended' ? t('aiworkspace.session.create.replay') : t('aiworkspace.session.create.open')}</button>}
          </li>
        ))}
      </ul>
    </div>
  )
}
