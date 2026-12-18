/* The stage of a non-public show (第三期规划 §7.2, §8, §10, §11.1): the top-level view a show takes over the workspace
 * window with. It reads either the workspace itself (a read-only show) or the show's temporary clone (a show with
 * operable Blocks), never the editing user state; it runs the show controller, the relay, the presenter's marks, the
 * control bar and the keys of §10.4. Leaving it ends the show (lock released, clone deleted, prompter links dead) and
 * gives the window back to the canvas as it was. */

import { useWorkspaceEvent } from '../ui/window'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import {
  ChevronLeft, ChevronRight, Copy, Eraser, ExternalLink, LayoutPanelLeft, Link2, LogOut, MoreHorizontal, MousePointer2, NotebookText, Pencil, RotateCcw, Square, Trash2, Undo2, X,
} from 'lucide-react'
import type { AiwsClient } from '../api/client'
import { describeError } from '../api/session'
import type { KeyedContent, ShowPathPayload, ShowStart } from '../api/types'
import { StoreContext, useLoad, useOutlineVersion, useVersion, WorkspaceUiContext, type WorkspaceUi } from '../state/hooks'
import type { WorkspaceStore } from '../state/store'
import { BlockHost } from '../ui/blocks/BlockHost'
import type { Camera } from '../ui/canvas/render/camera'
import { MenuButton, type MenuItem } from '../ui/shell/popover'
import { useAiwsText } from '../useAiwsText'
import { command, ShowController } from './controller'
import { stageKey } from './keys'
import { fitStage, playable, resolveSteps } from './model'
import { NotesPanel } from './NotesPanel'
import { InkLayer, PointerLayer, type InkStroke, type MarkTool } from './overlays'
import { clearActiveShow, prompterLink, saveActiveShow, ShowRelay } from './relay'
import { FullscreenMenu, leaveFullscreen, LiveBrand, LiveDialog, LiveShell, Tool, useLiveLayout, type LiveChrome } from './shell'
import { StageCanvas } from './StageCanvas'
import { Darkroom, Filmstrip, StepList, StepPictures } from './thumbs'
import { useTarget } from './useTarget'
import { RunModeContext } from '../state/runMode'
import './presentation.css'

const STAGE_RUNS = { interactive: true }

/** What a show runs on. */
export interface ShowSession {
  /** The workspace being presented (the relay and the lock are on it). */
  workspaceId: string
  pathId: string
  startStepId: string | null
  /** The relay of this show; null for a local show (offline: no lock, no prompter, §8.4). */
  start: ShowStart | null
  /** What the stage reads and writes: the clone's store in a show with operable Blocks, otherwise the workspace's own. */
  store: WorkspaceStore
  resume?: { seq: number; cursor: number }
}

const POINTER_PUBLISH_MS = 80
const INK_COLORS = ['#ef4444', '#2563eb', '#16a34a', '#111827', '#f59e0b']

function reducedMotion(): boolean {
  return typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

/** The workspace view context the Blocks on stage need (no annotations, no navigation away from the stage). */
function useStageUi(store: WorkspaceStore): WorkspaceUi {
  const outlineVersion = useOutlineVersion()
  return useMemo<WorkspaceUi>(() => {
    const entities = store.outline.all()
    return {
      entities, byId: new Map(entities.map((e) => [e.entity_id, e])), annotations: [], openEntity: () => undefined, annotate: null,
      activeAnnotation: null, setActiveAnnotation: () => undefined, annotationFilter: null, showAnnotations: () => undefined,
      renderCell: (cellId, depth) => <div className="aiws-embedded"><BlockHost cellId={cellId} mode="view" view="source" depth={depth} /></div>,
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- outlineVersion is the invalidation signal
  }, [store, outlineVersion])
}

export function StageView({ session, client, onExit }: { session: ShowSession; client: AiwsClient; onExit: (reason?: string) => void }) {
  const ui = useStageUi(session.store)
  return (
    <StoreContext.Provider value={session.store}>
      <WorkspaceUiContext.Provider value={ui}>
        <Stage session={session} client={client} onExit={onExit} />
      </WorkspaceUiContext.Provider>
    </StoreContext.Provider>
  )
}

function Stage({ session, client, onExit }: { session: ShowSession; client: AiwsClient; onExit: (reason?: string) => void }) {
  const { store } = session
  const { t } = useAiwsText()
  const outlineVersion = useOutlineVersion()
  const pathVersion = useVersion(`e:${session.pathId}`)
  const loadPath = useCallback(() => store.session.read<KeyedContent<ShowPathPayload>>(session.pathId).then((r) => r.content.payload), [store, session.pathId])
  const path = useLoad(loadPath, pathVersion).data ?? null
  const steps = useMemo(() => (path ? playable(resolveSteps(store.outline, path)) : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- outlineVersion is the invalidation signal
    [path, store, outlineVersion])
  const [controller, setController] = useState<ShowController | null>(null)
  if (!controller && path && steps.length > 0) {
    const start = Math.max(0, steps.findIndex((s) => s.step.id === session.startStepId))
    setController(new ShowController(steps, start, reducedMotion))
  }
  // a read-only show follows the live document: steps that change or go away are followed, not crashed into
  useEffect(() => { controller?.updateSteps(steps) }, [controller, steps])
  if (!path) return <div className="aiws-show aiws-show-loading aiws-live-theme cp-theme-dark" data-testid="aiws-show" role="status">{t('aiworkspace.presentation.show.preparing')}</div>
  if (!controller) {
    return (
      <div className="aiws-show aiws-show-loading aiws-live-theme cp-theme-dark" data-testid="aiws-show">
        <div className="aiws-show-empty aiws-live-float" role="alert">
          <b>{t('aiworkspace.presentation.show.emptyTitle')}</b>
          <div className="aiws-muted">{t('aiworkspace.presentation.show.emptyDetail')}</div>
          <button type="button" className="is-primary" data-testid="aiws-show-exit" onClick={() => onExit()}>{t('aiworkspace.presentation.show.exitShow')}</button>
        </div>
      </div>
    )
  }
  return <StageRunning session={session} client={client} onExit={onExit} controller={controller} path={path} />
}

function StageRunning({ session, client, onExit, controller, path }: { session: ShowSession; client: AiwsClient; onExit: (reason?: string) => void; controller: ShowController; path: ShowPathPayload }) {
  const { store } = session
  const { t } = useAiwsText()
  const state = useSyncExternalStore(controller.subscribe, controller.snapshot)
  const current = controller.current()
  const next = controller.next()
  const target = useTarget(store, current)
  const nextTarget = useTarget(store, next)
  const rootRef = useRef<HTMLDivElement>(null)
  const stageRef = useRef<HTMLDivElement>(null)
  const layout = useLiveLayout(rootRef)
  const [editing, setEditing] = useState<string | null>(null)
  const [tool, setTool] = useState<MarkTool>('none')
  const [ink, setInk] = useState<InkStroke[]>([])
  const [inkColor, setInkColor] = useState(INK_COLORS[0])
  const [onStage, setOnStage] = useState<{ camera: Camera; surfaceId: string } | null>(null)
  const [dialog, setDialog] = useState<'none' | 'steps' | 'link' | 'status'>('none')
  // the stage filling the window with its controls over it, or the presenter's console around it
  const [chrome, setChrome] = useState<LiveChrome>('over')
  const [sideChoice, setSideChoice] = useState<boolean | null>(null)
  const [filmChoice, setFilmChoice] = useState(true)
  const [problem, setProblem] = useState<string | null>(null)
  const [copied, setCopied] = useState<'yes' | 'failed' | null>(null)
  const [screenProblem, setScreenProblem] = useState<string | null>(null)
  const [pictures] = useState(() => new StepPictures())
  const relayRef = useRef<ShowRelay | null>(null)
  const startedAt = session.start?.started_at ?? ''
  const exitRef = useRef(onExit)
  useLayoutEffect(() => { exitRef.current = onExit })

  // ---- the relay: commands in, state out
  useEffect(() => {
    if (!session.start) return
    const relay = new ShowRelay(client, session.workspaceId, session.start, session.resume)
    relayRef.current = relay
    relay.onCommand = (cmd) => controller.apply(cmd)
    relay.onEnded = (reason) => { clearActiveShow(session.workspaceId); exitRef.current(reason) }
    relay.onTrouble = (detail) => setProblem(detail)
    relay.run()
    const publish = () => {
      relay.publish(controller.published(relay.showId, session.pathId, startedAt))
      saveActiveShow({ workspaceId: session.workspaceId, pathId: session.pathId, start: relay.start, ...relay.position(), stepId: controller.current()?.step.id ?? null })
    }
    publish()
    const off = controller.subscribe(publish)
    return () => { off(); relay.detach(); relayRef.current = null }
  }, [session, client, controller, startedAt])

  const exit = useCallback(() => {
    const relay = relayRef.current
    clearActiveShow(session.workspaceId)
    void relay?.close()
    exitRef.current()
  }, [session.workspaceId])

  const console = chrome === 'full'
  const side = sideChoice ?? console
  const run = useCallback((kind: Parameters<typeof command>[0], args?: Parameters<typeof command>[1]) => controller.apply(command(kind, args)), [controller])

  // ---- keys (§10.4): without an activated Block the keys drive the show; with one, they are the Block's (Esc gives them back)
  const ownsEvent = useWorkspaceEvent()
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!ownsEvent(event)) return
      if (editing) {
        const el = event.target instanceof Element ? event.target : null
        if (event.key === 'Escape' && !el?.closest('input, textarea, [contenteditable="true"]')) setEditing(null)
        return
      }
      if (dialog !== 'none') return
      const key = stageKey(event, true)
      if (!key) return
      event.preventDefault()
      if (key !== 'escape') { run(key); return }
      if (document.fullscreenElement) void leaveFullscreen()
      else if (side && !console) setSideChoice(false)
      else if (tool !== 'none') setTool('none')
      else if (controller.snapshot().free) run('back')
      else exit()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [ownsEvent, controller, editing, dialog, side, console, tool, exit, run])

  // ---- operable Blocks (§10.2): only `presentation.live`; a wish is its card on the stage, worked with in place
  const onEditingChange = (id: string | null) => {
    if (!id) { setEditing(null); return }
    const entity = store.outline.get(id)
    if (!entity?.live || entity.view_type === 'wish') return
    setEditing(id)
  }

  // ---- the laser pointer, in stage coordinates for the prompters
  const lastPointer = useRef(0)
  const onPointer = (p: { x: number; y: number } | null) => {
    const now = performance.now()
    if (p && now - lastPointer.current < POINTER_PUBLISH_MS) return
    lastPointer.current = now
    const el = stageRef.current
    if (!p || !el) { controller.setPointer(null); return }
    const s = fitStage({ x: 0, y: 0, w: el.clientWidth, h: el.clientHeight }, path.stage)
    controller.setPointer({ x: Math.max(0, Math.min(1, (p.x - s.x) / s.w)), y: Math.max(0, Math.min(1, (p.y - s.y) / s.h)) })
  }
  useEffect(() => { if (tool !== 'pointer') controller.setPointer(null) }, [tool, controller])

  const link = session.start ? prompterLink(session.workspaceId, session.start) : null
  const copyLink = () => {
    if (!link) return
    void navigator.clipboard?.writeText(link).then(() => { setCopied('yes'); window.setTimeout(() => setCopied(null), 1500) }, () => setCopied('failed'))
  }
  const screens = typeof (window as { getScreenDetails?: unknown }).getScreenDetails === 'function'
  const toOtherScreen = async () => {
    try {
      const details = await (window as unknown as { getScreenDetails: () => Promise<{ screens: { isPrimary: boolean }[]; currentScreen: unknown }> }).getScreenDetails()
      const other = details.screens.find((s) => !s.isPrimary) ?? details.currentScreen
      await rootRef.current?.requestFullscreen({ screen: other } as FullscreenOptions)
      setSideChoice(false)
      setChrome('over')
      setScreenProblem(null)
    } catch (error) {
      setScreenProblem(t('aiworkspace.presentation.show.otherScreenFailed', { detail: describeError(error) }))
    }
  }

  const steps = controller.playable()
  const live = session.start?.live ?? false
  const statusText = live ? t('aiworkspace.presentation.show.statusLive') : t('aiworkspace.presentation.show.statusReadOnly')
  const mode = live ? t('aiworkspace.presentation.show.modeClone') : session.start?.locked ? t('aiworkspace.presentation.show.modeLocked') : session.start ? t('aiworkspace.presentation.show.modeReadOnly') : t('aiworkspace.presentation.show.modeLocal')
  const narrow = layout.w < 900
  const tiny = layout.w <= 360
  const film = console && filmChoice && !layout.short && steps.length > 0
  const atStart = state.index === 0 && !state.free
  const atEnd = state.index >= steps.length - 1 && !state.free
  const linkTitle = link ? t('aiworkspace.presentation.show.copyLinkTitle') : t('aiworkspace.presentation.show.noLinkOffline')

  const status = (
    <button type="button" className={`aiws-tool aiws-tool-text aiws-show-status${problem ? ' has-trouble' : ''}`} aria-haspopup="dialog" title={statusText} data-testid="aiws-show-status" onClick={() => setDialog('status')}>{mode}</button>
  )
  const more = (): MenuItem[] => [
    { id: 'first', label: t('aiworkspace.presentation.show.first'), testId: 'aiws-show-first', disabled: state.index === 0, run: () => run('first') },
    { id: 'last', label: t('aiworkspace.presentation.show.last'), testId: 'aiws-show-last', disabled: state.index >= steps.length - 1, run: () => run('last') },
    ...(tiny ? [{ id: 'pointer', label: t('aiworkspace.presentation.show.pointer'), testId: 'aiws-show-pointer', checked: tool === 'pointer', run: () => setTool(tool === 'pointer' ? 'none' : 'pointer') }] : []),
    ...(narrow ? [
      { id: 'black', label: t('aiworkspace.presentation.show.black'), testId: 'aiws-show-black', checked: state.black, run: () => run('black') },
      { id: 'console', label: t('aiworkspace.presentation.show.console'), testId: 'aiws-show-console', checked: console, run: () => setChrome(console ? 'over' : 'full') },
      { id: 'link', label: t('aiworkspace.presentation.show.copyLink'), testId: 'aiws-show-link', disabled: !link, run: () => { copyLink(); setDialog('link') } },
    ] : []),
    ...(console && !layout.short ? [{ id: 'film', label: t('aiworkspace.presentation.show.film'), testId: 'aiws-show-film-toggle', checked: film, run: () => setFilmChoice(!filmChoice) }] : []),
    ...(screens ? [{ id: 'screen', label: t('aiworkspace.presentation.show.otherScreen'), testId: 'aiws-show-other-screen', run: () => { void toOtherScreen() } }] : []),
    ...(layout.phone ? [{ id: 'status', label: mode, testId: 'aiws-show-status-item', run: () => setDialog('status') }] : []),
  ]
  const top = (
    <>
      <LiveBrand />
      <b className="aiws-live-title" dir="auto" title={path.title ?? undefined}>{path.title || t('aiworkspace.presentation.show.title')}</b>
      <span className="aiws-grow" />
      {problem && <span className="aiws-live-chip is-warning" role="status">{t('aiworkspace.presentation.show.prompterTroubleShort')}</span>}
      {console && !layout.phone && status}
    </>
  )
  const bottom = (
    <>
      <div className="aiws-live-group is-start">
        {!tiny && <Tool label={t('aiworkspace.presentation.show.pointer')} on={tool === 'pointer'} icon={<MousePointer2 size={18} />} testId="aiws-show-pointer" onClick={() => setTool(tool === 'pointer' ? 'none' : 'pointer')} />}
        <span className="aiws-anchor">
          <Tool label={t('aiworkspace.presentation.show.pen')} title={t('aiworkspace.presentation.show.penTitle')} on={tool === 'pen' || tool === 'eraser'} icon={<Pencil size={18} />} testId="aiws-show-pen" onClick={() => setTool(tool === 'pen' || tool === 'eraser' ? 'none' : 'pen')} />
          {(tool === 'pen' || tool === 'eraser') && (
            <span className="aiws-show-ink-tools aiws-live-float" role="group" aria-label={t('aiworkspace.presentation.show.pen')} data-testid="aiws-show-ink-tools">
              {INK_COLORS.map((color) => <button key={color} type="button" aria-pressed={inkColor === color && tool === 'pen'} className={`aiws-show-swatch${inkColor === color && tool === 'pen' ? ' is-on' : ''}`} style={{ background: color }} aria-label={t('aiworkspace.presentation.show.penColor', { color })} onClick={() => { setInkColor(color); setTool('pen') }} />)}
              <span className="aiws-live-sep" />
              <Tool label={t('aiworkspace.presentation.show.eraser')} on={tool === 'eraser'} icon={<Eraser size={17} />} testId="aiws-show-eraser" onClick={() => setTool(tool === 'eraser' ? 'pen' : 'eraser')} />
              <Tool label={t('aiworkspace.presentation.show.undoStroke')} icon={<Undo2 size={17} />} testId="aiws-show-ink-undo" disabled={ink.length === 0} onClick={() => setInk(ink.slice(0, -1))} />
              <Tool label={t('aiworkspace.presentation.show.clearInk')} icon={<Trash2 size={17} />} testId="aiws-show-ink-clear" disabled={ink.length === 0} onClick={() => setInk([])} />
            </span>
          )}
        </span>
        {!narrow && <Tool label={t('aiworkspace.presentation.show.black')} title={t('aiworkspace.presentation.show.blackTitle')} on={state.black} icon={<Square size={17} fill={state.black ? 'currentColor' : 'none'} />} testId="aiws-show-black" onClick={() => run('black')} />}
        <MenuButton items={more} label={t('aiworkspace.presentation.show.more')} testId="aiws-show-more" floating><MoreHorizontal size={18} /></MenuButton>
      </div>
      <div className="aiws-live-group is-center">
        <Tool label={t('aiworkspace.presentation.show.prev')} title={t('aiworkspace.presentation.show.prevTitle')} icon={<ChevronLeft size={20} className="aiws-live-flip" />} testId="aiws-show-prev" disabled={atStart} onClick={() => run('prev')} />
        <button type="button" className="aiws-tool aiws-live-counter aiws-show-counter" aria-label={t('aiworkspace.presentation.show.stepsOf', { n: state.index + 1, count: steps.length })} title={t('aiworkspace.presentation.show.stepList')} aria-haspopup="dialog" data-testid="aiws-show-counter" onClick={() => setDialog('steps')}>
          <span>{state.index + 1} / {steps.length}</span>
        </button>
        <Tool label={t('aiworkspace.presentation.show.next')} title={atEnd ? t('aiworkspace.presentation.show.atEnd') : t('aiworkspace.presentation.show.nextTitle')} icon={<ChevronRight size={20} className="aiws-live-flip" />} testId="aiws-show-next" disabled={atEnd} onClick={() => run('next')} />
      </div>
      <div className="aiws-live-group is-end">
        {!tiny && <Tool label={t('aiworkspace.presentation.show.notes')} title={t('aiworkspace.presentation.show.notesTitle')} on={side} icon={<NotebookText size={18} />} testId="aiws-show-notes" onClick={() => setSideChoice(!side)} />}
        {!narrow && <Tool label={t('aiworkspace.presentation.show.console')} on={console} icon={<LayoutPanelLeft size={18} />} testId="aiws-show-console" onClick={() => { if (!console) setSideChoice(null); setChrome(console ? 'over' : 'full') }} />}
        {!narrow && <Tool label={t('aiworkspace.presentation.show.copyLink')} title={linkTitle} icon={<Link2 size={18} />} testId="aiws-show-link" disabled={!link} onClick={() => { copyLink(); setDialog('link') }} />}
        {!layout.phone && <FullscreenMenu chrome={chrome} setChrome={setChrome} root={() => rootRef.current} console prefix="aiws-show" rest={chrome} consoleChrome="full" pictureChrome="over" onPicture={() => setSideChoice(false)} />}
        {!console && !layout.phone && <><span className="aiws-live-sep" />{status}</>}
        <button type="button" className="aiws-tool aiws-tool-text aiws-show-exit" aria-label={layout.phone ? t('aiworkspace.presentation.show.exit') : undefined} title={t('aiworkspace.presentation.show.exitTitle')} data-testid="aiws-show-exit" onClick={exit}>
          <LogOut size={17} aria-hidden="true" className="aiws-live-flip" />{!layout.phone && <span>{t('aiworkspace.presentation.show.exit')}</span>}
        </button>
      </div>
    </>
  )
  const over = (
    <>
      {state.free && <button type="button" className="aiws-show-back aiws-live-float" data-testid="aiws-show-back" onClick={() => run('back')}><RotateCcw size={16} aria-hidden="true" />{t('aiworkspace.presentation.show.backToStep')}</button>}
      {editing && <div className="aiws-show-hint aiws-live-float" role="status">{t('aiworkspace.presentation.show.operatingBlock')}</div>}
      {state.black && (
        <div className="aiws-show-black-note aiws-live-float is-quiet" role="status">
          <span>{t('aiworkspace.presentation.show.blackNote')}</span>
          <button type="button" className="is-primary" data-testid="aiws-show-unblack" onClick={() => run('black')}>{t('aiworkspace.presentation.show.unblack')}</button>
        </div>
      )}
      {problem && !console && <div className="aiws-show-trouble aiws-live-float is-quiet" role="alert" data-testid="aiws-show-trouble">{t('aiworkspace.presentation.show.prompterTrouble', { detail: problem })}</div>}
      {screenProblem && (
        <div className="aiws-show-trouble aiws-live-float" role="alert" data-testid="aiws-show-screen-problem">
          <span>{screenProblem}</span>
          <button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.common.close')} onClick={() => setScreenProblem(null)}><X size={16} aria-hidden="true" /></button>
        </div>
      )}
    </>
  )
  return (
    <LiveShell rootRef={rootRef} layout={layout} className={`aiws-show${tool !== 'none' ? ` has-tool-${tool}` : ''}`} stage={path.stage} chrome={chrome} onChrome={setChrome} rest={chrome} hold={tool === 'pen' || tool === 'eraser' || dialog !== 'none'}
      data={{ 'data-testid': 'aiws-show', 'data-show-id': session.start?.show_id, 'data-step': current?.step.id, 'data-index': String(state.index), 'data-count': String(steps.length), 'data-black': state.black ? 'true' : undefined, 'data-free': state.free ? 'true' : undefined, 'data-live': live ? 'true' : undefined }}
      top={top} bottom={bottom} bottomLabel={t('aiworkspace.presentation.show.controls')} bottomTestId="aiws-show-bar" over={over}
      film={film ? <Filmstrip pictures={pictures} steps={steps} index={state.index} stage={path.stage} height={layout.h < 800 ? 60 : 75} disabled={false} onPick={(s) => run('goto', { step_id: s.step.id })} testId="aiws-show-film" /> : null}
      side={(
        <div className="aiws-show-side" data-testid="aiws-show-notes-panel">
          <NotesPanel text={target ? target.notes : undefined} steps={steps} index={state.index} pictures={pictures} stage={path.stage} compact={layout.stacked || layout.h < 700} nextNotes={next ? (nextTarget ? !!nextTarget.notes : undefined) : undefined} fontKey="aiworkspace.show-notes-font" prefix="aiws-show" />
        </div>
      )} sideOpen={side} sideLabel={t('aiworkspace.presentation.show.notes')}
      extra={<>
        {dialog === 'steps' && (
          <LiveDialog title={t('aiworkspace.presentation.show.stepList')} testId="aiws-show-steps-dialog" onClose={() => setDialog('none')}>
            <StepList pictures={pictures} steps={steps} index={state.index} stage={path.stage} disabled={false} testId="aiws-show-steps" className="aiws-show-steps" itemTestId={(id) => `aiws-show-step-${id}`}
              onPick={(s) => { run('goto', { step_id: s.step.id }); setDialog('none') }} />
          </LiveDialog>
        )}
        {dialog === 'link' && link && (
          <LiveDialog title={t('aiworkspace.presentation.show.link')} testId="aiws-show-link-panel" onClose={() => setDialog('none')} actions={<>
            <button type="button" onClick={() => window.open(link, '_blank', 'noopener')}><ExternalLink size={16} aria-hidden="true" />{t('aiworkspace.presentation.show.openInWindow')}</button>
            <button type="button" className="is-primary" onClick={copyLink}><Copy size={16} aria-hidden="true" />{copied === 'yes' ? t('aiworkspace.presentation.show.copied') : t('aiworkspace.presentation.show.copy')}</button>
          </>}>
            <p className="aiws-muted">{t('aiworkspace.presentation.show.linkHelp')}</p>
            <input readOnly value={link} aria-label={t('aiworkspace.presentation.show.link')} data-testid="aiws-show-link-input" autoFocus={copied === 'failed'} onFocus={(event) => event.currentTarget.select()} />
            {copied === 'yes' && <span className="aiws-live-ok" role="status">{t('aiworkspace.presentation.show.copied')}</span>}
            {copied === 'failed' && <span className="aiws-warning" role="status">{t('aiworkspace.presentation.show.copyManually')}</span>}
          </LiveDialog>
        )}
        {dialog === 'status' && (
          <LiveDialog title={mode} testId="aiws-show-status-panel" small onClose={() => setDialog('none')}>
            <p>{statusText}</p>
            {problem && <div className="aiws-warning" role="alert">{t('aiworkspace.presentation.show.prompterTrouble', { detail: problem })}</div>}
          </LiveDialog>
        )}
        <Darkroom pictures={pictures} store={store} path={path} steps={steps} index={state.index} nonce={state.nonce} busy={tool === 'pen'} />
      </>}>
      <div ref={stageRef} className="aiws-show-stage">
        {/* a non-public show runs the Blocks marked operable on stage (Q27); a public session and its replay run nothing */}
        <RunModeContext.Provider value={STAGE_RUNS}>
          <StageCanvas stage={path.stage} background={path.background} current={current} next={next} pageBackground={target?.background}
            transition={state.transition} nonce={state.nonce} free={state.free} black={state.black} onFree={() => controller.setFree()}
            editing={editing} onEditingChange={onEditingChange} onCamera={(camera, surfaceId) => setOnStage((prev) => (prev?.camera === camera ? prev : { camera, surfaceId }))}
            underMask={<InkLayer camera={onStage?.camera ?? null} surfaceId={onStage?.surfaceId ?? null} tool={tool} color={inkColor} width={4} strokes={ink} onStrokes={setInk} />}
            overMask={<PointerLayer active={tool === 'pointer'} onMove={onPointer} />} />
        </RunModeContext.Provider>
      </div>
    </LiveShell>
  )
}
