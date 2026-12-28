/* The rooms of a running session (第四期规划 §4, §5; 演示 UI 改版 E): what the presenter, an audience member, a public
 * display and a prompter see and do. Every control is a `session.*` call the service confirms; the stage follows the
 * confirmation. Only the terminal that controls the room drives it: another terminal of the presenter, or the owner,
 * watches like the audience and may take the control over. */

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ChevronDown, ChevronLeft, ChevronRight, Eye, EyeOff, Hand, ListOrdered, LogOut, Minus, MoreHorizontal, Move, MousePointer2, PanelRight, Pencil, Play, Plus, RotateCcw, Send, Square, UserPlus, Users } from 'lucide-react'
import { describeError } from '../api/session'
import { randomId } from '../api/ids'
import type { ShowPathPayload } from '../api/types'
import { clockText } from '../presentation/clock'
import { stageKey } from '../presentation/keys'
import type { MarkTool } from '../presentation/overlays'
import { PrompterPanel, type PrompterAction } from '../presentation/PrompterPanel'
import { NotesPanel } from '../presentation/NotesPanel'
import { ConfirmAction, FullscreenMenu, leaveFullscreen, LiveBrand, LiveDialog, LiveShell, Person, Tool, useLiveLayout, useStageZoom, type LiveChrome } from '../presentation/shell'
import { Darkroom, Filmstrip, StepList, StepPictures } from '../presentation/thumbs'
import type { WorkspaceStore } from '../state/store'
import { TableImportHost } from '../ui/import/TableImportDialog'
import type { Camera } from '../ui/canvas/render/camera'
import { MenuButton, PopoverPanel, usePopover, type MenuItem } from '../ui/shell/popover'
import { personName } from '../ui/values'
import { useAiwsText } from '../useAiwsText'
import type { SessionChannel, Welcome } from './channel'
import { controlsRoom, SessionContext, useChannelStatus, useSession, useTick } from './context'
import { LinksDialog } from './LinksDialog'
import { LiveStage } from './LiveStage'
import type { RoomModel, RoomSnapshot } from './room'
import { HandsStrip, PeoplePanel, SaidPanel, SideTabs, SYMBOLS, useUnread } from './RoomPanels'
import { stepOf, useSteps } from './steps'
import type { SessionStage } from './types'
import { usePeople } from './usePeople'
import { useVoice } from './useVoice'
import { VoiceAsk, VoiceControl, VoiceListen, VoiceNotes } from './VoiceControl'
import { CHANNEL_KEY, STATE_KEY } from './labels'

const INK_COLORS = ['#ef4444', '#2563eb', '#16a34a', '#111827', '#f59e0b']
const MAX_TEXT = 200

export interface RoomProps {
  store: WorkspaceStore
  path: ShowPathPayload
  channel: SessionChannel
  welcome: Welcome
  model: RoomModel
  snap: RoomSnapshot
  /** This terminal follows the presenter's view (not browsing on its own). */
  following: boolean
  setFollowing: (on: boolean) => void
  /** Leave the room on this terminal only: the class goes on. */
  onLeave: () => void
}

async function command(channel: SessionChannel, model: RoomModel | null, kind: string, args?: Record<string, unknown>): Promise<string | null> {
  try {
    const r = await channel.call<{ stage: SessionStage }>('session.command', { command: { command_id: randomId('cmd'), kind, ...(args ? { args } : {}) } })
    model?.confirm(r.stage)
    return null
  } catch (error) {
    return describeError(error)
  }
}

// ---------------------------------------------------------------------------
// parts of the bars
// ---------------------------------------------------------------------------

/** The room's phase, with the class's time while it runs (the service's clock, Q16). */
function StateChip({ snap, channel, short = false }: { snap: RoomSnapshot; channel: SessionChannel; short?: boolean }) {
  const { t } = useAiwsText()
  useTick(1000)
  const live = snap.state === 'live'
  return (
    <span className={`aiws-session-state is-${snap.state}`} data-testid="aiws-session-status" data-state={snap.state} role="status">
      {live && <span className="aiws-session-rec" aria-hidden="true" />}
      {!(live && short) && <span>{t(STATE_KEY[snap.state])}</span>}
      {live && <time className="aiws-session-clock">{clockText(channel.tRel(), true)}</time>}
    </span>
  )
}

function Connection({ channel }: { channel: SessionChannel }) {
  const { t } = useAiwsText()
  const status = useChannelStatus(channel)
  if (status === 'open') return null
  return <span className={`aiws-session-conn is-${status}`} role="status" data-testid="aiws-session-connection">{t(CHANNEL_KEY[status])}</span>
}

/** The class's name; a press shows what there is to know about it and the way out of the room on this device. */
function TitleMenu({ welcome, snap, extra, onLeave }: { welcome: Welcome; snap: RoomSnapshot; extra?: ReactNode; onLeave: () => void }) {
  const { t, dateTime } = useAiwsText()
  const { open, toggle, close, bindAnchor, bindTrigger } = usePopover()
  const info = welcome.session
  return (
    <span ref={bindAnchor} className="aiws-anchor aiws-session-title">
      <button ref={bindTrigger} type="button" className="aiws-tool aiws-tool-text" aria-expanded={open} aria-haspopup="dialog" data-testid="aiws-session-about" onClick={toggle}>
        <span className="aiws-session-title-text" dir="auto">{info.title}</span><ChevronDown size={16} aria-hidden="true" />
      </button>
      {open && (
        <PopoverPanel label={info.title} testId="aiws-session-about-panel" className="aiws-session-about">
          <b className="aiws-session-about-title" dir="auto">{info.title}</b>
          <dl>
            <dt>{t('aiworkspace.session.about.state')}</dt><dd>{t(STATE_KEY[snap.state])}</dd>
            <dt>{t('aiworkspace.session.about.presenter')}</dt><dd>{personName(info.presenter)}</dd>
            {info.started_at && <><dt>{t('aiworkspace.session.about.started')}</dt><dd>{dateTime(info.started_at)}</dd></>}
            <dt>{t('aiworkspace.session.about.you')}</dt><dd>{welcome.name || personName(welcome.principal)}</dd>
          </dl>
          {extra}
          <button type="button" data-testid="aiws-session-leave" onClick={() => { close(); onLeave() }}><LogOut size={16} aria-hidden="true" />{t('aiworkspace.session.leave.button')}</button>
          <small className="aiws-muted">{t('aiworkspace.session.leave.help')}</small>
        </PopoverPanel>
      )}
    </span>
  )
}

/** Whether `snap` says the presenter speaks now. */
function presenterSpeaks(snap: RoomSnapshot, welcome: Welcome): boolean {
  return welcome.session.presenter in snap.speaking
}

// ---------------------------------------------------------------------------
// presenter (and the owner, and the presenter's other terminals)
// ---------------------------------------------------------------------------

export function PresenterRoom({ store, path, channel, welcome, model, snap, following, setFollowing, onLeave }: RoomProps) {
  const { t } = useAiwsText()
  const steps = useSteps(store, path)
  const rootRef = useRef<HTMLDivElement>(null)
  const layout = useLiveLayout(rootRef)
  const [tool, setTool] = useState<MarkTool>('none')
  const [inkColor, setInkColor] = useState(INK_COLORS[0])
  const [dialog, setDialog] = useState<'none' | 'links' | 'end' | 'steps'>('none')
  const [problem, setProblem] = useState<string | null>(null)
  const [sideChoice, setSideChoice] = useState<boolean | null>(null)
  const [filmChoice, setFilmChoice] = useState(true)
  const [tab, setTab] = useState('notes')
  const [chrome, setChrome] = useState<LiveChrome>('full')
  const [back, setBack] = useState(0)
  const [editing, setEditing] = useState<string | null>(null)
  const [notes, setNotes] = useState<{ notes: Record<string, string> } | { problem: string } | null>(null)
  const [pictures] = useState(() => new StepPictures())
  const [camera, setCamera] = useState<Camera | null>(null)
  const voice = useVoice({ channel, welcome, snap, auto: false })
  const people = usePeople(channel, snap, welcome)
  const channelStatus = useChannelStatus(channel)
  const live = snap.state === 'live'
  const presenter = welcome.role === 'presenter'
  const controls = controlsRoom(welcome.role, snap, channel)
  const drives = controls && live
  const index = stepOf(steps, snap.stage)
  const current = steps[index] ?? null
  const side = sideChoice ?? !layout.short
  const film = filmChoice && !layout.short && steps.length > 0
  const narrow = layout.w < 900
  const tiny = layout.w <= 360
  const run = useCallback((kind: string, args?: Record<string, unknown>) => { void command(channel, model, kind, args).then(setProblem) }, [channel, model])
  const view = useStageZoom(camera, path.stage, current?.rect ?? null)
  const named = welcome.session.show_names !== false
  const seeing = side && tab === 'interact'
  const unread = useUnread(snap.log, seeing, welcome.session.head_event ?? 0)

  const [notesTry, setNotesTry] = useState(0)
  useEffect(() => {
    let alive = true
    channel.call<{ notes: Record<string, string> }>('session.notes', {}).then((n) => { if (alive) setNotes({ notes: n.notes }) }, (e: unknown) => { if (alive) setNotes({ problem: describeError(e) }) })
    return () => { alive = false }
  }, [channel, notesTry])
  const loadNotes = useCallback(() => { setNotes(null); setNotesTry((n) => n + 1) }, [])

  // another terminal took the control: nothing here writes, points or edits any more
  const [drove, setDrove] = useState(drives)
  if (drove !== drives) {
    setDrove(drives)
    if (!drives) { setTool('none'); setEditing(null) }
  }
  useEffect(() => { if (controls) setFollowing(true) }, [controls, setFollowing])

  const backHome = useCallback(() => {
    if (drives) { if (snap.stage.free) run('back') }
    else { setFollowing(true); setBack((n) => n + 1) }
  }, [drives, snap.stage.free, run, setFollowing])
  const roaming = drives ? snap.stage.free === true : !following

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (editing || dialog !== 'none') return
      const key = stageKey(event)
      if (!key) return
      if (key === 'escape') {
        if (chrome !== 'full' || document.fullscreenElement) { void leaveFullscreen(); setChrome('full') }
        else if (tool !== 'none') setTool('none')
        else if (roaming) backHome()
        return
      }
      if (!drives) return
      event.preventDefault()
      run(key)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [run, editing, dialog, chrome, tool, roaming, backHome, drives])

  const start = async () => {
    setProblem(null)
    try {
      const r = await channel.call<{ stage: SessionStage }>('session.start', {})
      model.setState('live')
      model.confirm(r.stage)
    } catch (error) { setProblem(describeError(error)) }
  }
  const takeover = async () => {
    try { await channel.call('session.takeover', {}); setProblem(null) } catch (error) { setProblem(describeError(error)) }
  }
  const onEditingChange = (id: string | null) => {
    if (!id) { setEditing(null); return }
    if (drives && store.outline.get(id)?.live) setEditing(id)
  }
  const openPeople = () => { setSideChoice(true); setTab('people') }

  const tabs = [
    { id: 'notes', label: t('aiworkspace.session.presenter.notes'), testId: 'aiws-session-notes', panelTestId: 'aiws-session-notes-panel',
      panel: <NotesPanel text={notes && 'notes' in notes ? notes.notes[current?.targetId ?? ''] ?? null : undefined} problem={notes && 'problem' in notes ? notes.problem : null} onRetry={loadNotes}
        steps={steps} index={index} pictures={pictures} stage={path.stage} compact={layout.stacked || layout.h < 800} fontKey="aiworkspace.session-notes-font" prefix="aiws-session"
        nextNotes={notes && 'notes' in notes && steps[index + 1] ? !!notes.notes[steps[index + 1].targetId ?? ''] : undefined} /> },
    { id: 'interact', label: t('aiworkspace.session.side.interact'), testId: 'aiws-session-interact', panelTestId: 'aiws-session-interact-panel', badge: unread,
      panel: <SaidPanel log={snap.log} counts={snap.counts} named={named} testId="aiws-session-said" /> },
    { id: 'people', label: t('aiworkspace.session.people.title'), testId: 'aiws-session-people', panelTestId: 'aiws-session-people-panel', alert: people.hands.length > 0,
      panel: <PeoplePanel people={people} snap={snap} welcome={welcome} /> },
  ]

  const top = (
    <>
      <LiveBrand />
      <TitleMenu welcome={welcome} snap={snap} onLeave={onLeave} extra={layout.phone ? (
        <div className="aiws-session-about-actions">
          <button type="button" data-testid="aiws-session-links" onClick={() => setDialog('links')}><UserPlus size={16} aria-hidden="true" />{t('aiworkspace.session.links.invite')}</button>
          <button type="button" data-testid="aiws-session-online" onClick={openPeople}><Users size={16} aria-hidden="true" />{t('aiworkspace.session.people.count', { online: people.here.length, all: people.joined })}</button>
        </div>
      ) : null} />
      <span className="aiws-grow" />
      {!(layout.phone && presenter && !controls && live) && <StateChip snap={snap} channel={channel} short={layout.phone} />}
      <Connection channel={channel} />
      {presenter && !controls && live && <Tool text label={t('aiworkspace.session.presenter.takeover')} icon={<Hand size={16} />} testId="aiws-session-takeover" className="aiws-session-takeover" onClick={() => { void takeover() }} />}
      {!layout.phone && (
        <button type="button" className="aiws-tool aiws-session-online" data-testid="aiws-session-online" aria-label={t('aiworkspace.session.people.count', { online: people.here.length, all: people.joined })} title={t('aiworkspace.session.people.count', { online: people.here.length, all: people.joined })} onClick={openPeople}>
          {!narrow && <span className="aiws-avatar-stack" aria-hidden="true">{people.here.slice(0, 3).map((p) => <Person key={p.principal} name={p.name} small />)}</span>}
          <Users size={16} aria-hidden="true" /><span>{people.here.length}</span>
        </button>
      )}
      {!layout.phone && <Tool text={!narrow} label={t('aiworkspace.session.links.invite')} icon={<UserPlus size={16} />} testId="aiws-session-links" onClick={() => setDialog('links')} />}
      {live && <button type="button" className="aiws-session-end" data-testid="aiws-session-end" onClick={() => setDialog('end')}>{t('aiworkspace.session.presenter.end')}</button>}
    </>
  )

  const zoomItems: MenuItem[] = [
    { id: 'zoom-out', label: t('aiworkspace.session.view.zoomOut'), testId: 'aiws-session-zoom-out', run: () => view.zoomBy(-1) },
    { id: 'fit', label: t('aiworkspace.session.view.fit'), testId: 'aiws-session-fit', run: backHome },
    { id: 'zoom-in', label: t('aiworkspace.session.view.zoomIn'), testId: 'aiws-session-zoom-in', run: () => view.zoomBy(1) },
  ]
  const more = (): MenuItem[] => [
    { id: 'first', label: t('aiworkspace.session.presenter.first'), testId: 'aiws-session-first', disabled: !drives || index <= 0, run: () => run('first') },
    { id: 'last', label: t('aiworkspace.session.presenter.last'), testId: 'aiws-session-last', disabled: !drives || index >= steps.length - 1, run: () => run('last') },
    ...(tiny ? [{ id: 'move', label: t('aiworkspace.session.presenter.move'), testId: 'aiws-session-move', checked: tool === 'none', run: () => setTool('none') }] : []),
    ...(narrow ? [
      { id: 'sep-view', separator: true },
      { id: 'black', label: t('aiworkspace.session.presenter.black'), testId: 'aiws-session-black', checked: snap.stage.black === true, disabled: !drives, run: () => run('black') },
      ...zoomItems,
      { id: 'film', label: t('aiworkspace.session.view.film'), testId: 'aiws-session-film-toggle', checked: film, disabled: layout.short, run: () => setFilmChoice(!filmChoice) },
    ] : []),
    ...(layout.phone ? [{ id: 'side', label: t('aiworkspace.session.view.side'), testId: 'aiws-session-side', checked: side, run: () => setSideChoice(!side) }] : []),
  ]
  const bottom = (
    <>
      <div className="aiws-live-group is-start">
        {welcome.session.voice && <><VoiceControl voice={voice} toggle fold={layout.phone} compact={layout.w < 1100} /><span className="aiws-live-sep" /></>}
        {!tiny && <Tool label={t('aiworkspace.session.presenter.move')} on={tool === 'none'} icon={<Move size={18} />} testId="aiws-session-move" onClick={() => setTool('none')} />}
        <Tool label={t('aiworkspace.session.presenter.pointer')} on={tool === 'pointer'} icon={<MousePointer2 size={18} />} testId="aiws-session-pointer" disabled={!drives} onClick={() => setTool(tool === 'pointer' ? 'none' : 'pointer')} />
        <span className="aiws-anchor">
          <Tool label={t('aiworkspace.session.presenter.pen')} on={tool === 'pen'} icon={<Pencil size={18} />} testId="aiws-session-pen" disabled={!drives} onClick={() => setTool(tool === 'pen' ? 'none' : 'pen')} />
          {tool === 'pen' && (
            <span className="aiws-session-colors aiws-live-float" role="radiogroup" aria-label={t('aiworkspace.session.presenter.pen')}>
              {INK_COLORS.map((color) => <button key={color} type="button" role="radio" aria-checked={inkColor === color} className={`aiws-show-swatch${inkColor === color ? ' is-on' : ''}`} style={{ background: color }} aria-label={t('aiworkspace.session.presenter.penColor', { color })} onClick={() => setInkColor(color)} />)}
            </span>
          )}
        </span>
        {!narrow && <Tool label={t('aiworkspace.session.presenter.black')} on={snap.stage.black === true} icon={<Square size={17} fill={snap.stage.black ? 'currentColor' : 'none'} />} testId="aiws-session-black" disabled={!drives} onClick={() => run('black')} />}
        <MenuButton items={more} label={t('aiworkspace.session.presenter.more')} testId="aiws-session-more" floating><MoreHorizontal size={18} /></MenuButton>
      </div>
      <div className="aiws-live-group is-center">
        <Tool label={t('aiworkspace.session.presenter.prev')} icon={<ChevronLeft size={20} className="aiws-live-flip" />} testId="aiws-session-prev" disabled={!drives || index <= 0} onClick={() => run('prev')} />
        <button type="button" className="aiws-tool aiws-live-counter" aria-label={t('aiworkspace.session.presenter.stepsOf', { n: steps.length ? index + 1 : 0, count: steps.length })} aria-haspopup="dialog" data-testid="aiws-session-counter" onClick={() => setDialog('steps')}>
          <span>{steps.length ? index + 1 : 0} / {steps.length}</span>
        </button>
        <Tool label={t('aiworkspace.session.presenter.next')} icon={<ChevronRight size={20} className="aiws-live-flip" />} testId="aiws-session-next" disabled={!drives || index >= steps.length - 1} onClick={() => run('next')} />
      </div>
      <div className="aiws-live-group is-end">
        {!narrow && <>
          <Tool label={t('aiworkspace.session.view.zoomOut')} icon={<Minus size={16} />} testId="aiws-session-zoom-out" onClick={() => view.zoomBy(-1)} />
          <button type="button" className="aiws-tool aiws-session-zoom" title={t('aiworkspace.session.view.fit')} aria-label={t('aiworkspace.session.view.zoomFit', { percent: view.percent })} data-testid="aiws-session-fit" onClick={backHome}>{view.percent}%</button>
          <Tool label={t('aiworkspace.session.view.zoomIn')} icon={<Plus size={16} />} testId="aiws-session-zoom-in" onClick={() => view.zoomBy(1)} />
          <span className="aiws-live-sep" />
          <Tool label={t('aiworkspace.session.view.film')} on={film} icon={<ListOrdered size={18} />} testId="aiws-session-film-toggle" disabled={layout.short} onClick={() => setFilmChoice(!filmChoice)} />
        </>}
        {!layout.phone && <Tool label={t('aiworkspace.session.view.side')} on={side} icon={<PanelRight size={18} className="aiws-live-flip" />} testId="aiws-session-side" onClick={() => setSideChoice(!side)} />}
        {!tiny && <FullscreenMenu chrome={chrome} setChrome={setChrome} root={() => rootRef.current} console prefix="aiws-session" />}
      </div>
    </>
  )

  const over = (
    <>
      {roaming && <button type="button" className="aiws-session-back aiws-live-float" data-testid="aiws-session-back" onClick={backHome}><RotateCcw size={16} aria-hidden="true" />{drives ? t('aiworkspace.session.presenter.back') : t('aiworkspace.session.presenter.backToRoom')}</button>}
      {snap.stage.black && drives && (
        <div className="aiws-session-black-note aiws-live-float is-for-picture" role="status">
          <span>{t('aiworkspace.session.presenter.blackNote')}</span>
          <button type="button" className="is-primary" data-testid="aiws-session-unblack" onClick={() => run('black')}>{t('aiworkspace.session.presenter.unblack')}</button>
        </div>
      )}
      {snap.state === 'prepared' && (
        <div className="aiws-session-overlay">
          <div className="aiws-session-start aiws-live-float" data-testid="aiws-session-prestart">
            <b dir="auto">{welcome.session.title}</b>
            <span className="aiws-muted">{t('aiworkspace.session.presenter.notStarted', { count: steps.length })}</span>
            {welcome.session.voice && !welcome.session.voice_service?.available && <div className="aiws-warning" data-testid="aiws-session-voice-unavailable">{t('aiworkspace.session.voice.unavailable', { reason: welcome.session.voice_service?.reason ?? '' })}</div>}
            <div className="aiws-session-start-actions">
              {presenter && <button type="button" className="is-primary" data-testid="aiws-session-start" onClick={() => { void start() }}><Play size={16} aria-hidden="true" />{t('aiworkspace.session.presenter.start')}</button>}
              {!presenter && <span className="aiws-muted">{t('aiworkspace.session.presenter.waitPresenter')}</span>}
              <button type="button" data-testid="aiws-session-open-links" onClick={() => setDialog('links')}><UserPlus size={16} aria-hidden="true" />{t('aiworkspace.session.links.invite')}</button>
            </div>
          </div>
        </div>
      )}
      {problem && <div className="aiws-session-problem aiws-live-float" role="alert" data-testid="aiws-session-problem">{problem}<button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.common.close')} onClick={() => setProblem(null)}>×</button></div>}
      {!side && <HandsStrip people={people} />}
      <VoiceNotes voice={voice} />
    </>
  )

  return (
    <LiveShell rootRef={rootRef} layout={layout} className="aiws-session-room is-presenter" stage={path.stage} chrome={chrome} onChrome={setChrome} hold={dialog !== 'none' || tool === 'pen'}
      data={{ 'data-testid': 'aiws-session-presenter', 'data-state': snap.state, 'data-channel': channelStatus, 'data-controls': controls ? 'true' : undefined, 'data-following': drives ? undefined : following ? 'true' : 'false' }}
      top={top} bottom={bottom} bottomLabel={t('aiworkspace.session.presenter.controls')} bottomTestId="aiws-session-bar" over={over}
      film={film ? <Filmstrip pictures={pictures} steps={steps} index={index} stage={path.stage} height={layout.phone ? 48 : layout.h < 800 ? 60 : 75} disabled={!drives} onPick={(s) => run('goto', { step_id: s.step.id })} testId="aiws-session-film" /> : null}
      side={<><SideTabs tabs={tabs} active={tab} onPick={setTab} label={t('aiworkspace.session.side.label')} />{side && <HandsStrip people={people} />}</>} sideOpen={side} sideLabel={t('aiworkspace.session.side.label')}
      extra={<>
        {dialog === 'links' && <LinksDialog channel={channel} welcome={welcome} onClose={() => setDialog('none')} />}
        {dialog === 'end' && <ConfirmAction title={t('aiworkspace.session.presenter.endTitle')} body={t('aiworkspace.session.presenter.endConfirm')} action={t('aiworkspace.session.presenter.endAll')} testId="aiws-session-end-confirm"
          onClose={() => setDialog('none')} run={async () => { try { await channel.call('session.end', {}); model.setState('ended'); return null } catch (error) { return describeError(error) } }} />}
        {dialog === 'steps' && (
          <LiveDialog title={t('aiworkspace.session.presenter.steps')} testId="aiws-session-steps-dialog" onClose={() => setDialog('none')}>
            <StepList pictures={pictures} steps={steps} index={index} stage={path.stage} disabled={!drives} testId="aiws-session-steps" className="aiws-session-steps" itemTestId={(id) => `aiws-session-step-${id}`}
              onPick={(s) => { run('goto', { step_id: s.step.id }); setDialog('none') }} />
          </LiveDialog>
        )}
        <Darkroom pictures={pictures} store={store} path={path} steps={steps} index={index} nonce={snap.stage.nonce ?? 0} busy={tool === 'pen'} />
        <TableImportHost />
      </>}>
      <LiveStage store={store} path={path} steps={steps} snap={snap} channel={channel} presenter={drives} free={!drives && !following} back={back} tool={drives ? tool : 'none'} inkColor={inkColor}
        onFree={drives ? () => { if (!snap.stage.free) run('free', { on: true }) } : () => setFollowing(false)} editing={editing} onEditingChange={onEditingChange}
        onCamera={(c) => setCamera((prev) => (prev === c ? prev : c))} />
    </LiveShell>
  )
}

// ---------------------------------------------------------------------------
// audience
// ---------------------------------------------------------------------------

export function AudienceRoom(props: RoomProps) {
  return props.welcome.role === 'display' ? <DisplayRoom {...props} /> : <ListenerRoom {...props} />
}

/** What one sends to the stage: a comment that flies over it. Kept until the service took it; a retry is the same one. */
function useComposer(channel: SessionChannel) {
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const pending = useRef<{ text: string; id: string } | null>(null)
  const send = async () => {
    const v = text.trim().slice(0, MAX_TEXT)
    if (!v || busy) return
    if (pending.current?.text !== v) pending.current = { text: v, id: randomId('re') }
    setBusy(true)
    try {
      await channel.call('session.react', { command_id: pending.current.id, kind: 'danmaku', text: v })
      pending.current = null
      setProblem(null)
      setText((now) => (now.trim().slice(0, MAX_TEXT) === v ? '' : now))
    } catch (e) {
      setProblem(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  return { text, setText, busy, problem, setProblem, send }
}

function Composer({ composer, interact, short = false }: { composer: ReturnType<typeof useComposer>; interact: boolean; short?: boolean }) {
  const { t } = useAiwsText()
  if (!interact) return <span className="aiws-muted aiws-session-watch-only" data-testid="aiws-session-watch-only">{t('aiworkspace.session.audience.watchOnly')}</span>
  return (
    <form className="aiws-session-composer" onSubmit={(event) => { event.preventDefault(); void composer.send() }}>
      <input data-testid="aiws-session-danmaku-input" value={composer.text} maxLength={MAX_TEXT} enterKeyHint="send" aria-label={t('aiworkspace.session.audience.say')} placeholder={short ? t('aiworkspace.session.audience.sayShort') : t('aiworkspace.session.audience.say')}
        aria-invalid={composer.problem ? true : undefined} onChange={(event) => composer.setText(event.target.value)} />
      <button type="submit" className="aiws-tool" aria-label={composer.problem ? t('aiworkspace.session.audience.sendAgain') : t('aiworkspace.session.audience.send')} title={t('aiworkspace.session.audience.send')} data-testid="aiws-session-danmaku-send" disabled={composer.busy || !composer.text.trim()}><Send size={17} className="aiws-live-flip" /></button>
    </form>
  )
}

function ListenerRoom({ store, path, channel, welcome, snap, following, setFollowing, onLeave }: RoomProps) {
  const { t } = useAiwsText()
  const steps = useSteps(store, path)
  const rootRef = useRef<HTMLDivElement>(null)
  const layout = useLiveLayout(rootRef)
  const interact = welcome.level !== 'guest' || welcome.session.guest_interact
  const [back, setBack] = useState(0)
  const [pure, setPure] = useState(false)
  const [picking, setPicking] = useState<string | null>(null)
  const [sideChoice, setSideChoice] = useState<boolean | null>(null)
  const [chrome, setChrome] = useState<LiveChrome>('full')
  const [problem, setProblem] = useState<string | null>(null)
  const composer = useComposer(channel)
  const channelStatus = useChannelStatus(channel)
  // the voice: in it from the start of the class (the join button was the gesture); speaking where allowed
  const voice = useVoice({ channel, welcome, snap, auto: true })
  const live = snap.state === 'live'
  const session = useSession()
  const [sheet, setSheet] = useState<HTMLDivElement | null>(null)
  const [touch] = useState(() => window.matchMedia('(pointer: coarse)').matches)
  const answering = useMemo(() => session && { ...session, answerSheet: layout.phone || touch ? sheet : null }, [session, sheet, layout.phone, touch])
  const side = sideChoice ?? layout.stacked
  const named = welcome.session.show_names !== false
  const unread = useUnread(snap.log, side, welcome.session.head_event ?? 0)
  const react = async (params: Record<string, unknown>) => {
    try { await channel.call('session.react', { command_id: randomId('re'), ...params }); setProblem(null) } catch (e) { setProblem(describeError(e)) }
  }
  const follow = useCallback(() => { setFollowing(true); setBack((n) => n + 1) }, [setFollowing])
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (stageKey(event) !== 'escape') return
      if (chrome !== 'full' || document.fullscreenElement) { void leaveFullscreen(); setChrome('full') }
      else if (picking) setPicking(null)
      else if (!following) follow()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [chrome, picking, following, follow])
  const presenterName = snap.speaking[welcome.session.presenter] || personName(welcome.session.presenter)
  const fold = layout.phone
  const chip = (
    <div className="aiws-session-presenter-chip">
      <Person name={presenterName} />
      <span className="aiws-session-chip-text"><b>{presenterName}</b><small className="aiws-muted">{t('aiworkspace.session.audience.presenter')}</small></span>
      {presenterSpeaks(snap, welcome) && <span className="aiws-session-speaking-dot" role="img" aria-label={t('aiworkspace.session.people.speaking')} title={t('aiworkspace.session.people.speaking')} />}
      <span className="aiws-live-sep" />
      {following
        ? <span className="aiws-session-following" data-testid="aiws-session-following" role="status">{t('aiworkspace.session.audience.following')}</span>
        : <button type="button" className="aiws-tool aiws-tool-text is-primary" data-testid="aiws-session-follow" onClick={follow}><RotateCcw size={16} aria-hidden="true" /><span>{t('aiworkspace.session.audience.backToPresenter')}</span></button>}
    </div>
  )
  const symbols = interact && live && (
    <span className="aiws-session-symbols" role="group" aria-label={t('aiworkspace.session.audience.feedbackTitle')}>
      {SYMBOLS.map((s) => <button key={s} type="button" className={`aiws-tool${picking === s ? ' is-on' : ''}`} aria-pressed={picking === s} aria-label={t('aiworkspace.session.audience.feedbackOn', { symbol: s })} title={t('aiworkspace.session.audience.feedbackTitle')} data-testid={`aiws-session-symbol-${s}`} onClick={() => setPicking(picking === s ? null : s)}>{s}</button>)}
    </span>
  )
  const ask = welcome.session.voice && <VoiceAsk voice={voice} interact={interact && live} short={layout.w <= 360} />
  const ends = (
    <>
      {welcome.session.voice && (fold ? <VoiceControl voice={voice} fold compact={false} /> : <><VoiceControl voice={voice} fold={false} compact={layout.w < 1100} /><VoiceListen voice={voice} /></>)}
      <Tool label={pure ? t('aiworkspace.session.audience.showReactions') : t('aiworkspace.session.audience.pure')} on={pure} icon={pure ? <EyeOff size={18} /> : <Eye size={18} />} testId="aiws-session-pure" onClick={() => setPure(!pure)} />
      {!layout.stacked && <Tool label={t('aiworkspace.session.audience.panel')} on={side} icon={<PanelRight size={18} className="aiws-live-flip" />} testId="aiws-session-side" onClick={() => setSideChoice(!side)}>{!!unread && <span className="aiws-session-badge">{unread}</span>}</Tool>}
      <FullscreenMenu chrome={chrome} setChrome={setChrome} root={() => rootRef.current} console={false} prefix="aiws-session" />
    </>
  )
  const bottom = layout.stacked ? (
    <>
      {live && (
        <div className="aiws-live-row is-compose">
          <Composer composer={composer} interact={interact} short />
          <Tool label={t('aiworkspace.session.audience.panel')} on={side} icon={<PanelRight size={18} className="aiws-live-flip" />} testId="aiws-session-side" onClick={() => setSideChoice(!side)}>{!!unread && <span className="aiws-session-badge">{unread}</span>}</Tool>
        </div>
      )}
      <div className="aiws-live-row is-tools">{symbols}{ask}<span className="aiws-grow" />{ends}</div>
    </>
  ) : (
    <>
      <div className="aiws-live-group is-start">{chip}</div>
      <div className="aiws-live-group is-center">{live && <Composer composer={composer} interact={interact} />}{symbols}{ask}</div>
      <div className="aiws-live-group is-end">{ends}</div>
    </>
  )
  const top = (
    <>
      <LiveBrand />
      <b className="aiws-session-title-text" dir="auto" title={welcome.session.title}>{welcome.session.title}</b>
      <span className="aiws-grow" />
      <StateChip snap={snap} channel={channel} short={layout.phone} />
      <Connection channel={channel} />
      {!layout.phone && <span className="aiws-session-me"><Person name={welcome.name || personName(welcome.principal)} small /><span>{welcome.name || personName(welcome.principal)}</span></span>}
      <button type="button" className="aiws-tool aiws-tool-text" data-testid="aiws-session-leave" onClick={onLeave}><LogOut size={16} aria-hidden="true" className="aiws-live-flip" /><span>{t('aiworkspace.session.leave.short')}</span></button>
    </>
  )
  return (
    <LiveShell rootRef={rootRef} layout={layout} className="aiws-session-room is-audience" stage={path.stage} chrome={chrome} onChrome={setChrome}
      data={{ 'data-testid': 'aiws-session-audience', 'data-state': snap.state, 'data-channel': channelStatus, 'data-following': following ? 'true' : 'false' }}
      top={top} bottom={bottom} bottomLabel={t('aiworkspace.session.audience.controls')} bottomTestId="aiws-session-audience-bar"
      film={<>{layout.stacked && <div className="aiws-session-presenter-row">{chip}</div>}<div ref={setSheet} className="aiws-session-answer-sheet" data-testid="aiws-session-answer-sheet" /></>}
      side={<div className="aiws-session-live-side"><b className="aiws-session-section">{t('aiworkspace.session.side.liveTitle')}</b><SaidPanel log={snap.log} counts={snap.counts} named={named} testId="aiws-session-live-log" /></div>}
      sideOpen={side} sideLabel={t('aiworkspace.session.side.liveTitle')}
      over={<>
        {!live && <div className="aiws-session-overlay"><div className="aiws-session-start aiws-live-float" data-testid="aiws-session-waiting"><b dir="auto">{welcome.session.title}</b><span className="aiws-muted">{t('aiworkspace.session.audience.waiting')}</span></div></div>}
        {picking && <div className="aiws-session-hint aiws-live-float" role="status">{t('aiworkspace.session.audience.pickHint')}<button type="button" onClick={() => setPicking(null)}>{t('aiworkspace.common.cancel')}</button></div>}
        {(problem || composer.problem) && <div className="aiws-session-problem aiws-live-float" role="alert" data-testid="aiws-session-problem">{composer.problem ? t('aiworkspace.session.audience.notSent', { detail: composer.problem }) : problem}</div>}
        <VoiceNotes voice={voice} />
      </>}>
      <SessionContext.Provider value={answering}>
        <LiveStage store={store} path={path} steps={steps} snap={snap} channel={channel} presenter={false} free={!following} back={back} pure={pure}
          onFree={() => setFollowing(false)}
          onPick={picking ? (p) => { void react({ kind: 'feedback', symbol: picking, x: p.x, y: p.y, surface_id: p.surfaceId }); setPicking(null) } : undefined} />
      </SessionContext.Provider>
    </LiveShell>
  )
}

/** A public display (`dt_`): the stage alone, as the presenter shows it; the sound of the room when its link says so. */
function DisplayRoom({ store, path, channel, welcome, snap }: RoomProps) {
  const { t } = useAiwsText()
  const steps = useSteps(store, path)
  const voice = useVoice({ channel, welcome, snap, auto: true })
  const status = useChannelStatus(channel)
  return (
    <div className="aiws-session-room is-display" data-testid="aiws-session-display" data-state={snap.state} data-channel={status} data-following="true">
      <LiveStage store={store} path={path} steps={steps} snap={snap} channel={channel} presenter={false} still />
      {snap.state !== 'live' && <div className="aiws-session-overlay"><div className="aiws-session-start aiws-live-float" data-testid="aiws-session-waiting"><b dir="auto">{welcome.session.title}</b><span className="aiws-muted">{t('aiworkspace.session.audience.waiting')}</span></div></div>}
      {status !== 'open' && <div className="aiws-session-display-note" role="status" data-testid="aiws-session-connection">{t(CHANNEL_KEY[status])}</div>}
      {voice.v.suspended && <button type="button" className="aiws-session-display-sound is-primary" data-testid="aiws-session-voice-resume" onClick={voice.dismiss}>{t('aiworkspace.session.voice.resume')}</button>}
    </div>
  )
}

// ---------------------------------------------------------------------------
// prompter
// ---------------------------------------------------------------------------

/** The presenter's remote (`pt_` link, Q14): the step on stage with its notes, what comes next, the controls. A link
 * that no longer lets it in stops it, and its notes go. */
export function PrompterRoom({ store, path, channel, welcome, snap }: RoomProps) {
  const { t } = useAiwsText()
  const steps = useSteps(store, path)
  const [notes, setNotes] = useState<Record<string, string> | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const status = useChannelStatus(channel)
  const lost = status === 'failed' || status === 'closed'
  useEffect(() => {
    channel.call<{ notes: Record<string, string> }>('session.notes', {}).then((n) => setNotes(n.notes), (e: unknown) => { setNotes({}); setProblem(describeError(e)) })
  }, [channel])
  useTick(1000)
  const index = stepOf(steps, snap.stage)
  const current = steps[index] ?? null
  const next = steps[index + 1] ?? null
  const live = snap.state === 'live'
  const act = useCallback((action: PrompterAction) => { void command(channel, null, action).then(setProblem) }, [channel])
  const goto = useCallback((stepId: string) => { void command(channel, null, 'goto', { step_id: stepId }).then(setProblem) }, [channel])
  return (
    <div className="aiws-root aiws-prompter aiws-live-theme cp-theme-dark" data-testid="aiws-session-prompter" data-index={index} data-channel={status}>
      <PrompterPanel onAction={act} onGoto={goto} view={{
        stepId: current?.step.id ?? null, title: current?.title ?? '', index: steps.length ? index : -1, count: steps.length,
        clock: live ? clockText(channel.tRel()) : '', notes: lost ? null : notes === null ? undefined : current ? notes[current.targetId ?? ''] ?? null : null,
        next: next ? t('aiworkspace.session.prompter.next', { title: next.title }) : steps.length ? t('aiworkspace.presentation.prompter.lastStep') : '',
        black: snap.stage.black === true, free: snap.stage.free === true, idle: !live || lost,
        notices: [...(live ? [] : [t(STATE_KEY[snap.state])]), ...(status === 'open' ? [] : [t(CHANNEL_KEY[status])]), ...(problem ? [problem] : [])],
        steps: steps.map((s) => ({ id: s.step.id, title: s.title })),
        head: <div className="aiws-prompter-session"><LiveBrand /><span className="aiws-muted">{welcome.session.title}</span></div>,
      }} />
    </div>
  )
}

