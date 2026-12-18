/* A session's page (第四期规划 §1, §3, §4): `https://aiws-<source>.<zone>/<slug>?session=<id>#k=<link>` — the same
 * host as the source Workspace. The link names how this terminal is in the room: an audience link joins with the
 * visitor's own identity (an account, an External DID or a guest), a display link shows the public picture, a prompter
 * link drives the stage; without a link the presenter, the owner or a joined participant comes back. The page opens
 * the run Workspace and the session channel, then shows the room for the role — or, once the session has ended, its
 * replay and what people say about it. */

import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { LogIn, LogOut } from 'lucide-react'
import '../aiworkspace.css'
import '../presentation/presentation.css'
import '../presentation/live.css'
import '../ui/permissions/permissions.css'
import './session.css'
import { AiwsClient } from '../api/client'
import { describeError, OnlineWorkspaceSession } from '../api/session'
import { LinkTransport, resolveTransport, type Transport } from '../api/transport'
import type { KeyedContent, ShowPathPayload } from '../api/types'
import { loadCore } from '../api/wasm'
import { loginUrl, WORKSPACE_ROUTE, zoneOrigin } from '../links'
import { randomId } from '../api/ids'
import { StoreContext, useOutlineVersion, WorkspaceUiContext, type WorkspaceUi } from '../state/hooks'
import { WorkspaceStore } from '../state/store'
import { BlockHost } from '../ui/blocks/BlockHost'
import { registerDefaultBlocks } from '../ui/blocks/registerAll'
import { registerClassroomBlocks } from '../ui/classroom/register'
import { LiveBrand } from '../presentation/shell'
import { WorkspaceRoot } from '../ui/window'
import { useAiwsText } from '../useAiwsText'
import { linkOfHash, SessionApi } from './api'
import { SessionChannel, type Purpose, type Welcome } from './channel'
import { SessionContext, type SessionUi } from './context'
import { RoomModel } from './room'
import { AudienceRoom, PresenterRoom, PrompterRoom, type RoomProps } from './Rooms'
import { ReplayRoom } from './ReplayRoom'
import type { SessionInfo } from './types'

const TERMINAL_KEY = 'aiworkspace.session-terminal'
const NAME_KEY = 'aiworkspace.session-name'

/** This tab's terminal id (Q05: control belongs to one terminal; a reload is the same terminal). */
function terminalId(): string {
  try {
    const kept = window.sessionStorage.getItem(TERMINAL_KEY)
    if (kept) return kept
    const id = randomId('tm')
    window.sessionStorage.setItem(TERMINAL_KEY, id)
    return id
  } catch {
    return randomId('tm')
  }
}

function keptName(): string {
  try { return window.localStorage.getItem(NAME_KEY) ?? '' } catch { return '' }
}

type Phase =
  | { kind: 'starting' }
  | { kind: 'gate'; info: SessionInfo | null }
  | { kind: 'joining' }
  | { kind: 'ready'; welcome: Welcome; store: WorkspaceStore; path: ShowPathPayload }
  | { kind: 'failed'; detail: string }
  /** This terminal left the room; the class goes on without it. */
  | { kind: 'left'; title: string; guest: boolean }

export function SessionPage({ sessionId }: { sessionId: string }) {
  const { t } = useAiwsText()
  const [link] = useState(() => linkOfHash(window.location.hash))
  const transport = useMemo<Transport | null>(() => {
    if (link && (link.startsWith('dt_') || link.startsWith('pt_'))) return new LinkTransport(link)
    const a = resolveTransport()
    return a.ok ? a.transport : null
  }, [link])
  // a fresh one when this terminal comes back: joining spends the audience link of the last one
  const [api, setApi] = useState(() => (transport ? new SessionApi(transport, sessionId, link) : null))
  const [phase, setPhase] = useState<Phase>(() => !api ? { kind: 'failed', detail: t('aiworkspace.session.page.noTransport') } : link?.startsWith('dt_') || link?.startsWith('pt_') ? { kind: 'joining' } : { kind: 'starting' })
  const [channel, setChannel] = useState<SessionChannel | null>(null)
  const [root, setRoot] = useState<HTMLDivElement | null>(null)
  const leave = useCallback((welcome: Welcome) => {
    setChannel(null)
    setPhase({ kind: 'left', title: welcome.session.title, guest: welcome.level === 'guest' })
  }, [])
  const rejoin = () => {
    if (transport) setApi(new SessionApi(transport, sessionId, link))
    setPhase(link?.startsWith('dt_') || link?.startsWith('pt_') ? { kind: 'joining' } : { kind: 'starting' })
  }

  // who is this: a known member answers session.get; a link visitor passes the gate first (the gesture unlocks sound)
  useEffect(() => {
    if (!api || phase.kind !== 'starting') return
    let live = true
    api.get().then(
      (info) => { if (live) setPhase(info.role === 'audience' && info.state !== 'ended' && info.state !== 'archived' ? { kind: 'gate', info } : { kind: 'joining' }) },
      () => {
        if (!live) return
        if (link) { setPhase({ kind: 'gate', info: null }); return }
        // without a link, a member who has not signed into this host yet signs in and comes back
        void signedOut(transport).then((out) => {
          if (!live) return
          if (out) window.location.replace(loginUrl())
          else setPhase({ kind: 'failed', detail: t('aiworkspace.session.page.notInvited') })
        })
      },
    )
    return () => { live = false }
  }, [api, transport, link, t, phase.kind])

  // joining: the channel, then the run Workspace
  useEffect(() => {
    if (phase.kind !== 'joining' || !api || !transport) return
    let live = true
    const purpose: Purpose = link?.startsWith('dt_') ? 'display' : link?.startsWith('pt_') ? 'prompter' : 'audience'
    void (async () => {
      let opened: WorkspaceStore | null = null
      try {
        const known = purpose === 'audience' ? await api.get().catch(() => null) : null
        const ch = new SessionChannel(api, known?.role === 'presenter' || known?.role === 'owner' ? 'presenter' : purpose, terminalId(), keptName() || undefined)
        const welcome = await ch.open()
        registerDefaultBlocks()
        registerClassroomBlocks()
        const client = new AiwsClient(transport)
        const [core, session] = await Promise.all([loadCore(), OnlineWorkspaceSession.open(client, welcome.session.workspace_id)])
        opened = new WorkspaceStore(session, core)
        await opened.outline.reload()
        const path = (await opened.session.read<KeyedContent<ShowPathPayload>>(welcome.session.path_id)).content.payload
        if (!live) { ch.close(); void opened.dispose(); return }
        setChannel(ch)
        setPhase({ kind: 'ready', welcome, store: opened, path })
      } catch (error) {
        if (opened) void opened.dispose()
        if (live) setPhase({ kind: 'failed', detail: describeError(error) })
      }
    })()
    return () => { live = false }
  }, [phase.kind, api, transport, link])
  useEffect(() => () => { channel?.close() }, [channel])
  useEffect(() => () => { if (phase.kind === 'ready') void phase.store.dispose() }, [phase])

  return (
    <div ref={setRoot} className="aiws-root aiws-session-page aiws-live-theme cp-theme-dark" data-testid="aiws-session-page" data-phase={phase.kind}>
      <WorkspaceRoot.Provider value={root}>
      {phase.kind === 'starting' && <div className="aiws-session-center aiws-muted">{t('aiworkspace.session.page.opening')}</div>}
      {phase.kind === 'joining' && <div className="aiws-session-center aiws-muted">{t('aiworkspace.session.page.joining')}</div>}
      {phase.kind === 'failed' && (
        <div className="aiws-session-center">
          <div className="aiws-session-gate aiws-live-float" role="alert" data-testid="aiws-session-failed">
            <LiveBrand />
            <b className="aiws-session-gate-title">{t('aiworkspace.session.page.failedTitle')}</b>
            <span>{phase.detail}</span>
            <div className="aiws-session-gate-actions">
              {api && <button type="button" onClick={rejoin}>{t('aiworkspace.common.retry')}</button>}
              <a href={`${zoneOrigin()}${WORKSPACE_ROUTE}`}>{t('aiworkspace.session.leave.workspaces')}</a>
            </div>
          </div>
        </div>
      )}
      {phase.kind === 'left' && (
        <div className="aiws-session-center">
          <div className="aiws-session-gate aiws-live-float" data-testid="aiws-session-left">
            <LiveBrand />
            <b className="aiws-session-gate-title" dir="auto">{phase.title}</b>
            <span className="aiws-muted">{t('aiworkspace.session.leave.done')}</span>
            <div className="aiws-session-gate-actions">
              <button type="button" className="is-primary" data-testid="aiws-session-rejoin" onClick={rejoin}><LogIn size={16} aria-hidden="true" />{t('aiworkspace.session.leave.rejoin')}</button>
              {!phase.guest && <a href={`${zoneOrigin()}${WORKSPACE_ROUTE}`} data-testid="aiws-session-workspaces"><LogOut size={16} aria-hidden="true" />{t('aiworkspace.session.leave.workspaces')}</a>}
            </div>
          </div>
        </div>
      )}
      {phase.kind === 'gate' && transport && <JoinGate info={phase.info} transport={transport} onJoin={(name) => {
        try { if (name) window.localStorage.setItem(NAME_KEY, name) } catch { /* not kept */ }
        setPhase({ kind: 'joining' })
      }} />}
      {phase.kind === 'ready' && channel && <Room welcome={phase.welcome} store={phase.store} path={phase.path} channel={channel} onLeave={() => leave(phase.welcome)} />}
      </WorkspaceRoot.Provider>
    </div>
  )
}

/** A visitor of the Zone host without an account session on it (a link token is no sign-in). */
async function signedOut(transport: Transport | null): Promise<boolean> {
  return !!transport && transport.mode === 'zone' && !(transport instanceof LinkTransport) && await transport.isGuest()
}

/** Before joining: the room's name and, for a visitor, the name to show; the button is the gesture browsers want
 * before they play sound (§7.3.1). A visitor who is not signed in may sign in first and join with the account (Q03). */
function JoinGate({ info, transport, onJoin }: { info: SessionInfo | null; transport: Transport; onJoin: (name: string) => void }) {
  const { t } = useAiwsText()
  const [name, setName] = useState(keptName)
  const [guest, setGuest] = useState(false)
  useEffect(() => {
    let live = true
    void signedOut(transport).then((out) => { if (live) setGuest(out) })
    return () => { live = false }
  }, [transport])
  return (
    <div className="aiws-session-center">
      <form className="aiws-session-gate aiws-live-float" data-testid="aiws-session-gate" onSubmit={(event) => {
        event.preventDefault()
        // a room where everyone speaks asks for the microphone with this click (多人发言 §4.8); a refusal is mute mode
        if (info?.voice && info.speak === 'all' && info.my_speak) void navigator.mediaDevices?.getUserMedia({ audio: true }).then((s) => s.getTracks().forEach((track) => track.stop()), () => undefined)
        onJoin(name.trim())
      }}>
        <LiveBrand />
        <b className="aiws-session-gate-title" dir="auto">{info?.title ?? t('aiworkspace.session.page.publicClass')}</b>
        {info?.state === 'prepared' && <span className="aiws-muted">{t('aiworkspace.session.page.notStarted')}</span>}
        <label className="aiws-session-field">{t('aiworkspace.session.page.yourName')}
          <input autoComplete="nickname"  data-testid="aiws-session-name" value={name} maxLength={64} onChange={(event) => setName(event.target.value)} placeholder={t('aiworkspace.session.page.namePlaceholder')} />
        </label>
        <button type="submit" className="is-primary" data-testid="aiws-session-join">{t('aiworkspace.session.page.join')}</button>
        {guest && (
          <div className="aiws-session-gate-signin">
            <span className="aiws-muted">{t('aiworkspace.session.page.guestHint')}</span>
            <button type="button" data-testid="aiws-session-signin" onClick={() => { window.location.assign(loginUrl()) }}>{t('aiworkspace.session.page.signIn')}</button>
          </div>
        )}
      </form>
    </div>
  )
}

function Room({ welcome, store, path, channel, onLeave }: { welcome: Welcome; store: WorkspaceStore; path: ShowPathPayload; channel: SessionChannel; onLeave: () => void }) {
  const [model] = useState(() => new RoomModel(welcome.session, welcome.controller))
  useEffect(() => model.attach(channel), [model, channel])
  const snap = useSyncExternalStore(model.subscribe, model.snapshot)
  const [following, setFollowingState] = useState(true)
  const watcher = welcome.role === 'audience' || welcome.role === 'display'
  const setFollowing = useCallback((on: boolean) => { setFollowingState(on); if (watcher) channel.follow(on) }, [channel, watcher])
  const ui = useMemo<SessionUi>(() => ({
    sessionId: welcome.session.session_id,
    role: welcome.role,
    principal: welcome.principal,
    level: welcome.level,
    info: welcome.session,
    channel,
    myFeeds: welcome.session.my_feeds ?? {},
    mayInteract: welcome.role !== 'display' && (welcome.level !== 'guest' || welcome.session.guest_interact),
    replay: false,
    room: model,
    following: () => following,
    tRel: () => channel.tRel(),
    media: { get: (id) => model.media(id), subscribe: model.subscribe, speed: () => 1 },
    answerSheet: null,
  }), [welcome, channel, model, following])
  const ended = snap.state === 'ended' || snap.state === 'archived' || welcome.session.state === 'expired'
  const props: RoomProps = { store, path, channel, welcome, model, snap, following, setFollowing, onLeave }
  return (
    <SessionContext.Provider value={ui}>
      <StoreContext.Provider value={store}>
        <StageUi store={store}>
          {ended ? (welcome.role === 'display' || welcome.role === 'prompter'
            ? <ClassOver welcome={welcome} />
            : <ReplayRoom store={store} path={path} channel={channel} welcome={welcome} roomState={welcome.session.state === 'expired' ? 'expired' : snap.state} onLeave={onLeave} />)
            : welcome.role === 'presenter' || welcome.role === 'owner' ? <PresenterRoom {...props} />
            : welcome.role === 'prompter' ? <PrompterRoom {...props} />
            : <AudienceRoom {...props} />}
        </StageUi>
      </StoreContext.Provider>
    </SessionContext.Provider>
  )
}

/** A display or a prompter after the class: nothing to show or to drive any more. */
function ClassOver({ welcome }: { welcome: Welcome }) {
  const { t } = useAiwsText()
  return (
    <div className="aiws-session-center">
      <div className="aiws-session-gate aiws-live-float" data-testid="aiws-session-over" role="status">
        <LiveBrand />
        <b className="aiws-session-gate-title" dir="auto">{welcome.session.title}</b>
        <span className="aiws-muted">{t('aiworkspace.session.page.over')}</span>
      </div>
    </div>
  )
}

/** The view context Blocks on stage need (no annotations, no navigation away from the stage). */
function StageUi({ store, children }: { store: WorkspaceStore; children: React.ReactNode }) {
  const outlineVersion = useOutlineVersion()
  const ui = useMemo<WorkspaceUi>(() => {
    const entities = store.outline.all()
    return {
      entities, byId: new Map(entities.map((e) => [e.entity_id, e])), annotations: [], openEntity: () => undefined, annotate: null,
      activeAnnotation: null, setActiveAnnotation: () => undefined, annotationFilter: null, showAnnotations: () => undefined,
      renderCell: (cellId, depth) => <div className="aiws-embedded"><BlockHost cellId={cellId} mode="view" view="source" depth={depth} /></div>,
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- outlineVersion is the invalidation signal
  }, [store, outlineVersion])
  return <WorkspaceUiContext.Provider value={ui}>{children}</WorkspaceUiContext.Provider>
}
