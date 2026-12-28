/* After the class (第四期规划 §3.2, §7, §8; 演示 UI 改版 H): the replay at the session's own address — play, pause, speed,
 * seek, the steps as chapters — with the recorded voice on the same time line, the owner's save / access / delete, and
 * what people say: comments of the session, moments at a point of the replay, ratings for the presenter. The replay
 * renders the recorded state only (§7.2): its Blocks read the rebuilt Workspace, nothing is written or run. */

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { LogOut, PanelRight, Pause, Play, Shield, Star, Trash2 } from 'lucide-react'
import { AiwsClient } from '../api/client'
import { describeError, OnlineWorkspaceSession } from '../api/session'
import type { ShowPathPayload } from '../api/types'
import { loadCore } from '../api/wasm'
import { clockText } from '../presentation/clock'
import { ConfirmAction, LiveBrand, LiveDialog, LiveShell, Tool, useLiveLayout } from '../presentation/shell'
import { StoreContext } from '../state/hooks'
import { WorkspaceStore } from '../state/store'
import { useAiwsText } from '../useAiwsText'
import type { SessionChannel, Welcome } from './channel'
import { SessionContext, useSession, type SessionUi } from './context'
import { LiveStage } from './LiveStage'
import { SessionReadersOf } from './ReadersOf'
import { loadReplay, ReplayEngine, replaySession } from './replay'
import type { RoomSnapshot } from './room'
import { useSteps } from './steps'
import type { SessionInfo, SessionPost } from './types'
import { STATE_KEY } from './labels'

const SPEEDS = [0.5, 1, 1.5, 2]
const NOTHING = () => () => undefined
const ZERO = () => 0

/** The playhead: a clock that runs at a speed while playing. */
class Playhead {
  private at = 0
  private startedAt: number | null = null
  speed = 1
  readonly duration: number
  private readonly listeners = new Set<() => void>()
  private version = 0
  constructor(duration: number) { this.duration = duration }
  subscribe = (l: () => void) => { this.listeners.add(l); return () => { this.listeners.delete(l) } }
  snapshot = () => this.version
  private changed() { this.version += 1; for (const l of [...this.listeners]) l() }
  now(): number {
    if (this.startedAt === null) return this.at
    return Math.min(this.duration, this.at + (performance.now() - this.startedAt) * this.speed)
  }
  get playing(): boolean { return this.startedAt !== null }
  play() { if (this.startedAt === null) { if (this.at >= this.duration) this.at = 0; this.startedAt = performance.now(); this.changed() } }
  pause() { if (this.startedAt !== null) { this.at = this.now(); this.startedAt = null; this.changed() } }
  seek(t: number) { this.at = Math.max(0, Math.min(this.duration, t)); if (this.startedAt !== null) this.startedAt = performance.now(); this.changed() }
  setSpeed(s: number) { this.at = this.now(); if (this.startedAt !== null) this.startedAt = performance.now(); this.speed = s; this.changed() }
  tick() { if (this.startedAt !== null) { if (this.now() >= this.duration) this.pause(); else this.changed() } }
}

interface Loaded { engine: ReplayEngine; store: WorkspaceStore; head: Playhead }

export function ReplayRoom({ path, channel, welcome, roomState, onLeave }: { store: WorkspaceStore; path: ShowPathPayload; channel: SessionChannel; welcome: Welcome; roomState: SessionInfo['state']; onLeave: () => void }) {
  const { t, dateTime } = useAiwsText()
  const live = useSession()!
  const rootRef = useRef<HTMLDivElement>(null)
  const layout = useLiveLayout(rootRef)
  const [replay, setReplay] = useState<Loaded | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const [dialog, setDialog] = useState<'none' | 'delete' | 'access'>('none')
  const [sideChoice, setSideChoice] = useState<boolean | null>(null)
  const [saving, setSaving] = useState(false)
  // what the room knows now (the welcome may be from before the end)
  const [saved, setSaved] = useState(false)
  const [fresh, setFresh] = useState<SessionInfo | null>(null)
  const [look, setLook] = useState(0)
  const known = fresh && fresh.state !== 'live' && fresh.state !== 'prepared' ? fresh.state : null
  const state: SessionInfo['state'] = saved ? 'archived' : known ?? (roomState === 'live' || roomState === 'prepared' ? 'ended' : roomState)
  useEffect(() => {
    let alive = true
    channel.api.get().then((info) => { if (alive) setFresh(info) }, () => undefined)
    return () => { alive = false }
  }, [channel, saved, look])
  useEffect(() => {
    if (state !== 'ended') return
    const again = () => { if (document.visibilityState === 'visible') setLook((n) => n + 1) }
    const timer = window.setInterval(again, 15_000)
    window.addEventListener('focus', again)
    document.addEventListener('visibilitychange', again)
    return () => { window.clearInterval(timer); window.removeEventListener('focus', again); document.removeEventListener('visibilitychange', again) }
  }, [state])
  const info = fresh ?? welcome.session
  useEffect(() => {
    let alive = true
    let made: Loaded | null = null
    void (async () => {
      try {
        const client = new AiwsClient(channel.api.transport)
        const [core, data, direct] = await Promise.all([loadCore(), loadReplay(channel.api, client), OnlineWorkspaceSession.open(client, welcome.session.workspace_id)])
        const engine = new ReplayEngine(core, welcome.principal, data)
        const store = new WorkspaceStore(replaySession(direct, engine), core)
        await store.outline.reload()
        engine.onReset(() => { void store.outline.reload().then(() => store.versions.bump(['any', 'outline'])) })
        made = { engine, store, head: new Playhead(engine.duration) }
        if (alive) setReplay(made)
        else { void store.dispose(); engine.dispose() }
      } catch (error) {
        if (alive) setProblem(describeError(error))
      }
    })()
    return () => { alive = false; if (made) { void made.store.dispose(); made.engine.dispose() } }
  }, [channel, welcome])

  const head = replay?.head ?? null
  useSyncExternalStore(head?.subscribe ?? NOTHING, head?.snapshot ?? ZERO)
  const now = head?.now() ?? 0
  const timeRef = useRef(0)
  useEffect(() => { if (!replay) return; timeRef.current = now; replay.engine.seek(replay.engine.seqAt(now)) }, [replay, now])
  useEffect(() => {
    if (!head) return
    let raf = 0
    const loop = () => { head.tick(); raf = requestAnimationFrame(loop) }
    raf = requestAnimationFrame(loop)
    return () => cancelAnimationFrame(raf)
  }, [head])
  const marks = useMemo(() => replay?.engine.marks().filter((m) => m.kind === 'step') ?? [], [replay])
  const snap = replay ? replay.engine.roomAt(now, 'archived') : null

  const owner = welcome.session.owner_actions === true || welcome.principal === welcome.session.owner
  const manages = (welcome.role === 'presenter' || welcome.role === 'owner') && state !== 'expired'
  const side = sideChoice ?? !layout.short
  const save = async () => {
    setSaving(true)
    try { await channel.call('session.save', {}); setSaved(true); setProblem(null) } catch (e) { setProblem(describeError(e)) } finally { setSaving(false) }
  }
  const expiry = state === 'ended' && info.expires_at
    ? <span className="aiws-session-expiry" data-testid="aiws-session-replay-expiry">{t('aiworkspace.session.replay.unsaved', { at: dateTime(info.expires_at) })}</span> : null

  const top = (
    <>
      <LiveBrand />
      <b className="aiws-session-title-text" dir="auto" title={welcome.session.title}>{welcome.session.title}</b>
      <span className={`aiws-session-state is-${state}`} data-testid="aiws-session-replay-state">{t(STATE_KEY[state])}</span>
      {info.archive && !info.archive.complete && <span className="aiws-session-state is-warning" data-testid="aiws-session-incomplete">{t('aiworkspace.session.replay.incomplete')}</span>}
      {!layout.phone && expiry}
      <span className="aiws-grow" />
      {owner && state === 'ended' && <button type="button" className="is-primary" data-testid="aiws-session-save" disabled={saving} onClick={() => { void save() }}>{layout.phone ? t('aiworkspace.common.save') : t('aiworkspace.session.replay.save')}</button>}
      {manages && <Tool label={t('aiworkspace.session.replay.access')} icon={<Shield size={17} />} testId="aiws-session-replay-access" onClick={() => setDialog('access')} />}
      {owner && <Tool label={t('aiworkspace.session.replay.delete')} icon={<Trash2 size={17} />} testId="aiws-session-delete" className="is-danger" onClick={() => setDialog('delete')} />}
      <button type="button" className="aiws-tool aiws-tool-text" data-testid="aiws-session-leave" onClick={onLeave}><LogOut size={16} aria-hidden="true" className="aiws-live-flip" /><span>{t('aiworkspace.session.leave.short')}</span></button>
    </>
  )
  const current = marks.reduce((at, m, i) => (m.t <= now ? i : at), -1)
  const sidePanel = (
    <div className="aiws-session-replay-side">
      {layout.phone && expiry}
      <section className="aiws-session-chapters" aria-label={t('aiworkspace.session.replay.chapters')} data-testid="aiws-session-chapters">
        <b className="aiws-session-section">{t('aiworkspace.session.replay.chapters')}</b>
        {marks.length === 0 ? <p className="aiws-muted aiws-session-nothing">{replay ? t('aiworkspace.session.replay.noChapters') : t('aiworkspace.session.replay.loading')}</p> : (
          <ol>
            {marks.map((m, i) => (
              <li key={`${m.t}-${i}`}>
                <button type="button" className={i === current ? 'is-on' : undefined} aria-current={i === current ? 'step' : undefined} data-testid="aiws-session-chapter" onClick={() => head?.seek(m.t)}>
                  <span className="aiws-session-chapter-n">{i + 1}</span><span className="aiws-session-chapter-title">{m.label}</span><time>{clockText(m.t)}</time>
                </button>
              </li>
            ))}
          </ol>
        )}
      </section>
      <PostsPanel channel={channel} owner={owner} timeRef={timeRef} />
    </div>
  )
  return (
    <LiveShell rootRef={rootRef} layout={layout} className="aiws-session-room is-replay" stage={path.stage}
      data={{ 'data-testid': 'aiws-session-replay', 'data-state': state }}
      top={top} bottomLabel={t('aiworkspace.session.replay.timeline')} bottomTestId={replay && snap ? 'aiws-session-timeline' : undefined}
      bottom={replay && snap ? <Timeline loaded={replay} path={path} snap={snap} now={now} live={live} channel={channel} side={side} setSide={setSideChoice} />
        : <span className="aiws-muted">{problem ? '' : t('aiworkspace.session.replay.loading')}</span>}
      side={sidePanel} sideOpen={side} sideLabel={t('aiworkspace.session.replay.chapters')}
      over={problem && <div className="aiws-session-problem aiws-live-float" role="alert" data-testid="aiws-session-replay-problem">{problem}<button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.common.close')} onClick={() => setProblem(null)}>×</button></div>}
      extra={<>
        {dialog === 'delete' && <ConfirmAction title={t('aiworkspace.session.replay.delete')} body={t('aiworkspace.session.replay.deleteConfirm')} action={t('aiworkspace.common.delete')} testId="aiws-session-delete-confirm"
          onClose={() => setDialog('none')} run={async () => { try { await channel.call('session.delete', {}); window.location.reload(); return null } catch (e) { return describeError(e) } }} />}
        {dialog === 'access' && (
          <LiveDialog title={t('aiworkspace.session.replay.access')} testId="aiws-session-replay-access-panel" onClose={() => setDialog('none')}>
            <SessionReadersOf channel={channel} initial={info.readers_of} editable />
          </LiveDialog>
        )}
      </>}>
      {replay && snap ? <ReplayStage loaded={replay} path={path} snap={snap} live={live} />
        : <div className="aiws-session-center aiws-muted">{problem ? '' : t('aiworkspace.session.replay.loading')}</div>}
    </LiveShell>
  )
}

/** The rebuilt stage under the playhead, with the recorded voice at its offset (§7.3.3). */
function ReplayStage({ loaded, path, snap, live }: { loaded: Loaded; path: ShowPathPayload; snap: RoomSnapshot; live: SessionUi }) {
  const { engine, store, head } = loaded
  const steps = useSteps(store, path)
  const voice = useMemo(() => engine.voiceSegments(), [engine])
  const audio = useRef<HTMLAudioElement | null>(null)
  const [audioUrl, setAudioUrl] = useState<{ objectId: string; url: string } | null>(null)
  const now = head.now()
  const segment = voice.find((s) => now >= s.start && now < s.end) ?? null
  useEffect(() => {
    if (!segment || audioUrl?.objectId === segment.objectId) return
    let alive = true
    store.session.fetchAsset(segment.objectId).then((blob) => { if (alive) setAudioUrl({ objectId: segment.objectId, url: URL.createObjectURL(blob) }) }, () => undefined)
    return () => { alive = false }
  }, [segment, audioUrl, store])
  useEffect(() => () => { if (audioUrl) URL.revokeObjectURL(audioUrl.url) }, [audioUrl])
  useEffect(() => {
    const el = audio.current
    if (!el || !segment || audioUrl?.objectId !== segment.objectId) { el?.pause(); return }
    const want = (now - segment.start) / 1000
    if (Math.abs(el.currentTime - want) > 0.3) el.currentTime = want
    el.playbackRate = head.speed
    if (head.playing && el.paused) void el.play().catch(() => undefined)
    if (!head.playing && !el.paused) el.pause()
  })
  const ui = useMemo<SessionUi>(() => ({
    ...live, replay: true, mayInteract: false, room: null, following: () => true, tRel: () => head.now(),
    media: { get: (id) => engine.mediaAt(head.now(), id), subscribe: head.subscribe, speed: () => (head.playing ? head.speed : 0) },
  }), [live, engine, head])
  return (
    <SessionContext.Provider value={ui}>
      <StoreContext.Provider value={store}>
        <LiveStage store={store} path={path} steps={steps} snap={snap} channel={null} presenter={false} />
        <audio ref={audio} src={audioUrl?.url} preload="auto" data-testid="aiws-session-replay-audio" />
      </StoreContext.Provider>
    </SessionContext.Provider>
  )
}

function Timeline({ loaded, path, snap, now, live, channel, side, setSide }: { loaded: Loaded; path: ShowPathPayload; snap: RoomSnapshot; now: number; live: SessionUi; channel: SessionChannel; side: boolean; setSide: (on: boolean) => void }) {
  const { t } = useAiwsText()
  const { engine, store, head } = loaded
  const steps = useSteps(store, path)
  const marks = useMemo(() => engine.marks(), [engine])
  const spans = useMemo(() => engine.speakingSpans().filter((s) => s.principal !== live.info.presenter), [engine, live])
  const voiced = useMemo(() => engine.voiceSegments().length > 0, [engine])
  const length = Math.max(1, engine.duration)
  const step = steps.length ? `${Math.min(steps.length, (snap.stage.index ?? 0) + 1)} / ${steps.length}` : ''
  return (
    <>
      <Tool label={head.playing ? t('aiworkspace.session.replay.pause') : t('aiworkspace.session.replay.play')} icon={head.playing ? <Pause size={18} /> : <Play size={18} />} testId="aiws-session-replay-play" className="aiws-session-play"
        onClick={() => (head.playing ? head.pause() : head.play())} />
      <span className="aiws-session-clock" data-testid="aiws-session-replay-clock">{clockText(now)} / {clockText(engine.duration)}</span>
      <div className="aiws-session-scrub">
        <input type="range" min={0} max={length} step={1} value={Math.round(now)} aria-label={t('aiworkspace.session.replay.position')} aria-valuetext={clockText(now)} data-testid="aiws-session-replay-scrub"
          onChange={(event) => head.seek(Number(event.target.value))} />
        <div className="aiws-session-marks" aria-hidden="true">
          {spans.map((s, i) => <span key={`v${i}`} className="aiws-session-span" data-testid="aiws-session-speaking-span" title={t('aiworkspace.session.replay.spoke', { name: s.name || '…' })}
            style={{ insetInlineStart: `${(s.start / length) * 100}%`, width: `${(Math.max(250, s.end - s.start) / length) * 100}%` }} />)}
          {marks.map((m, i) => <span key={i} className={`aiws-session-mark is-${m.kind}`} title={m.label} style={{ insetInlineStart: `${(m.t / length) * 100}%` }} />)}
        </div>
      </div>
      <select aria-label={t('aiworkspace.session.replay.speed')} value={head.speed} data-testid="aiws-session-replay-speed" onChange={(event) => head.setSpeed(Number(event.target.value))}>
        {SPEEDS.map((s) => <option key={s} value={s}>{s}×</option>)}
      </select>
      <span className="aiws-muted aiws-session-replay-step" data-testid="aiws-session-replay-step">{step}</span>
      {!voiced && <span className="aiws-muted aiws-session-novoice" title={t('aiworkspace.session.replay.noVoice')}>{t('aiworkspace.session.replay.noVoice')}</span>}
      {channel.status === 'failed' && <span className="aiws-warning">{t('aiworkspace.session.channel.failed')}</span>}
      <Tool label={t('aiworkspace.session.replay.chapters')} on={side} icon={<PanelRight size={18} className="aiws-live-flip" />} testId="aiws-session-side" onClick={() => setSide(!side)} />
    </>
  )
}

/** Comments, moments and ratings (§8): new room data, never inserted into the recorded time line. What was written stays
 * in the field until the service took it. */
function PostsPanel({ channel, owner, timeRef }: { channel: SessionChannel; owner: boolean; timeRef: { current: number } }) {
  const { t, dateTime } = useAiwsText()
  const [posts, setPosts] = useState<SessionPost[]>([])
  const [open, setOpen] = useState(true)
  const [text, setText] = useState('')
  const [moment, setMoment] = useState(false)
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const load = useCallback(() => channel.call<{ posts: SessionPost[]; open: boolean }>('session.list_posts', {}).then((r) => { setPosts(r.posts); setOpen(r.open) }, (e: unknown) => setProblem(describeError(e))), [channel])
  useEffect(() => { void load() }, [load])
  const post = async (params: Record<string, unknown>): Promise<boolean> => {
    setBusy(true)
    try { await channel.call('session.post', params); setProblem(null); await load(); return true } catch (e) { setProblem(describeError(e)); return false } finally { setBusy(false) }
  }
  const mine = channel.welcome?.principal
  const rated = posts.find((p) => p.kind === 'rating' && p.author === mine)
  return (
    <section className="aiws-session-posts" aria-label={t('aiworkspace.session.posts.title')} data-testid="aiws-session-posts">
      <div className="aiws-session-posts-head">
        <b className="aiws-session-section">{t('aiworkspace.session.posts.title')}</b><span className="aiws-grow" />
        {owner && <button type="button" data-testid="aiws-session-posts-toggle" onClick={() => { void channel.call('session.set_access', { posts: open ? 'closed' : 'open' }).then(load, (e: unknown) => setProblem(describeError(e))) }}>{open ? t('aiworkspace.session.posts.close') : t('aiworkspace.session.posts.open')}</button>}
      </div>
      {posts.length === 0 ? <p className="aiws-muted aiws-session-nothing">{t('aiworkspace.session.posts.none')}</p> : (
        <ul className="aiws-session-post-list" tabIndex={0}>
          {posts.map((p) => (
            <li key={p.post_id} data-testid={`aiws-session-post-${p.kind}`}>
              <span className="aiws-session-post-meta"><b>{p.author_name ?? p.author}</b><time className="aiws-muted">{dateTime(p.created_at)}</time></span>
              {p.kind === 'rating'
                ? <span className="aiws-session-stars" role="img" aria-label={t('aiworkspace.session.posts.rate', { n: p.score ?? 0 })}>{'★'.repeat(p.score ?? 0)}</span>
                : <span className="aiws-session-post-body">{p.kind === 'moment' && p.t_rel_ms !== null ? <span className="aiws-muted">[{clockText(p.t_rel_ms)}] </span> : null}{p.body}</span>}
              {(p.author === mine || owner) && <button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.session.posts.delete')} title={t('aiworkspace.session.posts.delete')} onClick={() => { void channel.call('session.delete_post', { post_id: p.post_id }).then(load, (e: unknown) => setProblem(describeError(e))) }}><Trash2 size={14} /></button>}
            </li>
          ))}
        </ul>
      )}
      {problem && <div className="aiws-error" role="alert" data-testid="aiws-session-post-problem">{problem}</div>}
      {open ? (
        <form className="aiws-session-post-form" onSubmit={(event) => {
          event.preventDefault()
          const body = text.trim()
          if (!body || busy) return
          void post(moment ? { kind: 'moment', body, t_rel_ms: Math.round(timeRef.current) } : { kind: 'comment', body }).then((ok) => { if (ok) setText('') })
        }}>
          <input data-testid="aiws-session-post-input" value={text} maxLength={4000} aria-label={t('aiworkspace.session.posts.placeholder')} placeholder={t('aiworkspace.session.posts.placeholder')} onChange={(event) => setText(event.target.value)} />
          <button type="submit" className="is-primary" data-testid="aiws-session-post-send" disabled={busy || !text.trim()}>{t('aiworkspace.session.posts.send')}</button>
          <label className="aiws-check"><input type="checkbox" checked={moment} onChange={(event) => setMoment(event.target.checked)} />{t('aiworkspace.session.posts.atMoment')}</label>
          {!owner && !rated && (
            <span className="aiws-session-rating" role="group" aria-label={t('aiworkspace.session.posts.rateTitle')}>
              {[1, 2, 3, 4, 5].map((n) => <button key={n} type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.session.posts.rate', { n })} title={t('aiworkspace.session.posts.rate', { n })} data-testid={`aiws-session-rate-${n}`} disabled={busy} onClick={() => { void post({ kind: 'rating', score: n }) }}><Star size={14} /></button>)}
            </span>
          )}
        </form>
      ) : <div className="aiws-muted">{t('aiworkspace.session.posts.closed')}</div>}
    </section>
  )
}
